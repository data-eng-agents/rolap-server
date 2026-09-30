# Architecture

This document is the synthesized, current architecture for `rolap`. It
supersedes earlier drafts (preserved in `docs/history/` if you need the
reasoning trail) — in particular it corrects two early mistakes: treating
XMLA-compliance as equivalent to Power BI-compatibility, and treating MDX→SQL
translation as the product instead of the semantic/OLAP IR underneath it.

## 1. Product thesis

> **Excel / Power BI → semantic ROLAP layer → ClickHouse / Apache Doris**,
> live, with no cube processing and no data duplication.

Technology direction: **Rust + Arrow + ADBC/Flight SQL + native analytical
engines.** Not "a Rust port of eMondrian."

The architectural center of the system is the **OLAP IR**, not the MDX parser
and not the SQL generator. XMLA is the compatibility boundary (it's what lets
Excel/Power BI talk to us at all); Arrow is the data-plane boundary (it's how
result sets move internally); the semantic/OLAP IR is what makes this an
extensible ROLAP platform instead of a bespoke MDX-to-SQL translator.

## 2. System topology

```
┌────────────────────────────────────────────────────────────────────┐
│ CLIENT LAYER                                                        │
│  Excel (PivotTable / Analysis Services connector)  │  Power BI      │
│  ADOMD.NET / OLE DB for OLAP                        │  (XMLA)       │
└──────────────────────────────┬───────────────────────────────────────┘
                                │ HTTP/SOAP + XMLA
                                ▼
┌────────────────────────────────────────────────────────────────────┐
│ COMPATIBILITY LAYER — rolap-xmla                                    │
│  axum + tokio · quick-xml SOAP 1.1/1.2 · Discover/Execute           │
│  XMLA fault-code mapping (e.g. Unauthorized → credential prompt)    │
└──────────────────────────────┬───────────────────────────────────────┘
                                ▼
┌────────────────────────────────────────────────────────────────────┐
│ SEMANTIC QUERY ENGINE — rolap-mdx + rolap-ir                        │
│  MDX lexer (logos) → parser (chumsky) → AST                         │
│  AST → OLAP IR (CubeScan, MemberSet, CalculatedMember, TopK, …)     │
│  Security predicate injection happens HERE, before SQL generation   │
│  OLAP IR → optimized Relational IR (Join, Aggregate, Filter)        │
└──────────────────────────────┬───────────────────────────────────────┘
                                ▼
┌────────────────────────────────────────────────────────────────────┐
│ SQL COMPILER + CONNECTORS — rolap-sql + rolap-connector              │
│  Capability-aware dialect compiler (exact distinct count, MV        │
│  rewrites, etc. differ by backend)                                  │
│  DatabaseConnector trait, ADBC-first, native/MySQL fallback          │
└──────────────────────────────┬───────────────────────────────────────┘
                                ▼
┌────────────────────────────────────────────────────────────────────┐
│ RESULT FORMATTER — rolap-xmla                                       │
│  Cellset materializer (Arrow RecordBatch → axis coordinates)         │
│  MDDataSet XML encoder                                              │
└────────────────────────────────────────────────────────────────────┘

        alongside, non-blocking:
┌────────────────────────────────────────────────────────────────────┐
│ CONTROL PLANE                                                       │
│  Metadata store (YAML for GitOps + embedded control-plane DB)      │
│  rolap-cache: L0 schema · L1 members · L2 compiled plans · L3 results│
│  rolap-governor: resource pools, timeouts, cardinality caps, cancel  │
│  rolap-license: Ed25519 entitlement verification                    │
│  Management UI (React/TS): schema editor, EXPLAIN MDX, live queries  │
└────────────────────────────────────────────────────────────────────┘
```

## 3. Components

### 3.1 `rolap-xmla` — Compatibility layer
- Exposes `/xmla`, matching eMondrian's URL convention.
- `axum` + `tokio`; SOAP 1.1/1.2 envelopes parsed with `quick-xml`.
- Handles `Discover` (cubes, dimensions, hierarchies, levels, members) and
  `Execute` (MDX queries) methods, plus session headers (BeginSession /
  EndSession).
- Maps internal errors to XMLA-compliant SOAP faults, matched to what the
  Analysis Services client stack expects (e.g. an `Unauthorized` fault should
  trigger Excel's credential prompt, not a generic error dialog).
- Text XML first. Binary XML (`ms-binxml`) is a possible later optimization
  for Power BI, not a v1 requirement.

### 3.2 `rolap-mdx` — MDX lexer/parser
- No mature MDX crate exists in the Rust ecosystem; this is built in-house.
- `logos` for lexing, `chumsky` for parser combinators, optionally `rowan`
  for a lossless tree if we want IDE-grade error recovery in the future.
- Deliberately does **not** target full MDX. v1 grammar: `SELECT` / `FROM` /
  `WHERE`, `Members`, `Children`, `CrossJoin`, `Filter`, `Order`, `TopCount`,
  `NonEmpty`, basic `WITH MEMBER` calculated measures.
- Grammar coverage is driven by the **compatibility corpus** (real MDX
  captured from Excel), not by an abstract reading of the MDX spec — see
  `docs/TESTING.md`.

### 3.3 `rolap-ir` — OLAP IR / Relational IR (the core)
This is the piece most early drafts of this design underweighted. Two IR
layers:

- **OLAP IR**: the multidimensional query as the client meant it —
  `CubeScan`, `MemberSet`, `CalculatedMember`, `TopK`, slicers, axes.
- **Relational IR**: the optimized physical plan derived from the OLAP IR —
  `Join`, `Aggregate`, `Filter` — ready for dialect-specific SQL generation.

Security predicates (row-level access rules from `rolap-semantic`'s role
definitions) are injected into the **OLAP IR**, before it's lowered to
Relational IR. This ordering matters: injecting security after lowering, or
only at the SQL layer, creates a hole where calculated members can
reconstruct restricted values.

We evaluated using `datafusion` as the core planner and rejected it as the
*primary* planner — multidimensional semantics (grain, hierarchy navigation,
member security) don't map cleanly onto a relational optimizer. DataFusion
may still be used *optionally* as an execution engine for DuckDB-backed
deployments or for federated queries.

### 3.4 `rolap-semantic` — Schema / semantic metadata
- Cubes, dimensions, hierarchies, levels, measures, calculated members,
  relationships, roles/RBAC.
- Explicit **grain semantics** per fact table/measure (what a row represents)
  rather than inferring it, since ClickHouse/Doris table engines
  (MergeTree/ReplacingMergeTree, Unique/Duplicate/Aggregate models) affect
  what aggregation is even valid.
- Explicit **relationship metadata** (fan-out risk, cardinality) between
  dimensions and facts — needed because columnar engines don't have the
  foreign-key/join guardrails a traditional RDBMS gives you for free.
- Source of truth: YAML files, designed for GitOps (schema-as-code, PR
  review, versioned). A runtime API layer sits on top for the Management
  UI and for dynamic role/user management and query logging — YAML is not
  asked to double as a live database. That runtime store is **embedded
  Turso by default** (single-node, no server process — see
  `docs/OBSERVABILITY.md §2`) with **Postgres as the documented upgrade
  path for multi-node HA** (Business/Enterprise), via the same
  `rolap-audit::QueryLogSink` trait either way.

### 3.5 `rolap-sql` — SQL compiler
- Relational IR → dialect-specific SQL.
- Capability-aware: checks what the target backend can actually do (exact
  `COUNT(DISTINCT ...)`, materialized-view query rewriting, approximate
  aggregation functions, etc.) before emitting SQL — ClickHouse and Doris are
  **not** treated as interchangeable SQL targets.
- Exposed via `rolap explain` / `EXPLAIN MDX` in the CLI and UI, so users can
  see the generated SQL for any MDX query without executing it.

### 3.6 `rolap-connector` — Database connectors
- `DatabaseConnector` trait, implemented per backend.
- **ADBC-first**: prefer Arrow Database Connectivity / Arrow Flight SQL where
  available, since it gives a consistent columnar `RecordBatch` interface
  across backends and avoids a zoo of bespoke drivers.
- Fallback to native/protocol-specific drivers where ADBC support is
  immature:

  | Database | Primary | Fallback | Role |
  |---|---|---|---|
  | ClickHouse | ADBC (`adbc_clickhouse`) | native `clickhouse-arrow` | v1 production target |
  | Apache Doris | Arrow Flight SQL / ADBC | MySQL protocol (`sqlx`/`mysql_async`) | Phase 4 production target |
  | StarRocks | Arrow Flight SQL / ADBC | MySQL protocol | Post-v1 production target |
  | DuckDB | Embedded / ADBC | — | **CI/test-only** second backend (see `docs/TESTING.md`) — validates the connector/SQL-compiler abstraction cheaply, since it needs no server process. Not a supported deployment target unless a later decision promotes it. |

  Doris's Flight SQL support is documented upstream as experimental, so the
  MySQL-protocol fallback is not optional — it's the safety net until that
  matures.
- We explicitly do **not** promise "zero-copy end-to-end." Arrow buys
  zero-copy *within* the connector/formatter boundary, not across the whole
  request lifecycle (SOAP/XML parsing and MDDataSet encoding are not
  zero-copy today).

### 3.7 Result formatter (`rolap-xmla`)
- Cellset materializer: reconstructs multidimensional axis coordinates and
  cell intersections from the (relational, tabular) Arrow result.
- MDDataSet encoder: the strict XML shape Excel/Power BI expect. This is
  harder than it looks — axis tuples, cell ordinals, and `NON EMPTY`
  semantics all have to match what SSAS/eMondrian actually emit, which is
  why this is corpus-tested against captured eMondrian responses, not just
  schema-validated against the XMLA spec.

### 3.8 Control plane
- **Caching (`rolap-cache`, `moka`)**, four levels:
  - L0 — process-local schema/metadata cache
  - L1 — dimension member cache
  - L2 — compiled query plan cache
  - L3 — optional full query result cache
- **Query governance (`rolap-governor`)**: per-tenant/per-cube resource
  pools, max execution time, max crossjoin cardinality, cancellation tokens.
  This exists because ROLAP means every query can hit the warehouse directly
  — there's no cube to fall back on if someone writes a pathological
  crossjoin.
- **Licensing (`rolap-license`)**: see `docs/LICENSING.md`. Community tier
  ships the full query engine unrestricted; paid tiers gate operational
  features (HA, SSO, advanced RLS, audit logging), verified via a locally
  checked Ed25519-signed entitlement token — works fully offline/air-gapped.
- **Management UI (`rolap-ui`)**: React/TypeScript. Schema editor, MDX
  tester with `EXPLAIN MDX`, live query monitor. Deliberately **not** a
  Phase-4 afterthought — schema authoring is a core adoption blocker if it's
  YAML-only for non-engineers, so a minimal version ships earlier than the
  original draft planned.

### 3.9 `rolap-cli`
Treated as a first-class product surface (in the spirit of `rpk` for
Redpanda), not a thin wrapper over REST. See `docs/CLI.md` for the full
command tree (`init`, `install`, `migrate`, `schema`, `cube`, `datasource`,
`user`/`role`, `query`, `explain`, `license`, `cluster`, `backup`, `doctor`).

### 3.10 `rolap-desktop` — OlapAssist Studio

Tauri 2 desktop app (ADR-0006). Vue 3 + Vite + Pinia frontend, Rust/Tauri
backend.

**Frontend** (`crates/rolap-desktop/apps/desktop/`):

| Layer | Technology | Purpose |
|-------|-----------|---------|
| Routing | Vue Router 4 (hash) | Six views: Dashboard, Connections, Schema, Query, XMLA, Settings |
| State | Pinia | `server`, `query`, `schema` stores |
| Data grid | TanStack Vue Table | Sortable/paginated results grid |
| Code editor | Monaco Editor (`@monaco-editor/loader`) | MDX + YAML with syntax highlighting |
| Schema tree | Recursive Vue component | YAML outline (cube/dim/hierarchy/level/measure) |
| Forms | vee-validate + Zod | Connection form validation |
| Notifications | vue-sonner | Toast notifications |
| Clipboard | `useClipboard` composable | Copy query results, schema content |

**Backend** (`crates/rolap-desktop/src/`):

| Module | Purpose |
|--------|---------|
| `config.rs` | `OlapAssist.yaml` loader (databases + `server.url`) |
| `xmla.rs` | SOAP client: `execute_mdx`, `xmla_discover`, MDDataSet parser |
| `commands/mod.rs` | Tauri commands (health, schema, DB CRUD, execute, discover) |
| `ipc.rs` | Management IPC client (Unix socket / TCP loopback) |
| `mgmt.rs` | Management IPC server (local stub) |

**Key design decisions:**
- Desktop talks to the server's public `/xmla` HTTP endpoint (not a private IPC) — enables remote OlapAssistServer support via `server.url` in OlapAssist.yaml.
- `reqwest::Client::builder().no_proxy()` — required on this host (proxy intercepts localhost).
- MDDataSet parsing: Axis0 = columns, Axis1 = rows, cell ordinals row-major with Axis0 fastest.

## 4. Compatibility strategy

XMLA-compliance is **not** the same thing as Power BI-compatibility, and Excel
and Power BI are treated as two separate compatibility milestones, not one:

- **Level 1 — XMLA protocol.** `Discover`/`Execute` over SOAP, generically
  correct per the XMLA spec.
- **Level 2 — Multidimensional (SSAS Multidimensional) compatibility.** What
  eMondrian targets; this is what Excel PivotTables actually exercise.
- **Level 3 — Tabular Analysis Services compatibility.** What Power BI's XMLA
  endpoint and DAX-based tooling expect. Out of scope for v1.

**Excel is the v1 target.** Power BI is a separate, later milestone — its
compatibility surface (including DAX expectations) is broad enough that
bundling it into v1 risks the same trap as promising full MDX: months of work
against a moving, partially-documented target.

The correct build order is:

```
① Compatibility research (capture real Excel↔eMondrian traffic)
② Semantic model
③ OLAP IR
④ ClickHouse MVP (Excel PivotTable, end-to-end, live)
⑤ Doris
⑥ Power BI (separate milestone, not part of v1)
```

## 5. Explicit non-goals for v1

Full MDX surface, DAX, Power BI authoring mode, XMLA write/processing, TMSL,
partitions, arbitrary MDX scripting, complex named sets. See
`docs/SPEC.md#non-goals-for-v1` for the authoritative list.

## 6. Key risks

| Risk | Mitigation |
|---|---|
| MDX grammar scope creep | Corpus-driven grammar, not spec-driven; ship v1 grammar subset only |
| Excel behavior ≠ XMLA spec | Golden-file test against real captured Excel↔eMondrian traffic |
| Doris Flight SQL immaturity | MySQL-protocol connector as mandatory fallback, not an afterthought |
| Security bypass via calculated members | Predicate injection at OLAP IR level, before SQL lowering |
| Unbounded ROLAP query cost | Query governor (cardinality caps, timeouts, cancellation) ships in v1, not deferred to "production hardening" |
| ClickHouse/Doris treated as interchangeable | Capability-aware SQL compiler per backend, tested per backend |

# Architecture

This document is the synthesized, current architecture for `rolap`. It
supersedes earlier drafts (preserved in `docs/history/` if you need the
reasoning trail) and incorporates the V2 hybrid Lakehouse, Multi-Catalog,
Power BI Dual-Track, Centralized Audit Manager, and Visual Designer decisions
(ADRs 0016–0020).

## 1. Product thesis

> **Excel & Power BI (plus BI SQL tools) → semantic ROLAP layer → ClickHouse / Apache Doris / StarRocks / DuckDB Lakehouse (Iceberg, Delta, Parquet)**,
> live, with zero cube processing and optional cross-source federation.

Technology direction: **Rust + Apache Arrow + ADBC / Arrow Flight SQL + Hybrid Native Pushdown + Embedded DuckDB Lakehouse/Federation Engine.** Not "a Rust port of eMondrian."

The architectural center of the system is the **OLAP IR**, not the MDX/DAX
parser and not any single SQL generator. XMLA and Arrow Flight SQL are the
compatibility boundaries; Arrow `RecordBatch` is the data-plane boundary; the
semantic/OLAP IR (where role/row-level security is always injected first) is
what allows one governed semantic model to serve Excel, Power BI, and visual
Studio exploration across ClickHouse, Doris, StarRocks, and Iceberg/Delta
Lakehouses.

## 2. System topology (V2 Hybrid Architecture)

```
┌────────────────────────────────────────────────────────────────────────────┐
│ CLIENT LAYER                                                               │
│  Excel (XMLA Level 2 MDX)  │  Power BI Track 1: Flight SQL / DirectQuery   │
│  OlapAssist Studio (Tauri) │  Power BI Track 2: XMLA Level 3 Tabular/DAX   │
└──────────────┬─────────────────────────────────────────┬───────────────────┘
               │ HTTP/SOAP + XMLA                        │ gRPC Arrow Flight SQL
               ▼                                         ▼
┌────────────────────────────────────────────────────────────────────────────┐
│ COMPATIBILITY LAYER — rolap-xmla · (planned) rolap-dax · rolap-flight      │
│  axum + tokio · quick-xml SOAP 1.1/1.2 · Discover / Execute / Sessions     │
│  Flight SQL SQL/Tabular bridge · XMLA fault mapping                        │
└────────────────────────────────────┬───────────────────────────────────────┘
                                     ▼
┌────────────────────────────────────────────────────────────────────────────┐
│ SEMANTIC QUERY ENGINE — rolap-semantic · rolap-mdx · rolap-ir              │
│  Multi-catalog registry (CatalogRegistry + DatasourceRegistry, ADR-0017)   │
│  MDX (logos+chumsky) / (planned DAX) → OLAP IR (CubeScan, MemberSet, …)    │
│  [!] Security predicate injection happens HERE (ADR-0001)                  │
│  Hybrid Path Router (ADR-0016) + Cost/Cardinality Optimizer                │
└───────────────┬─────────────────────────────────────────┬──────────────────┘
                │ Path A: Native Engine Pushdown          │ Path B: Lakehouse & Federation
                ▼                                         ▼
┌──────────────────────────────────────┐   ┌─────────────────────────────────┐
│ SQL COMPILER & NATIVE CONNECTORS     │   │ DUCKDB V2 LAKEHOUSE ENGINE      │
│  rolap-sql (ClickHouse/Doris/        │   │  Iceberg / Delta / Parquet / S3 │
│  StarRocks dialects + Capabilities)  │   │  Polaris / Unity / Glue         │
│  Pooled DatabaseConnector            │   │  Cross-source heterogeneous joins│
└───────────────┬──────────────────────┘   └──────────────┬──────────────────┘
                └────────────────────┬────────────────────┘
                                     ▼
┌────────────────────────────────────────────────────────────────────────────┐
│ RESULT FORMATTER & CACHE — rolap-xmla · rolap-cache (L0–L3 moka)           │
│  Cellset materializer (Arrow RecordBatch → axis coordinates & ordinals)    │
│  L0 schema · L1 members · L2 compiled plans · L3 weighted query results    │
└────────────────────────────────────────────────────────────────────────────┘

        alongside, non-blocking:
┌────────────────────────────────────────────────────────────────────────────┐
│ CONTROL PLANE & CENTRALIZED AUDIT/OBSERVABILITY (ADR-0019, ADR-0020)       │
│  Metadata store (GitOps YAML + Turso embedded default / Postgres HA)       │
│  CentralAuditManager (rolap-audit): query_log + system_events + OTel bridge│
│  InFlightRegistry + rolap-governor: pools, timeouts, cardinality, cancel   │
│  rolap-logging: structured daily/size-rotated JSON logs + secret redaction │
│  OlapAssist Studio (Tauri + Vue 3): Visual Cube Designer, Logs, Console    │
└────────────────────────────────────────────────────────────────────────────┘
```

## 3. Components

### 3.1 `rolap-xmla` (and planned `rolap-dax` / `rolap-flight`) — Compatibility layer
- Exposes `/xmla` over HTTP/HTTPS (`axum` + `tokio`; SOAP 1.1/1.2 envelopes parsed with `quick-xml`), plus dynamic multi-catalog `Discover` (`DBSCHEMA_CATALOGS`, `MDSCHEMA_*`) and `Execute` routing.
- Tracks active queries in `InFlightRegistry` keyed by `request_id` (returned in `x-rolap-request-id`) so operators can list and cancel running queries via the control plane.
- Maps internal errors to XMLA-compliant SOAP faults so Excel/ADOMD.NET triggers credential prompts or clean error dialogs rather than generic failures.
- **V2 Expansion (ADR-0018):**
  - *Track 1*: Arrow Flight SQL semantic endpoint for Power BI DirectQuery (`.pbids`/`.mez`) and BI SQL clients, bypassing MDX/XML overhead while honoring the same OLAP IR security predicates.
  - *Track 2*: XMLA Level 3 Tabular discovery (`TMSCHEMA_*`, CSDL `$metadata`, `ms-binxml` framing) and `rolap-dax` frontend lowering DAX `EVALUATE`/`SUMMARIZECOLUMNS` to `rolap-ir`.

### 3.2 `rolap-mdx` — MDX lexer/parser
- Built in-house with `logos` + `chumsky`.
- Grammar coverage is corpus-driven (`test-workspace/tests/mdx/`), prioritizing real Excel/BI MDX patterns: `SELECT`/`FROM`/`WHERE`, `Members`, `Children`, `CrossJoin`, `DrilldownLevel`, `Hierarchize`, `AddCalculatedMembers`, `Filter`, `Order`, `TopCount`, `NonEmpty`, `WITH MEMBER`.
- V2 extends corpus-driven coverage to `HAVING`, `VisualTotals`, `ParallelPeriod`/`YTD`/`PeriodsToDate` time-intelligence, and `WITH SET`.

### 3.3 `rolap-ir` — OLAP IR / Relational IR (the core)
Two IR layers keep multidimensional semantics separate from SQL generation:

- **OLAP IR**: `CubeScan`, `MemberSet`, `CalculatedMember`, `TopK`, `SecurityFilter`, slicers, axes, and grain metadata.
- **Relational IR**: logical/physical relational DAG (`Scan`, `Join`, `Aggregate`, `Window`, `Filter`, `Cte`) ready for dialect-specific SQL compilation.
- **Security & identity invariant (ADR-0001, ADR-0018):** Role-based row-level predicates from `rolap-semantic` are injected into OLAP IR *before* lowering to Relational IR across every protocol (Excel MDX/XMLA, Power BI Flight SQL, DAX/Tabular XMLA, Studio), preventing calculated members or post-aggregation expressions from leaking restricted rows; verified role/tenant identity also keys L1–L3 caches.
- **Hybrid Path Router (ADR-0016):**
  - **Path A (Direct Pushdown):** Single-engine OLAP queries on ClickHouse, Doris, or StarRocks compile straight to target dialect SQL (plus optional MV rewrite hints) to preserve MPP execution.
  - **Path B (DuckDB Lakehouse & Federation):** Queries targeting Iceberg/Delta/Parquet/DuckLake objects, or joining dimensions and facts across separate datasources, route to the embedded DuckDB v2 vectorized execution engine—enforcing source filter/pre-aggregation pushdown, broadcast-only dimension transfers, and `rolap-governor` memory/spill bounds.

### 3.4 `rolap-semantic` — Multi-catalog & datasource semantic model
- Cubes, dimensions, hierarchies, levels, measures (additive & semi-additive), calculated members, explicit grain semantics (handling ClickHouse `ReplacingMergeTree` / Doris `Unique`/`Aggregate` models), explicit relationship cardinality (star, multi-hop snowflake, and M2M bridges), and RBAC/RLS roles.
- **Multi-Catalog Registry (ADR-0017):** Replaces single-cube / hardcoded `FoodMart` defaults with hot-reloadable `CatalogRegistry` + `DatasourceRegistry`, supporting multiple catalogs and per-cube datasource bindings over YAML GitOps files and control-plane mutations.

### 3.5 `rolap-sql` — Capability-aware SQL compiler
- Lowers Relational IR → dialect-specific SQL checked against `rolap-connector::Capabilities` (`count_distinct_exact`, `supports_cte`, `supports_window_functions`, `supports_rollup_grouping_sets`, `supports_query_comment_tags`, `supports_kill_query`, `supports_materialized_views`).
- ClickHouse, Doris, StarRocks, and DuckDB are never treated as identical SQL targets.
- Exposed via `EXPLAIN MDX` in CLI, control plane, and OlapAssist Studio.

### 3.6 `rolap-connector` — Pooled database & lakehouse connectors
- `DatabaseConnector` trait with async execution, arrow `RecordBatch` streaming, health/schema introspection, and cooperative/server-side query cancellation (`cancel(request_id)`).

| Engine | Primary Protocol | Fallback / Notes | V2 Role |
|---|---|---|---|
| **ClickHouse** | ADBC (`adbc_clickhouse`) / Pooled `clickhouse-arrow` | HTTP JSON/RowBinary | Production OLAP target (pooled client reuse; `KILL QUERY` on `rolap_request_id` comment/query_id) |
| **Apache Doris** | Arrow Flight SQL (`arrow-flight`) | MySQL protocol (`mysql_async`/`sqlx`) | Production OLAP & lakehouse-catalog target |
| **StarRocks** | Arrow Flight SQL (`arrow-flight`) | MySQL protocol | Production OLAP & Iceberg/Hive catalog target |
| **DuckDB v2 (Hybrid)** | Embedded Arrow/C++ connection pool + Lakehouse extensions (`iceberg`, `delta`, `httpfs`, `ducklake`) | — | **Promoted (ADR-0016):** Lakehouse direct-query, cross-source federation, local analytical cubes, plus CI test oracle |

- Lakehouse catalog integration (Apache Polaris / Iceberg REST, Databricks Unity Catalog, AWS Glue) binds external tables cleanly into `DatasourceConfig` and `SchemaIntrospector`.

### 3.7 Result formatter (`rolap-xmla`)
- Cellset materializer reconstructs multidimensional axis tuples (with distinct-tuple deduplication and mixed-radix cell ordinals where axis 0 varies fastest) from Arrow `RecordBatch` streams.
- `MDDataSet` encoder matches captured eMondrian wire contracts.

### 3.8 Control plane, caching, & Centralized Log/Audit Manager
- **Caching (`rolap-cache`, `moka`):** Active four-tier cache with byte-budget weigher, TTL, hit/miss/eviction metrics, and surgical catalog/cube invalidation on schema reload:
  - **L0**: parsed schema & catalog registry cache
  - **L1**: dimension member / hierarchy browse cache
  - **L2**: compiled Relational IR & SQL plan cache
  - **L3**: bounded query result (`CachedQueryResult`) cache
- **Query governance (`rolap-governor`):** Per-tenant/per-cube concurrency pools, execution timeouts, crossjoin cardinality caps, and cooperative cancellation integrated with `InFlightRegistry`.
- **Centralized Log & Audit Manager (ADR-0019):**
  - **`rolap-logging`**: Structured JSON logs with daily + opt-in size rotation (`app.log` desktop, `rolap-server.log` server) and in-place secret redaction (`redact_secret`, `redact_connection_string`).
  - **`rolap-audit` (`CentralAuditManager`)**: Unified facade over `QueryLogSink` (`query_log`) and `EventLogSink` (`system_events` covering schema reloads, validation failures, catalog updates, query cancellations, cache invalidations, and purges), defaulting to embedded **Turso** and upgradeable to **Postgres** for HA.
  - **SQL `request_id` Tagging:** Configurable policy attaches `/* rolap_request_id=<uuid> */` before backend execution while keeping UI-displayed compiled SQL clean or normalized.
  - **Control Plane Endpoints (`/server/*`, `/schema/*`, `/logs/*`, `/queries/*`, `/cache/*`):** Capability-advertised HTTP API behind auth/TLS (ADR-0011, ADR-0013).
- **Licensing (`rolap-license`):** Community tier ships the core engine, multi-catalog XMLA/Flight SQL, and DuckDB Lakehouse unrestricted; paid Enterprise tiers gate HA Postgres clustering, SSO/OIDC federation, compliance retention exports, and multi-tenant SLA pools via offline Ed25519 tokens.

### 3.9 `rolap-cli`
First-class CLI (`init`, `check-config`, `run`, `migrate`, `schema`, `cube`, `datasource`, `user`/`role`, `query`, `explain`, `logs`, `license`, `backup`, `doctor`) sharing core crates with `rolap-server`.

### 3.10 `rolap-desktop` — OlapAssist Studio
Tauri 2 desktop workbench (ADR-0006, ADR-0008): Vue 3 + Vite + Pinia + Tailwind 4 + TanStack Table + Monaco Editor + `VueFlow` (Visual Designer, ADR-0020).

- **Backend (`crates/rolap-desktop/src/`):** `config.rs` (multi-profile `OlapAssist.yaml`), `credentials.rs` (OS keychain, ADR-0014), `tls.rs` (SHA-256 pinning, ADR-0015), `connect.rs`, `fault.rs`, `xmla.rs`, `commands/` (XMLA, control plane, audit/event manager, cache stats, query cancel, BI `.odc`/`.pbids` generator).
- **Frontend (`crates/rolap-desktop/apps/desktop/src/`):**
  - **Dashboard (`Index.vue`)**: Live server version, active databases/catalogs, cache health, recent query telemetry, and quick links to Query / Designer / Logs.
  - **Schema & Visual Cube Designer (ADR-0020)**: Bidirectional `VueFlow` star/snowflake canvas + table introspector ↔ YAML Monaco editor with instant validate/publish + Excel `.odc` / Power BI `.pbids` export.
  - **Data Explorer & Query Console**: Drag/drop cube browser + pivot/filter builder generating live MDX, `EXPLAIN MDX` IR/SQL inspector, and virtualized Pivot Matrix / Table results grid.
  - **Centralized Audit & Logs (`Logs.vue` + `auditManager.ts`)**: Correlated `App Log`, `Server Log`, `Query Log`, and `System Events` views with `request_id` cross-filtering, in-flight query cancel, and retention cleanup.

## 4. Compatibility & Evolution Roadmap

1. **Level 1 — XMLA Protocol:** Standard SOAP `Discover`/`Execute`/Sessions (`[x]`).
2. **Level 2 — Multidimensional (Excel PivotTables):** Corpus-tested MDDataSet cellset parity (`[x]`).
3. **V2 Platform Core (P0–P2):** Centralized Log & Audit Manager, real L0–L3 cache, pooled connectors, Multi-Catalog Registry, Doris/StarRocks dialects, DuckDB v2 Lakehouse/Federation, Visual Cube Designer (`[ ] / [~]`).
4. **Level 3 & Flight SQL (Power BI Dual-Track, P3):** Arrow Flight SQL DirectQuery + `.pbids`/`.mez`, plus XMLA Tabular (`TMSCHEMA_*`/`ms-binxml`) + `rolap-dax` (`[ ]`).

## 5. Key risks

| Risk | Mitigation |
|---|---|
| MDX/DAX grammar scope creep | Corpus-driven grammar tested against golden XMLA/Flight responses |
| Cross-engine SQL semantic drift | Capability-gated SQL compiler + parity test suite across ClickHouse, Doris, StarRocks, and DuckDB |
| DuckDB cross-source federation OOM on huge tables | Push down filters/aggregations to Path A engine whenever possible; enforce governor spill/memory limits and streaming batches |
| Security bypass via calculated members or DirectQuery | Mandatory predicate injection in `rolap-ir` (ADR-0001) for every frontend (MDX, DAX, Flight SQL) |
| Stale cache after schema edit or lakehouse snapshot update | Explicit L0–L3 invalidation hooks on `/schema/reload` & catalog changes, plus short configurable TTLs |
| Multi-server / enterprise auth leakage | Credential redaction (`rolap-logging`), OS keychain storage, TLS pinning, and audit logging on every mutation |

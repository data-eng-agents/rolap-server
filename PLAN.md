# PLAN.md — Phase 3: ClickHouse execution (the MVP)

This is the actionable build plan for Phase 3 (`docs/ROADMAP.md`): the
full query path `MDX → OLAP IR → Relational IR → ClickHouse SQL → Arrow
→ Cellset → MDDataSet`, served over `/xmla` to a live Excel PivotTable,
with DuckDB as the second compiler target. For what "done" means, see
[`SPEC.md`](SPEC.md).

Read first: `AGENTS.md` (§0 environment; ADR-0005 consolidation),
`docs/ARCHITECTURE.md` §3.5–§3.8, `docs/SPEC.md` §2 (esp. 6–8, 10–12),
`docs/TESTING.md` §4 + "Phase 3 acceptance test",
`crates/rolap-test-harness/PLAN.md`.

## Current state (honest inventory, 2026-09-27)

| Piece | Status |
|-------|--------|
| `rolap-mdx` | Full v1 parser, 41 tests green |
| `rolap-ir` (OLAP) | Types + resolver + ADR-0001 injection, 25 tests green |
| `rolap-ir` (Relational) | Stub (`RelNode::{Join,Aggregate,Filter}` with `String` placeholders, `lower()` unimplemented) |
| `rolap-semantic` | Complete (Phase 1) |
| `rolap-sql` | Stub (`NotImplemented` error only) |
| `rolap-connector` | Trait + 4 config scaffolds; `execute` returns `NotImplemented` |
| `rolap-xmla` | Stub (`NotImplemented` error only) |
| `rolap-server` | Health stub + Turso open (needs C toolchain — CI-only build) |
| `rolap-governor` / `rolap-cache` | Stubs |
| `rolap-cli` | Command tree parses, all stubs |
| `test-workspace/` | Live env, 36 tests green (incl. 16 `mdx_ir`) |
| `crates/rolap-test-harness` | Runs vs live stack (ADR-0005); `compat_*` ignored, 6 goldens committed |

## Steps

### Step 3.0 — Deps + module setup

1. `rolap-sql/Cargo.toml`: `rolap-ir`, `rolap-semantic`, `rolap-connector` (path) + `thiserror`, `serde`.
2. `rolap-connector/Cargo.toml`: `clickhouse-arrow = "0.2"` (native ClickHouse), `adbc_core`/`adbc_driver_manager` (DuckDB; versions matching `test-workspace` — 0.22, not the spec's broken-on-Windows 0.21).
3. `rolap-xmla/Cargo.toml`: `axum`, `quick-xml`, `arrow`, `rolap-mdx`, `rolap-ir`, `rolap-semantic`, `rolap-sql`, `rolap-connector`, `tokio`, `tracing`.
4. `rolap-server`: no new deps (wires existing crates); `rolap-cli`:ditto.
5. `rolap-governor`: `tokio` (timeouts/cancellation) — already a dep? verify.
6. Module layout: `rolap-ir`: `rel.rs` (Relational IR) alongside `olap.rs`; `rolap-sql`: `lib.rs` + `clickhouse.rs` + `duckdb.rs` + `capabilities` re-export from connector; `rolap-xmla`: `lib.rs` + `discover.rs` + `execute.rs` + `cellset.rs` + `mddataset.rs` + `routes.rs`; `rolap-server`: `main.rs` + `pipeline.rs` (shared MDX→MDDataSet fn used by server AND `rolap explain`).

- **Exit criterion:** `cargo check --workspace` (minus turso-gated crates locally; full on CI) green with new deps.

### Step 3.1 — Relational IR + lowering (`rolap-ir`)

Replace the `String`-placeholder `RelNode` with real expression types:
`Rel { Scan, Join { left, right, keys }, Filter { predicate }, Aggregate { group_by, measures }, Project, Limit }` + `Expr` (column refs, literals, binary ops, aggregate calls) + `Sort` (for Order/TopCount).

`lower(olap: &OlapIr, model: &SemanticModel) -> Result<RelNode>`:
- `CubeScan` → `Scan` of fact table (grain comment carried for EXPLAIN).
- `MemberSet` → joins (fact ⋈ dims on `join` metadata) + filters (member equality on level columns) + grouping sets per axis.
- `TopK`/`Order` → `Sort` + `Limit`.
- `CalculatedMember` → expression over already-lowered measures (never sees base rows the security filter removed — ADR-0001 preserved structurally: `Filter` lowers outermost).
- Security `Filter` lowers to the outermost `Filter` node (predicate expression from `rbac::Predicate`).

- Test-first: unit tests lowering each seed IR shape (reuse `crates/rolap-ir/tests/resolve_seed.rs` snapshots as inputs).
- **Exit criterion:** every seed OLAP IR lowers without error; lowering snapshot tests committed.

### Step 3.2 — SQL compiler (`rolap-sql`)

`compile(rel: &RelNode, backend: &str, caps: &Capabilities) -> Result<String>`:
- ClickHouse: quoted identifiers, `uniqExact` iff `exact_distinct_count` else `uniq`, Date/Decimal literal formats, `LIMIT`/`ORDER BY` placement, JOIN syntax.
- DuckDB: standard SQL equivalents (`count(DISTINCT ...)`, double-quoted idents). Same `RelNode` in, dialect out — any divergence is a dialect rule, never a fork of the IR.
- `EXPLAIN` shape: compiled SQL + backend + capabilities used (consumed by `rolap explain` and the Management UI later).

- Test-first: `crates/rolap-test-harness/tests/sql_compiler.rs` placeholders become real assertions on `compile()` output (string contains, per backend). Plus `rolap-sql` unit tests per rule.
- **Exit criterion:** all 16 seed IRs compile for ClickHouse AND DuckDB; compiler tests green.

### Step 3.3 — Real connectors (`rolap-connector`)

- `ClickHouseConnector::execute`: native `clickhouse-arrow` client → `Vec<RecordBatch>`. Endpoint/user/db from config; `cancel` wired to client cancellation.
- `DuckDBConnector::execute`: ADBC (`duckdb_adbc_init` entrypoint, mutex-serialized like the harness — see `test-workspace/README.md`).
- Doris/StarRocks stay `NotImplemented` (Phase 4/post-v1).
- Tests: ignored live smokes (already exist) + unit tests with config validation.

- **Exit criterion:** ignored smokes verified manually once each against `test-workspace` cluster; unit green.

### Step 3.4 — Cellset + MDDataSet (`rolap-xmla`)

- `cellset.rs`: Arrow `RecordBatch`es + resolved axes → cellset (axis tuples × cell ordinals, `NON EMPTY` respected — empty cells omitted exactly as eMondrian emits).
- `mddataset.rs`: cellset → XMLA `MDDataSet` XML (axes, slicer, cell data with `FmtValue`/`Value` typing). Golden-tested against `test-workspace` eMondrian snapshots — byte-shape compatibility where Excel is picky (tuple ordering, ordinal layout).
- `discover.rs`: `MDSCHEMA_CUBES`/`MEASURES`/`DIMENSIONS`/`HIERARCHIES`/`LEVELS`/`MEMBERS` from `SemanticModel`.
- `execute.rs`: MDX statement → full pipeline (parse/resolve/lower/compile/execute/cellset/encode).
- `routes.rs`: axum `POST /xmla` SOAP dispatch (Discover vs Execute), fault mapping (incl. `Unauthorized` → credential prompt shape).

- Test-first: unit tests with fixture Arrow batches → expected MDDataSet XML (insta snapshots).
- **Exit criterion:** `cargo test -p rolap-xmla` green.

### Step 3.5 — Server wiring + `rolap explain`/`query`

- `rolap-server/pipeline.rs`: `run_mdx(mdx, role, model, backend) -> MDDataSet` — the single function the route, CLI, and tests share.
- `main.rs`: `/xmla` route + existing `/healthz`; model loaded from YAML path (env/flag); backend selection (ClickHouse default, DuckDB flag).
- `rolap-cli`: `explain <mdx>` (print compiled SQL without executing — SPEC §2.12), `query <mdx>` (run, print cell table). Other commands stay stubs.
- Minimal governor enforcement (ARCHITECTURE risk table: ships in v1): max execution time (tokio timeout around execute), max crossjoin cardinality (checked during lowering/materialization), cancellation token plumbed through `execute`/`cancel`. Resource pools → Phase 5.
- Cache: L0 process-local schema cache only (Phase 3 scope; L1 members iff free, else Phase 5 — record the call in code).

- **Exit criterion:** `cargo run -p rolap-server` serves `/xmla`; `rolap explain` prints SQL for a seed query; governor caps demonstrably trip on an adversarial crossjoin (test).

### Step 3.6 — `compat_*` un-ignoring + DuckDB corpus run

- In `crates/rolap-test-harness/tests/xmla_compat.rs`, remove `#[ignore]` case by case as each MDX shape passes against `rolap-server` (per `How-To-Test.md` §4 — never un-ignore en masse).
- Same 16 seed queries compile + execute against DuckDB (corpus-driven backend-agnosticism proof): extend the harness with a DuckDB-target run reusing goldens where values coincide, structural assertions where fixtures differ (FoodMart vs synthetic DuckDB data — cf. `docs/TESTING.md` §3).
- **Exit criterion:** every un-ignored `compat_*` passes; DuckDB run documented per case.

### Step 3.7 — Excel end-to-end (the demo)

- Point Excel at `http://localhost:8080/xmla` (rolap-server, NOT eMondrian): browse fields, build PivotTable (Year/Quarter × measures), verify values vs ClickHouse aggregates.
- Extend `test-workspace/scripts/refresh-excel.ps1` (or a `refresh-excel-rolap.ps1` variant) to build the workbook against rolap-server; verification compares pivot totals to ClickHouse ground truth (same PASS/FAIL pattern).
- Capture the Excel-generated MDX for at least one interaction back into the corpus (Phase 0 debt payment — real client traffic, not hand-authored).

- **Exit criterion:** TESTING.md acceptance test green + a human-built PivotTable against rolap-server showing correct numbers (screenshot or recorded values in the commit message).

## Explicitly not in this phase

- Doris connector (Phase 4), StarRocks (post-v1).
- Power BI/DAX/Tabular (Phase 6). Full MDX surface beyond v1 grammar.
- L2/L3 caches, resource pools, HA/SSO/audit sinks, Management UI, TMSL, write ops (Phase 5).
- `tests/compat_corpus/` mitmproxy captures beyond Step 3.7's Excel session (ongoing Phase 0 track).

## Ordering risks

- **Cellset ordinal bugs** — the #1 Excel-compat killer. Every ordinal/layout decision gets a golden test against eMondrian snapshots before Excel ever opens.
- **Capability drift** — any new `Capabilities` flag needs both dialect rules + a compiler test the same day.
- **Security regression** — every `compat_*` un-ignore re-runs the RegionalManager case; the root-`Filter` assertion from Phase 2 stays in the pipeline tests.
- **Scope pull toward server polish** (auth, UI, packaging) — v1 needs Basic Auth only; everything else is Phase 5. Say no.
- **Turbo-tax of turso** — server/audit builds need C toolchain; local Windows dev uses `--exclude` baselines, CI is the full-workspace gate (established Phase 1).

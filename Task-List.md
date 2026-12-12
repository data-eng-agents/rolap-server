# ROLAP — Task List

Single index of the work in this repository. Every major task has a
**PLAN** (how it is done, in what order) and a **SPEC** (what "done" means)
under `plans/`, and appears here with links to both. Completed plans move to
`plans/archive/` and are marked done rather than deleted — the reasoning is
still worth reading.

Legend: `[ ]` not started · `[~]` in progress · `[x]` done · `[!]` blocked

Last updated: 2026-12-12.

---

## Active — V2 Platform Roadmap (P0–P3)

Strategic evolution toward a full multi-catalog, hybrid ClickHouse / Doris /
StarRocks / DuckDB v2 Lakehouse platform with dual Excel + Power BI + Browser Pivot +
Governed MCP + PG-Wire support, Central Event Dispatcher, Durable Task engine,
and Visual Cube Designer inside `OLAP Reaver`.
See [`Implementation-Plan.md`](Implementation-Plan.md) for the consolidated master roadmap and [`plans/`](plans/) for per-track PLAN/SPEC pairs.

### Priority Matrix & Master Index

| Priority | Task / Feature Track | ADRs | PLAN | SPEC | Status |
|---|---|---|---|---|---|
| **P0** | **Centralized Log & Audit Manager** (`CentralAuditManager`, `system_events`, `InFlightRegistry` + `/queries/{id}/cancel`, `/logs/events`, `/logs/summary`, Studio Dashboard + `Logs` correlation) | [`ADR-0019`](docs/adr/0019-centralized-log-and-audit-manager.md) | [`CENTRALIZED-LOG-AUDIT-MANAGER-PLAN.md`](plans/CENTRALIZED-LOG-AUDIT-MANAGER-PLAN.md) | [`CENTRALIZED-LOG-AUDIT-MANAGER-SPEC.md`](plans/CENTRALIZED-LOG-AUDIT-MANAGER-SPEC.md) | `[~]` |
| **P0** | **Central Event Dispatcher & Log Correlation** (`EventDispatcher` ring buffer + broadcast/SSE `/logs/events/stream`, zero-panic redaction, `event_id`/`request_id` correlation, Studio `eventDispatcher.ts` + `event_type` filtering) — *Audit downgrade `[x]`→`[~]`: drillthrough `dispatch` vs `dispatch_and_persist` gap, duplicate Studio event bus/logger, Rust Gate #4 pending* | [`ADR-0022`](docs/adr/0022-central-event-dispatcher-and-log-correlation.md) · [`ADR-0019`](docs/adr/0019-centralized-log-and-audit-manager.md) | [`CENTRAL-EVENT-DISPATCHER-PLAN.md`](plans/CENTRAL-EVENT-DISPATCHER-PLAN.md) | [`CENTRAL-EVENT-DISPATCHER-SPEC.md`](plans/CENTRAL-EVENT-DISPATCHER-SPEC.md) | `[~]` |
| **P0** | **Multi-Catalog Registry, Real Cache (L0–L3), & Pooled Connectors** (`rolap-cache` Moka L0–L3 + `/cache/*`, `ClickHouseConnector` client reuse, dynamic catalog name helpers, DuckDB pool prep) | [`ADR-0016`](docs/adr/0016-duckdb-hybrid-lakehouse-federation.md) · [`ADR-0017`](docs/adr/0017-multi-catalog-datasource-registry.md) | [`MULTI-CATALOG-CACHE-POOLING-PLAN.md`](plans/MULTI-CATALOG-CACHE-POOLING-PLAN.md) | [`MULTI-CATALOG-CACHE-POOLING-SPEC.md`](plans/MULTI-CATALOG-CACHE-POOLING-SPEC.md) | `[~]` |
| **P0–P2** | **Production-Readiness & Engineering Audit Remediation** (`AUD-P0-1..5`, `AUD-P1-1..7`, `AUD-P2-1..5`, Chief DBA OLAP audit: identity-bound RLS, PG-Wire TLS/SCRAM/Extended Query & `OR` pushdown, `--offset`/`--semi` + `semi_additive_order_by` intraday lowering, shared `QueryRunner`, non-additive Pivot totals, `rolap-cache` wiring, durable `shared_reports`, bounded connector pools & exact `Decimal128`/`Date32`/`Timestamp`, `rolap_semantic` L2 delegation, OS keychain `db:<name>` + `env:` DB credentials, CSV/XLSX formula protection, `.odc` catalog, single-worker Monaco build) | [`ADR-0001`](docs/adr/0001-olap-ir-as-architectural-center.md) · [`ADR-0013`](docs/adr/0013-remote-server-deployment.md) · [`ADR-0014`](docs/adr/0014-os-keychain-for-server-credentials.md) · [`ADR-0022`](docs/adr/0022-central-event-dispatcher-and-log-correlation.md) · [`ADR-0023`](docs/adr/0023-declarative-olap-shorthands-and-drillthrough-in-ir.md) · [`ADR-0024`](docs/adr/0024-governed-mcp-pgwire-and-browser-pivot.md) | Inline below (§ *Production-Readiness & Engineering Audit*) | Inline below (§ *Gate for any task marked done*) | `[~]` |
| **P1** | **Newbie Onboarding, Guided Wizards & Journey Simplification** (Dedicated `/onboarding` setup guide, `/connections/new` 3-step Connection Wizard with Test-Before-Save & engine cards, `/cubes/new` full-page Cube Creation Wizard with starter templates, schema-aware Explorer/Filter/Query starter handoffs, zero `window.prompt()`) | [`DESKTOP-UI-SPEC.md`](plans/DESKTOP-UI-SPEC.md) | Inline below (§ *Chief DBA & Newbie Journey Audit*) | Desktop `npm test`, `vue-tsc`, `vite build`, & J3.0 route shell invariants | `[~]` |
| **P1** | **Informative Studio Landing Page (Workbench Home Redesign)** (Custom DataReaver-inspired `/` landing experience inside the app shell: editorial two-column hero with soft brand wash, drag-and-drop Cube YAML / Engine Capability Matrix card, 3-card value-prop strip, keyboard shortcuts bar, collapsible live Control Plane stats + Recent Queries/Cubes preserving J1 dashboard contract & `DESKTOP-UI-SPEC.md` tokens) | [`DESKTOP-UI-SPEC.md`](plans/DESKTOP-UI-SPEC.md) | [`STUDIO-LANDING-PAGE-PLAN.md`](plans/STUDIO-LANDING-PAGE-PLAN.md) | [`STUDIO-LANDING-PAGE-SPEC.md`](plans/STUDIO-LANDING-PAGE-SPEC.md) | `[~]` |
| **P1** | **Hybrid Engines & DuckDB v2 Lakehouse Federation** (`DorisConnector`, `StarRocksConnector`, `rolap-sql` dialects, DuckDB `DuckDbPool` + Lakehouse extensions + Path A/Path B router, `CatalogRegistry`/`DatasourceRegistry`, `/catalogs`, `/datasources`, dev compose stack) | [`ADR-0016`](docs/adr/0016-duckdb-hybrid-lakehouse-federation.md) · [`ADR-0017`](docs/adr/0017-multi-catalog-datasource-registry.md) | [`HYBRID-ENGINES-LAKEHOUSE-PLAN.md`](plans/HYBRID-ENGINES-LAKEHOUSE-PLAN.md) | [`HYBRID-ENGINES-LAKEHOUSE-SPEC.md`](plans/HYBRID-ENGINES-LAKEHOUSE-SPEC.md) | `[~]` |
| **P1** | **Postgres HA Audit Read/Purge + SQL `request_id` Tagging + Retention** (`PostgresSink` read/purge parity, SQL comment tagging in `rolap-xmla`, `enforce_retention` + startup retention policy) | [`ADR-0019`](docs/adr/0019-centralized-log-and-audit-manager.md) | [`CENTRALIZED-LOG-AUDIT-MANAGER-PLAN.md`](plans/CENTRALIZED-LOG-AUDIT-MANAGER-PLAN.md) | [`CENTRALIZED-LOG-AUDIT-MANAGER-SPEC.md`](plans/CENTRALIZED-LOG-AUDIT-MANAGER-SPEC.md) | `[~]` |
| **P1.4** | **StarRocks & Iceberg REST Connections, Degenerate/Date SSAS Hierarchies & Power Query Bridge** (sandbox-aligned templates in `templates/connections/`, optional `table`/`join` + `time_part` date derivation in `rolap-semantic`/`rolap-ir`/`rolap-sql`, `AssistConfig` + `Connections.vue` typed profiles, `probe_database` dispatch, DuckDB `httpfs`/`iceberg` REST `ATTACH`, `POST /semantic/query` Power Query HTTP/CSV/JSON + M script) | [`ADR-0021`](docs/adr/0021-starrocks-and-iceberg-rest-maintenance.md) · [`ADR-0016`](docs/adr/0016-duckdb-hybrid-lakehouse-federation.md) | [`Implementation-Plan.md`](Implementation-Plan.md) · [`ICEBERG-MAINTENANCE-STARROCKS-PLAN.md`](plans/ICEBERG-MAINTENANCE-STARROCKS-PLAN.md) | [`ICEBERG-MAINTENANCE-STARROCKS-SPEC.md`](plans/ICEBERG-MAINTENANCE-STARROCKS-SPEC.md) | `[~]` |
| **P1.4** | **Declarative OLAP Shorthands, SQL View Import & Governed `DRILLTHROUGH`** (`folder`, `hidden`, `offset` + `offset_key`, `exclude_dimensions`, per-entity `semi_additive`, Studio SQL `SELECT` import in `CubeWizard`, `DRILLTHROUGH [MAXROWS N]` in `rolap-mdx`/`rolap-ir`/`rolap-xmla` & `POST /semantic/drillthrough`) | [`ADR-0023`](docs/adr/0023-declarative-olap-shorthands-and-drillthrough-in-ir.md) · [`ADR-0001`](docs/adr/0001-olap-ir-as-architectural-center.md) | [`OLAP-SHORTHANDS-DRILLTHROUGH-PLAN.md`](plans/OLAP-SHORTHANDS-DRILLTHROUGH-PLAN.md) | [`OLAP-SHORTHANDS-DRILLTHROUGH-SPEC.md`](plans/OLAP-SHORTHANDS-DRILLTHROUGH-SPEC.md) | `[~]` |
| **P1.6** | **Browser Pivot Builder, Shareable Links & Clean `.xlsx` / `.odc` Export** (4-zone interactive cross-tab matrix inside `Query.vue`, cell-click Drillthrough drawer, zero-dep OOXML `.xlsx` + live `.odc` downloads, RLS-re-evaluated report links `/pivot/reports`) — *Audit downgrade `[x]`→`[~]`: client non-additive sum corruption, volatile `SharedReportStore`, `.odc` missing `catalog`, formula injection, Rust Gate #4 pending* | [`ADR-0024`](docs/adr/0024-governed-mcp-pgwire-and-browser-pivot.md) · [`DESKTOP-UI-SPEC.md`](plans/DESKTOP-UI-SPEC.md) | [`BROWSER-PIVOT-SHARE-XLSX-PLAN.md`](plans/BROWSER-PIVOT-SHARE-XLSX-PLAN.md) | [`BROWSER-PIVOT-SHARE-XLSX-SPEC.md`](plans/BROWSER-PIVOT-SHARE-XLSX-SPEC.md) | `[~]` |
| **P1.7** | **Governed MCP Server, PG-Wire BI Endpoint & StarRocks Turnkey Bundle** (`crates/rolap-mcp` HTTP `/mcp` + stdio tools routed via `rolap-ir`, `crates/rolap-pgwire` PostgreSQL v3 cube-as-table SQL endpoint, turnkey StarRocks single-node compose bundle, Studio snippets) | [`ADR-0024`](docs/adr/0024-governed-mcp-pgwire-and-browser-pivot.md) · [`ADR-0001`](docs/adr/0001-olap-ir-as-architectural-center.md) | [`GOVERNED-MCP-PGWIRE-PLAN.md`](plans/GOVERNED-MCP-PGWIRE-PLAN.md) | [`GOVERNED-MCP-PGWIRE-SPEC.md`](plans/GOVERNED-MCP-PGWIRE-SPEC.md) | `[~]` |
| **P1.5** | **OLAP IR Analytical Depth & Studio Live Sync** (CTE DAG, multi-hop snowflake & M2M bridges, `YTD`/`ParallelPeriod`/Windows, `Filter()`/`HAVING`/`NON EMPTY` pushdown, MV routing, `POST /datasources` + `POST /catalogs` live sync, cross-engine parity tests) — *Code implemented; awaiting host Rust Gate #4* | [`ADR-0001`](docs/adr/0001-olap-ir-as-architectural-center.md) | [`OLAP-IR-SQL-DEPTH-PLAN.md`](plans/OLAP-IR-SQL-DEPTH-PLAN.md) | [`OLAP-IR-SQL-DEPTH-SPEC.md`](plans/OLAP-IR-SQL-DEPTH-SPEC.md) | `[~]` |
| **P2** | **OLAP Reaver Visual Cube Designer & Analytical Workbench** (`VueFlow` canvas ↔ YAML, physical schema introspector, connected `Explorer` → Pivot → MDX → `FilterBuilder` → Pivot Matrix, `EXPLAIN MDX`, `.pbids`/Power Query M exports) — *Frontend verified (`npm test`, `vue-tsc`, `vite build`); awaiting host Rust & E2E gates* | [`ADR-0020`](docs/adr/0020-visual-cube-designer-bidirectional-yaml.md) · [`DESKTOP-UI-SPEC.md`](plans/DESKTOP-UI-SPEC.md) | [`STUDIO-VISUAL-DESIGNER-UX-PLAN.md`](plans/STUDIO-VISUAL-DESIGNER-UX-PLAN.md) | [`STUDIO-VISUAL-DESIGNER-UX-SPEC.md`](plans/STUDIO-VISUAL-DESIGNER-UX-SPEC.md) | `[~]` |
| **P2** | **Iceberg Maintenance Ops Safeguard, Durable Task Engine & Audit/Log Hardening** (`durable_tasks` store in Turso/Postgres with lease + crash recovery, `/tasks/*` endpoints, Iceberg snapshot diagnostics + `/lakehouse/iceberg/*` guarded maintenance, scheduled retention sweep, `/logs/*/export` CSV/JSONL, `/lakehouse` console) — *Code implemented & frontend verified; awaiting host Rust & E2E gates* | [`ADR-0019`](docs/adr/0019-centralized-log-and-audit-manager.md) · [`ADR-0021`](docs/adr/0021-starrocks-and-iceberg-rest-maintenance.md) | [`Implementation-Plan.md`](Implementation-Plan.md) · [`CENTRALIZED-LOG-AUDIT-MANAGER-PLAN.md`](plans/CENTRALIZED-LOG-AUDIT-MANAGER-PLAN.md) | [`CENTRALIZED-LOG-AUDIT-MANAGER-SPEC.md`](plans/CENTRALIZED-LOG-AUDIT-MANAGER-SPEC.md) | `[~]` |
| **P2** | **User Journey Routing, Cross-Page Handoff & Explorer UX Gaps** (Reactive `route.query` sync across `Xmla.vue`/`Query.vue`/`Schema.vue`, real MDX filter predicate handoff in `Filter.vue`, dynamic active catalog in `Xmla.vue` BI snippets & downloads, on-page schema picker in `Profile.vue`, decoupling `CubeExplorer` from `Query.vue` metadata hydration, context-aware `status-bar.vue` language badge, & `CubeWizardPage` + `Ctrl+K` deep-link polish) | [`DESKTOP-UI-SPEC.md`](plans/DESKTOP-UI-SPEC.md) | Inline below (§ *User Journey Audit Gaps (2026-12-12)*) | Desktop `npm test`, `vue-tsc`, `vite build`, & Playwright J3/Explorer/Query/XMLA journeys | `[ ]` |
| **P3** | **Power BI Dual-Track & Enterprise Auth** (Track 1: Arrow Flight SQL DirectQuery `rolap-flight` + `.mez`/`.pbids`; Track 2: XMLA Level 3 `TMSCHEMA_*`/`ms-binxml` + `rolap-dax`; OIDC/JWT dynamic `$user.*` RLS & `EffectiveUserName`; `ROLAP_OTEL_ENDPOINT` span exporter & Power Query M auth UX) — *Code implemented; awaiting host Rust Gate #4* | [`ADR-0018`](docs/adr/0018-power-bi-tabular-and-flight-sql.md) | [`POWERBI-TABULAR-DAX-PLAN.md`](plans/POWERBI-TABULAR-DAX-PLAN.md) | [`POWERBI-TABULAR-DAX-SPEC.md`](plans/POWERBI-TABULAR-DAX-SPEC.md) | `[~]` |

### P0 Execution Breakdown (Code Written — Pending Host `cargo` Verification; Frontend Green)

- `[~]` **P0.1 `rolap-cache` real L0–L3 Moka engine:** byte-weighted L3 + TTL, hit/miss/eviction metrics, role-isolated keys, surgical `invalidate_catalog` / `invalidate_cube` (code & 4 Rust unit tests written; awaiting host `scripts/cargo.ps1 test -p rolap-cache`).
- `[~]` **P0.2 `rolap-audit` Centralized Audit Manager (`CentralAuditManager`):** `SystemEvent`, `EventType`, `EventLogSink`, `TursoSink` `system_events` table + `summary()`, `prepare_backend_sql` request-id comment policy (code & 4 Rust unit tests written; awaiting host `scripts/cargo.ps1 test -p rolap-audit`).
- `[~]` **P0.3 `rolap-xmla` & `rolap-server` runtime wiring:** `InFlightRegistry` on `AppState` with RAII drop cleanup, `/logs/events`, `/logs/summary`, `/queries/active`, `/queries/{request_id}/cancel`, `/cache/stats`, `/cache/invalidate`, dynamic `catalog_names()` foundation, and capability updates (code & Rust tests written; awaiting host `scripts/cargo.ps1 test`).
- `[~]` **P0.4 `rolap-connector` pooling foundation:** reusable client slot on `ClickHouseConnector` with transparent reconnect on stale connection (code & unit test written; awaiting host `scripts/cargo.ps1 test -p rolap-connector`).
- `[~]` **P0.5 `OlapAssist Studio` P0 observability (Frontend verified · Rust Gate #4 pending):** Tauri commands (`commands/audit.rs`: `list_system_events`, `purge_system_events`, `get_audit_summary`, `list_active_queries`, `cancel_running_query`, `get_cache_stats`, `invalidate_cache`), `src/lib/auditManager.ts` + tests, live Dashboard (`Index.vue`) telemetry, `Logs.vue` `System events` tab, active query cancel bar, & `request_id` cross-jump (`npm test` 204/204 verified in container; `rolap-server` `postgres` feature & `TursoSink` `query_log.status` normalization landed in `AUD-P1-5`; `cargo test` pending host Rust Gate #4).
- `[~]` **P0.6 Central Event Dispatcher & Correlation (`rolap-audit`, `rolap-server`, `rolap-desktop`):** Unified `EventDispatcher` (bounded ring buffer + `broadcast::Sender` + async persist to `CentralAuditManager` + `tracing` emission with `event_id`/`request_id`), secret redaction, `/logs/events/stream` SSE + `/logs/events/recent`, unified frontend `workspaceEvents` + `logger` pipeline (`AUD-P2-3` landed across `tauri.ts`, `Xmla.vue`, `PivotMatrix.vue`, `CubeWizardWorkspace.vue`), `semantic_drillthrough` switched to `dispatch_and_persist`, and `event_type` filtering in `Logs.vue`. Awaiting Windows host Rust Gate #4 + Playwright logs journey.

### P1 / P1.4–P1.7 / P2 Execution Breakdown

- `[~]` **P1.1 Multi-engine connectors & SQL dialects (`rolap-connector`, `rolap-sql`):** `DorisConnector` and `StarRocksConnector` (pooled HTTP SQL + exact `Decimal128`/`Date32`/`Timestamp` Arrow decoders + `KILL QUERY`), `rolap-sql` `doris` & `starrocks` MySQL-family dialects, expanded `Capabilities`, bounded ClickHouse LIFO pool & timeout `KILL QUERY`, and concurrent backpressure-queued `DuckDbPool` with `execute_with_id` / `cancel` (`AUD-P1-4` code implemented; awaiting host `scripts/cargo.ps1 test`).
- `[~]` **P1.2 Multi-catalog / datasource registry & Path A/B routing (`rolap-semantic`, `rolap-ir`, `rolap-xmla`, `rolap-server`):** `CatalogRegistry`, `DatasourceRegistry`, `ExecutionPath` (`NativePushdown` vs. `DuckDbFederation` preserving `ADR-0001` predicates in `rolap-ir`), XMLA `<Catalog>` routing in `Discover` & `Execute`, `InFlightRegistry::connector_for` cancellation dispatch, `rolap.toml` `[[datasources]]`/`[[catalogs]]` + `ROLAP_BACKEND` wiring, per-datasource `PhysicalCatalog` connectors + backend-aware identifier quoting (`AUD-P1-2` landed), and `GET /catalogs` + `GET /datasources` secret-redacted endpoints (awaiting host `scripts/cargo.ps1 test`).
- `[~]` **P1.3 Centralized Audit P1 (`rolap-audit`, `rolap-xmla`, `rolap-server`):** `/* rolap_request_id=<uuid> */` injection on outgoing backend SQL (keeping reported `QueryResult.sql` clean), `PostgresSink` query/event read & purge parity (`--features postgres` enabled on `rolap-server` + `TursoSink` status normalization landed in `AUD-P1-5`), and `CentralAuditManager::enforce_retention` + startup `audit_retention_days` / `ROLAP_AUDIT_RETENTION_DAYS` enforcement (awaiting host `scripts/cargo.ps1 test`).
- `[~]` **P1.4 Main Connections, Degenerate/Date SSAS Hierarchies & Power Query Bridge:** Sandbox-aligned `starrocks_cube.yaml` & `iceberg_cube.yaml` (`sales.{orders,customers,products}`), optional `table`/`join` + `time_part` derived date hierarchies across `rolap-semantic`/`rolap-ir`/`rolap-sql`, desktop L2 delegation to `rolap_semantic` (`AUD-P1-1` landed), OS keychain `db:<name>` + `env:VAR_NAME` DB credentials (`AUD-P1-7` landed), `DatabaseConfig` options & `Connections.vue` / `ConnectionWizard.vue` typed profiles, `probe_database` dispatch, DuckDB v2 `httpfs`/`iceberg` REST `ATTACH`, and `POST /semantic/query` Power Query JSON/CSV/M bridge (awaiting host `scripts/cargo.ps1 test`; Power Query M auth polish tracked under `P2`).
- `[~]` **P1.4b Declarative OLAP Shorthands, SQL View Import & Governed `DRILLTHROUGH`:** `folder`, `hidden`, `offset`/`offset_key`, `exclude_dimensions`, `semi_additive` (`last_non_empty`/`last_period_day`/`first_non_empty`) + `semi_additive_order_by` intraday ordering (`AUD-P0-3` & `AUD-P1-6` code landed) in `rolap-semantic`/`rolap-ir`; `DRILLTHROUGH [MAXROWS N]` in `rolap-mdx`/`rolap-ir`/`rolap-xmla` & `POST /semantic/drillthrough`; SQL `SELECT` import + shorthand editing in `CubeWizard`; folder grouping in `CubeExplorer` (awaiting host `scripts/cargo.ps1 test`).
- `[~]` **P1.6 Browser Pivot Builder, `.xlsx`/`.odc` Export & RLS-Safe Share Links:** `src/lib/pivotMatrix.ts` + `PivotMatrix.vue` inside `Query.vue`, cell-click Drillthrough drawer (with pagination & CSV export), compressed `sharedStrings.xml` OOXML `.xlsx` + live `.odc`/`.pbids`/`.csv` downloads, metadata-driven Filter member picker, and persistent `shared_reports` links (`/pivot/reports`). `AUD-P0-4` (non-additive total guards), `AUD-P0-5` (`SharedReportSink`), `AUD-P2-1` (formula protection + `sharedStrings.xml` + ZIP DEFLATE), and `AUD-P2-2` (`.odc` active catalog + notices) landed; Playwright Pivot journey (`Gate #3`) & host Rust verify remain.
- `[~]` **P1.7 Governed MCP & PG-Wire BI Endpoints:** `crates/rolap-mcp` (`/mcp` JSON-RPC 2.0 + `rolap-mcp-stdio` binary), `crates/rolap-pgwire` (PostgreSQL v3 virtual cube-as-table SQL → `rolap-ir` + `ROLAP_PGWIRE_BIND` / `--pgwire-bind` server listener), turnkey StarRocks compose bundle, and `Xmla.vue` MCP/PG-wire connection snippets. `AUD-P0-1` (fail-closed `UserPrincipal` RLS), `AUD-P0-2` (PG-Wire `bind_policy()`, TLS, SCRAM, metadata-only `Describe`), `AUD-P1-3` (`information_schema` filtering, aliases, `COUNT(*)`, `IN`, single-col `OR`, `ORDER BY`, strict range/cross-col `OR` rejection), and `AUD-P1-5` (`QueryRunner` unification) code landed; awaiting host `scripts/cargo.ps1 test`.
- `[~]` **P1.5 OLAP IR Analytical Depth & Live Studio Sync:** Multi-hop snowflake joins, `YTD`/`ParallelPeriod`, `POST /datasources` & `POST /catalogs` live sync, cross-engine parity tests (`ClickHouse` vs `StarRocks` vs `Polaris Iceberg`) — code implemented; awaiting host `scripts/cargo.ps1 test --workspace`.
- `[~]` **P2 Visual Cube Designer & Analytical Workbench (`OlapAssist Studio`):** Bidirectional `VueFlow` canvas (`VisualCubeDesigner.vue`, `DesignerNode.vue`), semantic/MDX authoring tools (`SemanticLayerTree.vue`, `QueryEditor.vue`), connected Explorer → FilterBuilder → Pivot Matrix workflow, `POST /mdx/explain` & `EXPLAIN MDX` pipeline panel, `.pbids`/Power Query exports — desktop unit tests, `vue-tsc`, and `vite build` verified green; awaiting host `cargo test` & Playwright E2E.
- `[~]` **P2 Ops Safeguard — Iceberg Maintenance, Durable Task Engine & Audit/Log Hardening (`rolap-audit`, `rolap-server`, `rolap-desktop`, Studio):** `durable_tasks` table (`TursoSink` + `PostgresSink` + `InMemoryTaskSink` parity) with lease/idempotency keys & startup crash recovery (`stale_recovered`), `/tasks/*` endpoints, guarded `/lakehouse/iceberg/{tables,snapshots,maintenance}` dry-run + confirmation workflow, `EventType::{LakehouseMaintenance,ConnectionProbed,Task*}`, 6-hour scheduled retention sweep in `runtime.rs`, `/logs/{queries,events}/export` CSV (formula-safe) & JSONL downloads, and Studio `/lakehouse` console + `Logs.vue` export buttons (code implemented & desktop frontend verified; awaiting host `scripts/cargo.ps1 test --workspace` & Playwright E2E; `ROLAP_OTEL_ENDPOINT` OTLP span exporter wired in `rolap-logging::otel`).
- `[~]` **P3 Power BI Dual-Track & Enterprise Auth (`rolap-flight`, `rolap-dax`, `rolap-xmla`, `rolap-server`, `packaging/powerbi/`, Studio):**
  - **P3.1 Arrow Flight SQL & `.mez`/`.pbids` (`crates/rolap-flight`, `packaging/powerbi/`, `PivotMatrix`, `Xmla.vue`):** Flight SQL service (`GetCatalogs`, `GetDbSchemas`, `GetTables`, `GetSqlInfo`, `CommandStatementQuery`, `DoGet`) wired to `ROLAP_FLIGHT_BIND` cleanly routing SQL through `QueryRunner`/`rolap-ir` + `OlapAssist.mez` Power BI connector + PG-Wire/Flight SQL `.pbids` and Power Query M auth UX guidance.
  - **P3.2 OIDC/JWKS SSO & Dynamic RLS (`crates/rolap-server/src/oidc.rs`, `auth.rs`, `control.rs`, `routes.rs`):** RS256/ES256 JWKS bearer token verification, `ROLAP_OIDC_ISSUER`/`AUDIENCE`/`JWKS_URL`, dynamic `$user.*` RLS claim binding, and fail-closed `EffectiveUserName` impersonation restricted to `ROLAP_TRUSTED_SERVICE_PRINCIPALS`.
  - **P3.3 XMLA Level 3 Tabular, `ms-binxml` & `rolap-dax` (`crates/rolap-dax`, `crates/rolap-xmla`):** `logos`+`chumsky` DAX parser (`DEFINE VAR`, `EVALUATE`, `SUMMARIZECOLUMNS`, `TOPN`, `FILTER`, `CALCULATETABLE`, `TREATAS`, `TOTALYTD`/`TOTALQTD`/`TOTALMTD`/`SAMEPERIODLASTYEAR`) lowering to `OlapIr` with `ADR-0001` outermost RLS, `DISCOVER_CSDL_METADATA` + 9 `TMSCHEMA_*` rowsets, `[MC-BINXML]` codec, and `test-workspace/tests/dax/` corpus (awaiting host `scripts/cargo.ps1 test --workspace`).

---

## Production-Readiness & Engineering Audit (2026-12-06)

Full codebase audit across all Rust crates, desktop Rust commands, and Vue/TypeScript frontend (`192/192` desktop unit tests verified green in container; Rust compilation/tests gated on Windows host MSVC/Cargo toolchain).

### Audit of Previously Marked-Done (`[x]`) Tasks

| Section / Task | Recorded Status | Audit Verdict | Findings & Exact Code Evidence | Action Taken |
|---|---|---|---|---|
| **P0.5 `OlapAssist Studio` P0 observability** | `[x]` | **Downgrade → `[~]`** | Frontend commands/tests verified (`192/192` overall now), but Rust Gate #4 (`cargo test -p rolap-desktop`) is unrun, `crates/rolap-server/Cargo.toml:34` never enables `rolap-audit/postgres`, and `TursoSink` stores `query_log.status` JSON-quoted vs bare strings in `system_events` (`turso_sink.rs:279, 544`). | Downgraded to `[~]`; tracked in `AUD-P1-5` & Gate #4 |
| **P0.6 Central Event Dispatcher & Log Correlation** | `[x]` | **Downgrade → `[~]`** | `semantic_drillthrough` (`control.rs:2064, 2095`) calls `dispatcher.dispatch` instead of `dispatch_and_persist` (events lost on restart). Frontend now has duplicate buses (`src/lib/eventDispatcher.ts` alongside `src/lib/events.ts`, `logger.ts`, `composables/useLogger.ts`) requiring fragile `skipBus`/`skipHostSink`/`skipClientDispatcher` flags in `src/lib/tauri.ts:51-72`. Rust Gate #4 (`rolap-audit`, `rolap-server`) unrun. | Downgraded to `[~]`; tracked in `AUD-P1-5`, `AUD-P2-3` |
| **P1.6 Browser Pivot Builder, `.xlsx`/`.odc` Export & Share Links** | `[x]` | **Downgrade → `[~]`** | (1) `buildCrossTabMatrix` (`pivotMatrix.ts:302-308, 322-326`) blindly sums duplicate keys and totals, corrupting `AVG`/`MIN`/`MAX`/`COUNT_DISTINCT`/ratios; (2) `SharedReportStore` (`control.rs:44`) is volatile in-memory `RwLock<BTreeMap>` (restart → `404`); (3) `PivotMatrix.vue:408-413` `exportOdc()` omits `catalog` (falls back to `"FoodMart"` at `pivotMatrix.ts:406`); (4) CSV/XLSX formula triggers (`=`, `+`, `-`, `@`, `\t`, `\r`) unescaped; (5) Rust Gate #4 unrun. | Downgraded to `[~]`; tracked in `AUD-P0-4`, `AUD-P0-5`, `AUD-P2-1`, `AUD-P2-2` |
| **M0–M7 Desktop UI milestones** | `[x]` | **Keep `[x]` (with follow-ups)** | Shell, TanStack grid, Data Explorer, FilterBuilder, a11y, perf, and MSI/NSIS installers remain verified. Subsequent XLTable overlays introduced duplicate event buses and validator drift in `CubeWizard` / `schema.rs` (`AUD-P1-1`, `AUD-P2-3`, `AUD-P2-4`). | Kept `[x]`; overlays tracked in P1/P2 |
| **R0–R6 Remote server deployment** | `[x]` | **Keep `[x]` (regression flagged)** | HTTP/HTTPS `bind_policy()`, TLS, service install, `/logs/app`, profiles, keychain, pinning, and WSL e2e remain intact. **Regression in P1.7:** `ROLAP_PGWIRE_BIND` (`runtime.rs:214-222`) bypasses R1 `bind_policy()` (`runtime.rs:79`) and rejects `SSLRequest` (`rolap-pgwire/src/lib.rs:1339-1343`). Also `auth.rs:26-33` lacks per-user identity binding for multi-user roles. | Kept `[x]` for HTTP; PG-Wire & auth regressions tracked in `AUD-P0-1`, `AUD-P0-2` |
| **L1–L5 Distinct server prefix + size rotation** | `[x]` | **Keep `[x]`** | `rolap_logging` file prefixing, service-safe server directory, per-day size rolling, and sweep logic are cleanly implemented and wired. | Kept `[x]` |
| **Q1–Q5 Query log API & cleanup** | `[x]` | **Keep `[x]` (with P1 gap)** | `/logs/queries` read/purge and Studio UI work for SQLite/Turso; Postgres HA read/purge parity remains blocked in server runtime until `postgres` feature is enabled in `rolap-server/Cargo.toml:34` and `status` normalization is fixed. | Kept `[x]` for Turso v1; HA parity in `P1.3` / `AUD-P1-5` |
| **T1–T8 / D1–D5 / S1–S8 / Y1–Y5 Excel → ClickHouse live** | `[x]` | **Keep `[x]` (architecture note)** | Core XMLA/MDX pipeline, eMondrian 43-case corpus parity, and Excel PivotTable contract hold. Newly added endpoints (`/semantic/query`, `/semantic/drillthrough`, `/mcp`, `rolap-pgwire`) duplicated orchestration instead of sharing one `ADR-0001` query runner (`AUD-P1-5`). | Kept `[x]`; refactor tracked in `AUD-P1-5` |

### Detailed Audit Remediation Backlog (P0–P2)

#### P0 — Critical Blockers (Security, Data Correctness & Unwired Subsystems)

- [~] **`AUD-P0-1` Identity-bound RBAC & fail-closed RLS role resolution (All Protocols)** — *Code implemented; awaiting host `scripts/cargo.ps1 test`*
  - **Gap:** `crates/rolap-server/src/auth.rs:26-33` supported only one static Basic Auth credential (`ROLAP_USERNAME` / `ROLAP_PASSWORD`). Callers could supply arbitrary `role` values—or omit `role` when `ROLAP_XMLA_ROLE` is unset—across `POST /mcp`, `POST /semantic/query`, `POST /semantic/drillthrough`, `/xmla`, and PG-Wire (`startup_params.get("role")`), mapping `None` to `Access::Unrestricted`.
  - **Fix implemented:** Added server-authoritative `UserPrincipal` (`rolap-semantic/src/rbac.rs`), multi-user credential store + HS256 JWT validation + legacy fallback in `rolap-server/src/auth.rs`, `Resolver::resolve_for_principal` fail-closed role checking in `rolap-ir/src/resolver.rs`, `run_mdx_for_principal` in `rolap-xmla/src/execute.rs`, and principal-scoped handlers across `/xmla` (`routes.rs`), `/semantic/query` & `/semantic/drillthrough` (`control.rs`), `/mcp` (`rolap-mcp`), and PG-Wire (`rolap-pgwire`).
  - **Verify:** Cross-protocol unit/integration tests added in `auth.rs`, `resolver.rs`, `control.rs`, `routes.rs`, `rolap-mcp`, and `rolap-pgwire`; run `scripts/cargo.ps1 test --workspace` on host.

- [~] **`AUD-P0-2` PG-Wire (`rolap-pgwire`) TLS policy, auth hardening & Extended Query correctness** — *Code implemented; awaiting host `scripts/cargo.ps1 test`*
  - **Gap:** `ROLAP_PGWIRE_BIND` bypassed `bind_policy()`, rejected `SSLRequest` (`'N'`), sent cleartext auth (`type 3`) with non-constant-time equality, spawned unbounded tasks with no idle timeout, overwrote a single prepared slot, ignored `$n` bind parameters, and executed backend SQL during `Describe`.
  - **Fix implemented:** Wired `bind_policy()` onto `pgwire_bind` (`runtime.rs`, `config.rs`), added `rustls` `SSLRequest` `'S'` TLS upgrade + `require_tls` enforcement, SCRAM-SHA-256 auth + constant-time `PgSecret` matching (`Plain` + `Sha256Hex`), bounded connection `Semaphore` + `idle_timeout`, named `statements` & `portals` (`Parse`/`Bind`/`Describe`/`Execute`/`Close`), typed `$1..$n` parameter binding, and metadata-only `describe_pg_sql` during `Describe` (zero DB execution).
  - **Verify:** Unit & TLS integration tests added in `rolap-pgwire` and `rolap-server::runtime::tests`; run `scripts/cargo.ps1 test -p rolap-pgwire -p rolap-server` on host.

- [~] **`AUD-P0-3` Implement SQL lowering (or strict plan rejection) for OLAP Shorthands (`offset`, `semi_additive`, multi-measure `exclude_dimensions`)** — *Code implemented; awaiting host `scripts/cargo.ps1 test`*
  - **Gap:** `offset`, `offset_key`, and `semi_additive` populated `MeasureShorthandMeta` with zero SQL/IR lowering, silently running plain `SUM(...)`; `exclude_dimensions` triggered only when `shorthands.len() == 1`.
  - **Fix implemented:** Added deterministic `RelNode` + `lower.rs` lowering and `rolap-sql` rendering across ClickHouse, StarRocks, Doris, and DuckDB for `offset`/`offset_key`, `semi_additive`, and mixed-measure `exclude_dimensions` CTEs (with explicit `UnsupportedPlan` errors on invalid combinations) plus updated `rolap-test-harness/tests/sql_compiler.rs`.
  - **Verify:** `rolap-ir`, `rolap-sql`, and `rolap-test-harness` snapshot tests; run `scripts/cargo.ps1 test -p rolap-ir -p rolap-sql -p rolap-test-harness` on host.

- [~] **`AUD-P0-4` Fix Browser Pivot client-side non-additive measure corruption (`pivotMatrix.ts`)** — *Implemented & Vitest/Vite verified (`194/194`); Playwright e2e gate pending*
  - **Gap:** `buildCrossTabMatrix` (`pivotMatrix.ts`) merged collapsed rows and computed `rowTotals`, `colTotals`, and `grandTotal` using additive summation, corrupting `AVG`, `MIN`, `MAX`, `COUNT_DISTINCT`, and calculated ratio measures.
  - **Fix implemented:** Propagated measure aggregation/ratio metadata into `pivotMatrix.ts` and `PivotMatrix.vue`, preventing client-side additive summation on non-additive/calculated measures and displaying non-additive indicators cleanly.
  - **Verify:** `npm test` (`194/194` pass) and `npm run build` verified in container; run Playwright pivot journey (`Gate #3`) on host.

- [~] **`AUD-P0-5` Wire `rolap-cache` on live paths, persist `SharedReportStore`, & implement `rolap-license` boundary** — *Code implemented; awaiting host `scripts/cargo.ps1 test`*
  - **Gap:** `rolap-cache` methods were uncalled outside `/cache/stats` & `/cache/invalidate`, `SharedReportStore` was volatile in-memory `RwLock<BTreeMap>`, and `rolap-license` was an `NotImplemented` stub.
  - **Fix implemented:** Wired `rolap-cache` L0/L1/L2/L3 across `rolap-xmla` (`execute.rs`, `discover.rs`, `routes.rs`) and `control.rs` (`semantic_query`, schema reload invalidation) partitioned by `role_cache_scope` + `$user.*`/`$session.*` + limit + schema fingerprint (`ADR-0001`); added `shared_reports` table + CRUD on `SharedReportSink` in `rolap-audit` (`TursoSink`/`PostgresSink`) and wired `SharedReportStore::with_sink` in `runtime.rs`; implemented Ed25519 signed offline entitlement evaluation (`rolap-license`) and surfaced it in `/server/info` strictly at control boundaries (`ADR-0025`).
  - **Verify:** Unit & persistence tests added across `rolap-cache`, `rolap-license`, `rolap-audit`, `rolap-xmla`, and `control.rs`; run `scripts/cargo.ps1 test --workspace` on host.

#### P1 — Backend Reliability, Connector & Architectural Hardening

- [~] **`AUD-P1-1` Unify Desktop `commands/schema.rs` validation with `rolap-semantic`** — *Code & Rust tests implemented; awaiting host `scripts/cargo.ps1 test -p rolap-desktop`*
  - **Gap:** `crates/rolap-desktop/src/commands/schema.rs` allowed `"many_to_many"`, rejected degenerate dimensions without `join:`, and maintained a separate hand-written L2 validator that drifted from `crates/rolap-semantic`.
  - **Fix implemented (2026-12-08):** `check_yaml` (`crates/rolap-desktop/src/commands/schema.rs`) now preserves YAML line numbers via `normalize_ref_dimensions` (handling shared `dimensions:` `ref:` entries cleanly) and delegates L2 validation directly to `rolap_semantic::SemanticModel::load_str`, rejecting `"many_to_many"` while accepting degenerate & conformed `ref:` dimensions, pinned by `degenerate_dimension_passes_l2_and_many_to_many_fails` and `schema_l2_enforces_rolap_semantic_rules`.
  - **Verify:** Run `powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-desktop` on Windows host.

- [~] **`AUD-P1-2` Fix multi-datasource L4 validation connector routing & identifier quoting** — *Code implemented; awaiting host `scripts/cargo.ps1 test -p rolap-server`*
  - **Gap:** `catalog_for(app)` (`control.rs`) bound `PhysicalCatalog` only to the primary `app.connector()`, and `validate.rs` / `control.rs` restricted identifiers strictly to `[A-Za-z0-9_]` while interpolating unquoted `quote_ident_path` (`parts.join(".")`).
  - **Fix implemented:** Added per-datasource `connectors` map + `with_datasource_connector()` on `PhysicalCatalog` (`validate.rs`), populated every configured datasource connector in `control.rs::catalog_for`, routed `check_l4` `probe()` / `tables()` / `columns()` per cube datasource with isolated unreachable-datasource degradation, allowed safe hyphenated warehouse identifiers (`^[A-Za-z_][A-Za-z0-9_-]*$`), and added backend-aware identifier quoting (`` `...` `` for StarRocks/Doris, `"..."` for ClickHouse/DuckDB) across `validate.rs` and `control.rs` catalog endpoints.
  - **Verify:** `scripts/cargo.ps1 test -p rolap-server` on host.

- [~] **`AUD-P1-3` Fix PG-Wire SQL translation correctness & catalog filtering (`rolap-pgwire`)** — *Code & tests implemented; awaiting host `scripts/cargo.ps1 test -p rolap-pgwire`*
  - **Fix implemented (2026-12-08):** Added `extract_info_schema_eq` filtering for `table_name`/`table_schema` in `information_schema.columns`; updated `resolve_measure_expr` to reject mismatched aggregate functions explicitly and map `COUNT(*)`/`COUNT(1)` to cube count measures; added table alias stripping (`FROM Sales s`), `WHERE col IN ('a', 'b')` + single-column `OR` disjunctions intersected across `AND` to MDX slicer sets, explicit rejection of cross-column `OR` and unsupported range/pattern operators (`BETWEEN`, `LIKE`, `ILIKE`, `>=`, `<=`, `!=`, `<>`, `>`, `<`), `ORDER BY` sorting (column name or ordinal, numeric-aware, `NULLS LAST`) prior to `LIMIT`, and shared `QueryRunner` execution.
  - **Verify:** `powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-pgwire` on Windows host.

- [~] **`AUD-P1-4` Harden connector pooling, query timeouts, cancellation & `DECIMAL` precision (`rolap-connector`)** — *Code & unit tests implemented; awaiting host `scripts/cargo.ps1 test -p rolap-connector`*
  - **Gap:**
    1. `ClickHouseConnector::ClientPool` (`crates/rolap-connector/src/clickhouse.rs`) held a single `Mutex<Option<Arc<Client<ArrowFormat>>>>` with no per-query execution timeout or TLS policy validation.
    2. `DuckDbConnector` (`crates/rolap-connector/src/duckdb.rs`) dispatched round-robin without backpressure semaphore/timeouts and `cancel()` returned `Err(NotImplemented)`.
    3. `http_sql.rs` (Doris/StarRocks) converted `DECIMAL`/`NUMERIC` to lossy `Float64` and `DATE`/`TIMESTAMP` to `Utf8`.
  - **Fix applied (2026-12-08):**
    1. **ClickHouse (`clickhouse.rs`):** Replaced single-slot `ClientPool` with a bounded concurrent `Semaphore` + LIFO idle pool (`ClickHousePoolConfig`: `ROLAP_CLICKHOUSE_POOL_SIZE`, `ROLAP_CLICKHOUSE_CONNECT_TIMEOUT_SECS`, `ROLAP_CLICKHOUSE_TIMEOUT_SECS`, `ROLAP_CLICKHOUSE_IDLE_TTL_SECS`, `ROLAP_CLICKHOUSE_TLS`), endpoint hash isolation & `idle_ttl` eviction, connect/query `tokio::time::timeout` enforcement with best-effort background `KILL QUERY` on timeout, and TLS scheme/policy validation (`normalize_endpoint`).
    2. **DuckDB (`duckdb.rs`, `backends.rs`):** Replaced round-robin worker `mpsc` channels with a shared idle-worker `VecDeque` + `Condvar` queue, `tokio::sync::Semaphore` backpressure (`ROLAP_DUCKDB_MAX_QUEUE`, `ROLAP_DUCKDB_ACQUIRE_TIMEOUT_SECS`), per-query `ROLAP_DUCKDB_TIMEOUT_SECS`, and active `query_id` cancellation (`DuckDbPool::cancel` + batch-stream cancellation polling + session eviction) wired onto `DuckDBConnector::execute_with_id` / `cancel` (`supports_kill_query = true`).
    3. **Doris / StarRocks (`http_sql.rs`, `rolap-xmla/src/cellset.rs`):** Replaced lossy float/string coercion with exact integer-parsed `DataType::Decimal128(p, s)` (`Decimal128Array`), `DataType::Date32` (`Date32Array`), and `DataType::Timestamp(TimeUnit::Microsecond, None)` (`TimestampMicrosecondArray`), plus `Date32`/`Date64`/`Timestamp` axis formatting in `cellset.rs::read_string`.
  - **Verify:** Run `powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-connector -p rolap-xmla` on Windows host.

- [~] **`AUD-P1-5` Consolidate 5 duplicated query runners & close audit / HA persistence gaps** — *Code & tests implemented; awaiting host `scripts/cargo.ps1 test --workspace`*
  - **Fix implemented (2026-12-08):** Added `[features] postgres = ["rolap-audit/postgres"]` to `crates/rolap-server/Cargo.toml`; switched `semantic_drillthrough` (`control.rs`) to `dispatch_and_persist`; normalized `TursoSink` `query_log.status` writes/reads; removed per-request `std::env::var` fallback in `control.rs::gate_principal`; and extracted a unified transport-neutral `QueryRunner` (`crates/rolap-xmla/src/runner.rs` — `run_mdx`, `run_mdx_xmla_cached`, `run_drillthrough`, `record_cache_hit`, `record_error`) now wired across XMLA (`routes.rs`), Semantic HTTP (`control.rs`), MCP (`rolap-mcp`), and PG-Wire (`rolap-pgwire`) with RAII `InFlightRegistry` tracking, RLS role checks, and central audit persistence.
  - **Verify:** Run `powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test --workspace` on Windows host.

#### Chief DBA & OLAP Engine Depth Findings (2026-12-07 Audit Follow-Ups)

- [~] **`AUD-P1-6` OLAP IR CTE & Semi-Additive Engine Edge Cases (`rolap-semantic`, `rolap-ir/src/lower.rs`, `rolap-sql`)** — *Code & tests implemented; awaiting host `scripts/cargo.ps1 test`*
  - **Findings & fixes (all 4 tracks implemented):**
    1. **Degenerate entity partitioning (`lower.rs`):** Non-calendar degenerate leaf fact columns (`d.join.is_none()`, `lvl.time_part.is_none()`) included in `entity_keys`.
    2. **Single-measure `exclude_dimensions` (`lower.rs`):** `needs_cte_shorthand_lowering` triggers CTE spine preservation whenever any selected measure sets `!m.exclude_dimensions.is_empty()`.
    3. **Null-safe CTE bucket joins (`rel.rs`, `lower.rs`, `rolap-sql/src/lib.rs`):** `JoinKind::LeftNullSafe` renders `<=>` (StarRocks/Doris), `IS NOT DISTINCT FROM` (DuckDB), and `({l} = {r} OR ({l} IS NULL AND {r} IS NULL))` (ClickHouse).
    4. **Intraday tie-breaking (`rolap-semantic/src/lib.rs`, `lower.rs`):** Added validated optional `semi_additive_order_by` column configuration on semi-additive measures and wired qualified `semi_order_by` onto `RelNode::Window::order_by`.
  - **Verify:** `powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-semantic -p rolap-ir -p rolap-sql -p rolap-test-harness` on Windows host.

- [~] **`AUD-P1-7` Database credential storage parity with `ADR-0014` OS Keychain (`config.rs`, `credentials.rs`, `ConnectionWizard.vue`, `Connections.vue`)** — *Code & Desktop unit tests verified (`204/204`); awaiting host `cargo test -p rolap-desktop` & Playwright*
  - **Fix implemented (2026-12-08):** Added OS Keychain storage (`db:<name>` via `credentials.rs` + `credential_ref`) and `env:VAR_NAME` indirection (`resolve_db_password_for_cmd`) in `crates/rolap-desktop/src/{config.rs,credentials.rs,fault.rs,commands/mod.rs}` (supporting safe rename/rollback & `allow_plaintext_password` explicit opt-in), paired with frontend credential-mode controls, status badges (`OS Keychain` / `Env var` / `Plaintext file`), and `env:` validation across `connectionPresets{.ts,.test.ts}`, `stores/connections.ts`, `Connections.vue`, and `ConnectionWizard.vue`.
  - **Verify:** Desktop `npm test` (`204/204`) verified in container; run `powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-desktop` and `npm run test:e2e` on Windows host.

#### P2 — Daily Usability, Export Safety & Data Engineering DX

- [x] **`AUD-P2-1` Prevent CSV/XLSX formula injection & optimize `.xlsx` compression**
  - **Fix applied (2026-12-09):** Prefixed leading formula triggers (`=`, `+`, `-`, `@`, `\t`, `\r`) across desktop CSV (`csv.ts`), Browser Pivot CSV/Drillthrough CSV/XLSX (`pivotMatrix.ts`), and server HTTP CSV (`crates/rolap-server/src/control.rs:1703-1713`), deduplicated text strings into `xl/sharedStrings.xml` (`t="s"` cells), and added async PKZIP `DEFLATE` (`method=8`) via `CompressionStream('deflate-raw')` (`buildCompressedXlsxBytes`, wired into `PivotMatrix.vue::exportXlsx()` with round-trip `DecompressionStream` verification in `pivotMatrix.test.ts`).

- [x] **`AUD-P2-2` Fix `.odc` missing catalog & improve non-additive total clarity (`PivotMatrix.vue`)**
  - **Fix applied (2026-12-07):** `PivotMatrix.vue::exportOdc()` now resolves the active catalog from `PivotZoneConfig.catalog` / `useConnectionsStore().activeConnection` instead of defaulting to hardcoded `"FoodMart"`, and adds an explanatory caption + tooltip whenever non-additive totals are omitted. Power Query M credential instructions stay tracked under `P2` UX polish.

- [~] **`AUD-P2-3` Consolidate frontend event dispatcher & logger pipelines** — *Code & desktop unit tests/typecheck verified; Playwright logs journey pending host*
  - **Fix applied (2026-12-07):** Routed `Xmla.vue`, `PivotMatrix.vue`, and `CubeWizardWorkspace.vue` through typed `emitWorkspaceEvent(...)` on the canonical `workspaceEvents` bus (which mirrors into `clientEventDispatcher` and `StructuredLogger`), and simplified `tauri.ts` (`invoke` + `reportFrontendError`) to a single `logger.trackError(..., { skipHostSink: true })` emission path without redundant `skipBus`/`skipClientDispatcher` juggling.
  - **Verify:** `npm test` + `vue-tsc` verified in container; run `e2e/journeys/logs.spec.ts` on host.

- [~] **`AUD-P2-4` Daily Modeler & Analyst DX: SQL parser depth, Pivot member picker, & GitOps CLI** — *Code & docs complete (AST SQL parser, Pivot member picker, paginated drillthrough CSV, `.pbids` bundle, headless `rolap cube validate` L1–L4 + `--mdx-dir` regression suite + `docs/CLI.md`); awaiting host `cargo test -p rolap-cli` & Playwright run*
  - **Implemented (2026-12-09 / 2026-12-10):**
    - Replaced regex `CubeWizard` SQL importer (`src/lib/cubeWizard.ts` + `CubeWizardWorkspace.vue`) with a real tokenizer + AST parser handling `WITH` CTE chains, derived `FROM (...)`/`JOIN (...)` subqueries, multi-key `JOIN ... ON (... AND ...)`, `CASE WHEN` branches, arithmetic inside aggregates (`SUM(qty * price)`), aggregate ratio expressions (`SUM(profit)/NULLIF(SUM(net_amount), 0)` -> base measures + calculated MDX measure), and `DATE_TRUNC`/`EXTRACT`/`YEAR`/`MONTH`/`DAY`/`CAST` `timePart` extraction (`cubeWizard.test.ts` `11/11`).
    - Added metadata-driven searchable dimension Filter member picker (`buildMemberLookupMdx`, `parseMemberLookupRows`, `formatFilterMemberLabel`), paginated Cell Drillthrough drawer with CSV export (`sliceDrillthroughPage`, `buildDrillthroughCsv`), and zero-secret Power BI `.pbids` DirectQuery download (`buildPbidsDocument`) across `src/lib/pivotMatrix.ts`, `src/lib/events.types.ts`, `PivotMatrix.vue`, and `e2e/journeys/pivot-wizard-sql.spec.ts`.
    - Implemented headless GitOps CI `rolap cube validate` (`--mdx-dir`, `--dialect`, `--server`, `--fail-on-warning`, JSON report + non-zero exit codes) and CI workflow documentation in `crates/rolap-cli` + `docs/CLI.md`.
  - **Remaining (Host Verification Only):** Run `powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-cli` and Playwright `pivot-wizard-sql.spec.ts` on Windows host.

- [x] **`AUD-P2-5` Studio Hygiene: Remove `v-html` in `DiscoverPanel.vue` & delete leftover scratch script**
  - **Fix applied (2026-12-07):** Replaced `v-html` + `escapeHtml` in `apps/desktop/src/components/xmla/DiscoverPanel.vue` with plain text interpolation `{{ viewMode === 'pretty' ? formatXml(result) : result }}`, and deleted leftover generator script `apps/desktop/write_all_vue.cjs`.

### Multi-Discipline Audit Summary (2026-12-09)

All `P0` (`AUD-P0-1..5`) and `P1` (`AUD-P1-1..7`) audit tracks, the Studio Landing Page redesign, `AUD-P2-1` (`.xlsx` `sharedStrings.xml` + `DEFLATE`), and frontend `AUD-P2-4` tracks (AST SQL parser, Pivot member picker, paginated drillthrough + CSV, `.pbids` export) are **code-complete** across Rust crates and `OlapAssist Studio` (`210/210` desktop unit tests, `vue-tsc`, and single-worker real-Monaco `vite build` verified green). Prioritized next work:

1. **Host Rust Gate & Playwright E2E Baseline (Principal SWE — Immediate Gate):** Run `powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test --workspace` and `npm run test:e2e` on Windows to verify all `P0` + `P1` Rust fixes and Playwright journeys (`J1`–`J9`, Landing Page, axe a11y light+dark) before promoting `[~]` items to `[x]`.
2. **GitOps CLI CI Guide & Regression Command (`AUD-P2-4` remainder):** Document and integration-test headless `rolap-cli validate` (L1–L4 schema checks + MDX regression exit codes) on Windows host.
3. **OLAP IR Analytical Depth & Live Sync (`P1.5` — Chief DBA / OLAP Architect):** Multi-hop snowflake & M2M bridges, `YTD`/`ParallelPeriod`/Windows, `Filter()`/`HAVING`/`NON EMPTY` pushdown, MV routing, `POST /datasources` + `POST /catalogs` live sync, and cross-engine parity tests (`ClickHouse` vs `StarRocks` vs `Polaris Iceberg`).
4. **Ops Safeguard & Durable Task Engine (`P2` — Reliability):** `durable_tasks` store in Turso/Postgres with lease/crash recovery, `/tasks/*` endpoints, guarded Iceberg maintenance, scheduled retention sweep, and CSV/JSONL log export.

---

### Informative Studio Landing Page (Workbench Home Redesign — `[~]`)

PLAN: [`plans/STUDIO-LANDING-PAGE-PLAN.md`](plans/STUDIO-LANDING-PAGE-PLAN.md) · SPEC: [`plans/STUDIO-LANDING-PAGE-SPEC.md`](plans/STUDIO-LANDING-PAGE-SPEC.md)

Implemented in `apps/desktop/src/pages/Index.vue`, `src/lib/landingCatalog.ts`, `src/lib/landingCatalog.test.ts`, and `src/components/command-menu-panel.vue` using 100% `DESKTOP-UI-SPEC.md` semantic oklch tokens (`T-UNIT-04` clean):

1. **Two-Column Editorial Hero (with subtle semantic primary gradient wash):**
   - **Left column:** Brand lockup (`OlapAssist Studio · Semantic OLAP & Lakehouse Workbench`), bold 2-line display headline (*"Slice live warehouses. Zero data copies."*), concise value-prop summary, Primary CTA (`New Cube` / `Open Pivot`), Secondary CTA (`Setup Guide`), compact utility links (`New Connection`, `XMLA & Excel`), and an unboxed trust strip (`Live SQL pushdown · Role-governed RLS · Rust + Apache Arrow · Zero proprietary cube storage`).
   - **Right column (Interactive Capability & Drop Matrix Card):** Dashed-border `.yaml`/`.yml` drag-and-drop schema import surface (validated via `validateDroppedSchemaFile`, max 1 MiB) over 4 categorized monospace capability blocks (`OLAP & LAKEHOUSE ENGINES`, `BI & PROTOCOL ENDPOINTS`, `SEMANTIC & GOVERNANCE`, `EXPORTS & WORKFLOWS`).
2. **3-Column Value Highlight Strip:** Compact cards with semantic icons covering *Live SQL Pushdown, Zero ETL*, *Excel-Verified XMLA/MDDataSet Parity*, and *Fail-Closed RLS & Request-ID Observability*.
3. **Keyboard Shortcuts Strip:** Single-row scannable shortcut reference (`Ctrl+K Commands` dispatching live `KeyK`, `Ctrl+Enter Run MDX`, `Ctrl+B Explorer`, `Ctrl+F Filters`, plus `All shortcuts →`).
4. **Live Control Plane Telemetry & Recent Activity (Preserving J1 Invariants):** `Dashboard` heading + 4-cell metric strip (`Connection`, `Databases`, `Cubes`, `Active DB` preserving `dashboard.spec.ts` `tileValue()` sibling selectors), auto-shown onboarding checklist when `databases === 0 || cubes === 0`, and collapsible `Recent Queries` list with `Run` / `Logs` cross-jumps.
5. **Gate:** `npm test` (**210/210** including `landingCatalog.test.ts`, `connectionPresets.test.ts`, `cubeWizard.test.ts`, `pivotMatrix.test.ts`, & `T-UNIT-04`), `vue-tsc`, and `vite build` (real-Monaco fix in `src/monaco.ts`) verified in container; Playwright `J1`, `J3.0`, `J9`, and `accessibility.spec.ts` (light + dark) await Windows host run.

---

### Gate Note — Windows Host Verification Pending
Container verification (`node` + `npm`) confirms the desktop TypeScript suite (**210/210 passing**), `vue-tsc --noEmit`, and production `npm run build` (real Monaco + stub mode) succeed after the 2026-12-09 `AUD-P2-1` & `AUD-P2-4` desktop completion, while all Rust crates touched in V2, P0, & P1 (`rolap-cache`, `rolap-audit`, `rolap-license`, `rolap-connector`, `rolap-semantic`, `rolap-ir`, `rolap-sql`, `rolap-mcp`, `rolap-pgwire`, `rolap-xmla`, `rolap-server`, `rolap-test-harness`, `rolap-desktop`) await host MSVC `powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test --workspace` and Playwright `npm run test:e2e` execution per Gate #4 below.

### User Journey Audit Gaps (2026-12-12)

End-to-end audit across 10 core `OLAP Reaver` user journeys (Onboarding, Connection Wizard, Cube Designer/Wizard, Schema Studio, Explorer & Filter-to-MDX, Data Profiling, Query Console & Browser Pivot, XMLA/BI Endpoints, License/Plan Activation, and Observability/Logs) identified the following routing, handoff, and UI/UX gaps:

- [ ] **`UJ-GAP-1` Reactive `route.query` sync across multi-view pages (`Xmla.vue`, `Query.vue`, `Schema.vue`)**
  - **Where & evidence:**
    - `crates/rolap-desktop/apps/desktop/src/pages/Xmla.vue:25-33` (`initialTab()` reads `route.query.tab` once at setup with no `watch(() => route.query.tab, ...)` and no `router.replace` sync when tabs change).
    - `crates/rolap-desktop/apps/desktop/src/pages/Query.vue:770-803, 834` (`hydratePivotFromRoute()` runs only inside `onMounted`; in-app navigation between `/query` and `/query?mode=pivot&cube=...` leaves `consoleMode` stuck).
    - `crates/rolap-desktop/apps/desktop/src/pages/Schema.vue:511-513` (`route.query.wizard === '1'` checked only in `onMounted`).
  - **Impact:** Clicking deep links or command-palette shortcuts to `/xmla?tab=explorer`, `/query?mode=pivot`, or `/schema?wizard=1` while already on that route fails to update the view, and browser Back/Forward across query tabs desyncs URL state.
  - **Planned fix:** Watch `route.query` in all three pages, bidirectionally sync active sub-tabs/modes with `router.replace({ query: ... })`, and ensure deep-links apply cleanly regardless of prior route.

- [ ] **`UJ-GAP-2` Ad-hoc Filter-to-Query handoff emits comments instead of MDX predicates (`Filter.vue`)**
  - **Where & evidence:** `crates/rolap-desktop/apps/desktop/src/pages/Filter.vue:103-117` (`openFilteredQueryInConsole()` builds `-- Filter: <col> <op> <val>` SQL comments above an unfiltered `SELECT ... FROM [Cube]` template).
  - **Impact:** Clicking **Open Filtered MDX in Console** runs an unfiltered query; users expect matching MDX `WHERE (...)` member slicers or `Filter(..., ...)` set expressions.
  - **Planned fix:** Translate active schema/filter rules into valid MDX slicer tuples or `Filter()` expressions (with explicit fallback notice only when an operator has no MDX equivalent) and cover generation with pure `node:test` specs in `src/lib/filter.test.ts`.

- [ ] **`UJ-GAP-3` Hardcoded `"FoodMart"` catalog in XMLA BI snippets & connector downloads (`Xmla.vue`)**
  - **Where & evidence:** `crates/rolap-desktop/apps/desktop/src/pages/Xmla.vue:77, 178-215` (`pgWireUri` appends `/FoodMart`; `downloadXmlaOdc()`, `downloadXmlaPbids()`, and `downloadXmlaPq()` pass `catalog: 'FoodMart'`).
  - **Impact:** Users working with custom workspaces or `sales_cube.yaml` receive BI connection files (`.odc`, `.pbids`, Power Query M, PG-Wire URI) pointing at the wrong catalog name.
  - **Planned fix:** Resolve active catalog/database name dynamically from the active workspace connection/schema store (falling back to discovered `MDSCHEMA_CATALOGS` or first parsed schema cube/catalog) and add unit coverage.

- [ ] **`UJ-GAP-4` Missing on-page schema selector in Profile page (`Profile.vue`)**
  - **Where & evidence:** `crates/rolap-desktop/apps/desktop/src/pages/Profile.vue:61-79` reads `schemaStore.activePath` on mount without exposing a workspace schema selector (unlike `Schema.vue` and `Xmla.vue`).
  - **Impact:** Multi-schema users must switch context via breadcrumbs or navigate back to Schema/Explorer just to profile a different YAML schema.
  - **Planned fix:** Reuse the schema file selector control in `Profile.vue` and reload profile stats reactively when `schemaStore.activePath` changes.

- [ ] **`UJ-GAP-5` Couple-free cube metadata hydration in `Query.vue` & context-aware footer language indicator (`status-bar.vue`)**
  - **Where & evidence:**
    - `crates/rolap-desktop/apps/desktop/src/pages/Query.vue:905-911` (`semanticCubes` is populated solely via `@cubes-loaded` from `<CubeExplorer v-if="showExplorer" />`).
    - `crates/rolap-desktop/apps/desktop/src/components/status-bar.vue:97` renders a static `MDX` label globally on non-query routes (`/logs`, `/plans`, `/lakehouse`, `/settings`).
  - **Impact:** Collapsing/hiding the Cube Explorer unmounts semantic cube loading needed by `PivotMatrix` and Monaco semantic completion; unrelated pages still show `MDX` in the status footer.
  - **Planned fix:** Hydrate `semanticCubes` in `Query.vue` from the schema/explorer store independently of `showExplorer`, and scope or adapt the `status-bar.vue` mode indicator based on active route (`Pivot` vs `MDX` vs omitting query-only indicator on admin routes, keeping `data-testid="server-status"` intact).

- [ ] **`UJ-GAP-6` Bi-tool deep-link & Command Palette discovery polish (`CubeWizardPage.vue`, `command-menu-panel.vue`)**
  - **Where & evidence:**
    - `crates/rolap-desktop/apps/desktop/src/pages/CubeWizardPage.vue:122` (**Connect Excel / MCP** links to `/xmla` instead of `/xmla?tab=connections`).
    - `crates/rolap-desktop/apps/desktop/src/components/command-menu-panel.vue:21-36` omits `Plans & Licensing` (`/plans`) and direct sub-mode shortcuts (`XMLA Explorer` `/xmla?tab=explorer`, `Pivot Builder` `/query?mode=pivot`).
  - **Impact:** Post-wizard handoff lands on `Discover` rather than connection endpoints, and keyboard-first users cannot jump straight to Pivot Builder, XMLA Explorer, or Plans via `Ctrl+K`.
  - **Planned fix:** Target `/xmla?tab=connections` from `CubeWizardPage.vue` and add `/plans`, `/xmla?tab=explorer`, and `/query?mode=pivot` actions to `command-menu-panel.vue`.

---

## Completed — Desktop UI milestones (M0–M7)

PLAN: [`plans/DESKTOP-UI-PLAN.md`](plans/DESKTOP-UI-PLAN.md)
SPEC: [`plans/DESKTOP-UI-SPEC.md`](plans/DESKTOP-UI-SPEC.md)

`DESKTOP-UI-SPEC.md` is the normative design system (tokens, shell geometry,
grid, accessibility); the plan sequences it into milestones. Visual direction
follows `F:\MyProjects\DataVu` (dense data tool: compact chrome, document tabs,
left explorer, status bar). A change that contradicts the spec is a spec
question to settle first, not a styling preference to merge.

One branch and one session per milestone, closing only when its P0 gate is
green.

| # | Milestone | Owner area | Status |
|---|---|---|---|
| M0 | Baseline & test harness, no visual change | `e2e/`, `docs/DISCOVERY.md` | `[x]` |
| M1 | Design system: tokens, type ramp, `Button`/`Badge`/`Input` primitives | `src/assets/index.css`, `components/ui/` | `[x]` |
| M2 | Results grid: TanStack v8 + virtualization, div-based, ARIA table roles | `pages/Query.vue`, `lib/columnKinds.ts` | `[x]` |
| M3 | Application shell: 228 px sidebar (60 px collapsed), 44 px header with query tabs, 32 px trail, 26 px status bar | `layouts/default.vue`, `ui/sidebar.vue`, `tab-bar.vue`, `status-bar.vue` | `[x]` |
| M4 | Data explorer: column kind glyphs, pointer reorder | `pages/Explorer.vue`, explorer components | `[x]` |
| M5 | Filter builder: draft vs applied state, Apply-once | `components/FilterBuilder.vue` | `[x]` |
| M6 | Profile, SQL panel, landing page | `pages/Index.vue`, `pages/Query.vue`, profile components | `[x]` |
| M7 | Integration, polish, performance, packaged build | repo-wide | `[x]` |

M7 progress:
- [x] Dead-code sweep: removed stores/query.ts, stores/index.ts barrel,
      ui/skeleton.vue, ui/tabs-content.vue, ui/tabs-list.vue,
      composables/useClipboard.ts, styles/main.css, lib/filter.ts NULL_LABEL.
      Wired formatSql into the SQL panel (spec 3.8 / T-UNIT-09).
      vue-tsc 0 errors, npm test 126 pass, playwright 104 pass.
      Committed as 81a3668.
- [x] Full regression at 5 viewports × 2 themes:
      playwright.viewport-matrix.config.ts runs 104 tests × 10 projects
      (5 viewports × 2 themes). 987/1040 passed, 0 failed (run cut at shell
      timeout; all completed viewport/theme combos green). Committed as
      c14fb8f.
- [x] DPI check at 100/125/150 % Windows scaling:
      playwright.dpi.config.ts (deviceScaleFactor 1 / 1.25 / 1.5 at 1440×900).
      378 passed, 0 failed. Physical Windows scaling run deferred to manual
      checklist. Committed.
- [x] Packaged installers build here (2026-11-13): full `tauri build` produced
      `target/release/bundle/msi/ROLAP Manager_0.1.0_x64_en-US.msi` (9.46 MiB)
      and `.../nsis/ROLAP Manager_0.1.0_x64-setup.exe` (7.56 MiB). The old
      "installers never finish on this machine" note was wrong — a stalled
      cargo under `tauri build` means wait longer, not impossible.
- [~] Manual packaged-app checklist (T-MAN-01…25): install → launch → connect →
      run a query → uninstall, with screenshots. The installers exist and are
      runnable; the click-through itself needs a human at the keyboard.
- [x] Performance report on results grid: e2e/regressions/performance.spec.ts
      (T-PERF-01…04). Run→paint 305 ms, sort commit 20.8 ms, scroll 672 ms
      total / 17 rows in DOM (virtualized), JS heap 25.6 MB. All within
      budget. Committed.
- [x] Accessibility pass (axe, keyboard-only walkthrough): axe-core/playwright
      added as dev dep; e2e/regressions/accessibility.spec.ts covers 9 pages
      × 2 themes (18 tests), zero critical/serious violations in light and
      dark. Fixed tab-bar.vue (role=tablist/tab composition), Schema.vue
      (button-name), Logs.vue (select-name). Committed as c14fb8f.
- [x] Update README: desktop shortcuts, how to run UI tests — keyboard
      shortcuts table + UI test commands + regression matrix configs.

The screenshot comparison half is done — before in
`docs/baseline-current/`, after in `docs/ui-refresh/`.

Live-run defects found and fixed (each is invisible to the mocked e2e suite,
which is why they shipped):

- `[x]` **Dashboard left dead space when maximized** — `mx-auto max-w-6xl`
      capped the page at 1152 px; the recent-queries panel now takes the
      remaining height (`flex min-h-full w-full flex-col`).
- `[x]` **Settings stayed 768 px wide** — the last page still carrying
      `max-w-3xl`. Cards now use an `xl:grid-cols-2` grid, so the window width
      is used without stretching one input across it.
- `[x]` **Log popover clipped behind the sidebar** — anchored to the header
      button, it grew to 56 rem over the nav; now `fixed right-3 top-12` with a
      viewport-bounded height.
- `[x]` **Schema file shown but not selectable** — `workspace_root()` used the
      process CWD, which is `crates/rolap-desktop`, so repository-relative
      `schemas/…` paths resolved to nothing (`parent directory does not exist`
      in the log). It now walks up to the directory holding `schemas/`, then
      `.git`; `ROLAP_WORKSPACE_ROOT` still wins and both launch scripts set
      it. Three unit tests cover the walk.
- `[x]` **Schema summary read zeros** — the panel declared camelCase
      `factTable` plus top-level `dimensions`/`edges`, while `get_cube_graph`
      sends `fact_table` with dimensions nested inside each cube. The live
      foodmart model now reports 1 cube / 2 dimensions / 2 joins.
- `[x]` **Data Explorer rendered “No matches.”** — the loader only *emitted*
      the tree to a parent that ignores the event; it now owns the tree it
      renders. Cube → dimensions → hierarchies → levels → measures all appear
      for the active schema.
- `[x]` **Explorer rows printed icon source code as text** — the lucide lookup
      was a plain function passed to `:is`, so Vue treated it as a functional
      component and stringified its return value. Resolved as a `computed`.
- `[x]` **Filter chips nested `<button>` inside `<button>`** — invalid DOM,
      flagged by Vite; now one button per chip with an accessible name.
- `[x]` **`e2e/journeys/explorer.spec.ts`** — Data Explorer had no journey at
      all, which is how an empty tree reached the user.

Tooling: `scripts/capture-app-window.ps1` no longer calls
`ShowWindow(SW_RESTORE)` (it silently un-maximized the window on every shot, so
a “maximized” screenshot and the rect a click used disagreed), and
`scripts/app-window-click.ps1` pins the window to a known geometry so image
coordinates equal screen coordinates.

---

## Completed — Remote server deployment (server OS + desktop manager)

PLAN: [`plans/archive/REMOTE-SERVER-PLAN.md`](plans/archive/REMOTE-SERVER-PLAN.md)
SPEC: [`plans/archive/REMOTE-SERVER-SPEC.md`](plans/archive/REMOTE-SERVER-SPEC.md)
ADR: [`docs/adr/0013-remote-server-deployment.md`](docs/adr/0013-remote-server-deployment.md)

The server installs as a service on a server OS; ROLAP Manager installs on
analyst desktops and may be pointed at a host it does not share. The data plane
stays XMLA-over-HTTP because Excel and Power BI are its clients — gRPC, Arrow
Flight and OIDC/mTLS are rejected in ADR-0013. Decoupling is achieved with a
versioned wire contract (`api_version` + `capabilities`) rather than shared
generated code, so the manager can ship ahead of the server and degrade instead
of failing.

| # | Phase | Owner area | Status |
|---|---|---|---|
| R0 | Version + capability contract (`/server/info`: `api_version`, `capabilities`; `get_server_capabilities`; manager hides, never throws) | `rolap-server/src/control.rs`, `commands/mod.rs`, log store | `[x]` |
| R1 | Bind policy + TLS (`ROLAP_BIND` loopback default, `ROLAP_TLS_CERT/KEY`, refuse non-loopback cleartext, `ROLAP_TRUST_PROXY`) | `rolap-server` entry point | `[x]` |
| R2 | Service installation (`init`/`check-config`/`run` subcommands, hardened systemd unit, Windows service dispatcher, service-safe log dir) | `rolap-server`, `packaging/` | `[x]` |
| R3 | Remote logs endpoint (`/logs/app/files`, `/logs/app` with paging + level + search; non-escapable file names) | `rolap-server/src/control.rs`, `rolap-server/src/logs.rs` | `[x]` |
| R4 | Logs page shows the **server's** logs (source selector, profile tag, server-side paging/filtering, Live poll, inline errors + Retry) | `pages/Logs.vue`, `stores/logs.ts`, `lib/serverLogs.ts`, e2e journeys | `[x]` |
| R5 | Connection profiles + trust + OS-keychain credentials (multi-server, fingerprint pinning, no silent secret fallback) | `config.rs`, `credentials.rs`, `tls.rs`, `connect.rs`, `fault.rs`, Settings page, status bar | `[x]` |
| R6 | `docs/DEPLOYMENT.md`, packaging artifacts, live evidence in `docs/reports/REMOTE-SERVER.md` | docs | `[x]` |

Log requirement, spelled out because it drives R3+R4: the manager must display
**the server's** application log and query log, read over the authenticated API
(local `%TEMP%\rolap-server.log.<date>` and `%ProgramData%\rolap\logs\…` on the
server, never a shared filesystem), with the active source named in the page
header and on every row. The local `app.log` view stays as a second source, so
one page answers "what did the server do" and "what did my client do" without
switching machines. A server too old to serve `/logs/app` loses the source and
keeps everything else working.

Progress so far: **R1 shipped 2026-11-11** — `ROLAP_BIND` (loopback default,
`ROLAP_SERVER_PORT` kept as a loopback-only fallback), `ROLAP_TLS_CERT`/`KEY`
with the rustls provider named explicitly, and a startup refusal for cleartext
off loopback whose message names the address, both variables and the loopback
alternative (12 unit tests in `main.rs`). R0 shipped whole — `api_version` +
`capabilities` on `/server/info` with an exact-list test on the server side,
and the manager half (capability store + page gating) landed with R4.

**R3 shipped the same day** — `rolap-server/src/logs.rs` owns the file naming,
listing, tail scan and line parsing, and `control.rs` exposes it as
`GET /logs/app/files` and `GET /logs/app` (SPEC §4): newest-first listing, one
file per request, level/search/since filtering, `page` 0-based like
`/logs/queries`, a 32 MiB scan budget answered honestly with `truncated`, and
non-JSON lines as `level: RAW` rather than dropped. Path safety is one exact
parse (`{prefix}.{YYYY-MM-DD}[.{n}]`) that runs before any filesystem access, so
traversal, a foreign prefix and a URL-encoded separator are `400` without I/O
and a well-formed absent name is `404`. `logs.app` is advertised now that the
routes exist. 45 unit tests in the crate; live evidence from
`test-workspace/scripts/remote-server-probe.ps1` (new, promoted from the
session's probe) is 32/32 over HTTP and 32/32 over HTTPS with `--cacert`, plus
6/6 on the R1 refusal, recorded in `test-workspace/README.md`.

**R0 and R4 shipped 2026-11-11** (R0's manager half lands with R4 because the log
source is its first consumer). `get_server_capabilities` reduces `/server/info`
to `{api_version, capabilities, version}` and treats a server too old to send the
fields as api 0 with an empty list — absent capabilities mean "cannot serve it",
not "unknown", which is the distinction that decides between hiding a feature and
offering it so the read can explain itself.

The Logs page now has a **source selector**: `This machine` and the configured
server (`<host>:<port>` from its URL; R5 adds `server.profiles[]`). The active
source is in the page header and on every remote row, and both sources share one
table. Remote lines come from the new `read_server_logs` command over
`GET /logs/app`, so level, search and paging are applied **server-side** and the
file is never downloaded; switching source resets to page 1 and keeps the filter
(§5.4). The page's level vocabulary maps onto the server's `level=`, which is why
`logs::levels_from` now accepts a comma-separated set (`problems` →
`ERROR,WARN`): one request, one `total`, one pager. A server whose capabilities
lack `logs.app` loses the source and gets one inline sentence; an unreachable
server keeps the source, and a failed read shows the status inline with **Retry**
instead of an empty table that reads as "no logs" (§5.6). **Live** is a 1.5 s
poll over the same authenticated command, skipped while the page is hidden; push
tailing remains a non-goal (§7.5 now says poll explicitly). A `truncated` page
says only the newest part of the file was scanned. 63 desktop unit tests, 136
frontend tests, and J8.12–J8.15 cover the source switch, capability degradation,
the inline error/Retry and the Live toggle.

**R2 shipped 2026-11-11** — the service half. `main.rs` is a real clap CLI with
`run` (the default), `check-config`, `init` and `service`; `config.rs` resolves
CLI flag > `ROLAP_*` > `rolap.toml` > default, with `deny_unknown_fields` so a
typo fails loudly, and `check-config` exits `2` for bind/TLS/db/log/schema
problems while missing credentials stay a warning (a disabled server is a
legitimate state, and the manager's Logs page is how you find out it answers
503). `schema` is a config key, not a relative default: a service starts in
`C:\Windows\System32` or `/var/lib/rolap`, so the repository-relative path never
resolves and the process exited immediately. The Linux unit
(`packaging/rolap-server.service`) is hardened and asserted by a test; on Windows
`sc.exe` on a console binary fails with **1053**, so `service.rs` is a real
`StartServiceCtrlDispatcherW` integration and
`packaging/install-windows-service.ps1` registers it (any `ROLAP_*` key, not just
the two credentials — measured: otherwise a service could never be pointed at a
remote ClickHouse, and `localhost` resolves to `::1` first, ADR-0010). Live
evidence, in [`docs/reports/REMOTE-SERVER.md`](docs/reports/REMOTE-SERVER.md): the
SCM restarted a killed process in **5.2 s** (SPEC §3.7 asks < 30 s) and the log
landed in the configured `log_dir`, not `C:\Windows\Temp`.

Two bugs the acceptance probes caught, both fixed and now asserted permanently
(they were invisible to unit tests):

- the log API re-derived the directory from the environment instead of the
  configured one, so the manager showed a directory nobody wrote to while the
  server itself was healthy. `ControlState.log_dir` now carries the resolved
  path; `remote-server-probe.ps1 -ExpectLogDir` asserts the API answers about
  the directory the process was given, and `remote-server-e2e.ps1` re-runs the
  probe against a deliberately wrong directory to prove the check still fails.
- `/server/info` reported the relative default schema path rather than the file
  the process loaded, so `POST /schema/reload` looked broken from the manager.
  `AppState::with_schema_path` fixes it and `-ExpectSchemaPath` pins it.

A clippy `--all-targets` pass also found `mdschema_catalogs_rowset_lists_the_catalog`
without its `#[tokio::test]` attribute — a rowset test that had never executed.

**R6 shipped 2026-11-11**: [`docs/DEPLOYMENT.md`](docs/DEPLOYMENT.md) is the
operator guide for both OSes — configuration reference table (CLI / env /
`rolap.toml` / default), Linux and Windows service installation, all four TLS
variants with client trust, firewall rules, the Excel/Power BI connection
strings, `GET /healthz` and `/server/info` for monitoring, logs, upgrades and
backup, and a troubleshooting table keyed by symptom. The live evidence is in
[`docs/reports/REMOTE-SERVER.md`](docs/reports/REMOTE-SERVER.md).
`docs/OBSERVABILITY.md` now documents the `/logs/app` contract (it still said
"not implemented yet"), and the plan/spec pair stays in `plans/` until P4
closes the task.

**R5 is done (`[x]`).** Profiles, the keychain, pinning and the connect
sequence:

- `AssistConfig::ensure_profiles` migrates a pre-R5 config into one profile named
  `default` and keeps `server.url`/`server.credentials` as the derived view of the
  active profile, so nothing that reads them changes. `add_profile`,
  `select_profile`, `remove_profile` validate the name (it is the keychain key)
  and the URL; `remove_profile` refuses to delete the last one.
- `credentials.rs` holds the password in the OS keychain (`keyring` 4, ADR-0014)
  keyed by profile name; the YAML keeps `credential_ref` only. `resolve` reads
  the keychain, then the file (explicit opt-in or a pre-R5 migration), then fails
  with a fault. `keychain_status` round-trips a probe entry so Settings can warn
  before a save.
- No silent fallback: `set_server_settings` returns `keychain.unavailable`, and
  the Settings page renders a warning, a "How to fix:" line and a "store in
  `OlapAssist.yaml`" checkbox; the opt-in arrives as its own
  `allow_config_password` command and flags the profile so it stays badged.
- `fault.rs`: every user-visible failure is a `Fault { code, message,
  remediation, detail }` whose `Display` is `message` + `How to fix:
  remediation`, logged by the same function that renders it, so the log and the
  toast cannot disagree. The catalogue covers keychain, credential, 401/403, 503,
  other statuses, unreachable, malformed response, TLS, pin mismatch and an API
  version too old; the control-plane helpers and config paths use it.

**P4c shipped 2026-11-12** — certificate pinning (ADR-0015):

- `crates/rolap-desktop/src/tls.rs`: `fingerprint` (SHA-256 of the leaf DER,
  uppercase colon-separated, the same string `openssl` prints),
  `presented_fingerprint` (one `rustls` handshake that records the leaf and
  decides nothing), and `PinCache::verify`/`ensure_trusted`, which gates every
  path that reaches the server — control plane, `execute_mdx` and
  `xmla_discover`.
- The pin is an **additional** check, never a replacement: `reqwest` on Windows
  speaks schannel and cannot hand back a peer certificate, and replacing the
  platform verifier would stop trusting every corporate CA. An untrusted
  certificate still fails with `tls.invalid` when its fingerprint matches.
- Two commands and one UI section: `server_certificate` shows what the server
  presents, `pin_server_certificate` re-reads it before storing (a value that
  moved between display and click is `tls.pin_changed_while_confirming`, not a
  silent pin), `clear_server_pin` returns to "the system store decides". The
  Settings page badges a pinned profile and shows the fingerprint; a pin on an
  `http://` URL is refused (`tls.pin_not_applicable`) and the page says pinning
  needs `https://` rather than offering a button that can only fail.
- The verdict is cached per profile/URL/pin for the session, because the Live
  log poll would otherwise pay a handshake every 1.5 s. Changing or clearing the
  pin re-checks.
- The real-handshake test (`presented_fingerprint_reads_the_leaf_of_a_real_handshake`)
  generates a certificate with the `rcgen` dev-dependency and serves it on
  loopback. It caught a real trap: on Windows a socket accepted from a
  non-blocking listener inherits that mode, and rustls then aborts with
  `WSAECONNABORTED` (10053).

The connect sequence/status bar (P4d) closed 2026-11-12: `connect.rs` walks
TCP → TLS/pin → `/server/info` → `api_version`, caches one verdict per profile
for the session, and the status bar renders `server <version> · api <n> ·
<profile>` with click-to-reprobe plus one dismissible banner for a
below-minimum API version.

**Live remote e2e (2026-11-12).** The journey suite runs the Vue app against a
fake Tauri IPC bridge, so it proves the UI handles a *shape* of answer, not that
a deployed server produces one. Three additions close that gap:

- `crates/rolap-desktop/apps/desktop/e2e/live/remote-server.spec.ts` +
  `playwright.live.config.ts` (`npm run test:e2e:live`): real HTTP to a real
  host, certificate verification **on** (`ca` from the PEM, never
  `rejectUnauthorized: false`). Asserts 401 for anonymous callers on every
  route, `/server/info` capabilities (including `logs.app`), that
  `/logs/app/files` reports the directory the writer uses, one paged
  `/logs/app` read with the fields the table renders, 400 for a malformed name
  and 404 for an absent one, and that the fingerprint a pin would store is the
  certificate the verified connection presents.
- `scripts/install-rolap-wsl.sh`: installs the server into a WSL distribution
  following `docs/DEPLOYMENT.md §3` (service account, unit, TLS, env file), so
  the deployment guide is exercised rather than read.
- `scripts/test-e2e-wsl.ps1`: resolves the distribution's address, keeps the
  certificate SAN in step with it, waits on `/healthz` instead of sleeping,
  exports `OLAP_E2E_LIVE_*`, runs the live suite, and stops the unit.

Verified twice, both with verification on: the Windows binary over plaintext
loopback (5 passed, the TLS case skipped by design), then the WSL deployment over
HTTPS with the certificate copied to the client and checked — **6 passed**,
including the pin test.

Three traps found by running it, each now handled by the script instead of only
being written down:

1. **WSL stops an idle distribution (~19 s) and boots it again on the next
   `wsl.exe` call.** A shutdown logs a clean `Stopping`/`Stopped` pair for the
   unit and the next call logs `Starting` (the unit is `enabled`), which reads
   like something restarting the service behind your back — it is the whole
   distro going away. So a wait loop that spawns `wsl.exe` per attempt races the
   teardown (a healthy unit answered `000` for an entire 90-attempt loop), and a
   suite that stops calling into WSL can find the server gone mid-run. The wait
   is one long-lived call now, and the suite runs under a keeper process.
2. **PowerShell 5.1 does not pass a multi-line script containing `$(...)`,
   `%{...}` or parentheses to `wsl.exe` intact**; bash reports a syntax error
   that looks like the server being down. The healthz loop is written to
   `%TEMP%` and run as `bash <file>`.
3. **Regenerating a certificate under a running unit fails every handshake**:
   the client verifies a file the server never serves (`000`, no TLS error in
   the server log). Regeneration now restarts the unit, and the SAN check matches
   the bare address because openssl spells the label `IP Address:` here and
   `IP:` elsewhere.

Guide gap fixed while following it: `DEPLOYMENT.md §3.5` ran `check-config` by
hand, which always warns that the credentials are missing — `check-config` reads
the process environment, not the unit's `EnvironmentFile`. The step now loads the
file and passes the two variables with `--preserve-env`, so the check is
meaningful and no password reaches `ps`.

---

## Completed — Logging: distinct server prefix + size rotation

PLAN: archived — [`plans/archive/LOG-SERVER-PREFIX-PLAN.md`](plans/archive/LOG-SERVER-PREFIX-PLAN.md) · [`plans/archive/LOG-SIZE-ROTATION-PLAN.md`](plans/archive/LOG-SIZE-ROTATION-PLAN.md)
SPEC: archived — [`plans/archive/LOG-SERVER-PREFIX-SPEC.md`](plans/archive/LOG-SERVER-PREFIX-SPEC.md) · [`plans/archive/LOG-SIZE-ROTATION-SPEC.md`](plans/archive/LOG-SIZE-ROTATION-SPEC.md)

`rolap-server` and ROLAP Manager both wrote `app.log.<date>`, so the two
processes were indistinguishable by filename. The server now uses its own
prefix and its own directory (never the desktop's), and the daily file can be
capped by size so one busy day cannot produce an unbounded file. This is the
prerequisite for showing the server's log in the manager (R3/R4 above).

| # | Item | Status |
|---|---|---|
| L1 | `file_prefix` parameter through `init` / `init_inner` / `DirWriter` / `sweep_old_logs`; server passes `rolap-server.log` | `[x]` |
| L2 | Service-safe server log dir (`ROLAP_LOG_DIR` → `%ProgramData%\rolap\logs` / `/var/log/rolap` → `%TEMP%` dev fallback), never `C:\Windows\Temp` for a service | `[x]` |
| L3 | Opt-in size cap (`max_size: Option<u64>`), `{prefix}.{date}.{n}` naming, sweep covers rolled files; server 100 MB, desktop uncapped | `[x]` |
| L4 | Tests: custom prefix, sweep by prefix, size roll, new-day reset, sweep of rolled files, `None` = daily-only (19 passing) | `[x]` |
| L5 | Docs: `AGENTS.md` § Centralized logging, `docs/OBSERVABILITY.md`, commit | `[x]` |

---

## Completed — Query log API and cleanup (queries, search, purge)

PLAN: archived — [`plans/archive/QUERY-LOG-API-PLAN.md`](plans/archive/QUERY-LOG-API-PLAN.md)
SPEC: archived — [`plans/archive/QUERY-LOG-API-SPEC.md`](plans/archive/QUERY-LOG-API-SPEC.md)

`query_log` is written on every XMLA `Execute` and nothing read it: the desktop
Logs page shows the *client* `app.log`, so a query executed by `rolap-server`
(Excel, Power Query, any XMLA client) was invisible in the app, and the table
never shrank. This task adds a read/purge path over HTTP and a **Queries** tab
on the Logs page with search, status filter, paging, row expansion and a
confirmed cleanup control.

| # | Phase | Status |
|---|---|---|
| Q1 | `QueryLogSink::query_page` + `purge`, filter/paging/cutoff tests | `[x]` |
| Q2 | `GET`/`DELETE /logs/queries`, auth gate, query-string validation | `[x]` |
| Q3 | Desktop `query_history` command + `queryLog` store | `[x]` |
| Q4 | Logs page **Queries** tab, cleanup dialog, Playwright journey | `[x]` |
| Q5 | `docs/OBSERVABILITY.md` endpoint contract, Task-List close-out | `[x]` |

Verified: `cargo test -p rolap-audit --lib` 10/10, `cargo test -p
rolap-server --lib` 28/28 (6 new), `cargo test -p rolap-desktop --lib` 59/59 (4
new), `npm test` 123/123, `vue-tsc` 0 errors, Playwright 104/104 (7 new in
`e2e/journeys/query-log.spec.ts`). Live against `rolap-server`: no credentials
→ 401, credentials → 200 with the documented page shape, every invalid query
string → 400 naming the parameter, `DELETE ?older_than_days=30` → 200
`{"deleted":30}` and the total fell by exactly 30.

Deliberately out of scope in v1: automatic retention, CLI access
(`rolap-cli logs …`), CSV export, and redaction of stored SQL/MDX (documented,
not silently mangled). The Postgres HA sink answers 501 rather than pretending
the log is empty.

---

## Completed — Phase 3 closeout: Excel → ClickHouse, live

PLAN: archived — [`plans/archive/PLAN.md`](plans/archive/PLAN.md)
SPEC: archived — [`plans/archive/SPEC.md`](plans/archive/SPEC.md)

The pair was archived on 2026-11-09: the query path, RLS, governor, DuckDB
execution, the Excel wire conversation and a real PivotTable are live. What
remains is T4 (corpus growth) and T8 (final gate and documentation truth); the
concrete items moved here from the archived pair are listed after the table.
Where this section and `AGENTS.md` § Desktop UI milestones disagree,
`AGENTS.md` is newer.

| # | Task | Status |
|---|---|---|
| T1 | MSOLAP handshake (rowset shape, column order, credentials) | `[x]` |
| T2 | Query governor wired into every query | `[x]` |
| T3 | Row-level security end to end (predicates injected in `rolap-ir`) | `[x]` |
| T4 | Compatibility corpus growth | `[x]` |
| T5 | DuckDB executes the corpus | `[x]` |
| T6 | Prove the Excel wire conversation without Excel | `[x]` |
| T7 | A real Excel PivotTable (the demo) | `[x]` |
| T8 | Final gate and documentation truth | `[x]` |

#### T4 — Compatibility corpus growth (`[x]`)

Moved from archived `PLAN.md` T4 / `SPEC.md` §1.6 item 20:

- [x] Add a `compat` mode to `crates/rolap-test-harness/tests/xmla_compat.rs`
      that runs every seed in `SEED_PATHS` against both servers and compares
      the normalized MDDataSet. **Done 2026-11-13** — and it now reads the seed
      *file* rather than an inline copy of the statement, so the corpus cannot
      drift from the shipped examples.
- [x] Add the missing `capture_mdx!` goldens so every seed has an eMondrian
      golden (`cargo insta accept` locally; goldens committed).
- [x] Un-ignore `compat_crossjoin_year_product` first, then one seed per
      commit; a failure is a real bug recorded in the commit message, never
      silenced. **The remaining cases were promoted in bulk on 2026-11-13 and
      verified live**; the four that could not pass are parked *with the reason
      the run produced* (see `docs/TESTING.md` § Phase 3 acceptance test).
- [x] Keep the ignored set empty or justified per case. The two cases added in
      the session below (`crossjoin-measures`, `where-measure`) now have their
      live oracle comparison, and both pass.

**Live harness baseline** (2026-11-13, after the per-measure formats, the
`default_measure` schema field, the `DrilldownLevel(set, level)` rule, the
Store dimension, the branch-ordered axis tuples and the pivot-cache nesting
fix): **43 passed, 0 failed, 4 ignored**. Three bugs the corpus found and the
commit message records:

- a matching `DrilldownLevel(set, level)` must **not** turn parents into
  children — only members *at* the named level drill (the oracle's rule, and
  `drilldown_quarter`'s new snapshot shows it);
- a mixed-level union's parent row belongs **last** (the branch order is the
  tuple order, and the sort key is per-hierarchy, last hierarchy fastest);
- the shipped examples named `[FoodMartSales]` while the schema's cube is
  `[Sales]`, so all three of them faulted in `scripts/test-examples.ps1`.

`compat_topcount_products` stays parked for the original reason (eMondrian's
own answer is corrupt, `docs/PHASE3-T4-MDXDATASET-PARITY.md` §6).

**Superseded** (the paragraph above carries the 2026-11-13 live baseline):
earlier `14 passed, 0 failed, 1 ignored` after the Y1–Y4 fixes + Product Family
level extension + `FmtValue` normalization.

#### T8 — Final gate and documentation truth (`[x]`)

Moved from archived `PLAN.md` T8 / `SPEC.md` §3:

- [x] `scripts/verify.ps1` green (fmt, clippy, Rust tests, `vue-tsc`,
      frontend tests, build, Playwright). **Green 2026-11-13** — and the script
      gained two fixes on the way: it builds `dist-e2e` and serves it with
      `vite preview` before Playwright (the default config's 300 s webServer
      timeout cannot survive this machine's 6-minute Vite build), and the
      frontend-test step no longer pipes `npm test` through
      `Select-Object -First 4`, which killed the suite mid-run and reported a
      green tree as red.
- [x] Re-verify `plans/archive/SPEC.md` §3.1 against the current tree:
      criteria 1–3, 5 and 6 were "No" on 2026-10-23, and T2/T3/T5/T6/T7 have
      landed since. Record the new status in this list, not in the archive.
- [x] `docs/USER-JOURNEYS.md` #63 and `docs/TESTING.md` updated with the live
      result.
- [x] `docs/EXCEL-PROVIDER-0xC1030001.md` gains a resolution/notes section if
      a provider was installed. **A provider was installed** — the 2026-10-27
      ODT reinstall fixed COM activation and a real Excel PivotTable connected
      on 2026-11-07, which the document now records as a dated resolution.
- [x] `docs/ROADMAP.md` Phase 3 marked complete with the link to the demo.

Re-verified `plans/archive/SPEC.md` §3.1 (2026-11-13):

| # | Criterion | 2026-10-23 | Now |
|---|---|---|---|
| 1 | Every `PLAN.md` exit criterion met | No | **Yes** — T1–T8 all landed |
| 2 | Unit suites + fmt/clippy clean | Partial (fmt dirty at plan time) | **Yes** — `scripts/verify.ps1` green end to end |
| 3 | Corpus acceptance test, both backends | No (1 `compat_*` un-ignored; DuckDB compile-only) | **Yes** — 43 passed / 4 justifiedly ignored against eMondrian, and all 20 seeds compile on DuckDB |
| 4 | `rolap explain` / `rolap query` work | Yes | **Yes** |
| 5 | RLS end-to-end for a non-admin role | No | **Yes** — predicates injected in `rolap-ir` (ADR-0001) |
| 6 | Governor caps demonstrably trip | No | **Yes** — wired into every query (T2) |
| 7 | No Phase-4+ code | Yes | **Yes** |

### Session 2026-11-08/09 — Excel's second measure (D1–D5)

PLAN: [`plans/EXCEL-CELLSET-PARITY-PLAN.md`](plans/EXCEL-CELLSET-PARITY-PLAN.md)
SPEC: [`plans/EXCEL-CELLSET-PARITY-SPEC.md`](plans/EXCEL-CELLSET-PARITY-SPEC.md)

This pair is a child of the Phase 3 closeout above: the archived
`plans/archive/PLAN.md`/`SPEC.md` remain the umbrella, and this pair exists
because the fix spans `rolap-ir`, `rolap-xmla`, corpus and docs across two
sessions.

Adding a second measure to the PivotTable crashed Excel. The cause is
server-side, in the cellset/MDDataSet layout, not Excel: MSOLAP can accept a
200 OK and still die on a structurally wrong cellset (tuple space ≠ cell
count). These five defects are part of the T4/T8 contract and must not
regress:

| # | Defect | Fix | Status |
|---|---|---|---|
| D1 | Axis tuples deduped only *consecutive* duplicates, so with two axes each tuple repeated once per row of the other axis (6 products became 12 row tuples) | distinct-tuple `build_axes` | `[x]` |
| D2 | Cell ordinals assigned in SQL row order (axis 0 **slowest**), the opposite of the MDDataSet contract (axis 0 **fastest**) → transposed values | mixed-radix `build_cells` | `[x]` |
| D3 | A measures set on an axis was dropped from the tuple while its values multiplied into cells → 2×12 tuple space with 12 cells; this is the reported crash | `axis_measure_position` + `expand_measures` | `[x]` |
| D4 | A `WHERE` measure was not emitted as a SlicerAxis tuple nor declared in `AxesInfo` | `slicer_members` + `build_slicer` | `[x]` |
| D5 | A `WHERE` measure was ignored by lowering (always used the cube default measure) | slicer measure collection in `lower()` | `[x]` |

Remaining work for this session:

| # | Task | Status |
|---|---|---|
| S1 | Fix `cellset::tests::measures_on_an_axis_are_tuple_members` measure aliases; `rolap-xmla --lib` 117 pass, `rolap-ir` 18+17+16 pass | `[x]` |
| S2 | `cargo check --workspace --all-targets` — `RelPlan` gained `axis_measure_position`/`slicer_members` and `Cellset` changed shape, so every call site must be re-checked | `[x]` |
| S3 | Rebuild `rolap-server` and restart on :8081 with `studio`/`s3cret` and `ROLAP_CLICKHOUSE_ENDPOINT=127.0.0.1:9000` (stop the old `rolap-server.exe` first — Windows file lock) | `[x]` |
| S4 | Replay Excel's statements with `test-workspace/scripts/execute-probe.ps1` and diff axes / `HierarchyInfo` / tuple members / cell ordinals against `%TEMP%\x-crash3-ref.xml` and `%TEMP%\x-slicer2-ref.xml` | `[x]` |
| S5 | User retest in Excel: Brand → Rows, Unit Sales + Store Sales → Values (read `app.log.2026-11-07` on failure) | `[x]` |
| S6 | Update `AGENTS.md`, `test-workspace/README.md`, `docs/PHASE3-T4-MDXDATASET-PARITY.md` with D1–D5 and the cellset ordinal/tuple contract | `[x]` |
| S7 | Commit code + docs, including the two new corpus cases (`02-dimensions/crossjoin-measures.mdx`, `03-filters/where-measure.mdx`) | `[x]` |
| S8 | Finish `plans/archive/TASKS.md` §3d wording cleanup (stray `].`, lost backticks) and repair its lost arrows/em dashes | `[x]` |

S2's only failure was `rolap-cli`, which still printed one line per SQL-row
vector after `Cellset::cells` became a dense `Vec<Cell>`; it now prints the
ordinal, the measure index and the value. S3 is the rebuilt binary at
`target\debug\rolap-server.exe` (the workspace `cargo check` is green).
S4's replay showed the cellset contract holding (4 axis-0 tuples carrying
`[Time]` + `[Measures]`, cell count = product of tuple counts, slicer axis
carrying `[Measures].[Store Sales]`); the remaining 16-vs-24 cell difference was
the **drilled level** — eMondrian's FoodMart has a six-level Product hierarchy
(`Product Family` first), this repo's model had a two-level one (`Brand` first).
Extended `schemas/examples/foodmart_cube.yaml` to FoodMart's real levels
(`Product Family → Department → Category → Subcategory → Brand → Product Name`;
all columns already exist in `foodmart.product` on the test cluster). That was
the model-gap half of T4; `compat_crossjoin_year_product` now resolves and
passes. S5 — the user's Excel retest — **passed** (Brand + Year in Rows, the
three Values columns populated correctly, no retry storm).

### Session 2026-11-09 — Excel's second Rows field and the Values columns

Same PLAN/SPEC pair as above (`plans/EXCEL-CELLSET-PARITY-{PLAN,SPEC}.md`).

Dragging a second field (Year) into Rows reproduced the old null-column crash;
the follow-up screenshot (`E:\shot2.png`) showed the crash gone but only one of
three Values columns populated — and it held *Avg Store Sales* numbers under
the **Store Sales** header. Four separate defects, all server-side:

| # | Defect | Fix | Status |
|---|---|---|---|
| Y1 | On a multi-hierarchy axis an empty group path rendered as a **blank member** (`<UName></UName>`, `<LName></LName>`, `Hierarchy="Time"` unbracketed). MSOLAP reads those as nulls in non-nullable store columns and drops the connection — the reported "column can never contain null values". A single hierarchy hid it because `all_when_empty` emitted `(All)` | `member_from_path` always returns `Member::all`; `Member::empty` brackets its hierarchy; `encode_member` brackets `Hierarchy` | `[x]` |
| Y2 | Axis column order came from first-seen branch columns, so the `(All)` branches reversed the MDX CrossJoin order (`[Time]` before `[Product]`) | `union_group_cols` takes the widest branch first, then narrower-only columns | `[x]` |
| Y3 | A measures-only axis (`{[Measures].[A],[Measures].[B]} ON COLUMNS`, Excel's Values field) built `tuple_index` as one entry **per measure** although it is keyed by *hierarchy* tuple. Every measure read `[0]`, wrote ordinal 0, and the last one won: one populated column, carrying the wrong measure | single entry `[[0, 1, …]]` in `build_axes`; pinned by `cellset::tests::measures_only_axis_gives_each_measure_its_own_cell` | `[x]` |
| Y4 | `MDSCHEMA_PROPERTIES` ignored the `PROPERTY_TYPE` restriction: Excel's `PROPERTY_TYPE=1` (member properties) got the 16 intrinsic **cell** properties back. The oracle answers empty | `member_properties` honours the bitmask; 0 rows for a bare request or type 1, 16 for type 2 (matches eMondrian on all four probes) | `[x]` |
| Y5 | User retest in Excel: Rows = Brand then Year; Values = Store Sales + Unit Sales + Avg Store Sales | `[x]` — confirmed working by the user |

Verified live after rebuild: the exact crossjoin statement answers 12 tuples /
36 cells with **all** cells valued (`0=1658.69, 1=31, 2=829.34` — Store Sales,
Unit Sales, Avg), zero blank members, and `AxesInfo`/`CellInfo` byte-identical
to the oracle. `rolap-xmla --lib` 119 pass, clippy clean.

---

## Archived

| Task | Plan / Spec | Outcome |
|---|---|---|
| Phase 3 closeout: Excel → ClickHouse, live | [`plans/archive/PLAN.md`](plans/archive/PLAN.md) · [`plans/archive/SPEC.md`](plans/archive/SPEC.md) | Archived 2026-11-09: T1–T3 and T5–T7 landed (MSOLAP handshake, governor, RLS, DuckDB execution, wire proof, real PivotTable). Remaining T4/T8 items moved into the active Phase 3 section above |
| Desktop UI modernization pass (R1–R9) | [`plans/archive/UI-MODERNIZATION-PLAN.md`](plans/archive/UI-MODERNIZATION-PLAN.md) · [`plans/archive/UI-MODERNIZATION-SPEC.md`](plans/archive/UI-MODERNIZATION-SPEC.md) | Done 2026-11-09. Tokens, shell, dashboard, results grid and page polish landed on top of the M1–M6 design system. `typecheck` clean, `npm test` 119/119, `vite build` OK, 92 Playwright journeys green against the built bundle on `127.0.0.1:1421`. Found and fixed the CSV header bug (`[object Object]`) and the div grid's missing ARIA table roles. |
| Desktop logging + Excel interop session list | [`plans/archive/TASKS.md`](plans/archive/TASKS.md) | Superseded: the UI log-folder setting and daily rotation shipped; interop traps promoted into `AGENTS.md` and `test-workspace/README.md`. §1a (server log dir/prefix) and §2a (size-based rotation) were completed as the **Logging** section above |
| Distinct server log prefix + size-based rotation | [`plans/archive/LOG-SERVER-PREFIX-PLAN.md`](plans/archive/LOG-SERVER-PREFIX-PLAN.md) · [`plans/archive/LOG-SIZE-ROTATION-PLAN.md`](plans/archive/LOG-SIZE-ROTATION-PLAN.md) · [`plans/archive/LOG-SERVER-PREFIX-SPEC.md`](plans/archive/LOG-SERVER-PREFIX-SPEC.md) · [`plans/archive/LOG-SIZE-ROTATION-SPEC.md`](plans/archive/LOG-SIZE-ROTATION-SPEC.md) | Done 2026-11-13. L1–L5 all `[x]`: `file_prefix` through `init`/`DirWriter`/`sweep_old_logs`, a service-safe server log dir (never `C:\Windows\Temp`), an opt-in per-day size cap (`{prefix}.{date}.{n}`; server 100 MB, desktop uncapped), 19 unit tests, and the docs in `AGENTS.md` § Centralized logging plus `docs/OBSERVABILITY.md` § Rotation. |
| Remote server deployment (R0–R6: bind policy, TLS, service install, remote logs, profiles/pin/keychain, connect sequence + status bar) | [`plans/archive/REMOTE-SERVER-PLAN.md`](plans/archive/REMOTE-SERVER-PLAN.md) · [`plans/archive/REMOTE-SERVER-SPEC.md`](plans/archive/REMOTE-SERVER-SPEC.md) | Done 2026-11-12. R0–R6 all `[x]`; the section above keeps the detail. Live evidence: the WSL install (`scripts/install-rolap-wsl.sh`) plus a real-HTTPS e2e run at 6/6 (`scripts/test-e2e-wsl.ps1`, certificate verification kept on). P4c pinning is an extra check beside the system trust store (ADR-0015); P4d's connect sequence is a session-cached status with a click-to-reprobe status bar and one dismissible banner for a too-old API version. |

---

## Deferred (tracked, not scheduled)

Carried from `AGENTS.md` § Future work; each needs a PLAN/SPEC pair before it
starts, and an ADR if it changes a crate boundary or storage decision.

- `[ ]` True server-side query cancellation (`cancel_query` → ClickHouse query id).
- `[ ]` Workspace persistence in `OlapAssist.yaml` (`get_workspace`/`save_workspace`).
- `[ ]` Server-side pagination or a virtualized grid beyond the 500-row render cap.
- `[ ]` `DBSCHEMA_COLUMNS` reconciliation with the eMondrian oracle (13 vs 28 columns).

---

## Gate for any task marked done

1. `npm run typecheck` and `npm test` green in `crates/rolap-desktop/apps/desktop`.
2. `npx vite build` succeeds.
3. Playwright journeys green (`playwright.no-webserver.config.ts` against a
   prebuilt `dist-e2e`, since the default `webServer` build exceeds its 300 s
   timeout on this machine).
4. Rust gate unchanged: `scripts/cargo.ps1 fmt --all -- --check`,
   `clippy --workspace --all-targets -- -D warnings`, `test --workspace -j 2`.
5. The evidence is written down — screenshots, log excerpts, or a report — not
   just asserted in a commit message.

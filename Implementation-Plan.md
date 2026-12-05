# ROLAP V2 Master Implementation Plan

**Last updated:** 2026-12-04
**North Star:** Help classic Excel & Power BI / Power Query users perform SSAS-style semantic cube analysis directly over modern data platforms (ClickHouse, StarRocks, Apache Doris, Apache Iceberg, DuckDB) with zero ETL bloat.
**Architectural Center:** [`docs/architecture.md` / `ADR-0001`](docs/adr/0001-olap-ir-as-architectural-center.md) · [`ADR-0016`](docs/adr/0016-duckdb-hybrid-lakehouse-federation.md) · [`ADR-0017`](docs/adr/0017-multi-catalog-datasource-registry.md) · [`ADR-0019`](docs/adr/0019-centralized-log-and-audit-manager.md) · [`ADR-0021`](docs/adr/0021-starrocks-and-iceberg-rest-maintenance.md) · [`ADR-0022`](docs/adr/0022-central-event-dispatcher-and-log-correlation.md) · [`ADR-0023`](docs/adr/0023-declarative-olap-shorthands-and-drillthrough-in-ir.md) · [`ADR-0024`](docs/adr/0024-governed-mcp-pgwire-and-browser-pivot.md) · [`ADR-0025`](docs/adr/0025-tiered-licensing-and-eval-ladder.md)
**Master Tracker:** [`Task-List.md`](Task-List.md)

---

## 1. Executive Summary & Current Status

`rolap-server` + `OlapAssist Studio` is evolving from a single-ClickHouse XMLA bridge into an **SSAS-style semantic middleware workbench** across ClickHouse, StarRocks, Doris, and Apache Iceberg (via DuckDB v2):

- **Path A (Native MPP OLAP Pushdown):** `ClickHouse`, `Apache Doris`, and `StarRocks` receive engine-native dialect SQL compiled from `rolap-ir`.
- **Path B (DuckDB v2 Lakehouse & Cross-Source Federation):** `DuckDbPool` (`iceberg`, `delta`, `httpfs`, `parquet`, `ducklake`) handles Lakehouse catalogs (including **Iceberg REST Catalogs**) and cross-engine star joins with strict `rolap-governor` memory/row limits.
- **BI & Agent Client Surfaces (All compiled through `rolap-ir` + `ADR-0001` RLS):**
  - **Excel PivotTables:** Native `/xmla` Level 2 MDX (`Discover`, `Execute`, and `DRILLTHROUGH [MAXROWS N]`) + `.odc` live connection downloads.
  - **Browser Pivot Builder (`Query.vue` / `PivotMatrix.vue`):** Interactive 4-zone (`Filters`, `Columns`, `Rows`, `Values`) cross-tab matrix, cell-click **Drillthrough**, clean zero-dependency OOXML **`.xlsx` / `.odc` / `.csv` export**, and **RLS-re-evaluated Share Links** (`POST /pivot/reports`).
  - **Power Query & Power BI Immediate Bridge (`POST /semantic/query`):** Zero-driver HTTP JSON/CSV semantic endpoint + generated Power Query M script (`Web.Contents`).
  - **Governed MCP Server (`crates/rolap-mcp` / `POST /mcp`):** JSON-RPC 2.0 `list_cubes`, `describe_cube`, `query_cube`, `drillthrough_cube` for Claude/Cursor agents with zero SQL injection or RLS bypass.
  - **PostgreSQL Wire v3 BI Endpoint (`crates/rolap-pgwire`):** Virtual cube-as-table SQL endpoint for Grafana, DBeaver, Tableau, and Metabase translated into `rolap-ir`.
  - **Power BI Dual-Track (`P3`):** Arrow Flight SQL DirectQuery (`rolap-flight`) + XMLA Level 3 Tabular/DAX (`rolap-dax`).
- **Central Event Dispatcher, Control Plane & Durable Tasks:** Non-blocking `EventDispatcher` (`rolap-audit`) + frontend `eventDispatcher.ts` bridge correlating `event_id` and `request_id` across operational logs, `query_log`, and `system_events`, strictly isolated from read-only `/xmla` query paths.

### Snapshot of Completed Code vs. Verification Status

| Area | Code State | Verification State |
|---|---|---|
| **P0 Observability & Cache** (`rolap-cache` Moka L0–L3, `CentralAuditManager`, `InFlightRegistry` + `/queries/{id}/cancel`, Dashboard/Logs UI) | Written on disk | Frontend verified (`169` unit tests, `vue-tsc`, `vite build`); Rust crates awaiting host `cargo` run |
| **P0.6 Central Event Dispatcher & Correlation** (`EventDispatcher` ring/broadcast/persist, `/logs/events/stream` SSE, frontend `eventDispatcher.ts`, `event_type` Logs filtering) | Implementing now | Active milestone (`CENTRAL-EVENT-DISPATCHER-*`) |
| **P1.1–P1.3 Hybrid Engines & Audit** (`DorisConnector`, `StarRocksConnector`, `rolap-sql` dialects, `DuckDbPool`, `CatalogRegistry`/`DatasourceRegistry`, `PostgresSink` parity, SQL `request_id` tagging, retention) | Written on disk | Rust workspace awaiting host `scripts/cargo.ps1` run |
| **Dev Compose Lakehouse + StarRocks** (`docker/docker-compose.dev.yml`, `test-workspace/docker-compose.test.yml --profile lakehouse`, `RustFS` + `Polaris 1.9.0` + `DuckDB 2.0` + `StarRocks` single nodes) | Written on disk | Python & shell checks verified; Docker bring-up pending host run |
| **P1.4 Main Connections, Degenerate/Date Dimensions & Power Query Bridge** | Written + extending | Integrating OLAP Shorthands (`offset`, `offset_key`, `exclude_dimensions`, `semi_additive`, `folder`, `hidden`), SQL View Import & `DRILLTHROUGH` |
| **P1.6 Browser Pivot, Share Links & `.xlsx`/`.odc` Export** | Implementing now | Active milestone (`BROWSER-PIVOT-SHARE-XLSX-*`) |
| **P1.7 Governed MCP & PG-Wire BI Endpoints** | Implementing now | Active milestone (`GOVERNED-MCP-PGWIRE-*`) |

---

## 2. Priority 1.4 & Audited XLTable Gaps — Core SSAS Experience

1. **Starter Templates Aligned to Runnable Sandbox (`templates/connections/`):**
   - `starrocks.olapassist.yaml`, `starrocks.rolap.toml`, `starrocks_cube.yaml` (bound directly to `rolap_sales.{orders,customers,products}`).
   - `iceberg-rest.olapassist.yaml`, `iceberg-rest.rolap.toml`, `iceberg_cube.yaml` (bound directly to `lake.sales.{orders,customers,products}`), `iceberg-maintenance-duckdb-v2.sql`.
2. **Degenerate Dimensions & Derived Date Hierarchies (`rolap-semantic` → `rolap-ir` → `rolap-sql`):**
   - Optional `Dimension.table` / `Dimension.join` defaulting to `cube.fact_table` and `Level.time_part` (`year`, `quarter`, `month`, `day`) generating cross-dialect calendar hierarchies with zero ETL `dim_date` tables.
3. **Declarative OLAP Shorthands & Governed `DRILLTHROUGH` ([`OLAP-SHORTHANDS-DRILLTHROUGH-PLAN.md`](plans/OLAP-SHORTHANDS-DRILLTHROUGH-PLAN.md)):**
   - Measure `folder`, `hidden`, `offset` + partition-pruning `offset_key` (`is_calendar`/`py_day_column`), `exclude_dimensions` (`% of Parent` / `% of Total`), and true per-entity `semi_additive` (`last_non_empty`, `last_period_day`, `first_non_empty`).
   - SQL `SELECT` View Import in `CubeWizard` (`parseSqlSelectToDraft`) turning pasted SQL joins/aggregates into cube drafts immediately.
   - `DRILLTHROUGH [MAXROWS N]` parsed in `rolap-mdx`, lowered via `rolap-ir` with mandatory `ADR-0001` RLS + `rolap-governor` row caps, exposed over `/xmla` and `POST /semantic/drillthrough`.
4. **Browser Pivot Matrix, Clean `.xlsx`/`.odc` & Share Links ([`BROWSER-PIVOT-SHARE-XLSX-PLAN.md`](plans/BROWSER-PIVOT-SHARE-XLSX-PLAN.md)):**
   - 4-zone Studio Pivot Builder (`PivotMatrix.vue`), cell-click drillthrough drawer, pure OOXML `.xlsx` + live MSOLAP `.odc` downloads, and RLS-safe server report sharing (`/pivot/reports`).
5. **Governed MCP & PG-Wire BI Endpoints ([`GOVERNED-MCP-PGWIRE-PLAN.md`](plans/GOVERNED-MCP-PGWIRE-PLAN.md)):**
   - `crates/rolap-mcp` (`/mcp` JSON-RPC + stdio) and `crates/rolap-pgwire` (virtual cube-as-table PostgreSQL v3 server) compiling exclusively through `rolap-ir` (`ADR-0001`) + `EventDispatcher`.

---

## 3. Priority 1.5 — Studio Live Sync & Visual Cube Workbench

1. **No-TOML Server Sync:** Add `POST /datasources`, `POST /catalogs`, and `POST /schema/publish` so adding StarRocks/Iceberg connections or cubes in Studio updates the live `rolap-server` without manual restarts.
2. **OLAP IR Analytical Depth (`plans/OLAP-IR-SQL-DEPTH-PLAN.md`):** Multi-hop snowflake & M2M joins, `YTD`/`ParallelPeriod`, `Filter()`/`HAVING`, MV routing.
3. **Visual Cube Designer & Connected Workbench (`plans/STUDIO-VISUAL-DESIGNER-UX-PLAN.md`):** Bidirectional `VueFlow` ER/Star-Schema canvas ↔ YAML, live physical schema introspection (`information_schema` / ClickHouse `system.columns` / DuckDB `SHOW ALL TABLES`), and `.pbids` / Power Query M onboarding wizards.
4. **Cross-Engine Golden Parity Matrix:** Run identical semantic queries across ClickHouse, StarRocks, and Polaris Iceberg (`DuckDB v2`) to validate identical results and numeric/date types.

---

## 4. Priority 2 — Optional Lakehouse Ops Safeguard (Iceberg Maintenance, Durable Tasks & Audit Hardening)

Iceberg maintenance and durable job tracking serve analysts by preventing small-file/delete-file read slowdowns on Lakehouse cubes while remaining strictly opt-in and isolated from `/xmla`:

1. **Iceberg Health & Guarded Maintenance ([`plans/ICEBERG-MAINTENANCE-STARROCKS-PLAN.md`](plans/ICEBERG-MAINTENANCE-STARROCKS-PLAN.md)):**
   - Read-only `GET /lakehouse/iceberg/tables` and `GET /lakehouse/iceberg/snapshots` via DuckDB v2 `iceberg_snapshots()` / `iceberg_metadata()`.
   - Guarded `POST /lakehouse/iceberg/maintenance` (`compact_data_files`, `expire_snapshots`, `remove_orphan_files`, `rewrite_manifests`) requiring `dry_run` preview + retention floors (`>= 24h` snapshots, `>= 72h` orphans).
2. **Durable Task Engine (`rolap-audit` + `rolap-server`):**
   - `durable_tasks` table across `TursoSink` and `PostgresSink` with idempotency keys, `lease_expires_at` heartbeats, `CancellationToken` support, startup `stale_recovered` sweep emitting `EventType::TaskRecovered`, and `/tasks/*` endpoints.
3. **Centralized Log & Audit Hardening ([`plans/CENTRALIZED-LOG-AUDIT-MANAGER-PLAN.md`](plans/CENTRALIZED-LOG-AUDIT-MANAGER-PLAN.md) · [`plans/CENTRAL-EVENT-DISPATCHER-PLAN.md`](plans/CENTRAL-EVENT-DISPATCHER-PLAN.md)):**
   - Expanded `EventType` variants (`DrillthroughExecuted`, `PivotReportShared`, `PivotReportExported`, `SqlViewImported`, `McpToolCalled`, `PgWireQueryExecuted`, `LakehouseMaintenance`, `ConnectionProbed`, `Task*`), scheduled periodic `audit_retention_purge`, `GET /logs/{queries,events}/export?format=csv|jsonl`, SSE live stream `/logs/events/stream`, and optional `ROLAP_OTEL_ENDPOINT` trace bridge.

---

## 5. Priority 3 — Native Power BI DirectQuery & Tabular/DAX Track

- **Plan:** [`plans/POWERBI-TABULAR-DAX-PLAN.md`](plans/POWERBI-TABULAR-DAX-PLAN.md)
- Track 1: `crates/rolap-flight` Arrow Flight SQL DirectQuery + `.mez`/`.pbids`.
- Track 2: `crates/rolap-dax` + XMLA Level 3 `TMSCHEMA_*` / `ms-binxml` Live Connection + OIDC/JWT dynamic RLS binding.

---

## 6. Verification Runbook

### Windows Host (Rust / MSVC + Cargo)
```powershell
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test --workspace
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-audit --features postgres
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 run -p rolap-server -- check-config --config templates/connections/starrocks.rolap.toml
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 run -p rolap-server -- check-config --config templates/connections/iceberg-rest.rolap.toml
```

### Dev Compose Sandbox (ClickHouse + StarRocks + RustFS + Polaris + DuckDB 2.x)
```powershell
docker compose -f docker/docker-compose.dev.yml up -d --build
docker compose -f docker/docker-compose.dev.yml logs -f duckdb
```

### Frontend / Studio Verification (Linux Container or Windows)
```bash
npm --prefix crates/rolap-desktop/apps/desktop test
npm --prefix crates/rolap-desktop/apps/desktop run typecheck
npm --prefix crates/rolap-desktop/apps/desktop run build
```

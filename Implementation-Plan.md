# ROLAP V2 Master Implementation Plan

**Last updated:** 2026-12-04
**North Star:** Help classic Excel & Power BI / Power Query users perform SSAS-style semantic cube analysis directly over modern data platforms (ClickHouse, StarRocks, Apache Doris, Apache Iceberg, DuckDB) with zero ETL bloat.
**Architectural Center:** [`docs/architecture.md` / `ADR-0001`](docs/adr/0001-olap-ir-as-architectural-center.md) · [`ADR-0016`](docs/adr/0016-duckdb-hybrid-lakehouse-federation.md) · [`ADR-0017`](docs/adr/0017-multi-catalog-datasource-registry.md) · [`ADR-0019`](docs/adr/0019-centralized-log-and-audit-manager.md) · [`ADR-0021`](docs/adr/0021-starrocks-and-iceberg-rest-maintenance.md)
**Master Tracker:** [`Task-List.md`](Task-List.md)

---

## 1. Executive Summary & Current Status

`rolap-server` + `OlapAssist Studio` is evolving from a single-ClickHouse XMLA bridge into an **SSAS-style semantic middleware workbench** across ClickHouse, StarRocks, Doris, and Apache Iceberg (via DuckDB v2):

- **Path A (Native MPP OLAP Pushdown):** `ClickHouse`, `Apache Doris`, and `StarRocks` receive engine-native dialect SQL compiled from `rolap-ir`.
- **Path B (DuckDB v2 Lakehouse & Cross-Source Federation):** `DuckDbPool` (`iceberg`, `delta`, `httpfs`, `parquet`, `ducklake`) handles Lakehouse catalogs (including **Iceberg REST Catalogs**) and cross-engine star joins with strict `rolap-governor` memory/row limits.
- **BI Client Surfaces:**
  - **Excel PivotTables:** Native `/xmla` Level 2 MDX (`Discover` + `Execute`).
  - **Power Query & Power BI Immediate Bridge (`POST /semantic/query`):** Zero-driver HTTP JSON/CSV semantic endpoint compiled through `rolap-ir` (enforcing `ADR-0001` RLS) + generated Power Query M script (`Web.Contents`).
  - **Power BI Dual-Track (`P3`):** Arrow Flight SQL DirectQuery (`rolap-flight`) + XMLA Level 3 Tabular/DAX (`rolap-dax`).
- **Control Plane, Durable Tasks, & Centralized Log/Audit Manager:** Strictly isolated from read-only `/xmla` MDX execution; manages schema validation/reload, live datasource sync, optional Iceberg maintenance durable tasks, query/event audit logs, and structured operational logs correlated by `request_id`.

### Snapshot of Completed Code vs. Verification Status

| Area | Code State | Verification State |
|---|---|---|
| **P0 Observability & Cache** (`rolap-cache` Moka L0–L3, `CentralAuditManager`, `InFlightRegistry` + `/queries/{id}/cancel`, Dashboard/Logs UI) | Written on disk | Frontend verified (`151` unit tests, `vue-tsc`, `vite build`); Rust crates awaiting host `cargo` run |
| **P1.1–P1.3 Hybrid Engines & Audit** (`DorisConnector`, `StarRocksConnector`, `rolap-sql` dialects, `DuckDbPool`, `CatalogRegistry`/`DatasourceRegistry`, `PostgresSink` parity, SQL `request_id` tagging, retention) | Written on disk | Rust workspace awaiting host `scripts/cargo.ps1` run |
| **Dev Compose Lakehouse + StarRocks** (`docker/docker-compose.dev.yml`, `test-workspace/docker-compose.test.yml --profile lakehouse`, `RustFS` + `Polaris 1.9.0` + `DuckDB 2.0` + `StarRocks` single nodes) | Written on disk | Python & shell checks verified; Docker bring-up pending host run |
| **P1.4 Main Connections, Degenerate/Date Dimensions & Power Query Bridge** | Implementing now | In progress |

---

## 2. Priority 1.4 — Core SSAS Experience Across StarRocks, Iceberg REST & Power Query

1. **Starter Templates Aligned to Runnable Sandbox (`templates/connections/`):**
   - `starrocks.olapassist.yaml`, `starrocks.rolap.toml`, `starrocks_cube.yaml` (bound directly to `rolap_sales.{orders,customers,products}`).
   - `iceberg-rest.olapassist.yaml`, `iceberg-rest.rolap.toml`, `iceberg_cube.yaml` (bound directly to `lake.sales.{orders,customers,products}`), `iceberg-maintenance-duckdb-v2.sql`.
2. **Degenerate Dimensions & Derived Date Hierarchies (`rolap-semantic` → `rolap-ir` → `rolap-sql`):**
   - Allow `Dimension.table` and `Dimension.join` to be optional (defaulting to `cube.fact_table` with no join required) so modern event/fact attributes (`status`, `channel`, `payment_method`) work as first-class SSAS dimensions.
   - Allow `Level.time_part` (`year`, `quarter`, `month`, `day`) on timestamp/date columns so raw `order_ts` columns generate cross-dialect `Year -> Quarter -> Month` drilldowns across ClickHouse, StarRocks, Doris, and DuckDB without ETL `dim_date` tables.
3. **Typed Desktop & Server Connection Profiles (`starrocks` & `iceberg_rest`):**
   - Extend `DatabaseConfig` (`crates/rolap-desktop/src/config.rs`) with `options: BTreeMap<String, String>` and accept `clickhouse`, `starrocks`, `iceberg_rest`, and `duckdb` in `AssistConfig::validate`.
   - Extend `DatasourceFileEntry` (`crates/rolap-server/src/config.rs`) with optional `[datasources.options]` forwarded into `DuckDbConfig` (`httpfs` + `iceberg` secret/catalog setup).
   - Engine-aware `probe_database` dispatching `starrocks` to FE HTTP SQL (`:8030`) and `iceberg_rest` to REST `/v1/config` / healthcheck rather than ClickHouse `:8123`.
   - Studio `Connections.vue` + `stores/connections.ts` supporting **StarRocks** and **Iceberg REST (DuckDB v2)** with one-click template prefill while keeping secrets out of the WebView.
4. **Immediate Power Query & Power BI HTTP Bridge (`POST /semantic/query`):**
   - Authenticated control-plane route accepting `{ catalog, cube, measures, group_by, filters, limit, format: "json" | "csv" | "powerquery_m" }`.
   - Compiles via `rolap-ir` (synthesizing a resolved query / enforcing `ADR-0001` RLS + `rolap-governor` limits + `InFlightRegistry` cancellation + `query_log` audit recording) and returns clean flat tabular JSON/CSV or copyable Power Query `Web.Contents` M code.

---

## 3. Priority 1.5 — Studio Live Sync & Visual Cube Workbench

1. **No-TOML Server Sync:** Add `POST /datasources`, `POST /catalogs`, and `POST /schema/publish` so adding StarRocks/Iceberg connections or cubes in Studio updates the live `rolap-server` without manual restarts.
2. **OLAP IR Analytical Depth (`plans/OLAP-IR-SQL-DEPTH-PLAN.md`):** Multi-hop snowflake & M2M joins, `YTD`/`ParallelPeriod`, `Filter()`/`HAVING`, semi-additive measures, MV routing.
3. **Visual Cube Designer & Connected Workbench (`plans/STUDIO-VISUAL-DESIGNER-UX-PLAN.md`):** Bidirectional `VueFlow` ER/Star-Schema canvas ↔ YAML, live physical schema introspection (`information_schema` / ClickHouse `system.columns` / DuckDB `SHOW ALL TABLES`), connected `Explorer` → `PivotShelf` → `FilterBuilder` → `Pivot Matrix`, and `.odc` / `.pbids` / Power Query M onboarding wizards.
4. **Cross-Engine Golden Parity Matrix:** Run identical semantic queries across ClickHouse, StarRocks, and Polaris Iceberg (`DuckDB v2`) to validate identical results and numeric/date types.

---

## 4. Priority 2 — Optional Lakehouse Ops Safeguard (Iceberg Maintenance, Durable Tasks & Audit Hardening)

Iceberg maintenance and durable job tracking serve analysts by preventing small-file/delete-file read slowdowns on Lakehouse cubes while remaining strictly opt-in and isolated from `/xmla`:

1. **Iceberg Health & Guarded Maintenance ([`plans/ICEBERG-MAINTENANCE-STARROCKS-PLAN.md`](plans/ICEBERG-MAINTENANCE-STARROCKS-PLAN.md)):**
   - Read-only `GET /lakehouse/iceberg/tables` and `GET /lakehouse/iceberg/snapshots` via DuckDB v2 `iceberg_snapshots()` / `iceberg_metadata()`.
   - Guarded `POST /lakehouse/iceberg/maintenance` (`compact_data_files`, `expire_snapshots`, `remove_orphan_files`, `rewrite_manifests`) requiring `dry_run` preview + retention floors (`>= 24h` snapshots, `>= 72h` orphans).
2. **Durable Task Engine (`rolap-audit` + `rolap-server`):**
   - `durable_tasks` table across `TursoSink` and `PostgresSink` with idempotency keys, `lease_expires_at` heartbeats, `CancellationToken` support, startup `stale_recovered` sweep emitting `EventType::TaskRecovered`, and `/tasks/*` endpoints.
3. **Centralized Log & Audit Hardening ([`plans/CENTRALIZED-LOG-AUDIT-MANAGER-PLAN.md`](plans/CENTRALIZED-LOG-AUDIT-MANAGER-PLAN.md)):**
   - Expanded `EventType` variants (`LakehouseMaintenance`, `ConnectionProbed`, `Task*`), scheduled periodic `audit_retention_purge`, `GET /logs/{queries,events}/export?format=csv|jsonl`, and optional `ROLAP_OTEL_ENDPOINT` trace bridge.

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

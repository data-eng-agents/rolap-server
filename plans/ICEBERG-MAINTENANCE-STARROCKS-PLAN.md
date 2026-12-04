# StarRocks & Iceberg REST (+ DuckDB v2 Maintenance) Main Connections — Plan

**Status:** proposed (templates drafted; awaiting implementation phases)
**ADR:** [`docs/adr/0021-starrocks-and-iceberg-rest-maintenance.md`](../docs/adr/0021-starrocks-and-iceberg-rest-maintenance.md) · [`ADR-0016`](../docs/adr/0016-duckdb-hybrid-lakehouse-federation.md) · [`ADR-0017`](../docs/adr/0017-multi-catalog-datasource-registry.md) · [`ADR-0019`](../docs/adr/0019-centralized-log-and-audit-manager.md)
**Scope:** `templates/connections/`, `crates/rolap-connector`, `crates/rolap-server`, `crates/rolap-desktop` (Rust + Vue), `test-workspace/`.
**Companions:** [`ICEBERG-MAINTENANCE-STARROCKS-SPEC.md`](ICEBERG-MAINTENANCE-STARROCKS-SPEC.md).

---

## 1. Problem

1. Although `StarRocksConnector` and `DuckDbPool` exist in `rolap-connector` (`P1`), **desktop and configuration UX still treat ClickHouse as the only real main connection**:
   - `crates/rolap-desktop/src/config.rs` (`AssistConfig::validate`) rejects any `db_type` other than `clickhouse` or `duckdb`.
   - `crates/rolap-desktop/apps/desktop/src/stores/connections.ts` exposes only `DB_TYPES = [{ value: 'clickhouse', label: 'ClickHouse' }]`.
   - `crates/rolap-desktop/src/commands/mod.rs` (`probe_database` / `probe_connection`) assumes ClickHouse HTTP port mapping (`9000 -> 8123`, `/?query=SELECT%201`).
   - `crates/rolap-server/src/validate.rs` (`PhysicalCatalog`) probes ClickHouse `system.tables` / `system.columns` rather than engine-aware introspection for StarRocks (`information_schema`) or DuckDB Iceberg (`iceberg` extension catalogs).
2. There are no **starter templates** for `StarRocks` or `Iceberg REST (via DuckDB v2)` covering `OlapAssist.yaml`, `rolap.toml`, semantic cube YAML, and DuckDB v2 `iceberg` session SQL.
3. Data engineering teams adopting Iceberg REST catalogs (Apache Polaris, Lakekeeper, Tabular, AWS Glue REST, Unity) need **Iceberg table health diagnostics and maintenance** (snapshot aging, small-file bloat inspection, compaction, snapshot expiration, orphan cleanup) without leaving `OlapAssist Studio` — while preserving strict read-only guarantees on the MDX/XMLA query path.

## 2. Principle

> **Two clean connection tracks, one unified Studio experience:**
> - **StarRocks** = Path A native MPP OLAP connection (FE HTTP `:8030` / MySQL `:9030` / Flight SQL + `information_schema` L4 checks + StarRocks MV/rollup-ready cube templates).
> - **Iceberg REST (DuckDB v2)** = Path B analytical connection (`httpfs` + `iceberg` extensions, scoped secrets, `ATTACH ... TYPE iceberg`) **plus** an audited, dry-run-first **Iceberg Maintenance Plane** isolated from `/xmla`.

## 3. Phases

### Phase 0 — Templates & Architecture Contract (Current Drafts)
- Publish starter connection & cube templates in `templates/connections/`:
  - `starrocks.olapassist.yaml` & `starrocks.rolap.toml` & `starrocks_cube.yaml`
  - `iceberg-rest.olapassist.yaml` & `iceberg-rest.rolap.toml` & `iceberg_cube.yaml`
  - `iceberg-maintenance-duckdb-v2.sql`
- Lock contract in `ADR-0021`, `ICEBERG-MAINTENANCE-STARROCKS-PLAN.md`, `ICEBERG-MAINTENANCE-STARROCKS-SPEC.md`, and `Task-List.md`.

### Phase 1 — Typed Connection Profiles & Secret-Safe Config (`rolap-desktop`, `rolap-server`)
- Extend `DatabaseConfig` in `crates/rolap-desktop/src/config.rs` (backwards-compatible with existing `clickhouse` entries):
  - Accept `db_type`: `"clickhouse" | "starrocks" | "iceberg_rest" | "duckdb"` in `AssistConfig::validate`.
  - Add optional typed `options: BTreeMap<String, String>` (or `ConnectionOptions`) for `catalog_uri`, `warehouse`, `s3_endpoint`, `s3_region`, `s3_url_style`, `oauth2_server_uri`, `auth_mode` (`oauth2` | `bearer` | `sigv4` | `none`), `protocol` (`http` | `mysql` | `flight_sql`), and `maintenance_enabled` (`bool`, default `false`).
  - Keep secrets (`password`, bearer tokens, OAuth2 `client_secret`, S3 `secret_access_key`) in OS keychain / `password_ref` env vars — never returned by `list_databases` or `GET /datasources`.
- Support loading `[[datasources]]` `options` into `DatasourceConfig.options` in `crates/rolap-server/src/config.rs` and `pipeline.rs`.

### Phase 2 — StarRocks as Main Connection (`rolap-connector`, `rolap-server`, `rolap-desktop`)
- **Engine-aware probe (`probe_database`):**
  - When `db_type == "starrocks"`: probe StarRocks FE HTTP SQL (`POST /api/v1/catalogs/default_catalog/databases/{db}/sql` with `SELECT 1`) using `StarRocksConnector::health_check()` (with HTTP status + credential remediation via `Fault::`).
- **Physical catalog L4 introspection (`rolap-server/src/validate.rs`):**
  - Dispatch `PhysicalCatalog` table/column existence checks by backend dialect (`clickhouse` `system.columns` vs `starrocks` `information_schema.columns` via `DatabaseConnector::introspect_schema()`).
- **Studio Connections UI (`connections.ts`, `Connections.vue`):**
  - Add `StarRocks` to `DB_TYPES` with sensible defaults (port `8030`, database `analytics`, "Load StarRocks template" quick-fill button).
  - Add StarRocks test container / compose profile in `test-workspace/` for live SQL parity and L4 validation tests.

### Phase 3 — Iceberg REST via DuckDB v2 (`rolap-connector`, `rolap-server`, `rolap-desktop`)
- **DuckDB v2 Iceberg Session Builder (`crates/rolap-connector/src/duckdb.rs`):**
  - Extend `DuckDbConfig` and `pipeline.rs` (`build_connector_for` for `DatasourceKind::IcebergRest`) to automatically configure:
    1. `INSTALL/LOAD httpfs` and `LOAD iceberg` (respecting `extension_directory` for offline setups).
    2. Scoped `CREATE OR REPLACE SECRET` blocks (`TYPE iceberg` for REST OAuth2/Bearer tokens, `TYPE s3` for MinIO/S3/R2 object-store access) built safely with SQL string escaping and stripped from all tracing/log outputs (`rolap_logging::redact_secret`).
    3. Catalog `ATTACH '<warehouse>' AS <catalog_alias> (TYPE iceberg, ENDPOINT '<rest_uri>', ...)` so semantic models can address tables cleanly as `<catalog_alias>.<namespace>.<table>`.
- **Engine-aware probe & L4 introspection:**
  - `probe_database` for `iceberg_rest`: verify DuckDB `iceberg` + `httpfs` extensions load, validate REST catalog `ATTACH` / `/v1/config` reachability, and return discovered namespaces/table count.
  - `PhysicalCatalog` L4 checks verify attached Iceberg tables/columns exist via `DESCRIBE` / `duckdb_columns()`.
- **Studio Connections UI:**
  - Add `Iceberg REST (DuckDB v2)` (`iceberg_rest`) to `DB_TYPES` with connection form fields for REST Catalog URI, Warehouse name/prefix, S3 Endpoint & Region, Auth Mode, and "Load Iceberg REST template" quick-fill.

### Phase 4 — Iceberg Diagnostics & Maintenance Control Plane (`rolap-connector`, `rolap-server`, Studio)
- **Read-only Iceberg Health Inspector (DuckDB v2):**
  - Query `iceberg_snapshots(<table_uri_or_ref>)` and `iceberg_metadata(<table_uri_or_ref>)` to surface:
    - Snapshot count, oldest/newest snapshot age, manifest file count
    - Data file count vs average file size (small-file bloat indicator)
    - Equality/positional delete-file count (read-amplification indicator)
- **Guarded Maintenance Operations (Control Plane, NOT `/xmla`):**
  - Authenticated endpoints on `rolap-server`:
    - `GET /lakehouse/iceberg/tables` — list Iceberg tables from attached REST catalog + health metrics
    - `GET /lakehouse/iceberg/snapshots?datasource=...&table=...` — snapshot timeline + file stats
    - `POST /lakehouse/iceberg/maintenance` — validate `{ datasource, table, action, dry_run, options }`:
      - When `dry_run: true`, compute & return target snapshot/file plan synchronously.
      - When `dry_run: false`, enqueue a **durable task** (`rolap-audit` `durable_tasks` table with unique active `idempotency_key` on `(datasource, table, action)` so server restarts cannot create duplicate or untracked runs):
        - `compact_data_files` (target file size MB, optional partition filter; executes via configured Iceberg compaction runner — DuckDB v2 rewrite or REST/StarRocks `ALTER TABLE ... COMPACT`)
        - `expire_snapshots` (enforces floor `older_than_hours >= 24` unless `force_override` + explicit confirmation; retains `retain_last >= 1`)
        - `remove_orphan_files` (enforces `older_than_hours >= 72` safety window, mandatory `dry_run` preview first)
        - `rewrite_manifests`
  - Every maintenance job (dry-run plans, queued/completed/cancelled/recovered durable task transitions, and rejected safety checks) writes structured `SystemEvent` records to `CentralAuditManager` linked by `request_id` and `task_id`.
- **OlapAssist Studio Maintenance View (`pages/Lakehouse.vue` or tab under `Connections` / `Explorer`):**
  - Inspect snapshot tree, delete-file ratio, run dry-run plan -> confirm -> track durable task progress/cancel, and jump directly to `Logs.vue` via `request_id`.

## 4. Risks and Mitigations

| Risk | Mitigation |
|---|---|
| DuckDB `iceberg` extension API differences across DuckDB versions for write/maintenance vs read-only scans | Separate read/diagnostics (`iceberg_snapshots`, `iceberg_metadata`, `ATTACH TYPE iceberg`, which are core DuckDB `iceberg`) from mutating maintenance via a `MaintenanceExecutor` capability check & REST/engine runner fallback; report explicit `NotSupported` fault if the installed extension version lacks a given write primitive. |
| Orphan-file deletion or snapshot expiration destroying active time-travel queries or uncommitted writer files | Mandate `dry_run: true` preview before execution, enforce minimum age floors (`expire_snapshots >= 24h`, `remove_orphan_files >= 72h`), and require explicit admin confirmation. |
| S3 / OAuth2 / REST tokens leaking in logs, Tauri IPC responses, or `OlapAssist.yaml` | Use `password_ref` / OS keychain storage, sanitize `CREATE SECRET` SQL before any `tracing` or `SystemEvent` emit, and run `redact_secret` + `redact_connection_string` on all error paths. |
| StarRocks `probe_connection` accidentally hitting ClickHouse port 8123 | Dispatch `probe_database` strictly on `db.db_type` rather than a generic port heuristic. |

## 5. Rollback

- Keep `clickhouse` as the default `db_type` and `backend` (`ROLAP_BACKEND=clickhouse`).
- Gate Iceberg maintenance endpoints behind an explicit server flag (`ROLAP_ICEBERG_MAINTENANCE=1` or `[iceberg_maintenance] enabled = true` in `rolap.toml`), defaulting to read-only diagnostics (`dry_run` inspection only) until operators opt in.

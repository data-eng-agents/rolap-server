# StarRocks & Iceberg REST (+ DuckDB v2 Maintenance) Main Connections — Spec

**Version:** 1.0 (2026-12-03)
**Applies to:** `templates/connections/`, `rolap-connector`, `rolap-server`, `rolap-desktop`, `test-workspace`
**Normative companion:** [`ICEBERG-MAINTENANCE-STARROCKS-PLAN.md`](ICEBERG-MAINTENANCE-STARROCKS-PLAN.md)
**ADR:** [`docs/adr/0021-starrocks-and-iceberg-rest-maintenance.md`](../docs/adr/0021-starrocks-and-iceberg-rest-maintenance.md)

---

## 1. Starter Templates (`templates/connections/`)

1. Every template file validates cleanly against its target parser/schema contract (`rolap.toml` TOML schema, `OlapAssist.yaml` YAML shape, `SemanticModel::load_str` YAML rules) once populated with environment secrets.
2. No template file contains hardcoded production secrets or unmasked credentials; all passwords, S3 secret keys, and Iceberg OAuth2/Bearer tokens use `password_ref` / `env:*` placeholders or OS keychain references.

## 2. Typed Main Connections (`OlapAssist.yaml`, `rolap.toml`, Studio)

1. `AssistConfig::validate` accepts `clickhouse`, `starrocks`, `iceberg_rest`, and `duckdb` connection types while still rejecting unknown `type` values with an explicit error listing supported engines.
2. `Connections.vue` supports creating, editing, testing (`probe_database`), and activating both **StarRocks** and **Iceberg REST (DuckDB v2)** connections, including one-click template prefill and engine-specific fields (StarRocks HTTP/MySQL port vs Iceberg REST URI + Warehouse + S3 endpoint/region + auth mode).
3. `probe_database` dispatches by `db.db_type`:
   - `starrocks` probes FE HTTP SQL (`SELECT 1`) / Flight SQL rather than ClickHouse `:8123`.
   - `iceberg_rest` verifies DuckDB v2 `httpfs` + `iceberg` extensions load and the REST catalog `ATTACH` + metadata listing succeed.
4. `list_databases` and `GET /datasources` never expose passwords, S3 secret keys, or OAuth2/Bearer tokens to the WebView or HTTP clients.

## 3. DuckDB v2 Iceberg REST Execution & L4 Validation

1. `DuckDbConnector` warms up `httpfs` and `iceberg` extensions, creates scoped `iceberg` and `s3` secrets from resolved secret refs without logging secret literals, and `ATTACH`es the REST warehouse under the configured datasource alias.
2. MDX queries against an `iceberg_cube.yaml` model execute through `rolap-ir` (Path B, enforcing `ADR-0001` row-level security predicates prior to SQL compilation) and return valid XMLA `MDDataSet` cellsets.
3. Control-plane `POST /schema/validate` (`L4`) verifies physical tables and columns on both StarRocks (`information_schema`) and attached Iceberg REST catalogs (`duckdb_columns()` / `DESCRIBE`).

## 4. Iceberg Diagnostics & Guarded Maintenance Plane

1. Read-only diagnostics (`GET /lakehouse/iceberg/tables`, `GET /lakehouse/iceberg/snapshots`) report snapshot IDs, timestamps, parent IDs, data file counts, delete-file counts, and small-file ratios via DuckDB v2 `iceberg_snapshots()` / `iceberg_metadata()`.
2. Mutating maintenance (`POST /lakehouse/iceberg/maintenance`) is:
   - Strictly isolated to the authenticated control plane (never reachable via `/xmla`).
   - Disabled unless explicitly opted in (`maintenance_enabled = true` / server flag).
   - Required to support `dry_run: true` returning the exact target files/snapshots count and planned action before mutation.
   - Guarded by retention floors (`expire_snapshots` `older_than_hours >= 24`, `remove_orphan_files` `older_than_hours >= 72`, `retain_last >= 1`).
   - Audited with start/success/failure `SystemEvent` records in `CentralAuditManager` carrying actor, catalog/table target, action summary, and elapsed duration.

## 5. Verification Gates

```powershell
# Rust crates (host with MSVC + Cargo)
scripts/cargo.ps1 test -p rolap-connector
scripts/cargo.ps1 test -p rolap-semantic
scripts/cargo.ps1 test -p rolap-server
scripts/cargo.ps1 test -p rolap-desktop
```

```bash
# Desktop frontend (Linux or Windows)
npm --prefix crates/rolap-desktop/apps/desktop test
npm --prefix crates/rolap-desktop/apps/desktop run typecheck
```

## 6. Explicit Non-Goals

1. Automatic background/unattended destructive `remove_orphan_files` without an operator-configured policy and minimum retention window.
2. Allowing MDX/XMLA queries to mutate Iceberg tables or invoke maintenance procedures.

# Connection & Semantic Templates (Drafts)

Starter configuration and cube-model templates for the two new main connection
tracks defined in [`ADR-0021`](../../docs/adr/0021-starrocks-and-iceberg-rest-maintenance.md)
and [`ICEBERG-MAINTENANCE-STARROCKS-PLAN.md`](../../plans/ICEBERG-MAINTENANCE-STARROCKS-PLAN.md):

1. **StarRocks (Native Path A MPP OLAP)**
   - `starrocks.olapassist.yaml` — Studio `OlapAssist.yaml` main connection draft (FE HTTP `:8030` / MySQL `:9030` + schema binding).
   - `starrocks.rolap.toml` — `rolap-server` config (`backend = "starrocks"`, `[[datasources]]`, `[[catalogs]]`, env secret refs).
   - `starrocks_cube.yaml` — Semantic cube draft targeting a StarRocks star schema (`datasource: starrocks_prod`).

2. **Iceberg REST + Maintenance via DuckDB v2 (`iceberg` + `httpfs` extensions, Path B)**
   - `iceberg-rest.olapassist.yaml` — Studio `OlapAssist.yaml` main connection draft for an Iceberg REST catalog (Polaris / Lakekeeper / Unity / Glue REST / Tabular) plus guarded maintenance policy settings.
   - `iceberg-rest.rolap.toml` — `rolap-server` config (`[[datasources]]` with `kind = "iceberg_rest"`, DuckDB v2 environment variables, secret refs).
   - `iceberg_cube.yaml` — Semantic cube draft querying Iceberg REST catalog tables through DuckDB v2 (`datasource: iceberg_lake`).
   - `iceberg-maintenance-duckdb-v2.sql` — DuckDB v2 SQL session, secret setup, REST catalog `ATTACH`, `iceberg_snapshots()` / `iceberg_metadata()` diagnostics, and guarded maintenance workflow template.

3. **Local Sandbox & Dev Compose**
   - `starrocks-iceberg.compose.yaml` — Standalone Compose template matching the live dev stack in [`docker/docker-compose.dev.yml`](../../docker/docker-compose.dev.yml) and `test-workspace/docker-compose.test.yml --profile lakehouse`: StarRocks FE/BE (`:8030`, `:9030`, `:9408`), RustFS S3/STS (`:9005->9000`, `:9006->9001`), Apache Polaris 1.9.0 (`:8181`, `:8182`), and DuckDB 2.x client + bootstrap/simulation scripts (`test-workspace/lakehouse/scripts/`).

> **Security note:** Templates use `password_ref` / `${ENV_VAR}` placeholders rather than hardcoded passwords or cloud keys. Never commit real credentials or tokens.


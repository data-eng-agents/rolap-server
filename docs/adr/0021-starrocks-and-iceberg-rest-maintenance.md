# ADR-0021: StarRocks & Iceberg REST (+ DuckDB v2 Maintenance) as Main Connections

**Status:** Proposed
**Date:** 2026-12-03

## Context

`rolap-connector` (`DorisConnector`, `StarRocksConnector`, `DuckDbPool`) and `rolap-semantic` (`DatasourceKind::StarRocks`, `DatasourceKind::IcebergRest`) now support multi-engine execution in the server backend, while `OlapAssist Studio` and `rolap-desktop` (`AssistConfig::validate`, `probe_database`, `DB_TYPES` in `connections.ts`) still restrict desktop "main connections" to `clickhouse` (and `duckdb` for CI).

Users need **two new first-class main connections** in Studio and server configurations:
1. **StarRocks** — for native MPP OLAP pushdown (Path A, `ADR-0016`) using StarRocks FE HTTP SQL (`:8030`), MySQL wire (`:9030`), or Arrow Flight SQL.
2. **Apache Iceberg (via REST Catalog + DuckDB v2 `iceberg` extension)** — for direct Lakehouse OLAP queries (Path B) **and** operational table health & maintenance (snapshot inspection, compaction planning, snapshot expiration, orphan-file cleanup).

Enabling Iceberg maintenance creates a tension with `HYBRID-ENGINES-LAKEHOUSE-SPEC.md` §4 Non-Goal #1 ("ROLAP remains strictly read-only analytical query execution"). If maintenance SQL or REST mutations shared the XMLA query path, BI clients or MDX mistakes could mutate Lakehouse state or bypass audit controls.

## Decision

1. **Promote `starrocks` and `iceberg_rest` to first-class desktop & server connection types** across `OlapAssist.yaml`, `rolap.toml`, `schemas/`, `probe_database`, and Studio `Connections.vue`, backed by connection templates in `templates/connections/`.
2. **Connect to Iceberg REST catalogs through DuckDB v2's `iceberg` + `httpfs` extensions** inside `DuckDbPool` (`ATTACH '<warehouse>' AS <alias> (TYPE iceberg, ENDPOINT '<rest_uri>', ...)` paired with scoped DuckDB `CREATE SECRET` blocks sourced from OS keychain or `env:` references — never plaintext secrets in YAML/TOML).
3. **Keep `/xmla` and `rolap-ir` strictly read-only; isolate Iceberg Maintenance into an explicit Control-Plane Maintenance Track:**
   - Read-only diagnostics (`iceberg_snapshots()`, `iceberg_metadata()`, small-file & delete-file analysis) run through DuckDB v2 workers.
   - Mutating maintenance actions (`compact_data_files`, `expire_snapshots`, `remove_orphan_files`, `rewrite_manifests`) live strictly behind authenticated administrative control-plane endpoints (`/lakehouse/iceberg/*`), require `dry_run` preview + retention guardrails (`min_retention_hours >= 24` default), execute via DuckDB v2 / Iceberg REST catalog or engine maintenance hooks, and emit mandatory `CentralAuditManager` `SystemEvent` records (`ADR-0019`).

## Consequences

- Teams gain ready-to-use connection and cube templates plus a clear UI path to manage both StarRocks warehouses and Iceberg REST Lakehouses without external scripts.
- `OlapAssist.yaml` (`DatabaseConfig`) and `probe_database` must evolve from ClickHouse-only assumptions (`host`, `port` mapped to `:8123`) to typed connection profiles (StarRocks FE `:8030` vs MySQL `:9030`; Iceberg REST URI + warehouse + S3/OAuth2 options + secret references).
- `HYBRID-ENGINES-LAKEHOUSE-SPEC.md` remains intact for analytical queries while maintenance receives explicit, audited administrative guardrails.
- Revisit the maintenance runner implementation if DuckDB's `iceberg` extension later ships native atomic `CALL expire_snapshots` / `CALL rewrite_data_files` procedures across all REST catalog vendors without needing REST/catalog-specific fallback actions.

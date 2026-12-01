# Hybrid Engines & DuckDB v2 Lakehouse Federation — Plan

**Status:** in progress (P1 core code written; awaiting host `cargo test` verification)
**ADR:** [`docs/adr/0016-duckdb-hybrid-lakehouse-federation.md`](../docs/adr/0016-duckdb-hybrid-lakehouse-federation.md)
**Scope:** `crates/rolap-connector`, `crates/rolap-sql`, `crates/rolap-ir`, `crates/rolap-semantic`, `test-workspace/`.
**Companions:** [`HYBRID-ENGINES-LAKEHOUSE-SPEC.md`](HYBRID-ENGINES-LAKEHOUSE-SPEC.md).

---

## 1. Problem

1. Only ClickHouse (production) and DuckDB (restricted to CI-only per legacy ADR-0002) are implemented; **Apache Doris** and **StarRocks** connectors and SQL dialects do not exist despite being core product targets.
2. Modern Lakehouse tables (**Apache Iceberg**, **Delta Lake**, **Parquet/S3**, **DuckLake**) and external catalogs (**Apache Polaris**, **Unity Catalog**, **AWS Glue**) cannot be queried or federated across datasources.
3. Queries spanning two physical engines (e.g., PostgreSQL/Parquet dimensions joined to ClickHouse facts) have no execution path.

## 2. Principle

> Execute where the data lives when homogeneous (Path A); federate & read open Lakehouse formats seamlessly in embedded DuckDB v2 when heterogeneous or Lakehouse-native (Path B).

## 3. Phases

### P1.1 — Expanded `Capabilities` & SQL Dialects (`rolap-sql`, `rolap-connector`)
- Expand `Capabilities` beyond `count_distinct_exact` & `approx_distinct_fn`:
  - `supports_cte`, `supports_window_functions`, `supports_rollup_grouping_sets`, `supports_array_join`, `supports_query_comment_tags`, `supports_kill_query`, `supports_iceberg_external`, `dialect_id`.
- Implement `Dialect::Doris` and `Dialect::StarRocks` in `rolap-sql` (quoting with backticks, `COUNT(DISTINCT ...)`, time-truncation `DATE_TRUNC`, `GROUPING SETS` / `ROLLUP`, MV routing hints).

### P1.2 — Apache Doris & StarRocks Connectors (`rolap-connector`)
- Implement `DorisConnector` and `StarRocksConnector`:
  - **Primary protocol:** Arrow Flight SQL (`arrow-flight`) returning zero-copy `RecordBatch`.
  - **Fallback protocol:** Pooled MySQL wire protocol (`sqlx` / `mysql_async`) converting rows into Arrow `RecordBatch` cleanly.
  - **Cancellation:** `KILL QUERY <connection_id>` / Flight SQL cancel action mapped to `request_id`.
  - **Introspection:** `information_schema.tables` + `information_schema.columns` via `SchemaIntrospector`.
- Add Doris & StarRocks test services + SQL parity harness tests in `test-workspace/`.

### P1.3 — DuckDB v2 Lakehouse & Cross-Source Federation (`rolap-connector`, `rolap-ir`)
- Promote DuckDB v2 (`duckdb` extension loader: `iceberg`, `delta`, `httpfs`, `parquet`, `ducklake`) with explicit per-workspace storage limits (`memory_limit`, `temp_directory`, `threads`).
- Support semantic YAML datasource kinds: `iceberg_rest` (Polaris/Glue), `delta`, `parquet_s3`, `ducklake`, and `duckdb_federated`.
- Implement **Hybrid Path Router** in `rolap-ir`:
  - Single-engine ClickHouse/Doris/StarRocks cubes → **Path A** native SQL pushdown.
  - Lakehouse datasources or cubes whose fact and dimensions reside on different datasources → **Path B** DuckDB federation plan (pushing pre-filtered scans to remote engines or S3/Iceberg via Arrow/scanner and performing the final star join & MDX aggregation in DuckDB).
- Guarantee **ADR-0001 invariant** across both Path A and Path B: security filters remain injected into `OlapIR` prior to lowering.

## 4. Risks and mitigations

| Risk | Mitigation |
|---|---|
| DuckDB extension download fails in air-gapped environments | Support offline `extension_directory` config + explicit startup health check |
| Cross-source join pulls billions of raw fact rows into DuckDB | Push down slicer & dimension filters before scan; fail fast via `rolap-governor` row/byte budget |
| Doris/StarRocks Flight SQL experimental behavior on older versions | Automatic or config-selectable MySQL-protocol fallback tested in CI |

## 5. Rollback

Gate Path B federation and `Doris`/`StarRocks` dialects behind datasource `kind` selection; existing ClickHouse Path A pipelines remain isolated.

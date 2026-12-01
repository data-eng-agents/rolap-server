# Hybrid Engines & DuckDB v2 Lakehouse Federation — Spec

**Version:** 1.0 (2026-12-01)
**Applies to:** `rolap-connector`, `rolap-sql`, `rolap-ir`, `rolap-semantic`, `test-workspace`
**Normative companion:** [`HYBRID-ENGINES-LAKEHOUSE-PLAN.md`](HYBRID-ENGINES-LAKEHOUSE-PLAN.md)
**ADR:** [`docs/adr/0016-duckdb-hybrid-lakehouse-federation.md`](../docs/adr/0016-duckdb-hybrid-lakehouse-federation.md)

---

## 1. Connectors & Dialects

1. `DorisConnector` and `StarRocksConnector` implement `DatabaseConnector`, pass `health_check()`, `execute()`, `introspect_schema()`, and `cancel()`, and automatically fall back from Arrow Flight SQL to MySQL wire protocol when Flight SQL is disabled or unsupported.
2. `rolap-sql` produces distinct dialect SQL for `ClickHouse`, `Doris`, `StarRocks`, and `DuckDB`, verified by snapshot & corpus parity tests.
3. `DatabaseConnector::capabilities()` exposes accurate boolean flags for CTEs, window functions, `GROUPING SETS`, comment tags, and `KILL QUERY`.

## 2. DuckDB v2 Lakehouse & Federation

1. A cube referencing an `iceberg`, `delta`, or `parquet_s3` datasource executes live MDX queries via Excel/XMLA and Studio without pre-loading into ClickHouse.
2. Lakehouse credential secrets (`s3_secret_access_key`, `oauth_token`, `catalog_token`) are resolved from OS keychain / env vars, never persisted plaintext in schema YAML, and masked in all `rolap-logging` output.
3. A federated cube (e.g., ClickHouse fact + DuckDB/Parquet dimension) produces identical MDDataSet cellset results to a single-engine cube and respects `rolap-governor` timeouts & row caps.
4. Security predicates (ADR-0001) are enforced identically across Path A and Path B executions.

## 3. Verification Gates

```powershell
scripts/cargo.ps1 test -p rolap-sql
scripts/cargo.ps1 test -p rolap-connector --features "doris,starrocks"
scripts/cargo.ps1 test -p rolap-test-harness --test sql_compiler
```

## 4. Explicit Non-Goals

1. Writing/mutating Iceberg/Delta tables (`INSERT`/`MERGE`/`VACUUM`) — ROLAP remains strictly read-only analytical query execution.
2. Custom distributed Spark/Trino query coordinator — federation runs inside bounded, memory-governed DuckDB v2 workers.

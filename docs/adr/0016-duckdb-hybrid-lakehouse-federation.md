# ADR-0016: Hybrid execution routing — native OLAP pushdown plus DuckDB Lakehouse & federation

**Status:** Accepted (supersedes ADR-0002)
**Date:** 2026-12-01

## Context

ADR-0002 restricted DuckDB to a CI/test-only backend so ClickHouse and Apache Doris would remain the primary production engines. Meanwhile, two real product requirements emerged:

1. **Modern Data Lakehouses (Apache Iceberg, Delta Lake, Apache Hudi, DuckLake, Parquet on S3/MinIO/GCS/ADLS)** need live Excel and Power BI querying without forcing an ETL copy into ClickHouse or Doris first.
2. **Federated cross-source cubes** sometimes join fact data on object storage/Iceberg with dimension tables in PostgreSQL or ClickHouse.

An alternative considered was routing *all* queries—including ClickHouse, Doris, and StarRocks—through DuckDB as a universal SQL proxy (`MDX -> DuckDB SQL -> remote scanner`). We rejected that universal-proxy option because it strips engine-specific OLAP accelerators (ClickHouse `AggregatingMergeTree` and materialized views, Doris/StarRocks rollups and colocated distributed joins), sacrifices MPP distributed execution by pulling raw unaggregated rows into one DuckDB process, and triggers lock contention under the old process-wide `DUCKDB_LOCK` ADBC wrapper.

## Decision

Keep `rolap-ir` as the universal semantic/OLAP intermediate representation and use a **capability- and cost-aware hybrid execution architecture**:

1. **Path A — Native Direct Pushdown:** Queries targeting a single ClickHouse, Apache Doris, or StarRocks datasource compile directly from `rolap-ir` → `rolap-sql` dialect SQL and execute via Arrow/Flight SQL (with MySQL-protocol fallback for Doris/StarRocks).
2. **Path B — DuckDB Lakehouse & Federation Engine:** Promote DuckDB (1.2+ / DuckLake / `iceberg` / `delta` / `httpfs` ecosystem) from CI-only to a first-class production engine for object-store/Lakehouse tables, cross-engine joins, and optional L3 spilled sub-cube materializations—removing `DUCKDB_LOCK` in favor of pooled connections, streaming `RecordBatch` output, memory/temp-dir limits, and `duckdb_interrupt` cancellation.
3. **Federation Pushdown & Broadcast Guardrail:** Cross-source federation in Path B MUST push filters and pre-aggregations down to the source engines (ClickHouse/Doris/StarRocks) and broadcast only bounded dimension lookups into DuckDB—never streaming unaggregated remote fact tables across the network into a single DuckDB node.

## Consequences

- Lakehouses (Iceberg, Delta, DuckLake, S3 Parquet) become queryable without ETL duplication, while ClickHouse, Doris, and StarRocks keep full native distributed performance and materialized-view rewrites.
- `rolap-connector::Capabilities` must expand beyond 3 booleans to express join hints, distinct/approximate sketches, CTEs, window functions, and catalog/federation capabilities.
- DuckDB requires explicit memory/spill bounds (`PRAGMA memory_limit`, `temp_directory`), thread quotas, and federation egress row caps in `rolap-governor` so large Lakehouse scans cannot OOM the `rolap-server` host.
- Revisit if DataFusion + `datafusion-iceberg` later outperforms DuckDB for multi-node distributed Lakehouse execution; `rolap-ir` keeps both options swappable behind `DatabaseConnector`.

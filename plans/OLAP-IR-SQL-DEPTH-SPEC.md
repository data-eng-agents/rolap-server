# OLAP IR & SQL Compiler Analytical Depth — Spec

**Version:** 1.0 (2026-12-01)
**Applies to:** `rolap-semantic`, `rolap-mdx`, `rolap-ir`, `rolap-sql`, `test-workspace`
**Normative companion:** [`OLAP-IR-SQL-DEPTH-PLAN.md`](OLAP-IR-SQL-DEPTH-PLAN.md)

---

## 1. Analytical Semantics Acceptance Criteria

1. **Multi-hop & M2M Joins:** A 3-hop snowflake dimension (e.g., Fact → Store → City → Country) and a weighted M2M bridge table compile without duplicate fact inflation across ClickHouse, Doris, StarRocks, and DuckDB.
2. **Time Intelligence:** `YTD`, `ParallelPeriod`, `YoY` variance, and `% of Total` calculated members compile to valid CTE + `SUM/LAG OVER (...)` SQL on all four engines and pass corpus tests.
3. **Security Invariant:** `security_filter_is_outermost` (ADR-0001) passes for window/time-intelligence and MV-routed plans — restricted rows are filtered *before* window totals or `ParallelPeriod` comparisons are computed.
4. **Filter / `HAVING` / `NON EMPTY`:** `HAVING` and `Filter()` reduce returned SQL rows upstream rather than filtering after full crossjoin materialization.
5. **Materialized View Routing:** Queries whose active dimensions & measures fit a declared aggregate table rewrite transparently to the summary table (verified via `EXPLAIN MDX`).

## 2. Verification Gates

```powershell
scripts/cargo.ps1 test -p rolap-semantic
scripts/cargo.ps1 test -p rolap-mdx
scripts/cargo.ps1 test -p rolap-ir
scripts/cargo.ps1 test -p rolap-sql
scripts/cargo.ps1 test -p rolap-test-harness
```

## 3. Explicit Non-Goals

1. Imperative multi-pass MDX `SCOPE` scripting or Excel cell write-back (`UPDATE CUBE`).
2. Custom procedural UDF generation inside target warehouses.

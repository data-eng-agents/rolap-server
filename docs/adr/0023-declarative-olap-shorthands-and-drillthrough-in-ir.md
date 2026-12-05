# ADR-0023: Declarative OLAP Shorthands, SQL View Import, and Governed Drillthrough in `rolap-ir`

**Status:** Accepted
**Date:** 2026-12-04

## Context

Benchmarking against lightweight SQL-first BI tools (`XLTable-Features.md`) highlighted high-value ergonomic features that classic Excel/Power BI analysts love:

1. **Analytical shorthands:** YoY/PoP period-over-period comparisons (`offset`), level-excluding measures such as percent-of-total (`exclude_dimensions`), semi-additive stock/balance aggregations (`last_non_empty` / `last_period_day` / `first_non_empty`), catalog `folder` grouping, and `hidden` helper columns.
2. **Low-friction onboarding:** Analysts often start from an existing multi-table SQL `SELECT ... JOIN ...` query rather than authoring YAML from scratch.
3. **Excel native `DRILLTHROUGH`:** Double-clicking any cell in an Excel PivotTable issues XMLA/MDX `DRILLTHROUGH SELECT ...` to inspect the underlying fact rows.

We evaluated adopting XLTable's design directly: embedding Jinja2 + `--` SQL comment tags (`--offset`, `--semi`, `--pivot`) inside raw SQL files. We rejected raw comment-tagged SQL as the canonical model because:

- String-template SQL breaks dialect portability across ClickHouse (`argMax`, `toStartOfQuarter`), StarRocks/Doris (MySQL-family `DATE_FORMAT`), and DuckDB (`date_trunc`, Iceberg REST).
- String-injected security filters violate **`ADR-0001`**: calculated members and `offset` CTEs must never observe rows excluded by role-based row security (`rolap-ir::OlapIr::Filter`).
- XLTable's `--semi` uses `MAX(date)` over the whole dataset rather than per-entity latest snapshots, misreporting balances for entities whose last update occurred earlier than the global max date.

## Decision

Keep YAML + `rolap-semantic` / `rolap-ir` as the **canonical semantic model**, and add declarative OLAP shorthands, SQL import, and governed `DRILLTHROUGH` cleanly inside the IR compiler:

1. **Semantic Model (`rolap-semantic`)**: Extend `Measure` with optional `folder`, `hidden`, `offset`, `offset_key`, `exclude_dimensions`, and `semi_additive` (`last_non_empty | last_period_day | first_non_empty`), and `Dimension` with `is_calendar` and `py_day_column` (so partition-pruned 1:1 `offset_key` self-joins work cleanly on ClickHouse/StarRocks/Iceberg without `LAG()` gaps).
2. **IR Compilation (`rolap-ir` → `rolap-sql`)**: Lower `offset`, `exclude_dimensions`, and per-entity `semi_additive` into CTE-structured `RelPlan`s *after* injecting `ADR-0001` security predicates so no shorthand can bypass RLS.
3. **SQL View Import (`CubeWizard`)**: Parse pasted SQL `SELECT ... FROM ... JOIN ...` queries in Studio into a Cube draft (and show live compiled SQL via "Preview / Explain SQL"), giving SQL-first ergonomics without abandoning multi-dialect YAML.
4. **Governed `DRILLTHROUGH` (`rolap-mdx` → `rolap-ir` → `rolap-xmla`)**: Parse and execute `DRILLTHROUGH SELECT ... MAXROWS <N>` as an unaggregated fact/dimension row scan governed by `ADR-0001` RLS, `rolap-governor` row caps, and `CentralAuditManager` + `EventDispatcher` auditing.

## Consequences

- Excel, Power BI, Browser Pivot, MCP, and PG-wire clients share identical security, governance, and dialect behavior for YoY, % of total, semi-additive balances, and cell drillthrough.
- `rolap-sql` must evolve beyond single flat `SELECT` spines to emit CTE DAGs (`WITH ...`) for `offset`, `exclude_dimensions`, and `semi_additive` sub-aggregations (shared with `OLAP-IR-SQL-DEPTH-PLAN.md`).
- Schema YAML remains strictly additive and backward-compatible: existing v1 cube files continue to load with default `None`/`false`/`[]`.

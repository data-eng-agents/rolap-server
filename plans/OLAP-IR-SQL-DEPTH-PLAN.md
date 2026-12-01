# OLAP IR & SQL Compiler Analytical Depth — Plan

**Status:** planned (P1/P2)
**ADR:** [`docs/adr/0001-olap-ir-as-architectural-center.md`](../docs/adr/0001-olap-ir-as-architectural-center.md)
**Scope:** `crates/rolap-semantic`, `crates/rolap-mdx`, `crates/rolap-ir`, `crates/rolap-sql`, `test-workspace/tests/mdx/`.
**Companions:** [`OLAP-IR-SQL-DEPTH-SPEC.md`](OLAP-IR-SQL-DEPTH-SPEC.md).

---

## 1. Problem

Current query lowering handles single-fact star joins and basic additive measures (`SUM`, `COUNT`, `AVG`, `MIN`, `MAX`), which fails on real-world enterprise BI workbooks requiring:
1. **Multi-hop snowflake & Many-to-Many (M2M) bridge joins** (e.g., Fact → Order → Customer → Region or Fact ↔ Bridge ↔ Account).
2. **Time Intelligence & Window Functions** (`YTD`, `QTD`, `MTD`, `ParallelPeriod`, `PeriodsToDate`, `YoY`, `MoM`, `% of Total`, running sums).
3. **MDX Set/Post-Aggregate Operations:** `Filter()`, `HAVING`, `VisualTotals()`, sub-selects (`FROM (SELECT ... FROM [Cube])`), and `NON EMPTY` pushed down to SQL (`HAVING` / inner join) instead of over-fetching.
4. **Semi-Additive Measures:** `LastNonEmpty`, `LastChild`, `ClosingBalance` (inventory, account balances) and custom grain validation against ClickHouse `ReplacingMergeTree FINAL` / Doris `Unique` keys.
5. **Materialized View (MV) / Aggregate Table Awareness:** Routing coarse-grain queries automatically to pre-aggregated summary tables / ClickHouse MVs / Doris rollups.

## 2. Principle

> Express analytical semantics cleanly in OLAP IR and lower via composable CTE/Window DAGs in Relational IR, always preserving ADR-0001 security predicates outermost before post-aggregation windows.

## 3. Phases

### P1 — CTE DAG, Multi-Hop Joins, Semi-Additive & Pushdown `NON EMPTY`
- Refactor `RelPlan` from flat single-query struct into composable CTE DAG (`WithCte`, `Scan`, `Join`, `Aggregate`, `Window`, `Having`, `Limit`).
- Multi-hop snowflake relationship traversal with cycle detection & fan-out checks in `rolap-semantic` / `rolap-ir`.
- `NON EMPTY` SQL pushdown + MDX `HAVING` & `Filter(set, condition)` lowering.
- Support `grain: unique_key` / `final_required` flags for ClickHouse `ReplacingMergeTree FINAL` and Doris `Unique` model semantics.

### P2 — Time Intelligence, Windows, M2M Bridges & Aggregate Routing
- Window-based `YTD`, `QTD`, `MTD`, `ParallelPeriod(level, n, member)`, `YoY %`, `MoM %`, and `% of Parent / Grand Total`.
- Many-to-Many bridge relationship lowering (`DISTINCT` or weighted allocation without measure double-counting).
- Aggregate/MV table matcher in `rolap-ir` matching query grain + slice dimensions to declared summary tables.

## 4. Risks and mitigations

| Risk | Mitigation |
|---|---|
| Window `OVER (...)` breaks when combined with `WHERE`/RLS | Inject RLS `Filter` in base CTE *before* `Window` / `% of Total` frame calculation |
| Dialect mismatch on `DATE_TRUNC` / `LAG` / `QUALIFY` | Gate every window/time helper via `Capabilities` per engine |
| Regression in Excel MDDataSet ordinal contract | Existing `xmla_compat` corpus remains required gate on every PR |

## 5. Rollback

Keep feature flags / fallback lowering in `rolap-ir::lower` so basic flat star plans continue working identically if an advanced rewrite is disabled.

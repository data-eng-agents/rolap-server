# Declarative OLAP Shorthands, SQL View Import & Governed DRILLTHROUGH — Plan

**ADR:** [`ADR-0023`](../docs/adr/0023-declarative-olap-shorthands-and-drillthrough-in-ir.md) · [`ADR-0001`](../docs/adr/0001-olap-ir-as-architectural-center.md)
**SPEC:** [`OLAP-SHORTHANDS-DRILLTHROUGH-SPEC.md`](OLAP-SHORTHANDS-DRILLTHROUGH-SPEC.md)
**Owner areas:** `rolap-semantic`, `rolap-mdx`, `rolap-ir`, `rolap-sql`, `rolap-xmla`, `rolap-desktop`
**Status:** In Progress

---

## 1. Objective & Scope

Give classic Excel/SSAS and modern SQL engineers declarative OLAP productivity without sacrificing `rolap-ir` multi-engine compilation or `ADR-0001` row-level security:

1. **Declarative Measure & Dimension Shorthands (`rolap-semantic` + `rolap-ir`):**
   - Measure `folder` & `hidden`: organize wide cubes into SSAS display folders (`MEASUREGROUP_NAME` / `MEASURE_DISPLAY_FOLDER` in XMLA `MDSCHEMA_MEASURES` + Studio `CubeExplorer` folder grouping) and hide helper base metrics from BI field lists while keeping them evaluable by calculated measures.
   - Measure `offset` (e.g. `"-1 year"`, `"-1 month"`, `"-1 quarter"`) + `offset_key` (integer/date 1:1 calendar key preserving partition pruning) + Dimension `is_calendar` / `py_day_column`: period-over-period prior-period joins compiled via `rolap-ir` CTEs *after* RLS filtering.
   - Measure `exclude_dimensions: Vec<String>` (e.g. `["Product.Category", "Store"]`): drop specified dimensions/levels from GROUP BY grain to compute clean denominators for `% of Parent` / `% of Total` without hand-coded MDX `Parent`/`AllMembers` boilerplate.
   - Measure `semi_additive: Option<SemiAdditiveMode>` (`last_non_empty | last_period_day | first_non_empty`): true **per-entity** latest/first balance evaluation over the calendar hierarchy (`argMax` / `ROW_NUMBER() OVER (PARTITION BY entity ORDER BY ts DESC)`), improving over global-MAX shortcuts that misreport idle accounts.
2. **SQL `SELECT` View Import in Studio (`CubeWizard.vue` + `cubeWizard.ts`):**
   - Pure parser (`parseSqlSelectToDraft`) accepting pasted `SELECT ... FROM fact JOIN dim ON ...` SQL queries and translating aggregate columns (`SUM`, `COUNT`, `COUNT(DISTINCT ...)`, `AVG`, `MIN`, `MAX`), joins, and non-aggregate dimensions/date columns straight into a `WizardCubeDraft`.
   - Dispatches `sql_view_imported` through `eventDispatcher` and supports one-click **Preview Compiled SQL** from Studio.
3. **Excel Native `DRILLTHROUGH` (`rolap-mdx` → `rolap-ir` → `rolap-xmla` → `rolap-server`):**
   - Parse `DRILLTHROUGH [MAXROWS N] SELECT ... FROM [Cube] [WHERE ...]` in `rolap-mdx`.
   - Lower to unaggregated detail `RelPlan` (`Project → Filter(RLS) → Filter(coords+slicer) → Join* → Scan(fact)` + `Limit(min(max_rows, governor_cap))`), returning row-level tabular rows over both XMLA `Execute` (`urn:schemas-microsoft-com:xml-analysis:rowset`) and `POST /semantic/drillthrough`.
   - Every drillthrough emits `QueryLogEntry` + `EventType::DrillthroughExecuted` via `EventDispatcher`.

---

## 2. Phases

1. **Phase O1 (`rolap-semantic`):** Extend `Measure`, `Dimension`, and `validate_cube()` for `folder`, `hidden`, `offset`, `offset_key`, `exclude_dimensions`, `semi_additive`, and calendar keys (`is_calendar`, `py_day_column`). Update `schemas/examples/` and templates.
2. **Phase O2 (`rolap-mdx` & `rolap-ir` & `rolap-sql`):**
   - Add `DrillthroughStmt` AST + `OlapIr::Drillthrough` + `lower_drillthrough()` enforcing `ADR-0001` security predicates & `MAXROWS` governor clamping.
   - Add `RelNode::Cte` / `Window` / `SemiAdditiveAgg` descriptors in `rolap-ir` and multi-dialect rendering across `clickhouse`, `starrocks`, `doris`, `duckdb`.
3. **Phase O3 (`rolap-xmla` & `rolap-server`):**
   - Support XMLA `DRILLTHROUGH` rowset response + `MDSCHEMA_MEASURES` `MEASURE_DISPLAY_FOLDER` / visibility filtering for `hidden: true`.
   - Add `POST /semantic/drillthrough` control-plane endpoint & `"semantic.drillthrough"` capability.
4. **Phase O4 (`CubeWizard` & `CubeExplorer` & E2E):**
   - Add `folder`, `hidden`, `offset`, `offset_key`, `exclude_dimensions`, `semi_additive` editors + YAML serialization in `cubeWizard.ts` / `CubeWizard.vue`.
   - Add **"Import SQL SELECT"** modal/drawer in `CubeWizard.vue` + folder grouping in `CubeExplorer.vue` + full unit & Playwright tests.

---

## 3. Risks & Mitigations

| Risk | Mitigation |
|---|---|
| `DRILLTHROUGH` dumps unrestricted PII/rows | Security predicate (`ADR-0001`) injected in `rolap-ir` before column projection; `rolap-governor` enforces strict hard cap (`MAXROWS` default 1,000, hard max 10,000). |
| Partition pruning lost on calendar `offset` | Require or prefer `offset_key` equality predicate (`JOIN cal_prev ON cur.py_day_id = cal_prev.day_id`) rather than non-sargable function wrapping in `WHERE`. |
| Hidden measures leak into Pivot fields | Filter `hidden == true` in `MDSCHEMA_MEASURES` (`MEASURE_IS_VISIBLE = false`) and Studio `CubeExplorer` unless "Show hidden" toggle is checked. |

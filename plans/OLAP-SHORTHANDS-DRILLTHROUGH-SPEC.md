# Declarative OLAP Shorthands, SQL View Import & Governed DRILLTHROUGH — Specification

**PLAN:** [`OLAP-SHORTHANDS-DRILLTHROUGH-PLAN.md`](OLAP-SHORTHANDS-DRILLTHROUGH-PLAN.md)
**ADR:** [`ADR-0023`](../docs/adr/0023-declarative-olap-shorthands-and-drillthrough-in-ir.md)

---

## 1. Schema & IR Contracts

### AC-1: Backward-Compatible `rolap-semantic` Extensions
1. `Measure` accepts optional fields without breaking any existing v1 YAML:
   - `folder: Option<String>`
   - `hidden: bool` (defaults to `false`)
   - `offset: Option<String>` (e.g. `"-1 year"`, `"-1 quarter"`, `"-1 month"`, `"-7 day"`)
   - `offset_key: Option<String>` (dimension/fact column used for 1:1 prior-period alignment)
   - `exclude_dimensions: Vec<String>` (dimensions or `Dimension.Level` qualifiers excluded from grouping)
   - `semi_additive: Option<SemiAdditiveMode>` (`last_non_empty` | `last_period_day` | `first_non_empty`)
2. `Dimension` accepts:
   - `is_calendar: bool` (defaults to `false`)
   - `py_day_column: Option<String>` (optional pre-computed prior-period day key column)
3. `validate_cube()` validates:
   - Every dimension named in `exclude_dimensions` exists on the cube.
   - `semi_additive` measures identify an ordering time/calendar dimension on the cube.
   - `offset` syntax parses to `(-?\d+)\s+(year|quarter|month|week|day)s?`.

### AC-2: Governed `DRILLTHROUGH`
1. `rolap_mdx::parse_mdx` parses `DRILLTHROUGH [MAXROWS <u32>] SELECT ... FROM [<Cube>] [WHERE ...]`.
2. `rolap_ir::lower` turns `OlapIr::Drillthrough` into an unaggregated `RelNode::Limit -> RelNode::Project -> RelNode::Filter(security) -> RelNode::Filter(coords) -> RelNode::Join* -> RelNode::Scan`.
   - For a restricted role, row-security predicates (`ADR-0001`) MUST wrap the scan/joins.
   - Unknown roles fail closed with `LowerError::AccessDenied`.
3. `POST /semantic/drillthrough` enforces Basic Auth, respects `rolap-governor` max row caps, returns tabular `{ cube, columns, rows, row_count, sql, truncated }`, and records both `QueryLogEntry` and `EventType::DrillthroughExecuted`.

### AC-3: Studio `CubeWizard` SQL Import, Folders & Shorthands
1. `parseSqlSelectToDraft(sql, datasource)` deterministically extracts:
   - Base `FROM` table as `factTable`
   - `JOIN <table> [alias] ON <l> = <r>` clauses into non-degenerate dimensions
   - Aggregate `SELECT` items (`SUM(x) AS y`, `COUNT(DISTINCT x) AS y`, `AVG`, `MIN`, `MAX`) into measures
   - Non-aggregate `SELECT` columns into dimension levels (auto-deriving `time_part` for date/timestamp expressions when clear)
2. `generateCubeYaml` serializes `folder`, `hidden`, `offset`, `offset_key`, `exclude_dimensions`, and `semi_additive` cleanly and round-trips through `rolap_semantic::SemanticModel::load_str`.
3. `CubeExplorer.vue` groups measures by `folder` when defined and hides `hidden: true` measures by default (with a clean visibility toggle).

---

## 2. Verification Commands

```powershell
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-semantic --lib
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-mdx --lib
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-ir --lib
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-xmla --lib
```

```bash
npm --prefix crates/rolap-desktop/apps/desktop test
npm --prefix crates/rolap-desktop/apps/desktop run typecheck
cd crates/rolap-desktop/apps/desktop && npx playwright test e2e/journeys/schema-studio.spec.ts --config playwright.no-webserver.config.ts
```

# OlapAssist Studio Visual Cube Designer & Workbench UX — Plan

**Status:** planned (P2; shares Studio foundation with P0 observability)
**ADR:** [`docs/adr/0020-visual-cube-designer-bidirectional-yaml.md`](../docs/adr/0020-visual-cube-designer-bidirectional-yaml.md)
**Normative Design System:** [`plans/DESKTOP-UI-SPEC.md`](DESKTOP-UI-SPEC.md)
**Scope:** `crates/rolap-desktop` (Tauri backend introspection + `.odc`/`.pbids` commands), `crates/rolap-desktop/apps/desktop` (Vue 3 views, stores, components).
**Companions:** [`STUDIO-VISUAL-DESIGNER-UX-SPEC.md`](STUDIO-VISUAL-DESIGNER-UX-SPEC.md).

---

## 1. Problem

While `OlapAssist Studio` has a clean shell, Monaco editor, and TanStack grid, core analytical workflows remain fragmented or read-only:
1. Schema authoring requires writing raw YAML manually; non-engineers cannot visually inspect physical tables from ClickHouse/Doris/DuckDB/Iceberg, drag joins onto a star-schema canvas, or preview cardinality.
2. `Explorer.vue` (Data Explorer), `FilterBuilder.vue`, and `Query.vue` are decoupled: clicking hierarchies/measures in Data Explorer does not build a live Pivot Query or sync with `FilterBuilder` / generated MDX.
3. `FilterBuilder.vue` lacks cube-bound dimension member lookup and currently behaves as a generic table filter.
4. `Connections.vue` only handles basic local/legacy settings rather than multi-engine datasources (`ClickHouse`, `Doris`, `StarRocks`, `DuckDB Lakehouse / Iceberg / Delta`) and multi-catalog bindings.
5. Results only render as a flat table (`ResultsGrid`), lacking an interactive **Pivot Matrix** mode (row headers × column headers × formatted measures), `EXPLAIN MDX` IR/SQL stage trace, and one-click Excel `.odc` / Power BI `.pbids` onboarding exports.

## 2. Principle

> YAML stays the GitOps source of truth; the Visual Cube Designer, Data Explorer, and Pivot Query Console are live bidirectional projections over that model, strictly adhering to `DESKTOP-UI-SPEC.md`.

## 3. Phases

### P2.1 — Physical Introspection & Bidirectional Visual Cube Designer (`Schema.vue` + `VueFlow`)
- Add Tauri/control-plane endpoints to introspect physical catalogs, tables, columns, primary/sort keys, and estimated row counts (`SchemaIntrospector`) from configured datasources.
- Build `@vue-flow/core` interactive ER/Star-Schema Canvas (`CubeGraphPanel` V2) with drag-and-drop table nodes, relationship join edges (`many_to_one`, `one_to_one`, `many_to_many`), hierarchy level ordering, measure expression builder, and RLS role rule editor.
- Bidirectional sync between visual state and Monaco YAML editor (`Schema.vue` split view) with AST-safe YAML serialization and live Validate + Publish + Auto-Invalidation feedback.

### P2.2 — Connected Analytical Workbench (`Explorer` → Pivot Drop-Zones → `FilterBuilder` → Results)
- Connect Data Explorer drag/click actions directly to `PivotShelf` drop-zones (`Rows`, `Columns`, `Measures`, `Slicer/Filters`) that synthesize valid MDX on the fly and keep code ↔ pivot synced.
- Bind `FilterBuilder.vue` to live cube levels and L1-cached dimension members (`Search & multi-select members` + numeric measure thresholds).
- Add **Pivot Matrix** view mode alongside Flat Table mode inside `Query.vue` + **EXPLAIN MDX** stage visualizer (`AST → OLAP IR (with RLS) → Path A/B Decision → Relational IR → Dialect SQL`).

### P2.3 — Multi-Engine Datasource Wizard & BI Client Onboarding Center
- Upgrade `Connections.vue` with typed datasource forms (ClickHouse, Doris, StarRocks, DuckDB/Iceberg/Delta/S3), OS keychain credential storage, and "Test Connection & List Schemas".
- Add BI Onboarding Wizard on Dashboard/XMLA views:
  - Generate downloadable Excel `.odc` (Office Data Connection) & copyable MSOLAP connection snippet.
  - Generate Power BI `.pbids` / Flight SQL connection bundle with TLS/auth guidance and step-by-step verification status.

## 4. Risks and mitigations

| Risk | Mitigation |
|---|---|
| Visual save clobbers user comments or hand-written YAML anchors | Preserve YAML order/sections via structured serializer + show unified diff before applying or publishing |
| Putting Monaco or VueFlow instance inside Vue `ref()` freezes renderer | Strictly hold non-reactive plain module/component variables (`AGENTS.md` rule) |
| Regression of existing 104+ Playwright journeys | Keep all existing `data-testid` / ARIA roles / `DESKTOP-UI-SPEC` tokens intact and add dedicated designer/pivot journeys |

## 5. Rollback

Feature-flag the Visual Designer tab behind a split-mode toggle in `Schema.vue` while keeping the Monaco YAML editor and flat results grid functional at all times.

# OlapAssist Studio Visual Cube Designer & Workbench UX — Spec

**Version:** 1.0 (2026-12-01)
**Applies to:** `crates/rolap-desktop`, `crates/rolap-desktop/apps/desktop`
**Normative companions:** [`STUDIO-VISUAL-DESIGNER-UX-PLAN.md`](STUDIO-VISUAL-DESIGNER-UX-PLAN.md), [`DESKTOP-UI-SPEC.md`](DESKTOP-UI-SPEC.md)
**ADR:** [`docs/adr/0020-visual-cube-designer-bidirectional-yaml.md`](../docs/adr/0020-visual-cube-designer-bidirectional-yaml.md)

---

## 1. Visual Cube Designer & Introspection

1. **Physical Schema Browser:** Studio lists databases/tables/columns from active ClickHouse, Doris, StarRocks, or DuckDB/Lakehouse datasources without exposing credentials in UI state or logs.
2. **Bidirectional Canvas ↔ YAML:** Adding a dimension, hierarchy level, measure, join edge, or RLS role in the visual canvas updates the YAML buffer immediately; editing YAML updates the canvas without losing focus or freezing Monaco.
3. **Validation & Publish:** Invalid joins/cycles/duplicate names underline cleanly in Monaco and highlight offending canvas nodes/edges; publishing emits `SchemaReloaded` audit event and invalidates L0–L3 cache.

## 2. Analytical Workbench & Pivot Console

1. **Explorer-to-MDX Synthesis:** Dragging/selecting dimensions and measures onto `Rows`, `Columns`, `Measures`, and `Filters` synthesizes valid MDX and runs or previews it in `Query.vue`.
2. **Cube-Bound FilterBuilder:** Dimension member dropdown loads real members (via XMLA `Discover` / L1 cache) rather than static placeholder text.
3. **Pivot Matrix & EXPLAIN MDX:** Users can toggle between Flat Virtualized Grid and Hierarchical Pivot Matrix, and inspect all lowering stages (`OLAP IR`, injected RLS predicate, Path A/B routing, compiled SQL).
4. **BI Onboarding Exports:** Exporting `.odc` for Excel and `.pbids` for Power BI produces valid connection files pre-populated with the active profile's URL and catalog.

## 3. Accessibility & Regression Gate

1. Zero `axe` critical/serious violations across light and dark themes at all existing matrix viewports.
2. Monaco and VueFlow instances remain outside reactive `ref()` proxies (`page.evaluate` responsiveness invariant passes across tab switches).

## 4. Verification Gates

```bash
npm test --prefix crates/rolap-desktop/apps/desktop
npm run typecheck --prefix crates/rolap-desktop/apps/desktop
npm run build --prefix crates/rolap-desktop/apps/desktop
npx playwright test --config playwright.no-webserver.config.ts
```

## 5. Explicit Non-Goals

1. Full BI dashboard/storytelling author (charts/dashboards stay in Excel & Power BI; Studio is an administrative, modeling, and verification workbench).
2. Unpinned plaintext password export inside `.odc`/`.pbids` files.

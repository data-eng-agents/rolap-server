# Browser Pivot Builder, Share Links & `.xlsx` / `.odc` Export — Plan

**ADR:** [`ADR-0024`](../docs/adr/0024-governed-mcp-pgwire-and-browser-pivot.md) · [`ADR-0001`](../docs/adr/0001-olap-ir-as-architectural-center.md)
**SPEC:** [`BROWSER-PIVOT-SHARE-XLSX-SPEC.md`](BROWSER-PIVOT-SHARE-XLSX-SPEC.md)
**Design Spec:** [`DESKTOP-UI-SPEC.md`](DESKTOP-UI-SPEC.md)
**Owner areas:** `rolap-desktop`, `rolap-server`
**Status:** In Progress

---

## 1. Objective & Scope

Give analysts immediate, zero-install OLAP analysis right inside `OlapAssist Studio` — matching SSAS / XLTable pivot ergonomics while preserving live `rolap-ir` security and multi-engine execution:

1. **4-Zone Interactive Pivot Builder (`PivotMatrix.vue` + `src/lib/pivotMatrix.ts`):**
   - Zones: `Filters`, `Columns`, `Rows`, `Values` (measures), populated from the active catalog's cube metadata (`CubeExplorer` fields + `folder` grouping).
   - Pure cross-tab query builder (`buildPivotMdx`) generating valid MDX against `rolap-server`, plus deterministic 2D cross-tab reshaping (`buildCrossTabMatrix`) computing row/column headers, cell values, subtotals, and grand totals.
   - Seamless view toggle inside `Query.vue` (`MDX Console` | `Pivot Builder`) without disturbing existing keyboard shortcuts or console tabs.
2. **Interactive Cell Drillthrough Drawer:**
   - Clicking any data cell in the cross-tab matrix runs a governed `DRILLTHROUGH` (`semantic_drillthrough` / `POST /semantic/drillthrough`) scoped strictly to that cell's row/column coordinates + active slicer filters, displaying row-level source records in a clean detail drawer.
3. **Shareable Report Links (Re-Evaluated Under Viewer RLS):**
   - Named pivot report definitions persisted on the server (`POST /pivot/reports`, `GET /pivot/reports/{id}`) and/or portable encoded URL payloads (`?pivot=<base64url>`).
   - Opening a share link restores only the *query definition* (`catalog`, `cube`, `rows`, `columns`, `values`, `filters`) — never cached data rows — so every viewer re-runs through `rolap-ir` with their own role/RLS identity (`ADR-0001`).
   - Dispatches `EventType::PivotReportShared` through `EventDispatcher`.
4. **Clean `.xlsx` & Live `.odc` Export (`src/lib/pivotMatrix.ts`):**
   - Pure zero-dependency TypeScript generator producing a genuine OOXML `.xlsx` workbook (minimal ZIP + shared strings / inline strings + clean numeric cells + header styles — **not** HTML-disguised `.xls`).
   - Live Office Data Connection (`.odc`) generator targeting `<server>/xmla` + catalog + cube so Excel opens a live MSOLAP PivotTable bound to the same cube in one double-click.
   - Dispatches `EventType::PivotReportExported` through `EventDispatcher`.

---

## 2. Phases

1. **Phase B1 (`rolap-server` + `rolap-desktop` IPC):**
   - Add `POST /pivot/reports`, `GET /pivot/reports`, and `GET /pivot/reports/{id}` backed by metadata store/state + `EventType::PivotReportShared` dispatch + `"pivot.reports"` capability.
   - Add Tauri commands (`create_pivot_report`, `get_pivot_report`, `list_pivot_reports`) and audit event forwarding.
2. **Phase B2 (`src/lib/pivotMatrix.ts` + unit tests):**
   - Implement `buildPivotMdx`, `buildCrossTabMatrix`, `buildDrillthroughMdx`, `buildOdcDocument`, `buildXlsxBytes` (real PKZIP + OOXML XML sheets), and `encodePivotShareState`/`decodePivotShareState` cleanly with zero `@/` alias imports so `node --test` verifies every byte/matrix invariant directly.
3. **Phase B3 (`src/components/PivotMatrix.vue` + `src/pages/Query.vue`):**
   - Build semantic-token-only UI (`bg-surface`, `border-border`, `tabular-nums`, single-line buttons, accessible roles).
   - Wire cell-click Drillthrough modal/drawer, `.xlsx` / `.odc` / `.csv` exports, and Copy Share Link.
4. **Phase B4 (Playwright E2E):**
   - Add `e2e/journeys/pivot-wizard-sql.spec.ts` verifying 4-zone pivot building, cross-tab totals, drillthrough drawer, `.xlsx`/`.odc` export actions, and share link creation/load.

---

## 3. Risks & Mitigations

| Risk | Mitigation |
|---|---|
| Cached share snapshot leaks restricted data across roles | Share records store **query config only** (never cell results); re-execution flows through `rolap-ir` under the viewer's session identity. |
| Large cross-tab hangs browser DOM | Cap rendered matrix cells cleanly with status banner + server governor limit warning and `.xlsx`/`.csv` download fallback. |
| Hardcoded Tailwind palette colors break `T-UNIT-04` | Enforce 100% semantic CSS tokens (`--surface`, `--border`, `--foreground`, `--primary`) verified by `tokens-hardcoded.test.ts`. |

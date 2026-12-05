# Browser Pivot Builder, Share Links & `.xlsx` / `.odc` Export — Acceptance Spec

**Plan:** [`BROWSER-PIVOT-SHARE-XLSX-PLAN.md`](BROWSER-PIVOT-SHARE-XLSX-PLAN.md)
**ADR:** [`ADR-0024`](../docs/adr/0024-governed-mcp-pgwire-and-browser-pivot.md)

---

## 1. Functional Acceptance Criteria

1. **4-Zone Pivot Builder & MDX Generation:**
   - Selecting cube measures into `Values` and dimension hierarchies/levels into `Rows`, `Columns`, and `Filters` renders a valid MDX statement (`buildPivotMdx`) using `NON EMPTY` sets and slicer tuples.
   - Executing the pivot populates a 2D cross-tab table (`buildCrossTabMatrix`) with distinct column headers, row headers, row subtotals, column totals, and grand totals formatted cleanly with `tabular-nums`.
2. **Interactive Cell Drillthrough:**
   - Clicking a numeric cell invokes `DRILLTHROUGH` for that exact coordinate tuple (`buildDrillthroughMdx` → `POST /semantic/drillthrough`) and opens a drawer displaying underlying source rows + exact executed SQL.
3. **Zero-Dependency Clean `.xlsx` & `.odc` Export:**
   - `buildXlsxBytes` emits a valid PKZIP archive (`PK\x03\x04` header, `[Content_Types].xml`, `_rels/.rels`, `xl/workbook.xml`, `xl/worksheets/sheet1.xml`, `xl/styles.xml`) containing numeric cells without string corruption and readable by Excel / LibreOffice / `openpyxl`.
   - `buildOdcDocument` emits a valid MSOLAP Office Data Connection `.odc` referencing the configured server `/xmla`, catalog, and cube name.
   - Triggering `.xlsx`, `.odc`, or `.csv` export dispatches a `pivot_report_exported` telemetry/audit event via `eventDispatcher`.
4. **Governed Shareable Report Links:**
   - Saving/sharing a pivot creates a persisted report config via `POST /pivot/reports` (`EventType::PivotReportShared` emitted on server) and generates a share URL carrying the report ID / serialized layout state with zero cached data rows.
   - Navigating to `#/query?pivot=...` or `#/query?report=<id>` restores the 4-zone pivot state and executes fresh under the current user's RLS credentials.

---

## 2. Automated Verification Commands

```bash
# 1. Pure matrix, MDX, OOXML .xlsx, .odc & share codec unit tests
npm --prefix crates/rolap-desktop/apps/desktop test

# 2. TypeScript + design token lint + Vite bundle
npm --prefix crates/rolap-desktop/apps/desktop run typecheck
npm --prefix crates/rolap-desktop/apps/desktop run build

# 3. Playwright E2E journey
npx --prefix crates/rolap-desktop/apps/desktop playwright test --config crates/rolap-desktop/apps/desktop/playwright.no-webserver.config.ts e2e/journeys/pivot-wizard-sql.spec.ts
```

```powershell
# 4. Rust server share-report & drillthrough route tests (Windows host)
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-server
```

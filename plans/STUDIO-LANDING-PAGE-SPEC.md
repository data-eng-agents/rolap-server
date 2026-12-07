# Spec — Informative Studio Landing Page

> Plan: [`plans/STUDIO-LANDING-PAGE-PLAN.md`](STUDIO-LANDING-PAGE-PLAN.md)
> Normative UI Constitution: [`plans/DESKTOP-UI-SPEC.md`](DESKTOP-UI-SPEC.md)

## 1. Functional Acceptance Criteria

1. **Informative Two-Column Hero on `/`:**
   - Displays OlapAssist Studio brand identity, two-line value proposition headline with primary accent contrast, and concise multi-engine/protocol description.
   - Provides working Primary CTA (`/query?mode=pivot`), Secondary CTA (`/cubes/new`), and utility actions (`/onboarding`, `/connections/new`, `/xmla`) with zero dead buttons.
   - Displays a dashed-border **YAML Drop Zone & Capability Matrix** card organizing supported engines, BI/protocol endpoints, semantic modeling capabilities, and export workflows in scannable monospace groups.
2. **Real `.yaml` / `.yml` Schema Drop & Import:**
   - Dropping or selecting a `.yaml`/`.yml` file validates extension, path safety (no `..`, `/`, or `\`), non-empty content, and size cap (≤ 512 KB) via `validateDroppedSchemaFile()`.
   - Valid files save into `schemas/<sanitized_name>` via `useSchemaStore().createFile` when in Tauri runtime and route directly to `/schema` (in browser preview, displays a clear non-blocking informational toast without throwing unhandled errors).
   - Invalid files display a clear inline + toast validation error without navigating away.
3. **Engineering Pillars & Keyboard Shortcuts Strip:**
   - Renders 3 concise value cards grounded in implemented architecture (SQL pushdown, XMLA parity, IR-level RLS/tracing).
   - Renders a single-row Keyboard Shortcuts bar listing active shortcuts (`Ctrl+K`, `Ctrl+Enter`, `Ctrl+S`, `Ctrl+B`) with a working trigger to open the Command Palette.
4. **Live Operational Dashboard Preservation (J1 Invariants):**
   - Renders a visible heading with exact accessible name `Dashboard`.
   - Fetches real state via `get_server_info`, `list_databases`, `get_active_database`, and capability-gated `query_history` / `get_audit_summary` (never invoking `DISCOVER_DATASOURCES` or fabricating numbers).
   - Preserves the exact sibling `<p>Label</p><p>Value</p>` DOM structure for `Connection`, `Databases`, `Cubes`, and `Active DB` tiles so `e2e/journeys/dashboard.spec.ts` passes unchanged.
   - Renders the collapsible `Recent Queries` panel with `Show all` / `Collapse` toggle and working `Run` / `Logs` cross-jumps, plus the conditional Getting-Started checklist when databases or cubes are missing.

## 2. Design System & Accessibility Constraints

1. **Zero Hardcoded Palette Classes (`T-UNIT-04`):** Every surface, text, border, and accent class resolves through semantic tokens in `src/assets/index.css`.
2. **Dual-Theme Contrast (`T-UNIT-01`):** Light and dark modes maintain ≥ 4.5:1 body text contrast and ≥ 3:1 focus ring contrast.
3. **Zero-Pill Metadata Discipline:** Static capability tokens and trust strips use unboxed text with `·` separators rather than rounded pill capsules.
4. **Accessibility:** All interactive controls have accessible names, visible `:focus-visible` outlines, single-line button labels (`whitespace-nowrap`), and `tabular-nums` on all numeric telemetry.

## 3. Verification Commands

```bash
# Container / Desktop Frontend Gate
cd crates/rolap-desktop/apps/desktop
npm test
npm run typecheck
npx vite build

# Host E2E Gate (Windows)
npx playwright test --config=playwright.no-webserver.config.ts e2e/journeys/dashboard.spec.ts e2e/journeys/navigation.spec.ts e2e/regressions/accessibility.spec.ts
```

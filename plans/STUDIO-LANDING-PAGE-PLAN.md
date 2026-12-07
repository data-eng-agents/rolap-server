# Plan — Informative Studio Landing Page (Workbench Home Redesign)

> Normative design spec: [`plans/DESKTOP-UI-SPEC.md`](DESKTOP-UI-SPEC.md)
> Acceptance criteria: [`plans/STUDIO-LANDING-PAGE-SPEC.md`](STUDIO-LANDING-PAGE-SPEC.md)
> Tracking index: [`Task-List.md`](../Task-List.md)

## 1. Goal & Motivation

`Index.vue` (`/`) currently opens to a utilitarian status box and four generic quick-start buttons. First-time users and daily engineers arriving at the studio see neither the full scope of engines/protocols supported by ROLAP Manager nor a frictionless drag-and-drop entry point for semantic cube YAML files.

This plan redesigns `/` into an **informative, high-craft workbench landing canvas** adapted from the DataReaver desktop workbench pattern while strictly preserving:
- All live control-plane telemetry (`get_server_info`, `list_databases`, `get_active_database`, capability-gated `query_history` and `get_audit_summary`).
- All existing Playwright `J1` (`e2e/journeys/dashboard.spec.ts`) and `J3.0` (`e2e/journeys/navigation.spec.ts`) contracts.
- 100% semantic oklch design tokens (`DESKTOP-UI-SPEC.md` R-20 / `T-UNIT-04`), light + dark contrast compliance (`T-UNIT-01`), and zero fabricated telemetry (`R-12`).

## 2. Architecture & Component Structure

1. **Pure Data & Helpers (`src/lib/landingCatalog.ts` + `src/lib/landingCatalog.test.ts`)**
   - `CAPABILITY_GROUPS`: Structured capability matrix covering:
     1. *OLAP & Lakehouse Engines* (`ClickHouse`, `StarRocks`, `Apache Doris`, `DuckDB v2`, `Iceberg REST`)
     2. *BI & Protocol Endpoints* (`Excel XMLA / MDX`, `Power BI / Power Query M`, `PostgreSQL Wire SQL`, `Governed AI MCP`)
     3. *Semantic Modeling & Governance* (`Star / Snowflake / Degenerate`, `Semi-Additive & Offsets`, `IR Row-Level Security`, `Governed Drillthrough`)
     4. *Exports & Workflows* (`Clean .xlsx`, `Live .odc`, `Formula-Safe CSV`, `RLS Share Links`, `GitOps YAML`)
   - `VALUE_PILLARS`: Three concrete engineering value cards grounded in verified capabilities (no hype, no fake numbers).
   - `STUDIO_SHORTCUTS`: Scannable keyboard shortcut strip synced with real shell shortcuts (`Ctrl+K`, `Ctrl+Enter`, `Ctrl+S`, `Ctrl+B`).
   - `validateDroppedSchemaFile(fileName, content)`: Pure validator for `.yaml`/`.yml` drag-and-drop cube imports (rejects non-YAML extensions, empty payloads, path traversal characters, oversized payloads, and normalizes safe target paths under `schemas/`).
2. **Workbench Home (`src/pages/Index.vue`)**
   - **Two-Column Editorial Hero** with subtle semantic `--primary` radial wash (adapts to light/dark and all accent themes):
     - Left: Brand lockup, bold 2-line `text-balance` display headline (*"Slice live warehouses. Zero data copies."*), concise description, Primary CTA (`Open Pivot & MDX →`), Secondary CTA (`New Cube Wizard →`), tertiary utility links (`Setup Guide`, `New Connection`, `XMLA & Excel`), and unboxed architectural trust line.
     - Right: Dashed-border interactive **YAML Drop Zone + Capability Matrix Card** supporting drag-and-drop and click-to-browse `.yaml`/`.yml` import into Schema Studio.
   - **3-Column Engineering Pillars Strip** (single-elevation cards with tinted semantic icons).
   - **Keyboard Shortcuts Strip** (single-row bar with `<kbd>` badges and `Command Palette →` action).
   - **Live Operational Dashboard Section** (`<h2>Dashboard</h2>` + `Refresh` button, live Control Plane status banner, 4-cell stat strip preserving `J1` `tileValue()` sibling `<p>` structure, conditional Getting-Started checklist when `databases === 0 || cubes === 0`, and collapsible `Recent Queries` feed with `Run` / `Logs` cross-jumps).
3. **Command Palette Alignment (`src/components/command-menu-panel.vue`)**
   - Add `/onboarding`, `/connections/new`, `/cubes/new`, and `/logs` so keyboard navigation matches the landing page actions.

## 3. Phases

1. **Phase 1 — Plan, Spec & Pure Catalog Module:** Author PLAN/SPEC pair, create `src/lib/landingCatalog.ts` and `src/lib/landingCatalog.test.ts` covering capability metadata, shortcut entries, and dropped-YAML validation.
2. **Phase 2 — Implement Landing Page & Command Palette Updates:** Rebuild `src/pages/Index.vue` strictly on semantic tokens with real YAML drop/import handling, preserving `J1` selectors and live telemetry. Update `command-menu-panel.vue`.
3. **Phase 3 — Verification:** Run `npm test` (including `T-UNIT-04` token check and `T-UNIT-01` contrast check), `vue-tsc`, and `vite build`. Confirm zero regressions on host Playwright `J1`, `J3.0`, and `accessibility.spec.ts`.

## 4. Risks & Rollback

- **Risk:** Breaking `e2e/journeys/dashboard.spec.ts` `tileValue()` XPath selectors (`p` label + immediately following `p` value) or `getByRole('heading', { name: 'Dashboard' })`.
  - *Mitigation:* Keep the exact `<p>Connection</p><p>...</p>`, `<p>Databases</p><p>...</p>`, `<p>Cubes</p><p>...</p>`, `<p>Active DB</p><p>...</p>` markup and explicit `<h2>Dashboard</h2>` heading inside `<main>`.
- **Risk:** Hardcoded Tailwind palette colors breaking `T-UNIT-04`.
  - *Mitigation:* Use strictly semantic token classes (`bg-surface`, `bg-surface-2`, `bg-primary-soft`, `text-primary`, `text-fg-secondary`, etc.) and verify with `npm test`.
- **Rollback:** Revert `src/pages/Index.vue` and remove `src/lib/landingCatalog.*` with zero schema/backend migration impact.

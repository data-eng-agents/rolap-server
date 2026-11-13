# Desktop UI Spec — OlapAssist Studio

> Companion to `docs/SPEC.md` (v1 product spec) and `DESKTOP_SPEC.md` (control-plane
> HTTP layer). Covers only the Tauri 2 + Vue 3 desktop shell: chrome, results
> grid, explorer, filters, SQL panel, landing page, tests.
>
> Adapted from the DataVu redesign rules (`00_*.md`–`09_*.md` in the sibling
> `DataVu` project) for this repo's actual stack: **Tailwind 4** (not 3.4),
> **reka-ui** (already migrated, not radix), **TanStack Vue Table v8** (not v9),
> **node:test** + **Playwright** (not vitest), ClickHouse/Doris types (not
> DuckDB types), i18n via vue-i18n (labels through `$t()` where user-facing).
> DataVu rules are referenced by ID; each rule is marked adopted / adapted / not
> applicable with the ROLAP-specific mapping noted.

---

## 1. Purpose

Rebuild the OlapAssist Studio desktop experience — shell, results grid,
explorer, filters, profile, SQL panel, landing — around the existing working
engine. The Rust engine (XMLA/MDX → ClickHouse/Doris SQL → MDDataSet) is
frozen; no Rust changes are in scope for this spec except through the existing
Tauri command surface (`invoke` wrapper in `src/lib/tauri.ts`).

The "what is wrong today" reference is the current desktop, audited per §4
below; every defect gets an ID (V-xx) mapping to a fix and a test.

---

## 2. Stack assumptions (verified, do not change)

| Area | ROLAP | DataVu (reference) | ROLAP-specific note |
|---|---|---|---|
| CSS engine | Tailwind 4 (`@tailwindcss/vite`, `@theme inline`, oklch tokens in `src/assets/index.css`) | Tailwind 3.4 (`tailwind.config.ts`, HSL triplets) | Token *names* map; *syntax* does not. Copy names/roles, not CSS. |
| Component lib | reka-ui 2.10.5 (already migrated from radix-vue) | radix→reka migration | ROLAP is already done; keep reka, never add radix or a second primitive lib. |
| Table lib | @tanstack/vue-table v8.21.3 + @tanstack/vue-virtual (installed, unused) | TanStack Table v9 | Do not upgrade to v9 without a new ADR (breaking API, R-13 justification). Port patterns to v8 API. |
| Unit tests | `node --test src/**/*.test.ts` | vitest + Vue Test Utils | Keep node:test; port only pure-function/component-adjacent tests that run under node:test. |
| E2E | Playwright, fake IPC bridge (`e2e/harness`), single `Desktop Chrome` project | Playwright, mocked Tauri backend, 5 viewports × 2 themes, axe, shots | Keep the real-build `vite preview` server; add viewports/themes/axe/shots. |
| Fonts | Google Fonts CDN import in `index.css` (`Noto Serif`) | Bundled `@fontsource-variable` | Replace CDN with system stack now (offline-safe); bundled fonts deferred as optional dep. |
| i18n | vue-i18n (`src/i18n/locales/en.json`) | none | Every user-facing label goes through `$t()`; no hard-coded English strings in UI. |
| Window | minWidth 900 / minHeight 600, decorations on | exact match | Already compliant with DataVu §3.4 / §12. |
| Persistence | `rolap.db` (libSQL) + `OlapAssist.yaml`; query workspace in localStorage | SQLite viewport schema + uiPrefs store | localStorage for query workspace is AGENTS-listed future work; viewport state (widths/order/visibility) must not go to SQLite without an ADR. |

---

## 3. Rules adopted from DataVu (00–09)

Each rule below is stated as it applies to ROLAP, with the source file and rule
ID where it comes from. Rows marked **N/A** are DataVu-specific and carry no
action.

### 3.1 Global agent rules (from `00_INDEX_AND_AGENT_RULES.md`)

| ID | Rule | ROLAP mapping | Verdict |
|---|---|---|---|
| R-10 | Read before write: discovery checklist before first code change of a milestone; write `docs/DISCOVERY.md`. | Mandatory for any desktop UI milestone. Checklist D-01→D-15 (see §3.2) answered in `docs/DISCOVERY.md`. | Adopted |
| R-11 | No dead controls. Buttons/menu items the engine does not support must not appear; list unsupported features in the milestone report instead. | Query Console must not offer MDX features the grammar doesn't support (group-by, aggregate, format...). Schema Studio must not offer Doris capabilities (`rolap-connector::Capabilities` says `NotImplemented`). | Adopted |
| R-12 | No fabricated data. Unavailable stats show an "unavailable" indicator, never an invented number. | Schema/profile panels and governor status show `—`/unavailable; never invent row counts, timings, or cardinality. | Adopted |
| R-13 | No dependency without justification: name, version, reason, size impact, alternative considered — listed in the milestone report. | Applies to any new npm or Rust dep. Reka-ui already present; no second primitive lib. | Adopted |
| R-14 | Do not load whole datasets into frontend JS memory. Rows in memory never exceed the active page size; tests enforce this. | Results grid: `RESULT_RENDER_LIMIT = 500` slice renders but full `rows` stay in memory (`Query.vue:109`). Fix: server-side pagination or virtualization; bound by test. | Adopted (gap today) |
| R-15 | Reuse before create. Migrate existing components; do not duplicate with new names; keep file names unless renamed by spec. | Shadcn/reka `ui/` components reused; grid is a custom renderer, never shadcn `Table`. | Adopted |
| R-16 | No browser-only APIs for native ops: file dialogs, drag-drop, clipboard, window ops go through Tauri APIs. | `copySql`/`copyCsv` in `Query.vue` use `navigator.clipboard` with Tauri-plugin fallback per D-12 capabilities. | Adopted |
| R-17 | No localStorage for viewport state; UI prefs reuse the theme-toggle mechanism. | Query workspace in localStorage is listed future work (allowed today). Density/explorer width/gridlines go in a store persisted like theme (not SQLite). | Adapted |
| R-18 | No HTML5 drag-and-drop for in-app reordering on Windows; pointer-events based (Tauri file-drop can break it in the webview). | @dnd-kit already installed; reorder (if any) uses pointer events with `forceFallback: true`, verified in packaged app. | Adapted |
| R-19 | Accessible by default: every icon-only control has `aria-label` + tooltip; every interactive element has visible `:focus-visible`. | Current: icon buttons in `Query.vue` toolbar lack `aria-label` (gap); focus ring via Tailwind ring tokens. | Adopted (gap today) |
| R-20 | Tokens only: no hard-coded colors, radii, or font sizes in components; everything via tokens. | 18 hard-coded Tailwind-palette classes across 7 files (`bg-blue-100`, `text-green-500`, ...). Fix + lint test T-UNIT-04. | Adopted (gap today) |

### 3.2 Discovery checklist (from `03_ARCHITECTURE.md` §1)

Before M1 code, `docs/DISCOVERY.md` answers D-01→D-15 for the desktop:
- D-01 exact versions (`vue`, `pinia`, `tailwindcss`, `@tanstack/*`, `reka-ui`, `lucide`, `vite`, `typescript`, `node:test`)
- D-02 `tailwind` in `vite.config.ts` / `@theme inline` in `index.css`, `components.json`
- D-03 files in `src/components/ui/` and where used
- D-04 Tauri command payload shapes (quote from `crates/rolap-desktop/src/commands/mod.rs` or the `invoke` wrapper)
- D-05 row value serialisation (numbers, dates, BLOB, NULL vs empty string — from server `MDDataSet` parsing in `crates/rolap-desktop/src/xmla.rs`)
- D-06 timing / row-count metadata in response (`elapsed_ms`, `row_count`) — yes, server sends both
- D-07 store fields/getters/actions (`queryTabs.ts`, `theme.ts`, `connections.ts`, `schema.ts`)
- D-08 sorting semantics (none today on grid; client-side only in history paging)
- D-09 filter model (none today; MDX slicers server-side)
- D-10 SQL source of truth (generated SQL from server, shown read-only in Query Console — matches DataVu SQL Panel Part B)
- D-11 recent files/storage (theme persisted via localStorage in `theme.ts`; workspace via `queryTabs.ts`)
- D-12 `tauri.conf.json` window config + capabilities (dialog, clipboard, opener)
- D-13 existing tests and how to run (`node --test`, Playwright `vite preview` on 1421)
- D-14 supported file formats (schema YAML; ClickHouse/Doris/DuckDB test datasource)
- D-15 existing keyboard handling (Ctrl+Enter run, Ctrl+S save in `Query.vue` capture-phase listener)

### 3.3 Design system (from `02_DESIGN_SYSTEM.md`)

Adapted to Tailwind 4 + oklch + reka-ui:

- **Colors (§2)** — surface scale, text/border/accents, column-kind accents mapped to ClickHouse kinds (Int/UInt/Float/Decimal/String/Date/DateTime/Array/Map/LowCardinality).
- **Contrast rule (§2.3)** — text pairs ≥4.5:1 both themes; focus ring ≥3:1. Unit test T-UNIT-01 parses `index.css` tokens and asserts this.
- **Typography (§3)** — system font stack (Inter Variable, Segoe UI Variable, Segoe UI, system-ui), no CDN; JetBrains Mono for monospace; size/weight table.
- **Density (§5)** — `data-density` on `<html>`, Compact/Standard/Comfortable, mirrored in `src/lib/density.ts` (test T-UNIT-02), persisted in theme store, applied via `useTheme()`.
- **Icons (§6)** — Lucide Vue; kind glyph mapping; size rules (16 toolbars, 14 dense rows, 12 inline glyphs).
- **Motion (§7)** — durations table; reduced motion globally.
- **Focus/selection/hover (§8)** — 2px ring + 1px offset; hover `accent`; selected `selection`.
- **Scrollbars (§9)** — thin, themed, never hidden; standard properties over webkit.
- **shadcn-vue setup (§10)** — reka-ui already in place; never use shadcn `Table` for virtualized grid; custom splitter over ResizablePanel; component inventory per milestone.
- **Dev-only design-system page (§11)** — `?view=ds` renders all tokens in 2 themes × 3 densities; tree-shaken in production; visual baseline.

### 3.4 Frontend architecture (from `03_ARCHITECTURE.md`)

- **Layout/scroll ownership (§3)** — root grid `auto auto minmax(0,1fr) auto`; `overflow: hidden` on root; single scroll container per region; `min-height: 0` on flex children.
- **Custom splitter (§4)** — `useSplitter()` pointer-based, clamps, keyboard, double-click reset.
- **Contracts (§6)** — frozen page request/response; stale-response dropped by `requestId`; round-trip timing exposed to status bar ("round trip", not "query time").
- **UI-prefs store (§7)** — density, panel widths, filter height, gridlines; persistence like theme toggle.
- **Utilities (§8)** — `columnKinds.ts`, `formatCell.ts`, `autoWidth.ts`, `density.ts`, `truncateMiddle.ts`, `shortcuts.ts`.
- **Perf rules (§9)** — no per-cell component instances; delegated tooltip; virtualizer overscan 8; CSS variable per column width; rAF throttling on resize; `shallowRef` row arrays; no `getBoundingClientRect` in per-cell loops.
- **Shortcut registry (§10)** — single `useShortcuts()` composable + `lib/shortcuts.ts` registry; `preventDefault()` on WebView2 accelerators (Ctrl+R, Ctrl+F, Ctrl+S, Ctrl+W); disabled during modals; hints from registry.
- **data-testid contract (§11)** — stable IDs for e2e; do not rename without updating test plan.
- **Tauri config checklist (§12)** — decorations true; min 900×600; dragDropEnabled true; capabilities minimal; WebView2 `color-scheme` respects `.dark`.

### 3.5 Results grid (from `04_GRID_SPEC.md`)

- TanStack Table v8 + Vue Virtual (installed); div-based, never `<table>`; single scroll container with sticky header inside it (§2).
- Column sizing defaults/min/max by ClickHouse kind; auto-width via `computeColumnWidths`; persistence; double-click auto-fit (§4).
- Header: kind glyph, name, sort arrow, menu, alignment by kind, `aria-sort`, multi-sort order digit (§5).
- Rows/cells: alignment by kind, tabular-nums, NULL vs empty string distinguished, delegated tooltip after 400 ms only if truncated, no per-cell components, complex-type summaries (§6).
- Selection/keyboard/copy: arrow keys, Home/End, PageUp/Down, Ctrl+Home/End; Ctrl+C copies raw value; context menu (§7).
- Pagination strip (§9): four distinct chevron icons, page input, range label, page-size select, disabled states, spinner after 150 ms.
- Acceptance G-01→G-30 as e2e/component specs (G-22 BIGINT > 2^53 precision is especially relevant to ClickHouse UInt64/Int128).

### 3.6 Shell & navigation (from `05_SHELL_AND_NAVIGATION.md`)

- Merged 40 px header row: brand, connection/query tabs inline, actions; native Windows title bar untouched (§2).
- Tab bar: middle-ellipsis filename with extension, close on hover/focus, full-path tooltip, overflow menu below 1100 px (§3).
- Sub-header: section tabs, sort/filter chips, explorer/filters toggles (§4).
- Status bar (§5): rows/page/columns/filters/sort, state dot + timing, format badge, dot separators, `role="status" aria-live="polite"`.
- Dialogs/toasts/menus (§6): Dialog radius 10 + shadow-dialog; Sonner bottom-right above status bar; menus radius 8 + shadow-popover; item height 28 px; Kbd aligned right.
- Command palette (§7) — `command-menu-panel.vue` exists; adopt item list (Open, Switch tab, Go to section, Toggle panels, Sort, Export, Toggle theme, Density).
- Responsive behavior (§8): explorer collapses to overlay below 1100 px; grid keeps ≥480 px.
- Landing page (§9): shown with no connection; drop zone; recent connections; supported-datasource badges; empty/loading/error states.

### 3.7 Explorer & filters (from `06_EXPLORER_AND_FILTERS.md`)

- **Explorer Part A** — search, tri-state visibility, kind glyph, sort badge, pivot marker, pointer-events reorder, menu parity (explorer dropdown == context menu == grid header menu), no dead controls (Group by/Aggregate/Format not shown unless engine supports), virtualization above 200 columns, sorting summary footer, keyboard reorder with live-region announcements. Adapted: ROLAP's explorer is cubes/dimensions/hierarchies/levels (semantic model), not DuckDB columns — column-kind operator matrix re-mapped to ClickHouse types.
- **Filter builder Part B** — draft vs applied state, Apply emits exactly one request, Cancel restores, unsaved indicator, per-kind operator matrix + validation messages, Apply disabled while invalid, no implicit execution, chips in sub-header, Ctrl+Enter apply, Esc cancel, focus return. Adapted: MDX slicers are server-side; applies to any future where-clause UI in the console.

### 3.8 Profile & SQL panel (from `07_PROFILE_SQL.md`)

- **SQL Panel Part B** — show *exact* executed SQL from the same function that ran it; placeholders + parameters list; deterministic formatter; highlight.js SQL-only highlighting (under 20 KB); copy SQL / copy with values; updates on state change; empty state. ROLAP Query Console already shows `result.sql` read-only; adopt formatter test (T-UNIT-09), parameters list, wrap toggle.
- **Profile Panel Part A Stage 1** — schema table with "unavailable" indicators, no invented values (R-12). Stage 2 backend (`datavu-profile-request` event, DuckDB SUMMARIZE) is DataVu-specific → N/A for ROLAP; ROLAP would use its own control-plane routes.

### 3.9 Test plan (from `09_TEST_PLAN.md`)

- Layer strategy (§1): Unit (node:test), Component (node:test + VTU where feasible), E2E (Playwright mocked Tauri), Rust (`cargo test`), Packaged-app manual (Orca/Excel), real-app automation optional.
- Package scripts (§2): add `test:shots`, `dev:mock`, `fixtures` if useful; keep `typecheck`/`lint`/`test`/`test:e2e`.
- Playwright config (§2): 5 viewports × light/dark, mock mode guarded so no mock code in production bundle (ROLAP already serves `dist-e2e` build, separate from `dist` — good).
- Unit tests (§3): T-UNIT-01 contrast, T-UNIT-02 density mirror, T-UNIT-03 kinds, T-UNIT-04 no hard-coded colors, T-UNIT-05 formatCell, T-UNIT-06 widths, T-UNIT-07 splitFilename, T-UNIT-08 pagination math, T-UNIT-09 SQL formatter, T-UNIT-10…16 characterization, T-UNIT-17 no mock code in bundle, T-UNIT-18 shortcuts, T-UNIT-19 validators, T-UNIT-20 menu parity. Ported where they run under node:test.
- Component tests (§4): T-CMP-01…13, ported where VTU works under node:test; otherwise covered by Playwright journeys.
- E2E (§5): E2E-01…45 with exact steps/pass criteria; many map to ROLAP pages.
- Visual regression (§6): `shots.spec.ts`, per scenario × viewport × theme PNGs, `maxDiffPixelRatio: 0.002`, mask volatile elements.
- Accessibility (§7): axe on every scenario both themes, zero critical/serious; keyboard-only walkthrough; screen reader smoke; reduced motion.
- Performance budgets (§8): T-PERF-01…07.
- Packaged-app manual checklist (§9): T-MAN-01…25 mapped to ROLAP pages (Grid, Scrolling, Shell, Shortcuts, Filters, Profile/SQL, Landing, Large file, DPI, Persistence).
- Regression matrix (§10), CI order (§13): fold into CONTRIBUTING.md / CI.

---

## 4. Audit of current desktop (defect register, DataVu method)

Defect IDs from DataVu's screenshot-audit method, applied to ROLAP:

| ID | Observation | Fix (spec ref) | Test |
|---|---|---|---|
| V-01 | Hard-coded palette colors bypass oklch tokens (18 classes, 7 files) | Replace with token classes; add T-UNIT-04 lint | T-UNIT-04 |
| V-02 | No contrast test; several muted-foreground pairs likely < 4.5:1 | T-UNIT-01 + token audit | T-UNIT-01 |
| V-03 | Light `--ring` too faint for 3:1 focus contrast; `--destructive-foreground` undefined | Darken light ring; add destructive-foreground | T-UNIT-01 |
| V-04 | No density system (`data-density`, `density.ts`, persisted pref) | Add density vars + store + useTheme | T-UNIT-02 |
| V-05 | Google Fonts CDN import breaks offline | System font stack; bundled fonts deferred | build check |
| V-06 | Results grid is `<table>` with 500-row JS slice, zebra stripes, no column ops, no NULL/empty distinction | Virtualized div-grid per §3.5 | G-01…G-30 |
| V-07 | No app-wide status bar (grid only has mini footer) | Add status bar per §3.6 | S-10 |
| V-08 | Shortcuts ad-hoc (capture-phase listener in Query.vue), no WebView2 accelerator registry | `useShortcuts()` + registry | T-UNIT-18 |
| V-09 | Icon buttons without `aria-label`; no axe coverage | aria-label + tooltip; axe in journeys | S-03, §7 |
| V-10 | Mojibake (U+FFFD) in `Query.vue` strings | Repair via `scripts/fix-mojibake.ps1` | build (no U+FFFD) |
| V-11 | No visual regression baseline | `shots.spec.ts` project | §6 |
| V-12 | No `docs/DISCOVERY.md` for desktop milestones | Write DISCOVERY.md | R-10 |

---

## 5. Out of scope

- Rust engine changes (XMLA, MDX, IR, SQL compiler, connectors) - governed by `AGENTS.md` hard rules and the archived `plans/archive/PLAN.md` Phase 3 closeout.
- Doris backend (Phase 4), Power BI/DAX (Phase 6).
- Licensing/entitlement (`docs/LICENSING.md`).
- Packaged-app installers (`tauri build`) — not spec scope. They build here (MSI + NSIS, 2026-11-13); only the post-install click-through is a manual checklist item, and no spec asserts it.

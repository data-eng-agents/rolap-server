# Desktop UI Plan — adopting DataVu rules in OlapAssist Studio

> Companion to the archived Phase 3 plan (`plans/archive/PLAN.md`) and
> `DESKTOP_UI_SPEC.md`. This is the actionable work list for the desktop UI
> redesign. Each milestone is **one branch, one agent session, one report at
> `docs/reports/Mx.md`**; a milestone closes only when all P0 criteria pass and
> the gate is green. P1 items either pass or carry a written deferral in the
> report.
>
> Order follows DataVu's dependency graph (M0→M1→M2→M3→M4→M5→M6→M7), adapted
> to ROLAP's stack and to the fact that Phase 3 closeout (T1–T8) owns the Rust
> engine. Desktop milestones proceed in parallel with, not instead of, T1–T8.

---

## Common gate commands (run from repo root, paste output into the report)

```powershell
# Frontend
cd crates/rolap-desktop/apps/desktop
npm run typecheck
npm run lint
npm test
npm run build
npm run test:e2e          # all Playwright projects
# Rust (always, even if no Rust changed — Global Definition of Done)
# from repo root, via scripts/cargo.ps1:
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 fmt --all -- --check
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 clippy --workspace --all-targets -- -D warnings
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test --workspace -j 2
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 build
```

Screenshot viewports (browser mock mode, Playwright): 1920×1080, 1668×835, 1440×900, 1100×700, 900×560; each in light and dark. Packaged-app screenshots: at least 1920×1080 light/dark plus one smaller window.

Rollback: each milestone lists its own rollback; all milestones are additive behind `AppShell`/feature flags until M7 removes legacy code.

---

## M0 — Baseline & test harness (no visual change)

**Goal:** know exactly what exists, protect it with tests, make future work verifiable.

Tasks:
1. Write `docs/DISCOVERY.md` answering D-01→D-15 (§3.2 of spec) for the desktop.
2. Add npm scripts: `lint` (eslint), `test:shots`, `dev:mock`, `fixtures` if useful.
3. Add vitest-or-node:test harness decision: keep `node --test`; document that component tests needing VTU run under Playwright instead (ROLAP stack decision, recorded in DISCOVERY.md).
4. Capture baseline screenshots of current desktop (all sections, dark theme, multiple query tabs) into `docs/baseline/`.
5. Write characterization tests for existing behaviour: SQL golden outputs, sort cycle (history paging), pagination reset, requestId stale handling (queryTabs), viewport persistence round trip. These stay green through later milestones.

Deliverables: `docs/DISCOVERY.md`, baseline screenshots, characterization tests, report.

Gate: common gate green; baseline tests pass against **unmodified** application code.

Rollback: none (additive).

---

## M1 — Design system (this session's start)

Scope: `DESKTOP_UI_SPEC.md` §3.3 (tokens, typography, density, motion, shadcn/reka setup, contrast rule).

Tasks:
1. Extend `src/assets/index.css` (Tailwind 4 `@theme inline`): add `--surface`, `--surface-2`, `--fg-secondary`, `--fg-tertiary`, `--fg-disabled`, `--selection`, `--success`, `--warning`, `--destructive-foreground` (both themes), `--kind-*` accents; darken light `--ring` so focus ≥3:1; add density vars `--row-h`, `--header-h`, `--explorer-row-h`, `--control-h` + standard/comfortable overrides; motion vars `--dur-fast`, `--dur-panel`.
2. Map new tokens into `@theme inline` `--color-*`/`--radius-*` declarations.
3. Replace Google Fonts CDN import with system font stack (Inter Variable, Segoe UI Variable, Segoe UI, system-ui; JetBrains Mono for mono); bundled `@fontsource` deferred as optional dependency (R-13 if added later).
4. Create `src/lib/density.ts` (`DENSITY` constants mirroring CSS) and apply `data-density` on `<html>` via `useTheme()`; persist density in `theme.ts` store; add density selector to `theme-popover.vue`.
5. **Tests (test-first):** `src/lib/contrast.test.ts` (T-UNIT-01: parse tokens from `index.css`, compute WCAG contrast, assert text ≥4.5:1 both themes, ring ≥3:1), `src/lib/density.test.ts` (T-UNIT-02: density.ts vs CSS vars), `src/lib/tokens-hardcoded.test.ts` (T-UNIT-04: grep `src/**/*.vue` for hard-coded palette classes with allowlist).
6. Fix mojibake (U+FFFD) in `Query.vue` via `scripts/fix-mojibake.ps1` (V-10).
7. Fix all hard-coded color violations found by T-UNIT-04 (V-01, ~18 classes across 7 files) to use token classes.

P0 acceptance: T-UNIT-01, T-UNIT-02, T-UNIT-04 pass; design-system page (`?view=ds`, dev-only) renders in 2 themes × 3 densities without console errors; no component hard-codes colours.

Deliverable: design-system screenshots (light, dark, three densities).

Rollback: revert branch (tokens additive).

---

## M2 — Results grid (virtualized)

Scope: `DESKTOP_UI_SPEC.md` §3.5. Grid mounted inside existing Query Console via thin adapter; M3 shell restyle does not touch grid code.

Tasks:
1. Replace `<table>` results renderer in `Query.vue` with div-based virtualized grid (TanStack v8 + vue-virtual), single scroll container, sticky header inside scroller.
2. Column sizing by ClickHouse kind (min/max/default, auto-width via `computeColumnWidths`), persistence, double-click auto-fit.
3. Header: kind glyph, name, sort arrow, `aria-sort`, alignment by kind, header menu (sort/clear/hide/auto-fit/copy).
4. Cells: alignment by kind, tabular-nums, NULL vs `""` distinguished, delegated tooltip after 400 ms only when truncated, no per-cell components, complex-type summaries.
5. Selection/keyboard/copy: arrow keys, Home/End, PageUp/Down, Ctrl+Home/End, Ctrl+C copies raw value; cell context menu.
6. Pagination strip (grid footer): four chevron icons, page input, range label, page-size select, disabled states, spinner after 150 ms.
7. BIGINT > 2^53 exact display (G-22).

P0 acceptance: G-01 to G-13, G-16, G-17, G-22 to G-25, G-27. P1: G-14, G-15, G-18 to G-21, G-26, G-28 to G-30, header reorder, autofit double-click.

Gate additions: perf run T-PERF-01…04 on results; packaged-app checklist sections A (grid) and B (scrolling).

Deliverable: screenshots of grid scrolled right, dark theme, perf table.

Rollback: keep old `<table>` renderer as `DataGridLegacy.vue` until M2 closes; delete in M7.

---

## M3 — Application shell

Scope: `DESKTOP_UI_SPEC.md` §3.6 §1–§8 (not landing page).

Tasks: `AppShell`, merged 40 px header, connection/query tab bar with middle-ellipsis + path tooltip, sub-header with section tabs + chips, status bar, `useShortcuts()` registry with WebView2 accelerators, splitter composable, dialogs/toasts/menus spec, responsive rules (explorer overlay below 1100 px), `tauri.conf.json` min size already compliant.

P0 acceptance: S-01 to S-13, S-15, S-16. P1: S-14, S-17, tab overflow behaviour, chips.

Gate additions: packaged-app checklist sections C (shell) and D (shortcuts), incl. Ctrl+R not reloading webview.

Deliverable: complete shell screenshots at all viewports; before/after composite vs baseline.

Rollback: shell isolated behind `AppShell`; revert branch.

---

## M4 — Data explorer

Scope: `DESKTOP_UI_SPEC.md` §3.7 Part A (explorer), adapted to semantic model (cubes/dimensions/hierarchies/levels/measures).

Tasks: search, tri-state visibility, kind glyphs (ClickHouse kinds), sort badge, pivot marker, pointer-events reorder with `forceFallback: true`, menu parity (explorer == context menu == header menu), no dead controls, virtualization above 200 columns, sorting summary footer, keyboard reorder with live-region announcements.

P0 acceptance: E-01 to E-07, E-10, E-11, E-13. P1: E-08, E-09, E-12, sorting summary, click-to-reveal column.

Gate additions: packaged-app drag reorder (T-MAN-09 equivalent) and splitter.

---

## M5 — Filter builder

Scope: `DESKTOP_UI_SPEC.md` §3.7 Part B + chips from §3.6 §4. Adapted to MDX slicers.

Tasks: draft vs applied state, Apply emits exactly one request, Cancel restores, unsaved indicator, per-kind operator matrix + validation messages, Apply disabled while invalid, no implicit execution, chips, Ctrl+Enter apply, Esc cancel, focus return.

P0 acceptance: F-01 to F-11, F-13. P1: F-12, F-14, F-15.

Gate additions: characterization golden comparison (F-10 equivalent) must pass.

---

## M6 — Profile, SQL panel, landing

Scope: `DESKTOP_UI_SPEC.md` §3.8 + §3.6 §9.

Tasks: Profile Stage 1 (schema table, "unavailable" banner, no fake values); SQL Panel improvements (deterministic formatter test, parameters list, wrap toggle, copy with values); landing page (no connection state, drop zone, recent connections, datasource badges, empty/loading/error).

P0 acceptance: P-01 to P-05, Q-01 to Q-06, L-01 to L-05.

Deliverable: screenshots of Profile (with banner), SQL (light/dark), landing page states.

---

## M7 — Integration, polish, performance, packaged build

Tasks:
1. Remove `DataGridLegacy.vue`, old styles, unused components; dead-code check.
2. Full regression (`DESKTOP_UI_SPEC.md` §9 regression matrix) at 5 viewports × 2 themes.
3. DPI check at 100/125/150 % Windows scaling.
4. Full manual packaged-app checklist (T-MAN-01…25 mapped to ROLAP).
5. Performance report on results grid (open time, page time, sort time, scroll fps, heap).
6. Accessibility pass (axe, keyboard-only walkthrough).
7. Update README: desktop shortcuts, how to run UI tests.

P0 acceptance: every P0 ID from M2–M6 passes on final build; no console errors; `scripts/verify.ps1` green; packaged installer launches; manual checklist signed off with screenshots.

Deliverable: final report, before/after comparison, known limitations list.

---

## Milestone dependency graph

```
M0 ─► M1 ─► M2 ─► M3 ─► M4 ─► M5 ─► M6 ─► M7
```

M4 needs grid (M2); M5 needs shell sub-header (M3) for chips; M6 landing needs header (M3).

---

## Explicitly not in this phase

- Rust engine changes (governor wiring, RLS end-to-end, corpus growth, DuckDB execution, Excel handshake) - owned by `plans/archive/PLAN.md` T1-T8; the remaining T4/T8 work is in `Task-List.md`.
- Doris backend, Power BI/DAX, licensed tiers.
- Tauri installers (manual checklist only).
- `vue-tsc` type errors pre-existing in the repo are not introduced by this plan; if `npm run typecheck` is red at baseline, M0 records it as a known limitation rather than blocking.

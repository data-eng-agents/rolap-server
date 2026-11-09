# UI Modernization — Plan

**Status:** R1–R9 done (2026-11-09)
**Scope:** `crates/rolap-desktop/apps/desktop` only. No Rust, no XMLA, no store
or command-contract changes.
**Companions:** [`DESKTOP-UI-SPEC.md`](../DESKTOP-UI-SPEC.md) is the normative
design system; [`UI-MODERNIZATION-SPEC.md`](UI-MODERNIZATION-SPEC.md) is the
acceptance spec for this pass. Where the two disagree, `DESKTOP-UI-SPEC.md`
wins and this file is wrong.

---

## 1. Principle

> Replace the presentation, not the data architecture.

Every value the UI shows already comes from a real command
(`get_server_info`, `list_databases`, `get_active_database`, `execute_mdx`, …).
A visual pass must therefore change *how* it is presented and nothing about
*what* is asked for. Any new call needs the same justification the old
dashboard failed: it either reports a fact or it does not exist.

The visual target is DataVu: dense rows, compact chrome, document tabs in the
header, a persistent left rail, a status bar, and no decorative empty space.

---

## 2. Constraints

1. **No new dependencies.** Tailwind 4, reka-ui, lucide, TanStack, `cn` and
   `tailwind-variants` are already present and sufficient.
2. **No hard-coded colours.** `src/lib/tokens-hardcoded.test.ts` fails the
   build on raw palette classes; every colour resolves through a token in
   `src/assets/index.css`.
3. **Contrast is a test, not a review note.** `src/lib/contrast.test.ts`
   asserts WCAG ratios for every text-on-surface pair in both themes.
4. **The e2e DOM contract is fixed.** `aside`, `header`, the breadcrumb row and
   `data-testid="app-shell"` must stay; the dashboard must keep
   `<h1>Dashboard</h1>` and, for each of `Connection`, `Databases`, `Cubes`,
   `Active DB`, a `<p>` label followed immediately by a sibling `<p>` value
   (`dashboard.spec.ts` reads exactly that shape).
5. **Full-bleed routes own their layout.** The shell adds no padding and no
   second scroller to a page that manages its own scroll.

---

## 3. Phases

### R1 — Token layer (`[x]`)

Rewrite `src/assets/index.css` as the single source of UI values:

- cool-neutral slate surface scale (`--background`, `--surface`, `--surface-2`,
  `--surface-3`, `--sidebar`) with an indigo accent;
- text scale `--foreground`, `--fg-secondary`, `--fg-tertiary`,
  `--fg-disabled`, each paired with a surface it meets 4.5:1 on;
- state tokens `--success`, `--warning`, `--destructive` plus their foregrounds;
- `--selection`, `--border`, `--border-strong`, `--ring`, `--kind-*` accents;
- density (`--row-h`, `--header-h`, `--explorer-row-h`, `--control-h`) with
  `[data-density='standard'|'comfortable']` overrides mirroring
  `src/lib/density.ts`;
- elevation (`--elevation-panel|popover|dialog`) mapped to `shadow-panel`,
  `shadow-popover`, `shadow-dialog`; motion (`--dur-fast`, `--dur-panel`);
- 13 px body type, 1.45 line height, thin token-themed scrollbars.

`scrollbar.css` is reduced to the standard `scrollbar-width`/`color`
properties Firefox needs; WebKit pseudo-elements live in `index.css` so they
can use tokens (they cannot use `var(--color-*)` from a separate unlayered
file reliably).

### R2 — App shell (`[x]`)

- `layouts/default.vue`: 44 px header (connection picker, document tabs,
  actions), 32 px breadcrumb row, content region, 26 px status bar, all inside
  the `data-testid="app-shell"` flex column.
- `components/ui/sidebar.vue`: 228 px rail, 60 px collapsed, brand block,
  active-item 2 px indicator, workspace nav, connections list with per-row
  probe, footer.
- `components/tab-bar.vue`: flat query tabs with a 2 px active underline,
  middle-truncated titles, `role="tab"` + `aria-selected`, close button.
- `components/status-bar.vue`: state dot, row count, column count, round-trip
  time, thin busy line.
- Header controls compacted to 28 px (`connection-select.vue`,
  `command-menu-panel.vue`, `toggle-theme.vue`).

### R3 — Dashboard (`[x]`)

`pages/Index.vue` becomes four bands: page header, connection hero, 4-stat
strip (divided, never invented), quick-start cards, recent-queries empty state.
The stat strip is the part the e2e suite pins — labels and values stay as
sibling `<p>` elements.

### R4 — Results grid (`[x]`)

`pages/Query.vue` moves from a nested-scroll table to one scroll container:

- TanStack `useVueTable` + `getCoreRowModel` (the previous `createTable` call
  threw `options.getCoreRowModel is not a function` and blanked the page);
- `@tanstack/vue-virtual` rows over a 30 px pitch, sticky header inside the
  same scroller, so horizontal and vertical scrolling cannot desynchronise;
- kind glyph per column header from `lib/columnKinds.ts`, numeric columns
  right-aligned with tabular figures, NULL vs empty string still distinct
  (`formatCell`);
- ARIA table semantics on the div structure (`table`/`rowgroup`/`row`/
  `columnheader`/`cell`, `aria-sort`), because the e2e suite resolves columns
  and cells by role;
- CSV export through `lib/csv.ts` (tested header row), replacing two inline
  joins that wrote `[object Object]` as the header.

### R5 — Heading scale (`[x]`)

All page `h1`s normalized to `text-lg font-semibold`; the old `text-2xl`/
`text-3xl font-bold` headings are gone from Connections, Explorer, Filter,
Logs, Profile, Schema, Settings, XMLA.

### R6 — Variant props (`[x]`)

`button.vue` and `badge.vue` declared
`defineProps<Props extends VariantProps<typeof variants>>()`. Vue's compiler
cannot resolve props through an imported generic constraint, so `variant` and
`size` landed in `$attrs` and every button rendered `default`/`default`.

Fixed by declaring literal unions (`ButtonVariant`, `ButtonSize`,
`BadgeVariant`) on `defineProps`; the `tv()` config is unchanged, so a variant
added in one place and not the other fails typecheck. `Button` also declares
and defaults `type`, which keeps a button inside the two `<form>` elements from
acting as an implicit submit.

Verified by `e2e/journeys/ui-controls.spec.ts`: the Schema page's Validate
button carries `border-input` and `h-9` and no `bg-primary`.

### R7 — Status pill (`[x]`)

The "Ready" pill now uses `bg-surface-3 text-fg-secondary ring-1 ring-border`
instead of `bg-muted text-muted-foreground`, and every state is token-only (the
`dark:` duplicates are gone). Measured in the e2e journey: background
luminance 0.02, text contrast ≈ 5.9:1 in dark theme.

### R8 — Remaining page polish (`[x]`)

Connections, Settings, Schema, XMLA and Logs were reviewed against the new
tokens at 1440×900 in both themes. What changed: the primary action on
Connections is now `sm`/28 px like the row actions, and every page heading is
on the shared `text-lg` ramp. No page re-layout was needed; the remaining
differences are content, not chrome.

### R9 — Verification (`[x]`)

1. `npm run typecheck` — clean; `npm test` — 119 tests, 0 failures.
2. `npx vite build --outDir dist-e2e` — built, served on
   `127.0.0.1:1421`, then `npx playwright test --config
   playwright.no-webserver.config.ts` — **92 passed**.
3. `docs/ui-refresh/` re-captured from that bundle (10 routes × light/dark at
   1440×900) and compared with `docs/baseline-current/`.
4. No journey spec was relaxed. Two were added (`ui-controls.spec.ts`) and they
   failed against the pre-fix code — the outline button rendered `bg-primary`,
   and the CSV header row was `[object Object]`.

---

## 4. Order and dependencies

R1 → R2 → R3/R4 (independent) → R5 → R6/R7 (both blocked on nothing, but each
needs a screenshot to prove the fix) → R8 → R9. R9 is the only phase that may
not be partially claimed: a green typecheck with a blank grid is the exact
regression this plan exists to prevent.

## 5. Risks

| Risk | Mitigation |
|---|---|
| Token rename orphans a class silently | `tokens-hardcoded.test.ts` + visual diff of all 10 routes |
| Grid rewrite blanks the page again | the diagnostic that caught `getCoreRowModel` stays a journey assertion |
| Route added as a shell sibling | `assertAppShell` fails on a missing `aside`/`header` |
| Dark theme contrast regressions | `contrast.test.ts` runs in `npm test` |
| Screenshots taken from a stale bundle | always rebuild `dist-e2e` before capture; confirm the build timestamp |

## 6. Rollback

Per phase, by reverting that phase's files; no phase migrates data or changes a
command, so rollback is a file revert with no cleanup step.

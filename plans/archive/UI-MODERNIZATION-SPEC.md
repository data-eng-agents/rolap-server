# UI Modernization — Spec (acceptance)

**Version:** 1.0 (2026-11-08)
**Applies to:** `crates/rolap-desktop/apps/desktop` (OlapAssist Studio frontend)
**Normative companion:** [`DESKTOP-UI-SPEC.md`](../DESKTOP-UI-SPEC.md) - tokens,
grid and shell rules. This document states what this pass must demonstrably
achieve; it does not redefine the design system.

A phase from [`UI-MODERNIZATION-PLAN.md`](UI-MODERNIZATION-PLAN.md) is done when
every criterion in its section below holds **and** §7 (gates) is green.

---

## 1. Token layer

1. `src/assets/index.css` declares every colour as an `oklch()` token under
   `:root` and `.dark`; components use only `bg-*`/`text-*`/`border-*` classes
   mapped in `@theme inline`.
2. `src/lib/tokens-hardcoded.test.ts` passes with no new allowlist entries.
3. `src/lib/contrast.test.ts` passes: every text-on-surface pair ≥ 4.5:1 in
   both themes, primary/destructive foregrounds ≥ 4.5:1, focus ring ≥ 3:1.
4. `src/lib/density.test.ts` passes: `src/lib/density.ts` and the CSS
   `[data-density]` blocks agree on row/header/explorer/control heights.
5. Body text is 13 px at 1.45 line height; no component sets its own
   `font-size` outside the 9/10/11/13/15/18 px ramp.

## 2. Shell

Measured at 1440×900 in a browser build:

| Region | Requirement |
|---|---|
| Sidebar | 228 px expanded, 60 px collapsed, `bg-sidebar`, `border-r` |
| Header | 44 px; contains connection picker, query tabs, palette, logs, theme |
| Breadcrumb row | 32 px, directly below the header, left-aligned trail |
| Content | `min-w-0`; padded (`p-5`) except for full-bleed routes |
| Status bar | 26 px, `role="status"`, `aria-live="polite"` |
| Root | `data-testid="app-shell"`, `h-screen`, `overflow-hidden` |

1. `assertAppShell` passes: the root test id is visible, and `aside`, `header`
   and the breadcrumb row each exist inside it.
2. Collapsing the sidebar hides labels and preserves a reachable expand
   control; no nav item becomes unclickable.
3. The Query route renders with no shell padding and no second scroller.
4. Tabs are keyboard reachable (`role="tab"`, arrow/tab focus), the active tab
   is `aria-selected="true"`, and closing a tab activates a neighbour rather
   than leaving a blank editor.

## 3. Dashboard

`pages/Index.vue`:

1. Renders exactly one `<h1>` whose text is `Dashboard`.
2. For each of `Connection`, `Databases`, `Cubes`, `Active DB`: a `<p>` whose
   text is the label, immediately followed by a sibling `<p>` carrying the
   value. `dashboard.spec.ts` resolves the value by that relationship; changing
   it to a `<div>`/`<span>` pair is a test break, not a refactor.
3. Values come only from `get_server_info`, `list_databases` and
   `get_active_database`. An unreachable server renders `Offline`, `0`, `0`,
   `—` and the "Start rolap-server, then refresh" hint — never invented numbers.
4. A failed `get_server_info` does not blank the page; the hero degrades to the
   offline state and the error reaches the shared log.

## 4. Results grid

1. A query with results renders a sticky header row and virtualized body rows
   inside a single scroll container.
2. Header shows a kind glyph per column (`lib/columnKinds.ts`) and a sort
   indicator on the active sort column only.
3. Numeric columns are right-aligned with tabular figures; text is left
   aligned; `null` and `""` are visually distinguishable.
4. Row count and column count in the status bar match the result set.
5. Sorting is client-side over the current result and resets when a new result
   arrives; it never issues a second `execute_mdx`.
6. The grid never throws during render. `options.getCoreRowModel is not a
   function` must not be reachable from `Query.vue` — the component must use
   `useVueTable` with an explicit `getCoreRowModel`.
7. The grid is a table to assistive technology even though it is div-based:
   `role="table"` on the scroller, `role="rowgroup"` on the body, `role="row"`
   on header and body rows, `role="columnheader"` with `aria-sort` on the
   sorted column, `role="cell"` on every cell. The e2e suite resolves columns
   and cells by these roles, because a header name can also appear in a cell.
8. Copy CSV and Download CSV write a header row of column *names*. The result's
   `columns` is `{ name, type }[]`; exporting it by joining the array wrote
   `[object Object]` and is a regression, not a cosmetic issue.

## 5. Controls

1. `Button` resolves `variant` (`default|destructive|outline|secondary|ghost|
   link`) and `size` (`default|sm|lg|xl|icon`). A `variant="outline"`
   button's class list contains `border-input`; a `size="sm"` button's contains
   `h-9`; the base class list never contains both `bg-primary` and
   `border-input`.
2. `Badge` resolves `variant` the same way (`default|secondary|destructive|
   outline`).
3. Header controls are 28 px tall; page toolbars are ≤ 28 px; the default
   control height comes from `--control-h`.
4. Disabled controls are visibly disabled (`disabled:opacity-50`,
   `pointer-events-none`) and still readable at ≥ 3:1.

## 6. Accessibility

1. Every icon-only button has an `aria-label` or `title`.
2. Focus is visible on every interactive element (`outline: 2px solid var(--ring)`).
3. Status changes are announced through the status bar's `aria-live` region.
4. `prefers-reduced-motion` disables transitions and animations (already in
   `index.css`; must not be overridden by a component).

## 7. Gates (all must be green to call a phase done)

```powershell
cd crates/rolap-desktop/apps/desktop
npm run typecheck
npm test
npx vite build
# prebuilt bundle, no webServer (its 300 s budget is too short here):
npx vite build --outDir dist-e2e
npx vite preview --outDir dist-e2e --port 1421 --strictPort --host 127.0.0.1
npx playwright test --config playwright.no-webserver.config.ts
```

Plus: `docs/ui-refresh/` contains light and dark captures of `/`, `/query`,
`/schema`, `/explorer`, `/filter`, `/profile`, `/connections`, `/settings`,
`/logs`, `/xmla`, and no journey spec was modified to accommodate a UI change.

## 8. Explicitly out of scope

- New dependencies, new fonts fetched over the network, or a design-system
  rewrite beyond the tokens in `index.css`.
- Store, command, router or Rust changes.
- Server-side pagination; the grid still renders at most 500 rows client-side.
- Any behaviour that makes a test's DOM selector more permissive.

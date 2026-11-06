# Desktop UI Discovery — OlapAssist Studio

Answers D-01→D-15 from `plans/DESKTOP-UI-SPEC.md` §3.2 (rule R-10) before any M3
code change. Written once per milestone cycle; kept current as the codebase
evolves.

---

## D-01 — Exact versions

| Area | Version | Source |
|---|---|---|
| `vue` | `^3.5` | `crates/rolap-desktop/apps/desktop/package.json` |
| `pinia` | `^3` | `package.json` |
| `tailwindcss` | `^4.3.3` | `package.json` (`@tailwindcss/vite` plugin) |
| `@tanstack/vue-table` | `^8.21.3` | `package.json` |
| `@tanstack/vue-virtual` | `^3.13.39` | `package.json` |
| `reka-ui` | `^2.10.5` | `package.json` |
| `@lucide/vue` | `^1.49.0` | `package.json` |
| `vite` | `^7` | `package.json` |
| `typescript` | `~5.8` | `package.json` |
| `node:test` | Node 24 built-in | `npm test` runs `node --test src/**/*.test.ts` |

No `vitest`, no Vue Test Utils, no `@tanstack/table` v9. Component tests that need
DOM/VTU run under Playwright instead of node:test.

---

## D-02 — Tailwind wiring

- `vite.config.ts`: plugins `[vue(), vueLayouts(), tailwindcss()]`. Tailwind 4 is
  applied via the `@tailwindcss/vite` Vite plugin (no `tailwind.config.ts`).
- `src/assets/index.css`: `@theme inline` block with oklch tokens
  (`--background`, `--foreground`, `--ring`, `--kind-*`, density vars
  `--row-h`/`--header-h`/`--explorer-row-h`/`--control-h`, motion vars).
- `components.json`: shadcn-vue schema file. `baseColor: "stone"`,
  `cssVariables: true`, no prefix, CSS entry `src/assets/index.css`,
  icon library `tabler`, aliases `components`→`@/components`,
  `ui`→`@/components/ui`, `lib`→`@/lib`, `composables`→`@/composables`.
- No Google Fonts CDN import remains (V-05 fixed in M1): system font stack.

---

## D-03 — Files in `src/components/ui/` and where used

Badge, button, card, collapsible, dialog, dropdown-menu, input, label,
scroll-area, select, separator, sidebar, skeleton, sonner, table, tabs
(tabs-content/tabs-list/tabs-trigger/tabs), td/th/thead/tr, tooltip,
breadcrumb (folder).

Used by: `pages/Query.vue` (button, input, label, dialog, sonner, tabs via
theme-popover etc.), `pages/Schema.vue`, `pages/Index.vue`, `pages/Logs.vue`,
`components/connection-select.vue`, `components/LogViewer.vue`,
`components/SchemaPicker.vue`, `components/theme-popover.vue`,
`components/ui/sidebar.vue`. `table`/`thead`/`tr`/`th`/`td` exist but the
results grid no longer renders `<table>` (M2 replaced it with divs).

---

## D-04 — Tauri command payload shapes

All commands live in `crates/rolap-desktop/src/commands/mod.rs`. Every command
returns `Result<T, String>`; Tauri serialises `Err` as a string that the
frontend `invoke` wrapper (`src/lib/tauri.ts`) rethrows after forwarding to
`log_frontend_event`.

Key commands:

| Command | Request | Response |
|---|---|---|
| `execute_mdx` | `{ mdx: string }` | `{ columns: {name, type?}[], rows: any[][], row_count: number, elapsed_ms: number, sql?: string }` |
| `xmla_discover` | (line 808) | XMLA rowset JSON |
| `list_schemas` | — | server info / schema list |
| `reload_schema` | — | — |
| `get_server_info` | — | server info |
| `validate_schema_remote` | `{ path, content }` | `ValidationResult` |
| `validate_local` | `{ path, content }` | `ValidationResult` |
| `save_schema_file_archived` | `{ path, content, expected_disk }` | `{ noop?, archive_path? }` |
| `probe_database` | `{ name }` | `Ok(())` / error string |
| `probe_connection` | — | — |
| `list_databases` | — | `{ databases: ListedDatabase[] }` |
| `get_active_database` | — | `{ name: string } \| undefined` |
| `add_database` | `{ database }` | — |
| `update_database` | `{ previousName, database }` | — |
| `remove_database` | `{ name }` | — |
| `set_active_database` | `{ name }` | — |
| `list_schema_files` | — | `{ files: [{path, name, kind}] }` |
| `read_schema_file` | `{ path }` | `{ content: string }` |
| `list_schema_archive` | `{ path }` | `{ archives: ArchiveEntry[] }` |
| `restore_schema_archive` | `{ path, archive_path }` | — |
| `log_frontend_event` | `{ context, message, stack? }` | `Ok(())` |

`ListedDatabase`: `{ name, type, host, port, user, database, schema }`.

---

## D-05 — Row value serialisation

`QueryResultJson.rows` is `Vec<Vec<serde_json::Value>>` (`crates/rolap-desktop/src/xmla.rs`).
The MDX engine (`rolap-xmla::mddataset`) parses `MDDataSet` into flat
`{columns, rows}`:

- Numbers → JSON numbers (BIGINT/UInt64/Int128 arrive as JSON numbers; the UI
  must render as strings to keep >2^53 precision — `formatCell` handles this).
- Dates/timestamps → ISO-ish strings (`YYYY-MM-DD`, `YYYY-MM-DD HH:MM:SS`).
- BLOB → hex/base64 string (rendered by `formatCell` as `<blob N KB>`).
- NULL → JSON `null` (distinguishable from empty string `""`).
- Empty string → JSON `""`.
- Complex types (ARRAY/MAP/TUPLE/NESTED) → JSON-ish strings, summarised by
  `formatCell` to ≤60 chars with the raw value in the tooltip.

Column types arrive in `QueryResultJson.columns[].r#type` as ClickHouse type
strings (`INT32`, `UUID`, `DATE`, `ARRAY(INT32)`, …), classified by
`src/lib/columnKinds.ts`.

---

## D-06 — Timing / row-count metadata

Yes. `execute_mdx` returns both `row_count: usize` and `elapsed_ms: u64`.
The status bar (M3) shows "round trip" timing, not query time, per spec §3.4
§6. `executionTimeMs` is already shown in the Query Console mini-footer
(M2).

---

## D-07 — Store fields / getters / actions

**`queryTabs.ts`** — `tabs: QueryTab[]`, `activeTabId`, `activeTab` (computed),
`createTab(mdx, title?)`, `updateTabMdx(id, mdx)`, `isDirty(tab)`,
`setTabRunning(id, bool)`, `setTabResult(id, result, error)`,
`addHistory(entry)`, `saveTabAs(id, name)`, `renameSaved(id, name)`,
`openSavedAsNewTab(id)`, `clearHistory()`, `tabSignature(tab)`.
`QueryTab`: `{ id, title, mdx, lastExecutedMdx, result, error, running,
cancelled, executedAt }`. `QueryResult`:
`{ columns: {name, type?}[], rows, rowCount, executionTimeMs, sql? }`.

**`theme.ts`** — `mode: 'light'\|'dark'\|'system'`, `accentColor`,
`radius`, `contentLayout: 'centered'\|'full'`, `density:
'compact'\|'standard'\|'comfortable'`; setters `setMode`/`setAccentColor`/
`setRadius`/`setContentLayout`/`setDensity`; persisted to localStorage key
`olapassist_theme` via pinia-plugin-persistedstate (`persist: true`).

**`connections.ts`** — `connections: Connection[]`, `activeConnection`
(computed), `testingName`, `loadError`, `loaded`; `reload()`,
`ensureLoaded()`, `save(draft, previousName?)`, `remove(name)`,
`setActive(name)`, `test(name)`. `Connection`:
`{ name, type, host, port, user, database, schema_file, active }`.

**`schema.ts`** — `files: SchemaFile[]`, `activePath`,
`validation: ValidationResult|null`, `archive`, `validating`, `saving`;
`loadFiles()`, `selectFile(path)`, `updateContent(content)`, `validate()`,
`save()`, `createFile(path, content)`, `loadArchive()`, `restore(archivePath)`.
Persists only `activePath` (`persist: { pick: ['activePath'] }`).

**`logs.ts`** — log entries store (exists; not yet read in detail).

---

## D-08 — Sorting semantics

None on the results grid today (M2 added client-side sorting via `gridSort`).
History paging is client-side sorted by execution time. No server-side sort
pushdown; multi-sort not yet implemented (§3.5 header menu digit).

---

## D-09 — Filter model

None today. MDX slicers are server-side; no client filter builder UI exists yet
(M5 will add draft vs applied with chips in the sub-header).

---

## D-10 — SQL source of truth

The generated ClickHouse/Doris SQL comes from the server (`result.sql`,
optional header `x-rolap-generated-sql`). Shown read-only in the Query Console
SQL view; editing it here would not change the query that ran. Matches DataVu
SQL Panel Part B. Deterministic formatter test (T-UNIT-09) is future work.

---

## D-11 — Recent files / storage

- Theme (`mode`, `accentColor`, `radius`, `contentLayout`, `density`):
  `localStorage` key `olapassist_theme`, via `theme.ts` pinia persist.
- Query workspace (tabs, history, saved queries): `queryTabs.ts` persists to
  `rolap.db`/localStorage (listed as future work in AGENTS.md; currently
  localStorage-like via pinia persist).
- Connections: source of truth is `OlapAssist.yaml` (not localStorage), read
  via `list_databases`/`get_active_database`.
- Schema editor: only `activePath` persisted (`schema.ts` persist pick).

---

## D-12 — `tauri.conf.json` window config + capabilities

`crates/rolap-desktop/tauri.conf.json`:

- `productName`: "ROLAP Manager"; `identifier`: `ai.rolap.desktop`; version
  `0.1.0`.
- `build.beforeDevCommand`: `npm run dev`; `devUrl`: `http://localhost:1420`;
  `beforeBuildCommand`: `npm run build`; `frontendDist`: `apps/desktop/dist`.
- `app.windows.main`: width 1200, height 800, `minWidth` 900, `minHeight` 600,
  resizable, centered. Decorations on (default), title "ROLAP Manager".
- `app.security.csp`: `null`.
- `bundle.targets`: `all`; icons listed (32×32, 128×128, @2x, icns, ico).
- No `capabilities` section present — dialog/clipboard/window capabilities not
  explicitly listed; clipboard uses `navigator.clipboard` with Tauri-plugin
  fallback (R-16).

Window already compliant with DataVu §3.4/§12 (min 900×600, decorations on).

---

## D-13 — Existing tests and how to run

Unit: `npm test` → `node --test "src/**/*.test.ts"` (Node 24 strips TS types
natively). 48 tests pass after M2 (contrast, density, tokens-hardcoded,
formatCell, computeColumnWidths, columnKinds, queryTabs signature perf).

Typecheck: `npm run typecheck` → `vue-tsc --noEmit -p tsconfig.json` (clean).

E2E: `npm run test:e2e` → Playwright, `vite preview` on port 1421 against a
built bundle (real Monaco by default; `OLAP_E2E_MONACO=stub` for the cheap
stub). No `playwright.config.ts` present in the frontend dir; e2e harness
lives in `src/e2e/` (ipc.ts, fixtures.ts, journey.ts) with journeys
numbered J<n>. No `shots.spec.ts` visual-regression project yet (V-11).

Frontend dev server: Vite on :1420 (strictPort). `npm run build` runs
`vue-tsc -b && vite build`.

---

## D-14 — Supported file formats

- Schema files: YAML and XML (`schema.ts` `kind: 'xml' \| 'yaml'`).
- Datasource types offered in the UI: `clickhouse` only (`DB_TYPES` in
  `connections.ts`); `doris` was offered historically but validation rejects it
  and ClickHouse/Doris are not interchangeable (AGENTS.md hard rule).
- Test datasource: ClickHouse/Doris/DuckDB per spec, but DuckDB is CI/test-only
  (ADR-0002).

---

## D-15 — Existing keyboard handling

`Query.vue` mounts a capture-phase `window` keydown listener (`onKeydown`):
- `Ctrl/Cmd + Enter` → `executeQuery()` (preventDefault + stopPropagation so
  Monaco doesn't also act).
- `Ctrl/Cmd + S` → `openSaveDialog()`.
No central shortcut registry yet (`useShortcuts()` + `lib/shortcuts.ts` is M3
work, spec §3.4 §10). WebView2 accelerators (Ctrl+R, Ctrl+F, Ctrl+S, Ctrl+W)
not yet intercepted.

---

## Gaps relevant to M3 (Shell)

| ID | Gap | M3 relevance |
|---|---|---|
| V-07 | No app-wide status bar (grid only has mini footer) | Add status bar (§3.6 §5) |
| V-08 | Shortcuts ad-hoc, no WebView2 accelerator registry | `useShortcuts()` registry |
| V-09 | Icon buttons without `aria-label`; no axe coverage | aria-label + tooltip on shell controls |
| V-11 | No visual regression baseline | `shots.spec.ts` future work |
| V-12 | No `docs/DISCOVERY.md` | this document |

---

Prepared for M3 — Application shell (`plans/DESKTOP-UI-PLAN.md`). P0
acceptance: S-01 to S-13, S-15, S-16.

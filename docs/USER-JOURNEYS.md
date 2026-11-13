# User journey map — OlapAssist Studio

Audience for this map: a **chief data engineer** who uses this to put a semantic
layer in front of ClickHouse, and who has to hand the result to two clients that
do not care about our UI at all — **Excel** and **Power BI**.

That framing drives the ordering. A CDE's day is a sequence of jobs, and the
questions are always the same: *what is loaded, does it validate against the real
database, does my query work, and why did it fail.* Everything else is secondary.

Each journey below is marked with its state:

| Mark | Meaning |
|---|---|
| ✅ | Covered by a journey spec in `e2e/journeys/` |
| ⚠️ | Partially covered, or covered only by an older flat spec in `e2e/regressions.spec.ts` |
| ❌ | **Not covered at all** — and, where noted, the feature is unreachable |

---

## 1. Getting oriented

| # | Journey | State |
|---|---|---|
| 1 | Land on the dashboard and see the *real* server state, database count, cube count and active connection | ✅ J1.1 |
| 2 | See the server is **Offline** and find out why, in the log, not just a grey tile | ✅ J1.3 |
| 3 | Navigate between all seven areas and always know where you are | ✅ J3.1 |
| 3a | Every page keeps its sidebar, header and breadcrumb row — no page renders bare | ✅ J3.0 (`assertAppShell`, run by every journey) |
| 4 | Jump back up the trail from a sub-view (e.g. XMLA → Cube Graph → back) | ✅ J3.2 |
| 5 | Reach the Logs page from anywhere via the header bug icon and the badge count | ⚠️ flat spec only |
| 6 | Reach **every** page from the Ctrl+K command palette | ❌ `/#/logs` is missing from the palette |

## 2. Connecting to the warehouse

| # | Journey | State |
|---|---|---|
| 7 | Add a ClickHouse connection with host/port/user/password/database | ✅ J5.1 |
| 8 | Be told what is missing instead of saving a half-built connection | ✅ J5.2 |
| 9 | Probe a connection and get a trustworthy reachable/unreachable verdict | ✅ J5.4 |
| 10 | See a failed probe explained **and logged**, with no password in either | ✅ J5.5 |
| 11 | **Edit** an existing connection and have it persist | ✅ J13.5 |
| 12 | Switch which connection is active, from the page **and** from the header dropdown | ⚠️ J5.3 and J13.6 cover the page path; header-dropdown switching still needs its own journey |
| 13 | Delete a connection, with a confirmation | ✅ J5.3 and J13.8 |
| 14 | Manage the databases in `OlapAssist.yaml` (add / remove / set active) | ✅ J13; server-loaded schemas are shown by `SchemaPanel.vue` |
| 15 | Never have a credential leak into the UI, the log, or a copied connection string | ✅ J5.1, J5.5, `assertNoSecretLeaked`, and J14.2 |

## 3. Schema authoring — the core CDE job

| # | Journey | State |
|---|---|---|
| 16 | Open Schema Studio and see **which registered schema is active**, then switch between them | ✅ J3.3, J3.4 |
| 17 | Land on a schema already open rather than an empty editor | ⚠️ flat spec only |
| 18 | Find a file by name in a long list (`Ctrl+P`) | ❌ |
| 19 | Edit YAML and see the file marked dirty | ❌ |
| 20 | Be asked before discarding unsaved edits when switching files or reloading | ❌ |
| 21 | Validate locally (L1/L2) and see each check with its level and origin | ❌ |
| 22 | **Click a validation error and jump the editor to that line/column** | ❌ a headline feature, entirely untested |
| 23 | Understand a *degraded* validation (server unreachable → L1/L2 only, save still allowed) | ❌ |
| 24 | Save, and be protected by the **optimistic-concurrency guard** when the file changed on disk | ❌ `decide_save` is unit-tested; the UI path is not |
| 25 | See that a save produced an archive, with a diff summary | ❌ |
| 26 | Restore a previous version from Archive History | ❌ |
| 27 | Create a new schema file | ❌ uses a bare `window.prompt` |
| 28 | Deploy to the running server and confirm the server actually swapped the model | ⚠️ Settings has its own Reload; the Schema Studio Deploy button is untested |
| 29 | Save via `Ctrl+S`, focus search via `Ctrl+P`, validate via `F5` | ❌ |

## 4. Reading the model

| # | Journey | State |
|---|---|---|
| 30 | Inspect the cube graph — fact table, grain, measures, dimension joins | ❌ **entirely untested** |
| 31 | Filter the graph to one dimension; auto-layout; hide/show measures | ❌ |
| 32 | Click a node and inspect its details | ❌ |
| 33 | Browse cubes/measures/dimensions via **Discover** with a `CUBE_NAME` restriction | ✅ J2.1 (request types), ⚠️ restriction round-trip |
| 34 | Switch the schema file the Discover and Graph tabs act on | ⚠️ untested |

## 5. Running queries — MDX

| # | Journey | State |
|---|---|---|
| 35 | Run a shipped example and get rows back | ✅ J4.1–J4.3, plus `scripts/test-examples.ps1` against the live server |
| 36 | Read a resolved result grid with correct columns and values | ✅ J4.5 |
| 37 | See an MDX resolution failure explained, logged, and retryable | ✅ J4.6 |
| 38 | Work with **several query tabs** at once and know which is active | ✅ J7.1, J7.2 |
| 39 | Cancel a long-running query and be told late results are discarded | ✅ J7.3 |
| 40 | Save a query with a name; rename, pin, reopen, delete it | ✅ J7.6, J7.7 |
| 41 | Search query history, page through it, clear it | ✅ J7.8 |
| 42 | Re-run a query from history | ✅ J7.8 |
| 43 | Copy or download results as CSV | ✅ J7.5 (copy; download path still untested) |
| 44 | Be told when a result is **truncated at 500 rows** rather than silently showing less | ✅ J7.4 |
| 45 | Get a real row count and elapsed time | ✅ J7.4 |
| 45a | Run with the keyboard (Ctrl+Enter) | ✅ J7.9 — **fixed a real bug to get here** |

## 6. Running queries — the generated SQL / ClickHouse side

A CDE debugging a slow or wrong query needs the **SQL that was generated**, not
just the MDX and the result.

| # | Journey | State |
|---|---|---|
| 46 | See the ClickHouse SQL behind an MDX query | ❌ **no UI at all** — the SQL is generated and logged, never surfaced |
| 47 | Inspect executed queries (MDX, generated SQL, bound parameters) from the metadata DB | ❌ the `query_events` table is the documented source of truth and the app never reads it |
| 48 | Correlate a slow query with the `query_id` in the log | ⚠️ logged, not linked from the UI |
| 49 | Run a raw ClickHouse query against the same connection, outside MDX | ❌ |

## 7. Settings

| # | Journey | State |
|---|---|---|
| 50 | Change the server URL and have it validated and persisted | ❌ |
| 51 | See connection state degrade to "unknown" rather than crash the panel | ⚠️ flat spec only |
| 52 | Reload the schema on the server, including the **rejected** branch where the previous model is kept | ❌ |
| 53 | See the log folder in use, and change it | ⚠️ only on the Logs page; not surfaced in Settings |
| 54 | See the active databases and switch between them | ❌ read-only, no switch |
| 55 | Clear query history | ❌ reads a key nothing writes, so the count is always 0 |

## 8. Logs and diagnosis

| # | Journey | State |
|---|---|---|
| 56 | Filter by level and free text and page through results | ⚠️ flat spec only |
| 57 | Expand a row to read the raw JSON of an entry | ⚠️ flat spec only |
| 58 | Copy a raw log entry to paste into a bug report | ⚠️ flat spec only |
| 59 | Follow a user-visible error to the log line that recorded it | ⚌ |
| 60 | Change the log folder and see logs move | ⚠️ |
| 61 | Confirm **no credential** appears anywhere in the log | ✅ `assertNoSecretLeaked` on J5 |

## 9. Excel and Power BI — the reason the server exists

This is the part that most needs coverage and currently has none. The desktop app
is not the delivery mechanism for these clients; the XMLA endpoint is.

| # | Journey | State |
|---|---|---|
| 62 | Connect Excel to the endpoint and browse the cube tree via Discover | ✅ **seen working in Excel** (2026-11-07: the PivotTable connected, listed the cube and showed Product and Time members). Server-side proof remains: `MDSCHEMA_CUBES` returns catalog `FoodMart`, cube `Sales`, rowsets match eMondrian 16/17 via `rowset-diff.ps1`; `scripts/test-excel-compat.ps1` drives a real MDX query through MSOLAP |
| 63 | Get the connection string / endpoint details to paste into Excel's Data-from-Analysis-Services wizard | ✅ **a live Excel PivotTable has been produced** — 2026-11-07 (connects, lists the cube, Product and Time members visible) and again on 2026-11-09 (Rows = Brand then Year, Values = Store Sales + Unit Sales + Avg Store Sales, all three columns populated). J14 implements the Excel-only Settings panel and credential-free copies. The MSOLAP provider that used to fail COM activation (`0xC1030001`) works since the 2026-10-27 Office reinstall — see `docs/EXCEL-PROVIDER-0xC1030001.md` |
| 64 | Have Power BI import a model and see measures/dimensions with correct data types | ❌ **untested** |
| 65 | Run a Power BI DAX query that is rewritten to the backend | ❌ |
| 66 | Diagnose a Power BI/Excel failure — the client usually reports only a generic XMLA error, so the server log is the only evidence | ❌ no path from "Excel said no" to the relevant log entry |
| 67 | Authenticate: know whether credentials are configured at all (503) or merely wrong (401) | ⚠️ `scripts/test-control-plane.ps1` covers it outside the UI; the Settings Excel panel distinguishes these states in mocked J14 journeys, but not yet against a live server |
| 68 | Handle the server being down while a client is connected | ❌ |

---

## The Query console wedge — FIXED, and why the stub hid it

**Status: fixed. Root cause was `const editor = ref(...)` in `QueryEditor.vue`.**

This is the highest-value thing in this document, because the bug was reported
twice and "fixed" once already, and the fix survived review because the suite
tested a stub.

The symptom, reproduced against a real Monaco bundle:

```
open /#/query                      -> renderer alive and responsive
open a second query tab             -> renderer never responds again
                                     -> page.evaluate(() => 1) fails permanently
```

Measured, not inferred: given **150 s** the operation still did not complete. It
was not slowness, not OOM (heap 18.9 MB), and not a crash — no `page:crash`, no
browser disconnect. A stuck main thread.

The cause: the editor instance was a Vue `ref`.

```ts
const editor = ref<monaco.editor.IStandaloneCodeEditor | null>(null)   // wrong
let editor: monaco.editor.IStandaloneCodeEditor | null = null          // right
```

Vue deep-proxies a `ref`'s value. Monaco mutates its own fields constantly — view
state, decorations, scroll position, the model pointer — so every internal write
went through the reactivity proxy, which recurses. `ready` stays a `ref` because
the template renders it; the editor itself is never rendered by Vue. Upstream:
microsoft/monaco-editor#3154.

### What the bisect eliminated

Useful because each of these looked plausible and none was:

| Hypothesis | Result |
|---|---|
| `editor.layout()` fighting `automaticLayout` | Refuted — removing **both** still wedged |
| A bad model URI (`inmemory://query/…`) | Refuted — plain URIs still wedged |
| An OOM kill | Refuted — heap 18.9 MB, 12.8 GB free |
| A renderer/browser crash | Refuted — no crash or disconnect event |
| The toast, or the example's content | Refuted — the `+` new-tab button wedged identically |
| Mounting a real editor | Refuted — `/#/query` sat alive for 90 s untouched |

What actually narrowed it: tracing each step inside `setModel` with `console.log`.
Console events stream to the test client as they are emitted, so they survive the
renderer dying. The trace stopped dead at `setModel:editor.setModel:enter` —
everything before it completed in 1 ms. That pointed at the editor object itself
rather than at layout or URI handling, and from there at the reactive wrapper.

### Why the stub could never catch this

The Monaco stub has no layout engine, no workers and no tokenizer. It cannot
represent an object that mutates itself internally, so `ref(editor)` is harmless
under the stub and fatal in production. This is now a hard rule in AGENTS.md, and
the real editor is the suite default.

Two test selectors were also wrong in a way only the real editor exposed: with
real Monaco the schema YAML is in the DOM, so `getByText('sales_fact')` matched
both the summary and the editor text. That assertion is now scoped to the
`current-schema` strip. The lesson generalises — **a stub does not just hide bugs,
it hides the DOM your selectors were written against.**

### Operating notes

- `vite preview` on Windows occasionally drops a keep-alive connection under
  parallel load, producing `net::ERR_EMPTY_RESPONSE` console errors that fail
  `assertJourneyInvariants`. That is transport, not app. The harness now records
  the failing resource's URL (a capture-phase `error` listener) so it is
  identifiable rather than opaque.
- `scripts/verify.ps1` runs the live MDX example check **first**, before it stops
  `rolap-server` to release `target\debug`. On Windows a running `rolap-server`
  locks its own exe, so cargo cannot relink until it is stopped.
- If the example check fails with `no ExecuteResponse`, check the log before
  suspecting the schema. During this session it was ClickHouse being down:
  `clickhouse_arrow::client::connection` logging `os error 10061`. Bring the
  cluster back with
  `docker compose -f test-workspace/docker-compose.test.yml up -d clickhouse foodmart-db`
  and wait for `healthy` — the container authenticates as `rolap:rolap`, so an
  unauthenticated `SELECT 1` on :8123 failing is expected, not a fault.

---

## What driving the real window found

Everything above was derived by reading code. These came from actually clicking
the shipped Tauri app with Orca (see § Driving the real app in AGENTS.md), which
is the only way to ask "does the real backend serve this page".

| Finding | Evidence |
|---|---|
| **The dashboard said Offline against a running server.** | `OlapAssist.yaml` had no `credentials` block, so every `/server/info` call 401'd. The log said `control plane rejected the credentials (invalid or missing credentials)`; curl showed 401 without credentials and 200 with them. There was also **no UI to set them** — only hand-editing the YAML. Fixed: `set_server_credentials` on the config, credentials added to `set_server_settings`, and fields on the Settings page (J9). |
| **The Monaco `ref(editor)` fix holds in a real WebView.** | Clicking Ex2 created a 6th query tab with the renderer staying responsive — the exact path that used to kill it. Confirmed in Edge WebView2, not just Chrome. |
| **A shipped example runs end-to-end.** | Ex2 returned 10 real rows from live ClickHouse in 530 ms, wrote a history entry, flipped the tab dot to green and updated the breadcrumb to `… > 10 rows`. |
| **MDX no longer executes without credentials (B11 closed).** | This used to return 200 unauthenticated while `/server/info` returned 401. It is now 401 with a `Basic realm="rolap"` challenge, 503 when the server has no credentials configured, and 200 only for correct credentials. `/healthz` stays open so Compose and uptime probes keep working. The gate is compatible in principle with clients that support Basic authentication; neither Excel nor Power BI has yet completed a live-client validation pass. |
| **The window is called "ROLAP Manager"; everything else says OlapAssist.** | `productName`/`title` in `tauri.conf.json` versus the UI and `OlapAssist.yaml`. Confusing when you are looking for the app among six windows. |
| **Breadcrumbs and the schema picker work in the real app.** | Schema Studio shows `Schema Studio > 📄 sales_cube.yaml ⌄` as a dropdown listing registered schemas; Query Console shows `Query Console > <tab> > <state>`. |
| **A debug build needs Vite running.** | Without `scripts/start-vite.ps1` the window shows *Network error — Web content*, because a debug binary loads `devUrl` (1420) rather than `frontendDist`. Easy to misread as a broken build. |

What could not be verified this way, and why:

- **No element indexes.** WebView2 does not expose its DOM to UIA, so
  `set-value` cannot target a field; everything is coordinate-driven from
  screenshots and therefore slower and more fragile than Playwright.
- **Text entry is unverified.** `type-text` is reported unverified, so each field
  needed a confirming screenshot.
- The credential round-trip was entered and masked correctly but the final save
  click was not landed — the window resized between captures and the coordinate
  hit the sidebar. It is covered by J9 in Playwright instead.

**The lesson, recorded because it has now bitten twice:** a stub does not merely
hide bugs, it hides *the thing you are testing*. The Monaco stub could not
represent a self-mutating object, so the reactive-proxy wedge passed. The real
window was the only thing that could catch it.

---

## Bugs the audit surfaced

These came out of reading the pages against the commands they call. Each is a
real defect, not a missing test. **All nine are now fixed**; the status
column says how, and J12 in `e2e/journeys/audit-fixes.spec.ts` pins each one so
it cannot come back.

| # | Defect | Status |
|---|---|---|
| 1 | Connections page subtitle hardcoded to "No connections configured." above a populated list, on every render | ✅ fixed — reports the count and the active connection |
| 2 | Two models of one connection list: the UI kept one copy while `OlapAssist.yaml` kept another | ✅ fixed — the YAML is the single source of truth, and stored passwords stay in the shell |
| 3 | Settings' "Saved queries" read `olapassist_query_history`, a key nothing writes; the Query console uses `olapassist_query_workspace`. The count was permanently 0 and "Clear History" cleared nothing | ✅ fixed — reads the store, and reports how much it removed |
| 4 | The Discover panel's restriction and property controls were inert: the command took only `request_type` and the envelope hardcoded `<RestrictionList/>` and a `Catalog` the server never needed | ✅ fixed — `discover_envelope_with` carries both, XML-escaped, dropping half-filled rows the server would reject |
| 5 | Dialogs had no accessible name: `dialog.vue` took its title from a `title` **slot**, but three callers passed a `title` **prop**, which fell through to `DialogRoot` and rendered nothing | ✅ fixed — `title` is now the slot's default, so both spellings work |
| 6 | The sidebar probed `http://{host}:8123/` with raw `fetch` from the WebView | ✅ fixed — the shell-backed `probe_database` command |
| 7 | Four commands and three components unreachable | ✅ fixed — database commands are YAML-backed, `list_schemas` is mounted, and superseded orphans were deleted |
| 8 | No 404 route: an unknown hash rendered the shell around an empty `RouterView` | ✅ fixed — catch-all route with a page that echoes the attempted path |
| 9 | Deleting a connection had no confirmation, unlike every other destructive action | ✅ fixed — confirms, and says the stored password goes with it |

On #6, the sidebar probe was wrong in four ways at once, which is why it is worth
spelling out: it bypassed the shell (so the host's intercepting proxy could get
involved), it hardcoded **8123** while a connection stores its **native** port
**9000** — probing a different port than the one configured — it sent no
credentials, so it failed against any secured server, and it never reached the
log. The Connections page had the mirror-image problem: its "Test" called
`xmla_discover`, which reports whether the *server* is reachable and ignores the
row entirely, so pressing Test on a broken connection said "Server reachable".
Both now go through the shell-backed `probe_database` command, which looks up the
named YAML entry instead of receiving credentials from the WebView.

### Completed recently

- **#7, the unreachable surface** — see the closure note below.
  The four commands were never uncalled: each had exactly one caller, inside a
  component nothing imported. And the dashboard is `pages/Index.vue`, not
  `Dashboard.vue`.

  The real cause was a split brain rather than dead code. `Connections.vue` kept
  the database list in `localStorage` under `olapassist_connections`, keyed by a
  generated `id`; the server config kept its own list in `OlapAssist.yaml`, keyed by
  `name`. Nothing synchronised them, so a database added on that page never reached
  the server, and `Index.vue` - which reads `list_databases` /
  `get_active_database` - could name a different active database than the badge on
  the page. `OlapAssist.yaml` is now the single source of truth.

  Consequences worth knowing:

  - **No `id` any more.** `name` is the key the Rust commands address an entry by.
    Inventing a second identity is what produced two lists in the first place.
  - **No password in the WebView, ever.** `list_databases` returns `user` and
    `schema` so the edit form can be prefilled, but not `password`. A new
    `probe_database` command looks the credential up in the shell, so Test probes
    what is actually configured and the stored secret never crosses the boundary.
    The edit form sends a blank password, which the shell reads as "unchanged" -
    otherwise every rename would silently wipe the credential.
  - **`doris` is gone from the type list.** The page offered it;
    `AssistConfig::validate` rejects it outright. It survived only because the list
    went to `localStorage` and nothing ever checked it.
  - `SchemaPanel.vue` is mounted on the Schema page and renders the server's loaded
    schema. It previously rendered `{{ s }}` against an object, so it would have
    printed `[object Object]`; being unmounted is the only reason that survived.
  - `ServerConfigDialog.vue` and `ServerStatus.vue` are deleted. The first would
    have been a second database manager over the same YAML; the second duplicated
    the dashboard's server tile and never used its `connected` prop.
  - A failed config read renders an error with a Retry, not "No connections
    configured." - a broken `OlapAssist.yaml` used to look like a deliberate
    configuration, inviting the user to add databases to a file that would not
    parse.

  J13 (12 tests) covers the surface, and the e2e IPC bridge now keeps the database
  list as real state rather than a frozen fixture, so a journey can assert that an
  edit *worked* instead of only that a command was called.
- **#46's durable half is now closed.** `rolap-server` attaches the `TursoSink`
  to `AppState`, and every `Execute` — success or failure — lands in
  `query_log` with its `compiled_sql`. Verified end-to-end against a fresh
  `rolap.db`: a good query stored the ClickHouse SQL and 5 rows; a broken one
  stored `NULL` SQL plus the parse error. The `request_id` comes back in an
  `x-rolap-request-id` response header, on the failure path too, so "it was
  slow" can be tied to a row.

  Two things this deliberately does *not* do: the audit write can never fail a
  query (a full disk logs a warning and the client still gets its rows), and
  `rolap-xmla` takes `rolap-audit` with `default-features = false` so the
  C-compiled Turso driver is not dragged into `rolap-cli`.

---

## What to build next, in order

Ordered by what blocks the most work, not by effort.

1. **Schema Studio journeys (J6)** — #19–#29. This is the core job and it is the
   largest untested surface, including the click-an-error-to-jump feature.
2. **Excel / Power BI surface (#66, and #63's live-client gap)** — the panel and
   "copy connection string" exist (J14), `scripts/test-excel-compat.ps1` runs a
   real MDX query through MSOLAP, and the live PivotTable is **produced**
   (2026-11-07 and again 2026-11-09) — #63 is closed. What remains of this
   surface is the Power BI side (#64, #65) and #66's failure-to-log path.
3. **Generated-SQL visibility (#46)** — surface the ClickHouse SQL for an MDX
   query. Without it, journeys #35–#45 are half-blind.
4. **Fix bugs 1–9** — several are one-liners and they undermine trust in every
   screen.
5. **Logs journeys (J8)** — #56–#60, mostly retrofitting the existing flat spec.
6. **Query Console journeys** — #38–#45, especially cancel (#39) and the 500-row
   truncation notice (#44).
7. **Raw ClickHouse query path (#49)** — a new feature, not a gap.
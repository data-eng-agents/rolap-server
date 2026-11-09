# Tasks — desktop logging + Excel interop

Working list for this session. Status as of 2026-11-07.

## 1. Log directory setting in the UI — DONE (already shipped)

- `crates/rolap-desktop/src/commands/logs.rs` already exposes
  `get_logging_settings` and `set_log_dir`, writing `logging.dir` to
  `OlapAssist.yaml`.
- `src/pages/Settings.vue` already renders the **Log Folder** card: input +
  Save, current dir, `<project>/logs`, and the `%TEMP%` fallback with its
  source (`ROLAP_LOG_DIR` vs `%TEMP%` vs `%TMP%`).
- No new UI needed; only the *default* is in question (see 1a).

### 1a. Default log dir for the server binary — TODO

Requested default is `$env:TEMP\rolap-server.log`. Today:

- `rolap-logging` resolves the dir in order: `logging.dir` →
  `ROLAP_LOG_DIR` → `<project.root>/logs` → `%TEMP%\olap-assist`.
- The file prefix is `app.log`, so files land as
  `app.log.<YYYY-MM-DD>` — a server and the desktop app write to the *same*
  prefix, which makes the two hard to tell apart in a shared folder.

Open decisions before changing anything (both are documented behaviour in
`AGENTS.md` § Centralized logging, so a change there needs an AGENTS.md edit
in the same commit):

- [ ] Confirm the requested default is the *dir* `%TEMP%` with a
      `rolap-server` file prefix (→ `%TEMP%\rolap-server.log.<date>`), not a
      literal file named `rolap-server.log` (daily rotation cannot write to a
      fixed filename).
- [ ] If yes: give `rolap-server` a distinct `FILE_PREFIX`/default dir, and
      leave the desktop on `app.log` so existing tooling still finds it.
- [ ] Surface the resolved default in the Settings card as a hint, so the
      empty input no longer has to explain the order in prose.

## 2. Log rotation — DONE (already shipped)

- `crates/rolap-logging/src/lib.rs` uses
  `tracing_appender::rolling::daily(&dir, FILE_PREFIX)` → `app.log.<YYYY-MM-DD>`.
- Retention: `DEFAULT_RETENTION_DAYS = 30` (alias `RETENTION_SWEEP_DAYS`),
  swept at startup by `rolap_logging::sweep_old_logs`; unparseable filenames
  are left alone.
- Nothing to implement unless a different granularity is wanted.

### 2a. Size-based rotation — TODO (only if asked)

`rolling::daily` has no size cap, so one busy day can still produce a large
file. If that matters, it needs a custom appender (or logrotate on Windows) —
record it before building it.

## 3. Excel cannot connect to rolap-server :8081 — RESOLVED

Symptom progressed: first "cannot connect/crash" (auth), then "Sales and
Products have no members" once auth worked. Two separate root causes:

1. **Credentials** — fixed. Server runs with `ROLAP_USERNAME=studio` /
   `ROLAP_PASSWORD=s3cret` (matches `scripts/rolap-start.ps1`); Excel must send
   Basic + `SOAPAction`, and any cached Power Query data-source permission /
   Credential Manager entry for `localhost:8081` must be cleared or MSOLAP
   retry-storms (~600/s) and hangs.
2. **No members / empty measure cells** — fixed. The server defaulted to
   `ROLAP_CLICKHOUSE_ENDPOINT=localhost:9000` (`crates/rolap-server/src/pipeline.rs`);
   on Windows `localhost`→`::1` hits a host-native ClickHouse (PID 11708) instead
   of the Docker foodmart instance and stalls with `os error 10060`. Schema
   Discover rowsets read the static model and worked, so Excel *connected* and
   listed cubes/dimensions/levels/measures — but every live query (Members,
   Measure values) hit the native client and faulted. Restart with
   `ROLAP_CLICKHOUSE_ENDPOINT=127.0.0.1:9000` (ADR-0010).

Verified after the restart (via `/xmla` with `studio`/`s3cret`):
- `SELECT {[Product].[Brand].Members} ON COLUMNS FROM [Sales]` → Brand A–E.
- `{...} ON ROWS, {[Measures].[Unit Sales]} ON COLUMNS` → Brand A:10, B:10,
  C:5, D:3, E:3, and `[Time].[1997]` member with values. No faults.

Diagnosis method worth reusing: MSOLAP is stateful, but the server *log* already
records every `xmla request`/response with `body_head`, so the failing step can
be read from the log without a proxy — grep the log for `faultstring` /
`RequestType=` / the session's `SessionId`. The server was running manually via
an ad-hoc batch that never set the endpoint; `scripts/rolap-start.ps1` sets all
of `ROLAP_SERVER_PORT`, `ROLAP_CLICKHOUSE_ENDPOINT`, `ROLAP_USERNAME`,
`ROLAP_PASSWORD`, so prefer it over a hand-start.

Full record in `AGENTS.md` § Desktop UI milestones (M7).

## 3b. "Sales and Products show no members in Power Query" — RESOLVED (deceb14)

Even with auth + endpoint correct, MDSCHEMA_MEMBERS rendered empty in Excel.
Two real defects, both fixed:

1. **`read_string` dropped Binary columns.** The native ClickHouse client types
   String columns as `Binary`; the reader only handled `StringArray`, so it
   returned `""` for every member and the dimension rendered empty. Restored a
   `BinaryArray`/`BinaryViewArray` branch. (Recovered via `git fsck` after an
   accidental `git checkout` discarded a ~13 KB uncommitted discover.rs that
   carried the whole members feature; the recovered blob also predated a
   connector trait change, so its test fixtures' `capabilities`/`name` were
   non-async again after restore — a lesson: prefer `git stash`/targeted edits
   over `checkout` + `cargo fmt` when a file has uncommitted work.)
2. **Member unique names didn't join to levels.** `members()` emitted
   `LEVEL_UNIQUE_NAME`/`MEMBER_UNIQUE_NAME` with unbracketed segments
   (`[Product].Product.Brand.Brand A`) while `MDSCHEMA_LEVELS` emitted
   `[Product].[Product].[Brand]`. MSOLAP joins members→levels by
   `LEVEL_UNIQUE_NAME`, so nothing attached. Fixed to bracket every segment,
   matching the eMondrian oracle, and aligned the row (added `(All)` root
   member + level, `PARENT_COUNT`, `DEPTH`).

Verified live against the rebuilt server (`studio`/`s3cret`):
- `MDSCHEMA_MEMBERS` DIMENSION_NAME=Product → `All Product` (MEMBER_TYPE 2,
  CHILDREN_CARDINALITY 5) + Brand A–E bracketed, each with PARENT_COUNT/DEPTH;
  TIME → `1997`. Tests: `binary_dimension_columns_read_as_members`,
  `member_unique_names_are_bracketed_and_joinable_to_levels` (104 lib tests pass).

Live-Excel confirmation via Orca (attempted): opened Data → Get Data → Database
→ "SQL Server Analysis Services database", but the connector stalled on
**"Loading .Net Framework…"** for minutes (cold ADOMD JIT) with an active
**X-VPN** on the host, so the Server field never accepted input. This is an
Excel/PQ environment latency, not the server — the server answered correctly to
every direct probe, and earlier real Excel sessions (server-log SessionIds at
22:02/22:33, same PID) already connected and navigated. To confirm members
in Excel, retry with the VPN off and give the PQ connector time to finish JIT;
the Server field is the modern connector's and it needs `http://localhost:8081/xmla`
then Basic `studio`/`s3cret`.

## 3c. "The schema of the store declared that a column never contain null values" — RESOLVED

The full text Excel showed was *"error on the rowset store. An unexpected error
was detected. the schema of the store declared that a column never contain null
values but a null value specified."* It names no rowset, so the log is the only
way in: the last `xmla request` before the error is the one to inspect. Two
different defects produced the identical message, one on each pass.

1. **`DISCOVER_DATASOURCES` omitted two oracle columns** (`ProviderType`,
   `AuthenticationMode`). That rowset is asked while the connection *opens*, so
   the failure came before any cube metadata; the session stopped right after
   it. MSOLAP's rowset store declares both non-nullable, so an absent element
   is a null. Now `MDP` / `Authenticated` — `Authenticated` rather than the
   oracle's `Unauthenticated` because this server answers 401 with a Basic
   challenge. The invented `ProviderDataSource` column was dropped.

2. **`MDSCHEMA_LEVELS` emitted `DESCRIPTION` out of `xsd:sequence` order.**
   The schema declares `… LEVEL_TYPE, CUSTOM_ROLLUP_SETTINGS,
   LEVEL_UNIQUE_SETTINGS, LEVEL_IS_VISIBLE, DESCRIPTION, LEVEL_ORIGIN …`, but
   every dimension row emitted `DESCRIPTION` right after `LEVEL_TYPE`. The
   client reads rows positionally against the schema it was served, so an empty
   `DESCRIPTION` landed in the `xsd:int` column `CUSTOM_ROLLUP_SETTINGS` — a
   null in a non-nullable column, one step later, when the pivot field list
   asked for levels.

Why this took two passes: `adomd-probe.ps1` reads every rowset through ADOMD.NET
and reported all-OK, because ADOMD builds a `DataSet` from *our* schema and is
therefore lenient. MSOLAP is not. An all-OK ADOMD run is necessary, not
sufficient.

Guard rails added in the same change:
- `assert_rows_follow_xsd` + `every_served_rowset_emits_its_columns_in_xsd_order`
  — every element a row emits must be declared and appear in `xsd:sequence`
  order, for all 27 advertised rowsets.
- `assert_oracle_shape` — exact column set and order for `DISCOVER_DATASOURCES`,
  `MDSCHEMA_MEMBERS`, `MDSCHEMA_MEASUREGROUP_DIMENSIONS`.
- `MDSCHEMA_MEMBERS` and `MDSCHEMA_MEASUREGROUP_DIMENSIONS` aligned to the
  oracle's column sets (dropped `DIMENSION_NAME`, `HIERARCHY_NAME`,
  `LEVEL_NAME`, `MEMBER_KEY`, `IS_PLACEHOLDER`, `IS_DATAMEMBER`,
  `DIMENSION_IS_DEGENERATE`; added `MEMBER_GUID`, `TREE_OP`).
- Tools promoted: `test-workspace/scripts/rowset-diff.ps1` (column sets both
  ways, every rowset) and `test-workspace/scripts/adomd-probe.ps1` (ADOMD run
  with full exception chains). Both replace ad-hoc `%TEMP%` scripts.

109 `rolap-xmla` lib tests pass. Verified live: `MDSCHEMA_LEVELS` now returns
`CUSTOM_ROLLUP_SETTINGS` before `DESCRIPTION` in all 8 rows, and
`rowset-diff.ps1` reports **MATCH for 16 of 17 rowsets**. Confirmed by the user
in Excel on 2026-11-07 — the PivotTable connects, lists the cube, and shows
Product/Time members.

The one remaining difference is `DBSCHEMA_COLUMNS`: we serve the 28-column OLE
DB set and eMondrian serves 13 of those columns, spelling `COLUMN_HASDEFAULT`
as `COLUMN_HAS_DEFAULT`. It is deliberately left alone — no client in the
captured sessions asks for it, both spellings are defensible, and "fixing" it
without a client that needs it would be guessing. If a future session does see
a `DBSCHEMA_COLUMNS` request in the log, that is the rowset to reconcile.
## 3d. The pivot-cache refresh statement — RESOLVED

After the rowset fixes above, the pivot connected and listed members, but
dragging a field onto it failed with a SOAP fault *inside* HTTP 200:
`Failed to parse MDX: … Hierarchize`. Excel's pivot-cache refresh sends one
statement, and four things in it were wrong here in turn:

1. **FORMAT_STRING lexes as a keyword.** The lexer needs a FormatString
   token for WITH MEMBER … FORMAT_STRING = '…', and CELL PROPERTIES …,
   FORMAT_STRING, … sent it back into a parser that only knew keywords.
   Property names now accept identifiers *and* the keyword tokens that spell
   them.
2. **DrilldownLevel had no one-argument form, and Hierarchize /
   AddCalculatedMembers had no production at all.**
3. **The drilled (All) row was crossed away.** A set literal resolves to a
   Tuple that owns no dimension, so lowering read {[Product].[All
   Products]} as a multi-dimension tuple instead of a union and kept only the
   children. child_dim is now recursive (a Tuple takes the dimension all its
   children agree on).
4. **A query with no measure on any axis returned no cells.** MDX evaluates the
   cube's default measure in that case; Cube::default_measure (first
   aggregatable measure, calculated ones skipped) now supplies it.

Plus the property contract, pinned against the eMondrian capture of the same
statement: DIMENSION PROPERTIES PARENT_UNIQUE_NAME is declared in
HierarchyInfo after DisplayInfo and carried on every member that has a
parent (the (All) member omits it), and CELL PROPERTIES are declared in
CellInfo in the asked order with only Value, FormatString and FontFlags
materialized per cell.

The statement is a corpus case
(test-workspace/tests/mdx/04-functions/hierarchize-addcalculatedmembers.mdx)
and is registered in both harness suites, so the grammar, the lowered plan
(lower_seed__excel_pivot_refresh) and the MDDataSet shape cannot regress
silently. Verified live server-side: the answer now carries the
[Product].[All Products] tuple first, then [Product].[Brand A]… with
PARENT_UNIQUE_NAME = [Product].[All Products] on each, and one cell per tuple.
The user has not re-tested Excel against this build yet.

DisplayInfo stays 0 (decided in docs/PHASE3-T4-MDXDATASET-PARITY.md
item 4); our values 0 vs the oracle's 65539/1/131074 is the one known gap.

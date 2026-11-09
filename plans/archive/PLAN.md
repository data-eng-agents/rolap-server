# PLAN.md — Phase 3 closeout: Excel → ClickHouse, live

> **Archived 2026-11-09.** The query path and the Excel pivot are live; T1–T3
> and T5–T7 are done. The remaining acceptance work (T4, T8) lives in
> [`Task-List.md`](../../Task-List.md) under "Active — Phase 3 closeout". This
> file is kept for the reasoning and the ordered history, not as a live list.

This is the actionable work list for **finishing** Phase 3 (`docs/ROADMAP.md`,
`SPEC.md`). The query path itself is built; what is missing is the proof that
a real Excel PivotTable can drive it against ClickHouse, plus the governance
and corpus gaps that `SPEC.md` §3 still lists as unmet.

The single outcome that ends this plan:

> Open Excel → Data → From Analysis Services → `http://localhost:8081/xmla`
> (user/password from `ROLAP_USERNAME`/`ROLAP_PASSWORD`) → pick catalog
> `FoodMart`, cube `Sales` → drag `Time.Year` to Rows and `Unit Sales` to
> Values → the PivotTable renders, and its numbers equal the same aggregate
> run directly in ClickHouse.

Everything below is ordered by what blocks that outcome. Tasks are written to
be test-first per `AGENTS.md`: the failing test (or the recorded wire
conversation) lands before the code that satisfies it.

## Current state (honest inventory, 2026-10-23)

| Piece | Status |
|---|---|
| `rolap-mdx` | Full v1 parser, tests green |
| `rolap-ir` (OLAP + lowering) | Real `RelNode`/`Expr`, security predicate injection (ADR-0001), seeds green |
| `rolap-sql` | ClickHouse + DuckDB dialects compile all 16 seeds |
| `rolap-connector` | ClickHouse native (Arrow), DuckDB ADBC; Doris/StarRocks `NotImplemented` |
| `rolap-xmla` | Discover (incl. `MDSCHEMA_CATALOGS`, `DISCOVER_*`), Execute, cellset, MDDataSet, MSOLAP session protocol |
| `rolap-server` | `/xmla` + control plane behind Basic Auth, `query_log` sink, hot model reload |
| `rolap-governor` | `Limits` + `check_cardinality`/`execute_with_timeout` exist, **not wired into the request path** |
| `rolap-cli` | `explain`/`query` implemented; lifecycle/management commands still stubs |
| `compat_*` corpus | 4 captured MDX cases, **1 un-ignored**; no RLS case |
| DuckDB | Compiles the corpus; **executes nothing** (sample DB is not FoodMart-shaped) |
| Real Excel | **Blocked on this machine**: MSOLAP `CoCreateInstance` fails `0xC1030001` (`docs/EXCEL-PROVIDER-0xC1030001.md`); no live PivotTable has ever been produced |

Uncommitted at plan time: the MSOLAP handshake work (session headers, empty
`Execute`, catalogs rowsets, SOAP auth rejections) — `rolap-xmla` 67 tests and
`rolap-server` 58 tests pass, `cargo fmt` does not. That is T1.

## Tasks

### T1 — Land the MSOLAP handshake work (blocking everything Excel)

**Why:** the session protocol, the empty-`Statement` cellset and the
`MDSCHEMA_CATALOGS`/`DISCOVER_*` rowsets are what let Excel's connection wizard
get past "cannot obtain a list of databases". They are implemented and tested
individually but not committed, and three things must be fixed first.

1. `cargo fmt` clean. Currently fails in `crates/rolap-server/src/auth.rs`
   (~106, ~400, ~434) and `scripts/verify.ps1` gates on it.
2. Remove the `TEMP(diagnosis)` macro in `crates/rolap-xmla/src/routes.rs`
   (~213). It buffers the **whole response** with
   `to_bytes(..., usize::MAX)` to log 300 characters — doubles memory per
   request and defeats streaming. Replace with a status-only log that does not
   touch the body.
3. Restrict session detection to the SOAP `<Header>` block. Today
   `session_header()` matches `BeginSession` and `SessionId="…"` anywhere in
   the body, including inside the MDX `<Statement>`: a query containing that
   text would be answered with a bogus session. Still stateless (ids are
   minted/echoed, never stored).

**Tests:**
- one scripted **handshake sequence** test: `BeginGetSessionToken` →
  `BeginSession` → `DISCOVER_DATASOURCES` → `MDSCHEMA_CATALOGS` →
  `MDSCHEMA_CUBES` → `DISCOVER_PROPERTIES` → empty `Execute`, asserting each
  response carries the session header the client needs and no fault;
- an MDX statement containing `BeginSession` does **not** produce a session
  header;
- a large cellset is not copied by the logging path (assert the macro is gone;
  the regression is structural, not numeric).

**Exit:** `cargo fmt --check`, `cargo test -p rolap-xmla -p rolap-server` green;
squashed into one commit with the diagnostic note in the message.

### T2 — Wire the governor into every query (SPEC §1.5 item 18, §3 item 6)

**Why:** `rolap-governor` is a dependency of `rolap-server` that nothing calls.
v1 requires a max execution time and a max crossjoin cardinality, with
cancellation plumbed through `execute`/`cancel`, and it must be *demonstrable*
on an adversarial crossjoin.

**Where:** `rolap_xmla::execute::run_mdx` is the single choke point (server,
CLI, tests). Add `Limits` to the call (parameter or a small `QueryOptions`
struct), then:

- `rolap_governor::check_cardinality(&plan.root, &limits)` **before** `execute`,
  mapping `CrossjoinCardinality` to a new `ExecuteError::Governance`;
- run the connector under `tokio::time::timeout(limits.max_execution_time, …)`
  and on expiry call `connector.cancel(query_id)` best-effort;
- carry a real query id into execution. The trait's `execute(&str)` mints the
  ClickHouse `Qid` internally, so `cancel` cannot target it. Extend the trait
  with `execute_with_id(&self, sql, query_id: Option<&str>)` (default impl
  forwards to `execute`) and have `ClickHouseConnector` use the supplied id;
  `rolap_xmla` mints one per request and passes it.
- limit values from env (`ROLAP_MAX_EXECUTION_SECS`, default 30;
  `ROLAP_MAX_CROSSJOIN_CARDINALITY`, default 1_000_000) with `Limits::default()`
  as the fallback.

**Tests (all in `rolap_xmla`, no live backend):**
- a fake connector that sleeps → `Governance::Timeout`, `cancel` observed with
  the same query id;
- a plan whose branch count exceeds the limit → `Governance::Cardinality`, and
  the connector is **never** called;
- a fake connector that returns immediately → governor does not change the
  result;
- `rolap_governor` keeps its existing cap tests and gains one for the
  request-id path.

**Exit:** governor cap demonstrably trips (SPEC §3 item 6) and the failure is
an XMLA fault, never a truncated cellset.

### T3 — Row-level security, end to end (SPEC §3 item 5)

**Why:** RLS is proven at IR/compile level only. The acceptance test is
behavioural: `RegionalManager`'s cellset omits other regions *and the query
succeeds*.

**How:** add a `compat_rls_regional_manager` case to
`crates/rolap-test-harness/tests/xmla_compat.rs` that executes a
`Store.State`-by-measure query as `RegionalManager` against `rolap-server` and
asserts only `USA`-region members appear, plus a unit test in `rolap-xmla` with
a recording fake connector asserting the compiled SQL contains the predicate
and that a calculated member cannot rebuild the filtered value (ADR-0001).
The role must be passed from the request, not hard-coded: add an optional
`role` to the Execute path (XMLA `Roles`/`Role` property) and default to
admin only when `ROLAP_XMLA_ROLE` is unset.

**Exit:** a non-admin Execute returns filtered cells; an unbound session
attribute still fails closed.

### T4 — Grow the compatibility corpus (SPEC §1.6 item 20)

**Why:** 16 seed MDX files, 4 `capture_*`, 1 un-ignored `compat_*`. The corpus
is the acceptance bar, and it is thin.

**How (per case, never en masse):**
- extend `xmla_compat.rs`'s `SEED_PATHS`-driven loop with a `compat` mode that
  runs each seed against both servers and compares normalized MDDataSet;
- add the missing `capture_mdx!` cases so every seed has an eMondrian golden
  (`cargo insta review` locally, goldens committed);
- un-ignore `compat_crossjoin_year_product` first, then one seed at a time as
  each passes; any failure is a real bug, recorded in the commit message, not
  silenced.

**Exit:** all un-ignored `compat_*` pass against the live stack; the ignored set
is empty or explicitly justified per case.

### T5 — DuckDB executes the corpus (SPEC §1.6 item 21)

**Why:** today the DuckDB proof is compile-only because the sample database is
not FoodMart-shaped. Compilation is not backend-agnosticism; execution is.

**How:** build a FoodMart-shaped DuckDB file (`sales_fact_1997` + dimensions,
same column names as `test-workspace/sample-data/foodmart/clickhouse`) in
`test-workspace/scripts`; point `ROLAP_DUCKDB_SAMPLE` at it; add
`duckdb_corpus_executes` asserting structural equality (row/column counts,
totals) against the same MDX compiled for DuckDB. No goldens shared with
eMondrian — different fixture, structural assertions per `docs/TESTING.md` §3.

**Exit:** a seed MDX parses → resolves → lowers → compiles → **executes** on
DuckDB and returns the expected totals.

### T6 — Prove the Excel wire conversation without Excel

**Why:** real Excel is blocked by a broken MSOLAP provider on this machine
(`0xC1030001`, reproduces against eMondrian and a closed port). Waiting for
Excel to validate the server is not acceptable; the conversation must be
testable before a PivotTable ever opens.

**How:** add `scripts/test-excel-wire.ps1` (or extend
`test-excel-compat.ps1` with a `-Wire` mode) that replays the exact request
sequence MSOLAP sends, captured 2026-10-08:
`BeginGetSessionToken` → `BeginSession` → `DISCOVER_DATASOURCES` →
`DISCOVER_SCHEMA_ROWSETS` → `MDSCHEMA_CATALOGS` → `MDSCHEMA_CUBES` →
`MDSCHEMA_MEASURES`/`DIMENSIONS`/`HIERARCHIES`/`LEVELS` → `DISCOVER_PROPERTIES`
→ empty `Execute` → a PivotTable-shaped MDX from the corpus. Assert HTTP 200,
the session header, and the rowsets Excel needs, with an XML parser (not
substring matching). Run with real Basic Auth against a live `rolap-server`
and ClickHouse.

**Exit:** one command proves the whole handshake against the real stack, and
the output names each step `PASS`/`FAIL`. This is the proxy for Excel until
T7.

### T7 — A real Excel PivotTable (SPEC §1.6 item 22 — the demo)

**Two sub-steps, in order:**

1. **Get a working MSOLAP provider.** Only the Office-bundled
   `16.0.139.29` is present, and its class factory fails. Install the
   standalone *Microsoft Analysis Services OLE DB Provider* (SQL Server feature
   pack, `SQL_AS_OLEDB.msi`, 17.x), which registers its own CLSID/DLL
   independent of the Office payload. Re-run the `CoCreateInstance` probe from
   `docs/EXCEL-PROVIDER-0xC1030001.md`; it must return `S_OK` before anything
   else is debugged.
2. **Build the PivotTable** against `http://localhost:8081/xmla` with the
   Basic Auth credentials, `FoodMart` / `Sales`, Year on rows, `Unit Sales` on
   values. Record the rendered values, then run the same aggregate directly
   against ClickHouse (`clickhouse-client`/HTTP) and compare. Capture the
   Excel-generated MDX from the log (`target: "xmla"`, `Statement=…`) into
   `test-workspace/tests/mdx/` as a real-client case, then add it to T4's
   corpus.

If the machine still cannot activate the provider, the honest fallback is to
run this one leg on another machine (VM with Office/Win11, or a Windows CI
runner with Excel) and commit the recorded MDX + values. The plan does not
claim item 22 is met until a human has seen the PivotTable.

**Exit:** screenshot/recorded values in the merge commit, Excel MDX added to
the corpus, `scripts/test-excel-compat.ps1` green end to end.

### T8 — Final gate and documentation truth

- `scripts/verify.ps1` green (fmt, clippy, Rust tests, `vue-tsc`, front-end
  tests, build, Playwright).
- `docs/USER-JOURNEYS.md` #63 and `docs/TESTING.md` updated with the live
  result; `docs/EXCEL-PROVIDER-0xC1030001.md` gains a resolution/notes section
  if a provider was installed.
- `docs/ROADMAP.md` Phase 3 marked complete with the link to the demo.

## Ordering and dependencies

```
T1 ──► T2 ──► T3 ──► T4 ──► T7
        │            ▲      ▲
        └──► T5 ─────┘      │
T6 ─────────────────────────┘
```

T1 and T2 are independent of the live stack (fast, unit-tested). T3–T6 need
`test-workspace` up (ClickHouse + eMondrian + FoodMart). T7 needs the machine
fix, and nothing in the repo can substitute for it.

## Risks

- **MSOLAP 0xC1030001** is external to the repo and may not be fixable on this
  machine. Mitigation: T6 proves the conversation, T7 runs wherever the
  provider works, and the plan does not pretend Excel is verified until it is.
- **Governor cancellation** changes a trait every connector and test implements.
  Mitigation: default method body forwards to `execute`, so only ClickHouse
  opts in; `rolap_governor` tests the id plumbing with a fake.
- **Corpus un-ignoring** surfaces real ordinal/shape bugs late. Mitigation:
  un-ignore one case per commit, never en masse (per `How-To-Test.md` §4).
- **DuckDB fixture drift**: a FoodMart-shaped DuckDB DB adds a second fixture
  to keep in sync. Mitigation: generate it from the same loader input as
  ClickHouse, in `test-workspace/scripts`, checked in as reproducible SQL.

## Explicitly not in this phase

Same as before: Doris (Phase 4), Power BI/DAX (Phase 6), L2/L3 caches, resource
pools, HA/SSO, Management UI beyond the existing control plane.

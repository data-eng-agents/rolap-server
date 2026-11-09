# QUERY-LOG-API — PLAN

**Status:** done — archived 2026-11-09 (`[x]` in `Task-List.md`)
**Owner area:** `crates/rolap-audit`, `crates/rolap-server`, `crates/rolap-desktop`
**Normative spec:** [`QUERY-LOG-API-SPEC.md`](QUERY-LOG-API-SPEC.md)
**Related:** ADR-0003 (metadata store), `docs/OBSERVABILITY.md §2`, `docs/LICENSING.md` (no gating in the query path)

## 1. Problem

Every XMLA `Execute` already writes a `QueryLogEntry` into the `query_log`
table (`rolap-xmla/src/audit.rs` → `rolap_audit::QueryLogSink`), and the table
is created by both sinks (`TursoSink`, `PostgresSink`). Nothing reads it:

- `QueryLogSink::recent_for_user` exists but has no caller.
- The server exposes only `/schema/*` and `/server/info`.
- The desktop **Errors & Logs** page reads `app.log.*` — the *client* process
  log. It cannot show a single server-side query, because a query executed by
  `rolap-server` for Excel/Power Query never passes through the desktop app.
- There is no retention or cleanup path, so the table grows without bound.

So an operator asking "what did Excel send at 14:02, what SQL did it become,
and why did it fail" has to open `rolap.db` with an external tool. That is the
gap this task closes.

## 2. Scope

### In scope

1. **Read + purge in the sink** (`rolap-audit`): a filter object (search text,
   status, cube, user, time range, page), a page result with totals, and a
   purge that deletes rows older than a cutoff (or all rows).
2. **HTTP API** (`rolap-server`): `GET /logs/queries` and `DELETE /logs/queries`
   behind the same Basic-Auth gate as `/schema/list` and `/server/info`.
3. **Desktop UI**: a **Queries** tab on the existing `/logs` page — search,
   status filter, paging, row expansion (MDX, generated SQL, error) and a
   cleanup control with an explicit confirmation.
4. **Docs**: the endpoint contract in `docs/OBSERVABILITY.md`, and the
   Task-List row that tracks this work.

### Out of scope (deliberately)

- **Automatic retention.** Cleanup is manual in v1; a scheduled sweep is a
  policy decision (how long, whose data, does it need to be audited?) and gets
  its own task. The deferred list already tracks log rotation.
- **Reviewing `app.log` from the server.** `app.log` is per-process and
  client-side; this API reads `query_log`, which is the shared artifact.
- **A CLI subcommand.** `rolap-cli logs …` is the natural next utility, but it
  needs an HTTP client plus credential handling in the CLI. Deferred, with a
  Task-List entry, rather than half-built here.
- **Redaction of MDX/SQL.** Both can contain literals. Rows are only reachable
  behind the control-plane credential, and mangling stored SQL would defeat
  the "compare with ClickHouse's own query log" use case. Documented instead.
- **Export.** Copy already exists; a CSV export button would be a separate
  feature with its own format contract.

## 3. Constraints

- **The query path is untouched.** This task only reads the table written by
  `rolap-xmla/src/audit.rs`; no new work on the Execute hot path.
- **One writer.** The embedded Turso file is opened by `rolap-server` (see
  `turso_sink.rs` module docs on multi-process access). The desktop must reach
  the data over HTTP, never by opening `rolap.db` itself — two processes on one
  embedded file is the failure the module docs warn about.
- **Fail closed.** New routes use the existing `gate()`; a server without
  configured credentials keeps returning 503 and the routes are unreachable.
- **Destructive verbs are explicit.** `DELETE` requires either
  `older_than_days=N` or `all=true`; a bare `DELETE` is a 400, never a
  "delete everything" default.
- **Bounded responses.** `page_size` is clamped to 1..=200; `page` is capped so
  an offset cannot overflow. The UI defaults to 50.
- **No new storage.** ADR-0003 already chose this store; no new table, no new
  database. Purge is a `DELETE` on the existing table.
- **No licence check** anywhere in this path (hard rule, `docs/LICENSING.md`).
- **Tests before implementation**, per `AGENTS.md § Test-first`: the sink tests
  and the journey exist and fail before the code that satisfies them.

## 4. Design

### 4.1 `rolap-audit`

```rust
pub struct QueryFilter {
    pub search: Option<String>,     // case-insensitive substring over mdx_text,
                                   // compiled_sql, cube, error_message
    pub status: Option<QueryStatus>,
    pub cube: Option<String>,       // exact
    pub user_id: Option<Uuid>,      // exact
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub page: usize,                // 0-based
    pub page_size: usize,           // clamped by the caller
}

pub struct QueryPage {
    pub entries: Vec<QueryLogEntry>,
    pub total: usize,
    pub page: usize,
    pub page_size: usize,
}

pub trait QueryLogSink {
    // existing: record, recent_for_user

    /// One page, newest first. Default: nothing to read (NoopSink).
    async fn query_page(&self, filter: &QueryFilter) -> Result<QueryPage, Error> { … }

    /// Delete rows with `started_at < cutoff` (None = every row).
    /// Returns the number deleted. Default: 0.
    async fn purge(&self, cutoff: Option<DateTime<Utc>>) -> Result<usize, Error> { … }
}
```

`started_at` is stored as RFC 3339 text in both sinks and sorts
lexicographically, so a text comparison is correct for the range and the
cutoff. Search is `LIKE ?` with the term lowercased and wrapped in `%`; SQLite
`LIKE` is ASCII-case-insensitive, which is enough for SQL/MDX identifiers, and
the term is additionally lowercased so `WHERE lower(col) LIKE ?` is identical
across both backends.

Sink implementations:

- `TursoSink`: `WHERE` built from the present filters, `ORDER BY started_at
  DESC, request_id DESC LIMIT ? OFFSET ?`, plus `COUNT(*)` with the same
  predicate. Purge uses the same predicate builder with only the cutoff.
- `PostgresSink`: the same SQL with `$n` placeholders (feature-gated).
- `NoopSink`: inherits the defaults, so `query_page` is empty and `purge` is 0.
  The server detects "no durable store" by an empty page plus a zero purge —
  acceptable, and documented, because a Noop sink only exists when storage
  failed to open, which the server already logs.

One predicate builder per sink, shared between the page and the count, so the
two can never disagree about what matched — the same class of bug as the
`LOG_LEVEL`/`problems` filter drift the Logs page already fixed.

### 4.2 `rolap-server`

```
GET  /logs/queries?search=&status=&cube=&user=&from=&to=&page=&page_size=
DELETE /logs/queries?older_than_days=N
DELETE /logs/queries?all=true
```

- Both call `gate(&headers)` first (401/503 behaviour identical to today).
- `status` accepts the `QueryStatus` snake_case names; anything else is a 400
  listing the accepted values.
- `from`/`to` are RFC 3339; a bad timestamp is a 400.
- `older_than_days=N` must be a positive integer; `N=0` is rejected (it would
  mean "everything", which `all=true` already says explicitly).
- A `DELETE` with neither parameter is a 400 with a message naming both forms.
- The response is the page shape from §4.1 plus `has_next`/`has_prev`, so the
  UI does not recompute pagination from floats.
- `AppState` gains `pub fn query_log(&self) -> &Arc<dyn QueryLogSink>`; the
  field is already there, just private.

### 4.3 Desktop

- **Command** `query_history` in `src/commands/`, following the existing
  `control` helper: `get_query_history(filter)` → `GET`, `purge_query_history`
  → `DELETE`, both with Basic Auth from the saved settings and both logging
  failures through `cmd_err`. Wire shape is snake_case from the server, mapped
  to camelCase in the store the way `Query.vue` does for results.
- **Store** `src/stores/queryLog.ts`: `filter`, `page`, `loading`, `error`,
  `load()`, `setSearch` (debounced 250 ms), `setStatus`, `next`/`prev`,
  `purge(olderThanDays | 'all')` then reload.
- **Page** `Logs.vue`: a two-option segmented control at the top —
  **App log** (existing table, default) and **Queries** (new). The query table
  is div-free: a real `<table>` like the log table, columns *Started, Status,
  Duration, Rows, Cube, MDX*. A row expands to show the full MDX, the compiled
  SQL in a `<pre>`, and the error message. The cleanup control sits in the
  toolbar, opens a small dialog (30 days / 90 days / everything), and the
  destructive button is only enabled after the dialog is confirmed; the result
  reports the deleted count.
- Accessible names are unique: `Search queries`, `Status`, `Purge queries`,
  `Confirm purge`. The existing App-log journey keeps its selectors.

## 5. Phases

| # | Phase | Files | Gate |
|---|---|---|---|
| P1 | Sink read + purge, tests first | `crates/rolap-audit/src/{lib,turso_sink}.rs` | `cargo test -p rolap-audit --lib` |
| P2 | Routes + param validation, tests first | `crates/rolap-server/src/control.rs`, `crates/rolap-xmla/src/routes.rs` | `cargo test -p rolap-server --lib` |
| P3 | Tauri command + store mapping | `crates/rolap-desktop/src/commands/query_log.rs`, `src/stores/queryLog.ts` | `npm test`, `cargo test -p rolap-desktop --lib` |
| P4 | Queries tab + cleanup dialog | `src/pages/Logs.vue`, `e2e/journeys/query-log.spec.ts` | `vue-tsc`, Playwright |
| P5 | Docs + Task-List | `docs/OBSERVABILITY.md`, `Task-List.md` | review |

P1 and P2 are sequential (P2 needs the trait methods). P3 can start against
the P2 route shape. P4 needs P3. P5 last.

## 6. Risks and rollback

| Risk | Mitigation |
|---|---|
| `DELETE` removes more than intended | explicit `older_than_days`/`all`, confirmation dialog, deleted count in the response, and a spec test asserting the cutoff is exclusive |
| Search is slow on a large table | index already exists on `(user_id, started_at)`; v1 is bounded by `page_size ≤ 200` and a `COUNT(*)` over the same predicate. If it becomes slow, add a `started_at`-only index in a follow-up (same table, no ADR) |
| Two processes on `rolap.db` | desktop uses HTTP only; documented in the plan and the command doc comment |
| Postgres parity drifts | one predicate builder per sink, and the same tests parameterized over the sink when `postgres` is compiled |
| Clock skew makes the cutoff surprising | cutoff is computed by the server from `Utc::now() - days`, not by the client |

Rollback is a revert: no migration, no schema change, no config file key. The
table and its writer already exist.

## 7. Test plan

- `cargo test -p rolap-audit --lib` — filter/paging/purge, including "purge
  keeps recent rows" and "search matches SQL but not another cube".
- `cargo test -p rolap-server --lib` — param parsing (good and rejected cases)
  and one handler round trip against a temp `TursoSink`.
- `cargo test -p rolap-desktop --lib` — wire mapping (snake → camel) and the
  camel → query-string encoder.
- `npm test` — store reducer (page navigation, purge clears the page).
- `npx vue-tsc -b` and `npx playwright test --config
  playwright.no-webserver.config.ts` — new journey: search filters, status
  filter, paging, expand shows SQL, purge asks for confirmation and reports the
  count.
- Live check with `curl.exe` against `rolap-server` using `studio`/`s3cret`,
  recorded in the spec's acceptance section.

# QUERY-LOG-API — SPEC

**What "done" means.** This is the reviewable half of
[`QUERY-LOG-API-PLAN.md`](QUERY-LOG-API-PLAN.md): every criterion below is
checkable by a reviewer without reading the conversation that produced it.

## 1. Sink (`rolap-audit`)

### A1. Read a page, newest first

`QueryLogSink::query_page(&QueryFilter)` returns entries ordered by
`started_at DESC`, then `request_id DESC` as a tie-break, with `page` and
`page_size` echoed in `QueryPage`.

- **Given** three rows at T-2h, T-1h, T-0
- **When** `query_page` is called with `page=0, page_size=2`
- **Then** the result has the two newest rows, `total == 3`,
  `entries.len() == 2`.

### A2. Filters compose

Each filter is independent and all present filters must match:

| Filter | Rule |
|---|---|
| `search` | case-insensitive substring of `mdx_text`, `compiled_sql`, `cube` or `error_message` |
| `status` | exact `QueryStatus` (`success`, `error`, `cancelled`, `governor_rejected`) |
| `cube` | exact match |
| `user_id` | exact match |
| `from` / `to` | inclusive bounds on `started_at` |

Spec tests assert that a search matching only `compiled_sql` finds the row,
that a search matching another cube does not, and that `from`/`to` exclude a
row one hour outside the range.

### A3. Paging cannot escape the result set

`page` beyond the last page returns an empty `entries` **and the true
`total`** (so the UI can render "0 of 12" rather than pretending the table is
empty). `page_size` is clamped by the caller, not the sink; the sink's SQL uses
the value it is given.

### A4. Purge is exclusive and reports its count

- `purge(Some(cutoff))` deletes only rows with `started_at < cutoff` and
  returns the number deleted.
- `purge(None)` deletes every row and returns that count.
- A second identical `purge` returns `0` (idempotent).
- **A row exactly at the cutoff is kept.**

### A5. Noop sink is inert

`NoopSink::query_page` returns an empty page, `purge` returns `0`, and neither
errors. (It is what the server falls back to when the store fails to open.)

## 2. HTTP API (`rolap-server`)

All criteria are exercised with the server running locally and credentials
configured:

```powershell
$env:ROLAP_USERNAME='studio'; $env:ROLAP_PASSWORD='s3cret'
$env:ROLAP_CLICKHOUSE_ENDPOINT='127.0.0.1:9000'
F:\MyProjects\ROLAP\target\debug\rolap-server.exe
```

### B1. Auth is the same gate as the rest of the control plane

```powershell
curl.exe -i http://localhost:8081/logs/queries
# 401 + WWW-Authenticate: Basic
curl.exe -i -u studio:s3cret "http://localhost:8081/logs/queries?page=0&page_size=2"
# 200 + JSON
```

With no `ROLAP_USERNAME`/`ROLAP_PASSWORD` the server keeps its existing 503
"server disabled" behaviour; the routes are not reachable.

### B2. Response shape

```json
{
  "entries": [
    {
      "request_id": "…", "user_id": "…", "tenant_id": null,
      "cube": "Sales", "mdx_text": "SELECT …",
      "compiled_sql": "SELECT …", "backend": "clickhouse",
      "started_at": "2026-11-09T09:00:00+00:00",
      "duration_ms": 12, "row_count": 40,
      "status": "success", "error_message": null
    }
  ],
  "total": 1, "page": 0, "page_size": 2,
  "has_next": false, "has_prev": false
}
```

`entries` is an array (never `null`), timestamps are RFC 3339, and
`has_next`/`has_prev` are booleans computed by the server.

### B3. Query-string validation is explicit

| Request | Expected |
|---|---|
| `?page_size=0` | 400, message names the 1..=200 range |
| `?page_size=201` | 400 |
| `?page_size=abc` | 400 |
| `?status=exploded` | 400, message lists the accepted statuses |
| `?from=not-a-date` | 400 |
| `?older_than_days=0` on DELETE | 400 |
| `DELETE /logs/queries` with no parameter | 400, message names `older_than_days` and `all` |
| `DELETE /logs/queries?all=true` | 200, `{ "deleted": N }` |
| `DELETE /logs/queries?older_than_days=30` | 200, `{ "deleted": N }` |

### B4. Purge leaves newer rows alone

With one row 40 days old and one 1 day old:

```powershell
curl.exe -s -u studio:s3cret -X DELETE "http://localhost:8081/logs/queries?older_than_days=30"
# {"deleted":1}
curl.exe -s -u studio:s3cret "http://localhost:8081/logs/queries"
# one entry, the 1-day-old one
```

## 3. Desktop UI

### C1. The Queries tab is reachable and honest

- `/logs` shows a segmented control: **App log** (selected by default) and
  **Queries**.
- Selecting **Queries** loads page 0 and renders a table with headers
  *Started, Status, Duration, Rows, Cube, MDX*.
- When the server is unreachable the tab shows the error text
  (`Could not load query history: …`) — not an empty table, and not a spinner
  that never stops.
- When the server has no rows the tab says `No queries recorded yet.` and the
  cleanup control is disabled (there is nothing to purge).

### C2. Search, status filter and paging

- Typing in **Search queries** filters by substring of MDX, SQL or cube; the
  request sent to the command carries the term.
- **Status** offers *All*, *Success*, *Error*, *Cancelled*,
  *Governor rejected* and sends the snake_case value.
- **Next**/**Previous** move one page and are disabled at the ends.
- The footer reads `Page X of Y · N queries` and matches the server's `total`.

### C3. Row expansion shows what was actually sent and compiled

Clicking a row expands it to show the full MDX, the compiled SQL in a
monospace block, and the error message for a failed query. A query that never
compiled shows `No SQL generated` rather than an empty block.

### C4. Cleanup is explicit and reports its result

- **Purge queries** opens a dialog with *Older than 30 days*, *Older than 90
  days*, *Everything*; nothing is deleted until the confirm button is pressed.
- Cancelling the dialog sends no command (asserted through the fake IPC bridge).
- Confirming sends exactly one delete and then reloads page 0; the toast reads
  `Deleted N queries`.
- The purge button is disabled while the request is in flight.

### C5. Nothing else regressed

- `npx vue-tsc -b` — 0 errors.
- `npm test` — all tests pass.
- `npx playwright test --config playwright.no-webserver.config.ts` — the
  existing App-log journey (`J8`) still passes unchanged, and the new journey
  passes.

## 4. Commands a reviewer can run

```powershell
# Rust
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-audit --lib
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-server --lib
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-desktop --lib

# Frontend
cd crates/rolap-desktop/apps/desktop
npx vue-tsc -b
npm test
npx vite build --outDir dist-e2e
npx playwright test --config playwright.no-webserver.config.ts
```

## 5. Definition of done

1. Every A/B/C criterion above passes.
2. `docs/OBSERVABILITY.md` documents the two endpoints, their parameters and
   the "queries are stored unredacted, reachable only with control-plane
   credentials" caveat.
3. `Task-List.md` marks this task `[x]` and links both documents.
4. The PLAN is moved to `plans/archive/` with the SPEC in the same change.

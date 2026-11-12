# Observability: Tracing, Query Logging, and Storage

Three distinct needs, three different shapes of data — treating them as one
problem is how projects end up with either a bloated single store or a
bespoke log viewer nobody asked for. This doc keeps them separate:

1. **Internal distributed tracing** — "what did this request do, step by
   step, and where did the time go" — for operators/developers.
2. **Per-user query history** — "what have I run, when, did it work" — a
   product feature, surfaced in the Management UI's user panel.
3. **Every query logged** — the durable record both of the above are built
   from.

## 1. Instrumentation: `tracing` + OpenTelemetry, not a bespoke system

Every crate already depends on `tracing` (see the root `Cargo.toml`). The
request lifecycle gets one span per stage, all children of a top-level
per-request span created in `rolap-xmla` the moment a SOAP `Execute` arrives:

```
xmla_request (request_id, user_id, tenant_id)
├── mdx_parse
├── olap_ir_resolve        (cube, security role applied)
├── relational_ir_lower
├── sql_compile             (backend, dialect)
├── connector_execute       (backend, rows_returned)
└── cellset_format
```

`request_id` is generated once per `Execute` call and threaded through the
log row and the response. It is a UUID v4, not a ULID: the schema and
`QueryLogEntry` both use `Uuid`, and `started_at` is already an indexed column
that gives the ordering a ULID would have provided. It comes back to the client
as `x-rolap-request-id`, on the failure path as well as the success path, so a
user reporting a slow or failed query can hand over an id that finds the row.

**Bridge to OpenTelemetry (`tracing-opentelemetry`) rather than building a
log viewer.** OTel is the point of this: it decouples *emitting* telemetry
from *where it's stored and viewed*. `rolap-server` exports traces/logs via
OTLP; where they land is a deployment-time choice, not something baked into
the product:

- Self-hosters who already run Grafana Tempo/Loki, Honeycomb, Datadog, etc.
  point rolap at their existing collector — zero new infrastructure for
  them.
- Self-hosters with nothing yet get a documented `docker-compose.observability.yml`
  add-on (§4).

This is the "professional log manager" — it's OTel-native, not a thing we
build and maintain ourselves.

## 2. Storage: an embedded default, with a documented HA upgrade path

| | **`query_log` — default: embedded Turso** | **`query_log` — HA: Postgres** | **Raw traces/spans (ClickHouse)** |
|---|---|---|---|
| Grain | One row per logical query | One row per logical query | One row per span |
| Volume | Moderate (bounded by query count) | Moderate | High (many spans per query) |
| When to use | **Single-node deployments — the default.** No server process, pure Rust, `rolap init` needs nothing else running. | Multi-node HA (Business/Enterprise): several `rolap-server` processes write `query_log` concurrently, which a single-writer-per-file engine can't do without a hosted sync layer. | Ops debugging, latency breakdown, OTel-compatible tooling |
| Consumers | Management UI's per-user query history, `rolap query history` CLI | Same, at HA scale | OTel backend of choice (Grafana, SigNoz, etc.) |
| Retention | Long (months–years; it's small and it's the audit trail) | Same | Short (days–weeks; prune or roll up aggressively) |

**Why Turso by default:** it's an embedded, pure-Rust, SQLite-compatible
engine (`turso` crate) — no C toolchain to link, no server to install or
configure, async/tokio-native like the rest of the stack. That matches the
CLI's zero-friction-install principle (`docs/CLI.md`) better than requiring
a Postgres server for something as small as query metadata on a
single-node install.

**Why it isn't the only option:** it's young — actively developed, with
real fixes still landing for storage-durability edge cases — and, like
SQLite, it enforces a single writer per database file at the process level.
That's the right trade-off for one `rolap-server` process, and the wrong
one for several processes in an HA deployment writing the same log
concurrently; Turso's own answer to that is syncing through their hosted
Turso Cloud service, which isn't something every self-hoster wants as a
hard dependency for HA. So: **`TursoSink` is the default (`rolap-audit`'s
`turso` feature, enabled by default), `PostgresSink` is there for
Business/Enterprise HA (`rolap-audit`'s optional `postgres` feature)** —
same `QueryLogEntry` shape, same `QueryLogSink` trait, swapped via
`rolap.yaml` config at startup. Nothing here is locked to one engine.

**Don't add a third datastore for this.** ClickHouse is already a
first-class dependency of the whole product, and it's *the* right tool for
high-volume structured/append-only raw trace data (this is exactly what
Sentry, PostHog, and SigNoz use it for) — that's the second store in the
table above, independent of which engine backs `query_log`.
(DuckDB stays test-only per `docs/ARCHITECTURE.md §3.6` — it isn't a
candidate for either role.)

If a fully "batteries-included" ops UI is wanted rather than "bring your own
Grafana," **SigNoz** is worth calling out specifically: it's open-source,
OTel-native end-to-end, and stores everything in ClickHouse — meaning a
self-hoster who already runs ClickHouse for rolap can run SigNoz against
that same engine (a separate database/instance from customer data, not the
same tables) instead of adopting a whole new storage technology just for
observability.

### 2.1 `query_log` schema

Logical shape (both sinks store the same fields; see §2 for which engine
you're on). Postgres form, for the HA sink:

```sql
CREATE TABLE query_log (
    request_id      UUID PRIMARY KEY,
    user_id         UUID NOT NULL REFERENCES users(id),
    tenant_id       UUID,                    -- NULL in single-tenant deployments
    cube            TEXT NOT NULL,
    mdx_text        TEXT NOT NULL,
    compiled_sql    TEXT,                    -- NULL if it never reached SQL compilation
    backend         TEXT,                    -- 'clickhouse' | 'doris' | ...
    started_at      TIMESTAMPTZ NOT NULL,
    duration_ms     INTEGER,
    row_count       BIGINT,
    status          TEXT NOT NULL,           -- 'success' | 'error' | 'cancelled' | 'governor_rejected'
    error_message   TEXT
);
CREATE INDEX query_log_user_started_idx ON query_log (user_id, started_at DESC);
CREATE INDEX query_log_tenant_started_idx ON query_log (tenant_id, started_at DESC);
```

The default Turso sink stores the same columns with SQLite-compatible
types (`UUID`/`TIMESTAMPTZ` become `TEXT`, stored as canonical UUID and
RFC 3339 strings respectively — see the private `SCHEMA` constant in
`crates/rolap-audit/src/turso_sink.rs`, which is also narrower than the logical
schema above: no `users` foreign key, and one index instead of two), so a
deployment can move from the default to the HA sink later without changing
anything that reads `QueryLogEntry`.

This is what powers:
- **Management UI → "My Query History"**: `WHERE user_id = :current_user`,
  paginated by `started_at`. Exactly the per-user trace visibility asked
  for — it's a filtered read of one shared table, not a separate per-user
  tracing system.
- **Admin → "All Queries"**: same table, unfiltered (or filtered by role's
  visibility scope).
- **`rolap query history`** CLI command (add to the command tree in
  `docs/CLI.md`).
- Compliance/audit export (`rolap backup` territory, or a plain `COPY
  query_log TO ...`).

### 2.1.1 Reading and purging the log over HTTP

The desktop app never opens `rolap.db` itself - the embedded store is
single-writer-per-file, so a second process is exactly the failure mode the
Turso sink's module docs warn about. Instead, `rolap-server` exposes two
authenticated control-plane routes over the table it already writes:

```
GET    /logs/queries?search=&status=&cube=&user=&from=&to=&page=&page_size=
DELETE /logs/queries?older_than_days=N
DELETE /logs/queries?all=true
```

Both sit behind the same Basic-Auth gate as `/schema/*` and `/server/info`: an
unauthenticated request gets `401` with a `WWW-Authenticate: Basic` challenge,
and a server started without `ROLAP_USERNAME`/`ROLAP_PASSWORD` keeps its
existing `503` "server disabled" behaviour.

**Read.** Newest first (`started_at DESC`, then `request_id DESC`).

| Parameter | Meaning |
|---|---|
| `search` | case-insensitive substring of `mdx_text`, `compiled_sql`, `cube` or `error_message` (`%` and `_` are escaped, not treated as wildcards) |
| `status` | `success`, `error`, `cancelled`, `governor_rejected` - exact, case-sensitive |
| `cube` | exact cube name |
| `user` | a UUID |
| `from`, `to` | RFC 3339 timestamps, inclusive |
| `page` | 0-based, capped at 10 000 |
| `page_size` | 1..=200, default 50 |

Invalid values are `400` with a message naming the parameter and the accepted
form; they are never silently ignored. The response is one page plus the true
total, so the UI can say "page 2 of 7" without fetching everything:

```json
{
  "entries": [ { "request_id": "...", "cube": "Sales", "mdx_text": "...", "compiled_sql": "...",
                 "started_at": "2026-11-09T09:00:00+00:00", "status": "success", "...": "..." } ],
  "total": 1, "page": 0, "page_size": 50, "has_next": false, "has_prev": false
}
```

**Purge.** A bare `DELETE` is a `400`, never "delete everything": the scope must
be explicit. `older_than_days=N` must be a positive integer and deletes rows
with `started_at < cutoff` (the cutoff is exclusive and computed server-side
from the server's clock); `all=true` deletes every row. The response is
`{ "deleted": N }`.

The desktop surfaces this as the **Queries** tab on **Errors & Logs** - search,
status filter, paging, expandable rows showing MDX / generated SQL / error text,
and a confirmed cleanup dialog. The *App log* tab remains the client process's
own `app.log`; the distinction matters, because a query issued by Excel or Power
Query runs inside `rolap-server` and never appears there.

Two separate files on disk, likewise:

| Binary | Prefix | Directory (first match wins) |
|---|---|---|
| `rolap-desktop` | `app.log` | `logging.dir` -> `ROLAP_LOG_DIR` -> `~/OlapAssistant/logs` -> `%TEMP%\olap-assist` |
| `rolap-server` | `rolap-server.log` | `log_dir` in `rolap.toml` / `--log-dir` -> `ROLAP_LOG_DIR` -> `%ProgramData%\rolap\logs` (`/var/log/rolap`) -> `%TEMP%` (dev only) |

The server's directory is resolved **once** and used by both the writer and the
log API. They used to disagree: the writer honoured `--log-dir` while
`GET /logs/app` re-derived the path from the environment, so the manager showed
a directory nobody wrote to and `/logs/app` answered `404 no log files yet`
against a perfectly healthy server (found by
`test-workspace/scripts/remote-server-probe.ps1 -ExpectLogDir`, which asserts the
reported `files.dir` equals the directory the process was started with).

### Rotation: daily by default, with an opt-in per-day size cap

Every binary rotates **daily** (`tracing_appender::rolling::daily`), so a day
is one file per prefix and the reader's file list stays small. Retention is
30 days, swept by `rolap_logging::sweep_old_logs` at startup — each binary
sweeps only its **own** prefix, so a server sweep can never delete the
desktop's files, and a filename whose date cannot be parsed is left alone.

The daily-only behaviour is the default (`max_size: None`). Opting in with
`Some(n)` rolls the active day to `{prefix}.{date}.1`, `.2`, … **before** a
write would cross `n`, so one busy day cannot produce an unbounded file. Rolled
files keep the day in their name, which means `sweep_old_logs` ages them out by
date exactly like the unrolled ones. `rolap-server` passes **100 MB**; the
desktop passes `None`. The cap is a *day* cap, not a file cap: a new day starts
back at no suffix.

### Reading the server's log from the manager (`/logs/app`)

Shipped in R3/R4: the manager's Logs page has a source selector (`This machine`
| the configured server) and reads **the server's own file** over the
authenticated control plane, never over a shared filesystem and never by running
a shell command on the server - that rule is what makes it work across a
firewall.

| Route | Purpose |
|---|---|
| `GET /logs/app/files` | The server's own log files, newest first: `{prefix, dir, files: [{name, size, modified}]}` |
| `GET /logs/app` | One page of one file: `?file=&page=&page_size=&level=&search=&since=` |

Contract details that matter to a client:

- **`file` is one exact parse** (`{prefix}.{YYYY-MM-DD}[.{n}]`) that runs *before*
  any filesystem access. Traversal, a foreign prefix (`app.log.…`) or a wrong
  date shape is `400` with no I/O; a well-formed but absent name is `404`.
- **`level` accepts a comma-separated set** (`level=ERROR,WARN`), so the
  manager's "errors and warnings" view is one request with one `total` and one
  pager. An unknown level, an unknown member, or an empty member is `400` - the
  server narrows to its own vocabulary rather than widening the filter.
- **`page` is zero-based**, the same convention as `/logs/queries`, so one pager
  serves both tabs.
- **A 32 MiB scan budget** is answered honestly with `truncated: true` rather
  than by returning a partial page that looks complete.
- **Non-JSON lines** are served as `level: RAW`, never dropped - a line written
  before tracing was initialised still reaches the operator.
- The whole plane sits behind the same Basic gate as `/xmla`: `401` for anonymous
  callers, `503` when credentials are not configured.
- A server whose `capabilities` lack `logs.app` is **older** than this contract:
  the manager hides the source and says so, rather than showing an empty table.

**Known limits (v1).**
- The Postgres HA sink has no read/purge implementation yet: `rolap migrate`
  owns its column types, and guessing them would fail at runtime against a real
  schema. Those routes answer `501 Not Implemented` rather than an empty page.
- Stored `mdx_text` and `compiled_sql` are **not redacted**. Both can contain
  literal values. Rows are reachable only with control-plane credentials, and
  mangling the SQL would defeat the "compare with ClickHouse's own query log"
  use case - so this is documented rather than silently altered.
- Cleanup is manual; automatic retention is a separate policy decision. The
  application-log retention sweep (`rolap_logging::sweep_old_logs`, 30 days)
  does not apply to `query_log`.
- There is no CLI subcommand or CSV export yet.

### 2.2 Correlating rolap's log with the backend's own query log

**Not implemented yet.** The plan is to inject the `request_id` as a leading
SQL comment before execution:

```sql
/* rolap_request_id=7d7587bd-129d-4c84-980c-e2460b7ac698 */
SELECT ...
```

ClickHouse (and most engines) preserve query comments in their own
`system.query_log`, which would let a `request_id` from rolap's `query_log`
table join straight through for engine-level diagnostics (memory used, actual
scan size).

`rolap_audit::tag_sql_with_request_id` exists and is still uncalled. It is not
wired up because the comment changes the SQL text, which would show up in the
generated-SQL panel the desktop app displays and in the compatibility suite's
golden files. That needs a deliberate decision about what the panel should show,
so it is left as its own change rather than smuggled in here. Until then,
correlate on `x-rolap-request-id` plus the statement shape in `mdx_text`.

## 3. What each crate owns

- **`rolap-audit`** (new): the `QueryLogEntry` type and `QueryLogSink`
  trait. Sinks are pluggable — `TursoSink` (embedded, default) or
  `PostgresSink` (multi-node HA) ship in this crate; `NoopSink` covers local
  dev with neither configured. See §2 for which to use when.
- **`rolap-xmla`**: mints the `request_id` per `Execute` call, returns it as
  `x-rolap-request-id`, and records the finished request through the
  `QueryLogSink` held on `AppState` (`crate::audit`). Takes `rolap-audit` with
  `default-features = false`: it needs the trait, not the embedded store.
  §2.2's SQL-comment tagging is not done yet.
- **`rolap-governor`**: already tracks execution time and cancellation
  (`docs/ARCHITECTURE.md §3.8`) — its outcome (`success` /
  `governor_rejected` / `cancelled`) feeds directly into the `status` field
  on the `query_log` row, rather than being tracked separately. Only `success`
  and `error` are produced today; the other two need the governor on the
  Execute path.
- **`rolap-server`**: wires the OTel exporter and the `QueryLogSink`
  together at startup, per `rolap.yaml` config (which OTLP endpoint, if
  any; embedded Turso file path by default, or a Postgres DSN once running
  multi-node HA).

## 4. Local dev / self-hosted observability stack (optional add-on)

`docker/docker-compose.observability.yml` (not part of the core dev/test
compose files — this is opt-in):

```yaml
version: "3.8"
services:
  otel-collector:
    image: otel/opentelemetry-collector-contrib:latest
    volumes:
      - ./otel-collector-config.yaml:/etc/otelcol-contrib/config.yaml
    ports:
      - "4317:4317" # OTLP gRPC
      - "4318:4318" # OTLP HTTP

  # Point otel-collector-config.yaml's exporter at your own Tempo/Loki/
  # SigNoz/Honeycomb/etc. This compose file deliberately does not bundle a
  # full observability backend — see §2 for why ClickHouse-backed SigNoz is
  # the recommended "batteries included" option if one is wanted, using the
  # ClickHouse instance already running for rolap itself.
```

## 5. What this deliberately does not do

- No bespoke, in-house log-viewing UI beyond the Management UI's
  user-scoped query history table (§2.1) — that's a product feature, not
  an observability platform, and doesn't try to be one.
- No new storage technology introduced solely for logging — see §2.
- No per-user *distributed tracing* UI — users get their own query history
  (rows in a table), not a Jaeger-style trace viewer; that level of detail
  is an ops concern (OTel backend), not something end users need.

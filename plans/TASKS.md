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

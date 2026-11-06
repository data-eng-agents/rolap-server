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

## 3. Excel cannot connect to rolap-server :8081 — IN PROGRESS (primary)

Symptom: MSOLAP "sticks" then crashes.

Diagnosis so far (evidence, not guesswork):

- rolap-server **is** listening (`0.0.0.0:8081`) and its 503 "server disabled"
  gate was the first blocker — fixed by restarting with
  `ROLAP_USERNAME=rolap` / `ROLAP_PASSWORD=rolap`.
- It then challenges correctly: `401` + `www-authenticate: Basic realm="rolap"`.
- The parser is provably correct: `Authorization: Basic cm9sYXA6cm9sYXA=`
  (=`rolap:rolap`) returns **200** on `/schema/list`.
- Excel's side of the conversation never succeeds: the server log records
  **~633 auth attempts in ~4 seconds** (a retry storm — this is what makes the
  UI hang and crash) and **not one `/xmla` request ever passed auth**.
- Conclusion: Excel is not sending `rolap`/`rolap`. Almost certainly a cached
  or wrong credential, or the wrong auth method in MSOLAP's picker.

Remaining steps:

- [ ] In Excel's data-source credentials dialog, set the method to **Basic**
      (not Windows/Integrated) and enter user `rolap` / password `rolap`.
- [ ] Clear cached credentials for `localhost` — Power Query
      *Data source settings → Clear Permissions*, plus any
      `localhost:8081` entry in Windows Credential Manager.
- [ ] Use the full URL with the scheme: `http://localhost:8081/xmla`
      (a missing `http://` prefix is a separate documented crash cause,
      commit `ff3e7b4`).
- [ ] If it still fails, capture the conversation instead of guessing:
      `scripts/xmla-proxy.py` (logging proxy with response substitution), per
      `AGENTS.md` § Driving the real app / Debugging XMLA clients. An XMLA
      client is stateful, so one response in isolation cannot diagnose this.
- [ ] Compare against the eMondrian control
      (`scripts/test-excel-compat.ps1` / `test-workspace/scripts/excel-pivot-probe.ps1`)
      to separate "our answer" from "Excel's behaviour with any X
      LAP provider".

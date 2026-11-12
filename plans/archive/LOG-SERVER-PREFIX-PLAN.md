# rolap-server distinct log prefix — Plan

**Status:** done (2026-11-13) — L1–L5 all landed; see the "Completed — Logging" section in `Task-List.md`
**Scope:** `crates/rolap-logging` (`init`, `DirWriter`, `FILE_PREFIX`, `sweep_old_logs`),
`crates/rolap-server/src/main.rs`, `crates/rolap-desktop/src/lib.rs`,
`crates/rolap-desktop/src/commands/logs.rs`.
**Companions:** [`LOG-SERVER-PREFIX-SPEC.md`](LOG-SERVER-PREFIX-SPEC.md) is the
acceptance spec. This pair exists because `rolap-server` and the desktop app
share `app.log` today, making it hard to tell which process wrote a line, and
because the server binary has no `OlapAssist.yaml` so it can't set `logging.dir`
like the desktop does.

## 1. Problem

`rolap_logging::init(explicit_dir, retention_days)` uses the `FILE_PREFIX =
"app.log"` const for every binary. Both `rolap-server` and `rolap-desktop`
write to `app.log.<date>` in the same directory (default `%TEMP%\olap-assist` or
`~/OlapAssistant/logs`). A server line and a desktop line are indistinguishable
by filename; the only differentiator is the `target` field inside each JSON
line.

The archived `TASKS.md` §1a asks for `%TEMP%\rolap-server.log.<date>` — dir
`%TEMP%`, distinct prefix `rolap-server.log` — so server and desktop logs are
separate files even when both use the default location.

## 2. Principle

> One prefix per binary; the dir keeps its existing resolution order
> (`ROLAP_LOG_DIR`, then project root/logs, then `%TEMP%\olap-assist`) so
> `ROLAP_LOG_DIR` still works for the server. Only the prefix changes.

## 3. Constraints

1. Desktop behavior is unchanged: `app.log.<date>` as today.
2. `ROLAP_LOG_DIR` still overrides the dir for both binaries.
3. `sweep_old_logs` must delete `rolap-server.log.<date>` files (not just
   `app.log.<date>`), using the same prefix it was given.
4. The startup log line records `log_file_prefix` so the resolved prefix is
   self-documenting (already logged; just needs the new value).
5. No `cargo fmt` churn on unrelated files.

## 4. Phases

### P1 — Make prefix configurable (`[ ]`)

`crates/rolap-logging/src/lib.rs`:
- `init(explicit_dir, file_prefix, retention_days)` — `file_prefix` replaces
  the `FILE_PREFIX` const inside `DirWriter`.
- `DirWriter::new(dir, file_prefix)` — stores the prefix; `rolling::daily`
  uses it.
- `sweep_old_logs(dir, prefix, retention_days)` — takes the prefix so it
  strips `{prefix}.` instead of `{FILE_PREFIX}.`.
- `FILE_PREFIX` const stays as the default for callers that don't pass one
  (desktop).

`crates/rolap-server/src/main.rs`:
- `init(Some(&std::env::temp_dir()), "rolap-server.log",
  DEFAULT_RETENTION_DAYS)` → `%TEMP%\rolap-server.log.<date>`.

`crates/rolap-desktop/src/lib.rs`:
- `init(Some(&assist_config.default_log_dir()), FILE_PREFIX,
  DEFAULT_RETENTION_DAYS)` — unchanged behavior.

`crates/rolap-desktop/src/commands/logs.rs`:
- `get_logging_settings` reports the active prefix (reads `FILE_PREFIX` or the
  init-time value) so Settings shows what the server would use.

### P2 — Tests (`[ ]`)

`rolap-logging` unit tests:
- `init_uses_custom_prefix`: file on disk is `{prefix}.{date}`, not
  `app.log.{date}`.
- `sweep_removes_old_files_with_custom_prefix`: sweep deletes
  `{prefix}.old-date` and keeps `{prefix}.today`.

### P3 — Docs and commit (`[ ]`)

- `AGENTS.md` § Centralized logging: note that `rolap-server` uses prefix
  `rolap-server.log` while the desktop uses `app.log`.
- `docs/OBSERVABILITY.md`: if it mentions `app.log`, add the server's prefix.
- `Task-List.md`: remove the deferred §1a row, mark done.

## 5. Risks and mitigations

| Risk | Mitigation |
|------|-----------|
| `sweep_old_logs` deletes the wrong files with a custom prefix | Test strips `{prefix}.` explicitly |
| Desktop prefix change breaks Settings card | Desktop still passes `FILE_PREFIX`; test asserts desktop file name |
| Two `init` calls in one process (desktop) | Only one `init` per process; unchanged |

## 6. Rollback

Revert `init`/`DirWriter`/`sweep_old_logs` signature changes in
`crates/rolap-logging/src/lib.rs`, and the two call sites. Tests revert with
them.

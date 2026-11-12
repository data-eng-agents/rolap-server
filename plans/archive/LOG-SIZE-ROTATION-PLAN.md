# Size-based log rotation — Plan

**Status:** done (2026-11-13) — the size cap landed with L3; see the "Completed — Logging" section in `Task-List.md`
**Scope:** `crates/rolap-logging` (`init`, `DirWriter`, new size-aware appender,
`FILE_PREFIX`, `sweep_old_logs`), `crates/rolap-server/src/main.rs`,
`crates/rolap-desktop/src/lib.rs`.
**Companions:** [`LOG-SIZE-ROTATION-SPEC.md`](LOG-SIZE-ROTATION-SPEC.md) is the
acceptance spec. This pair exists because `tracing_appender::rolling::daily`
rotates by calendar day only — one busy day can produce an unbounded file — and
the archived `TASKS.md` §2a asks for a size cap.

## 1. Problem

`rolling::daily(&dir, FILE_PREFIX)` creates one file per day
(`app.log.2026-11-10`) with no size limit. A server under load (many XMLA
requests, query logging, errors) can write hundreds of megabytes in a single
day, making the file hard to open, copy, or ship. The desktop app shares the
same behavior.

## 2. Principle

> Size-based rotation is opt-in via `max_size: Option<u64>`. When `None`,
> behavior is identical to today (daily-only). When `Some(n)`, the active day's
> file is capped at `n` bytes; overflow rolls to `{prefix}.{date}.1`,
> `{prefix}.{date}.2`, etc. The date still rolls at midnight independently of
> size.

## 3. Constraints

1. Default (`max_size = None`): no size cap, daily-only — every existing test
   and caller is unchanged.
2. Size roll keeps the same day's date in the name, appending `.1`, `.2`, …
   so files sort chronologically and `sweep_old_logs` can match them by prefix.
3. A new day always starts a fresh `{prefix}.{newdate}` file regardless of size
   state.
4. `sweep_old_logs` deletes `{prefix}.<date>` and `{prefix}.<date>.<n>` files
   older than retention, for any `n`.
5. The startup log line records `max_size_bytes` when set, so the resolved
   rotation policy is self-documenting.
6. `FILE_PREFIX` const stays the default prefix.

## 4. Phases

### P1 — Size-aware appender (`[ ]`)

`crates/rolap-logging/src/lib.rs`:
- Add `DEFAULT_MAX_SIZE: u64` (100 MB) const? No — max_size is per-call via
  `Option<u64>`, no default constant needed; callers decide.
- `SizeRollingAppender` struct implementing `std::io::Write`:
  - Holds `dir`, `prefix`, `max_size`, and a `Mutex<State>`.
  - `State`: current `File`, current `PathBuf`, current `NaiveDate`,
    `current_size: u64`, `rotation_index: u32`.
  - On `write`: if `Utc::now().date_naive()` changed → close, open
    `{prefix}.{newdate}`; if `current_size >= max_size` → close, open
    `{prefix}.{date}.{index+1}`; append bytes, update `current_size`.
- `DirWriter` gains an optional `max_size` field; when `Some`, uses
  `SizeRollingAppender` instead of `rolling::daily`.
- `init(explicit_dir, file_prefix, max_size, retention_days)` — adds `max_size`
  parameter (after `file_prefix`, before `retention_days`).
- `sweep_old_logs(dir, prefix, retention_days)` — matches `{prefix}.{date}` and
  `{prefix}.{date}.{n}`.

`crates/rolap-server/src/main.rs`:
- `init(Some(&std::env::temp_dir()), "rolap-server.log",
  Some(100 * 1024 * 1024), DEFAULT_RETENTION_DAYS)` — 100 MB cap, distinct
  prefix (also satisfies LOG-SERVER-PREFIX).

`crates/rolap-desktop/src/lib.rs`:
- `init(Some(&assist_config.default_log_dir()), FILE_PREFIX, None,
  DEFAULT_RETENTION_DAYS)` — desktop opts out (unchanged behavior).

### P2 — Tests (`[ ]`)

`rolap-logging` unit tests:
- `size_rotation_rolls_when_limit_reached`: write > max_size, confirm
  `{prefix}.{date}.1` exists and the original is at most max_size.
- `size_rotation_respects_new_day`: write past midnight boundary (simulated by
  setting date), confirm `{prefix}.{newdate}` is used.
- `sweep_removes_size_rolled_files`: sweep deletes
  `{prefix}.{olddate}.1` and keeps `{prefix}.{today}`.
- `no_max_size_is_daily_only`: `max_size = None` → only `{prefix}.{date}`,
  never `{prefix}.{date}.1`.

### P3 — Docs and commit (`[ ]`)

- `AGENTS.md` § Centralized logging: document `max_size` opt-in and the
  `{prefix}.{date}.{n}` naming.
- `docs/OBSERVABILITY.md`: if it describes rotation, add size-based option.
- `Task-List.md`: remove the deferred §2a row, mark done.

## 5. Risks and mitigations

| Risk | Mitigation |
|------|-----------|
| File handle left open across rotation | Close old `File` before opening new one in the same lock |
| Size checked per-write, not per-byte | Acceptable: a single `tracing` write is small; overshoot is bounded by one write |
| `sweep_old_logs` deletes `.1`/`.2` files by date only | Test explicitly covers `{prefix}.{date}.{n}` |
| Two appenders writing the same file | `init` is called once per process; `SharedAppender`-style `Arc<Mutex>` not needed for size appender since `DirWriter` already serializes |

## 6. Rollback

Revert `init`/`DirWriter` signature changes, remove `SizeRollingAppender`,
restore `rolling::daily` in `DirWriter`, revert the two call sites.

# Size-based log rotation — Spec (acceptance)

**Version:** 1.0
**Applies to:** `crates/rolap-logging`, `crates/rolap-server`, `crates/rolap-desktop`.
**Normative companion:** [`LOG-SIZE-ROTATION-PLAN.md`](LOG-SIZE-ROTATION-PLAN.md).

## 1. Opt-in size cap

`init(explicit_dir, file_prefix, max_size, retention_days)`:

| `max_size` | Behavior |
|------------|----------|
| `None` | Daily-only rotation (current behavior). File: `{prefix}.{date}`. |
| `Some(n)` | Cap active day's file at `n` bytes. Overflow rolls to `{prefix}.{date}.1`, `{prefix}.{date}.2`, … |

## 2. File naming

- New day: `{prefix}.{YYYY-MM-DD}`
- Size overflow within a day: `{prefix}.{YYYY-MM-DD}.1`, `.2`, … (incrementing)
- Midnight always starts `{prefix}.{newdate}` regardless of size state

## 3. Log sweep

`sweep_old_logs(dir, prefix, retention_days)` deletes files matching
`{prefix}.<YYYY-MM-DD>` and `{prefix}.<YYYY-MM-DD>.<n>` older than
`retention_days`.

## 4. Startup log line

First line of every run logs `log_dir`, `log_file_prefix`, and
`max_size_bytes`, where `0` means "no cap". The resolved rotation policy is
therefore discoverable from the log itself, and a reader never has to guess
whether a `.1` file could appear.

## 4.1 Implementation note

`SizeRollingAppender` sits behind a `Sink` enum (`Daily` | `Sized`) so
`DirWriter` keeps one cache shape and one `MakeWriter`. Rolling happens **before**
a write that would cross the cap, so the active file stays within `max_size`
except for a single write larger than the cap (a `tracing` event never is).
Opening an existing file adopts its size, so a restarted process keeps counting
against the same cap instead of starting at zero.

## 5. Gates (exact commands)

Run from the repository root on Windows:

```powershell
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-logging
# expect: 19 passed, including:
#   size_rotation_rolls_when_limit_reached
#   size_rotation_respects_new_day
#   sweep_removes_size_rolled_files
#   no_max_size_is_daily_only

powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 check --workspace --all-targets
# expect: exit 0
```

Live gate (server restarted on `:8081`):
1. Start `rolap-server` with `max_size = Some(100 MB)` (default after the
   change).
2. Write enough log lines to exceed 100 MB in one day (or lower the cap in a
   test build and verify).
3. Confirm `%TEMP%\rolap-server.log.<today>` and
   `%TEMP%\rolap-server.log.<today>.1` both exist; each is ≤ cap.
4. Restart with `max_size = None` → only `{prefix}.{date}`, never `.1`.

## 6. Explicit non-goals

1. Compression of rolled files.
2. Count-based retention (only `retention_days` by date).
3. Changing the desktop's default (desktop passes `max_size = None`).

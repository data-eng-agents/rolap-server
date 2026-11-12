# rolap-server distinct log prefix — Spec (acceptance)

**Version:** 1.0
**Applies to:** `crates/rolap-logging`, `crates/rolap-server`, `crates/rolap-desktop`.
**Normative companion:** [`LOG-SERVER-PREFIX-PLAN.md`](LOG-SERVER-PREFIX-PLAN.md).

## 1. File prefix per binary

| Binary | Prefix | Default file (no ROLAP_LOG_DIR) |
|--------|--------|---------------------------------|
| `rolap-server` | `rolap-server.log` | `%TEMP%\rolap-server.log.<YYYY-MM-DD>` |
| `rolap-desktop` | `app.log` | `%TEMP%\olap-assist\app.log.<YYYY-MM-DD>` (unchanged) |

## 2. Directory resolution

`init(explicit_dir, ...)` resolves the dir in order:
1. `explicit_dir` — what the caller computed (see §2.1)
2. `ROLAP_LOG_DIR` (checked again inside `resolve_dir`, so it wins even when the
   caller passes an explicit dir)
3. `<project root>\logs` / `%TEMP%\olap-assist`

### 2.1 Server directory — service-safe

`rolap-server` computes `server_log_dir()` before calling `init`:

| Order | Windows | Linux |
|---|---|---|
| 1 | `ROLAP_LOG_DIR` (if non-empty) | `ROLAP_LOG_DIR` (if non-empty) |
| 2 | `%ProgramData%\rolap\logs` | `/var/log/rolap` |
| 3 | `%TEMP%` (unprivileged dev run only) | `%TEMP%` / `/tmp` (unprivileged dev run only) |

Reason: a Windows service running as `LocalSystem` has `%TEMP%` =
`C:\Windows\Temp` — not where an administrator looks, and not guaranteed to
survive. The desktop keeps its own resolution (`logging.dir` → `%TEMP%\olap-assist`
or `~/OlapAssistant/logs`) unchanged.

## 3. Log sweep

`sweep_old_logs(dir, prefix, retention_days)` deletes files matching
`{prefix}.<YYYY-MM-DD>` (and `{prefix}.<YYYY-MM-DD>.<n>`) older than
`retention_days`, for whatever prefix was used at init. `app.log.<date>` and
`rolap-server.log.<date>` are swept independently — a server sweep leaves the
desktop's files alone.

## 4. Startup log line

The first line of every run logs `log_dir`, `log_file_prefix` and
`max_size_bytes` (`0` = no cap), so the resolved prefix and rotation policy are
discoverable from the log itself.

## 5. Gates (exact commands)

Run from the repository root on Windows:

```powershell
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-logging
# expect: 19 passed, including init_uses_custom_prefix and
# sweep_removes_old_files_with_custom_prefix

powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 check --workspace --all-targets
# expect: exit 0
```

Live gate (server restarted on `:8081`):
1. Start `rolap-server` without `ROLAP_LOG_DIR`.
2. Confirm `%ProgramData%\rolap\logs\rolap-server.log.<today>` exists and
   contains `"log_file_prefix":"rolap-server.log"`. A developer run without
   write access to `%ProgramData%` falls back to `%TEMP%`; the first log line
   reports which directory was chosen.
3. Confirm the desktop's `app.log.<today>` (in its own directory) still exists
   and is unchanged.
4. Set `ROLAP_LOG_DIR=C:\some\dir`, restart server, confirm
   `C:\some\dir\rolap-server.log.<today>` is used.

## 6. Explicit non-goals

1. Size-based rotation — separate spec (`LOG-SIZE-ROTATION`).
2. Changing the desktop's prefix from `app.log`.
3. Making the server read `OlapAssist.yaml` (it has none).

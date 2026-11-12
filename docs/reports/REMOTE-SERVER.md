# R2/R6 report — remote server deployment: service install, evidence, docs

Branch: `phase3-excel-clickhouse-closeout` · Date: 2026-11-11
Plan: [`plans/archive/REMOTE-SERVER-PLAN.md`](../../plans/archive/REMOTE-SERVER-PLAN.md) P2/P5 ·
Spec: [`plans/archive/REMOTE-SERVER-SPEC.md`](../../plans/archive/REMOTE-SERVER-SPEC.md) §2/§3/§4/§7.5 ·
Decision: [`docs/adr/0013-remote-server-deployment.md`](../adr/0013-remote-server-deployment.md) ·
Operator guide: [`docs/DEPLOYMENT.md`](../DEPLOYMENT.md)

Status: P2 (service installation) complete; P5 (docs + evidence) complete. P4
(connection profiles, keychain, certificate pinning) is the remaining phase.

## Scope (REMOTE-SERVER-PLAN P2)

1. `rolap-server` subcommands: `run` / `check-config` / `init` / `service`. ✅
2. Configuration resolution: CLI flag > `ROLAP_*` > `rolap.toml` > default, with
   `deny_unknown_fields`. ✅
3. `schema` as a config key (not a relative default), so a service can load it. ✅
4. Linux systemd unit, hardened, asserted by a test. ✅
5. Windows SCM dispatcher + installer with recovery flags. ✅
6. Service-safe log directory, and a log API that reads the *same* directory the
   writer uses. ✅ (the second half was a bug — see §4)

## 1. Gates

| Gate | Command | Result |
|---|---|---|
| Rust tests | `scripts/cargo.ps1 test -p rolap-server -p rolap-xmla` | 75 + 4 + 11 + 7 + 18 (server) and 120 (xmla), **0 failed** |
| Clippy | `scripts/cargo.ps1 clippy -p rolap-server -p rolap-xmla --all-targets -- -D warnings -A clippy::question_mark` | exit 0 |
| Acceptance probe | `test-workspace/scripts/remote-server-probe.ps1 -ExpectLogDir … -ExpectSchemaPath …` | **38 passed, 0 failed** |
| Startup refusal | `remote-server-probe.ps1 -CheckRefusal` | **6 passed, 0 failed** |
| Negative control | same probe with a wrong `-ExpectLogDir` | **36 passed, 1 failed** (expected) |
| Windows service | `test-workspace/scripts/windows-service-e2e.ps1` (elevated) | install → running, kill → restart, log, uninstall — see §3 |

`-A clippy::question_mark` is the pre-existing `rolap-ir/src/lower.rs:743`
exception, unchanged by this work.

## 2. The startup refusal (SPEC §2.4)

```
$ rolap-server with ROLAP_BIND=0.0.0.0:18099 and no certificate
Error: refusing to serve cleartext on 0.0.0.0:18099: set ROLAP_TLS_CERT and
ROLAP_TLS_KEY, or bind loopback with ROLAP_BIND=127.0.0.1:8081.

  PASS  exits non-zero
  PASS  names the attempted address
  PASS  names ROLAP_TLS_CERT
  PASS  names ROLAP_TLS_KEY
  PASS  names the loopback alternative
  PASS  does not start listening
```

Six for six. The message names everything an operator needs to act, and the
process does not start listening before deciding.

## 3. Windows service, end to end (SPEC §3.7)

`test-workspace/scripts/windows-service-e2e.ps1`, elevated. Transcript:
`%TEMP%\rolap-service-e2e.log`.

```
=== 1. init ===
data dir: C:\ProgramData\rolap-r2test\data
log dir:  C:\ProgramData\rolap-r2test\logs
config:   C:\ProgramData\rolap-r2test\rolap.toml written
init exit=0

=== 2. check-config ===
check-config exit=0

=== 4. install ===
Service rolap-server state: Running

=== 5. sc.exe query (installed) ===
        BINARY_PATH_NAME   : ...\rolap-server.exe service --config C:\ProgramData\rolap-r2test\rolap.toml
        SERVICE_START_NAME : LocalSystem
        STATE              : 4  RUNNING
        PID                : 11916

=== 6. server/info over the loopback bind ===
info={"api_version":1,"backend":"clickhouse","capabilities":[...8...],"cube_count":1,...}

=== 7. kill the process, measure restart ===
pid before kill=11916
restarted pid=25252 after 5.2s
        STATE              : 4  RUNNING

=== 8. the server log file (SPEC 3.6) ===
{"timestamp":"2026-11-11T14:02:53Z","level":"INFO","fields":{"message":"resolved configuration",
 "bind":"127.0.0.1:18099","tls":"off","cert":"-","db_path":"C:/ProgramData/rolap-r2test/data/rolap.db",
 "log_dir":"C:/ProgramData/rolap-r2test/logs","trust_proxy":false,"credentials":"configured",
 "schema":"F:/MyProjects/ROLAP/schemas/examples/foodmart_cube.yaml"},"target":"config"}

=== 9. stop and uninstall ===
uninstall exit=0
```

What each line proves:

- **5.2 s restart** against SPEC §3.7's 30 s budget. `Stop-Process -Force` is an
  unexpected termination, so the SCM applied the first recovery action
  (`restart/5000`), and the *new* process answers `/server/info` — not just a
  "Running" state on a dead one.
- **`SERVICE_START_NAME: LocalSystem`** and a `binPath` ending in
  `service --config <path>`: a console binary under `sc.exe` fails with error
  1053, so the `service` subcommand being in the path is what makes the
  documented installation true.
- **`log_dir` is the configured directory**, not `C:\Windows\Temp` — the failure
  this line would previously have shown is §4.
- **The resolved-configuration line is the first line of the file**, so "which
  config applied" and "which schema loaded" are answerable before anything else.
- **Uninstall leaves nothing behind**: `sc.exe query` answers 1060 afterwards.

## 4. Two defects the acceptance probes found (and unit tests could not)

Both were found by running the probes against a real process, and both are now
asserted permanently.

### 4.1 The log API read a different directory than the writer

`rolap-server` started with `--log-dir` wrote its lines to that directory while
`GET /logs/app` re-derived the path from the environment
(`logs::server_log_dir()`, which only knows `ROLAP_LOG_DIR`) and answered for
`%ProgramData%\rolap\logs` instead. The manager therefore showed a directory
nobody writes to — the R4 UI was correct, the server was lying to it.

The probe run before the fix: **24 passed, 12 failed**, every failure a
consequence of that one cause:

```
FAIL  at least one log file is listed
FAIL  /logs/app is 200
      status 404: {"error":"no log files yet"}
```

The fix is that the writer and the reader share one resolved path:
`ControlState.log_dir` is threaded from `serve` (the same value
`rolap_logging::init` returned), and both handlers read it. After the fix:
36/36, then 38/38 with the new checks.

To keep it fixed: `remote-server-probe.ps1 -ExpectLogDir` compares the reported
`files.dir` with the directory the server was started with, and
`remote-server-e2e.ps1` re-runs the probe with a deliberately wrong directory
and requires it to fail **that check by name** (a probe that broke for any other
reason would also exit non-zero and look like proof):

```
  FAIL  dir is the directory the server was started with
        expected ...\not-the-real-dir, got ...\logs
36 passed, 1 failed
```

### 4.2 `/server/info` reported the relative schema default

`AppState::new` assumes `default_schema_path()`, a repository-relative path. A
service loads an explicit absolute file from `rolap.toml`, so `/server/info`
named a path the process had never read — and `POST /schema/reload`, which
reloads `app.schema_path()`, would have silently failed with "cannot read
schema". `AppState::with_schema_path` fixes both, and
`-ExpectSchemaPath` pins the reported path to the loaded file.

### 4.3 A rowset test that had never executed

`clippy --all-targets -D warnings` reported
`mdschema_catalogs_rowset_lists_the_catalog` as dead code: it was missing its
`#[tokio::test]` attribute, so it had never run despite looking like coverage of
the rowset Excel lists before it knows a cube. The attribute is restored and the
test passes (rolap-xmla 119 → 120).

## 5. Docs delivered

- [`docs/DEPLOYMENT.md`](../DEPLOYMENT.md) — Linux and Windows service
  installation, the configuration reference table (CLI / env / `rolap.toml` /
  default), TLS and the reverse-proxy option, log locations and rotation,
  upgrades and backup, a troubleshooting table keyed by symptom, and the
  non-goals from SPEC §7.
- [`test-workspace/README.md`](../../test-workspace/README.md) — the probe's
  usage including the two new assertions, and the two e2e wrappers.
- This report carries the live evidence the plan asks for.

## 6. Reproducing this

```powershell
# unit + integration gates
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-server -p rolap-xmla
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 clippy -p rolap-server -p rolap-xmla --all-targets -- -D warnings -A clippy::question_mark

# the throwaway server + probe + negative control + refusal (no cluster needed)
powershell -ExecutionPolicy Bypass -File test-workspace/scripts/remote-server-e2e.ps1

# the Windows service lifecycle (elevated; installs rolap-server, then removes it)
powershell -ExecutionPolicy Bypass -File test-workspace/scripts/windows-service-e2e.ps1
```

`remote-server-e2e.ps1` and `windows-service-e2e.ps1` are new, promoted from the
session's scratch harnesses in `%TEMP%` so the next session does not have to
invent them. Neither needs Docker: ClickHouse is not dialled at startup.

## 7. Known limitations

- The service e2e run requires elevation and a UAC consent; it is deliberately
  not part of `verify.ps1`.
- The TLS path was verified earlier in the workstream (32/32 over HTTPS with
  `--cacert`); this session's probe runs are HTTP-only, because the two new
  assertions are about paths rather than transport.
- Linux/systemd was verified by unit assertions on the packaged file
  (`ExecStart`, `ExecStartPre`, `ReadWritePaths`), not by an actual systemd run
  — this machine is Windows.
- `verify.ps1` itself was running concurrently on this host during part of the
  session; the numbers above come from dedicated runs of each gate.

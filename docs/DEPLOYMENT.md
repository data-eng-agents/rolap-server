# Deployment: installing `rolap-server` as a service

Two binaries are deployed separately (ADR-0013):

| Thing | Where it runs | Installed by |
|---|---|---|
| `rolap-server` | a server OS, as a service | this document |
| ROLAP Manager (`rolap-desktop`) | analyst desktops | the usual desktop installer |

The **data plane** is Excel and Power BI, which speak XMLA/SOAP over HTTP with
HTTP Basic credentials. Nothing here changes that: no new required header, no
login redirect, no second port. Everything this document adds is either a
startup policy (bind/TLS), a lifecycle file (systemd unit, Windows service) or a
place for configuration to live.

- Spec: [`plans/archive/REMOTE-SERVER-SPEC.md`](../plans/archive/REMOTE-SERVER-SPEC.md) §3
- Plan: [`plans/archive/REMOTE-SERVER-PLAN.md`](../plans/archive/REMOTE-SERVER-PLAN.md) P2
- Decision: [`docs/adr/0013-remote-server-deployment.md`](adr/0013-remote-server-deployment.md)

---

## 1. Before you start: the three settings people get wrong

1. **The bind address.** `127.0.0.1:8081` is the default and the only address
   that may serve cleartext. Anything else requires a certificate
   (`tls_cert` + `tls_key`), and the server refuses to start without one. A
   reverse proxy on the same host is the supported way to terminate TLS for a
   loopback bind; `trust_proxy = true` only changes the refusal message.
2. **The schema path.** It must be **absolute**. A Windows service starts in
   `C:\Windows\System32` and a systemd unit in its `WorkingDirectory=`, so the
   repository-relative default (`schemas/examples/foodmart_cube.yaml`) is not
   found and the process exits immediately. `check-config` reports this.
3. **The credentials.** They are never in `rolap.toml`. They go in the service
   environment: `EnvironmentFile=` on Linux, the service's own `Environment`
   registry value on Windows. Without both `ROLAP_USERNAME` and `ROLAP_PASSWORD`
   the server starts **disabled** and answers `503` on every route.

`rolap-server check-config` checks all of these without opening a listener. Run
it before every install or upgrade:

```console
$ rolap-server check-config --config /etc/rolap/rolap.toml
config: /etc/rolap/rolap.toml
bind: 0.0.0.0:8443 (tls on)
database: /var/lib/rolap/rolap.db
log dir: /var/log/rolap
schema:  /etc/rolap/schema.yaml
OK: this configuration would start          # exit 0

$ rolap-server check-config --config /etc/rolap/rolap.toml --bind 0.0.0.0:8081
- bind policy: refusing to serve cleartext on 0.0.0.0:8081: set ROLAP_TLS_CERT
  and ROLAP_TLS_KEY, or bind loopback with ROLAP_BIND=127.0.0.1:8081.
1 problem(s): the server would refuse to start     # exit 2
```

Exit code `2` means "the configuration is wrong" and `1` means "the checker
itself failed"; the systemd unit uses `ExecStartPre=` so a bad config never
becomes a crash-looping service. Missing credentials are a **warning** on
`check-config` and exit `0`: a disabled server is a legitimate state, and the
manager's Logs page is how you find out it is answering 503.

## 2. Configuration reference

Resolution order, highest first. A value that is set but empty counts as unset,
so a unit that substitutes an empty variable falls through instead of failing.

| CLI flag | Environment | `rolap.toml` key | Default |
|---|---|---|---|
| `--bind` | `ROLAP_BIND` | `bind` | `127.0.0.1:8081` |
| `--port` | `ROLAP_SERVER_PORT` | `port` | (unset; always binds loopback) |
| `--tls-cert` | `ROLAP_TLS_CERT` | `tls_cert` | none |
| `--tls-key` | `ROLAP_TLS_KEY` | `tls_key` | none |
| `--trust-proxy` | `ROLAP_TRUST_PROXY=1` | `trust_proxy` | `false` |
| `--db-path` | `ROLAP_DB_PATH` | `db_path` | `rolap.db` in the working directory |
| `--log-dir` | `ROLAP_LOG_DIR` | `log_dir` | `/var/log/rolap`, `%ProgramData%\rolap\logs` |
| `--schema` | `ROLAP_SCHEMA` | `schema` | `schemas/examples/foodmart_cube.yaml` (**not** usable by a service) |

Keys the server reads but that are **not** in `rolap.toml`, because they are
secrets or per-host connection data - put them in the service environment:

| Variable | Meaning |
|---|---|
| `ROLAP_USERNAME`, `ROLAP_PASSWORD` | HTTP Basic credentials for `/xmla` and the control plane. Both required, or every route is 503. |
| `ROLAP_CLICKHOUSE_ENDPOINT` | `host:port` of the native endpoint. **Use `127.0.0.1`, never `localhost`** on Windows: `localhost` resolves to `::1` first and the native driver fails with `os error 10060` (ADR-0010). |
| `ROLAP_CLICKHOUSE_USER`, `ROLAP_CLICKHOUSE_PASSWORD`, `ROLAP_CLICKHOUSE_DATABASE` | Analytics database and its credentials. |
| `ROLAP_MAX_EXECUTION_SECS`, `ROLAP_MAX_CROSSJOIN_CARDINALITY` | Governor limits; invalid values warn and fall back. |

`rolap.toml` is parsed with `deny_unknown_fields`: a misspelled key is a startup
error naming the file and the key, not a silently ignored line.

The config file is never rewritten by the server and never contains a
credential, so it is safe to copy into a ticket.

## 3. Linux (systemd)

```bash
# 1. Service account and directories.
useradd --system --home /var/lib/rolap --shell /usr/sbin/nologin rolap
install -d -o rolap -g rolap /var/lib/rolap /var/log/rolap /etc/rolap

# 2. Binary and configuration.
install -m 0755 rolap-server /usr/local/bin/
install -m 0644 packaging/rolap.toml.example /etc/rolap/rolap.toml   # then edit
install -m 0644 packaging/rolap-server.service /etc/systemd/system/

# 3. The semantic model, at the absolute path the config names.
install -m 0640 -o rolap -g rolap foodmart_cube.yaml /etc/rolap/schema.yaml

# 4. The service environment. chmod 0600: it holds two credentials.
cat > /etc/rolap/rolap.env <<'EOF'
ROLAP_USERNAME=studio
ROLAP_PASSWORD=change-me
ROLAP_CLICKHOUSE_ENDPOINT=127.0.0.1:9000
EOF
chown rolap:rolap /etc/rolap/rolap.env && chmod 0600 /etc/rolap/rolap.env

# 5. Prove it, then start it. `check-config` reads the *process* environment,
#    not the unit's EnvironmentFile, so a by-hand run warns that the
#    credentials are missing even when rolap.env is perfect. That warning is
#    expected here (the unit supplies them at start). To see the check with them
#    in place, load the file first - `--preserve-env` passes them as environment,
#    so no password appears in `ps`:
set -a; . /etc/rolap/rolap.env; set +a
sudo -u rolap --preserve-env=ROLAP_USERNAME,ROLAP_PASSWORD \
    /usr/local/bin/rolap-server check-config --config /etc/rolap/rolap.toml
systemctl daemon-reload
systemctl enable --now rolap-server
systemctl status rolap-server --no-pager
journalctl -u rolap-server -n 20 --no-pager
```

Alternatively let the binary create the scaffold:

```bash
rolap-server init --data-dir /var/lib/rolap --log-dir /var/log/rolap \
    --config /etc/rolap/rolap.toml --schema /etc/rolap/schema.yaml \
    --bind 127.0.0.1:8081
```

`init` creates the directories, writes a commented config **only if none
exists** (it never overwrites a binding decision), writes no credential, and
prints the commands for this OS.

The unit (`packaging/rolap-server.service`) is deliberately boring and hard to
misconfigure: `User=rolap`, `ProtectSystem=strict`, `PrivateTmp=true`,
`ReadWritePaths=/var/lib/rolap /var/log/rolap`, `Restart=on-failure`,
`TimeoutStopSec=30s`, and `ExecStartPre=... check-config`. Those directives are
asserted by `rolap-server`'s own test suite, because a wrong unit file is
invisible until the server is down. The server drains in-flight requests for up
to 10 s on `SIGTERM`, so `systemctl restart` does not cut an Excel refresh in
half.

## 4. Windows (Service Control Manager)

`sc.exe create` on a console binary does not work. The SCM expects the process
to call `StartServiceCtrlDispatcherW` and report its own state; a plain console
binary answers **error 1053** ("did not respond in a timely fashion") and is
marked failed. That is what the `service` subcommand is: the same server, same
startup path, entered through the SCM's dispatcher.

```powershell
# 0. Elevated PowerShell, from the repository root.

# 1. Directories + a commented config. Schema must be absolute.
.\target\release\rolap-server.exe init `
    --data-dir   "$env:ProgramData\rolap\data" `
    --log-dir    "$env:ProgramData\rolap\logs" `
    --config     "$env:ProgramData\rolap\rolap.toml" `
    --schema     "$env:ProgramData\rolap\schema.yaml" `
    --bind       "0.0.0.0:8443"

# 2. The semantic model, at the path step 1 wrote.
Copy-Item schemas\examples\foodmart_cube.yaml "$env:ProgramData\rolap\schema.yaml"

# 3. The service environment. Readable by administrators and SYSTEM only once
#    it is in the registry; ACL this file before it holds a real password.
@'
ROLAP_USERNAME=studio
ROLAP_PASSWORD=change-me
ROLAP_CLICKHOUSE_ENDPOINT=127.0.0.1:9000
'@ | Set-Content "$env:ProgramData\rolap\rolap.env" -Encoding ascii

# 4. Prove it, then install.
.\target\release\rolap-server.exe check-config --config "$env:ProgramData\rolap\rolap.toml"
.\packaging\install-windows-service.ps1 -Config "$env:ProgramData\rolap\rolap.toml" `
    -EnvPath "$env:ProgramData\rolap\rolap.env" `
    -BinaryPath .\target\release\rolap-server.exe
```

The installer runs `check-config` first, then:

```powershell
sc.exe create rolap-server binPath= '"<exe>" service --config "<config>"' start= auto
sc.exe description rolap-server 'ROLAP XMLA server for Excel and Power BI (HTTP Basic on /xmla).'
sc.exe failure rolap-server reset= 86400 actions= restart/5000/restart/5000/restart/30000
sc.exe start rolap-server
```

The quotes around `binPath=` matter: `sc.exe` takes the value verbatim, and
unquoted spaces in the exe path are read as more arguments to `sc.exe` itself.
The recovery actions restart the service 5 s after the first two failures and
30 s after the third, and reset the failure counter after a day of clean running.

The `Environment` value written by `-EnvPath` is a `REG_MULTI_SZ` under
`HKLM\SYSTEM\CurrentControlSet\Services\rolap-server`, passed to the process by
`services.exe`. Any `ROLAP_*` key is accepted; anything else is rejected so a
stray `PATH=` cannot be introduced by accident. `-CredentialsPath` still works as
an older name for `-EnvPath`.

Operate it with the normal tools:

```powershell
sc.exe queryex rolap-server        # state + PID
Restart-Service rolap-server
Stop-Service rolap-server
.\packaging\install-windows-service.ps1 -Uninstall    # stop + delete
```

### Verified: service lifecycle and restart-on-failure

Measured on 2026-11-11 (Windows 11 26100, debug build, loopback bind on :18099),
with the transcript kept in [`docs/reports/REMOTE-SERVER.md`](reports/REMOTE-SERVER.md):

```
STATE              : 4  RUNNING
SERVICE_START_NAME : LocalSystem
BINARY_PATH_NAME   : ...\rolap-server.exe service --config C:\ProgramData\rolap-r2test\rolap.toml

info={"api_version":1,"backend":"clickhouse","capabilities":[...8...],"version":"0.1.0"}

pid before kill=11916
restarted pid=25252 after 5.2s          # SPEC 3.7 asks for < 30 s
info after restart={...,"uptime":"3s"}  # the restarted process answers, not just "Running"
```

Killing the process with `Stop-Process -Force` is an unexpected termination, so
the SCM applied the first recovery action. `rolap-server.log.2026-11-11` was
written in the configured `log_dir` - not `C:\Windows\Temp`, and never
`app.log` - containing the resolved-configuration line:

```json
{"target":"config","fields":{"message":"resolved configuration","bind":"127.0.0.1:18099",
 "tls":"off","cert":"-","db_path":".../data/rolap.db","log_dir":".../logs",
 "trust_proxy":false,"credentials":"configured","schema":".../foodmart_cube.yaml"}}
```

## 5. TLS and the reverse-proxy option

Serve HTTPS directly when the server has a certificate:

```toml
bind = "0.0.0.0:8443"
tls_cert = "/etc/rolap/tls/server.crt"
tls_key  = "/etc/rolap/tls/server.key"
```

`bind_policy` allows exactly four of the five combinations in SPEC §2.3 and
refuses the rest with one message naming the address, both variables and the
loopback alternative. Both or neither: half a pair fails startup.

ALPN advertises **HTTP/1.1 only**. Excel/MSOLAP and Power BI connect over
HTTP/1.1, and restricting ALPN means a client cannot negotiate h2 and then find
a code path nothing in this repository has exercised.

For a proxy on the same host, keep the bind loopback and terminate TLS in the
proxy:

```toml
bind = "127.0.0.1:8081"
trust_proxy = true
```

`ROLAP_TRUST_PROXY=1` / `trust_proxy = true` is **not** an escape hatch: a
non-loopback bind still requires a certificate, whatever the flag says.

For a development certificate with the SANs a client actually verifies, use
`scripts/gen-dev-cert.ps1`; a deployment uses a CA the clients already trust.

### Where the certificate comes from

| Situation | What to put in `tls_cert` / `tls_key` | Client setup |
|---|---|---|
| (a) Corporate CA | The leaf cert **and** the issuing chain, concatenated | Nothing on domain-joined machines: the root is already in the trust store |
| (b) Public CA (Let's Encrypt, DigiCert, …) | The leaf cert and its chain; renew before expiry | Nothing - the client trusts it already |
| (c) Reverse proxy | The proxy's certificate; the server binds loopback with no cert | Whatever the proxy's CA is |
| (d) Self-signed, **staging only** | A self-signed pair made for the host's real name | Import the cert into the client's *Trusted Root Certification Authorities*, or pin it in ROLAP Manager |

A certificate whose SAN does not include the name the client types is the most
common cause of "TLS handshake ok, then Excel says it cannot connect": the
certificate must carry the exact host name (`rolap.corp.example`), not just the
IP.

For (d), trust it on one client rather than on the whole estate:

```powershell
# Import the certificate into the current user's root store, scoped to one
# machine. Check it landed:
Import-Certificate -FilePath .\cert.pem -CertStoreLocation Cert:\CurrentUser\Root
Get-ChildItem Cert:\CurrentUser\Root | Where-Object Subject -like '*rolap*'
```

Domain-wide trust belongs to the corporate CA (a), not to a self-signed file.

## 6. Clients, firewall, and monitoring

### What Excel and Power BI connect to

The data plane is unchanged by everything above: XMLA/SOAP over HTTP with HTTP
Basic credentials, no new header, no login redirect (SPEC §2.8).

| Client | Connection string |
|---|---|
| Excel / MSOLAP | `Data Source=https://rolap.corp.example:8443/xmla` |
| Power BI Desktop (XMLA) | `Server: https://rolap.corp.example:8443` |
| ROLAP Manager (Logs page) | `https://rolap.corp.example:8443` |

The `https://` scheme is required whenever TLS is on - a `http://` string against
a TLS port fails during the handshake, before any credentials are sent. Excel
accepts `http://` only against the loopback cleartext bind, which is the
development path.

Credentials are HTTP Basic and are sent on every request; over `http://` they are
readable by anyone on the path, which is what the bind policy refuses to allow
off loopback.

### Firewall

Only one port needs opening to clients, and it is the port the config names:

| Direction | Port | Why |
|---|---|---|
| Client → server | `bind` port (e.g. `8443`) | XMLA `/xmla` **and** the control plane (`/server/info`, `/logs/app`, `/schema/*`, `/logs/queries`) share this port |
| Manager → server | same port | The Logs page reads over the same authenticated control plane - no second port, no file share, no shell |
| Server → ClickHouse | `9000` (native), `8123` (HTTP) | Egress only; never expose these to clients |

There is deliberately **no** second admin port: SPEC §7 lists it as a non-goal,
and one port means one rule to review. `GET /healthz` is on the same port and
answers `ok` without authentication, so a load balancer or uptime check needs no
secret.

### Monitoring

`GET /healthz` returns `200 ok` and is unauthenticated - it says the process is
up and serving, nothing more. Use it for liveness.

For readiness and "is it actually usable", prefer the authenticated
`GET /server/info`: it returns `api_version`, the `capabilities` list and the
`version`, so an uptime check can also assert that the server speaks a version
the manager understands. A `503` from `/server/info` means the server is
**disabled** - credentials not set - which is the single most common "it is
running but nothing works" state and is covered in §9.

Both are cheap enough to poll every 30 s; neither touches ClickHouse.

## 7. Logs

`rolap-server` writes `rolap-server.log.<YYYY-MM-DD>` (JSON lines) and never
`app.log`, which is the desktop's file. The directory is resolved in this order:

1. `log_dir` in the config, or `--log-dir`, or `ROLAP_LOG_DIR`
2. `%ProgramData%\rolap\logs` (Windows) / `/var/log/rolap` (Linux)
3. `%TEMP%` - unprivileged development fallback only; a Windows service has
   `%TEMP%` = `C:\Windows\Temp`, which is why it is last and never used when
   `%ProgramData%` is writable

Rotation is daily, with an opt-in 100 MB per-day cap that rolls the active day to
`rolap-server.log.<date>.1`, `.2`, and so on. Retention is 30 days, swept at
startup by `rolap_logging::sweep_old_logs`, which only ever touches its own
prefix - a server sweep cannot delete desktop logs.

**These are the logs the manager shows.** The Logs page reads them over the
authenticated control plane (`GET /logs/app/files`, `GET /logs/app`), never over
a shared filesystem and never by running a shell command on the server, so it
works across a firewall. If the server's `capabilities` lack `logs.app`, the
manager hides that source and says why instead of showing an empty table.

## 8. Upgrades, backup, and moving the data

- **Upgrade**: replace the binary, run `check-config`, restart the service.
  `rolap.toml` is never rewritten by the server, so an upgrade cannot silently
  change your bind policy.
- **Backup**: `rolap.db` (the embedded Turso file holding the query log and
  metadata) plus `rolap.toml` and `schema.yaml`. Stop the service first, or copy
  the file between checkpoints; `rolap.db-journal`/`-wal` siblings are part of
  the same snapshot.
- **Move the data directory**: stop the service, move the tree, update `db_path`
  and `log_dir`, run `check-config`, start. On Linux also update
  `ReadWritePaths=`, or `ProtectSystem=strict` will refuse the new location - the
  unit's directories are asserted by a test, so a change is deliberate.
- **Schema reload without a restart**: `POST /schema/reload` (capability
  `schema.reload`) reloads the file `schema` names; an invalid schema is
  rejected before it replaces the live model.

## 9. Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| Every route answers `503` | `ROLAP_USERNAME`/`ROLAP_PASSWORD` not both set. The log says `server disabled: ...` | Put them in the service environment and restart |
| `sc.exe start` -> error **1053** | The binary was registered without the `service` subcommand, so nothing calls `StartServiceCtrlDispatcherW` | `binPath` must end in `service --config <path>`; re-run the installer |
| `sc.exe start` -> error **1060** | No service with that name (install never ran, or a parse error in the installer) | `sc.exe query rolap-server`; re-run the installer and read its output |
| Service starts, then stops within a second | `schema` missing or relative - the log's first line names the path | Make `schema` absolute; run `check-config` |
| Service "runs" but Excel shows no members and empty cells | `ROLAP_CLICKHOUSE_ENDPOINT` left at `localhost`, resolving to `::1` (ADR-0010) | Set it to `127.0.0.1:9000` in the service environment |
| `MSOLAP` retries hundreds of times per second, then Excel hangs | Wrong cached Basic credentials; MSOLAP retries in a tight loop | Clear the `host:port` entry in Windows Credential Manager and Power Query's data-source permissions, then re-enter |
| Manager can connect but the server log source is missing | The server reports no `logs.app` capability (older server), or is unreachable | Check `/server/info`; an old server hides the source with a note, an unreachable one shows Retry |
| `systemctl start` fails with a permission error on a path | `ProtectSystem=strict` and the path is not in `ReadWritePaths=` | Add the directory to the unit, or point `db_path`/`log_dir` at the documented ones |

The server's own log is the first thing to read for all of these: it opens with
the resolved configuration, so "which config applied" and "which schema loaded"
are answered before you look for anything else.

## 10. Non-goals (SPEC §7)

No gRPC/Arrow Flight, no OIDC/JWT/mTLS enrollment (MSOLAP sends HTTP Basic and
nothing else), no second admin port, no WebSocket/SSE log tailing, and no reading
server logs over a shared filesystem or a remote shell. The manager reaches the
server's logs over the same authenticated HTTP control plane as everything else.

# Remote server deployment — Spec (acceptance)

**Version:** 1.0 (2026-11-10)
**Applies to:** `crates/rolap-server`, `crates/rolap-logging`,
`crates/rolap-desktop`, `packaging/`.
**Normative companion:** [`REMOTE-SERVER-PLAN.md`](REMOTE-SERVER-PLAN.md);
decision record [`docs/adr/0013-remote-server-deployment.md`](../docs/adr/0013-remote-server-deployment.md).

A phase is done when every criterion for it holds **and** the gates in §8 are
green. Criteria are written so a reviewer can check them by running a command or
looking at one screen, not by reading the implementation.

---

## 1. Version and capability contract

1. `GET /server/info` returns, in addition to today's fields:

```json
{
  "version": "0.1.0",
  "api_version": 1,
  "capabilities": [
    "server.info", "xmla.discover", "xmla.execute",
    "schema.validate", "schema.reload", "schema.list",
    "logs.queries", "logs.app"
  ],
  "backend": "clickhouse",
  "uptime": "1234s",
  "schema_path": "…",
  "cube_count": 3
}
```

2. `api_version` is an integer and only ever increases. It is **not** the crate
   version; the two change independently and neither is parsed from the other.
3. `capabilities` is a JSON array of strings from a single `CAPABILITIES`
   constant in `rolap-server`. No capability is advertised that has no route
   behind it, and no route exists that is not advertised.
4. A client that receives a response **without** these fields treats the server
   as `api_version: 0`, `capabilities: []`. Missing fields are an old server, not
   a malformed response, and must never surface as an error dialog.
5. The manager refuses to run only when `api_version` is below its documented
   minimum; otherwise it renders everything the capability list allows and
   disables the rest with a reason.

### 1.1 What each capability gates

| Capability | UI element when **present** | Behaviour when **absent** |
|---|---|---|
| `server.info` | Status bar: version, api version, profile name | Always attempted; absence means an incompatible server, shown as one banner |
| `schema.list` | Schema page, schema picker in Query | Picker shows "server does not list schemas"; the query console still works |
| `schema.validate` | Validate button in Schema Studio | Button disabled, tooltip "server `<version>` cannot validate schemas" |
| `schema.reload` | Reload button | Disabled with the same style of reason |
| `xmla.execute` | Query console Run, Excel-style MDX | Error on run only — never a disabled app |
| `xmla.discover` | Explorer metadata tree | Explorer shows an empty state explaining the server cannot enumerate metadata |
| `logs.queries` | Logs → Queries tab | **Server** source absent from the tab's source list; local source unaffected |
| `logs.app` | Logs → Application tab, **server source** | **Server** source absent; local source unaffected (§5) |

6. Every capability in the table above has a test in `rolap-server` asserting it
   is advertised, and a desktop fixture asserting the UI state when it is absent.

## 2. Bind policy and TLS

1. `ROLAP_BIND` selects the listen address. Default `127.0.0.1:8081`. The
   previous default (`0.0.0.0`) is gone: a loopback default cannot accidentally
   expose an unauthenticated-by-accident install.
2. `ROLAP_TLS_CERT` and `ROLAP_TLS_KEY` are PEM paths. Setting one without the
   other is a startup error naming both variables.
3. Policy matrix — **startup fails** (non-zero exit, one actionable message) for
   the last two rows:

| Bind address | TLS config | Start |
|---|---|---|
| loopback (`127.0.0.1`, `::1`) | none | plain HTTP |
| loopback | cert + key | HTTPS |
| non-loopback | cert + key | HTTPS |
| non-loopback | none | **refused** |
| any | exactly one of cert/key | **refused** |

4. The refusal message contains all three of: the attempted address, the
   environment variable names to set, and the loopback alternative. A message
   that only says "TLS required" does not satisfy this criterion.
5. `ROLAP_TRUST_PROXY=1` permits plaintext **only when the bind is loopback**; it
   exists for a reverse proxy on the same host. It does not permit
   `0.0.0.0` + plaintext under any value.
6. The startup `config` log line records `bind`, `tls` (`on`/`off`), and the
   certificate path when set. The key path may be recorded; **the key contents
   never appear in any log line or error**, and a failing TLS load reports the
   path plus the rustls error, not the PEM.
7. With HTTPS configured, a plain HTTP request to the bound port does not
   receive a response body from the application; a request to the HTTPS endpoint
   with `curl --cacert <cert>` returns the same `/server/info` JSON as §1.
8. Excel/Power BI compatibility is unchanged: Basic auth on `/xmla`, no new
   required header, no redirect to a login page. A connection string with
   `https://` and a CA the client trusts works; this is verified by
   `test-workspace/scripts/excel-pivot-e2e.ps1` pointed at the TLS port.

## 3. Service installation

1. `rolap-server` accepts `init`, `check-config` and `run`. A bare invocation
   (no subcommand) behaves as `run`, so existing scripts are unaffected.
2. `rolap-server init` creates the data and log directories, writes a commented
   config only when none exists, and prints the service command for the current
   OS. It never overwrites an existing config and never writes a credential.
3. `rolap-server check-config` exits `0` when the config, bind policy and
   certificate/key are all valid, and `2` otherwise with one line per problem. It
   must not open a listener.
4. `packaging/rolap-server.service` exists and contains
   `User=rolap`, `NoNewPrivileges=true`, `ProtectSystem=strict`, `PrivateTmp=true`,
   `ReadWritePaths=` for the data and log directories, and an `ExecStart` that
   names the config file explicitly. A test asserts these directives are present
   (a bad unit file is invisible until the server is down).
5. Windows: `docs/DEPLOYMENT.md` documents `sc.exe create` with recovery flags
   that restart on failure. If the `windows-service` crate is used, it is behind
   a feature flag and the `sc.exe` path remains documented and tested manually.
6. Log location follows `ROLAP_LOG_DIR` → `%ProgramData%\rolap\logs` /
   `/var/log/rolap` → `%TEMP%` (dev fallback only). A service run writes
   `rolap-server.log.<date>` in the data/log directory, **never** `app.log`, and
   never in `C:\Windows\Temp` when `%ProgramData%` is writable.
7. Restart on failure: after killing the process, the service is running again
   within 30 seconds without operator action (checked manually on one OS, with
   the output pasted into `docs/reports/REMOTE-SERVER.md`).

## 4. Remote application logs — endpoint

**This is the requirement that the manager must display the server's logs, not
only its own.** Two endpoints, both gated by Basic auth like every other route.

1. `GET /logs/app/files` returns the log files this server owns:

```json
{ "dir": "/var/log/rolap", "prefix": "rolap-server.log",
  "files": [ { "name": "rolap-server.log.2026-11-10", "size": 1048576,
               "modified": "2026-11-10T13:07:58Z" } ] }
```

Newest first, only files matching `{prefix}.{YYYY-MM-DD}` or
`{prefix}.{YYYY-MM-DD}.{n}` — rolled files included, so a size-rotated day is
fully readable.

2. `GET /logs/app?file=<name>&level=<LEVEL>[,<LEVEL>…]&search=<text>&since=<RFC3339>&page=<n>&page_size=<n>`
   returns the same envelope shape as `/logs/queries`:

```json
{ "items": [ { "ts": "2026-11-10T13:07:58.964Z", "level": "INFO",
               "target": "logging", "message": "centralized logging initialised",
               "fields": { "log_dir": "…", "log_file_prefix": "rolap-server.log" },
               "raw": "{…the original JSON line…}" } ],
  "total": 4123, "page": 1, "page_size": 200,
  "file": "rolap-server.log.2026-11-10", "truncated": false }
```

3. Path handling is non-escapable by construction, and each of these is a test:
   - `file=../../etc/passwd` → `400`, no filesystem access attempted.
   - `file=C:\Windows\win.ini` → `400`.
   - `file=app.log.2026-11-10` (a file of another binary's prefix) → `400`.
   - a name matching the prefix family but absent on disk → `404`.
   - `file` with a query separator (`%00`, `%2F`) → `400`.
4. `page_size` default `200`, cap `500`; `page` cap `10_000`; a single request
   reads at most one file; `truncated: true` when `search`/`total` exceeds the
   scan budget, so a huge file degrades into a paged view rather than a timeout.
   `level` accepts one name or a comma-separated set (`level=ERROR,WARN`),
   case-insensitive, duplicates collapsed; an empty or unknown member is a
   `400` naming it. A set exists so the manager's "errors and warnings" view is
   **one** request whose `total` and page boundaries describe one filter.
5. Lines that are not valid JSON (a panic message, a partial write at roll time)
   are returned with `level: "RAW"` and the raw text in `message`, never dropped.
6. Ordering is newest first, stable across pages (a line's position does not
   change between page 1 and page 2 of the same request set).
7. Credentials are sent only in the `Authorization` header. **No credential,
   token, or password ever appears in a query string or in a URL** the desktop
   builds; a test asserts the generated request URL contains no `password=`,
   `token=` or `secret=`.

## 5. Remote application logs — in the manager

1. The Logs page has a **source selector** with at least: `This machine` and one
   entry per configured remote profile that advertises `logs.app`. The active
   source is visible in the page header, not only in a dropdown value. Until R5
   adds `server.profiles[]`, the one configured server contributes a single entry
   labelled `<host>:<port>` from its URL.
2. Selecting a remote source lists that server's files (§4.1), newest first, and
   selecting a file renders its lines in the existing table (level, timestamp,
   target, message, expandable raw JSON). No new table component is written; the
   local and remote views share it.
3. Rows from a server carry a visible tag with the **profile name** (today: the
   `<host>:<port>` label), so a screenshot identifies where the line came from.
4. Level filter, search, and paging are applied **server-side** for a remote
   source (the desktop does not download the file). Switching source resets the
   page to 1 and keeps the level filter.
5. When the server lacks `logs.app`: the remote source is **absent** from the
   selector and one inline note explains why ("server 0.1.0 does not provide
   application logs"). The local source is fully functional. No error dialog.
6. When the request fails (server down, 401, timeout): the table shows an inline
   error with a Retry control and the HTTP status; it never renders an empty
   table that looks like "no logs".
7. Reload is manual by default, with an optional **Live** toggle that re-reads
   the visible page every 1.5 s. Live is a *poll* over the same authenticated
   command, stops while the page is hidden and stops when the toggle is off;
   push streaming (WebSocket/SSE tail) remains an explicit non-goal (§7.5).
   Each poll re-scans the server's tail window, so the page size stays small
   (`page_size` ≤ 500) and a byte-offset cursor is future work, not a promise.
8. Query logs are unaffected: the Queries tab keeps `/logs/queries` and, for a
   remote source, reads it from the same server profile, so both tabs agree about
   which server they are describing.
9. The manager **never** reads server logs through a shared filesystem (UNC/SMB)
   or by running a shell command. Remote logs are HTTP only; a journey test
   asserts no filesystem command is issued for a remote source.

## 6. Connection profiles, trust, credentials

1. `OlapAssist.yaml` supports multiple `server.profiles[]` with a named active
   profile. An existing single-server config loads as one profile named
   `default`, preserving URL, username and password.
2. With the keychain available, the password is stored in the OS keychain and
   the YAML holds only `credential_ref`. A test asserts the saved file contains
   no credential under a keychain-enabled path.
3. Keychain unavailable → the Settings page shows a visible warning and requires
   an explicit choice before writing a secret to the file; the profile then
   carries a badge. There is no silent fallback.
4. Certificate trust: the system store by default. The pin flow displays the
   server leaf certificate's SHA-256 fingerprint (uppercase, colon-separated —
   the same string `openssl x509 -noout -fingerprint -sha256` prints) for
   out-of-band confirmation, re-reads it when the user confirms, stores it per
   profile, and on a changed fingerprint blocks the connection with both values
   shown. It never re-pins automatically.
   - A pin is an **additional** check, never a replacement for the system
     trust store: an untrusted certificate stays untrusted even when it matches
     the pin (ADR-0015).
   - A pin on an `http://` profile is refused (`tls.pin_not_applicable`), not
     ignored; the Settings page says pinning needs `https://` instead of
     offering a button that can only fail.
   - The verdict is cached per profile/URL/pin for the session, so the Live log
     poll does not open a TLS handshake per request; changing or clearing the
     pin re-checks.
   - `presented_fingerprint_reads_the_leaf_of_a_real_handshake` covers the
     rustls path against a generated certificate on loopback — the one property
     a closure-based unit test cannot prove.
5. On connect, the status bar shows `server <version> · api <n> · <profile>`; a
   below-minimum `api_version` shows one banner and leaves read-only pages usable.

### 6a. Faults carry a remediation (every user-visible failure)

The rule: **no failure reaches the user as a bare sentence.** Every command that
can fail because of something the user can change returns a `Fault` whose
`Display` is `message` + `How to fix: remediation`, and whose log line carries
`code`, `message`, `remediation` and (log-only) `detail`.

6. The log entry and the toast cannot disagree: `Fault::log_and_render` writes
   the entry *and* returns the rendered string, so one function produces both.
   A test asserts the returned text equals `Display`.
7. `detail` (OS error, status code, path) never appears in the rendered message.
   A test asserts a fault built with `os error 10061` does not contain `10061`.
8. Codes are stable, namespaced and unique (`keychain.unavailable`,
   `server.auth_rejected`, `tls.pin_mismatch`, …). A test asserts every catalogue
   entry has a dot and no duplicates.
9. Every catalogue entry's remediation is non-empty and at least a sentence —
   "check your settings" is a reworded panic, "unlock your keyring, or choose
   'Store in config file' and the profile will be badged" is a next step.
10. These paths produce catalogued faults, verified by test or by probe:
    `config.load`/`config.save`, keychain read/write/delete, credential
    resolution, control-plane 401/403 (`server.auth_rejected`), 503
    (`server.disabled`), other statuses (`server.error`), connection failure
    (`server.unreachable`), unparseable body (`server.malformed_response`), TLS
    (`tls.invalid`), handshake failure (`tls.handshake_failed`), pin mismatch
    (`tls.pin_mismatch`), pin on a plaintext URL (`tls.pin_not_applicable`), a
    malformed fingerprint (`tls.pin_invalid`), a certificate that changes during
    confirmation (`tls.pin_changed_while_confirming`), API too old
    (`server.api_too_old`).


## 7. Explicit non-goals

1. gRPC/`tonic`/protobuf, and any shared generated-contract crate.
2. Arrow Flight or any second result wire format.
3. OIDC/JWT, SSO, RBAC, mTLS enrollment, certificate revocation lists.
4. A separate admin port (admin and data stay on one listener).
5. WebSocket/SSE log tailing; log shipping into ClickHouse; multi-tenant
   partitioning.
6. Reading server logs over a shared filesystem or via remote shell.

## 8. Gates (exact commands)

From the repository root on Windows:

```powershell
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-logging
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-server
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 check --workspace --all-targets
# expect: exit 0 for all three
```

Frontend, from `crates/rolap-desktop/apps/desktop`:

```powershell
npm run typecheck
npm test
npx vite build --outDir dist-e2e
# then, with `vite preview --outDir dist-e2e --port 1421 --host 127.0.0.1` running:
npx playwright test --config playwright.no-webserver.config.ts
```

Live gates, recorded in `docs/reports/REMOTE-SERVER.md`:

1. **Loopback, no TLS**: `ROLAP_BIND=127.0.0.1:8081` starts; `/server/info`
   shows `api_version` and the capability list.
2. **Refusal**: `ROLAP_BIND=0.0.0.0:8081` with no cert exits non-zero; the
   message names `ROLAP_TLS_CERT`, `ROLAP_TLS_KEY` and the loopback alternative.
3. **TLS**: with a generated cert, `curl --cacert cert.pem https://host:8081/server/info`
   returns JSON; the same URL over `http://` does not serve the application.
4. **Remote logs**: from a second machine, `GET /logs/app/files` lists
   `rolap-server.log.*`; `GET /logs/app?file=…` returns lines; `file=../x` returns
   `400`.
5. **Manager shows server logs**: on a desktop pointing at the remote profile,
   Logs → Application → source `<profile>` renders the server's lines with the
   profile tag; switching to `This machine` shows the local `app.log` and the
   header changes.
6. **Degradation**: point the manager at a server built before this change
   (capabilities absent) → the remote source is absent, one note explains it, and
   the local source still works.
7. **Service**: after `systemctl disable --now` / re-enable (or `sc.exe` stop),
   the server restarts within 30 s and resumes writing `rolap-server.log.<date>`
   in the data directory.
8. **Excel**: a PivotTable refresh through `https://…/xmla` with Basic auth
   succeeds against the TLS port.

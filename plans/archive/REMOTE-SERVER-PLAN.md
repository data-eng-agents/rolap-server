# Remote server deployment — Plan

**Status:** done (2026-11-12) — P0, P1, P2, P3, P4 (P4a–P4d) and P5 all complete
**Scope:** `crates/rolap-server` (bind policy, TLS, service entry point,
`/server/info` contract, `/logs/app` endpoint), `crates/rolap-logging` (dir
resolution for a service account), `crates/rolap-desktop` (connection profiles,
capability discovery, certificate pinning, OS-keychain credentials, remote log
source), `packaging/` (systemd unit, Windows service command set),
`docs/DEPLOYMENT.md`.
**Companions:** [`REMOTE-SERVER-SPEC.md`](REMOTE-SERVER-SPEC.md) is the
acceptance spec; [`docs/adr/0013-remote-server-deployment.md`](../docs/adr/0013-remote-server-deployment.md)
records the decision and the rejected alternatives (gRPC, Arrow Flight, OIDC/JWT).

This pair exists because the server and the manager are now **separate
deployment units on different operating systems and different release
schedules**, and every mechanism that couples them at build time (a shared
generated-contract crate) or assumes a shared machine (a local log file, a
loopback URL, a plaintext credential in the same directory) is wrong for that
split.

---

## 1. Problem

`rolap-server` today: one binary that binds `0.0.0.0:8081`, speaks cleartext
while accepting HTTP Basic (ADR-0012), is started from a terminal, writes its
log to `%TEMP%`, and advertises a `version` string nothing checks.

ROLAP Manager today: a Tauri app that reads a single `server.url` plus a
plaintext `username`/`password` from `OlapAssist.yaml`, assumes the server is
reachable and current, and reads only its **own** `app.log`.

Five gaps follow, in dependency order:

| # | Gap | Symptom when the server is remote |
|---|-----|-----------------------------------|
| G1 | No version/capability contract | New manager + older server: a page 404s and reads as a bug |
| G2 | Cleartext Basic on a network bind | Reusable credentials on the wire |
| G3 | No service installation | Server dies with the terminal session; no restart on failure |
| G4 | Server log unreadable remotely | Diagnosing a server fault requires SSH |
| G5 | One plaintext credential, one server | No profiles; secrets in a file a user may commit |

## 2. Principle

> The boundary between the manager and the server is a **versioned HTTP wire
> contract**, not shared code. The manager must work against any server that
> advertises the capabilities it needs, and must degrade visibly — never fail
> silently — when one is missing.

That principle is what makes independent upgrades safe. It is also why the
rejected gRPC design (a shared `olap-api` crate with compile-time generated
clients) is the opposite of what is needed: it forces lockstep releases between
a box that upgrades in a maintenance window and N desktops that upgrade per user.

## 3. Constraints

1. **Excel and Power BI stay first-class.** No auth or transport change they
   cannot perform. That means HTTP Basic over TLS, XMLA/SOAP on `/xmla`, and no
   OAuth, mTLS or bearer token on the data plane.
2. **Loopback development stays zero-config.** No certificate required on
   `127.0.0.1`; a developer running `cargo run -p rolap-server` must not be
   forced to create a CA.
3. **A non-loopback bind without TLS fails at startup**, with an error naming
   the two supported fixes. A warning is not enough — a warning is what ships.
4. **No capability is load-bearing for the whole UI.** An unknown capability
   hides a page or a tab and explains why; it never throws and never blocks the
   dashboard, the query console, or the schema studio.
5. **Secrets never silently reach disk.** If the OS keychain is unavailable, the
   fallback is an explicit, user-visible choice.
6. **Contract tests, not shared types.** Every response field the manager reads
   is asserted in `rolap-server` (producer) and in the desktop's fixture
   (consumer). This is the tax on independent releases and it is paid
   deliberately.
7. **No new storage technology.** Configuration stays file + environment
   variables; nothing here introduces a database.
8. **The core query path gains nothing.** TLS and service plumbing live in
   `rolap-server`'s entry point and bind policy; `rolap-xmla`, `rolap-ir`,
   `rolap-connector` are untouched.

## 4. Phases

### P0 - Version and capability contract (`[x]`)

`crates/rolap-server/src/control.rs`:

- `GET /server/info` gains `api_version: u32` (starts at `1`) and
  `capabilities: [&str]`, keeping the existing `version`, `backend`, `uptime`,
  `schema_path`, `cube_count` fields unchanged (the desktop parses them today).
- Capability strings name **contracts, not implementations**:
  `xmla.execute`, `xmla.discover`, `schema.validate`, `schema.reload`,
  `schema.list`, `logs.queries`, `logs.app`, `server.info`.
- A single `const CAPABILITIES: &[&str]` is the source of truth for both the
  response and the test.

`crates/rolap-desktop`:

- `get_server_capabilities` Tauri command: calls `/server/info`, returns
  `{ api_version, capabilities, version }`; a server that omits the fields is
  treated as `api_version: 0` with an empty list (i.e. an old server), not as an
  error.
- `useServerCapabilities` store; sidebar entries and page tabs are gated on a
  capability and render a disabled state with the reason
  ("Logs (server does not provide logs.app)").
- Minimum supported `api_version` is a constant in one place; below it the
  dashboard shows one banner and read-only pages still work.

Why first: P3 and P4 need a place to declare "this server can serve logs" and
"this server can pin a certificate", and P0 is purely additive — it can ship
alone and is what makes every later phase safe to land out of order.

### P1 - Bind policy and TLS (`[x]`)

- `ROLAP_BIND` (default `127.0.0.1:8081`; the current default of `0.0.0.0` is
  what makes every install a network install by accident). The dev launcher sets
  `ROLAP_BIND=127.0.0.1:8081` explicitly so behaviour is obvious.
- `ROLAP_TLS_CERT` / `ROLAP_TLS_KEY`: PEM paths. Both or neither; one alone is a
  startup error.
- Bind policy is a pure function
  `fn bind_policy(bind: SocketAddr) -> Result<TlsMode, String>`, unit-tested
  without opening a socket:

  | Bind | Cert | Result |
  |------|------|--------|
  | loopback | none | `TlsMode::Plain` (dev) |
  | loopback | both | `TlsMode::Tls` |
  | non-loopback | both | `TlsMode::Tls` |
  | non-loopback | none | `Err("refusing to serve cleartext on <addr>: set ROLAP_TLS_CERT/ROLAP_TLS_KEY, or ROLAP_BIND=127.0.0.1 ...")` |
  | any | one of two | `Err("both ROLAP_TLS_CERT and ROLAP_TLS_KEY are required")` |

- `ROLAP_TRUST_PROXY=1` for reverse-proxy termination: the process then binds
  loopback only (the proxy forwards), and the plaintext refusal is waived
  **because the socket is not reachable from the network**. This is not an
  escape hatch for "cleartext on `0.0.0.0`"; the bind check still runs.
- Startup log records `bind`, `tls`, and the cert path; never the key, never a
  private key in any error message.
- TLS implementation: prefer `axum-server` with its `tls-rustls` feature, which
  reuses the `rustls`/`ring` provider already pulled in by `clickhouse-arrow`.
  A manual `tokio-rustls` acceptor is the fallback if `axum-server` drags in a
  second TLS stack. Decide in P1 with a one-paragraph note in the plan's result,
  not in a code comment nobody reads.

### P2 — Service installation (`[x]`)

- `rolap-server` gains subcommands via `clap`:
  - `rolap-server init [--data-dir] [--bind] [--log-dir] [--schema]` — create
    directories with the right permissions, write a commented `rolap.toml` if
    absent, and print the service command for this OS. Never overwrite an
    existing config.
  - `rolap-server check-config` — validate config, bind policy, cert/key
    readability and (optionally) chain-to-root; exit `0` valid, `2` invalid with
    one line per problem.
  - `rolap-server run` (today's behaviour) stays the default when no subcommand
    is given, so existing scripts keep working.
  - `rolap-server service` — the Windows SCM dispatcher (`StartServiceCtrlDispatcherW`);
    built on `windows-sys`, which is already in the dependency graph, rather than
    the `windows-service` crate. On other platforms it refuses with a message
    naming `run` and the systemd unit.
- Configuration resolution, highest first: CLI flag, `ROLAP_*` env var,
  `rolap.toml` (`/etc/rolap/rolap.toml`, `%ProgramData%\rolap\rolap.toml`),
  built-in default. Every resolved value is printed once at startup in a single
  `config` log line. Credentials are deliberately **not** in the file: they stay
  in the service environment (`EnvironmentFile=` / the service's `Environment`
  registry value), so a config copied into a ticket never carries a secret.
- `schema` is a config key, not a relative default. Measured: a Windows service
  starts in `C:\Windows\System32` and a systemd unit in its `WorkingDirectory=`,
  so `schemas/examples/foodmart_cube.yaml` resolves to nothing and the process
  exits at startup. `check-config` reports the resolved path and a missing file,
  which is the check that turns "the service starts and dies" into one printed
  line before installation.
- Linux: `packaging/rolap-server.service` with a dedicated `rolap` user,
  `NoNewPrivileges=true`, `ProtectSystem=strict`, `PrivateTmp=true`,
  `ReadWritePaths=` the data and log dirs, `LimitNOFILE=` a documented value, and
  `ExecStart=/usr/local/bin/rolap-server run --config /etc/rolap/rolap.toml`
  behind `ExecStartPre=... check-config`, so a bad config never becomes a
  crash-looping unit.
- Windows: documented `sc.exe create` with recovery flags
  (`failure reset= 86400 actions= restart/5000/restart/5000/restart/30000`) plus
  the `service` subcommand. A plain console binary under `sc.exe` fails with
  error 1053, so a documented-only `sc.exe` path would have been a lie; the
  dispatcher is what makes the documented path true.
- Logs go beside data (`server_log_dir` in `logs.rs`:
  `ROLAP_LOG_DIR` → `%ProgramData%\rolap\logs` / `/var/log/rolap` → `%TEMP%` as
  the unprivileged dev fallback).

### P3 — Remote application log access (`[x]`)

- `GET /logs/app?file=&since=&level=&search=&page=&page_size=` returns the same
  envelope as `/logs/queries` (`items`, `total`, `page`, `page_size`) so the
  desktop's table component is unchanged. `level` accepts a comma-separated set
  (`ERROR,WARN`) so the manager's "errors and warnings" view is one request with
  one `total` and one pager (§4.2).
- Bounded and non-escapable by construction: `file` must match
  `{configured_prefix}.{YYYY-MM-DD}` or `…{YYYY-MM-DD}.{n}` **after** being
  reduced to a bare file name; no path separators, no `..`, no absolute paths;
  the directory is the configured log dir and is not a parameter. Page size is
  capped exactly like `/logs/queries` (200), and a single request reads at most
  one file.
- The desktop Logs page gains a source selector: **This machine** / **<server
  profile name>**. Until P4 adds `server.profiles[]` the single configured server
  is labelled `<host>:<port>` from its URL. Server rows carry that label so a
  screenshot is unambiguous about where a line came from, a server whose
  capabilities lack `logs.app` loses the entry with one inline sentence, and a
  failed read is an inline error with **Retry** rather than an empty table
  (§5.5/§5.6). **Live** is a 1.5 s poll of the visible page over the same
  authenticated command (§5.7).
- Rationale for a second endpoint rather than forwarding server logs into the
  desktop log: the two files exist precisely because they are different
  processes with different retention and different readers.

### P4 — Connection profiles, trust and credentials (`[x]`)

Sub-phases, in order. P4a–P4d are all done; nothing in P4 is left.

- **P4a — Profiles and migration (`[x]`).** `server.profiles[]` in
  `OlapAssist.yaml`: `{ name, url, credentials, credential_ref,
  store_password_in_config, pinned_fingerprint }`, with one `active_profile`
  name. `AssistConfig::ensure_profiles` migrates a pre-R5 config into a single
  profile named `default` (preserving URL and credentials) and keeps
  `server.url`/`server.credentials` as the derived view of the active profile, so
  nothing that already reads them changes. New commands: `select_server_profile`,
  `remove_server_profile`; `get_server_settings` reports the profile list and,
  for each, presence-only credential state plus `password_in_config` (the badge
  flag). Adding a profile validates the name (it is the keychain key) and the
  URL.
- **P4b — Keychain, and the explicit fallback (`[x]`).** Passwords live in the
  OS keychain via `keyring` 4 (Windows Credential Manager, macOS Keychain,
  Secret Service) keyed by profile name; the YAML holds only `credential_ref`.
  `credentials::resolve` reads the keychain, then the file (explicit opt-in or a
  pre-R5 migration), then fails with a fault. The backend **never** falls back on
  its own: `set_server_settings` returns the `keychain.unavailable` fault, and
  the Settings page turns that into a visible checkbox plus a badge, whose opt-in
  arrives as a separate `allow_config_password` command. `keychain_status`
  round-trips a probe entry so the page can warn *before* a save is attempted.
- **P4c — Pin flow (`[x]`).** Trust is the system store by default. The
  Settings page shows the server's SHA-256 leaf fingerprint (`tls.rs`,
  `sha2` — no DER parser needed: `rustls` hands over the leaf bytes) for
  out-of-band confirmation, and a second click pins it per profile
  (trust-on-first-use with consent). The pin is re-read from the server between
  display and storage, so a certificate that changes under the user's eyes is
  refused rather than pinned. A changed fingerprint is a loud failure carrying
  both values, never an automatic re-pin. A pin on an `http://` profile is a
  fault, not a silent no-op. Enforced in every path that reaches the server
  (control plane and `/xmla`), cached for the session so the Live log poll does
  not open a handshake per request (ADR-0015).
- **P4d — Connect sequence (`[x]`).** `connect.rs` walks TCP → TLS/pin →
  `/server/info` → `api_version` and answers with a *status* rather than an
  error, so the status bar renders something for every profile. Cached per
  profile/URL/pin for the session (`StatusCache`, cleared by every settings
  change so a fix shows up immediately); `server_status(refresh: true)` is the
  only path that spends a round trip. Each step's failure is that step's
  catalogue fault (`server.unreachable`, `tls.invalid`, `tls.pin_mismatch`,
  `server.auth_rejected`, `server.disabled`, `server.api_too_old`), carrying its
  remediation while `detail` stays in the log. A below-minimum `api_version` is
  `degraded` — amber, one dismissible banner, read-only pages usable — rather
  than a failure. Two catalogue entries were added (`server.not_configured`,
  `client.build`).
  One trap worth recording: `reqwest`'s `Display` is only the outer line, and
  Windows/Schannel puts the real reason two levels down ("…terminated in a root
  certificate which is not trusted by the trust provider"), so the classifier
  walks the source chain (`error_detail`) and both strings are unit-tested.
  `a_pin_never_replaces_the_system_trust_store` proves the whole sequence
  against a real handshake: a **matching** pin on an **untrusted** certificate
  is still `tls.invalid`, never trusted (ADR-0015).
  Status bar shows `server <version> · api <n> · <profile>`, click-to-reprobe.

- Dependency justification: `keyring` is the new dependency, recorded in
  ADR-0014 with the alternatives that were rejected; it is desktop-only and off
  the query path. Pinning adds **no** crate: `sha2` was already in the graph and
  `rustls` already backs `rolap-server`'s TLS. `rcgen` is a dev-dependency of
  `rolap-desktop` only, so the pin flow can be tested against a real handshake
  without a certificate checked into the tree.


### P5 — Deployment documentation and closeout (`[x]`)

- `docs/DEPLOYMENT.md`: Linux/systemd install, Windows service install, TLS with
  (a) corporate CA, (b) public CA, (c) reverse proxy, (d) self-signed for
  staging only and how to trust it on one client; firewall rules; backup
  (metadata DB + config + the CA key if one was generated); upgrade procedure;
  `GET /healthz` monitoring; and the exact Excel / Power BI connection strings
  including the `https://` scheme requirement.
- `AGENTS.md` §0: the new env vars and subcommands; `docs/OBSERVABILITY.md`: the
  server log directory and the `/logs/app` contract; `README.md` utilities.
- Release artifacts: `rolap-server` binary + `packaging/rolap-server.service` +
  `packaging/rolap.toml.example`, documented in `DEPLOYMENT.md`.
- Live evidence: `docs/reports/REMOTE-SERVER.md`.

Done 2026-11-11. The archive move of this plan/spec pair was deferred until P4
(P4 was the only open phase): a pair is archived when the whole task is, not
phase by phase. **P4 closed 2026-11-12** (P4d, the connect sequence and status
bar); with it the whole R5 task is done, and `Task-List.md` records that.

## 5. Dependencies and ordering

```
P0 (contract) ──► P3 (logs.app declares its capability)
              └──► P4 (capability list drives the UI; trust needs TLS from P1)
P1 (bind/TLS) ──► P2 (the unit file must state the correct bind)
              └──► P4 (pin flow needs HTTPS)
P5 last (documents what exists)
```

P0 ships independently and is safe to land first. P1 and P2 are independent of
each other except that P2's example config should reflect P1's variables. P3 can
land before P1 in a loopback-only deployment, but must not be documented as a
remote feature until P1 is in.

## 6. Risks and mitigations

| Risk | Mitigation |
|------|-----------|
| A TLS crate pulls in a second crypto stack and doubles build time | Reuse the `rustls`/`ring` provider `clickhouse-arrow` already compiles; measure `cargo check -p rolap-server` before and after; never add OpenSSL |
| Excel or Power BI rejects a self-signed or IP-address certificate | Document CA requirements explicitly; never offer "disable verification"; the pinning flow is for the **manager**, not for MSOLAP |
| Capability strings drift from reality | One `CAPABILITIES` const, one producer test, one consumer fixture test per capability; a capability with no test is deleted |
| Refusing `0.0.0.0` breaks an existing deployment | The error names the exact env var to set; `ROLAP_BIND` is documented in the error, in `AGENTS.md`, and in `DEPLOYMENT.md`; the dev launchers set it explicitly |
| `windows-service` restructures `main` | Feature-gated and optional; the `sc.exe` path is the documented baseline |
| Remote log endpoint becomes a file-read hole | Prefix-and-directory fixed by configuration, user input reduced to a bare file name, explicit rejection test for `..`, separators and absolute paths |
| Keychain unavailable (locked session, headless CI) | Explicit user-visible fallback to the config file, plus a badge; tests run against a fake keychain |
| Independent releases let the manager read a renamed field | Producer + consumer contract tests in the same change that renames a field; the desktop treats a missing field as absent, not as `null` |

## 7. Rollback

- **P0** is additive: reverting removes two JSON fields the desktop treats as
  optional.
- **P1**: revert the bind default to `0.0.0.0` only together with a documented
  warning; keeping `ROLAP_BIND` default at loopback is itself the rollback-safe
  choice (an existing remote deployment must opt in explicitly).
- **P2**: `sc.exe delete` / `systemctl disable --now` and run the binary
  directly; no state is stored outside the data and log directories.
- **P3/P4**: the desktop hides the feature when the capability is absent, so a
  reverted server degrades instead of breaking.
- **P5** is documentation and packaging only.

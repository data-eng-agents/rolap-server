# AGENTS.md

Instructions for any AI coding agent (or human) working in this repo.
Read this before making changes. It doesn't repeat what's already written
elsewhere — it tells you *where* that is and what order to read it in, plus
a handful of hard rules that are easy to violate by accident.

## 0. Local environment (this machine — verified)

Local development here is **Windows-native** (PowerShell 5.1 shell for the
agent). Verified working 2026-09-26; prefer this over the WSL section
below (no `rolap` WSL distro exists on this machine yet).

- **Rust** lives at `%USERPROFILE%\.cargo\bin` (e.g.
  `C:\Users\Darya-PC\.cargo\bin`) and is **not** on `PATH` in the agent
  shell. Prefix every Rust command:
  ```powershell
  $env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"; cargo test
  ```
- **MSVC C compiler** (Visual Studio 2022 Community) is installed at
  `C:\Program Files\Microsoft Visual Studio\2022\Community`. `cl.exe` is at
  `VC\Tools\MSVC\14.44.35207\bin\Hostx64\x64\cl.exe`. To build crates that
  need a C compiler (e.g. `rolap-server` via `rolap-audit`→`turso`), run
  cargo from a shell with MSVC environment initialized **and** `CC=cl`:
  ```powershell
  cmd /c "`"C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvarsall.bat`" x64 >nul 2>&1 && set CC=cl && set CXX=cl && cargo check -p rolap-server"
  ```
  Without this, `cc-rs` fails with `failed to find tool "clang-cl.exe"`.
  Full build + run samples:
  ```powershell
  cmd /c "`"C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvarsall.bat`" x64 >nul 2>&1 && set CC=cl && set CXX=cl && cargo run -p rolap-server"
  # then in another shell:
  curl.exe -X POST http://localhost:8081/xmla -H "Content-Type: text/xml" -H "SOAPAction: `"urn:schemas-microsoft-com:xml-analysis:Discover`"" -d "@discover-soap.xml"
  ```
  Server binds **loopback only** by default: `127.0.0.1:8081`. `ROLAP_BIND`
  takes a full `addr:port` and is the only way to expose it; `ROLAP_SERVER_PORT`
  (port only) still works for old scripts but maps to loopback. Any non-loopback
  bind **requires** `ROLAP_TLS_CERT` + `ROLAP_TLS_KEY` (PEM paths, both or
  neither) or the server refuses to start with a message naming all three
  alternatives; `ROLAP_TRUST_PROXY=1` does not waive that (SPEC §2, ADR-0013).
  Loopback cleartext is the dev path and needs no certificate.
- **Docker Desktop + Compose v5** work directly from PowerShell:
  `docker compose -f test-workspace/docker-compose.test.yml ps`.
- **System proxy**: this host runs a local proxy that intercepts even
  `localhost` literals for some HTTP clients. Rust code that talks to the
  dev cluster **must** use `reqwest::Client::builder().no_proxy()`
  (see `test-workspace/tests/common/mod.rs`). `curl.exe`/Python go direct.
- **ClickHouse native endpoint: `127.0.0.1`, never `localhost`.** On
  Windows `localhost` resolves to `::1` first and the `clickhouse-arrow`
  native client fails (`Could not resolve destination` / os error 10060)
  while HTTP :8123 answers fine. Use `ROLAP_CLICKHOUSE_ENDPOINT=127.0.0.1:9000`
  (see ADR-0010). HTTP URLs are unaffected — only the native driver path.
- **Test cluster** lives in `test-workspace/` (compose stack + harness +
  Excel workbook). Bring-up and Excel guide:
  [`test-workspace/README.md`](test-workspace/README.md).
- **Excel** (Office 16) is installed. On 2026-10-27 the previous
  `ProPlus2024Volume` build was replaced by a **fresh ODT install of
  Microsoft 365 Apps for enterprise** (64-bit, `Current` channel) after an
  interrupted repair removed the old one; `scripts/reinstall-office.ps1`
  documents and reproduces that recovery. **Never kill an
  `OfficeClickToRun`/`setup.exe` repair or install process mid-run** (not even
  with `Stop-Process -Force`): an interrupted repair gutted
  `C:\Program Files\Microsoft Office` and required a full ODT reinstall.
  Regenerate the test workbook with
  `powershell -ExecutionPolicy Bypass -File test-workspace/scripts/refresh-excel.ps1`
  (data via `scripts/build-excel-data.py`/openpyxl; pivot/queries via COM —
  never write cells through COM, see `test-workspace/README.md`).
- **DuckDB ADBC driver** (for the harness): `test-workspace/drivers/dbc/dbc.exe
  install duckdb`, then set `ROLAP_DUCKDB_DRIVER` to the installed
  `duckdb.dll` (entrypoint `duckdb_adbc_init`, *not* `AdbcDriverInit`).
- Kill stray `EXCEL.EXE` processes before moving/deleting `.xlsx` files
  (COM sessions leak them and lock the workbook).

### Build speed (read before running a "quick" cargo command)

Dev builds here are slow for four reasons, only one of which is unavoidable:

1. **The dependency graph contains C builds** — `aws-lc-sys` (via
   `clickhouse-arrow` → `rustls`), `zstd-sys`, `psm`. These are cached, but they
   are re-built whenever their build-script inputs change.
2. **`CC`/`CXX` are build-script inputs.** `cc-rs` records them, so a run
   *without* the vcvarsall environment and a run *with* it are different build
   units: the C crates recompile and everything downstream — arrow, the
   workspace, the ~300 MB `rolap-server.exe` — is rebuilt and relinked. Mixing
   the two is what turns a 40-second check into a five-minute build. **Always
   use one entry point:**
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 build -p rolap-server
   powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-sql --lib
   ```
   It sets vcvarsall, `CC=cl`, `CXX=cl` and the cargo path every time, and
   writes output to a temp file (never a PowerShell pipeline).
3. **Debug info.** `Cargo.toml` sets `[profile.dev] debug = 1` (line tables)
   and `[profile.dev.package."*"] debug = false`; full `debug = 2` on arrow +
   tauri + turso dominates both codegen and link time. Need to step into a
   dependency? Override for one build:
   `$env:CARGO_PROFILE_DEV_DEBUG = "2"`.
4. **Defender scans `target\`.** Excluding it is the cheapest big win (admin
   PowerShell, once):
   ```powershell
   Add-MpPreference -ExclusionPath 'F:\MyProjects\ROLAP\target'
   Add-MpPreference -ExclusionPath "$env:USERPROFILE\.cargo"
   ```

Pick the smallest command that can answer your question: `cargo check -p
<crate>` (no linking at all) while iterating, `cargo test -p <crate> --lib` for
one crate's unit tests, and `cargo build -p rolap-server` only when you actually
need to drive the live XMLA endpoint — relinking the server binary is the most
expensive single step.

**Monitor long builds with `Start-Sleep`, not by re-reading the log.** A build
that takes minutes produces no new output for minutes; polling a tail in a tight
loop burns tool calls and tells you nothing. Wait a real interval, then read
once — and wait longer than you think, because most of the elapsed time is one
silent crate:

```powershell
Start-Sleep -Seconds 60
Get-Content "$env:TEMP\rolap-cargo.log" -Tail 5
```

The same rule applies to service startup (ClickHouse, eMondrian, rolap-server)
and to anything else where you are waiting on a process rather than querying it:
`Start-Sleep` first, assert second. Prefer one 60–120 s sleep over ten 5 s ones.

## Centralized logging (required)

All diagnostics — backend and frontend — flow through the single `tracing`
subscriber that `rolap_logging::init` installs at startup into
`~/OlapAssistant/logs/app.log.<YYYY-MM-DD>` (JSON lines). This is *operational*
logging and is deliberately separate from the audit chain (`rolap-audit`):
verbosity here must never change what the audit records.

- **Log folder**, in order — an explicit `logging.dir` in `OlapAssist.yaml`
  (or the **Logs → Log folder** field), then `ROLAP_LOG_DIR`, then
  `<project.root>/logs` when `project.root` is set, then the default
  `~/OlapAssistant/logs` (`%USERPROFILE%\OlapAssistant\logs` on Windows), and
  finally `%TEMP%\olap-assist\` (`%TMP%`) only if no home directory exists at
  all. The resolved path is the first line of every run, so the file is never
  empty and its location is self-documenting.
- **One prefix per binary, and the server never writes the desktop's file.**
  `init(explicit_dir, file_prefix, max_size, retention_days)` takes the prefix:
  the desktop passes `FILE_PREFIX` (`app.log`), while `rolap-server` passes
  `rolap-server.log`. The server also resolves its own directory in
  `server_log_dir()`: `ROLAP_LOG_DIR`, then `%ProgramData%\rolap\logs\`
  (`/var/log/rolap` on Unix), and only then `%TEMP%` as the unprivileged dev
  fallback — because a Windows service has `%TEMP%` = `C:\Windows\Temp`, which
  an administrator never looks in. `sweep_old_logs(dir, prefix, days)` sweeps
  only its own prefix, so a server sweep cannot delete desktop logs.
- **Rotation**: daily via `tracing_appender::rolling::daily`; retention is
  30 days, swept by `rolap_logging::sweep_old_logs` at startup. A filename it
  cannot parse is left alone. A per-day size cap is opt-in via `max_size:
  Option<u64>`: `None` keeps the daily-only behaviour, `Some(n)` rolls the
  active day to `{prefix}.{date}.1`, `.2`, ... before a write would cross `n`
  (the server passes 100 MB). Rolled files keep the day in the name, so
  `sweep_old_logs` ages them out by date like the unrolled ones.
- **Never log a password, token, or connection string with credentials.**
  `rolap_logging::redact_secret` masks secrets **in place**, leaving the rest of
  the line intact: `"connect failed: password=hunter2 host=db"` becomes
  `"connect failed: password=*** host=db"`. It masks any value labelled by a
  known secret key (`password`, `passwd`, `pwd`, `secret`, `token`, `api_key`,
  `apikey`, `access_key`, `secret_key`, `authorization`, `auth`) as `key=value`
  or `key: value`, honouring quotes so a password containing spaces is still
  fully masked.
  A **bare, unlabelled secret is not recognised** and will not be masked, so do
  not concatenate one into a message. Use `redact_connection_string` for
  anything shaped like a URL (`ch://user:pass@host` → `ch://user:***@host`),
  otherwise pass the value in its own always-masked field. Do not "fix" this by
  masking whole lines: an earlier version returned a bare `***` for every input
  and made every frontend error log as `"message":"***"`, which is why the rule
  is *preserve the description, replace the value*.
- **Command failures** go through `cmd_err` in `src/commands/mod.rs` (which
  logs `target: "command"`), never a bare `map_err(|e| e.to_string())`. A
  toast and the log must never disagree about what failed.
- **A failure the user has to resolve should be a `crate::fault::Fault`, not a
  sentence.** `Fault { code, message, remediation, detail }` renders as
  `message` + `How to fix: remediation` and logs `code`/`message`/
  `remediation`/`detail` through the same call that produces the toast text, so
  the two cannot drift. Give new failure paths a `Fault::` constructor (add one
  to the catalogue in `fault.rs` if it is genuinely new) and return it through
  `cmd_fault`, not `cmd_err`. The rule this encodes: a message without a next
  step is a reworded panic.
- **Frontend failures** are forwarded to the `log_frontend_event` Tauri
  command so they land in the same file. Import `invoke` from `@/lib/tauri`
  rather than `@tauri-apps/api/core` — the wrapper logs before rethrowing —
  and `main.ts` installs global `error`/`unhandledrejection` handlers. Never
  leave a failure visible only as a toast.
- **Viewing logs in the app**: the bug icon in the header (next to the theme
  toggle) opens the table with a count badge; `/logs` is the full page with
  next/prev pagination, row expansion and raw-JSON copy.
- **The Logs page has a source selector**: `This machine` (the local
  `app.log.<date>` file, read by the `read_logs` command) and the configured
  server, labelled `<host>:<port>`, whose lines come from `read_server_logs` →
  `GET /logs/app` over the authenticated control plane. The remote read is
  server-side paged and filtered (`problems` → `level=ERROR,WARN`), never a file
  download, and never a shared filesystem or a shell command — that rule is what
  makes it work across a firewall and is asserted by the J8 journeys. A server
  whose `capabilities` lack `logs.app` loses the source with one inline note;
  an unreachable server keeps it and reports the failure inline with **Retry**
  rather than rendering an empty table. **Live** re-reads the visible page every
  1.5 s while the tab is visible; it is a poll over the same command, not a
  socket (SPEC §5.7, §7.5).

### Check the log for every user-reported error (required)

When a user reports *any* error, toast, crash, or wrong behavior, read the
log before guessing:

1. Read the newest `app.log.*` file under the folder above (the path is the
   first line of the file, and is shown in Settings → Logs).
2. Locate the entry for the failing operation (`command = ...`,
   `target = "frontend"`, or the credential/driver lines).
3. Fix the cause the log points at. If the log has no entry for the
   symptom, that missing entry is itself the first bug to fix — add the
   instrumentation, reproduce, then diagnose.

Never ask the user to transcribe an error that the log already records,
and never act on a symptom-level guess when the log is available.

## Reading this first, in order

1. [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — the system design and,
   importantly, why it's shaped this way (see `docs/adr/` for the specific
   decisions and their trade-offs).
2. [`docs/SPEC.md`](docs/SPEC.md) — what v1 does and, just as importantly,
   what it explicitly does not (`§6 Non-goals`).
3. [`docs/ROADMAP.md`](docs/ROADMAP.md) — which phase the project is in.
4. [`plans/archive/PLAN.md`](plans/archive/PLAN.md) /
   [`SPEC.md`](plans/archive/SPEC.md) — the archived Phase 3 plan and
   acceptance spec; their remaining work lives in `Task-List.md`.
5. [`Task-List.md`](Task-List.md) — the index of every major task, its status,
   and its PLAN/SPEC pair (see §"Task list and plan documents" below).
6. [`docs/adr/`](docs/adr/) — every non-obvious technical decision and why
   it was made. If you're about to make a decision an ADR would cover
   (§"Architecture Decision Records" below), check here first — it may
   already have been considered and rejected for a reason that isn't
   obvious from the code.

Then, task-specific:

- Touching MDX/XMLA/the compatibility suite → `test-workspace/` (the live
  Step-0 implementation: compose stack, harness, MDX corpus, Excel
  workbook — see `test-workspace/README.md`), plus
  [`docs/TESTING.md`](docs/TESTING.md) and
  [`crates/rolap-test-harness/PLAN.md`](crates/rolap-test-harness/PLAN.md) /
  [`SPEC.md`](crates/rolap-test-harness/SPEC.md) /
  [`How-To-Test.md`](crates/rolap-test-harness/How-To-Test.md).
- Touching anything in `crates/rolap-xmla/src/discover.rs` →
  [`docs/EMONDRIAN-XMLA-ROWSET-REFERENCE.md`](docs/EMONDRIAN-XMLA-ROWSET-REFERENCE.md)
  first. It is the full captured surface of the eMondrian oracle — every
  advertised rowset with its registered `SchemaGuid`, its restriction list with
  each restriction's `xsd:` type, and every `xsd:schema` field in declaration
  order — regenerated by `scripts/oracle-rowset-capture.py` (see
  `README.md` § Utilities). Our answers are byte-shape copies of it: before
  changing a rowset, diff what the server returns against this doc, and keep
  `sql:field` equal to the element name on every column.
- Touching logging/tracing/the control-plane store →
  [`docs/OBSERVABILITY.md`](docs/OBSERVABILITY.md).
- Touching the CLI → [`docs/CLI.md`](docs/CLI.md).
- Touching licensing/entitlement code → [`docs/LICENSING.md`](docs/LICENSING.md).
- Touching the desktop app → [`docs/ARCHITECTURE.md §3.10`](docs/ARCHITECTURE.md#310-rolap-desktop--olapassist-studio) and [`HOW-To-Guides.md`](HOW-To-Guides.md).
- Touching the desktop UI → [`plans/DESKTOP-UI-SPEC.md`](plans/DESKTOP-UI-SPEC.md) and [`plans/DESKTOP-UI-PLAN.md`](plans/DESKTOP-UI-PLAN.md), which adapt the DataVu redesign rules (`00_*.md`–`09_*.md` in the sibling DataVu project) to this repo's stack (Tailwind 4, reka-ui, node:test, TanStack v8). The component library, layout system, and theming come from **shadcn-vue-admin** ([https://github.com/Whbbit1999/shadcn-vue-admin](https://github.com/Whbbit1999/shadcn-vue-admin)); check it for new components before building UI. Additional component references: [ui.shadcn.com/blocks](https://ui.shadcn.com/blocks) and [blocks.so](https://blocks.so/).
- Anything else → [`CONTRIBUTING.md`](CONTRIBUTING.md).

## Task list and plan documents (required)

[`Task-List.md`](Task-List.md) at the repository root is the single index of
work. Every **major task** — anything spanning more than one file or more than
one session — has a pair of documents under `plans/` and a row in
`Task-List.md` linking to both:

- **`plans/<TASK>-PLAN.md`** — how it is done: scope, constraints, ordered
  phases, dependencies, risks, rollback.
- **`plans/<TASK>-SPEC.md`** — what "done" means: acceptance criteria a
  reviewer can check, including the exact commands to run.

Rules:

1. A task that changes behaviour without these two files is incomplete, in the
   same way a feature without a test is incomplete (see §"Test-first").
2. `Task-List.md` is the only place status is tracked. Use `[ ]` / `[~]` / `[x]`
   / `[!]` and keep it current in the same change that moves the work — a list
   that disagrees with the code is worse than no list.
3. When a plan is fully done, move the pair to `plans/archive/` (keep the
   names), mark the row done, and update any link. Do not delete it: the
   alternatives that were rejected are the part a future reader needs.
4. A design-system or UI task must also name the normative spec it follows, so
   the visual pass cannot quietly contradict it (today:
   `plans/DESKTOP-UI-SPEC.md`).
5. The `crates/rolap-test-harness/PLAN.md`/`SPEC.md` pair predates this rule
   and stays where it is — it is linked by path from several documents. Do not
   move it to satisfy the convention; add its entry to `Task-List.md` instead.
   (The root Phase 3 pair was archived on 2026-11-09 as
   `plans/archive/PLAN.md`/`SPEC.md`; its remaining work lives in
   `Task-List.md`.)

## Hard rules (violating these is a correctness or trust problem, not a style one)

- **Before every commit, sweep for un-promoted scripts.** Anything
  hand-written during the change and worth re-running — anything left in
  `target/` or `%TEMP%` — goes into `scripts/` first (repo-wide tools) or
  `test-workspace/scripts/` (stack-specific probes), and both
  `README.md`'s utilities block and this section are updated to name it.
  A commit that leaves a useful script in a disposable directory is an
  incomplete change: the next session cannot re-derive what this one had to
  invent. Delete throwaway scratch scripts (`_tmp_*.py`) rather than
  promoting them.

- **Security predicate injection happens in `rolap-ir`, before lowering to
  Relational IR — never at the SQL-generation layer.** See ADR-0001. A
  calculated member must not be able to reconstruct row-security-restricted
  values by computing around a predicate that was only applied to the base
  query. All new BI/agent entry points — `rolap-mcp` (`/mcp`) and `rolap-pgwire`
  (PostgreSQL wire SQL) — **must** translate through `rolap-ir` + `rolap-governor`
  so `ADR-0001` RLS and cardinality limits hold unconditionally (ADR-0024).
- **Central Event Dispatcher contract (`EventDispatcher` + `eventDispatcher.ts`, ADR-0022):**
  Operational `tracing` logs, query execution logs (`query_log`), and domain
  `SystemEvent` records flow through the single non-blocking `EventDispatcher`
  (bounded ring buffer + `broadcast` fan-out + async `CentralAuditManager`
  persistence) on the server, and `src/lib/eventDispatcher.ts` in Studio
  (bridged to `log_frontend_event` with automatic `request_id`/`event_id`
  correlation). Always dispatch through this helper instead of ad-hoc
  uncorrelated writes; secret values (`password`, `token`, `api_key`, etc.) must
  be redacted prior to dispatch/persistence.
- **ClickHouse and Doris (and DuckDB, where it's used) are not
  interchangeable.** Check `rolap-connector::Capabilities` for the backend
  in question before assuming a function/rewrite is available. See
  `docs/ARCHITECTURE.md §3.6`.
- **DuckDB is a CI/test-only backend, not a product target** (ADR-0002).
  Don't add it to user-facing deployment docs or the CLI's supported
  `datasource` types without a new ADR superseding 0002 — except via the explicit
  Path B Lakehouse federation / Iceberg REST bridge documented in ADR-0016 &
  ADR-0021.
- **No new storage technology without an ADR.** The project already has an
  answer for "where does this data go" — Postgres/Turso for control-plane
  metadata (ADR-0003), ClickHouse for high-volume structured logs
  (`docs/OBSERVABILITY.md §2`). Reaching for a new database because it's
  convenient for one feature is exactly the kind of decision that belongs
  in an ADR, reviewed, not made silently in a PR.
- **The core query engine (XMLA, MDX, ClickHouse/StarRocks/Doris connectors,
  Browser Pivot + `.xlsx`/`.odc`, single-node deployment) never gains a license
  check.** Paid-tier gating happens strictly at the entry point of team/enterprise
  controls (`docs/LICENSING.md`, ADR-0025), never inside the query path.
- **The Monaco editor instance is never a `ref()`.** Keep it as a plain
  `let editor: monaco.editor.IStandaloneCodeEditor | null = null`. Vue deep-proxies
  a `ref`'s value, and Monaco mutates its own fields constantly — view state,
  decorations, scroll position, the model pointer — so every internal write goes
  through the reactivity proxy, recurses, and **wedges the renderer with no crash
  and no memory growth**. The page simply stops answering `page.evaluate`.

  It presented as the "clicking a second query tab freezes the window" bug and
  survived every layout change, because it was never a layout problem: the wedge
  was inside `editor.setModel()`. See microsoft/monaco-editor#3154. Only
  `data-monaco-ready` needs to be reactive; the editor itself is never rendered
  by Vue.

  **The Monaco stub cannot reproduce this.** It has no layout engine, no workers
  and no tokenizer, so the stub suite went green while the shipped editor was
  broken. Any change to `QueryEditor.vue` must be verified against the real
  editor — see § Desktop E2E for how to select it and how to prove you did.
- **MDX grammar scope is corpus-driven, not spec-driven.** If you're adding
  grammar support, point to the corpus case
  (`test-workspace/tests/mdx/`) that needs it. "The spec allows it" is
  not sufficient justification on its own — see `docs/TESTING.md §2`.
- **Don't `curl | sh` an installer in CI**, or add any dependency-fetch step
  without a pinned version/checksum. See `docs/TESTING.md §5`.
- **Dax-rs reference**: [`dax-rs`](https://github.com/daxrs/dax-rs) — Rust DAX engine with XMLA server and MDX→DAX translator (AGPL-3.0). We reference their `mdx.pest` grammar for completeness, but **do not copy code or depend on it** (license incompatibility: AGPL-3.0 vs our Apache-2.0). Our MDX parser uses `chumsky` + `logos` with its own AST/IR.
- **Test cluster: consolidated logically, not physically (ADR-0005).**
- **Event tracking in metadata DB (Turso / Postgres).** All system events (schema changes, dimension/cube modifications, drillthroughs, MCP/PG-wire calls, share/export actions, user actions) go through `EventDispatcher` → `CentralAuditManager` (`system_events` table in Turso/Postgres per ADR-0003 & ADR-0022). All executed queries (MDX + PG-wire + MCP + semantic HTTP + generated SQL) go to `query_log`. This is the single source of truth for audit and debugging — never log only to files or stdout.
  `test-workspace/` is the only live environment; the root `docker/`,
  `sample-data/`, `emondrian-config/`, `tests/compat_corpus/` placeholders
  stay frozen. Never edit both sides independently — fix the live copy in
  `test-workspace/`. The workspace member (`crates/rolap-test-harness`)
  runs against the live stack via env overrides: `CLICKHOUSE_HTTP_PORT=8123`,
  `CLICKHOUSE_NATIVE_PORT=9000`, `CLICKHOUSE_USER=rolap`,
  `CLICKHOUSE_PASSWORD=rolap`. Those credentials are not optional — the harness
  defaults to ClickHouse user `default` with an empty password, which the
  compose stack rejects with `AUTHENTICATION_FAILED`.
  Do **not** set `ROLAP_DUCKDB_SAMPLE` to a relative path: the harness takes it
  verbatim, while the test's working directory is the crate, not the repo root,
  so `test-workspace/sample-data/duckdb/sample.duckdb` resolves to nothing.
  Leave it unset and the harness finds the sample itself relative to
  `CARGO_MANIFEST_DIR`. eMondrian must also be up — it is a cold-starting
  Tomcat/JVM app, so give it a moment before running the suite.
  New MDX seed cases go only in `test-workspace/tests/mdx/`.

## Helper scripts and non-ASCII files

- **A script worth writing once is worth keeping.** One-off scripts written
  mid-task to diagnose or repair something (encoding repair, log munging,
  fixture patching) are work product, not scratch: if a script was worth
  writing, promote it into `scripts/` in the same change, with a header
  comment saying what it does and when to reach for it — and a sibling
  `*.test.ps1` when it is a repairer whose regression would be silent.
  `target/` and `%TEMP%` are disposable — one `cargo clean` or a disk
  cleanup deletes the lesson along with the file. The mojibake repairer
  below exists because its first four drafts lived in `target/`.
- **PowerShell 5.1 corrupts non-ASCII by default.** `Get-Content` /
  `Set-Content` (including `-replace ... | Set-Content` round-trips) read
  and write the console encoding, so an em-dash comes back as `â€"` (E2 80
  94), an arrow as `â†'` (E2 86 92), a section sign as `Â§` (C2 A7), and a curly
  apostrophe as `â€™` (E2 80 92). The byte sequences are named because
  documentation of mojibake must be repair-stable: examples that decode as
  complete UTF-8 runs get repaired by our own `fix-mojibake.ps1`, which is
  why some examples here are split. Any edit that can touch non-ASCII must
  go through `[System.IO.File]::ReadAllText` / `WriteAllText` with
  `New-Object System.Text.UTF8Encoding($false)`. Two traps in the same
  vein: a scriptblock delegate passed to `[regex]::Replace` is *not*
  converted in PS 5.1 (it runs and returns mojibake silently), and a
  console that renders `§` or `—` oddly may still hold the right codepoint —
  verify with codepoints, never with what the terminal displays.
- **When non-ASCII damage is suspected**, inventory and repair with
  `powershell -ExecutionPolicy Bypass -File scripts/fix-mojibake.ps1 -Path <files>`
  (or `-ReportOnly` to inventory without writing). It reverses the
  cp1252-misread-as-UTF-8 encoding, leaves valid text alone (strict UTF-8
  decode is the test), and reports every replacement. Its own round-trip is
  asserted by `scripts/fix-mojibake.test.ps1`.

## Architecture Decision Records

`docs/adr/` — one file per decision, see `docs/adr/README.md` for the full
process. The short version: if you're making a choice a future contributor
would reasonably ask "why did we do it this way?" about — a new core
dependency, a storage engine, a crate-boundary change, a reversal of a
prior ADR — write one. Copy `docs/adr/template.md`. Do this **as part of
the same change**, not as a follow-up; a decision without its ADR in the
same PR is easy to forget and harder to reconstruct later.

Don't write an ADR for routine implementation details already covered by
`docs/ARCHITECTURE.md` or ordinary doc comments — an ADR records a decision
with real alternatives, not every design choice.

## Test-first: write or extend the test before the implementation

This project's compatibility strategy is inherently test-first — see
`docs/TESTING.md`: the compatibility corpus and golden files *define* what
correct behavior is, and code is written to satisfy them, not the other
way around. Carry that same discipline into ordinary feature and bug-fix
work:

1. **New MDX grammar or XMLA behavior:** add the corpus case
   (`test-workspace/tests/mdx/`) and a `capture_*`/`compat_*` test
   case *before* writing the parser/resolver/compiler code that makes it
   pass. If the corpus case doesn't exist, that's the first commit.
2. **New crate-level functionality (OLAP IR node type, SQL compiler rule, a
   connector capability, a CLI command):** write the unit test — even a
   failing one — before or alongside the implementation, not after. A PR
   that adds real logic with no accompanying test in the same change
   should be treated as incomplete, not "tests to follow."
3. **Bug fixes:** the test that reproduces the bug goes in first, and
   should fail against the pre-fix code. This is what actually proves the
   fix fixed something, versus proving the code compiles.
4. **Security-sensitive code (anything in `rolap-ir`'s predicate injection,
   `rolap-license`, `rolap-audit`):** no exceptions to the above — these
   are exactly the places where "I'll add tests after" tends to mean
   "never," and where that matters most.

This isn't asking for 100% coverage on every line — it's asking that the
test exists and is examined *before* the implementation is declared done,
so the test is actually driving the design rather than being written to
match whatever the implementation happened to do.

## Desktop UI milestones

Desktop UI work follows [`plans/DESKTOP-UI-SPEC.md`](plans/DESKTOP-UI-SPEC.md) and
[`plans/DESKTOP-UI-PLAN.md`](plans/DESKTOP-UI-PLAN.md), which adapt the DataVu redesign
rules (`00_*.md`–`09_*.md` in the sibling DataVu project) to this repo's
stack (Tailwind 4, reka-ui, node:test, TanStack v8). Each desktop milestone
is one branch, one agent session, one report at `docs/reports/Mx.md`, and
closes only when its P0 gate is green:

- M0 Baseline & test harness (no visual change) — `docs/DISCOVERY.md`
- M1 Design system — T-UNIT-01/02/04 — DONE (commit `302c61e`+)
- M2 Results grid — TanStack v8 + virtualization, div-based — DONE (`0f20d0d`+)
- M3 Shell — header, status bar, shortcuts — DONE (`43af5d0`+)
- M4 Explorer — column kind glyphs, pointer reorder — DONE (`b5b3b3c`)
- M5 Filter builder — draft vs applied, Apply-once — DONE (`d65bbe0`)
- M6 Profile, SQL panel, landing page — DONE (`5512cc1`)
- M7 Integration, polish, packaged build — DONE (`b03b46c`+; installers build here, see the Tauri CLI section below — only the manual install→launch→uninstall click-through, `T-MAN-01…25`, is still a human checkbox)

  Findings so far (this session):
  - A separate UI refresh pass (R1–R9, now archived as
    `plans/archive/UI-MODERNIZATION-PLAN.md` / `-SPEC.md`) landed the token
    layer, shell geometry, dashboard, results grid and page polish on top of
    M1–M6. Two contracts it added must not regress:
    * the results grid is div-based but carries ARIA table semantics
      (`table`/`rowgroup`/`row`/`columnheader` with `aria-sort`/`cell`) because
      the e2e suite resolves columns and cells by role;
    * CSV export goes through `src/lib/csv.ts` and writes column *names* —
      `result.columns` is `{ name, type }[]`, and joining it wrote
      `[object Object]` as the header.
  - Header controls must not duplicate the Query page's rail: the header tab
    strip's "+" is "New query" and its close is "Close query tab" (the rail
    keeps "New query tab" / "Close tab"), and sidebar probes are
    `Test <connection>`. Otherwise `getByTitle` resolves two controls.
  - `npm run typecheck` — 0 errors. `npm test` — 119 pass, 0 fail.
  - `npx vite build` — OK (built in ~3.5–4.5 min).
  - `npx playwright test` default config FAILS: its `webServer` builds then
    serves via `vite preview`, but the 300s webServer timeout is too short on
    this machine (vite build alone takes 4m27s+), so the suite aborts before
    any test runs ("Timed out waiting 300000ms from config.webServer").
    Workaround: pre-build `npx vite build --outDir dist-e2e`, start `vite
    preview --outDir dist-e2e --port 1421 --strictPort --host 127.0.0.1`
    separately, then run
    `npx playwright test --config playwright.no-webserver.config.ts` (a config
    without webServer). Both configs now use `http://127.0.0.1:1421` and the
    default config's preview command passes `--host 127.0.0.1`, because on this
    host `localhost` resolves to `::1` first and the IPv4 preview then times out
    before any test runs.
  - rolap-server: `cargo run -p rolap-server` (via scripts/cargo.ps1 env) listens
    on 8081 (loopback since R1; it was `0.0.0.0` before) but returns 503 on
    /schema/list, /server/info, /xmla until
    `ROLAP_USERNAME` and `ROLAP_PASSWORD` are set (log: "server disabled").
    To make the server usable from Excel (or any XMLA client): **restart
    rolap-server with the env vars set, then enter those same credentials in
    Excel's connection dialog.** Example, verified working here:
    `set ROLAP_USERNAME=rolap` / `set ROLAP_PASSWORD=rolap` before
    `cargo run -p rolap-server`; then connect Excel to
    `http://localhost:8081/xmla` with user `rolap` / password `rolap`.
    Without them the client sees 503 = "cannot connect" even though TCP 8081
    answers; with them: no-creds request → 401, with-creds → 200.
  - `vite build` hit two real bugs in desktop code that were fixed:
    * `src/pages/Settings.vue` line 303: `` `app.log.<date>` `` — the `<date>`
      is parsed as an unclosed HTML tag; escaped it to `&lt;date&gt;`.
    * `src/components/ProfilePanel.vue`: backtick template literals ``
      class={`...`} `` are not valid Vue template attributes; converted to plain
      `class="..."` (18 sites), and moved `v-else-if` before `v-else` in
      Profile.vue; removed duplicate `:key` on `<tr>` inside `<template v-for>`
      (key belongs on the `<template>` tag only).

  **rolap-server credentials:** defaults are **Username = `studio` / Password = `s3cret`**
  (set via `ROLAP_USERNAME`/`ROLAP_PASSWORD`; `scripts/rolap-start.ps1` passes them
  through). Excel / MSOLAP must send exactly these as HTTP Basic, plus the
  `SOAPAction` header on `/xmla`. If cached/wrong credentials are in play,
  MSOLAP retries in a tight storm (~600 attempts/sec) until it hangs and crashes
  — clear `localhost:8081` from Windows Credential Manager and Power Query's
  data-source permissions first, then enter `studio`/`s3cret` on `http://localhost:8081/xmla`.
  Without env vars the whole plane returns 503 ("server disabled").
  **ClickHouse endpoint must also be set.** A server started without
  `ROLAP_CLICKHOUSE_ENDPOINT` defaults to `localhost:9000`
  (`crates/rolap-server/src/pipeline.rs`), and on Windows `localhost` resolves
  to `::1` first — so the native client connects to whatever `[::1]:9000` is
  (here: a host-native ClickHouse on PID 11708, *not* the Docker foodmart
  instance) and stalls with `os error 10060`. Symptom, verified this session:
  Excel/Power Query **connect and list cubes, dimensions, levels and measures
  fine** (that all reads the static schema model), but **dimensions show no
  members and measure cells stay empty**, because Members/Measure queries go
  through the native client and every one of them faults with the 10060.
  Fix: `set ROLAP_CLICKHOUSE_ENDPOINT=127.0.0.1:9000` before
  `cargo run -p rolap-server` (see ADR-0010). After the restart,
  `SELECT {[Product].[Brand].Members} ON COLUMNS FROM [Sales]` returned
  Brand A–E and a crossjoined `[Measures].[Unit Sales]` returned live values —
  i.e. the members and values problem was the endpoint default, not a query or
  auth issue. `scripts/rolap-start.ps1` already sets it; a hand-start must too.
  **But the endpoint was only half of it.** With the endpoint correct,
  `MDSCHEMA_MEMBERS` still rendered empty in Excel because the members rowset
  emitted `LEVEL_UNIQUE_NAME`/`MEMBER_UNIQUE_NAME` with *unbracketed* path
  segments (`[Product].Product.Brand.Brand A`), which do not join to the
  (bracketed) `MDSCHEMA_LEVELS` rowset and are invalid MDX. MSOLAP joins members
  to levels **by `LEVEL_UNIQUE_NAME`**, so a mismatch means no member attaches —
  "no members" even though rows are served. Fix (commit `deceb14`): bracket every
  segment (`[Product].[Product].[Brand].[Brand A]`), matching the eMondrian
  oracle, and align the row to the oracle (`(All)` root member + `PARENT_COUNT`/
  `DEPTH`). Also restored the `read_string` Binary branch: the native ClickHouse
  client types String columns as `Binary`, and dropping those left dimensions
  empty even though the connector answered rows.
  Connected-Excel verification note: the modern PQ *"SQL Server Analysis
  Services"* connector (Get Data → Database) can stall on
  *"Loading .Net Framework…"* for minutes on cold JIT, and an active **X-VPN**
  on this host makes it worse — so the live UIA/Excel confirmation can time out
  even though the server answers correctly. Verify the server directly instead:
  `test-workspace/scripts/discover-probe.ps1 -RequestType MDSCHEMA_MEMBERS
  -Restrictions '<RestrictionList>…<DIMENSION_NAME>Product</DIMENSION_NAME>…</RestrictionList>'`
  (the server log records every `xmla request`/response with `body_head`, so a
  real Excel session can be diagnosed from the log without the GUI).

  **Rowset shape is a contract, and the client reads it positionally.** Two
  more Excel failures came from the served schema, both reported as
  *"error on the rowset store … the schema of the store declared that a column
  never contain null values but a null value specified"* — a message that says
  nothing about which rowset is wrong, so read the log for the **last**
  `xmla request` and start there:

  1. `DISCOVER_DATASOURCES` omitted `ProviderType` and `AuthenticationMode`
     (both in the oracle), so the store had a null in a non-nullable column and
     the connection died while *opening* — before any cube rowset. Ours now
     emits `MDP` / `Authenticated` (the oracle says `Unauthenticated`; we answer
     401 with a Basic challenge, so that would be a lie).
  2. `MDSCHEMA_LEVELS` emitted `DESCRIPTION` before `CUSTOM_ROLLUP_SETTINGS`,
     out of `xsd:sequence` order. A positional reader put an empty string into
     an `xsd:int` column → the same null error, one step later, as soon as the
     pivot field list asked for levels.

  ADOMD tolerates both: it builds a `DataSet` from *our* schema, so an all-OK
  `adomd-probe.ps1` run does not mean MSOLAP will accept the rowset. Check the
  shape against the oracle instead with
  `test-workspace/scripts/rowset-diff.ps1` (missing **and** invented columns),
  and rely on `every_served_rowset_emits_its_columns_in_xsd_order` in
  `rolap-xmla` for the order check across all 27 advertised rowsets. Keep the
  two in step: adding a rowset column means adding it to the oracle's order.

  **Confirmed in Excel (2026-11-07):** with the `DISCOVER_DATASOURCES` columns
  and the `MDSCHEMA_LEVELS` order fixed, the PivotTable connects, lists the
  cube, and shows Product and Time members. `rowset-diff.ps1` reports MATCH for
  16 of 17 rowsets; the exception is `DBSCHEMA_COLUMNS`, where we serve the
  28-column OLE DB set and eMondrian serves 13 of those columns, spelling
  `COLUMN_HASDEFAULT` as `COLUMN_HAS_DEFAULT`. Left alone deliberately — no
  captured client asks for it — but it is the rowset to reconcile if one ever
  does.

  **The pivot-cache refresh statement is a contract of its own.** Excel
  refreshes a pivot cache with

  ```
  SELECT NON EMPTY Hierarchize(AddCalculatedMembers({DrilldownLevel({[Product].[All Products]})}))
  DIMENSION PROPERTIES PARENT_UNIQUE_NAME ON COLUMNS FROM [Sales]
  CELL PROPERTIES VALUE, FORMAT_STRING, LANGUAGE, BACK_COLOR, FORE_COLOR, FONT_FLAGS
  ```

  and three things in it were wrong here in turn: it failed to parse
  (`Failed to parse MDX: … Hierarchize`, because `FORMAT_STRING` lexes as a
  keyword and `DrilldownLevel` only accepted two arguments); it then returned
  the children without the `(All)` tuple; and it returned **no cells** because
  no axis named a measure. What the oracle capture
  (`%TEMP%\x-mdset-ref2.xml`, 2026-11-07) pins:

  - `Hierarchize` / `AddCalculatedMembers` are identity wrappers (no calculated
    members exist, and the sets are already hierarchical), and the
    one-argument `DrilldownLevel(set)` is the members **plus** their children —
    the `(All)` tuple first, then the first real level, each child carrying
    `PARENT_UNIQUE_NAME = [Product].[All Products]`.
  - `DIMENSION PROPERTIES` and `CELL PROPERTIES` are read positionally, like a
    rowset schema: `PARENT_UNIQUE_NAME` is declared in `HierarchyInfo`
    **after** `DisplayInfo` and emitted on every member that has a parent (the
    `(All)` member has none and omits the element); the requested cell
    properties are declared in `CellInfo` in the order the client asked, and
    only `Value`, `FormatString` and `FontFlags` are materialized per cell —
    `Language`/`Back_COLOR`/`ForeColor` stay declared-only.
  - a query with no measure on any axis evaluates the cube's default measure
    (the first aggregatable one), so the cellset has one cell per tuple instead
    of none. This is MDX semantics, not an Excel quirk.

  **A second measure is where a 200 OK can still crash Excel.** Adding
  `[Measures].[Store Sales]` beside `[Measures].[Unit Sales]` killed MSOLAP
  while the server answered 200 with a well-formed SOAP body, because the
  `MDDataSet` is a *positional* contract: the tuple space must equal the cell
  count. Five defects, each pinned by a unit test (D1–D5):

  - **D1** axis tuples were deduped only *consecutively*, so with two axes every
    tuple repeated once per row of the other axis. `build_axes` now keeps the
    **distinct** hierarchy tuples.
  - **D2** `CellOrdinal` followed SQL row order, i.e. axis 0 slowest. The
    oracle's cells are equal in pairs (`31,31,3,3,20,20,8,8`), which is only
    true when **axis 0 varies fastest**; `build_cells` now assigns mixed-radix
    ordinals over the axis tuples.
  - **D3** a measures set on an axis was dropped from the tuple while its values
    were multiplied into the cells — a 2×12 tuple space with 12 cells, the
    reported crash. `[Measures]` is a tuple member at
    `RelPlan::axis_measure_position`, expanded by `expand_measures`.
  - **D4** a `WHERE` member produced no `SlicerAxis` and was not declared in
    `AxesInfo`. `build_slicer` emits it; with no `WHERE`, `AxesInfo` keeps an
    empty `<AxisInfo name="SlicerAxis"/>` and `Axes` carries no element.
  - **D5** a `WHERE` measure did not select the measure: lowering always used
    the cube default. `lower()` collects measures from the slicer too, so
    `measure_columns` is exactly `[X]`.

  Every tuple therefore carries exactly one `<Member>` per hierarchy declared
  for its axis, a combination the query did not return stays an empty cell (no
  `<Value>`, so later ordinals never shift), and a cell's number format comes
  from *its* measure, never from measure 0. A 200 OK is not evidence of parity:
  replay with `test-workspace/scripts/execute-probe.ps1 -Name crash3
  -Statement $mdx -ExtraProperties "<Format>Native</Format><Dialect>MDX</Dialect>"`
  and compare `%TEMP%\crash3-ref.xml` (oracle) with `%TEMP%\crash3-ours.xml` —
  `HierarchyInfo`, tuple counts per axis, member order and `<Cell>` count.

  **A second field in Rows re-opens the same null-column failure, and a second
  Rows field is not the only way to get one populated Values column.** Two more
  contracts, both verified live on 2026-11-09:

  - An **empty group path is the hierarchy's `(All)` member on any axis.**
    `CrossJoin(DrilldownLevel(Product), DrilldownLevel(Time))` legitimately has
    a row that groups nothing on Product, and the oracle emits
    `[Product].[All Products]` for it. Emitting a blank member instead
    (`<UName></UName>`, `Hierarchy="Time"` *unbracketed*) is what MSOLAP reports
    as "a column can never contain null values". One hierarchy hid the bug
    because `all_when_empty` chose `(All)` when the axis had exactly one; the
    second hierarchy removed that path. `member_from_path` therefore returns
    `Member::all` unconditionally, `Member::empty` brackets its hierarchy, and
    `encode_member` brackets `Hierarchy` so it always binds to the
    `<HierarchyInfo name="…">` the encoder declares. Axis order is the MDX
    `CrossJoin` order, not first-seen order (`union_group_cols` takes the widest
    branch first).
  - A **measures-only axis** (`{[Measures].[A], [Measures].[B]} ON COLUMNS` —
    Excel's Values field) has no group columns, so every row maps to the same
    empty hierarchy tuple. `BuiltAxis::tuple_index` is keyed by *hierarchy*
    tuple and its values are the axis tuple indexes per measure, so it must be
    a single entry `[[0, 1, …]]`. Built per measure (`[[0], [1]]`) every measure
    read `[0]`, wrote ordinal 0, and the last one won: Excel showed one
    populated column carrying the *wrong* measure and left the others empty.
  - `MDSCHEMA_PROPERTIES` honours `PROPERTY_TYPE`. Excel asks with type 1
    (member properties) per hierarchy and with type 2 (cell properties); the
    intrinsic list is type 2 only, so type 1 — and a bare request — answer
    **empty**, exactly as the oracle does. Answering the 16 rows regardless
    gives a member-property request cell properties it cannot bind.


Before any desktop code change, write `docs/DISCOVERY.md` answering D-01→D-15
in `plans/DESKTOP-UI-SPEC.md` §3.2.


## Local environment: WSL

The project docs assume a dedicated WSL distribution named `rolap` with
commands prefixed `wsl -d rolap --` (see `crates/rolap-test-harness`
docs for examples). **That distro does not exist here**; the Windows-native
environment (§0 above) remains the default for building and testing.

There is, however, **`ubuntu26`** (Ubuntu 26.04.1 LTS, x86-64, systemd running),
used as the *remote server* for R5 work — a genuinely different host from the
manager, which is the point. Verified 2026-11-12:

- Run WSL commands as root (`wsl -d ubuntu26 -u root -- ...`) to avoid a sudo
  prompt on a machine whose password is not in the repo. The service still runs
  as the `rolap` user, exactly as `docs/DEPLOYMENT.md §3` describes.
- **Do not build with the rustup shims.** Inside the repo, `/root/.cargo/bin/cargo`
  fails with *"the 'cargo' binary, normally provided by the 'cargo' component,
  is not applicable to the 'stable-...' toolchain"* — it re-resolves
  `rust-toolchain.toml` (which names `rustfmt`/`clippy`) and that resolution
  fails here even after a clean toolchain reinstall. Name the toolchain's own
  bin directory instead:
  ```powershell
  wsl -d ubuntu26 -u root -- env `
      PATH=/root/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin:/usr/bin:/bin `
      CARGO_TARGET_DIR=/root/rolap-target bash -c "cd /mnt/f/MyProjects/ROLAP && cargo build -p rolap-server -j 6"
  ```
- **Do not pass `$PATH` through the PowerShell -> `wsl.exe` boundary.** The
  Windows PATH is injected into the argument and bash then word-splits it
  (`export: 'Files/coreutils/bin:/mnt/c/Program': not a valid identifier`). Set
  `PATH=` explicitly, as above, or run a script file.
- **Keep build artifacts off `/mnt/f`.** `CARGO_TARGET_DIR=/root/rolap-target`
  avoids 9p for hundreds of thousands of intermediate files; sources still read
  fine over 9p.
- **The first build is network-bound.** rustup's toolchain download and the
  crate index took minutes at ~165 KB/s here; copying
  `%USERPROFILE%\.cargo\registry\{cache,index}` into `/root/.cargo/registry/`
  first saves ~300 MB of download.
- `scripts/install-rolap-wsl.sh` performs the `DEPLOYMENT.md §3` install, and
  `scripts/test-e2e-wsl.ps1` runs `e2e/live` against it over HTTPS with the
  certificate verified (6 passed, 2026-11-12).
- **A WSL distribution stops ~19 s after its last `wsl.exe` client exits**, and
  boots again on the next call. Because the unit is `enabled`, that reads in the
  journal as a clean `Stopping`/`Stopped` then `Starting` — it is the distro
  going away, not something restarting your service. Two consequences: a wait
  loop that spawns `wsl.exe` per attempt races the teardown and can log a healthy
  unit as `000` for its whole budget, and anything that talks to the server from
  Windows (Playwright, Excel) can find it gone mid-run. Hold the distro open with
  one long-lived client (`wsl ... -- bash -c 'sleep 900'`) for the duration.
- **Never pass a multi-line shell script through `wsl.exe` from PowerShell 5.1.**
  `$(...)`, `%{...}` and parentheses get mangled into a bash syntax error that
  reads like the server being down. Write the script to `%TEMP%` (LF endings) and
  run it as `wsl ... -- bash /mnt/c/.../script.sh`.

If you do create the `rolap` distro, update this section and `Task-List.md` to
say so.

## Quick command reference

Scripts in `scripts/` wrap the Windows-specific setup (Rust not on PATH, the
MSVC environment for crates that compile C, cargo `-j 2` to avoid an OOM on
`rolap-test-harness`) so you do not have to retype it. Run any of them with
`powershell -ExecutionPolicy Bypass -File scripts/<name>.ps1`.

| Task | Command |
|---|---|
| **Start everything** (Compose + server + Vite + client) | `scripts/rolap-start.ps1` — add `-Stop` to tear down, `-SkipInfra` if the containers are already up |
| Full verification gate | `scripts/verify.ps1` — fmt, clippy, Rust tests, `vue-tsc`, frontend tests, build, Playwright |
| Smoke-check the control plane | `scripts/test-control-plane.ps1` — the three auth outcomes plus a live L4 validation |
| Check the remote server's control plane (capabilities, `/logs/app`, TLS, startup refusal) | `test-workspace/scripts/remote-server-probe.ps1` — `-CheckRefusal` for the bind policy, `-Cacert` for HTTPS with verification on (spec `plans/archive/REMOTE-SERVER-SPEC.md` §1/§2/§4); needs no test cluster |
| Run the member harness vs the live stack | `scripts/test-harness.ps1` — `-TestTarget <name>` for one target |
| Check the **real Excel client** end to end | `scripts/test-excel-compat.ps1` — MSOLAP preflight, an eMondrian control, then a real MDX query through `/xmla`. Needs Excel + a registered MSOLAP + a GUI session, so it is deliberately *not* in `verify.ps1`. `-NoUi` skips the Excel UI drive |
| Start just the Vite dev server | `crates/rolap-desktop/scripts/start-vite.ps1` |
| Build + launch just the desktop client | `crates/rolap-desktop/scripts/run-desktop.ps1` (`-SkipBuild` to reuse the binary) |
| Build everything | `cargo build` |
| Unit tests | `cargo test --workspace` |
| Lint | `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings` |
| Bring up compatibility environment | `docker compose -f test-workspace/docker-compose.test.yml up -d emondrian foodmart-db clickhouse` |
| Run the compatibility/harness suite | `cargo test --manifest-path test-workspace/Cargo.toml` |
| Review golden-file changes | `cargo insta review` (run with CWD=`test-workspace`) |
| Run the server locally | `cargo run -p rolap-server` (bare invocation = `run`; `--help` lists `init` / `check-config` / `service`) |
| Prove a server config before starting it | `target\debug\rolap-server.exe check-config --config <path>` - exit `2` means it would refuse to start, one line per problem; credentials missing is a warning, not a failure (SPEC §3.3) |
| Prepare a machine for the server | `rolap-server init` - creates the data/log directories and writes a commented `rolap.toml` only when none exists (never overwrites, never writes a credential) |
| Install `rolap-server` as a Windows service | Elevated: `packaging/install-windows-service.ps1 -Config <path> -EnvPath <path>` (`-CredentialsPath` is an alias); `-Uninstall` removes it. On Linux install `packaging/rolap-server.service` and `systemctl enable --now rolap-server` |
| Install `rolap-server` in WSL (remote-server testing) | Build the Linux binary first, then `wsl -d ubuntu26 -u root -- bash scripts/install-rolap-wsl.sh`; add `-SkipSuite`/`-KeepRunning` via `scripts/test-e2e-wsl.ps1` to exercise it. `docs/DEPLOYMENT.md §3` is the guide being followed |
| Live e2e against that WSL deployment | `powershell -ExecutionPolicy Bypass -File scripts/test-e2e-wsl.ps1` (starts the unit, exports `OLAP_E2E_LIVE_*`, runs `e2e/live` with TLS verification on, stops it) |
| Run the CLI | `cargo run -p rolap-cli -- <subcommand>` |
| Type-check frontend | `cd crates/rolap-desktop/apps/desktop; npx vue-tsc -b` |
| Build frontend | `cd crates/rolap-desktop/apps/desktop; npx vite build` |
| Desktop E2E | `cd crates/rolap-desktop/apps/desktop; npm run test:e2e` |

Raw commands still work; the prefix for Rust is
`$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"` and anything linking C
(`rolap-server`, `rolap-desktop`) needs the `vcvarsall.bat` wrapper from §0.
`cargo test --workspace` needs `-j 2` here or rustc-LLVM runs out of memory on
`rolap-test-harness`.

- **Never pipe cargo output through a PowerShell pipeline cmdlet** (`...
  | Select-Object -Last 8`, `| Select-String`, ...). The agent tool aborts on
  those pipelines at least some of the time — observed repeatedly on
  2026-10-08 with `cargo test -p rolap-xmla` — so a passing build reports
  "Tool execution aborted" and looks like a failure. **The safe pattern
  (Out-File to a temp file, then read it):**

  ```powershell
  cargo test -p rolap-xmla 2>&1 | Out-File -FilePath "$env:TEMP\out.txt" -Encoding utf8
  Get-Content "$env:TEMP\out.txt" | Select-Object -Last 5
  ```

  Same for `cargo clippy`, `cargo check`, `cargo build` and `docker logs`.
  Non-cargo commands (curl, docker ps, plain `cargo fmt`) pipe fine.

### Driving the real app (Orca computer-use)

Playwright proves the frontend against a **mocked** IPC layer. It therefore
cannot answer "does the real backend actually serve this page" — the fake bridge
answers every command from a fixture, so a broken command, a wrong endpoint or a
bad response shape all pass. For that, drive the real window.

**Use `resources\bin\orca.exe`, not the exe beside it.** The 239 MB
`%LOCALAPPDATA%\Programs\orca\Orca.exe` is the Electron *app*. Run as a CLI it
hits the single-instance lock, prints one warning, and exits with **no JSON at
all** — so every command appears to do nothing:

```powershell
# orca is NOT on PATH, and the directory that contains it holds the GUI binary.
$cli = "$env:LOCALAPPDATA\Programs\orca\resources\bin\orca.exe"

& $cli computer capabilities --json 2>$null
& $cli computer list-apps --json 2>$null
& $cli computer get-app-state --app <bundle-or-pid> --restore-window --json 2>$null
```

- **Always pass `2>$null` and read stdout only.** `orca status` and every
  `computer` subcommand emit WSL/gh/pty/single-instance warnings on stderr. They
  are noise; letting them mix into the JSON makes a working command look broken.
- **Always pass `--restore-window` to `get-app-state`.** Without it the screenshot
  captures whatever is in front of the target window — it will happily hand you a
  picture of your own terminal while believing it photographed the app.
- `runtime_unavailable` ("Could not connect to the running Orca app") means the
  Orca app died. Relaunch `Orca.exe` and retry; it is not a permissions problem.

**Orca not running? Use the two root scripts instead.** `scripts/capture-app-window.ps1`
screenshots the live window with `PrintWindow` + `PW_RENDERFULLCONTENT` (works
while occluded) and **never resizes it**; `scripts/app-window-click.ps1` clicks
by pixel coordinate, with `-Pin -Width -Height` to put the window at `0,0` first
so image coordinates equal screen coordinates.

Two traps these scripts exist to kill, both observed here:

- `capture-app-window.ps1` used to call `ShowWindow(SW_RESTORE)` before every
  shot. Capturing therefore *un-maximized* the window: the picture showed a
  1216x839 layout while the live window was 1936x1048, and a click computed from
  that picture landed on a different control (it opened Settings instead of a
  file row, which read as "the file is not selectable").
- The Tauri window changes geometry between two commands, so a rect read in one
  tool call and a click issued in the next disagree. Pin it, then act, then
  capture — in one command — or take the coordinates from a capture whose
  geometry you just asserted.
- `.NET MainWindowHandle` is not a reliable handle here: it can return a stale,
  titleless sibling process window, which produced black or 16x16 captures.
  Both scripts now resolve the window through `scripts/lib/app-window.ps1`
  (`Get-AppWindow`), which ranks candidates by PID and by visible /
  non-minimized / titled, restores only a minimized window, and accepts an
  explicit `-Handle`. Keep that resolver in one place: two copies is how the
  click script and the capture script drifted apart before.

**The WebView's DOM is not exposed to UIA.** The accessibility tree for
`rolap-desktop` is generic `region` nodes with no buttons, labels or text, so
element indexes are unavailable and `set-value` cannot target a field. Drive it
with **window-local coordinates** taken from the latest screenshot:

```powershell
& $cli computer click --app pid:15276 --x 703 --y 210 --json 2>$null
& $cli computer type-text --app pid:15276 --text "studio" --json 2>$null
```

Coordinates are pixels at `screenshot.scale`; the screenshots here are `scale=1`,
so pixels are action coordinates unchanged.

- **Re-read state before every action.** Indexes and coordinates go stale after
  navigation, focus change or re-render — and the window can silently change size
  between two captures (observed: 1216×839 → 1920×1040). A stale coordinate
  clicked XMLA instead of "Save & Test", which looked like the app misbehaving.
- `type-text` is reported as unverified; confirm the value in the next screenshot
  rather than assuming it landed. Use `--value-stdin` for anything secret.
- **A debug build loads `devUrl`, not `frontendDist`.** `cargo build -p
  rolap-desktop` produces a binary that fetches `http://localhost:1420`, so with
  no Vite running the window shows *"Network error — Web content"*. Start
  `scripts/start-vite.ps1` first. A `tauri build` (bundled) has no such
  dependency.
- **Never drive two `rolap-desktop` instances at once.** Coordinates are scoped to
  one window, and a second instance fights the first over `rolap.db` (libSQL) with
  `database is locked` on every command — which looks like a metadata-layer bug.
  Same reason `target\debug\rolap-server.exe` must be stopped before cargo can
  relink it on Windows.
- The window title is **"ROLAP Manager"** (from `tauri.conf.json`'s
  `productName`), while the UI and the config file say "OlapAssist Studio".
  Select the app by `pid:<id>` or the `rolap-desktop` name, not by that title.
- **`crates/rolap-desktop/OlapAssist.yaml` is the tracked, documented template;
  the app never writes it.** The app rewrites its config on every Settings
  change (`serde_yaml` drops all comments and stores credentials in clear text),
  so pointing `ROLAP_ASSIST_CONFIG` at the tracked file left the working tree
  permanently dirty and put `studio`/`s3cret` one `git add -A` away from
  version control. Both dev launchers (`scripts/rolap-start.ps1`,
  `crates/rolap-desktop/scripts/run-desktop.ps1`) now seed
  `crates/rolap-desktop/OlapAssist.local.yaml` from the template and point the
  app there; that file is gitignored. Do not "fix" a dirty `OlapAssist.yaml`
  by committing it — restore it with `git checkout --` and keep local edits in
  `OlapAssist.local.yaml`.

This is worth the effort: driving the real window is what found that the
dashboard reports **Offline against a running server** (no `credentials` block in
`OlapAssist.yaml`, and no UI to set one), and it is how the Monaco
`ref(editor)` wedge was confirmed fixed in an actual WebView rather than only in
Chrome. See `docs/USER-JOURNEYS.md`.

**Do not copy the other project's `beforeDevCommand` advice.** The layout here is
`crates/rolap-desktop/tauri.conf.json` with the frontend in
`crates/rolap-desktop/apps/desktop` and `devUrl` on **1420**, and Tauri runs the
hooks with the working directory already set to `apps/desktop`. So the hooks are
bare `npm run dev` / `npm run build`; `npm --prefix apps\desktop ...`
double-nests and fails with ENOENT. Verified here, not inherited.

### Debugging XMLA clients (Excel / MSOLAP)

An XMLA client is stateful — what MSOLAP asks next depends on the *previous*
answer — so a failure like Excel's `0x800A03EC` cannot be diagnosed from one
response in isolation. Capture the conversation instead:

- `scripts/xmla-proxy.py` — logging proxy with response substitution
  (`--sub-rt`, `--sub-file`, `--sub-keep-rows`, `--sub-drop-rows`). Sans this,
  "which answer changes the client's behaviour" is guesswork.
- `test-workspace/scripts/discover-probe.ps1` / `execute-probe.ps1` — replay one
  `Discover`/`Execute` against eMondrian and rolap-server, then diff.
- `test-workspace/scripts/rowset-diff.ps1` — the whole surface at once: every
  served rowset's column set against the oracle, reporting columns we **omit**
  and columns we **invent**. Run it after any change to `discover.rs`.
- `test-workspace/scripts/adomd-probe.ps1` — read every rowset through the real
  ADOMD.NET client. Passing rules out auth/transport/XML problems; it does not
  prove MSOLAP will accept the shape (ADOMD builds a `DataSet` from our own
  schema), so pair it with `rowset-diff.ps1`.
- `test-workspace/scripts/excel-vba-probe.ps1` — run the provider probe *inside*
  `EXCEL.EXE`. MSOLAP refuses `CreateInstance` from PowerShell here with
  `0xC1030001`, so a PowerShell-side ADO test measures nothing.
- `test-workspace/scripts/excel-pivot-probe.ps1` — one PivotTable call variant
  per process, reporting the exact failing step.
- `test-workspace/scripts/excel-pivot-e2e.ps1` — the acceptance test.

Full usage, plus the pivot-cache traps (`xlCmdCube = 1`, no
`BackgroundQuery` on a cube connection, refresh via `OLEDBConnection.Refresh`),
is in [`test-workspace/README.md § Diagnostics`](test-workspace/README.md#diagnostics-xmla--excel-interop).
When you learn a new trap in this area, add it there rather than only in a
commit message — the next person hits the same wall.

### Desktop E2E

`crates/rolap-desktop/apps/desktop/e2e/` holds regression tests for the bugs the
centralized log caught, organized as journeys rather than one flat spec per page:

- `e2e/harness/ipc.ts` — the fake Tauri IPC bridge. It records every command,
  its arguments and its outcome, plus console errors, unhandled rejections, and
  everything forwarded to `log_frontend_event`. Failures are JSON-safe data
  (`fails('...')`) because `addInitScript` serializes its argument — a real
  `Error` would arrive as `{}` and the command would resolve instead of
  rejecting, silently inverting the test.
- `e2e/harness/fixtures.ts` — named backend states (`populated`,
  `connection-probe-fails`). A journey starts from a state, not from inline
  JSON, so a test reads as a situation. `withFixture` overrides one command
  without leaving everything else undefined.
- `e2e/harness/journey.ts` — `startJourney`, `openPage` (waits on a real invoke
  rather than a timeout, so assertions never race the app's first data load),
  and the shared invariants: `assertJourneyInvariants`,
  `assertErrorWasLogged`, `assertNoSecretLeaked`.
- `e2e/journeys/*.spec.ts` — one spec per user area, numbered `J<n>`, each test
  ending in the shared invariants so a failure names the journey that broke.

The app is a Tauri shell, so the suite runs the real components in a browser
against that fake bridge. It serves a **built** bundle rather than the dev
server, on port 1421. The **real** Monaco is the default, because it is what
ships and it is the most likely place for a freeze to live. Run
`OLAP_E2E_MONACO=stub npx playwright test` for the cheap stub instead.

Do **not** select the real editor by setting that variable to an empty string:
Windows drops an empty environment variable at process creation, so the build saw
it as unset and produced a stub bundle while the run reported success against "the
real editor". Both modes must be checked by confirming the build, not by trusting
the flag — `Select-String dist-e2e/assets/*.js '__E2E_EDIT__'` finds the stub hook
when a stub bundle was produced.

When a component throws during render, read the log first (§ Centralized
logging), then add a test here: that is the failure mode these tests exist for.

### Starting the desktop app with the Tauri CLI

The Tauri CLI is installed in the frontend workspace
(`@tauri-apps/cli` 2.12.x), and `tauri.conf.json` lives one level up in
`crates/rolap-desktop/`. Run the CLI from there:

```powershell
# Dev: runs `npm run dev` (Vite on :1420) then opens the window against devUrl.
cd crates/rolap-desktop
npx --prefix apps/desktop tauri dev

# Release build + installers.
npx --prefix apps/desktop tauri build

# Debug binary without bundling installers - the fastest way to prove the
# config, frontendDist and Rust build all line up.
npx --prefix apps/desktop tauri build --debug --no-bundle

# Environment / version report.
npx --prefix apps/desktop tauri info
```

Two traps in that config, both fixed here and worth knowing before changing it
again:

- **The hooks run with CWD set to `apps/desktop`,** not the config directory.
  So `beforeDevCommand`/`beforeBuildCommand` must be bare `npm run dev` /
  `npm run build`. `npm --prefix apps\desktop ...` double-nests and fails with
  ENOENT; `cd apps\desktop && ...` is not interpreted as a shell here; and
  `pnpm --dir` fails to canonicalize.
- **`frontendDist` is resolved relative to `tauri.conf.json`,** so it is
  `apps/desktop/dist`. It was `../apps/desktop/dist`, which pointed one level
  above the real bundle.
- The frontend is an **npm** project (`package-lock.json`). Do not reintroduce
  `pnpm` here: it creates its own lockfile and store alongside the npm ones.

Verified: `tauri info` reports the corrected `frontendDist`, and
`tauri build --debug --no-bundle` gets past the hook (Vite built) into the Rust
compile. A **full `tauri build` now finishes here** (2026-11-13): MSI
`ROLAP Manager_0.1.0_x64_en-US.msi` (9.46 MiB) and NSIS
`ROLAP Manager_0.1.0_x64-setup.exe` (7.56 MiB) landed in
`target/release/bundle/`. Earlier runs stalled with no compiler children and
were mis-recorded as an environment defect; the same command with the same
config completes, so a stalled `cargo` under `tauri build` means *wait longer*
(6m08s for the debug bundle), not *impossible*. See `docs/reports/M7.md §7`.

`scripts/rolap-start.ps1` remains the better entry point for day-to-day work —
it also brings up ClickHouse, rolap-server and Vite in the right order. Use the
CLI directly when you specifically want Tauri's own dev loop or an installer.

## Future work (desktop query console)

- **True server-side query cancellation**: the frontend Cancel currently
  detaches from the in-flight request (`cancelled` flag in the `queryTabs`
  store, late responses discarded). Needs a `cancel_query` Tauri command
  wired to `rolap-connector::clickhouse::cancel` (server-side query id is
  already generated per execution) so Cancel also kills the ClickHouse query.
- **Workspace persistence in `OlapAssist.yaml`**: open tabs, saved queries,
  and history currently persist to WebView localStorage. The professional
  path is a `workspace:` section in `OlapAssist.yaml` with
  `get_workspace`/`save_workspace` Tauri commands (same pattern as the
  existing config commands in `crates/rolap-desktop/src/commands/mod.rs`).
- **Results virtualization**: the results grid renders at most 500 rows
  client-side (full data stays available for CSV export). Beyond that, use
  server-side pagination or a virtualized grid.

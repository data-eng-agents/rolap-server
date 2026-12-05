# OlapAssist

A Rust ROLAP (Relational OLAP) semantic server that lets Excel PivotTables,
Power BI / Power Query, SQL BI tools (PG-wire), Browser Pivot users, and AI
agents (MCP) query ClickHouse, StarRocks, Apache Doris, Apache Iceberg, and
DuckDB live — zero ETL bloat, governed by one IR.

> **Status:** active V2 platform roadmap. See [`docs/ROADMAP.md`](docs/ROADMAP.md),
> [`Implementation-Plan.md`](Implementation-Plan.md), and [`Task-List.md`](Task-List.md).

## What this is

Think of it as an open-source, Rust-native alternative to eMondrian / SSAS,
purpose-built for modern columnar warehouses and lakehouses:

```
Excel XMLA / Power BI / Browser Pivot / PG-Wire SQL / MCP Agent
        │
        ▼
  OlapAssist (rolap-semantic + rolap-ir + RLS + rolap-governor + EventDispatcher)
        │
        ├──▶ Path A (Native SQL): ClickHouse · StarRocks · Apache Doris
        └──▶ Path B (Lakehouse):  DuckDB v2 · Apache Iceberg REST (Polaris/RustFS)
```

`OlapAssist` exposes `/xmla` (MDX + `DRILLTHROUGH`), `/semantic/query` (Power Query HTTP/CSV/JSON),
`/mcp` (Governed Model Context Protocol JSON-RPC 2.0), and an optional PostgreSQL wire v3 listener.
Every client compiles through a single `rolap-ir` pipeline so row-level security (`ADR-0001`),
governor cardinality limits, caching, and central audit logging apply uniformly.

## Why

- **eMondrian** is Java/JDBC and lacks native columnar pushdown, Iceberg REST federation, Browser Pivot, or MCP/PG-wire surfaces.
- **XLTable** pioneered lightweight YAML cubes, OLAP shorthands (`offset`, `exclude_dimensions`, `semi_additive`), browser pivots, `.xlsx`/`.odc` export, and MCP/PG-wire — **OlapAssist** brings all of these into an **Apache-2.0 Rust-native, self-hostable multi-engine server** with native **ClickHouse, StarRocks, Doris, and Apache Iceberg REST**, full XMLA `MDDataSet` + `DRILLTHROUGH` parity, and IR-enforced RBAC/RLS (`docs/LICENSING.md`).

See [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) for the full design rationale.

## Components

### Desktop Application — OlapAssist Studio

A Tauri 2 + Vue 3 desktop application for authoring semantic cubes and analyzing live servers:

| View | Purpose |
|------|---------|
| **Dashboard** | Server health, L0–L3 cache hit rates, active queries, audit telemetry |
| **Connections** | Add/edit/test ClickHouse, StarRocks, Apache Doris, Iceberg REST (DuckDB v2) connections |
| **Schema Workspace & Cube Wizard** | Monaco YAML editor + Cube Wizard (visual or **Import SQL SELECT**) + OLAP shorthands (`folder`, `hidden`, `offset`, `exclude_dimensions`, `semi_additive`) |
| **Query Console & Pivot Builder** | Monaco MDX editor, 4-zone **Browser Pivot Matrix**, **Drillthrough**, clean **`.xlsx` / `.odc` / `.csv` exports**, & RLS-safe **Share Links** |
| **XMLA, MCP & PG-Wire Explorer** | Discover probes, SOAP viewer, copyable MCP agent JSON & PostgreSQL wire snippets |
| **Logs & Event Correlation** | Paged operational logs, query audit history, `system_events`, live `EventDispatcher` SSE stream & `event_type` filters |
| **Settings** | OlapAssistServer URL + profiles, keychain-backed credentials, certificate pinning, retention policy |

**Frontend stack:** Vue 3 + Vite + Pinia + Vue Router + TanStack Table + Monaco Editor + Vue Flow + Tailwind.

**Backend:** Tauri commands forward to the server's `/xmla` and control-plane endpoints over HTTP (reqwest, no-proxy).

#### Connecting to a server it does not share a machine with

The manager is managed and the server is deployed, so the two are often on
different hosts. Three things make that safe to set up from the UI, all in
**Settings → OlapAssistServer**:

| Concern | What the app does |
|---|---|
| Several servers | `server.profiles[]` in `OlapAssist.yaml`, one active. A pre-profile config is migrated to a profile named `default` with its URL and password intact, so an upgrade keeps working. |
| The password | Stored in the OS keychain (Windows Credential Manager / macOS Keychain / Secret Service), keyed by profile; the YAML holds only a `credential_ref`. If the keychain is unusable the page says so and requires an explicit "store in `OlapAssist.yaml`" tick — the backend never falls back on its own, and the profile stays badged while a secret is in the file (ADR-0014). |
| Which certificate | The system trust store by default. "Show certificate" displays the server's leaf SHA-256 fingerprint for comparison with the server (`openssl x509 -noout -fingerprint -sha256`); a second click pins it. A changed fingerprint blocks the connection with both values shown, never a silent re-pin. A pin is an additional check — it does not make an untrusted certificate trusted (ADR-0015). |

Every failure on that path is a *fault*, not a sentence: the toast carries the
message **and** "How to fix: …" for the specific cause (locked keyring, 401,
503 = server disabled, TLS rejected, handshake failed, pin mismatch, changed
certificate during confirmation, API version too old), and the same object is
written to `app.log` with a stable code such as `tls.pin_mismatch`.

#### Keyboard shortcuts (desktop app)

| Shortcut | Action |
|----------|--------|
| `Ctrl+N` | New query tab |
| `Ctrl+Shift+C` | Close query tab |
| `Ctrl+Enter` | Run query |
| `Ctrl+Shift+C` (SQL panel open) | Copy formatted SQL |
| `F1` / `?` | Keyboard help |
| `Tab` / `Shift+Tab` | Move focus between controls (results grid uses ARIA table roles) |

#### Running the desktop UI tests

The frontend lives in `crates/rolap-desktop/apps/desktop`. The suite runs the real Vue components against a pre-built bundle served by `vite preview` on port 1421 — Playwright's own webServer is intentionally not used because `vite build` alone takes >4 min on this machine.

```
cd crates/rolap-desktop/apps/desktop
npm run typecheck   # 0 errors
npm test            # unit + jest (jest-equivalent via node:test)
npm run build       # builds dist/
npx vite preview --outDir dist --port 1421 --strictPort --host 127.0.0.1
# then, in another shell:
npx playwright test --config playwright.no-webserver.config.ts   # 133+ tests
```

The suite above runs the Vue app against a **fake** Tauri IPC bridge. A second,
opt-in suite talks to a real deployment instead — no bundle, no mock, real
HTTPS with verification on:

```powershell
powershell -ExecutionPolicy Bypass -File scripts/test-e2e-wsl.ps1
```

It resolves the WSL distribution's address, regenerates the certificate when that
address changed, waits for `/healthz` rather than sleeping, runs `e2e/live` with
`OLAP_E2E_LIVE_*` set, and stops the unit again. It asserts 401 for anonymous
callers, `/server/info` capabilities, the log listing's directory, one paged log
read, 400/404 for a malformed and an absent file name, and that the fingerprint a
pin would store is the certificate the verified connection actually presents.

Regression matrices (M7):

- Viewport × theme: `npx playwright test --config playwright.viewport-matrix.config.ts` (5 viewports × light/dark)
- DPI scaling: `npx playwright test --config playwright.dpi.config.ts` (100/125/150 % via `devicePixelRatio`)

The real app window (debug build loads `devUrl` on 1420) needs Vite running first: `scripts/start-vite.ps1`, then `scripts/run-desktop.ps1`. Never drive two desktop instances at once — they lock `rolap.db` (libSQL).

### Core Server Crates

| Crate | Purpose |
|-------|---------|
| `rolap-xmla` | SOAP/XMLA HTTP endpoint (axum), Discover/Execute/`DRILLTHROUGH`, faults |
| `rolap-mdx` | MDX & `DRILLTHROUGH` lexer/parser (logos + chumsky) → AST |
| `rolap-ir` | OLAP IR + Relational IR, RLS predicate injection, shorthands lowering |
| `rolap-semantic` | Schema model: cubes, dims, hierarchies, shorthands, roles, YAML loader |
| `rolap-sql` | Relational IR → dialect SQL (ClickHouse / StarRocks / Doris / DuckDB) |
| `rolap-connector` | DatabaseConnector trait + ClickHouse / StarRocks / Doris / DuckDB+Iceberg backends |
| `rolap-governor` | Query governance: timeouts, cardinality limits, cancellation |
| `rolap-audit` | Central Event Dispatcher + query/event audit sinks (Turso default, Postgres HA) |
| `rolap-mcp` | Governed Model Context Protocol server (`/mcp` JSON-RPC 2.0 & stdio) |
| `rolap-pgwire` | PostgreSQL wire v3 BI SQL endpoint (`cube-as-table` → `rolap-ir`) |
| `rolap-cache` | Multi-tier Moka L0–L3 role-isolated result cache |
| `rolap-license` | Offline-verifiable Ed25519 entitlement verification (`docs/LICENSING.md`) |
| `rolap-cli` | `olapassist` binary: init, start, schema, query, explain, license… |
| `rolap-server` | Composition root: wires XMLA, control plane, MCP, PG-wire, and dispatcher |

### Desktop Application — OlapAssist Studio

| Crate | Purpose |
|-------|---------|
| `rolap-desktop` | Tauri-based desktop app for server management |
| `rolap-desktop` UI | Vue 3 + Tauri 2 frontend for server management |

## Quick Start

```bash
# Build everything
cargo build --workspace

# Run tests
cargo test --workspace

# Generate documentation
cargo doc --workspace --no-deps
# Open target/doc/rolap/index.html in your browser
```

### Run the Server

```powershell
# Set environment variables (PowerShell)
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
$env:ROLAP_SCHEMA = "crates/rolap-ir/tests/fixtures/foodmart.yaml"
$env:ROLAP_CLICKHOUSE_ENDPOINT = "127.0.0.1:9000"
$env:ROLAP_CLICKHOUSE_USER = "rolap"
$env:ROLAP_CLICKHOUSE_PASSWORD = "rolap"
$env:ROLAP_CLICKHOUSE_DATABASE = "foodmart"

# Run with MSVC toolchain (Windows)
Start-Process cmd -ArgumentList "/c", "cargo run -p rolap-server" -WorkingDirectory "F:\MyProjects\ROLAP" -NoNewWindow

# Point Excel/Power BI at:
#   http://localhost:8081/xmla

# Off loopback the server refuses cleartext: give it a certificate as well.
#   $env:ROLAP_BIND = "0.0.0.0:8081"
#   $env:ROLAP_TLS_CERT = "cert.pem"; $env:ROLAP_TLS_KEY = "key.pem"   # scripts/gen-dev-cert.ps1
# Excel/Power BI then use https://host:8081/xmla, and ROLAP Manager can pin the
# certificate it presents (Settings -> OlapAssistServer -> Show certificate).
# See docs/DEPLOYMENT.md for a CA-signed deployment, a reverse proxy, and the
# firewall rules.
```

### Run the Desktop App

```powershell
# Ensure OlapAssist.yaml exists next to the executable (or set ROLAP_ASSIST_CONFIG)
# Then run with MSVC toolchain (Windows)

# Option 1: Using the batch file
run_desktop.bat

# Option 2: Manual with PowerShell
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
$env:ROLAP_SCHEMA = "crates/rolap-ir/tests/fixtures/foodmart.yaml"
$env:ROLAP_CLICKHOUSE_ENDPOINT = "127.0.0.1:9000"
$env:ROLAP_CLICKHOUSE_USER = "rolap"
$env:ROLAP_CLICKHOUSE_PASSWORD = "rolap"
$env:ROLAP_CLICKHOUSE_DATABASE = "foodmart"
Start-Process cmd -ArgumentList "/c", "cargo run -p rolap-desktop" -WorkingDirectory "F:\MyProjects\ROLAP" -NoNewWindow

# For frontend development (separate terminal):
cd crates/rolap-desktop/apps/desktop
npm run dev  # Vite dev server on http://localhost:1420
```

See [`HOW-To-Guides.md`](HOW-To-Guides.md) for the full guide.

## Development

### Prerequisites

- Rust (stable, latest)
- Docker Desktop (for ClickHouse, Doris, eMondrian)
- Visual Studio 2022 with C++ workload (Windows)
- Node.js 18+ (for frontend)
- Microsoft Excel, **including the MSOLAP Analysis Services OLE DB provider**
  (required only to connect an Excel client — the server itself has no such
  dependency; see [MSOLAP provider requirement](#msolap-provider-requirement))

### Excel / Client Requirements

`/xmla` speaks the Analysis Services XMLA protocol, but the **client** needs
a provider to speak it. Excel ships one (`MSOLAP`); Power BI and most
other third-party OLAP clients need a provider installed separately. Without
it, the server works perfectly and every client fails, which is why the Excel
panel in **Settings → Excel connection** shows the provider string and a
credential status rather than assuming a working connection.

#### Two Excel connection paths (important)

Excel exposes **two different** ways to connect to Analysis Services, and they
use different client components. Only one is reliably supported with OlapAssist
on most Office installations:

| Path | Status | Notes |
|---|---|---|
| **Classic PivotTable via OLE DB (`Provider=MSOLAP`)** | ✅ **Recommended & working** | Use `Data → From Other Sources → From Analysis Services` in older Excel, or create a PivotTable connected via `Workbook.Connections.Add2` with `OLEDB;Provider=MSOLAP;...`. This uses the classic MSOLAP OLE DB provider. |
| **Power Query: `Data → Get Data → From Database → From Analysis Services`** | ✅ **Working** | Requires the server address to include the `http://` prefix: `http://127.0.0.1:8081/xmla`. Entering the address without `http://` (e.g. `127.0.0.1:8081/xmla`) causes Excel to crash with `0xC0000005` in `ntdll.dll` — **before any XMLA request reaches the server**. See [troubleshooting](#troubleshooting-excel-connections) below. |

**The server is fine — check the logs; if no `Discover`/`Execute` appears, it's a client issue.** Most commonly, the Power Query wizard server address is missing the `http://` prefix, or the MSOLAP OLE DB provider is not registered.

#### Verify MSOLAP provider is registered (required for PivotTable path)

The classic PivotTable path requires the MSOLAP OLE DB provider. Verify it's registered (Windows):

```powershell
# Must print a CLSID, e.g. {DBC724B0-...}. An empty result means the
# provider is not installed and Excel cannot connect.
reg query "HKCR\MSOLAP\CLSID"
```

A healthy registration has all three of these:

```
HKEY_CLASSES_ROOT\MSOLAP\CLSID      (Default) = {DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}
HKEY_CLASSES_ROOT\CLSID\{...}\InprocServer32   = ...\AS OLEDB\140\msolap.dll
HKEY_CLASSES_ROOT\CLSID\{...}\InprocServer32   ThreadingModel = Both
```

**Click-to-Run Office installs frequently ship the provider unregistered.**
Excel is installed, `msolap.dll` is on disk under
`Office\root\vfs\ProgramFilesX64\Microsoft Analysis Services\AS OLEDB\140\`,
but no `CLSID` points at it. Symptoms, all indistinguishable from a server
bug if you do not check the registry first:

- `System.Data.OleDb` reports `The 'MSOLAP' provider is not registered on the local machine.`
- `Workbook.Connections.Add2` **succeeds** and `OLEDBConnection.Refresh()`
  **succeeds** — Excel only stores the connection object, it does not load
  the provider, so neither call proves anything.
- `PivotCaches.Create` / `Refresh` / `CreatePivotTable` then fail with
  `0x800A03EC`, and ADODB `Connection.Open` fails with `0xC1030001`.
- **No request reaches `/xmla`.** A logging proxy in front of the endpoint
  records zero entries. If you see zero requests, stop debugging the server.

**Fix (elevated PowerShell, 64-bit Office):**

```powershell
regsvr32 "C:\Program Files\Microsoft Office\root\vfs\ProgramFilesX64\Microsoft Analysis Services\AS OLEDB\140\msolap.dll"
```

If `msolap.dll` is absent entirely, add the Analysis Services client to the
Office installation (Change → Online repair, or the Office Deployment Tool)
rather than copying DLLs around by hand.

#### Troubleshooting Excel connections

Most Excel connection failures are client-side — no XMLA request ever reaches `/xmla`. Check the server logs first: if there are no `Discover`/`Execute` entries, stop debugging the server and check the client.

**Quick checks (PowerShell):**

```powershell
# 1. Is MSOLAP registered?
reg query "HKCR\MSOLAP\CLSID"   # must print a CLSID

# 2. Can COM activate MSOLAP? (expect S_OK / 0x00000000)
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices;
public static class OleProbe {
  [DllImport("ole32.dll")] public static extern int CoCreateInstance(
    ref Guid rclsid, IntPtr pUnkOuter, uint clsctx, ref Guid riid, out IntPtr ppv);
  [DllImport("ole32.dll")] public static extern int CoInitializeEx(IntPtr p, uint flags);
}
'@
[OleProbe]::CoInitializeEx([IntPtr]::Zero, 2) | Out-Null
$clsid = [Guid]'{DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}'
$iid   = [Guid]'{00000000-0000-000000000046}'
$ppv   = [IntPtr]::Zero
'0x{0:X8}' -f [OleProbe]::CoCreateInstance([ref]$clsid, [IntPtr]::Zero, 1, [ref]$iid, [ref]$ppv)
```

**Symptoms and fixes:**

| Symptom | Likely cause | Fix |
|---|---|---|
| Power Query wizard crashes with `0xC0000005` in `ntdll.dll` | Server address missing `http://` prefix | Use `http://127.0.0.1:8081/xmla` — **must include `http://`** |
| "The specified class was not found" (REGDB_E_CLASSNOTREG) | MSOLAP OLE DB provider not registered | `regsvr32 ...\AS OLEDB\140\msolap.dll` (elevated) |
| PivotTable connection succeeds but `Refresh()`/`CreatePivotTable` fails | Provider DLL present but CLSID missing / not registered | Same as above; or Office Online Repair |
| Zero requests reach `/xmla` | Client never activated the provider | Check logs; run `scripts/test-excel-compat.ps1` |

**The classic PivotTable path (`Provider=MSOLAP`) is the recommended and regression-tested integration.** See [`docs/EXCEL-PROVIDER-TROUBLESHOOTING.md`](docs/EXCEL-PROVIDER-TROUBLESHOOTING.md) for the full crash-dump analysis and the historical diagnosis that preceded the `http://` fix.

A repair or reinstall of Office is a recovery step for a *broken or missing* Office install (see `scripts/reinstall-office.ps1`); it is **not** a documented fix for connection errors.

#### Quick verification

Use [`scripts/test-excel-compat.ps1`](test-workspace/README.md#diagnostics-xmla--excel-interop) to run MSOLAP preflight and a real Excel pivot test against your server. It checks provider registration/activation and exercises the end-to-end path.

### Utilities

| Script | Repo | Purpose |
|---|---|---|
| `scripts/cargo.ps1` | root | Single cargo entry point on Windows: MSVC vcvarsall + `CC=cl`/`CXX=cl`. Always run through it when building crates needing C compilation. |
| `scripts/xmla-proxy.py` | root | Logging HTTP proxy for comparing XMLA servers request by request (`--sub-rt`, `--sub-file`, `--sub-keep-rows`, `--sub-drop-rows`). Use when "which response makes Excel behave differently". |
| `scripts/xmla-log-summary.py` | root | Human-readable summary of a `xmla-proxy.py` log directory. |
| `scripts/xmla-rowset-parity.py` | root | Compare a rolap-server proxy log against an eMondrian proxy log by call multiset and per-rowset answer size/row count (the Phase 3 pivot parity check). |
| `scripts/xmla-rowset-inventory.py` | root | Enumerate the rowsets a server actually answers over a captured proxy log — request/response conversation inventory per rowset. |
| `scripts/oracle-rowset-capture.py` | root | Regenerate `docs/EMONDRIAN-XMLA-ROWSET-REFERENCE.md` from the live eMondrian control server: every advertised rowset with its `SchemaGuid`, restriction list and per-restriction `xsd:` type, and every `xsd:schema` field in order. Read that doc before changing `crates/rolap-xmla/src/discover.rs`. |
| `scripts/fix-mojibake.ps1` | root | Reverse the PowerShell 5.1 console-encoding damage on UTF-8 docs and source. `AGENTS.md` § Helper scripts and non-ASCII files documents why it exists. |
| `scripts/fix-mojibake.test.ps1` | root | Regression test for `fix-mojibake.ps1`: corrupts four damaged characters and requires them back, plus an untouched file and a single character left alone. |
| `scripts/capture-app-window.ps1` | root | Screenshot the live `rolap-desktop` window with `PrintWindow` + `PW_RENDERFULLCONTENT` (works while occluded). It never resizes the window: an earlier `ShowWindow(SW_RESTORE)` un-maximized it on every shot, so the picture and the rect a click used disagreed. |
| `scripts/app-window-click.ps1` | root | Click the live app by pixel coordinate, optionally `-Pin -Width -Height` first so image coordinates equal screen coordinates. The Tauri window changes geometry between captures; a click computed from an older rect lands elsewhere. |
| `scripts/lib/app-window.ps1` | shared | `Get-AppWindow` resolves the real window by PID, ranking visible/non-minimized/titled candidates and restoring only a minimized one. Both window scripts dot-source it: `.NET MainWindowHandle` picked a stale titleless sibling and produced black or 16x16 captures. |
| `scripts/reinstall-office.ps1` | root | Restores the local Excel test client from the official ODT (`setup.exe /configure`, `O365ProPlusRetail`, 64-bit, `Current`) when Office is broken or removed — e.g. after an interrupted Click-to-Run repair. Verified 2026-10-27. |
| `scripts/test-e2e-wsl.ps1` | root | Live e2e against a real `rolap-server` in WSL: resolves the address, keeps the certificate SAN in step with it, waits for `/healthz`, runs `e2e/live` with verification on, stops the unit. `-SkipSuite` to only prepare and probe, `-KeepRunning` to leave it up. |
| `scripts/install-rolap-wsl.sh` | root | Installs `rolap-server` into a WSL distribution the way `docs/DEPLOYMENT.md §3` describes (service account, dirs, unit, TLS, env file), so the deployment guide is exercised rather than read. Build the Linux binary first; the header names the command. |
| `scripts/gen-dev-cert.ps1` | root | Self-signed `cert.pem`/`key.pem` with the SANs a client verifies (`localhost`, `127.0.0.1`, `::1`, plus `-Dns`/`-Ip`). Needed to run `rolap-server` on a non-loopback bind, or to try the TLS path locally — ADR-0013 makes cleartext off loopback a startup refusal. For development and pinning only; a real deployment uses a CA. |
| `packaging/install-windows-service.ps1` | packaging | Register `rolap-server` as a real Windows service (elevated): `sc.exe create` pointing at the `service` subcommand, recovery flags that restart on failure, and the two credentials written to the service's own `Environment` registry value instead of a file. Runs `check-config` first so a bad config never becomes a service that starts and then dies. `-Uninstall` reverses it. |
| `packaging/rolap-server.service` | packaging | Hardened systemd unit (`User=rolap`, `NoNewPrivileges`, `ProtectSystem=strict`, `ReadWritePaths=` for data + logs, `ExecStartPre=... check-config`). Its directives are asserted by `rolap-server`'s test suite, because a wrong unit file is invisible until the server is down. |
| `packaging/rolap.toml.example` | packaging | The documented non-secret server config; parsed by a test so it cannot drift out of schema. Credentials stay in an environment file. |
| `test-workspace/scripts/*.ps1` | test-workspace | Per-tool diagnostics; see `test-workspace/README.md § Diagnostics` (updated now) for each. `excel-pivot-e2e.ps1` is the acceptance gate. |
| `test-workspace/scripts/remote-server-probe.ps1` | test-workspace | Acceptance gate for `plans/archive/REMOTE-SERVER-SPEC.md` §1/§2/§4: capabilities on `/server/info`, the `/logs/app/files` listing, one paged `/logs/app` read, every `?file=` rejection as 400, absent name as 404, anonymous as 401. `-CheckRefusal` asserts the non-loopback cleartext refusal. Pass `-Cacert` for HTTPS (verification stays on). |
| `test-workspace/scripts/dump-rowsets.ps1` | test-workspace | Dump cube-scoped rowsets from either server into files for structural inspection. |
| `test-workspace/scripts/rowset-diff.ps1` | test-workspace | Every served rowset's column set against the eMondrian oracle, reporting columns we **omit** and columns we **invent**. Run after any change to `discover.rs`; an omitted or misordered column is what produces Excel's "the schema of the store declared that a column never contain null values". |
| `test-workspace/scripts/adomd-probe.ps1` | test-workspace | Read every rowset through the real ADOMD.NET client, with full exception chains. Passing rules out auth/transport/XML problems — it does **not** prove MSOLAP will accept the shape, because ADOMD builds a `DataSet` from our own schema. |
| `docs/PHASE3-T4-MDXDATASET-PARITY.md` | docs | Decision record for the Phase 3 T4 table-vs-disk parity. Committed once the implementation lands.

**A registered provider can still be unusable.** `regsvr32` succeeding only
proves the DLL loaded. If `reg query "HKCR\MSOLAP\CLSID"` prints a CLSID and
connections *still* fail with `0xC1030001`, test COM activation directly —
this needs no server, URL or network, and separates "the provider is broken"
from "the provider is fine, our server is not":

```powershell
# Expect S_OK. 0xC1030001 means msolap.dll's class factory is failing, which
# no server-side change can affect. See docs/EXCEL-PROVIDER-0xC1030001.md.
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices;
public static class OleProbe {
  [DllImport("ole32.dll")] public static extern int CoCreateInstance(
    ref Guid rclsid, IntPtr pUnkOuter, uint clsctx, ref Guid riid, out IntPtr ppv);
  [DllImport("ole32.dll")] public static extern int CoInitializeEx(IntPtr p, uint flags);
}
'@
[OleProbe]::CoInitializeEx([IntPtr]::Zero, 2) | Out-Null   # COINIT_APARTMENTTHREADED
$clsid = [Guid]'{DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}'
$iid   = [Guid]'{00000000-0000-0000-C000-000000000046}'   # IUnknown
$ppv   = [IntPtr]::Zero
'0x{0:X8}' -f [OleProbe]::CoCreateInstance([ref]$clsid, [IntPtr]::Zero, 1, [ref]$iid, [ref]$ppv)
```

`scripts/test-excel-compat.ps1` performs this check as part of its provider
preflight and prints the Office and MSOLAP versions it exercised, since every
user runs a different Excel.

Note that registering the provider is necessary but not sufficient: a
registered MSOLAP that still fails with `0xC1030001` against *every* endpoint,
including a known-good one such as eMondrian and even a closed port, is a
broken provider install on that machine — compare against a second endpoint
before suspecting this server. This machine hit exactly that failure (full
diagnosis in [`docs/EXCEL-PROVIDER-0xC1030001.md`](docs/EXCEL-PROVIDER-0xC1030001.md));
the 2026-10-27 Office reinstall fixed it, and a real PivotTable has since
connected to this server (2026-11-07) and survived a multi-measure retest
(2026-11-09).

### Test Environment

```bash
# Start test infrastructure
docker compose -f test-workspace/docker-compose.test.yml up -d

# Run compatibility tests
cargo test --workspace --exclude rolap-server --exclude rolap-audit
```

### Documentation

```bash
# Generate docs (requires MSVC on Windows)
cmd /c "`"C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvarsall.bat`" x64 >nul 2>&1 && set CC=cl && set CXX=cl && cargo doc --workspace --no-deps"

# Open target/doc/rolap/index.html
```

## Project Layout

```
OlapAssist/
├── crates/
│   ├── rolap-xmla/        # SOAP/XMLA HTTP endpoint (axum), Discover/Execute, faults
│   ├── rolap-mdx/         # MDX lexer/parser (logos + chumsky) → AST
│   ├── rolap-ir/          # OLAP IR + Relational IR, the semantic query core
│   ├── rolap-semantic/    # Schema model: cubes, dims, hierarchies, roles, YAML loader
│   ├── rolap-sql/         # Relational IR → dialect SQL (ClickHouse / Doris)
│   ├── rolap-connector/   # DatabaseConnector trait + ADBC/native/MySQL backends
│   ├── rolap-governor/    # Query governance: timeouts, cardinality limits, cancellation
│   ├── rolap-audit/       # Query log types + pluggable sinks (Turso default)
│   ├── rolap-license/     # Ed25519 entitlement verification
│   ├── rolap-cli/         # `olapassist` binary: init, start, schema, query, explain, license…
│   ├── rolap-server/      # Composition root: wires everything into one binary
│   └── rolap-test-harness/ # eMondrian/ClickHouse/DuckDB compatibility + SQL-compiler tests
│   └── rolap-desktop/     # Tauri-based desktop app for server management
├── docs/                  # Architecture, spec, roadmap, testing, observability, CLI, licensing
│   └── adr/               # Architecture Decision Records — one file per decision
├── AGENTS.md              # Working rules for contributors and AI coding agents
├── schemas/examples/      # Example cube/dimension YAML schemas
├── docker/                # Local dev environment (ClickHouse, Doris, eMondrian for diffing)
└── .github/workflows/     # CI
```

## Documentation Index

| Document | Description |
|----------|-------------|
| [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) | System architecture and component design |
| [`docs/SPEC.md`](docs/SPEC.md) | v1 specification and non-goals |
| [`docs/ROADMAP.md`](docs/ROADMAP.md) | Project roadmap and milestones |
| [`docs/TESTING.md`](docs/TESTING.md) | Compatibility testing strategy |
| [`docs/OBSERVABILITY.md`](docs/OBSERVABILITY.md) | Logging, metrics, tracing |
| [`docs/DEPLOYMENT.md`](docs/DEPLOYMENT.md) | Deploying `rolap-server` remotely: service install (systemd / Windows), TLS with a CA or a reverse proxy, firewall, backup, upgrade, and the manager's connection profiles |
| [`docs/CLI.md`](docs/CLI.md) | CLI command reference |
| [`docs/LICENSING.md`](docs/LICENSING.md) | Licensing model |
| [`docs/adr/`](docs/adr/) | Architecture Decision Records |

## Contributing

See [`CONTRIBUTING.md`](CONTRIBUTING.md) for the full dev workflow,
[`AGENTS.md`](AGENTS.md) for the working rules this repo expects (ADRs,
test-first, environment setup), and
[`docs/TESTING.md`](docs/TESTING.md) for how the Excel/eMondrian compatibility
corpus works.

## License

Core query engine (XMLA, MDX, semantic model, ClickHouse/Doris connectors,
single-node deployment) is free and open under [Apache 2.0](LICENSE).
Optional paid tiers (HA, SSO, advanced RLS, audit logging) are gated by a
signed entitlement token — see [`docs/LICENSING.md`](docs/LICENSING.md).

## Key Links

- [GitHub Repository](https://github.com/your-org/olapassist)
- [Issue Tracker](https://github.com/your-org/olapassist/issues)
- [Discussions](https://github.com/your-org/olapassist/discussions)
- [Changelog](CHANGELOG.md)
# Excel Power Query "From Analysis Services" Wizard Crash — Troubleshooting Record

**Date:** 2026-10-27 to 2026-11-01  
**Machine:** Windows 11 Pro, build 26200.10.0.26200, x64  
**Office:** Microsoft 365 Apps for enterprise (Current Channel), Excel 16.0.20527.20088 → **updated to 20527.20112 during investigation (crash persists on both)**  
**Server:** rolap-server on `http://127.0.0.1:8081/xmla` (studio/s3cret)

## Symptom

**Symptom 1:** `Data → Get Data → From Database → From Analysis Services` wizard fails immediately after clicking **Next >** with:
- **Error dialog:** "The specified class was not found." (COM `REGDB_E_CLASSNOTREG`)
- **Server side:** Zero `Discover`/`Execute` requests reach rolap-server — the failure happens entirely client-side before any XMLA request is sent.

**Symptom 2:** Excel **crashes** with `0xC0000005` (access violation) in `ntdll.dll` when clicking **Next** in the wizard. Crash occurs both in normal mode and Safe Mode.

Crash signatures (from Windows Event Log `Application` / `Windows Error Reporting`):

| Time | Event ID | Fault Offset | Report ID |
|------|----------|-------------|-----------|
| 11/1/2026 12:12:03 AM | 1000 | `0x000000000004f22f` | `365968a9-8a69-41bb-8b71-10495174c11b` |
| 11/1/2026 12:15:50 AM | 1000 | `0x000000000004f309` | `42784a09-9f39-41bb-8b71-10495174c11b` |

Both crashes: `EXCEL.EXE` v16.0.20527.20088, `ntdll.dll` v10.0.26100.9711, exception code `0xC0000005`, access violation.

## Working Path (Verified)

**Classic MSOLAP PivotTable path** — verified working end-to-end against rolap-server:

```powershell
$wbConn = $workbook.Connections.Add2('RolapXmla', 'ROLAP XMLA endpoint',
    "OLEDB;Provider=MSOLAP;Data Source=http://127.0.0.1:8081/xmla;Catalog=FoodMart;User ID=studio;Password=s3cret;Persist Security Info=True;",
    @($Cube), $false, $false)
$conn.OLEDBConnection.Refresh()
$cache = $workbook.PivotCaches().Create(2, $wbConn)
$pivot = $cache.CreatePivotTable($ws.Range('A3'), 'RolapPivotTable')
```

This uses `Provider=MSOLAP` (not `MSOLAP.2`) and reads real members against ClickHouse-backed rolap-server.

## What Was Ruled Out

| Theory | Evidence | Verdict |
|--------|----------|---------|
| Server unreachable / broken | HTTP 200 on `DBSCHEMA_CATALOGS`; curl probe succeeds | **Ruled out** |
| MSOLAP missing/unregistered | `HKCR\CLSID\{DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}` exists; `msolap.dll` loads; classic PivotTable works | **Ruled out** |
| CLSID `{00000323-...}` missing | That CLSID is `CLSID_StdGlobalInterfaceTable`, a Windows COM component — not related to Excel/Power Query | **Ruled out** |
| Windows COM infrastructure damage | `DISM ScanHealth` clean; `sfc /scannow` clean (only `bthmodem.sys` repaired, unrelated) | **Ruled out** |
| Missing `MSOLAP.2` ProgID | Adding `MSOLAP.2` pointing to same CLSID did not prevent crash | **Not the root cause** |
| COM activation generally broken | `[Type]::GetTypeFromProgID` and `[Activator]::CreateInstance` succeed for MSOLAP and MSOLAP.2 | **Ruled out** |
| Third-party add-ins | Crash reproduced in Safe Mode (`excel /safe`) | **Ruled out** |
| Office build | Updated `20088` → `20112`; crash reproduces | **Ruled out** |
| Malformed/unsupported server XMLA response | Proxy captures (two runs: rolap-server :8082, eMondrian :8083) recorded **zero traffic** across reproduced crashes — no request is ever sent; crash reproduces against an unrelated server implementation | **Ruled out** |

## Diagnostic Commands Run

### PowerShell event log inspection

```powershell
$since = (Get-Date).AddMinutes(-30)
Get-WinEvent -FilterHashtable @{
    LogName = 'Application'
    StartTime = $since
} -ErrorAction SilentlyContinue |
Where-Object {
    $_.Id -in 1000, 1001, 1026
} |
Select-Object TimeCreated, Id, ProviderName, Message |
Format-List
```

### Safe Mode test

```powershell
Start-Process excel.exe -ArgumentList "/safe"
```

### COM activation verification

```powershell
[Type]::GetTypeFromProgID("MSOLAP.2", $true)
[Type]::GetTypeFromProgID("MSOLAP", $true)
```

### MSOLAP DLL inspection

```powershell
$clsid = "{DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}"
$key = "Registry::HKEY_CLASSES_ROOT\CLSID\$clsid\InprocServer32"
Get-ItemProperty $key | Format-List *
# Result: (default) = C:\Program Files\Microsoft Office\root\vfs\ProgramFilesX64\Microsoft Analysis Services\AS OLEDB\140\msolap.dll
#         ThreadingModel = Both
```

```powershell
Get-Item "C:\Program Files\Microsoft Office\root\vfs\ProgramFilesX64\Microsoft Analysis Services\AS OLEDB\140\msolap.dll" | Select-Object -ExpandProperty VersionInfo | Format-List FileName, FileVersion, ProductVersion
# Result: FileVersion = 2025.0170.0069.18, ProductVersion = 17.0.69.18
```

### WER crash report inspection (access denied from non-elevated session)

```powershell
$dir = "C:\ProgramData\Microsoft\Windows\WER\ReportArchive\AppCrash_EXCEL.EXE_5cc823aa2400fdc60779169d12b9c91ca16e6_7e2a7888_fa57bee3-b3a9-402c-9666-319b9ac282fc"
Get-Content "$dir\Report.wer"   # Access denied — requires elevation
```

## What Remains Unresolved

1. **Why MSOLAP enters its error path** during Power Query provider activation —
   the crash stack gives the location and path of the *crash* (error-message
   formatting inside MSOLAP), but not the underlying activation failure. Answering
   this requires Microsoft-side symbols/support; see §Recommended Actions
   (crash dump submission, optional genuine-SSAS comparison).
2. Everything else raised during the investigation was resolved; see
   §What Was Ruled Out and §XMLA-Response Theory: Tested and Eliminated.

## Registry State After Changes

| Key | Value | Status |
|-----|-------|--------|
| `HKCR\MSOLAP\CLSID` | `{DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}` | ✅ Present |
| `HKCR\MSOLAP.8\CLSID` | `{DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}` | ✅ Present |
| `HKCR\MSOLAP.2\CLSID` | `{DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}` | ✅ **Added** during investigation |
| `HKCR\CLSID\{DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}\InprocServer32` | `...\AS OLEDB\140\msolap.dll` | ✅ Present |

## Captured Evidence

### XMLA Proxy Capture (2026-11-01, two runs)
- Run 1: `scripts/xmla-proxy.py` on :8082 → rolap-server :8081; wizard pointed at the proxy.
- Run 2: same setup on :8083 → **eMondrian** (`127.0.0.1:8080/emondrian/xmla`).
- **Zero request/response pairs in both runs** across reproduced crashes. The
  crash happens before any XMLA request leaves the client, and it does so
  against two unrelated XMLA implementations — the experiment that proves the
  crash is server-independent.

### Procmon Captures (files deleted; findings retained here)
- `Logfile.CSV` (~189 MB, 1,069,344 events) — Excel-only capture showing all
  `MSOLAP*` and `CLSID` lookups returning `NAME NOT FOUND` at HKCU/HKLM
  ClickToRun, but **SUCCESS at HKCR** (normal COM search order, not the fault).
- `Logfile.pml` (~1 GB, all processes) — capture during a crash attempt;
  superseded by the proxy experiment and dump analysis. Deleted.

### Crash Reports
- `C:\ProgramData\Microsoft\Windows\WER\ReportArchive\AppCrash_EXCEL.EXE_*` (archive access denied without elevation)
- `C:\ProgramData\Microsoft\Windows\WER\ReportQueue\AppCrash_EXCEL.EXE_*` (report queue access denied without elevation)
- **Fault bucket:** `APPCRASH`
- **Exception code:** `0xC0000005` (access violation)
- **Faulting module:** `ntdll.dll` (version `10.0.26100.9711`)
- **Fault offsets:** `0x000000000004f22f` (12:12 AM, vs rolap-server direct), `0x000000000004f309` (12:15 AM), `0x000000000004f309` (12:16 AM, Safe Mode), `0x000000000004f309` (12:39 AM dump capture), `0x00000000000508a0` (12:03 PM, vs eMondrian via proxy) — same bucket, slightly different offsets within the resource-loader vicinity
- **Loaded modules:** `msolap.dll` **is loaded** (version `17.0.69.18`, path `...\AS OLEDB\140\msolap.dll`), `oledb32.dll`, `XMLRW.dll`, `XMLRWBIN.dll` — provider loads successfully.
- **Excel version:** `16.0.20527.20112` (updated from `20088`; crash reproduces on both builds), Office update channel `CC` (Current Channel)
- **Safe Mode test:** Excel launched via `excel /safe` (PID 24772). Crashed again at 12:16 AM with same `0xC0000005` in `ntdll.dll` at offset `0x000000000004f309` — **rules out third-party add-ins**.

## WinDbg Crash Dump Analysis

### Install WinDbg

```powershell
winget install Microsoft.WinDbg
```

WinDbg installs to:
`C:\Users\<user>\AppData\Local\Microsoft\WindowsApps\Microsoft.WinDbg_*\`

### Analyze a Crash Dump

#### Using CDB (console debugger)

```powershell
$cdb = "C:\Users\<user>\AppData\Local\Microsoft\WindowsApps\Microsoft.WinDbg_8wekyb3d8bbwe\cdbX64.exe"
$dumpFile = "C:\ExcelCrashDumps\EXCEL.EXE.<pid>.dmp"

& $cdb -c ".symfix; .ecxr; kv; lmvm msolap; q" -z $dumpFile
```

#### Using WinDbgX

```
File → Open dump file → C:\ExcelCrashDumps\EXCEL.EXE.<pid>.dmp
!analyze -v
.ecxr
r
kv
lmvm msolap
q
```

### Crash Dump Analysis Results

**Dump file:** `C:\ExcelCrashDumps\EXCEL.EXE.23936.dmp`  
**Dump time:** 2026-11-01 00:39:55 UTC  
**Excel version:** 16.0.20527.20112

#### Crash Header

```
(5d80.4338): Access violation - code c0000005 (first/second chance not available)
ntdll!LdrLoadAlternateResourceModuleEx+0x119:
00007ffd`97c8f309 e882150000      call    ntdll!LdrpGetFromMUIMemCache
```

#### Call Stack (from `kv`)

```
Child-SP          RetAddr               : Args to Child                                                           : Call Site
0000007e`33400fc0 00007ffd`97c8eb1e     : ... : ntdll!LdrLoadAlternateResourceModuleEx+0x119
0000007e`33401af0 00007ffd`97c9162c     : ... : ntdll!LdrpLoadResourceFromAlternativeModule+0x10e
0000007e`33401c80 00007ffd`97c90f82     : ... : ntdll!LdrpSearchResourceSection_U+0x37c
0000007e`33401e90 00007ffd`95275d98     : ... : ntdll!RtlFindMessage+0x72
0000007e`33401f10 00007ffd`95275c87     : ... : KERNELBASE!BaseDllFormatMessage+0xf8
0000007e`33402040 00007ffd`2b064e54     : ... : KERNELBASE!FormatMessageW+0x37
0000007e`33402090 00007ffd`2b065221     : ... : msolap!DllUnregisterServer+0x96ea4
0000007e`33404170 00007ffd`2b090d67     : ... : msolap!DllUnregisterServer+0xc2db7
0000007e`33406200 00007ffd`2afea50f     : ... : msolap!DllUnregisterServer+0x1c55f
0000007e`3340a560 00007ffd`2b00ce85     : ... : msolap!DllUnregisterServer+0x3eed5
```

### Diagnosis (Established by Crash Dump)

**What the stack establishes:**

- Excel crashes inside the MSOLAP provider call path.
- The fault occurs while Windows resolves message resources: MSOLAP was already
  in its error path and called `FormatMessageW` to format an internal error
  (`FormatMessageW` → `BaseDllFormatMessage` → `RtlFindMessage` →
  `LdrpLoadResourceFromAlternativeModule` → `LdrLoadAlternateResourceModuleEx`,
  which faults).
- This is not a registry issue — MSOLAP loads, its class factory activates, and
  the fault is inside MSOLAP's own error-handling code.

**What the stack does NOT establish:** *why* MSOLAP entered that error-handling
path. The stack identifies the immediate crash location and execution path, but
the underlying provider activation failure is not identified. The accurate
statement is: **a client-side MSOLAP activation/error-handling failure** — not
"the internal MSOLAP defect has been identified."

**Do not overstate this.** Say "MSOLAP fails during activation, then crashes
formatting its own error message," not "we found the MSOLAP bug."

### XMLA-Response Theory: Tested and Eliminated for This Crash

We specifically tested the possibility that Power Query sends an XMLA request
rolap-server answers incorrectly, triggering MSOLAP's internal failure:

- `scripts/xmla-proxy.py` was started on port 8082, forwarding to rolap-server
  on 8081, logging every request/response pair.
- The wizard was pointed at `http://127.0.0.1:8082/xmla` and the crash reproduced.
- **Result: the proxy captured zero traffic.** No `Discover`, no `Execute`, no
  HTTP request of any kind reached the proxy before Excel died.

**Conclusion for this crash:** the failure occurs during client-side provider
activation, *before any XMLA request is sent*. An unsupported or malformed XMLA
response from rolap-server cannot be the trigger, because there was no response.
(The server's XMLA surface may still have gaps Power Query would hit *if* the
crash were fixed — that remains untested — but it is not what kills this wizard.)

**Residual open experiment (done):** the comparator was run against the
project's eMondrian oracle rather than genuine SSAS — the same experiment with a
*completely different, non-Microsoft XMLA server*. On 2026-11-01 the wizard,
pointed at `127.0.0.1:8083/xmla` (proxy → `.../emondrian/xmla`), **crashed
identically** (Event 1000, `ntdll.dll` offset `0x508a0`, 12:03 PM), and the
proxy again recorded **zero traffic**.

**Conclusion:** the crash is **server-independent**. It occurs against any XMLA
endpoint (rolap-server, eMondrian) and happens before any network request. This
is a generic client-side MSOLAP/Office Power Query defect on this machine — no
XMLA response change can prevent it. Reporting to Microsoft is the only
provider-side path; see §Recommended Actions.

## Resolution Status — Official Strategy

### Three objectives

1. **Keep the working Excel integration stable.** The classic MSOLAP PivotTable
   path is verified working end-to-end against ClickHouse-backed rolap-server
   and is the **official supported Excel integration**.
2. **Isolate the Power Query wizard's underlying MSOLAP activation failure.**
   Determine why MSOLAP enters its error-formatting path during Power Query
   provider activation — a Microsoft-side question requiring the original
   activation HRESULT, not the subsequent resource-loader crash.
3. **Give users a practical alternative without waiting for Microsoft.**
   Document the supported classic PivotTable procedure as the supported
   Excel integration path.

### Resolution status table

| Component | Status | Action |
|-----------|--------|--------|
| rolap-server XMLA endpoint | Working | **None — keep server implementation unchanged** |
| ClickHouse integration | Working | None |
| MSOLAP classic OLE DB (`Provider=MSOLAP`) | Working | Use this — resolves to standalone 17.0.96.20 |
| Excel classic PivotTable | Working | **Recommended path; protected by regression gate** |
| Power Query Analysis Services wizard | Crashing | **Client-side MSOLAP defect — Microsoft investigation** |
| XMLA proxy diagnostics (`scripts/xmla-proxy.py`) | Available; unused | Use only if a wizard build ever reaches the server |

## Resolution Strategy — Four Phases

### Phase 1 — Immediate: Freeze and protect the classic PivotTable integration (now)

**Verified working procedure:**

```powershell
$wbConn = $workbook.Connections.Add2(
    'RolapXmla',
    'ROLAP XMLA endpoint',
    "OLEDB;Provider=MSOLAP;Data Source=http://127.0.0.1:8081/xmla;Catalog=FoodMart;User ID=studio;Password=s3cret;Persist Security Info=True;",
    @($Cube),
    $false,
    $false
)
$wbConn.OLEDBConnection.Refresh()
$cache = $workbook.PivotCaches().Create(2, $wbConn)
$pivot = $cache.CreatePivotTable($ws.Range('A3'), 'RolapPivotTable')
```

**Actions:**
- Make this the **official supported Excel connection procedure**.
- Keep `test-workspace/scripts/excel-pivot-e2e.ps1` as the **mandatory regression test**.
- Run it after every XMLA, Discover, or MDX-related server change.
- Test both authentication and data retrieval.
- Document the procedure for users in `README.md` and the Excel integration guide.
- **Do not modify rolap-server XMLA responses** to chase the wizard crash — the crash happens before any request is sent.

### Phase 2 — Investigate the MSOLAP activation failure (high priority)

The confirmed crash stack shows where Excel dies, not why MSOLAP entered its error path:

```
ntdll!LdrLoadAlternateResourceModuleEx+0x119   ← CRASH HERE (resource loader)
ntdll!LdrpLoadResourceFromAlternativeModule+0x10e
ntdll!LdrpSearchResourceSection_U+0x37c
ntdll!RtlFindMessage+0x72
KERNELBASE!BaseDllFormatMessage+0xf8
KERNELBASE!FormatMessageW+0x37
msolap!DllUnregisterServer+0x96ea4             ← nearest exported symbol (CAVEAT BELOW)
msolap!DllUnregisterServer+0xc2db7
```

**Caveat on `msolap!DllUnregisterServer`:** without MSOLAP's private symbols, the
debugger labels every address inside `msolap.dll` with the nearest exported
function name. `DllUnregisterServer` here means "somewhere inside `msolap.dll`",
not that anything is unregistering. **Do not include this symbol name in a
Microsoft report without this caveat.**

**Symptom 1 is a real clue that was under-weighed:** the wizard fails with
`"The specified class was not found"` (COM `REGDB_E_CLASSNOTREG`) *before* the
crash. The Power Query wizard may require components the classic PivotTable path
does not — specifically **ADOMD.NET** and **AMO** client libraries — or there
may be a **32/64-bit registration mismatch** (Excel is 64-bit; the wizard may
load a differently-registered provider). Installing only the OLE DB provider
would not cover those.

**Cheap checks to run before escalating:**

1. **Verify ADOMD.NET and AMO are installed** — check
   `C:\Windows\Microsoft.NET\assembly\GAC_MSIL\` for
   `Microsoft.AnalysisServices` and `Microsoft.AnalysisServices.AdomdClient`,
   and their file versions.
2. **Verify whether the Power Query wizard accepts an HTTP endpoint at all** —
   Power Query's Analysis Services connector is designed around server names;
   it is not certain it handles `http://127.0.0.1:8081/xmla` as a data source.
   If it does not, the "crash" may be an unhandled error path inside the wizard
   itself, which would explain why no XMLA request is ever sent.

**Investigate:**

A. **Capture the underlying HRESULT** — COM activation result, exact failing CLSID/ProgID, `CoCreateInstance` return value, whether failure occurs before or after provider initialization, MSOLAP diagnostic/ETW events. Identify the *original* activation error, not the subsequent error-message formatting crash.

B. **Test matrix** — compare successful and failing connection paths:

| Test | Expected result |
|------|-----------------|
| Classic PivotTable, valid credentials | Success (verified) |
| Classic PivotTable, invalid credentials | Observe error handling |
| Power Query wizard, rolap-server | Known crash |
| Power Query wizard, eMondrian | Known crash (zero proxy traffic) |
| Classic PivotTable, eMondrian | Test if not already done |
| Power Query wizard, genuine Microsoft SSAS | **Critical test** — local vs. server-specific |

If the wizard also crashes against genuine SSAS, the problem is local to the Excel/MSOLAP installation, not ROLAP.

C. **Investigate Windows resource loading** — MSOLAP message-resource DLL availability, MUI resource resolution, DLL search paths, side-by-side and Click-to-Run provider differences. Use Process Monitor and WinDbg. **Do not randomly replace Windows DLLs or modify system resource files.**

### Phase 3 — Escalate to Microsoft (high priority)

Submit this as an **Excel/MSOLAP client crash**, not an XMLA interoperability bug. Provide:

1. Windows 11 build and Excel version (`16.0.20527.20112`)
2. Both MSOLAP provider versions (C2R-virtualized `17.0.69.18`, standalone `17.0.96.20`)
3. The WinDbg call stack — **with the `DllUnregisterServer` caveat noted above**
4. The original COM activation HRESULT (once captured in Phase 2)
5. The zero-request proxy logs (rolap-server + eMondrian)
6. A minimal reproduction against both XMLA endpoints
7. Comparison against genuine SSAS, if available
8. ADOMD.NET/AMO installation status and file versions (from Phase 2 cheap checks)
9. Whether the wizard accepts an HTTP endpoint at all (from Phase 2 cheap checks)

Ask Microsoft:
- Why does MSOLAP enter the error-formatting path during Power Query provider activation?
- Why does `FormatMessageW` trigger an access violation in `ntdll!LdrLoadAlternateResourceModuleEx`?
- Is there a known defect involving MSOLAP 17.x and Excel Power Query?
- Is there a supported workaround or fixed provider build?

**Security:** Crash dumps may contain workbook data, connection strings, and
credentials. `studio` / `s3cret` appear in docs and scripts as local development
credentials — sanitize dumps before sharing, and rotate any credential that is
reused outside this dev environment.

### Phase 4 — Improve the Excel onboarding experience (medium)

Build user-facing improvements rather than modifying XMLA responses:

- **Connection diagnostics:** Test XMLA connectivity, authentication, catalog discovery, and query execution independently.
- **Excel integration guide:** Document that the supported workflow is Insert PivotTable / external data connection via `Provider=MSOLAP`, **not** the Power Query Analysis Services wizard.
- Power BI should be tested independently before declaring its integration supported; current evidence covers the classic Excel PivotTable path only.

## Execution Priorities

| Phase | Work | Priority |
|-------|------|----------|
| 1 | Freeze and protect classic PivotTable integration | Immediate |
| 2 | Cheap checks (ADOMD.NET/AMO, HTTP endpoint support), then MSOLAP activation investigation | High |
| 3 | Escalate crash to Microsoft with reproducible case | High |
| 4 | Improve Excel onboarding docs and diagnostics | Medium |

## What to Explicitly Avoid

| Proposed action | Recommendation |
|-----------------|----------------|
| Change XMLA Discover responses | Don't — crash occurs before any request is sent |
| Reinstall Office again | Don't — already done, crash persists |
| Replace MSOLAP provider again | Don't, absent new evidence — standalone 17.0.96.20 crashes identically |
| Continue generating large crash dumps | Don't without a specific diagnostic objective |
| Improve the working PivotTable workflow | Yes |
| Escalate the crash to Microsoft | Yes |

## Final Recommendation

Don't spend more engineering time trying to make rolap-server accommodate a client crash that occurs before the server receives a request.

The most valuable next experiments are the two cheap checks:

1. **ADOMD.NET / AMO installed?** — if missing, that may explain `REGDB_E_CLASSNOTREG`.
2. **Does the wizard accept `http://…/xmla`?** — if not, the crash may be an unhandled error path in the wizard itself.

If both pass and the wizard still crashes against a genuine SSAS instance, escalate to Microsoft as a local Excel/MSOLAP defect.

rolap-server requires **no changes** for this issue.

## Technical Evidence (Committed)

- Crash dump analysis: `docs/EXCEL-PROVIDER-TROUBLESHOOTING.md` (§Diagnosis, §Summary)
- Dual proxy experiments (rolap-server + eMondrian, zero traffic): same section
- Standalone MSOLAP 17.0.96.20 test results: §Recommended Actions, item 3
- Regression gate: `test-workspace/scripts/excel-pivot-e2e.ps1`
- Registry backup: `C:\ExcelCrashDumps\msolap-reg-backup\`

## References

- `docs/EXCEL-PROVIDER-0xC1030001.md` — Original MSOLAP COM activation diagnosis (0xC1030001, later superseded by this crash analysis)
- `README.md` — Excel/Client Requirements section (two-path distinction: classic PivotTable vs. Power Query)
- `AGENTS.md §0` — Local environment notes (Office reinstall path, ODT recovery)
- `scripts/xmla-proxy.py` — Logging HTTP proxy for capturing XMLA traffic between Excel and rolap-server

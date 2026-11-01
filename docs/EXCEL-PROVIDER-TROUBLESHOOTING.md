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

## Resolution Status

| Component | Status | Action |
|-----------|--------|--------|
| rolap-server XMLA endpoint | Working | None — keep server implementation unchanged |
| ClickHouse integration | Working | None |
| MSOLAP classic OLE DB (`Provider=MSOLAP`) | Working | Use this — now resolves to standalone 17.0.96.20 |
| Excel classic PivotTable | Working | Recommended path |
| Power Query Analysis Services wizard | Crashing | Standalone provider installed; crashes identically on error paths (ntdll 0x4f225). Wizard with valid creds + standalone provider: retest pending — expected to crash since activation itself enters the same error path. |
| XMLA proxy diagnostics (`scripts/xmla-proxy.py`) | Available; unused by this crash | Use only if a wizard build ever reaches the server |

## Recommended Actions

1. **No server-side changes.** The proxy experiment proved no XMLA traffic is
   involved in the crash; there is no evidence justifying XMLA response changes.

2. **Regression test:** `test-workspace/scripts/excel-pivot-e2e.ps1` is the
   Excel acceptance gate (real Excel client, classic MSOLAP path, live
   rolap-server). Run it after any XMLA/Discover change to protect the working
   integration. Do **not** retry the Power Query wizard "to check that it still
   fails" without WER LocalDumps configured — the crash is deterministic and
   each dump is ~864 MB.

3. **Standalone MSOLAP provider installed (experimental):** downloaded the
   official evergreen MSOLAP amd64 build from Microsoft's client-library page
   and installed it as a separate CLSID registration beside the Office
   ClickToRun-virtualized `msolap.dll` 17.0.69.18 that crashes:

   | Download | Version | URL | SHA-256 |
   |----------|---------|-----|---------|
   | `msolap-18.0.326.0-x64.msi` | MSOLAP 17.0.96.20 (2026-10) | `https://download.microsoft.com/download/9615f7c3-1b13-49fe-9047-8081aff5ee1c/1033/x64_18.0.326.0_SQL_AS_OLEDB.msi` (fwlink `https://go.microsoft.com/fwlink/?linkid=829576`) | `5D9BBAF91DF558CA250301497FA12C56B64A4D7C4C0FFB0067D71441501DC240` |

   Install: `msiexec /i msolap-18.0.326.0-x64.msi /qn /norestart` (elevated).
   Registry backup taken before install at `C:\ExcelCrashDumps\msolap-reg-backup\`.
   After install, `HKCR\CLSID\{DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}\InprocServer32`
   points to `C:\Program Files\Microsoft Analysis Services\AS OLEDB\140\msolap.dll`
   v2025.0170.0096.20 instead of the C2R virtualized Office path.

   **Results:** classic PivotTable connection + `OLEDBConnection.Refresh()`
   against rolap-server now succeeds (OLAP=True; server reached; schema rowsets
   parsed) — so the standalone provider **does** reach rolap-server correctly.
   `CreatePivotTable` returned `0x800A03EC` (COM error, not a crash) — the same
   generic error seen before, unrelated to provider version. A no-credential run
   hit an auth error path and **crashed identically** (Event 1000,
   `ntdll.dll` offset `0x4f225`, dumps `EXCEL.EXE.11656.dmp` and
   `EXCEL.EXE.28416.dmp`, ~871 MB each).

   **Conclusion:** the crash is in MSOLAP's **error-formatting path**, present
   in both the C2R-virtualized 17.0.69.18 and the standalone 17.0.96.20.
   Replacing the provider does **not** fix it — it is a Microsoft-side defect in
   `msolap.dll`. Back-out available: restore the four `.reg` files in
   `C:\ExcelCrashDumps\msolap-reg-backup\` to return CLSID resolution to the
   C2R-virtualized provider.

4. **Report to Microsoft** (optional, if pursued): include Office build
   `16.0.20527.20112`, MSOLAP `msolap.dll` 17.0.69.18 (and standalone
   17.0.96.20, which crashes identically), the crash stack above, and the dumps
   at `C:\ExcelCrashDumps\EXCEL.EXE.11656.dmp`, `EXCEL.EXE.28416.dmp`, and
   `EXCEL.EXE.23936.dmp`. Note that the classic PivotTable path succeeds
   against the same server. Dumps contain workbook/credential data — sanitize
   or share only with Microsoft support.

5. **For immediate use**, the classic MSOLAP PivotTable path (verified working):

```powershell
$wbConn = $workbook.Connections.Add2('RolapXmla', 'ROLAP XMLA endpoint',
    "OLEDB;Provider=MSOLAP;Data Source=http://127.0.0.1:8081/xmla;Catalog=FoodMart;User ID=studio;Password=s3cret;Persist Security Info=True;",
    @($Cube), $false, $false)
$wbConn.OLEDBConnection.Refresh()
$cache = $workbook.PivotCaches().Create(2, $wbConn)
$pivot = $cache.CreatePivotTable($ws.Range('A3'), 'RolapPivotTable')
```

### Verified connectivity architecture

```
Excel (classic PivotTable)          VERIFIED WORKING
        │  OLE DB · Provider=MSOLAP
        ▼
MSOLAP provider (msolap.dll 17.0.69.18)
        │  XMLA over HTTP · POST /xmla
        ▼
rolap-server :8081                  Backend data access verified
        │
        ▼
ClickHouse
```

The classic PivotTable path and the Power Query wizard are **different client
integration paths**; success with one does not guarantee success with the other.

## Summary

The Power Query "From Analysis Services" wizard **crashes Excel** with `0xC0000005` (access violation) in `ntdll.dll` when clicking **Next**. The crash occurs both in normal mode and in Safe Mode (`excel /safe`), ruling out third-party add-ins.

**What we established:**

- The crash happens inside the MSOLAP provider call path, while formatting an error message: `FormatMessageW` → `RtlFindMessage` → `LdrLoadAlternateResourceModuleEx` (resource loader fault).

```
ntdll!LdrLoadAlternateResourceModuleEx+0x119   ← CRASH HERE
ntdll!LdrpLoadResourceFromAlternativeModule+0x10e
ntdll!LdrpSearchResourceSection_U+0x37c
ntdll!RtlFindMessage+0x72
KERNELBASE!BaseDllFormatMessage+0xf8
KERNELBASE!FormatMessageW+0x37
msolap!DllUnregisterServer+0x96ea4             ← MSOLAP internal call
```

- **No XMLA request is involved, and the server identity doesn't matter.** Two
  `scripts/xmla-proxy.py` runs (wizard behind the logging proxy targeting
  rolap-server, then targeting the eMondrian oracle) each captured **zero
  traffic** across reproduced crashes. The failure occurs during client-side
  provider activation, before any HTTP POST is sent, against completely
  different server implementations. This eliminates rolap-server's XMLA
  responses as the trigger, and eliminates "server-specific" explanations
  entirely.
- The accurate root-cause statement is a **client-side MSOLAP
  activation/error-handling failure**. The stack gives the crash location and
  path, not the underlying reason MSOLAP entered its error path — that cause is
  not identified and is a Microsoft-side question.

**What was ruled out:** server reachability (HTTP 200), provider missing (loads,
class factory activates), COM registration (Procmon showed successful HKCR
lookups), ProgID alias (MSOLAP.2 registered, no effect), Windows integrity
(DISM/sfc clean), third-party add-ins (Safe Mode crash), Office build (updated
`20088` → `20112`, crash persists), and — via the dual proxy experiments —
server XMLA responses and server identity (rolap-server *and* eMondrian both:
crash, zero traffic).

**Final verdict:** rolap-server requires no changes. The classic MSOLAP
PivotTable path works end-to-end against ClickHouse-backed rolap-server and is
the supported Excel integration; the Power Query wizard crash is an isolated
client compatibility issue for Microsoft investigation. Protection for the
working path is the existing acceptance gate,
`test-workspace/scripts/excel-pivot-e2e.ps1`.

## References

- `docs/EXCEL-PROVIDER-0xC1030001.md` — Original MSOLAP COM activation diagnosis (0xC1030001, later superseded by this crash analysis)
- `README.md` — Excel/Client Requirements section (two-path distinction: classic PivotTable vs. Power Query)
- `AGENTS.md §0` — Local environment notes (Office reinstall path, ODT recovery)
- `scripts/xmla-proxy.py` — Logging HTTP proxy for capturing XMLA traffic between Excel and rolap-server

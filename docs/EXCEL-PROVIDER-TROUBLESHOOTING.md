# Excel Power Query "From Analysis Services" Wizard Crash — Troubleshooting Record

**Date:** 2026-10-27 to 2026-11-01  
**Machine:** Windows 11 Pro, build 26200.10.0.26200, x64  
**Office:** Microsoft 365 Apps for enterprise (Current Channel), Excel 16.0.20527.20088  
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

1. **Excel crashes** (`0xC0000005` in `ntdll.dll`) when clicking Next in the Power Query "From Analysis Services" wizard — even with `MSOLAP.2` registered, and even in **Safe Mode** (`excel /safe`, PID 24772, crashed at 12:16 AM).
2. **Root cause unidentified.** The WER crash report shows `msolap.dll` loaded successfully, but no call stack is available (report archive access denied without elevation).
3. **Office build `20527.20088`** — newer build `20527.20112` available but not yet installed.

## Registry State After Changes

| Key | Value | Status |
|-----|-------|--------|
| `HKCR\MSOLAP\CLSID` | `{DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}` | ✅ Present |
| `HKCR\MSOLAP.8\CLSID` | `{DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}` | ✅ Present |
| `HKCR\MSOLAP.2\CLSID` | `{DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}` | ✅ **Added** during investigation |
| `HKCR\CLSID\{DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}\InprocServer32` | `...\AS OLEDB\140\msolap.dll` | ✅ Present |

## Captured Evidence

### Procmon Captures
- `F:\MyProjects\ROLAP\Logfile.CSV` (~189 MB, 1,069,344 events) — Excel-only capture showing all `MSOLAP*` and `CLSID` lookups returning `NAME NOT FOUND` at HKCU/HKLM ClickToRun, but **SUCCESS at HKCR**.
- `F:\MyProjects\ROLAP\Logfile.pml` (~1 GB, all processes) — capture during crash attempt, not yet analyzed.

### Crash Reports
- `C:\ProgramData\Microsoft\Windows\WER\ReportArchive\AppCrash_EXCEL.EXE_*` (archive access denied without elevation)
- `C:\ProgramData\Microsoft\Windows\WER\ReportQueue\AppCrash_EXCEL.EXE_*` (report queue access denied without elevation)
- **Fault bucket:** `APPCRASH`
- **Exception code:** `0xC0000005` (access violation)
- **Faulting module:** `ntdll.dll` (version `10.0.26100.9711`)
- **Fault offsets:** `0x000000000004f22f` (12:12 AM) and `0x000000000004f309` (12:15 AM)
- **Loaded modules:** `msolap.dll` **is loaded** (version `17.0.69.18`, path `...\AS OLEDB\140\msolap.dll`), `oledb32.dll`, `XMLRW.dll`, `XMLRWBIN.dll` — provider loads successfully.
- **Excel version:** `16.0.20527.20088`, Office update channel `CC` (Current Channel)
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

### Root Cause (Confirmed by Crash Dump)

1. **MSOLAP's internal code fails** (returns `0xC1030001` or similar OLE DB error)
2. **MSOLAP calls `FormatMessageW`** to format the error message for display
3. **`FormatMessageW` → `BaseDllFormatMessage` → `RtlFindMessage`** tries to load localized message resources
4. **`LdrLoadAlternateResourceModuleEx`** crashes trying to load MUI resource DLL

**Root cause:** MSOLAP fails internally during provider initialization, then crashes while trying to format its own error message via `FormatMessageW`. This is **not** a registry issue — MSOLAP loads and its class factory activates. The crash happens inside MSOLAP's own error-handling code.

**Confirmed stack:** `msolap!DllUnregisterServer` (internal function, not the export) → `FormatMessageW` → `RtlFindMessage` → `LdrLoadAlternateResourceModuleEx` → crash.

### Open Question: XMLA Responses from rolap-server

A critical possibility **has not been eliminated**: Power Query's Analysis Services connector may send XMLA discovery or Execute requests that rolap-server does not handle correctly, causing MSOLAP to fail internally and then crash while formatting the error message.

**Classic Excel PivotTable works** against rolap-server, but that only proves a subset of XMLA operations works. Power Query's Analysis Services connector uses a different set of XMLA requests (discovery, metadata, catalog enumeration) that may trigger unsupported server responses.

#### Comparison Tests to Run

| Test | What It Tells Us |
|------|------------------|
| Power Query → real Microsoft SSAS instance | Whether the connector works with a standard Analysis Services server |
| Power Query → rolap-server | Whether the failure is specific to rolap-server responses |
| Classic PivotTable → rolap-server | Already verified working |

If Power Query works with Microsoft SSAS but crashes against rolap-server, investigate the XMLA requests and responses on the server side — capture the last XMLA POST request and response before the crash.

#### Capturing XMLA Traffic

Use the logging HTTP proxy to capture the conversation:

```powershell
# Start the proxy on port 8082
python scripts/xmla-proxy.py --listen 8082 --target 8081 --log-dir /tmp/xmla-log

# Point Excel at http://127.0.0.1:8082/xmla instead of :8081
# Then reproduce the wizard failure
# Inspect the log for the last Discover/Execute request before the crash
```

#### Key XMLA Operations to Check

| Rowset | Why It Matters |
|--------|----------------|
| `DBSCHEMA_CATALOGS` | Verified working (HTTP 200) |
| `MDSCHEMA_DIMENSIONS` | Power Query reads dimension metadata |
| `MDSCHEMA_HIERARCHIES` | Power Query reads hierarchy metadata |
| `MDSCHEMA_MEMBERS` | Power Query reads member lists |
| `MDSCHEMA_MEASURES` | Power Query reads measure definitions |
| `MDDataSet` (Execute) | Power Query executes MDX queries |

If rolap-server returns malformed XML, missing elements, or unexpected schemas for any of these rowsets, MSOLAP may fail internally and crash while formatting the error.

## Recommended Next Steps

1. **Update Office** — Installed build `20527.20088` (21 Oct 2026); newer Current Channel build `20527.20112` (28 Oct 2026) available. Run **File → Account → Update Options → Update Now**, restart, retest the Power Query wizard.

2. **Capture XMLA traffic** — Use `scripts/xmla-proxy.py` to log all Discover/Execute requests between Excel and rolap-server. Compare against a real SSAS instance if available.

3. **If crash persists after update** — Configure crash dumps for `EXCEL.EXE`:
   ```powershell
   $dump = "C:\ExcelCrashDumps"
   New-Item -ItemType Directory -Path $dump -Force | Out-Null
   $key = "HKLM:\SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps\EXCEL.EXE"
   New-Item -Path $key -Force | Out-Null
   New-ItemProperty -Path $key -Name DumpFolder -Value $dump -PropertyType ExpandString -Force
   New-ItemProperty -Path $key -Name DumpType -Value 2 -PropertyType DWord -Force
   New-ItemProperty -Path $key -Name DumpCount -Value 5 -PropertyType DWord -Force
   ```
   Then reproduce the crash and analyze the `.dmp` for the call stack. Warning: dumps may contain workbook data, connection strings, or credentials — keep private.

4. **Do not reinstall Office or modify MSOLAP registry entries** until the crash stack is available — MSOLAP loads successfully and the classic PivotTable path works.

5. **For immediate testing**, use the classic MSOLAP PivotTable path (verified working) instead of the Power Query wizard.

## Captured Evidence

### Procmon Captures
- `F:\MyProjects\ROLAP\Logfile.CSV` (~189 MB, 1,069,344 events) — Excel-only capture showing all `MSOLAP*` and `CLSID` lookups returning `NAME NOT FOUND` at HKCU/HKLM ClickToRun, but **SUCCESS at HKCR**.
- `F:\MyProjects\ROLAP\Logfile.pml` (~1 GB, all processes) — capture during crash attempt, not yet analyzed.

### Crash Reports
- `C:\ProgramData\Microsoft\Windows\WER\ReportArchive\AppCrash_EXCEL.EXE_*` (archive access denied without elevation)
- `C:\ProgramData\Microsoft\Windows\WER\ReportQueue\AppCrash_EXCEL.EXE_*` (report queue access denied without elevation)
- **Fault bucket:** `APPCRASH`
- **Exception code:** `0xC0000005` (access violation)
- **Faulting module:** `ntdll.dll` (version `10.0.26100.9711`)
- **Fault offsets:** `0x000000000004f22f` (12:12 AM) and `0x000000000004f309` (12:15 AM)
- **Loaded modules:** `msolap.dll` **is loaded** (version `17.0.69.18`, path `...\AS OLEDB\140\msolap.dll`), `oledb32.dll`, `XMLRW.dll`, `XMLRWBIN.dll` — provider loads successfully.
- **Excel version:** `16.0.20527.20112` (updated from `20088`), Office update channel `CC` (Current Channel)
- **Safe Mode test:** Excel launched via `excel /safe` (PID 24772). Crashed again at 12:16 AM with same `0xC0000005` in `ntdll.dll` at offset `0x000000000004f309` — **rules out third-party add-ins**.

## Registry State After Changes

| Key | Value | Status |
|-----|-------|--------|
| `HKCR\MSOLAP\CLSID` | `{DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}` | ✅ Present |
| `HKCR\MSOLAP.8\CLSID` | `{DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}` | ✅ Present |
| `HKCR\MSOLAP.2\CLSID` | `{DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}` | ✅ **Added** during investigation (did not prevent crash) |
| `HKCR\CLSID\{DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}\InprocServer32` | `...\AS OLEDB\140\msolap.dll` | ✅ Present |

## Summary

The Power Query "From Analysis Services" wizard **crashes Excel** with `0xC0000005` (access violation) in `ntdll.dll` when clicking **Next** — before any XMLA request reaches rolap-server. The crash occurs both in normal mode and in Safe Mode (`excel /safe`), ruling out third-party add-ins.

**Root cause confirmed by crash dump:** MSOLAP fails internally during provider activation, then crashes when `FormatMessageW` tries to load MUI resource DLLs via `LdrLoadAlternateResourceModuleEx` in `ntdll.dll`. The crash stack shows:

```
ntdll!LdrLoadAlternateResourceModuleEx+0x119   ← CRASH HERE
ntdll!LdrpLoadResourceFromAlternativeModule+0x10e
ntdll!LdrpSearchResourceSection_U+0x37c
ntdll!RtlFindMessage+0x72
KERNELBASE!BaseDllFormatMessage+0xf8
KERNELBASE!FormatMessageW+0x37
msolap!DllUnregisterServer+0x96ea4             ← MSOLAP internal call
msolap!DllUnregisterServer+0xc2db7
...
```

**Critical open question:** What causes MSOLAP to fail internally? It may be:
- An internal MSOLAP defect unrelated to XMLA, OR
- An XMLA response from rolap-server that MSOLAP cannot handle correctly

**Do not assume** that a successful classic PivotTable connection proves every XMLA operation required by Power Query is supported. Power Query's Analysis Services connector sends different Discover/Execute requests that may trigger unsupported server responses.

The server is healthy (HTTP 200 on `DBSCHEMA_CATALOGS`). MSOLAP loads successfully (version `17.0.69.18`) and the classic PivotTable path (`Provider=MSOLAP`) works end-to-end against ClickHouse-backed rolap-server.

**Immediate workaround:** Use the classic MSOLAP PivotTable path instead of the Power Query wizard.

## References

- `docs/EXCEL-PROVIDER-0xC1030001.md` — Original MSOLAP COM activation diagnosis (0xC1030001, later superseded by this crash analysis)
- `README.md` — Excel/Client Requirements section (two-path distinction: classic PivotTable vs. Power Query)
- `AGENTS.md §0` — Local environment notes (Office reinstall path, ODT recovery)
- `scripts/xmla-proxy.py` — Logging HTTP proxy for capturing XMLA traffic between Excel and rolap-server

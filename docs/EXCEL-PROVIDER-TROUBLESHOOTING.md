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

## Recommended Next Steps

1. **Update Office** — Installed build `20527.20088` (21 Oct 2026); newer Current Channel build `20527.20112` (28 Oct 2026) available. Run **File → Account → Update Options → Update Now**, restart, retest the Power Query wizard.

2. **If crash persists after update** — Configure crash dumps for `EXCEL.EXE`:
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

3. **Do not reinstall Office or modify MSOLAP registry entries** until the crash stack is available — the provider loads successfully and the classic PivotTable path works.

4. **For immediate testing**, use the classic MSOLAP PivotTable path (verified working) instead of the Power Query wizard.

## References

- `docs/EXCEL-PROVIDER-0xC1030001.md` — Original MSOLAP COM activation diagnosis (0xC1030001, later superseded by this crash analysis)
- `README.md` — Excel/Client Requirements section (two-path distinction: classic PivotTable vs. Power Query)
- `AGENTS.md §0` — Local environment notes (Office reinstall path, ODT recovery)

## Summary

The Power Query "From Analysis Services" wizard **crashes Excel** with `0xC0000005` (access violation) in `ntdll.dll` when clicking **Next** — before any XMLA request reaches rolap-server. The crash occurs both in normal mode and in Safe Mode (`excel /safe`), ruling out third-party add-ins.

The server is healthy (HTTP 200 on `DBSCHEMA_CATALOGS`). MSOLAP loads successfully (version `17.0.69.18`) and the classic PivotTable path (`Provider=MSOLAP`) works end-to-end against ClickHouse-backed rolap-server.

The root cause is **not yet identified** — it is a provider/connector compatibility issue or an Excel build-specific defect (`20527.20088`). The MSOLAP.2 ProgID was registered but did not prevent the crash. Safe Mode test completed (crashed). Office update to `20527.20112` and crash dump collection are the recommended next diagnostic steps before any registry changes.

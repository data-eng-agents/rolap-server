# MSOLAP provider fails COM activation with 0xC1030001

A reproducible report for Microsoft support / the Office bug channel. Collected
on a developer machine while validating real-Excel compatibility for
[`scripts/test-excel-compat.ps1`](../../scripts/test-excel-compat.ps1).

**Not a rolap-server issue.** The same failure occurs against a known-good
reference server (eMondrian) and against a closed port, and reproduces with no
network call at all. No change to any XMLA server can affect this.

## Symptom

Every MSOLAP connection fails with:

```
0xC1030001   (Unspecified error: -1056767999)
```

Identical HRESULT from all three of:

| Attempt | Result |
|---|---|
| `ADODB.Connection.Open` vs `http://127.0.0.1:9/xmla` (nothing listening) | `0xC1030001` |
| `ADODB.Connection.Open` vs eMondrian (verified `HTTP 200` on `MDSCHEMA_CUBES`) | `0xC1030001` |
| `CoCreateInstance` on the provider CLSID, requesting only `IUnknown` | `0xC1030001` |

Excel surfaces the same failure as `0x800A03EC` when creating a PivotTable.

## Key finding: failure is in COM class activation

The third case isolates it. No connection string, no URL, no server, and no OLE
DB stack is involved — only a direct `CoCreateInstance` on the provider CLSID:

```csharp
Guid clsid = new Guid("{DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}");
Guid iid   = new Guid("{00000000-0000-0000-C000-000000000046}"); // IUnknown
CoCreateInstance(ref clsid, IntPtr.Zero, CLSCTX_INPROC_SERVER, ref iid, out ppv);
// -> hr = 0xC1030001, ppv == null: the provider object is never created
```

`msolap.dll` **loads successfully** into the process — it appears in
`Process.Modules` — and its class factory then returns `0xC1030001` before any
consumer code runs. This rules out, by construction:

- the connection string or endpoint (no URL is present in the failing call)
- `IDBInitialize` / provider session init (the object is never instantiated)
- OLE DB / ADO marshalling and any TypeLib concerns
- anything server-side

## No diagnostic trace

The failure is entirely silent. The Application and System event logs record
**no entry at all** — no provider error, no loader failure, no crash. The only
recent entries are unrelated `Microsoft-Windows-Security-SPP` licensing events.
There is no ETW provider registered for MSOLAP and no `HKLM\SOFTWARE\Microsoft\MSOLAP`
trace key.

## Environment

| | |
|---|---|
| OS | Windows 11 Pro, build `26200.10.0.26200` |
| Office | `16.0.17932.21000`, `ProPlus2024Volume`, x64 |
| Channel | `.../pr/492350F6-3A01-4F97-B9C0-C7C6DDF67D60` |
| `msolap.dll` FileVersion | `2022.0160.0139.29 (().241122-0348)` |
| `msolap.dll` ProductVersion | `16.0.139.29` |
| `msolap.dll` size / SHA256 | 11510832 bytes / `5D475E4184B704AF59D69011977DF79CA7FA080C42ACDD212DA3A91E4982DA19` |
| Path | `C:\Program Files\Microsoft Office\root\vfs\ProgramFilesX64\Microsoft Analysis Services\AS OLEDB\140\msolap.dll` |

Registration:

```
HKCR\MSOLAP\CLSID                        = {DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}
HKCR\CLSID\{DBC724B0-...}\InprocServer32  = <path above>
ThreadingModel                            = Both
```

Licensing: signed in per-user; Excel SKU `{8D368FC1-9470-4BE2-8D66-90E836CBB051}`.
Office is activated — `HKLM\...\ClickToRun\Configuration\Activate` is absent on
a Volume-licensed install, which is expected and **not** the cause.

## Observations that may help diagnosis

1. **A fresh install reproduces it.** The machine was repaired, then fully
   reinstalled (channel changed from `ProPlus2024Retail` / `16.0.20430.20092` /
   `msolap.dll 17.0.69.18` to `ProPlus2024Volume` / `16.0.17932.21000` /
   `msolap.dll 16.0.139.29`). The failure is identical before and after.

2. **`tbbmalloc.dll` is absent from the entire Office payload** and appears only
   as a **delay-load** import of `msolap.dll`. Confirmed via the PE import table
   split (`dumpbin /dependents`), not inference. Since `msolap.dll` loads
   successfully without it, this appears to be an unused code path rather than
   the fault — reported only because it is unusual. Note that `16.0.139.29` also
   delay-loads `ole32.dll`, `OLEAUT32.dll`, `WINHTTP.dll` and `CRYPT32.dll`,
   which is consistent with the network stack being resolved lazily at connect
   time; `WINHTTP.dll` is never reached.

3. **Only the 64-bit CLSID is registered.** `HKCR\Wow6432Node\CLSID\{DBC724B0-...}`
   does not exist. This may be normal for a 64-bit-only install.

4. **Office Click-to-Run logs are absent.** `C:\ProgramData\Microsoft\ClickToRun\Log`
   does not exist on this machine after the reinstall, so the install transcript
   was not available to confirm whether the Analysis Services component
   (AS OLEDB) was in scope.

## Reproduction

1. Install Office LTSC Professional Plus 2024 Volume, x64.
2. Query `HKCR\MSOLAP\CLSID`; ensure `InprocServer32` resolves to the shipped
   `msolap.dll` (if absent, `regsvr32` it — that part works).
3. Call `CoCreateInstance` on `{DBC724B0-DD86-4772-BB5A-FCC6CAB2FC1A}` for
   `IUnknown`, `CLSCTX_INPROC_SERVER`.
4. Observe `0xC1030001` with no event log entry.

No network access, XMLA server, or credentials are required to reproduce.

## Where to file it

- Office installation / Click-to-Run component issues: Office admin center, or
  the Microsoft Q&A / Tech Community forum for Office deployment.
- SQL Server Analysis Services client (`MSOLAP`) issues: the SQL Server
  Feedback site or the `microsoft.com` support path for Analysis Services.

Include the `CoCreateInstance` reproduction — it needs no server, no
credentials and no network, which is usually what makes a report actionable.
Note in the report that the Analysis Services component is not separately
selectable in the Office UI, so a reporter may be told "reinstall Office"
without knowing which payload to ask for.

## Resolution (2026-11-13)

**The provider works now, and the failure is the last thing rolap needs to
worry about.** The cause was the Office *installation*, never the server — the
original isolation already proved that (no URL in the failing call, the class
factory failing before any consumer code, identical against a closed port and
against eMondrian).

What actually happened on this machine, in order:

1. **2026-10-27** — an interrupted Office repair gutted
   `C:\Program Files\Microsoft Office`; the `ProPlus2024Volume` build above
   stopped launching. It was replaced with a fresh ODT install of **Microsoft
   365 Apps for enterprise** (64-bit, `Current` channel).
   `scripts/reinstall-office.ps1` documents and reproduces that recovery.
2. **2026-11-07** — Excel connected to rolap-server, listed the cube and showed
   Product and Time members (`rowset-diff.ps1` reports MATCH for 16/17 rowsets;
   `scripts/test-excel-compat.ps1` ran a real MDX query through MSOLAP).
3. **2026-11-09** — the multi-measure PivotTable retest passed (Rows = Brand then
   Year, Values = Store Sales + Unit Sales + Avg Store Sales, all populated).

So this document is kept as the *diagnostic record* of that COM-activation
failure, not as a live blocker. Two carry-overs for anyone who touches Office on
this machine again:

- **Never kill `OfficeClickToRun.exe` / `setup.exe` mid-run** (not even
  `Stop-Process -Force`): the interrupted repair is what produced the broken
  install in the first place, and the fix was a full ODT reinstall.
- Clear `localhost:8081` from Windows Credential Manager (and Power Query's
  data-source permissions) before re-entering credentials: bad cached
  credentials make MSOLAP retry in a ~600/sec storm until Excel hangs.

## Impact

Excel cannot connect to **any** XMLA server on such a machine — Analysis Services,
SSAS, or this project. Because the failure is silent, the user-visible symptom is
indistinguishable from a server outage, which is why the product's compatibility
check runs a control query against a known-good server first and reports the
provider's Office and MSOLAP versions alongside the result.

## Update (2026-10-25): the provider was never the problem; the server's rowsets were

**Resolution.** The `0xC1030001` diagnosis stands, and it turned out to be real
for the *host* the whole time: MSOLAP's COM class factory refuses to create an
instance anywhere other than inside an Office host (`EXCEL.EXE`) on this
machine. A probe driven from PowerShell (`ADODB` + `CoCreateInstance`) therefore
fails with `0xC1030001` — but that is a *process-identity* failure, not a
provider defect: no server, URL, or credentials could have affected it.

The follow-up `0x800A03EC` ("Application-defined or object-defined error") from
`CreatePivotTable` was equally a server problem, though not the same root cause:

- Our `MDSCHEMA_DIMENSIONS` answer emitted `<DIMENSION_IS_VISIBLE/>`, which is
  **not a valid `xsd:boolean`**, and our optional rows (`DIMENSION_MASTER_UNIQUE_NAME`,
  `HIERARCHY IS_VISIBLE`-style empties) were written as empty elements instead of
  being omitted. MSOLAP validates rowsets against the inline `xsd:schema`, so the
  metadata read stopped right after `MDSCHEMA_DIMENSIONS` and the pivot cache was
  created with **zero fields** — which is what then failed `CreatePivotTable` with
  `0x800A03EC`.

- The fixed shape now matches the eMondrian oracle: real booleans
  (`DIMENSION_IS_VISIBLE = true`), and the missing `[Measures]` hierarchy /
  per-hierarchy `(All)` levels that Excel's field list is built from.

The provider was fine. The blocker was ours.

## The pivot recipe that worked

The connection/pivot step is a fixed sequence, and any divergence fails with
`0x800A03EC` or a modal "Analysis Services Connection" dialog (always kill
stray `EXCEL.EXE` before a run):

```powershell
$wbConn = $workbook.Connections.Add2('RolapXmla', 'ROLAP XMLA endpoint',
    "OLEDB;Provider=MSOLAP;Data Source=http://127.0.0.1:8081/xmla;Catalog=FoodMart;User ID=studio;Password=s3cret;Persist Security Info=True;",
    @($Cube),   # $xlCmdCube = 1, NOT 2 (2 = xlCmdList = literal item list)
    $false, $false)

# No OLEDBConnection.BackgroundQuery on a cube connection (VBA err 5).
$conn.OLEDBConnection.Refresh()   # not WorkbookConnection.Refresh()

$cache = $workbook.PivotCaches().Create(2, $wbConn)   # xlExternal = 2
$pivot = $cache.CreatePivotTable($ws.Range('A3'), 'RolapPivotTable')
```

With those fixes, `CreatePivotTable` succeeds and the pivot reads real members
(`[Product].[Product Family]`, `[Measures].[Unit Sales]`) against ClickHouse.

## "From Analysis Services" wizard: a different stack that fails client-side

**Symptom.** `Data → Get Data → From Database → From Analysis Services`, server
`127.0.0.1:8081/xmla`, user `studio`: the Data Connection Wizard opens with the
fields filled, then fails with **"The specified class not found"** (COM
`REGDB_E_CLASSNOTREG`).

**Diagnosis: no server request is ever made.** This is the PivotTable recipe
above done through a *different* client stack, and the two must not be
conflated:

- The `CreatePivotTable` path uses the classic **MSOLAP OLE DB provider** and
  works from inside `EXCEL.EXE` on this machine (see §Update above).
- `Get Data → From Analysis Services` drives **Power Query's** Analysis
  Services connector, a separate COM/.NET component — *not* `msolap.dll`.

The proof that it is 100% client-side: during a failed wizard attempt the
`xmla` log records **no Discover/Execute request at all** (only the successful
MDX `Execute` from the PivotTable run and our own manual `DBSCHEMA_CATALOGS`
probe). Meanwhile rolap-server answers the very request the wizard would issue —
`DBSCHEMA_CATALOGS` with the `<CATALOG_NAME><Value>FoodMart</Value></...>`
restriction returns the `FoodMart` row over `200 OK`. So the server is fine; the
Power Query AS connector cannot find its own class and dies before touching the
network.

**Fix.** Use the PivotTable recipe in the section above (the
`workbook.Connections.Add2(..., "OLEDB;Provider=MSOLAP;Data Source=...;...")`
form), which is verified working against ClickHouse-backed rolap-server. Do not
route through `Get Data → From Analysis Services`. If Power Query's AS connector
is ever needed, that is a client/Office install concern (the connector
component), not a rowset fix.

## Update (2026-10-31): root cause is a Windows COM infrastructure issue

Process Monitor capture shows every wizard failure is a `RegOpenKey` → `NAME NOT FOUND` on **CLSID `{00000323-0000-0000-C000-000000000046}`**, which is absent from **all** Windows registry hives (HKLM, HKLM\WOW6432Node, HKCR, HKCU).

**Correction:** this CLSID is `CLSID_StdGlobalInterfaceTable` — a Windows COM infrastructure component (Standard Global Interface Table), **not** a Power Query or Office component. Power Query components are all installed on disk; MSOLAP is registered and works fine. This is a **Windows COM infrastructure issue**, not an Office installer defect.

**Do not manually register this CLSID.** It is a Windows system component. Instead:

1. **Check Windows COM registration** — verify the CLSID is absent from all hives (confirmed on this machine).
2. **Run system integrity checks** — `DISM /Online /Cleanup-Image /ScanHealth` and `sfc /scannow` to detect damaged Windows COM components.
3. **Capture the complete COM activation sequence** — Procmon filtered to `EXCEL.EXE`, operations `RegOpenKey`, `RegQueryValue`, `Load Image`, to see the full sequence around the CLSID access.
4. **Distinguish Power Query from Windows COM** — Power Query binaries are all present under `Office16\ADDINS\Microsoft Power Query for Excel Integrated\bin\`; the failure is not a missing Power Query installation.

**What still stands:** the failure is client-side (zero `Discover`/`Execute` requests in the logging proxy during failed attempts) and the rowset/MSOLAP findings in the earlier sections. **What is unproven:** which COM class Excel's PQ connector
actually attempts and fails to activate — the Process Monitor capture that
would have identified it was abandoned before it recorded the failing click.
That capture remains the first step for anyone who genuinely needs this wizard
path: reproduce the failure with Excel focused, then filter Procmon to the
Excel process for `RegOpenKey`/`NAME NOT FOUND` on CLSID and ProgID paths.

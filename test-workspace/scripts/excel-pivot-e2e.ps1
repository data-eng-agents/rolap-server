# End-to-end: a real Excel PivotTable over MSOLAP -> rolap-server -> ClickHouse.
#
# This is the acceptance test Phase 3 exists for. Everything else in the suite
# either mocks the client or asserts on strings; this builds the object a user
# actually builds, in the process a user actually runs it in:
#
#   Excel pivot engine -> MSOLAP provider (in-process) -> HTTP /xmla
#     -> rolap-mdx -> rolap-ir -> rolap-sql -> ClickHouse
#
# The pivot cache is created *out of process* from PowerShell, but every COM
# call is marshalled into EXCEL.EXE, so the provider is instantiated inside
# Excel. That matters: MSOLAP refuses `CreateInstance` with 0xC1030001 in a
# non-Office host on this machine (docs/EXCEL-PROVIDER-0xC1030001.md), so a
# PowerShell-side ADODB test can never prove anything about Excel.
#
# -KeepOpen leaves the workbook up so the window can be inspected (or driven by
# Orca) after the assertions pass.
param(
    [string]$XmlaUrl = 'http://127.0.0.1:8081/xmla',
    [string]$User = 'studio',
    [string]$Password = 's3cret',
    [string]$Catalog = 'FoodMart',
    [string]$Cube = 'Sales',
    [string]$RowHierarchy = '[Product].[Product Family]',
    [string]$Measure = '[Measures].[Unit Sales]',
    [string]$SavePath = '',
    # Control mode: eMondrian is the known-good XMLA server and needs no
    # credentials. Running the identical pivot build against it separates "our
    # response shape is wrong" from "this Excel build cannot build an OLAP pivot
    # this way at all", which are very different bugs.
    [switch]$NoAuth,
    [switch]$KeepOpen
)

$ErrorActionPreference = 'Stop'

if ($NoAuth) { $User = ''; $Password = '' }

# XlPivotTableSourceType / XlPivotFieldOrientation / XlCmdType constants.
# Spelled out rather than imported from the Office interop assembly, which is
# not a dependency of this repo. `xlCmdCube` is 1 -- 2 is `xlCmdList`, which
# makes Excel read CommandText as a literal list of items: no connection is
# attempted, the cache ends up with no fields, and the failure surfaces later
# as the useless 0x800A03EC from `CreatePivotTable`.
$xlExternal = 2
$xlCmdCube = 1
$xlRowField = 1
$xlDataField = 4
$xlSum = -4157

function ReleaseCom([object]$value) {
    if ($null -ne $value -and $value -is [System.__ComObject]) {
        [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($value)
    }
}

function Stop-Excel {
    Get-Process -Name 'EXCEL' -ErrorAction SilentlyContinue |
        Where-Object { $script:before -notcontains $_.Id } |
        Stop-Process -Force -ErrorAction SilentlyContinue
}

$script:before = @(Get-Process -Name 'EXCEL' -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Id)
if ($script:before.Count -gt 0) {
    throw 'Close Excel first: this script tracks the Excel process it starts.'
}

# `OLEDB;` tells Excel the source data is an OLE DB provider rather than a
# range. Without the prefix Excel treats the string as a named range.
#
# The catalog is part of the connection string, but the *cube* is not: for an
# OLAP source Excel takes the cube from the connection's CommandText
# (`xlCmdCube`), which is why `PivotCaches.Create` refuses a bare connection
# string with the generic 0x800A03EC. A recorded Analysis Services macro always
# goes through a WorkbookConnection, so this does too.
$connection = "OLEDB;Provider=MSOLAP;Data Source=$XmlaUrl;Catalog=$Catalog;" +
    "User ID=$User;Password=$Password;Persist Security Info=True;"

$excel = New-Object -ComObject Excel.Application
$excel.Visible = $true
$excel.DisplayAlerts = $false

$workbook = $null
$cache = $null
$pivot = $null

try {
    $workbook = $excel.Workbooks.Add()
    while ($workbook.Worksheets.Count -gt 1) { $workbook.Worksheets.Item(2).Delete() }
    $ws = $workbook.Worksheets.Item(1)
    $ws.Name = 'RolapPivot'

    Write-Host "==> Adding an OLAP connection to $XmlaUrl (catalog $Catalog, cube $Cube)"
    $wbConn = $workbook.Connections.Add2(
        'RolapXmla',
        'ROLAP XMLA endpoint',
        $connection,
        @($Cube),
        $xlCmdCube,
        $false,
        $false
    )
    Write-Host "    PASS  connection added (type $($wbConn.Type))"

    # Refresh the connection on its own first: this is the step that proves the
    # provider reached the server and the schema rowsets parsed, independently
    # of anything Excel's pivot engine does with them.
    #
    # `OLEDBConnection.Refresh()` rather than `WorkbookConnection.Refresh()`:
    # the latter round-trips through a dispatch adapter that rejects the call
    # from PowerShell ("Value does not fall within the expected range").
    #
    # No `BackgroundQuery = False` either -- on a cube connection Excel rejects
    # it outright (VBA: err 5, "Invalid procedure call or argument").
    $wbConn.OLEDBConnection.Refresh()
    Write-Host "    PASS  OLEDB connection refreshed (OLAP=$($wbConn.OLEDBConnection.OLAP))"

    Write-Host '==> Creating pivot cache'
    $cache = $workbook.PivotCaches().Create($xlExternal, $wbConn)
    Write-Host "    PASS  cache created; records=$($cache.RecordCount)"

    $pivot = $cache.CreatePivotTable($ws.Range('A3'), 'RolapPivotTable')
    Write-Host '    PASS  PivotTable created'

    # What the provider reported as browsable fields. Printing these is the
    # proof that MDSCHEMA_* came back in a shape Excel could consume: a field
    # list is built from the schema, before any cell is fetched.
    $names = @()
    foreach ($f in $pivot.PivotFields()) { $names += $f.Name }
    Write-Host "    fields ($($names.Count)):"
    foreach ($n in $names) { Write-Host "      $n" }

    if ($names -notcontains $RowHierarchy) {
        throw "the pivot field list has no '$RowHierarchy' -- MDSCHEMA_HIERARCHIES/LEVELS did not reach Excel"
    }
    if ($names -notcontains $Measure) {
        throw "the pivot field list has no '$Measure' -- MDSCHEMA_MEASURES did not reach Excel"
    }

    Write-Host "==> $RowHierarchy on rows, $Measure as the data field"
    $pivot.PivotFields($RowHierarchy).Orientation = $xlRowField
    $dataField = $pivot.PivotFields($Measure)
    $dataField.Orientation = $xlDataField
    $dataField.Function = $xlSum
    $pivot.RefreshTable()

    # The first position is the grand total row; the rest are the members.
    $rows = @()
    for ($r = 4; $r -le 4 + 8; $r++) {
        $label = $ws.Cells.Item($r, 1).Text
        $value = $ws.Cells.Item($r, 2).Text
        if ([string]::IsNullOrWhiteSpace($label)) { continue }
        $rows += [pscustomobject]@{ Label = $label; Value = $value }
    }
    Write-Host '==> Pivot grid read back from the sheet:'
    foreach ($row in $rows) { Write-Host ("      {0,-24} {1}" -f $row.Label, $row.Value) }

    $members = @($rows | Where-Object { $_.Label -ne 'Grand Total' })
    if ($members.Count -lt 2) {
        throw "expected at least two product-family members, got $($members.Count)"
    }
    $blank = @($members | Where-Object { [string]::IsNullOrWhiteSpace($_.Value) })
    if ($blank.Count -gt 0) {
        throw "$($blank.Count) product-family rows came back with no measure value"
    }

    if ($SavePath) {
        $workbook.SaveAs($SavePath)
        Write-Host "    PASS  saved to $SavePath"
    }

    Write-Host "`nPASS  Excel PivotTable served $($members.Count) members through MSOLAP"
}
catch {
    Write-Host "`nFAIL  $($_.Exception.Message)" -ForegroundColor Red
    throw
}
finally {
    if (-not $KeepOpen) {
        if ($null -ne $workbook) { try { $workbook.Close($false) } catch { } }
        ReleaseCom $workbook
        if ($null -ne $pivot) { ReleaseCom $pivot }
        if ($null -ne $cache) { ReleaseCom $cache }
        try { $excel.Quit() } catch { }
        ReleaseCom $excel
        [GC]::Collect()
        [GC]::WaitForPendingFinalizers()
        Start-Sleep -Seconds 2
        Stop-Excel
    }
    else {
        $proc = Get-Process -Name 'EXCEL' -ErrorAction SilentlyContinue |
            Where-Object { $script:before -notcontains $_.Id } |
            Select-Object -First 1
        if ($proc) { Write-Host "Excel left open: pid $($proc.Id) title '$($proc.MainWindowTitle)'" }
    }
}

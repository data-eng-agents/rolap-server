# Attach a PivotTable to an OLAP PivotCache, one variant per run.
#
# `PivotCache.CreatePivotTable` answers 1004 ("Application-defined or
# object-defined error") for an MSOLAP OLAP cache, which names no argument. This
# tries the documented call shapes one at a time, each in its own Excel process,
# because MSOLAP can raise a modal "Analysis Services Connection" dialog that
# hangs the whole run -- one attempt per process keeps that from hiding the rest.
#
# Every COM call is still marshalled into EXCEL.EXE, so the MSOLAP provider runs
# in Excel's process (it refuses to instantiate anywhere else on this machine;
# see docs/EXCEL-PROVIDER-0xC1030001.md).
#
# -SaveFirst writes the workbook to %TEMP% before creating the cache, to test
# the theory that an unsaved workbook cannot host an OLAP pivot cache.
#
# This is a diagnostic, not a test: it prints and exits 0.
param(
    [ValidateSet('A', 'B', 'C')]
    [string]$Variant = 'A',
    [string]$XmlaUrl = 'http://127.0.0.1:8081/xmla',
    [string]$User = 'studio',
    [string]$Password = 's3cret',
    [string]$Catalog = 'FoodMart',
    [string]$Cube = 'Sales',
    [switch]$SaveFirst,
    [switch]$NoAuth
)

$ErrorActionPreference = 'Stop'
if ($NoAuth) { $User = ''; $Password = '' }

# XlCmdType: xlCmdCube is 1. 2 is xlCmdList, which makes Excel read CommandText
# as a literal list of items -- no connection is made and the cache has no fields.
$xlCmdCube = 1
$xlExternal = 2

function ReleaseCom([object]$value) {
    if ($null -ne $value -and $value -is [System.__ComObject]) {
        [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($value)
    }
}

$before = @(Get-Process -Name 'EXCEL' -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Id)
if ($before.Count -gt 0) { throw 'Close Excel first: this script tracks the process it starts.' }

$connection = "OLEDB;Provider=MSOLAP;Data Source=$XmlaUrl;Catalog=$Catalog;" +
    "User ID=$User;Password=$Password;Persist Security Info=True;"

# Probe the endpoint *before* Excel starts. If it is down, MSOLAP raises a
# **modal** "Analysis Services Connection: <source> - analysis server is not
# running" dialog while building the pivot cache, and the script then hangs
# with no output at all -- a dead server, a bad port, or a proxy that has
# exited look identical from inside Excel. This makes the difference obvious.
$preflightBody = '<?xml version="1.0"?><soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/">' +
    '<soap:Body><Discover xmlns="urn:schemas-microsoft-com:xml-analysis">' +
    '<RequestType>DISCOVER_DATASOURCES</RequestType><Restrictions><RestrictionList/>' +
    '</Restrictions><Properties><PropertyList/></Properties></Discover></soap:Body></soap:Envelope>'
$preflightFile = Join-Path $env:TEMP 'rolap-preflight.xml'
[System.IO.File]::WriteAllText($preflightFile, $preflightBody, (New-Object System.Text.UTF8Encoding($false)))
$preflightCode = curl.exe -s --max-time 15 -o NUL -w '%{http_code}' -u "${User}:${Password}" `
    -X POST $XmlaUrl -H 'Content-Type: text/xml' `
    -H 'SOAPAction: "urn:schemas-microsoft-com:xml-analysis:Discover"' `
    --data-binary "@$preflightFile"
if ($preflightCode -ne '200') {
    throw "$XmlaUrl is not answering (curl HTTP $preflightCode). Start rolap-server first: " +
        'ROLAP_SCHEMA=test-workspace/schemas/foodmart_compat.yaml ROLAP_USERNAME=studio ' +
        'ROLAP_PASSWORD=s3cret cargo run -p rolap-server'
}
Write-Host "    preflight: $XmlaUrl answers 200 OK"

$excel = New-Object -ComObject Excel.Application
$excel.Visible = $true
$excel.DisplayAlerts = $false
$workbook = $excel.Workbooks.Add()

try {
    $ws = $workbook.Worksheets.Item(1)
    $ws.Activate()

    if ($SaveFirst) {
        $savePath = Join-Path $env:TEMP 'rolap-pivot-probe.xlsx'
        $workbook.SaveAs($savePath)
        Write-Host "    saved to $savePath"
    }

    $conn = $workbook.Connections.Add2(
        'RolapXmla', 'ROLAP XMLA endpoint', $connection, @($Cube), $xlCmdCube, $false, $false
    )
    Write-Host "    connection added: type=$($conn.Type) commandType=$($conn.OLEDBConnection.CommandType)"

    # No `BackgroundQuery = False` here: on a cube connection Excel rejects it
    # (VBA: err 5 "Invalid procedure call or argument") because the pivot engine
    # always fetches cube data synchronously.
    $conn.OLEDBConnection.Refresh()
    Write-Host "    connection refreshed: OLAP=$($conn.OLEDBConnection.OLAP)"

    $cache = $workbook.PivotCaches().Create($xlExternal, $conn)
    Write-Host "    cache created: olap=$($cache.OLAP) source=$($cache.SourceData)"

    switch ($Variant) {
        'A' { $pivot = $cache.CreatePivotTable($ws.Range('A3'), 'RolapPivotTable') }
        'B' { $pivot = $cache.CreatePivotTable('A3', 'RolapPivotTable') }
        'C' { $pivot = $ws.PivotTables().Add($cache, $ws.Range('A3'), 'RolapPivotTable') }
    }

    # `PivotFields` is the pivot's field list; `PivotCacheFields` is what the
    # cache actually read from the provider. They disagree in a useful way: an
    # OLAP cache with zero cache fields means the metadata read produced no
    # usable hierarchies, not that the pivot object was built wrong.
    # NOTE: both are *properties* in the Excel object model. Calling them with
    # `()` fails with "does not contain a method named 'PivotCacheFields'" --
    # which looks like an Excel/COM failure but is this script's own syntax,
    # and it hits the eMondrian control exactly the same way, so it can mask
    # whether the server under test actually answered the metadata walk.
    $cacheFields = $cache.PivotCacheFields
    Write-Host "    cache fields: $($cacheFields.Count)"
    for ($i = 1; $i -le $cacheFields.Count; $i++) {
        Write-Host "      cache[$i] $($cacheFields.Item($i).Name) / $($cacheFields.Item($i).SourceName)"
    }

    $names = @()
    foreach ($f in $pivot.PivotFields) { $names += $f.Name }
    Write-Host "    PASS variant $Variant : pivot created with $($names.Count) fields"
    foreach ($n in $names) { Write-Host "      $n" }
}
catch {
    Write-Host "    FAIL variant $Variant : $($_.Exception.Message)"
}
finally {
    try { $workbook.Close($false) } catch { }
    ReleaseCom $workbook
    try { $excel.Quit() } catch { }
    ReleaseCom $excel
    [GC]::Collect()
    [GC]::WaitForPendingFinalizers()
    Start-Sleep -Seconds 2
    Get-Process -Name 'EXCEL' -ErrorAction SilentlyContinue |
        Where-Object { $before -notcontains $_.Id } |
        Stop-Process -Force -ErrorAction SilentlyContinue
}

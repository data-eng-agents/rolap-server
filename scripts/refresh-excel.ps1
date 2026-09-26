# Refresh/create the ROLAP ClickHouse Excel test workbook.
#
#  1. python scripts/build-excel-data.py  -> data sheets via openpyxl
#     (Excel COM cell writes are unreliable in this environment, so all
#     cell data is written by openpyxl; COM only does metadata operations:
#     tables, queries, pivots.)
#  2. Excel COM: store refreshable Power Queries, try live-binding the
#     tables to them, build the native PivotTable, verify totals, save.
#
# Usage: powershell -ExecutionPolicy Bypass -File scripts/refresh-excel.ps1

param(
    [string]$ClickHouseUrl = "http://localhost:8123",
    [string]$User = "rolap",
    [string]$Password = "rolap",
    [string]$OutFile = "excel/ROLAP_ClickHouse_Test.xlsx"
)

$ErrorActionPreference = "Stop"

$SALES_SQL = @"
SELECT t.the_year AS Year, t.quarter AS Quarter, t.month_of_year AS Month,
       s.store_country AS Country, s.store_name AS Store,
       p.product_family AS Family, p.product_name AS Product,
       f.unit_sales AS Units, f.store_sales AS Sales, f.store_cost AS Cost
FROM foodmart.sales_fact_1997 f
JOIN foodmart.time_by_day t ON f.time_id = t.time_id
JOIN foodmart.store s ON f.store_id = s.store_id
JOIN foodmart.product p ON f.product_id = p.product_id
ORDER BY Year, Quarter, Country, Product
"@

$CUBES_SQL = "SELECT cube_name AS Cube, cube_label AS Label FROM foodmart.olap_definition ORDER BY cube_name"

function Get-MQuery($sql) {
    $flat = ($sql -replace '"', '""' -replace "`r`n", " " -replace "`n", " ").Trim()
    while ($flat -match "  ") { $flat = $flat -replace "  ", " " }
    return @'
let
    sql = "SQL_PLACEHOLDER",
    Source = Csv.Document(
        Web.Contents("http://localhost:8123/", [
            Query = [user="rolap", password="rolap", query=sql, default_format="CSVWithNames"]
        ]),
        [Delimiter=",", Encoding=65001, QuoteStyle=QuoteStyle.Csv]
    ),
    Headers = Table.PromoteHeaders(Source, [PromoteAllScalars=true])
in
    Headers
'@ -replace 'SQL_PLACEHOLDER', $flat
}

# ── 1. Data via openpyxl ───────────────────────────────────────
Write-Host "Building data sheets (openpyxl) ..."
& python scripts/build-excel-data.py
if ($LASTEXITCODE -ne 0) { throw "build-excel-data.py failed" }

# Ground truth for verification
$aggUri = "$ClickHouseUrl/?user=$User&password=$Password&query=" +
    [uri]::EscapeDataString("SELECT sum(store_sales) AS Rev FROM foodmart.sales_fact_1997") +
    "&default_format=JSON"
$grandRev = (Invoke-RestMethod -Uri $aggUri -Method Get).data[0].Rev
Write-Host "ClickHouse grand revenue: $grandRev"

# ── 2. Pivot + queries via COM ─────────────────────────────────
$excel = New-Object -ComObject Excel.Application
$excel.Visible = $false
$excel.DisplayAlerts = $false
try {
    $wb = $excel.Workbooks.Open((Join-Path (Get-Location) $OutFile))

    $salesWs = $wb.Worksheets.Item("Sales")
    $cubesWs = $wb.Worksheets.Item("Cubes")

    $salesQuery = $wb.Queries.Add("SalesQuery", (Get-MQuery $SALES_SQL))
    $cubesQuery = $wb.Queries.Add("CubesQuery", (Get-MQuery $CUBES_SQL))
    Write-Host "Stored Power Queries: SalesQuery, CubesQuery."

    # Try live-binding tables to the queries (falls back to static snapshot)
    $xlSrcQuery = 3; $xlSrcRange = 1; $xlYes = 1
    function Bind-Live($ws, $query, $tableName) {
        $old = $ws.ListObjects.Item($tableName)
        $dest = $ws.Range("A1")
        try {
            $old.Unlist()  # NOTE: .Delete() would wipe the snapshot data; Unlist keeps it
            $lo = $ws.ListObjects.Add($xlSrcQuery, $query, [Type]::Missing, $xlYes, $dest)
            $lo.Name = $tableName
            Write-Host "  ${tableName}: live Power Query bind OK."
            return $lo
        } catch {
            Write-Host "  ${tableName}: live bind failed ($($_.Exception.Message)); keeping snapshot."
            $used = $ws.UsedRange
            $lo = $ws.ListObjects.Add($xlSrcRange, $used, $null, $xlYes)
            $lo.Name = $tableName
            return $lo
        }
    }
    $salesTable = Bind-Live $salesWs $salesQuery "SalesRaw"
    Bind-Live $cubesWs $cubesQuery "CubesRaw" | Out-Null

    # ── Pivot ──
    $pivotWs = $wb.Worksheets.Add()
    $pivotWs.Name = "Pivot_Revenue"
    $pivotWs = $wb.Worksheets.Item("Pivot_Revenue")  # re-fetch (Add RCW quirk)
    $xlDatabase = 1
    $pc = $wb.PivotCaches().Create($xlDatabase, $salesTable.Range)
    $pt = $pc.CreatePivotTable($pivotWs.Range("A3"), "RevenuePivot")
    $pt.RowGrand = $true
    $pt.ColumnGrand = $true

    $xlRowField = 1; $xlColumnField = 2; $xlDataField = 4; $xlSum = -4157
    $f = $pt.PivotFields("Year"); $f.Orientation = $xlRowField
    $f = $pt.PivotFields("Quarter"); $f.Orientation = $xlRowField
    $f = $pt.PivotFields("Country"); $f.Orientation = $xlColumnField
    $f = $pt.PivotFields("Sales"); $f.Orientation = $xlDataField; $f.Function = $xlSum
    $f.Caption = "Sum of Sales"; $f.NumberFormat = "#,##0.00"
    $f = $pt.PivotFields("Units"); $f.Orientation = $xlDataField; $f.Function = $xlSum
    $f.Caption = "Sum of Units"; $f.NumberFormat = "#,##0"
    $pivotWs.Columns.Item("A").ColumnWidth = 14

    # ── Verify ──
    $wb.RefreshAll()
    Start-Sleep -Seconds 5
    $pivotTotal = [double]($pt.GetPivotData("Sum of Sales").Value2)
    $q1Total = [double]($pt.GetPivotData("Sum of Sales", "Year", 1997, "Quarter", "Q1").Value2)
    Write-Host "Pivot grand total (Sales): $pivotTotal ; ClickHouse: $grandRev"
    Write-Host "Pivot 1997-Q1 (Sales): $q1Total ; expected 1086.84"
    $ok = ([math]::Abs($pivotTotal - $grandRev) -lt 0.01) -and ([math]::Abs($q1Total - 1086.84) -lt 0.01)
    if (-not $ok) {
        Write-Host "WARNING: pivot totals differ from ClickHouse aggregates."
    } else {
        Write-Host "Pivot totals match ClickHouse. PASS"
    }

    $xlOpenXMLWorkbook = 51
    $wb.SaveAs((Join-Path (Get-Location) $OutFile), $xlOpenXMLWorkbook)
    Write-Host "Saved: $OutFile"
    $wb.Close($false)
} finally {
    $excel.Quit()
    [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($excel)
}

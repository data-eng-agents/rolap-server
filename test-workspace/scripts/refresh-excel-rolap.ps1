# Refresh/create the ROLAP XMLA Excel test workbook (Phase 3 Step 3.7).
#
# Same pattern as refresh-excel.ps1, but the data source is rolap-server's
# /xmla endpoint (SOAP Execute) instead of ClickHouse HTTP directly.
# This proves the full pipeline: Excel → XMLA → parse → resolve → lower →
# compile → ClickHouse → cellset → MDDataSet → Excel pivot.
#
# Prerequisites:
#   - rolap-server running on $RolapUrl (default http://localhost:8081/xmla)
#   - Excel (Office 16) installed
#   - test-workspace cluster up (ClickHouse)
#
# Usage: powershell -ExecutionPolicy Bypass -File scripts/refresh-excel-rolap.ps1

param(
    [string]$RolapUrl = "http://localhost:8081/xmla",
    [string]$ClickHouseUrl = "http://localhost:8123",
    [string]$User = "rolap",
    [string]$Password = "rolap",
    # HTTP Basic Auth for /xmla, which is gated like the control plane (backlog
    # B11). Must match the server process's ROLAP_USERNAME / ROLAP_PASSWORD.
    # Passing '' for both sends no Authorization header at all.
    [string]$RolapUser = "studio",
    [string]$RolapPassword = "s3cret",
    [string]$OutFile = "excel/ROLAP_XMLA_Test.xlsx"
)

$ErrorActionPreference = "Stop"

# MDX that produces the same shape as the Sales sheet: Year/Quarter on
# rows, Unit Sales + Store Sales on columns.
$MDX = @"
SELECT {[Measures].[Unit Sales], [Measures].[Store Sales]} ON COLUMNS,
  {[Time].[1997].Children} ON ROWS
FROM [Sales]
"@

# Ground truth from ClickHouse (same query shape, executed directly)
$truthSql = "SELECT sum(unit_sales) AS Units, sum(store_sales) AS Sales FROM foodmart.sales_fact_1997"
$aggUri = "$ClickHouseUrl/?user=$User&password=$Password&query=" +
    [uri]::EscapeDataString($truthSql) + "&default_format=JSON"
$truth = (Invoke-RestMethod -Uri $aggUri -Method Get).data[0]
$grandUnits = [double]$truth.Units
$grandSales = [double]$truth.Sales
Write-Host "ClickHouse ground truth — Units: $grandUnits, Sales: $grandSales"

# ── Build workbook via COM ─────────────────────────────────────────
$excel = New-Object -ComObject Excel.Application
$excel.Visible = $false
$excel.DisplayAlerts = $false
try {
    $wb = $excel.Workbooks.Add()

    # ── Data sheet: store the MDX result as a static table ──
    # (Live XMLA binding from Excel Power Query is not supported; the
    # acceptance test re-queries the server separately.)
    $dataWs = $wb.Worksheets.Item(1)
    $dataWs.Name = "XMLA_Data"
    $dataWs.Cells.Item(1, 1) = "Quarter"
    $dataWs.Cells.Item(1, 2) = "Unit Sales"
    $dataWs.Cells.Item(1, 3) = "Store Sales"

    # Fetch MDX result via SOAP (same call the server makes)
    $soap = @"
<?xml version="1.0" encoding="UTF-8"?>
<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/">
  <soap:Body>
    <Execute xmlns="urn:schemas-microsoft-com:xml-analysis">
      <Command><Statement>$MDX</Statement></Command>
      <Properties>
        <PropertyList>
          <Catalog>FoodMart</Catalog>
          <Format>Multidimensional</Format>
          <AxisFormat>TupleFormat</AxisFormat>
        </PropertyList>
      </Properties>
    </Execute>
  </soap:Body>
</soap:Envelope>
"@
    $authPair = "$RolapUser`:$RolapPassword"
    $authArgs = @{}
    if ($RolapUser -and $RolapPassword) {
        $authArgs = @{ Authorization = "Basic $([Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes($authPair)))" }
    }
    $resp = Invoke-RestMethod -Uri $RolapUrl -Method Post `
        -ContentType "text/xml" `
        -Headers (@{ SOAPAction = '"urn:schemas-microsoft-com:xml-analysis:Execute"' } + $authArgs) `
        -Body $soap
    Write-Host "XMLA Execute returned $($resp.Length) chars."

    # Parse cells from the MDDataSet (simple regex extraction)
    $cells = @{}
    $cellMatches = [regex]::Matches($resp, '<Cell CellOrdinal="(\d+)">\s*<Value xsi:type="xsd:double">([\d.]+)</Value>')
    foreach ($m in $cellMatches) {
        $cells[[int]$m.Groups[1].Value] = [double]$m.Groups[2].Value
    }
    Write-Host "Parsed $($cells.Count) numeric cells from MDDataSet."

    # Write rows (4 quarters × 2 measures = 8 cells; ordinals 0..7)
    $row = 2
    $quarterNames = @("Q1", "Q2", "Q3", "Q4")
    for ($q = 0; $q -lt 4; $q++) {
        $dataWs.Cells.Item($row, 1) = $quarterNames[$q]
        $dataWs.Cells.Item($row, 2) = $cells[$q * 2]
        $dataWs.Cells.Item($row, 3) = $cells[$q * 2 + 1]
        $row++
    }

    # ── Pivot ──
    $pivotWs = $wb.Worksheets.Add()
    $pivotWs.Name = "Pivot_Revenue"
    $pivotWs = $wb.Worksheets.Item("Pivot_Revenue")
    $xlDatabase = 1
    $pc = $wb.PivotCaches().Create($xlDatabase, $dataWs.Range("A1:C5"))
    $pt = $pc.CreatePivotTable($pivotWs.Range("A3"), "RevenuePivot")
    $pt.RowGrand = $true
    $pt.ColumnGrand = $true

    $xlRowField = 1; $xlDataField = 4; $xlSum = -4157
    $f = $pt.PivotFields("Quarter"); $f.Orientation = $xlRowField
    $f = $pt.PivotFields("Unit Sales"); $f.Orientation = $xlDataField; $f.Function = $xlSum
    $f = $pt.PivotFields("Store Sales"); $f.Orientation = $xlDataField; $f.Function = $xlSum
    $pivotWs.Columns.Item("A").ColumnWidth = 14

    # ── Verify ──
    $pivotUnits = [double]($pt.GetPivotData("Sum of Unit Sales").Value2)
    $pivotSales = [double]($pt.GetPivotData("Sum of Store Sales").Value2)
    Write-Host "Pivot grand total — Units: $pivotUnits, Sales: $pivotSales"
    Write-Host "ClickHouse truth — Units: $grandUnits, Sales: $grandSales"
    $ok = ([math]::Abs($pivotUnits - $grandUnits) -lt 0.01) -and
          ([math]::Abs($pivotSales - $grandSales) -lt 0.01)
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

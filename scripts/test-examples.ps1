# Executes every MDX example the desktop app ships with, against the live server.
#
#   powershell -ExecutionPolicy Bypass -File scripts/test-examples.ps1
#
# The examples in crates/rolap-desktop/apps/desktop/src/pages/Query.vue are the
# first thing a new user clicks, so they must resolve against the cube the server
# actually loaded. They used to reference FoodMart's classic members (Product
# Family, Store Region, [Time].[1997]) against sales_cube.yaml - whose database
# does not exist - so every example failed with either "unknown member" or
# "Database sales does not exist". This script exists so that cannot regress
# silently: the shipped examples are executed for real, here.
#
# KEEP IN SYNC with the `examples` array in Query.vue. If you add, remove or
# edit an example, change it in both places.
#
# Assumes rolap-server is already running (scripts/rolap-start.ps1 starts it).

param(
    [string]$BaseUrl = 'http://127.0.0.1:8081',
    [string]$Username = 'studio',
    [string]$Password = 's3cret'
)

$ErrorActionPreference = 'Continue'
$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot

$examples = @(
    @{
        Name = 'Unit Sales by Brand'
        Mdx  = "SELECT {[Measures].[Unit Sales]} ON COLUMNS,`n  {[Product].[Brand].Members} ON ROWS`nFROM [FoodMartSales]"
    }
    @{
        Name = 'Unit and Store Sales by Brand and Quarter'
        Mdx  = "SELECT {[Measures].[Unit Sales], [Measures].[Store Sales]} ON COLUMNS,`n  CROSSJOIN(`n    {[Product].[Brand].Members},`n    {[Time].[Quarter].Members}`n  ) ON ROWS`nFROM [FoodMartSales]"
    }
    @{
        Name = 'Store Sales by Year'
        Mdx  = "SELECT {[Measures].[Store Sales]} ON COLUMNS,`n  {[Time].[Year].Members} ON ROWS`nFROM [FoodMartSales]"
    }
)

$failures = @()
$requestFile = Join-Path $env:TEMP 'rolap-example-execute.xml'

Write-Host '=== shipped MDX examples execute against the loaded cube ==='

foreach ($example in $examples) {
    # Written to a file and passed with --data-binary: inline XML through
    # PowerShell/curl.exe loses its quotes and the server answers 400, which
    # looks like a server bug but is a shell quoting problem.
    $envelope = @"
<Envelope xmlns="http://schemas.xmlsoap.org/soap/envelope/"><Body><Execute xmlns="urn:schemas-microsoft-com:xml-analysis"><Command><Statement>$($example.Mdx)</Statement></Command></Execute></Body></Envelope>
"@
    [System.IO.File]::WriteAllText($requestFile, $envelope)

    $response = (& curl.exe -s -m 30 -X POST "$BaseUrl/xmla" `
        -H 'Content-Type: text/xml' `
        -H 'SOAPAction: "urn:schemas-microsoft-com:xml-analysis:Execute"' `
        --data-binary "@$requestFile") -join "`n"

    if ($response -match '<Fault>') {
        $fault = ([regex]::Match($response, '<faultstring>(.*?)</faultstring>', 'Singleline')).Groups[1].Value
        $fault = ($fault -replace '\s+', ' ').Trim()
        if ($fault.Length -gt 160) { $fault = "$($fault.Substring(0, 160))..." }
        Write-Host "  FAIL  $($example.Name)" -ForegroundColor Red
        Write-Host "        $fault" -ForegroundColor Red
        $failures += $example.Name
    }
    elseif ($response -notmatch 'ExecuteResponse') {
        Write-Host "  FAIL  $($example.Name) -> no ExecuteResponse (is the server running?)" -ForegroundColor Red
        $failures += $example.Name
    }
    else {
        $cells = ([regex]::Matches($response, '<Cell ')).Count
        Write-Host "  PASS  $($example.Name) -> $cells cells" -ForegroundColor Green
    }
}

Remove-Item $requestFile -ErrorAction SilentlyContinue

Write-Host ''
if ($failures.Count -gt 0) {
    Write-Host "FAILED: $($failures.Count) of $($examples.Count) example(s) do not resolve." -ForegroundColor Red
    Write-Host 'The examples and the loaded cube have drifted apart. Check that the cube name,'
    Write-Host 'measure names and dimension paths in Query.vue exist in the schema the server loaded.'
    exit 1
}

Write-Host "All $($examples.Count) examples resolved." -ForegroundColor Green
exit 0
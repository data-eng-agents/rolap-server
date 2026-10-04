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
#
# `/xmla` is behind HTTP Basic Auth (backlog B11), so these requests have to
# authenticate. The $Username/$Password parameters existed before the gate and
# were silently ignored - harmless while /xmla answered 200 to anyone, a hard
# 401 afterwards. Pass -Username '' / -Password '' to test an unauthenticated
# server; it will then answer 503 (fail closed) and every example will report
# "no ExecuteResponse" rather than a fault.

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

# Only send the header when we actually have a username. `-u ":"` would be
# rejected as malformed credentials instead of being absent.
$authArgs = @()
if ($Username -and $Password) { $authArgs = @('-u', "$Username`:$Password") }

Write-Host '=== shipped MDX examples execute against the loaded cube ==='

foreach ($example in $examples) {
    # Written to a file and passed with --data-binary: inline XML through
    # PowerShell/curl.exe loses its quotes and the server answers 400, which
    # looks like a server bug but is a shell quoting problem.
    $envelope = @"
<Envelope xmlns="http://schemas.xmlsoap.org/soap/envelope/"><Body><Execute xmlns="urn:schemas-microsoft-com:xml-analysis"><Command><Statement>$($example.Mdx)</Statement></Command></Execute></Body></Envelope>
"@
    [System.IO.File]::WriteAllText($requestFile, $envelope)

    # Capture the status code alongside the body. Without it a 401 or 503 is
    # indistinguishable from "the server isn't running", and the only hint is
    # that there is no <Fault> either - which is what the old message said.
    $statusFile = Join-Path $env:TEMP 'rolap-example-status.txt'
    $response = (& curl.exe -s -m 30 -o "$($requestFile).body" -w '%{http_code}' `
        -X POST "$BaseUrl/xmla" `
        @authArgs `
        -H 'Content-Type: text/xml' `
        -H 'SOAPAction: "urn:schemas-microsoft-com:xml-analysis:Execute"' `
        --data-binary "@$requestFile") -join "`n"
    $body = Get-Content "$($requestFile).body" -Raw -ErrorAction SilentlyContinue
    if ($null -eq $body) { $body = '' }

    if ($response -eq '401') {
        Write-Host "  FAIL  HTTP 401 - authentication failed" -ForegroundColor Red
        Write-Host "        /xmla requires HTTP Basic Auth. Pass -Username/-Password," -ForegroundColor Red
        Write-Host "        or start the server with matching ROLAP_USERNAME/ROLAP_PASSWORD." -ForegroundColor Red
        $failures += "$($example.Name) (401)"
    }
    elseif ($response -eq '503') {
        Write-Host "  FAIL  HTTP 503 - the server has no credentials configured" -ForegroundColor Red
        Write-Host "        It fails closed by design. Set ROLAP_USERNAME and" -ForegroundColor Red
        Write-Host "        ROLAP_PASSWORD on the server process, then restart it." -ForegroundColor Red
        $failures += "$($example.Name) (503)"
    }
    elseif ($response -ne '200') {
        Write-Host "  FAIL  HTTP $response" -ForegroundColor Red
        $failures += "$($example.Name) (HTTP $response)"
    }
    elseif ($body -match '<Fault>') {
        $fault = ([regex]::Match($body, '<faultstring>(.*?)</faultstring>', 'Singleline')).Groups[1].Value
        $fault = ($fault -replace '\s+', ' ').Trim()
        if ($fault.Length -gt 160) { $fault = "$($fault.Substring(0, 160))..." }
        Write-Host "  FAIL  $($example.Name)" -ForegroundColor Red
        Write-Host "        $fault" -ForegroundColor Red
        $failures += $example.Name
    }
    elseif ($body -notmatch 'ExecuteResponse') {
        Write-Host "  FAIL  $($example.Name) -> HTTP 200 but no ExecuteResponse" -ForegroundColor Red
        $failures += $example.Name
    }
    else {
        $cells = ([regex]::Matches($body, '<Cell ')).Count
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
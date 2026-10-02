# Smoke-checks the rolap-server control plane's authentication and L4 validation.
#
#   powershell -ExecutionPolicy Bypass -File scripts/test-control-plane.ps1
#
# Assumes rolap-server is already running (scripts/rolap-start.ps1 starts it).
# Verifies the three auth outcomes the spec promises, plus one real L4 validation
# against the live ClickHouse.
#
# Note on the JSON body: it is written to a file and passed with --data-binary
# rather than inline on the command line. Inline JSON through PowerShell/curl.exe
# gets its quotes stripped by the shell, and the server quite correctly answers
# 400 "malformed request body" - which reads like a server bug but is not one.

param(
    [string]$BaseUrl = 'http://127.0.0.1:8081',
    [string]$Username = 'studio',
    [string]$Password = 's3cret',
    [string]$SchemaPath = 'schemas/examples/foodmart_cube.yaml'
)

$ErrorActionPreference = 'Continue'
$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot

$failures = @()

function Check([string]$label, [int]$expected, [int]$actual) {
    if ($actual -eq $expected) {
        Write-Host "  PASS  $label -> $actual" -ForegroundColor Green
    } else {
        Write-Host "  FAIL  $label -> $actual (expected $expected)" -ForegroundColor Red
        $script:failures += $label
    }
}

function Http([string[]]$extra, [string]$url) {
    $args = @('-s', '-m', '20', '-o', 'NUL', '-w', '%{http_code}') + $extra + @($url)
    [int](& curl.exe @args)
}

Write-Host '=== authentication ==='
# 503 when the server itself has no credentials configured: fail closed rather
# than serve unauthenticated. 401 once credentials ARE configured but the
# request's are missing or wrong. Distinguishing these two matters - a 401 for a
# misconfigured server would suggest the client should retry, and it must not.
Check 'anonymous request is rejected' 401 (Http @() "$BaseUrl/server/info")
Check 'wrong password is rejected' 401 (Http @('-u', "$Username`:wrong") "$BaseUrl/server/info")
Check 'correct credentials are accepted' 200 (Http @('-u', "$Username`:$Password") "$BaseUrl/server/info")

Write-Host ''
Write-Host '=== xmla stays unauthenticated (tracked separately) ==='
$xmla = Http @() "$BaseUrl/xmla"
if ($xmla -ne 404 -and $xmla -ne 405) {
    Write-Host "  info  /xmla answered $xmla - reachable without credentials, as documented" -ForegroundColor Yellow
} else {
    Write-Host "  info  /xmla -> $xmla"
}

Write-Host ''
Write-Host "=== L4 validation of $SchemaPath against live ClickHouse ==="

# The endpoint takes BOTH `path` and `content` - it validates what you send, not
# what is on disk. Sending only `path` is a 400 "content is required", which is
# easy to misread as the server reading the wrong file.
$absSchema = Join-Path $repoRoot ($SchemaPath -replace '/', '\')
if (-not (Test-Path $absSchema)) {
    Write-Host "  FAIL  schema not found: $absSchema" -ForegroundColor Red
    exit 1
}
$payload = @{
    path    = $SchemaPath
    content = [System.IO.File]::ReadAllText($absSchema)
} | ConvertTo-Json -Compress

$bodyFile = Join-Path $env:TEMP 'rolap-validate-body.json'
# WriteAllText, not Set-Content: Windows PowerShell 5.1 adds a BOM with
# -Encoding UTF8 and a leading U+FEFF makes the JSON unparseable.
[System.IO.File]::WriteAllText($bodyFile, $payload, (New-Object System.Text.UTF8Encoding $false))

$outFile = Join-Path $env:TEMP 'rolap-validate-out.json'
$code = & curl.exe -s -m 120 -o $outFile -w '%{http_code}' `
    -u "$Username`:$Password" -X POST "$BaseUrl/schema/validate" `
    -H 'Content-Type: application/json' --data-binary "@$bodyFile"

Check 'validate returns 200' 200 ([int]$code)

$json = Get-Content $outFile -Raw
try {
    $o = $json | ConvertFrom-Json
    Write-Host "  ok             : $($o.ok)"
    Write-Host "  degraded       : $($o.degraded)"
    Write-Host "  physical_check : $($o.physical_check)"
    $names = ($o.checks | ForEach-Object { "$($_.level):$($_.name)" }) -join ', '
    Write-Host "  checks         : $names"
    if (-not $o.ok) {
        Write-Host '  FAIL  validation reported not-ok' -ForegroundColor Red
        $failures += 'L4 validation ok'
    }
} catch {
    Write-Host "  FAIL  unparseable response: $($json.Substring(0, [Math]::Min(300, $json.Length)))" -ForegroundColor Red
    $failures += 'L4 response parse'
}

Remove-Item $bodyFile, $outFile -Force -ErrorAction SilentlyContinue

Write-Host ''
if ($failures.Count -gt 0) {
    Write-Host "FAILED: $($failures -join ', ')" -ForegroundColor Red
    exit 1
}
Write-Host 'Control plane OK.' -ForegroundColor Green
exit 0
# Runs the compatibility harness against the live stack.
#
#   powershell -ExecutionPolicy Bypass -File scripts/test-harness.ps1
#
# Every setting here is load-bearing; the defaults baked into the harness do not
# match this project's Compose stack, and each mismatch fails with a confusing
# error rather than an obvious one:
#
#   CLICKHOUSE_USER / CLICKHOUSE_PASSWORD  The harness defaults to user `default`
#       with an empty password. The stack creates `rolap`/`rolap`, so without
#       these the run dies on AUTHENTICATION_FAILED against a server that is up
#       and healthy.
#   CLICKHOUSE_HTTP_PORT / _NATIVE_PORT    The harness defaults to 8124/9004.
#   ROLAP_USERNAME / ROLAP_PASSWORD        Credentials for rolap-server's
#       authenticated /xmla compatibility endpoint. These are distinct from the
#       ClickHouse warehouse credentials; the compatibility oracle remains
#       unauthenticated.
#   ROLAP_DUCKDB_SAMPLE                    Deliberately NOT set. The harness
#       takes the value verbatim and the test's working directory is the crate,
#       not the repo root, so a relative path resolves to nothing. Left unset,
#       it finds test-workspace/sample-data/duckdb/sample.duckdb relative to
#       CARGO_MANIFEST_DIR.
#   eMondrian                               Must be up first; run
#       scripts/rolap-start.ps1, which waits for it.

param(
    [string]$User = 'rolap',
    [string]$Password = 'rolap',
    [int]$HttpPort = 8123,
    [int]$NativePort = 9000,
    # Credentials for rolap-server's authenticated /xmla endpoint. These are
    # separate from the ClickHouse warehouse credentials above.
    [string]$RolapUser = 'studio',
    [string]$RolapPassword = 's3cret',
    # Omit to run the whole harness; otherwise a single --test target.
    [string]$TestTarget = ''
)

$ErrorActionPreference = 'Continue'
$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot

$vcvars = 'C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvarsall.bat'
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"

$bat = Join-Path $env:TEMP 'rolap-harness.bat'
$out = Join-Path $env:TEMP 'rolap-harness.txt'
$cargo = 'cargo test -p rolap-test-harness --offline -j 2'
if ($TestTarget) { $cargo += " --test $TestTarget" }

@"
@echo off
call "$vcvars" x64 >nul 2>&1
set CC=cl
set CXX=cl
set CLICKHOUSE_HTTP_PORT=$HttpPort
set CLICKHOUSE_NATIVE_PORT=$NativePort
set CLICKHOUSE_USER=$User
set CLICKHOUSE_PASSWORD=$Password
set ROLAP_USERNAME=$RolapUser
set ROLAP_PASSWORD=$RolapPassword
$cargo > "$out" 2>&1
"@ | Set-Content -Path $bat -Encoding ASCII

& cmd /c $bat | Out-Null
$code = $LASTEXITCODE

Get-Content $out | Select-String -Pattern 'test result|panicked|FAILED|^error|test .* \.\.\.' |
    Select-Object -First 40 | ForEach-Object { Write-Host ("  " + $_.Line.Trim()) }

exit $code
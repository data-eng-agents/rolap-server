<#
.SYNOPSIS
    Run cargo through one fixed environment, so builds stay incremental.

.DESCRIPTION
    Three crates in this tree compile C (aws-lc-sys, zstd-sys, psm — pulled in by
    clickhouse-arrow/turso). `cc-rs` records `CC`/`CXX` as build-script inputs,
    so a build run *without* them and a build run *with* them are different build
    units: the C crates recompile, and everything downstream (arrow, clickhouse,
    the workspace, the 300 MB server binary) is rebuilt and relinked with them.

    That is why "just run cargo test for a quick check" used to cost five
    minutes. This wrapper always sets the same environment, so the fingerprint
    never flips:

        powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 build -p rolap-server
        powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-sql --lib

    For pure-Rust crates the MSVC environment is not strictly needed, but using
    the wrapper anyway is what keeps the cache warm — do not mix the two.

    Output is written to a temp file and re-emitted, so it can never be mangled
    by a PowerShell pipeline mid-build.
#>
param()

# Simple (non-advanced) parameter binding on purpose: `$args` takes the whole
# cargo command line verbatim, including `-p`, `-j 2` and the `--` separator
# that hands flags to the test harness. Declaring an advanced parameter here
# makes PowerShell try to bind those as *script* parameters and fail.
$CargoArgs = $args

$ErrorActionPreference = 'Stop'

$vcvars = 'C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvarsall.bat'
$repo = Split-Path -Parent $PSScriptRoot
$log = Join-Path $env:TEMP 'rolap-cargo.log'
$bat = Join-Path $env:TEMP 'rolap-cargo.bat'

# `cargo` needs the rustup bin dir; the C toolchain needs vcvarsall.
# Both are set here, always, so the build fingerprint is identical every run.
$quoted = ($CargoArgs | ForEach-Object { '"' + $_ + '"' }) -join ' '
$lines = @(
    '@echo off'
    "call `"$vcvars`" x64 >nul 2>&1"
    'set CC=cl'
    'set CXX=cl'
    "set PATH=$env:USERPROFILE\.cargo\bin;%PATH%"
    "cd /d `"$repo`""
    "cargo $quoted > `"$log`" 2>&1"
    'exit /b %ERRORLEVEL%'
)
Set-Content -Path $bat -Value ($lines -join "`r`n") -Encoding ASCII

$started = Get-Date
& cmd.exe /c $bat
$code = $LASTEXITCODE
$elapsed = (Get-Date) - $started

# cargo already coloured/structured this; print it verbatim.
if (Test-Path $log) { Get-Content $log }
Write-Host ("[cargo.ps1] exit {0} in {1:mm\:ss}" -f $code, $elapsed) -ForegroundColor $(if ($code -eq 0) { 'Green' } else { 'Red' })

exit $code

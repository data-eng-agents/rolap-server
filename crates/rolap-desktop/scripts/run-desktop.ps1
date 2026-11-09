# Builds and launches the OlapAssist Studio desktop shell.
#
#   powershell -ExecutionPolicy Bypass -File crates/rolap-desktop/scripts/run-desktop.ps1
#
# Two things this handles that are easy to get wrong on this machine:
#
# 1. Rust is not on PATH in a plain agent shell. It lives in
#    %USERPROFILE%\.cargo\bin, so we prepend it.
# 2. The desktop crate compiles C via cc-rs (rolap-audit -> turso). Without the
#    MSVC environment initialised, cc-rs looks for clang-cl.exe and fails with
#    "failed to find tool". So we run cargo through vcvarsall.bat with CC=cl.
#
# The Vite dev server is NOT started here. Run start-vite.ps1 first, or use
# scripts/rolap-start.ps1 at the repo root which does both. If the window comes
# up blank, check that something is serving http://localhost:1420.
#
# -SkipBuild reuses the existing binary (useful while iterating on the frontend
# only, since the shell embeds apps\desktop\dist).

param(
    [switch]$SkipBuild,
    # Point the shell at the Vite dev server instead of the embedded dist.
    [switch]$Dev,
    # Runtime config, not the tracked template: the app rewrites this file on
    # every Settings change (comments are lost, credentials go in clear text).
    [string]$Config = (Join-Path $PSScriptRoot '..\OlapAssist.local.yaml')
)

$ErrorActionPreference = 'Stop'
$repoRoot = Resolve-Path (Join-Path $PSScriptRoot '..\..\..')
$crateDir = Join-Path $repoRoot 'crates\rolap-desktop'
$appDir = Join-Path $crateDir 'apps\desktop'
$exe = Join-Path $repoRoot 'target\debug\rolap-desktop.exe'

$vcvars = 'C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvarsall.bat'
if (-not (Test-Path $vcvars)) {
    $vcvars = 'C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat'
}
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"

function Invoke-Cargo([string[]]$CargoArgs, [string]$Label) {
    Write-Host "--- $Label ---"
    if (-not (Test-Path $vcvars)) {
        throw 'vcvarsall.bat not found. Without the MSVC environment the build fails with "failed to find tool clang-cl.exe".'
    }
    Push-Location $repoRoot
    try {
        & cmd /c "`"$vcvars`" x64 >nul 2>&1 && set CC=cl && set CXX=cl && cargo $CargoArgs"
        if ($LASTEXITCODE -ne 0) { throw "cargo $Label failed with exit code $LASTEXITCODE" }
    }
    finally { Pop-Location }
}

# Keep config discovery out of target\debug\, where the exe lives.
# Seed the runtime copy from the tracked, documented template on first run:
# writing into the template would leave the repo dirty and version credentials.
$template = Join-Path $PSScriptRoot '..\OlapAssist.yaml'
if (-not (Test-Path $Config) -and (Test-Path $template)) {
    Copy-Item $template $Config
    Write-Host "Seeded $(Split-Path -Leaf $Config) from the tracked template"
}
if (Test-Path $Config) {
    $env:ROLAP_ASSIST_CONFIG = (Resolve-Path $Config).Path
    Write-Host "Config: $($env:ROLAP_ASSIST_CONFIG)"
} else {
    Write-Warning "Config not found at $Config - the app will use defaults."
}

if (-not $SkipBuild) {
    Get-Process -Name 'rolap-desktop' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 1
    if ($Dev) {
        Invoke-Cargo @('build', '-p', 'rolap-desktop') 'build desktop'
    } else {
        # No -Dev: the shell embeds apps\desktop\dist, so make sure it is current.
        Write-Host '--- building frontend (dist) ---'
        Push-Location $appDir
        try {
            npx.cmd vite build
            if ($LASTEXITCODE -ne 0) { throw "vite build failed with exit code $LASTEXITCODE" }
        }
        finally { Pop-Location }
        Invoke-Cargo @('build', '-p', 'rolap-desktop') 'build desktop'
    }
}

if (-not (Test-Path $exe)) { throw "Binary not found: $exe" }

Write-Host ''
Write-Host 'Launching OlapAssist Studio ...'
Write-Host '  logs: ~/OlapAssistant/logs/app.log.<YYYY-MM-DD>  (JSON lines)'
Write-Host '  view them in-app via the bug icon in the header, or /logs'
Write-Host ''

# Schema paths in OlapAssist.yaml are relative to the repository root
# (`schema: schemas/examples/foodmart_cube.yaml`); rolap-desktop resolves them
# against ROLAP_WORKSPACE_ROOT or the working directory. Launching with
# -WorkingDirectory $crateDir alone leaves Explorer and the Schema file list
# empty and logs "parent directory does not exist".
$env:ROLAP_WORKSPACE_ROOT = (Split-Path -Parent (Split-Path -Parent $crateDir))
$proc = Start-Process -FilePath $exe -WorkingDirectory $crateDir -PassThru
Write-Host "pid: $($proc.Id)"

Start-Sleep -Seconds 4
if ($proc.HasExited) {
    throw "Exited immediately with code $($proc.ExitCode). Check the log file for the reason."
}
# Starts the whole OlapAssist Studio dev environment in one command:
#   rolap-server + Vite dev server + the desktop client.
#
#   powershell -ExecutionPolicy Bypass -File scripts/rolap-start.ps1
#
# Order matters and is not arbitrary:
#   1. Compose stack first - the server validates against live ClickHouse and
#      eMondrian, and both are cold-starting JVM/container workloads.
#   2. rolap-server next - it is the slowest to build and the client talks to it
#      on startup, so a failure here surfaces before a window opens.
#   3. Vite before the client - the Tauri shell loads http://localhost:1420, so
#      launching first shows a blank window until the server answers.
#   4. Client last.
#
# Everything runs in the background; Ctrl-C stops the script but leaves the
# children alone. Use scripts/stop-all.ps1 to tear down, or -Stop when re-running.
#
# Notes that cost time if you do not know them:
#   - ROLAP_CLICKHOUSE_ENDPOINT must be 127.0.0.1, never localhost. On Windows
#     localhost resolves to ::1 first and clickhouse-arrow fails with "Could not
#     resolve destination" (ADR-0010).
#   - Vite binds [::1]:1420 because it listens on "localhost". The Tauri devUrl
#     also says localhost, so that works - but 127.0.0.1:1420 is refused. Same
#     trap as above, and the reason this script does not "fix" it with --host.
#   - ClickHouse credentials are rolap/rolap. The harness and the compose stack
#     disagree on defaults; scripts/test-harness.ps1 documents that.

param(
    [int]$ServerPort = 8081,
    [int]$VitePort = 1420,
    [string]$Username = 'studio',
    [string]$Password = 's3cret',
    [string]$ClickHouse = '127.0.0.1:9000',
    # Skip the Compose bring-up (already running).
    [switch]$SkipInfra,
    # Skip rebuilding rolap-server.
    [switch]$SkipServerBuild,
    # Skip rebuilding the frontend dist (the client embeds it).
    [switch]$SkipClientBuild,
    # Start the pieces but do not launch the desktop window.
    [switch]$NoClient,
    # Stop anything already running first.
    [switch]$Stop
)

$ErrorActionPreference = 'Continue'
$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot

$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
$vcvars = 'C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvarsall.bat'
$appDir = Join-Path $repoRoot 'crates\rolap-desktop\apps\desktop'
$desktopScripts = Join-Path $repoRoot 'crates\rolap-desktop\scripts'

function Say($msg) { Write-Host "==> $msg" }
function Die($msg) { Write-Host "FAILED: $msg" -ForegroundColor Red; exit 1 }

if ($Stop) {
    Say 'stopping anything already running'
    Get-Process -Name 'rolap-desktop', 'rolap-server' -ErrorAction SilentlyContinue |
        Stop-Process -Force -ErrorAction SilentlyContinue
    Get-CimInstance Win32_Process -Filter "Name = 'node.exe'" -ErrorAction SilentlyContinue |
        Where-Object { $_.CommandLine -like '*vite*' } |
        ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Seconds 2
}

# ---------------------------------------------------------------- infrastructure
if (-not $SkipInfra) {
    Say 'bringing up ClickHouse + eMondrian'
    docker compose -f test-workspace/docker-compose.test.yml up -d emondrian foodmart-db clickhouse

    # eMondrian is Tomcat/JVM: the reference oracle answers 200 only once it has
    # finished booting. Not waiting here just moves the failure later.
    Say 'waiting for eMondrian (JVM cold start)'
    $emondrian = $false
    for ($i = 0; $i -lt 40; $i++) {
        Start-Sleep -Seconds 5
        $code = curl.exe -s -m 10 -o NUL -w '%{http_code}' -X POST `
            'http://localhost:8080/emondrian/xmla' -H 'Content-Type: text/xml' -d '<x/>'
        if ($code -eq '200') { $emondrian = $true; break }
        Write-Host "    not up yet ($code)"
    }
    if (-not $emondrian) {
        Die 'eMondrian never answered on :8080. Compatibility tests will fail. Check: docker ps'
    }
}

# ---------------------------------------------------------------- rolap-server
if (-not $SkipServerBuild) {
    if (-not (Test-Path $vcvars)) {
        Die 'vcvarsall.bat not found. rolap-server links C code and needs the MSVC env (CC=cl).'
    }
    Say 'building rolap-server'
    Push-Location $repoRoot
    try {
        & cmd /c "`"$vcvars`" x64 >nul 2>&1 && set CC=cl && set CXX=cl && cargo build -p rolap-server --offline"
        if ($LASTEXITCODE -ne 0) { Die "cargo build -p rolap-server failed ($LASTEXITCODE)" }
    }
    finally { Pop-Location }
}

# A running server holds the exe; replace it rather than failing to link.
Get-Process -Name 'rolap-server' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Seconds 2

$env:ROLAP_BIND = "127.0.0.1:$ServerPort"
$env:ROLAP_SERVER_PORT = $null
$env:ROLAP_CLICKHOUSE_ENDPOINT = $ClickHouse
$env:ROLAP_USERNAME = $Username
$env:ROLAP_PASSWORD = $Password

Say "starting rolap-server on 127.0.0.1:$ServerPort (ClickHouse $ClickHouse)"
$server = Start-Process -FilePath (Join-Path $repoRoot 'target\debug\rolap-server.exe') `
    -WorkingDirectory $repoRoot -PassThru

$up = $false
for ($i = 0; $i -lt 15; $i++) {
    Start-Sleep -Seconds 2
    if ($server.HasExited) { Die "rolap-server exited immediately ($($server.ExitCode))" }
    $code = curl.exe -s -m 5 -o NUL -w '%{http_code}' -u "$Username`:$Password" "http://127.0.0.1:$ServerPort/server/info"
    if ($code -eq '200') { $up = $true; break }
}
if (-not $up) { Die "control plane never answered 200 on :$ServerPort" }
Write-Host "    ready (pid $($server.Id))"

# ---------------------------------------------------------------- vite
$viteAlready = (Test-NetConnection -ComputerName ::1 -Port $VitePort -WarningAction SilentlyContinue).TcpTestSucceeded
if ($viteAlready) {
    Say "Vite already listening on :$VitePort, reusing it"
} else {
    Say "starting Vite dev server on :$VitePort (binds [::1])"
    Start-Process -FilePath 'npx.cmd' `
        -ArgumentList @('vite', '--port', $VitePort, '--strictPort') `
        -WorkingDirectory $appDir -WindowStyle Hidden | Out-Null

    $viteUp = $false
    for ($i = 0; $i -lt 30; $i++) {
        Start-Sleep -Seconds 2
        if ((Test-NetConnection -ComputerName ::1 -Port $VitePort -WarningAction SilentlyContinue).TcpTestSucceeded) {
            $viteUp = $true
            break
        }
    }
    if (-not $viteUp) { Die "Vite never started on :$VitePort" }
    Write-Host '    ready'
}

# ---------------------------------------------------------------- desktop client
if ($NoClient) {
    Say 'skipping the desktop client (-NoClient)'
} else {
    if (-not $SkipClientBuild) {
        Say 'building the frontend bundle the client embeds'
        Push-Location $appDir
        try {
            npx.cmd vite build
            if ($LASTEXITCODE -ne 0) { Die "vite build failed ($LASTEXITCODE)" }
        }
        finally { Pop-Location }
    }

    $exe = Join-Path $repoRoot 'target\debug\rolap-desktop.exe'
    if (-not (Test-Path $exe)) {
        if (-not (Test-Path $vcvars)) { Die 'vcvarsall.bat not found; the client needs the MSVC env to link.' }
        Say 'building rolap-desktop'
        Push-Location $repoRoot
        try {
            & cmd /c "`"$vcvars`" x64 >nul 2>&1 && set CC=cl && set CXX=cl && cargo build -p rolap-desktop --offline"
            if ($LASTEXITCODE -ne 0) { Die "cargo build -p rolap-desktop failed ($LASTEXITCODE)" }
        }
        finally { Pop-Location }
    }
    if (-not (Test-Path $exe)) { Die "client binary not found at $exe" }

    Get-Process -Name 'rolap-desktop' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 1

    # Keep config discovery out of target\debug\, where the exe lives.
    #
    # The app *rewrites* this file on every Settings change - serde drops the
    # comments and writes credentials in clear text - so it must not be the
    # tracked template. `OlapAssist.yaml` stays the documented, versioned
    # template; the runtime copy is `OlapAssist.local.yaml` (gitignored),
    # seeded from the template once.
    $template = Join-Path $repoRoot 'crates\rolap-desktop\OlapAssist.yaml'
    $cfg = Join-Path $repoRoot 'crates\rolap-desktop\OlapAssist.local.yaml'
    if (-not (Test-Path $cfg)) {
        if (-not (Test-Path $template)) { Die "no OlapAssist.yaml template at $template" }
        Copy-Item $template $cfg
        Say 'seeded OlapAssist.local.yaml from the tracked template'
    }
    $env:ROLAP_ASSIST_CONFIG = $cfg
    # Schema paths in OlapAssist.yaml are relative to the repository root
    # (`schema: schemas/examples/foodmart_cube.yaml`), and rolap-desktop resolves
    # them against ROLAP_WORKSPACE_ROOT or the process working directory. Without
    # this, launching from crates\rolap-desktop leaves Explorer and the Schema
    # file list empty and logs "parent directory does not exist".
    $env:ROLAP_WORKSPACE_ROOT = $repoRoot

    Say 'launching OlapAssist Studio'
    $client = Start-Process -FilePath $exe `
        -WorkingDirectory (Join-Path $repoRoot 'crates\rolap-desktop') -PassThru
    Write-Host "    pid $($client.Id)"
}

Write-Host ''
Write-Host 'Everything is up.' -ForegroundColor Green
Write-Host "  control plane : http://127.0.0.1:$ServerPort  (Basic auth $Username / <password>)"
Write-Host "  xmla          : http://127.0.0.1:$ServerPort/xmla  (same Basic auth as the control plane)"
Write-Host "  vite          : http://localhost:$VitePort"
Write-Host '  logs          : ~/OlapAssistant/logs/app.log.<YYYY-MM-DD>  (or the bug icon in-app)'
Write-Host ''
Write-Host 'Tear down with: powershell -File scripts/rolap-start.ps1 -Stop'
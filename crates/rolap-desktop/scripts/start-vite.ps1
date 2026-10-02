# Starts the Vite dev server that the Tauri shell loads during development.
#
#   powershell -ExecutionPolicy Bypass -File crates/rolap-desktop/scripts/start-vite.ps1
#
# Tauri is configured with devUrl http://localhost:1420 (see tauri.conf.json),
# so the port has to match. --strictPort makes a port clash fail loudly instead
# of silently moving to 1421, which would leave the window blank.
#
# Note: Vite binds "localhost", which on Windows resolves to ::1 first, so the
# server listens on [::1]:1420 and http://127.0.0.1:1420/ is refused. That is
# fine for Tauri (it uses localhost) but breaks any client hardcoded to
# 127.0.0.1. Pass -Host4 to also bind IPv4. See docs/adr/0010 for the same
# localhost-vs-127.0.0.1 trap on the ClickHouse native endpoint.

param(
    [int]$Port = 1420,
    # Bind 127.0.0.1 as well, so 127.0.0.1:<port> works too.
    [switch]$Host4
)

$ErrorActionPreference = 'Stop'
$appDir = Join-Path (Split-Path -Parent $PSScriptRoot) 'apps\desktop'
if (-not (Test-Path $appDir)) { throw "Frontend directory not found: $appDir" }

$probed = (Test-NetConnection -ComputerName ::1 -Port $Port -WarningAction SilentlyContinue).TcpTestSucceeded
if ($probed) {
    Write-Host "Vite already listening on [::1]:$Port, reusing it."
    exit 0
}

$viteArgs = @('vite', '--port', "$Port", '--strictPort')
if ($Host4) { $viteArgs += @('--host', '127.0.0.1') }

Write-Host "Starting Vite on port $Port (strict) ..."
Push-Location $appDir
try {
    $proc = Start-Process -FilePath 'npx.cmd' -ArgumentList $viteArgs -WindowStyle Hidden -PassThru
} finally {
    Pop-Location
}

$up = $false
for ($i = 0; $i -lt 30; $i++) {
    Start-Sleep -Seconds 2
    if ((Test-NetConnection -ComputerName ::1 -Port $Port -WarningAction SilentlyContinue).TcpTestSucceeded) {
        $up = $true
        break
    }
    if ($proc.HasExited) { throw "Vite exited immediately ($($proc.ExitCode))" }
}
if (-not $up) { throw "Vite never started on :$Port" }
Write-Host "Vite ready on http://localhost:$Port (pid $($proc.Id))"

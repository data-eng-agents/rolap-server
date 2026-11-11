<#
.SYNOPSIS
    End-to-end gate for the remote-server control plane: start a real server,
    probe it over HTTP, prove the probe's own checks can fail, then check the
    startup refusal.

.DESCRIPTION
    `remote-server-probe.ps1` checks one running server. This script is what
    makes those checks runnable at any time without a test cluster, and it is
    the only place the two assertions that catch *config plumbing* bugs live:

      * -ExpectLogDir: the server is started with --log-dir, and
        GET /logs/app/files must report that directory. The writer honoured the
        flag while the log API re-derived the path from the environment, so the
        manager showed a directory nobody writes to (24 of 36 probe checks
        failed, all from that one cause).
      * -ExpectSchemaPath: /server/info must name the schema file the process
        actually loaded, not the repository-relative default (which a service
        cannot read, and through which a reload silently fails).

    It also runs the probe a second time with a deliberately wrong -ExpectLogDir
    and requires it to fail. Without that negative control, a check that has
    quietly stopped comparing anything still reports PASS.

    ClickHouse is not dialled at startup, so no compose stack is needed.

.PARAMETER Port
    Port for the throwaway server. Default 8099.

.PARAMETER ServerExe
    Default: target\debug\rolap-server.exe in this repository.

.PARAMETER KeepTemp
    Leave the temp data/log directory in place (for post-mortem).

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File test-workspace/scripts/remote-server-e2e.ps1
#>
[CmdletBinding()]
param(
    [int]$Port = 8099,
    [string]$ServerExe,
    [switch]$KeepTemp
)

$ErrorActionPreference = 'Stop'

$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if (-not $ServerExe) { $ServerExe = Join-Path $repo 'target\debug\rolap-server.exe' }
if (-not (Test-Path $ServerExe)) {
    throw "server binary not found: $ServerExe - run: powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 build -p rolap-server"
}

$probe = Join-Path $PSScriptRoot 'remote-server-probe.ps1'
$base = Join-Path $env:TEMP 'rolap-e2e'
$logDir = Join-Path $base 'logs'
$schema = Join-Path $repo 'schemas\examples\foodmart_cube.yaml'
$user = 'studio'
$pass = 's3cret'

$script:fail = 0
function Step([string]$name) { Write-Host ''; Write-Host "=== $name ===" -ForegroundColor Cyan }
function Verdict([string]$name, [bool]$ok, [string]$detail) {
    if ($ok) { Write-Host "  OK    $name" }
    else { $script:fail++; Write-Host "  BROKEN $name" -ForegroundColor Red; if ($detail) { Write-Host "         $detail" } }
}

# A leftover process would hold the port and answer the probe with someone
# else's configuration - the exact confusion this script exists to prevent.
Step '0. clear leftovers'
Get-Process -Name 'rolap-server' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Seconds 1
if (Test-Path $base) { Remove-Item $base -Recurse -Force }
New-Item -ItemType Directory -Path $base | Out-Null

$server = $null
try {
    Step "1. start $ServerExe on 127.0.0.1:$Port"
    $env:ROLAP_USERNAME = $user
    $env:ROLAP_PASSWORD = $pass
    # Loopback only: the bind policy refuses cleartext elsewhere, and this
    # script is about the log plane, not about TLS.
    $server = Start-Process -FilePath $ServerExe -PassThru -WorkingDirectory $repo -ArgumentList @(
        'run', '--bind', "127.0.0.1:$Port",
        '--log-dir', $logDir,
        '--db-path', (Join-Path $base 'rolap.db'),
        '--schema', $schema
    )
    Write-Host "  pid $($server.Id); log dir $logDir"

    $up = $false
    for ($i = 0; $i -lt 30; $i++) {
        Start-Sleep -Seconds 1
        if ($server.HasExited) { break }
        $code = & curl.exe --noproxy '*' -s -m 5 -o NUL -w '%{http_code}' -u "${user}:${pass}" "http://127.0.0.1:$Port/server/info"
        if ($code -eq '200') { $up = $true; break }
    }
    if (-not $up) {
        throw "the server did not answer /server/info on 127.0.0.1:$Port (exited=$($server.HasExited))"
    }

    Step '2. probe with the paths the server was given'
    & powershell -ExecutionPolicy Bypass -File $probe `
        -BaseUrl "http://127.0.0.1:$Port" -Username $user -Password $pass `
        -ExpectLogDir $logDir -ExpectSchemaPath $schema
    Verdict 'probe passes against a correctly configured server' ($LASTEXITCODE -eq 0) "probe exit $LASTEXITCODE"

    Step '3. negative control: probe told the wrong log dir'
    $controlOut = Join-Path $base 'negative-control.txt'
    & powershell -ExecutionPolicy Bypass -File $probe `
        -BaseUrl "http://127.0.0.1:$Port" -Username $user -Password $pass `
        -ExpectLogDir (Join-Path $base 'not-the-real-dir') *>&1 | Out-File $controlOut -Encoding utf8
    $controlExit = $LASTEXITCODE
    $controlText = [System.IO.File]::ReadAllText($controlOut)
    Verdict 'probe fails when the reported log dir is wrong' ($controlExit -ne 0) 'the check asserts nothing - it passed with a wrong directory'
    # Naming the check, not just the exit code: a probe that broke for any other
    # reason would also exit non-zero and look like proof.
    Verdict 'the failure is the log dir check, not something else' (
        $controlText -match 'FAIL\s+dir is the directory the server was started with'
    ) $controlText
    Verdict 'only that one check fails' ($controlText -match '(\d+) passed, 1 failed') $controlText
}
finally {
    Step '4. stop'
    if ($server -and -not $server.HasExited) { Stop-Process -Id $server.Id -Force -ErrorAction SilentlyContinue }
    Get-Process -Name 'rolap-server' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 1
    if (-not $KeepTemp -and (Test-Path $base)) { Remove-Item $base -Recurse -Force -ErrorAction SilentlyContinue }
}

Step '5. startup refusal (SPEC 2.4)'
& powershell -ExecutionPolicy Bypass -File $probe -CheckRefusal -ServerExe $ServerExe
Verdict 'a non-loopback bind without a certificate is refused' ($LASTEXITCODE -eq 0) "probe exit $LASTEXITCODE"

Write-Host ''
if ($script:fail -eq 0) {
    Write-Host 'remote-server e2e: OK' -ForegroundColor Green
    exit 0
}
Write-Host "remote-server e2e: $script:fail broken" -ForegroundColor Red
exit 1

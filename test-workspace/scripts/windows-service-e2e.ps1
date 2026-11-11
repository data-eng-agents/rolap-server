<#
.SYNOPSIS
    Acceptance test for `rolap-server` installed as a Windows service: install,
    query the SCM, kill the process, prove it comes back, read its log, uninstall.

.DESCRIPTION
    SPEC A7 says a service must restart within 30 s of a crash and must write its
    log to the configured directory. Both are properties of the *SCM* plus the
    recovery flags `install-windows-service.ps1` sets, so neither can be checked
    from a unit test: the service has to exist, run under LocalSystem, and be
    killed for real.

    Every step prints, and the transcript is written to %TEMP% so the run can be
    pasted into docs/reports/REMOTE-SERVER.md. Run it elevated.

    It installs a service named `rolap-server`, so do not run it on a machine
    with a real installation; -ServiceName only changes the name, and the
    installer's own default is what other tooling expects.

.PARAMETER Port
    Loopback port for the throwaway instance. Default 18099.

.PARAMETER TimeoutSeconds
    How long to wait for the restart. SPEC A7 allows 30 s; the default only
    needs to be larger than that so the failure message can distinguish
    "slow" from "never".

.PARAMETER Root
    Repository root. Default: two levels up from this script, which is correct
    when it is run in place. Pass it explicitly if you copied the script
    somewhere else.

.EXAMPLE
    # Elevated PowerShell
    powershell -ExecutionPolicy Bypass -File test-workspace/scripts/windows-service-e2e.ps1
#>
[CmdletBinding()]
param(
    [int]$Port = 18099,
    [int]$TimeoutSeconds = 40,
    [string]$Root
)

$ErrorActionPreference = 'Stop'

if (-not $Root) { $Root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot) }
$exe = Join-Path $Root 'target\debug\rolap-server.exe'
$installer = Join-Path $Root 'packaging\install-windows-service.ps1'
$base = Join-Path $env:ProgramData 'rolap-svc-e2e'
$cfg = Join-Path $base 'rolap.toml'
$envFile = Join-Path $base 'rolap.env'
$dataDir = Join-Path $base 'data'
$logDir = Join-Path $base 'logs'
$user = 'studio'
$pass = 's3cret'

$transcript = Join-Path $env:TEMP 'rolap-service-e2e.log'
if (Test-Path $transcript) { Remove-Item $transcript -Force }
Start-Transcript -Path $transcript -Force | Out-Null

$script:fail = 0
function Step([string]$name) { Write-Host ''; Write-Host "=== $name ===" -ForegroundColor Cyan }
function Verdict([string]$name, [bool]$ok, [string]$detail) {
    if ($ok) { Write-Host "  OK     $name" }
    else { $script:fail++; Write-Host "  BROKEN $name" -ForegroundColor Red; if ($detail) { Write-Host "         $detail" } }
}

try {
    Step '0. preconditions'
    $isAdmin = (New-Object Security.Principal.WindowsPrincipal(
        [Security.Principal.WindowsIdentity]::GetCurrent()
    )).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    Verdict 'running elevated' $isAdmin 'the SCM refuses to create a service from a normal shell'
    Verdict 'server binary present' (Test-Path $exe) "missing $exe - run scripts/cargo.ps1 build -p rolap-server"
    Verdict 'installer present' (Test-Path $installer) (
        "missing $installer - run this script from its place in the repository, " +
        'or pass -Root <repository>'
    )
    if (-not $isAdmin -or -not (Test-Path $exe) -or -not (Test-Path $installer)) { throw 'preconditions not met' }
    if (Get-Service -Name 'rolap-server' -ErrorAction SilentlyContinue) {
        throw 'a rolap-server service already exists: uninstall it first (packaging/install-windows-service.ps1 -Uninstall)'
    }

    Step '1. init (writes a commented config, never a credential)'
    if (Test-Path $base) { Remove-Item $base -Recurse -Force }
    & $exe init --data-dir $dataDir --log-dir $logDir --config $cfg `
        --schema (Join-Path $Root 'schemas\examples\foodmart_cube.yaml') `
        --bind "127.0.0.1:$Port"
    Verdict 'init wrote the config' (Test-Path $cfg)

    Step '2. check-config, before the SCM ever sees it'
    & $exe check-config --config $cfg
    Verdict 'check-config accepts the generated config' ($LASTEXITCODE -eq 0) "exit $LASTEXITCODE"

    Step '3. service environment (values are not printed)'
    Set-Content -LiteralPath $envFile -Value @(
        "ROLAP_USERNAME=$user",
        "ROLAP_PASSWORD=$pass"
    ) -Encoding ascii
    Write-Host "  written: $envFile"

    Step '4. install'
    & $installer -Config $cfg -EnvPath $envFile -BinaryPath $exe
    $svc = Get-Service -Name 'rolap-server' -ErrorAction SilentlyContinue
    Verdict 'the service exists after the installer returns' ($null -ne $svc) (
        'install-windows-service.ps1 returned without registering anything - ' +
        'its own parse/exit status is not proof; query the SCM'
    )
    if (-not $svc) { throw 'nothing to test' }

    Step '5. SCM view'
    & sc.exe qc rolap-server
    & sc.exe queryex rolap-server
    Verdict 'the service is running' ((Get-Service rolap-server).Status -eq 'Running') (Get-Service rolap-server).Status

    Step '6. the control plane answers on the installed instance'
    $info = & curl.exe --noproxy '*' -s -u "${user}:${pass}" "http://127.0.0.1:$Port/server/info"
    Write-Host "  info=$info"
    Verdict 'GET /server/info is 200 with JSON' ($info -match 'api_version') $info

    Step '7. kill the process; the SCM must restart it (SPEC A7: < 30 s)'
    $before = Get-Process -Name rolap-server -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $before) { throw 'no rolap-server process to kill' }
    Write-Host "  pid before kill: $($before.Id)"
    $started = Get-Date
    Stop-Process -Id $before.Id -Force
    $after = $null
    for ($i = 0; $i -lt ($TimeoutSeconds * 2); $i++) {
        Start-Sleep -Milliseconds 500
        $candidate = Get-Process -Name rolap-server -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($candidate -and $candidate.Id -ne $before.Id) { $after = $candidate; break }
    }
    $seconds = [math]::Round(((Get-Date) - $started).TotalSeconds, 1)
    Verdict 'the SCM restarted the process after a forced kill' ($null -ne $after) "no restart within $TimeoutSeconds s"
    if ($after) {
        Write-Host "  restarted pid $($after.Id) after ${seconds}s"
        Verdict 'the restart met the 30 s budget' ($seconds -lt 30) "$seconds s"
    }
    Start-Sleep -Seconds 3
    & sc.exe query rolap-server
    $info2 = & curl.exe --noproxy '*' -s -u "${user}:${pass}" "http://127.0.0.1:$Port/server/info"
    Verdict 'the restarted process serves requests, not just "Running"' ($info2 -match 'api_version') $info2

    Step '8. the log file (SPEC A3.6)'
    $newest = Get-ChildItem $logDir -ErrorAction SilentlyContinue |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1
    Verdict "a log file was written to the configured log_dir" ($null -ne $newest) "nothing in $logDir"
    if ($newest) {
        Write-Host "  $($newest.Name) ($($newest.Length) bytes)"
        Write-Host '  --- first line ---'
        Write-Host (Get-Content -LiteralPath $newest.FullName -TotalCount 1)
        $resolved = Select-String -LiteralPath $newest.FullName -Pattern 'resolved configuration' |
            Select-Object -First 1
        Verdict 'the log opens with the resolved configuration' ($null -ne $resolved) (
            'without it, "which config applied" is unanswerable from the server side'
        )
        if ($resolved) { Write-Host "  $($resolved.Line)" }
    }
}
catch {
    $script:fail++
    Write-Host "ABORTED: $($_.Exception.Message)" -ForegroundColor Red
}
finally {
    Step '9. stop and uninstall'
    try {
        if (Test-Path $installer) { & $installer -Uninstall }
        else { Write-Host "  skipping uninstall: $installer not found" -ForegroundColor Yellow }
    }
    catch {
        Write-Host "  uninstall reported: $($_.Exception.Message)" -ForegroundColor Yellow
    }
    & sc.exe query rolap-server
    Verdict 'the service is gone' (
        $null -eq (Get-Service -Name rolap-server -ErrorAction SilentlyContinue)
    ) 'the service still exists after -Uninstall'

    Step '10. cleanup'
    Remove-Item $base -Recurse -Force -ErrorAction SilentlyContinue
    Get-Process -Name rolap-server -ErrorAction SilentlyContinue |
        Stop-Process -Force -ErrorAction SilentlyContinue
    Write-Host "  transcript: $transcript"
    Stop-Transcript | Out-Null
}

if ($script:fail -eq 0) {
    Write-Host 'windows-service e2e: OK' -ForegroundColor Green
    exit 0
}
Write-Host "windows-service e2e: $script:fail broken" -ForegroundColor Red
exit 1

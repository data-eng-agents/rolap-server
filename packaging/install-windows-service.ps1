# Install rolap-server as a Windows service.
#
# Why this script exists: `sc.exe create` on its own cannot make this work. The
# Service Control Manager expects the process to call StartServiceCtrlDispatcherW
# and report its state; a plain console binary answers error 1053 and is marked
# failed. The `service` subcommand is that dispatcher, and this script is what
# registers it with the right binary path, the right environment and recovery
# flags that actually restart the server after a crash.
#
# Usage (elevated PowerShell):
#
#   ./install-windows-service.ps1 -Config C:\ProgramData\rolap\rolap.toml `
#       -EnvPath C:\ProgramData\rolap\rolap.env
#
# The environment file is a plain "KEY=VALUE" file, one per line, holding the
# ROLAP_* variables the service needs (at minimum ROLAP_USERNAME and
# ROLAP_PASSWORD; typically also ROLAP_CLICKHOUSE_ENDPOINT=127.0.0.1:9000). Its
# values are written to the service's own registry key
# (HKLM\SYSTEM\CurrentControlSet\Services\rolap-server\Environment), which is
# readable by administrators and SYSTEM only. The file itself is never copied
# anywhere, and this script does not print any value. `-CredentialsPath` is
# accepted as an older name for the same parameter.
#
#   -ServiceName     service name, default rolap-server
#   -BinaryPath      rolap-server.exe, default under the repository's target dir
#   -Force           reinstall over an existing service
#   -Uninstall       stop and delete the service, then exit
#   -NoStart         register only; do not start

[CmdletBinding()]
param(
    [string]$ServiceName = 'rolap-server',
    [string]$Config,
    [Alias('CredentialsPath')]
    [string]$EnvPath,
    [string]$BinaryPath,
    [switch]$Force,
    [switch]$Uninstall,
    [switch]$NoStart
)

$ErrorActionPreference = 'Stop'

function Assert-Admin {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = New-Object Security.Principal.WindowsPrincipal($identity)
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw 'This script must run in an elevated PowerShell (Run as administrator).'
    }
}

function Get-ServiceState([string]$Name) {
    $out = & sc.exe query $Name 2>$null
    if ($LASTEXITCODE -ne 0) { return $null }
    $text = ($out -join ' ')
    if ($text -match 'STOPPED') { return 'Stopped' }
    if ($text -match 'RUNNING') { return 'Running' }
    if ($text -match 'START_PENDING') { return 'StartPending' }
    if ($text -match 'STOP_PENDING') { return 'StopPending' }
    return 'Unknown'
}

Assert-Admin

if (-not $BinaryPath) {
    $BinaryPath = Join-Path (Split-Path -Parent $PSScriptRoot) 'target\release\rolap-server.exe'
}

if ($Uninstall) {
    $state = Get-ServiceState $ServiceName
    if ($null -eq $state) {
        Write-Host "Service $ServiceName is not installed."
        return
    }
    if ($state -ne 'Stopped') {
        & sc.exe stop $ServiceName | Out-Null
        for ($i = 0; $i -lt 30; $i++) {
            Start-Sleep -Seconds 1
            if ((Get-ServiceState $ServiceName) -eq 'Stopped') { break }
        }
    }
    & sc.exe delete $ServiceName | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "sc.exe delete $ServiceName failed with $LASTEXITCODE" }
    Write-Host "Service $ServiceName removed."
    return
}

if (-not (Test-Path $BinaryPath)) {
    throw "Binary not found: $BinaryPath (build it with: powershell -File scripts/cargo.ps1 build -p rolap-server --release)"
}
$BinaryPath = (Resolve-Path $BinaryPath).Path

if (-not $Config) {
    $Config = Join-Path $env:ProgramData 'rolap\rolap.toml'
}
if (-not (Test-Path $Config)) {
    throw "Config not found: $Config (create it with: rolap-server init --config `"$Config`")"
}
$Config = (Resolve-Path $Config).Path

$existing = Get-ServiceState $ServiceName
if ($null -ne $existing -and -not $Force) {
    throw "Service $ServiceName already exists (state: $existing). Re-run with -Force to reinstall."
}
if ($null -ne $existing -and $Force) {
    & sc.exe stop $ServiceName 2>$null | Out-Null
    Start-Sleep -Seconds 2
    & sc.exe delete $ServiceName 2>$null | Out-Null
    Start-Sleep -Seconds 1
}

# Prove the configuration before registering anything: a service that starts and
# immediately exits looks like a sc.exe problem when it is a config problem.
Write-Host 'Checking configuration...'
& $BinaryPath check-config --config $Config
if ($LASTEXITCODE -ne 0) {
    throw "check-config refused this configuration (exit $LASTEXITCODE); nothing was installed."
}

# binPath must quote the exe AND the config path; sc.exe takes the value verbatim
# and unquoted spaces are read as separate arguments to sc.exe itself.
$binPath = '"{0}" service --config "{1}"' -f $BinaryPath, $Config
& sc.exe create $ServiceName binPath= $binPath start= auto DisplayName= 'ROLAP XMLA server' | Out-Null
if ($LASTEXITCODE -ne 0) { throw "sc.exe create failed with $LASTEXITCODE" }

& sc.exe description $ServiceName 'ROLAP XMLA server for Excel and Power BI (HTTP Basic on /xmla).' | Out-Null

# Restart on failure, the same schedule the Linux unit gets from systemd:
# 5s, 5s, then 30s, and reset the failure counter after a day of clean running.
& sc.exe failure $ServiceName reset= 86400 actions= restart/5000/restart/5000/restart/30000 | Out-Null
if ($LASTEXITCODE -ne 0) { throw "sc.exe failure failed with $LASTEXITCODE" }

# The service environment: a service has no `EnvironmentFile=`, but services.exe
# passes the `Environment` REG_MULTI_SZ value of its own registry key to the
# process, and that key is ACL'd to administrators and SYSTEM.
#
# Any `ROLAP_*` key is accepted, not just the two credentials. Measured: with
# only ROLAP_USERNAME/PASSWORD writable here, a Windows service could never be
# pointed at a ClickHouse that is not on `localhost` (and `localhost` resolves to
# ::1 first on Windows, which the native driver rejects - ADR-0010). Anything
# with another prefix is rejected, so a stray `PATH=` is caught rather than
# silently shadowing the system one.
if ($EnvPath) {
    if (-not (Test-Path $EnvPath)) { throw "Service environment file not found: $EnvPath" }
    $pairs = @()
    foreach ($line in Get-Content -LiteralPath $EnvPath) {
        $trimmed = $line.Trim()
        if ($trimmed -eq '' -or $trimmed.StartsWith('#')) { continue }
        if ($trimmed -notmatch '^[A-Za-z_][A-Za-z0-9_]*=') {
            throw "Malformed line in ${EnvPath} (expected KEY=VALUE): $trimmed"
        }
        if ($trimmed -notmatch '^ROLAP_[A-Za-z0-9_]+=') {
            throw "Unsupported key in ${EnvPath}: $($trimmed.Split('=')[0]) (only ROLAP_* is passed to the service)"
        }
        $pairs += $trimmed
    }
    if ($pairs.Count -eq 0) { throw "No values found in $EnvPath" }
    $key = "HKLM:\SYSTEM\CurrentControlSet\Services\$ServiceName"
    New-ItemProperty -Path $key -Name 'Environment' -PropertyType MultiString -Value $pairs -Force | Out-Null
    Write-Host "Service environment written ($($pairs.Count) value(s))."
} else {
    Write-Warning 'No -EnvPath given: the server will start disabled and answer 503 on every route.'
}

if (-not $NoStart) {
    & sc.exe start $ServiceName | Out-Null
    if ($LASTEXITCODE -ne 0) {
        throw "sc.exe start failed with $LASTEXITCODE. Read %ProgramData%\rolap\logs\rolap-server.log.* for the reason."
    }
    $state = Get-ServiceState $ServiceName
    Write-Host "Service $ServiceName state: $state"
    if ($state -ne 'Running') {
        throw "Service $ServiceName did not reach Running (state: $state). Check %ProgramData%\rolap\logs."
    }
}

Write-Host ''
Write-Host 'Installed. Verify with:'
Write-Host "  sc.exe query $ServiceName"
Write-Host "  curl.exe -u <user>:<password> http://127.0.0.1:8081/server/info"
Write-Host "Logs: (config log_dir)\rolap-server.log.<date>"

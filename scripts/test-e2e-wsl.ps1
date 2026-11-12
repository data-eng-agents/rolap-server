<#
.SYNOPSIS
    Run the live e2e suite against a rolap-server installed in WSL.

.DESCRIPTION
    The journeys under e2e/journeys run the Vue app against a fake Tauri IPC
    bridge: they prove the UI handles a shape of answer, not that the server
    produces it. This script points the live suite (e2e/live, config
    playwright.live.config.ts) at a real deployment in a WSL distribution and
    runs it with certificate verification ON.

    It does the four things a person would otherwise do by hand:

      1. resolves the distribution's IP (the address Windows dials),
      2. makes sure /etc/rolap/tls has a certificate whose SAN covers that IP,
         regenerating it when the address changed since the last run,
      3. starts the systemd unit and waits for /healthz instead of sleeping a
         guessed interval,
      4. exports OLAP_E2E_LIVE_* and runs Playwright, then stops the unit again
         unless -KeepRunning was passed.

    A certificate is copied to Windows for the client to verify against. The
    suite never disables verification; the one connection that accepts any
    chain is the pin probe, and the test asserts its fingerprint equals the
    trusted connection's.

.PARAMETER Distro
    WSL distribution name. Default ubuntu26.

.PARAMETER Port
    HTTPS port the unit binds. Default 8443 (see /etc/rolap/rolap.toml).

.PARAMETER User
.PARAMETER Password
    Credentials the service was installed with (ROLAP_USERNAME/ROLAP_PASSWORD).

.PARAMETER LogDir
    The log directory the unit was installed with, asserted against the
    /logs/app/files listing. Default /var/log/rolap.

.PARAMETER KeepRunning
    Leave the service running after the suite.

.PARAMETER SkipSuite
    Prepare and probe the deployment but do not run Playwright. Useful to see
    the address and certificate path.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts/test-e2e-wsl.ps1

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts/test-e2e-wsl.ps1 -Distro ubuntu26 -Port 8443 -LogDir /var/log/rolap
#>
param(
    [string]$Distro = 'ubuntu26',
    [int]$Port = 8443,
    [string]$User = 'studio',
    [string]$Password = 's3cret',
    [string]$LogDir = '/var/log/rolap',
    [switch]$KeepRunning,
    [switch]$SkipSuite
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$appDir = Join-Path $repo 'crates\rolap-desktop\apps\desktop'
$certDir = '/etc/rolap/tls'
$wslCert = "$certDir/cert.pem"

function Invoke-Wsl {
    param([string]$Script, [switch]$AsRoot)
    # -u root avoids a sudo prompt for a script that only touches //etc/rolap
    # and the unit; the server itself still runs as the rolap user.
    $args = @('-d', $Distro)
    if ($AsRoot) { $args += @('-u', 'root') }
    $args += @('--', 'bash', '-lc', $Script)
    $out = & wsl @args 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "wsl command failed (exit $LASTEXITCODE): $Script`n$($out -join "`n")"
    }
    return ($out -join "`n").Trim()
}

Write-Host "[wsl-e2e] distribution $Distro"
$ip = (Invoke-Wsl -Script "hostname -I").Split(' ')[0].Trim()
if (-not $ip) { throw 'could not resolve the WSL IP (hostname -I was empty)' }
Write-Host "[wsl-e2e] address https://${ip}:$Port"

# --- certificate -----------------------------------------------------------
# The SAN must name the address the client dials, or verification fails for a
# reason that has nothing to do with the code under test. The WSL address
# changes between boots, so the certificate is regenerated when it no longer
# covers the current one - and then the unit is **restarted**, because a
# regenerated certificate under a running process leaves the client verifying a
# file the server is not serving (curl answers 000, handshake never completes).
#
# Match on the address alone, not on a full label: openssl writes
# "IP Address:<addr>" in this distribution but "IP:<addr>" is also common, and a
# check that never matches regenerates on every run.
$regen = $false
$currentSan = ''
try { $currentSan = Invoke-Wsl -AsRoot -Script "openssl x509 -in $wslCert -noout -ext subjectAltName 2>/dev/null || true" } catch { }
if ($currentSan -notmatch [regex]::Escape($ip)) {
    Write-Host '[wsl-e2e] certificate missing or missing this address in its SAN - regenerating'
    Invoke-Wsl -AsRoot -Script @"
set -e
install -d -m 0750 $certDir
openssl req -x509 -newkey rsa:2048 -sha256 -days 30 -nodes \
  -keyout $certDir/key.pem -out $wslCert \
  -subj "/CN=rolap-wsl" \
  -addext "subjectAltName=DNS:localhost,IP:127.0.0.1,IP:$ip" >/dev/null 2>&1
chmod 0640 $certDir/key.pem $wslCert
chown -R rolap:rolap $certDir
"@ | Out-Null
    $regen = $true
} else {
    Write-Host '[wsl-e2e] certificate already covers this address'
}

# --- unit ------------------------------------------------------------------
$active = (Invoke-Wsl -AsRoot -Script "systemctl is-active rolap-server || true").Trim()
if ($regen -and $active -eq 'active') {
    # A regenerated certificate under a running process leaves the client
    # verifying a file the server never serves: restart, don't start (start is a
    # no-op on an active unit).
    Write-Host '[wsl-e2e] restarting the unit so it serves the new certificate'
    Invoke-Wsl -AsRoot -Script 'systemctl restart rolap-server' | Out-Null
} elseif ($active -ne 'active') {
    Write-Host '[wsl-e2e] starting rolap-server'
    Invoke-Wsl -AsRoot -Script 'systemctl start rolap-server' | Out-Null
}

# Wait for /healthz **inside one wsl invocation**, not one wsl.exe per attempt.
# Two measured reasons: a spawn costs 1-2 s (18 s when the distribution was idle
# long enough to be torn down), and a gap between short-lived clients lets WSL
# stop the distribution mid-wait - which is how a healthy unit once read as 000
# for a whole loop. One long-lived client keeps the distribution up for the
# duration.
#
# The script goes in a file, not in the command string: PowerShell 5.1 does not
# hand a multi-line script containing `$(...)`, `%{...}` or parentheses to
# wsl.exe intact, and the mangled form fails with a bash syntax error that reads
# like the server being down.
$certOutDir = Join-Path $env:TEMP 'rolap-wsl'
New-Item -ItemType Directory -Path $certOutDir -Force | Out-Null
$waitScript = @'
for i in $(seq 1 __ATTEMPTS__); do
  code=$(curl -s -o /dev/null -w '%{http_code}' --max-time 2 --cacert __CERT__ https://127.0.0.1:__PORT__/healthz || true)
  if [ "$code" = "200" ]; then echo "healthy after ${i}s"; exit 0; fi
  sleep 1
done
echo "no 200, last code ${code:-none}"
exit 1
'@
$waitScript = $waitScript.Replace('__CERT__', $wslCert).Replace('__PORT__', "$Port").Replace('__ATTEMPTS__', '60')
# bash needs LF; the here-string carries the file's line endings.
$waitScript = $waitScript.TrimEnd() -replace "`r`n", "`n"
$waitLocal = Join-Path $certOutDir 'wait-healthz.sh'
[System.IO.File]::WriteAllText($waitLocal, $waitScript + "`n", (New-Object System.Text.UTF8Encoding($false)))
$drive = $env:TEMP.Substring(0, 1).ToLower()
$waitWsl = "/mnt/$drive" + ($env:TEMP.Substring(2) -replace '\\', '/') + '/rolap-wsl/wait-healthz.sh'
try {
    $probe = Invoke-Wsl -AsRoot -Script "bash $waitWsl"
} catch {
    Write-Host "[wsl-e2e] $($_.Exception.Message)"
    Write-Host '[wsl-e2e] the server never answered /healthz 200; journal follows'
    try { Invoke-Wsl -AsRoot -Script 'journalctl -u rolap-server -n 30 --no-pager || true' | Write-Host } catch { }
    throw "rolap-server did not become healthy on port $Port"
}
Write-Host "[wsl-e2e] /healthz $probe"

# --- run the suite ---------------------------------------------------------
$certOut = Join-Path $certOutDir 'cert.pem'
$pem = Invoke-Wsl -AsRoot -Script "cat $wslCert"
[System.IO.File]::WriteAllText($certOut, $pem + "`n", (New-Object System.Text.UTF8Encoding($false)))
Write-Host "[wsl-e2e] CA for the client: $certOut"

$exit = 0
if (-not $SkipSuite) {
    $env:OLAP_E2E_LIVE_URL = "https://${ip}:$Port"
    $env:OLAP_E2E_LIVE_USER = $User
    $env:OLAP_E2E_LIVE_PASS = $Password
    $env:OLAP_E2E_LIVE_CACERT = $certOut
    $env:OLAP_E2E_LIVE_LOG_DIR = $LogDir
    # Hold the distribution open for the duration of the suite. Playwright
    # dials it from Windows and never spawns wsl.exe, so without a live client
    # WSL stops the distribution on an idle timeout (observed ~18 s) and the
    # suite fails against a server that was healthy a second earlier.
    $keeper = Start-Process -FilePath 'wsl.exe' -ArgumentList @('-d', $Distro, '-u', 'root', '--', 'bash', '-c', 'sleep 900') -PassThru -WindowStyle Hidden
    Push-Location $appDir
    try {
        & npx playwright test --config playwright.live.config.ts
        $exit = $LASTEXITCODE
    } finally {
        Pop-Location
        Stop-Process -Id $keeper.Id -Force -ErrorAction SilentlyContinue
        # The live suite's variables point at a server that now answers with
        # these credentials; leaving them set would leak them into whatever the
        # session runs next.
        foreach ($name in @('OLAP_E2E_LIVE_URL', 'OLAP_E2E_LIVE_USER', 'OLAP_E2E_LIVE_PASS', 'OLAP_E2E_LIVE_CACERT', 'OLAP_E2E_LIVE_LOG_DIR', 'OLAP_E2E_LIVE_LOG_PREFIX')) {
            Remove-Item "Env:$name" -ErrorAction SilentlyContinue
        }
    }
} else {
    Write-Host '[wsl-e2e] -SkipSuite: not running Playwright'
}

if (-not $KeepRunning) {
    Write-Host '[wsl-e2e] stopping rolap-server'
    Invoke-Wsl -AsRoot -Script 'systemctl stop rolap-server || true' | Out-Null
}

exit $exit

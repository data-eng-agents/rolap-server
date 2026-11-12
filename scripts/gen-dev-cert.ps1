<#
.SYNOPSIS
    Generate a self-signed TLS certificate for a development or test server.

.DESCRIPTION
    `rolap-server` refuses to serve cleartext on any non-loopback bind
    (ROLAP_BIND + ROLAP_TLS_CERT/ROLAP_TLS_KEY, see ADR-0013 and
    plans/archive/REMOTE-SERVER-SPEC.md §2). This makes the pair needed to try that
    locally, with the subject alternative names a client actually verifies:
    `localhost`, `127.0.0.1` and `::1` unless -Ip/-Dns say otherwise.

    A self-signed certificate is for development and for pinning. Excel and
    Power BI validate the chain against the machine's trust store, so for a real
    deployment use a certificate from your CA (or a reverse proxy that has one)
    — never tell users to disable verification.

    openssl comes from Git for Windows when it is not on PATH.

.PARAMETER OutDir
    Where cert.pem and key.pem are written. Default: %TEMP%\rolap-tls.

.PARAMETER Dns
    Extra DNS name to put in the SAN list (repeatable).

.PARAMETER Ip
    Extra IP address for the SAN list (repeatable). Include the address clients
    will connect to; a certificate without it fails hostname verification even
    when the CA is trusted.

.PARAMETER Days
    Validity in days. Default 365.

.PARAMETER Force
    Overwrite cert.pem/key.pem if they already exist.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts/gen-dev-cert.ps1

.EXAMPLE
    # A server reached as https://rolap.internal:8443/
    powershell -ExecutionPolicy Bypass -File scripts/gen-dev-cert.ps1 `
        -OutDir C:\rolap\tls -Dns rolap.internal -Ip 10.0.4.21
#>
[CmdletBinding()]
param(
    [string]$OutDir = (Join-Path $env:TEMP 'rolap-tls'),
    [string[]]$Dns = @(),
    [string[]]$Ip = @(),
    [int]$Days = 365,
    [switch]$Force
)

$ErrorActionPreference = 'Stop'

function Find-OpenSsl {
    $onPath = Get-Command openssl.exe -ErrorAction SilentlyContinue
    if ($onPath) { return $onPath.Source }
    foreach ($candidate in @(
            'C:\Program Files\Git\usr\bin\openssl.exe',
            'C:\Program Files (x86)\Git\usr\bin\openssl.exe'
        )) {
        if (Test-Path $candidate) { return $candidate }
    }
    throw "openssl.exe not found. Install Git for Windows or OpenSSL, or use a certificate from your CA."
}

$openssl = Find-OpenSsl

if (-not (Test-Path $OutDir)) {
    New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
}
$certPath = Join-Path $OutDir 'cert.pem'
$keyPath = Join-Path $OutDir 'key.pem'

if ((Test-Path $certPath) -and -not $Force) {
    throw "$certPath already exists. Pass -Force to replace it (anything already trusting it will keep the old one)."
}

$names = @('localhost') + $Dns
$addresses = @('127.0.0.1', '::1') + $Ip
$san = (@($names | ForEach-Object { "DNS:$_" }) + @($addresses | ForEach-Object { "IP:$_" })) -join ','

# RSA-2048 rather than EC: every XMLA client in the wild can do RSA with no
# curve negotiation, and this cert only has to get a connection started.
#
# `ErrorActionPreference` is relaxed for the call: PowerShell 5.1 turns a native
# program's stderr into a terminating error, and openssl writes its keygen
# progress there. The exit code is the signal, not the stream.
$previousPreference = $ErrorActionPreference
$ErrorActionPreference = 'Continue'
$opensslOut = & $openssl req -x509 -newkey rsa:2048 -sha256 -nodes `
    -keyout $keyPath -out $certPath `
    -days $Days -subj '/CN=rolap-server (development)' `
    -addext "subjectAltName=$san" 2>&1 | Out-String
$opensslExit = $LASTEXITCODE
$ErrorActionPreference = $previousPreference
if ($opensslExit -ne 0) {
    throw "openssl failed ($opensslExit):`n$opensslOut"
}
if (-not (Test-Path $certPath) -or -not (Test-Path $keyPath)) {
    throw "openssl reported success but wrote no certificate/key pair in $OutDir"
}

Write-Host "certificate: $certPath"
Write-Host "private key: $keyPath"
Write-Host "subject alt names: $san"
Write-Host ''
Write-Host 'Point the server at them, e.g.:'
Write-Host "  `$env:ROLAP_BIND = '0.0.0.0:8081'"
Write-Host "  `$env:ROLAP_TLS_CERT = '$certPath'"
Write-Host "  `$env:ROLAP_TLS_KEY = '$keyPath'"
Write-Host ''
Write-Host "Check it with: curl.exe --cacert `"$certPath`" https://127.0.0.1:8081/server/info -u <user>:<pass>"
Write-Host 'Evidence must be -browser/-client trust of this cert only: never disable verification.'

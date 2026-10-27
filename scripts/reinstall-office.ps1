<#
.SYNOPSIS
    Reinstalls Microsoft 365 Apps for enterprise (the Excel test client) from the
    official Office Deployment Tool.

.DESCRIPTION
    Recovery tool for the local Excel client used by the XMLA compatibility
    tests. When the Office install is broken or REMOVED (e.g. an interrupted
    Click-to-Run repair guts "C:\Program Files\Microsoft Office"), this script
    restores it with the exact combination that was verified working on
    2026-10-27:

      setup.exe (official ODT bootstrapper, officecdn.microsoft.com) +
      configuration.xml (O365ProPlusRetail, 64-bit, Current channel, en-us)

    Reach for it when: `Test-Path "$env:ProgramFiles\Microsoft Office\root"`
    is empty, Excel/Word/PowerPoint fail to launch, or -Configuration registry
    key HKLM\SOFTWARE\Microsoft\Office\ClickToRun\Configuration is gone.

    It writes nothing to the repo. It is deliberately a *repair tool*, not part
    of any build or test pipeline.

.NOTES
    - The winget package `Microsoft.Office` FAILS with "Installer hash does not
      match" on this machine (its manifest pins a stale setup.exe checksum).
      Downloading setup.exe directly from officecdn avoids that.
    - Never kill setup.exe / OfficeClickToRun.exe while this runs. An
      interrupted repair left Office half-uninstalled and required this script.
    - The install is silent (Display Level=None), downloads ~5 GB and takes
      15-25 minutes. It needs UAC elevation; run from an elevated prompt.
    - Usage:  powershell -ExecutionPolicy Bypass -File scripts\reinstall-office.ps1
              [-WorkDir C:\temp\odt] [-Language en-us] [-Channel Current]
#>
[CmdletBinding()]
param(
    [string] $WorkDir  = (Join-Path $env:TEMP 'rolap-odt'),
    [string] $Language = 'en-us',
    [string] $Channel  = 'Current'
)

$ErrorActionPreference = 'Stop'

$Root  = Join-Path $env:ProgramFiles 'Microsoft Office'
$Excel = Join-Path $Root 'root\Office16\EXCEL.EXE'

Write-Host "== Office reinstall (ODT) =="
if (Test-Path $Excel) {
    Write-Host "   Excel already installed: $Excel"
    Write-Host "   Nothing to do. Exiting."
    return
}
Write-Host "   No Office at $Root - reinstalling."

if (-not (Test-Path $WorkDir)) {
    New-Item -ItemType Directory -Force -Path $WorkDir | Out-Null
}

$exe  = Join-Path $WorkDir 'setup.exe'
$xml  = Join-Path $WorkDir 'config.xml'
$logD = Join-Path $WorkDir 'logs'

if (-not (Test-Path $exe)) {
    Write-Host "-> downloading ODT setup.exe from officecdn.microsoft.com"
    & curl.exe -L -o $exe 'https://officecdn.microsoft.com/pr/wsus/setup.exe'
    if (-not (Test-Path $exe) -or (Get-Item $exe).Length -lt 1000000) {
        throw "setup.exe download failed ($exe)"
    }
}

# Using UTF8 ($false) matters: PowerShell 5.1 Set-Content -Encoding UTF8
# writes a BOM that setup.exe rejects. See AGENTS.md § Helper scripts.
$config = @"
<Configuration>
  <Add OfficeClientEdition="64" Channel="$Channel">
    <Product ID="O365ProPlusRetail">
      <Language ID="$Language" />
    </Product>
  </Add>
  <Display Level="None" AcceptEULA="TRUE" />
  <Property Name="FORCEAPPSHUTDOWN" Value="TRUE" />
  <Updates Enabled="TRUE" />
  <Logging Level="Standard" Path="$logD" />
</Configuration>
"@
[System.IO.File]::WriteAllText($xml, $config, (New-Object System.Text.UTF8Encoding($false)))
New-Item -ItemType Directory -Force -Path $logD | Out-Null

Write-Host "-> config: $xml"
Write-Host "-> launching silent install (elevated, 15-25 min, ~5 GB download)"
$proc = Start-Process $exe -ArgumentList "/configure","`"$xml`"" -Verb RunAs -PassThru
$proc.WaitForExit()
$rc = $proc.ExitCode
Write-Host "-> setup.exe exit code: $rc"

$ok = Test-Path $Excel
if ($ok) {
    Write-Host "== SUCCESS: $Excel =" -NoNewline; Write-Host " present"
    Write-Host "   Launch Excel once to complete first-run setup; the XMLA"
    Write-Host "   compatibility script (scripts/test-excel-compat.ps1) reports"
    Write-Host "   the Office and MSOLAP versions on its next run."
} else {
    Write-Error "Office did not install. Check logs in $logD (exit code $rc)."
    exit 1
}

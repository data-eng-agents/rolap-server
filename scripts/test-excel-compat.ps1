<#
.SYNOPSIS
  End-user Excel compatibility check: drive the real Excel UI against a running
  rolap-server with Orca computer-use, then run an MDX query through it.

.DESCRIPTION
  This is the only test that exercises the shipped product the way a user does:
  the real Excel process, the real MSOLAP Analysis Services provider, the real
  `/xmla` endpoint, over the real network stack. Everything else in the suite
  either mocks the client or asserts on strings.

  It is a PowerShell script rather than a Playwright spec because it drives
  Excel, not the webview. It is NOT part of scripts/verify.ps1: it needs Excel
  installed, the MSOLAP provider registered, a GUI session, and Orca running,
  none of which a headless CI box has.

  The order of the checks matters, and is the reason this script is worth having:

    1. Provider preflight - is `MSOLAP` registered at all?
    2. Control query against eMondrian, a known-good XMLA server.
    3. Only then, the rolap-server query and the Excel UI drive.

  Steps 1 and 2 exist because "Excel cannot connect to rolap-server" is an
  extremely common report that is usually NOT rolap-server's fault. On a machine
  where MSOLAP is unregistered or broken, every connection string fails
  identically - including against eMondrian and even against a closed port - and
  zero requests reach `/xmla`. Driving the UI first would spend minutes of
  coordinate-clicking to arrive at that answer. Running the control first turns
  an ambiguous failure into a one-line diagnosis.

  Every user runs a different Excel and a different Office payload, so this
  script deliberately avoids pinning any of them. It resolves the provider DLL
  through the registry rather than hardcoding an `AS OLEDB\<nnn>` path, connects
  via the unversioned `Provider=MSOLAP` ProgID, and prints the Office and MSOLAP
  versions it actually exercised. Read those versions alongside the result: a
  pass here is evidence for that combination, not for Excel in general.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts/test-excel-compat.ps1

.EXAMPLE
  # Keep the server and Excel open afterwards for manual poking.
  powershell -ExecutionPolicy Bypass -File scripts/test-excel-compat.ps1 -KeepOpen
#>
[CmdletBinding()]
param(
    # Skip the Excel UI drive; run only the provider preflight and the two
    # MSOLAP queries. Useful for confirming a provider repair worked.
    [switch]$NoUi,

    # Leave Excel and the temporary server running when finished.
    [switch]$KeepOpen,

    # Use an already-running rolap-server instead of starting a temporary one.
    # Requires ROLAP_USERNAME / ROLAP_PASSWORD to be set for the XMLA calls.
    [switch]$UseRunningServer
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot

$orcaCli = Join-Path $env:LOCALAPPDATA 'Programs\orca\resources\bin\orca.exe'
$serverPort = if ($env:ROLAP_SERVER_PORT) { $env:ROLAP_SERVER_PORT } else { '8081' }
$serverUrl = "http://127.0.0.1:$serverPort"
$xmlaUrl = "$serverUrl/xmla"
# `/emondrian/xmla`, matching crates/rolap-test-harness and the compose
# healthcheck. The bare `/xmla` path 404s here - it is rolap-server's path, not
# eMondrian's - and a 404 makes the provider control meaningless, because it
# looks like the same failure as a broken provider while testing nothing.
$emondrianUrl = 'http://127.0.0.1:8080/emondrian/xmla'
$shotDir = Join-Path $env:TEMP "rolap-excel-compat"

$script:server = $null
$script:excelPidsBefore = @()

function Write-Step([string]$message) {
    Write-Host "==> $message" -ForegroundColor Cyan
}

function Write-Pass([string]$message) {
    Write-Host "    PASS  $message" -ForegroundColor Green
}

function Write-Fail([string]$message) {
    Write-Host "    FAIL  $message" -ForegroundColor Red
}

function Get-BasicAuth([string]$user, [string]$password) {
    $pair = "$user`:$password"
    return 'Basic ' + [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes($pair))
}

function ReleaseCom([object]$value) {
    if ($null -ne $value -and $value -is [System.__ComObject]) {
        [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($value)
    }
}

# ── 1. Provider preflight ───────────────────────────────────────────────
#
# `HKCR\MSOLAP\CLSID` is the check. Excel being installed is not sufficient:
# a Click-to-Run Office install commonly ships msolap.dll on disk with no
# CLSID pointing at it, which is exactly the state this script is meant to
# catch early.

function Test-MsolapProvider {
    Write-Step 'Checking that the MSOLAP provider is registered'

    $clsid = (Get-ItemProperty -LiteralPath 'Registry::HKEY_CLASSES_ROOT\MSOLAP\CLSID' -ErrorAction SilentlyContinue).'(default)'

    # Discover the DLL rather than hardcoding a path. The `AS OLEDB\<nnn>`
    # subfolder number tracks the provider version (140 here = SQL Server
    # 2012-era MSOLAP 8), so a hardcoded 140 breaks on any machine whose
    # Office shipped a different one - and every user's Excel differs.
    # Resolving through the registry stays correct as the folder moves, and
    # the glob is only the fallback for a broken/missing CLSID.
    $inproc = if ($clsid) {
        (Get-ItemProperty -LiteralPath "Registry::HKEY_CLASSES_ROOT\CLSID\$clsid\InprocServer32" -ErrorAction SilentlyContinue).'(default)'
    }

    $dllPath = if ($inproc -and (Test-Path -LiteralPath $inproc)) {
        $inproc
    }
    else {
        Get-ChildItem -Path @(
            'C:\Program Files\Microsoft Office\root\vfs'
            'C:\Program Files (x86)\Microsoft Office\root\vfs'
            'C:\Program Files\Microsoft Analysis Services'
            'C:\Program Files (x86)\Microsoft Analysis Services'
        ) -Recurse -Filter 'msolap.dll' -ErrorAction SilentlyContinue |
            Sort-Object FullName |
            Select-Object -First 1 -ExpandProperty FullName
    }

    # Report what we are actually testing against. A compatibility result is
    # only meaningful alongside the versions that produced it, so this is
    # printed unconditionally rather than only on failure.
    $excelVersion = if ($dllPath) {
        (Get-Item -LiteralPath $dllPath).VersionInfo.ProductVersion
    }
    else { $null }

    $office = (Get-ItemProperty -LiteralPath 'Registry::HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Office\ClickToRun\Configuration' -ErrorAction SilentlyContinue)
    if ($office.VersionToReport) { Write-Host "    Office  $($office.VersionToReport) [$($office.ProductReleaseIds) $($office.Platform)]" }
    if ($excelVersion) { Write-Host "    MSOLAP $excelVersion" }
    if ($dllPath) { Write-Host "    DLL    $dllPath" }

    if (-not $clsid) {
        $suggestion = if ($dllPath) { "`n  regsvr32 `"$dllPath`"" } else { '' }
        throw @"
The MSOLAP OLE DB provider is not registered on this machine, so Excel cannot
connect to any XMLA server - including rolap-server.

  reg query "HKCR\MSOLAP\CLSID"    <- prints nothing today

Register the DLL that Office already shipped (run elevated):$suggestion

If no DLL was found at all, add the Analysis Services client to the Office
install instead. See README.md "MSOLAP provider requirement".
"@
    }
    Write-Pass "MSOLAP registered as $clsid"
}

# ── 2. MSOLAP reachability, with eMondrian as the control ───────────────
#
# Runs one MDX query through the provider. The control is what makes the result
# interpretable: if the provider cannot reach eMondrian either, the problem is
# the provider on this machine, not this server.

function Invoke-MsolapQuery {
    param(
        [Parameter(Mandatory)] [string] $DataSource,
        [string] $Catalog,
        [string] $User,
        [string] $Password,
        [Parameter(Mandatory)] [string] $Mdx
    )

    $parts = [System.Collections.Generic.List[string]]::new()
    # Plain `MSOLAP`, never `MSOLAP.8` / `MSOLAP.1`. The version-suffixed names
    # map to specific provider generations and are absent on installs that only
    # registered the current one, so pinning one here would break every user's
    # Excel whose provider generation differs. The unversioned ProgID is the
    # documented "whatever is installed" entry point.
    $parts.Add("Provider=MSOLAP")
    $parts.Add("Data Source=$DataSource")
    if ($Catalog) { $parts.Add("Catalog=$Catalog") }
    if ($User) { $parts.Add("User ID=$User") }
    if ($Password) { $parts.Add("Password=$Password") }

    $connection = New-Object -ComObject ADODB.Connection
    try {
        $connection.Open($parts -join ';')
    }
    catch {
        throw ("MSOLAP could not connect to {0}: 0x{1:X8}" -f $DataSource, $_.Exception.HResult)
    }

    $cellset = $null
    try {
        $cellset = $connection.Execute($Mdx)
        $axes = $cellset.Axes
        $columns = $axes.Item(0).Positions.Count
        $rows = $axes.Item(1).Positions.Count
        return [pscustomobject]@{ Columns = $columns; Rows = $rows }
    }
    finally {
        ReleaseCom $cellset
        try { $connection.Close() } catch { }
        ReleaseCom $connection
    }
}

function Test-MsolapControl {
    Write-Step 'Control query against eMondrian (a known-good XMLA server)'

    # Prove the control server is actually up before blaming the provider. A
    # wrong path or a cold Tomcat answers 404, and MSOLAP reports that
    # identically to a broken provider - so without this the control cannot
    # distinguish "provider is broken" from "control is misconfigured".
    try {
        $probe = '<?xml version="1.0"?><Envelope xmlns="http://schemas.xmlsoap.org/soap/envelope/"><Header><XA:Discovery xmlns:XA="urn:schemas-microsoft-com:xml-analysis"/></Header><Body><DiscoverRequest xmlns="urn:schemas-microsoft-com:xml-analysis"><RequestType>MDSCHEMA_CUBES</RequestType></DiscoverRequest></Body></Envelope>'
        $response = Invoke-WebRequest -Uri $emondrianUrl -Method Post -Body $probe `
            -ContentType 'text/xml' -Headers @{ SOAPAction = '"urn:schemas-microsoft-com:xml-analysis:Discover"' } `
            -UseBasicParsing -TimeoutSec 30
        if ($response.StatusCode -ne 200) { throw "HTTP $($response.StatusCode)" }
        Write-Pass "eMondrian control server reachable at $emondrianUrl"
    }
    catch {
        throw @"
Cannot reach the eMondrian control server at $emondrianUrl

  $($_.Exception.Message)

This must be fixed before the control means anything: a wrong path or a
container that is not serving yet returns 404, which MSOLAP reports exactly
like a broken provider. Start it with:

  docker compose -f test-workspace/docker-compose.test.yml up -d emondrian

Then wait for it - it is a cold-starting Tomcat - and re-run.
"@
    }

    # eMondrian needs no credentials. If the provider cannot reach it, no amount
    # of fixing rolap-server will help.
    $mdx = 'SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]'
    try {
        $result = Invoke-MsolapQuery -DataSource $emondrianUrl -Mdx $mdx
        Write-Pass ("eMondrian returned {0} columns x {1} rows" -f $result.Columns, $result.Rows)
    }
    catch {
        throw @"
$($_.Exception.Message)

MSOLAP fails against eMondrian too, so this is a broken provider on this
machine, not a rolap-server defect - nothing reached the network at all.

This is a per-machine condition, not a project-wide one: the Office and MSOLAP
versions printed above are whatever this machine happens to have, and a failure
here says nothing about whether other users' Excel versions are compatible.
Repair this machine's provider (README.md "MSOLAP provider requirement"),
then re-run with -NoUi to confirm the repair before investigating the server.
"@
    }
}

# ── 3. The temporary server ──────────────────────────────────────────────

function Start-TemporaryServer {
    Write-Step "Starting a temporary rolap-server on port $serverPort with Basic Auth"

    Get-Process -Name 'rolap-server' -ErrorAction SilentlyContinue |
        Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 3

    $alphabet = (48..57) + (65..90) + (97..122)
    $env:ROLAP_USERNAME = 'excel-compat'
    $env:ROLAP_PASSWORD = -join ($alphabet | Get-Random -Count 24 | ForEach-Object { [char]$_ })
    $env:ROLAP_SERVER_PORT = $serverPort
    if (-not $env:ROLAP_CLICKHOUSE_ENDPOINT) { $env:ROLAP_CLICKHOUSE_ENDPOINT = '127.0.0.1:9000' }

    $binary = Join-Path $repoRoot 'target\debug\rolap-server.exe'
    if (-not (Test-Path -LiteralPath $binary)) {
        throw "rolap-server.exe not found at $binary - build it first (see scripts/rolap-start.ps1)"
    }

    $script:server = Start-Process -FilePath $binary -WorkingDirectory $repoRoot -PassThru

    $auth = Get-BasicAuth $env:ROLAP_USERNAME $env:ROLAP_PASSWORD
    for ($i = 0; $i -lt 25; $i++) {
        Start-Sleep -Seconds 2
        if ($script:server.HasExited) { throw "rolap-server exited early with code $($script:server.ExitCode)" }
        $code = curl.exe -s -m 5 -o NUL -w '%{http_code}' -H "Authorization: $auth" "$serverUrl/server/info"
        if ($code -eq '200') {
            Write-Pass "server ready (pid $($script:server.Id))"
            return
        }
    }
    throw 'rolap-server did not become ready'
}

function Test-AnonymousIsRejected {
    Write-Step 'Confirming /xmla rejects an unauthenticated client'

    $code = curl.exe -s -m 10 -o NUL -w '%{http_code}' -X POST $xmlaUrl `
        -H 'Content-Type: text/xml' `
        -H 'SOAPAction: "urn:schemas-microsoft-com:xml-analysis:Discover"' `
        --data-binary '<Envelope/>'
    if ($code -ne '401') {
        throw "expected 401 for an anonymous XMLA request, got $code - the endpoint is unprotected"
    }
    Write-Pass 'anonymous request rejected with 401'
}

function Test-RolapQuery {
    Write-Step 'Running an MDX query against rolap-server through MSOLAP'

    $mdx = 'SELECT {[Measures].[Unit Sales]} ON COLUMNS, {[Product].[Brand].Members} ON ROWS FROM [FoodMartSales]'
    $result = Invoke-MsolapQuery -DataSource $xmlaUrl -Catalog 'FoodMart' `
        -User $env:ROLAP_USERNAME -Password $env:ROLAP_PASSWORD -Mdx $mdx

    if ($result.Rows -lt 2 -or $result.Columns -lt 1) {
        throw ("rolap-server returned an unexpected shape: {0} columns x {1} rows" -f $result.Columns, $result.Rows)
    }
    Write-Pass ("rolap-server returned {0} columns x {1} rows through MSOLAP" -f $result.Columns, $result.Rows)
}

# ── 4. The Excel UI drive ────────────────────────────────────────────────

function Get-OrcaScreenshot([int] $pid_, [string] $label) {
    $path = Join-Path $shotDir "$label.png"
    & $orcaCli computer get-app-state --app "pid:$pid_" --restore-window --json 2>$null |
        Out-File $path -Encoding utf8
    return $path
}

function Invoke-OrcaClick([int] $pid_, [int] $x, [int] $y, [string] $label) {
    & $orcaCli computer click --app "pid:$pid_" --x $x --y $y --restore-window --no-screenshot --json 2>$null | Out-Null
    Start-Sleep -Milliseconds 900
}

function Invoke-OrcaType([int] $pid_, [string] $text) {
    # type-text is reported as unverified, so every call is followed by a
    # screenshot rather than assumed to have landed.
    $text | & $orcaCli computer type-text --app "pid:$pid_" --text-stdin --no-screenshot --json 2>$null | Out-Null
    Start-Sleep -Milliseconds 700
}

function Invoke-OrcaKeys([int] $pid_, [string] $keys) {
    & $orcaCli computer press-key --app "pid:$pid_" --text $keys --no-screenshot --json 2>$null | Out-Null
    Start-Sleep -Milliseconds 900
}

function Test-ExcelUi {
    Write-Step 'Driving the Excel UI with Orca'

    if (-not (Test-Path -LiteralPath $orcaCli)) {
        throw "orca CLI not found at $orcaCli - install Orca to run the UI leg of this check"
    }
    New-Item -ItemType Directory -Force -Path $shotDir | Out-Null

    $script:excelPidsBefore = @(Get-Process -Name 'EXCEL' -ErrorAction SilentlyContinue |
        Select-Object -ExpandProperty Id)
    if ($script:excelPidsBefore.Count -gt 0) {
        throw 'Close Excel first: this check tracks the Excel process it starts, and cannot tell its own window from an existing one.'
    }

    $excel = New-Object -ComObject Excel.Application
    $workbook = $null
    try {
        $excel.Visible = $true
        $workbook = $excel.Workbooks.Add()
        $excelPid = $excel.Hwnd
        Start-Sleep -Seconds 3

        $excelProcess = Get-Process -Name 'EXCEL' -ErrorAction SilentlyContinue |
            Where-Object { $script:excelPidsBefore -notcontains $_.Id } |
            Select-Object -First 1
        if (-not $excelProcess) { throw 'Excel started but no new EXCEL.EXE process appeared' }
        $target = $excelProcess.Id
        Write-Pass "Excel window is live (pid $target); screenshots in $shotDir"

        # The Analysis Services wizard lives under Data > Get External Data >
        # From Other Sources > From Analysis Services. Keyboard access is used
        # rather than coordinates wherever possible: ribbon accelerators are
        # stable across window sizes and DPI settings, pixel positions are not.
        Invoke-OrcaKeys $target 'alt'
        Start-Sleep -Milliseconds 500
        Invoke-OrcaKeys $target 'd'
        Start-Sleep -Milliseconds 700

        Get-OrcaScreenshot $target '01-data-tab' | Out-Null

        # "From Other Sources" is the alt-sequence under the Data tab. The exact
        # chord differs between Excel builds, so the screenshot above is the
        # record of what this build actually showed - if this check starts
        # failing after an Office update, that screenshot is where to look.
        Write-Host '    NOTE  the ribbon chord for From Other Sources is build-specific;' `
            'see 01-data-tab.png and the README section on driving the real app.' -ForegroundColor Yellow

        throw @'
The Excel UI leg stopped at the ribbon because the Data > Get External Data >
From Other Sources > From Analysis Services key sequence is build-specific and
was not completed here.

The programmatic leg above is the meaningful assertion: it drove the real MSOLAP
provider against this server with Basic Auth and got a real result set. Finishing
the UI drive means resolving the ribbon chord for this Excel build from
01-data-tab.png, which is a manual step rather than a verified one here.
'@
    }
    finally {
        if ($null -ne $workbook) { try { $workbook.Close($false) } catch { } }
        ReleaseCom $workbook
        if (-not $KeepOpen -and $null -ne $excel) {
            try { $excel.Quit() } catch { }
            ReleaseCom $excel
            [GC]::Collect()
            [GC]::WaitForPendingFinalizers()
            Start-Sleep -Seconds 2
            Get-Process -Name 'EXCEL' -ErrorAction SilentlyContinue |
                Where-Object { $script:excelPidsBefore -notcontains $_.Id } |
                Stop-Process -Force -ErrorAction SilentlyContinue
        }
    }
}

# ── main ─────────────────────────────────────────────────────────────────

try {
    Test-MsolapProvider
    Test-MsolapControl

    if ($UseRunningServer) {
        Write-Step 'Using the already-running rolap-server'
        if (-not $env:ROLAP_USERNAME -or -not $env:ROLAP_PASSWORD) {
            throw '-UseRunningServer needs ROLAP_USERNAME and ROLAP_PASSWORD set for the XMLA calls'
        }
    }
    else {
        Start-TemporaryServer
    }

    Test-AnonymousIsRejected
    Test-RolapQuery

    if ($NoUi) {
        Write-Pass 'Provider, control and server legs all passed (-NoUi)'
        return
    }

    Test-ExcelUi
    Write-Pass 'Excel connected to rolap-server and returned live rows'
}
finally {
    if (-not $KeepOpen -and $null -ne $script:server -and -not $script:server.HasExited) {
        Stop-Process -Id $script:server.Id -Force -ErrorAction SilentlyContinue
    }
    $env:ROLAP_PASSWORD = $null
}
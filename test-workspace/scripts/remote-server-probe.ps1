<#
.SYNOPSIS
    Acceptance probe for the remote-server control plane (plans/archive/REMOTE-SERVER-SPEC.md).

.DESCRIPTION
    Checks what a manager and an operator actually get over HTTP, not what the
    code intends:

      * GET /server/info advertises api_version and the capabilities the manager
        gates its UI on (SPEC §1),
      * GET /logs/app/files lists this server's own log files (SPEC §4.1),
      * GET /logs/app returns paged, newest-first lines (SPEC §4.2),
      * a file name that is not `{prefix}.{YYYY-MM-DD}[.{n}]` is rejected with
        400 and never touches the filesystem (SPEC §4.3),
      * a well-formed name that is absent is 404,
      * every route rejects anonymous callers with 401 (the whole plane is
        behind Basic auth),
      * with -Cacert, the same checks pass over HTTPS with certificate
        verification ON — never with verification disabled.

    -CheckRefusal switches modes: instead of probing a running server it starts
    the binary with a non-loopback bind and no certificate and asserts that it
    exits non-zero with the message SPEC §2.4 requires (address, both variable
    names, loopback alternative).

.PARAMETER BaseUrl
    Running server root, e.g. http://127.0.0.1:8099 or https://host:8443.

.PARAMETER Username
.PARAMETER Password
    Credentials the server was started with (ROLAP_USERNAME / ROLAP_PASSWORD).

.PARAMETER Cacert
    PEM to verify the server certificate against. Required in practice for an
    https BaseUrl: the point of the TLS gate is that verification stays on.

.PARAMETER ExpectPrefix
    The log file prefix to expect, default rolap-server.log.

.PARAMETER ExpectLogDir
    The directory the server was *started with* (--log-dir, ROLAP_LOG_DIR or
    `log_dir` in the config). When given, GET /logs/app/files must report that
    same directory.

    Why this check exists: the writer and the reader disagreed. The process wrote
    its lines to the configured directory while the log API re-derived the path
    from the environment and answered `404 no log files yet` for a different
    one, so the manager showed a directory nobody writes to. Comparing the two
    paths is the only way to catch it from outside the process - 24 of the 36
    checks below failed while the server was perfectly healthy.

.PARAMETER ExpectSchemaPath
    The semantic model the server was started with. When given, /server/info's
    `schema_path` must be that file. A service loads an absolute path from
    `rolap.toml`; reporting the relative default instead named a file the
    process never read and made `POST /schema/reload` look broken.

.PARAMETER CheckRefusal
    Run the startup-refusal check instead of the HTTP probe.

.PARAMETER ServerExe
    Binary to use with -CheckRefusal. Default: the workspace debug build.

.PARAMETER Port
    Port for -CheckRefusal to try to bind. Default 18099 (unlikely to be in use).

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File test-workspace/scripts/remote-server-probe.ps1 `
        -BaseUrl http://127.0.0.1:8099 -Username studio -Password s3cret

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File test-workspace/scripts/remote-server-probe.ps1 `
        -BaseUrl https://127.0.0.1:8098 -Cacert C:\rolap\tls\cert.pem -Username studio -Password s3cret

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File test-workspace/scripts/remote-server-probe.ps1 `
        -BaseUrl http://127.0.0.1:8099 -Username studio -Password s3cret `
        -ExpectLogDir "$env:TEMP\rolap-logs" `
        -ExpectSchemaPath F:\MyProjects\ROLAP\schemas\examples\foodmart_cube.yaml

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File test-workspace/scripts/remote-server-probe.ps1 -CheckRefusal
#>
[CmdletBinding()]
param(
    [string]$BaseUrl = 'http://127.0.0.1:8099',
    [string]$Username = 'studio',
    [string]$Password = 's3cret',
    [string]$Cacert,
    [string]$ExpectPrefix = 'rolap-server.log',
    [string]$ExpectLogDir,
    [string]$ExpectSchemaPath,
    [switch]$CheckRefusal,
    [string]$ServerExe,
    [int]$Port = 18099
)

$ErrorActionPreference = 'Stop'

$script:pass = 0
$script:fail = 0

function Check([string]$name, [bool]$ok, [string]$detail) {
    if ($ok) {
        $script:pass++
        Write-Host "  PASS  $name"
    }
    else {
        $script:fail++
        Write-Host "  FAIL  $name"
        if ($detail) { Write-Host "        $detail" -ForegroundColor Red }
    }
}

# ---------------------------------------------------------------------------
# Mode: startup refusal (SPEC §2.3/§2.4)
# ---------------------------------------------------------------------------
if ($CheckRefusal) {
    $repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
    if (-not $ServerExe) { $ServerExe = Join-Path $repo 'target\debug\rolap-server.exe' }
    if (-not (Test-Path $ServerExe)) { throw "server binary not found: $ServerExe (build it first)" }

    # A bind on every interface with no certificate must be refused. The schema
    # and log paths are real so the only reason left to fail is the bind policy;
    # ClickHouse is not dialled at startup.
    $env:ROLAP_BIND = "0.0.0.0:$Port"
    $env:ROLAP_TLS_CERT = $null
    $env:ROLAP_TLS_KEY = $null
    $env:ROLAP_USERNAME = $Username
    $env:ROLAP_PASSWORD = $Password
    $env:ROLAP_LOG_DIR = Join-Path $env:TEMP 'rolap-probe-logs'

    Write-Host "refusal check: $ServerExe with ROLAP_BIND=0.0.0.0:$Port and no certificate"
    # Redirect to files instead of `2>&1`: PowerShell 5.1 turns a native
    # program's stderr into an error record, and with ErrorActionPreference set
    # to Stop that aborts this script instead of letting us read the message.
    $stdoutPath = Join-Path $env:TEMP 'rolap-refusal.stdout.txt'
    $stderrPath = Join-Path $env:TEMP 'rolap-refusal.stderr.txt'
    $proc = Start-Process -FilePath $ServerExe -PassThru -Wait -NoNewWindow `
        -RedirectStandardOutput $stdoutPath -RedirectStandardError $stderrPath
    $code = $proc.ExitCode
    $out = @()
    foreach ($p in @($stdoutPath, $stderrPath)) {
        if (Test-Path $p) { $out += (Get-Content $p -Raw -ErrorAction SilentlyContinue) }
    }
    $out = ($out -join "`n")
    Write-Host (($out.Trim() -split "`n" | Select-Object -Last 3) -join "`n")

    Check 'exits non-zero' ($code -ne 0) "exit code $code"
    Check 'names the attempted address' ($out -match "0\.0\.0\.0:$Port") $out
    Check 'names ROLAP_TLS_CERT' ($out -match 'ROLAP_TLS_CERT') $out
    Check 'names ROLAP_TLS_KEY' ($out -match 'ROLAP_TLS_KEY') $out
    Check 'names the loopback alternative' ($out -match '127\.0\.0\.1') $out
    Check 'does not start listening' (-not ($out -match 'listening on')) $out

    Write-Host ''
    Write-Host "$script:pass passed, $script:fail failed"
    exit $(if ($script:fail -gt 0) { 1 } else { 0 })
}

# ---------------------------------------------------------------------------
# Mode: HTTP probe of a running server
# ---------------------------------------------------------------------------
if ($BaseUrl -like 'https://*' -and -not $Cacert) {
    throw "-BaseUrl is https but -Cacert was not given. Pass the CA/certificate; never disable verification."
}

# Returns @{ status = <int>; body = <string>; curl = <int> }
#
# The body goes to a file and only the status code to stdout: mixing a JSON body
# and `%{http_code}` on one stream is exactly how a probe starts reporting
# "status 0" for a perfect 200.
function Request([string]$url, [switch]$Anonymous) {
    $bodyFile = Join-Path $env:TEMP ('rolap-probe-body-' + [guid]::NewGuid().ToString('N') + '.json')
    $a = @('-s', '--noproxy', '*', '-m', '20', '--output', $bodyFile, '--write-out', '%{http_code}')
    if ($Cacert) { $a += @('--cacert', $Cacert) }
    if (-not $Anonymous) { $a += @('-u', "$($Username):$($Password)") }
    $a += $url

    $codeText = (& curl.exe @a) -join ''
    $curlExit = $LASTEXITCODE
    $status = 0
    [void][int]::TryParse($codeText.Trim(), [ref]$status)

    $body = ''
    if (Test-Path $bodyFile) {
        $body = Get-Content $bodyFile -Raw -ErrorAction SilentlyContinue
        Remove-Item $bodyFile -Force -ErrorAction SilentlyContinue
    }
    @{ status = $status; body = ([string]$body).Trim(); curl = $curlExit }
}

# A status of 0 means curl never got an HTTP response: TLS refused, connection
# refused, timeout. Say so, or every check that follows "fails" for one reason.
function Note-Transport([hashtable]$response, [string]$url) {
    if ($response.status -eq 0) {
        Write-Host "        (curl exit $($response.curl) for $url - no HTTP response: check TLS/verification and the bind address)" -ForegroundColor Yellow
    }
}

# Compare two filesystem paths that came from different places: one the caller
# typed, one the server derived. Windows is case-insensitive and a trailing
# separator is not a difference, so neither may be reported as a mismatch -
# equally, a *different* directory must not pass because both exist.
function SamePath([string]$expected, [string]$actual) {
    if ([string]::IsNullOrWhiteSpace($expected) -or [string]::IsNullOrWhiteSpace($actual)) { return $false }
    try {
        $a = [System.IO.Path]::GetFullPath($expected).TrimEnd('\', '/')
        $b = [System.IO.Path]::GetFullPath($actual).TrimEnd('\', '/')
    }
    catch { return $false }
    return [string]::Equals($a, $b, [System.StringComparison]::OrdinalIgnoreCase)
}

Write-Host "probing $BaseUrl"

# -- /server/info: the contract the manager reads (SPEC §1) ------------------
$info = Request "$BaseUrl/server/info"
Note-Transport $info "$BaseUrl/server/info"
Check '/server/info is 200' ($info.status -eq 200) "status $($info.status): $($info.body)"
$json = $null
try { $json = $info.body | ConvertFrom-Json } catch { }
Check '/server/info body is JSON' ($null -ne $json) $info.body
if ($json) {
    Check 'api_version is a positive integer' (
        ($json.api_version -is [int] -or $json.api_version -is [long]) -and $json.api_version -ge 1
    ) "api_version = $($json.api_version)"
    $caps = @()
    if ($json.capabilities) { $caps = @($json.capabilities) }
    foreach ($expected in @('server.info', 'xmla.execute', 'xmla.discover', 'logs.queries', 'logs.app')) {
        Check "capability $expected is advertised" ($caps -contains $expected) ($caps -join ', ')
    }
    if ($ExpectSchemaPath) {
        # Relative-vs-absolute is the failure this catches: both "look like" a
        # schema path, only one is the file the process read.
        Check 'schema_path is the file the server was given' (
            SamePath $ExpectSchemaPath $json.schema_path
        ) "expected $(if ($ExpectSchemaPath) { $ExpectSchemaPath }), got $($json.schema_path)"
    }
}

# -- authentication (SPEC §1, every route) -----------------------------------
$anon = Request "$BaseUrl/logs/app/files" -Anonymous
Check 'anonymous /logs/app/files is 401' ($anon.status -eq 401) "status $($anon.status)"
$anonQuery = Request "$BaseUrl/logs/queries" -Anonymous
Check 'anonymous /logs/queries is 401' ($anonQuery.status -eq 401) "status $($anonQuery.status)"

# -- /logs/app/files (SPEC §4.1) ---------------------------------------------
$files = Request "$BaseUrl/logs/app/files"
Check '/logs/app/files is 200' ($files.status -eq 200) "status $($files.status): $($files.body)"
$filesJson = $null
try { $filesJson = $files.body | ConvertFrom-Json } catch { }
Check '/logs/app/files body is JSON' ($null -ne $filesJson) $files.body
$firstName = $null
if ($filesJson) {
    Check 'prefix is reported' ($filesJson.prefix -eq $ExpectPrefix) "prefix = $($filesJson.prefix)"
    Check 'dir is reported' (-not [string]::IsNullOrWhiteSpace($filesJson.dir)) "dir = $($filesJson.dir)"
    if ($ExpectLogDir) {
        Check 'dir is the directory the server was started with' (
            SamePath $ExpectLogDir $filesJson.dir
        ) "expected $ExpectLogDir, got $($filesJson.dir)"
    }
    $names = @()
    if ($filesJson.files) { $names = @($filesJson.files | ForEach-Object { $_.name }) }
    Check 'at least one log file is listed' ($names.Count -gt 0) ($names -join ', ')
    if ($names.Count -gt 0) { $firstName = $names[0] }
    $pattern = '^' + [regex]::Escape($ExpectPrefix) + '\.\d{4}-\d{2}-\d{2}(\.\d+)?$'
    $allMatch = @($names | Where-Object { $_ -notmatch $pattern }).Count -eq 0
    Check 'every listed name matches the prefix pattern' $allMatch ($names -join ', ')
    # Newest first: a later date must not follow an earlier one.
    $ordered = $true
    for ($i = 1; $i -lt $names.Count; $i++) {
        $prevDate = $names[$i - 1].Substring($ExpectPrefix.Length + 1, 10)
        $curDate = $names[$i].Substring($ExpectPrefix.Length + 1, 10)
        if ([string]::CompareOrdinal($curDate, $prevDate) -gt 0) { $ordered = $false }
    }
    Check 'files are newest first' $ordered ($names -join ', ')
}

# -- /logs/app (SPEC §4.2) ---------------------------------------------------
$page = Request "$BaseUrl/logs/app"
Check '/logs/app is 200' ($page.status -eq 200) "status $($page.status): $($page.body)"
$pageJson = $null
try { $pageJson = $page.body | ConvertFrom-Json } catch { }
if ($pageJson) {
    Check 'envelope names the file it read' (-not [string]::IsNullOrWhiteSpace($pageJson.file)) "file = $($pageJson.file)"
    Check 'envelope carries the page fields' (
        ($null -ne $pageJson.items) -and ($null -ne $pageJson.total) -and ($null -ne $pageJson.page) -and ($null -ne $pageJson.page_size)
    ) $page.body
    Check 'truncated is a boolean' ($pageJson.truncated -is [bool]) "truncated = $($pageJson.truncated)"
    $lines = @($pageJson.items)
    if ($lines.Count -gt 0) {
        $line = $lines[0]
        Check 'a line has level and message' (
            (-not [string]::IsNullOrWhiteSpace($line.level)) -and ($null -ne $line.message)
        ) ($line | ConvertTo-Json -Compress)
        Check 'a line keeps the raw JSON' (-not [string]::IsNullOrWhiteSpace($line.raw)) ($line | ConvertTo-Json -Compress)
    }
    $pageSizeGiven = Request "$BaseUrl/logs/app?page=0&page_size=1"
    $one = $null
    try { $one = $pageSizeGiven.body | ConvertFrom-Json } catch { }
    if ($one) {
        Check 'page_size=1 returns at most one line' (@($one.items).Count -le 1) "items = $(@($one.items).Count)"
        Check 'page_size is echoed' ($one.page_size -eq 1) "page_size = $($one.page_size)"
    }
}

# -- name safety (SPEC §4.3) -------------------------------------------------
foreach ($bad in @('../../etc/passwd', 'C:\Windows\win.ini', 'app.log.2026-11-10', 'rolap-server.log.2026-1-1')) {
    $r = Request ("$BaseUrl/logs/app?file=" + [uri]::EscapeDataString($bad))
    Check "file=$bad is 400" ($r.status -eq 400) "status $($r.status): $($r.body)"
}

$absent = Request "$BaseUrl/logs/app?file=$ExpectPrefix.1999-01-01"
Check 'a well-formed but absent name is 404' ($absent.status -eq 404) "status $($absent.status): $($absent.body)"

$badLevel = Request "$BaseUrl/logs/app?level=loud"
Check 'an unknown level is 400' ($badLevel.status -eq 400) "status $($badLevel.status): $($badLevel.body)"

# SPEC §4.2 (R4): the manager's "errors and warnings" view is one request, so a
# comma-separated level set must be accepted - and it must actually filter.
$levelSet = Request "$BaseUrl/logs/app?level=ERROR,WARN&page_size=5"
Check 'a level set is 200' ($levelSet.status -eq 200) "status $($levelSet.status): $($levelSet.body)"
$levelSetJson = $null
try { $levelSetJson = $levelSet.body | ConvertFrom-Json } catch { }
if ($levelSetJson) {
    $wrong = @($levelSetJson.items) | Where-Object { $_.level -ne 'ERROR' -and $_.level -ne 'WARN' }
    Check 'a level set returns only those levels' ($wrong.Count -eq 0) $levelSet.body
}
$badSet = Request "$BaseUrl/logs/app?level=ERROR,loud"
Check 'an unknown member of a level set is 400' ($badSet.status -eq 400) "status $($badSet.status): $($badSet.body)"
$emptyMember = Request "$BaseUrl/logs/app?level=ERROR,"
Check 'an empty member of a level set is 400' ($emptyMember.status -eq 400) "status $($emptyMember.status): $($emptyMember.body)"

# SPEC §4.7: credentials travel only in the Authorization header.
Check 'no credential appears in a probe URL' (
    ($BaseUrl -notmatch 'password=') -and ($BaseUrl -notmatch 'token=') -and ($BaseUrl -notmatch 'secret=')
) $BaseUrl

Write-Host ''
Write-Host "$script:pass passed, $script:fail failed"
exit $(if ($script:fail -gt 0) { 1 } else { 0 })

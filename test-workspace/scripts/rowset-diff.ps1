# Compare every rowset rolap-server serves against the eMondrian oracle,
# column set by column set.
#
# Why this exists: the client's rowset store is built from the *schema we
# send*, and it treats an absent column as a null. Two Excel failures came
# straight out of this diff and nothing else:
#
#   * DISCOVER_DATASOURCES omitted ProviderType / AuthenticationMode, so the
#     connection died while opening with "the schema of the store declared
#     that a column never contain null values but a null value specified".
#   * MDSCHEMA_LEVELS emitted DESCRIPTION before CUSTOM_ROLLUP_SETTINGS,
#     which is the same error one step later, on the pivot field list.
#
# A column we invent is a bug of the same class as one we omit, so this
# reports both directions.
#
# Usage (needs the compose stack and rolap-server on :8081, credentials
# studio/s3cret, and eMondrian on :8080 as the oracle):
#
#   powershell -ExecutionPolicy Bypass -File test-workspace/scripts/rowset-diff.ps1
#   powershell -ExecutionPolicy Bypass -File test-workspace/scripts/rowset-diff.ps1 -Only MDSCHEMA_LEVELS
#
# Exit code is 0 even when rowsets differ: this is a diagnostic that prints
# what it found, not a gate. Read the MISSING/EXTRA lines.

param(
    [string]$OutDir = "$env:TEMP\rowsetdiff",
    # Comma-separated rowset names. `powershell -File` passes "A,B" as one
    # token, so this is a string split by hand rather than a [string[]].
    [string]$Only = ""
)

$ErrorActionPreference = "Continue"
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$probe = Join-Path $PSScriptRoot "discover-probe.ps1"
if (-not (Test-Path $probe)) {
    Write-Error "discover-probe.ps1 not found next to this script ($probe)"
    exit 2
}

$rowsets = @(
    'DISCOVER_DATASOURCES', 'DISCOVER_PROPERTIES', 'DISCOVER_LITERALS', 'DISCOVER_SCHEMA_ROWSETS',
    'DBSCHEMA_CATALOGS', 'DBSCHEMA_TABLES', 'DBSCHEMA_COLUMNS',
    'MDSCHEMA_CUBES', 'MDSCHEMA_MEASURES', 'MDSCHEMA_DIMENSIONS', 'MDSCHEMA_HIERARCHIES',
    'MDSCHEMA_LEVELS', 'MDSCHEMA_MEASUREGROUPS', 'MDSCHEMA_MEASUREGROUP_DIMENSIONS',
    'MDSCHEMA_PROPERTIES', 'MDSCHEMA_SETS', 'MDSCHEMA_MEMBERS'
)
if ($Only) {
    $want = $Only -split ',' | ForEach-Object { $_.Trim() } | Where-Object { $_ }
    $rowsets = $rowsets | Where-Object { $want -contains $_ }
}

# The outermost `sql:field` names of the row complexType, in declaration
# order. Nested composites (DISCOVER_SCHEMA_ROWSETS.Restrictions has
# Name/Type children) are not row-level columns, so depth is tracked.
function Get-Columns([string]$text) {
    $start = $text.IndexOf('<xsd:complexType name="row">')
    if ($start -lt 0) { return @() }
    $depth = 0
    $cols = New-Object System.Collections.ArrayList
    $i = $start
    while ($i -lt $text.Length) {
        $lt = $text.IndexOf('<', $i)
        if ($lt -lt 0) { break }
        if ($text.Substring($lt).StartsWith('<xsd:complexType')) { $depth++ }
        elseif ($text.Substring($lt).StartsWith('</xsd:complexType')) { $depth-- }
        elseif ($depth -eq 1 -and $text.Substring($lt).StartsWith('<xsd:element')) {
            $gt = $text.IndexOf('>', $lt)
            $tag = $text.Substring($lt, $gt - $lt)
            $m = [regex]::Match($tag, 'sql:field="([A-Za-z_]+)"')
            if ($m.Success) { [void]$cols.Add($m.Groups[1].Value) }
        }
        $i = $lt + 1
    }
    return $cols
}

$differing = 0
foreach ($rt in $rowsets) {
    $name = "d_$rt"
    & powershell -ExecutionPolicy Bypass -File $probe -Name $name -RequestType $rt 2>$null | Out-Null
    $oursPath = Join-Path $OutDir "$name-ours.xml"
    $refPath = Join-Path $OutDir "$name-ref.xml"
    if (Test-Path "$env:TEMP\$name-ours.xml") { Move-Item -Force "$env:TEMP\$name-ours.xml" $oursPath }
    if (Test-Path "$env:TEMP\$name-ref.xml") { Move-Item -Force "$env:TEMP\$name-ref.xml" $refPath }

    if (-not (Test-Path $oursPath)) { "{0,-34} OURS MISSING" -f $rt; continue }
    $ours = Get-Columns ([System.IO.File]::ReadAllText($oursPath))
    $ref = if (Test-Path $refPath) { Get-Columns ([System.IO.File]::ReadAllText($refPath)) } else { @() }
    if ($ref.Count -eq 0) { "{0,-34} ref=n/a ours={1}" -f $rt, $ours.Count; continue }

    $missing = @($ref | Where-Object { $ours -notcontains $_ })
    $extra = @($ours | Where-Object { $ref -notcontains $_ })
    if ($missing.Count -eq 0 -and $extra.Count -eq 0) {
        "{0,-34} MATCH ({1} cols)" -f $rt, $ours.Count
    }
    else {
        $differing++
        "{0,-34} ours={1} ref={2}" -f $rt, $ours.Count, $ref.Count
        if ($missing.Count) { "    MISSING vs oracle: " + ($missing -join ', ') }
        if ($extra.Count) { "    EXTRA vs oracle:   " + ($extra -join ', ') }
    }
}
""
"{0} of {1} rowsets differ. Captures in {2}" -f $differing, $rowsets.Count, $OutDir
exit 0

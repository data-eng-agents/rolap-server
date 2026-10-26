# Regression test for scripts/fix-mojibake.ps1.
#
# The repairer's failure mode is silent: it rewrites the file and reports a
# count, so a broken decode still "succeeds" and the file keeps the damage.
# This asserts the actual property it promises -- a file that a PowerShell
# Get-Content/Set-Content round-trip corrupted comes back byte-identical to
# the original -- and also that it must not touch a clean file, which is the
# part a rewrite is most likely to break.
#
# Run it with:
#   powershell -ExecutionPolicy Bypass -File scripts/fix-mojibake.test.ps1

$ErrorActionPreference = 'Stop'

$script:failures = @()

function Fail([string]$message) {
    $script:failures += $message
    Write-Host "  FAIL $message"
}

function Pass([string]$message) {
    Write-Host "  PASS $message"
}

$repoRoot = Split-Path -Parent $PSScriptRoot
$repairer = Join-Path $repoRoot 'scripts\fix-mojibake.ps1'

# Bytes as they appear in a UTF-8 file for each damaged character, plus the
# cp1252 rendering that Get-Content/Set-Content leaves behind. Written as
# codepoints, never as literal characters: the examples in AGENTS.md have to
# survive the repairer itself.
$damage = [ordered]@{
    'em-dash U+2014'     = @(0xE2, 0x80, 0x94);  # -> U+00E2 U+20AC U+201D
    'arrow U+2192'       = @(0xE2, 0x86, 0x92);  # -> U+00E2 U+2020 U+2019
    'section sign U+00A7' = @(0xC2, 0xA7);       # -> U+00C2 U+00A7
    'curly apostrophe U+2019' = @(0xE2, 0x80, 0x92);  # -> U+00E2 U+20AC U+2122
}

$work = Join-Path $env:TEMP 'fix-mojibake-test'
if (Test-Path $work) { Remove-Item -Recurse -Force $work }
New-Item -ItemType Directory -Path $work | Out-Null

$utf8 = New-Object System.Text.UTF8Encoding($false)
$cp1252 = [System.Text.Encoding]::GetEncoding(1252)

# ---------------------------------------------------------------- round trip
foreach ($entry in $damage.GetEnumerator()) {
    $label = $entry.Key
    $bytes = [byte[]]$entry.Value

    # The repairer's job: push those bytes back through cp1252 the way
    # PowerShell 5.1 does, then require the tool to recover the character.
    $mojibake = $cp1252.GetString([byte[]]$bytes)

    $path = Join-Path $work ("{0}.txt" -f ($label -replace '[^A-Za-z0-9]', '-'))
    [System.IO.File]::WriteAllText($path, $mojibake, (New-Object System.Text.UTF8Encoding($false)))

    & powershell -ExecutionPolicy Bypass -File $repairer -Path $path *> $null
    $raw = [System.IO.File]::ReadAllBytes($path)

    if ($raw.Count -eq $bytes.Count) {
        $same = $true
        for ($i = 0; $i -lt $raw.Count; $i++) {
            if ($raw[$i] -ne $bytes[$i]) { $same = $false; break }
        }
        if ($same) { Pass ("{0} repaired to its original bytes" -f $label); continue }
    }
    Fail ("{0}: expected {1} bytes, got {2}" -f $label, ($bytes -join ' '), ($raw -join ' '))
}

# ------------------------------------------------------------------ untouched
$cleanText = 'Clean prose with an ASCII colon and a cross-reference (see docs\EXCEL-PROVIDER-0xC1030001.md).'
$cleanPath = Join-Path $work 'clean.txt'
[System.IO.File]::WriteAllText($cleanPath, $cleanText, (New-Object System.Text.UTF8Encoding($false)))
$cleanBefore = [System.IO.File]::ReadAllBytes($cleanPath)

& powershell -ExecutionPolicy Bypass -File $repairer -Path $cleanPath *> $null
$cleanAfter = [System.IO.File]::ReadAllBytes($cleanPath)

if ($cleanBefore.Count -eq $cleanAfter.Count) {
    $same = $true
    for ($i = 0; $i -lt $cleanBefore.Count; $i++) {
        if ($cleanBefore[$i] -ne $cleanAfter[$i]) { $same = $false; break }
    }
    if ($same) { Pass 'a pure-ASCII file is left alone' }
    else { Fail 'a pure-ASCII file was modified' }
} else {
    Fail 'a pure-ASCII file changed length'
}

# A lone em-dash in a file is *not* this class of damage: it maps to one
# byte, and a run shorter than two characters must stay out of the decode
# path. This is what keeps the examples in AGENTS.md reproducible.
$loneDashPath = Join-Path $work 'lone-dash.txt'
[System.IO.File]::WriteAllText($loneDashPath, "note: $([char]0x2014) end", $utf8)
$loneBefore = [System.IO.File]::ReadAllBytes($loneDashPath)

& powershell -ExecutionPolicy Bypass -File $repairer -Path $loneDashPath *> $null
$loneAfter = [System.IO.File]::ReadAllBytes($loneDashPath)

if ($loneBefore.Count -eq $loneAfter.Count) {
    $same = $true
    for ($i = 0; $i -lt $loneBefore.Count; $i++) {
        if ($loneBefore[$i] -ne $loneAfter[$i]) { $same = $false; break }
    }
    if ($same) { Pass 'a single non-ASCII character is left alone' }
    else { Fail 'a single non-ASCII character was rewritten' }
} else {
    Fail 'a single non-ASCII character changed length'
}

# ---------------------------------------------------------------------- done
Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue

if ($script:failures.Count -gt 0) {
    Write-Host ""
    Write-Host ("{0} check(s) failed" -f $script:failures.Count)
    exit 1
}

Write-Host ""
Write-Host 'fix-mojibake round-trip OK'
exit 0

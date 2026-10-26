# Repairs files whose non-ASCII characters were corrupted by a PowerShell
# 5.1 Get-Content / Set-Content round-trip (see AGENTS.md, "Hard rules" --
# the bullet about PowerShell 5.1 corrupting non-ASCII).
#
# The damage pattern: a UTF-8 file's bytes were *read* as cp1252 and
# re-*written* as UTF-8, so every original char became the cp1252 rendering
# of its UTF-8 byte sequence re-encoded as UTF-8:
#     em-dash  U+2014  (E2 80 94) -> "A" + U+00E2 U+20AC U+201D
#     arrow    U+2192  (E2 86 92) -> "A" + U+00E2 U+2020 U+2019
#     section  U+00A7  (C2 A7)    -> "A," + U+00C2 U+00A7
#     '        U+2019  (E2 80 92) -> "A" + U+00E2 U+20AC U+2122
#
# The general repair is the inverse: map every non-ASCII char that has a
# cp1252 byte back to that byte, re-decode the byte run as strict UTF-8, and
# keep the decode when it succeeds and differs. Valid-UTF-8 text can never be
# produced from clean text this way except in pathological cases, and every
# replacement is reported, so misuse is visible. A run must be >= 2 chars:
# a lone em-dash or section sign in *clean* text maps to a single byte that
# is not valid UTF-8 by itself and is therefore left alone either way, but
# the length guard also keeps single-char legitimate text out of the decode
# path entirely.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts/fix-mojibake.ps1 -Path <file> [<file> ...]
#   powershell -ExecutionPolicy Bypass -File scripts/fix-mojibake.ps1 -Path <file> -ReportOnly   # inventory, no writes
#
# Files are read and written with [System.IO.File]::ReadAllText/WriteAllText
# and UTF8Encoding($false) - never Get-/Set-Content, which is what corrupts
# them in the first place.
param(
    [Parameter(Mandatory = $true, Position = 0)]
    [string[]]$Path,
    [switch]$ReportOnly
)

$ErrorActionPreference = "Stop"

# Strict decoder: throws on a byte sequence that is not valid UTF-8, which
# is the test that separates mojibake from legitimate non-ASCII text.
$utf8Strict = New-Object System.Text.UTF8Encoding($false, $true)
$utf8Plain = New-Object System.Text.UTF8Encoding($false)
$cp1252 = [System.Text.Encoding]::GetEncoding(1252)

# char code -> cp1252 byte, for every byte cp1252 defines above ASCII
# (0x80-0x9F incl. the placeholders like EUR-sign-at-0x80, and 0xA0-0xFF).
$charToByte = @{}
for ($b = 0x80; $b -le 0xFF; $b++) {
    $chars = $cp1252.GetString([byte[]]@($b))
    $charToByte[[int]$chars[0]] = [byte]$b
}

function Repair-Text([string]$text) {
    $chars = $text.ToCharArray()
    $out = New-Object System.Text.StringBuilder
    $repairedChars = 0
    $replaced = @()
    $i = 0
    while ($i -lt $chars.Length) {
        $code = [int]$chars[$i]
        if ($code -ge 0x80 -and $charToByte.ContainsKey($code)) {
            # Longest run of consecutive chars that all map to cp1252 bytes.
            $j = $i
            $bytes = New-Object System.Collections.Generic.List[byte]
            while ($j -lt $chars.Length) {
                $c = [int]$chars[$j]
                if ($c -lt 0x80 -or -not $charToByte.ContainsKey($c)) { break }
                $bytes.Add([byte]$charToByte[$c])
                $j++
            }
            $runLen = $j - $i
            if ($runLen -ge 2) {
                try {
                    $decoded = $utf8Strict.GetString($bytes.ToArray())
                    if ($decoded -ne $text.Substring($i, $runLen)) {
                        [void]$out.Append($decoded)
                        $repairedChars += $runLen
                        $replaced += ("{0} -> {1}" -f $text.Substring($i, $runLen), $decoded)
                        $i = $j
                        continue
                    }
                } catch [System.Text.DecoderFallbackException] {
                    # Not valid UTF-8: not this class of mojibake. Leave alone.
                } catch {
                    # Same decision, different exception shape on some PS builds.
                }
            }
        }
        [void]$out.Append($chars[$i])
        $i++
    }
    [pscustomobject]@{
        Text = $out.ToString()
        RepairedChars = $repairedChars
        Replaced = $replaced
    }
}

function Show-Inventory([string]$text, [string]$label) {
    $odd = $text.ToCharArray() |
        Where-Object { [int]$_ -gt 0x7F } |
        Group-Object { "U+{0:X4}" -f [int]$_ } |
        Sort-Object Count -Descending
    if ($odd) {
        Write-Output ("  {0} non-ASCII: {1}" -f $label, (($odd | ForEach-Object { "$($_.Name) x$($_.Count)" }) -join ", "))
    } else {
        Write-Output ("  {0} non-ASCII: none" -f $label)
    }
}

foreach ($file in $Path) {
    $resolved = (Resolve-Path $file -ErrorAction Stop).Path
    $text = [System.IO.File]::ReadAllText($resolved, $utf8Plain)
    Write-Output "$resolved"
    Show-Inventory $text "before"
    if ($ReportOnly) { continue }

    $result = Repair-Text $text
    foreach ($change in $result.Replaced) {
        Write-Output "  repaired: $change"
    }
    if ($result.RepairedChars -gt 0) {
        [System.IO.File]::WriteAllText($resolved, $result.Text, $utf8Plain)
        Write-Output ("  wrote {0} repaired chars" -f $result.RepairedChars)
    } else {
        Write-Output "  nothing to repair"
    }
    Show-Inventory $result.Text "after"
}

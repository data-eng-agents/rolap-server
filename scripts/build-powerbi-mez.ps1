param(
    [string]$OutDir = "packaging/powerbi/bin"
)

$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
$SourceDir = Join-Path $RepoRoot "packaging/powerbi"
$ResolvedOut = Join-Path $RepoRoot $OutDir
New-Item -ItemType Directory -Force -Path $ResolvedOut | Out-Null

$ZipPath = Join-Path $ResolvedOut "OlapAssist.zip"
$MezPath = Join-Path $ResolvedOut "OlapAssist.mez"

if (Test-Path $ZipPath) { Remove-Item $ZipPath -Force }
if (Test-Path $MezPath) { Remove-Item $MezPath -Force }

Compress-Archive -Path (Join-Path $SourceDir "OlapAssist.pq"), (Join-Path $SourceDir "OlapAssist.proj") -DestinationPath $ZipPath
Move-Item -Path $ZipPath -Destination $MezPath -Force
Write-Host "Built Power BI DirectQuery connector: $MezPath"

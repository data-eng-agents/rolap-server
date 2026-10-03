# Runs each journey file against the REAL Monaco editor and reports the outcome.
#
#   powershell -ExecutionPolicy Bypass -File scripts/test-e2e-real.ps1
#
# Why this exists: the suite used to default to the Monaco stub, so "the suite
# passes" said nothing about the editor that actually ships. Real Monaco is the
# default now, but it is heavy enough that a full parallel run can look like a
# freeze, so this runs one file at a time with a single worker and a longer
# timeout, and prints a per-file verdict.
#
# The build is checked, not assumed: a stub bundle is detected by the presence of
# the stub-only `__E2E_EDIT__` hook, because Windows drops an empty environment
# variable at process creation and an empty OLAP_E2E_MONACO therefore cannot be
# used to select the real editor.

param(
    [string[]]$Files = @(
        'journeys/dashboard.spec.ts',
        'journeys/navigation.spec.ts',
        'journeys/schema-studio.spec.ts',
        'journeys/xmla.spec.ts',
        'journeys/query.spec.ts',
        'journeys/credentials.spec.ts',
        'regressions.spec.ts'
    )
)

$ErrorActionPreference = 'Continue'
$desktop = 'F:\MyProjects\ROLAP\crates\rolap-desktop\apps\desktop'
Set-Location $desktop

$stubHook = Select-String -Path 'dist-e2e\assets\*.js' -Pattern '__E2E_EDIT__' -List -ErrorAction SilentlyContinue
if ($stubHook) {
    Write-Host '  BUILD: stub (the stub-only hook is present)' -ForegroundColor Red
    Write-Host '  Re-run with OLAP_E2E_MONACO unset to build the real editor.' -ForegroundColor Red
    exit 1
}
Write-Host '  BUILD: real Monaco (no stub hook)' -ForegroundColor Green

$failed = @()

foreach ($file in $Files) {
    $log = Join-Path $env:TEMP ("realmonaco-" + [IO.Path]::GetFileNameWithoutExtension($file) + '.txt')
    $bat = Join-Path $env:TEMP 'realmonaco-run.bat'
    $body = @"
@echo off
set CI=1
cd /d "$desktop"
npx playwright test $file --retries=0 --workers=1 --timeout=180000 --reporter=line > "$log" 2>&1
exit /b %ERRORLEVEL%
"@
    Set-Content $bat $body -Encoding ASCII
    & cmd /c $bat | Out-Null
    $code = $LASTEXITCODE

    $summary = if (Test-Path $log) {
        (Get-Content $log | Select-String -Pattern 'passed|failed|interrupted' | Select-Object -Last 1).Line
    } else { 'no output' }

    if ($code -eq 0) {
        Write-Host ("  PASS  {0,-28} {1}" -f $file, $summary) -ForegroundColor Green
    } else {
        Write-Host ("  FAIL  {0,-28} {1}" -f $file, $summary) -ForegroundColor Red
        $script:failed += $file
    }
}

Write-Host ''
if ($failed.Count -gt 0) {
    Write-Host "FAILED: $($failed -join ', ')" -ForegroundColor Red
    exit 1
}
Write-Host 'All files passed against the real editor.' -ForegroundColor Green
exit 0
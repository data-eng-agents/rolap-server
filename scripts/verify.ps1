# Full verification gate. Everything CI should run, in one command.
#
#   powershell -ExecutionPolicy Bypass -File scripts/verify.ps1
#
# Order is cheapest-first so a broken build fails before the slow suites.
#
# Windows notes baked in:
#   - Rust is not on PATH in a plain agent shell (%USERPROFILE%\.cargo\bin).
#   - Crates that compile C (rolap-audit -> turso, rolap-server) need the MSVC
#     environment with CC=cl, or cc-rs fails looking for clang-cl.exe.
#   - Cargo must run at -j 2 here: at default parallelism rustc-LLVM runs out of
#     memory compiling rolap-test-harness, which pulls in arrow + adbc + tokio.
#   - A running rolap-server or rolap-desktop locks its own .exe, so stop them
#     first or the build fails with "failed to remove file".
#
# Rolap-test-harness's live-stack tests are NOT included: they need the Compose
# environment and are slow. Run scripts/test-harness.ps1 for those.

param([switch]$SkipFrontend, [switch]$SkipRust)

$ErrorActionPreference = 'Continue'
$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot

$vcvars = 'C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvarsall.bat'
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"

$failed = @()

function Invoke-CargoStep([string]$label, [string]$cargoArgs, [string]$pattern) {
    $bat = Join-Path $env:TEMP 'rolap-verify.bat'
    $out = Join-Path $env:TEMP 'rolap-verify.txt'
    @"
@echo off
call "$vcvars" x64 >nul 2>&1
set CC=cl
set CXX=cl
$cargoArgs > "$out" 2>&1
"@ | Set-Content -Path $bat -Encoding ASCII

    & cmd /c $bat | Out-Null
    $code = $LASTEXITCODE
    Write-Host "=== $label (exit $code) ==="
    $lines = Get-Content $out
    if ($pattern) {
        $lines = $lines | Select-String -Pattern $pattern
    }
    if ($lines) {
        $lines | Select-Object -First 25 | ForEach-Object { Write-Host ("  " + $_.Line.Trim()) }
    } elseif ($code -ne 0) {
        # No matching output is itself the clue; show the tail.
        Get-Content $out -Tail 20 | ForEach-Object { Write-Host ("  " + $_) }
    }
    if ($code -ne 0) { $script:failed += $label }
}

if (-not $SkipRust) {
    # Stops the two binaries that would otherwise lock target\debug.
    Get-Process -Name 'rolap-server', 'rolap-desktop' -ErrorAction SilentlyContinue |
        Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 2

    Invoke-CargoStep 'cargo fmt' 'cargo fmt --all -- --check' ''
    Invoke-CargoStep 'clippy' 'cargo clippy --workspace --all-targets --offline --message-format short' 'error|warning:'
    # --lib --tests, not bare --workspace, for two pre-existing reasons:
    #   rolap-test-harness needs the Compose stack and env overrides
    #     (CLICKHOUSE_USER/..., plus a running eMondrian) that this gate does not
    #     set up, so including it turns a healthy tree red for the wrong reason.
    #     scripts/test-harness.ps1 owns those.
    #   Doctests are skipped: rolap-semantic's SemanticModel::load_str example
    #     fails to link in a full-workspace build with LNK1120 (13 unresolved MSVC
    #     CRT externals). Reproduces on a clean checkout, and passes when the
    #     package is built on its own, so it is feature unification in the
    #     workspace graph rather than a code defect. Not fixed here.
    Invoke-CargoStep 'cargo test' 'cargo test --workspace --exclude rolap-test-harness --lib --tests --offline -j 2' 'test result|FAILED|out of memory|^error'
    Write-Host '  note: rolap-test-harness + doctests excluded - see the comment in this script'
}

if (-not $SkipFrontend) {
    Set-Location (Join-Path $repoRoot 'crates\rolap-desktop\apps\desktop')

    Write-Host '=== vue-tsc (0 errors is the bar) ==='
    $ts = npx vue-tsc --noEmit -p tsconfig.json 2>&1 | Select-String -Pattern 'error TS'
    if ($ts) { $ts | ForEach-Object { Write-Host ("  " + $_.Line.Trim()) }; $failed += 'vue-tsc' }
    else { Write-Host '  0 errors' }

    Write-Host '=== frontend unit tests ==='
    npm test 2>&1 | Select-String -Pattern 'tests|pass|fail' | Select-Object -First 4 |
        ForEach-Object { Write-Host ("  " + $_.Line.Trim()) }
    if ($LASTEXITCODE -ne 0) { $failed += 'frontend unit tests' }

    Write-Host '=== vite build ==='
    npx vite build 2>&1 | Select-String -Pattern 'built in|error' | Select-Object -Last 2 |
        ForEach-Object { Write-Host ("  " + $_.Line.Trim()) }
    if ($LASTEXITCODE -ne 0) { $failed += 'vite build' }

    Write-Host '=== playwright e2e ==='
    npx playwright test 2>&1 | Select-String -Pattern 'passed|failed' | Select-Object -Last 3 |
        ForEach-Object { Write-Host ("  " + $_.Line.Trim()) }
    if ($LASTEXITCODE -ne 0) { $failed += 'playwright e2e' }

    # The shipped MDX examples can only be checked against a real semantic model,
    # which the Playwright suite deliberately does not stand up (it runs against a
    # fake IPC bridge). So this asks the live server whether every example in
    # Query.vue still resolves, and is skipped - not silently passed - when no
    # server is running.
    Write-Host '=== shipped MDX examples (live server) ==='
    # Any HTTP status means something is listening; 000 means nothing is. curl
    # fails with 000 on connection refused, and the exact code does not matter
    # here - /schema/list is behind Basic Auth (401 with credentials configured,
    # 503 with none), and that is the example script's problem, not the gate's.
    $serverUp = & curl.exe -s -m 5 -o NUL -w '%{http_code}' 'http://127.0.0.1:8081/schema/list'
    if ($serverUp -match '^[1-5]\d\d$') {
        & powershell -ExecutionPolicy Bypass -File (Join-Path $repoRoot 'scripts/test-examples.ps1') 2>&1 |
            Select-String -Pattern 'PASS|FAIL|examples' |
            ForEach-Object { Write-Host ("  " + $_.Line.Trim()) }
        if ($LASTEXITCODE -ne 0) { $failed += 'shipped MDX examples' }
    } else {
        Write-Host '  SKIPPED - rolap-server is not running on :8081.' -ForegroundColor Yellow
        Write-Host '  Run scripts/rolap-start.ps1, then scripts/test-examples.ps1.' -ForegroundColor Yellow
    }
}

Write-Host ''
if ($failed.Count -gt 0) {
    Write-Host "FAILED: $($failed -join ', ')" -ForegroundColor Red
    exit 1
}
Write-Host 'All checks passed.' -ForegroundColor Green
exit 0
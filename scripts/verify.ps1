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
        # Select-String yields MatchInfo objects; their text is in `.Line`.
        $show = { param($m) Write-Host ("  " + $m.Line.Trim()) }
    } else {
        # A patternless step (`cargo fmt --check` prints its own diff, and a
        # *dirty* tree is exactly what has to be shown): keep the raw lines.
        $show = { param($m) Write-Host ("  " + $m.Trim()) }
    }
    if ($lines) {
        $lines | Select-Object -First 25 | ForEach-Object $show
    } elseif ($code -ne 0) {
        # No matching output is itself the clue; show the tail.
        Get-Content $out -Tail 20 | ForEach-Object { Write-Host ("  " + $_) }
    }
    if ($code -ne 0) { $script:failed += $label }
}

# Runs FIRST, before the Rust block below stops rolap-server.
#
# The shipped MDX examples can only be checked against a real semantic model,
# and the Playwright suite deliberately does not provide one (it runs against a
# fake IPC bridge). This asks the live server whether every example in
# Query.vue still resolves.
#
# Order matters: the Rust block kills rolap-server to release target\debug for
# relinking, so a check placed at the end of the script could never run. It is
# skipped - loudly, never silently passed - when no server is listening.
Write-Host '=== shipped MDX examples (live server) ==='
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
    # Not `npm test | Select-String ... | Select-Object -First 4`: `-First`
    # stops the pipeline, which kills npm before it finishes, so $LASTEXITCODE
    # is non-zero however green the suite actually is. Let npm run to completion
    # into a file, then display from it.
    $npmOut = Join-Path $env:TEMP 'rolap-verify-npm.txt'
    npm test 2>&1 | Out-File -FilePath $npmOut -Encoding utf8
    if ($LASTEXITCODE -ne 0) { $failed += 'frontend unit tests' }
    Get-Content $npmOut | Select-String -Pattern 'tests|pass|fail' | Select-Object -First 4 |
        ForEach-Object { Write-Host ("  " + $_.Line.Trim()) }

    Write-Host '=== vite build ==='
    npx vite build 2>&1 | Select-String -Pattern 'built in|error' | Select-Object -Last 2 |
        ForEach-Object { Write-Host ("  " + $_.Line.Trim()) }
    if ($LASTEXITCODE -ne 0) { $failed += 'vite build' }

    Write-Host '=== playwright e2e ==='
    # The default config starts `vite build` inside its own webServer, and this
    # machine's build alone takes 4m30s+, so Playwright's 300 s webServer
    # timeout aborts before the first test runs. The gate therefore does what a
    # developer did by hand (AGENTS.md § Desktop E2E): build the bundle once,
    # serve it with `vite preview`, and run Playwright against that with the
    # no-webserver config. Same suite, same port, no timeout to lose.
    npx vite build --outDir dist-e2e 2>&1 | Select-String -Pattern 'built in|error' | Select-Object -Last 1 |
        ForEach-Object { Write-Host ("  " + $_.Line.Trim()) }
    $preview = Start-Process -FilePath 'node' -ArgumentList @(
        'node_modules\vite\bin\vite.js', 'preview', '--outDir', 'dist-e2e',
        '--port', '1421', '--strictPort', '--host', '127.0.0.1'
    ) -PassThru -WindowStyle Hidden
    for ($i = 0; $i -lt 90; $i++) {
        if ((& curl.exe -s -m 2 -o NUL -w '%{http_code}' 'http://127.0.0.1:1421') -match '^[45]\d\d$') { break }
        Start-Sleep -Seconds 2
    }
    npx playwright test --config playwright.no-webserver.config.ts 2>&1 |
        Select-String -Pattern 'passed|failed' | Select-Object -Last 2 |
        ForEach-Object { Write-Host ("  " + $_.Line.Trim()) }
    if ($LASTEXITCODE -ne 0) { $failed += 'playwright e2e' }
    if ($preview -and -not $preview.HasExited) { Stop-Process -Id $preview.Id -Force }
}

Write-Host ''
if ($failed.Count -gt 0) {
    Write-Host "FAILED: $($failed -join ', ')" -ForegroundColor Red
    exit 1
}
Write-Host 'All checks passed.' -ForegroundColor Green
exit 0
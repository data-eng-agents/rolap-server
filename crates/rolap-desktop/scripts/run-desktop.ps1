$ErrorActionPreference = "Continue"
Set-Location "F:\MyProjects\ROLAP"

# Clear the log so we can prove the CLIENT wrote fresh entries.
Remove-Item "$env:USERPROFILE\OlapAssistant\logs\app.log.*" -Force -ErrorAction SilentlyContinue

# The app looks for OlapAssist.yaml next to the exe; point it at the real one.
$env:ROLAP_ASSIST_CONFIG = "F:\MyProjects\ROLAP\crates\rolap-desktop\OlapAssist.yaml"

Write-Output "=== launching rolap-desktop ==="
$p = Start-Process -FilePath ".\target\debug\rolap-desktop.exe" `
     -WorkingDirectory "F:\MyProjects\ROLAP\crates\rolap-desktop" `
     -RedirectStandardOutput "$env:TEMP\desktop.log" `
     -RedirectStandardError "$env:TEMP\desktop.err" `
     -PassThru
Start-Sleep -Seconds 20

Write-Output "process alive: $(-not $p.HasExited)"
if ($p.HasExited) { Write-Output "exit code: $($p.ExitCode)" }

Write-Output "=== stdout ==="
Get-Content "$env:TEMP\desktop.log" -ErrorAction SilentlyContinue | Select-Object -First 10
Write-Output "=== stderr ==="
Get-Content "$env:TEMP\desktop.err" -ErrorAction SilentlyContinue | Select-Object -First 10

Write-Output "=== log file written by the client ==="
Get-ChildItem "$env:USERPROFILE\OlapAssistant\logs" -ErrorAction SilentlyContinue |
  Select-Object Name, Length

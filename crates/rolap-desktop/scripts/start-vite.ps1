$ErrorActionPreference = "Continue"
Set-Location "F:\MyProjects\ROLAP\crates\rolap-desktop\apps\desktop"

Write-Output "=== starting vite dev server (port 1420) ==="
$p = Start-Process -FilePath "npx.cmd" -ArgumentList "vite", "--port", "1420", "--strictPort" `
     -WorkingDirectory "F:\MyProjects\ROLAP\crates\rolap-desktop\apps\desktop" `
     -RedirectStandardOutput "$env:TEMP\vite.log" `
     -RedirectStandardError "$env:TEMP\vite.err" `
     -WindowStyle Hidden -PassThru
Write-Output "vite pid: $($p.Id)"
Start-Sleep -Seconds 15

$up = (Test-NetConnection -ComputerName 127.0.0.1 -Port 1420 -WarningAction SilentlyContinue).TcpTestSucceeded
Write-Output "port 1420 listening: $up"
Write-Output "=== vite log ==="
Get-Content "$env:TEMP\vite.log" -ErrorAction SilentlyContinue | Select-Object -Last 12
Get-Content "$env:TEMP\vite.err" -ErrorAction SilentlyContinue | Select-Object -Last 6

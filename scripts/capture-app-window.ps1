# Captures the live OlapAssist Studio (rolap-desktop) window to a PNG.
#
#   powershell -ExecutionPolicy Bypass -File scripts/capture-app-window.ps1
#   powershell -ExecutionPolicy Bypass -File scripts/capture-app-window.ps1 -Out "$env:TEMP\shot.png"
#   powershell -ExecutionPolicy Bypass -File scripts/capture-app-window.ps1 -Handle 133296
#
# Why this exists: Playwright proves the frontend against a mocked IPC bridge,
# so it cannot answer "does the real Tauri window render this page". Orca
# computer-use can, but it needs the Orca Electron app running, and when it is
# not the CLI only returns `runtime_unavailable`. This script needs nothing but
# an open window: it finds the process by name, brings it to the front, and
# copies its client rect to a bitmap.
#
# Notes that cost time otherwise:
#   - The window title is "ROLAP Manager" (tauri.conf.json productName), while
#     the UI says "OlapAssist Studio". Select by process name, never by title.
#   - A debug build loads devUrl http://localhost:1420, so Vite must be up or
#     the capture is a "can't reach this page" error page - which is itself a
#     useful finding, but not a UI screenshot. Start Vite with `--host
#     127.0.0.1`: bound to ::1 only, WebView2 times out (it tries IPv4 first).
#   - The capture is screen pixels, so the window must be unoccluded. The
#     script raises it and waits; a locked screen captures black.
#   - `($proc).MainWindowHandle` is not reliable for WebView2 (several
#     top-level windows; .NET caches its pick). See scripts/lib/app-window.ps1
#     for the failure that produced, and why this script throws instead of
#     writing a black PNG.
param(
    [string]$ProcessName = 'rolap-desktop',
    [string]$Out = '',
    [int]$SettleSeconds = 2,
    [long]$Handle = 0
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
. "$PSScriptRoot\lib\app-window.ps1"

if (-not ('Win32Window' -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public class Win32Window {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
}
"@
}

[Win32Window]::SetProcessDPIAware() | Out-Null

# Resolve first (this un-minimizes once if needed), then raise. Never resize:
# this script used to call `ShowWindow(hwnd, SW_RESTORE)` unconditionally,
# which silently *un-maximized* the window on every capture, so the shot showed
# a 1216x839 layout while the live window was 1936x1048 and a click computed
# from that picture landed elsewhere. A screenshot tool must not change the
# geometry it is measuring.
$win = Get-AppWindow -ProcessName $ProcessName -Handle $Handle -Restore
[Win32Window]::SetForegroundWindow($win.Handle) | Out-Null
Start-Sleep -Seconds $SettleSeconds

# Re-read after raising: the app can resize itself on focus.
$win = Get-AppWindow -ProcessName $ProcessName -Handle $win.Handle -Restore
$width = $win.Width
$height = $win.Height
if ($width -le 0 -or $height -le 0) { throw "window rect is empty (${width}x${height})" }

if (-not $Out) {
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
    $Out = Join-Path $env:TEMP "rolap-window-$stamp.png"
}

$bitmap = New-Object System.Drawing.Bitmap($width, $height)
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
try {
    $hdc = $graphics.GetHdc()
    try {
        # PW_RENDERFULLCONTENT (0x2) is required for WebView2 content.
        $ok = [Win32Window]::PrintWindow($win.Handle, $hdc, 2)
    }
    finally {
        $graphics.ReleaseHdc($hdc)
    }
    if (-not $ok) {
        $graphics.CopyFromScreen($win.Left, $win.Top, 0, 0, $bitmap.Size)
    }
    $bitmap.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
}
finally {
    $graphics.Dispose()
    $bitmap.Dispose()
}

Write-Output "$Out (${width}x${height}) hwnd=$($win.Handle) '$($win.Title)'"

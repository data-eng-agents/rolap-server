# Drives the live OlapAssist desktop window by pixel coordinate.
#
#   powershell -ExecutionPolicy Bypass -File scripts/app-window-click.ps1 -X 322 -Y 572
#   powershell -ExecutionPolicy Bypass -File scripts/app-window-click.ps1 -X 322 -Y 572 -Pin -Width 1216 -Height 839
#   powershell -ExecutionPolicy Bypass -File scripts/app-window-click.ps1 -TypeText "sales_cube.yaml"
#   powershell -ExecutionPolicy Bypass -File scripts/app-window-click.ps1 -Handle 133296 -X 900 -Y 192
#
# Why this script exists: the Tauri window resizes itself between captures (a
# `GetWindowRect` taken before a screenshot can describe a different geometry
# than the screenshot you are reading coordinates from), so a click computed
# from an older rect lands somewhere else. `-Pin` first moves the window to
# (0,0) at the given size with `SetWindowPos`, which makes *image* coordinates
# and *screen* coordinates the same number - then the click cannot drift.
#
# `-Pin` also makes the capture reproducible: pair it with
# `scripts/capture-app-window.ps1` and the screenshots line up pixel for pixel.
#
# The window is resolved by scripts/lib/app-window.ps1, not by
# `(Get-Process).MainWindowHandle`: with WebView2 that value can point at a
# stale sibling window, which once made this script report "window: 0,0 16x16"
# while clicking at coordinates the app never saw.
param(
    [int]$X,
    [int]$Y,
    [switch]$Pin,
    [int]$Width = 1216,
    [int]$Height = 839,
    [string]$TypeText,
    [int]$SettleMs = 800,
    [long]$Handle = 0
)

$ErrorActionPreference = 'Stop'

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public class AppWin {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
  [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint a, uint b, bool attach);
  [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, uint d, UIntPtr e);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
}
"@

[AppWin]::SetProcessDPIAware() | Out-Null
. "$PSScriptRoot\lib\app-window.ps1"

# Un-minimize (and pick the real frame) before anything else; without this the
# rect below can belong to a window the user cannot see.
$win = Get-AppWindow -ProcessName 'rolap-desktop' -Handle $Handle -Restore
$h = $win.Handle

# Focus first; a click delivered to an unfocused window is swallowed by its
# first focus-gaining message.
$fg = [AppWin]::GetForegroundWindow()
$fgPid = 0
$fgThread = [AppWin]::GetWindowThreadProcessId($fg, [ref]$fgPid)
$myThread = [AppWin]::GetCurrentThreadId()
[AppWin]::AttachThreadInput($myThread, $fgThread, $true) | Out-Null
if ($Pin) {
    # SWP_NOZORDER = 0x0004, SWP_SHOWWINDOW = 0x0040
    [AppWin]::ShowWindow($h, 9) | Out-Null   # SW_RESTORE: a maximized window ignores SetWindowPos size
    Start-Sleep -Milliseconds 200
    [AppWin]::SetWindowPos($h, [IntPtr]::Zero, 0, 0, $Width, $Height, 0x0044) | Out-Null
}
[AppWin]::BringWindowToTop($h) | Out-Null
[AppWin]::SetForegroundWindow($h) | Out-Null
[AppWin]::AttachThreadInput($myThread, $fgThread, $false) | Out-Null
Start-Sleep -Milliseconds 300

$r = New-Object AppWin+RECT
[AppWin]::GetWindowRect($h, [ref]$r) | Out-Null
Write-Host "window: $($r.Left),$($r.Top) $($r.Right - $r.Left)x$($r.Bottom - $r.Top) hwnd=$h '$($win.Title)'"

if ($TypeText) {
    Add-Type -AssemblyName System.Windows.Forms
    [System.Windows.Forms.SendKeys]::SendWait($TypeText)
    Write-Host "typed into the focused control (verify in the next screenshot)"
    return
}

# `-Pin` alone only positions the window; it must not click, or the click lands
# on the title bar at (0,0) and toggles the maximized state it just cleared.
if (-not $PSBoundParameters.ContainsKey('X')) { return }

$sx = $r.Left + $X
$sy = $r.Top + $Y
Write-Host "click: image ($X,$Y) -> screen ($sx,$sy)"
[AppWin]::SetCursorPos($sx, $sy) | Out-Null
Start-Sleep -Milliseconds 200
[AppWin]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)   # left down
Start-Sleep -Milliseconds 60
[AppWin]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)   # left up
Start-Sleep -Milliseconds $SettleMs

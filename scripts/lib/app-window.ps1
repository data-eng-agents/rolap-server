# Resolves the live OlapAssist (rolap-desktop) window for the capture/click
# scripts. Dot-source it:
#
#   . "$PSScriptRoot\lib\app-window.ps1"
#   $win = Get-AppWindow -ProcessName rolap-desktop -Restore
#
# Why this is not `(Get-Process rolap-desktop).MainWindowHandle`:
#
#   .NET caches that value and picks a "main window" by its own heuristic. With
#   WebView2 there is more than one top-level window in the process, so which
#   one it returns changes with window state. Observed here: with the real
#   frame ("ROLAP Manager") minimized to 160x28, MainWindowHandle pointed at a
#   visible, titleless, 1600x900 sibling - so `capture-app-window.ps1` wrote a
#   black 1600x900 PNG and `app-window-click.ps1` reported "window: 0,0 16x16"
#   while clicking at coordinates nobody could see.
#
#   It also hides the actual failure: a minimized window cannot be captured at
#   all (PrintWindow renders nothing), and a screenshot tool that silently
#   returns black is worse than one that throws. So `-Restore` un-minimizes the
#   chosen window once (`IsIconic` -> SW_RESTORE). That is deliberately not the
#   old unconditional `ShowWindow(SW_RESTORE)`, which un-maximized a maximized
#   window and made every screenshot disagree with the live geometry.
#
# Ranking (first match wins, then largest area):
#   1. visible, not minimized, titled      - the normal app frame
#   2. visible, not minimized, untitled    - WebView2 host windows
#   3. visible, minimized, titled          - restored by -Restore
#   4. anything visible with a real rect
# A titled *dialog* is smaller than the main frame, so area breaks that tie in
# the frame's favour.

if (-not ('AppWindowQuery' -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public class AppWindowQuery {
  public delegate bool EnumProc(IntPtr h, IntPtr p);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr p);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
  // A PowerShell scriptblock converted to a delegate does not capture the
  // enclosing script's variables in 5.1, so the PID filter must live here.
  public static IntPtr[] WindowsForPid(uint pid) {
    var list = new System.Collections.Generic.List<IntPtr>();
    EnumWindows(delegate(IntPtr h, IntPtr p) {
      uint windowPid;
      GetWindowThreadProcessId(h, out windowPid);
      if (windowPid == pid) list.Add(h);
      return true;
    }, IntPtr.Zero);
    return list.ToArray();
  }
}
"@
}

function Get-AppWindow {
    [CmdletBinding()]
    param(
        [string]$ProcessName = 'rolap-desktop',
        # Target an exact window; skips discovery (useful with several instances).
        [long]$Handle = 0,
        # Un-minimize the chosen window. Never resizes a restored window.
        [switch]$Restore
    )

    $proc = Get-Process -Name $ProcessName -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $proc) { throw "no '$ProcessName' process is running" }

    $candidates = @()
    if ($Handle -ne 0) {
        $candidates = @([IntPtr]$Handle)
    }
    else {
        $candidates = [AppWindowQuery]::WindowsForPid([uint32]$proc.Id)
    }

    $ranked = foreach ($h in $candidates) {
        if (-not [AppWindowQuery]::IsWindowVisible($h)) { continue }
        $r = New-Object AppWindowQuery+RECT
        [AppWindowQuery]::GetWindowRect($h, [ref]$r) | Out-Null
        $w = $r.Right - $r.Left
        $ht = $r.Bottom - $r.Top
        if ($w -le 0 -or $ht -le 0) { continue }
        $sb = New-Object System.Text.StringBuilder 256
        [AppWindowQuery]::GetWindowText($h, $sb, 256) | Out-Null
        $minimized = [AppWindowQuery]::IsIconic($h)
        $titled = $sb.Length -gt 0
        [pscustomobject]@{
            Handle    = $h
            Title     = $sb.ToString()
            Minimized = $minimized
            Rank      = (($(if ($minimized) { 0 } else { 4 })) + $(if ($titled) { 2 } else { 0 }))
            Area      = $w * $ht
        }
    }

    $best = $ranked | Sort-Object -Property @{ Expression = 'Rank'; Descending = $true },
                                            @{ Expression = 'Area'; Descending = $true } |
            Select-Object -First 1
    if (-not $best) {
        throw "'$ProcessName' has no visible window with a real rect (minimized to tray, or still starting?)"
    }

    if ($best.Minimized) {
        if (-not $Restore) {
            throw "the '$ProcessName' window is minimized; pass -Restore (a minimized window captures as black)"
        }
        [AppWindowQuery]::ShowWindow($best.Handle, 9) | Out-Null   # SW_RESTORE
        Start-Sleep -Milliseconds 500
    }

    $r = New-Object AppWindowQuery+RECT
    [AppWindowQuery]::GetWindowRect($best.Handle, [ref]$r) | Out-Null
    [pscustomobject]@{
        Handle    = $best.Handle
        Title     = $best.Title
        Left      = $r.Left
        Top       = $r.Top
        Width     = $r.Right - $r.Left
        Height    = $r.Bottom - $r.Top
        Minimized = [AppWindowQuery]::IsIconic($best.Handle)
    }
}

# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# The Windows driver's eyes and hands: finds a product's first window, watches its pixels, and types a marker character.
# One call answers one question and prints one JSON line: {"t": <epoch ms or null>, "hwnd": <number>, "fps": <number>}.
# Times are the system clock in epoch milliseconds, the same clock the driver reads process start times on.
# Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md section 4.1.
param(
    [Parameter(Mandatory = $true)][ValidateSet("window", "content", "echo")][string]$Mode,
    [string]$Pids = "",
    [long]$Hwnd = 0,
    [int]$TimeoutMs = 10000,
    [int]$Cols = 96,
    [int]$Rows = 54,
    [double]$ContentFraction = 0.02,
    [double]$EchoRegionTop = 0.7,
    [int]$TypeEveryMs = 50
)
$ErrorActionPreference = "Stop"
Add-Type -ReferencedAssemblies System.Drawing, System.Windows.Forms -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
public static class Probe {
    delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc p, IntPtr l);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr h, ref POINT p);
    [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr h, int i);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool SetProcessDPIAware();
    struct RECT { public int L, T, R, B; }
    struct POINT { public int X, Y; }
    static Probe() { SetProcessDPIAware(); }
    public static long FindWindow(uint[] pids) {
        var set = new HashSet<uint>(pids);
        long found = 0;
        EnumWindows((h, l) => {
            uint pid; GetWindowThreadProcessId(h, out pid);
            if (!set.Contains(pid) || !IsWindowVisible(h) || IsIconic(h)) return true;
            if ((GetWindowLong(h, -20) & 0x80) != 0) return true;
            RECT r; if (!GetClientRect(h, out r) || r.R - r.L <= 0 || r.B - r.T <= 0) return true;
            found = h.ToInt64(); return false;
        }, IntPtr.Zero);
        return found;
    }
    public static byte[] Grid(long hwnd, int cols, int rows) {
        var h = new IntPtr(hwnd);
        RECT r; if (!GetClientRect(h, out r)) return null;
        var p = new POINT { X = 0, Y = 0 }; ClientToScreen(h, ref p);
        int w = r.R - r.L, ht = r.B - r.T;
        if (w <= 0 || ht <= 0) return null;
        var sums = new long[cols * rows]; var counts = new int[cols * rows];
        using (var bmp = new Bitmap(w, ht, PixelFormat.Format24bppRgb)) {
            using (var g = Graphics.FromImage(bmp)) g.CopyFromScreen(p.X, p.Y, 0, 0, new Size(w, ht));
            var data = bmp.LockBits(new Rectangle(0, 0, w, ht), ImageLockMode.ReadOnly, PixelFormat.Format24bppRgb);
            try {
                var row = new byte[Math.Abs(data.Stride)];
                for (int y = 0; y < ht; y += 4) {
                    Marshal.Copy(IntPtr.Add(data.Scan0, y * data.Stride), row, 0, w * 3);
                    int cy = Math.Min(rows - 1, y * rows / ht);
                    for (int x = 0; x < w; x += 4) {
                        int cell = cy * cols + Math.Min(cols - 1, x * cols / w);
                        sums[cell] += (row[x * 3] * 29 + row[x * 3 + 1] * 150 + row[x * 3 + 2] * 77) >> 8; counts[cell]++;
                    }
                }
            } finally { bmp.UnlockBits(data); }
        }
        var grid = new byte[cols * rows];
        for (int i = 0; i < grid.Length; i++) grid[i] = counts[i] == 0 ? (byte)0 : (byte)(sums[i] / counts[i]);
        return grid;
    }
    public static int Changed(byte[] a, byte[] b, bool[] mask, int fromRow, int cols, int minDelta) {
        int n = 0;
        for (int i = fromRow * cols; i < a.Length; i++) {
            if (mask != null && mask[i]) continue;
            if (Math.Abs(a[i] - b[i]) >= minDelta) n++;
        }
        return n;
    }
}
"@
function Now-Ms { [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() }
function Out-Result($t, $hwnd, $fps) { (@{ t = $t; hwnd = $hwnd; fps = $fps } | ConvertTo-Json -Compress) }
$deadline = (Now-Ms) + $TimeoutMs

if ($Mode -eq "window") {
    $ids = [uint32[]]($Pids -split "," | Where-Object { $_ } | ForEach-Object { [uint32]$_ })
    while ((Now-Ms) -lt $deadline) {
        $h = [Probe]::FindWindow($ids)
        if ($h -ne 0) { Out-Result (Now-Ms) $h 0; exit 0 }
        Start-Sleep -Milliseconds 5
    }
    Out-Result $null 0 0; exit 0
}

# content and echo watch the window's client area as a grid of average brightness cells.
$first = [Probe]::Grid($Hwnd, $Cols, $Rows)
$frames = 0; $began = Now-Ms
if ($Mode -eq "content") {
    $limit = [int]($Cols * $Rows * $ContentFraction)
    while ((Now-Ms) -lt $deadline) {
        $g = [Probe]::Grid($Hwnd, $Cols, $Rows); $frames++
        if ($g -ne $null -and [Probe]::Changed($first, $g, $null, 0, $Cols, 12) -gt $limit) { Out-Result (Now-Ms) $Hwnd ($frames * 1000.0 / [Math]::Max(1, (Now-Ms) - $began)); exit 0 }
    }
    Out-Result $null $Hwnd 0; exit 0
}

# echo: learn which cells change by themselves (a blinking caret), then type and wait for any other cell of the input region to change.
[void][Probe]::SetForegroundWindow([IntPtr]$Hwnd)
$mask = New-Object bool[] ($Cols * $Rows)
$base = [Probe]::Grid($Hwnd, $Cols, $Rows)
$until = (Now-Ms) + 700
while ((Now-Ms) -lt $until) {
    $g = [Probe]::Grid($Hwnd, $Cols, $Rows)
    for ($i = 0; $i -lt $mask.Length; $i++) { if ([Math]::Abs($g[$i] - $base[$i]) -ge 12) { $mask[$i] = $true } }
}
$fromRow = [int]($Rows * $EchoRegionTop)
$sent = 0; $nextKey = Now-Ms
Add-Type -AssemblyName System.Windows.Forms
while ((Now-Ms) -lt $deadline) {
    if ((Now-Ms) -ge $nextKey) { [System.Windows.Forms.SendKeys]::SendWait("x"); $sent++; $nextKey += $TypeEveryMs }
    $g = [Probe]::Grid($Hwnd, $Cols, $Rows); $frames++
    if ($sent -gt 0 -and $g -ne $null -and [Probe]::Changed($base, $g, $mask, $fromRow, $Cols, 20) -gt 0) { Out-Result (Now-Ms) $Hwnd ($frames * 1000.0 / [Math]::Max(1, (Now-Ms) - $began)); exit 0 }
}
Out-Result $null $Hwnd 0

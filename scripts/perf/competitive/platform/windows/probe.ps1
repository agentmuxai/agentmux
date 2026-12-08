# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# The Windows driver's eyes and hands, started once before the product is launched so that its own start-up (the compile of the
# helper below) is never counted in a marker. It then watches for the product's first window, takes the window's first frame the
# moment it is seen, reports the first frame that differs from it, and types a marker character until the input region changes.
# Each answer is one JSON line on standard output: {"event": "ready" | "window" | "content" | "echo", "t": <epoch ms or null>, ...}.
# With -EvidenceDir it also saves a small picture of the window at each step, so a person can check the markers by eye.
# With -StopAfter content it stops once content is seen and never types (a memory run must not type into the product).
# The processes that count are read from a file the driver keeps current, so the tree can grow while the helper watches.
# Times are the system clock in epoch milliseconds, the same clock the driver reads process start times on.
# Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md section 4.1.
param(
    [Parameter(Mandatory = $true)][string]$PidsFile,
    [int]$TimeoutMs = 600000,
    [int]$ContentTimeoutMs = 120000,
    [int]$EchoTimeoutMs = 120000,
    [int]$Cols = 96,
    [int]$Rows = 54,
    [double]$ContentFraction = 0.02,
    [double]$EchoRegionTop = 0.7,
    [int]$TypeEveryMs = 50,
    [string]$EvidenceDir = "",
    [ValidateSet("content", "echo")][string]$StopAfter = "echo"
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
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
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
    // Brings the window to the front (a press of Alt lets a background process take the foreground) and says whether it is there.
    public static bool Foreground(long hwnd) {
        var h = new IntPtr(hwnd);
        if (GetForegroundWindow() == h) return true;
        SetForegroundWindow(h);
        if (GetForegroundWindow() != h) { keybd_event(0x12, 0, 0, UIntPtr.Zero); keybd_event(0x12, 0, 2, UIntPtr.Zero); SetForegroundWindow(h); }
        return GetForegroundWindow() == h;
    }
    // A picture of the window's client area, at most `maxWidth` wide, saved as a PNG; false when the window is gone.
    public static bool SavePng(long hwnd, string path, int maxWidth) {
        var h = new IntPtr(hwnd);
        RECT r; if (!GetClientRect(h, out r)) return false;
        var p = new POINT { X = 0, Y = 0 }; ClientToScreen(h, ref p);
        int w = r.R - r.L, ht = r.B - r.T;
        if (w <= 0 || ht <= 0) return false;
        using (var bmp = new Bitmap(w, ht, PixelFormat.Format24bppRgb)) {
            using (var g = Graphics.FromImage(bmp)) g.CopyFromScreen(p.X, p.Y, 0, 0, new Size(w, ht));
            int tw = Math.Min(w, maxWidth), th = Math.Max(1, ht * tw / w);
            using (var small = new Bitmap(bmp, new Size(tw, th))) small.Save(path, ImageFormat.Png);
        }
        return true;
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
        if (a == null || b == null || a.Length != b.Length) return 0;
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
function Say($name, $t, $extra) {
    $o = @{ event = $name; t = $t }
    if ($extra) { foreach ($k in $extra.Keys) { $o[$k] = $extra[$k] } }
    [Console]::Out.WriteLine(($o | ConvertTo-Json -Compress)); [Console]::Out.Flush()
}
function Shot($name) {
    if (-not $EvidenceDir -or $hwnd -eq 0) { return }
    try { [void](New-Item -ItemType Directory -Force -Path $EvidenceDir); [void][Probe]::SavePng($hwnd, (Join-Path $EvidenceDir ("{0}-{1}.png" -f $name, (Now-Ms))), 640) } catch { }
}
Say "ready" (Now-Ms) $null

# 1. The first window of the tree. The process list is read again on every pass: the tree grows while the product starts.
$deadline = (Now-Ms) + $TimeoutMs
$hwnd = 0; $first = $null
while ((Now-Ms) -lt $deadline -and $hwnd -eq 0) {
    $ids = [uint32[]]@(Get-Content -LiteralPath $PidsFile -ErrorAction SilentlyContinue | Where-Object { $_ -match '^\d+$' } | ForEach-Object { [uint32]$_ })
    if ($ids.Count -gt 0) {
        $h = [Probe]::FindWindow($ids)
        if ($h -ne 0) {
            $stamp = Now-Ms
            $first = [Probe]::Grid($h, $Cols, $Rows)   # the window's first frame, taken at its first sighting
            $hwnd = $h
        }
    }
    if ($hwnd -eq 0) { Start-Sleep -Milliseconds 5 }
}
if ($hwnd -eq 0) { Say "window" $null $null; Say "content" $null $null; Say "echo" $null $null; exit 0 }
Say "window" $stamp @{ hwnd = $hwnd }
Shot "window"

# 2. The first frame that shows something other than the first one. A window that is gone (a splash that closed) and another
# window of the tree in its place is the product showing something else: that is content, stamped when the new window is first seen.
# A window closed or minimised with no other in its place gives no frame, not an error.
$limit = [int]($Cols * $Rows * $ContentFraction)
$until = (Now-Ms) + $ContentTimeoutMs
$content = $null
$nextShot = (Now-Ms) + 10000
while ((Now-Ms) -lt $until -and $null -eq $content) {
    if ((Now-Ms) -ge $nextShot) { Shot "waiting"; $nextShot += 10000 }
    $g = [Probe]::Grid($hwnd, $Cols, $Rows)
    if ($null -eq $g) {
        $ids = [uint32[]]@(Get-Content -LiteralPath $PidsFile -ErrorAction SilentlyContinue | Where-Object { $_ -match '^\d+$' } | ForEach-Object { [uint32]$_ })
        $h = if ($ids.Count -gt 0) { [Probe]::FindWindow($ids) } else { 0 }
        if ($h -ne 0 -and $h -ne $hwnd) { $content = Now-Ms; $hwnd = $h }
        continue
    }
    if ($null -eq $first) { $first = $g; continue }
    if ([Probe]::Changed($first, $g, $null, 0, $Cols, 12) -gt $limit) { $content = Now-Ms }
}
Say "content" $content $null
Shot "content"
if ($null -eq $content) { Say "echo" $null $null; exit 0 }
if ($StopAfter -eq "content") { exit 0 }

# 3. Typing: learn which cells change by themselves (a blinking caret), then type and wait for any other cell of the input region to change.
if (-not [Probe]::Foreground($hwnd)) { Say "echo" $null @{ error = "the window could not be brought to the front, so nothing was typed" }; exit 0 }
Add-Type -AssemblyName System.Windows.Forms
$mask = New-Object bool[] ($Cols * $Rows)
$base = [Probe]::Grid($hwnd, $Cols, $Rows)
$learn = (Now-Ms) + 700
while ((Now-Ms) -lt $learn) {
    $g = [Probe]::Grid($hwnd, $Cols, $Rows)
    if ($null -eq $g -or $null -eq $base) { continue }
    for ($i = 0; $i -lt $mask.Length; $i++) { if ([Math]::Abs($g[$i] - $base[$i]) -ge 12) { $mask[$i] = $true } }
}
$fromRow = [int]($Rows * $EchoRegionTop)
$sent = 0; $nextKey = Now-Ms; $echo = $null
$until = (Now-Ms) + $EchoTimeoutMs
while ((Now-Ms) -lt $until -and $null -eq $echo) {
    if ((Now-Ms) -ge $nextKey) { [System.Windows.Forms.SendKeys]::SendWait("x"); $sent++; $nextKey += $TypeEveryMs }
    $g = [Probe]::Grid($hwnd, $Cols, $Rows)
    if ($sent -gt 0 -and [Probe]::Changed($base, $g, $mask, $fromRow, $Cols, 20) -gt 0) { $echo = Now-Ms }
}
Shot "echo"
Say "echo" $echo $null

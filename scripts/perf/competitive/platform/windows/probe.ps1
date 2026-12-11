# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# The Windows driver's eyes, started once before the product is launched so that its own start-up (the compile of the
# helper below) is never counted in a marker. It watches for the product's first window, takes the window's first frame the
# moment it is seen, reports the first frame that differs from it, then observes the window and reports when its start screen was
# complete. It types nothing and clicks nothing.
# Each answer is one JSON line on standard output: {"event": "ready" | "window" | "content" | "echo", "t": <epoch ms or null>, ...}
# ("echo" is the name of the third marker on every platform; here it is the start screen complete).
# With -EvidenceDir it also saves a small picture of the window at each step and once a second while it observes, so a person can
# check the markers by eye. With -StopAfter content it stops once content is seen (a memory run needs no third marker).
# The processes that count are read from a file the driver keeps current, so the tree can grow while the helper watches.
# Times are the system clock in epoch milliseconds, the same clock the driver reads process start times on.
# Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md section 4.1.
param(
    [Parameter(Mandatory = $true)][string]$PidsFile,
    [int]$TimeoutMs = 600000,
    [int]$ContentTimeoutMs = 120000,
    [int]$Cols = 96,
    [int]$Rows = 54,
    [double]$ContentFraction = 0.02,
    [int]$ObserveMs = 30000,
    [int]$ObserveMaxMs = 60000,
    [int]$MaskMs = 10000,
    [int]$StableMs = 5000,
    [double]$CompleteFraction = 0.003,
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
    // A picture of the window's client area, at most maxWidth wide, saved as a PNG; false when the window is gone.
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
    // The start screen is complete at the earliest frame from which every later frame looks like the last one. Cells that changed at
    // least twice since maskFrom are the window's own moving parts (a graph, a counter, a cursor): they and their neighbours are left
    // out. Returns the time of that frame and how many cells were left out; the time is -1 when most of the window never stops moving.
    public static long[] StartScreen(byte[][] frames, long[] times, long maskFrom, int cols, int rows, int minDelta, int limit) {
        int n = frames.Length, cells = cols * rows;
        var changes = new int[cells];
        for (int k = 1; k < n; k++) {
            if (times[k] < maskFrom) continue;
            for (int i = 0; i < cells; i++) if (Math.Abs(frames[k][i] - frames[k - 1][i]) >= minDelta) changes[i]++;
        }
        var mask = new bool[cells];
        for (int i = 0; i < cells; i++) {
            if (changes[i] < 2) continue;
            int cy = i / cols, cx = i % cols;
            for (int y = Math.Max(0, cy - 1); y <= Math.Min(rows - 1, cy + 1); y++)
                for (int x = Math.Max(0, cx - 1); x <= Math.Min(cols - 1, cx + 1); x++) mask[y * cols + x] = true;
        }
        int masked = 0;
        for (int i = 0; i < cells; i++) if (mask[i]) masked++;
        if (masked > cells / 4) return new long[] { -1, masked };
        int first = n - 1;
        for (int k = n - 2; k >= 0; k--) {
            if (Changed(frames[k], frames[n - 1], mask, 0, cols, minDelta) > limit) break;
            first = k;
        }
        return new long[] { times[first], masked };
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
# The pointer is moved to the right edge of the screen, so no button under it shows a tooltip or a hover colour in the frames compared.
try {
    Add-Type -AssemblyName System.Windows.Forms
    $screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    [System.Windows.Forms.Cursor]::Position = New-Object System.Drawing.Point(($screen.Right - 1), [int]($screen.Top + $screen.Height / 2))
} catch { }
Say "ready" (Now-Ms) $null

# 1. The first window of the tree. The process list is read again on every pass: the tree grows while the product starts.
$deadline = (Now-Ms) + $TimeoutMs
$hwnd = 0; $first = $null
$frames = New-Object 'System.Collections.Generic.List[byte[]]'
$times = New-Object 'System.Collections.Generic.List[long]'
function Keep($g) { if ($null -ne $g) { $frames.Add($g); $times.Add((Now-Ms)) } }
while ((Now-Ms) -lt $deadline -and $hwnd -eq 0) {
    $ids = [uint32[]]@(Get-Content -LiteralPath $PidsFile -ErrorAction SilentlyContinue | Where-Object { $_ -match '^\d+$' } | ForEach-Object { [uint32]$_ })
    if ($ids.Count -gt 0) {
        $h = [Probe]::FindWindow($ids)
        if ($h -ne 0) {
            $stamp = Now-Ms
            $first = [Probe]::Grid($h, $Cols, $Rows)   # the window's first frame, taken at its first sighting
            Keep $first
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
    Keep $g
    if ($null -eq $first) { $first = $g; continue }
    if ([Probe]::Changed($first, $g, $null, 0, $Cols, 12) -gt $limit) { $content = Now-Ms }
}
Say "content" $content $null
Shot "content"
if ($null -eq $content) { Say "echo" $null $null; exit 0 }
if ($StopAfter -eq "content") { exit 0 }

# 3. The start screen complete. The window is observed for ObserveMs from its first sighting, and the marker is the earliest frame
# from which it looked as it does at the end, its moving parts left out. It must have looked so for StableMs; when it has not, the
# observation goes on, up to ObserveMaxMs. Content that came late still gets MaskMs and StableMs of watching after it, and the marker
# is never before the content. Nothing is typed, so a product whose start screen takes no input is measured the same way.
$limitCells = [Math]::Max(3, [int]($Cols * $Rows * $CompleteFraction))
$end = [Math]::Max([long]($stamp + $ObserveMs), [long]($content + $MaskMs + $StableMs))
$cap = [Math]::Max([long]($stamp + $ObserveMaxMs), [long]($content + $ObserveMs))
$nextShot = Now-Ms
$complete = $null; $problem = $null; $found = $null
while ($null -eq $complete -and $null -eq $problem) {
    while ((Now-Ms) -lt $end) {
        if ((Now-Ms) -ge $nextShot) { Shot "frame"; $nextShot = (Now-Ms) + 1000 }
        $g = [Probe]::Grid($hwnd, $Cols, $Rows)
        if ($null -eq $g) {
            $ids = [uint32[]]@(Get-Content -LiteralPath $PidsFile -ErrorAction SilentlyContinue | Where-Object { $_ -match '^\d+$' } | ForEach-Object { [uint32]$_ })
            $h = if ($ids.Count -gt 0) { [Probe]::FindWindow($ids) } else { 0 }
            if ($h -ne 0) { $hwnd = $h }
        }
        Keep $g
        Start-Sleep -Milliseconds 20
    }
    $last = $times[$times.Count - 1]
    $found = [Probe]::StartScreen($frames.ToArray(), $times.ToArray(), $last - $MaskMs, $Cols, $Rows, 12, $limitCells)
    # The content is stamped just after its frame is read, so a screen that is complete in that very frame is stamped with the content.
    if ($found[0] -ge 0 -and ($last - $found[0]) -ge $StableMs) { $complete = [Math]::Max([long]$found[0], [long]$content) }
    elseif ($end -lt $cap) { $end = [Math]::Min([long]($end + 10000), [long]$cap) }
    else { $problem = "the window was still changing when the observation ended" }
}
Shot "final"
if ($null -eq $complete) { Say "echo" $null @{ error = $problem; maskedCells = $found[1] } } else { Say "echo" $complete @{ maskedCells = $found[1] } }

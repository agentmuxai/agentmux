# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# The Windows driver's eyes and hands, started once before the product is launched so that its own start-up (the compile of the
# helper below) is never counted in a marker. It then watches for the product's first window, takes the window's first frame the
# moment it is seen, reports the first frame that differs from it, and types a marker character until the input region changes.
# Each answer is one JSON line on standard output: {"event": "ready" | "window" | "content" | "echo", "t": <epoch ms or null>, ...}.
# With -EvidenceDir it also saves a small picture of the window at each step, so a person can check the markers by eye.
# With -StopAfter content it stops once content is seen and never types (a memory run must not type into the product).
# The echo limit is shorter than the driver's own wait for the marker, so the reason for a missing echo reaches the run's notes.
# The processes that count are read from a file the driver keeps current, so the tree can grow while the helper watches.
# Times are the system clock in epoch milliseconds, the same clock the driver reads process start times on.
# Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md section 4.1.
param(
    [Parameter(Mandatory = $true)][string]$PidsFile,
    [int]$TimeoutMs = 600000,
    [int]$ContentTimeoutMs = 120000,
    [int]$EchoTimeoutMs = 90000,
    [int]$Cols = 96,
    [int]$Rows = 54,
    [double]$ContentFraction = 0.02,
    [int]$QuietMs = 500,
    [double]$QuietFraction = 0.003,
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
    // One step of the settle test: how many cells changed since the last frame, and how many cells have been changing lately
    // (activity fades by decay at each frame and a change adds one; above noisy a cell counts as changing lately).
    public static int[] Activity(byte[] a, byte[] b, float[] activity, int minDelta, float noisy, float decay) {
        int changed = 0, lately = 0;
        for (int i = 0; i < a.Length; i++) {
            bool did = Math.Abs(a[i] - b[i]) >= minDelta;
            if (did) changed++;
            activity[i] = activity[i] * decay + (did ? 1f : 0f);
            if (activity[i] > noisy) lately++;
        }
        return new int[] { changed, lately };
    }
    // The cells that changed between two frames: they are what a window changes by itself (a clock, a graph), and are left out of the typing test.
    public static void Mark(byte[] a, byte[] b, bool[] mask, int minDelta) {
        for (int i = 0; i < a.Length; i++) if (Math.Abs(a[i] - b[i]) >= minDelta) mask[i] = true;
    }
    // The proof that a change was the typed character: how many cells typing changed (before to typed), and how many of them went back to
    // what they were once the character was erased (before to erased). A window that only finished animating does not go back.
    public static int[] Reverted(byte[] before, byte[] typed, byte[] erased, bool[] mask, int minDelta) {
        int changed = 0, back = 0;
        if (before == null || typed == null || erased == null || before.Length != typed.Length || before.Length != erased.Length) return new int[] { 0, 0 };
        for (int i = 0; i < before.Length; i++) {
            if (mask != null && mask[i]) continue;
            if (Math.Abs(before[i] - typed[i]) >= minDelta) {
                changed++;
                if (Math.Abs(before[i] - erased[i]) < minDelta) back++;
            }
        }
        return new int[] { changed, back };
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

# 3. Interactive. The window is settled when it has not changed for QuietMs: not one change in more than a few cells, and no cell that has
# been changing lately (a progress panel that ticks, a splash that animates). Then the cells that change by themselves are learned for a
# moment, and a marker character must be answered twice: typed, erased, typed again, erased, with the same cells changing and going back
# each time. A splash that closes, a tooltip or a screen that is still loading cannot follow two keystrokes. When it does not answer, the
# helper waits for the window to settle again and retries. The marker is the first moment the window settled, or the end of the last
# large change before the attempt that was answered, whichever is later.
$cells = $Cols * $Rows
$limitCells = [Math]::Max(3, [int]($cells * $QuietFraction))
$script:previous = $null
$script:bigChange = $null

# A frame of the window; remembers when a frame last differed from the one before it in more than a few cells.
function Grab {
    $g = [Probe]::Grid($hwnd, $Cols, $Rows)
    if ($null -ne $g) {
        if ($null -ne $script:previous -and [Probe]::Changed($script:previous, $g, $null, 0, $Cols, 12) -gt $limitCells) { $script:bigChange = Now-Ms }
        $script:previous = $g
    }
    return , $g
}

# The first frame within 1.5 s that passes the test, or nothing.
function Await($test) {
    $by = (Now-Ms) + 1500
    while ((Now-Ms) -lt $by) {
        $g = Grab
        if ($null -ne $g -and (& $test $g)) { return , $g }
    }
    return $null
}

# Types the character twice, erasing it each time, and says whether the window followed every keystroke.
function Test-Echo($mask) {
    $before = Grab
    [System.Windows.Forms.SendKeys]::SendWait("x")
    $typed = Await { param($g) [Probe]::Changed($before, $g, $mask, 0, $Cols, 20) -ge 2 }
    if ($null -eq $typed) {
        # Take back a character the product may be holding until it is ready.
        [System.Windows.Forms.SendKeys]::SendWait("{BACKSPACE}")
        $script:problem = "the window settled but did not answer the typed character"
        return $false
    }
    Shot "echo"
    $isBack = { param($g) $r = [Probe]::Reverted($before, $typed, $g, $mask, 20); $r[0] -ge 2 -and $r[1] -ge [Math]::Ceiling($r[0] / 2.0) }
    $isThere = { param($g) $r = [Probe]::Reverted($before, $typed, $g, $mask, 20); $r[0] -ge 2 -and ($r[0] - $r[1]) -ge [Math]::Ceiling($r[0] / 2.0) }
    [System.Windows.Forms.SendKeys]::SendWait("{BACKSPACE}")
    if ($null -eq (Await $isBack)) {
        $script:problem = "the window changed after the character was typed, but the change did not go back when it was erased, so it was not taken for an echo"
        return $false
    }
    [System.Windows.Forms.SendKeys]::SendWait("x")
    $again = Await $isThere
    [System.Windows.Forms.SendKeys]::SendWait("{BACKSPACE}")
    if ($null -eq $again -or $null -eq (Await $isBack)) {
        $script:problem = "the window did not follow the character a second time, so the first change was not taken for an echo"
        return $false
    }
    return $true
}

$echo = $null; $attempts = 0; $firstSettled = $null; $lastBig = $null
$script:problem = "the window never settled: it kept changing until the wait ended"
$until = (Now-Ms) + $EchoTimeoutMs
$nextShot = (Now-Ms) + 10000
while ((Now-Ms) -lt $until -and $null -eq $echo) {
    $activity = New-Object single[] $cells
    $prev = Grab
    $quietFrom = $null; $settled = $null
    while ((Now-Ms) -lt $until -and $null -eq $settled) {
        if ((Now-Ms) -ge $nextShot) { Shot "settling"; $nextShot += 10000 }
        $g = Grab
        $t = Now-Ms
        if ($null -eq $g -or $null -eq $prev) { $prev = $g; $quietFrom = $null; continue }
        $r = [Probe]::Activity($prev, $g, $activity, 12, 0.3, 0.8)
        $prev = $g
        if ($r[0] -le $limitCells -and $r[1] -le $limitCells) {
            if ($null -eq $quietFrom) { $quietFrom = $t } elseif (($t - $quietFrom) -ge $QuietMs) { $settled = $quietFrom }
        } else { $quietFrom = $null }
    }
    if ($null -eq $settled) { break }
    if ($null -eq $firstSettled) { $firstSettled = $settled }
    if ($attempts -lt 3) { Shot "settled" }
    if (-not [Probe]::Foreground($hwnd)) { $script:problem = "the window could not be brought to the front, so nothing was typed"; break }
    $mask = New-Object bool[] $cells
    $prev = Grab
    $learn = (Now-Ms) + 1200
    while ((Now-Ms) -lt $learn) {
        $g = Grab
        if ($null -eq $g -or $null -eq $prev) { $prev = $g; continue }
        [Probe]::Mark($prev, $g, $mask, 12)
        $prev = $g
    }
    $attempts++
    $bigBeforeTyping = $script:bigChange
    if (Test-Echo $mask) {
        $echo = [Math]::Max([Math]::Max([long]$firstSettled, [long]$lastBig), [long]$bigBeforeTyping)
    } else {
        $lastBig = $script:bigChange
    }
}
if ($null -eq $echo) { Shot "echo-failed"; Say "echo" $null @{ error = $script:problem; attempts = $attempts; settledAt = $firstSettled } } else { Say "echo" $echo @{ attempts = $attempts } }

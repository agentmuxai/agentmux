# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# Windows eyes and hands of the terminal comparison (read by eyes.mjs): streams the topmost visible window of the given program as
# half-size grey frames and types what it is told. It decides nothing; the rules are in marks.mjs, the same on every system.
# Out: one JSON line per message; a "frame" line with same=false is followed by w*h bytes. Times are epoch ms.
# In: "app <install folder>" | "key <text>" | "enter" | "esc" | "combo ctrl+shift+d" | "size <w> <h>" | "front" | "quiet 0|1" | "pace <ms between pictures>" | "bye"
$ErrorActionPreference = "Stop"
Add-Type -ReferencedAssemblies System.Drawing, System.Windows.Forms -TypeDefinition @"
using System; using System.Collections.Generic; using System.Drawing; using System.Drawing.Imaging; using System.IO;
using System.Runtime.InteropServices; using System.Text; using System.Threading;
public static class Eyes {
  delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr h, int i);
  [DllImport("user32.dll")] static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] static extern bool BringWindowToTop(IntPtr h);
  [DllImport("user32.dll")] static extern bool AttachThreadInput(uint a, uint b, bool on);
  [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
  [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int ht, uint f);
  [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] static extern short VkKeyScan(char c);
  [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, uint flags, IntPtr extra);
  [DllImport("user32.dll")] static extern uint MapVirtualKey(uint c, uint t);
  [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint a, bool i, uint p);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
  [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern bool QueryFullProcessImageName(IntPtr h, uint f, StringBuilder s, ref uint n);
  [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int a, out int v, int n);
  struct RECT { public int L, T, R, B; }
  struct POINT { public int X, Y; }
  static readonly object gate = new object();
  static volatile string app = "";
  static readonly Dictionary<uint, bool> mine = new Dictionary<uint, bool>(); // pid -> runs from the install folder
  static volatile bool stop, quiet; static volatile int pace;
  static IntPtr cur = IntPtr.Zero;
  static Stream o;
  static long Now() { return (DateTime.UtcNow.Ticks - 621355968000000000L) / 10000L; }
  static void Say(string s, byte[] body, int n) {
    lock (gate) { var b = Encoding.UTF8.GetBytes(s + "\n"); o.Write(b, 0, b.Length); if (body != null) o.Write(body, 0, n); o.Flush(); }
  }
  static bool Mine(uint pid) {
    bool yes; if (mine.TryGetValue(pid, out yes)) return yes;
    IntPtr p = OpenProcess(0x1000, false, pid); if (p == IntPtr.Zero) return false;
    var b = new StringBuilder(1024); uint n = 1024; bool got = QueryFullProcessImageName(p, 0, b, ref n); CloseHandle(p);
    return mine[pid] = got && b.ToString().StartsWith(app, StringComparison.OrdinalIgnoreCase);
  }
  static bool over; // a splash (a tool window of the program) is on the screen
  static IntPtr Find() {
    IntPtr found = IntPtr.Zero; over = false;
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p);
      if (!IsWindowVisible(h) || IsIconic(h) || !Mine(p)) return true;
      int cloaked; if (DwmGetWindowAttribute(h, 14, out cloaked, 4) == 0 && cloaked != 0) return true;
      RECT r; if (!GetClientRect(h, out r) || r.R - r.L < 32 || r.B - r.T < 32) return true;
      if ((GetWindowLong(h, -20) & 0x80) != 0) { if (r.R - r.L >= 200 && r.B - r.T >= 200) over = true; return true; }
      found = h; return false;
    }, IntPtr.Zero);
    return found;
  }
  static void Press(byte vk, bool shift) {
    byte sc = (byte)MapVirtualKey(vk, 0);
    if (shift) keybd_event(0x10, 0x2A, 0, IntPtr.Zero);
    keybd_event(vk, sc, 0, IntPtr.Zero); keybd_event(vk, sc, 2, IntPtr.Zero);
    if (shift) keybd_event(0x10, 0x2A, 2, IntPtr.Zero);
  }
  static void Ears() {
    string l; var input = new StreamReader(Console.OpenStandardInput());
    while ((l = input.ReadLine()) != null) {
      int s = l.IndexOf(' '); string c = s < 0 ? l : l.Substring(0, s), a = s < 0 ? "" : l.Substring(s + 1);
      if (c == "app") app = a;
      else if (c == "key") {
        long t = Now();
        foreach (char ch in a) { short k = VkKeyScan(ch); if (a.Length > 1) Thread.Sleep(15); Press((byte)(k & 0xff), (k & 0x100) != 0); }
        Say("{\"event\":\"typed\",\"t\":" + t + "}", null, 0);
      }
      else if (c == "enter") { long t = Now(); Press(0x0D, false); Say("{\"event\":\"entered\",\"t\":" + t + "}", null, 0); }
      else if (c == "esc") Press(0x1B, false);
      else if (c == "combo") {
        var held = new List<byte>(); byte last = 0;
        foreach (var k in a.Split('+')) { if (k == "ctrl") held.Add(0x11); else if (k == "shift") held.Add(0x10); else if (k == "alt") held.Add(0x12); else last = (byte)char.ToUpper(k[0]); }
        foreach (var k in held) keybd_event(k, (byte)MapVirtualKey(k, 0), 0, IntPtr.Zero);
        Press(last, false);
        foreach (var k in held) keybd_event(k, (byte)MapVirtualKey(k, 0), 2, IntPtr.Zero);
        Say("{\"event\":\"combo\",\"t\":" + Now() + "}", null, 0);
      }
      else if (c == "front") {
        IntPtr f = GetForegroundWindow();
        if (cur != IntPtr.Zero && f != cur) { // as the click that starts an app would: Windows keeps a background start behind
          uint none; uint ft = GetWindowThreadProcessId(f, out none), me = GetCurrentThreadId();
          AttachThreadInput(me, ft, true); BringWindowToTop(cur); SetForegroundWindow(cur); AttachThreadInput(me, ft, false);
        }
        Say("{\"event\":\"front\",\"t\":" + Now() + ",\"ok\":" + (GetForegroundWindow() == cur ? "true" : "false") + "}", null, 0);
      }
      else if (c == "size") {
        var p = a.Split(' ');
        if (cur != IntPtr.Zero) { ShowWindow(cur, 9); SetWindowPos(cur, IntPtr.Zero, 20, 20, int.Parse(p[0]), int.Parse(p[1]), 4); }
        Thread.Sleep(50); RECT r; bool ok = GetWindowRect(cur, out r);
        Say("{\"event\":\"sized\",\"t\":" + Now() + ",\"size\":[" + (r.R - r.L) + "," + (r.B - r.T) + "]}", null, 0);
      }
      else if (c == "quiet") quiet = a == "1";
      else if (c == "pace") pace = int.Parse(a);
      else if (c == "bye") break;
    }
    stop = true;
  }
  public static void Run() {
    SetProcessDPIAware(); o = Console.OpenStandardOutput();
    var sb = System.Windows.Forms.Screen.PrimaryScreen.Bounds; SetCursorPos(sb.Right - 1, sb.Height / 2); // no tooltip or hover colour in a frame
    using (var b = new Bitmap(sb.Width, sb.Height, PixelFormat.Format32bppRgb)) using (var q = Graphics.FromImage(b)) q.CopyFromScreen(0, 0, 0, 0, b.Size); // the first picture is slow: not inside a start
    var th = new Thread(Ears); th.IsBackground = true; th.Start();
    Say("{\"event\":\"ready\",\"t\":" + Now() + ",\"screen\":[" + sb.Width + "," + sb.Height + "]}", null, 0);
    byte[] last = null, row = null; long lastSent = 0; IntPtr lastH = IntPtr.Zero; bool splash = false;
    while (!stop) {
      if (quiet) { Thread.Sleep(50); continue; }
      if (pace > 0) Thread.Sleep(pace);
      long seen = Now(); IntPtr h = app == "" ? IntPtr.Zero : Find(); cur = h;
      if (over && !splash) { splash = true; Say("{\"event\":\"splash\",\"t\":" + seen + "}", null, 0); }
      if (h == IntPtr.Zero) { if (lastH != IntPtr.Zero) Say("{\"event\":\"gone\",\"t\":" + seen + "}", null, 0); lastH = h; last = null; Thread.Sleep(3); continue; }
      RECT r; var p = new POINT(); if (!GetClientRect(h, out r) || !ClientToScreen(h, ref p)) continue;
      int w = r.R, ht = r.B, gw = w / 2, gh = ht / 2; if (gw < 16 || gh < 16) continue;
      var g = new byte[gw * gh]; long t;
      using (var bmp = new Bitmap(w, ht, PixelFormat.Format32bppRgb)) {
        using (var gr = Graphics.FromImage(bmp)) gr.CopyFromScreen(p.X, p.Y, 0, 0, new Size(w, ht));
        t = Now();
        var d = bmp.LockBits(new Rectangle(0, 0, w, ht), ImageLockMode.ReadOnly, PixelFormat.Format32bppRgb);
        int st = d.Stride; if (row == null || row.Length < st * 2) row = new byte[st * 2];
        for (int y = 0; y < gh; y++) {
          Marshal.Copy(IntPtr.Add(d.Scan0, 2 * y * st), row, 0, st * 2); int q = y * gw;
          for (int x = 0; x < gw; x++) {
            int a = x * 8, b = a + 4, c = a + st, e = c + 4;
            g[q + x] = (byte)(((row[a] + row[b] + row[c] + row[e]) * 29 + (row[a + 1] + row[b + 1] + row[c + 1] + row[e + 1]) * 150 + (row[a + 2] + row[b + 2] + row[c + 2] + row[e + 2]) * 77) >> 10);
          }
        }
        bmp.UnlockBits(d);
      }
      bool same = last != null && last.Length == g.Length && h == lastH;
      if (same) for (int i = 0; i < g.Length; i++) if (g[i] != last[i]) { same = false; break; }
      if (same && t - lastSent < 250) continue;
      Say("{\"event\":\"frame\",\"t\":" + t + ",\"seen\":" + seen + ",\"win\":" + h.ToInt64() + ",\"w\":" + gw + ",\"h\":" + gh + ",\"over\":" + (over ? "true" : "false") + ",\"same\":" + (same ? "true" : "false") + "}", same ? null : g, g.Length);
      last = g; lastH = h; lastSent = t;
    }
  }
}
"@
[Eyes]::Run()

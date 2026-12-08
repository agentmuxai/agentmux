// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The macOS driver's eyes and hands: one small program the driver compiles once on the host (`xcrun swiftc`) and runs in three ways.
//
//   probe list [--memory]        every process as JSON: pid, parent, name, path, start time in epoch ms (microsecond-exact), and with
//                                --memory the physical footprint (what Activity Monitor's Memory column shows), null when unreadable
//   probe mem <pid>...           the physical footprint of the given pids as JSON [{pid, bytes}]
//   probe watch --pids-file F ...  watches the product's window: one JSON event per line, like the Windows helper:
//                                {"event": "ready" | "window" | "content" | "echo", "t": <epoch ms or null>, ...}
//
// `watch` is started once before the product is launched, so its own start-up is never counted in a marker. It takes the window's
// first frame at first sight, reports the first frame that differs from it, and types the letter x until the input region changes.
// With --evidence-dir it saves a small picture of the window at each step. With --stop-after content it never types.
// It needs the Screen Recording permission (to see another app's window) and, to type, the Accessibility permission, both granted to
// the app that started the run (the terminal); without them `ready` carries an `error` that says so.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md section 4.1.

import AppKit
import ApplicationServices
import CoreGraphics
import Darwin
import Foundation
import ImageIO

func nowMs() -> Int64 { return Int64((Date().timeIntervalSince1970 * 1000.0).rounded()) }

func emit(_ object: Any) {
    if let data = try? JSONSerialization.data(withJSONObject: object, options: []), let text = String(data: data, encoding: .utf8) {
        print(text)
        fflush(stdout)
    }
}

func say(_ event: String, _ t: Int64?, _ extra: [String: Any] = [:]) {
    var o: [String: Any] = ["event": event]
    if let t = t { o["t"] = NSNumber(value: t) } else { o["t"] = NSNull() }
    for (k, v) in extra { o[k] = v }
    emit(o)
}

// MARK: processes

func allPids() -> [Int32] {
    let n = proc_listallpids(nil, 0)
    if n <= 0 { return [] }
    var pids = [Int32](repeating: 0, count: Int(n) + 64)
    let got = proc_listallpids(&pids, Int32(pids.count * MemoryLayout<Int32>.size))
    if got <= 0 { return [] }
    return Array(pids.prefix(Int(got))).filter { $0 > 0 }
}

func pathOf(_ pid: Int32) -> String {
    var buf = [CChar](repeating: 0, count: 4096)
    let n = proc_pidpath(pid, &buf, UInt32(buf.count))
    return n > 0 ? String(cString: buf) : ""
}

func footprint(_ pid: Int32) -> UInt64? {
    var info = rusage_info_current()
    let result = withUnsafeMutablePointer(to: &info) {
        $0.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) {
            proc_pid_rusage(pid, RUSAGE_INFO_CURRENT, $0)
        }
    }
    return result == 0 ? info.ri_phys_footprint : nil
}

func listProcesses(withMemory: Bool) -> [[String: Any]] {
    var out: [[String: Any]] = []
    for pid in allPids() {
        var bsd = proc_bsdinfo()
        let size = Int32(MemoryLayout<proc_bsdinfo>.size)
        let got = proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &bsd, size)
        if got != size { continue }  // gone already, or another user's process that cannot be read
        let path = pathOf(pid)
        var name = (path as NSString).lastPathComponent
        if name.isEmpty {
            var comm = bsd.pbi_comm
            name = withUnsafePointer(to: &comm) { $0.withMemoryRebound(to: CChar.self, capacity: 16) { String(cString: $0) } }
        }
        var row: [String: Any] = [
            "pid": NSNumber(value: pid),
            "ppid": NSNumber(value: bsd.pbi_ppid),
            "name": name,
            "exe": path,
            "startedAt": NSNumber(value: Int64(bsd.pbi_start_tvsec) * 1000 + Int64(bsd.pbi_start_tvusec) / 1000),
        ]
        if withMemory {
            if let bytes = footprint(pid) { row["privateBytes"] = NSNumber(value: bytes) } else { row["privateBytes"] = NSNull() }
        }
        out.append(row)
    }
    return out
}

// MARK: windows and pictures

func windowList() -> [[String: Any]] {
    let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
    return (CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]]) ?? []
}

func number(_ any: Any?) -> Double { return (any as? NSNumber)?.doubleValue ?? 0 }

/// A normal window (layer 0, visible, with a client area) owned by one of `pids`; the windows come front to back.
func isCandidate(_ w: [String: Any], _ pids: Set<Int32>) -> CGWindowID? {
    guard let owner = (w[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value, pids.contains(owner) else { return nil }
    if number(w[kCGWindowLayer as String]) != 0 { return nil }
    if let alpha = w[kCGWindowAlpha as String], number(alpha) <= 0 { return nil }
    guard let bounds = w[kCGWindowBounds as String] as? [String: Any] else { return nil }
    if number(bounds["Width"]) < 32 || number(bounds["Height"]) < 32 { return nil }
    return (w[kCGWindowNumber as String] as? NSNumber)?.uint32Value
}

func findWindow(_ pids: Set<Int32>) -> CGWindowID? {
    for w in windowList() { if let id = isCandidate(w, pids) { return id } }
    return nil
}

func frontmostIs(_ pids: Set<Int32>) -> Bool {
    for w in windowList() {
        if number(w[kCGWindowLayer as String]) != 0 { continue }
        if let alpha = w[kCGWindowAlpha as String], number(alpha) <= 0 { continue }
        guard let owner = (w[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value else { continue }
        return pids.contains(owner)
    }
    return false
}

// CGWindowListCreateImage is deprecated in recent SDKs; it is looked up by name so that the helper still builds on them.
typealias CreateImageFn = @convention(c) (CGRect, UInt32, UInt32, UInt32) -> Unmanaged<CGImage>?
let createImage: CreateImageFn? = {
    guard let handle = dlopen(nil, RTLD_NOW), let sym = dlsym(handle, "CGWindowListCreateImage") else { return nil }
    return unsafeBitCast(sym, to: CreateImageFn.self)
}()

/// The window's picture at 1x, without its shadow; nil when the window is gone or cannot be captured.
func capture(_ id: CGWindowID) -> CGImage? {
    guard let create = createImage else { return nil }
    let option = CGWindowListOption.optionIncludingWindow.rawValue
    let image = CGWindowImageOption([.boundsIgnoreFraming, .nominalResolution]).rawValue
    guard let img = create(CGRect.null, option, id, image)?.takeRetainedValue() else { return nil }
    return img.width > 1 && img.height > 1 ? img : nil
}

/// The picture as `cols` x `rows` cells of average brightness.
func grid(_ img: CGImage, _ cols: Int, _ rows: Int) -> [UInt8] {
    var buf = [UInt8](repeating: 0, count: cols * rows)
    let space = CGColorSpaceCreateDeviceGray()
    buf.withUnsafeMutableBytes { raw in
        if let ctx = CGContext(data: raw.baseAddress, width: cols, height: rows, bitsPerComponent: 8, bytesPerRow: cols, space: space, bitmapInfo: CGImageAlphaInfo.none.rawValue) {
            ctx.interpolationQuality = .high
            ctx.draw(img, in: CGRect(x: 0, y: 0, width: cols, height: rows))
        }
    }
    return buf
}

func changed(_ a: [UInt8], _ b: [UInt8], mask: [Bool]?, fromRow: Int, cols: Int, minDelta: Int) -> Int {
    if a.count != b.count { return 0 }
    var n = 0
    var i = fromRow * cols
    while i < a.count {
        if mask == nil || !mask![i] {
            if abs(Int(a[i]) - Int(b[i])) >= minDelta { n += 1 }
        }
        i += 1
    }
    return n
}

func savePng(_ img: CGImage, _ path: String, maxWidth: Int) {
    let w = min(img.width, maxWidth)
    let h = max(1, img.height * w / img.width)
    guard let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { return }
    ctx.interpolationQuality = .high
    ctx.draw(img, in: CGRect(x: 0, y: 0, width: w, height: h))
    guard let small = ctx.makeImage() else { return }
    guard let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: path) as CFURL, "public.png" as CFString, 1, nil) else { return }
    CGImageDestinationAddImage(dest, small, nil)
    _ = CGImageDestinationFinalize(dest)
}

// MARK: keyboard and focus

func typeX() {
    let source = CGEventSource(stateID: .hidSystemState)
    for down in [true, false] {
        if let event = CGEvent(keyboardEventSource: source, virtualKey: 7, keyDown: down) {
            var ch: UniChar = 120
            event.keyboardSetUnicodeString(stringLength: 1, unicodeString: &ch)
            event.post(tap: .cghidEventTap)
        }
    }
}

/// Brings the product's app to the front and says whether its window is now the front one.
func foreground(_ pids: Set<Int32>) -> Bool {
    if frontmostIs(pids) { return true }
    for pid in pids {
        if let app = NSRunningApplication(processIdentifier: pid), app.activationPolicy == .regular {
            app.activate(options: [.activateAllWindows, .activateIgnoringOtherApps])
        }
    }
    for _ in 0..<10 {
        usleep(100_000)
        if frontmostIs(pids) { return true }
    }
    // Opening the app's bundle brings a running app to the front without any permission.
    for pid in pids {
        let path = pathOf(pid)
        if let r = path.range(of: ".app/") {
            let task = Process()
            task.executableURL = URL(fileURLWithPath: "/usr/bin/open")
            task.arguments = [String(path[path.startIndex..<r.lowerBound]) + ".app"]
            try? task.run()
            task.waitUntilExit()
            break
        }
    }
    for _ in 0..<10 {
        usleep(100_000)
        if frontmostIs(pids) { return true }
    }
    return false
}

// MARK: watch

func readPids(_ file: String) -> Set<Int32> {
    guard let text = try? String(contentsOfFile: file, encoding: .utf8) else { return [] }
    return Set(text.split(whereSeparator: { $0 == "\n" || $0 == "\r" }).compactMap { Int32($0.trimmingCharacters(in: .whitespaces)) })
}

func option(_ name: String, _ fallback: String) -> String {
    let args = CommandLine.arguments
    if let i = args.firstIndex(of: "--" + name), i + 1 < args.count { return args[i + 1] }
    return fallback
}

func watch() {
    let pidsFile = option("pids-file", "")
    let timeoutMs = Int64(option("timeout-ms", "600000")) ?? 600000
    let contentTimeoutMs = Int64(option("content-timeout-ms", "120000")) ?? 120000
    let echoTimeoutMs = Int64(option("echo-timeout-ms", "120000")) ?? 120000
    let cols = 96, rows = 54
    let contentFraction = 0.02, echoRegionTop = 0.7
    let typeEveryMs: Int64 = 50
    let evidenceDir = option("evidence-dir", "")
    let stopAfter = option("stop-after", "echo")

    if createImage == nil {
        say("ready", nowMs(), ["error": "this system has no window capture call"]); return
    }
    if !CGPreflightScreenCaptureAccess() {
        say("ready", nowMs(), ["error": "Screen Recording is not allowed for the app that started this run (System Settings > Privacy & Security > Screen & System Audio Recording)"]); return
    }
    say("ready", nowMs())

    var windowId: CGWindowID = 0
    var first: [UInt8]? = nil
    var seenAt: Int64 = 0
    func shot(_ name: String) {
        if evidenceDir.isEmpty || windowId == 0 { return }
        try? FileManager.default.createDirectory(atPath: evidenceDir, withIntermediateDirectories: true)
        if let img = capture(windowId) { savePng(img, evidenceDir + "/\(name)-\(nowMs()).png", maxWidth: 640) }
    }

    // 1. The first window of the tree; the process list is read again on every pass, the tree grows while the product starts.
    let deadline = nowMs() + timeoutMs
    while nowMs() < deadline && windowId == 0 {
        let pids = readPids(pidsFile)
        if !pids.isEmpty, let id = findWindow(pids) {
            let stamp = nowMs()
            if let img = capture(id) {
                first = grid(img, cols, rows)  // the window's first frame, taken at its first sighting
                windowId = id
                seenAt = stamp
            }
        }
        if windowId == 0 { usleep(5_000) }
    }
    if windowId == 0 { say("window", nil); say("content", nil); say("echo", nil); return }
    say("window", seenAt, ["window": NSNumber(value: windowId)])
    shot("window")

    // 2. The first frame that shows something other than the first one. A window that is gone (a splash that closed) and another
    // window of the tree in its place is the product showing something else: that is content, stamped when the new one is first seen.
    let limit = Int(Double(cols * rows) * contentFraction)
    let until = nowMs() + contentTimeoutMs
    var content: Int64? = nil
    var nextShot = nowMs() + 10_000
    while nowMs() < until && content == nil {
        if nowMs() >= nextShot { shot("waiting"); nextShot += 10_000 }
        guard let img = capture(windowId) else {
            let pids = readPids(pidsFile)
            if !pids.isEmpty, let id = findWindow(pids), id != windowId { content = nowMs(); windowId = id }
            usleep(5_000)
            continue
        }
        let g = grid(img, cols, rows)
        guard let reference = first else { first = g; continue }
        if changed(reference, g, mask: nil, fromRow: 0, cols: cols, minDelta: 12) > limit { content = nowMs() }
    }
    say("content", content)
    shot("content")
    if content == nil { say("echo", nil); return }
    if stopAfter == "content" { return }

    // 3. Typing: learn which cells change by themselves (a blinking caret), then type and wait for any other cell of the input region to change.
    if !AXIsProcessTrusted() {
        say("echo", nil, ["error": "Accessibility is not allowed for the app that started this run, so nothing was typed (System Settings > Privacy & Security > Accessibility)"]); return
    }
    let treePids = readPids(pidsFile)
    if !foreground(treePids) {
        say("echo", nil, ["error": "the window could not be brought to the front, so nothing was typed"]); return
    }
    var mask = [Bool](repeating: false, count: cols * rows)
    var rest: [UInt8]? = nil
    if let img = capture(windowId) { rest = grid(img, cols, rows) }
    let learnUntil = nowMs() + 700
    while nowMs() < learnUntil {
        guard let img = capture(windowId), let b = rest else { continue }
        let g = grid(img, cols, rows)
        for i in 0..<mask.count where abs(Int(g[i]) - Int(b[i])) >= 12 { mask[i] = true }
    }
    let fromRow = Int(Double(rows) * echoRegionTop)
    var sent = 0
    var nextKey = nowMs()
    var echo: Int64? = nil
    let echoUntil = nowMs() + echoTimeoutMs
    while nowMs() < echoUntil && echo == nil {
        if nowMs() >= nextKey { typeX(); sent += 1; nextKey += typeEveryMs }
        guard let img = capture(windowId), let b = rest else { continue }
        let g = grid(img, cols, rows)
        if sent > 0 && changed(b, g, mask: mask, fromRow: fromRow, cols: cols, minDelta: 20) > 0 { echo = nowMs() }
    }
    shot("echo")
    say("echo", echo)
}

// MARK: main

let command = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : ""
switch command {
case "list":
    emit(listProcesses(withMemory: CommandLine.arguments.contains("--memory")))
case "mem":
    let pids = CommandLine.arguments.dropFirst(2).compactMap { Int32($0) }
    emit(pids.map { pid -> [String: Any] in
        if let bytes = footprint(pid) { return ["pid": NSNumber(value: pid), "bytes": NSNumber(value: bytes)] }
        return ["pid": NSNumber(value: pid), "bytes": NSNull()]
    })
case "watch":
    watch()
default:
    FileHandle.standardError.write("usage: probe list [--memory] | mem <pid>... | watch --pids-file F [...]\n".data(using: .utf8)!)
    exit(2)
}

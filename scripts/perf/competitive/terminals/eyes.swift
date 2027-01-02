// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// macOS eyes and hands of the terminal comparison (read by eyes.mjs), the twin of eyes.ps1: streams the front window of the given
// program as half-size grey frames and types what it is told. It decides nothing; the rules are in marks.mjs.
// Out: one JSON line per message; a "frame" line with same=false is followed by w*h bytes. Times are epoch ms.
// In: "app <install folder>" | "key <text>" | "enter" | "esc" | "combo <cmd|ctrl|shift+...+key>" | "size <w> <h>" | "front" | "quiet 0|1" | "bye"
// Needs Screen Recording and Accessibility for the app that started the run (the terminal).

import AppKit
import ApplicationServices
import CoreGraphics
import Darwin
import Foundation

func nowMs() -> Int64 { return Int64((Date().timeIntervalSince1970 * 1000.0).rounded()) }

let gate = NSLock()
let out = FileHandle.standardOutput
func say(_ text: String, _ body: Data? = nil) {
    gate.lock()
    var d = (text + "\n").data(using: .utf8)!
    if let b = body { d.append(b) }
    out.write(d)
    gate.unlock()
}

final class Shared {
    private let lock = NSLock()
    private var _app = ""
    private var _quiet = false
    private var _stop = false
    var app: String { get { lock.lock(); defer { lock.unlock() }; return _app } set { lock.lock(); _app = newValue; lock.unlock() } }
    var quiet: Bool { get { lock.lock(); defer { lock.unlock() }; return _quiet } set { lock.lock(); _quiet = newValue; lock.unlock() } }
    private var _pace: UInt32 = 0
    var pace: UInt32 { get { lock.lock(); defer { lock.unlock() }; return _pace } set { lock.lock(); _pace = newValue; lock.unlock() } }
    var stop: Bool { get { lock.lock(); defer { lock.unlock() }; return _stop } set { lock.lock(); _stop = newValue; lock.unlock() } }
}
let shared = Shared()

func windowList() -> [[String: Any]] {
    let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
    return (CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]]) ?? []
}
func number(_ any: Any?) -> Double { return (any as? NSNumber)?.doubleValue ?? 0 }

/// Whether the process runs from the program's folder.
func isMine(_ pid: Int32, _ app: String) -> Bool {
    if app.isEmpty { return false }
    var buf = [CChar](repeating: 0, count: 4096)
    let n = proc_pidpath(pid, &buf, UInt32(buf.count))
    return n > 0 && String(cString: buf).hasPrefix(app)
}

/// The front normal window of the program: its id and owner.
func findWindow(_ app: String) -> (CGWindowID, Int32)? {
    for w in windowList() {
        guard let owner = (w[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value, isMine(owner, app) else { continue }
        if number(w[kCGWindowLayer as String]) != 0 { continue }
        if let alpha = w[kCGWindowAlpha as String], number(alpha) <= 0 { continue }
        guard let bounds = w[kCGWindowBounds as String] as? [String: Any] else { continue }
        if number(bounds["Width"]) < 32 || number(bounds["Height"]) < 32 { continue }
        if let id = (w[kCGWindowNumber as String] as? NSNumber)?.uint32Value { return (id, owner) }
    }
    return nil
}

func frontmostIs(_ app: String) -> Bool {
    if let front = NSWorkspace.shared.frontmostApplication { return isMine(front.processIdentifier, app) }
    return false
}

func bringFront(_ app: String) -> Bool {
    if frontmostIs(app) { return true }
    if let (_, owner) = findWindow(app), let running = NSRunningApplication(processIdentifier: owner) {
        running.activate(options: [.activateAllWindows, .activateIgnoringOtherApps])
    }
    for _ in 0..<20 {
        usleep(20_000)
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.001))
        if frontmostIs(app) { return true }
    }
    return false
}

// CGWindowListCreateImage is deprecated in recent SDKs; it is looked up by name so that the helper still builds on them.
typealias CreateImageFn = @convention(c) (CGRect, UInt32, UInt32, UInt32) -> Unmanaged<CGImage>?
let createImage: CreateImageFn? = {
    guard let handle = dlopen(nil, RTLD_NOW), let sym = dlsym(handle, "CGWindowListCreateImage") else { return nil }
    return unsafeBitCast(sym, to: CreateImageFn.self)
}()

func capture(_ id: CGWindowID) -> CGImage? {
    guard let create = createImage else { return nil }
    let option = CGWindowListOption.optionIncludingWindow.rawValue
    let image = CGWindowImageOption([.boundsIgnoreFraming, .nominalResolution]).rawValue
    guard let img = create(CGRect.null, option, id, image)?.takeRetainedValue() else { return nil }
    return img.width > 32 && img.height > 32 ? img : nil
}

func halfGrey(_ img: CGImage) -> (Int, Int, [UInt8]) {
    let w = img.width / 2, h = img.height / 2
    var buf = [UInt8](repeating: 0, count: w * h)
    let space = CGColorSpaceCreateDeviceGray()
    buf.withUnsafeMutableBytes { raw in
        if let ctx = CGContext(data: raw.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w, space: space, bitmapInfo: CGImageAlphaInfo.none.rawValue) {
            ctx.interpolationQuality = .medium
            ctx.draw(img, in: CGRect(x: 0, y: 0, width: w, height: h))
        }
    }
    return (w, h, buf)
}

let source = CGEventSource(stateID: .hidSystemState)
func press(_ key: CGKeyCode, _ text: UniChar?, _ flags: CGEventFlags = []) {
    for down in [true, false] {
        if let e = CGEvent(keyboardEventSource: source, virtualKey: key, keyDown: down) {
            if var ch = text { e.keyboardSetUnicodeString(stringLength: 1, unicodeString: &ch) }
            e.flags = flags
            e.post(tap: .cghidEventTap)
        }
    }
}
let letters: [String: CGKeyCode] = ["x": 7, "c": 8, "d": 2, "t": 17, "n": 45, "w": 13, "return": 36, "escape": 53]

func setSize(_ path: String, _ w: Double, _ h: Double) -> [Double] {
    guard let (_, owner) = findWindow(path) else { return [] }
    let app = AXUIElementCreateApplication(owner)
    var value: CFTypeRef?
    AXUIElementCopyAttributeValue(app, kAXWindowsAttribute as CFString, &value)
    var win = (value as? [AXUIElement])?.first
    // AgentMux lists no windows here, and names its main window.
    if win == nil { var main: CFTypeRef?; if AXUIElementCopyAttributeValue(app, kAXMainWindowAttribute as CFString, &main) == .success, let m = main { win = (m as! AXUIElement) } }
    guard let win = win else { return [] }
    var at = CGPoint(x: 20, y: 40)
    var size = CGSize(width: w, height: h)
    if let p = AXValueCreate(.cgPoint, &at) { AXUIElementSetAttributeValue(win, kAXPositionAttribute as CFString, p) }
    if let s = AXValueCreate(.cgSize, &size) { AXUIElementSetAttributeValue(win, kAXSizeAttribute as CFString, s) }
    usleep(100_000)
    var got: CFTypeRef?
    AXUIElementCopyAttributeValue(win, kAXSizeAttribute as CFString, &got)
    var real = CGSize.zero
    if let g = got { AXValueGetValue(g as! AXValue, .cgSize, &real) }
    return [Double(real.width), Double(real.height)]
}

func ears() {
    while let line = readLine() {
        let parts = line.split(separator: " ", maxSplits: 1).map(String.init)
        let c = parts.first ?? ""
        let a = parts.count > 1 ? parts[1] : ""
        if c == "app" { shared.app = a }
        else if c == "key" {
            let t = nowMs()
            let units = Array(a.utf16)
            for ch in units {
                if units.count > 1 { usleep(15_000) }
                press(ch == 120 ? 7 : 0, ch)
            }
            say("{\"event\":\"typed\",\"t\":\(t)}")
        }
        else if c == "enter" { let t = nowMs(); press(36, nil); say("{\"event\":\"entered\",\"t\":\(t)}") }
        else if c == "esc" { press(53, nil) }
        else if c == "combo" {
            var flags: CGEventFlags = []
            var key: CGKeyCode = 0
            for p in a.split(separator: "+").map(String.init) {
                if p == "cmd" { flags.insert(.maskCommand) } else if p == "ctrl" { flags.insert(.maskControl) } else if p == "shift" { flags.insert(.maskShift) } else { key = letters[p] ?? 0 }
            }
            press(key, nil, flags)
            say("{\"event\":\"combo\",\"t\":\(nowMs())}")
        }
        else if c == "front" { let ok = bringFront(shared.app); say("{\"event\":\"front\",\"t\":\(nowMs()),\"ok\":\(ok)}") }
        else if c == "size" {
            let n = a.split(separator: " ").compactMap { Double($0) }
            let real = n.count == 2 ? setSize(shared.app, n[0], n[1]) : []
            say("{\"event\":\"sized\",\"t\":\(nowMs()),\"size\":\(real)}")
        }
        else if c == "quiet" { shared.quiet = a == "1" }
        else if c == "pace" { shared.pace = UInt32(a) ?? 0 }
        else if c == "bye" { break }
    }
    shared.stop = true
}

if createImage == nil { say("{\"event\":\"ready\",\"t\":\(nowMs()),\"error\":\"this system has no window capture call\"}"); exit(1) }
if !CGPreflightScreenCaptureAccess() { say("{\"event\":\"ready\",\"t\":\(nowMs()),\"error\":\"Screen Recording is not allowed for the app that started this run\"}"); exit(1) }
if !AXIsProcessTrusted() { say("{\"event\":\"ready\",\"t\":\(nowMs()),\"error\":\"Accessibility is not allowed for the app that started this run\"}"); exit(1) }
let screen = CGDisplayBounds(CGMainDisplayID())
CGWarpMouseCursorPosition(CGPoint(x: screen.maxX - 1, y: screen.midY))  // no tooltip or hover colour in a frame
Thread.detachNewThread { ears() }
say("{\"event\":\"ready\",\"t\":\(nowMs()),\"screen\":[\(Int(screen.width)),\(Int(screen.height))]}")

var last: [UInt8] = []
var lastId: CGWindowID = 0
var lastSent: Int64 = 0
while !shared.stop {
    autoreleasepool {
        if shared.quiet { usleep(50_000); return }
        if shared.pace > 0 { usleep(shared.pace * 1000) }
        let seen = nowMs()
        guard let (id, _) = findWindow(shared.app) else {
            if lastId != 0 { say("{\"event\":\"gone\",\"t\":\(seen)}"); lastId = 0; last = [] }
            usleep(3_000)
            return
        }
        guard let img = capture(id) else { usleep(3_000); return }
        let t = nowMs()
        let (w, h, px) = halfGrey(img)
        let same = id == lastId && px == last
        if same && t - lastSent < 250 { return }
        say("{\"event\":\"frame\",\"t\":\(t),\"seen\":\(seen),\"win\":\(id),\"w\":\(w),\"h\":\(h),\"same\":\(same)}", same ? nil : Data(px))
        last = px
        lastId = id
        lastSent = t
    }
}

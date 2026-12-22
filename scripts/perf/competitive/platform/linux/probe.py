#!/usr/bin/env python3
# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# The Linux driver's eyes and hands, started once before the product is launched so that its own start-up is never counted in a
# marker. It watches the product's first window on an X11 display (a real X session; a Wayland-only session is a separate run),
# takes the window's first frame the moment it is seen, reports the first frame that differs from it, and types the letter x
# until the input region changes. It uses only the standard library and the system's libX11 and libXtst (through ctypes), so a host
# needs nothing installed for it.
#
#   probe.py watch --pids-file F [--timeout-ms N] [--content-timeout-ms N] [--echo-timeout-ms N] [--evidence-dir D] [--stop-after content|echo]
#   probe.py size        prints "<width>x<height>" of the display
#
# `watch` answers with one JSON line per event on standard output: {"event": "ready" | "window" | "content" | "echo", "t": <epoch ms or null>, ...}.
# A window belongs to the product when its _NET_WM_PID is one of the pids in the file (which the driver keeps current); it must be
# mapped and have a client area. With --evidence-dir it saves a small picture of the window at each step. With --stop-after content
# it never types (a memory run must not type into the product). Times are the system clock in epoch milliseconds.
# Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md section 4.1.
import argparse
import ctypes as C
import json
import os
import struct
import sys
import time
import zlib

COLS, ROWS = 96, 54
CONTENT_FRACTION = 0.02
ECHO_REGION_TOP = 0.7
TYPE_EVERY_MS = 50


def now_ms():
    return int(time.time() * 1000)


def say(event, t, **extra):
    o = {"event": event, "t": t}
    o.update(extra)
    sys.stdout.write(json.dumps(o) + "\n")
    sys.stdout.flush()


# ---- Xlib through ctypes -------------------------------------------------------------------------------------------------------

class XWindowAttributes(C.Structure):
    _fields_ = [("x", C.c_int), ("y", C.c_int), ("width", C.c_int), ("height", C.c_int), ("border_width", C.c_int), ("depth", C.c_int),
                ("visual", C.c_void_p), ("root", C.c_ulong), ("klass", C.c_int), ("bit_gravity", C.c_int), ("win_gravity", C.c_int),
                ("backing_store", C.c_int), ("backing_planes", C.c_ulong), ("backing_pixel", C.c_ulong), ("save_under", C.c_int),
                ("colormap", C.c_ulong), ("map_installed", C.c_int), ("map_state", C.c_int), ("all_event_masks", C.c_long),
                ("your_event_mask", C.c_long), ("do_not_propagate_mask", C.c_long), ("override_redirect", C.c_int), ("screen", C.c_void_p)]


class XImage(C.Structure):
    _fields_ = [("width", C.c_int), ("height", C.c_int), ("xoffset", C.c_int), ("format", C.c_int), ("data", C.c_void_p), ("byte_order", C.c_int),
                ("bitmap_unit", C.c_int), ("bitmap_bit_order", C.c_int), ("bitmap_pad", C.c_int), ("depth", C.c_int), ("bytes_per_line", C.c_int),
                ("bits_per_pixel", C.c_int), ("red_mask", C.c_ulong), ("green_mask", C.c_ulong), ("blue_mask", C.c_ulong)]


IS_VIEWABLE = 2
ZPIXMAP = 2
ALL_PLANES = C.c_ulong(~0 & 0xFFFFFFFFFFFFFFFF)
XA_CARDINAL = 6
X11 = None
XTEST = None
DPY = None
ROOT = None
ATOM_PID = None
_error_handler = None


def load_x():
    """Opens the display; returns an error sentence, or None when it is ready."""
    global X11, XTEST, DPY, ROOT, ATOM_PID, _error_handler
    if not os.environ.get("DISPLAY"):
        return "there is no X display (DISPLAY is not set); a Wayland-only session cannot be watched"
    try:
        X11 = C.CDLL("libX11.so.6")
    except OSError as e:
        return "libX11 is not installed: %s" % e
    try:
        XTEST = C.CDLL("libXtst.so.6")
    except OSError:
        XTEST = None
    X11.XOpenDisplay.restype = C.c_void_p
    X11.XOpenDisplay.argtypes = [C.c_char_p]
    X11.XDefaultRootWindow.restype = C.c_ulong
    X11.XDefaultRootWindow.argtypes = [C.c_void_p]
    X11.XInternAtom.restype = C.c_ulong
    X11.XInternAtom.argtypes = [C.c_void_p, C.c_char_p, C.c_int]
    X11.XQueryTree.argtypes = [C.c_void_p, C.c_ulong, C.POINTER(C.c_ulong), C.POINTER(C.c_ulong), C.POINTER(C.POINTER(C.c_ulong)), C.POINTER(C.c_uint)]
    X11.XGetWindowProperty.argtypes = [C.c_void_p, C.c_ulong, C.c_ulong, C.c_long, C.c_long, C.c_int, C.c_ulong, C.POINTER(C.c_ulong), C.POINTER(C.c_int),
                                       C.POINTER(C.c_ulong), C.POINTER(C.c_ulong), C.POINTER(C.c_void_p)]
    X11.XGetWindowAttributes.argtypes = [C.c_void_p, C.c_ulong, C.POINTER(XWindowAttributes)]
    X11.XGetImage.restype = C.POINTER(XImage)
    X11.XGetImage.argtypes = [C.c_void_p, C.c_ulong, C.c_int, C.c_int, C.c_uint, C.c_uint, C.c_ulong, C.c_int]
    X11.XFree.argtypes = [C.c_void_p]
    X11.XSetInputFocus.argtypes = [C.c_void_p, C.c_ulong, C.c_int, C.c_ulong]
    X11.XGetInputFocus.argtypes = [C.c_void_p, C.POINTER(C.c_ulong), C.POINTER(C.c_int)]
    X11.XRaiseWindow.argtypes = [C.c_void_p, C.c_ulong]
    X11.XKeysymToKeycode.restype = C.c_ubyte
    X11.XKeysymToKeycode.argtypes = [C.c_void_p, C.c_ulong]
    X11.XStringToKeysym.restype = C.c_ulong
    X11.XStringToKeysym.argtypes = [C.c_char_p]
    X11.XFlush.argtypes = [C.c_void_p]
    X11.XSync.argtypes = [C.c_void_p, C.c_int]
    # A window that closes between two calls would end the process with the default error handler.
    handler_type = C.CFUNCTYPE(C.c_int, C.c_void_p, C.c_void_p)
    _error_handler = handler_type(lambda d, e: 0)
    X11.XSetErrorHandler(_error_handler)
    DPY = X11.XOpenDisplay(None)
    if not DPY:
        return "the X display %s cannot be opened" % os.environ.get("DISPLAY")
    ROOT = X11.XDefaultRootWindow(DPY)
    ATOM_PID = X11.XInternAtom(DPY, b"_NET_WM_PID", 0)
    return None


def children(win):
    root_r, parent_r, n = C.c_ulong(), C.c_ulong(), C.c_uint()
    kids = C.POINTER(C.c_ulong)()
    if not X11.XQueryTree(DPY, win, C.byref(root_r), C.byref(parent_r), C.byref(kids), C.byref(n)):
        return []
    out = [kids[i] for i in range(n.value)] if kids else []
    if kids:
        X11.XFree(kids)
    return out


def window_pid(win):
    actual_type, fmt, n, after = C.c_ulong(), C.c_int(), C.c_ulong(), C.c_ulong()
    data = C.c_void_p()
    status = X11.XGetWindowProperty(DPY, win, ATOM_PID, 0, 1, 0, XA_CARDINAL, C.byref(actual_type), C.byref(fmt), C.byref(n), C.byref(after), C.byref(data))
    pid = None
    if status == 0 and data.value and n.value >= 1 and fmt.value == 32:
        pid = C.cast(data, C.POINTER(C.c_ulong))[0]
    if data.value:
        X11.XFree(data)
    return pid


def attributes(win):
    a = XWindowAttributes()
    return a if X11.XGetWindowAttributes(DPY, win, C.byref(a)) else None


def find_window(pids):
    """The topmost mapped window of one of `pids` with a client area (the tree's windows, top level or inside a window manager's frame)."""
    stack = list(reversed(children(ROOT)))  # topmost first
    for depth in range(3):
        nxt = []
        for w in stack:
            a = attributes(w)
            if a is None or a.map_state != IS_VIEWABLE:
                continue
            if window_pid(w) in pids and a.width > 0 and a.height > 0:
                return w
            nxt.extend(reversed(children(w)))
        stack = nxt
    return 0


def capture(win):
    """The window's picture as (width, height, bytes_per_line, bits_per_pixel, red_mask, data bytes), or None when the window is gone."""
    a = attributes(win)
    if a is None or a.width <= 0 or a.height <= 0 or a.map_state != IS_VIEWABLE:
        return None
    img = X11.XGetImage(DPY, win, 0, 0, a.width, a.height, ALL_PLANES, ZPIXMAP)
    if not img:
        return None
    x = img.contents
    data_ptr = x.data
    try:
        if x.bits_per_pixel != 32:
            return None
        raw = C.string_at(data_ptr, x.bytes_per_line * x.height)
        return (x.width, x.height, x.bytes_per_line, x.red_mask, raw)
    finally:
        X11.XFree(data_ptr)
        X11.XFree(C.cast(img, C.c_void_p))


_index_cache = {}


def grid(frame):
    """The picture as COLS x ROWS cells of average brightness (every fourth pixel is read, as the other platforms do)."""
    if frame is None:
        return None
    w, h, stride, red_mask, raw = frame
    key = (w, h)
    if key not in _index_cache:
        _index_cache[key] = ([min(COLS - 1, x * COLS // w) for x in range(w)], [min(ROWS - 1, y * ROWS // h) for y in range(h)])
    xcell, ycell = _index_cache[key]
    sums = [0] * (COLS * ROWS)
    counts = [0] * (COLS * ROWS)
    # In a little-endian 32-bit pixel with the usual 0xff0000 red mask the bytes are blue, green, red, padding.
    r_off, g_off, b_off = (2, 1, 0) if red_mask == 0xFF0000 else (0, 1, 2)
    for y in range(0, h, 4):
        base = y * stride
        row = ycell[y] * COLS
        for x in range(0, w, 4):
            o = base + x * 4
            cell = row + xcell[x]
            sums[cell] += (raw[o + b_off] * 29 + raw[o + g_off] * 150 + raw[o + r_off] * 77) >> 8
            counts[cell] += 1
    return [0 if c == 0 else s // c for s, c in zip(sums, counts)]


def changed(a, b, mask, from_row, min_delta):
    if a is None or b is None or len(a) != len(b):
        return 0
    n = 0
    for i in range(from_row * COLS, len(a)):
        if mask is not None and mask[i]:
            continue
        if abs(a[i] - b[i]) >= min_delta:
            n += 1
    return n


def save_png(frame, path, max_width=640):
    w, h, stride, red_mask, raw = frame
    tw = min(w, max_width)
    th = max(1, h * tw // w)
    r_off, g_off, b_off = (2, 1, 0) if red_mask == 0xFF0000 else (0, 1, 2)
    out = bytearray()
    for ty in range(th):
        y = min(h - 1, ty * h // th)
        out.append(0)
        base = y * stride
        for tx in range(tw):
            o = base + min(w - 1, tx * w // tw) * 4
            out += bytes((raw[o + r_off], raw[o + g_off], raw[o + b_off]))

    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body) & 0xFFFFFFFF)

    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", tw, th, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(bytes(out), 6)) + chunk(b"IEND", b"")
    with open(path, "wb") as f:
        f.write(png)


def read_pids(path):
    try:
        with open(path) as f:
            return {int(line) for line in f.read().split() if line.strip().isdigit()}
    except OSError:
        return set()


def type_x():
    keycode = X11.XKeysymToKeycode(DPY, X11.XStringToKeysym(b"x"))
    XTEST.XTestFakeKeyEvent(DPY, keycode, 1, 0)
    XTEST.XTestFakeKeyEvent(DPY, keycode, 0, 0)
    X11.XFlush(DPY)


def foreground(win):
    """Gives the window the keyboard focus and says whether it has it (the window itself or a window inside it)."""
    def has():
        focus, revert = C.c_ulong(), C.c_int()
        X11.XGetInputFocus(DPY, C.byref(focus), C.byref(revert))
        w = focus.value
        for _ in range(8):
            if w == win:
                return True
            root_r, parent_r, n = C.c_ulong(), C.c_ulong(), C.c_uint()
            kids = C.POINTER(C.c_ulong)()
            if not X11.XQueryTree(DPY, w, C.byref(root_r), C.byref(parent_r), C.byref(kids), C.byref(n)):
                return False
            if kids:
                X11.XFree(kids)
            if parent_r.value in (0, w):
                return False
            w = parent_r.value
        return False
    if has():
        return True
    X11.XRaiseWindow(DPY, win)
    X11.XSetInputFocus(DPY, win, 2, 0)  # RevertToParent, CurrentTime
    X11.XSync(DPY, 0)
    for _ in range(10):
        time.sleep(0.05)
        if has():
            return True
    return False


# ---- the watch -----------------------------------------------------------------------------------------------------------------

def watch(args):
    problem = load_x()
    if problem:
        say("ready", now_ms(), error=problem)
        return
    if not args.stop_after == "content" and XTEST is None:
        say("ready", now_ms(), error="libXtst is not installed, so nothing could be typed")
        return
    say("ready", now_ms())
    state = {"win": 0}

    def shot(name):
        if not args.evidence_dir or not state["win"]:
            return
        try:
            os.makedirs(args.evidence_dir, exist_ok=True)
            frame = capture(state["win"])
            if frame:
                save_png(frame, os.path.join(args.evidence_dir, "%s-%d.png" % (name, now_ms())))
        except Exception:
            pass

    # 1. The first window of the tree. The process list is read again on every pass: the tree grows while the product starts.
    deadline = now_ms() + args.timeout_ms
    first = None
    seen_at = 0
    while now_ms() < deadline and not state["win"]:
        pids = read_pids(args.pids_file)
        if pids:
            w = find_window(pids)
            if w:
                stamp = now_ms()
                g = grid(capture(w))  # the window's first frame, taken at its first sighting
                if g is not None:
                    first, state["win"], seen_at = g, w, stamp
        if not state["win"]:
            time.sleep(0.005)
    if not state["win"]:
        say("window", None)
        say("content", None)
        say("echo", None)
        return
    say("window", seen_at, window=state["win"])
    shot("window")

    # 2. The first frame that shows something other than the first one. A window that is gone (a splash that closed) and another
    # window of the tree in its place is the product showing something else: that is content, stamped when the new one is first seen.
    limit = int(COLS * ROWS * CONTENT_FRACTION)
    until = now_ms() + args.content_timeout_ms
    content = None
    next_shot = now_ms() + 10000
    while now_ms() < until and content is None:
        if now_ms() >= next_shot:
            shot("waiting")
            next_shot += 10000
        g = grid(capture(state["win"]))
        if g is None:
            pids = read_pids(args.pids_file)
            w = find_window(pids) if pids else 0
            if w and w != state["win"]:
                content = now_ms()
                state["win"] = w
            else:
                time.sleep(0.005)
            continue
        if first is None:
            first = g
            continue
        if changed(first, g, None, 0, 12) > limit:
            content = now_ms()
    say("content", content)
    shot("content")
    if content is None:
        say("echo", None)
        return
    if args.stop_after == "content":
        return

    # 3. Typing: learn which cells change by themselves (a blinking caret), then type and wait for any other cell of the input region to change.
    if not foreground(state["win"]):
        say("echo", None, error="the window could not be given the keyboard focus, so nothing was typed")
        return
    base = grid(capture(state["win"]))
    mask = [False] * (COLS * ROWS)
    learn = now_ms() + 700
    while now_ms() < learn:
        g = grid(capture(state["win"]))
        if g is None or base is None:
            continue
        for i in range(len(mask)):
            if abs(g[i] - base[i]) >= 12:
                mask[i] = True
    from_row = int(ROWS * ECHO_REGION_TOP)
    sent = 0
    next_key = now_ms()
    echo = None
    until = now_ms() + args.echo_timeout_ms
    while now_ms() < until and echo is None:
        if now_ms() >= next_key:
            type_x()
            sent += 1
            next_key += TYPE_EVERY_MS
        g = grid(capture(state["win"]))
        if sent > 0 and changed(base, g, mask, from_row, 20) > 0:
            echo = now_ms()
    shot("echo")
    say("echo", echo)


def main():
    p = argparse.ArgumentParser()
    sub = p.add_subparsers(dest="command", required=True)
    w = sub.add_parser("watch")
    w.add_argument("--pids-file", required=True)
    w.add_argument("--timeout-ms", type=int, default=600000)
    w.add_argument("--content-timeout-ms", type=int, default=120000)
    w.add_argument("--echo-timeout-ms", type=int, default=120000)
    w.add_argument("--evidence-dir", default="")
    w.add_argument("--stop-after", choices=["content", "echo"], default="echo")
    sub.add_parser("size")
    args = p.parse_args()
    if args.command == "size":
        problem = load_x()
        if problem:
            sys.stderr.write(problem + "\n")
            sys.exit(1)
        a = attributes(ROOT)
        print("%dx%d" % (a.width, a.height))
        return
    watch(args)


if __name__ == "__main__":
    main()

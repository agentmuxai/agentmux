// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Native macOS startup splash, owned by the **launcher** — the macOS analogue
//! of the Win32 `splash.rs`, matching its look and effects:
//!
//! * a solid **dark backdrop** (RGB 26,26,31) with the logo centered on
//!   it (Win32 paints an opaque dark DIB; here a layer-backed `NSView`);
//! * the four-block mark **flips** (each block turns on its own axis, drawn in software by `logo_flip.rs`
//!   and handed to the image view every frame; it rests whole under Reduce Motion — the backdrop stays solid);
//! * on first host frame the whole splash **fades out** (~160 ms) then leaves.
//!
//! Why the launcher and not the host: the launcher is a tiny binary up in
//! milliseconds, whereas `agentmux-cef` *is* the multi-second CEF load. This is
//! the only place a splash can paint *before* CEF initializes. The launcher
//! shows it in its own process (no AppKit/CEF runloop conflict); the host owns
//! its own runloop in the child process.
//!
//! Raw Objective-C runtime FFI (same approach as `crates/cef/src/main.rs`) so
//! the launcher pulls in no heavy new deps — each frame of the mark is a CoreGraphics bitmap.
//!
//! Dismiss protocol: `show()` sets `AGENTMUX_SPLASH_READY_FILE`; the host
//! inherits it and `write`s the file the moment CEF paints its first frame (see
//! `crates/cef/src/client/mod.rs`). `run_until_dismissed()` pumps a
//! CoreFoundation runloop on the main thread, animating the mark and polling
//! for that file (with a safety timeout), then fades out and orders the window
//! away — and keeps the runloop turning afterward so the removal actually
//! flushes (the supervisor thread owns process lifetime).

#![cfg(target_os = "macos")]

use std::os::raw::c_char;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::splash_core::{
    format_ms, format_running, hold_duration, reconcile, tally_label, trunc, visible_rows,
    DetailLayout, RowKind, StageEntry, StageTimeline,
};
use crate::startup_events::{StartupEvent, StartupStatus};

/// Pixels across the mark's bitmap: twice its size on screen, so it is sharp on a Retina display.
const MARK_IMG_PX: usize = 300;
/// The least time between two frames of the mark (~30 fps).
const MARK_FRAME_GAP: Duration = Duration::from_millis(33);

const BRAIN_PX: f64 = 150.0; // displayed brain size
const PAD_PX: f64 = 35.0; // backdrop padding around the brain
const SPLASH_PX: f64 = BRAIN_PX + PAD_PX * 2.0; // 220×220 brain-region square
const CORNER_RADIUS: f64 = 16.0;

// Footer (identity strip near the bottom) — native NSTextField labels showing
// user@host / v<version> (+ dev label). SPEC_SPLASH_USERINFO_AND_DISABLE.
const FOOTER_LINE_H: f64 = 18.0;
const FOOTER_PAD: f64 = 10.0;
const FOOTER_BAND_H: f64 = FOOTER_PAD * 2.0 + FOOTER_LINE_H * 2.0; // 56
/// Full card: width = brain region; height = brain region + footer band.
const SPLASH_W: f64 = SPLASH_PX;
/// Brain region + stage-telemetry panel + footer. STAGE_AREA_H is defined
/// further below (stage-telemetry panel constants) — const items can
/// reference later ones in the same module, so declaration order here
/// doesn't matter.
const SPLASH_H: f64 = SPLASH_PX + STAGE_AREA_H + FOOTER_BAND_H;
// Muted footer text color #8A8A93.
const FOOTER_R: f64 = 0x8A as f64 / 255.0;
const FOOTER_G: f64 = 0x8A as f64 / 255.0;
const FOOTER_B: f64 = 0x93 as f64 / 255.0;

// Backdrop color — matches the Win32 splash's BG (R=0x1A, G=0x1A, B=0x1F).
const BG_R: f64 = 26.0 / 255.0;
const BG_G: f64 = 26.0 / 255.0;
const BG_B: f64 = 31.0 / 255.0;

// Darkened window-edge border — SPEC_SPLASH_SCREEN_BORDER_2026_08_25.md.
// Roughly half BG's RGB values, a straightforward "darker than the
// backdrop" reading; not yet confirmed against a real display.
const BORDER_R: f64 = 13.0 / 255.0;
const BORDER_G: f64 = 13.0 / 255.0;
const BORDER_B: f64 = 16.0 / 255.0;
const BORDER_WIDTH: f64 = 2.0;

/// Safety net: if the host never signals (crash before first paint), tear the
/// splash down anyway so it can't get stuck on screen.
const DISMISS_TIMEOUT: Duration = Duration::from_secs(10);
const FADE_OUT: f64 = 0.16; // seconds

// ── Startup-stage telemetry panel ───────────────────────────────────────────
// Renders StartupEvent stage/sub-item timing live, between the brain and the
// footer — the macOS counterpart of splash.rs's (Windows) software-blitted
// panel and splash_linux's StageList. The row model, event application
// (with same-tick count-up deferral), frozen-row finalization, duration
// formatting, and total/other reconciliation now live in `splash_core`,
// shared with both siblings — see that module's doc comment for why this
// consolidation (flagged as a follow-up since
// SPEC_MACOS_LAUNCH_SPEED_AND_SPLASH_TELEMETRY_2026_07_02.md §B.4.3, and
// still not done as of
// docs/reports/REPORT_SPLASH_SCREEN_ARCHITECTURE_RETHINK_2026_09_14.md's
// audit) happened now. Only the NSTextField layout below (native retained-
// mode rows, label-width/indent constants) stays macOS-specific.
//
// Uses native NSTextField rows (retained-mode) instead of a software glyph
// blitter — matches the existing footer's implementation, and setStringValue:
// is a simpler live-update primitive than Windows' manual DIB compositing.
const MAX_STAGE_ROWS: usize = 12;
const STAGE_ROW_H: f64 = 16.0;
const STAGE_PAD_TOP: f64 = 8.0;
const STAGE_PAD_BOTTOM: f64 = 6.0;
const STAGE_MARGIN_L: f64 = 14.0;
const STAGE_MARGIN_R: f64 = 10.0;
const STAGE_AREA_H: f64 = STAGE_PAD_TOP + MAX_STAGE_ROWS as f64 * STAGE_ROW_H + STAGE_PAD_BOTTOM;
/// Split point between the name column and the right-aligned time column,
/// as a fraction of SPLASH_W.
const STAGE_NAME_FRAC: f64 = 0.60;
const STAGE_LABEL_MAX_CHARS: usize = crate::splash_core::STAGE_LABEL_MAX_CHARS;
const SUB_LABEL_MAX_CHARS: usize = 13;
const STAGE_INDENT: f64 = 14.0;
/// A finished row's end detail runs the card's width (the time column is empty
/// on its row), in the 11 pt fixed-pitch stage font: about 6.6 pt a character,
/// so 27 fit between the margins and the indent. At most two lines.
const DETAIL_LAYOUT: DetailLayout = DetailLayout { width: 27, max_lines: 2 };

// Colors — same values as splash.rs (Windows) for visual consistency.
const STAGE_R: f64 = 0xC0 as f64 / 255.0;
const STAGE_G: f64 = 0xC0 as f64 / 255.0;
const STAGE_B: f64 = 0xCC as f64 / 255.0;
const TIME_DONE_R: f64 = 0x60 as f64 / 255.0;
const TIME_DONE_G: f64 = 0xCC as f64 / 255.0;
const TIME_DONE_B: f64 = 0x80 as f64 / 255.0;
const TIME_RUN_R: f64 = 0x70 as f64 / 255.0;
const TIME_RUN_G: f64 = 0x90 as f64 / 255.0;
const TIME_RUN_B: f64 = 0xFF as f64 / 255.0;
const SUB_R: f64 = 0x7A as f64 / 255.0;
const SUB_G: f64 = 0x7A as f64 / 255.0;
const SUB_B: f64 = 0x82 as f64 / 255.0;
const STATUS_OK_R: f64 = 0x44 as f64 / 255.0;
const STATUS_OK_G: f64 = 0xBB as f64 / 255.0;
const STATUS_OK_B: f64 = 0x44 as f64 / 255.0;
const STATUS_WARN_R: f64 = 0xCC as f64 / 255.0;
const STATUS_WARN_G: f64 = 0xAA as f64 / 255.0;
const STATUS_WARN_B: f64 = 0x33 as f64 / 255.0;
const STATUS_ERR_R: f64 = 0xCC as f64 / 255.0;
const STATUS_ERR_G: f64 = 0x44 as f64 / 255.0;
const STATUS_ERR_B: f64 = 0x44 as f64 / 255.0;

/// Where a row's right-aligned time sits, as x and width: the time column, or the whole row for a row with no label
/// ("other: …", "total: …"), whose text the column is too narrow for. The right edge is the same either way.
fn time_span(label: &str) -> (f64, f64) {
    let x = if label.is_empty() { STAGE_MARGIN_L } else { SPLASH_W * STAGE_NAME_FRAC };
    (x, SPLASH_W - STAGE_MARGIN_R - x)
}

/// One flattened display row: (indent, label, time_text, label_color,
/// time_color) — computed fresh each tick from the current
/// `[StageEntry]` (shared model, `splash_core`).
struct FlatRow {
    indented: bool,
    label: String,
    time_text: String,
    label_color: (f64, f64, f64),
    time_color: (f64, f64, f64),
}

/// One line of why the row above warned or failed, in that row's colour, on a
/// line of its own: the label field spans the row, the time is empty.
fn detail_row(text: String, status: StartupStatus) -> FlatRow {
    let color = match status {
        StartupStatus::Ok => (SUB_R, SUB_G, SUB_B),
        StartupStatus::Warn => (STATUS_WARN_R, STATUS_WARN_G, STATUS_WARN_B),
        StartupStatus::Error => (STATUS_ERR_R, STATUS_ERR_G, STATUS_ERR_B),
    };
    FlatRow { indented: true, label: text, time_text: String::new(), label_color: color, time_color: color }
}

fn flatten_rows(stages: &[StageEntry], total_ms: Option<u64>) -> Vec<FlatRow> {
    let mut out = Vec::new();
    // Reserve the trailing "other"/"total" rows up front, so an overfull
    // panel drops the OLDEST timeline row instead of silently losing the
    // summary — which is what appending them if-there-is-room used to do.
    let reserved = if total_ms.is_some() { 2 } else { 0 };
    let budget = MAX_STAGE_ROWS.saturating_sub(reserved);
    // Row selection (detail vs. tally, and which rows survive an overflow)
    // is shared with the Windows and Linux renderers; this file owns only
    // the NSTextField-shaped formatting.
    for entry in visible_rows(stages, budget, Some(DETAIL_LAYOUT)) {
        match entry.kind {
            RowKind::Stage(stage) => {
                // Colored by status, not unconditionally "done" green — a
                // `finalize_running`-produced Warn/interrupted outcome (no
                // matching End ever arrived) must not render
                // indistinguishably from a real success (codex P2 on PR #3222).
                let (time_text, time_color) = match &stage.done {
                    Some((ms, status, _detail)) => {
                        let color = match status {
                            StartupStatus::Ok => (TIME_DONE_R, TIME_DONE_G, TIME_DONE_B),
                            StartupStatus::Warn => (STATUS_WARN_R, STATUS_WARN_G, STATUS_WARN_B),
                            StartupStatus::Error => (STATUS_ERR_R, STATUS_ERR_G, STATUS_ERR_B),
                        };
                        (format_ms(*ms), color)
                    }
                    None => (format_running(stage.started_at), (TIME_RUN_R, TIME_RUN_G, TIME_RUN_B)),
                };
                out.push(FlatRow {
                    indented: false,
                    label: trunc(stage.label, STAGE_LABEL_MAX_CHARS),
                    time_text,
                    label_color: (STAGE_R, STAGE_G, STAGE_B),
                    time_color,
                });
            }
            // Collapsed older sub-items. Empty time column: the per-item
            // durations are exactly what this row stands in for.
            RowKind::SubTally { done, total } => {
                out.push(FlatRow {
                    indented: true,
                    label: trunc(&tally_label(done, total), SUB_LABEL_MAX_CHARS),
                    time_text: String::new(),
                    label_color: (SUB_R, SUB_G, SUB_B),
                    time_color: (SUB_R, SUB_G, SUB_B),
                });
            }
            RowKind::Detail { text, status, .. } => out.push(detail_row(text, status)),
            RowKind::Sub(sub) => {
                // NSTextField is one color per field — combine the status glyph
                // into the time text and color the whole thing by status once
                // done (Windows shows the glyph as a separately-colored swatch
                // next to a SUB_COLOR time; that needs a 3rd field per row,
                // which isn't worth the extra layout complexity here).
                let (time_text, time_color) = match &sub.done {
                    Some((ms, status, _detail)) => {
                        let glyph = match status {
                            StartupStatus::Ok => "+",
                            StartupStatus::Warn => "!",
                            StartupStatus::Error => "X",
                        };
                        let color = match status {
                            StartupStatus::Ok => (STATUS_OK_R, STATUS_OK_G, STATUS_OK_B),
                            StartupStatus::Warn => (STATUS_WARN_R, STATUS_WARN_G, STATUS_WARN_B),
                            StartupStatus::Error => (STATUS_ERR_R, STATUS_ERR_G, STATUS_ERR_B),
                        };
                        (format!("{} {}", format_ms(*ms), glyph), color)
                    }
                    None => (format_running(sub.started_at), (TIME_RUN_R, TIME_RUN_G, TIME_RUN_B)),
                };
                out.push(FlatRow {
                    indented: true,
                    label: trunc(&sub.label, SUB_LABEL_MAX_CHARS),
                    time_text,
                    label_color: (SUB_R, SUB_G, SUB_B),
                    time_color,
                });
            }
        }
    }
    if let Some(ms) = total_ms {
        // "other" / "total" — reconciled identically on every platform now
        // via `splash_core::reconcile`; see its doc comment for why `other`
        // is real, uncovered time and not a bug.
        let (_accounted, other_ms) = reconcile(stages, ms);
        // "total" is the existing, higher-priority row: only add "other"
        // when there's room for both, so a nearly-full panel still shows the
        // total rather than silently dropping it for the new row.
        if out.len() + 2 <= MAX_STAGE_ROWS {
            out.push(FlatRow {
                indented: false,
                label: String::new(),
                time_text: format!("other: {}", format_ms(other_ms)),
                label_color: (SUB_R, SUB_G, SUB_B),
                time_color: (SUB_R, SUB_G, SUB_B),
            });
        }
        if out.len() < MAX_STAGE_ROWS {
            out.push(FlatRow {
                indented: false,
                label: String::new(),
                time_text: format!("total: {}", format_ms(ms)),
                label_color: (SUB_R, SUB_G, SUB_B),
                time_color: (SUB_R, SUB_G, SUB_B),
            });
        }
    }
    out
}

#[allow(non_camel_case_types)]
type id = *mut std::ffi::c_void;
type Class = *const std::ffi::c_void;
type SEL = *const std::ffi::c_void;

const NIL: id = std::ptr::null_mut();

#[repr(C)]
#[derive(Clone, Copy)]
struct CGPoint {
    x: f64,
    y: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct CGSize {
    width: f64,
    height: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

type CFStringRef = *const std::ffi::c_void;

#[link(name = "AppKit", kind = "framework")]
#[link(name = "Foundation", kind = "framework")]
#[link(name = "CoreFoundation", kind = "framework")]
#[link(name = "QuartzCore", kind = "framework")]
#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> Class;
    fn sel_registerName(name: *const c_char) -> SEL;
    fn objc_msgSend();
    static kCFRunLoopDefaultMode: CFStringRef;
    fn CFRunLoopRunInMode(mode: CFStringRef, seconds: f64, return_after_source_handled: u8) -> i32;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> *mut std::ffi::c_void;
    fn CGBitmapContextCreate(data: *mut std::ffi::c_void, width: usize, height: usize, bits_per_component: usize, bytes_per_row: usize, space: *mut std::ffi::c_void, bitmap_info: u32) -> *mut std::ffi::c_void;
    fn CGBitmapContextCreateImage(context: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn CGContextRelease(context: *mut std::ffi::c_void);
    fn CGColorSpaceRelease(space: *mut std::ffi::c_void);
    fn CGImageRelease(image: *mut std::ffi::c_void);
}

#[inline]
unsafe fn class(name: &[u8]) -> id {
    // Cast Class (*const) to id (*mut) so it can be a `send` receiver — both
    // are just pointers to ObjC objects as far as objc_msgSend is concerned.
    objc_getClass(name.as_ptr() as *const c_char) as id
}
#[inline]
unsafe fn sel(name: &[u8]) -> SEL {
    sel_registerName(name.as_ptr() as *const c_char)
}

#[inline]
unsafe fn send(recv: id, s: SEL) -> id {
    let f: extern "C" fn(id, SEL) -> id = std::mem::transmute(objc_msgSend as *const ());
    f(recv, s)
}
#[inline]
unsafe fn send_void(recv: id, s: SEL) {
    let f: extern "C" fn(id, SEL) = std::mem::transmute(objc_msgSend as *const ());
    f(recv, s)
}
#[inline]
unsafe fn send_id(recv: id, s: SEL, a: id) -> id {
    let f: extern "C" fn(id, SEL, id) -> id = std::mem::transmute(objc_msgSend as *const ());
    f(recv, s, a)
}
#[inline]
unsafe fn send_void_id(recv: id, s: SEL, a: id) {
    let f: extern "C" fn(id, SEL, id) = std::mem::transmute(objc_msgSend as *const ());
    f(recv, s, a)
}
#[inline]
unsafe fn send_void_bool(recv: id, s: SEL, a: u8) {
    let f: extern "C" fn(id, SEL, u8) = std::mem::transmute(objc_msgSend as *const ());
    f(recv, s, a)
}
#[inline]
unsafe fn send_void_i64(recv: id, s: SEL, a: i64) {
    let f: extern "C" fn(id, SEL, i64) = std::mem::transmute(objc_msgSend as *const ());
    f(recv, s, a)
}
#[inline]
unsafe fn send_void_f64(recv: id, s: SEL, a: f64) {
    let f: extern "C" fn(id, SEL, f64) = std::mem::transmute(objc_msgSend as *const ());
    f(recv, s, a)
}
#[inline]
unsafe fn send_id_f64(recv: id, s: SEL, a: f64) -> id {
    let f: extern "C" fn(id, SEL, f64) -> id = std::mem::transmute(objc_msgSend as *const ());
    f(recv, s, a)
}
#[inline]
unsafe fn send_void_rect(recv: id, s: SEL, a: CGRect) {
    let f: extern "C" fn(id, SEL, CGRect) = std::mem::transmute(objc_msgSend as *const ());
    f(recv, s, a)
}
/// `[NSString stringWithUTF8String:]` — copies, so the temporary CString is fine.
unsafe fn nsstring(s: &str) -> id {
    let cstr = std::ffi::CString::new(s).unwrap_or_default();
    let f: extern "C" fn(id, SEL, *const c_char) -> id =
        std::mem::transmute(objc_msgSend as *const ());
    f(
        class(b"NSString\0"),
        sel(b"stringWithUTF8String:\0"),
        cstr.as_ptr(),
    )
}

/// `[NSColor colorWithSRGBRed:green:blue:alpha:1.0]` — autoreleased, so
/// callers outside build_window()'s explicit pool must run inside their own
/// (see update_stage_fields).
unsafe fn color(r: f64, g: f64, b: f64) -> id {
    let f: extern "C" fn(id, SEL, f64, f64, f64, f64) -> id =
        std::mem::transmute(objc_msgSend as *const ());
    f(
        class(b"NSColor\0"),
        sel(b"colorWithSRGBRed:green:blue:alpha:\0"),
        r,
        g,
        b,
        1.0,
    )
}

// -----------------------------------------------------------------------------
// Reopen handler (Finder double-click / `open` without -n of a RUNNING instance).
//
// On macOS the launcher is `CFBundleExecutable`, so LaunchServices delivers the
// reopen Apple Event to THIS process (the host — a child ASN that owns the Dock
// tile — only receives the Dock-click reopen; see
// docs/specs/SPEC_MACOS_REOPEN_NEW_WINDOW_2026_06_22.md). The launcher can't open
// a CEF window itself, so it forwards `open_new_window` to the running host over
// the single-instance socket this instance already bound. Without this handler
// the reopen is unhandled and macOS shows "AgentMux is not responding".
// -----------------------------------------------------------------------------

/// `(data_dir, dir_hash)` of THIS instance's bound single-instance socket,
/// published by the supervisor (`run_unix`) the moment it wins the bind. The
/// reopen handler forwards to exactly this socket and never recomputes it — so a
/// leaked `AGENTMUX_CHANNEL` or `AGENTMUX_IPC_VERSION_OVERRIDE` can't misroute the
/// forward to the wrong (channel, version) instance.
static REOPEN_TARGET: OnceLock<(PathBuf, String)> = OnceLock::new();

/// Publish this launcher's bound-socket identity to the reopen handler. Called
/// once from the supervisor thread after `bind_socket_with_recovery` wins the
/// socket; no-op if already set.
pub fn set_reopen_target(data_dir: PathBuf, dir_hash: String) {
    let _ = REOPEN_TARGET.set((data_dir, dir_hash));
}

/// `-(BOOL)applicationShouldHandleReopen:(NSApplication*)sender
/// hasVisibleWindows:(BOOL)flag` — type encoding `c@:@c` (BOOL = signed char).
/// Always opens a NEW window (forward `open_new_window`), regardless of
/// `hasVisibleWindows`. Returns NO so AppKit doesn't also run its default reopen.
unsafe extern "C" fn should_handle_reopen(
    _self: id,
    _cmd: SEL,
    _app: id,
    _has_visible_windows: u8,
) -> u8 {
    match REOPEN_TARGET.get() {
        Some((data_dir, dir_hash)) => {
            crate::log("reopen-hook:fired proc=launcher — forwarding open_new_window");
            crate::second_instance::forward_open_new_window_or_log(data_dir, dir_hash);
        }
        // Reopen fired before the socket was bound (host still starting): the
        // first window is already on its way, so do nothing (SPEC §6.4).
        None => crate::log("reopen-hook:fired proc=launcher — ignored (socket not bound yet)"),
    }
    0 // NO — handled
}

/// `-(NSApplicationTerminateReply)applicationShouldTerminate:(NSApplication*)sender`
/// — type encoding `Q@:@`. AppKit asks this on every Quit Apple Event sent to this process (logout, restart,
/// System Settings' "Quit & Reopen" after a permission grant; the Dock's Quit goes to the host, which owns the tile).
/// Without it AppKit `exit()`ed the launcher on the spot, skipping the
/// supervisor's teardown of the host and srv. Hand the quit to that teardown
/// instead: SIGTERM ourselves (the supervisor's signal arm stops the host,
/// quiesces srv and exits the process) and reply `NSTerminateLater`, so AppKit
/// doesn't exit first. If the supervisor hasn't installed its handlers yet
/// (very early in startup), SIGTERM's default action ends the process as
/// before, and srv exits on its own when its parent is gone.
///
/// When the quit would lose unsaved work or stop working agents, the person is asked first, as for the menu bar
/// icon's Quit: "keep running" answers AppKit no, which cancels a logout or restart, as does having no
/// way to ask while files are unsaved.
unsafe extern "C" fn should_terminate(_self: id, _cmd: SEL, _app: id) -> usize {
    if let Some((endpoint, question)) = crate::quit_ask::system_question() {
        crate::log("quit-hook: AppKit asked to terminate; asking first");
        let unasked = question.clone();
        let asking = std::thread::Builder::new().name("agentmux-quit-ask".into()).spawn(move || {
            if crate::quit_ask::system_answer(&endpoint, &question) {
                quit_by_sigterm();
            } else {
                unsafe { refuse_terminate() };
            }
        });
        if asking.is_ok() {
            return 2; // NSTerminateLater
        }
        if !crate::quit_ask::system_unasked(&unasked) {
            return 0; // NSTerminateCancel
        }
    }
    quit_by_sigterm();
    2 // NSTerminateLater
}

fn quit_by_sigterm() {
    crate::log("quit-hook: AppKit asked to terminate; handing off to the supervisor's SIGTERM teardown");
    unsafe { libc::kill(libc::getpid(), libc::SIGTERM) };
}

/// Answers a waiting `terminate:` with no, from any thread.
unsafe fn refuse_terminate() {
    let app = send(class(b"NSApplication\0"), sel(b"sharedApplication\0"));
    let perform: extern "C" fn(id, SEL, SEL, id, u8) = std::mem::transmute(objc_msgSend as *const ());
    // The argument is a BOOL: nil reads as NO.
    let on_main = sel(b"performSelectorOnMainThread:withObject:waitUntilDone:\0");
    perform(app, on_main, sel(b"replyToApplicationShouldTerminate:\0"), std::ptr::null_mut(), 0);
}

/// `-(void)application:(NSApplication*)sender openURLs:(NSArray<NSURL*>*)urls` — type encoding `v@:@@`. macOS hands
/// an `agentmux://` link (the bundle's `CFBundleURLTypes`) to this process this way, never as an argument, the link
/// that started AgentMux too (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md R18). Kept for the first host
/// when none has started yet (`launch_link::from_os`), else forwarded to the running host as `open_link`.
unsafe extern "C" fn open_urls(_self: id, _cmd: SEL, _app: id, urls: id) {
    let count: extern "C" fn(id, SEL) -> usize = std::mem::transmute(objc_msgSend as *const ());
    let at: extern "C" fn(id, SEL, usize) -> id = std::mem::transmute(objc_msgSend as *const ());
    let utf8: extern "C" fn(id, SEL) -> *const c_char = std::mem::transmute(objc_msgSend as *const ());
    if urls.is_null() {
        return;
    }
    for i in 0..count(urls, sel(b"count\0")) {
        let text = send(at(urls, sel(b"objectAtIndex:\0"), i), sel(b"absoluteString\0"));
        let raw = if text.is_null() { std::ptr::null() } else { utf8(text, sel(b"UTF8String\0")) };
        if raw.is_null() {
            continue;
        }
        let link = std::ffi::CStr::from_ptr(raw).to_string_lossy().into_owned();
        if !crate::launch_link::is_link(link.trim()) {
            crate::log("open-urls: not an agentmux:// link (or too long), left");
            continue;
        }
        match crate::launch_link::from_os(&link) {
            Some(link) => forward_link(link),
            // The link itself is never logged: it can name a private place.
            None => crate::log("open-urls: a link from another program, kept for the first host"),
        }
    }
}

/// How long a forwarded link waits for the host to answer (it may still be starting).
const LINK_FORWARD_WAIT: Duration = Duration::from_secs(30);

/// Forwards `link` to this instance's host (`open_link`) off the main thread, retrying while the host starts.
fn forward_link(link: String) {
    std::thread::spawn(move || {
        let until = Instant::now() + LINK_FORWARD_WAIT;
        loop {
            let sent = REOPEN_TARGET.get().map(|(data_dir, dir_hash)| {
                crate::second_instance::forward_host_cmd_with_args(data_dir, dir_hash, "open_link", serde_json::json!({ "link": link }))
            });
            match sent {
                Some(Ok(_)) => return crate::log("open-urls: a link from another program, forwarded to the host"),
                // The host has it and may still act on it: a second copy would open the link twice.
                Some(Err(crate::second_instance::ForwardError::Unanswered(_))) => {
                    return crate::log("open-urls: a link from another program, sent to a host that did not answer");
                }
                _ => {}
            }
            if Instant::now() >= until {
                return crate::log("open-urls: a link from another program, not forwarded: the host did not answer");
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}

/// Adds `application:openURLs:` to the launcher's delegate (or replaces the delegate's own), then sets the delegate
/// again: AppKit reads which methods a delegate has when it is set.
unsafe fn install_open_urls(app: id) {
    extern "C" {
        fn class_addMethod(cls: Class, sel: SEL, imp: usize, types: *const c_char) -> u8;
        fn object_getClass(obj: id) -> Class;
        fn class_getInstanceMethod(cls: Class, sel: SEL) -> *mut std::ffi::c_void;
        fn method_setImplementation(m: *mut std::ffi::c_void, imp: *const std::ffi::c_void) -> *const std::ffi::c_void;
    }
    let delegate = send(app, sel(b"delegate\0"));
    if delegate.is_null() {
        return crate::log("open-urls: no launcher delegate; agentmux:// links are not handled");
    }
    let imp: unsafe extern "C" fn(id, SEL, id, id) = open_urls;
    let (cls, sel_urls) = (object_getClass(delegate), sel(b"application:openURLs:\0"));
    if class_addMethod(cls, sel_urls, imp as usize, b"v@:@@\0".as_ptr() as *const c_char) == 0 {
        let m = class_getInstanceMethod(cls, sel_urls);
        if !m.is_null() {
            method_setImplementation(m, imp as *const std::ffi::c_void);
        }
    }
    send_void_id(app, sel(b"setDelegate:\0"), delegate);
    crate::log("open-urls: installed application:openURLs on the launcher delegate");
}

/// Install `applicationShouldHandleReopen:hasVisibleWindows:` on the splash's
/// `NSApplication`. The launcher's splash NSApp has no delegate, so we install a
/// dedicated one; if one ever exists we add/override the method onto its class
/// (the Chromium-proof technique the host uses in `agentmux-cef::macos_menu`).
/// MUST run on the main thread after the NSApplication exists.
unsafe fn install_reopen_handler() {
    extern "C" {
        fn objc_allocateClassPair(superclass: Class, name: *const c_char, extra: usize) -> Class;
        fn objc_registerClassPair(cls: Class);
        fn class_addMethod(cls: Class, sel: SEL, imp: usize, types: *const c_char) -> u8;
        fn object_getClass(obj: id) -> Class;
        fn class_getInstanceMethod(cls: Class, sel: SEL) -> *mut std::ffi::c_void;
        fn method_setImplementation(
            m: *mut std::ffi::c_void,
            imp: *const std::ffi::c_void,
        ) -> *const std::ffi::c_void;
    }

    let imp: unsafe extern "C" fn(id, SEL, id, u8) -> u8 = should_handle_reopen;
    let sel_reopen = sel(b"applicationShouldHandleReopen:hasVisibleWindows:\0");
    let types = b"c@:@c\0".as_ptr() as *const c_char;
    let quit_imp: unsafe extern "C" fn(id, SEL, id) -> usize = should_terminate;
    let sel_quit = sel(b"applicationShouldTerminate:\0");
    let quit_types = b"Q@:@\0".as_ptr() as *const c_char;

    let app = send(class(b"NSApplication\0"), sel(b"sharedApplication\0"));
    if app.is_null() {
        crate::log("reopen-hook: sharedApplication nil; launcher handler not installed");
        return;
    }
    let current_delegate = send(app, sel(b"delegate\0"));
    if current_delegate.is_null() {
        let name = b"AgentMuxLauncherReopenDelegate\0";
        let mut dcls = objc_getClass(name.as_ptr() as *const c_char);
        if dcls.is_null() {
            let superclass = objc_getClass(b"NSObject\0".as_ptr() as *const c_char);
            dcls = objc_allocateClassPair(superclass, name.as_ptr() as *const c_char, 0);
            class_addMethod(dcls, sel_reopen, imp as usize, types);
            class_addMethod(dcls, sel_quit, quit_imp as usize, quit_types);
            objc_registerClassPair(dcls);
        }
        // alloc/init returns a +1-retained object we deliberately never release —
        // NSApplication's `delegate` is a WEAK reference, so the leak keeps it
        // valid for the process lifetime.
        let delegate = send(send(dcls as id, sel(b"alloc\0")), sel(b"init\0"));
        send_void_id(app, sel(b"setDelegate:\0"), delegate);
        crate::log("reopen-hook: installed dedicated launcher reopen delegate (with quit-hook)");
    } else {
        // class_addMethod adds an override on THIS class only when the selector
        // isn't already implemented directly; otherwise replace its own IMP.
        let cls = object_getClass(current_delegate);
        if class_addMethod(cls, sel_reopen, imp as usize, types) != 0 {
            crate::log("reopen-hook: added applicationShouldHandleReopen to existing launcher delegate");
        } else {
            let m = class_getInstanceMethod(cls, sel_reopen);
            if !m.is_null() {
                method_setImplementation(m, imp as *const std::ffi::c_void);
                crate::log("reopen-hook: swizzled applicationShouldHandleReopen on existing launcher delegate");
            }
        }
        if class_addMethod(cls, sel_quit, quit_imp as usize, quit_types) == 0 {
            let m = class_getInstanceMethod(cls, sel_quit);
            if !m.is_null() {
                method_setImplementation(m, quit_imp as *const std::ffi::c_void);
            }
        }
        crate::log("quit-hook: installed applicationShouldTerminate on existing launcher delegate");
    }
    install_open_urls(app);
}

/// A live splash window plus the path the host touches when it's ready.
pub struct Splash {
    window: id,
    image_view: id,
    ready_file: PathBuf,
    /// Pre-allocated (label_field, time_field) NSTextField pairs, one per
    /// potential stage/sub-item row — hidden/empty until an event fills them.
    stage_fields: Vec<(id, id)>,
    startup_rx: Receiver<StartupEvent>,
}

impl Splash {
    /// Create the `AGENTMUX_SPLASH_READY_FILE` env path and the window, paint
    /// it, and return the handle. MUST be called on the process main thread,
    /// before the supervisor thread spawns the host (so the host inherits the
    /// env var). `startup_rx` delivers `StartupEvent`s from the supervisor
    /// worker thread — drained each tick in `run_until_dismissed`.
    pub fn show(startup_rx: Receiver<StartupEvent>) -> Splash {
        let ready_file =
            std::env::temp_dir().join(format!("agentmux-splash-ready-{}", std::process::id()));
        let _ = std::fs::remove_file(&ready_file);
        // Inherited by the host spawned later on the supervisor thread.
        std::env::set_var("AGENTMUX_SPLASH_READY_FILE", &ready_file);

        // NSAutoreleasePool ensures autoreleased objects (NSData, NSImage,
        // NSColor, NSWindow, NSView) created in build_window() are drained
        // before we return. Without it, the pool from the thread's implicit
        // NSApplication runloop hasn't been set up yet and autorelease
        // messages queue to a nil pool — leaking on pre-macOS-12 targets.
        let (window, image_view, stage_fields) = unsafe {
            let pool = send(class(b"NSAutoreleasePool\0"), sel(b"alloc\0"));
            let pool = send(pool, sel(b"init\0"));
            // The reopen handler forwards a Finder double-click / `open` of the
            // running app as a new window (SPEC_MACOS_REOPEN_NEW_WINDOW_2026_06_22.md);
            // the same delegate takes agentmux:// links. Installed before
            // build_window's `finishLaunching` (it creates the NSApplication), which
            // can deliver the launch's Apple Events at once: the link that started
            // AgentMux would otherwise arrive with no handler.
            install_reopen_handler();
            let result = build_window();
            send_void(pool, sel(b"drain\0"));
            result
        };
        // `run_until_dismissed` pumps for the process lifetime and ticks the
        // tray each iteration. Declared here, before `main` spawns the
        // supervisor thread, so the tray's `spawn` can rely on it.
        agentmux_tray::macos::mark_main_pump_available();
        // Up: an "Updating to <version>" window of the upgrade that started this launcher has done its job.
        crate::updating_window::signal_new_splash();
        Splash {
            window,
            image_view,
            ready_file,
            stage_fields,
            startup_rx,
        }
    }

    /// Dev affordance (used by `--splash-selftest` + `AGENTMUX_SPLASH_DUMP_PNG`):
    /// pump the runloop briefly — draining any pending startup events into
    /// the stage panel along the way, same as run_until_dismissed's tick —
    /// so layout/draw settle, then render the splash's content view to a PNG
    /// at `path`. Lets us eyeball footer + stage-panel layout without Screen
    /// Recording permission. Offscreen `cacheDisplayInRect:` only.
    pub fn dump_png(&self, path: &str) {
        let mut timeline = StageTimeline::new();
        for _ in 0..60 {
            unsafe {
                CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.016, 0);
            }
            let mut fresh = Vec::new();
            while let Ok(ev) = self.startup_rx.try_recv() {
                fresh.push(ev);
            }
            let changed = timeline.apply_tick(fresh);
            if changed {
                unsafe {
                    self.update_stage_fields(&timeline.stages, None);
                }
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        unsafe { dump_window_png(self.window, path) };
    }

    /// Refresh the pre-allocated stage_fields rows from the current stage
    /// list. Runs every tick while the host is still starting, so its
    /// NSString/NSColor allocations are wrapped in their own autorelease
    /// pool — show()'s explicit pool has already drained by the time this
    /// runs, and this loop's manual `pump_app_events` (unlike a real
    /// `-[NSApplication run]`) doesn't establish a per-iteration pool itself.
    unsafe fn update_stage_fields(&self, stages: &[StageEntry], total_ms: Option<u64>) {
        let pool = send(class(b"NSAutoreleasePool\0"), sel(b"alloc\0"));
        let pool = send(pool, sel(b"init\0"));

        let rows = flatten_rows(stages, total_ms);
        for (i, (name_field, time_field)) in self.stage_fields.iter().enumerate() {
            match rows.get(i) {
                Some(row) => {
                    // Where the label field sits and how wide it is, set on every
                    // refresh: a field is reused by whichever row lands on it, so
                    // it can't keep the last row's width.
                    let cur: CGRect = {
                        let f: extern "C" fn(id, SEL) -> CGRect =
                            std::mem::transmute(objc_msgSend as *const ());
                        f(*name_field, sel(b"frame\0"))
                    };
                    let x = if row.indented { STAGE_MARGIN_L + STAGE_INDENT } else { STAGE_MARGIN_L };
                    // A row with no time (a detail line, the tally) has the whole row to itself.
                    let width = if row.time_text.is_empty() {
                        SPLASH_W - STAGE_MARGIN_R - x
                    } else {
                        SPLASH_W * STAGE_NAME_FRAC - STAGE_MARGIN_L
                    };
                    let frame = CGRect {
                        origin: CGPoint { x, y: cur.origin.y },
                        size: CGSize { width, height: cur.size.height },
                    };
                    send_void_rect(*name_field, sel(b"setFrame:\0"), frame);
                    send_void_id(*name_field, sel(b"setStringValue:\0"), nsstring(&row.label));
                    let (lr, lg, lb) = row.label_color;
                    send_void_id(*name_field, sel(b"setTextColor:\0"), color(lr, lg, lb));
                    send_void_bool(*name_field, sel(b"setHidden:\0"), 0);

                    let (time_x, time_w) = time_span(&row.label);
                    let time_frame = CGRect { origin: CGPoint { x: time_x, y: cur.origin.y }, size: CGSize { width: time_w, height: cur.size.height } };
                    send_void_rect(*time_field, sel(b"setFrame:\0"), time_frame);
                    send_void_id(*time_field, sel(b"setStringValue:\0"), nsstring(&row.time_text));
                    let (tr, tg, tb) = row.time_color;
                    send_void_id(*time_field, sel(b"setTextColor:\0"), color(tr, tg, tb));
                    send_void_bool(*time_field, sel(b"setHidden:\0"), 0);
                }
                None => {
                    send_void_bool(*name_field, sel(b"setHidden:\0"), 1);
                    send_void_bool(*time_field, sel(b"setHidden:\0"), 1);
                }
            }
        }

        send_void(pool, sel(b"drain\0"));
    }

    /// Pump the splash runloop on the main thread: animate the mark,
    /// drain startup events into the stage panel, and once the host signals
    /// first paint (ready-file appears) — or the safety timeout elapses —
    /// hold on the completed timeline for `splash_core::hold_duration`
    /// (env `AGENTMUX_SPLASH_HOLD_MS`, default 2000ms / capped at 1000ms
    /// for very fast starts — the actual shipped default on every
    /// platform now, corrected here from a stale comment that claimed
    /// 3000ms, which nothing has ever actually defaulted to), then fade
    /// the whole splash out and order it away. Then
    /// keep the runloop turning (so the removal flushes) until the
    /// supervisor thread exits the process.
    pub fn run_until_dismissed(self) {
        let start = Instant::now();
        let mut fade_start: Option<Instant> = None;
        let mut ready_at: Option<Instant> = None;
        let mut hold_for = Duration::ZERO;
        let mut total_ms: u64 = 0;
        let mut timeline = StageTimeline::new();

        loop {
            // NSApp event pump (not bare CFRunLoop) so a reopen Apple Event that
            // arrives mid-splash is delivered to our delegate. See pump_app_events.
            unsafe {
                pump_app_events(0.016);
                tray_tick();
            }

            // Drain pending startup events (non-blocking) into the stage
            // list. See `StageTimeline::apply_tick`'s doc comment for why
            // this isn't a plain "apply everything as it arrives" drain.
            let mut fresh = Vec::new();
            while let Ok(ev) = self.startup_rx.try_recv() {
                fresh.push(ev);
            }
            let mut changed = timeline.apply_tick(fresh);

            let t = start.elapsed().as_secs_f64();

            // The mark's next frame (at rest under Reduce Motion).
            unsafe {
                set_mark_frame(self.image_view, mark_time(t));
            }

            // Detect first-paint (or timeout): capture total elapsed and
            // compute the hold duration once, via the same shared function
            // Windows/Linux now use too (`splash_core::hold_duration`).
            if ready_at.is_none()
                && (self.ready_file.exists() || timeline.gave_up(start, Instant::now(), DISMISS_TIMEOUT))
            {
                ready_at = Some(Instant::now());
                let _ = std::fs::remove_file(&self.ready_file);
                total_ms = start.elapsed().as_millis() as u64;
                hold_for = hold_duration(total_ms);
                // Any row still open at this instant (no matching End ever
                // arrived) gets a definite outcome now instead of staying
                // visually "running" for the whole hold + fade — the
                // frozen-row defect this splash had too, despite already
                // having the count-up fix; see
                // `StageTimeline::finalize_running`'s doc comment.
                timeline.finalize_running(Instant::now());
                changed = true; // force one final refresh showing the "total:" row
            }

            // Refresh the stage panel: live every tick while still running
            // (so the running-time counters visibly tick up), or only on
            // change once frozen for the hold.
            if changed || ready_at.is_none() {
                let total_for_display = ready_at.map(|_| total_ms);
                unsafe {
                    self.update_stage_fields(&timeline.stages, total_for_display);
                }
            }

            // Start the fade once the hold has elapsed.
            if let Some(r0) = ready_at {
                if fade_start.is_none() && r0.elapsed() >= hold_for {
                    fade_start = Some(Instant::now());
                }
            }

            if let Some(f0) = fade_start {
                let p = (f0.elapsed().as_secs_f64() / FADE_OUT).min(1.0);
                unsafe {
                    send_void_f64(self.window, sel(b"setAlphaValue:\0"), 1.0 - p);
                }
                if p >= 1.0 {
                    unsafe {
                        send_void_id(self.window, sel(b"orderOut:\0"), NIL);
                    }
                    break;
                }
            }

            std::thread::sleep(Duration::from_millis(8));
        }

        // Keep pumping NSApp events so the order-out flushes, AppKit stays sane,
        // AND reopen Apple Events keep reaching our delegate for the rest of the
        // process lifetime (the common case: user double-clicks a long-running
        // app). The supervisor thread owns process lifetime and `process::exit`s
        // when the host exits, which ends this loop with the process.
        loop {
            unsafe {
                pump_app_events(0.2);
                tray_tick();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Whether Reduce Motion is on in System Settings: the mark then rests whole instead of turning. Read once.
fn mark_still() -> bool {
    static STILL: OnceLock<bool> = OnceLock::new();
    *STILL.get_or_init(|| unsafe {
        let workspace = send(class(b"NSWorkspace\0"), sel(b"sharedWorkspace\0"));
        let f: extern "C" fn(id, SEL) -> u8 = std::mem::transmute(objc_msgSend as *const ());
        f(workspace, sel(b"accessibilityDisplayShouldReduceMotion\0")) != 0
    })
}

/// The seconds into the flip that t is, or None when the mark rests (Reduce Motion).
fn mark_time(t: f64) -> Option<f64> {
    (!mark_still()).then_some(t)
}

/// The mark's image keeps room around the mark for the corners that turn past it: the image's side and that room in
/// pixels, and the side in points that leaves the mark `BRAIN_PX` across.
fn mark_image() -> (usize, usize, f64) {
    let pad = crate::logo_flip::margin_px(MARK_IMG_PX as f32) as usize;
    let side = MARK_IMG_PX + 2 * pad;
    (side, pad, BRAIN_PX * side as f64 / MARK_IMG_PX as f64)
}

/// Where the mark's image view sits: the mark itself `BRAIN_PX` across, above the stage panel and footer band (macOS Y
/// is bottom-up, so a larger y sits higher), and the image's room around it.
fn mark_rect() -> CGRect {
    let (_, _, side) = mark_image();
    let out = (side - BRAIN_PX) / 2.0;
    CGRect {
        origin: CGPoint { x: PAD_PX - out, y: FOOTER_BAND_H + STAGE_AREA_H + PAD_PX - out },
        size: CGSize { width: side, height: side },
    }
}

/// Draw the mark's frame `t` seconds into its flip (None: at rest) into `image_view`: `logo_flip` paints a pre-multiplied
/// BGRA bitmap, CoreGraphics makes an image of it. Inside its own autorelease pool, like the tray tick.
unsafe fn set_mark_frame(image_view: id, t: Option<f64>) {
    // At most ~30 frames a second, and a mark at rest once: the run loops tick every 10 to 25 ms, and a frame is a
    // bitmap, a CoreGraphics image and an NSImage, which costs a few percent of a core at that rate.
    static LAST_PAINT: std::sync::Mutex<Option<(Instant, bool)>> = std::sync::Mutex::new(None);
    {
        let mut last = LAST_PAINT.lock().unwrap_or_else(|e| e.into_inner());
        let rest = t.is_none();
        match *last {
            Some((_, was_rest)) if rest && was_rest => return,
            Some((at, _)) if !rest && at.elapsed() < MARK_FRAME_GAP => return,
            _ => *last = Some((Instant::now(), rest)),
        }
    }
    let pool = send(class(b"NSAutoreleasePool\0"), sel(b"alloc\0"));
    let pool = send(pool, sel(b"init\0"));
    let (side, pad, view_side) = mark_image();
    let mut buf = vec![0u8; side * side * 4];
    crate::logo_flip::paint(&mut buf, side as i32, side as i32, pad as f32, pad as f32, MARK_IMG_PX as f32, t.unwrap_or(0.0) as f32, t.is_none());
    let space = CGColorSpaceCreateDeviceRGB();
    // kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Little: B, G, R, A in memory, as logo_flip paints it.
    let context = CGBitmapContextCreate(buf.as_mut_ptr() as *mut std::ffi::c_void, side, side, 8, side * 4, space, 2 | (2 << 12));
    let image = if context.is_null() { std::ptr::null_mut() } else { CGBitmapContextCreateImage(context) };
    if !context.is_null() {
        CGContextRelease(context);
    }
    CGColorSpaceRelease(space);
    if !image.is_null() {
        let f: extern "C" fn(id, SEL, *mut std::ffi::c_void, CGSize) -> id = std::mem::transmute(objc_msgSend as *const ());
        let ns_image = f(send(class(b"NSImage\0"), sel(b"alloc\0")), sel(b"initWithCGImage:size:\0"), image, CGSize { width: view_side, height: view_side });
        CGImageRelease(image);
        send_void_id(image_view, sel(b"setImage:\0"), ns_image);
        send_void(ns_image, sel(b"release\0"));
    }
    send_void(pool, sel(b"drain\0"));
}

/// One tray iteration inside its own autorelease pool (the shared crate owns
/// the pool and the tray tick).
fn tray_tick() {
    agentmux_tray::macos::tray_tick();
}

// -----------------------------------------------------------------------------
// Headless AppKit pump — the menu-bar item (or background-service mode) with
// the splash disabled.
//
// Design doc §7.5.1 recorded the gap: `install_reopen_handler` only ran from
// `Splash::show`, so with the splash off there was no `NSApplication`, no
// pump, and no reopen delegate — a user who closed every window had no way
// back except a second launch, and the menu-bar item could not exist at all.
// `main` now routes any start with a menu-bar item through this pair instead of
// running the supervisor on the main thread.
// -----------------------------------------------------------------------------

/// Create the accessory `NSApplication` (no Dock tile — the host owns the
/// single tile), install the reopen delegate, and declare the pump. MUST run
/// on the main thread, BEFORE the supervisor thread is spawned.
pub fn prepare_headless_app() {
    // The shared crate creates the accessory app and declares the pump; the
    // launcher installs its reopen delegate before it finishes launching.
    agentmux_tray::macos::prepare_accessory_app(|| unsafe { install_reopen_handler() });
    // No splash to wait for here: the app is up, so an "Updating to <version>" window can go.
    crate::updating_window::signal_new_splash();
    crate::log("headless AppKit pump prepared (menu-bar item on, splash disabled)");
}

/// Pump `NSApplication` on the main thread until the supervisor thread exits
/// the process. Same cadence as `run_until_dismissed`'s post-splash loop.
pub fn pump_forever() -> ! {
    agentmux_tray::macos::pump_forever()
}

/// Pump the launcher's `NSApplication` event loop for up to `seconds` on the main
/// thread. Unlike a bare `CFRunLoopRunInMode`, NSApp's pump drains the AppKit
/// event queue **and the Apple Event Mach port** — the reopen (`kAEReopenApplication`,
/// `'rapp'`) event is delivered through this pump, not a plain CFRunLoop. Without
/// it the launcher's reopen delegate is never invoked and a Finder/Dock reopen
/// times out (`errAETimeout` → "AgentMux is not responding"). The AE is dispatched
/// to the delegate as a side effect of the run-loop service inside
/// `nextEventMatchingMask:`, so we don't need the returned event for reopen — we
/// still forward any returned UI event to keep the splash window responsive.
unsafe fn pump_app_events(seconds: f64) {
    agentmux_tray::macos::pump_app_events(seconds);
}

/// Render `window`'s content view to a PNG at `path` (offscreen — no Screen
/// Recording permission needed). Best-effort; silently no-ops on any failure.
unsafe fn dump_window_png(window: id, path: &str) {
    let view = send(window, sel(b"contentView\0"));
    if view.is_null() {
        return;
    }
    let bounds: CGRect = {
        let f: extern "C" fn(id, SEL) -> CGRect = std::mem::transmute(objc_msgSend as *const ());
        f(view, sel(b"bounds\0"))
    };
    let rep = {
        let f: extern "C" fn(id, SEL, CGRect) -> id =
            std::mem::transmute(objc_msgSend as *const ());
        f(
            view,
            sel(b"bitmapImageRepForCachingDisplayInRect:\0"),
            bounds,
        )
    };
    if rep.is_null() {
        return;
    }
    {
        let f: extern "C" fn(id, SEL, CGRect, id) =
            std::mem::transmute(objc_msgSend as *const ());
        f(view, sel(b"cacheDisplayInRect:toBitmapImageRep:\0"), bounds, rep);
    }
    let props = send(class(b"NSDictionary\0"), sel(b"dictionary\0"));
    // NSBitmapImageFileTypePNG == 4
    let data = {
        let f: extern "C" fn(id, SEL, u64, id) -> id =
            std::mem::transmute(objc_msgSend as *const ());
        f(rep, sel(b"representationUsingType:properties:\0"), 4, props)
    };
    if data.is_null() {
        return;
    }
    let nspath = nsstring(path);
    let f: extern "C" fn(id, SEL, id, u8) -> u8 = std::mem::transmute(objc_msgSend as *const ());
    f(data, sel(b"writeToFile:atomically:\0"), nspath, 1);
}

/// Build the splash window: a dark rounded backdrop with the brain centered on
/// it. Returns (window, image_view, stage_fields) — the image_view's alpha is
/// pulsed; stage_fields are pre-allocated (label, time) NSTextField pairs
/// updated live by `update_stage_fields`.
unsafe fn build_window() -> (id, id, Vec<(id, id)>) {
    let (window, image_view, stage_fields, _footer) = build_window_with(None, true);
    (window, image_view, stage_fields)
}

/// [`build_window`], with the footer's lines given (`None`: the identity strip, `user@host` and the version) and
/// whether to activate the app, which brings it in front of what the person is doing. Also returns the footer's
/// labels, so they can be changed.
unsafe fn build_window_with(footer: Option<&[String]>, activate: bool) -> (id, id, Vec<(id, id)>, Vec<id>) {
    // NSApplication, as an accessory app: no Dock tile (the host sets .regular
    // and owns the single tile). Accessory == 1.
    let app = send(class(b"NSApplication\0"), sel(b"sharedApplication\0"));
    send_void_i64(app, sel(b"setActivationPolicy:\0"), 1);

    // Center on the main screen.
    let screen = send(class(b"NSScreen\0"), sel(b"mainScreen\0"));
    let screen_frame: CGRect = {
        let f: extern "C" fn(id, SEL) -> CGRect = std::mem::transmute(objc_msgSend as *const ());
        f(screen, sel(b"frame\0"))
    };
    let x = screen_frame.origin.x + (screen_frame.size.width - SPLASH_W) / 2.0;
    let y = screen_frame.origin.y + (screen_frame.size.height - SPLASH_H) / 2.0;
    let win_rect = CGRect {
        origin: CGPoint { x, y },
        size: CGSize {
            width: SPLASH_W,
            height: SPLASH_H,
        },
    };

    // NSWindow: borderless (styleMask 0), buffered (backing 2), defer NO.
    let window = {
        let win = send(class(b"NSWindow\0"), sel(b"alloc\0"));
        let f: extern "C" fn(id, SEL, CGRect, u64, u64, u8) -> id =
            std::mem::transmute(objc_msgSend as *const ());
        f(
            win,
            sel(b"initWithContentRect:styleMask:backing:defer:\0"),
            win_rect,
            0,
            2,
            0,
        )
    };
    // The window itself is transparent; the dark card is the contentView's
    // layer (so we get rounded corners + a shadow around the card).
    send_void_bool(window, sel(b"setOpaque:\0"), 0);
    let clear = send(class(b"NSColor\0"), sel(b"clearColor\0"));
    send_void_id(window, sel(b"setBackgroundColor:\0"), clear);
    send_void_bool(window, sel(b"setHasShadow:\0"), 1);
    send_void_i64(window, sel(b"setLevel:\0"), 25); // NSStatusWindowLevel
    send_void_bool(window, sel(b"setIgnoresMouseEvents:\0"), 1);

    // Backdrop: layer-backed NSView filling the window, dark fill + rounded.
    let local = CGRect {
        origin: CGPoint { x: 0.0, y: 0.0 },
        size: CGSize {
            width: SPLASH_W,
            height: SPLASH_H,
        },
    };
    let backdrop = {
        let v = send(class(b"NSView\0"), sel(b"alloc\0"));
        let f: extern "C" fn(id, SEL, CGRect) -> id = std::mem::transmute(objc_msgSend as *const ());
        f(v, sel(b"initWithFrame:\0"), local)
    };
    send_void_bool(backdrop, sel(b"setWantsLayer:\0"), 1);
    let layer = send(backdrop, sel(b"layer\0"));
    // CGColorRef from NSColor (colorWithSRGBRed:green:blue:alpha:).
    let bg_color = {
        let f: extern "C" fn(id, SEL, f64, f64, f64, f64) -> id =
            std::mem::transmute(objc_msgSend as *const ());
        f(
            class(b"NSColor\0"),
            sel(b"colorWithSRGBRed:green:blue:alpha:\0"),
            BG_R,
            BG_G,
            BG_B,
            1.0,
        )
    };
    let bg_cgcolor = send(bg_color, sel(b"CGColor\0"));
    send_void_id(layer, sel(b"setBackgroundColor:\0"), bg_cgcolor);
    send_void_f64(layer, sel(b"setCornerRadius:\0"), CORNER_RADIUS);
    send_void_bool(layer, sel(b"setMasksToBounds:\0"), 1);

    // Darkened 2px border, inset from the same rounded-rect path as the
    // corner radius above — SPEC_SPLASH_SCREEN_BORDER_2026_08_25.md. Native
    // CALayer support, no extra corner math needed.
    let border_color = {
        let f: extern "C" fn(id, SEL, f64, f64, f64, f64) -> id =
            std::mem::transmute(objc_msgSend as *const ());
        f(
            class(b"NSColor\0"),
            sel(b"colorWithSRGBRed:green:blue:alpha:\0"),
            BORDER_R,
            BORDER_G,
            BORDER_B,
            1.0,
        )
    };
    let border_cgcolor = send(border_color, sel(b"CGColor\0"));
    send_void_id(layer, sel(b"setBorderColor:\0"), border_cgcolor);
    send_void_f64(layer, sel(b"setBorderWidth:\0"), BORDER_WIDTH);

    // Brain image view in the upper (brain) region.
    let image_view = {
        let iv = send(class(b"NSImageView\0"), sel(b"alloc\0"));
        let f: extern "C" fn(id, SEL, CGRect) -> id = std::mem::transmute(objc_msgSend as *const ());
        f(iv, sel(b"initWithFrame:\0"), mark_rect())
    };
    {
        // NSImageScaleProportionallyUpOrDown == 3
        let f: extern "C" fn(id, SEL, u64) = std::mem::transmute(objc_msgSend as *const ());
        f(image_view, sel(b"setImageScaling:\0"), 3);
    }
    // The first frame: the mark, as it starts the flip.
    set_mark_frame(image_view, mark_time(0.0));

    send_void_id(backdrop, sel(b"addSubview:\0"), image_view);

    let footer_labels = add_footer(backdrop, footer);

    // Stage-telemetry rows: MAX_STAGE_ROWS pre-allocated (label, time) field
    // pairs between the footer band and the brain region, hidden/empty until
    // update_stage_fields fills them in. Row 0 sits at the top of the panel
    // (closest to the brain); later rows go downward (macOS Y decreases).
    let stage_font = send_id_f64(class(b"NSFont\0"), sel(b"userFixedPitchFontOfSize:\0"), 11.0);
    let area_top = FOOTER_BAND_H + STAGE_AREA_H;
    let name_w = SPLASH_W * STAGE_NAME_FRAC - STAGE_MARGIN_L;
    let time_x = SPLASH_W * STAGE_NAME_FRAC;
    let time_w = SPLASH_W - STAGE_MARGIN_R - time_x;
    let mut stage_fields: Vec<(id, id)> = Vec::with_capacity(MAX_STAGE_ROWS);
    for i in 0..MAX_STAGE_ROWS {
        let y = area_top - STAGE_PAD_TOP - (i as f64 + 1.0) * STAGE_ROW_H;
        let name_rect = CGRect {
            origin: CGPoint { x: STAGE_MARGIN_L, y },
            size: CGSize { width: name_w, height: STAGE_ROW_H },
        };
        let time_rect = CGRect {
            origin: CGPoint { x: time_x, y },
            size: CGSize { width: time_w, height: STAGE_ROW_H },
        };
        let name_field = send_id(class(b"NSTextField\0"), sel(b"labelWithString:\0"), nsstring(""));
        send_void_rect(name_field, sel(b"setFrame:\0"), name_rect);
        send_void_id(name_field, sel(b"setFont:\0"), stage_font);
        send_void_bool(name_field, sel(b"setHidden:\0"), 1);
        send_void_id(backdrop, sel(b"addSubview:\0"), name_field);

        let time_field = send_id(class(b"NSTextField\0"), sel(b"labelWithString:\0"), nsstring(""));
        send_void_rect(time_field, sel(b"setFrame:\0"), time_rect);
        send_void_id(time_field, sel(b"setFont:\0"), stage_font);
        send_void_i64(time_field, sel(b"setAlignment:\0"), 2); // NSTextAlignmentRight
        send_void_bool(time_field, sel(b"setHidden:\0"), 1);
        send_void_id(backdrop, sel(b"addSubview:\0"), time_field);

        stage_fields.push((name_field, time_field));
    }

    send_void_id(window, sel(b"setContentView:\0"), backdrop);

    // Bring the app + window up immediately.
    send_void(app, sel(b"finishLaunching\0"));
    if activate {
        send_void_bool(app, sel(b"activateIgnoringOtherApps:\0"), 1);
    }
    send_void(window, sel(b"orderFrontRegardless\0"));
    (window, image_view, stage_fields, footer_labels)
}

/// The footer: native NSTextField labels in the bottom band (muted, centered), `footer`'s lines or, with none given,
/// the identity strip. They fade with the window on dismiss (window alpha ramps) and do not pulse. macOS Y is
/// bottom-up: line[0] (user@host) sits above line[1] (version). Returns the labels, so they can be changed.
unsafe fn add_footer(backdrop: id, footer: Option<&[String]>) -> Vec<id> {
    let mut footer_labels: Vec<id> = Vec::new();
    {
        let max_chars = ((SPLASH_W - 24.0) / 7.5) as usize; // ~7.5 px/char at 13px mono
        let lines = match footer {
            Some(lines) => lines.to_vec(),
            None => crate::splash_info::SplashInfo::gather_and_log("start").footer_lines(max_chars.max(8)),
        };
        let footer_color = {
            let f: extern "C" fn(id, SEL, f64, f64, f64, f64) -> id =
                std::mem::transmute(objc_msgSend as *const ());
            f(
                class(b"NSColor\0"),
                sel(b"colorWithSRGBRed:green:blue:alpha:\0"),
                FOOTER_R,
                FOOTER_G,
                FOOTER_B,
                1.0,
            )
        };
        let font = send_id_f64(class(b"NSFont\0"), sel(b"userFixedPitchFontOfSize:\0"), 13.0);
        let n = lines.len();
        for (i, line) in lines.iter().enumerate() {
            let ly = FOOTER_PAD + (n - 1 - i) as f64 * FOOTER_LINE_H;
            let rect = CGRect {
                origin: CGPoint { x: 0.0, y: ly },
                size: CGSize {
                    width: SPLASH_W,
                    height: FOOTER_LINE_H,
                },
            };
            // labelWithString: → a non-editable, borderless, transparent label.
            let label = send_id(
                class(b"NSTextField\0"),
                sel(b"labelWithString:\0"),
                nsstring(line),
            );
            send_void_rect(label, sel(b"setFrame:\0"), rect);
            send_void_id(label, sel(b"setTextColor:\0"), footer_color);
            send_void_id(label, sel(b"setFont:\0"), font);
            // NSTextAlignmentCenter == 1 in the *unified* NSTextAlignment enum
            // (macOS 10.12+ adopted UIKit's values: Left 0, Center 1, Right 2,
            // Justified 3, Natural 4). The pre-Sierra macOS value for center was
            // 2 — using it here right-aligns the footer instead of centering it.
            send_void_i64(label, sel(b"setAlignment:\0"), 1);
            send_void_id(backdrop, sel(b"addSubview:\0"), label);
            footer_labels.push(label);
        }
    }
    footer_labels
}

// The "Updating to <version>" window of a `.dmg` upgrade's hand-off: its own file.
mod updating;
pub use updating::run_updating_window;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::splash_core::SubEntry;

    // The event-application/count-up-deferral/finalize logic these tests
    // used to exercise directly (`apply_tick`, `StageRow`/`SubRow`) now
    // lives in `splash_core` with its own equivalent test coverage — see
    // that module. What's left here is macOS-specific: `flatten_rows`'
    // own row layout and total/other priority.

    fn done_stage(stage: &'static str, label: &'static str, ms: u64) -> StageEntry {
        StageEntry {
            stage,
            label,
            started_at: Instant::now(),
            done: Some((ms, StartupStatus::Ok, None)),
            subs: Vec::new(),
        }
    }

    fn running_stage(stage: &'static str, label: &'static str) -> StageEntry {
        StageEntry {
            stage,
            label,
            started_at: Instant::now(),
            done: None,
            subs: Vec::new(),
        }
    }

    /// Pulls the "other: ..." row's time_text out of a flatten_rows() result,
    /// if present.
    fn other_row_text(rows: &[FlatRow]) -> Option<&str> {
        rows.iter()
            .find(|r| r.time_text.starts_with("other: "))
            .map(|r| r.time_text.as_str())
    }

    fn total_row_text(rows: &[FlatRow]) -> Option<&str> {
        rows.iter()
            .find(|r| r.time_text.starts_with("total: "))
            .map(|r| r.time_text.as_str())
    }

    #[test]
    fn every_time_text_fits_the_field_it_is_drawn_in() {
        // The stage font is the 11 pt fixed-pitch one, about 6.6 pt a character, and a text field pads 2 pt a side.
        let stages = vec![done_stage("prep", "Prep", 100), done_stage("migrations", "Migrations", 250)];
        for total in [500, 9_999, 125_000] {
            for row in flatten_rows(&stages, Some(total)).iter().filter(|r| !r.time_text.is_empty()) {
                let needed = row.time_text.chars().count() as f64 * 6.6 + 4.0;
                assert!(time_span(&row.label).1 >= needed, "{:?} is cut on the splash", row.time_text);
            }
        }
    }

    #[test]
    fn no_other_or_total_row_while_total_ms_is_none() {
        let stages = vec![done_stage("prep", "Prep", 100)];
        let rows = flatten_rows(&stages, None);
        assert!(other_row_text(&rows).is_none());
        assert!(total_row_text(&rows).is_none());
    }

    #[test]
    fn other_row_is_the_gap_between_total_and_summed_stages() {
        let stages = vec![
            done_stage("prep", "Prep", 100),
            done_stage("migrations", "Migrations", 250),
        ];
        // 100 + 250 = 350 accounted; total is 500 -> 150ms unaccounted.
        let rows = flatten_rows(&stages, Some(500));
        assert_eq!(other_row_text(&rows), Some("other: 150ms"));
        assert_eq!(total_row_text(&rows), Some("total: 500ms"));
    }

    #[test]
    fn other_row_excludes_a_still_running_stage_from_the_sum() {
        // A stage with no StageEnd yet must not be counted as 0 duration
        // *or* as its still-changing partial elapsed time — it's simply
        // excluded from `accounted_ms`, same treatment either way here
        // since we only ever fold `done` stages.
        let stages = vec![done_stage("prep", "Prep", 100), running_stage("host", "Host")];
        let rows = flatten_rows(&stages, Some(300));
        assert_eq!(other_row_text(&rows), Some("other: 200ms"));
    }

    #[test]
    fn other_row_saturates_at_zero_rather_than_underflowing() {
        // Pathological: reported stage durations sum to more than the
        // wall-clock total (e.g. a race at the ready-detection instant).
        // Must not panic or wrap around via unsigned subtraction.
        let stages = vec![done_stage("prep", "Prep", 900)];
        let rows = flatten_rows(&stages, Some(500));
        assert_eq!(other_row_text(&rows), Some("other: 0ms"));
    }

    #[test]
    fn sub_row_durations_are_not_double_counted_into_other() {
        // A sub's time is already inside its parent stage's own reported
        // duration_ms (the stage spans stage-begin to stage-end, which
        // wraps its subs) — summing subs separately would double-count and
        // shrink "other" incorrectly. accounted_ms must come from top-level
        // stages only.
        let mut migrations = done_stage("migrations", "Migrations", 250);
        migrations.subs.push(SubEntry {
            id: "001".into(),
            label: "001_init".into(),
            started_at: Instant::now(),
            done: Some((90, StartupStatus::Ok, None)),
        });
        let stages = vec![done_stage("prep", "Prep", 100), migrations];
        let rows = flatten_rows(&stages, Some(500));
        // If subs were double-counted this would be 500 - (100+250+90) = 60,
        // not 150.
        assert_eq!(other_row_text(&rows), Some("other: 150ms"));
    }

    #[test]
    fn a_full_panel_drops_the_oldest_row_not_the_summary() {
        // Both summary rows are now reserved up front, so they survive an
        // over-budget panel and the OLDEST stage row is what gives way.
        // Previously they were appended only if rows happened to be left
        // over, so a full panel silently lost "other" (and could lose
        // "total" too) while keeping the earliest rows — the opposite of
        // useful, since the earliest rows are the ones already finished.
        let stages: Vec<StageEntry> = (0..MAX_STAGE_ROWS - 1)
            .map(|i| {
                let label: &'static str = Box::leak(format!("s{i}").into_boxed_str());
                let stage: &'static str = label;
                done_stage(stage, label, 10)
            })
            .collect();
        let rows = flatten_rows(&stages, Some(1000));
        assert_eq!(rows.len(), MAX_STAGE_ROWS);
        assert!(other_row_text(&rows).is_some(), "the summary is reserved, not appended if-room");
        assert!(total_row_text(&rows).is_some());
        assert_eq!(rows[0].label, "s1", "the oldest stage row is the one dropped");
    }

    #[test]
    fn older_sub_items_collapse_into_a_tally_row() {
        // A migration batch used to get one permanent row per migration,
        // filling the panel with finished work. Now the older ones collapse
        // and the newest two stay in detail.
        let mut stage = done_stage("backend", "Backend", 900);
        for i in 0..6 {
            stage.subs.push(SubEntry {
                id: format!("{i:03}"),
                label: format!("m{i}"),
                started_at: Instant::now(),
                done: Some((10, StartupStatus::Ok, None)),
            });
        }
        let rows = flatten_rows(&[stage], None);
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["Backend", "6/6 done", "m4", "m5"]);
    }

}

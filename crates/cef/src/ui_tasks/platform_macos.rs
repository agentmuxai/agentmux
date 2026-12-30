// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// macOS-specific swizzle storage + swizzled ObjC implementations used by the
// browser-pane overlay path, plus `clear_pane_swizzle_statics` (with a no-op
// non-macOS variant). Split out of the single-file `ui_tasks` module unchanged.

// macOS: swizzle storage for NativeWidgetMacNSWindow::isMainWindow / isKeyWindow.
// The swizzled implementations check objc_getAssociatedObject on `self` — only the
// specific overlay NSWindow instance is tagged, so pool windows (same class) are
// unaffected and continue returning their real values.
// `set_focus` on cef::BrowserHost is a trait method — the #1891 split dropped
// the old monolith's `use cef::*`, leaving this module without the trait in
// scope. Nothing compiles this file except macOS builds, so no CI caught it
// (main was broken on macOS from #1891 until this line).
#[cfg(target_os = "macos")]
use cef::ImplBrowserHost;

#[cfg(target_os = "macos")]
pub(crate) static ORIG_IS_MAIN_WINDOW: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[cfg(target_os = "macos")]
pub(crate) static ORIG_IS_KEY_WINDOW: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

// Per-window browser host map.  Key = NSWindow* (as usize), value = CefBrowserHost
// for that window's main browser.  One entry per open pane overlay; used by
// swizzled_nsapp_send_event both as the routing gate (only intercept windows that
// appear here) and to call set_focus(1) on the correct host before dispatching.
// Updated by SetPaneBoundsViewsTask on every open/re-open; entries are removed
// individually by clear_pane_swizzle_statics when the corresponding pane closes.
#[cfg(target_os = "macos")]
pub(crate) static PANE_WIN_TO_HOST: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<usize, cef::BrowserHost>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

// Maps AgentMux window_label → NSWindow* so clear_pane_swizzle_statics can find
// the right entry in PANE_WIN_TO_HOST without walking ObjC at close time.
#[cfg(target_os = "macos")]
pub(crate) static PANE_LABEL_TO_WIN: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, usize>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

// Unique static address used as the objc_setAssociatedObject key for the overlay tag.
#[cfg(target_os = "macos")]
pub(crate) static PANE_OVERLAY_TAG_KEY: u8 = 0;

// shouldIgnoreMouseEvent: swizzle storage. Original returns YES when the RWHVC's
// window is not key/main, silently dropping mouseDown:. We override to always NO.
#[cfg(target_os = "macos")]
pub(crate) static ORIG_RWHVC_SHOULD_IGNORE: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

// Non-zero while a pane overlay is open. Used by swizzled_nsapp_send_event as the
// gate: if 0 the swizzle is inactive and all events fall through to the original.
#[cfg(target_os = "macos")]
pub(crate) static PANE_LOCAL_W: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

// Overlay NSWindow* (the pane's OWN window — not the main window key used by
// PANE_WIN_TO_HOST/PANE_LABEL_TO_WIN above) → (pane label, block_id, weak
// AppState). Populated alongside those two maps by SetPaneBoundsViewsTask.
// Read by swizzled_nsapp_send_event's `is_overlay` branch to detect a click
// landing directly on a pane's rendered body and emit `browser-pane-clicked`
// — the click-to-select signal every in-DOM pane gets for free via ordinary
// click bubbling to blockframe.tsx (see block/block.tsx::handleBlockClick),
// but a browser pane's content is a separate native BrowserView layered on
// top, so no DOM click ever fires for it. Mirrors the Windows
// WM_LBUTTONDOWN → browser-pane-clicked path in browser_pane/hwnd.rs; this
// is the macOS equivalent — Linux still has no click-to-select for browser
// pane bodies, see docs/specs/SPEC_BROWSER_PANE_CLICK_TO_SELECT_2026_07_07.md.
#[cfg(target_os = "macos")]
pub(crate) static PANE_OVERLAY_WIN_TO_BLOCK: std::sync::LazyLock<
    std::sync::Mutex<
        std::collections::HashMap<usize, (String, String, std::sync::Weak<crate::state::AppState>)>,
    >,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Swizzled NSWindow::isMainWindow — returns YES only for the tagged pane overlay.
/// All other NativeWidgetMacNSWindow instances (pool windows, etc.) call through
/// to the original implementation and return their real value.
#[cfg(target_os = "macos")]
pub(crate) extern "C" fn swizzled_is_main_window(
    this: *mut std::ffi::c_void,
    cmd: *const std::ffi::c_void,
) -> u8 {
    extern "C" {
        fn objc_getAssociatedObject(
            obj: *mut std::ffi::c_void,
            key: *const std::ffi::c_void,
        ) -> *mut std::ffi::c_void;
    }
    let key = &PANE_OVERLAY_TAG_KEY as *const u8 as *const std::ffi::c_void;
    let tag = unsafe { objc_getAssociatedObject(this, key) };
    if !tag.is_null() { return 1; }
    let orig = ORIG_IS_MAIN_WINDOW.load(std::sync::atomic::Ordering::SeqCst);
    if orig != 0 {
        let f: extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_void) -> u8 =
            unsafe { std::mem::transmute(orig) };
        return f(this, cmd);
    }
    0
}

/// Swizzled NSWindow::isKeyWindow — same instance-aware pattern as isMainWindow.
#[cfg(target_os = "macos")]
pub(crate) extern "C" fn swizzled_is_key_window(
    this: *mut std::ffi::c_void,
    cmd: *const std::ffi::c_void,
) -> u8 {
    extern "C" {
        fn objc_getAssociatedObject(
            obj: *mut std::ffi::c_void,
            key: *const std::ffi::c_void,
        ) -> *mut std::ffi::c_void;
    }
    let key = &PANE_OVERLAY_TAG_KEY as *const u8 as *const std::ffi::c_void;
    let tag = unsafe { objc_getAssociatedObject(this, key) };
    if !tag.is_null() { return 1; }
    let orig = ORIG_IS_KEY_WINDOW.load(std::sync::atomic::Ordering::SeqCst);
    if orig != 0 {
        let f: extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_void) -> u8 =
            unsafe { std::mem::transmute(orig) };
        return f(this, cmd);
    }
    0
}

#[cfg(target_os = "macos")]
pub(crate) static ORIG_CAN_BECOME_KEY_WINDOW: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Swizzled NSWindow::canBecomeKeyWindow — same instance-aware pattern as
/// isMainWindow. The overlay is created with `can_activate=0`, so Chromium's
/// own implementation returns NO and the pane can never become the key window:
/// AppKit then delivers every keystroke to the main window, and nothing typed
/// ever reaches the page (confirmed live 2026-09-24 — after a real click on the
/// pane, `canBecomeKeyWindow=0` and `NSApp.keyWindow` stayed the main
/// CefNSWindow). Returning YES for the tagged overlay lets
/// `give_pane_overlay_key` hand it key status on an explicit pane click/focus.
/// See docs/specs/SPEC_MACOS_BROWSER_PANE_KEYBOARD_FOCUS_2026_09_24.md.
#[cfg(target_os = "macos")]
pub(crate) extern "C" fn swizzled_can_become_key_window(
    this: *mut std::ffi::c_void,
    cmd: *const std::ffi::c_void,
) -> u8 {
    if is_tagged_pane_overlay(this) { return 1; }
    let orig = ORIG_CAN_BECOME_KEY_WINDOW.load(std::sync::atomic::Ordering::SeqCst);
    if orig != 0 {
        let f: extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_void) -> u8 =
            unsafe { std::mem::transmute(orig) };
        return f(this, cmd);
    }
    0
}

/// True if `win` is a browser-pane overlay NSWindow (tagged by
/// SetPaneBoundsViewsTask with PANE_OVERLAY_TAG_KEY).
#[cfg(target_os = "macos")]
pub(crate) fn is_tagged_pane_overlay(win: *mut std::ffi::c_void) -> bool {
    extern "C" {
        fn objc_getAssociatedObject(
            obj: *mut std::ffi::c_void,
            key: *const std::ffi::c_void,
        ) -> *mut std::ffi::c_void;
    }
    if win.is_null() { return false; }
    let key = &PANE_OVERLAY_TAG_KEY as *const u8 as *const std::ffi::c_void;
    !unsafe { objc_getAssociatedObject(win, key) }.is_null()
}

// Tiny ObjC helpers for the key-window handoff below. UI thread only.
#[cfg(target_os = "macos")]
mod keywin_objc {
    use std::ffi::c_void;
    extern "C" {
        fn objc_msgSend();
        fn sel_registerName(n: *const i8) -> *const c_void;
        fn objc_getClass(name: *const i8) -> *mut c_void;
    }
    pub(super) unsafe fn get(obj: *mut c_void, sel: &[u8]) -> *mut c_void {
        if obj.is_null() { return std::ptr::null_mut(); }
        let f: extern "C" fn(*mut c_void, *const c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel_registerName(sel.as_ptr() as _))
    }
    pub(super) unsafe fn send0(obj: *mut c_void, sel: &[u8]) {
        if obj.is_null() { return; }
        let f: extern "C" fn(*mut c_void, *const c_void) =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel_registerName(sel.as_ptr() as _));
    }
    pub(super) unsafe fn ns_app() -> *mut c_void {
        get(objc_getClass(b"NSApplication\0".as_ptr() as _), b"sharedApplication\0")
    }
    pub(super) unsafe fn key_window() -> *mut c_void {
        get(ns_app(), b"keyWindow\0")
    }
    /// The app's windows on screen, front to back (`-[NSApplication orderedWindows]`).
    pub(super) unsafe fn ordered_windows() -> Vec<*mut c_void> {
        let count: extern "C" fn(*mut c_void, *const c_void) -> usize =
            std::mem::transmute(objc_msgSend as *const c_void);
        let at: extern "C" fn(*mut c_void, *const c_void, usize) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const c_void);
        let windows = get(ns_app(), b"orderedWindows\0");
        if windows.is_null() { return Vec::new(); }
        let sel_at = sel_registerName(b"objectAtIndex:\0".as_ptr() as _);
        (0..count(windows, sel_registerName(b"count\0".as_ptr() as _))).map(|i| at(windows, sel_at, i)).collect()
    }
    /// The page view (`RenderWidgetHostViewCocoa`) under `win`'s contentView
    /// that takes typing: a shown one, else a hidden one, else null. A
    /// navigation can swap the renderer and leave the old page's view in the
    /// window, hidden; keys sent there never reach the page on screen.
    pub(super) unsafe fn find_rwhvc(win: *mut c_void) -> *mut c_void {
        let count: extern "C" fn(*mut c_void, *const c_void) -> usize =
            std::mem::transmute(objc_msgSend as *const c_void);
        let at: extern "C" fn(*mut c_void, *const c_void, usize) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const c_void);
        let sel_count = sel_registerName(b"count\0".as_ptr() as _);
        let sel_at = sel_registerName(b"objectAtIndex:\0".as_ptr() as _);
        let (mut shown, mut hidden) = (std::ptr::null_mut::<c_void>(), std::ptr::null_mut::<c_void>());
        let mut hidden_count = 0usize;
        let mut stack = vec![get(win, b"contentView\0")];
        while let Some(view) = stack.pop() {
            if view.is_null() { continue; }
            if is_rwhvc(view) {
                if get_bool(view, b"isHiddenOrHasHiddenAncestor\0") {
                    (hidden, hidden_count) = (view, hidden_count + 1);
                } else if shown.is_null() {
                    shown = view;
                }
            }
            let subs = get(view, b"subviews\0");
            if !subs.is_null() {
                for i in 0..count(subs, sel_count) { stack.push(at(subs, sel_at, i)); }
            }
        }
        // Logged only when it changes: this runs for every key in a pane.
        static LAST_HIDDEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        if LAST_HIDDEN.swap(hidden_count, std::sync::atomic::Ordering::Relaxed) != hidden_count {
            tracing::info!(win = win as usize, hidden_count, has_shown = !shown.is_null(), "[pane-key] hidden page views in the window");
        }
        if shown.is_null() { hidden } else { shown }
    }
    pub(super) unsafe fn get_bool(obj: *mut c_void, sel: &[u8]) -> bool {
        if obj.is_null() { return false; }
        let f: extern "C" fn(*mut c_void, *const c_void) -> i8 =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel_registerName(sel.as_ptr() as _)) != 0
    }
    unsafe fn is_rwhvc(view: *mut c_void) -> bool {
        extern "C" {
            fn object_getClass(obj: *mut c_void) -> *mut c_void;
            fn object_getClassName(cls: *mut c_void) -> *const i8;
        }
        let name = object_getClassName(object_getClass(view));
        !name.is_null()
            && std::ffi::CStr::from_ptr(name).to_bytes().windows(25).any(|w| w == b"RenderWidgetHostViewCocoa")
    }
    /// The page view a press at `(x, y)` (window coordinates) lands on in
    /// `win`: the view AppKit's hit test gives, followed up to the
    /// `RenderWidgetHostViewCocoa` that holds it. A hit test skips hidden
    /// views, so a stale or hidden page view is never returned. Null when the
    /// point is not over a page view.
    pub(super) unsafe fn rwhvc_under(win: *mut c_void, x: f64, y: f64) -> *mut c_void {
        #[repr(C)]
        #[derive(Copy, Clone)]
        struct NSPoint { x: f64, y: f64 }
        let content = get(win, b"contentView\0");
        if content.is_null() { return std::ptr::null_mut(); }
        // `hitTest:` takes the point in the receiver's superview: the frame view
        // is the content view's superview and sits at the window's origin.
        let frame = get(content, b"superview\0");
        let root = if frame.is_null() { content } else { frame };
        let hit: extern "C" fn(*mut c_void, *const c_void, NSPoint) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const c_void);
        let mut view = hit(root, sel_registerName(b"hitTest:\0".as_ptr() as _), NSPoint { x, y });
        while !view.is_null() {
            if is_rwhvc(view) { return view; }
            view = get(view, b"superview\0");
        }
        // The window's own hit test did not reach a page view: with a pane window open it stops at the content
        // view and never descends (#48237, measured on the release build), so every press was left to AppKit,
        // which drops it while the pane holds the key. Ask each page view of the window directly instead.
        let page = rwhvc_containing(win, x, y);
        if page.is_null() {
            tracing::debug!("[press] {}", describe_miss(win, x, y));
        }
        page
    }
    /// The shown page view of `win` that the window point `(x, y)` is over, asking each page view's own hit test
    /// (which takes the point in its superview's coordinates), or null. Hidden views, and points outside every
    /// page view (the window's border, chrome that is not a page), give null.
    unsafe fn rwhvc_containing(win: *mut c_void, x: f64, y: f64) -> *mut c_void {
        #[repr(C)]
        #[derive(Copy, Clone)]
        struct NSPoint { x: f64, y: f64 }
        let count: extern "C" fn(*mut c_void, *const c_void) -> usize =
            std::mem::transmute(objc_msgSend as *const c_void);
        let at: extern "C" fn(*mut c_void, *const c_void, usize) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const c_void);
        let convert: extern "C" fn(*mut c_void, *const c_void, NSPoint, *mut c_void) -> NSPoint =
            std::mem::transmute(objc_msgSend as *const c_void);
        let hit: extern "C" fn(*mut c_void, *const c_void, NSPoint) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const c_void);
        let sel_count = sel_registerName(b"count\0".as_ptr() as _);
        let sel_at = sel_registerName(b"objectAtIndex:\0".as_ptr() as _);
        let sel_convert = sel_registerName(b"convertPoint:fromView:\0".as_ptr() as _);
        let sel_hit = sel_registerName(b"hitTest:\0".as_ptr() as _);
        let mut stack = vec![get(win, b"contentView\0")];
        while let Some(view) = stack.pop() {
            if view.is_null() { continue; }
            if is_rwhvc(view) {
                let superview = get(view, b"superview\0");
                if !superview.is_null() && !get_bool(view, b"isHiddenOrHasHiddenAncestor\0") {
                    // From window coordinates (nil view) into the page view's superview.
                    let p = convert(superview, sel_convert, NSPoint { x, y }, std::ptr::null_mut());
                    if !hit(view, sel_hit, p).is_null() { return view; }
                }
                continue;
            }
            let subs = get(view, b"subviews\0");
            if !subs.is_null() {
                for i in 0..count(subs, sel_count) { stack.push(at(subs, sel_at, i)); }
            }
        }
        std::ptr::null_mut()
    }
    /// For a press that found no page view (#48237): what the hit test did find, as words for the log. The class
    /// names from the view under the pointer up to the frame view, each with whether it is hidden, and whether
    /// `win` holds a page view at all, and whether that one is hidden. Names and flags only: no geometry, which
    /// would need struct returns from `objc_msgSend`.
    pub(super) unsafe fn describe_miss(win: *mut c_void, x: f64, y: f64) -> String {
        extern "C" {
            fn object_getClass(obj: *mut c_void) -> *mut c_void;
            fn object_getClassName(cls: *mut c_void) -> *const i8;
        }
        #[repr(C)]
        #[derive(Copy, Clone)]
        struct NSPoint { x: f64, y: f64 }
        let name_of = |view: *mut c_void| -> String {
            let name = object_getClassName(object_getClass(view));
            if name.is_null() { "?".into() } else { std::ffi::CStr::from_ptr(name).to_string_lossy().into_owned() }
        };
        let content = get(win, b"contentView\0");
        let frame = get(content, b"superview\0");
        let root = if frame.is_null() { content } else { frame };
        let hit: extern "C" fn(*mut c_void, *const c_void, NSPoint) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const c_void);
        let mut view = if root.is_null() { std::ptr::null_mut() } else { hit(root, sel_registerName(b"hitTest:\0".as_ptr() as _), NSPoint { x, y }) };
        let mut chain = Vec::new();
        while !view.is_null() && chain.len() < 8 {
            chain.push(format!("{}{}", name_of(view), if get_bool(view, b"isHidden\0") { "(hidden)" } else { "" }));
            view = get(view, b"superview\0");
        }
        let page = find_rwhvc(win);
        let page_state = if page.is_null() {
            "none in this window".to_string()
        } else {
            format!("one, {}", if get_bool(page, b"isHiddenOrHasHiddenAncestor\0") { "hidden" } else { "shown" })
        };
        format!("hit chain [{}]; page view: {page_state}", chain.join(" < "))
    }
    pub(super) unsafe fn send_bool(obj: *mut c_void, sel: &[u8], arg: bool) {
        if obj.is_null() { return; }
        let f: extern "C" fn(*mut c_void, *const c_void, i8) =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel_registerName(sel.as_ptr() as _), arg as i8);
    }
    pub(super) unsafe fn send_id(obj: *mut c_void, sel: &[u8], arg: *mut c_void) {
        if obj.is_null() { return; }
        let f: extern "C" fn(*mut c_void, *const c_void, *mut c_void) =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel_registerName(sel.as_ptr() as _), arg);
    }
    /// The app's windows (`-[NSApplication windows]`), without those that are ordered out.
    pub(super) unsafe fn app_windows() -> Vec<usize> {
        let count: extern "C" fn(*mut c_void, *const c_void) -> usize =
            std::mem::transmute(objc_msgSend as *const c_void);
        let at: extern "C" fn(*mut c_void, *const c_void, usize) -> usize =
            std::mem::transmute(objc_msgSend as *const c_void);
        let windows = get(ns_app(), b"windows\0");
        if windows.is_null() { return Vec::new(); }
        let sel_at = sel_registerName(b"objectAtIndex:\0".as_ptr() as _);
        (0..count(windows, sel_registerName(b"count\0".as_ptr() as _))).map(|i| at(windows, sel_at, i)).collect()
    }
    pub(super) unsafe fn make_first_responder(win: *mut c_void, view: *mut c_void) -> bool {
        let f: extern "C" fn(*mut c_void, *const c_void, *mut c_void) -> i8 =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(win, sel_registerName(b"makeFirstResponder:\0".as_ptr() as _), view) != 0
    }
}

/// True if the current key window is a browser-pane overlay (the page holds the
/// keyboard). UI thread only.
#[cfg(target_os = "macos")]
pub(crate) fn key_window_is_pane_overlay() -> bool {
    is_tagged_pane_overlay(unsafe { keywin_objc::key_window() })
}

/// Show the app's own cursor while a pane overlay is the key window. The app
/// page still gets the pointer moves and asks for its cursor (the I-beam over
/// a text box, the hand over a link), but AppKit only applies the cursor of
/// the key window, so after a click into a browser pane's page the pointer
/// stayed an arrow over the rest of the app until it was clicked. `cursor` is
/// the NSCursor CEF passes to `on_cursor_change`. UI thread only.
#[cfg(target_os = "macos")]
pub(crate) fn set_app_cursor_while_pane_key(cursor: *mut std::ffi::c_void) {
    if cursor.is_null() || !key_window_is_pane_overlay() {
        return;
    }
    unsafe { keywin_objc::send0(cursor, b"set\0") };
}

/// The ones of `listed` that are among the app's windows now. The maps above hold
/// plain pointers: one whose window is gone must never be sent a message, which
/// would crash the app.
#[cfg(any(target_os = "macos", test))]
fn still_windows(listed: Vec<usize>, app_windows: &[usize]) -> Vec<usize> {
    listed.into_iter().filter(|w| app_windows.contains(w)).collect()
}

/// Only the pane overlay that is currently key may keep its page's
/// RenderWidgetHostViewCocoa as first responder. Any other overlay is reset
/// to its own window. Otherwise Chromium's CommandDispatcher, which offers an
/// unhandled key re-sent to the main window to child windows via
/// performKeyEquivalent:, hands it to that background page. The page reports
/// it unhandled, it is re-sent again, and it loops forever (seen live: a key
/// typed into the app after Cmd+L spun between the main window and another
/// pane). Runs for every key, so an overlay that is hidden now, and so not
/// among the app's windows, has its turn once it is shown. UI thread only.
#[cfg(target_os = "macos")]
pub(crate) fn release_inactive_pane_responders() {
    let overlays: Vec<usize> = held(&PANE_OVERLAY_WIN_TO_BLOCK).keys().copied().collect();
    if overlays.is_empty() { return; }
    let overlays = still_windows(overlays, &unsafe { keywin_objc::app_windows() });
    unsafe {
        extern "C" {
            fn object_getClass(obj: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
            fn object_getClassName(cls: *mut std::ffi::c_void) -> *const i8;
        }
        let key = keywin_objc::key_window() as usize;
        for w in overlays {
            if w == key { continue; }
            let win = w as *mut std::ffi::c_void;
            let fr = keywin_objc::get(win, b"firstResponder\0");
            if fr.is_null() || fr == win { continue; }
            let name = object_getClassName(object_getClass(fr));
            if !name.is_null()
                && std::ffi::CStr::from_ptr(name).to_bytes().windows(25).any(|x| x == b"RenderWidgetHostViewCocoa")
            {
                keywin_objc::make_first_responder(win, std::ptr::null_mut());
            }
        }
    }
}

/// Make `win` (a main/app NSWindow) the key window if a pane overlay currently
/// holds key status — the click-back-into-the-app half of the handoff. No-op
/// when the key window is already something other than a pane overlay, so it
/// never fights ordinary AppKit key changes. UI thread only.
#[cfg(target_os = "macos")]
pub(crate) fn reclaim_key_for_window(win: *mut std::ffi::c_void) {
    unsafe {
        let key = keywin_objc::key_window();
        if !is_tagged_pane_overlay(key) || key == win { return; }
        let target = if !win.is_null() {
            win
        } else {
            // Unknown target: the overlay's parent (the window it is docked
            // in), else the app's main window.
            let parent = keywin_objc::get(key, b"parentWindow\0");
            if !parent.is_null() { parent } else { keywin_objc::get(keywin_objc::ns_app(), b"mainWindow\0") }
        };
        if target.is_null() { return; }
        keywin_objc::send0(target, b"makeKeyWindow\0");
        release_inactive_pane_responders();
        tracing::info!(target = target as usize, "[pane-key] key handed back from pane overlay to app window");
    }
}

/// Whether a button press on window `win`, which `swizzled_nsapp_send_event`
/// hands straight to the page view, must first make `win` the key window and
/// bring the app forward. That dispatch skips `-[NSWindow sendEvent:]`, the
/// step where AppKit activates the app and keys the window for a click. Without
/// it a press on the uncovered part of a window behind another window or app
/// reaches the page but leaves the keyboard with the window in front. When one
/// of `win`'s own pane overlays holds key, `win` is in front already and
/// `reclaim_key_for_window` hands key back. An overlay of another window doesn't
/// count: `reclaim_key_for_window` moves key without bringing `win` forward.
#[cfg(any(target_os = "macos", test))]
fn press_needs_key(app_active: bool, win_is_key: bool, own_pane_is_key: bool) -> bool {
    !app_active || !(win_is_key || own_pane_is_key)
}

/// Make `win` key and the app active when a press on it needs that
/// (`press_needs_key`). UI thread only.
#[cfg(target_os = "macos")]
fn key_window_for_press(win: *mut std::ffi::c_void) {
    unsafe {
        let app = keywin_objc::ns_app();
        let key = keywin_objc::key_window();
        let app_active = keywin_objc::get_bool(app, b"isActive\0");
        let own_pane_is_key = is_tagged_pane_overlay(key) && keywin_objc::get(key, b"parentWindow\0") == win;
        if !press_needs_key(app_active, key == win, own_pane_is_key) { return; }
        keywin_objc::send_bool(app, b"activateIgnoringOtherApps:\0", true);
        keywin_objc::send_id(win, b"makeKeyAndOrderFront:\0", std::ptr::null_mut());
        // Another window's pane may have held key until now.
        release_inactive_pane_responders();
        tracing::info!(win = win as usize, app_active, "[pane-key] press on a window that was not key: app activated, window made key");
    }
}

/// The app window in front, from the app's windows front to back, each as
/// `(window, its parent or 0)`. A pane overlay is a child window and sits above
/// the window it belongs to, so an overlay in front means its parent is.
#[cfg(any(target_os = "macos", test))]
fn front_window(front_to_back: impl IntoIterator<Item = (usize, usize)>) -> Option<usize> {
    front_to_back.into_iter().next().map(|(win, parent)| if parent != 0 { parent } else { win })
}

/// Bring the window that pane overlay `overlay` belongs to in front of the
/// app's other windows, for a press on the pane's page. Left alone, macOS does
/// that when the button comes up, not when it goes down, and now and then not
/// at all: the page had the keyboard while its window stayed behind another
/// one. Nothing to do when the window is in front already. UI thread only.
#[cfg(target_os = "macos")]
fn raise_window_of_pane(overlay: *mut std::ffi::c_void) {
    unsafe {
        let win = keywin_objc::get(overlay, b"parentWindow\0");
        if win.is_null() { return; }
        let front = front_window(
            keywin_objc::ordered_windows()
                .into_iter()
                .map(|w| (w as usize, keywin_objc::get(w, b"parentWindow\0") as usize)),
        );
        if front == Some(win as usize) { return; }
        keywin_objc::send_id(win, b"orderFront:\0", std::ptr::null_mut());
        tracing::info!(win = win as usize, "[pane-key] press on a pane of a window behind another: window brought to the front");
    }
}

/// `reclaim_key_for_window` scoped to one pane: hands the keyboard back to the
/// app only if `pane_label`'s own overlay is the key window. Used when a DOM
/// overlay is punched through that pane, so a menu or tooltip over pane A
/// can't take the keyboard from pane B's page. UI thread only.
#[cfg(target_os = "macos")]
pub(crate) fn reclaim_key_from_pane(pane_label: &str) {
    let win = PANE_OVERLAY_WIN_TO_BLOCK
        .lock()
        .ok()
        .and_then(|m| m.iter().find(|(_, (l, _, _))| l == pane_label).map(|(w, _)| *w));
    if let Some(w) = win {
        if unsafe { keywin_objc::key_window() } as usize == w {
            reclaim_key_for_window(std::ptr::null_mut());
        }
    }
}

/// The NSWindow holding `view`: a CEF Views window's handle is its content
/// NSView. UI thread only.
#[cfg(target_os = "macos")]
pub(crate) fn ns_window_of_view(view: *mut std::ffi::c_void) -> *mut std::ffi::c_void {
    unsafe { keywin_objc::get(view, b"window\0") }
}

/// Put the window holding `view` on screen without making it key or bringing the app forward: `Window::show` does
/// both, and CEF's views have no show-inactive call. False: there is no window to order. UI thread only.
#[cfg(target_os = "macos")]
pub(crate) fn order_in_without_key(view: *mut std::ffi::c_void) -> bool {
    let win = ns_window_of_view(view);
    if win.is_null() {
        return false;
    }
    unsafe { keywin_objc::send_id(win, b"orderFront:\0", std::ptr::null_mut()) };
    true
}

/// The overlay window of pane `block_id`, if registered and one of the app's
/// windows now (`still_windows`), so it is safe to send it a message.
#[cfg(target_os = "macos")]
fn pane_overlay_window(block_id: &str) -> Option<*mut std::ffi::c_void> {
    let listed: Vec<usize> = held(&PANE_OVERLAY_WIN_TO_BLOCK).iter().filter(|(_, (_, b, _))| b == block_id).map(|(w, _)| *w).collect();
    if listed.is_empty() { return None; }
    still_windows(listed, &unsafe { keywin_objc::app_windows() }).first().map(|w| *w as *mut std::ffi::c_void)
}

/// Whether pane `block_id`'s overlay window is registered and on screen, so it
/// can take key status. UI thread only.
#[cfg(target_os = "macos")]
pub(crate) fn pane_overlay_on_screen(block_id: &str) -> bool {
    pane_overlay_window(block_id).is_some_and(|w| unsafe { keywin_objc::get_bool(w, b"isVisible\0") })
}

/// Give pane `block_id`'s overlay window key status, and its page the first
/// responder, so keystrokes reach the page. Returns whether the overlay is key
/// now: not if it isn't registered or on screen yet (`makeKeyWindow` is a
/// silent no-op on a window that isn't shown). Waiting for it is the input
/// owner's (`crate::input_owner`): it applies the selection again when the pane
/// is live or shown. The input owner's `FocusPane` effect. UI thread only.
#[cfg(target_os = "macos")]
pub(crate) fn give_pane_overlay_key(block_id: &str) -> bool {
    let Some(w) = pane_overlay_window(block_id) else {
        tracing::info!(block_id, "[pane-key] overlay not registered, or not shown yet");
        return false;
    };
    unsafe {
        if keywin_objc::key_window() != w {
            keywin_objc::send0(w, b"makeKeyWindow\0");
        }
        // Key status alone leaves the overlay window itself as first
        // responder (seen live), so keyDown never reaches Chromium. Point it
        // at the page's RenderWidgetHostViewCocoa (and the sendEvent: swizzle
        // re-points it per key event, since Views resets it). Deliberately NOT
        // Views request_focus() on the pane's BrowserView: the overlay view
        // belongs to the MAIN widget's views hierarchy, so that made the main
        // window's FocusManager route the main window's own keystrokes into
        // the page (seen live: after Cmd+L, keys typed into the app went to
        // the page and looped through redispatch).
        let rwhvc = keywin_objc::find_rwhvc(w);
        let responder_ok = !rwhvc.is_null()
            && (keywin_objc::get(w, b"firstResponder\0") == rwhvc || keywin_objc::make_first_responder(w, rwhvc));
        let is_key = keywin_objc::key_window() == w;
        tracing::info!(block_id, overlay = w as usize, is_key, responder_ok, "[pane-key] pane overlay made key");
        is_key
    }
}

/// Hand key status back to the app window `win` if one of its own pane
/// overlays holds it. A pane overlay of another window is left alone: taking
/// key from it would activate `win`. The input owner's `FocusApp` effect, with
/// the window's browser focused alongside. UI thread only.
#[cfg(target_os = "macos")]
pub(crate) fn take_key_from_panes_of(win: *mut std::ffi::c_void) {
    unsafe {
        let key = keywin_objc::key_window();
        if win.is_null() || !is_tagged_pane_overlay(key) || keywin_objc::get(key, b"parentWindow\0") != win {
            return;
        }
        keywin_objc::send0(win, b"makeKeyWindow\0");
        release_inactive_pane_responders();
        tracing::info!(target = win as usize, "[pane-key] key handed back from pane overlay to app window");
    }
}

/// What has key status, as seen from the app window `win`: `Some(None)` the
/// window itself, `Some(Some(block))` one of its pane overlays, `None` anything
/// else. The input owner's check. UI thread only.
#[cfg(target_os = "macos")]
pub(crate) fn key_surface_of(win: *mut std::ffi::c_void) -> Option<Option<String>> {
    unsafe {
        let key = keywin_objc::key_window();
        if key.is_null() || win.is_null() {
            return None;
        }
        if key == win {
            return Some(None);
        }
        if keywin_objc::get(key, b"parentWindow\0") != win {
            return None;
        }
        PANE_OVERLAY_WIN_TO_BLOCK.lock().ok().and_then(|m| m.get(&(key as usize)).map(|(_, b, _)| Some(b.clone())))
    }
}

/// Who holds key status, as seen from the app window `win`, for a log line:
/// `self`, `own-overlay`, `other-overlay` (a pane overlay of another window),
/// `other-window` (another of our windows, or anything else) or `none`, with
/// whether the app is active. UI thread only. Task #50179 diagnostics: an
/// activation report says nothing about who really has the keyboard.
#[cfg(target_os = "macos")]
pub(crate) fn key_report(win: *mut std::ffi::c_void) -> String {
    unsafe {
        let key = keywin_objc::key_window();
        let app_active = keywin_objc::get_bool(keywin_objc::ns_app(), b"isActive\0");
        let who = if key.is_null() {
            "none"
        } else if key == win {
            "self"
        } else if is_tagged_pane_overlay(key) {
            if keywin_objc::get(key, b"parentWindow\0") == win { "own-overlay" } else { "other-overlay" }
        } else {
            "other-window"
        };
        format!("key={who} app_active={app_active}")
    }
}

// Identities (pointer + timestamp) of the most recent key events dispatched
// to a pane overlay, to recognise Chromium re-sending the same NSEvent (the
// matching keyUp can land in between, hence a few slots). The timestamp
// guards against a freed event's address being reused by a new one.
#[cfg(target_os = "macos")]
static RECENT_PANE_KEY_EVENTS: std::sync::Mutex<([(usize, u64); 8], usize)> =
    std::sync::Mutex::new(([(0, 0); 8], 0));

/// True if `event` is a key event recently dispatched to a pane overlay coming
/// round again (a Chromium unhandled-key re-send); otherwise records it.
/// UI thread only.
#[cfg(target_os = "macos")]
unsafe fn is_pane_key_redispatch(event: *mut std::ffi::c_void) -> bool {
    use std::ffi::c_void;
    extern "C" { fn objc_msgSend(); fn sel_registerName(n: *const i8) -> *const c_void; }
    let ts: extern "C" fn(*mut c_void, *const c_void) -> f64 =
        std::mem::transmute(objc_msgSend as *const c_void);
    let id = (event as usize, ts(event, sel_registerName(b"timestamp\0".as_ptr() as _)).to_bits());
    let Ok(mut recent) = RECENT_PANE_KEY_EVENTS.lock() else { return false };
    if recent.0.contains(&id) {
        return true;
    }
    let slot = recent.1;
    recent.0[slot] = id;
    recent.1 = (slot + 1) % recent.0.len();
    false
}

/// How close to a resizable window's border a press must be to resize it, in
/// points. AppKit's own resize zone straddles the border by a few points.
#[cfg(target_os = "macos")]
const RESIZE_BORDER_PT: f64 = 4.0;

/// True if a press at `loc` (window coordinates, points) is on the border of
/// `win` and `win` can be resized: a press AppKit must see in
/// `-[NSWindow sendEvent:]` to start a live resize. UI thread only.
#[cfg(target_os = "macos")]
unsafe fn is_on_resize_border(win: *mut std::ffi::c_void, loc_x: f64, loc_y: f64) -> bool {
    use std::ffi::c_void;
    extern "C" { fn objc_msgSend(); fn sel_registerName(n: *const i8) -> *const c_void; }
    #[repr(C)] #[derive(Copy, Clone)] struct NSRect { x: f64, y: f64, w: f64, h: f64 }
    let style: extern "C" fn(*mut c_void, *const c_void) -> usize =
        std::mem::transmute(objc_msgSend as *const c_void);
    // Resizable = 8. A full-screen window (FullScreen = 1 << 14) keeps the
    // resizable bit but has no border to drag.
    let mask = style(win, sel_registerName(b"styleMask\0".as_ptr() as _));
    if mask & 8 == 0 || mask & (1 << 14) != 0 {
        return false;
    }
    let sel_frame = sel_registerName(b"frame\0".as_ptr() as _);
    // A 32-byte struct comes back through objc_msgSend_stret on x86_64
    // (as in app/monitor.rs).
    #[cfg(target_arch = "x86_64")]
    let f = {
        extern "C" { fn objc_msgSend_stret(); }
        let frame: extern "C" fn(*mut NSRect, *mut c_void, *const c_void) =
            std::mem::transmute(objc_msgSend_stret as *const c_void);
        let mut out = NSRect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 };
        frame(&mut out, win, sel_frame);
        out
    };
    #[cfg(not(target_arch = "x86_64"))]
    let f = {
        let frame: extern "C" fn(*mut c_void, *const c_void) -> NSRect =
            std::mem::transmute(objc_msgSend as *const c_void);
        frame(win, sel_frame)
    };
    loc_x < RESIZE_BORDER_PT
        || loc_y < RESIZE_BORDER_PT
        || loc_x > f.w - RESIZE_BORDER_PT
        || loc_y > f.h - RESIZE_BORDER_PT
}


#[cfg(target_os = "macos")]
mod window_number_tasks {
    use cef::*;
    use std::sync::{mpsc, Arc, Mutex};
    wrap_task! {
        pub struct RefreshWindowNumbersTask {
            state: Arc<crate::state::AppState>,
            done: Arc<Mutex<Option<mpsc::Sender<()>>>>,
        }
        impl Task {
            fn execute(&self) {
                crate::app::macos_refresh_window_numbers(&self.state);
                if let Some(done) = self.done.lock().ok().and_then(|mut d| d.take()) {
                    let _ = done.send(());
                }
            }
        }
    }
}

/// Re-read every window's number for the tab-redock hit test
/// (`app::macos_refresh_window_numbers`), from any thread but the UI thread.
/// The receiver gets `()` once the UI thread has done it.
#[cfg(target_os = "macos")]
pub(crate) fn post_refresh_macos_window_numbers(
    state: &std::sync::Arc<crate::state::AppState>,
) -> std::sync::mpsc::Receiver<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    let done = std::sync::Arc::new(std::sync::Mutex::new(Some(tx)));
    let mut task = window_number_tasks::RefreshWindowNumbersTask::new(state.clone(), done);
    cef::post_task(cef::ThreadId::UI, Some(&mut task));
    rx
}

/// Swizzled `RenderWidgetHostViewCocoa::shouldIgnoreMouseEvent:` — always returns NO.
///
/// Chromium's implementation returns YES when `[self.window isMainWindow]` and
/// `[self.window isKeyWindow]` are both NO, causing mouseDown: to silently drop
/// the event. The main CefNSWindow is neither key nor main while the overlay holds
/// focus. Returning NO unconditionally lets the main RWHVC forward clicks to the
/// main browser renderer even while the overlay is frontmost.
#[cfg(target_os = "macos")]
pub(crate) extern "C" fn swizzled_should_ignore_mouse_event(
    _this: *mut std::ffi::c_void,
    _cmd: *const std::ffi::c_void,
    _event: *mut std::ffi::c_void,
) -> u8 {
    0
}

// Storage for NSApp::sendEvent: original IMP — diagnostic only.
#[cfg(target_os = "macos")]
pub(crate) static ORIG_NSAPP_SEND_EVENT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

// RWHVC walk cache: the last NSWindow* we walked (RWHVC_CACHE_WIN) and the
// RenderWidgetHostViewCocoa* we found (MAIN_RWHVC_PTR).  Reused for drag/up/
// right-click events so we don't re-walk the subview tree on every event.
// NOT used for routing decisions (PANE_WIN_TO_HOST is the gate).
// Cleared per-window by clear_pane_swizzle_statics.
// Raw pointer: safe because RWHVC lives for the browser lifetime.
#[cfg(target_os = "macos")]
static RWHVC_CACHE_WIN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(target_os = "macos")]
static MAIN_RWHVC_PTR:  std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// The press in progress was left to AppKit (no page view under the pointer), so
/// its drag and release are too. Set on the press, cleared on the release.
#[cfg(target_os = "macos")]
static PRESS_VIA_APPKIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Where an intercepted mouse event on a window with a pane goes: `(to AppKit,
/// the press in progress is with AppKit)`. A press or scroll (`ev_type` 1, 3, 22)
/// goes to the page view under the pointer when there is one (`page_under`) and
/// to AppKit when not; a press left to AppKit takes its drag and release with it
/// (`via_appkit` carries that between events, cleared on the release). A scroll
/// leaves `via_appkit` as it was.
#[cfg(any(target_os = "macos", test))]
fn press_route(ev_type: usize, page_under: bool, via_appkit: bool) -> (bool, bool) {
    if ev_type == 22 {
        // A scroll starts and ends nothing: a press in progress stays where it is.
        (!page_under, via_appkit)
    } else if matches!(ev_type, 1 | 3) {
        (!page_under, !page_under)
    } else {
        (via_appkit, via_appkit && !matches!(ev_type, 2 | 4))
    }
}

/// Called by `detach_browser_pane_view` each time any pane closes.
///
/// Keyed by *pane* label (unique per overlay), not window label, so two panes
/// that share a window each hold an independent entry.  The PANE_WIN_TO_HOST
/// entry for the window is removed only when no pane labels remain mapped to
/// that window pointer; PANE_LOCAL_W is cleared only when the host map empties.
///
/// It waits for each lock: an entry left behind is a pointer to a freed window.
/// No holder of these locks calls out while it holds one, so the wait is short.
#[cfg(target_os = "macos")]
pub(crate) fn clear_pane_swizzle_statics(pane_label: &str) {
    use std::sync::atomic::Ordering::Relaxed;
    let win_ptr = held(&PANE_LABEL_TO_WIN).remove(pane_label);
    if let Some(ptr) = win_ptr {
        // Only evict the host entry if no other pane on the same window remains.
        let still_live = held(&PANE_LABEL_TO_WIN).values().any(|&w| w == ptr);
        if !still_live {
            // Bound first, so the host is let go after the lock is.
            let _host = held(&PANE_WIN_TO_HOST).remove(&ptr);
            if held(&PANE_WIN_TO_HOST).is_empty() {
                PANE_LOCAL_W.store(0, Relaxed);
            }
            // Evict RWHVC cache if it was for this window.
            if RWHVC_CACHE_WIN.load(Relaxed) == ptr {
                RWHVC_CACHE_WIN.store(0, Relaxed);
                MAIN_RWHVC_PTR.store(0, Relaxed);
            }
        }
    }
    // PANE_OVERLAY_WIN_TO_BLOCK is keyed by the pane's OWN overlay window
    // pointer (unrelated to win_ptr/PANE_WIN_TO_HOST above, which key by the
    // main window) — always independently evict this pane's entry by label.
    held(&PANE_OVERLAY_WIN_TO_BLOCK).retain(|_, (label, _, _)| label != pane_label);
}
/// The lock on one of the pane maps, also after a panic elsewhere poisoned it.
#[cfg(target_os = "macos")]
fn held<T>(map: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    map.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
/// `clear_pane_swizzle_statics` for every pane of the app window `window_label`,
/// when that window is destroyed. Its panes' overlay windows go with it, and
/// closing a window doesn't detach its panes one by one, so nothing else would
/// forget them. UI thread only.
#[cfg(target_os = "macos")]
pub(crate) fn clear_window_pane_swizzle_statics(state: &crate::state::AppState, window_label: &str) {
    let panes: Vec<String> = state
        .browser_pane_overlays
        .lock()
        .iter()
        .filter(|(_, (window, _))| window == window_label)
        .map(|(pane, _)| pane.clone())
        .collect();
    for pane in &panes {
        clear_pane_swizzle_statics(pane);
    }
    if !panes.is_empty() {
        tracing::info!(window_label, panes = panes.len(), "[browser-pane] window destroyed: its panes' windows forgotten");
    }
}
#[cfg(not(target_os = "macos"))]
pub(crate) fn clear_pane_swizzle_statics(_pane_label: &str) {}

/// Swizzled NSApplication::sendEvent: — for mouse events on the main window
/// while the browser pane is open, bypasses NSWindow.sendEvent: and dispatches
/// directly to the main RenderWidgetHostViewCocoa after restoring CEF focus.
///
/// Why direct dispatch:
///   When the pane overlay is frontmost the main window loses key status.
///   NSWindow.sendEvent: has "activate-only" semantics for non-key windows:
///   it activates the window but may not forward the event to the hit view.
///   Directly calling [rwhvc mouseDown:/rightMouseDown:/etc. event] bypasses
///   this.
///
///   set_focus(1) must be called before dispatch so Blink's
///   RenderWidgetHostImpl does not drop the event (CEF calls set_focus(0) on
///   the main browser whenever the overlay gains focus).
///
/// Event types handled via direct dispatch (main window only):
///   1=leftMouseDown, 2=leftMouseUp, 3=rightMouseDown, 4=rightMouseUp,
///   6=leftMouseDragged, 7=rightMouseDragged, 22=scrollWheel
///
///   Drag events (6/7) must be intercepted because NSApp never saw the initial
///   leftMouseDown (we returned early), so its drag-tracking state is absent
///   and subsequent drag events would not be routed to the main RWHVC.
///
///   rightMouseDown/rightMouseUp (3/4) are needed for context menus: without
///   direct dispatch + set_focus(1) Blink silently drops them.
///
/// Overlay clicks (NativeWidgetMacNSWindow, pane area) are forwarded via the
/// original NSApp sendEvent: path so the pane browser handles them normally.
#[cfg(target_os = "macos")]
pub(crate) extern "C" fn swizzled_nsapp_send_event(
    this: *mut std::ffi::c_void,
    cmd: *const std::ffi::c_void,
    event: *mut std::ffi::c_void,
) {
    use std::ffi::c_void;
    extern "C" { fn objc_msgSend(); fn sel_registerName(n: *const i8) -> *const c_void; }
    extern "C" { fn object_getClass(obj: *mut c_void) -> *mut c_void; fn object_getClassName(cls: *mut c_void) -> *const i8; }
    type Id  = *mut c_void;
    type Sel = *const c_void;

    unsafe {
        let get_usize:  extern "C" fn(Id, Sel) -> usize    = std::mem::transmute(objc_msgSend as *const c_void);
        let get_id:     extern "C" fn(Id, Sel) -> Id        = std::mem::transmute(objc_msgSend as *const c_void);
        let get_obj_at: extern "C" fn(Id, Sel, usize) -> Id = std::mem::transmute(objc_msgSend as *const c_void);
        #[repr(C)] #[derive(Copy,Clone)] struct NSPoint { x: f64, y: f64 }
        let get_pt: extern "C" fn(Id, Sel) -> NSPoint       = std::mem::transmute(objc_msgSend as *const c_void);

        let sel_type = sel_registerName(b"type\0".as_ptr() as _);
        let ev_type  = get_usize(event, sel_type);

        // Event types to intercept on the main window.
        // 1=leftMouseDown  2=leftMouseUp    3=rightMouseDown  4=rightMouseUp
        // 6=leftMouseDragged  7=rightMouseDragged  22=scrollWheel
        let is_interceptable = matches!(ev_type, 1|2|3|4|6|7|22);

        if is_interceptable && PANE_LOCAL_W.load(std::sync::atomic::Ordering::Relaxed) > 0 {
            let sel_win = sel_registerName(b"window\0".as_ptr() as _);
            let sel_loc = sel_registerName(b"locationInWindow\0".as_ptr() as _);
            let sel_wn  = sel_registerName(b"windowNumber\0".as_ptr() as _);
            let win = get_id(event, sel_win);
            let loc = get_pt(event, sel_loc);

            if ev_type == 1 {
                let wnum = get_usize(event, sel_wn) as i64;
                tracing::debug!(
                    wnum, win = win as usize, loc_x = loc.x, loc_y = loc.y,
                    "[nsapp-diag] leftMouseDown → wnum={} win={:#x} loc=({:.1},{:.1})",
                    wnum, win as usize, loc.x, loc.y
                );
            }

            if !win.is_null() {
                // Skip overlay (NativeWidgetMacNSWindow = pane window).
                // Let original NSApp sendEvent: deliver pane-area events to the
                // pane browser as normal.
                let win_cls  = object_getClass(win);
                let name_ptr = object_getClassName(win_cls);
                let is_overlay = !name_ptr.is_null() &&
                    std::ffi::CStr::from_ptr(name_ptr).to_str().unwrap_or("").contains("NativeWidgetMacNSWindow");

                if !is_overlay {
                    // Only intercept events for windows that have an open pane.
                    // PANE_WIN_TO_HOST maps win_ptr → CefBrowserHost for each such
                    // window; a missing entry means this window owns no pane and
                    // its events must fall through to the original sendEvent:.
                    // So does a press on the window's border: AppKit starts a
                    // live resize from -[NSWindow sendEvent:], which the
                    // direct dispatch below skips, and the window could not be
                    // resized from its edges once it held a pane.
                    let win_usize = win as usize;
                    let in_pane_map = crate::ui_tasks::PANE_WIN_TO_HOST
                        .try_lock()
                        .map_or(false, |m| m.contains_key(&win_usize));
                    if !in_pane_map || (ev_type == 1 && is_on_resize_border(win, loc.x, loc.y)) {
                        let orig = ORIG_NSAPP_SEND_EVENT.load(std::sync::atomic::Ordering::SeqCst);
                        if orig != 0 {
                            let f: extern "C" fn(*mut c_void, *const c_void, *mut c_void) =
                                std::mem::transmute(orig);
                            f(this, cmd, event);
                        }
                        return;
                    }

                    // --- Main window event (window that owns the pane) ---
                    // Find the RWHVC to dispatch to. For leftMouseDown we walk
                    // the subview tree fresh (window may have been recreated).
                    // For all other types we reuse the cached pointer as long as
                    // the window pointer matches, to avoid walking on every drag.
                    let cached_win  = RWHVC_CACHE_WIN.load(std::sync::atomic::Ordering::Relaxed);
                    let cached_rwhvc = MAIN_RWHVC_PTR.load(std::sync::atomic::Ordering::Relaxed);

                    // A press or scroll goes to the page view under the pointer, found
                    // with a hit test each time. When there is none (a stale or hidden
                    // view, or chrome that is not a page), AppKit handles it, and the
                    // rest of that press (drag, release) follows it there.
                    let call_appkit = || {
                        let orig = ORIG_NSAPP_SEND_EVENT.load(std::sync::atomic::Ordering::SeqCst);
                        if orig != 0 {
                            let f: extern "C" fn(*mut c_void, *const c_void, *mut c_void) =
                                std::mem::transmute(orig);
                            f(this, cmd, event);
                        }
                    };
                    let by_press = matches!(ev_type, 1 | 3 | 22);
                    let under: Id = if by_press { keywin_objc::rwhvc_under(win, loc.x, loc.y) } else { std::ptr::null_mut() };
                    if ev_type == 1 {
                        tracing::info!(
                            win = win_usize, loc_x = loc.x, loc_y = loc.y, target = under as usize,
                            "[press] left press: {}",
                            if under.is_null() { "no page view under the pointer, left to AppKit" } else { "sent to the page view under the pointer" }
                        );
                    }
                    let (to_appkit, via_appkit) =
                        press_route(ev_type, !under.is_null(), PRESS_VIA_APPKIT.load(std::sync::atomic::Ordering::Relaxed));
                    PRESS_VIA_APPKIT.store(via_appkit, std::sync::atomic::Ordering::Relaxed);
                    if to_appkit {
                        call_appkit();
                        return;
                    }
                    if by_press {
                        RWHVC_CACHE_WIN.store(win_usize, std::sync::atomic::Ordering::Relaxed);
                        MAIN_RWHVC_PTR.store(under as usize, std::sync::atomic::Ordering::Relaxed);
                    }

                    let rwhvc: Id = if by_press {
                        under
                    } else if cached_win != win_usize || cached_rwhvc == 0 {
                        // Walk tree.
                        let sel_cv     = sel_registerName(b"contentView\0".as_ptr() as _);
                        let sel_subs   = sel_registerName(b"subviews\0".as_ptr() as _);
                        let sel_count  = sel_registerName(b"count\0".as_ptr() as _);
                        let sel_obj_at = sel_registerName(b"objectAtIndex:\0".as_ptr() as _);

                        let cv = get_id(win, sel_cv);
                        let mut found: Id = std::ptr::null_mut();
                        let mut stack: Vec<Id> = if cv.is_null() { vec![] } else { vec![cv] };
                        'walk: while let Some(view) = stack.pop() {
                            let vcls = object_getClass(view);
                            let vname_ptr = object_getClassName(vcls);
                            if !vname_ptr.is_null() {
                                let vname = std::ffi::CStr::from_ptr(vname_ptr).to_str().unwrap_or("");
                                if vname.contains("RenderWidgetHostViewCocoa") {
                                    found = view;
                                    break 'walk;
                                }
                            }
                            let subs = get_id(view, sel_subs);
                            if !subs.is_null() {
                                let n = get_usize(subs, sel_count);
                                for i in 0..n { stack.push(get_obj_at(subs, sel_obj_at, i)); }
                            }
                        }
                        if !found.is_null() {
                            RWHVC_CACHE_WIN.store(win_usize, std::sync::atomic::Ordering::Relaxed);
                            MAIN_RWHVC_PTR.store(found as usize, std::sync::atomic::Ordering::Relaxed);
                        }
                        found
                    } else {
                        cached_rwhvc as Id
                    };

                    if !rwhvc.is_null() {
                        // A click on the app's own UI takes the keyboard back
                        // from a pane that holds it (give_pane_overlay_key), so
                        // typing follows the click. Only on button-down; a
                        // no-op unless a pane overlay is currently key.
                        if ev_type == 1 || ev_type == 3 {
                            key_window_for_press(win);
                            reclaim_key_for_window(win);
                        }
                        // Restore main browser focus so Blink doesn't drop the
                        // event (CEF calls set_focus(0) on the main browser
                        // whenever the overlay gains focus).
                        // Not under the lock: set_focus can call back into this file.
                        let host = held(&PANE_WIN_TO_HOST).get(&win_usize).cloned();
                        if let Some(h) = host {
                            h.set_focus(1);
                        }
                        let method_name: &[u8] = match ev_type {
                            1  => b"mouseDown:\0",
                            2  => b"mouseUp:\0",
                            3  => b"rightMouseDown:\0",
                            4  => b"rightMouseUp:\0",
                            6  => b"mouseDragged:\0",
                            7  => b"rightMouseDragged:\0",
                            22 => b"scrollWheel:\0",
                            _  => b"mouseDown:\0",
                        };
                        let sel_m = sel_registerName(method_name.as_ptr() as _);
                        let dispatch_fn: extern "C" fn(Id, Sel, Id) =
                            std::mem::transmute(objc_msgSend as *const c_void);
                        if ev_type == 1 || ev_type == 3 {
                            tracing::debug!(
                                ev_type, loc_x = loc.x, loc_y = loc.y,
                                target = rwhvc as usize,
                                "[browser-pane] direct dispatch: main-win→main RWHVC ev={}",
                                ev_type
                            );
                        }
                        dispatch_fn(rwhvc, sel_m, event);
                        return;
                    }
                } else if ev_type == 1 || ev_type == 3 {
                    // A click, left or right, landed directly on a pane's own overlay window —
                    // the pane-body click that (unlike every in-DOM pane) never
                    // produces a DOM click for blockframe.tsx's selection
                    // handler to bubble-catch. Tap it here and emit
                    // `browser-pane-clicked` so the frontend selects/borders
                    // the pane exactly as the header-click path already does
                    // (browser-model.ts → refocusNode). This does NOT return —
                    // dispatch continues via the original sendEvent: call
                    // below/at function end, unchanged from before this tap
                    // existed.
                    let win_usize = win as usize;
                    let hit = PANE_OVERLAY_WIN_TO_BLOCK
                        .try_lock()
                        .ok()
                        .and_then(|m| m.get(&win_usize).cloned());
                    if let Some((_, block_id, weak_state)) = hit {
                        if let Some(state) = weak_state.upgrade() {
                            // The user clicked into the page: its window comes to the front, and the input
                            // owner gives its overlay key status at once, BEFORE the click is dispatched, so
                            // the keystrokes that follow reach the page instead of the main window (and the
                            // click itself is handled as a key-window click).
                            raise_window_of_pane(win);
                            crate::input_owner::views::pane_pointer_down(&state, &block_id);
                            // Route to the pane's ACTUAL owning window, not
                            // "main" — see the identical fix + rationale in
                            // browser_pane::hwnd's WM_LBUTTONDOWN handler
                            // (reagentx P1 on PR #2597).
                            match state.browser_pane_window_label(&block_id) {
                                Some(window_label) => {
                                    crate::events::emit_event_to_window(
                                        &state,
                                        &window_label,
                                        "browser-pane-clicked",
                                        &serde_json::json!({ "block_id": block_id }),
                                    );
                                }
                                None => {
                                    tracing::warn!(
                                        "[pane-swizzle] mouse down — no owning window label for block_id={}",
                                        block_id
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Keyboard events for a pane overlay (10=keyDown 11=keyUp 12=flagsChanged).
    unsafe {
        extern "C" { fn objc_msgSend(); fn sel_registerName(n: *const i8) -> *const c_void; }
        let get_usize: extern "C" fn(*mut c_void, *const c_void) -> usize =
            std::mem::transmute(objc_msgSend as *const c_void);
        let ev_type = get_usize(event, sel_registerName(b"type\0".as_ptr() as _));
        if matches!(ev_type, 10 | 11 | 12) {
            let win = keywin_objc::get(event, b"window\0");
            release_inactive_pane_responders();
            if is_tagged_pane_overlay(win) {
                // A key the page didn't handle comes back here from Chromium
                // (UnhandledKeyboardEventHandler → -[CommandDispatcher
                // redispatchKeyEvent:] → [NSApp sendEvent:], seen live) as the
                // SAME NSEvent. In the pane overlay that re-send is routed to
                // the page again, reported unhandled again, and re-sent
                // forever — a 100% CPU loop on any key a page ignores. The
                // re-send exists to give menu key equivalents a chance, so do
                // exactly that and stop; never route it back into the pane.
                if ev_type != 12 && is_pane_key_redispatch(event) {
                    if ev_type == 10 {
                        let menu = keywin_objc::get(keywin_objc::ns_app(), b"mainMenu\0");
                        if !menu.is_null() {
                            let pke: extern "C" fn(*mut c_void, *const c_void, *mut c_void) -> i8 =
                                std::mem::transmute(objc_msgSend as *const c_void);
                            pke(menu, sel_registerName(b"performKeyEquivalent:\0".as_ptr() as _), event);
                        }
                    }
                    return;
                }
                // Make sure the page's RenderWidgetHostViewCocoa is the first
                // responder before AppKit routes the event. Chromium Views
                // resets the overlay's first responder to the window itself
                // (seen live, right after give_pane_overlay_key), which
                // swallows every keystroke — so re-point it per event.
                let rwhvc = keywin_objc::find_rwhvc(win);
                if !rwhvc.is_null() && keywin_objc::get(win, b"firstResponder\0") != rwhvc {
                    keywin_objc::make_first_responder(win, rwhvc);
                }
            }
        }
    }

    let orig = ORIG_NSAPP_SEND_EVENT.load(std::sync::atomic::Ordering::SeqCst);
    if orig != 0 {
        let f: extern "C" fn(*mut c_void, *const c_void, *mut c_void) =
            unsafe { std::mem::transmute(orig) };
        f(this, cmd, event);
    }
}

#[cfg(test)]
mod tests {
    use super::{front_window, press_needs_key, press_route};

    #[test]
    fn a_press_on_a_window_behind_another_one_makes_it_key() {
        // Another window of the app is key.
        assert!(press_needs_key(true, false, false));
        // The app is not active (another app, or another AgentMux, is in front):
        // there is no key window of ours to compare with.
        assert!(press_needs_key(false, false, false));
        // A stale answer from a window that still looks key doesn't stop the activation.
        assert!(press_needs_key(false, true, false));
    }

    #[test]
    fn the_window_of_a_pane_overlay_in_front_is_the_one_in_front() {
        // Window 1 with its pane overlay 11 above window 2 with its overlay 22.
        assert_eq!(front_window([(11, 1), (1, 0), (22, 2), (2, 0)]), Some(1));
        // A window without a pane in front.
        assert_eq!(front_window([(2, 0), (11, 1), (1, 0)]), Some(2));
        assert_eq!(front_window([]), None);
    }

    #[test]
    fn a_press_on_the_key_window_or_with_its_own_pane_holding_key_changes_nothing() {
        assert!(!press_needs_key(true, true, false));
        // The window's own pane overlay holds key: `reclaim_key_for_window` hands it back.
        assert!(!press_needs_key(true, false, true));
    }

    #[test]
    fn a_press_without_a_page_under_it_is_left_to_appkit_through_its_release() {
        // Press with no page view under the pointer: AppKit, and the rest follows.
        assert_eq!(press_route(1, false, false), (true, true));
        assert_eq!(press_route(6, true, true), (true, true), "drag");
        assert_eq!(press_route(2, true, true), (true, false), "release ends it");
        // A scroll without a page under it is AppKit's but starts nothing.
        assert_eq!(press_route(22, false, false), (true, false));
        // And a scroll in the middle of a press changes nothing about where that press goes.
        assert_eq!(press_route(22, true, true), (false, true));
        assert_eq!(press_route(22, false, true), (true, true));
        assert_eq!(press_route(22, true, false), (false, false));
    }

    #[test]
    fn a_press_over_a_page_goes_to_it_and_clears_an_earlier_one() {
        assert_eq!(press_route(1, true, false), (false, false));
        assert_eq!(press_route(3, true, true), (false, false), "a new press replaces a stale flag");
        assert_eq!(press_route(6, true, false), (false, false), "drag of a press the page took");
        assert_eq!(press_route(2, true, false), (false, false));
    }

    #[test]
    fn a_listed_window_that_is_gone_is_never_messaged() {
        assert_eq!(super::still_windows(vec![0x10, 0x20, 0x30], &[0x30, 0x40, 0x10]), vec![0x10, 0x30]);
        assert!(super::still_windows(vec![0x10], &[]).is_empty());
    }

    /// The pane maps, with two panes in window 0xa0 and one in 0xb0. One test, since the maps are the app's own.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_closed_pane_leaves_no_pointer_behind_even_when_a_map_is_busy() {
        use super::{clear_pane_swizzle_statics, held, MAIN_RWHVC_PTR, PANE_LABEL_TO_WIN, PANE_OVERLAY_WIN_TO_BLOCK, RWHVC_CACHE_WIN};
        use std::sync::atomic::Ordering::Relaxed;
        for (pane, win, overlay) in [("t-a1", 0xa0, 0xa1), ("t-a2", 0xa0, 0xa2), ("t-b1", 0xb0, 0xb1)] {
            held(&PANE_LABEL_TO_WIN).insert(pane.into(), win);
            held(&PANE_OVERLAY_WIN_TO_BLOCK).insert(overlay, (pane.into(), format!("block-{pane}"), std::sync::Weak::new()));
        }
        RWHVC_CACHE_WIN.store(0xa0, Relaxed);
        MAIN_RWHVC_PTR.store(0xaa, Relaxed);
        let overlays = || {
            let mut listed: Vec<usize> = held(&PANE_OVERLAY_WIN_TO_BLOCK).keys().copied().collect();
            listed.sort_unstable();
            listed
        };

        clear_pane_swizzle_statics("t-a1");
        assert_eq!(overlays(), vec![0xa2, 0xb1]);
        assert_eq!(MAIN_RWHVC_PTR.load(Relaxed), 0xaa, "the window still has a pane");

        // Another thread has the map: the removal waits for it instead of being skipped.
        let busy = held(&PANE_OVERLAY_WIN_TO_BLOCK);
        let closing = std::thread::spawn(|| clear_pane_swizzle_statics("t-a2"));
        std::thread::sleep(std::time::Duration::from_millis(50));
        drop(busy);
        closing.join().unwrap();
        assert_eq!(overlays(), vec![0xb1]);
        assert_eq!((RWHVC_CACHE_WIN.load(Relaxed), MAIN_RWHVC_PTR.load(Relaxed)), (0, 0), "the window's page view goes with its last pane");

        clear_pane_swizzle_statics("t-b1");
        clear_pane_swizzle_statics("t-b1");
        assert!(overlays().is_empty() && held(&PANE_LABEL_TO_WIN).is_empty());
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Native macOS menu bar — Phase 1 of
// docs/specs/SPEC_MACOS_NATIVE_MENU_BAR_2026-06-03.md.
//
// Built with raw libobjc FFI, matching the macOS shims in main.rs (no .m /
// build.rs change). Two kinds of item:
//
//   * STANDARD items (Edit: undo/redo/cut/copy/paste/select-all; App:
//     hide/quit; Window: minimize/zoom) use AppKit's standard selectors with a
//     nil target, so AppKit routes them to the first responder — the focused
//     CEF web view. This is what makes ⌘C/⌘V/⌘Z/⌘A work reliably in the web
//     inputs, and why it's the load-bearing reason for a native Edit menu.
//   * CUSTOM items dispatch `menu:invoke {commandId}` to the host frontend
//     renderers; the focused window runs it through the shared `commandRegistry`
//     (frontend/app/store/command-registry.ts). An item shows the key the
//     shortcut table gives its command: the app pushes them (`set_menu_keys`,
//     client/menu_keys.rs) and `apply_menu_keys` puts each on the item with the
//     same command id, so the menu follows the person's own keybindings.

#![cfg(target_os = "macos")]

use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use agentmux_common::quit_question;

use crate::client::menu_keys::{self, MenuKey};
use crate::state::AppState;

type Id = *mut c_void;
type Sel = *const c_void;
type Class = *mut c_void;

extern "C" {
    fn objc_getClass(name: *const c_char) -> Class;
    fn objc_allocateClassPair(superclass: Class, name: *const c_char, extra: usize) -> Class;
    fn objc_registerClassPair(cls: Class);
    fn class_addMethod(cls: Class, sel: Sel, imp: usize, types: *const c_char) -> u8;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_msgSend();
}

// NSEventModifierFlags.
const MOD_CMD: u64 = 1 << 20;
const MOD_SHIFT: u64 = 1 << 17;
const MOD_OPT: u64 = 1 << 19;

// AppState handle for the menu action (a bare C function with no captured env).
static MENU_STATE: OnceLock<Arc<AppState>> = OnceLock::new();

/// The menu's target object (an `Id`), once the menu is built: the way to reach the main thread from the key push.
static MENU_TARGET: AtomicUsize = AtomicUsize::new(0);

#[inline]
unsafe fn class(name: &[u8]) -> Class {
    objc_getClass(name.as_ptr() as *const c_char)
}
#[inline]
unsafe fn sel(name: &[u8]) -> Sel {
    sel_registerName(name.as_ptr() as *const c_char)
}
#[inline]
unsafe fn msg(recv: Id, s: Sel) -> Id {
    let f: extern "C" fn(Id, Sel) -> Id = std::mem::transmute(objc_msgSend as *const c_void);
    f(recv, s)
}
#[inline]
unsafe fn msg_id(recv: Id, s: Sel, a: Id) -> Id {
    let f: extern "C" fn(Id, Sel, Id) -> Id = std::mem::transmute(objc_msgSend as *const c_void);
    f(recv, s, a)
}
unsafe fn nsstr(s: &str) -> Id {
    let c = CString::new(s).unwrap_or_default();
    let f: extern "C" fn(Class, Sel, *const c_char) -> Id =
        std::mem::transmute(objc_msgSend as *const c_void);
    f(class(b"NSString\0"), sel(b"stringWithUTF8String:\0"), c.as_ptr())
}

/// `agentmuxMenuInvoke:` — the action for every custom menu item. Reads the
/// item's `representedObject` (the command id) and broadcasts `menu:invoke` to
/// the host frontends; the focused window runs the command.
unsafe extern "C" fn menu_invoke(_self: Id, _cmd: Sel, sender: Id) {
    if sender.is_null() {
        return;
    }
    let rep = msg(sender, sel(b"representedObject\0"));
    if rep.is_null() {
        return;
    }
    let utf8: extern "C" fn(Id, Sel) -> *const c_char =
        std::mem::transmute(objc_msgSend as *const c_void);
    let cstr = utf8(rep, sel(b"UTF8String\0"));
    if cstr.is_null() {
        return;
    }
    let cmd = CStr::from_ptr(cstr).to_string_lossy().into_owned();
    // Whether a key press or a click ran the item: a chord the item shows is handled once, here or by the page.
    let app = msg(class(b"NSApplication\0") as Id, sel(b"sharedApplication\0"));
    let event = msg(app, sel(b"currentEvent\0"));
    let kind: u64 = if event.is_null() {
        0
    } else {
        let f: extern "C" fn(Id, Sel) -> u64 = std::mem::transmute(objc_msgSend as *const c_void);
        f(event, sel(b"type\0"))
    };
    // NSEventTypeKeyDown is 10.
    tracing::info!(command = %cmd, by_key = (kind == 10), "menu item invoked");
    match MENU_STATE.get() {
        Some(state) => crate::events::emit_event_to_top_level_windows(
            state,
            "menu:invoke",
            &serde_json::json!({ "commandId": cmd }),
        ),
        None => tracing::warn!(command = %cmd, "menu:invoke before MENU_STATE set"),
    }
}

/// `[NSApp terminate:nil]`, which the Quit item sent before it asked. Main thread only.
unsafe fn terminate_app() {
    let app = msg(class(b"NSApplication\0") as Id, sel(b"sharedApplication\0"));
    msg_id(app, sel(b"terminate:\0"), std::ptr::null_mut());
}

/// The same from another thread: AppKit only quits from the main thread.
unsafe fn terminate_app_on_main_thread() {
    let app = msg(class(b"NSApplication\0") as Id, sel(b"sharedApplication\0"));
    let perform: extern "C" fn(Id, Sel, Sel, Id, u8) = std::mem::transmute(objc_msgSend as *const c_void);
    perform(app, sel(b"performSelectorOnMainThread:withObject:waitUntilDone:\0"), sel(b"terminate:\0"), std::ptr::null_mut(), 0);
}

/// How long the launcher has to send the quit back before the host quits itself.
const LAUNCHER_ANSWER: std::time::Duration = std::time::Duration::from_secs(5);

/// The person said quit. The launcher carries it out, as for its menu bar icon's Quit, so it knows the host's exit was
/// asked for: an exit it was not told about is a vanished window, and the app comes back. Without a launcher (a dev
/// host), `terminate:` as before.
fn quit_as_asked(state: &Arc<AppState>) {
    if !crate::launcher_ipc::report_quit_asked() {
        unsafe { terminate_app_on_main_thread() };
        return;
    }
    let state = state.clone();
    std::thread::spawn(move || {
        std::thread::sleep(LAUNCHER_ANSWER);
        if !state.is_quitting() {
            tracing::warn!("quit: the launcher did not answer; quitting from the host");
            if let Err(e) = crate::commands::window::quit_app(&state) {
                tracing::warn!("quit: {e}");
            }
        }
    });
}

/// Set once a quit has been let through, so the `terminate:` it ends in does not ask again.
static QUIT_ALLOWED: AtomicBool = AtomicBool::new(false);

/// Puts `question` to the person, one dialog for this AgentMux's two processes. True when there is nothing to ask;
/// when no dialog can be shown, true only if nothing is unsaved.
fn person_says_quit(endpoint: &str, question: Option<quit_question::Question>) -> bool {
    let Some(q) = question else { return true };
    tracing::info!("quit: {} of {} agents working, {} files unsaved; asking", q.working.len(), q.agents, q.unsaved);
    quit_question::goes_ahead_once(endpoint, &q, quit_question::confirm_macos, log_quit)
}

fn log_quit(line: &str) {
    tracing::warn!("{line}");
}

/// `agentmuxMenuQuit:` — the app menu's Quit and ⌘Q. They stop every agent, and used to go straight
/// to `terminate:`; now they ask first, as the tray's Quit does, when an agent is in the middle of a
/// turn and the close warning is on, or an Editor file is unsaved (srv decides: `GET /agentmux/quit-question`). The question is
/// asked off the main thread, so the windows keep painting while the dialog is open; a second Quit
/// meanwhile is dropped. A quit already under way (an agreed upgrade restart, the tray's Quit) is
/// not asked again. No answer from srv quits as before.
unsafe extern "C" fn menu_quit(_self: Id, _cmd: Sel, _sender: Id) {
    static ASKING: AtomicBool = AtomicBool::new(false);
    let Some(state) = MENU_STATE.get().cloned() else {
        terminate_app();
        return;
    };
    if state.is_quitting() {
        terminate_app();
        return;
    }
    if ASKING.swap(true, Ordering::SeqCst) {
        tracing::info!("quit: already asking about a quit");
        return;
    }
    let (endpoint, key) = (state.backend_endpoints.lock().web_endpoint.clone(), state.auth_key.lock().clone());
    let spawned = std::thread::Builder::new().name("agentmux-quit-ask".into()).spawn(move || {
        let go = person_says_quit(&endpoint, quit_question::ask_srv(&endpoint, &key));
        ASKING.store(false, Ordering::SeqCst);
        if go {
            QUIT_ALLOWED.store(true, Ordering::SeqCst);
            quit_as_asked(&state);
        }
    });
    if spawned.is_err() {
        ASKING.store(false, Ordering::SeqCst);
        terminate_app();
    }
}

/// A Rust string from an `NSString`; `None` for nil.
unsafe fn string_of(s: Id) -> Option<String> {
    if s.is_null() {
        return None;
    }
    let utf8: extern "C" fn(Id, Sel) -> *const c_char = std::mem::transmute(objc_msgSend as *const c_void);
    let c = utf8(s, sel(b"UTF8String\0"));
    if c.is_null() {
        None
    } else {
        Some(CStr::from_ptr(c).to_string_lossy().into_owned())
    }
}

/// Puts each key of `keys` on the item of `menu` (and its submenus) whose command it is, and takes the key off an
/// item whose command has none. Only items that run a command (they carry its id) are touched: the standard
/// items and Quit keep their own keys. Returns how many items now show a key. Main thread only.
unsafe fn set_keys_in(menu: Id, keys: &[MenuKey]) -> usize {
    let count_of: extern "C" fn(Id, Sel) -> usize = std::mem::transmute(objc_msgSend as *const c_void);
    let object_at: extern "C" fn(Id, Sel, usize) -> Id = std::mem::transmute(objc_msgSend as *const c_void);
    let set_mask: extern "C" fn(Id, Sel, u64) = std::mem::transmute(objc_msgSend as *const c_void);
    let items = msg(menu, sel(b"itemArray\0"));
    let mut shown = 0;
    for i in 0..count_of(items, sel(b"count\0")) {
        let item = object_at(items, sel(b"objectAtIndex:\0"), i);
        let submenu = msg(item, sel(b"submenu\0"));
        if !submenu.is_null() {
            shown += set_keys_in(submenu, keys);
        }
        let Some(command) = string_of(msg(item, sel(b"representedObject\0"))) else { continue };
        let key = keys.iter().find(|k| k.command == command);
        msg_id(item, sel(b"setKeyEquivalent:\0"), nsstr(key.map_or("", |k| k.key.as_str())));
        set_mask(item, sel(b"setKeyEquivalentModifierMask:\0"), key.map_or(0, MenuKey::mask));
        shown += usize::from(key.is_some());
    }
    shown
}

/// `agentmuxMenuApplyKeys:` — runs on the main thread: shows the keys the app last pushed.
unsafe extern "C" fn menu_apply_keys(_self: Id, _cmd: Sel, _arg: Id) {
    let app = msg(class(b"NSApplication\0") as Id, sel(b"sharedApplication\0"));
    let main = msg(app, sel(b"mainMenu\0"));
    if !main.is_null() {
        let keys = menu_keys::current();
        tracing::info!(pushed = keys.len(), shown = set_keys_in(main, &keys), "macOS menu: keys applied");
    }
}

/// The app pushed new keys (any thread): have the menu show them. Before the menu exists, `install_menu_bar`
/// shows what has been pushed by then.
pub fn apply_menu_keys() {
    unsafe {
        let target = MENU_TARGET.load(Ordering::SeqCst) as Id;
        if target.is_null() {
            return;
        }
        let perform: extern "C" fn(Id, Sel, Sel, Id, u8) = std::mem::transmute(objc_msgSend as *const c_void);
        perform(target, sel(b"performSelectorOnMainThread:withObject:waitUntilDone:\0"), sel(b"agentmuxMenuApplyKeys:\0"), std::ptr::null_mut(), 0);
    }
}

/// Build (once) the shared target object that owns `agentmuxMenuInvoke:`.
/// Leaked on purpose — it lives for the process lifetime.
unsafe fn make_target() -> Id {
    let name = b"AgentMuxMenuTarget\0";
    let mut cls = class(name);
    if cls.is_null() {
        cls = objc_allocateClassPair(class(b"NSObject\0"), name.as_ptr() as *const c_char, 0);
        // -(void)agentmuxMenuInvoke:(id)sender  →  "v@:@"
        let imp: unsafe extern "C" fn(Id, Sel, Id) = menu_invoke;
        class_addMethod(
            cls,
            sel(b"agentmuxMenuInvoke:\0"),
            imp as usize,
            b"v@:@\0".as_ptr() as *const c_char,
        );
        // -(void)agentmuxMenuQuit:(id)sender  →  "v@:@"
        let quit_imp: unsafe extern "C" fn(Id, Sel, Id) = menu_quit;
        class_addMethod(
            cls,
            sel(b"agentmuxMenuQuit:\0"),
            quit_imp as usize,
            b"v@:@\0".as_ptr() as *const c_char,
        );
        // -(void)agentmuxMenuReplyQuit:(id)go  →  "v@:@"
        let reply_imp: unsafe extern "C" fn(Id, Sel, Id) = menu_reply_quit;
        class_addMethod(
            cls,
            sel(b"agentmuxMenuReplyQuit:\0"),
            reply_imp as usize,
            b"v@:@\0".as_ptr() as *const c_char,
        );
        // -(void)agentmuxMenuApplyKeys:(id)unused  →  "v@:@"
        let keys_imp: unsafe extern "C" fn(Id, Sel, Id) = menu_apply_keys;
        class_addMethod(
            cls,
            sel(b"agentmuxMenuApplyKeys:\0"),
            keys_imp as usize,
            b"v@:@\0".as_ptr() as *const c_char,
        );
        objc_registerClassPair(cls);
    }
    msg(msg(cls as Id, sel(b"alloc\0")), sel(b"init\0"))
}

// AppState handle for the reopen handler (a bare C function with no captured
// env — same pattern as MENU_STATE above).
static REOPEN_STATE: OnceLock<Arc<AppState>> = OnceLock::new();

/// `applicationShouldHandleReopen:hasVisibleWindows:` — the NSApplicationDelegate
/// method AppKit invokes when macOS re-activates the already-running app
/// (Dock single-click, Finder double-click, `open` without `-n`).
///
/// Behaviour follows the standard macOS convention:
/// - `hasVisibleWindows = YES` (Dock click with a visible window): bring the
///   main window to front rather than opening a new one.
/// - `hasVisibleWindows = NO` (all windows hidden/minimised): open a new
///   window (same action as the Windows relaunch forward).
///
/// Returns **NO**: we've handled the event; AppKit must not also run its own
/// default reopen on top of ours.
///
/// Why the delegate, not a raw `kAEReopenApplication` `NSAppleEventManager`
/// handler (the previous attempt): Chromium re-registers its own AE handler
/// after ours, so the raw handler never fired. The delegate method is invoked
/// by AppKit's dispatch and can't be lost to a registration race. Whether
/// Chromium's NSApp routes reopen through the delegate at all is confirmed by
/// the `reopen-hook:fired` log line below. See SPEC_MACOS_LAUNCH_COHERENCE.
///
/// Signature: `-(BOOL)applicationShouldHandleReopen:(NSApplication*)sender
/// hasVisibleWindows:(BOOL)flag` → type encoding `c@:@c` (BOOL = signed char).
unsafe extern "C" fn should_handle_reopen(
    _self: Id,
    _cmd: Sel,
    _app: Id,
    _has_visible_windows: u8,
) -> u8 {
    match REOPEN_STATE.get() {
        Some(state) => {
            if _has_visible_windows != 0 {
                // Visible window exists — focus it (standard Dock single-click).
                // post_focus_window is non-blocking and safe to call from the
                // AppKit main thread.
                crate::ui_tasks::post_focus_window(state, "main");
                tracing::info!("reopen-hook:fired proc=host — focused main window (hasVisibleWindows=YES)");
            } else {
                // No visible windows — open a new one.
                match crate::commands::window::open_new_window(state, &serde_json::Value::Null) {
                    Ok(_) => tracing::info!("reopen-hook:fired proc=host — opened new window (hasVisibleWindows=NO)"),
                    Err(e) => tracing::warn!(error = %e, "reopen-hook:fired proc=host — open_new_window failed"),
                }
            }
        }
        None => tracing::warn!("reopen-hook fired before REOPEN_STATE was set"),
    }
    0 // NO — handled; AppKit must not also run its default reopen
}

/// Long enough for the report to the launcher to leave this process before AppKit ends it.
const REPORT_FLUSH: std::time::Duration = std::time::Duration::from_millis(200);

const TERMINATE_CANCEL: usize = 0;
const TERMINATE_NOW: usize = 1;
const TERMINATE_LATER: usize = 2;

/// `-(NSApplicationTerminateReply)applicationShouldTerminate:(NSApplication*)sender` (`Q@:@`). AppKit asks on every
/// `terminate:`: the Dock's Quit, logout and shutdown, which pass no menu. They get the same question as ⌘Q: AppKit is
/// told to wait while the person answers, and "keep running" cancels the quit (and with it a logout or restart), as
/// does having no way to ask while files are unsaved.
unsafe extern "C" fn should_terminate(_self: Id, _cmd: Sel, _app: Id) -> usize {
    let Some(state) = REOPEN_STATE.get() else { return TERMINATE_NOW };
    if !state.is_quitting() && !QUIT_ALLOWED.load(Ordering::SeqCst) {
        let (endpoint, key) = (state.backend_endpoints.lock().web_endpoint.clone(), state.auth_key.lock().clone());
        if let Some(question) = quit_question::ask_srv(&endpoint, &key) {
            if ask_then_answer_terminate(state.clone(), endpoint, question.clone()) {
                return TERMINATE_LATER;
            }
            if !quit_question::goes_unasked(&question, "couldn't start a thread to ask on", log_quit) {
                return TERMINATE_CANCEL;
            }
        }
    }
    announce_exit(state);
    TERMINATE_NOW
}

/// The exit after `terminate:` is code 0, which the launcher reads as a vanished window unless it was told. So save
/// the windows as a quit does, then tell it.
fn announce_exit(state: &Arc<AppState>) {
    if !state.is_quitting() {
        crate::commands::window::save_windows_for_quit(state);
    }
    if crate::launcher_ipc::report_quit_asked() {
        std::thread::sleep(REPORT_FLUSH);
    }
}

/// Asks off the main thread, then answers the waiting `terminate:`. False when it can't ask.
fn ask_then_answer_terminate(state: Arc<AppState>, endpoint: String, question: quit_question::Question) -> bool {
    static PENDING: AtomicBool = AtomicBool::new(false);
    if PENDING.swap(true, Ordering::SeqCst) {
        return true;
    }
    let spawned = std::thread::Builder::new().name("agentmux-quit-ask".into()).spawn(move || {
        let go = person_says_quit(&endpoint, Some(question));
        if go {
            QUIT_ALLOWED.store(true, Ordering::SeqCst);
            announce_exit(&state);
        }
        PENDING.store(false, Ordering::SeqCst);
        unsafe { answer_terminate(go) };
    });
    if spawned.is_err() {
        PENDING.store(false, Ordering::SeqCst);
    }
    spawned.is_ok()
}

/// Answers a `terminate:` that was told to wait, from any thread.
unsafe fn answer_terminate(go: bool) {
    let target = make_target();
    let perform: extern "C" fn(Id, Sel, Sel, Id, u8) = std::mem::transmute(objc_msgSend as *const c_void);
    // The argument is retained until the call runs, so it must be an object: the target for yes, nil for no.
    let arg = if go { target } else { std::ptr::null_mut() };
    perform(target, sel(b"performSelectorOnMainThread:withObject:waitUntilDone:\0"), sel(b"agentmuxMenuReplyQuit:\0"), arg, 0);
}

/// `agentmuxMenuReplyQuit:` — main thread: tells AppKit whether the waiting quit goes ahead.
unsafe extern "C" fn menu_reply_quit(_self: Id, _cmd: Sel, go: Id) {
    let app = msg(class(b"NSApplication\0") as Id, sel(b"sharedApplication\0"));
    let reply: extern "C" fn(Id, Sel, u8) = std::mem::transmute(objc_msgSend as *const c_void);
    reply(app, sel(b"replyToApplicationShouldTerminate:\0"), u8::from(!go.is_null()));
}

/// Install the reopen handler by wiring `applicationShouldHandleReopen:` onto
/// the NSApp delegate. If CEF set no delegate, install a dedicated one; if a
/// delegate already exists, add/swizzle the method onto its class so the call
/// still reaches us. Raw libobjc; must run on the main thread after
/// `cef::initialize` (NSApplication exists by then).
pub fn install_reopen_handler(state: Arc<AppState>) {
    let _ = REOPEN_STATE.set(state);
    unsafe {
        extern "C" {
            fn object_getClass(obj: Id) -> Class;
            fn class_getInstanceMethod(cls: Class, sel: Sel) -> *mut c_void;
            fn method_setImplementation(m: *mut c_void, imp: *const c_void) -> *const c_void;
        }
        let imp: unsafe extern "C" fn(Id, Sel, Id, u8) -> u8 = should_handle_reopen;
        let sel_reopen = sel(b"applicationShouldHandleReopen:hasVisibleWindows:\0");
        let types = b"c@:@c\0".as_ptr() as *const c_char;

        let quit_imp: unsafe extern "C" fn(Id, Sel, Id) -> usize = should_terminate;
        let sel_quit = sel(b"applicationShouldTerminate:\0");
        let quit_types = b"Q@:@\0".as_ptr() as *const c_char;

        // Add/override the method onto a class WITHOUT mutating an inherited
        // superclass IMP. `class_getInstanceMethod` also returns *inherited*
        // methods, so swizzling its result with `method_setImplementation` could
        // rewrite a superclass's shared IMP. `class_addMethod` is safe: it adds
        // an override on THIS class only when the selector isn't already
        // *directly* implemented here (any inherited impl is shadowed, not
        // mutated), and returns false only when the class implements it directly
        // — in which case the method is guaranteed to be the class's own and we
        // replace its IMP. (reagent P2 on PR #1572.)
        let hook_class = |cls: Class, what: &str| {
            if class_addMethod(cls, sel_quit, quit_imp as usize, quit_types) == 0 {
                let m = class_getInstanceMethod(cls, sel_quit);
                if !m.is_null() {
                    method_setImplementation(m, quit_imp as *const c_void);
                }
            }
            if class_addMethod(cls, sel_reopen, imp as usize, types) != 0 {
                tracing::info!("reopen-hook: added applicationShouldHandleReopen override to {}", what);
            } else {
                let m = class_getInstanceMethod(cls, sel_reopen);
                if !m.is_null() {
                    method_setImplementation(m, imp as *const c_void);
                    tracing::info!("reopen-hook: swizzled own applicationShouldHandleReopen on {}", what);
                }
            }
        };

        let app = msg(class(b"NSApplication\0") as Id, sel(b"sharedApplication\0"));
        if app.is_null() {
            tracing::warn!("reopen-hook: sharedApplication nil; handler not installed");
            return;
        }
        let current_delegate = msg(app, sel(b"delegate\0"));
        if current_delegate.is_null() {
            // No delegate — install a dedicated one implementing only the reopen method.
            let name = b"AgentMuxReopenDelegate\0";
            let mut dcls = class(name);
            if dcls.is_null() {
                dcls = objc_allocateClassPair(class(b"NSObject\0"), name.as_ptr() as *const c_char, 0);
                class_addMethod(dcls, sel_reopen, imp as usize, types);
                class_addMethod(dcls, sel_quit, quit_imp as usize, quit_types);
                objc_registerClassPair(dcls);
            }
            // Leaked on purpose: the delegate lives for the process lifetime.
            let delegate = msg(msg(dcls as Id, sel(b"alloc\0")), sel(b"init\0"));
            let set_del: extern "C" fn(Id, Sel, Id) =
                std::mem::transmute(objc_msgSend as *const c_void);
            set_del(app, sel(b"setDelegate:\0"), delegate);
            tracing::info!("reopen-hook: installed dedicated reopen delegate (NSApp had none)");
        } else {
            // A delegate already exists — hook the method onto its class.
            hook_class(object_getClass(current_delegate), "existing NSApp delegate class");
        }
    }
}

unsafe fn new_menu(title: &str) -> Id {
    let alloc = msg(class(b"NSMenu\0") as Id, sel(b"alloc\0"));
    msg_id(alloc, sel(b"initWithTitle:\0"), nsstr(title))
}

unsafe fn new_item(title: &str, key: &str, mask: u64) -> Id {
    let alloc = msg(class(b"NSMenuItem\0") as Id, sel(b"alloc\0"));
    let init: extern "C" fn(Id, Sel, Id, Sel, Id) -> Id =
        std::mem::transmute(objc_msgSend as *const c_void);
    let item = init(
        alloc,
        sel(b"initWithTitle:action:keyEquivalent:\0"),
        nsstr(title),
        std::ptr::null(), // action set later (or nil for submenu headers)
        nsstr(key),
    );
    if mask != 0 {
        let set_mask: extern "C" fn(Id, Sel, u64) =
            std::mem::transmute(objc_msgSend as *const c_void);
        set_mask(item, sel(b"setKeyEquivalentModifierMask:\0"), mask);
    }
    item
}

/// Add a top-level submenu to the main menu; returns the submenu to populate.
unsafe fn add_submenu(main: Id, title: &str) -> Id {
    let header = new_item(title, "", 0);
    let sub = new_menu(title);
    msg_id(header, sel(b"setSubmenu:\0"), sub);
    msg_id(main, sel(b"addItem:\0"), header);
    sub
}

/// Standard item: nil target → AppKit routes the selector to the first responder.
unsafe fn add_std(menu: Id, title: &str, selector: &[u8], key: &str, mask: u64) {
    let item = new_item(title, key, mask);
    let set_action: extern "C" fn(Id, Sel, Sel) =
        std::mem::transmute(objc_msgSend as *const c_void);
    set_action(item, sel(b"setAction:\0"), sel(selector));
    msg_id(menu, sel(b"addItem:\0"), item);
}

/// Custom item: dispatches `menu:invoke {commandId}` to the focused frontend.
unsafe fn add_cmd(menu: Id, target: Id, title: &str, command_id: &str, key: &str, mask: u64) {
    let item = new_item(title, key, mask);
    let set_action: extern "C" fn(Id, Sel, Sel) =
        std::mem::transmute(objc_msgSend as *const c_void);
    set_action(item, sel(b"setAction:\0"), sel(b"agentmuxMenuInvoke:\0"));
    msg_id(item, sel(b"setTarget:\0"), target);
    msg_id(item, sel(b"setRepresentedObject:\0"), nsstr(command_id));
    msg_id(menu, sel(b"addItem:\0"), item);
}

/// The Quit item: `agentmuxMenuQuit:` on our own target, so the question can come first.
unsafe fn add_quit(menu: Id, target: Id, title: &str, key: &str, mask: u64) {
    let item = new_item(title, key, mask);
    let set_action: extern "C" fn(Id, Sel, Sel) =
        std::mem::transmute(objc_msgSend as *const c_void);
    set_action(item, sel(b"setAction:\0"), sel(b"agentmuxMenuQuit:\0"));
    msg_id(item, sel(b"setTarget:\0"), target);
    msg_id(menu, sel(b"addItem:\0"), item);
}

unsafe fn add_sep(menu: Id) {
    let sep = msg(class(b"NSMenuItem\0") as Id, sel(b"separatorItem\0"));
    msg_id(menu, sel(b"addItem:\0"), sep);
}

/// Install the native macOS menu bar. Must run AFTER `cef::initialize` (the
/// `NSApplication` instance exists by then) and after `set_macos_app_display_name`
/// (the app-menu title follows the process name).
pub fn install_menu_bar(state: Arc<AppState>) {
    unsafe { install_inner(state) }
}

unsafe fn install_inner(state: Arc<AppState>) {
    let _ = MENU_STATE.set(state);
    let target = make_target();
    let name = if agentmux_common::is_dev_self() { "AgentMux DEV" } else { "AgentMux" };

    let main = new_menu("MainMenu");

    // ── App menu (AppKit titles it from the process name; item labels use it) ──
    let app_menu = add_submenu(main, name);
    // The Settings pane, as the palette's Settings and Cmd+, open it (not the settings file).
    add_cmd(app_menu, target, "Settings…", "app:settings", "", 0);
    add_cmd(app_menu, target, "Connectors…", "app:connectors", "", 0);
    add_cmd(app_menu, target, "Mind…", "app:memory", "", 0);
    add_sep(app_menu);
    // Docs live here (no "Help" menu — see the SCTSearchManager note below).
    add_cmd(app_menu, target, &format!("{name} Help"), "help:docs", "", 0);
    add_sep(app_menu);
    add_std(app_menu, &format!("Hide {name}"), b"hide:\0", "h", MOD_CMD);
    add_std(app_menu, "Hide Others", b"hideOtherApplications:\0", "h", MOD_CMD | MOD_OPT);
    add_std(app_menu, "Show All", b"unhideAllApplications:\0", "", 0);
    add_sep(app_menu);
    // Not `terminate:` straight: Quit and ⌘Q ask first when an agent is mid-turn (`menu_quit`).
    add_quit(app_menu, target, &format!("Quit {name}"), "q", MOD_CMD);

    // ── File ──
    let file = add_submenu(main, "File");
    add_cmd(file, target, "New Tab", "tab:new", "", 0);
    add_cmd(file, target, "New Window", "window:new", "", 0);
    add_sep(file);
    add_cmd(file, target, "Close Tab", "tab:close", "", 0);
    add_cmd(file, target, "Close Window", "window:close", "", 0);

    // ── Edit (standard selectors — the editing-in-web-inputs win) ──
    let edit = add_submenu(main, "Edit");
    add_std(edit, "Undo", b"undo:\0", "z", MOD_CMD);
    add_std(edit, "Redo", b"redo:\0", "z", MOD_CMD | MOD_SHIFT);
    add_sep(edit);
    add_std(edit, "Cut", b"cut:\0", "x", MOD_CMD);
    add_std(edit, "Copy", b"copy:\0", "c", MOD_CMD);
    add_std(edit, "Paste", b"paste:\0", "v", MOD_CMD);
    add_std(edit, "Select All", b"selectAll:\0", "a", MOD_CMD);

    // ── View ──
    let view = add_submenu(main, "View");
    add_cmd(view, target, "Command Palette…", "view:command-palette", "", 0);
    add_sep(view);
    add_cmd(view, target, "Zoom In", "view:zoom:in", "", 0);
    add_cmd(view, target, "Zoom Out", "view:zoom:out", "", 0);
    add_cmd(view, target, "Actual Size", "view:zoom:reset", "", 0);
    // The item is static, so it is decided when the app starts; the command
    // behind it is gated live either way (dev_mode.rs).
    if crate::dev_mode::dev_mode_on() {
        add_sep(view);
        add_cmd(view, target, "Toggle DevTools", "dev:devtools", "", 0);
    }

    // ── Window (standard + tab nav) ──
    let window = add_submenu(main, "Window");
    // No ⌘M key equivalent in Phase 1: AppKit's performKeyEquivalent: would
    // consume ⌘M before the web content, stealing it from the existing
    // magnify-pane shortcut (keymodel.ts `Cmd:m`). The standard ⌘M→Minimize
    // assignment lands in Phase 2, together with the magnify→⌃⌘M remap and the
    // keymodel cession (see SPEC_MACOS_NATIVE_MENU_BAR_2026-06-03 §4).
    add_std(window, "Minimize", b"performMiniaturize:\0", "", 0);
    add_std(window, "Zoom", b"performZoom:\0", "", 0);
    add_sep(window);
    add_cmd(window, target, "Next Tab", "tab:next", "", 0);
    add_cmd(window, target, "Previous Tab", "tab:prev", "", 0);

    // NOTE: no dedicated "Help" menu in Phase 1. AppKit auto-attaches a
    // Spotlight Help-search field (`SCTSearchManager`) to any menu titled
    // "Help"; in the bundle-less dev binary that machinery segfaults loading
    // its nib (EXC_BAD_ACCESS) the moment the menu bar is clicked. The docs
    // item lives in the AgentMux app menu instead. A proper Help menu can
    // return in Phase 2 once verified against a packaged .app (where the nib
    // resources exist). See SPEC_MACOS_NATIVE_MENU_BAR_2026-06-03.

    // Install + register the Windows menu (auto window list / Bring-All-to-Front).
    let app = msg(class(b"NSApplication\0") as Id, sel(b"sharedApplication\0"));
    msg_id(app, sel(b"setMainMenu:\0"), main);
    msg_id(app, sel(b"setWindowsMenu:\0"), window);

    // The keys the app pushed before the menu was there; from now on a push finds the target.
    let keys = menu_keys::current();
    tracing::info!(pushed = keys.len(), shown = set_keys_in(main, &keys), "macOS menu: keys applied at install");
    MENU_TARGET.store(target as usize, Ordering::SeqCst);

    tracing::info!("macOS: installed native menu bar (SPEC menu-bar Phase 1)");
}

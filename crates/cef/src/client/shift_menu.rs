// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Shift+right-click always opens the pane's own menu, even on a page that
//! handles its own right-click (messengers and the like). A plain
//! right-click keeps the page's behaviour exactly as it is: pages that do
//! not handle theirs already reach the unified menu through CEF's
//! `run_context_menu` (`context_menu.rs`), and pages that do keep showing
//! theirs.
//!
//! CEF gives the browser process no mouse-event hook and its
//! context-menu callbacks only run when the page did not preventDefault
//! the DOM `contextmenu` event, so the escape hatch lives one step
//! earlier: the renderer installs a capture-phase `contextmenu` listener
//! in every frame of a browser pane before the page's own scripts run
//! (`on_context_created`). With Shift held it stops the event (no page
//! menu) and messages the browser process, which opens the same unified
//! pane menu `run_context_menu` opens, at the click's coordinates. The
//! menu's page-specific items (link, image, selection) stay empty on this
//! path: the message carries only where the click was.

use cef::*;
use parking_lot::Mutex;
use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

use crate::state::AppState;

/// The `extra_info` key a browser pane's browser is created with. Only
/// those browsers get the listener: a popup window, DevTools or any other
/// non-pane browser keeps its page's own menu untouched (its Shift+click
/// must never be swallowed for a menu nobody opens).
const PANE_KEY: &str = "agentmux_pane";

/// The `extra_info` a pane's browser is created with, read by the renderer
/// in `on_browser_created` (the app-window lane's pattern, `ipc_query.rs`).
pub(crate) fn pane_extra_info() -> Option<DictionaryValue> {
    let info = dictionary_value_create()?;
    info.set_bool(Some(&CefString::from(PANE_KEY)), 1);
    Some(info)
}

fn pane_browsers() -> &'static Mutex<HashSet<i32>> {
    static BROWSERS: OnceLock<Mutex<HashSet<i32>>> = OnceLock::new();
    BROWSERS.get_or_init(Default::default)
}

/// Renderer side: remember whether this browser is a pane's.
pub(crate) fn renderer_on_browser_created(browser: Option<&Browser>, extra_info: Option<&DictionaryValue>) {
    let is_pane = extra_info.map(|d| d.bool(Some(&CefString::from(PANE_KEY))) != 0).unwrap_or(false);
    if let (Some(b), true) = (browser, is_pane) {
        pane_browsers().lock().insert(b.identifier());
    }
}

/// Renderer side: forget a destroyed browser.
pub(crate) fn renderer_on_browser_destroyed(browser: Option<&Browser>) {
    if let Some(b) = browser {
        pane_browsers().lock().remove(&b.identifier());
    }
}

/// Renderer side: whether `install` should run in this browser's frames.
pub(crate) fn is_pane_browser(browser: Option<&Browser>) -> bool {
    match browser {
        Some(b) => pane_browsers().lock().contains(&b.identifier()),
        None => false,
    }
}

/// The renderer→browser process message the Shift+right-click listener sends.
pub(crate) const MESSAGE_NAME: &str = "agentmux.shift_context_menu";
/// The capture-phase listener installed in every pane frame. Shift only:
/// a plain right-click returns untouched, so the page keeps its own menu.
/// Coordinates are CSS pixels in this frame plus every same-origin ancestor
/// frame's offset up to the top frame (the walk stops at a cross-origin
/// boundary: the menu still opens, at the click plus what could be read).
/// The browser process scales by the page zoom.
const LISTENER_JS: &str = "addEventListener('contextmenu', function (e) {\
 if (!e.shiftKey) return;\
 e.preventDefault(); e.stopPropagation(); e.stopImmediatePropagation();\
 var ox = 0, oy = 0;\
 try { var w = window; while (w.parent !== w) { var fe = w.frameElement; if (!fe) break; var r = fe.getBoundingClientRect(); ox += r.left; oy += r.top; w = w.parent; } } catch (err) {}\
 if (typeof __agentmuxShiftMenu === 'function') __agentmuxShiftMenu(Math.round(e.clientX), Math.round(e.clientY), Math.round(ox), Math.round(oy));\
 }, true);";

/// The global the listener calls, bound by the renderer before page scripts.
const CALLBACK_NAME: &str = "__agentmuxShiftMenu";

/// Registers the escape hatch in one frame's fresh context. Runs in the
/// renderer, from `on_context_created`, before the page's scripts.
pub(crate) fn install(context: &V8Context) {
    let entered = enter_if_needed(context);
    let _ = bind_callback(context);
    let _ = eval_listener(context);
    if entered {
        context.exit();
    }
}

/// Enters `context` unless it is already the current one; true when entered here.
fn enter_if_needed(context: &V8Context) -> bool {
    let current = v8_context_get_current_context();
    match current {
        Some(c) if c.is_same(Some(&mut context.clone())) != 0 => false,
        _ => context.enter() != 0,
    }
}

fn bind_callback(context: &V8Context) -> Option<()> {
    let global = context.global()?;
    let mut handler = ShiftMenuHandler::new();
    let mut fun = v8_value_create_function(Some(&CefString::from(CALLBACK_NAME)), Some(&mut handler))?;
    global.set_value_bykey(Some(&CefString::from(CALLBACK_NAME)), Some(&mut fun), V8Propertyattribute::default());
    Some(())
}

fn eval_listener(context: &V8Context) -> Option<()> {
    let code = CefString::from(LISTENER_JS);
    let mut retval: Option<V8Value> = None;
    let mut exception: Option<V8Exception> = None;
    (context.eval(Some(&code), None, 1, Some(&mut retval), Some(&mut exception)) != 0).then_some(())
}

wrap_v8_handler! {
    struct ShiftMenuHandler {}

    impl V8Handler {
        fn execute(
            &self,
            _name: Option<&CefString>,
            _object: Option<&mut V8Value>,
            arguments: Option<&[Option<V8Value>]>,
            _retval: Option<&mut Option<V8Value>>,
            _exception: Option<&mut CefStringUtf16>,
        ) -> ::std::os::raw::c_int {
            let args = arguments.unwrap_or(&[]);
            report(int_arg(args, 0), int_arg(args, 1), int_arg(args, 2), int_arg(args, 3));
            1
        }
    }
}

fn int_arg(args: &[Option<V8Value>], idx: usize) -> i32 {
    args.get(idx).and_then(|v| v.as_ref()).map(|v| v.int_value()).unwrap_or(0)
}

/// Renderer side: tell the browser process where the Shift+right-click was
/// — CSS pixels in the click's frame, plus that frame's offset in the top
/// frame.
fn report(x: i32, y: i32, offset_x: i32, offset_y: i32) {
    let Some(context) = v8_context_get_current_context() else { return };
    let Some(frame) = context.frame() else { return };
    let Some(mut message) = process_message_create(Some(&CefString::from(MESSAGE_NAME))) else { return };
    let Some(args) = message.argument_list() else { return };
    args.set_int(0, x);
    args.set_int(1, y);
    args.set_int(2, offset_x);
    args.set_int(3, offset_y);
    frame.send_process_message(ProcessId::BROWSER, Some(&mut message));
}

/// CSS pixels (the click's frame, offset in the top frame) → view
/// coordinates at the page's zoom, the space `run_context_menu`'s
/// xcoord/ycoord and the frontend's placeholder rect use. The zoom factor
/// is the host's own (`browser_panes::zoom`): level `n` scales by `1.2^n`
/// from the default level.
fn view_point(x: i32, y: i32, offset_x: i32, offset_y: i32, zoom_factor: f64) -> (i32, i32) {
    let scaled = |css: i32, off: i32| ((css + off) as f64 * zoom_factor).round() as i32;
    (scaled(x, offset_x), scaled(y, offset_y))
}

/// The page zoom factor for `b` (1.0 when it has no host to ask).
fn zoom_factor(b: &Browser) -> f64 {
    match b.host() {
        Some(host) => 1.2f64.powf(host.zoom_level() - host.default_zoom_level()),
        None => 1.0,
    }
}

/// The unified-menu event for a Shift+right-click at (`x`, `y`), in the same
/// shape `run_context_menu` sends. Page-derived fields are empty (see the
/// module note); navigation state is the browser's own.
pub(crate) fn menu_payload(block_id: &str, x: i32, y: i32, page_url: &str, can_go_back: bool, can_go_forward: bool) -> serde_json::Value {
    serde_json::json!({
        "block_id": block_id,
        "x": x.max(0),
        "y": y.max(0),
        "link_url": "",
        "image_url": "",
        "page_url": page_url,
        "selection_text": "",
        "is_editable": false,
        "can_go_back": can_go_back,
        "can_go_forward": can_go_forward,
    })
}

/// Browser-process half: a renderer's Shift+right-click report opens the
/// pane menu. Returns whether the message was ours.
pub(crate) fn record(
    state: &Arc<AppState>,
    browser: Option<&mut Browser>,
    frame: Option<&mut Frame>,
    source: ProcessId,
    message: Option<&mut ProcessMessage>,
) -> bool {
    let Some(message) = message else { return false };
    if CefString::from(&message.name()).to_string() != MESSAGE_NAME {
        return false;
    }
    if source != ProcessId::RENDERER {
        return true;
    }
    let (Some(b), Some(args)) = (browser, message.argument_list()) else { return true };
    let Some(block_id) = crate::browser_pane::callbacks::resolve_pane_block_id(state, &b) else { return true };
    let Some(window_label) = state.browser_pane_window_label(&block_id) else { return true };
    if let Some(f) = frame.as_deref() {
        state.browser_pane_context_menu_frame.lock().insert(block_id.clone(), f.clone());
    }
    let page_url = frame.as_deref().map(|f| CefString::from(&f.url()).to_string()).unwrap_or_default();
    let (can_go_back, can_go_forward) = (b.can_go_back() != 0, b.can_go_forward() != 0);
    let (x, y) = view_point(args.int(0), args.int(1), args.int(2), args.int(3), zoom_factor(b));
    // Device-metrics emulation (the agent browser API's zoom) scales the page
    // without touching the host zoom level: the click paths' own conversion,
    // so the menu lands where the pointer is at an emulated size too.
    let label = crate::browser_pane::callbacks::resolve_pane_label_and_block(state, b).map(|(label, _)| label).unwrap_or_default();
    let (x, y) = crate::browser_api::zoom::scale_point(&label, x as f64, y as f64);
    let payload = menu_payload(&block_id, x.round() as i32, y.round() as i32, &page_url, can_go_back, can_go_forward);
    crate::events::emit_event_to_window(state, &window_label, "browser-pane-context-menu", &payload);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shift_menu_payload_matches_the_context_menu_event_shape() {
        let v = menu_payload("blk-1", 30, 40, "https://example.com/chat", true, false);
        assert_eq!(v["block_id"], "blk-1");
        assert_eq!(v["x"], 30);
        assert_eq!(v["y"], 40);
        assert_eq!(v["can_go_back"], true);
        assert_eq!(v["can_go_forward"], false);
        assert_eq!(v["link_url"], "", "no page-derived fields on the Shift path");
        assert_eq!(v["is_editable"], false);
    }

    #[test]
    fn css_pixels_become_view_coordinates_at_the_page_zoom() {
        assert_eq!(view_point(100, 50, 0, 0, 1.0), (100, 50), "unzoomed, the main frame's own pixels");
        assert_eq!(view_point(100, 50, 0, 0, 1.5), (150, 75), "150% zoom scales CSS pixels up");
        assert_eq!(view_point(10, 20, 300, 40, 1.0), (310, 60), "a same-origin iframe's offset counts");
    }

    #[test]
    fn negative_coordinates_clamp_to_the_panes_corner() {
        let v = menu_payload("blk-1", -5, -1, "", false, false);
        assert_eq!(v["x"], 0);
        assert_eq!(v["y"], 0);
    }

    #[test]
    fn the_listener_only_intercepts_shift_and_stops_the_page_menu() {
        assert!(LISTENER_JS.contains("if (!e.shiftKey) return;"), "a plain right-click keeps the page's behaviour");
        assert!(LISTENER_JS.contains("stopImmediatePropagation()"), "the page's own handler never runs");
        assert!(LISTENER_JS.contains("}, true);"), "capture phase: ahead of page bubble handlers");
        assert!(LISTENER_JS.contains("while (w.parent !== w)"), "the offset walk climbs every ancestor frame, not just the nearest");
        assert!(LISTENER_JS.contains("ox += r.left"), "each ancestor frame's rect adds to the offset");
        assert!(LISTENER_JS.contains("catch (err)"), "a cross-origin ancestor ends the walk instead of failing the report");
    }
}

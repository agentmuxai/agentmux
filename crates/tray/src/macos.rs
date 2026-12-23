// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! macOS menu-bar backend and accessory pump.
//!
//! AppKit requires an `NSStatusItem` to be created on the main thread and
//! driven by a main-thread event loop. This backend owns no thread: `spawn`
//! (called from any thread) queues a request, and the main-thread pump calls
//! [`pump_tick`] each iteration, which creates the item and thereafter drains
//! `muda`/`tray-icon` events and forwards action ids on the channel the host
//! holds.
//!
//! The pump must exist before `spawn` is called: the pump owner calls
//! [`mark_main_pump_available`] before the host starts, so `spawn` can refuse
//! honestly if that did not happen. [`prepare_accessory_app`] and
//! [`pump_forever`] are the accessory-app pump the Headless helper uses (and the
//! launcher uses when its splash is off).

use std::cell::RefCell;
use std::os::raw::{c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use crate::{IconSource, MenuEntry, TrayHandle, TrayHost};

/// Set by the main thread once it is committed to pumping `NSApplication`
/// for the process lifetime. Read by `spawn` on the host thread.
static MAIN_PUMP_AVAILABLE: AtomicBool = AtomicBool::new(false);

/// A create request handed from the host thread to the main thread.
struct Request {
    host: Arc<dyn TrayHost>,
    tx: mpsc::Sender<String>,
    refresh: Arc<AtomicU64>,
    /// Told whether `create` succeeded, so `spawn` reports the real outcome.
    ready: mpsc::Sender<Result<(), String>>,
}

/// The pending request, if any. `spawn` fills it; `pump_tick` takes it.
static PENDING: Mutex<Option<Request>> = Mutex::new(None);

/// Declare that the calling (main) thread will pump AppKit for the rest of
/// the process lifetime and call `pump_tick` each iteration. Must run before
/// the host thread starts — see the module docs.
pub fn mark_main_pump_available() {
    MAIN_PUMP_AVAILABLE.store(true, Ordering::SeqCst);
}

/// Queue creation of the menu-bar item. Returns the refresh handle and the
/// receiver for user actions.
pub fn spawn(host: Arc<dyn TrayHost>) -> Result<(TrayHandle, mpsc::Receiver<String>), String> {
    if !MAIN_PUMP_AVAILABLE.load(Ordering::SeqCst) {
        return Err(
            "main thread is not pumping AppKit (no splash and no headless pump), \
             so a menu-bar item could never be created or clicked"
                .to_string(),
        );
    }
    let (tx, rx) = mpsc::channel::<String>();
    let (ready, ready_rx) = mpsc::channel::<Result<(), String>>();
    let refresh = Arc::new(AtomicU64::new(0));
    {
        let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        if pending.is_some() {
            return Err("a menu-bar item request is already queued".to_string());
        }
        *pending = Some(Request {
            host,
            tx,
            refresh: refresh.clone(),
            ready,
        });
    } // release PENDING before waiting: `pump_tick` takes it to serve the request

    match ready_rx.recv_timeout(crate::READY_TIMEOUT) {
        Ok(Ok(())) => {
            let handle = TrayHandle::new(move || {
                refresh.fetch_add(1, Ordering::SeqCst);
            });
            Ok((handle, rx))
        }
        Ok(Err(e)) => Err(e),
        Err(_) => {
            // Withdraw the request so the item cannot appear after we have
            // already told the host there is no tray.
            PENDING.lock().unwrap_or_else(|e| e.into_inner()).take();
            Err("menu-bar item was not created within the timeout".to_string())
        }
    }
}

/// Everything that must live — and only be touched — on the main thread.
struct Live {
    tray: tray_icon::TrayIcon,
    /// Keeps the `muda` menu alive alongside the status item.
    _menu: muda::Menu,
    /// muda identifies selections by item id, not by index.
    items: Vec<(muda::MenuId, String)>,
    tx: mpsc::Sender<String>,
    host: Arc<dyn TrayHost>,
    /// Reachability changes from the poller thread, delivered here so the
    /// icon is only ever updated from the thread that created it.
    status_rx: mpsc::Receiver<bool>,
    running: bool,
    /// Whether the placement line has been logged (see `drain`).
    placed_logged: bool,
    /// Bumped by `TrayHandle::refresh` when the host's state changed.
    refresh: Arc<AtomicU64>,
    seen_refresh: u64,
}

thread_local! {
    static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
}

/// One iteration of tray work, to be called by the main-thread pump after
/// each app event pump. Services a pending create request, then drains status
/// changes and user events. Cheap when idle.
pub fn pump_tick() {
    LIVE.with(|cell| {
        let mut live = cell.borrow_mut();
        match live.as_mut() {
            None => {
                let request = PENDING.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some(req) = request {
                    let ready = req.ready.clone();
                    match create(req) {
                        Ok(l) => {
                            *live = Some(l);
                            let _ = ready.send(Ok(()));
                        }
                        Err(e) => {
                            let _ = ready.send(Err(e));
                        }
                    }
                }
            }
            Some(l) => {
                if !l.drain() {
                    // Receiver gone — the host is shutting down. Dropping the
                    // `TrayIcon` removes the status item.
                    let host = l.host.clone();
                    host.log("tray: action receiver gone; removing menu-bar item");
                    *live = None;
                }
            }
        }
    });
}

/// The id of the menu item for `action`: the action's own, so the item has the same id in every build of the menu. A
/// status change builds the menu again while it may be open, and a click made in it is matched against the new
/// build's ids; a fresh id per build lost that click. A heading (no action) has none of its own.
fn item_menu_id(action: &str) -> Option<muda::MenuId> {
    (!action.is_empty()).then(|| muda::MenuId::new(format!("agentmux-action:{action}")))
}

fn fill_entries(parent: &muda::Menu, entries: &[MenuEntry], ids: &mut Vec<(muda::MenuId, String)>) -> Result<(), String> {
    use muda::{CheckMenuItem, MenuItem as MudaItem, PredefinedMenuItem, Submenu};
    for entry in entries {
        match entry {
            MenuEntry::Item { id, label, enabled, checked } => match (checked, item_menu_id(id)) {
                (Some(checked), Some(menu_id)) => {
                    let item = CheckMenuItem::with_id(menu_id.clone(), label, *enabled, *checked, None);
                    ids.push((menu_id, id.clone()));
                    parent.append(&item).map_err(|e| format!("append menu item {:?}: {}", label, e))?;
                }
                (Some(checked), None) => {
                    let item = CheckMenuItem::new(label, *enabled, *checked, None);
                    parent.append(&item).map_err(|e| format!("append menu item {:?}: {}", label, e))?;
                }
                (None, Some(menu_id)) => {
                    let item = MudaItem::with_id(menu_id.clone(), label, *enabled, None);
                    ids.push((menu_id, id.clone()));
                    parent.append(&item).map_err(|e| format!("append menu item {:?}: {}", label, e))?;
                }
                (None, None) => {
                    let item = MudaItem::new(label, *enabled, None);
                    parent.append(&item).map_err(|e| format!("append menu item {:?}: {}", label, e))?;
                }
            },
            MenuEntry::Submenu { label, items } => {
                let sub = Submenu::new(label, true);
                fill_submenu(&sub, items, ids)?;
                parent.append(&sub).map_err(|e| format!("append submenu {:?}: {}", label, e))?;
            }
            MenuEntry::Separator => {
                parent.append(&PredefinedMenuItem::separator()).map_err(|e| format!("append separator: {}", e))?;
            }
        }
    }
    Ok(())
}

fn fill_submenu(parent: &muda::Submenu, entries: &[MenuEntry], ids: &mut Vec<(muda::MenuId, String)>) -> Result<(), String> {
    use muda::{CheckMenuItem, MenuItem as MudaItem, PredefinedMenuItem, Submenu};
    for entry in entries {
        match entry {
            MenuEntry::Item { id, label, enabled, checked } => match (checked, item_menu_id(id)) {
                (Some(checked), Some(menu_id)) => {
                    let item = CheckMenuItem::with_id(menu_id.clone(), label, *enabled, *checked, None);
                    ids.push((menu_id, id.clone()));
                    parent.append(&item).map_err(|e| format!("append menu item {:?}: {}", label, e))?;
                }
                (Some(checked), None) => {
                    let item = CheckMenuItem::new(label, *enabled, *checked, None);
                    parent.append(&item).map_err(|e| format!("append menu item {:?}: {}", label, e))?;
                }
                (None, Some(menu_id)) => {
                    let item = MudaItem::with_id(menu_id.clone(), label, *enabled, None);
                    ids.push((menu_id, id.clone()));
                    parent.append(&item).map_err(|e| format!("append menu item {:?}: {}", label, e))?;
                }
                (None, None) => {
                    let item = MudaItem::new(label, *enabled, None);
                    parent.append(&item).map_err(|e| format!("append menu item {:?}: {}", label, e))?;
                }
            },
            MenuEntry::Submenu { label, items } => {
                let sub = Submenu::new(label, true);
                fill_submenu(&sub, items, ids)?;
                parent.append(&sub).map_err(|e| format!("append submenu {:?}: {}", label, e))?;
            }
            MenuEntry::Separator => {
                parent.append(&PredefinedMenuItem::separator()).map_err(|e| format!("append separator: {}", e))?;
            }
        }
    }
    Ok(())
}

fn build_menu(host: &dyn TrayHost, running: bool) -> Result<(muda::Menu, Vec<(muda::MenuId, String)>), String> {
    let menu = muda::Menu::new();
    let mut ids: Vec<(muda::MenuId, String)> = Vec::new();
    fill_entries(&menu, &host.menu(running), &mut ids)?;
    Ok((menu, ids))
}

/// Build the menu and status item. Main thread only.
fn create(req: Request) -> Result<Live, String> {
    use tray_icon::TrayIconBuilder;

    let host = req.host;
    let running = host.reachable();
    let (menu, items) = build_menu(host.as_ref(), running)?;
    let source = host.icon();
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu.clone()))
        .with_tooltip(host.tooltip(running).full())
        .with_icon(icon(&source, host.as_ref()))
        .with_icon_as_template(source.is_template())
        .build()
        .map_err(|e| format!("build status item: {}", e))?;

    let (status_tx, status_rx) = mpsc::channel::<bool>();
    {
        let poll_host = host.clone();
        std::thread::Builder::new()
            .name("agentmux-tray-status".into())
            .spawn(move || {
                let mut last = running;
                loop {
                    std::thread::sleep(crate::STATUS_POLL);
                    let now = poll_host.reachable();
                    if now != last {
                        last = now;
                        if status_tx.send(now).is_err() {
                            return;
                        }
                    }
                }
            })
            .map_err(|e| format!("spawn status poller: {}", e))?;
    }

    host.log(&format!(
        "tray: menu-bar item created (service_reachable={})",
        running
    ));

    Ok(Live {
        tray,
        _menu: menu,
        items,
        tx: req.tx,
        host,
        status_rx,
        running,
        placed_logged: false,
        seen_refresh: req.refresh.load(Ordering::SeqCst),
        refresh: req.refresh,
    })
}

impl Live {
    /// Apply pending status/refresh changes and forward user events. Returns
    /// `false` when the action receiver has gone away.
    fn drain(&mut self) -> bool {
        use muda::MenuEvent;
        use tray_icon::TrayIconEvent;

        if !self.placed_logged {
            if let Some(r) = self.tray.rect() {
                if r.size.height > 0 {
                    self.placed_logged = true;
                    self.host.log(&format!(
                        "tray: menu-bar item placed at x={} y={} w={} h={} (physical px)",
                        r.position.x, r.position.y, r.size.width, r.size.height
                    ));
                }
            }
        }

        let mut changed = false;
        while let Ok(now) = self.status_rx.try_recv() {
            if now != self.running {
                self.running = now;
                changed = true;
            }
        }
        let refresh = self.refresh.load(Ordering::SeqCst);
        if refresh != self.seen_refresh {
            self.seen_refresh = refresh;
            changed = true;
        }
        if changed {
            match build_menu(self.host.as_ref(), self.running) {
                Ok((menu, items)) => {
                    self.tray.set_menu(Some(Box::new(menu.clone())));
                    self._menu = menu;
                    self.items = items;
                }
                Err(e) => self.host.log(&format!("tray: menu rebuild failed: {e}")),
            }
            let _ = self.tray.set_tooltip(Some(self.host.tooltip(self.running).full()));
            let source = self.host.icon();
            let _ = self.tray.set_icon_with_as_template(Some(icon(&source, self.host.as_ref())), source.is_template());
        }

        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            if let Some(id) = self.items.iter().find(|(item_id, _)| *item_id == ev.id).map(|(_, id)| id.clone()) {
                if !id.is_empty() && self.tx.send(id).is_err() {
                    return false;
                }
            }
        }

        // Clicks on the item itself open the menu (handled inside AppKit's
        // `sendEvent:`); nothing to act on here, but the process-global
        // channel must still be drained so it never grows unbounded.
        while TrayIconEvent::receiver().try_recv().is_ok() {}

        true
    }
}

/// The tray icon from the host's source, with a loud fallback.
fn icon(source: &IconSource, host: &dyn TrayHost) -> tray_icon::Icon {
    match source {
        IconSource::Rgba { rgba, width, height, .. } => match tray_icon::Icon::from_rgba(rgba.clone(), *width, *height) {
            Ok(icon) => icon,
            Err(e) => {
                host.log(&format!("tray: embedded menu-bar glyph unusable ({e}) — falling back to the generated mark"));
                fallback_icon()
            }
        },
        IconSource::Resource { .. } => {
            host.log("tray: Windows icon resource requested on macOS — falling back to the generated mark");
            fallback_icon()
        }
    }
}

/// Last-resort mark: a solid square — as a template image it renders as a
/// filled block, obviously not the brand mark.
fn fallback_icon() -> tray_icon::Icon {
    let rgba: Vec<u8> = std::iter::repeat([0u8, 0, 0, 0xFF]).take(16 * 16).flatten().collect();
    tray_icon::Icon::from_rgba(rgba, 16, 16).expect("16x16 RGBA buffer is well-formed")
}

// -----------------------------------------------------------------------------
// Accessory pump (AppKit main thread)
// -----------------------------------------------------------------------------

#[allow(non_camel_case_types)]
type ObjcId = *mut c_void;
type Class = *const c_void;
type Sel = *const c_void;
type CFStringRef = *const c_void;

#[link(name = "AppKit", kind = "framework")]
#[link(name = "Foundation", kind = "framework")]
#[link(name = "CoreFoundation", kind = "framework")]
#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> Class;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_msgSend();
    static kCFRunLoopDefaultMode: CFStringRef;
}

#[inline]
unsafe fn class(name: &[u8]) -> ObjcId {
    objc_getClass(name.as_ptr() as *const c_char) as ObjcId
}

#[inline]
unsafe fn sel(name: &[u8]) -> Sel {
    sel_registerName(name.as_ptr() as *const c_char)
}

#[inline]
unsafe fn send(recv: ObjcId, s: Sel) -> ObjcId {
    let f: extern "C" fn(ObjcId, Sel) -> ObjcId = std::mem::transmute(objc_msgSend as *const ());
    f(recv, s)
}

#[inline]
unsafe fn send_void(recv: ObjcId, s: Sel) {
    let f: extern "C" fn(ObjcId, Sel) = std::mem::transmute(objc_msgSend as *const ());
    f(recv, s)
}

#[inline]
unsafe fn send_void_i64(recv: ObjcId, s: Sel, a: i64) {
    let f: extern "C" fn(ObjcId, Sel, i64) = std::mem::transmute(objc_msgSend as *const ());
    f(recv, s, a);
}

#[inline]
unsafe fn send_void_id(recv: ObjcId, s: Sel, a: ObjcId) {
    let f: extern "C" fn(ObjcId, Sel, ObjcId) = std::mem::transmute(objc_msgSend as *const ());
    f(recv, s, a);
}

/// Pump the `NSApplication` event loop for up to `seconds` on the main thread.
/// Unlike a bare `CFRunLoopRunInMode`, NSApp's pump drains the AppKit event
/// queue and the Apple Event Mach port.
pub unsafe fn pump_app_events(seconds: f64) {
    let app = send(class(b"NSApplication\0"), sel(b"sharedApplication\0"));
    if app.is_null() {
        return;
    }
    let until: ObjcId = {
        let f: extern "C" fn(ObjcId, Sel, f64) -> ObjcId = std::mem::transmute(objc_msgSend as *const ());
        f(class(b"NSDate\0"), sel(b"dateWithTimeIntervalSinceNow:\0"), seconds)
    };
    let next: extern "C" fn(ObjcId, Sel, u64, ObjcId, CFStringRef, u8) -> ObjcId =
        std::mem::transmute(objc_msgSend as *const ());
    let evt = next(
        app,
        sel(b"nextEventMatchingMask:untilDate:inMode:dequeue:\0"),
        u64::MAX,
        until,
        kCFRunLoopDefaultMode,
        1,
    );
    if !evt.is_null() {
        send_void_id(app, sel(b"sendEvent:\0"), evt);
    }
}

/// ONE tray iteration inside its own autorelease pool: the manual pump
/// establishes no per-iteration pool, and the tray's `set_tooltip`/`set_text`
/// allocate autoreleased AppKit objects.
pub fn tray_tick() {
    unsafe {
        let pool = send(class(b"NSAutoreleasePool\0"), sel(b"alloc\0"));
        let pool = send(pool, sel(b"init\0"));
        pump_tick();
        send_void(pool, sel(b"drain\0"));
    }
}

/// Create the accessory `NSApplication` (no Dock tile), run
/// `before_finish_launching` (the launcher installs its reopen delegate
/// there), finish launching, and declare the pump. MUST run on the main thread.
pub fn prepare_accessory_app(before_finish_launching: impl FnOnce()) {
    unsafe {
        let pool = send(class(b"NSAutoreleasePool\0"), sel(b"alloc\0"));
        let pool = send(pool, sel(b"init\0"));
        let app = send(class(b"NSApplication\0"), sel(b"sharedApplication\0"));
        // NSApplicationActivationPolicyAccessory == 1.
        send_void_i64(app, sel(b"setActivationPolicy:\0"), 1);
        before_finish_launching();
        send_void(app, sel(b"finishLaunching\0"));
        send_void(pool, sel(b"drain\0"));
    }
    mark_main_pump_available();
}

/// Pump `NSApplication` on the main thread until the host thread exits the
/// process.
pub fn pump_forever() -> ! {
    loop {
        unsafe {
            pump_app_events(0.2);
        }
        tray_tick();
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_is_refused_when_no_main_pump_was_declared() {
        // No test in this module calls `mark_main_pump_available`, so the
        // flag is false here.
        let r = spawn(Arc::new(TestHost));
        assert!(r.is_err());
        assert!(PENDING.lock().unwrap().is_none(), "a refused spawn must not leave a request queued");
    }

    /// A click made in the open menu arrives after a status change has built the menu again, and is matched against
    /// the new build's ids: an item's id is its action's, the same in every build. (A muda menu can only be made on
    /// the main thread, so the menu itself is not built here.)
    #[test]
    fn an_items_id_is_its_actions_in_every_build() {
        let open = item_menu_id("open").unwrap();
        assert_eq!(item_menu_id("open").unwrap(), open);
        assert_ne!(item_menu_id("quit").unwrap(), open);
        assert!(item_menu_id("").is_none(), "a heading has no action, so no id of its own");
    }

    struct TestHost;
    impl TrayHost for TestHost {
        fn menu(&self, _running: bool) -> Vec<MenuEntry> {
            Vec::new()
        }
        fn tooltip(&self, _running: bool) -> crate::Tooltip {
            crate::Tooltip::default()
        }
        fn icon(&self) -> IconSource {
            crate::icons::menubar_template_source()
        }
        fn reachable(&self) -> bool {
            false
        }
        fn primary_action(&self) -> String {
            String::new()
        }
        fn log(&self, _message: &str) {}
    }
}

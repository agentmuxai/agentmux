// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Windows notification-area backend.
//!
//! This owns a dedicated Win32 message-pump thread: `Shell_NotifyIcon` delivers
//! clicks as window messages and `muda` menus need message dispatch, while the
//! host (launcher supervisor or tray helper) runs its own loop elsewhere.
//! Win32 requires only that the icon's messages be pumped by the thread that
//! created it, so a dedicated thread is correct and keeps the host free.
//!
//! The thread communicates outward through an `mpsc::Sender<String>` of action
//! ids; its only other contact with the host is the `TrayHost` callbacks.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::{IconSource, MenuEntry, TrayHandle, TrayHost};

use muda::IsMenuItem;

/// Custom message telling the tray thread to reread the host and redraw.
const WM_AGENTMUX_REFRESH: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 1;

/// Muda parent (menu or submenu) that can append a rendered entry.
trait MudaParent {
    fn add(&self, item: &dyn IsMenuItem) -> muda::Result<()>;
}

impl MudaParent for muda::Menu {
    fn add(&self, item: &dyn IsMenuItem) -> muda::Result<()> {
        self.append(item)
    }
}

impl MudaParent for muda::Submenu {
    fn add(&self, item: &dyn IsMenuItem) -> muda::Result<()> {
        self.append(item)
    }
}

fn fill_entries<P: MudaParent>(
    parent: &P,
    entries: &[MenuEntry],
    ids: &mut Vec<(muda::MenuId, String)>,
) -> Result<(), String> {
    use muda::{CheckMenuItem, MenuItem as MudaItem, PredefinedMenuItem, Submenu};

    for entry in entries {
        match entry {
            MenuEntry::Item { id, label, enabled, checked } => {
                match checked {
                    Some(checked) => {
                        let item = CheckMenuItem::new(label, *enabled, *checked, None);
                        if !id.is_empty() {
                            ids.push((item.id().clone(), id.clone()));
                        }
                        parent.add(&item).map_err(|e| format!("append menu item {:?}: {}", label, e))?;
                    }
                    None => {
                        let item = MudaItem::new(label, *enabled, None);
                        if !id.is_empty() {
                            ids.push((item.id().clone(), id.clone()));
                        }
                        parent.add(&item).map_err(|e| format!("append menu item {:?}: {}", label, e))?;
                    }
                }
            }
            MenuEntry::Submenu { label, items } => {
                let sub = Submenu::new(label, true);
                fill_entries(&sub, items, ids)?;
                parent.add(&sub).map_err(|e| format!("append submenu {:?}: {}", label, e))?;
            }
            MenuEntry::Separator => {
                parent.add(&PredefinedMenuItem::separator()).map_err(|e| format!("append separator: {}", e))?;
            }
        }
    }
    Ok(())
}

/// Build the whole menu from the host's current model. Rebuilt wholesale on
/// every change — it is a handful of items, and rebuilding avoids tracking
/// handles across submenus.
fn build_menu(host: &dyn TrayHost, running: bool) -> Result<(muda::Menu, Vec<(muda::MenuId, String)>), String> {
    let menu = muda::Menu::new();
    let mut ids: Vec<(muda::MenuId, String)> = Vec::new();
    fill_entries(&menu, &host.menu(running), &mut ids)?;
    Ok((menu, ids))
}

/// Spawn the tray thread. Returns the refresh handle and the receiver for
/// action ids once the icon has actually been built.
pub fn spawn(host: Arc<dyn TrayHost>) -> Result<(TrayHandle, mpsc::Receiver<String>), String> {
    let (tx, rx) = mpsc::channel::<String>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
    let thread_id = Arc::new(AtomicU32::new(0));
    let tid = thread_id.clone();
    let done = Arc::new(AtomicBool::new(false));
    let done_thread = done.clone();

    std::thread::Builder::new()
        .name("agentmux-tray".into())
        .spawn(move || {
            let result = run(host, tx, &ready_tx, tid);
            // The icon has been dropped (and removed by NIM_DELETE) when `run` returns.
            done_thread.store(true, Ordering::SeqCst);
            if let Err(e) = result {
                let _ = ready_tx.send(Err(e));
            }
        })
        .map_err(|e| format!("spawn tray thread: {}", e))?;

    match ready_rx.recv_timeout(crate::READY_TIMEOUT) {
        Ok(Ok(())) => {
            let refresh_id = thread_id.clone();
            let done_shutdown = done.clone();
            let handle = TrayHandle::with_shutdown(
                move || {
                    let id = refresh_id.load(Ordering::SeqCst);
                    if id != 0 {
                        unsafe {
                            windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                                id,
                                WM_AGENTMUX_REFRESH,
                                0,
                                0,
                            );
                        }
                    }
                },
                move || {
                    let id = thread_id.load(Ordering::SeqCst);
                    if id != 0 {
                        unsafe {
                            windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                                id,
                                windows_sys::Win32::UI::WindowsAndMessaging::WM_QUIT,
                                0,
                                0,
                            );
                        }
                    }
                    // Wait for the pump thread to drop the icon (NIM_DELETE) before the process
                    // exits, so Explorer does not keep a dead icon until the pointer passes it.
                    let deadline = Instant::now() + Duration::from_secs(1);
                    while !done_shutdown.load(Ordering::SeqCst) && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                },
            );
            Ok((handle, rx))
        }
        Ok(Err(e)) => Err(e),
        Err(_) => Err("tray icon was not built within the timeout".to_string()),
    }
}

/// Rebuild the menu, tooltip and icon from the host's current state.
fn refresh_ui(
    host: &dyn TrayHost,
    tray: &tray_icon::TrayIcon,
    running: bool,
    items: &mut Vec<(muda::MenuId, String)>,
) {
    match build_menu(host, running) {
        Ok((menu, ids)) => {
            tray.set_menu(Some(Box::new(menu)));
            *items = ids;
        }
        Err(e) => host.log(&format!("tray: menu rebuild failed: {e}")),
    }
    let _ = tray.set_tooltip(Some(host.tooltip(running).full()));
    let _ = tray.set_icon(Some(icon(host)));
}

/// Status poller off the tray thread (blocking I/O must not stall the pump):
/// caches the observed state for the pump and nudges it via a thread message
/// when the answer changes.
fn spawn_status_poller(host: Arc<dyn TrayHost>, tray_thread: u32, running: bool, running_now: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("agentmux-tray-status".into())
        .spawn(move || {
            let mut last = running;
            loop {
                std::thread::sleep(crate::STATUS_POLL);
                let now = host.reachable();
                running_now.store(now, Ordering::SeqCst);
                if now != last {
                    last = now;
                    unsafe {
                        windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                            tray_thread,
                            WM_AGENTMUX_REFRESH,
                            0,
                            0,
                        );
                    }
                }
            }
        })
        .ok();
}

/// Create the icon and pump messages until the process ends.
fn run(
    host: Arc<dyn TrayHost>,
    tx: mpsc::Sender<String>,
    ready: &mpsc::Sender<Result<(), String>>,
    thread_id: Arc<AtomicU32>,
) -> Result<(), String> {
    use muda::MenuEvent;
    use tray_icon::{TrayIconBuilder, TrayIconEvent};

    let running_now = Arc::new(AtomicBool::new(host.reachable()));
    let mut running = running_now.load(Ordering::SeqCst);
    let (menu, mut items) = build_menu(host.as_ref(), running)?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip(host.tooltip(running).full())
        .with_icon(icon(host.as_ref()))
        .build()
        .map_err(|e| format!("build tray icon: {}", e))?;

    unsafe {
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        thread_id.store(GetCurrentThreadId(), Ordering::SeqCst);
    }
    let _ = ready.send(Ok(()));
    spawn_status_poller(host.clone(), thread_id.load(Ordering::SeqCst), running, running_now.clone());
    host.log(&format!("tray: icon created (service_reachable={}); entering message pump", running));

    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, GetMessageW, TranslateMessage, MSG,
        };
        let mut msg: MSG = std::mem::zeroed();
        loop {
            let got = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
            if got == 0 || got == -1 {
                break;
            }
            if msg.message == WM_AGENTMUX_REFRESH {
                running = running_now.load(Ordering::SeqCst);
                refresh_ui(host.as_ref(), &tray, running, &mut items);
                continue;
            }

            TranslateMessage(&msg);
            DispatchMessageW(&msg);
            while let Ok(ev) = MenuEvent::receiver().try_recv() {
                if let Some(id) = items.iter().find(|(item_id, _)| *item_id == ev.id).map(|(_, id)| id.clone()) {
                    if tx.send(id).is_err() {
                        return Ok(());
                    }
                }
            }
            while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
                if let TrayIconEvent::Click { button, button_state, .. } = ev {
                    if button == tray_icon::MouseButton::Left && button_state == tray_icon::MouseButtonState::Up {
                        let action = host.primary_action();
                        if !action.is_empty() && tx.send(action).is_err() {
                            return Ok(());
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// The tray icon from the host's source, with a loud fallback.
fn icon(host: &dyn TrayHost) -> tray_icon::Icon {
    match host.icon() {
        IconSource::Rgba { rgba, width, height, .. } => {
            match tray_icon::Icon::from_rgba(rgba, width, height) {
                Ok(icon) => icon,
                Err(e) => {
                    host.log(&format!("tray: RGBA icon unusable ({e}) — falling back to the generated mark"));
                    fallback_icon()
                }
            }
        }
        IconSource::Resource { ordinal } => match resource_icon(ordinal) {
            Some(icon) => icon,
            None => {
                host.log(&format!(
                    "tray: brand icon resource {ordinal} not found in this exe — falling back to the generated mark"
                ));
                fallback_icon()
            }
        },
    }
}

/// Load the icon resource at the system small-icon metric so Windows picks the
/// frame matching the current DPI instead of downscaling a larger one.
fn resource_icon(ordinal: u16) -> Option<tray_icon::Icon> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXSMICON, SM_CYSMICON,
    };
    let (cx, cy) = unsafe { (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON)) };
    let size = if cx > 0 && cy > 0 { Some((cx as u32, cy as u32)) } else { None };
    tray_icon::Icon::from_resource(ordinal, size).ok()
}

/// Last-resort mark, used only when the exe carries no usable icon.
fn fallback_icon() -> tray_icon::Icon {
    tray_icon::Icon::from_rgba(crate::icons::fallback_rgba([0xFF, 0x6B, 0x00, 0xFF]), 16, 16)
        .expect("16x16 RGBA buffer is well-formed")
}

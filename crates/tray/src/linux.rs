// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Linux StatusNotifierItem tray over D-Bus via `ksni`
//! (`SPEC_TRAY_OPTIONAL_BACKGROUND_SERVICE_2026_09_04.md` §2, §7.6).
//!
//! `ksni` rather than `tray-icon`'s GTK path: no second toolkit loop next to
//! CEF's. The service runs on ksni's thread; one small thread owns its blocking
//! handle (see `spawn` for why it can't live in Tokio).
//!
//! Host caveats (documented, not fixable in-app): GNOME needs the
//! "AppIndicator and KStatusNotifierItem Support" extension; some SNI hosts
//! never deliver left-click `activate`, and the GNOME extension shows no
//! tooltips — so everything important is in the MENU.

use std::sync::mpsc;
use std::sync::Arc;

use ksni::blocking::TrayMethods;
use ksni::menu::{CheckmarkItem, MenuItem, StandardItem, SubMenu};

use crate::{IconSource, MenuEntry, TrayHandle, TrayHost};

struct AgentMuxTray {
    host: Arc<dyn TrayHost>,
    tx: mpsc::Sender<String>,
    running: bool,
}

/// SNI menu labels treat `_` as a mnemonic marker (the `&` of muda) —
/// agent names are user-chosen, so double it. Labels from `notify_menu` may
/// carry `&&` escaped for muda; SNI shows `&&` literally, so undo that.
fn sni_label(s: &str) -> String {
    s.replace("&&", "&").replace('_', "__")
}

fn sni_entries(entries: Vec<MenuEntry>, tx: &mpsc::Sender<String>) -> Vec<MenuItem<AgentMuxTray>> {
    entries
        .into_iter()
        .map(|entry| match entry {
            MenuEntry::Item { id, label, enabled, checked } => {
                let activate: Box<dyn Fn(&mut AgentMuxTray) + Send> = Box::new(move |t: &mut AgentMuxTray| {
                    if !id.is_empty() {
                        let _ = t.tx.send(id.clone());
                    }
                });
                match checked {
                    Some(checked) => CheckmarkItem {
                        label: sni_label(&label),
                        enabled,
                        checked,
                        activate,
                        ..Default::default()
                    }
                    .into(),
                    None => StandardItem {
                        label: sni_label(&label),
                        enabled,
                        activate,
                        ..Default::default()
                    }
                    .into(),
                }
            }
            MenuEntry::Submenu { label, items } => SubMenu {
                label: sni_label(&label),
                submenu: sni_entries(items, tx),
                ..Default::default()
            }
            .into(),
            MenuEntry::Separator => MenuItem::Separator,
        })
        .collect()
}

impl ksni::Tray for AgentMuxTray {
    fn id(&self) -> String {
        "agentmux".into()
    }

    fn title(&self) -> String {
        "AgentMux".into()
    }

    fn icon_name(&self) -> String {
        // Installed by the .desktop / AppImage integration; the pixmap below
        // is the fallback for hosts that can't resolve it.
        "agentmux".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        match self.host.icon() {
            IconSource::Rgba { rgba, width, height, .. } => vec![ksni::Icon {
                width: width as i32,
                height: height as i32,
                data: crate::icons::rgba_to_argb(&rgba),
            }],
            IconSource::Resource { .. } => {
                self.host.log("tray: Windows icon resource requested on Linux — using the brand mark");
                match crate::icons::linux_brand_source() {
                    IconSource::Rgba { rgba, width, height, .. } => vec![ksni::Icon {
                        width: width as i32,
                        height: height as i32,
                        data: crate::icons::rgba_to_argb(&rgba),
                    }],
                    IconSource::Resource { .. } => Vec::new(),
                }
            }
        }
    }

    fn status(&self) -> ksni::Status {
        if self.host.needs_attention() {
            ksni::Status::NeedsAttention
        } else {
            ksni::Status::Active
        }
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let tip = self.host.tooltip(self.running);
        ksni::ToolTip {
            title: tip.title,
            description: tip.description,
            ..Default::default()
        }
    }

    /// Left-click: the host's primary action.
    fn activate(&mut self, _x: i32, _y: i32) {
        let action = self.host.primary_action();
        if !action.is_empty() {
            let _ = self.tx.send(action);
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        sni_entries(self.host.menu(self.running), &self.tx)
    }
}

/// Updates the ksni thread applies to the live tray.
enum Update {
    Refresh,
    Running(bool),
}

/// ksni's `blocking` API drives its own current-thread Tokio runtime
/// (`RUNTIME.block_on`), which panics if entered from inside another runtime —
/// and hosts often call from one (`launcher`'s unpacked supervisor, or the
/// tray helper's own loop). So the tray lives entirely on its own std thread;
/// everyone else only sends it `Update`s.
pub fn spawn(host: Arc<dyn TrayHost>) -> Result<(TrayHandle, mpsc::Receiver<String>), String> {
    let (tx, rx) = mpsc::channel::<String>();
    let (utx, urx) = mpsc::channel::<Update>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
    let running = host.reachable();
    let login_start = host.login_start();
    let timeout = crate::ready_timeout(login_start);
    let thread_host = host.clone();

    std::thread::Builder::new()
        .name("agentmux-tray".into())
        .spawn(move || {
            // A login start retries while the StatusNotifier watcher is not up
            // yet (SPEC_START_WITH_OS §3.4); any other start fails fast.
            let deadline = login_start.then(|| std::time::Instant::now() + crate::LOGIN_TRAY_WAIT);
            let mut attempts = 0u32;
            let handle = loop {
                attempts += 1;
                let tray = AgentMuxTray {
                    host: thread_host.clone(),
                    tx: tx.clone(),
                    running,
                };
                match tray.spawn() {
                    Ok(h) => {
                        if attempts > 1 {
                            thread_host.log(&format!(
                                "tray: StatusNotifier host appeared (attempt {attempts})"
                            ));
                        }
                        break h;
                    }
                    Err(e) if deadline.is_some_and(|d| std::time::Instant::now() < d) => {
                        if attempts == 1 {
                            thread_host.log(&format!(
                                "tray: no StatusNotifier host yet at login ({e}); waiting"
                            ));
                        }
                        std::thread::sleep(std::time::Duration::from_secs(1));
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("ksni spawn: {e}")));
                        return;
                    }
                }
            };
            let _ = ready_tx.send(Ok(()));
            while let Ok(u) = urx.recv() {
                let applied = match u {
                    Update::Refresh => handle.update(|_t: &mut AgentMuxTray| {}),
                    Update::Running(r) => handle.update(|t: &mut AgentMuxTray| t.running = r),
                };
                if applied.is_none() {
                    return; // tray service gone
                }
            }
        })
        .map_err(|e| e.to_string())?;

    // Bounded, like the Windows toast backend: a missing/wedged session bus
    // must not stall the host.
    match ready_rx.recv_timeout(timeout) {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(e),
        Err(_) => return Err(format!("tray did not start within {}s", timeout.as_secs())),
    }

    let wake_tx = utx.clone();
    let wake = TrayHandle::new(move || {
        let _ = wake_tx.send(Update::Refresh);
    });

    // Reachability poller — same contract as the Windows backend.
    std::thread::Builder::new()
        .name("agentmux-tray-status".into())
        .spawn(move || {
            let mut last = running;
            loop {
                std::thread::sleep(crate::STATUS_POLL);
                let now = host.reachable();
                if now != last {
                    last = now;
                    if utx.send(Update::Running(now)).is_err() {
                        return;
                    }
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok((wake, rx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sni_labels_escape_underscores_and_unescape_ampersands() {
        assert_eq!(sni_label("my_agent needs you"), "my__agent needs you");
        assert_eq!(sni_label("R&&D stopped"), "R&D stopped");
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Linux tray: StatusNotifierItem over D-Bus via `ksni`
//! (`SPEC_TRAY_OPTIONAL_BACKGROUND_SERVICE_2026_09_04.md` §2, §7.6), with the legacy X11 XEmbed
//! fallback (`SPEC_HEADLESS_TRAY_2026_12_19.md` §1.1).
//!
//! `ksni` rather than `tray-icon`'s GTK path: no second toolkit loop next to
//! CEF's. The service runs on ksni's thread; one small thread owns its blocking
//! handle (see `spawn` for why it can't live in Tokio). When no
//! StatusNotifier host answers and an X11 system-tray manager owns
//! `_NET_SYSTEM_TRAY_S<screen>`, the same thread hands off to the pure-X11
//! XEmbed backend in `linux_xembed`.
//!
//! Host caveats (documented, not fixable in-app): GNOME needs the
//! "AppIndicator and KStatusNotifierItem Support" extension; some SNI hosts
//! never deliver left-click `activate`, and the GNOME extension shows no
//! tooltips — so everything important is in the MENU.

use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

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

/// Which backend the tray should use (`SPEC_HEADLESS_TRAY_2026_12_19.md` §1.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    /// A StatusNotifier host answered.
    StatusNotifier,
    /// No host answered, but an X11 system-tray manager owns the selection.
    XEmbed,
    /// No host yet, at login, with time left on the bounded wait.
    Retry,
    /// No host and no X11 manager (or the wait has ended): no icon, one line.
    NoIcon,
}

/// Choose what to do after one StatusNotifier attempt. SNI is always preferred when a host
/// answers; XEmbed is only used when the X11 legacy manager exists; a login start retries until
/// its wait ends and a later start never retries.
pub(crate) fn decide(sni_available: bool, x11_manager: bool, login_start: bool, deadline_passed: bool) -> Decision {
    if sni_available {
        Decision::StatusNotifier
    } else if x11_manager {
        Decision::XEmbed
    } else if login_start && !deadline_passed {
        Decision::Retry
    } else {
        Decision::NoIcon
    }
}

type Ready = mpsc::Sender<Result<(TrayHandle, mpsc::Receiver<String>), String>>;

/// Start the Linux tray on a thread of its own. `ksni`'s `blocking` API drives its own
/// current-thread Tokio runtime (`RUNTIME.block_on`), which panics if entered from inside another
/// runtime — and hosts often call from one (`launcher`'s unpacked supervisor, or the tray helper's
/// own loop). Once the status notifier is running, one small thread owns its blocking handle.
pub fn spawn(host: Arc<dyn TrayHost>) -> Result<(TrayHandle, mpsc::Receiver<String>), String> {
    let login_start = host.login_start();
    let timeout = crate::ready_timeout(login_start);
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(TrayHandle, mpsc::Receiver<String>), String>>();
    std::thread::Builder::new()
        .name("agentmux-tray".into())
        .spawn(move || spawn_worker(host, login_start, ready_tx))
        .map_err(|e| e.to_string())?;

    // Bounded, like the Windows toast backend: a missing/wedged session bus
    // must not stall the host.
    match ready_rx.recv_timeout(timeout) {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(format!("tray did not start within {}s", timeout.as_secs())),
    }
}

fn spawn_worker(host: Arc<dyn TrayHost>, login_start: bool, ready: Ready) {
    // A login start retries while the StatusNotifier host is not up yet
    // (SPEC_START_WITH_OS §3.4); any other start fails fast.
    let deadline = login_start.then(|| Instant::now() + crate::LOGIN_TRAY_WAIT);
    let mut attempts = 0u32;
    loop {
        attempts += 1;
        let running = host.reachable();
        let (tx, rx) = mpsc::channel::<String>();
        let (utx, urx) = mpsc::channel::<Update>();
        let tray = AgentMuxTray { host: host.clone(), tx: tx.clone(), running };
        match tray.spawn() {
            Ok(handle) => {
                if attempts > 1 {
                    host.log(&format!("tray: StatusNotifier host appeared (attempt {attempts})"));
                }
                let wake_tx = utx.clone();
                let wake = TrayHandle::new(move || {
                    let _ = wake_tx.send(Update::Refresh);
                });
                if ready.send(Ok((wake, rx))).is_err() {
                    return;
                }
                // Reachability poller — same contract as the Windows backend.
                let poll_host = host.clone();
                let poll_utx = utx.clone();
                let _ = std::thread::Builder::new()
                    .name("agentmux-tray-status".into())
                    .spawn(move || {
                        let mut last = running;
                        loop {
                            std::thread::sleep(crate::STATUS_POLL);
                            let now = poll_host.reachable();
                            if now != last {
                                last = now;
                                if poll_utx.send(Update::Running(now)).is_err() {
                                    return;
                                }
                            }
                        }
                    });
                while let Ok(u) = urx.recv() {
                    let applied = match u {
                        Update::Refresh => handle.update(|_t: &mut AgentMuxTray| {}),
                        Update::Running(r) => handle.update(|t: &mut AgentMuxTray| t.running = r),
                    };
                    if applied.is_none() {
                        return; // tray service gone
                    }
                }
                return;
            }
            Err(e) => {
                let manager = crate::linux_xembed::manager_available();
                let passed = deadline.is_some_and(|d| Instant::now() >= d);
                match decide(false, manager, login_start, passed) {
                    Decision::XEmbed => {
                        match crate::linux_xembed::spawn(host.clone()) {
                            Ok(v) => {
                                let _ = ready.send(Ok(v));
                            }
                            Err(xe) => {
                                let _ = ready.send(Err(format!(
                                    "no tray icon: no StatusNotifier host ({e}) and the X11 XEmbed tray did not start ({xe})"
                                )));
                            }
                        }
                        return;
                    }
                    Decision::Retry => {
                        if attempts == 1 {
                            host.log(&format!("tray: no StatusNotifier host yet at login ({e}); waiting"));
                        }
                        std::thread::sleep(Duration::from_secs(1));
                    }
                    Decision::NoIcon => {
                        let _ = ready.send(Err(format!(
                            "no tray icon: no StatusNotifier host ({e}) and no X11 system-tray manager"
                        )));
                        return;
                    }
                    Decision::StatusNotifier => unreachable!("SNI is only chosen after a successful spawn"),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sni_labels_escape_underscores_and_unescape_ampersands() {
        assert_eq!(sni_label("my_agent needs you"), "my__agent needs you");
        assert_eq!(sni_label("R&&D stopped"), "R&D stopped");
    }

    #[test]
    fn status_notifier_is_preferred_whenever_a_host_answers() {
        assert_eq!(decide(true, false, false, false), Decision::StatusNotifier);
        assert_eq!(decide(true, true, false, false), Decision::StatusNotifier);
        assert_eq!(decide(true, false, true, true), Decision::StatusNotifier);
    }

    #[test]
    fn xembed_is_the_fallback_only_when_an_x11_manager_exists() {
        assert_eq!(decide(false, true, false, false), Decision::XEmbed);
        assert_eq!(decide(false, true, true, false), Decision::XEmbed);
        assert_eq!(decide(false, false, false, false), Decision::NoIcon);
    }

    #[test]
    fn a_login_start_retries_within_its_bounded_wait_and_otherwise_gives_no_icon() {
        assert_eq!(decide(false, false, true, false), Decision::Retry);
        assert_eq!(decide(false, false, true, true), Decision::NoIcon);
        assert_eq!(decide(false, false, false, false), Decision::NoIcon);
    }
}

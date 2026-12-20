// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Shared tray: the platform tray backends (Windows notification area, macOS
//! menu bar, Linux StatusNotifierItem), icon helpers, menu primitives and the
//! macOS accessory pump (`docs/specs/SPEC_HEADLESS_TRAY_2026_12_19.md` §4.1).
//!
//! One backend serves both the desktop launcher's tray and the Headless tray
//! helper. A host (the launcher, or the `agentmux-tray` helper) supplies its
//! menu, tooltip, icon and reachability check through [`TrayHost`]; the backend
//! turns native clicks into action ids on a channel and wakes on
//! [`TrayHandle::refresh`] when the host's state changes.

pub mod helper;
pub mod icons;
pub mod menu;
pub mod session;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod linux_xembed;

use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

pub use menu::MenuEntry;

/// How long a backend waits for its icon to actually exist before `start`
/// reports success. Every backend builds the icon on another thread (Windows:
/// its pump thread; macOS: the AppKit main thread; Linux: the ksni thread), and
/// a caller must not treat a requested icon as started when it failed to build.
pub const READY_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a login start keeps trying for a Linux tray host that is not up yet
/// (SPEC_START_WITH_OS_2026_09_25.md §3.4).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub const LOGIN_TRAY_WAIT: Duration = Duration::from_secs(45);

/// A Linux login start's ready timeout: long enough to cover the retries a
/// login start makes there. Windows and macOS do not retry.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn ready_timeout(login_start: bool) -> Duration {
    if login_start {
        LOGIN_TRAY_WAIT + READY_TIMEOUT
    } else {
        READY_TIMEOUT
    }
}

/// How often backends re-check whether the host is actually reachable.
pub const STATUS_POLL: Duration = Duration::from_secs(5);

/// The tooltip: a title line and an optional description line.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tooltip {
    pub title: String,
    pub description: String,
}

impl Tooltip {
    /// The one-string form Windows and macOS take (`title\ndescription`).
    pub fn full(&self) -> String {
        if self.description.is_empty() {
            self.title.clone()
        } else {
            format!("{}\n{}", self.title, self.description)
        }
    }
}

/// The icon a host wants shown.
#[derive(Clone)]
pub enum IconSource {
    /// RGBA8 pixels, row-major. `template` marks a macOS template image (only
    /// the alpha channel matters).
    Rgba {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        template: bool,
    },
    /// A Windows icon resource embedded in the current exe (ordinal).
    Resource { ordinal: u16 },
}

impl IconSource {
    /// The alpha-mask flag: macOS template images are tinted by the system.
    pub fn is_template(&self) -> bool {
        matches!(self, IconSource::Rgba { template: true, .. })
    }
}

/// What a tray backend needs to know and render for its host.
///
/// `running` is the backend's latest answer from [`TrayHost::reachable`],
/// passed to `menu`/`tooltip` so the menu reflects the state the icon claims.
pub trait TrayHost: Send + Sync + 'static {
    /// The current menu, in display order.
    fn menu(&self, running: bool) -> Vec<MenuEntry>;
    /// Tooltip text.
    fn tooltip(&self, running: bool) -> Tooltip;
    /// The icon to show now.
    fn icon(&self) -> IconSource;
    /// Is the thing the icon represents reachable right now?
    fn reachable(&self) -> bool;
    /// The action id sent on a left click of the icon itself.
    fn primary_action(&self) -> String;
    /// Whether the icon should show an attention state (Linux SNI status).
    fn needs_attention(&self) -> bool {
        false
    }
    /// Whether this start is at login (Linux retries a late StatusNotifier host).
    fn login_start(&self) -> bool {
        false
    }
    /// One log line, for the host's own log.
    fn log(&self, message: &str);
}

/// A handle to the running tray: wake it to rebuild its menu/tooltip/icon from
/// the host's current state.
#[derive(Clone)]
pub struct TrayHandle {
    refresh: Arc<dyn Fn() + Send + Sync>,
    shutdown: Arc<dyn Fn() + Send + Sync>,
}

impl TrayHandle {
    pub(crate) fn new(refresh: impl Fn() + Send + Sync + 'static) -> TrayHandle {
        TrayHandle { refresh: Arc::new(refresh), shutdown: Arc::new(|| {}) }
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) fn with_shutdown(
        refresh: impl Fn() + Send + Sync + 'static,
        shutdown: impl Fn() + Send + Sync + 'static,
    ) -> TrayHandle {
        TrayHandle { refresh: Arc::new(refresh), shutdown: Arc::new(shutdown) }
    }

    /// Ask the backend to reread the host (menu, tooltip, icon, reachability)
    /// and redraw. Cheap and safe to call from any thread.
    pub fn refresh(&self) {
        (self.refresh)();
    }

    /// Ask the backend to remove the icon now, before the process exits, so the
    /// OS does not leave a dead icon behind (Windows `Shell_NotifyIcon` `NIM_DELETE`).
    pub fn shutdown(&self) {
        (self.shutdown)();
    }
}

/// The receiver half of a tray: action ids (from menu items and the icon's
/// primary click) sent as the person picks them.
pub type ActionReceiver = mpsc::Receiver<String>;

/// Start the tray for `host` on this platform. Returns the refresh handle and
/// the action-id receiver. `Err` when there is no backend or the icon could not
/// be built; callers treat that as "no tray", never as a fatal error.
pub fn start(host: Arc<dyn TrayHost>) -> Result<(TrayHandle, ActionReceiver), String> {
    #[cfg(target_os = "windows")]
    {
        return windows::spawn(host);
    }
    #[cfg(target_os = "macos")]
    {
        return macos::spawn(host);
    }
    #[cfg(target_os = "linux")]
    {
        return linux::spawn(host);
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = host;
        Err("no tray backend on this platform".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn tray_handle_shutdown_runs_its_callback() {
        let called = Arc::new(AtomicBool::new(false));
        let flag = called.clone();
        let handle = TrayHandle::with_shutdown(|| {}, move || flag.store(true, Ordering::SeqCst));
        handle.shutdown();
        assert!(called.load(Ordering::SeqCst));
        TrayHandle::new(|| {}).shutdown();
    }

    #[test]
    fn tooltip_joins_only_a_nonempty_description() {
        assert_eq!(Tooltip { title: "AgentMux v1".into(), description: String::new() }.full(), "AgentMux v1");
        assert_eq!(
            Tooltip { title: "AgentMux v1".into(), description: "1 agent needs you".into() }.full(),
            "AgentMux v1\n1 agent needs you"
        );
    }
}

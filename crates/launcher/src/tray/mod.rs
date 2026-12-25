// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Desktop tray: this launcher's menu and actions, on the shared
//! `agentmux-tray` platform backends (`crates/tray`).
//!
//! The platform code (Windows notification-area pump, macOS menu bar, Linux
//! StatusNotifierItem), icon resources and the macOS accessory pump live in
//! `crates/tray` so the Headless tray helper uses the same implementation.
//! This module keeps the desktop's own menu model, notification-hub entries,
//! action loop and reachability probe, and adapts them through `TrayHost`.
//!
//! When it runs: `AGENTMUX_TRAY` or `AGENTMUX_BACKGROUND_SERVICE` (presence-based,
//! matching the `AGENTMUX_DEV` idiom). `background_config` sets them from two
//! separate settings: `app:showtray` (the icon, **on by default**) and
//! `app:runinbackground` (keep running after the last window closes, **opt-in**).
//! Background mode forces the icon (`should_enable`), and the converse holds
//! too: when the tray was requested but failed to start, [`unavailable`] tells
//! the host spawn to drop background mode, so there is never a resident process
//! without an icon.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;

#[cfg(any(target_os = "windows", target_os = "linux"))]
use agentmux_common::time::now_ms;
use agentmux_tray::{IconSource, MenuEntry, Tooltip, TrayHost};

// Notification-hub menu entries (desktop only; the Headless tray has no
// notification hub).
pub(crate) mod notify_menu;

/// Set when the tray was requested but could not start. Read by the host spawn.
static TRAY_UNAVAILABLE: AtomicBool = AtomicBool::new(false);

/// The tray was requested but failed to start, so background mode must not be
/// handed to the host: closing the last window would otherwise leave a
/// resident process with no icon and no visible way to quit it.
pub fn unavailable() -> bool {
    TRAY_UNAVAILABLE.load(Ordering::SeqCst)
}

/// What the user picked from the tray menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    /// "New Window" (or "Start AgentMux" when the service is down) — also a
    /// left-click / double-click on the icon itself.
    OpenWindow,
    /// "Quit AgentMux" — a genuine, user-intended full shutdown.
    Quit,
    /// The "Start at login" check item: flips `app:startatlogin`.
    ToggleStartAtLogin,
}

impl TrayAction {
    /// The host IPC command this action forwards, if it goes to the host at
    /// all. Kept next to the enum so every path maps the same way.
    pub fn host_cmd(self) -> Option<&'static str> {
        Some(match self {
            TrayAction::OpenWindow => "open_new_window",
            TrayAction::Quit => "quit_app",
            TrayAction::ToggleStartAtLogin => return None,
        })
    }

    fn action_id(self) -> &'static str {
        match self {
            TrayAction::OpenWindow => "open_window",
            TrayAction::Quit => "quit",
            TrayAction::ToggleStartAtLogin => "toggle_start_at_login",
        }
    }
}

/// Is the background service actually reachable *right now*?
///
/// Deliberately the same question `forward_host_cmd` has to answer — port file
/// readable AND the host's IPC port accepting a connection — because that is
/// what the indicator should mean: "would Open work if you clicked it?".
pub fn service_reachable(data_dir: &Path, dir_hash: &str) -> bool {
    let port_file = data_dir.join(format!("ipc-port-{}", dir_hash));
    let Ok(contents) = std::fs::read_to_string(&port_file) else {
        return false;
    };
    let Some((port_str, _token)) = contents.trim().split_once(':') else {
        return false;
    };
    let Ok(port) = port_str.parse::<u16>() else {
        return false;
    };
    let addr: std::net::SocketAddr = ([127, 0, 0, 1], port).into();
    let reachable = std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(400)).is_ok();
    if reachable {
        crate::host_restart::host_reachable();
    }
    reachable
}

/// Forward a tray action to the host, retrying while the failure is
/// `Transient`.
///
/// The tray starts as soon as the single-instance pipe/socket is claimed —
/// before `srv`/`host` are spawned, and well before the host publishes
/// `ipc-port-<hash>`. So a user who clicks Quit (or Open) during startup hits
/// exactly the `Transient` case `ForwardError` already distinguishes. Retries
/// only `Transient`; `Fatal` means the port file was readable but the HTTP path
/// failed, so it is logged once and dropped. The budget covers a slow cold
/// start without leaving a click queued forever.
pub fn forward_tray_cmd(data_dir: &Path, dir_hash: &str, cmd: &str) {
    use crate::second_instance::{forward_host_cmd, ForwardError};

    const MAX_ATTEMPTS: u32 = 30;
    const DELAY: std::time::Duration = std::time::Duration::from_secs(1);

    for attempt in 1..=MAX_ATTEMPTS {
        match forward_host_cmd(data_dir, dir_hash, cmd) {
            Ok(()) => {
                crate::log(&format!("tray: {} forwarded (attempt {})", cmd, attempt));
                return;
            }
            Err(ForwardError::Transient(e)) => {
                if attempt == MAX_ATTEMPTS {
                    crate::log(&format!(
                        "tray: {} gave up after {} transient failures ({}) — host never became reachable",
                        cmd, MAX_ATTEMPTS, e
                    ));
                    return;
                }
                std::thread::sleep(DELAY);
            }
            Err(ForwardError::Fatal(e) | ForwardError::Unanswered(e)) => {
                crate::log(&format!("tray: {} failed fatally, not retrying: {}", cmd, e));
                return;
            }
        }
    }
}

#[cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
fn action_id_for_notify(action: &notify_menu::NotifyMenuAction) -> String {
    use notify_menu::{NotifyMenuAction, PauseChoice};
    match action {
        NotifyMenuAction::Open(id) => format!("notify:open:{}", id),
        NotifyMenuAction::Pause(PauseChoice::Minutes(m)) => format!("notify:pause:{}", m),
        NotifyMenuAction::Pause(PauseChoice::UntilTomorrow) => "notify:pause:tomorrow".to_string(),
        NotifyMenuAction::Resume => "notify:resume".to_string(),
    }
}

fn parse_notify_action(id: &str) -> Option<notify_menu::NotifyMenuAction> {
    use notify_menu::{NotifyMenuAction, PauseChoice};
    if let Some(rest) = id.strip_prefix("notify:open:") {
        return Some(NotifyMenuAction::Open(rest.to_string()));
    }
    if let Some(rest) = id.strip_prefix("notify:pause:") {
        return Some(match rest {
            "tomorrow" => NotifyMenuAction::Pause(PauseChoice::UntilTomorrow),
            "30" => NotifyMenuAction::Pause(PauseChoice::Minutes(30)),
            "60" => NotifyMenuAction::Pause(PauseChoice::Minutes(60)),
            "240" => NotifyMenuAction::Pause(PauseChoice::Minutes(240)),
            _ => return None,
        });
    }
    if id == "notify:resume" {
        return Some(NotifyMenuAction::Resume);
    }
    None
}

#[cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
fn notify_entry_to_menu(entry: notify_menu::NotifyMenuEntry) -> MenuEntry {
    use notify_menu::NotifyMenuEntry;
    match entry {
        NotifyMenuEntry::Item { label, action } => {
            MenuEntry::item(action_id_for_notify(&action), label)
        }
        NotifyMenuEntry::Submenu { label, items } => MenuEntry::Submenu {
            label,
            items: items.into_iter().map(notify_entry_to_menu).collect(),
        },
        NotifyMenuEntry::Separator => MenuEntry::Separator,
    }
}

fn parse_tray_action(id: &str) -> Option<TrayAction> {
    match id {
        "open_window" => Some(TrayAction::OpenWindow),
        "quit" => Some(TrayAction::Quit),
        "toggle_start_at_login" => Some(TrayAction::ToggleStartAtLogin),
        _ => None,
    }
}

fn handle_action(action: &str, data_dir: &Path, dir_hash: &str) {
    if let Some(parsed) = parse_tray_action(action) {
        match parsed.host_cmd() {
            Some("quit_app") => crate::quit_ask::quit_from_tray(data_dir, dir_hash),
            Some(cmd) => forward_tray_cmd(data_dir, dir_hash, cmd),
            None => crate::start_at_login::toggle(),
        }
        return;
    }
    match parse_notify_action(action) {
        Some(a) => crate::notify::tray_request(a),
        None => crate::log(&format!("tray: unknown action {}", action)),
    }
}

/// Drain user actions from the tray backend and handle each.
///
/// Called by every supervisor right after `start_if_enabled` returns a
/// receiver. Detached on purpose: it blocks on `recv` and ends when the
/// backend drops its sender (i.e. at process exit). Its only contact with the
/// supervisor is the channel — no shared locks.
pub fn spawn_action_loop(
    rx: mpsc::Receiver<String>,
    data_dir: PathBuf,
    dir_hash: String,
) {
    std::thread::Builder::new()
        .name("agentmux-tray-actions".into())
        .spawn(move || {
            while let Ok(action) = rx.recv() {
                handle_action(&action, &data_dir, &dir_hash);
            }
            crate::log("tray: action loop ended");
        })
        .ok();
}

/// A menu entry, resolved from the platform-neutral model below.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    pub label: String,
    pub action: TrayAction,
    /// `Some` for a check item.
    pub check: Option<Check>,
}

/// A check item's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Check {
    pub checked: bool,
    /// False until the value is known; clicking an unknown state would guess.
    pub enabled: bool,
}

/// The desktop tray menu, as data.
///
/// Deliberately tiny: open a window, start at login, or quit. `running` drives
/// the first item's label so the icon doubles as an honest status readout;
/// `start_at_login` is `app:startatlogin` as srv last reported it (`None` until
/// known), shown as a check item.
pub fn menu_model(running: bool, start_at_login: Option<bool>) -> Vec<MenuItem> {
    vec![
        MenuItem {
            label: crate::host_restart::first_item_label(running, crate::host_restart::under_way()).to_string(),
            action: TrayAction::OpenWindow,
            check: None,
        },
        MenuItem {
            label: "Start at login".to_string(),
            action: TrayAction::ToggleStartAtLogin,
            check: Some(Check {
                checked: start_at_login.unwrap_or(false),
                enabled: start_at_login.is_some(),
            }),
        },
        MenuItem {
            label: "Quit AgentMux".to_string(),
            action: TrayAction::Quit,
            check: None,
        },
    ]
}

/// Tooltip base shown on hover: just the name and version.
pub fn tooltip() -> String {
    format!("AgentMux v{}", env!("CARGO_PKG_VERSION"))
}

/// Should the tray be started at all?
pub fn should_enable(tray: bool, background_service: bool) -> bool {
    tray || background_service
}

/// Read the tray switch from the environment (`background_config` sets it
/// from `app:showtray`). Presence-based.
pub fn tray_opt_in_from_env() -> bool {
    std::env::var("AGENTMUX_TRAY").is_ok()
}

/// Background-service mode, as the host reads it.
pub fn background_service_from_env() -> bool {
    std::env::var("AGENTMUX_BACKGROUND_SERVICE").is_ok()
}

/// The launcher's host callbacks for the shared tray backend.
struct DesktopHost {
    data_dir: PathBuf,
    dir_hash: String,
}

impl TrayHost for DesktopHost {
    fn menu(&self, running: bool) -> Vec<MenuEntry> {
        let mut out = Vec::new();
        // The notification hub has a presenter only on Windows and Linux; macOS keeps the plain menu model.
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        {
            let nstate = notify_menu::get();
            for entry in notify_menu::menu(&nstate, now_ms()) {
                out.push(notify_entry_to_menu(entry));
            }
        }
        for entry in menu_model(running, crate::start_at_login::current()) {
            out.push(MenuEntry::Item {
                id: entry.action.action_id().to_string(),
                label: entry.label,
                enabled: entry.check.map_or(true, |c| c.enabled),
                checked: entry.check.map(|c| c.checked),
            });
        }
        out
    }

    fn tooltip(&self, _running: bool) -> Tooltip {
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        let description = notify_menu::tooltip_suffix(&notify_menu::get(), now_ms()).unwrap_or_default();
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        let description = String::new();
        Tooltip { title: tooltip(), description }
    }

    fn icon(&self) -> IconSource {
        #[cfg(target_os = "windows")]
        {
            if self.needs_attention() {
                if let Some(src) = agentmux_tray::icons::windows_attention_source() {
                    return src;
                }
            }
            return agentmux_tray::icons::windows_brand_source();
        }
        #[cfg(target_os = "macos")]
        {
            return agentmux_tray::icons::menubar_template_source();
        }
        #[cfg(target_os = "linux")]
        {
            return agentmux_tray::icons::linux_brand_source();
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        {
            agentmux_tray::icons::linux_brand_source()
        }
    }

    fn reachable(&self) -> bool {
        service_reachable(&self.data_dir, &self.dir_hash)
    }

    fn primary_action(&self) -> String {
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        {
            let nstate = notify_menu::get();
            if let Some(first) = nstate.attention.first() {
                return action_id_for_notify(&notify_menu::NotifyMenuAction::Open(first.id.clone()));
            }
        }
        TrayAction::OpenWindow.action_id().to_string()
    }

    fn needs_attention(&self) -> bool {
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        {
            !notify_menu::get().attention.is_empty()
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        {
            false
        }
    }

    fn login_start(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            crate::autostart::login_start()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    fn log(&self, message: &str) {
        crate::log(message);
    }
}

fn platform_name() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "windows"
    }
    #[cfg(target_os = "macos")]
    {
        "macos"
    }
    #[cfg(target_os = "linux")]
    {
        "linux"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        "unsupported"
    }
}

/// Start the tray if enabled, returning the receiver the caller polls for
/// user actions. `None` when the tray is disabled or unsupported on this
/// platform — callers treat that as "no tray", never as an error.
///
/// Non-fatal by construction: a tray that fails to start must never take the
/// app down with it.
pub fn start_if_enabled(
    data_dir: PathBuf,
    dir_hash: String,
) -> Option<mpsc::Receiver<String>> {
    if !should_enable(tray_opt_in_from_env(), background_service_from_env()) {
        return None;
    }
    let host = Arc::new(DesktopHost { data_dir, dir_hash });
    match agentmux_tray::start(host) {
        Ok((handle, rx)) => {
            let wake = handle.clone();
            notify_menu::set_wake(Box::new(move || wake.refresh()));
            crate::log(&format!("tray: started ({})", platform_name()));
            Some(rx)
        }
        Err(e) => {
            TRAY_UNAVAILABLE.store(true, Ordering::SeqCst);
            crate::log(&format!(
                "tray: failed to start, continuing without it and without background mode: {}",
                e
            ));
            None
        }
    }
}

#[cfg(test)]
mod tray_model_tests {
    use super::*;

    #[test]
    fn tray_shows_when_on_and_always_in_background_mode() {
        assert!(should_enable(true, true));
        assert!(should_enable(true, false));
        assert!(should_enable(false, true));
        assert!(!should_enable(false, false));
    }

    #[test]
    fn menu_offers_new_window_start_at_login_and_quit_in_that_order() {
        let m = menu_model(true, Some(false));
        assert_eq!(m.len(), 3, "menu is deliberately minimal");
        assert_eq!(m[0].action, TrayAction::OpenWindow);
        assert_eq!(m[1].action, TrayAction::ToggleStartAtLogin);
        assert_eq!(m[2].action, TrayAction::Quit);
    }

    #[test]
    fn start_at_login_is_a_check_item_that_mirrors_the_setting() {
        let item = |v| menu_model(true, v).into_iter().find(|i| i.action == TrayAction::ToggleStartAtLogin).unwrap();
        assert_eq!(item(Some(true)).check, Some(Check { checked: true, enabled: true }));
        assert_eq!(item(Some(false)).check, Some(Check { checked: false, enabled: true }));
        assert_eq!(item(None).check, Some(Check { checked: false, enabled: false }));
        assert!(menu_model(true, None).iter().filter(|i| i.action != TrayAction::ToggleStartAtLogin).all(|i| i.check.is_none()));
    }

    #[test]
    fn menu_reports_running_state_honestly() {
        assert_eq!(menu_model(true, Some(false))[0].label, "New Window");
        assert_eq!(menu_model(false, Some(false))[0].label, "Start AgentMux");
    }

    #[test]
    fn tooltip_is_just_the_name_and_version() {
        assert_eq!(tooltip(), format!("AgentMux v{}", env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn actions_map_to_the_existing_host_commands() {
        assert_eq!(TrayAction::OpenWindow.host_cmd(), Some("open_new_window"));
        assert_eq!(TrayAction::Quit.host_cmd(), Some("quit_app"));
        assert_eq!(TrayAction::ToggleStartAtLogin.host_cmd(), None, "handled in the launcher");
    }

    #[test]
    fn quit_is_always_offered_regardless_of_running_state() {
        for running in [true, false] {
            assert!(
                menu_model(running, None).iter().any(|i| i.action == TrayAction::Quit),
                "quit missing when running={}",
                running
            );
        }
    }

    #[test]
    fn notify_action_ids_round_trip() {
        use notify_menu::{NotifyMenuAction, PauseChoice};
        for action in [
            NotifyMenuAction::Open("n-123".to_string()),
            NotifyMenuAction::Pause(PauseChoice::Minutes(30)),
            NotifyMenuAction::Pause(PauseChoice::Minutes(60)),
            NotifyMenuAction::Pause(PauseChoice::Minutes(240)),
            NotifyMenuAction::Pause(PauseChoice::UntilTomorrow),
            NotifyMenuAction::Resume,
        ] {
            let id = action_id_for_notify(&action);
            assert_eq!(parse_notify_action(&id), Some(action));
        }
        assert_eq!(parse_notify_action("open_window"), None);
        assert_eq!(parse_notify_action("notify:pause:5"), None);
    }
}

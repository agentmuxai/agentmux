// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Optional system-tray / menu-bar icon — issue #2977 Workstream 1,
//! `docs/specs/SPEC_TRAY_OPTIONAL_BACKGROUND_SERVICE_2026_09_04.md`.
//!
//! ## Why this lives in the launcher, not the host
//!
//! §2 of the spec puts tray ownership in `agentmux-launcher` deliberately: the
//! icon must survive `host` crashes and restarts, and the launcher is the
//! process that outlives them. It is also the process that already knows how
//! to ask for a new window (`second_instance::forward_open_new_window`).
//!
//! ## The event-loop problem (§7.5)
//!
//! The spec originally assumed the tray would "coexist with whatever message
//! pump the launcher already runs for its splash". **There is no such pump on
//! Windows** — the splash creates a real window but registers `DefWindowProcW`
//! and polls, which works only because it is layered, non-activating, and
//! takes no input. The launcher's real loop is Tokio. So the Windows backend
//! here *introduces* a message pump on a dedicated thread; see `windows.rs`.
//!
//! macOS is the opposite: AppKit insists the status item be created *and*
//! driven on the main thread, and the launcher's main thread already pumps
//! `NSApplication` for the process lifetime. So the macOS backend does not
//! own a thread at all — it queues a request the main-thread pump services,
//! see `macos.rs`. Linux uses `ksni`, which is pure D-Bus and needs no
//! toolkit loop at all.
//!
//! ## What is shared
//!
//! Everything downstream of "the user picked something" is platform-neutral
//! and lives here: the menu model, the reachability probe that drives the
//! icon's state, the retrying forwarder to the host, and the action loop the
//! supervisor spawns. A new backend only has to turn native events into
//! `TrayAction`s and call `spawn_action_loop` from its supervisor.
//!
//! ## When it runs
//!
//! When `AGENTMUX_TRAY` or `AGENTMUX_BACKGROUND_SERVICE` is set
//! (presence-based, matching the `AGENTMUX_DEV` idiom). `background_config`
//! sets them from two separate settings: `app:showtray` (the icon, **on by
//! default**) and `app:runinbackground` (keep running after the last window
//! closes, **opt-in**). Background mode forces the icon (`should_enable`), and
//! the converse holds too: when the tray was requested but failed to start,
//! [`unavailable`] tells the host spawn to drop background mode, so there is
//! never a resident process without an icon. See
//! `docs/reports/REPORT_TRAY_BACKGROUND_DEFAULT_ON_2026_09_28.md` for why the
//! two are kept apart.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

/// How long a backend waits for its icon to actually exist before `spawn`
/// reports success. Every backend builds the icon on another thread (Windows:
/// its pump thread; macOS: the AppKit main thread; Linux: the ksni thread), and
/// `start_if_enabled` must not report success for an icon that was only
/// *requested*: `unavailable` depends on it (ReAgent P1s on #3785).
pub(crate) const READY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// How long a login start keeps trying for a tray host that is not up yet
/// (`SPEC_START_WITH_OS_2026_09_25.md` §3.4). At login the Linux StatusNotifier
/// watcher can register after the autostart entry runs; nobody is looking at a
/// login start yet, and a late tray beats a window nobody asked for.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) const LOGIN_TRAY_WAIT: std::time::Duration = std::time::Duration::from_secs(45);

/// The Linux backend's ready timeout: long enough to cover the retries a
/// login start makes there. Windows and macOS do not retry (their icon does
/// not depend on another process being up), so they keep `READY_TIMEOUT` and
/// a failed start still falls back fast.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn ready_timeout(login_start: bool) -> std::time::Duration {
    if login_start {
        LOGIN_TRAY_WAIT + READY_TIMEOUT
    } else {
        READY_TIMEOUT
    }
}

/// Set when the tray was requested but could not start. Read by the host spawn.
static TRAY_UNAVAILABLE: AtomicBool = AtomicBool::new(false);

/// The tray was requested but failed to start, so background mode must not be
/// handed to the host: closing the last window would otherwise leave a
/// resident process with no icon and no visible way to quit it.
pub fn unavailable() -> bool {
    TRAY_UNAVAILABLE.load(Ordering::SeqCst)
}

// No macOS menu-bar backend yet (SPEC_OS_NOTIFICATIONS_SYSTEM_2026_09_24.md §6.2).
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(crate) mod notify_menu;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "macos")]
pub(crate) mod macos;
#[cfg(target_os = "linux")]
mod linux;

/// What the user picked from the tray menu. Platform backends translate their
/// native click/menu events into these; everything downstream is
/// platform-neutral, so the handling logic is written and tested once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    /// "New Window" (or "Start AgentMux" when the service is down) — also a
    /// left-click / double-click on the icon itself.
    /// Reuses the existing `open_new_window` forward rather than introducing a
    /// second way to make a window (see §7.5.1: the reopen path already exists
    /// and is what the macOS reopen delegate uses).
    OpenWindow,
    /// "Quit AgentMux" — a genuine, user-intended full shutdown, distinct from
    /// closing the last window while background-service mode is on.
    Quit,
    /// The "Start at login" check item: flips `app:startatlogin`
    /// (`crate::start_at_login`). Handled in the launcher, not the host.
    ToggleStartAtLogin,
}

impl TrayAction {
    /// The host IPC command this action forwards, if it goes to the host at
    /// all. Kept next to the enum so every backend maps the same way.
    pub fn host_cmd(self) -> Option<&'static str> {
        Some(match self {
            // Exactly the path a second launch / the macOS reopen delegate
            // uses — see design doc §7.5.1.
            TrayAction::OpenWindow => "open_new_window",
            // Graceful: `quit_app` drains with LauncherRequested so srv still
            // gets its per-window cleanup. Killing the process tree from the
            // launcher instead would leak srv rows and resurrect ghost windows
            // on next launch.
            TrayAction::Quit => "quit_app",
            TrayAction::ToggleStartAtLogin => return None,
        })
    }
}

/// How often backends re-check whether the background service is actually
/// reachable. Cheap (a loopback connect with a short timeout) and slow enough
/// to be invisible; the icon is a status indicator, not a monitor.
pub const STATUS_POLL: std::time::Duration = std::time::Duration::from_secs(5);

/// Is the background service actually reachable *right now*?
///
/// Deliberately the same question `forward_host_cmd` has to answer — port file
/// readable AND the host's IPC port accepting a connection — because that is
/// what the indicator should mean: "would Open work if you clicked it?".
/// Checking only that the port file exists would keep claiming "running" after
/// a host crash, since the file outlives a hard exit (see `lib.rs`, which
/// removes it only on a clean `run_message_loop` return).
pub fn service_reachable(data_dir: &std::path::Path, dir_hash: &str) -> bool {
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
/// exactly the `Transient` case `ForwardError` already distinguishes: "the
/// instance is alive but not serving IPC yet". Dropping that request meant a
/// startup-time Quit silently did nothing and the app carried on booting
/// (Codex P2 on PR #2996).
///
/// Retries only `Transient`. `Fatal` means the port file was readable but the
/// HTTP path failed — a hung or genuinely broken host, where retrying just
/// hides the problem, so it is logged once and dropped.
///
/// The budget covers a slow cold start (first-run Defender scan, CEF init)
/// without leaving a click queued forever: a request the user made a minute
/// ago is no longer one they want acted on.
pub fn forward_tray_cmd(data_dir: &std::path::Path, dir_hash: &str, cmd: &str) {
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
            Err(ForwardError::Fatal(e)) => {
                crate::log(&format!("tray: {} failed fatally, not retrying: {}", cmd, e));
                return;
            }
        }
    }
}

/// Drain user actions from a backend and forward each to the host.
///
/// Called by every supervisor right after `start_if_enabled` returns a
/// receiver. Detached on purpose: it blocks on `recv` and ends when the
/// backend drops its sender (i.e. at process exit). Its only contact with the
/// supervisor is the channel — no shared locks — so a wedged forward can stall
/// nothing but itself.
pub fn spawn_action_loop(
    rx: mpsc::Receiver<TrayAction>,
    data_dir: std::path::PathBuf,
    dir_hash: String,
) {
    std::thread::Builder::new()
        .name("agentmux-tray-actions".into())
        .spawn(move || {
            while let Ok(action) = rx.recv() {
                match action.host_cmd() {
                    Some("quit_app") => crate::quit_ask::quit_from_tray(&data_dir, &dir_hash),
                    Some(cmd) => forward_tray_cmd(&data_dir, &dir_hash, cmd),
                    None => crate::start_at_login::toggle(),
                }
            }
            crate::log("tray: action loop ended");
        })
        .ok();
}

/// A menu entry, resolved from the platform-neutral model below. Kept as data
/// (rather than built directly against `muda`/`ksni` types) so the menu's
/// composition is unit-testable without a display server.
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

/// The tray menu, as data.
///
/// Deliberately tiny. The spec's §2 rejects a native OS menu as the *panel*
/// ("too limited for agent chat" — that is Workstream 3, a real CEF window),
/// so this menu is only a launcher: open a window, start at login, or quit.
/// Anything richer belongs in the panel, not here.
///
/// `running` drives the first item's label so the icon doubles as an honest
/// status readout, which Workstream 4 requires of it ("the tray icon itself
/// must be a reliable 'is it actually running' indicator").
///
/// `start_at_login` is `app:startatlogin` as srv last reported it (`None`
/// until known), shown as a check item. The Settings toggle writes the same
/// setting, so the two always agree (`SPEC_START_WITH_OS_2026_09_25.md` §3.9).
pub fn menu_model(running: bool, start_at_login: Option<bool>) -> Vec<MenuItem> {
    vec![
        MenuItem {
            // "New Window" rather than "Open AgentMux": the icon's presence
            // already says AgentMux is up, so "Open" read as a no-op for a
            // state the user can see is true. When the service is NOT
            // reachable the wording still has to change — "New Window" would
            // promise something that cannot happen — hence "Start AgentMux".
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

/// Tooltip shown on hover: just the name and version. The running state is
/// reported by the menu's first item ("New Window" / "Start AgentMux").
pub fn tooltip() -> String {
    format!("AgentMux v{}", env!("CARGO_PKG_VERSION"))
}

/// Should the tray be started at all?
///
/// When the tray is on (`app:showtray`, on by default), or whenever
/// background-service mode is on: a resident process must always show an
/// icon, so background mode forces it. Without background mode the icon
/// simply lives as long as the app does: closing the last window quits, and
/// the icon goes with the process.
pub fn should_enable(tray: bool, background_service: bool) -> bool {
    tray || background_service
}

/// Read the tray switch from the environment (`background_config` sets it
/// from `app:showtray`). Presence-based, matching `AGENTMUX_DEV` and
/// `AGENTMUX_BACKGROUND_SERVICE`.
pub fn tray_opt_in_from_env() -> bool {
    std::env::var("AGENTMUX_TRAY").is_ok()
}

/// Background-service mode, as the host reads it. The launcher needs its own
/// read because it decides whether to show the icon before/independently of
/// the host reporting in.
pub fn background_service_from_env() -> bool {
    std::env::var("AGENTMUX_BACKGROUND_SERVICE").is_ok()
}

/// Start the tray if enabled, returning the receiver the caller polls for
/// user actions. `None` when the tray is disabled or unsupported on this
/// platform — callers treat that as "no tray", never as an error.
///
/// Non-fatal by construction: a tray that fails to start must never take the
/// app down with it. The launcher supervises `srv` and `host`; a cosmetic
/// icon is the least important thing it owns.
pub fn start_if_enabled(
    _data_dir: std::path::PathBuf,
    _dir_hash: String,
) -> Option<mpsc::Receiver<TrayAction>> {
    if !should_enable(tray_opt_in_from_env(), background_service_from_env()) {
        return None;
    }
    #[cfg(target_os = "windows")]
    let started = windows::spawn(_data_dir, _dir_hash).map(|rx| ("windows", rx));
    #[cfg(target_os = "macos")]
    let started = macos::spawn(_data_dir, _dir_hash).map(|rx| ("macos", rx));
    #[cfg(target_os = "linux")]
    let started = linux::spawn(_data_dir, _dir_hash).map(|rx| ("linux", rx));
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    let started: Result<(&str, mpsc::Receiver<TrayAction>), String> =
        Err("no backend on this platform yet".to_string());

    match started {
        Ok((platform, rx)) => {
            crate::log(&format!("tray: started ({})", platform));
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
        // The default: an icon while the app runs, quit on last-window-close.
        assert!(should_enable(true, false));
        // A resident process must never be without an icon.
        assert!(should_enable(false, true));
        // `app:showtray: false` without background mode: no icon.
        assert!(!should_enable(false, false));
    }

    #[test]
    fn menu_offers_new_window_start_at_login_and_quit_in_that_order() {
        // The panel entry was removed: `open_panel` still exists as a host IPC
        // command (issue #2977 WS3, PR #3002), it is simply not reachable from
        // the tray for now. Start at login is the one setting here, because it
        // is about the tray's own process (SPEC_START_WITH_OS §3.9).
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
        // Not reported by srv yet: shown unchecked and disabled, never guessed.
        assert_eq!(item(None).check, Some(Check { checked: false, enabled: false }));
        assert!(menu_model(true, None).iter().filter(|i| i.action != TrayAction::ToggleStartAtLogin).all(|i| i.check.is_none()));
    }

    #[test]
    fn menu_reports_running_state_honestly() {
        // WS4: the icon must be a reliable "is it actually running"
        // indicator, so the first menu item changes with the state.
        assert_eq!(menu_model(true, Some(false))[0].label, "New Window");
        assert_eq!(menu_model(false, Some(false))[0].label, "Start AgentMux");
    }

    #[test]
    fn tooltip_is_just_the_name_and_version() {
        assert_eq!(tooltip(), format!("AgentMux v{}", env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn actions_map_to_the_existing_host_commands() {
        // Both are pre-existing host IPC verbs: `open_new_window` is the
        // second-launch / reopen path, `quit_app` the graceful drain. The
        // tray must not grow a third way to do either.
        assert_eq!(TrayAction::OpenWindow.host_cmd(), Some("open_new_window"));
        assert_eq!(TrayAction::Quit.host_cmd(), Some("quit_app"));
        assert_eq!(TrayAction::ToggleStartAtLogin.host_cmd(), None, "handled in the launcher");
    }

    #[test]
    fn quit_is_always_offered_regardless_of_running_state() {
        // A user must always be able to get rid of a background process from
        // the icon that represents it — including when it is wedged enough
        // that `running` reads false.
        for running in [true, false] {
            assert!(
                menu_model(running, None).iter().any(|i| i.action == TrayAction::Quit),
                "quit missing when running={}",
                running
            );
        }
    }
}

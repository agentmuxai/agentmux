// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether this process may show the Headless tray icon (`SPEC_HEADLESS_TRAY_2026_12_19.md` §1, §1.2).
//!
//! A Headless server with no desktop session (a Windows service in session 0, SSH or a launch
//! daemon on macOS, a displayless Linux server) starts no icon and exits quietly. The checks are
//! small pure predicates so each platform's cases are unit-tested; the OS calls are one line each.

/// Whether a Windows process in `session_id` with a window station whose flags say `visible` can
/// show a notification-area icon. Session 0 is the service session and has no interactive desktop.
pub fn windows_session_ok(session_id: u32, station_visible: bool) -> bool {
    session_id != 0 && station_visible
}

/// A macOS tray item needs an Aqua (window server) session, not one started over SSH or by a
/// launch daemon.
pub fn macos_session_ok(aqua: bool, ssh: bool) -> bool {
    aqua && !ssh
}

/// A `SessionGetInfo` answer counts as graphic access only when the call succeeded
/// (`errSecSuccess`) and the documented `sessionHasGraphicAccess` bit (0x10) is set.
pub fn macos_graphic_access(status: i32, attributes: u32) -> bool {
    status == 0 && (attributes & 0x0010) != 0
}

/// A Linux StatusNotifier item needs a display server and a session bus.
pub fn linux_session_ok(display: bool, wayland: bool, bus: bool) -> bool {
    (display || wayland) && bus
}

/// A container never shows the tray, even if a host X11 socket is passed in (`hint` is
/// `AGENTMUX_IN_CONTAINER=1`, `runtime_marker` the Linux container runtime files at `/`).
pub fn in_container_from(hint: bool, linux: bool, runtime_marker: impl FnOnce() -> bool) -> bool {
    hint || (linux && runtime_marker())
}

/// Whether Headless should show a tray icon: only Headless, not in a container, and in a desktop session.
pub fn should_show_tray(headless: bool, container: bool, desktop: bool) -> bool {
    headless && !container && desktop
}

/// What the Headless tray helper does when it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnStart {
    Show,
    /// Linux: started with the service, maybe before the desktop: wait for the desktop's display.
    WaitForDesktop,
    Quit,
}

/// `desktop`: [`desktop_session`]. `login_start`: the server was started by its service at boot or login.
pub fn on_start(container: bool, desktop: bool, login_start: bool, linux: bool) -> OnStart {
    if should_show_tray(true, container, desktop) {
        OnStart::Show
    } else if login_start && linux && !container {
        OnStart::WaitForDesktop
    } else {
        OnStart::Quit
    }
}

/// The variables a desktop session hands its programs, which a service started before it doesn't have.
const DESKTOP_VARIABLES: &[&str] = &[
    "DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY", "DBUS_SESSION_BUS_ADDRESS", "XDG_RUNTIME_DIR", "XDG_CURRENT_DESKTOP", "XDG_SESSION_TYPE",
    "DESKTOP_SESSION",
];

/// The desktop's variables in what `systemctl --user show-environment` answered, once they and `have` (this
/// process's own) make a session that can show the icon.
pub fn desktop_environment(shown: &str, have: impl Fn(&str) -> Option<String>) -> Option<Vec<(String, String)>> {
    let found: Vec<(String, String)> = shown
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(name, value)| DESKTOP_VARIABLES.contains(name) && !value.is_empty())
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    let set = |wanted: &str| found.iter().any(|(name, _)| name == wanted) || have(wanted).is_some_and(|v| !v.is_empty());
    linux_session_ok(set("DISPLAY"), set("WAYLAND_DISPLAY"), set("DBUS_SESSION_BUS_ADDRESS")).then_some(found)
}

/// The tray helper's own container check: the AgentMux container marker or, on Linux, Docker's or
/// Podman's root markers.
pub fn in_container() -> bool {
    let hint = std::env::var("AGENTMUX_IN_CONTAINER").is_ok_and(|v| v == "1");
    in_container_from(hint, cfg!(target_os = "linux"), || {
        std::path::Path::new("/.dockerenv").exists() || std::path::Path::new("/run/.containerenv").exists()
    })
}

/// Is this process in a desktop session that can show the tray icon?
pub fn desktop_session() -> bool {
    #[cfg(target_os = "windows")]
    {
        windows_interactive()
    }
    #[cfg(target_os = "macos")]
    {
        let ssh = std::env::var_os("SSH_CONNECTION").is_some_and(|v| !v.is_empty())
            || std::env::var_os("SSH_TTY").is_some_and(|v| !v.is_empty());
        // Ask the OS for this process's security-session attributes rather than environment
        // markers: CoreFoundation sets `__CF_USER_TEXT_ENCODING` in every process it loads, so an
        // env check would treat a non-GUI session as Aqua.
        macos_session_ok(macos_graphic_session(), ssh)
    }
    #[cfg(target_os = "linux")]
    {
        let display = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
        let bus = std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some_and(|v| !v.is_empty());
        linux_session_ok(display, wayland, bus)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        false
    }
}

/// Whether this process's security session has window-server access, asked from the OS
/// (`SessionGetInfo(callerSecuritySession, ...)` in Security.framework). A real sshd login or a
/// launch daemon gets its own session without `sessionHasGraphicAccess`; the SSH environment
/// variables are still checked separately because an Aqua process can carry them.
#[cfg(target_os = "macos")]
fn macos_graphic_session() -> bool {
    #[link(name = "Security", kind = "framework")]
    extern "C" {
        fn SessionGetInfo(session: u32, session_id: *mut u32, attributes: *mut u32) -> i32;
    }
    const CALLER_SECURITY_SESSION: u32 = u32::MAX;
    let mut session_id = 0u32;
    let mut attributes = 0u32;
    let status = unsafe { SessionGetInfo(CALLER_SECURITY_SESSION, &mut session_id, &mut attributes) };
    macos_graphic_access(status, attributes)
}

#[cfg(target_os = "windows")]
fn windows_interactive() -> bool {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows_sys::Win32::System::StationsAndDesktops::{
        GetProcessWindowStation, GetUserObjectInformationW, USEROBJECTFLAGS, UOI_FLAGS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::WSF_VISIBLE;
    unsafe {
        let mut session: u32 = 0;
        if ProcessIdToSessionId(GetCurrentProcessId(), &mut session) == 0 {
            return false;
        }
        let station = GetProcessWindowStation();
        if station.is_null() {
            return false;
        }
        let mut flags: USEROBJECTFLAGS = std::mem::zeroed();
        let mut needed: u32 = 0;
        let ok = GetUserObjectInformationW(
            station as _,
            UOI_FLAGS,
            &mut flags as *mut _ as *mut core::ffi::c_void,
            std::mem::size_of::<USEROBJECTFLAGS>() as u32,
            &mut needed,
        );
        let visible = ok != 0 && (flags.dwFlags & WSF_VISIBLE as u32) != 0;
        windows_session_ok(session, visible)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_windows_service_session_or_hidden_station_shows_no_icon() {
        assert!(!windows_session_ok(0, true), "session 0 (a Windows service)");
        assert!(!windows_session_ok(1, false), "no visible window station");
        assert!(windows_session_ok(1, true));
    }

    #[test]
    fn macos_needs_an_aqua_session_and_not_ssh() {
        assert!(macos_session_ok(true, false));
        assert!(!macos_session_ok(true, true), "over SSH");
        assert!(!macos_session_ok(false, false), "no window server");
    }

    #[test]
    fn macos_graphic_access_requires_success_and_the_graphic_bit() {
        assert!(macos_graphic_access(0, 0x6030), "a real Aqua session's attributes");
        assert!(macos_graphic_access(0, 0x0010));
        assert!(!macos_graphic_access(0, 0x0020), "TTY without graphic access");
        assert!(!macos_graphic_access(0, 0), "no attributes");
        assert!(!macos_graphic_access(-60500, 0x0010), "errSessionInvalidId fails closed");
    }

    #[test]
    fn linux_needs_a_display_and_a_session_bus() {
        assert!(linux_session_ok(true, false, true));
        assert!(linux_session_ok(false, true, true));
        assert!(!linux_session_ok(false, false, true), "no display or Wayland");
        assert!(!linux_session_ok(true, true, false), "no session bus");
    }

    #[test]
    fn a_container_never_shows_the_tray_even_with_a_host_display() {
        assert!(in_container_from(true, false, || false), "the container marker counts on every platform");
        assert!(in_container_from(false, true, || true));
        assert!(!in_container_from(false, false, || true), "a Linux runtime marker does not count elsewhere");
        assert!(!in_container_from(false, true, || false));
    }

    #[test]
    fn only_headless_in_a_desktop_session_outside_a_container_shows_the_tray() {
        assert!(should_show_tray(true, false, true));
        assert!(!should_show_tray(false, false, true), "Desktop and Web have no Headless tray");
        assert!(!should_show_tray(true, true, true), "a container");
        assert!(!should_show_tray(true, false, false), "no desktop session");
    }

    #[test]
    fn a_login_start_before_the_desktop_waits_for_it_on_linux() {
        assert_eq!(on_start(false, false, true, true), OnStart::WaitForDesktop, "the service came up before the display");
        assert_eq!(on_start(false, true, true, true), OnStart::Show);
        assert_eq!(on_start(false, false, false, true), OnStart::Quit, "started by hand with no desktop");
        assert_eq!(on_start(false, false, true, false), OnStart::Quit, "only Linux hands the display over late");
        assert_eq!(on_start(true, false, true, true), OnStart::Quit, "a container");
    }

    #[test]
    fn the_desktop_is_there_once_the_service_manager_has_a_display_and_a_bus() {
        let bus = |name: &str| (name == "DBUS_SESSION_BUS_ADDRESS").then(|| "unix:path=/run/user/1000/bus".to_string());
        assert_eq!(desktop_environment("HOME=/home/x\nPATH=/usr/bin\n", bus), None, "no display yet");
        let found = desktop_environment("HOME=/home/x\nWAYLAND_DISPLAY=wayland-1\nDISPLAY=:0\n", bus).expect("a session");
        assert_eq!(found, [("WAYLAND_DISPLAY".to_string(), "wayland-1".to_string()), ("DISPLAY".to_string(), ":0".to_string())]);
        assert_eq!(desktop_environment("DISPLAY=:0\n", |_| None), None, "no session bus");
        assert!(desktop_environment("DISPLAY=:0\nDBUS_SESSION_BUS_ADDRESS=unix:path=/b\n", |_| None).is_some());
    }
}

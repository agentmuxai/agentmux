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
        let aqua = std::env::var_os("SECURITYSESSIONID").is_some_and(|v| !v.is_empty())
            || std::env::var_os("__CF_USER_TEXT_ENCODING").is_some_and(|v| !v.is_empty());
        macos_session_ok(aqua, ssh)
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
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Which display backend (Chromium's "ozone platform") the Linux browser process asks for.

/// The backend for this start. `forced` is `AGENTMUX_OZONE_PLATFORM`, which always wins; `on_wayland` is whether the
/// session has `WAYLAND_DISPLAY`. `None` leaves Chromium's X11 default.
///
/// A Wayland session runs under XWayland for now: on native Wayland with CEF 160 the window stops getting the mouse
/// while a browser pane is open. Where no X server answers it runs on native Wayland.
pub(super) fn choose(
    forced: Option<String>,
    on_wayland: bool,
    x_server_answers: impl FnOnce() -> bool,
) -> Option<String> {
    if forced.is_some() {
        return forced;
    }
    if !on_wayland {
        return None;
    }
    Some(if x_server_answers() { "x11" } else { "wayland" }.to_string())
}

/// Whether an X server answers. A login entry or an AppImage start can lack XWayland's cookie, without which it
/// refuses the connection, so find the cookie first. Call it while the process is single-threaded.
pub(super) fn x_server_answers() -> bool {
    agentmux_common::xauthority::ensure_xauthority();
    x11rb::connect(None).is_ok()
}

#[cfg(test)]
mod tests {
    use super::choose;

    fn chosen(forced: Option<&str>, on_wayland: bool, x: bool) -> Option<String> {
        choose(forced.map(str::to_string), on_wayland, || x)
    }

    #[test]
    fn a_wayland_session_runs_under_xwayland_when_it_answers() {
        assert_eq!(chosen(None, true, true).as_deref(), Some("x11"));
        assert_eq!(chosen(None, true, false).as_deref(), Some("wayland"));
    }

    #[test]
    fn an_x11_session_keeps_the_default() {
        assert_eq!(chosen(None, false, true), None);
    }

    #[test]
    fn a_forced_backend_wins() {
        assert_eq!(chosen(Some("wayland"), true, true).as_deref(), Some("wayland"));
        assert_eq!(chosen(Some("x11"), true, false).as_deref(), Some("x11"));
        assert_eq!(chosen(Some("wayland"), false, true).as_deref(), Some("wayland"));
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Linux activation for `focus_window`.
//
// On X11 and XWayland, CEF's `Window::activate()` sends `_NET_ACTIVE_WINDOW` as an application (source 1).
// Some window managers apply focus-stealing prevention to that, and take activation back shortly after.
// We follow it with the EWMH pager request (source 2) carrying the click's X11 timestamp, which Chromium
// stores in the active window's `_NET_WM_USER_TIME` on each pointer press. Native Wayland has no
// client-side raise; there CEF's `Window::activate()` already requests an xdg-activation token with the
// click's Wayland serial, so only `window.activate()` is called.

/// EWMH `_NET_ACTIVE_WINDOW` client-message data: source indication 2 (pager/other client), the
/// user-interaction timestamp, and the window that was active when the request was made (data.l[2]).
pub(crate) fn active_window_data(timestamp: u32, active_window: u32) -> [u32; 5] {
    [2, timestamp, active_window, 0, 0]
}

#[cfg(target_os = "linux")]
pub(crate) fn uses_x11() -> bool {
    crate::app::SELECTED_OZONE_PLATFORM.get().map(String::as_str) != Some("wayland")
}

/// Ask the X11 window manager to activate `xid`, using the click timestamp from the active window when
/// Chromium recorded one. Last-resort timestamp: a fresh X11 server timestamp from a property notify.
#[cfg(target_os = "linux")]
pub(crate) fn activate(xid: u32) -> Result<(), Box<dyn std::error::Error>> {
    if !uses_x11() {
        return Ok(());
    }
    if xid == 0 {
        return Err("null X11 window handle".into());
    }
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask};

    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots.get(screen).ok_or("no X screen")?.root;
    let active_atom = conn.intern_atom(false, b"_NET_ACTIVE_WINDOW")?.reply()?.atom;
    let active_window = conn
        .get_property(false, root, active_atom, AtomEnum::WINDOW, 0, 1)?
        .reply()?
        .value32()
        .and_then(|mut values| values.next())
        .unwrap_or(0);
    let user_time_atom = conn.intern_atom(false, b"_NET_WM_USER_TIME")?.reply()?.atom;
    let click_time = if active_window != 0 {
        conn.get_property(false, active_window, user_time_atom, AtomEnum::CARDINAL, 0, 1)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .and_then(|reply| reply.value32().and_then(|mut values| values.next()))
            .filter(|time| *time != 0)
    } else {
        None
    };
    let timestamp = click_time.or_else(|| current_server_time(&conn, root)).unwrap_or(0);
    let data = active_window_data(timestamp, active_window);
    let event = ClientMessageEvent::new(32, xid, active_atom, data);
    conn.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        event,
    )?;
    conn.flush()?;
    tracing::info!(
        xid,
        active_window,
        timestamp,
        click_time = click_time.is_some(),
        "[focus_window] asked WM to activate X11 window (source=2)"
    );
    Ok(())
}

/// A recent X11 server timestamp: create a 1x1 InputOnly window, change a property on it, and read the
/// timestamp of the resulting PropertyNotify. Only used if the active window had no `_NET_WM_USER_TIME`.
#[cfg(target_os = "linux")]
fn current_server_time(
    conn: &x11rb::rust_connection::RustConnection,
    root: u32,
) -> Option<u32> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{
        AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, WindowClass,
    };
    use x11rb::wrapper::ConnectionExt as _;

    let window = conn.generate_id().ok()?;
    let aux = CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE);
    conn.create_window(0, window, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &aux)
        .ok()?
        .check()
        .ok()?;
    let atom = conn
        .intern_atom(false, b"_AGENTMUX_ACTIVATE_TIME")
        .ok()?
        .reply()
        .ok()?
        .atom;
    conn.change_property32(PropMode::REPLACE, window, atom, AtomEnum::CARDINAL, &[0])
        .ok()?
        .check()
        .ok()?;
    conn.flush().ok()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(20);
    let mut time = None;
    while std::time::Instant::now() < deadline {
        match conn.poll_for_event() {
            Ok(Some(x11rb::protocol::Event::PropertyNotify(event))) if event.window == window => {
                time = Some(event.time);
                break;
            }
            Ok(Some(_)) => {}
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(1)),
            Err(_) => break,
        }
    }
    let _ = conn.destroy_window(window);
    let _ = conn.flush();
    time
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_activation_request_is_a_pager_request_with_the_click_time_and_previous_window() {
        assert_eq!(active_window_data(1234, 99), [2, 1234, 99, 0, 0]);
    }
}

//! Reads one `%name ...` line into a [`Notification`].

use super::escape::unescape_output;
use super::event::Notification;
use super::ids::{parse_u32, parse_u64, PaneId, SessionId, WindowId};

/// What the line looked like when it could not be read: the reason shown with it.
type Fail = &'static str;

/// Reads a line that starts with `%`. A line of a kind this does not know comes back as
/// [`Notification::Unknown`]; one of a known kind that does not fit its shape as
/// [`Notification::Malformed`]. It never fails.
pub(super) fn parse_notification(line: &[u8]) -> Notification {
    let body = &line[1..];
    let (name, rest) = match body.iter().position(|&b| b == b' ') {
        Some(i) => (&body[..i], Some(&body[i + 1..])),
        None => (body, None),
    };
    match read(name, rest) {
        Ok(Some(n)) => n,
        Ok(None) => Notification::Unknown {
            name: text(name),
            rest: rest.map(<[u8]>::to_vec).unwrap_or_default(),
        },
        Err(reason) => Notification::Malformed {
            line: line.to_vec(),
            reason,
        },
    }
}

fn read(name: &[u8], rest: Option<&[u8]>) -> Result<Option<Notification>, Fail> {
    let r = rest.unwrap_or(&[]);
    let n = match name {
        b"output" => output(r)?,
        b"extended-output" => extended_output(r)?,
        b"pause" => Notification::Pause { pane: pane(r)? },
        b"continue" => Notification::Continue { pane: pane(r)? },
        b"layout-change" => layout_change(r)?,
        b"window-add" => Notification::WindowAdd { window: window(r)? },
        b"window-close" => Notification::WindowClose { window: window(r)? },
        b"window-renamed" => {
            let (window, name) = window_and_name(r)?;
            Notification::WindowRenamed { window, name }
        }
        b"window-pane-changed" => {
            let [w, p] = words::<2>(r)?;
            Notification::WindowPaneChanged {
                window: window(w)?,
                pane: pane(p)?,
            }
        }
        b"unlinked-window-add" => Notification::UnlinkedWindowAdd { window: window(r)? },
        b"unlinked-window-close" => Notification::UnlinkedWindowClose { window: window(r)? },
        b"unlinked-window-renamed" => {
            let (window, name) = window_and_name(r)?;
            Notification::UnlinkedWindowRenamed { window, name }
        }
        _ => return read_session_and_misc(name, r),
    };
    Ok(Some(n))
}

fn read_session_and_misc(name: &[u8], r: &[u8]) -> Result<Option<Notification>, Fail> {
    let n = match name {
        b"session-changed" => {
            let (session, name) = session_and_name(r)?;
            Notification::SessionChanged { session, name }
        }
        b"session-renamed" => match session_and_name(r) {
            Ok((session, name)) => Notification::SessionRenamed {
                session: Some(session),
                name,
            },
            // tmux 2.x: the new name alone.
            Err(_) => Notification::SessionRenamed {
                session: None,
                name: text(r),
            },
        },
        b"sessions-changed" => Notification::SessionsChanged,
        b"session-window-changed" => {
            let [s, w] = words::<2>(r)?;
            Notification::SessionWindowChanged {
                session: session(s)?,
                window: window(w)?,
            }
        }
        b"client-session-changed" => {
            let [client, rest] = splitn::<2>(r).ok_or("client name missing")?;
            let (session, name) = session_and_name(rest)?;
            Notification::ClientSessionChanged {
                client: text(client),
                session,
                name,
            }
        }
        b"client-detached" => Notification::ClientDetached { client: text(r) },
        b"pane-mode-changed" => Notification::PaneModeChanged { pane: pane(r)? },
        b"subscription-changed" => subscription_changed(r)?,
        b"paste-buffer-changed" => Notification::PasteBufferChanged { name: text(r) },
        b"paste-buffer-deleted" => Notification::PasteBufferDeleted { name: text(r) },
        b"message" => Notification::Message { text: text(r) },
        b"config-error" => Notification::ConfigError { text: text(r) },
        b"exit" => Notification::Exit {
            reason: (!r.is_empty()).then(|| text(r)),
        },
        _ => return Ok(None),
    };
    Ok(Some(n))
}

fn output(r: &[u8]) -> Result<Notification, Fail> {
    let (pane_word, data) = match r.iter().position(|&b| b == b' ') {
        Some(i) => (&r[..i], &r[i + 1..]),
        None => (r, &[][..]),
    };
    Ok(Notification::Output {
        pane: pane(pane_word)?,
        data: unescape_output(data),
    })
}

fn extended_output(r: &[u8]) -> Result<Notification, Fail> {
    let (head, data) = split_colon(r).ok_or("no ` : ` before the data")?;
    let mut parts = head.split(|&b| b == b' ');
    let pane_word = parts.next().unwrap_or(&[]);
    let age = parts.next().ok_or("age missing")?;
    Ok(Notification::ExtendedOutput {
        pane: pane(pane_word)?,
        age_ms: parse_u64(age).ok_or("age is not a number")?,
        data: unescape_output(data),
    })
}

fn layout_change(r: &[u8]) -> Result<Notification, Fail> {
    let mut parts = r.split(|&b| b == b' ');
    let window_word = parts.next().unwrap_or(&[]);
    let layout = parts.next().ok_or("layout missing")?;
    Ok(Notification::LayoutChange {
        window: window(window_word)?,
        layout: text(layout),
        visible_layout: parts.next().map(text),
        flags: parts.next().map(text),
    })
}

fn subscription_changed(r: &[u8]) -> Result<Notification, Fail> {
    let (head, value) = split_colon(r).ok_or("no ` : ` before the value")?;
    let [name, session_word, window_word, index, pane_word] = words::<5>(head)?;
    Ok(Notification::SubscriptionChanged {
        name: text(name),
        session: optional(session_word).map(session).transpose()?,
        window: optional(window_word).map(window).transpose()?,
        window_index: optional(index)
            .map(|i| parse_u32(i).ok_or("window index is not a number"))
            .transpose()?,
        pane: optional(pane_word).map(pane).transpose()?,
        value: text(value),
    })
}

/// A target of a subscription: `-` is "does not apply".
fn optional(w: &[u8]) -> Option<&[u8]> {
    (w != b"-").then_some(w)
}

/// Splits at the first ` : ` (or a trailing ` :`, an empty value).
fn split_colon(s: &[u8]) -> Option<(&[u8], &[u8])> {
    if let Some(i) = s.windows(3).position(|w| w == b" : ") {
        return Some((&s[..i], &s[i + 3..]));
    }
    s.strip_suffix(b" :").map(|head| (head, &[][..]))
}

/// Exactly `N` space-separated words.
fn words<const N: usize>(s: &[u8]) -> Result<[&[u8]; N], Fail> {
    let mut out = [&[][..]; N];
    let mut parts = s.split(|&b| b == b' ');
    for slot in &mut out {
        *slot = parts.next().ok_or("too few fields")?;
    }
    Ok(out)
}

/// `N` parts, the last one the rest of the line with its spaces. `None` if there are fewer.
fn splitn<const N: usize>(s: &[u8]) -> Option<[&[u8]; N]> {
    let mut out = [&[][..]; N];
    let mut rest = s;
    for slot in out.iter_mut().take(N - 1) {
        let i = rest.iter().position(|&b| b == b' ')?;
        *slot = &rest[..i];
        rest = &rest[i + 1..];
    }
    out[N - 1] = rest;
    Some(out)
}

fn pane(w: &[u8]) -> Result<PaneId, Fail> {
    PaneId::parse(w).ok_or("pane id is not %N")
}

fn window(w: &[u8]) -> Result<WindowId, Fail> {
    WindowId::parse(w).ok_or("window id is not @N")
}

fn session(w: &[u8]) -> Result<SessionId, Fail> {
    SessionId::parse(w).ok_or("session id is not $N")
}

fn window_and_name(r: &[u8]) -> Result<(WindowId, String), Fail> {
    // A window renamed to nothing prints no name after the id.
    match splitn::<2>(r) {
        Some([w, name]) => Ok((window(w)?, text(name))),
        None => Ok((window(r)?, String::new())),
    }
}

fn session_and_name(r: &[u8]) -> Result<(SessionId, String), Fail> {
    let [s, name] = splitn::<2>(r).ok_or("session name missing")?;
    Ok((session(s)?, text(name)))
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

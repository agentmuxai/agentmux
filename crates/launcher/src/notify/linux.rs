// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Linux notification backend — `SPEC_OS_NOTIFICATIONS_SYSTEM_2026_09_24.md` §6.3.
//!
//! freedesktop Desktop Notifications (`org.freedesktop.Notifications`) spoken
//! directly over async zbus on the launcher's Tokio runtime — no libnotify,
//! no GTK, no blocking D-Bus calls. One task owns the session-bus connection:
//!
//! - `Notify` with `replaces_id` = the server id last used for this tag, so a
//!   same-group update replaces in place (spec §5.3);
//! - `CloseNotification` for retract / clear-all;
//! - `ActionInvoked("default")` → click, `NotificationClosed(reason 2)` →
//!   user dismissal (1 = expired, 3 = closed by us — neither is feedback).
//!
//! Clicks only reach a process still on the bus — fine, the launcher lives for
//! the whole session (and clears its notifications on exit).
//!
//! Content safety (§9.1): if the server advertises `body-markup`, the body is
//! escaped so agent-influenced text can't inject markup. The summary is never
//! markup per the spec.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc as std_mpsc;

use futures_util::StreamExt;
use tokio::sync::mpsc;
use zbus::zvariant::Value;

use super::{Notification, Presenter, UserAction};

const DEST: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const IFACE: &str = "org.freedesktop.Notifications";

enum Cmd {
    Show(Notification),
    Retract(String),
    ClearAll(std_mpsc::Sender<()>),
}

pub struct LinuxPresenter {
    tx: mpsc::UnboundedSender<Cmd>,
}

impl LinuxPresenter {
    pub fn spawn(actions: mpsc::UnboundedSender<UserAction>) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(run(rx, actions));
        Self { tx }
    }
}

impl Presenter for LinuxPresenter {
    fn show(&self, n: &Notification) {
        let _ = self.tx.send(Cmd::Show(n.clone()));
    }
    fn retract(&self, tag: &str) {
        let _ = self.tx.send(Cmd::Retract(tag.to_string()));
    }
    fn clear_all(&self) {
        let (done_tx, done_rx) = std_mpsc::channel();
        if self.tx.send(Cmd::ClearAll(done_tx)).is_ok() {
            let _ = done_rx.recv_timeout(std::time::Duration::from_secs(2));
        }
    }
}

/// Icon sizes tried for the toast, largest useful first: a 256 px PNG is sharp on a HiDPI panel and small to hand over.
const ICON_SIZES: [&str; 6] = ["256x256", "128x128", "512x512", "64x64", "48x48", "32x32"];

/// The data folders an icon theme lives under, in lookup order: the user's own (`$XDG_DATA_HOME`, else `~/.local/share`),
/// then the system's (`$XDG_DATA_DIRS`, else `/usr/local/share:/usr/share`). Pure, so the lookup is testable.
pub fn data_roots(xdg_data_home: Option<&str>, home: Option<&str>, xdg_data_dirs: Option<&str>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    match (xdg_data_home.filter(|s| !s.is_empty()), home.filter(|s| !s.is_empty())) {
        (Some(d), _) => roots.push(PathBuf::from(d)),
        (None, Some(h)) => roots.push(Path::new(h).join(".local/share")),
        (None, None) => {}
    }
    let dirs = xdg_data_dirs.filter(|s| !s.is_empty()).unwrap_or("/usr/local/share:/usr/share");
    roots.extend(dirs.split(':').filter(|d| !d.is_empty()).map(PathBuf::from));
    roots
}

/// `file://` URI for an absolute path, percent-encoding everything but the characters a URI path keeps as they are.
fn file_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for b in path.to_string_lossy().bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The `app_icon` argument of `Notify`: the installed AgentMux PNG as a `file://` URI when one is on disk, else the themed
/// name `agentmux`. The name is what the spec prefers, but a server resolves it through an icon-theme cache it filled when
/// it started: a desktop whose shell was already running before the first install put `~/.local/share/icons` there
/// (Omarchy's) shows a letter tile for the name until the shell restarts, while the file is read as it is. A server that
/// cannot take a path falls back to the desktop entry's own icon, as it did with an unknown name.
pub fn app_icon(roots: &[PathBuf]) -> String {
    installed_icon(roots).map_or_else(|| "agentmux".to_string(), |png| file_uri(&png))
}

/// The installed AgentMux PNG: the first size of `ICON_SIZES` found under the first root that has it.
fn installed_icon(roots: &[PathBuf]) -> Option<PathBuf> {
    for size in ICON_SIZES {
        for root in roots {
            let png = root.join("icons/hicolor").join(size).join("apps/agentmux.png");
            if png.is_file() {
                return Some(png);
            }
        }
    }
    None
}

/// The `image-path` hint: the installed PNG as a plain absolute path, when there is one. A shell whose toast takes its
/// picture from the notification's image (Omarchy's Quickshell one reads the image, then a theme name, then the desktop
/// entry's icon) shows the logo from this, where it shows a letter tile for a `file://` `app_icon` and for a themed name
/// its icon cache predates.
pub fn image_path(roots: &[PathBuf]) -> Option<String> {
    installed_icon(roots).map(|png| png.to_string_lossy().into_owned())
}

/// The hints that name the app: its desktop entry, and the installed logo as the image when one is on disk.
fn add_app_hints(hints: &mut HashMap<&str, Value<'_>>) {
    hints.insert("desktop-entry", Value::from("agentmux"));
    let roots = data_roots(
        std::env::var("XDG_DATA_HOME").ok().as_deref(),
        std::env::var("HOME").ok().as_deref(),
        std::env::var("XDG_DATA_DIRS").ok().as_deref(),
    );
    if let Some(path) = image_path(&roots) {
        hints.insert("image-path", Value::from(path));
    }
}

/// `app_icon` for this process's environment.
fn current_app_icon() -> String {
    app_icon(&data_roots(
        std::env::var("XDG_DATA_HOME").ok().as_deref(),
        std::env::var("HOME").ok().as_deref(),
        std::env::var("XDG_DATA_DIRS").ok().as_deref(),
    ))
}

/// Escape for servers that parse the body as (a subset of) markup.
pub fn escape_markup(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// `(summary, body)` exactly as sent — pure, so the escaping rule is testable.
/// (The freedesktop "summary" is our title.) The agent's session summary has
/// no slot of its own on Linux, so it is the body's last line (rich-content
/// spec §1.3), escaped like the rest of the body.
pub fn texts(n: &Notification, body_markup: bool) -> (String, String) {
    let body = [n.body.as_deref(), n.summary.as_deref()].into_iter().flatten().collect::<Vec<_>>().join("\n");
    (n.title.clone(), if body_markup { escape_markup(&body) } else { body })
}

/// `(urgency, expire_timeout, resident)` for a notification.
///
/// Attention (needs input / crashed / needs review) must not silently expire
/// before the user sees it (ReAgent P1 on #3668) — so it never expires
/// (`expire_timeout = 0`) and is `resident` (stays in the list after an
/// action). It deliberately stays at urgency **1**, not 2: "critical" breaks
/// through Do Not Disturb on GNOME, which the spec forbids (§5.1, §6.0) —
/// Windows' High priority doesn't bypass Focus either.
pub fn delivery(n: &Notification) -> (u8, i32, bool) {
    if n.is_attention() {
        (1, 0, true)
    } else {
        (1, -1, false)
    }
}

/// The `actions` array of a `Notify` call: `default` (the body click) and, when
/// the toast offers buttons (cancel, do it now) and the server supports actions, those.
/// Pairs of (key, label), flattened as the spec wants.
pub fn action_args(n: &Notification, server_has_actions: bool) -> Vec<String> {
    let mut out = vec!["default".to_string(), "Open".to_string()];
    if server_has_actions {
        for (id, label) in n.buttons() {
            out.push(id.to_string());
            out.push(label.to_string());
        }
    }
    out
}

/// Which of our actions a press on a notification we showed names, if it is one
/// we offered. Anything else on the bus is ignored.
pub fn pressed(offered: &[String], action: &str, id: &str) -> Option<UserAction> {
    match action {
        "default" => Some(UserAction::Clicked(id.to_string())),
        "keep" if offered.iter().any(|a| a == "keep") => Some(UserAction::Keep(id.to_string())),
        "now" if offered.iter().any(|a| a == "now") => Some(UserAction::Now(id.to_string())),
        _ => None,
    }
}

/// Map a `NotificationClosed` reason to user feedback: only 2 ("dismissed by
/// the user") counts.
pub fn closed_is_user_dismissal(reason: u32) -> bool {
    reason == 2
}

async fn run(mut rx: mpsc::UnboundedReceiver<Cmd>, actions: mpsc::UnboundedSender<UserAction>) {
    let conn = match zbus::Connection::session().await {
        Ok(c) => c,
        Err(e) => {
            crate::logging::log(&format!("notify: no D-Bus session bus ({e}); notifications disabled"));
            // Keep draining so callers (clear_all's bounded wait) never stall.
            while let Some(cmd) = rx.recv().await {
                if let Cmd::ClearAll(done) = cmd {
                    let _ = done.send(());
                }
            }
            return;
        }
    };

    let (body_markup, has_actions) = match conn.call_method(Some(DEST), PATH, Some(IFACE), "GetCapabilities", &()).await {
        Ok(reply) => {
            let caps = reply.body().deserialize::<Vec<String>>().unwrap_or_default();
            (caps.iter().any(|x| x == "body-markup"), caps.iter().any(|x| x == "actions"))
        }
        Err(e) => {
            crate::logging::log(&format!("notify: no notification server ({e})"));
            (false, false)
        }
    };

    // Only the notification server's own signals: without `sender`, any
    // session-bus client could emit a forged ActionInvoked for one of our
    // server ids (ReAgent P2 on #3668). The bus resolves the well-known name
    // to its current owner when matching.
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(DEST)
        .and_then(|b| b.path(PATH))
        .and_then(|b| b.interface(IFACE))
        .map(|b| b.build());
    let mut signals = match rule {
        Ok(rule) => zbus::MessageStream::for_match_rule(rule, &conn, None).await.ok(),
        Err(_) => None,
    };

    // tag → (server id, our notification id); server id → our id.
    let mut by_tag: HashMap<String, (u32, String)> = HashMap::new();
    let mut by_server: HashMap<u32, String> = HashMap::new();
    // server id → the action keys we offered on it.
    let mut offered: HashMap<u32, Vec<String>> = HashMap::new();

    loop {
        tokio::select! {
            cmd = rx.recv() => {
                let Some(cmd) = cmd else { return };
                match cmd {
                    Cmd::Show(n) => {
                        let replaces = by_tag.get(&n.tag).map(|(sid, _)| *sid).unwrap_or(0);
                        let (summary, body) = texts(&n, body_markup);
                        let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
                        add_app_hints(&mut hints);
                        let (urgency, timeout, resident) = delivery(&n);
                        hints.insert("urgency", Value::from(urgency));
                        if resident {
                            hints.insert("resident", Value::from(true));
                        }
                        let (action_list, icon) = (action_args(&n, has_actions), current_app_icon());
                        let args = (
                            "AgentMux",
                            replaces,
                            icon.as_str(),
                            summary.as_str(),
                            body.as_str(),
                            action_list.clone(),
                            hints,
                            timeout,
                        );
                        match conn.call_method(Some(DEST), PATH, Some(IFACE), "Notify", &args).await {
                            Ok(reply) => {
                                if let Ok(sid) = reply.body().deserialize::<u32>() {
                                    if let Some((old, _)) = by_tag.insert(n.tag.clone(), (sid, n.id.clone())) {
                                        by_server.remove(&old);
                                        offered.remove(&old);
                                    }
                                    by_server.insert(sid, n.id.clone());
                                    offered.insert(sid, action_list);
                                }
                            }
                            Err(e) => crate::logging::log(&format!("notify: Notify failed: {e}")),
                        }
                    }
                    Cmd::Retract(tag) => {
                        if let Some((sid, _)) = by_tag.remove(&tag) {
                            by_server.remove(&sid);
                            offered.remove(&sid);
                            let _ = conn.call_method(Some(DEST), PATH, Some(IFACE), "CloseNotification", &(sid,)).await;
                        }
                    }
                    Cmd::ClearAll(done) => {
                        for (_, (sid, _)) in by_tag.drain() {
                            let _ = conn.call_method(Some(DEST), PATH, Some(IFACE), "CloseNotification", &(sid,)).await;
                        }
                        by_server.clear();
                        offered.clear();
                        let _ = done.send(());
                    }
                }
            }
            msg = async {
                match signals.as_mut() {
                    Some(s) => s.next().await,
                    None => std::future::pending().await,
                }
            } => {
                let Some(Ok(msg)) = msg else { continue };
                let header = msg.header();
                let member = header.member().map(|m| m.as_str().to_string()).unwrap_or_default();
                match member.as_str() {
                    "ActionInvoked" => {
                        if let Ok((sid, action)) = msg.body().deserialize::<(u32, String)>() {
                            if let Some(id) = by_server.get(&sid) {
                                let list = offered.get(&sid).map(Vec::as_slice).unwrap_or_default();
                                if let Some(press) = pressed(list, &action, id) {
                                    let _ = actions.send(press);
                                }
                            }
                        }
                    }
                    "NotificationClosed" => {
                        if let Ok((sid, reason)) = msg.body().deserialize::<(u32, u32)>() {
                            if let Some(id) = by_server.remove(&sid) {
                                offered.remove(&sid);
                                by_tag.retain(|_, (s, _)| *s != sid);
                                if closed_is_user_dismissal(reason) {
                                    let _ = actions.send(UserAction::Dismissed(id));
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(body: Option<&str>) -> Notification {
        Notification {
            id: "n1".into(),
            kind: "input_waiting".into(),
            priority: "attention".into(),
            title: "lark has a question".into(),
            body: body.map(Into::into),
            summary: None,
            actions: vec![],
            countdown: None,
            tag: "t1".into(),
        }
    }

    #[test]
    fn body_is_escaped_only_for_markup_servers() {
        let evil = "<a href='x'>click</a> & more";
        assert_eq!(texts(&n(Some(evil)), true).1, "&lt;a href='x'&gt;click&lt;/a&gt; &amp; more");
        assert_eq!(texts(&n(Some(evil)), false).1, evil);
        assert_eq!(texts(&n(None), true), ("lark has a question".to_string(), String::new()));
    }

    #[test]
    fn summary_is_the_last_body_line_and_escaped_with_it() {
        let with = |body: Option<&str>, summary: &str| Notification { summary: Some(summary.into()), ..n(body) };
        assert_eq!(texts(&with(Some("Which branch?"), "Fix repaint"), false).1, "Which branch?\nFix repaint");
        assert_eq!(texts(&with(None, "Fix repaint"), false).1, "Fix repaint");
        assert_eq!(texts(&with(Some("a"), "<b>x</b>"), true).1, "a\n&lt;b&gt;x&lt;/b&gt;");
    }

    #[test]
    fn attention_never_expires_but_never_goes_critical() {
        let mut a = n(None);
        a.priority = "attention".into();
        assert_eq!(delivery(&a), (1, 0, true));
        let mut normal = n(None);
        normal.priority = "normal".into();
        assert_eq!(delivery(&normal), (1, -1, false));
    }

    #[test]
    fn data_roots_are_the_users_then_the_systems() {
        assert_eq!(
            data_roots(None, Some("/home/u"), None),
            vec![PathBuf::from("/home/u/.local/share"), PathBuf::from("/usr/local/share"), PathBuf::from("/usr/share")]
        );
        assert_eq!(
            data_roots(Some("/data"), Some("/home/u"), Some("/opt/share::/usr/share")),
            vec![PathBuf::from("/data"), PathBuf::from("/opt/share"), PathBuf::from("/usr/share")],
            "XDG_DATA_HOME wins over HOME, empty entries are dropped"
        );
        assert_eq!(data_roots(Some(""), None, Some("")), vec![PathBuf::from("/usr/local/share"), PathBuf::from("/usr/share")]);
    }

    fn icon_at(root: &Path, size: &str) {
        let dir = root.join("icons/hicolor").join(size).join("apps");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("agentmux.png"), b"png").unwrap();
    }

    /// The first install on a desktop whose shell started earlier: the icon is on disk, so the toast carries its path
    /// and does not depend on the shell's icon cache; with none on disk the themed name is sent as before.
    #[test]
    fn the_image_hint_is_the_installed_pngs_plain_path() {
        let user = tempfile::tempdir().unwrap();
        let roots = vec![user.path().to_path_buf()];
        assert_eq!(image_path(&roots), None, "no icon on disk: no hint, the themed name stands");
        icon_at(user.path(), "64x64");
        icon_at(user.path(), "256x256");
        // The plain path, not a URI, and the same file `app_icon` names.
        let want = format!("{}/icons/hicolor/256x256/apps/agentmux.png", user.path().display());
        assert_eq!(image_path(&roots), Some(want.clone()));
        assert_eq!(app_icon(&roots), format!("file://{want}"));
    }

    #[test]
    fn the_icon_is_the_installed_png_when_there_is_one() {
        let user = tempfile::tempdir().unwrap();
        let system = tempfile::tempdir().unwrap();
        let roots = vec![user.path().to_path_buf(), system.path().to_path_buf()];
        assert_eq!(app_icon(&roots), "agentmux", "no icon on disk: the themed name");
        icon_at(system.path(), "128x128");
        assert_eq!(app_icon(&roots), format!("file://{}/icons/hicolor/128x128/apps/agentmux.png", system.path().display()));
        icon_at(user.path(), "256x256");
        assert_eq!(
            app_icon(&roots),
            format!("file://{}/icons/hicolor/256x256/apps/agentmux.png", user.path().display()),
            "the larger size wins, and the user's folder is read first"
        );
    }

    #[test]
    fn the_icon_uri_is_percent_encoded() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("My Apps #1");
        icon_at(&root, "256x256");
        let uri = app_icon(&[root]);
        assert!(uri.starts_with("file://"), "{uri}");
        assert!(uri.contains("/My%20Apps%20%231/icons/hicolor/256x256/apps/agentmux.png"), "{uri}");
        assert!(!uri.contains(' ') && !uri.contains('#'), "{uri}");
    }

    #[test]
    fn only_user_dismissal_is_feedback() {
        assert!(closed_is_user_dismissal(2));
        assert!(!closed_is_user_dismissal(1)); // expired
        assert!(!closed_is_user_dismissal(3)); // closed by us
        assert!(!closed_is_user_dismissal(4));
    }

    fn closing() -> Notification {
        Notification {
            actions: vec![
                super::super::NotifyAction { id: "keep".into(), label: "Keep running".into() },
                super::super::NotifyAction { id: "now".into(), label: "Close now".into() },
            ],
            ..n(Some("AgentY asked to close it."))
        }
    }

    /// The buttons are offered only when the server supports
    /// actions; the body click is always there.
    #[test]
    fn the_buttons_are_actions_only_where_the_server_supports_actions() {
        assert_eq!(action_args(&closing(), true), vec!["default", "Open", "keep", "Keep running", "now", "Close now"]);
        assert_eq!(action_args(&closing(), false), vec!["default", "Open"]);
        assert_eq!(action_args(&n(None), true), vec!["default", "Open"], "no button for any other notification");
    }

    /// Only an action we offered counts: a forged `keep` for a notification
    /// that never had the button does nothing.
    #[test]
    fn a_press_is_only_what_we_offered() {
        let offered = action_args(&closing(), true);
        assert_eq!(pressed(&offered, "keep", "n1"), Some(UserAction::Keep("n1".into())));
        assert_eq!(pressed(&offered, "now", "n1"), Some(UserAction::Now("n1".into())));
        assert_eq!(pressed(&offered, "default", "n1"), Some(UserAction::Clicked("n1".into())));
        assert_eq!(pressed(&offered, "something-else", "n1"), None);
        let plain = action_args(&n(None), true);
        assert_eq!(pressed(&plain, "keep", "n2"), None);
        assert_eq!(pressed(&plain, "now", "n2"), None);
    }
}

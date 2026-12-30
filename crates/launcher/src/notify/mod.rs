// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! OS notification **Presenter** — `docs/specs/SPEC_OS_NOTIFICATIONS_SYSTEM_2026_09_24.md` §3.2, §6.
//!
//! The srv Router decides *whether* to notify and publishes `notification` /
//! `notification:retract` on its event bus. This module is the launcher's
//! subscriber: it keeps a WebSocket to srv (the launcher's first), renders
//! each notification with the platform backend, and reports the user's
//! click/dismiss back as `notify.ack`.
//!
//! Why the launcher (spec §3.2): it outlives host restarts, stays up with no
//! window in background mode, owns the tray, and — on macOS — is the bundle's
//! main executable. Click callbacks need a live process; this is the
//! longest-lived one.
//!
//! ## Lifecycle
//!
//! `start` once srv is up; `update_endpoint` whenever srv is respawned (new
//! port + auth key); `shutdown` before the launcher exits, which clears every
//! toast this app put in the notification center — a click on a toast from a
//! dead instance could do nothing useful (Phase 1 has no cold-start
//! activation, spec §6.1).

use agentmux_common::AUTH_KEY_HEADER;
use std::sync::{Arc, OnceLock};

use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::{ClientRequestBuilder, Message};

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "linux")]
mod linux;

/// Mirrors srv's `OsNotification` (`crates/srv-core/src/backend/notify/policy.rs`).
/// Unknown fields are ignored so srv can grow the payload first.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct Notification {
    pub id: String,
    pub kind: String,
    pub priority: String,
    pub title: String,
    #[serde(default)]
    pub body: Option<String>,
    /// What the agent is working on — a small line under the body
    /// (`SPEC_OS_NOTIFICATIONS_RICH_CONTENT_AND_CLICK_TO_PANE_2026_09_25.md`
    /// §1.3). Absent from an older srv, and when the agent has none.
    #[serde(default)]
    pub summary: Option<String>,
    /// Buttons the toast offers. Absent from an older srv, and for every
    /// notification but a pending shutdown. The id is one of a closed set
    /// (`keep`); the label is app text, never an agent's.
    #[serde(default)]
    pub actions: Vec<NotifyAction>,
    /// A live countdown to tick, where the platform can show one. Absent from
    /// an older srv.
    #[serde(default)]
    pub countdown: Option<Countdown>,
    pub tag: String,
}

impl Notification {
    pub fn is_attention(&self) -> bool {
        self.priority == "attention"
    }

    /// The label of the cancel button (Keep running, or a sensitive operation's veto), when the toast offers one.
    pub fn keep_label(&self) -> Option<&str> {
        self.actions.iter().find(|a| a.id == "keep").map(|a| a.label.as_str())
    }

    /// The label of the do-it-now button (Close now, ...), when the toast offers one.
    pub fn now_label(&self) -> Option<&str> {
        self.actions.iter().find(|a| a.id == "now").map(|a| a.label.as_str())
    }

    /// The buttons the toast offers, in order: (`UserAction` id, label). Only the two ids srv sends.
    pub fn buttons(&self) -> Vec<(&'static str, &str)> {
        [("keep", self.keep_label()), ("now", self.now_label())].into_iter().filter_map(|(id, label)| Some((id, label?))).collect()
    }
}

/// A button on a toast (srv's `NotifyAction`).
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct NotifyAction {
    pub id: String,
    pub label: String,
}

/// srv's `Countdown`: time left when shown (relative, so clock skew never
/// matters) and the title with `{n}` where the whole seconds go.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Countdown {
    pub remaining_ms: i64,
    pub title_template: String,
}

/// One tick of a countdown, for a backend that can redraw a live toast.
#[derive(Clone, Debug, PartialEq)]
pub struct CountdownUpdate {
    /// "Closing QTimer in 9 s".
    pub title: String,
    /// 1.0 when it starts, 0.0 when the time is up: the bar drains.
    pub fraction_left: f64,
    /// "9 s".
    pub seconds_text: String,
}

/// The whole seconds left, rounded up, never negative.
fn seconds_left(remaining_ms: i64) -> i64 {
    (remaining_ms.max(0) + 999) / 1000
}

/// `template` with `{n}` replaced by `value`. Only the last `{n}`: the
/// template ends with the app's own placeholder, and an agent name earlier in
/// it can't take its place.
fn fill_countdown(template: &str, value: &str) -> String {
    match template.rfind("{n}") {
        Some(i) => format!("{}{}{}", &template[..i], value, &template[i + 3..]),
        None => template.to_string(),
    }
}

/// What the toast shows with `remaining_ms` of `total_ms` left. Pure.
pub fn countdown_update(template: &str, remaining_ms: i64, total_ms: i64) -> CountdownUpdate {
    let secs = seconds_left(remaining_ms);
    let fraction_left = if total_ms <= 0 { 0.0 } else { (remaining_ms.max(0) as f64 / total_ms as f64).clamp(0.0, 1.0) };
    CountdownUpdate {
        title: fill_countdown(template, &secs.to_string()),
        fraction_left,
        seconds_text: format!("{secs} s"),
    }
}

/// What the user did — on a toast (reported by a backend) or in the tray's
/// notification menu (`tray_request`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserAction {
    Clicked(String),
    Dismissed(String),
    /// The cancel button on a toast (by notification id): Keep running, or a sensitive operation's veto.
    Keep(String),
    /// The do-it-now button on a toast (by notification id): Close now, ...
    Now(String),
    /// Set `notify:pause:until` (epoch ms; 0 = resume).
    SetPause(i64),
    /// Set `app:startatlogin` (the tray's check item; `start_at_login`).
    SetStartAtLogin(bool),
}

/// A platform notification surface.
pub trait Presenter: Send + Sync {
    fn show(&self, n: &Notification);
    fn retract(&self, tag: &str);
    fn clear_all(&self);
    /// Redraw the live toast `tag` for one tick of its countdown. Only a
    /// backend that can show a countdown does anything.
    fn update(&self, _tag: &str, _update: &CountdownUpdate) {}
}

/// No platform backend (macOS today — needs a signed bundle and a Mac to
/// verify, spec §6.2): log and drop.
struct NullPresenter;
impl Presenter for NullPresenter {
    fn show(&self, n: &Notification) {
        crate::logging::log(&format!("notify: no OS backend on this platform; dropping '{}'", n.kind));
    }
    fn retract(&self, _tag: &str) {}
    fn clear_all(&self) {}
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Endpoint {
    ws: String,
    /// The launcher's own client credential (`SrvSpawnResult::client_key`), not the instance key.
    auth_key: String,
    /// What srv accepts as the launcher's proof on a press that skips or stops a wait: the host
    /// registration secret this launcher made for srv, which no agent has (`SrvSpawnResult`).
    proof: String,
}

struct Handle {
    endpoint: watch::Sender<Option<Endpoint>>,
    presenter: Arc<dyn Presenter>,
}

/// The launcher's reducer state — where a clicked toast's window is looked up
/// (backend window id → label → HWND).
pub type LauncherState = Arc<tokio::sync::Mutex<crate::state::State>>;

static HANDLE: OnceLock<Handle> = OnceLock::new();

/// The user-action channel exists from first use, not from `start`: the tray
/// (and its Pause/Resume/Open menu) comes up before srv does, and a pick made
/// in that window must queue until the presenter connects rather than vanish
/// (ReAgent P2 on #3654). `start` takes the receiver.
type ActionChannel = (mpsc::UnboundedSender<UserAction>, std::sync::Mutex<Option<mpsc::UnboundedReceiver<UserAction>>>);
static ACTIONS: OnceLock<ActionChannel> = OnceLock::new();

fn actions() -> &'static ActionChannel {
    ACTIONS.get_or_init(|| {
        let (tx, rx) = mpsc::unbounded_channel();
        (tx, std::sync::Mutex::new(Some(rx)))
    })
}

fn make_presenter(actions: mpsc::UnboundedSender<UserAction>, data_dir: &std::path::Path) -> Arc<dyn Presenter> {
    #[cfg(target_os = "windows")]
    {
        match windows::WindowsPresenter::spawn(actions, data_dir) {
            Ok(p) => return Arc::new(p),
            Err(e) => crate::logging::log(&format!("notify: Windows toast backend unavailable: {e}")),
        }
    }
    #[cfg(target_os = "linux")]
    {
        let _ = data_dir;
        return Arc::new(linux::LinuxPresenter::spawn(actions));
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    let _ = (actions, data_dir);
    #[allow(unreachable_code)]
    Arc::new(NullPresenter)
}

/// Start the presenter. Idempotent: a second call only updates the endpoint.
pub fn start(
    ws_endpoint: &str,
    auth_key: &str,
    proof: &str,
    data_dir: std::path::PathBuf,
    dir_hash: String,
    state: LauncherState,
) {
    let ep = Endpoint { ws: ws_endpoint.to_string(), auth_key: auth_key.to_string(), proof: proof.to_string() };
    if let Some(h) = HANDLE.get() {
        let _ = h.endpoint.send(Some(ep));
        return;
    }
    let act_tx = actions().0.clone();
    let Some(act_rx) = actions().1.lock().unwrap_or_else(|e| e.into_inner()).take() else {
        return;
    };
    let presenter = make_presenter(act_tx, &data_dir);
    // A fresh launcher owns nothing on screen yet — anything left over from a
    // previous (crashed) run points at a dead instance.
    presenter.clear_all();
    let (ep_tx, ep_rx) = watch::channel(Some(ep));
    if HANDLE.set(Handle { endpoint: ep_tx, presenter: presenter.clone() }).is_err() {
        return;
    }
    tokio::spawn(run(ep_rx, act_rx, presenter, data_dir, dir_hash, state));
}

/// srv was respawned: reconnect to its new endpoint. The toasts on screen
/// name ids the new srv never issued — clear them rather than leave clicks
/// that can't find their pane (rich-content spec §3.3 F).
pub fn update_endpoint(ws_endpoint: &str, auth_key: &str, proof: &str) {
    if let Some(h) = HANDLE.get() {
        h.presenter.clear_all();
        let _ = h.endpoint.send(Some(Endpoint { ws: ws_endpoint.to_string(), auth_key: auth_key.to_string(), proof: proof.to_string() }));
    }
}

/// The tray's notification menu (spec §4.2): open an attention item exactly
/// as its toast click would, or pause/resume. Non-blocking; callable from the
/// tray thread.
pub fn tray_request(action: crate::tray::notify_menu::NotifyMenuAction) {
    use crate::tray::notify_menu::{resolve_pause, NotifyMenuAction};
    let ua = match action {
        NotifyMenuAction::Open(id) => {
            // The menu pick made us foreground-eligible; hand that to the host
            // so it can raise its window.
            #[cfg(target_os = "windows")]
            unsafe {
                let _ = ::windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
                    ::windows::Win32::UI::WindowsAndMessaging::ASFW_ANY,
                );
            }
            UserAction::Clicked(id)
        }
        NotifyMenuAction::Pause(choice) => UserAction::SetPause(resolve_pause(choice, chrono::Local::now())),
        NotifyMenuAction::Resume => UserAction::SetPause(0),
    };
    // Queues even before `start` — delivered once the presenter connects.
    let _ = actions().0.send(ua);
}

/// Write `app:startatlogin` through srv, like any settings change, so the
/// Settings page and the OS login entry follow it (`start_at_login`). Queues
/// until the session is up.
pub fn request_start_at_login(on: bool) {
    let _ = actions().0.send(UserAction::SetStartAtLogin(on));
}

/// Launcher is exiting: remove our toasts from the notification center.
pub fn shutdown() {
    if let Some(h) = HANDLE.get() {
        h.presenter.clear_all();
    }
}

/// `host:port` (srv's ESTART form) or a full URL → the `/ws` URL.
pub fn ws_url(endpoint: &str) -> String {
    let base = endpoint.trim_end_matches('/');
    let base = if base.starts_with("ws://") || base.starts_with("wss://") {
        base.to_string()
    } else {
        format!("ws://{base}")
    };
    format!("{base}/ws")
}

/// What an incoming srv frame means to the presenter.
#[derive(Debug, PartialEq, Eq)]
pub enum Frame {
    Show(Notification),
    Retract(String),
    State(crate::tray::notify_menu::NotifyTrayState),
    /// A full-config broadcast: the value of `app:startatlogin` (`None` = unset).
    StartAtLogin(Option<bool>),
    Response { reqid: String, ack: AckResponse },
    Other,
}

/// srv's `notify.ack` answer (`NotifyAckResult`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct AckResponse {
    #[serde(default)]
    pub has_window: Option<bool>,
    #[serde(default)]
    pub window_id: Option<String>,
    #[serde(default)]
    pub workspace_id: Option<String>,
}

/// What a click makes the launcher do (rich-content spec §3.3 C, D, F).
#[derive(Debug, PartialEq, Eq)]
pub enum ClickPlan {
    /// Raise this open window (backend window id); its frontend selects the
    /// pane from `notification:activate`.
    Raise(String),
    /// The pane's workspace is open in no window: open one on it.
    OpenWorkspace(String),
    /// No window at all (background mode, or the pane is gone): open one.
    OpenWindow,
    Nothing,
}

/// Pure: srv decided the target; this only maps its answer to an action.
pub fn click_plan(ack: &AckResponse) -> ClickPlan {
    if let Some(w) = ack.window_id.as_ref().filter(|w| !w.is_empty()) {
        return ClickPlan::Raise(w.clone());
    }
    if let Some(ws) = ack.workspace_id.as_ref().filter(|w| !w.is_empty()) {
        return ClickPlan::OpenWorkspace(ws.clone());
    }
    if ack.has_window == Some(false) {
        return ClickPlan::OpenWindow;
    }
    ClickPlan::Nothing
}

/// The host window showing backend window `window_id`: `(label, hwnd, iconic)`.
pub fn window_for(state: &crate::state::State, window_id: &str) -> Option<(String, Option<u64>, bool)> {
    let label = state.backend_window_ids.iter().find(|(_, w)| w.as_str() == window_id).map(|(l, _)| l.clone())?;
    let mirror = state.windows.get(&label);
    Some((label, mirror.and_then(|m| m.hwnd), mirror.is_some_and(|m| m.iconic)))
}

/// Parse one srv WS text frame. Events arrive as
/// `{"eventtype":"rpc","data":{"command":"eventrecv","data":<MuxEvent>}}`;
/// RPC responses as `{"eventtype":"rpc","data":{"resid":..,"data":..}}`.
pub fn parse_frame(text: &str) -> Frame {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
        return Frame::Other;
    };
    let Some(data) = v.get("data") else { return Frame::Other };
    if let Some(resid) = data.get("resid").and_then(|r| r.as_str()) {
        return Frame::Response {
            reqid: resid.to_string(),
            ack: data.get("data").and_then(|d| serde_json::from_value(d.clone()).ok()).unwrap_or_default(),
        };
    }
    if data.get("command").and_then(|c| c.as_str()) != Some("eventrecv") {
        return Frame::Other;
    }
    let Some(ev) = data.get("data") else { return Frame::Other };
    match ev.get("event").and_then(|e| e.as_str()) {
        Some("notification") => ev
            .get("data")
            .and_then(|d| serde_json::from_value::<Notification>(d.clone()).ok())
            .map(Frame::Show)
            .unwrap_or(Frame::Other),
        Some("notification:state") => ev
            .get("data")
            .and_then(|d| serde_json::from_value(d.clone()).ok())
            .map(Frame::State)
            .unwrap_or(Frame::Other),
        Some("config") => ev
            .get("data")
            .and_then(|d| d.get("fullconfig"))
            .and_then(|c| c.get("settings"))
            .map(|s| Frame::StartAtLogin(s.get(crate::start_at_login::SETTINGS_KEY).and_then(|v| v.as_bool())))
            .unwrap_or(Frame::Other),
        Some("notification:retract") => ev
            .get("data")
            .and_then(|d| d.get("tag"))
            .and_then(|t| t.as_str())
            .map(|t| Frame::Retract(t.to_string()))
            .unwrap_or(Frame::Other),
        _ => Frame::Other,
    }
}

/// The data of a `notify.ack`: a body click, a dismissal, or (`action`) a
/// button. The id is the notification's; what a button does is decided in srv
/// from its own record, never from this. A button carries `proof`: any client with the
/// instance key can send an ack, and srv does what skips or stops a wait only for the launcher.
fn ack_params(id: &str, clicked: bool, action: Option<&str>, proof: &str) -> serde_json::Value {
    let mut data = serde_json::json!({ "id": id, "clicked": clicked });
    if let Some(action) = action {
        data["action"] = serde_json::Value::String(action.to_string());
        if !proof.is_empty() {
            data["proof"] = serde_json::Value::String(proof.to_string());
        }
    }
    data
}

/// The tasks ticking live toasts' countdowns, by toast tag. One a second until
/// the time is up; stopped when the toast is retracted or replaced, and all of
/// them when the session ends.
#[derive(Default)]
struct Countdowns {
    tasks: std::collections::HashMap<String, tokio::task::JoinHandle<()>>,
}

impl Countdowns {
    fn start(&mut self, presenter: &Arc<dyn Presenter>, n: &Notification) {
        self.stop(&n.tag);
        let Some(c) = n.countdown.clone().filter(|c| c.remaining_ms > 0) else { return };
        let (presenter, tag) = (presenter.clone(), n.tag.clone());
        let started = std::time::Instant::now();
        let task = tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(1));
            tick.tick().await; // the show itself drew the first frame
            loop {
                tick.tick().await;
                let elapsed = started.elapsed().as_millis() as i64;
                let remaining = c.remaining_ms - elapsed;
                presenter.update(&tag, &countdown_update(&c.title_template, remaining, c.remaining_ms));
                if remaining <= 0 {
                    return;
                }
            }
        });
        self.tasks.insert(n.tag.clone(), task);
    }

    fn stop(&mut self, tag: &str) {
        if let Some(task) = self.tasks.remove(tag) {
            task.abort();
        }
    }
}

impl Drop for Countdowns {
    fn drop(&mut self) {
        for (_, task) in self.tasks.drain() {
            task.abort();
        }
    }
}

fn rpc(command: &str, reqid: Option<&str>, data: serde_json::Value) -> String {
    let mut msg = serde_json::json!({ "command": command, "data": data });
    if let Some(r) = reqid {
        msg["reqid"] = serde_json::Value::String(r.to_string());
    }
    serde_json::json!({ "wscommand": "rpc", "message": msg }).to_string()
}

async fn run(
    mut ep_rx: watch::Receiver<Option<Endpoint>>,
    mut act_rx: mpsc::UnboundedReceiver<UserAction>,
    presenter: Arc<dyn Presenter>,
    data_dir: std::path::PathBuf,
    dir_hash: String,
    state: LauncherState,
) {
    let mut backoff_ms = 500u64;
    loop {
        let ep = ep_rx.borrow_and_update().clone();
        let Some(ep) = ep else {
            if ep_rx.changed().await.is_err() {
                return;
            }
            continue;
        };
        match session(&ep, &mut ep_rx, &mut act_rx, &presenter, &data_dir, &dir_hash, &state).await {
            SessionEnd::EndpointChanged => {
                backoff_ms = 500;
                continue;
            }
            SessionEnd::Closed(reason) => {
                crate::logging::log(&format!("notify: srv connection ended ({reason}); retrying in {backoff_ms}ms"));
            }
        }
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)) => {}
            r = ep_rx.changed() => if r.is_err() { return; },
        }
        backoff_ms = (backoff_ms * 2).min(30_000);
    }
}

enum SessionEnd {
    EndpointChanged,
    Closed(String),
}

async fn session(
    ep: &Endpoint,
    ep_rx: &mut watch::Receiver<Option<Endpoint>>,
    act_rx: &mut mpsc::UnboundedReceiver<UserAction>,
    presenter: &Arc<dyn Presenter>,
    data_dir: &std::path::Path,
    dir_hash: &str,
    state: &LauncherState,
) -> SessionEnd {
    let uri: tokio_tungstenite::tungstenite::http::Uri = match ws_url(&ep.ws).parse() {
        Ok(u) => u,
        Err(e) => return SessionEnd::Closed(format!("bad endpoint: {e}")),
    };
    // Header auth (`X-AuthKey`), as srv's auth_middleware accepts for /ws.
    // ClientRequestBuilder generates the handshake headers itself — see
    // cloud_subscriber.rs for why a hand-built Request fails the handshake.
    let request = ClientRequestBuilder::new(uri).with_header(AUTH_KEY_HEADER, ep.auth_key.clone());
    let (ws, _) = match tokio_tungstenite::connect_async(request).await {
        Ok(s) => s,
        Err(e) => return SessionEnd::Closed(format!("connect: {e}")),
    };
    let (mut write, mut read) = ws.split();
    for event in ["notification", "notification:retract", "notification:state"] {
        let sub = rpc("eventsub", None, serde_json::json!({ "event": event, "scopes": [], "allscopes": true }));
        if let Err(e) = write.send(Message::Text(sub.into())).await {
            return SessionEnd::Closed(format!("subscribe: {e}"));
        }
    }
    crate::logging::log("notify: subscribed to srv notifications");

    // reqid → was it a click (needs has_window handling)?
    let mut pending_clicks: std::collections::HashSet<String> = Default::default();
    // tag → the task ticking that toast's countdown; dropped with the session.
    let mut countdowns = Countdowns::default();

    loop {
        tokio::select! {
            changed = ep_rx.changed() => {
                if changed.is_err() || ep_rx.borrow().as_ref() != Some(ep) {
                    return SessionEnd::EndpointChanged;
                }
            }
            action = act_rx.recv() => {
                let Some(action) = action else { return SessionEnd::Closed("presenter gone".into()) };
                let (id, clicked, button) = match &action {
                    UserAction::Clicked(id) => (id.clone(), true, None),
                    UserAction::Dismissed(id) => (id.clone(), false, None),
                    UserAction::Keep(id) => (id.clone(), false, Some("keep")),
                    UserAction::Now(id) => (id.clone(), false, Some("now")),
                    UserAction::SetPause(until) => {
                        let msg = rpc("setconfig", Some(&uuid::Uuid::new_v4().to_string()), serde_json::json!({ "notify:pause:until": until }));
                        if let Err(e) = write.send(Message::Text(msg.into())).await {
                            return SessionEnd::Closed(format!("send setconfig: {e}"));
                        }
                        continue;
                    }
                    UserAction::SetStartAtLogin(on) => {
                        let msg = rpc("setconfig", Some(&uuid::Uuid::new_v4().to_string()), serde_json::json!({ crate::start_at_login::SETTINGS_KEY: on }));
                        if let Err(e) = write.send(Message::Text(msg.into())).await {
                            return SessionEnd::Closed(format!("send setconfig: {e}"));
                        }
                        continue;
                    }
                };
                let reqid = uuid::Uuid::new_v4().to_string();
                if clicked {
                    pending_clicks.insert(reqid.clone());
                }
                let msg = rpc("notify.ack", Some(&reqid), ack_params(&id, clicked, button, &ep.proof));
                if let Err(e) = write.send(Message::Text(msg.into())).await {
                    return SessionEnd::Closed(format!("send ack: {e}"));
                }
            }
            msg = read.next() => {
                let text = match msg {
                    Some(Ok(Message::Text(t))) => t.to_string(),
                    Some(Ok(Message::Close(_))) | None => return SessionEnd::Closed("closed by srv".into()),
                    Some(Ok(_)) => continue,
                    Some(Err(e)) => return SessionEnd::Closed(format!("read: {e}")),
                };
                match parse_frame(&text) {
                    Frame::Show(n) => {
                        presenter.show(&n);
                        countdowns.start(&presenter, &n);
                    }
                    Frame::Retract(tag) => {
                        countdowns.stop(&tag);
                        presenter.retract(&tag);
                    }
                    Frame::State(state) => crate::tray::notify_menu::set(state),
                    Frame::StartAtLogin(v) => crate::start_at_login::observe(v),
                    Frame::Response { reqid, ack } => {
                        if pending_clicks.remove(&reqid) {
                            let plan = click_plan(&ack);
                            crate::logging::log(&format!("notify: click → {plan:?}"));
                            let window = match &plan {
                                ClickPlan::Raise(w) => window_for(&*state.lock().await, w),
                                _ => None,
                            };
                            let (dd, dh) = (data_dir.to_path_buf(), dir_hash.to_string());
                            tokio::task::spawn_blocking(move || carry_out_click(plan, window, &dd, &dh));
                        }
                    }
                    Frame::Other => {}
                }
            }
        }
    }
}

/// Raise first, in this process: the toast click made the launcher the
/// foreground-eligible process, and that right is what a raise needs —
/// waiting for the pane selection to go srv → renderer → host first can
/// lose it (rich-content spec §3.3 C, F4). Every branch logs.
fn carry_out_click(
    plan: ClickPlan,
    window: Option<(String, Option<u64>, bool)>,
    data_dir: &std::path::Path,
    dir_hash: &str,
) {
    use crate::second_instance::{forward_host_cmd_with_args, forward_open_new_window, ForwardError};
    // A click that has to reach the host waits for it while a restart is under way.
    let needs_host = !matches!(plan, ClickPlan::Nothing | ClickPlan::Raise(_));
    if needs_host && !crate::host_restart::host_for_click(data_dir, dir_hash) {
        crate::logging::log("notify: no host to take the click");
    }
    let log_err = |what: &str, r: Result<(), ForwardError>| {
        if let Err(ForwardError::Transient(e) | ForwardError::Fatal(e) | ForwardError::Unanswered(e)) = r {
            crate::logging::log(&format!("notify: {what} for click failed: {e}"));
        }
    };
    match plan {
        ClickPlan::Raise(window_id) => {
            let Some((label, hwnd, iconic)) = window else {
                // The window reported itself to srv but the launcher hasn't
                // mapped it (yet): let the host raise it by its frontend's own
                // request instead — the frontend calls focus_window itself.
                crate::logging::log(&format!("notify: click window {window_id} not in the launcher's mirror"));
                return;
            };
            if hwnd.is_some_and(|h| raise_hwnd(h, iconic)) {
                return;
            }
            crate::logging::log(&format!("notify: raising {label} directly failed; asking the host"));
            log_err("focus_window", forward_host_cmd_with_args(data_dir, dir_hash, "focus_window", serde_json::json!({ "label": label })));
            if let Some(h) = hwnd {
                flash_hwnd(h);
            }
        }
        ClickPlan::OpenWorkspace(workspace_id) => log_err(
            "open_new_window {workspace_id}",
            forward_host_cmd_with_args(data_dir, dir_hash, "open_new_window", serde_json::json!({ "workspace_id": workspace_id })),
        ),
        ClickPlan::OpenWindow => log_err("open_new_window", forward_open_new_window(data_dir, dir_hash)),
        ClickPlan::Nothing => {}
    }
}

/// Restore if minimized, then bring to the foreground. False when Windows
/// refused the foreground change.
#[cfg(target_os = "windows")]
fn raise_hwnd(hwnd: u64, iconic: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE};
    let h = hwnd as usize as windows_sys::Win32::Foundation::HWND;
    unsafe {
        if iconic || IsIconic(h) != 0 {
            ShowWindow(h, SW_RESTORE);
        }
        SetForegroundWindow(h) != 0
    }
}

#[cfg(not(target_os = "windows"))]
fn raise_hwnd(_hwnd: u64, _iconic: bool) -> bool {
    false
}

/// Windows' own fallback when the foreground change is refused: flash the
/// taskbar button so the user at least sees where to go.
#[cfg(target_os = "windows")]
fn flash_hwnd(hwnd: u64) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FlashWindowEx, FLASHWINFO, FLASHW_ALL, FLASHW_TIMERNOFG};
    let info = FLASHWINFO {
        cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
        hwnd: hwnd as usize as windows_sys::Win32::Foundation::HWND,
        dwFlags: FLASHW_ALL | FLASHW_TIMERNOFG,
        uCount: 3,
        dwTimeout: 0,
    };
    unsafe {
        FlashWindowEx(&info);
    }
}

#[cfg(not(target_os = "windows"))]
fn flash_hwnd(_hwnd: u64) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_plan_follows_srvs_answer() {
        let ack = |window: Option<&str>, ws: Option<&str>, has: Option<bool>| AckResponse {
            has_window: has,
            window_id: window.map(Into::into),
            workspace_id: ws.map(Into::into),
        };
        assert_eq!(click_plan(&ack(Some("w1"), None, Some(true))), ClickPlan::Raise("w1".into()));
        assert_eq!(click_plan(&ack(None, Some("ws1"), Some(false))), ClickPlan::OpenWorkspace("ws1".into()));
        assert_eq!(click_plan(&ack(None, None, Some(false))), ClickPlan::OpenWindow);
        // An older srv: only has_window.
        assert_eq!(click_plan(&ack(None, None, Some(true))), ClickPlan::Nothing);
        assert_eq!(click_plan(&ack(Some(""), Some(""), None)), ClickPlan::Nothing);
    }

    #[test]
    fn window_for_maps_backend_id_to_label_hwnd_and_minimized() {
        let mut s = crate::state::State::default();
        s.backend_window_ids.insert("main".into(), "wid-1".into());
        assert_eq!(window_for(&s, "wid-1"), Some(("main".into(), None, false)), "label known before its HWND");
        assert_eq!(window_for(&s, "wid-2"), None);
    }

    #[test]
    fn ws_url_forms() {
        assert_eq!(ws_url("127.0.0.1:5000"), "ws://127.0.0.1:5000/ws");
        assert_eq!(ws_url("ws://127.0.0.1:5000/"), "ws://127.0.0.1:5000/ws");
    }

    #[test]
    fn parses_notification_event() {
        let f = r#"{"eventtype":"rpc","data":{"command":"eventrecv","data":{"event":"notification","data":{
            "id":"n1-1","kind":"input_waiting","priority":"attention","block_id":"b1","agent_name":"lark",
            "title":"lark needs your input","body":"Which branch?","tag":"abcdef0123456789","created_at_ms":1}}}}"#;
        match parse_frame(f) {
            Frame::Show(n) => {
                assert_eq!(n.id, "n1-1");
                assert!(n.is_attention());
                assert_eq!(n.body.as_deref(), Some("Which branch?"));
                assert_eq!(n.tag, "abcdef0123456789");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn parses_retract_and_response_and_ignores_others() {
        let r = r#"{"eventtype":"rpc","data":{"command":"eventrecv","data":{"event":"notification:retract","data":{"id":"n1","tag":"t1"}}}}"#;
        assert_eq!(parse_frame(r), Frame::Retract("t1".into()));
        let resp = r#"{"eventtype":"rpc","data":{"resid":"q1","data":{"has_window":false}}}"#;
        assert_eq!(
            parse_frame(resp),
            Frame::Response { reqid: "q1".into(), ack: AckResponse { has_window: Some(false), ..Default::default() } }
        );
        let resp = r#"{"eventtype":"rpc","data":{"resid":"q2","data":{"has_window":true,"known":true,"window_id":"w1"}}}"#;
        assert_eq!(
            parse_frame(resp),
            Frame::Response {
                reqid: "q2".into(),
                ack: AckResponse { has_window: Some(true), window_id: Some("w1".into()), workspace_id: None }
            }
        );
        let st = r#"{"eventtype":"rpc","data":{"command":"eventrecv","data":{"event":"notification:state","data":{"attention":[{"id":"n1","block_id":"b1","title":"lark needs your input"}],"paused_until_ms":5}}}}"#;
        match parse_frame(st) {
            Frame::State(s) => {
                assert_eq!(s.attention.len(), 1);
                assert_eq!(s.paused_until_ms, 5);
            }
            other => panic!("unexpected {other:?}"),
        }
        let cfg = r#"{"eventtype":"rpc","data":{"command":"eventrecv","data":{"event":"config","data":{}}}}"#;
        assert_eq!(parse_frame(cfg), Frame::Other);
        let with = |settings: &str| {
            format!(r#"{{"eventtype":"rpc","data":{{"command":"eventrecv","data":{{"event":"config","data":{{"fullconfig":{{"settings":{settings}}}}}}}}}}}"#)
        };
        assert_eq!(parse_frame(&with(r#"{"app:startatlogin":true}"#)), Frame::StartAtLogin(Some(true)));
        assert_eq!(parse_frame(&with(r#"{"app:startatlogin":false}"#)), Frame::StartAtLogin(Some(false)));
        assert_eq!(parse_frame(&with(r#"{"term:fontsize":12}"#)), Frame::StartAtLogin(None));
        assert_eq!(parse_frame(r#"{"type":"ping","stime":1}"#), Frame::Other);
        assert_eq!(parse_frame("garbage"), Frame::Other);
    }

    /// End-to-end over a real socket: a fake srv checks the auth header and
    /// subscriptions, pushes a notification + retract, and receives the ack
    /// the presenter's click produces.
    #[tokio::test]
    async fn session_round_trip_against_fake_srv() {
        use std::sync::Mutex;
        use tokio::net::TcpListener;
        use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

        #[derive(Default)]
        struct Fake {
            calls: Mutex<Vec<String>>,
        }
        impl Presenter for Fake {
            fn show(&self, n: &Notification) {
                self.calls.lock().unwrap().push(format!("show:{}", n.id));
            }
            fn retract(&self, tag: &str) {
                self.calls.lock().unwrap().push(format!("retract:{tag}"));
            }
            fn clear_all(&self) {}
        }

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (got_tx, mut got_rx) = mpsc::unbounded_channel::<serde_json::Value>();
        tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_hdr_async(sock, |req: &Request, resp: Response| {
                assert_eq!(req.uri().path(), "/ws");
                assert_eq!(req.headers().get("X-AuthKey").unwrap(), "k1");
                Ok(resp)
            })
            .await
            .unwrap();
            // Three eventsubs first.
            for _ in 0..3 {
                let m = ws.next().await.unwrap().unwrap();
                got_tx.send(serde_json::from_str(m.to_text().unwrap()).unwrap()).unwrap();
            }
            let show = r#"{"eventtype":"rpc","data":{"command":"eventrecv","data":{"event":"notification","data":{"id":"n1","kind":"turn_completed","priority":"normal","title":"lark finished","body":null,"tag":"t1"}}}}"#;
            ws.send(Message::Text(show.into())).await.unwrap();
            let retract = r#"{"eventtype":"rpc","data":{"command":"eventrecv","data":{"event":"notification:retract","data":{"id":"n1","tag":"t1"}}}}"#;
            ws.send(Message::Text(retract.into())).await.unwrap();
            // The ack produced by the simulated click.
            let m = ws.next().await.unwrap().unwrap();
            got_tx.send(serde_json::from_str(m.to_text().unwrap()).unwrap()).unwrap();
        });

        let fake = Arc::new(Fake::default());
        let presenter: Arc<dyn Presenter> = fake.clone();
        let (_ep_tx, ep_rx) = watch::channel(Some(Endpoint { ws: addr.to_string(), auth_key: "k1".into(), proof: "p1".into() }));
        let (act_tx, act_rx) = mpsc::unbounded_channel();
        let dir = std::env::temp_dir();
        let state: LauncherState = Default::default();
        tokio::spawn(run(ep_rx, act_rx, presenter, dir, "h".into(), state));

        let sub1 = got_rx.recv().await.unwrap();
        let sub2 = got_rx.recv().await.unwrap();
        let sub3 = got_rx.recv().await.unwrap();
        assert_eq!(sub3["message"]["data"]["event"], "notification:state");
        assert_eq!(sub1["message"]["command"], "eventsub");
        assert_eq!(sub1["message"]["data"]["event"], "notification");
        assert_eq!(sub2["message"]["data"]["event"], "notification:retract");

        // Wait until show + retract reached the presenter, then click.
        for _ in 0..100 {
            if fake.calls.lock().unwrap().len() >= 2 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(*fake.calls.lock().unwrap(), vec!["show:n1".to_string(), "retract:t1".to_string()]);
        act_tx.send(UserAction::Clicked("n1".into())).unwrap();
        let ack = got_rx.recv().await.unwrap();
        assert_eq!(ack["message"]["command"], "notify.ack");
        assert_eq!(ack["message"]["data"]["id"], "n1");
        assert_eq!(ack["message"]["data"]["clicked"], true);
        assert!(ack["message"]["reqid"].is_string());
    }

    #[test]
    fn rpc_envelope_shape() {
        let v: serde_json::Value = serde_json::from_str(&rpc("notify.ack", Some("r1"), serde_json::json!({"id":"n1","clicked":true}))).unwrap();
        assert_eq!(v["wscommand"], "rpc");
        assert_eq!(v["message"]["command"], "notify.ack");
        assert_eq!(v["message"]["reqid"], "r1");
        assert_eq!(v["message"]["data"]["clicked"], true);
    }

    #[test]
    fn a_notification_with_buttons_and_a_countdown_parses_and_an_older_srv_still_does() {
        let f = r#"{"eventtype":"rpc","data":{"command":"eventrecv","data":{"event":"notification","data":{
            "id":"n1","kind":"shutdown_pending","priority":"attention","title":"Closing QTimer in 15 s",
            "body":"AgentY asked to close it.","tag":"t1",
            "actions":[{"id":"keep","label":"Keep running"}],
            "countdown":{"remaining_ms":15000,"title_template":"Closing QTimer in {n} s"}}}}}"#;
        let Frame::Show(n) = parse_frame(f) else { panic!("not a show") };
        assert_eq!(n.keep_label(), Some("Keep running"));
        assert_eq!(n.countdown, Some(Countdown { remaining_ms: 15_000, title_template: "Closing QTimer in {n} s".into() }));
        // Without either field (every other notification, or an older srv).
        let plain = r#"{"eventtype":"rpc","data":{"command":"eventrecv","data":{"event":"notification","data":{
            "id":"n2","kind":"turn_completed","priority":"normal","title":"lark finished","tag":"t2"}}}}"#;
        let Frame::Show(p) = parse_frame(plain) else { panic!("not a show") };
        assert!(p.actions.is_empty() && p.countdown.is_none() && p.keep_label().is_none());
    }

    #[test]
    fn the_countdown_counts_whole_seconds_down_and_drains_the_bar() {
        let t = "Closing QTimer in {n} s";
        let at = |remaining: i64| countdown_update(t, remaining, 15_000);
        assert_eq!((at(15_000).title.as_str(), at(15_000).fraction_left, at(15_000).seconds_text.as_str()), ("Closing QTimer in 15 s", 1.0, "15 s"));
        assert_eq!(at(14_001).title, "Closing QTimer in 15 s", "rounded up, so it never reads 0 with time left");
        assert_eq!(at(9_000).title, "Closing QTimer in 9 s");
        assert_eq!(at(1).title, "Closing QTimer in 1 s");
        let done = at(0);
        assert_eq!((done.title.as_str(), done.fraction_left, done.seconds_text.as_str()), ("Closing QTimer in 0 s", 0.0, "0 s"));
        assert_eq!(at(-400).fraction_left, 0.0, "never negative");
        assert_eq!(countdown_update(t, 5_000, 0).fraction_left, 0.0, "no total, no bar");
        assert!((at(7_500).fraction_left - 0.5).abs() < 1e-9);
    }

    /// An agent's name can't take the placeholder's place: the last `{n}` is ours.
    #[test]
    fn only_the_last_placeholder_is_filled() {
        assert_eq!(countdown_update("Closing {n} in {n} s", 3_000, 15_000).title, "Closing {n} in 3 s");
        assert_eq!(countdown_update("no placeholder", 3_000, 15_000).title, "no placeholder");
    }

    #[test]
    fn a_button_press_acks_with_its_action_and_a_click_does_not() {
        assert_eq!(ack_params("n1", true, None, "p"), serde_json::json!({ "id": "n1", "clicked": true }), "a click carries no proof");
        assert_eq!(
            ack_params("n1", false, Some("keep"), "p"),
            serde_json::json!({ "id": "n1", "clicked": false, "action": "keep", "proof": "p" })
        );
        assert_eq!(
            ack_params("n1", false, Some("now"), "p"),
            serde_json::json!({ "id": "n1", "clicked": false, "action": "now", "proof": "p" })
        );
        assert_eq!(ack_params("n1", false, Some("now"), ""), serde_json::json!({ "id": "n1", "clicked": false, "action": "now" }));
    }

    /// The ticker redraws a live toast once a second and stops with its retract.
    #[tokio::test]
    async fn a_countdown_toast_is_redrawn_each_second_until_retracted() {
        use std::sync::Mutex;
        #[derive(Default)]
        struct Rec(Mutex<Vec<(String, CountdownUpdate)>>);
        impl Presenter for Rec {
            fn show(&self, _: &Notification) {}
            fn retract(&self, _: &str) {}
            fn clear_all(&self) {}
            fn update(&self, tag: &str, u: &CountdownUpdate) {
                self.0.lock().unwrap().push((tag.to_string(), u.clone()));
            }
        }
        let rec = Arc::new(Rec::default());
        let presenter: Arc<dyn Presenter> = rec.clone();
        let n = Notification {
            id: "n1".into(),
            tag: "t1".into(),
            countdown: Some(Countdown { remaining_ms: 2_200, title_template: "Closing QTimer in {n} s".into() }),
            ..Default::default()
        };
        let mut countdowns = Countdowns::default();
        countdowns.start(&presenter, &n);
        // Real time: a redraw at 1 s and 2 s, and the third only at 3 s. Loose on
        // the count so a loaded machine can't fail it, strict on what matters.
        tokio::time::sleep(std::time::Duration::from_millis(2_500)).await;
        let seen = rec.0.lock().unwrap().clone();
        assert!((1..=2).contains(&seen.len()), "about one redraw a second, none at the show itself: {seen:?}");
        assert!(seen.iter().all(|(tag, _)| tag == "t1"));
        assert_eq!(seen[0].1.title, "Closing QTimer in 2 s", "1.2 s left rounds up to 2");
        countdowns.stop("t1");
        let after_stop = rec.0.lock().unwrap().len();
        tokio::time::sleep(std::time::Duration::from_millis(1_500)).await;
        assert_eq!(rec.0.lock().unwrap().len(), after_stop, "nothing after the retract");
        // A notification with no countdown starts no ticker.
        countdowns.start(&presenter, &Notification { tag: "t2".into(), ..Default::default() });
        assert!(countdowns.tasks.is_empty());
    }
}

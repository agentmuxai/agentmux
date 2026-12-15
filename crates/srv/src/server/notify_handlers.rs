// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! RPC surface of the notification Router —
//! `docs/specs/SPEC_OS_NOTIFICATIONS_SYSTEM_2026_09_24.md` §3.3.
//!
//! - `notify.emit`   renderer → router: a pane event the renderer is the
//!                   authority for (turn outcome, waiting-for-input).
//! - `notify.focus`  renderer → router: this window's focus state.
//! - `notify.ack`    presenter → router: user clicked / dismissed a toast.
//! - `notify.test`   Settings "Send test notification".
//! - `notify.takeactivation` new window → router: a click that arrived while
//!                   no window was open.
//! - `block.reveal`  any renderer → router: reveal a block that lives in
//!                   ANOTHER window. Same target resolution as a toast click,
//!                   so it lives with the Router, which knows which windows
//!                   are open (`SPEC_REVEAL_BLOCK_ONE_PATH_2026_09_27.md` §4.3).
//!
//! `conn_id` is captured per connection so focus reports are keyed by window
//! and dropped on disconnect (see `websocket.rs`'s disconnect path).

use std::sync::Arc;

use crate::backend::notify::policy::{Family, FocusReport};
use crate::backend::notify::router;
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{AgentShutdownNowResult, CommandAgentShutdownNowData, RpcContext, COMMAND_AGENT_SHUTDOWN_NOW};

use super::AppState;

/// Pane-level events the renderer reports. `question` accompanies
/// `input_waiting` only; the router redacts it (§9.2).
#[derive(serde::Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub enum NotifyPaneEvent {
    /// Ignored since srv's controller status became the source of truth for
    /// turns (the renderer's reducer can report turn-ended mid-turn). Kept so
    /// an older frontend's calls still deserialize.
    TurnStarted,
    /// Ignored — see `TurnStarted`.
    TurnCompleted,
    /// Ignored — see `TurnStarted`. Real failures arrive as `agentfailure`.
    TurnErrored,
    /// The user stopped/interrupted the turn in the pane.
    TurnStopped,
    InputWaiting,
    InputResolved,
}

#[derive(serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct NotifyEmitParams {
    pub block_id: String,
    pub event: NotifyPaneEvent,
    #[ts(optional)]
    pub question: Option<String>,
    /// How many questions the pending call asks; > 1 adds " (+N more)".
    #[ts(optional)]
    pub question_count: Option<u32>,
}

#[derive(serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct NotifyFocusParams {
    pub window_focused: bool,
    #[ts(optional)]
    pub block_id: Option<String>,
    /// This window's own `Window` oid, so srv knows which windows are open.
    #[ts(optional)]
    pub window_id: Option<String>,
}

#[derive(serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct NotifyAckParams {
    pub id: String,
    pub clicked: bool,
    /// A button on the toast: `keep` (the cancel: Keep running, or a veto) or `now` (the do-it-now:
    /// Close now, ...). Absent for a body click or a dismissal, and from a launcher that predates
    /// buttons.
    #[serde(default)]
    #[ts(optional)]
    pub action: Option<String>,
    /// The launcher's proof, sent with a button: the host registration secret, which no agent has.
    /// Any client holding the instance key can send an ack; what skips or stops a wait needs this.
    #[serde(default)]
    #[ts(optional)]
    pub proof: Option<String>,
}

/// `notify.attention`: the calls to action srv holds open now
/// (`backend/user_attention.rs`), each as its `userattention` event's data.
#[derive(serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct NotifyAttentionResult {
    pub attention: Vec<crate::backend::user_attention::UserAttentionEvent>,
}

#[derive(serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct NotifyAckResult {
    /// False when the click's window isn't open — an older launcher opens a
    /// window; the new one picks the pane up via `notify.takeactivation`.
    pub has_window: bool,
    /// The acked id named a live notification.
    #[serde(default)]
    pub known: bool,
    /// Raise this window (a connected frontend's `Window` oid).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub window_id: Option<String>,
    /// No window shows the pane: open one on this workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub workspace_id: Option<String>,
    /// For a `keep` press: `kept_by_user`, or `too_late` when the shutdown had
    /// already begun. Absent when the press named no live shutdown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub kept: Option<String>,
}

#[derive(serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct NotifyTakeActivationParams {
    /// The asking window's workspace; only a click for that workspace is
    /// handed over.
    #[serde(default)]
    #[ts(optional)]
    pub workspace_id: Option<String>,
}

#[derive(serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct NotifyTakeActivationResult {
    #[ts(optional)]
    pub block_id: Option<String>,
    #[ts(optional)]
    pub tab_id: Option<String>,
}

#[derive(serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct NotifyNoArgs {}

#[derive(serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct NotifyOk {
    pub ok: bool,
}

#[derive(serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct BlockRevealParams {
    pub block_id: String,
    /// Wait for the window to say whether it showed the block (`block.revealed`), for as long
    /// as that window stays open; the answer is in `revealed`. Without it the call returns once
    /// the window has been told.
    #[serde(default)]
    #[ts(optional)]
    pub await_ack: Option<bool>,
    /// When the block's workspace is open in no window: park the pane for a window opened on that
    /// workspace to take up (`notify.takeactivation`, as a toast click does) and name the workspace
    /// in `workspace_id`, for the caller to open a window on. Nothing is parked without it.
    #[serde(default)]
    #[ts(optional)]
    pub open_if_closed: Option<bool>,
}

/// `block.revealed`: the window named by `block:reveal` says how it went.
#[derive(serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct BlockRevealedParams {
    /// The `request_id` the `block:reveal` carried.
    pub request_id: String,
    pub ok: bool,
    /// Why not, when `ok` is false (the renderer's own word for it).
    #[serde(default)]
    #[ts(optional)]
    pub reason: Option<String>,
}

#[derive(serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct BlockRevealedResult {
    /// A caller was still waiting for this answer.
    pub delivered: bool,
}

/// How often `block.reveal` with `await_ack` looks again at whether the window it waits on is still open.
/// It is not a limit on the wait: a window that is slow to show the pane is waited for.
const REVEAL_ACK_SLICE: std::time::Duration = std::time::Duration::from_millis(2000);

/// The `reason` of a `revealed: false` answer when the window being waited on closed before it answered.
pub(crate) const WINDOW_CLOSED: &str = "window-closed";

#[derive(serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct BlockRevealResult {
    /// The block exists and its workspace is open in a window, which was
    /// told to reveal it (`block:reveal`).
    pub found: bool,
    /// That window (a connected frontend's `Window` oid) — the caller raises it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub window_id: Option<String>,
    /// With `await_ack`: whether that window showed the block. Absent when the caller did not
    /// wait, or the answer was lost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub revealed: Option<bool>,
    /// With `revealed: false`: why, in the window's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
    /// With `open_if_closed` and `found: false`: the block's workspace, which no window shows. The pane
    /// is parked for the first window opened on it within 30 s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub workspace_id: Option<String>,
}

pub(crate) fn router_for(state: &AppState) -> Arc<router::Router> {
    router::init(state.broker.clone(), state.config_watcher.clone(), state.mstore.clone(), state.reactive_handler)
}

/// `block.reveal`: resolve the block's tab and open window like a toast
/// click, make the block its pane's visible tab in the STORED layout (so a
/// window that loads the tab fresh already shows it), then tell only that
/// window's renderer to reveal it (`block:reveal`). A workspace open in no
/// window is out of scope: `found: false`, nothing changed.
pub(crate) async fn reveal_block(
    state: &AppState,
    r: &Arc<router::Router>,
    block_id: String,
    await_ack: bool,
) -> Result<BlockRevealResult, String> {
    if block_id.is_empty() {
        return Err("block.reveal: block_id required".to_string());
    }
    let rr = r.clone();
    let target = tokio::task::spawn_blocking(move || rr.reveal_target(&block_id))
        .await
        .map_err(|e| format!("block.reveal: {e}"))?;
    let Some(target) = target else {
        return Ok(BlockRevealResult { found: false, window_id: None, revealed: None, reason: None, workspace_id: None });
    };
    activate_in_stored_layout(state, &target.tab_id, &target.block_id).await;
    let mut target = target;
    // Registered before the window is told, so an answer cannot beat the waiter.
    let waiting = await_ack.then(|| {
        let id = uuid::Uuid::new_v4().to_string();
        let rx = r.expect_reveal_ack(&id);
        target.request_id = Some(id.clone());
        (id, rx)
    });
    r.publish_block_reveal(&target);
    let (mut revealed, mut reason) = (None, None);
    if let Some((id, rx)) = waiting {
        (revealed, reason) = await_reveal_ack(r, &id, &target.window_id, rx, REVEAL_ACK_SLICE).await;
    }
    Ok(BlockRevealResult { found: true, window_id: Some(target.window_id), revealed, reason, workspace_id: None })
}

/// Drops the waiter for a reveal request however the wait ends, including the call itself being dropped.
struct ForgetAckOnDrop<'a> {
    router: &'a Arc<router::Router>,
    request_id: &'a str,
}

impl Drop for ForgetAckOnDrop<'_> {
    fn drop(&mut self) {
        self.router.forget_reveal_ack(self.request_id);
    }
}

/// The window's answer to `block:reveal`, waited for as long as the window is open: a slow window is not a
/// failure, and a window that closed is, with its own named cause. Looks at the window every `slice`.
async fn await_reveal_ack(
    r: &Arc<router::Router>,
    request_id: &str,
    window_id: &str,
    mut rx: tokio::sync::oneshot::Receiver<router::RevealAck>,
    slice: std::time::Duration,
) -> (Option<bool>, Option<String>) {
    let _forget = ForgetAckOnDrop { router: r, request_id };
    loop {
        match tokio::time::timeout(slice, &mut rx).await {
            Ok(Ok(ack)) => return (Some(ack.ok), ack.reason),
            Ok(Err(_)) => return (None, None),
            Err(_) if r.window_open(window_id) => {}
            Err(_) => return (Some(false), Some(WINDOW_CLOSED.to_string())),
        }
    }
}

/// `block.reveal` as called: `reveal_block`, and for a block whose workspace is open in no window,
/// when the caller asked (`open_if_closed`), the workspace to open a window on.
async fn block_reveal(state: &AppState, r: &Arc<router::Router>, p: BlockRevealParams) -> Result<BlockRevealResult, String> {
    let mut res = reveal_block(state, r, p.block_id.clone(), p.await_ack == Some(true)).await?;
    if !res.found && p.open_if_closed == Some(true) {
        let (rr, block_id) = (r.clone(), p.block_id);
        res.workspace_id = tokio::task::spawn_blocking(move || rr.park_activation_for_closed_workspace(&block_id))
            .await
            .map_err(|e| format!("block.reveal: {e}"))?;
    }
    Ok(res)
}

/// `LayoutStackActivate` through the reducer, then mstore — the same
/// dispatch → apply → publish shape as `pane.moveTab`. Best-effort: the
/// renderer switches the pane itself on `block:reveal`, so a reducer that
/// can't apply it (no tree for the tab yet) only costs the head start.
async fn activate_in_stored_layout(state: &AppState, tab_id: &str, block_id: &str) {
    let events = crate::server::service::dispatch_to_reducer(
        state,
        agentmux_common::ipc::Command::LayoutStackActivate {
            tab_id: tab_id.to_string(),
            block_id: block_id.to_string(),
            correlation_id: String::new(),
        },
    )
    .await;
    if let Some(msg) = events.iter().find_map(|e| match e {
        agentmux_common::ipc::Event::Error { message, .. } => Some(message.clone()),
        _ => None,
    }) {
        tracing::debug!(block_id, "block.reveal: stored layout not updated: {msg}");
        return;
    }
    for ev in &events {
        if let Err(e) = crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore) {
            tracing::warn!(block_id, "block.reveal: mstore apply failed: {e}");
        }
    }
    crate::server::service::publish_events(state, &events);
}

/// A button on a pending shutdown's toast (or a sensitive operation's): the same calls the
/// pane banner's RPCs make, so exactly one of this and the window running out wins. Which request
/// it is about comes from srv's own record of the notification, never from the press, and is the
/// request the toast was raised for: a press on a toast whose request already ended finds
/// `too_late` and cannot touch a newer request for the same block.
/// `None` when the id is no live shutdown notification.
fn press_from_toast(state: &AppState, r: &Arc<router::Router>, notification_id: &str, action: &str, proof: Option<&str>) -> Option<String> {
    let (kind, block_id, request_id) = r.live_by_id(notification_id)?;
    press_for(state, kind, &block_id, &request_id?, action, proof)
}

/// Whether a press carries the launcher's proof: the host registration secret the launcher made for
/// srv, which agents never see. Every agent holds the instance key, so the key proves nothing here.
fn launcher_proven(state: &AppState, proof: Option<&str>) -> bool {
    crate::server::service::host_caller_allowed(state.host_reg_secret.as_deref(), proof.unwrap_or(""))
}

/// The press on a pending shutdown toast's cancel (`keep`) or do-it-now (`now`) button.
///
/// Cancelling a shutdown is the safe direction: it leaves things as they are, so it needs no proof,
/// as before. Everything else is the person's: ending a wait early, and any decision on a sensitive
/// operation (its veto is the window's alone, or this launcher's). Those need the launcher's proof;
/// without it the press is `refused` and the countdown goes on.
fn press_for(
    state: &AppState,
    kind: crate::backend::notify::policy::NotifyKind,
    block_id: &str,
    request_id: &str,
    action: &str,
    proof: Option<&str>,
) -> Option<String> {
    if kind != crate::backend::notify::policy::NotifyKind::ShutdownPending {
        return None;
    }
    let sensitive = block_id.starts_with(crate::sagas::sensitive_window::TOAST_GROUP_PREFIX);
    if action == "keep" && !sensitive {
        return Some(crate::sagas::pending_shutdown::keep(state, block_id, request_id).to_string());
    }
    if !launcher_proven(state, proof) {
        tracing::warn!(block_id, action, "notify.ack: a press that decides a countdown came without the launcher's proof; ignored");
        return Some("refused".to_string());
    }
    let outcome = match (action, sensitive) {
        ("keep", true) => crate::sagas::sensitive_window::veto(state, request_id),
        ("now", true) => crate::sagas::sensitive_window::approve_now(request_id),
        ("now", false) => crate::sagas::pending_shutdown::close_now(state, block_id, request_id),
        _ => return None,
    };
    Some(outcome.to_string())
}

pub fn register_notify_handlers(engine: &Arc<WshRpcEngine>, state: &AppState, conn_id: String) {
    let state_now = state.clone();
    engine.register_typed(COMMAND_AGENT_SHUTDOWN_NOW, move |cmd: CommandAgentShutdownNowData, ctx| {
        let state = state_now.clone();
        async move { shutdown_now(&state, &ctx, cmd) }
    });
    let r = router_for(state);

    let rr = r.clone();
    engine.register_typed("notify.emit", move |p: NotifyEmitParams, _ctx| {
        let r = rr.clone();
        async move { notify_emit(&r, p) }
    });

    let rr = r.clone();
    let conn = conn_id.clone();
    engine.register_typed("notify.focus", move |p: NotifyFocusParams, _ctx| {
        let r = rr.clone();
        let conn = conn.clone();
        async move { notify_focus(&r, &conn, p) }
    });

    let rr = r.clone();
    let ack_state = state.clone();
    engine.register_typed("notify.ack", move |p: NotifyAckParams, _ctx| {
        let r = rr.clone();
        let state = ack_state.clone();
        async move { notify_ack(&state, &r, p).await }
    });

    engine.register_typed("notify.attention", |_p: NotifyNoArgs, _ctx| async move { Ok(notify_attention()) });

    let rr = r.clone();
    engine.register_typed("notify.test", move |_p: NotifyNoArgs, _ctx| {
        let r = rr.clone();
        async move { notify_test(&r) }
    });

    let rr = r.clone();
    engine.register_typed("notify.takeactivation", move |p: NotifyTakeActivationParams, _ctx| {
        let r = rr.clone();
        async move { notify_take_activation(&r, p) }
    });

    let rr = r.clone();
    let st = state.clone();
    engine.register_typed("block.reveal", move |p: BlockRevealParams, _ctx| {
        let r = rr.clone();
        let st = st.clone();
        async move { block_reveal(&st, &r, p).await }
    });
    let rr = r;
    engine.register_typed("block.revealed", move |p: BlockRevealedParams, _ctx| {
        let r = rr.clone();
        async move { block_revealed(&r, p) }
    });
}

/// The banner's "Close now": ends the wait early, so it is the AgentMux window's alone, proven
/// (keeping is the safe direction and is open to any caller).
pub(crate) fn shutdown_now(
    state: &AppState,
    ctx: &RpcContext,
    cmd: CommandAgentShutdownNowData,
) -> Result<AgentShutdownNowResult, String> {
    ctx.operator_only("only the person can close an agent before its countdown ends")?;
    let outcome = crate::sagas::pending_shutdown::close_now(state, &cmd.blockid, &cmd.request_id);
    Ok(AgentShutdownNowResult { outcome: outcome.to_string() })
}

/// `notify.emit`.
pub(crate) fn notify_emit(r: &Arc<router::Router>, p: NotifyEmitParams) -> Result<NotifyOk, String> {
    if p.block_id.is_empty() {
        return Err("notify.emit: block_id required".to_string());
    }
    // Everything goes through the Router's single ordered queue, so a
    // resolve can never overtake the emit it cancels — whichever
    // source (renderer or srv) sent either one (Codex P2 on #3662).
    // Emits resolve the agent name off the async workers there too.
    match p.event {
        // Turn start/finish come from srv's controller status (see
        // router `TurnStatus`), not from the renderer.
        NotifyPaneEvent::TurnStarted | NotifyPaneEvent::TurnCompleted | NotifyPaneEvent::TurnErrored => {}
        NotifyPaneEvent::TurnStopped => {
            // Recorded now for the Swarm Supervisor, which doesn't
            // continue the turn; the router records it again in
            // order and sends no "finished" for the turn end.
            crate::backend::user_stop::note_user_stop(&p.block_id);
            r.turn_stopped_nonblocking(&p.block_id)
        }
        NotifyPaneEvent::InputResolved => r.resolve_nonblocking(&p.block_id, Family::Input),
        NotifyPaneEvent::InputWaiting => {
            r.input_waiting_nonblocking(&p.block_id, p.question, p.question_count.unwrap_or(0) as usize)
        }
    }
    Ok(NotifyOk { ok: true })
}

/// `notify.focus`: this connection's window focus state.
pub(crate) fn notify_focus(r: &Arc<router::Router>, conn_id: &str, p: NotifyFocusParams) -> Result<NotifyOk, String> {
    r.focus(
        conn_id,
        FocusReport {
            window_focused: p.window_focused,
            block_id: p.block_id.filter(|b| !b.is_empty()),
            window_id: p.window_id.filter(|w| !w.is_empty()),
        },
    );
    Ok(NotifyOk { ok: true })
}

/// `notify.ack`: a toast was clicked, dismissed, or one of its buttons pressed.
pub(crate) async fn notify_ack(
    state: &AppState,
    r: &Arc<router::Router>,
    p: NotifyAckParams,
) -> Result<NotifyAckResult, String> {
    let kept = match p.action.as_deref() {
        Some(action @ ("keep" | "now")) => press_from_toast(state, r, &p.id, action, p.proof.as_deref()),
        _ => None,
    };
    // A button is not a click on the body: it must not raise a window.
    let clicked = p.clicked && p.action.is_none();
    // Resolving the click's pane reads the store — off the async workers.
    let r = r.clone();
    let o = tokio::task::spawn_blocking(move || r.ack(&p.id, clicked))
        .await
        .map_err(|e| format!("notify.ack: {e}"))?;
    Ok(NotifyAckResult { has_window: o.has_window, known: o.known, window_id: o.window_id, workspace_id: o.workspace_id, kept })
}

/// `notify.attention`: the calls to action srv holds open now
/// (backend/user_attention.rs), for a window that starts while one is.
pub(crate) fn notify_attention() -> NotifyAttentionResult {
    NotifyAttentionResult { attention: crate::backend::user_attention::open_requests() }
}

/// `notify.test`: Settings' "Send test notification".
pub(crate) fn notify_test(r: &Arc<router::Router>) -> Result<NotifyOk, String> {
    r.test();
    Ok(NotifyOk { ok: true })
}

/// `notify.takeactivation`: a click that arrived while no window was open.
pub(crate) fn notify_take_activation(
    r: &Arc<router::Router>,
    p: NotifyTakeActivationParams,
) -> Result<NotifyTakeActivationResult, String> {
    let taken = r.take_pending_activation(p.workspace_id.as_deref().filter(|w| !w.is_empty()));
    Ok(NotifyTakeActivationResult {
        block_id: taken.as_ref().map(|t| t.block_id.clone()),
        tab_id: taken.map(|t| t.tab_id),
    })
}

/// `block.revealed`: the renderer's answer to a `block:reveal` it was sent.
pub(crate) fn block_revealed(r: &Arc<router::Router>, p: BlockRevealedParams) -> Result<BlockRevealedResult, String> {
    let ack = router::RevealAck { ok: p.ok, reason: p.reason.filter(|s| !s.is_empty()) };
    Ok(BlockRevealedResult { delivered: r.reveal_acked(&p.request_id, ack) })
}

#[cfg(test)]
mod block_reveal_tests {
    use std::sync::{Arc, Mutex};

    use agentmux_common::ipc::{Command, Event};

    use crate::backend::mps::MuxEvent;
    use crate::backend::notify::policy::FocusReport;
    use crate::backend::notify::router::{self, BlockRevealEvent, EVENT_BLOCK_REVEAL};
    use crate::backend::obj::Window;
    use crate::server::AppState;
    use crate::server::tests::dispatch_apply;

    struct Fixture {
        state: AppState,
        router: Arc<router::Router>,
        tab_id: String,
        /// Pane tabs, `a` showing, `b` in the background.
        a: String,
        b: String,
        window_id: String,
        workspace_id: String,
        reveals: Arc<Mutex<Vec<serde_json::Value>>>,
    }

    /// A workspace with one tab holding a two-tab pane [a, b] (a showing), a
    /// `Window` object on that workspace, and a recorder for `block:reveal`.
    /// `open`: a connected frontend reports being that window.
    async fn fixture(open: bool) -> Fixture {
        let state = crate::server::tests::test_state();
        let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
            .await
            .iter()
            .find_map(|e| match e {
                Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
                _ => None,
            })
            .unwrap();
        let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id.clone(), name: "t".into() })
            .await
            .iter()
            .find_map(|e| match e {
                Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
                _ => None,
            })
            .unwrap();
        let mut ids = Vec::new();
        for _ in 0..2 {
            let id = dispatch_apply(&state, Command::CreateBlock { tab_id: tab_id.clone(), meta: serde_json::Value::Null })
                .await
                .iter()
                .find_map(|e| match e {
                    Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
                    _ => None,
                })
                .unwrap();
            ids.push(id);
        }
        let (a, b) = (ids[0].clone(), ids[1].clone());
        dispatch_apply(
            &state,
            Command::LayoutSetTree {
                tab_id: tab_id.clone(),
                new_tree: Some(agentmux_common::LayoutNode {
                    id: "pane".into(),
                    data: Some(agentmux_common::LayoutNodeData {
                        block_id: a.clone(),
                        block_stack: vec![a.clone(), b.clone()],
                        active_block_id: a.clone(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                correlation_id: String::new(),
                slices: None,
            },
        )
        .await;
        // A window showing that workspace (the seeded one shows another).
        let mut window = state.mstore.get_all::<Window>().unwrap().into_iter().next().expect("seeded window");
        window.oid = uuid::Uuid::new_v4().to_string();
        window.workspaceid = ws_id.clone();
        state.mstore.insert(&mut window).unwrap();

        let reveals = Arc::new(Mutex::new(Vec::new()));
        let rec = reveals.clone();
        state.broker.add_observer(Arc::new(move |ev: &MuxEvent| {
            if ev.event == EVENT_BLOCK_REVEAL {
                rec.lock().unwrap().push(ev.data.clone().unwrap_or_default());
            }
        }));
        let r = super::router_for(&state);
        if open {
            r.focus("conn-1", FocusReport { window_focused: false, block_id: None, window_id: Some(window.oid.clone()) });
        }
        Fixture { state, router: r, tab_id, a, b, window_id: window.oid, workspace_id: ws_id, reveals }
    }

    #[tokio::test]
    async fn reveals_a_background_pane_tab_in_the_window_showing_it() {
        let f = fixture(true).await;
        let res = super::reveal_block(&f.state, &f.router, f.b.clone(), false).await.unwrap();
        assert!(res.found);
        assert_eq!(res.window_id.as_deref(), Some(f.window_id.as_str()));

        // The stored tree shows b — in the reducer and in mstore.
        let tree = f.state.srv_state.lock().await.tabs[&f.tab_id].rootnode.clone().unwrap();
        let data = tree.data.as_ref().unwrap();
        assert_eq!((data.block_id.as_str(), data.active_block_id.as_str()), (f.b.as_str(), f.b.as_str()));
        let tab = f.state.mstore.must_get::<crate::backend::obj::Tab>(&f.tab_id).unwrap();
        let layout = f.state.mstore.must_get::<crate::backend::obj::LayoutState>(&tab.layoutstate).unwrap();
        assert_eq!(layout.rootnode.as_ref(), Some(&tree), "db_layout has b active");

        // Only that window is told, with the tab it should switch to.
        let reveals = f.reveals.lock().unwrap().clone();
        assert_eq!(reveals.len(), 1, "{reveals:?}");
        let ev: BlockRevealEvent = serde_json::from_value(reveals[0].clone()).unwrap();
        assert_eq!(ev, BlockRevealEvent { block_id: f.b.clone(), tab_id: f.tab_id.clone(), window_id: f.window_id.clone(), request_id: None });
    }

    /// The request id the window was told to answer, once it has been told.
    async fn told_request_id(f: &Fixture) -> String {
        loop {
            if let Some(v) = f.reveals.lock().unwrap().first().cloned() {
                let ev: BlockRevealEvent = serde_json::from_value(v).unwrap();
                return ev.request_id.expect("the event names the request the caller waits on");
            }
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test]
    async fn a_caller_that_waits_hears_the_window_say_it_showed_the_block() {
        let f = fixture(true).await;
        let (res, delivered) = tokio::join!(
            super::reveal_block(&f.state, &f.router, f.b.clone(), true),
            async {
                let id = told_request_id(&f).await;
                f.router.reveal_acked(&id, router::RevealAck { ok: true, reason: None })
            }
        );
        let res = res.unwrap();
        assert!(delivered);
        assert!(res.found);
        assert_eq!((res.revealed, res.reason), (Some(true), None));
    }

    #[tokio::test]
    async fn a_window_that_could_not_show_the_block_says_why() {
        let f = fixture(true).await;
        let (res, _) = tokio::join!(
            super::reveal_block(&f.state, &f.router, f.b.clone(), true),
            async {
                let id = told_request_id(&f).await;
                f.router.reveal_acked(&id, router::RevealAck { ok: false, reason: Some("layout-timeout".into()) })
            }
        );
        let res = res.unwrap();
        assert_eq!((res.revealed, res.reason.as_deref()), (Some(false), Some("layout-timeout")));
    }

    #[tokio::test]
    async fn a_window_that_is_slow_to_answer_is_waited_for() {
        let f = fixture(true).await;
        let slice = std::time::Duration::from_millis(20);
        let rx = f.router.expect_reveal_ack("req-slow");
        let (got, _) = tokio::join!(
            super::await_reveal_ack(&f.router, "req-slow", &f.window_id, rx, slice),
            async {
                tokio::time::sleep(slice * 6).await;
                f.router.reveal_acked("req-slow", router::RevealAck { ok: true, reason: None })
            }
        );
        assert_eq!(got, (Some(true), None));
    }

    #[tokio::test]
    async fn a_window_that_closes_before_it_answers_is_named() {
        let f = fixture(true).await;
        let slice = std::time::Duration::from_millis(20);
        let rx = f.router.expect_reveal_ack("req-closed");
        let (got, _) = tokio::join!(
            super::await_reveal_ack(&f.router, "req-closed", &f.window_id, rx, slice),
            async {
                tokio::time::sleep(slice * 6).await;
                f.router.disconnect("conn-1");
            }
        );
        assert_eq!(got, (Some(false), Some(super::WINDOW_CLOSED.to_string())));
        assert!(!f.router.reveal_acked("req-closed", router::RevealAck { ok: true, reason: None }), "nobody waits for it any more");
    }

    #[tokio::test]
    async fn a_wait_that_is_dropped_leaves_no_waiter_behind() {
        let f = fixture(true).await;
        let rx = f.router.expect_reveal_ack("req-dropped");
        let wait = super::await_reveal_ack(&f.router, "req-dropped", &f.window_id, rx, std::time::Duration::from_millis(20));
        assert!(tokio::time::timeout(std::time::Duration::from_millis(100), wait).await.is_err(), "the window is open, so the wait goes on");
        assert!(!f.router.reveal_acked("req-dropped", router::RevealAck { ok: true, reason: None }), "nobody waits for it any more");
    }

    #[tokio::test]
    async fn a_caller_that_does_not_wait_sends_no_request_id_and_an_answer_to_nobody_is_dropped() {
        let f = fixture(true).await;
        let res = super::reveal_block(&f.state, &f.router, f.b.clone(), false).await.unwrap();
        assert_eq!(res.revealed, None);
        let ev: BlockRevealEvent = serde_json::from_value(f.reveals.lock().unwrap()[0].clone()).unwrap();
        assert_eq!(ev.request_id, None);
        assert!(!f.router.reveal_acked("nobody-asked", router::RevealAck { ok: true, reason: None }));
    }

    #[tokio::test]
    async fn unknown_block_is_not_found_and_publishes_nothing() {
        let f = fixture(true).await;
        let res = super::reveal_block(&f.state, &f.router, "no-such-block".into(), false).await.unwrap();
        assert!(!res.found);
        assert_eq!(res.window_id, None);
        assert!(f.reveals.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn workspace_open_in_no_window_is_not_found_and_changes_nothing() {
        let f = fixture(false).await;
        let res = super::reveal_block(&f.state, &f.router, f.b.clone(), false).await.unwrap();
        assert!(!res.found);
        assert!(f.reveals.lock().unwrap().is_empty());
        let tree = f.state.srv_state.lock().await.tabs[&f.tab_id].rootnode.clone().unwrap();
        assert_eq!(tree.data.as_ref().unwrap().active_block_id, f.a, "stored tree untouched");
    }

    fn reveal_params(block_id: &str, open_if_closed: bool) -> super::BlockRevealParams {
        super::BlockRevealParams { block_id: block_id.to_string(), await_ack: None, open_if_closed: Some(open_if_closed) }
    }

    /// The pane Masty sat in: its workspace is open in no window, and the caller asked to open one.
    #[tokio::test]
    async fn a_pane_in_a_workspace_no_window_shows_names_the_workspace_and_is_parked_for_a_new_window() {
        let f = fixture(false).await;
        let ws_id = f.workspace_id.clone();
        let res = super::block_reveal(&f.state, &f.router, reveal_params(&f.b, true)).await.unwrap();
        assert!(!res.found);
        assert_eq!(res.workspace_id.as_deref(), Some(ws_id.as_str()));
        assert!(f.reveals.lock().unwrap().is_empty(), "no open window is told");

        // Another workspace's window can't take it; the one opened on this workspace does, once.
        assert!(f.router.take_pending_activation(Some("some-other-workspace")).is_none());
        let taken = f.router.take_pending_activation(Some(&ws_id)).expect("parked for the workspace's window");
        assert_eq!((taken.block_id.as_str(), taken.tab_id.as_str()), (f.b.as_str(), f.tab_id.as_str()));
        assert!(f.router.take_pending_activation(Some(&ws_id)).is_none(), "taken once");
    }

    /// Two panes in two closed workspaces, asked for before either window has loaded: neither is lost.
    #[tokio::test]
    async fn reveals_for_two_closed_workspaces_are_both_kept() {
        let f = fixture(false).await;
        let other = f.router.park_activation_for_closed_workspace(&f.a).expect("workspace of a");
        assert_eq!(other, f.workspace_id, "the fixture's panes share one workspace");
        // A second parked request for a different workspace sits beside it.
        f.router.park_activation(router::PendingActivation {
            block_id: "elsewhere".into(),
            tab_id: "t2".into(),
            workspace_id: Some("ws-2".into()),
            at_ms: agentmux_common::time::now_ms(),
        });
        assert_eq!(f.router.take_pending_activation(Some("ws-2")).unwrap().block_id, "elsewhere");
        assert_eq!(f.router.take_pending_activation(Some(&f.workspace_id)).unwrap().block_id, f.a);
        // A newer request for the same workspace replaces the older one.
        f.router.park_activation_for_closed_workspace(&f.a);
        f.router.park_activation_for_closed_workspace(&f.b);
        assert_eq!(f.router.take_pending_activation(Some(&f.workspace_id)).unwrap().block_id, f.b);
        assert!(f.router.take_pending_activation(None).is_none());
    }

    #[tokio::test]
    async fn nothing_is_parked_unless_the_caller_asked_to_open_the_workspace() {
        let f = fixture(false).await;
        let res = super::block_reveal(&f.state, &f.router, reveal_params(&f.b, false)).await.unwrap();
        assert!(!res.found);
        assert_eq!(res.workspace_id, None);
        assert!(f.router.take_pending_activation(None).is_none());
    }

    #[tokio::test]
    async fn a_pane_shown_in_an_open_window_names_no_workspace_and_parks_nothing() {
        let f = fixture(true).await;
        let res = super::block_reveal(&f.state, &f.router, reveal_params(&f.b, true)).await.unwrap();
        assert!(res.found);
        assert_eq!(res.workspace_id, None);
        assert!(f.router.take_pending_activation(None).is_none());
    }

    #[tokio::test]
    async fn a_block_that_is_gone_names_no_workspace() {
        let f = fixture(true).await;
        let res = super::block_reveal(&f.state, &f.router, reveal_params("no-such-block", true)).await.unwrap();
        assert_eq!((res.found, res.workspace_id), (false, None));
    }

    #[tokio::test]
    async fn empty_block_id_is_an_error() {
        let f = fixture(true).await;
        assert!(super::reveal_block(&f.state, &f.router, String::new(), false).await.is_err());
    }
}

#[cfg(test)]
mod live_tests {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::{ClientRequestBuilder, Message};

    async fn next_event<S>(rx: &mut S, want: &str) -> serde_json::Value
    where
        S: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
    {
        loop {
            let msg = tokio::time::timeout(std::time::Duration::from_secs(5), rx.next())
                .await
                .unwrap_or_else(|_| panic!("timed out waiting for {want}"))
                .unwrap()
                .unwrap();
            let Ok(text) = msg.to_text() else { continue };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else { continue };
            if v["data"]["command"] == "eventrecv" && v["data"]["data"]["event"] == want {
                return v["data"]["data"]["data"].clone();
            }
        }
    }

    /// The launcher presenter's exact wire shape, against the REAL srv router:
    /// `X-AuthKey` header auth on /ws, `eventsub`, then a Router-published
    /// `notification` (via notify.test) and its `notification:retract` after
    /// a dismiss ack.
    #[tokio::test]
    async fn header_authed_client_receives_router_events_over_ws() {
        let state = crate::server::tests::test_state();
        // test_state() leaves the broker without its fan-out client; wire it
        // exactly as bootstrap/background.rs does so published events reach
        // /ws clients.
        state
            .broker
            .set_client(Box::new(crate::backend::eventbus::EventBusBridge::new(state.event_bus.clone())));
        let auth = state.auth_key.clone();
        let app = crate::server::build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>())
                .await
                .unwrap();
        });

        let uri: tokio_tungstenite::tungstenite::http::Uri = format!("ws://{addr}/ws").parse().unwrap();
        let req = ClientRequestBuilder::new(uri).with_header("X-AuthKey", auth);
        let (ws, _) = tokio_tungstenite::connect_async(req).await.expect("header auth accepted on /ws");
        let (mut tx, mut rx) = ws.split();

        let send = |cmd: &str, reqid: &str, data: serde_json::Value| {
            serde_json::json!({"wscommand":"rpc","message":{"command":cmd,"reqid":reqid,"data":data}}).to_string()
        };
        for (i, ev) in ["notification", "notification:retract"].iter().enumerate() {
            tx.send(Message::Text(send("eventsub", &format!("s{i}"), serde_json::json!({"event":ev,"scopes":[],"allscopes":true})).into()))
                .await
                .unwrap();
        }
        tx.send(Message::Text(send("notify.test", "t1", serde_json::json!({})).into())).await.unwrap();

        let n = next_event(&mut rx, "notification").await;
        assert_eq!(n["kind"], "test");
        assert_eq!(n["title"], "AgentMux notifications are working");
        let id = n["id"].as_str().unwrap().to_string();
        let tag = n["tag"].as_str().unwrap().to_string();

        tx.send(Message::Text(send("notify.ack", "a1", serde_json::json!({"id": id, "clicked": false})).into()))
            .await
            .unwrap();
        let r = next_event(&mut rx, "notification:retract").await;
        assert_eq!(r["tag"], tag);
    }

    /// Rich-content spec §3.3 A/B: a click on a pane's toast resolves the
    /// pane's tab and open window server-side, names that window in
    /// `notification:activate`, and tells the launcher which window to raise.
    #[tokio::test]
    async fn clicking_a_pane_toast_names_its_open_window_and_tab() {
        use crate::backend::obj::{Block, Window};
        let state = crate::server::tests::test_state();
        state
            .broker
            .set_client(Box::new(crate::backend::eventbus::EventBusBridge::new(state.event_bus.clone())));
        let (broker, store) = (state.broker.clone(), state.mstore.clone());
        crate::backend::wcore::ensure_initial_data(&store).unwrap();
        let block = store.get_all::<Block>().unwrap().into_iter().next().expect("seeded block");
        let window = store.get_all::<Window>().unwrap().into_iter().next().expect("seeded window");
        let auth = state.auth_key.clone();
        let app = crate::server::build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>())
                .await
                .unwrap();
        });
        let uri: tokio_tungstenite::tungstenite::http::Uri = format!("ws://{addr}/ws").parse().unwrap();
        let (ws, _) = tokio_tungstenite::connect_async(ClientRequestBuilder::new(uri).with_header("X-AuthKey", auth))
            .await
            .unwrap();
        let (mut tx, mut rx) = ws.split();
        let send = |cmd: &str, reqid: &str, data: serde_json::Value| {
            serde_json::json!({"wscommand":"rpc","message":{"command":cmd,"reqid":reqid,"data":data}}).to_string()
        };
        for (i, ev) in ["notification", "notification:activate"].iter().enumerate() {
            tx.send(Message::Text(send("eventsub", &format!("s{i}"), serde_json::json!({"event":ev,"scopes":[],"allscopes":true})).into()))
                .await
                .unwrap();
        }
        // This connection is the seeded window, open but not focused.
        tx.send(Message::Text(send("notify.focus", "f1", serde_json::json!({"window_focused": false, "window_id": window.oid})).into()))
            .await
            .unwrap();
        let r = crate::backend::notify::router::get(&broker).expect("router created by the connection");
        let b = block.oid.clone();
        tokio::task::spawn_blocking(move || {
            r.emit_fixed(crate::backend::notify::policy::NotifyKind::MessageNeedsReview, &b, Some("x".into()))
        })
        .await
        .unwrap();
        let n = next_event(&mut rx, "notification").await;
        let id = n["id"].as_str().unwrap().to_string();

        tx.send(Message::Text(send("notify.ack", "a1", serde_json::json!({"id": id, "clicked": true})).into()))
            .await
            .unwrap();
        let (mut activate, mut response) = (None, None);
        while activate.is_none() || response.is_none() {
            let msg = tokio::time::timeout(std::time::Duration::from_secs(5), rx.next()).await.expect("ack answered").unwrap().unwrap();
            let Ok(v) = serde_json::from_str::<serde_json::Value>(msg.to_text().unwrap_or("")) else { continue };
            if v["data"]["resid"] == "a1" {
                response = Some(v["data"]["data"].clone());
            } else if v["data"]["command"] == "eventrecv" && v["data"]["data"]["event"] == "notification:activate" {
                activate = Some(v["data"]["data"]["data"].clone());
            }
        }
        let (a, resp) = (activate.unwrap(), response.unwrap());
        let tab_id = block.parentoref.strip_prefix("tab:").unwrap();
        assert_eq!(a["block_id"], block.oid.as_str());
        assert_eq!(a["tab_id"], tab_id);
        assert_eq!(a["window_id"], window.oid.as_str());
        assert_eq!(a["workspace_id"], window.workspaceid.as_str());
        assert_eq!(resp["window_id"], window.oid.as_str(), "the launcher raises that window: {resp}");
        assert_eq!(resp["known"], true);
        assert_eq!(resp["has_window"], true);
    }

    /// The Keep running button on a pending shutdown's toast, over the real wire
    /// (spec §3.8, §3.9): the toast names what will happen, carries a countdown
    /// and one button, and never the asker's reason; pressing the button runs
    /// the same `keep` as the pane banner, retracts the toast, and a second
    /// press finds nothing to keep.
    #[tokio::test]
    async fn keep_running_on_the_toast_cancels_the_shutdown_over_ws() {
        use crate::backend::obj::Block;
        let state = crate::server::tests::test_state();
        state
            .broker
            .set_client(Box::new(crate::backend::eventbus::EventBusBridge::new(state.event_bus.clone())));
        crate::backend::wcore::ensure_initial_data(&state.mstore).unwrap();
        let block = state.mstore.get_all::<Block>().unwrap().into_iter().next().expect("seeded block");
        let (broker, auth) = (state.broker.clone(), state.auth_key.clone());
        let st = state.clone();
        let app = crate::server::build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>())
                .await
                .unwrap();
        });
        let uri: tokio_tungstenite::tungstenite::http::Uri = format!("ws://{addr}/ws").parse().unwrap();
        let (ws, _) = tokio_tungstenite::connect_async(ClientRequestBuilder::new(uri).with_header("X-AuthKey", auth))
            .await
            .unwrap();
        let (mut tx, mut rx) = ws.split();
        let send = |cmd: &str, reqid: &str, data: serde_json::Value| {
            serde_json::json!({"wscommand":"rpc","message":{"command":cmd,"reqid":reqid,"data":data}}).to_string()
        };
        for (i, ev) in ["notification", "notification:retract"].iter().enumerate() {
            tx.send(Message::Text(send("eventsub", &format!("s{i}"), serde_json::json!({"event":ev,"scopes":[],"allscopes":true})).into()))
                .await
                .unwrap();
        }
        // A round trip, so the subscriptions above are in place before anything is published.
        tx.send(Message::Text(send("notify.focus", "f1", serde_json::json!({"window_focused": false})).into()))
            .await
            .unwrap();
        loop {
            let msg = tokio::time::timeout(std::time::Duration::from_secs(5), rx.next()).await.expect("focus answered").unwrap().unwrap();
            let Ok(v) = serde_json::from_str::<serde_json::Value>(msg.to_text().unwrap_or("")) else { continue };
            if v["data"]["resid"] == "f1" {
                break;
            }
        }
        assert!(crate::backend::notify::router::get(&broker).is_some(), "router created by the connection");

        let v = crate::sagas::pending_shutdown::request(
            &st,
            &block.oid,
            "AgentY",
            "FleetBulkStop",
            "tidying up, the token is abc123",
            crate::sagas::pending_shutdown::Action::CloseTab { detail: "test".into() },
        );
        let n = next_event(&mut rx, "notification").await;
        assert_eq!(n["kind"], "shutdown_pending");
        assert_eq!(n["title"], "Closing agent pane in 30 s");
        assert_eq!(n["body"], "AgentY asked to close it. It stays in My Agents, with its conversation.");
        assert_eq!(n["actions"], serde_json::json!([{ "id": "keep", "label": "Keep open" }, { "id": "now", "label": "Close now" }]), "no session runs here");
        assert_eq!(n["countdown"]["title_template"], "Closing agent pane in {n} s");
        let left = n["countdown"]["remaining_ms"].as_i64().unwrap();
        assert!((28_000..=30_000).contains(&left), "{left}");
        assert!(!n.to_string().contains("abc123") && !n.to_string().contains("tidying"), "the reason is not in the toast: {n}");
        let (id, tag) = (n["id"].as_str().unwrap().to_string(), n["tag"].as_str().unwrap().to_string());

        tx.send(Message::Text(send("notify.ack", "a1", serde_json::json!({"id": id, "clicked": false, "action": "keep"})).into()))
            .await
            .unwrap();
        // The retract can arrive before or after the answer: keeping it retracts the
        // toast (the shutdown is over), and so does the ack.
        let (mut answer, mut retracted) = (None, None);
        while answer.is_none() || retracted.is_none() {
            let msg = tokio::time::timeout(std::time::Duration::from_secs(5), rx.next()).await.expect("ack answered and toast retracted").unwrap().unwrap();
            let Ok(v) = serde_json::from_str::<serde_json::Value>(msg.to_text().unwrap_or("")) else { continue };
            if v["data"]["resid"] == "a1" {
                answer = Some(v["data"]["data"].clone());
            } else if v["data"]["command"] == "eventrecv" && v["data"]["data"]["event"] == "notification:retract" {
                retracted = Some(v["data"]["data"]["data"].clone());
            }
        }
        assert_eq!(answer.unwrap()["kept"], "kept_by_user");
        assert_eq!(crate::sagas::pending_shutdown::status(&v.request_id).unwrap().status, "kept_by_user");
        assert_eq!(retracted.unwrap()["tag"], tag, "the toast goes");

        // A second press, or a press on a toast whose window ended: nothing to keep.
        tx.send(Message::Text(send("notify.ack", "a2", serde_json::json!({"id": id, "clicked": false, "action": "keep"})).into()))
            .await
            .unwrap();
        let mut again = None;
        while again.is_none() {
            let msg = tokio::time::timeout(std::time::Duration::from_secs(5), rx.next()).await.expect("ack answered").unwrap().unwrap();
            let Ok(v) = serde_json::from_str::<serde_json::Value>(msg.to_text().unwrap_or("")) else { continue };
            if v["data"]["resid"] == "a2" {
                again = Some(v["data"]["data"].clone());
            }
        }
        assert!(again.unwrap().get("kept").is_none());
    }

    /// A toast's button is bound to the request it was raised for (#5397): once
    /// that request has ended, pressing it cannot cancel a newer one for the
    /// same block.
    #[tokio::test]
    async fn a_stale_toast_button_does_not_cancel_a_newer_shutdown_of_the_same_block() {
        use crate::backend::obj::Block;
        let state = crate::server::tests::test_state();
        state
            .broker
            .set_client(Box::new(crate::backend::eventbus::EventBusBridge::new(state.event_bus.clone())));
        crate::backend::wcore::ensure_initial_data(&state.mstore).unwrap();
        let block = state.mstore.get_all::<Block>().unwrap().into_iter().next().expect("seeded block");
        let (broker, auth) = (state.broker.clone(), state.auth_key.clone());
        let st = state.clone();
        let app = crate::server::build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>())
                .await
                .unwrap();
        });
        let uri: tokio_tungstenite::tungstenite::http::Uri = format!("ws://{addr}/ws").parse().unwrap();
        let (ws, _) = tokio_tungstenite::connect_async(ClientRequestBuilder::new(uri).with_header("X-AuthKey", auth))
            .await
            .unwrap();
        let (mut tx, mut rx) = ws.split();
        let send = |cmd: &str, reqid: &str, data: serde_json::Value| {
            serde_json::json!({"wscommand":"rpc","message":{"command":cmd,"reqid":reqid,"data":data}}).to_string()
        };
        tx.send(Message::Text(send("eventsub", "s0", serde_json::json!({"event":"notification","scopes":[],"allscopes":true})).into()))
            .await
            .unwrap();
        tx.send(Message::Text(send("notify.focus", "f1", serde_json::json!({"window_focused": false})).into()))
            .await
            .unwrap();
        loop {
            let msg = tokio::time::timeout(std::time::Duration::from_secs(5), rx.next()).await.expect("focus answered").unwrap().unwrap();
            let Ok(v) = serde_json::from_str::<serde_json::Value>(msg.to_text().unwrap_or("")) else { continue };
            if v["data"]["resid"] == "f1" {
                break;
            }
        }
        assert!(crate::backend::notify::router::get(&broker).is_some(), "router created by the connection");

        // Request A raises a toast; the user keeps A from the pane banner.
        let close = || crate::sagas::pending_shutdown::Action::CloseTab { detail: "test".into() };
        let a = crate::sagas::pending_shutdown::request(&st, &block.oid, "AgentY", "FleetBulkStop", "", close());
        let toast_a = next_event(&mut rx, "notification").await["id"].as_str().unwrap().to_string();
        assert_eq!(crate::sagas::pending_shutdown::keep(&st, &block.oid, &a.request_id), "kept_by_user");

        // Request B for the same block, before A's toast is taken down.
        let b = crate::sagas::pending_shutdown::request(&st, &block.oid, "AgentY", "FleetBulkStop", "", close());
        assert_ne!(a.request_id, b.request_id);

        // A's Keep running button, pressed late.
        tx.send(Message::Text(send("notify.ack", "a1", serde_json::json!({"id": toast_a, "clicked": false, "action": "keep"})).into()))
            .await
            .unwrap();
        let mut answer = None;
        while answer.is_none() {
            let msg = tokio::time::timeout(std::time::Duration::from_secs(5), rx.next()).await.expect("ack answered").unwrap().unwrap();
            let Ok(v) = serde_json::from_str::<serde_json::Value>(msg.to_text().unwrap_or("")) else { continue };
            if v["data"]["resid"] == "a1" {
                answer = Some(v["data"]["data"].clone());
            }
        }
        let kept = answer.unwrap().get("kept").and_then(|k| k.as_str().map(str::to_string));
        assert_ne!(kept.as_deref(), Some("kept_by_user"), "the stale button cancelled nothing");
        assert_eq!(crate::sagas::pending_shutdown::status(&b.request_id).unwrap().status, "pending", "B still counts down");
        crate::sagas::pending_shutdown::keep(&st, &block.oid, &b.request_id);
    }

    /// A pending stop taken over by a close (the migration's stop, then an
    /// agent's `Stop agents`): the notification is replaced to say so, on the
    /// same request and deadline (#5397).
    #[tokio::test]
    async fn the_toast_follows_a_stop_that_is_upgraded_to_a_close() {
        use crate::backend::obj::Block;
        let state = crate::server::tests::test_state();
        state
            .broker
            .set_client(Box::new(crate::backend::eventbus::EventBusBridge::new(state.event_bus.clone())));
        crate::backend::wcore::ensure_initial_data(&state.mstore).unwrap();
        let block = state.mstore.get_all::<Block>().unwrap().into_iter().next().expect("seeded block");
        let (broker, auth) = (state.broker.clone(), state.auth_key.clone());
        let st = state.clone();
        let app = crate::server::build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>())
                .await
                .unwrap();
        });
        let uri: tokio_tungstenite::tungstenite::http::Uri = format!("ws://{addr}/ws").parse().unwrap();
        let (ws, _) = tokio_tungstenite::connect_async(ClientRequestBuilder::new(uri).with_header("X-AuthKey", auth))
            .await
            .unwrap();
        let (mut tx, mut rx) = ws.split();
        let send = |cmd: &str, reqid: &str, data: serde_json::Value| {
            serde_json::json!({"wscommand":"rpc","message":{"command":cmd,"reqid":reqid,"data":data}}).to_string()
        };
        tx.send(Message::Text(send("eventsub", "s0", serde_json::json!({"event":"notification","scopes":[],"allscopes":true})).into()))
            .await
            .unwrap();
        tx.send(Message::Text(send("notify.focus", "f1", serde_json::json!({"window_focused": false})).into()))
            .await
            .unwrap();
        loop {
            let msg = tokio::time::timeout(std::time::Duration::from_secs(5), rx.next()).await.expect("focus answered").unwrap().unwrap();
            let Ok(v) = serde_json::from_str::<serde_json::Value>(msg.to_text().unwrap_or("")) else { continue };
            if v["data"]["resid"] == "f1" {
                break;
            }
        }
        assert!(crate::backend::notify::router::get(&broker).is_some(), "router created by the connection");

        let stop = crate::sagas::pending_shutdown::request(
            &st,
            &block.oid,
            "Settings",
            "FleetBulkStop",
            "",
            crate::sagas::pending_shutdown::Action::Stop { signal: None, stop_background: None },
        );
        let first = next_event(&mut rx, "notification").await;
        assert_eq!(first["title"], "Stopping agent pane in 30 s");

        let close = crate::sagas::pending_shutdown::request(
            &st,
            &block.oid,
            "AgentY",
            "FleetBulkStop",
            "",
            crate::sagas::pending_shutdown::Action::CloseTab { detail: "test".into() },
        );
        assert_eq!(close.request_id, stop.request_id, "the same request and deadline");
        let second = next_event(&mut rx, "notification").await;
        assert!(second["title"].as_str().unwrap().starts_with("Closing agent pane in "), "{second}");
        assert!(second["body"].as_str().unwrap().contains("asked to close it"), "{second}");
        assert_eq!(second["tag"], first["tag"], "replaces the toast in place");
        assert!(second["countdown"]["remaining_ms"].as_i64().unwrap() <= first["countdown"]["remaining_ms"].as_i64().unwrap(), "the deadline did not restart");
        crate::sagas::pending_shutdown::keep(&st, &block.oid, &stop.request_id);
    }

    /// The close countdown names what is closing, by kind and title, and who asked by
    /// display name: a browser pane is not "An agent" (#5847). Over the real wire, for
    /// a titled browser pane, an editor, an untitled browser pane and an agent.
    #[tokio::test]
    async fn the_close_toast_names_the_pane_and_the_asker() {
        use crate::backend::obj::{Block, MetaMapType};
        use crate::sagas::pending_shutdown::{keep, request, Action};
        let state = crate::server::tests::test_state();
        state
            .broker
            .set_client(Box::new(crate::backend::eventbus::EventBusBridge::new(state.event_bus.clone())));
        crate::backend::wcore::ensure_initial_data(&state.mstore).unwrap();
        let add = |id: &str, pairs: &[(&str, &str)]| {
            let meta: MetaMapType = pairs.iter().map(|(k, v)| (k.to_string(), serde_json::json!(v))).collect();
            let mut block = Block { oid: id.to_string(), parentoref: String::new(), version: 1, runtimeopts: None, stickers: None, meta, subblockids: None };
            state.mstore.insert(&mut block).unwrap();
        };
        add("toast-browser", &[("view", "browser"), ("url", "https://portal.azure.com/x"), ("frame:title", "Azure: subscriptions")]);
        add("toast-editor", &[("view", "editor"), ("file", "C:\\work\\private\\notes.md")]);
        add("toast-bare-browser", &[("view", "browser"), ("url", "https://example.com:8443/a?token=x")]);
        add("toast-agent", &[("view", "agent"), ("agentName", "Lark"), ("agentId", "lark")]);
        add("toast-asker", &[("view", "agent"), ("agentName", "QTest"), ("agentId", "qtest")]);
        state.reactive_handler.register_agent("qtest", "toast-asker", None).unwrap();
        let (broker, auth) = (state.broker.clone(), state.auth_key.clone());
        let st = state.clone();
        let app = crate::server::build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>())
                .await
                .unwrap();
        });
        let uri: tokio_tungstenite::tungstenite::http::Uri = format!("ws://{addr}/ws").parse().unwrap();
        let (ws, _) = tokio_tungstenite::connect_async(ClientRequestBuilder::new(uri).with_header("X-AuthKey", auth))
            .await
            .unwrap();
        let (mut tx, mut rx) = ws.split();
        let send = |cmd: &str, reqid: &str, data: serde_json::Value| {
            serde_json::json!({"wscommand":"rpc","message":{"command":cmd,"reqid":reqid,"data":data}}).to_string()
        };
        tx.send(Message::Text(send("eventsub", "s0", serde_json::json!({"event":"notification","scopes":[],"allscopes":true})).into()))
            .await
            .unwrap();
        tx.send(Message::Text(send("notify.focus", "f1", serde_json::json!({"window_focused": false})).into()))
            .await
            .unwrap();
        loop {
            let msg = tokio::time::timeout(std::time::Duration::from_secs(5), rx.next()).await.expect("focus answered").unwrap().unwrap();
            let Ok(v) = serde_json::from_str::<serde_json::Value>(msg.to_text().unwrap_or("")) else { continue };
            if v["data"]["resid"] == "f1" {
                break;
            }
        }
        assert!(crate::backend::notify::router::get(&broker).is_some(), "router created by the connection");

        let close_pane = |id: &str| Action::ClosePane { block_ids: vec![id.to_string()] };
        let cases: [(&str, Action, &str, &str, &str); 4] = [
            ("toast-browser", close_pane("toast-browser"), "Closing browser pane: Azure: subscriptions in 30 s", "qtest", "QTest asked to close it."),
            ("toast-editor", close_pane("toast-editor"), "Closing editor: notes.md in 30 s", "qtest", "QTest asked to close it."),
            ("toast-bare-browser", close_pane("toast-bare-browser"), "Closing browser pane: example.com in 30 s", "Settings", "Settings asked to close it."),
            (
                "toast-agent",
                Action::CloseTab { detail: "test".into() },
                "Closing Lark in 30 s",
                "qtest",
                "QTest asked to close it. It stays in My Agents, with its conversation.",
            ),
        ];
        for (block, action, title, by, body) in cases {
            let v = request(&st, block, by, "ClosePane", "", action);
            let n = next_event(&mut rx, "notification").await;
            assert_eq!(n["title"], title, "{n}");
            assert_eq!(n["body"], body, "{n}");
            assert!(!n["title"].as_str().unwrap().contains("An agent"), "{n}");
            assert_eq!(v.by, by.replace("qtest", "QTest"), "the banner and status name the asker the same way");
            keep(&st, block, &v.request_id);
        }
    }
}

#[cfg(test)]
mod toast_press_tests {
    use super::*;
    use crate::backend::notify::policy::NotifyKind;
    use crate::backend::sensitive_requests as requests;
    use crate::sagas::sensitive_window as window;
    use crate::server::tests::test_state;
    use crate::server::AppState;
    use agentmux_common::time::now_ms;

    /// A sensitive operation's countdown, approved and running: its id and its toast group.
    fn countdown(state: &AppState) -> (String, String) {
        let facts: std::collections::BTreeMap<String, String> =
            [("template".to_string(), format!("t-{}", uuid::Uuid::new_v4().simple())), ("publisher".to_string(), "p".to_string())].into_iter().collect();
        let id = requests::registry().request(&format!("u-{}", uuid::Uuid::new_v4().simple()), "asker", "job_template_approve", &facts, "", now_ms()).unwrap().id;
        requests::registry().approve(&id, "boss", now_ms()).unwrap();
        window::open(state, &id, std::time::Duration::from_secs(60)).unwrap();
        let group = format!("{}{id}", window::TOAST_GROUP_PREFIX);
        (id, group)
    }

    fn proven_state() -> AppState {
        let mut state = test_state();
        state.host_reg_secret = Some("launcher-secret".into());
        state
    }

    #[tokio::test]
    async fn a_press_on_a_sensitive_toast_decides_nothing_without_the_launchers_proof() {
        let state = proven_state();
        let (id, group) = countdown(&state);
        // An ack that says "keep" or "now" on this toast is not the person's, whoever sends it: no
        // proof, or the instance key (every agent has it) in its place, decides nothing.
        for action in ["keep", "now"] {
            assert_eq!(press_for(&state, NotifyKind::ShutdownPending, &group, &id, action, None).as_deref(), Some("refused"), "{action}");
            assert_eq!(press_for(&state, NotifyKind::ShutdownPending, &group, &id, action, Some("not-the-secret")).as_deref(), Some("refused"), "{action}");
        }
        assert_eq!(window::status(&id).unwrap().status, "pending", "the countdown goes on");
        // A server with no secret configured refuses everything, even an empty proof.
        let mut open = test_state();
        open.host_reg_secret = None;
        assert_eq!(press_for(&open, NotifyKind::ShutdownPending, &group, &id, "now", Some("")).as_deref(), Some("refused"));
        assert_eq!(window::veto(&state, &id), "vetoed");
    }

    #[tokio::test]
    async fn the_launchers_proof_lets_a_sensitive_toast_veto_or_approve_now() {
        let state = proven_state();
        let (veto_id, veto_group) = countdown(&state);
        assert_eq!(press_for(&state, NotifyKind::ShutdownPending, &veto_group, &veto_id, "keep", Some("launcher-secret")).as_deref(), Some("vetoed"));
        assert_eq!(window::status(&veto_id).unwrap().status, "vetoed");

        let (now_id, now_group) = countdown(&state);
        assert_eq!(press_for(&state, NotifyKind::ShutdownPending, &now_group, &now_id, "now", Some("launcher-secret")).as_deref(), Some("approved_now"));
        let _ = window::veto(&state, &now_id);
    }

    /// Keep running on an agent's close needs no proof (it only leaves things as they are); Close now does.
    #[tokio::test]
    async fn keep_needs_no_proof_on_an_agent_close_and_close_now_needs_it() {
        use crate::sagas::pending_shutdown as shutdown;
        let state = proven_state();
        let block = format!("blk-{}", uuid::Uuid::new_v4().simple());
        let a = shutdown::request(&state, &block, "Korp", "FleetBulkStop", "", shutdown::Action::CloseTab { detail: String::new() });
        assert_eq!(press_for(&state, NotifyKind::ShutdownPending, &block, &a.request_id, "now", None).as_deref(), Some("refused"));
        assert_eq!(shutdown::status(&a.request_id).unwrap().status, "pending");
        assert_eq!(press_for(&state, NotifyKind::ShutdownPending, &block, &a.request_id, "keep", None).as_deref(), Some("kept_by_user"));

        let block = format!("blk-{}", uuid::Uuid::new_v4().simple());
        let b = shutdown::request(&state, &block, "Korp", "FleetBulkStop", "", shutdown::Action::CloseTab { detail: String::new() });
        assert_eq!(press_for(&state, NotifyKind::ShutdownPending, &block, &b.request_id, "now", Some("launcher-secret")).as_deref(), Some("closed_now"));
        assert_eq!(press_for(&state, NotifyKind::ShutdownPending, &block, &b.request_id, "now", Some("launcher-secret")).as_deref(), Some("too_late"), "once");
    }
}

#[cfg(test)]
mod handler_tests {
    use super::*;
    use crate::server::tests::test_state;

    fn emit(block_id: &str, event: NotifyPaneEvent) -> NotifyEmitParams {
        NotifyEmitParams { block_id: block_id.into(), event, question: None, question_count: None }
    }

    #[tokio::test]
    async fn an_emit_without_a_block_is_refused_and_one_with_a_block_is_taken() {
        let state = test_state();
        let r = router_for(&state);
        let err = notify_emit(&r, emit("", NotifyPaneEvent::InputResolved)).err().unwrap();
        assert_eq!(err, "notify.emit: block_id required");
        assert!(notify_emit(&r, emit("emit-block", NotifyPaneEvent::InputResolved)).unwrap().ok);
        assert!(notify_emit(&r, emit("emit-block", NotifyPaneEvent::TurnStarted)).unwrap().ok, "an ignored event is still answered ok");
    }

    #[tokio::test]
    async fn closing_an_agent_early_is_the_windows_alone() {
        let state = test_state();
        let cmd = || CommandAgentShutdownNowData { blockid: "b".into(), request_id: "r".into() };
        let agent = RpcContext { agent_id: "some-agent".into(), ..Default::default() };
        assert!(shutdown_now(&state, &agent, cmd()).err().unwrap().starts_with("FORBIDDEN"));
        assert!(shutdown_now(&state, &RpcContext::default(), cmd()).err().unwrap().starts_with("FORBIDDEN"));
    }

    #[tokio::test]
    async fn a_reveal_answer_for_a_request_nobody_is_waiting_on_is_not_delivered() {
        let state = test_state();
        let r = router_for(&state);
        let answer = BlockRevealedParams { request_id: "no-such-request".into(), ok: true, reason: None };
        assert!(!block_revealed(&r, answer).unwrap().delivered);
    }

    #[tokio::test]
    async fn with_no_click_waiting_nothing_is_taken_for_activation() {
        let state = test_state();
        let r = router_for(&state);
        let taken = notify_take_activation(&r, NotifyTakeActivationParams { workspace_id: Some(String::new()) }).unwrap();
        assert!(taken.block_id.is_none() && taken.tab_id.is_none());
    }

    #[tokio::test]
    async fn an_ack_for_a_toast_nobody_knows_says_so() {
        let state = test_state();
        let r = router_for(&state);
        let ack = NotifyAckParams { id: "no-such-toast".into(), clicked: true, action: None, proof: None };
        let result = notify_ack(&state, &r, ack).await.unwrap();
        assert!(!result.known);
        assert!(result.kept.is_none());
    }
}

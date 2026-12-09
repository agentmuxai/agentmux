// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! SSH approvals: the user's consent for an agent to use an SSH host, and
//! ssh's own prompts for an agent's ssh (password, passphrase, new host key),
//! asked in a panel in the pane that asked (SPEC_REMOTE_TERMINALS_AND_DURABLE_SESSIONS_2026_10_02.md
//! §5.3, §8.2; SPEC_VAULT_AGENTS_FIND_CREDENTIALS_SAVE_WITHOUT_CARDS_TIDY_AND_IN_PANE_CARDS_2026_12_09.md §6).
//!
//! Not answered through srv's own services: every agent holds srv's auth key.
//! So srv asks the host over the host's own IPC server
//! (`POST /agentmux/approval/ask`, the host's IPC token, which no agent has)
//! and waits. The host keeps the question, tells the AgentMux windows, and the
//! pane draws it operator-only, so an agent's UI query, click and keys do not
//! reach it. The window's `ssh_approval_decide` (the same token) resolves the
//! waiting request, and the answer goes back to srv in the response to srv's
//! own call. Nothing an agent can call carries or forges it. A question that
//! names no pane has nowhere to be drawn, and opens an approval subwindow,
//! which the browser API never resolves a pane into.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

use crate::browser_api::types::ApiResponse;
use crate::state::AppState;

pub const ASK_ROUTE: &str = "/agentmux/approval/ask";
/// Tells the windows a pane has a question to draw, and that it is over.
const ASK_EVENT: &str = "ssh-approval-ask";
const CLEAR_EVENT: &str = "ssh-approval-clear";

/// The longest srv may have the user take; srv asks for less (two minutes).
const MAX_WAIT: Duration = Duration::from_secs(150);

/// What srv asks the user, from `POST /agentmux/approval/ask`.
#[derive(Debug, Deserialize)]
pub struct AskRequest {
    /// The pane that asked, where the question is drawn; empty when there is none.
    pub block_id: String,
    /// `consent` (allow an agent on a host), `secret` (a hidden answer),
    /// `yesno`, or `info` (a notice; nothing to answer).
    pub kind: String,
    pub title: String,
    /// Plain text, shown as is.
    pub message: String,
    /// A checkbox label (consent's "Always allow"); empty for none.
    #[serde(default)]
    pub checkbox: String,
    #[serde(default)]
    pub ok_label: String,
    #[serde(default)]
    pub cancel_label: String,
    /// The OK answer destroys something (Remove, End Session): the window
    /// draws it in the danger tone, not the attention fill.
    #[serde(default)]
    pub destructive: bool,
    #[serde(default)]
    pub timeout_ms: u64,
}

/// The user's answer, returned to srv. `answered` is false when the question
/// timed out, or its window was closed or could not be opened.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Answer {
    pub answered: bool,
    pub approve: bool,
    /// The typed answer, for `secret`: never logged.
    pub text: String,
    pub checkbox: bool,
}

struct Pending {
    tx: oneshot::Sender<Answer>,
    window_label: Option<String>,
    /// What a pane draws, for a question asked in a pane.
    panel: Option<serde_json::Value>,
}

/// Forgets the request and takes the question down when the wait ends, however
/// it ends: answered, timed out, or srv gone (its request dropped mid-wait), so
/// nothing is left asking for an answer nothing will read.
struct Cleanup {
    state: Arc<AppState>,
    approval_id: String,
    window_label: Option<String>,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        pending().lock().remove(&self.approval_id);
        match self.window_label.take() {
            Some(label) => {
                let _ = crate::commands::window::close_window_by_label(
                    &self.state,
                    &serde_json::json!({ "label": label }),
                );
            }
            None => crate::events::emit_event_to_top_level_windows(
                &self.state,
                CLEAR_EVENT,
                &serde_json::json!({ "approval_id": self.approval_id }),
            ),
        }
    }
}

fn pending() -> &'static Mutex<HashMap<String, Pending>> {
    static PENDING: OnceLock<Mutex<HashMap<String, Pending>>> = OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Register `POST /agentmux/approval/ask` on the host's IPC server.
pub fn register_routes(router: Router<Arc<AppState>>) -> Router<Arc<AppState>> {
    router.route(ASK_ROUTE, post(ask))
}

fn authorized(headers: &HeaderMap, expected: &str) -> bool {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|token| agentmux_common::secret_eq::secret_eq(token.as_bytes(), expected.as_bytes()))
        .unwrap_or(false)
}

/// What the question is drawn from (the approval window's `initialMeta`).
fn window_meta(approval_id: &str, req: &AskRequest, wait: Duration) -> serde_json::Value {
    serde_json::json!({
        "approval_id": approval_id,
        "kind": req.kind,
        "title": req.title,
        "message": req.message,
        "checkbox": req.checkbox,
        "ok_label": req.ok_label,
        "cancel_label": req.cancel_label,
        "destructive": req.destructive,
        "timeout_ms": wait.as_millis() as u64,
    })
}

/// [`window_meta`] with the pane that draws it.
fn panel_of(approval_id: &str, req: &AskRequest, wait: Duration) -> serde_json::Value {
    let mut panel = window_meta(approval_id, req, wait);
    panel["block_id"] = serde_json::json!(req.block_id);
    panel
}

/// The questions waiting in panes, for a window that loads while one is open (`ssh_approval_pending`).
pub fn pending_panels() -> serde_json::Value {
    serde_json::Value::Array(pending().lock().values().filter_map(|p| p.panel.clone()).collect())
}

async fn ask(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<AskRequest>,
) -> (StatusCode, Json<ApiResponse<Answer>>) {
    if !authorized(&headers, &state.ipc_token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(ApiResponse::err("unauthorized")),
        );
    }
    let wait = Duration::from_millis(req.timeout_ms.max(1_000)).min(MAX_WAIT);
    let approval_id = uuid::Uuid::new_v4().simple().to_string();
    let (tx, rx) = oneshot::channel();
    let _cleanup = if req.block_id.is_empty() {
        match open_window(&state, &approval_id, &req, wait, tx) {
            Some(label) => Cleanup {
                state: state.clone(),
                approval_id: approval_id.clone(),
                window_label: Some(label),
            },
            None => return (StatusCode::OK, Json(ApiResponse::ok(Answer::default()))),
        }
    } else {
        let panel = panel_of(&approval_id, &req, wait);
        pending().lock().insert(
            approval_id.clone(),
            Pending {
                tx,
                window_label: None,
                panel: Some(panel.clone()),
            },
        );
        crate::events::emit_event_to_top_level_windows(&state, ASK_EVENT, &panel);
        Cleanup {
            state: state.clone(),
            approval_id: approval_id.clone(),
            window_label: None,
        }
    };
    // Closed (cancel_for_window) or timed out: unanswered. Whatever happens,
    // `_cleanup` forgets the request and takes the question down, srv dropping
    // this request mid-wait included.
    let answer = match tokio::time::timeout(wait, rx).await {
        Ok(Ok(answer)) => answer,
        _ => Answer::default(),
    };
    tracing::info!(
        "[ssh-approval] {} answered={} approve={} checkbox={}",
        req.kind,
        answer.answered,
        answer.approve,
        answer.checkbox
    );
    (StatusCode::OK, Json(ApiResponse::ok(answer)))
}

/// Open the approval subwindow for a question that names no pane. `None` when
/// there is no window to open it over, or it could not be opened.
fn open_window(
    state: &Arc<AppState>,
    approval_id: &str,
    req: &AskRequest,
    wait: Duration,
    tx: oneshot::Sender<Answer>,
) -> Option<String> {
    let parent = parent_window(state)?;
    pending().lock().insert(
        approval_id.to_string(),
        Pending {
            tx,
            window_label: None,
            panel: None,
        },
    );
    let meta = window_meta(approval_id, req, wait).to_string();
    let opened = crate::commands::window::open_subwindow(
        state,
        parent,
        Some(crate::commands::window::SSH_APPROVAL_VIEW),
        Some(&meta),
    )
    .and_then(|v| {
        v.as_str()
            .map(str::to_string)
            .ok_or_else(|| "open_subwindow returned no label".to_string())
    });
    match opened {
        Ok(label) => {
            if let Some(p) = pending().lock().get_mut(approval_id) {
                p.window_label = Some(label.clone());
            }
            Some(label)
        }
        Err(e) => {
            tracing::warn!("[ssh-approval] could not open the approval window: {e}");
            pending().lock().remove(approval_id);
            None
        }
    }
}

/// A pre-created window waiting in a pool: hidden, so never a parent the user
/// would see.
fn is_pool_window(label: &str) -> bool {
    crate::browser_pane::window_label::classify(label).made_in_pool()
}

/// The main window; else any other full window the user can see. An approval
/// subwindow needs a full window as its parent, and one over a hidden pool
/// window is never seen.
fn parent_window(state: &Arc<AppState>) -> Option<String> {
    let full_windows: Vec<String> = state
        .window_meta
        .lock()
        .iter()
        .filter(|(label, m)| {
            m.kind == crate::state::WindowKind::FullInstance && !is_pool_window(label)
        })
        .map(|(label, _)| label.clone())
        .collect();
    pick_fallback(&full_windows)
}

fn pick_fallback(full_windows: &[String]) -> Option<String> {
    full_windows
        .iter()
        .find(|l| l.as_str() == "main")
        .or_else(|| full_windows.iter().min())
        .cloned()
}

/// The user decided (`ssh_approval_decide`, from the pane's panel or the
/// approval subwindow). `false` if nothing waits on `approval_id` any more.
pub fn decide(approval_id: &str, approve: bool, text: String, checkbox: bool) -> bool {
    match pending().lock().remove(approval_id) {
        Some(p) => {
            p.tx.send(Answer {
                answered: true,
                approve,
                text,
                checkbox,
            })
            .is_ok()
        }
        None => false,
    }
}

/// The approval subwindow `label` closed before the user answered: the
/// request is unanswered, at once, rather than when its wait runs out.
pub fn cancel_for_window(label: &str) {
    let mut map = pending().lock();
    let ids: Vec<String> = map
        .iter()
        .filter(|(_, p)| p.window_label.as_deref() == Some(label))
        .map(|(id, _)| id.clone())
        .collect();
    for id in ids {
        if let Some(p) = map.remove(&id) {
            let _ = p.tx.send(Answer::default());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_for(id: &str) -> oneshot::Receiver<Answer> {
        let (tx, rx) = oneshot::channel();
        pending().lock().insert(
            id.to_string(),
            Pending {
                tx,
                window_label: Some(format!("win-{id}")),
                panel: None,
            },
        );
        rx
    }

    #[test]
    fn only_a_waiting_approval_takes_an_answer_once() {
        let mut rx = wait_for("ssh-a1");
        assert!(decide("ssh-a1", true, "pw".into(), true));
        assert_eq!(
            rx.try_recv().unwrap(),
            Answer {
                answered: true,
                approve: true,
                text: "pw".into(),
                checkbox: true
            }
        );
        assert!(
            !decide("ssh-a1", true, String::new(), false),
            "answered once"
        );
        assert!(!decide("ssh-never", true, String::new(), false));
    }

    #[test]
    fn the_window_learns_when_an_answer_destroys_something() {
        let req: AskRequest = serde_json::from_value(serde_json::json!({
            "block_id": "b1", "kind": "consent", "title": "End a session on area54", "message": "",
            "ok_label": "End Session", "cancel_label": "Keep It", "destructive": true,
        }))
        .unwrap();
        let meta = window_meta("a1", &req, Duration::from_secs(120));
        assert_eq!(meta["destructive"], true);
        assert_eq!(meta["ok_label"], "End Session");
        // Older srv sends no flag: not destructive.
        let older: AskRequest =
            serde_json::from_value(serde_json::json!({ "block_id": "b1", "kind": "consent", "title": "t", "message": "" }))
                .unwrap();
        assert_eq!(window_meta("a2", &older, Duration::from_secs(120))["destructive"], false);
    }

    #[test]
    fn a_question_asked_in_a_pane_is_listed_until_it_is_answered() {
        let req: AskRequest = serde_json::from_value(serde_json::json!({
            "block_id": "b7", "kind": "secret", "title": "SSH: area54", "message": "Password:",
        }))
        .unwrap();
        let panel = panel_of("ssh-p1", &req, Duration::from_secs(120));
        assert_eq!(panel["block_id"], "b7");
        assert_eq!(panel["approval_id"], "ssh-p1");
        let (tx, mut rx) = oneshot::channel();
        pending().lock().insert("ssh-p1".into(), Pending { tx, window_label: None, panel: Some(panel) });
        let listed = || pending_panels().as_array().unwrap().iter().any(|p| p["approval_id"] == "ssh-p1");
        assert!(listed());
        assert!(decide("ssh-p1", true, "pw".into(), false));
        assert!(!listed());
        assert!(rx.try_recv().unwrap().answered);
    }

    #[test]
    fn a_hidden_pool_window_is_never_the_parent() {
        assert!(is_pool_window("floating-pool-f7b0"));
        assert!(is_pool_window("window-pool-1"));
        assert!(!is_pool_window("main") && !is_pool_window("window-731e"));
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(
            pick_fallback(&s(&["window-b", "main", "window-a"])).as_deref(),
            Some("main")
        );
        assert_eq!(
            pick_fallback(&s(&["window-b", "window-a"])).as_deref(),
            Some("window-a")
        );
        assert_eq!(pick_fallback(&[]), None);
    }

    #[test]
    fn closing_the_window_leaves_the_request_unanswered() {
        let mut rx = wait_for("ssh-a2");
        cancel_for_window("win-ssh-a2");
        assert_eq!(rx.try_recv().unwrap(), Answer::default());
        assert!(!decide("ssh-a2", true, String::new(), false));
    }
}

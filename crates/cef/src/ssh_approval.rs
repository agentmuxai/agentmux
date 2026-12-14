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
//! names no pane is drawn, the same way, as a card above the status bar of the
//! full windows. No window is opened for a question.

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
/// Tells the windows there is a question to draw, and that it is over.
const ASK_EVENT: &str = "ssh-approval-ask";
const CLEAR_EVENT: &str = "ssh-approval-clear";

/// The longest srv may have the user take; srv asks for less (two minutes).
const MAX_WAIT: Duration = Duration::from_secs(150);

/// What srv asks the user, from `POST /agentmux/approval/ask`.
#[derive(Debug, Deserialize)]
pub struct AskRequest {
    /// The pane that asked, where the question is drawn; empty when there is none
    /// (the card above the status bar).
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
    /// The OK answer destroys something (Remove, End Session): the panel
    /// draws it in the danger tone, not the attention fill.
    #[serde(default)]
    pub destructive: bool,
    #[serde(default)]
    pub timeout_ms: u64,
}

/// The user's answer, returned to srv. `answered` is false when the question
/// timed out, or there was no window to draw it in.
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
    /// What the windows draw.
    panel: serde_json::Value,
}

/// Forgets the request and takes the question down when the wait ends, however
/// it ends: answered, timed out, or srv gone (its request dropped mid-wait), so
/// nothing is left asking for an answer nothing will read.
struct Cleanup {
    state: Arc<AppState>,
    approval_id: String,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        pending().lock().remove(&self.approval_id);
        crate::events::emit_event_to_top_level_windows(
            &self.state,
            CLEAR_EVENT,
            &serde_json::json!({ "approval_id": self.approval_id }),
        );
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

/// What the question is drawn from.
fn panel_of(approval_id: &str, req: &AskRequest, wait: Duration) -> serde_json::Value {
    serde_json::json!({
        "approval_id": approval_id,
        "block_id": req.block_id,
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

/// The waiting questions, for a window that loads while one is open (`ssh_approval_pending`).
pub fn pending_panels() -> serde_json::Value {
    serde_json::Value::Array(pending().lock().values().map(|p| p.panel.clone()).collect())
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
    // A question with no pane to show it needs a full window the user can see;
    // with none, it is unanswered at once.
    if req.block_id.is_empty() && !has_full_window(&state) {
        return (StatusCode::OK, Json(ApiResponse::ok(Answer::default())));
    }
    let wait = Duration::from_millis(req.timeout_ms.max(1_000)).min(MAX_WAIT);
    let approval_id = uuid::Uuid::new_v4().simple().to_string();
    let (tx, rx) = oneshot::channel();
    let panel = panel_of(&approval_id, &req, wait);
    pending().lock().insert(
        approval_id.clone(),
        Pending {
            tx,
            panel: panel.clone(),
        },
    );
    crate::events::emit_event_to_top_level_windows(&state, ASK_EVENT, &panel);
    let _cleanup = Cleanup {
        state: state.clone(),
        approval_id: approval_id.clone(),
    };
    // Timed out: unanswered. Whatever happens,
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

/// A pre-created window waiting in a pool: hidden, so the user sees nothing
/// drawn in it.
fn is_pool_window(label: &str) -> bool {
    crate::browser_pane::window_label::classify(label).made_in_pool()
}

/// Whether any full window the user can see is open: the card is drawn there.
fn has_full_window(state: &Arc<AppState>) -> bool {
    state.window_meta.lock().iter().any(|(label, m)| {
        m.kind == crate::state::WindowKind::FullInstance && !is_pool_window(label)
    })
}

/// The user decided (`ssh_approval_decide`, from a panel). `false` if nothing
/// waits on `approval_id` any more.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_for(id: &str) -> oneshot::Receiver<Answer> {
        let (tx, rx) = oneshot::channel();
        let panel = serde_json::json!({ "approval_id": id });
        pending().lock().insert(id.to_string(), Pending { tx, panel });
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
    fn the_panel_learns_when_an_answer_destroys_something() {
        let req: AskRequest = serde_json::from_value(serde_json::json!({
            "block_id": "b1", "kind": "consent", "title": "End a session on area54", "message": "",
            "ok_label": "End Session", "cancel_label": "Keep It", "destructive": true,
        }))
        .unwrap();
        let meta = panel_of("a1", &req, Duration::from_secs(120));
        assert_eq!(meta["destructive"], true);
        assert_eq!(meta["ok_label"], "End Session");
        // Older srv sends no flag: not destructive.
        let older: AskRequest =
            serde_json::from_value(serde_json::json!({ "block_id": "b1", "kind": "consent", "title": "t", "message": "" }))
                .unwrap();
        assert_eq!(panel_of("a2", &older, Duration::from_secs(120))["destructive"], false);
    }

    #[test]
    fn a_question_is_listed_until_it_is_answered() {
        let req: AskRequest = serde_json::from_value(serde_json::json!({
            "block_id": "b7", "kind": "secret", "title": "SSH: area54", "message": "Password:",
        }))
        .unwrap();
        let panel = panel_of("ssh-p1", &req, Duration::from_secs(120));
        assert_eq!(panel["block_id"], "b7");
        assert_eq!(panel["approval_id"], "ssh-p1");
        let (tx, mut rx) = oneshot::channel();
        pending().lock().insert("ssh-p1".into(), Pending { tx, panel });
        let listed = || pending_panels().as_array().unwrap().iter().any(|p| p["approval_id"] == "ssh-p1");
        assert!(listed());
        assert!(decide("ssh-p1", true, "pw".into(), false));
        assert!(!listed());
        assert!(rx.try_recv().unwrap().answered);
    }

    #[test]
    fn a_hidden_pool_window_is_not_one_the_user_sees() {
        assert!(is_pool_window("floating-pool-f7b0"));
        assert!(is_pool_window("window-pool-1"));
        assert!(!is_pool_window("main") && !is_pool_window("window-731e"));
    }
}

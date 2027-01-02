// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The RPCs a sandboxed widget's pane host makes for it
//! (docs/specs/SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §6.3, §11):
//! `widgets.session` when the pane opens, `widgets.endsession` when it
//! closes, and `widgets.call` for each bridge method srv answers (storage,
//! net, agents). Every call is checked here again against the session's
//! package and its grants (`backend/widget/access.rs`).

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::backend::agent_state::{agent_status_of_block, AgentState};
use crate::backend::reactive::types::InjectionRequest;
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::widget::access::{self, AccessError, STORAGE_MAX_BYTES, STORAGE_VALUE_MAX_BYTES, SEND_MAX_BYTES};
use crate::backend::widget::packages::{self, WidgetPackageInfo};
use crate::backend::widget::net;

use super::app_api::jobs_widget;
use super::{widget_agent_details, AppState};

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetSessionReq {
    pub id: String,
    pub hash: String,
    pub blockid: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetSessionResult {
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetEndSessionReq {
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetCallReq {
    pub token: String,
    pub method: String,
    #[serde(default)]
    #[ts(type = "unknown")]
    pub params: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetCallResult {
    #[ts(type = "unknown")]
    pub result: Value,
}

fn packages() -> Vec<WidgetPackageInfo> {
    packages::service().map(|s| s.list()).unwrap_or_default()
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    engine.register_typed("widgets.session", |req: WidgetSessionReq, ctx| async move {
        // The session token carries the widget's permissions (storage, agents:send, net): only the
        // window that hosts the widget opens one, never an agent.
        ctx.operator_only("only the AgentMux window opens a widget's session")?;
        let token = access::sessions().open(&packages(), &req.id, &req.hash).map_err(|e| e.to_rpc())?;
        Ok(WidgetSessionResult { token })
    });

    engine.register_typed("widgets.endsession", |req: WidgetEndSessionReq, _ctx| async move {
        access::sessions().close(&req.token);
        Ok(json!({}))
    });

    let st = state.clone();
    engine.register_typed("widgets.call", move |req: WidgetCallReq, _ctx| {
        let st = st.clone();
        async move { call(&st, &packages(), req).await.map(|result| WidgetCallResult { result }).map_err(|e| e.to_rpc()) }
    });
}

/// The most a call over HTTP carries. Past every limit of the calls themselves (a 10 MB request body is 13.4 MB as
/// base64), so what is too big is refused by the call, in its own words.
pub(super) const MAX_CALL_BODY: usize = 32 * 1024 * 1024;

/// `POST /agentmux/widget/call`: `widgets.call` for a request too big for the window's socket, which carries at most
/// 5 MB a message and the person's keystrokes besides. Same request, same checks; the session is what allows it.
pub(super) async fn handle_widget_call(State(st): State<AppState>, Json(req): Json<WidgetCallReq>) -> Response {
    match call(&st, &packages(), req).await {
        Ok(result) => Json(WidgetCallResult { result }).into_response(),
        Err(e) => refused(&e),
    }
}

/// A refusal over HTTP: the status, and the error as the window's socket would carry it.
pub(super) fn refused(e: &AccessError) -> Response {
    let status = match e.code {
        1001 => StatusCode::FORBIDDEN,
        1002 => StatusCode::PAYLOAD_TOO_LARGE,
        1003 => StatusCode::NOT_FOUND,
        1004 => StatusCode::BAD_GATEWAY,
        1005 => StatusCode::GONE,
        1099 => StatusCode::INTERNAL_SERVER_ERROR,
        _ => StatusCode::BAD_REQUEST,
    };
    (status, Json(json!({ "error": e.to_rpc(), "code": e.code, "message": e.message, "data": e.data }))).into_response()
}

fn param<'a>(params: &'a Value, name: &str) -> Option<&'a str> {
    params.get(name).and_then(Value::as_str)
}

/// `tasks.list`: the Kanban's unfinished tasks and those finished lately.
async fn tasks(st: &AppState) -> Result<Value, AccessError> {
    let store = st.work_store.clone();
    let tasks = tokio::task::spawn_blocking(move || {
        let now = agentmux_common::time::now_ms();
        store.work_board_list(now - TASKS_FINISHED_WINDOW_MS, TASKS_LIMIT, now)
    })
    .await
    .map_err(|e| AccessError::internal(e.to_string()))?
    .map_err(|e| AccessError::internal(e.to_string()))?;
    Ok(json!({ "tasks": tasks.iter().map(task_row).collect::<Vec<_>>() }))
}

async fn call(st: &AppState, packages: &[WidgetPackageInfo], req: WidgetCallReq) -> Result<Value, AccessError> {
    let (_session, pkg) = access::sessions().authorize(packages, &req.token)?;
    let p = &req.params;
    let store_err = |e: crate::backend::storage::error::StoreError| AccessError::internal(e.to_string());
    match req.method.as_str() {
        "storage.get" => {
            access::require(&pkg, "storage")?;
            let key = param(p, "key").unwrap_or_default();
            access::check_key(key)?;
            let value = st.mstore.widget_storage_get(&pkg.id, key).map_err(store_err)?;
            Ok(json!({ "value": value.and_then(|v| serde_json::from_str::<Value>(&v).ok()) }))
        }
        "storage.set" => {
            access::require(&pkg, "storage")?;
            let key = param(p, "key").unwrap_or_default();
            access::check_key(key)?;
            let value = p.get("value").ok_or_else(|| AccessError::invalid("storage.set needs { key, value }"))?;
            let text = value.to_string();
            if text.len() > STORAGE_VALUE_MAX_BYTES {
                return Err(AccessError::limit("storageValue", "a stored value is limited to 1 MB"));
            }
            if !st.mstore.widget_storage_set(&pkg.id, key, &text, STORAGE_MAX_BYTES).map_err(store_err)? {
                return Err(AccessError::limit("storage", "a widget's storage is limited to 5 MB"));
            }
            storage_changed(st, &pkg.id, key);
            Ok(json!({}))
        }
        "storage.delete" => {
            access::require(&pkg, "storage")?;
            let key = param(p, "key").unwrap_or_default();
            access::check_key(key)?;
            st.mstore.widget_storage_delete(&pkg.id, key).map_err(store_err)?;
            storage_changed(st, &pkg.id, key);
            Ok(json!({}))
        }
        "storage.list" => {
            access::require(&pkg, "storage")?;
            let keys = st.mstore.widget_storage_keys(&pkg.id, param(p, "prefix").unwrap_or_default()).map_err(store_err)?;
            Ok(json!({ "keys": keys }))
        }
        "net.fetch" => {
            let fetch: net::FetchRequest =
                serde_json::from_value(p.clone()).map_err(|e| AccessError::invalid(format!("net.fetch: {e}")))?;
            let resp = net::fetch(&pkg.name, &pkg.granted, fetch).await?;
            serde_json::to_value(resp).map_err(|e| AccessError::internal(e.to_string()))
        }
        "agents.list" => {
            access::require(&pkg, "agents:read")?;
            Ok(json!({ "agents": agent_rows(st) }))
        }
        "agents.details" => {
            access::require(&pkg, widget_agent_details::DETAILS)?;
            let show_accounts = access::require(&pkg, widget_agent_details::ACCOUNTS).is_ok();
            widget_agent_details::details(st, show_accounts).await.map_err(AccessError::internal)
        }
        "tasks.list" => {
            access::require(&pkg, "tasks:read")?;
            tasks(st).await
        }
        "drones.list" => {
            access::require(&pkg, jobs_widget::DRONES)?;
            jobs_widget::list_for_widget(st).await.map_err(AccessError::internal)
        }
        "agents.send" => {
            access::require(&pkg, "agents:send")?;
            let agent = param(p, "agent").unwrap_or_default();
            let text = param(p, "text").unwrap_or_default();
            if agent.is_empty() || text.is_empty() {
                return Err(AccessError::invalid("agents.send needs { agent, text }"));
            }
            if text.len() > SEND_MAX_BYTES {
                return Err(AccessError::limit("message", "a message from a widget is limited to 8 KB"));
            }
            if !st.reactive_handler.list_agents().iter().any(|a| a.agent_id.eq_ignore_ascii_case(agent)) {
                return Err(AccessError::not_found(format!("no agent named {agent} is running on this machine")));
            }
            access::sessions().take_send(&pkg.id)?;
            let id = uuid::Uuid::new_v4().to_string();
            // As a message from the widget, with no signature: the agent
            // reads TRUST=self-declared and treats it like any unverified
            // message, and a transcript_request body reads TIER=sensitive.
            let mut req = InjectionRequest {
                target_agent: agent.to_string(),
                message: text.to_string(),
                source_agent: Some(format!("widget:{}", pkg.id)),
                request_id: Some(id.clone()),
                delivery_tier: Some("host".to_string()),
                ..Default::default()
            };
            super::jekt_entry::prepare_host_entry(st, &mut req);
            let resp = st.reactive_handler.inject_message(req);
            if !resp.success {
                return Err(AccessError::internal(resp.error.unwrap_or_else(|| "the message wasn't delivered".to_string())));
            }
            tracing::info!(widget = %pkg.id, %agent, "widget sent a message to an agent");
            Ok(json!({ "id": id }))
        }
        other => Err(AccessError::new(-32601, format!("srv doesn't answer {other}"))),
    }
}

/// Tells the package's panes, in every window, which key changed (never its
/// value), so each can read it again.
fn storage_changed(st: &AppState, widget_id: &str, key: &str) {
    let event = crate::backend::mps_events::WidgetStorageEvent { id: widget_id.to_string(), keys: vec![key.to_string()] };
    st.broker.publish_event::<crate::backend::mps_events::WidgetStorage>(&event, vec![], 0);
}

/// Finished tasks a widget sees, as the Kanban shows them: the last 7 days.
const TASKS_FINISHED_WINDOW_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const TASKS_LIMIT: usize = 500;

/// One Kanban task as `tasks:read` shows it (SPEC_WARDEN_KANBAN_2026_10_20.md
/// §9): what it is, who is on it and where it stands. Not the prompt, the
/// operator's own words or the result, which can carry anything the operator
/// typed; a widget that needs those asks the user to open the Kanban.
pub(crate) fn task_row(t: &crate::backend::storage::work_board::BoardTask) -> Value {
    let agent = if t.item.claimed_by.is_empty() { &t.item.target_agent } else { &t.item.claimed_by };
    let done = t.card.checklist.iter().filter(|i| i.status == "completed").count();
    json!({
        "num": t.card.num,
        "ref": t.card.name(),
        "board": t.card.board,
        "title": t.item.title,
        "state": t.item.state,
        "agent": agent,
        "repo": t.card.repo,
        "pr": t.card.pr_url,
        "checklist": { "done": done, "total": t.card.checklist.len() },
        "createdAt": t.item.created_at,
        "updatedAt": t.item.updated_at,
    })
}

/// The user's running agents on this machine, with whether each is busy.
fn agent_rows(st: &AppState) -> Vec<Value> {
    let mut rows: Vec<Value> = st
        .reactive_handler
        .list_agents()
        .iter()
        .map(|a| {
            let state = match agent_status_of_block(&st.mstore, &a.block_id).map(|s| s.state) {
                Some(AgentState::Working) => "working",
                Some(AgentState::Stopped) | Some(AgentState::Error) => "stopped",
                _ => "idle",
            };
            json!({ "id": a.agent_id, "name": a.agent_id, "state": state })
        })
        .collect();
    rows.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::widget::packages::{WidgetKind, WidgetState};

    fn pkg(granted: &[&str]) -> WidgetPackageInfo {
        WidgetPackageInfo {
            id: "acme.calls".into(),
            name: "Calls".into(),
            version: "1.0.0".into(),
            description: None,
            author: None,
            homepage: None,
            icon: "x".into(),
            default_hue: None,
            kind: WidgetKind::Sandboxed,
            permissions: granted.iter().map(|s| s.to_string()).collect(),
            granted: granted.iter().map(|s| s.to_string()).collect(),
            state: WidgetState::Approved,
            error: None,
            hash: "h1".into(),
            panes: vec![],
            commands: vec![],
            status_items: vec![],
            signature: crate::backend::widget::signature::describe("acme.x", None, &Default::default()),
            files_url: None,
            implied: false,
            folder: String::new(),
            pack: None,
        }
    }

    async fn run(st: &AppState, packages: &[WidgetPackageInfo], token: &str, method: &str, params: Value) -> Result<Value, AccessError> {
        call(st, packages, WidgetCallReq { token: token.into(), method: method.into(), params }).await
    }

    /// Runs `widgets.session` as `ctx` and returns the error text ("" when it answered).
    async fn open_session_as(ctx: crate::backend::rpc_types::RpcContext) -> String {
        use crate::backend::rpc_types::RpcMessage;
        let st = crate::server::tests::test_state();
        let (engine, mut rx) = crate::backend::rpc::engine::WshRpcEngine::new();
        register(&engine, &st);
        engine.set_rpc_context(ctx);
        engine.handle_message(RpcMessage {
            command: "widgets.session".to_string(),
            reqid: "ws-1".to_string(),
            data: Some(json!({ "id": "acme.nothing", "hash": "h", "blockid": "b" })),
            ..Default::default()
        });
        tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv()).await.unwrap().unwrap().error
    }

    #[tokio::test]
    async fn only_the_window_opens_a_widgets_session() {
        use crate::backend::rpc_types::RpcContext;
        for ctx in [RpcContext::default(), RpcContext { agent_id: "someone".into(), ..Default::default() }, RpcContext { agent_id: "someone".into(), operator_proven: true, ..Default::default() }] {
            let error = open_session_as(ctx).await;
            assert!(error.starts_with("FORBIDDEN: only the AgentMux window opens a widget's session"), "{error}");
        }
        // The proven window gets past the gate, to the widget lookup (no such widget here).
        let error = open_session_as(RpcContext::operator_for_tests()).await;
        assert!(!error.starts_with("FORBIDDEN"), "{error}");
    }

    #[test]
    fn a_task_row_shows_where_it_stands_but_not_what_anyone_typed() {
        use crate::backend::storage::work_board::{BoardTask, ChecklistItem, WorkCard};
        let mut t = BoardTask {
            item: crate::backend::storage::work_queue::WorkItem {
                id: "w1".into(),
                title: "Write the spec".into(),
                payload: "secret instructions".into(),
                kind: String::new(),
                target_agent: "Loap-3".into(),
                target_group: String::new(),
                priority: 0,
                state: "claimed".into(),
                claimed_by: "Naki".into(),
                target_agent_uid: String::new(),
                claimed_by_uid: String::new(),
                claim_expires: None,
                attempts: 1,
                max_attempts: 3,
                created_by: "operator".into(),
                created_by_uid: String::new(),
                created_at: 1,
                updated_at: 2,
                not_before: None,
                result: "a result".into(),
            },
            card: WorkCard {
                num: 12,
                repo: "o/r".into(),
                request_text: "what I said".into(),
                checklist: vec![
                    ChecklistItem { text: "a".into(), status: "completed".into() },
                    ChecklistItem { text: "b".into(), status: "pending".into() },
                ],
                ..Default::default()
            },
        };
        let row = task_row(&t);
        assert_eq!(row["num"], 12);
        assert_eq!(row["agent"], "Naki", "the holder, before the agent it was for");
        assert_eq!(row["checklist"], json!({ "done": 1, "total": 2 }));
        let text = row.to_string();
        for private in ["secret instructions", "what I said", "a result"] {
            assert!(!text.contains(private), "{private} in {text}");
        }
        t.item.claimed_by.clear();
        assert_eq!(task_row(&t)["agent"], "Loap-3");
    }

    // SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §11: srv refuses each
    // call whose permission wasn't granted, whatever the frontend checked.
    #[tokio::test]
    async fn srv_refuses_each_call_without_its_grant() {
        let st = crate::server::tests::test_state();
        let none = vec![pkg(&[])];
        let token = access::sessions().open(&none, "acme.calls", "h1").unwrap();
        let cases = [
            ("storage.get", json!({ "key": "k" }), "storage"),
            ("storage.set", json!({ "key": "k", "value": 1 }), "storage"),
            ("storage.delete", json!({ "key": "k" }), "storage"),
            ("storage.list", json!({}), "storage"),
            ("agents.list", json!({}), "agents:read"),
            ("agents.details", json!({}), "agents:details"),
            ("agents.send", json!({ "agent": "a", "text": "t" }), "agents:send"),
            ("tasks.list", json!({}), "tasks:read"),
            ("drones.list", json!({}), "drones:read"),
            ("net.fetch", json!({ "url": "https://api.github.com/user" }), "net:https://api.github.com"),
        ];
        for (method, params, permission) in cases {
            let e = run(&st, &none, &token, method, params).await.unwrap_err();
            assert_eq!(e.code, 1001, "{method}");
            assert_eq!(e.data, Some(json!({ "permission": permission })), "{method}");
        }

        // Neither the short list nor the accounts' names open the details.
        let near = vec![pkg(&["agents:read", "agents:accounts"])];
        let e = run(&st, &near, &token, "agents.details", json!({})).await.unwrap_err();
        assert_eq!((e.code, e.data), (1001, Some(json!({ "permission": "agents:details" }))));
        let granted = vec![pkg(&["agents:details"])];
        assert!(run(&st, &granted, &token, "agents.details", json!({})).await.unwrap()["agents"].is_array());

        // Granted: storage works, within the package, and its panes hear of it.
        let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let log = seen.clone();
        st.broker.add_observer(Arc::new(move |ev| {
            if ev.event == crate::backend::mps::EVENT_WIDGET_STORAGE {
                log.lock().unwrap().push(ev.data.clone().unwrap_or_default());
            }
        }));
        let some = vec![pkg(&["storage", "agents:send"])];
        run(&st, &some, &token, "storage.set", json!({ "key": "note:1", "value": { "text": "hi" } })).await.unwrap();
        assert_eq!(seen.lock().unwrap().as_slice(), [json!({ "id": "acme.calls", "keys": ["note:1"] })]);
        assert_eq!(run(&st, &some, &token, "storage.get", json!({ "key": "note:1" })).await.unwrap(), json!({ "value": { "text": "hi" } }));
        assert_eq!(run(&st, &some, &token, "storage.list", json!({ "prefix": "note:" })).await.unwrap(), json!({ "keys": ["note:1"] }));
        run(&st, &some, &token, "storage.delete", json!({ "key": "note:1" })).await.unwrap();
        assert_eq!(run(&st, &some, &token, "storage.get", json!({ "key": "note:1" })).await.unwrap(), json!({ "value": null }));
        // An agent that isn't running here.
        let e = run(&st, &some, &token, "agents.send", json!({ "agent": "nobody", "text": "hi" })).await.unwrap_err();
        assert_eq!(e.code, 1003);

        // The package changed: the session no longer answers.
        let mut changed = some.clone();
        changed[0].hash = "h2".into();
        assert_eq!(run(&st, &changed, &token, "storage.list", json!({})).await.unwrap_err().code, 1005);
        access::sessions().close(&token);
    }
}

#[cfg(test)]
#[path = "widget_call_tests.rs"]
pub(super) mod call_tests;

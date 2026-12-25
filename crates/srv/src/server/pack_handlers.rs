// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Packs over RPC, an agent's request to install one, and the person's answer, which only the host can carry
//! (docs/specs/SPEC_PACK_FILE_2026_12_23.md §6). The RPCs check and keep a copy waiting; nothing they do runs a
//! widget or lets one.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::backend::pack::store::{PackAsk, PackHost, PackInfo, PackStageResult, PackStore};
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::user_attention::Asking;
use crate::backend::widget::packages;

use super::AppState;

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PackStageReq {
    /// The pack's folder, or its `pack.yaml`.
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PackIdReq {
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PackListResult {
    pub packs: Vec<PackInfo>,
    /// Questions waiting for the person, whoever asked.
    pub waiting: Vec<PackAsk>,
    /// Something to tell the person: a change that could not be finished.
    pub notice: Option<String>,
}

struct Host<'a>(&'a AppState);

impl PackHost for Host<'_> {
    fn has_data(&self, widget: &str) -> Option<bool> {
        self.0.mstore.widget_storage_keys(widget, "").ok().map(|keys| !keys.is_empty())
    }

    fn purge_data(&self, widget: &str) -> Result<(), String> {
        self.0.mstore.widget_storage_purge(widget).map_err(|e| format!("can't delete {widget}'s data: {e}"))
    }

    fn move_data(&self, from: &str, to: &str) -> Result<(), String> {
        self.0.mstore.widget_storage_move(from, to).map_err(|e| format!("can't set {from}'s data aside: {e}"))
    }

    fn rescan(&self) {
        packages::refresh(&self.0.config_watcher, &self.0.event_bus, &self.0.broker);
    }
}

/// Finishes what a stopped pack change left for this instance, before any widget runs.
pub(crate) fn settle_at_start(state: &AppState) {
    if let Some(widgets) = packages::service() {
        PackStore::new(widgets.clone(), env!("CARGO_PKG_VERSION")).settle_at_start(&Host(state));
    }
}

/// Runs `work` with the pack store, off the async threads: it reads and hashes whole packs.
async fn with_store<T: Send + 'static>(
    state: &AppState,
    work: impl FnOnce(&PackStore, &dyn PackHost) -> T + Send + 'static,
) -> Result<T, String> {
    let widgets = packages::service().ok_or("widget packages aren't available on this AgentMux")?.clone();
    let state = state.clone();
    tokio::task::spawn_blocking(move || work(&PackStore::new(widgets, env!("CARGO_PKG_VERSION")), &Host(&state)))
        .await
        .map_err(|e| e.to_string())
}

/// The questions agents put, each calling for the person while it waits.
fn asking() -> MutexGuard<'static, HashMap<String, Asking>> {
    static ASKING: OnceLock<Mutex<HashMap<String, Asking>>> = OnceLock::new();
    ASKING.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner())
}

/// Tells every window what waits, and stops calling for what no longer does.
async fn publish(state: &AppState) {
    let Ok(waiting) = with_store(state, |store, host| store.waiting(host)).await else { return };
    asking().retain(|id, _| waiting.iter().any(|ask| &ask.id == id));
    let event = crate::backend::mps_events::PacksChangedEvent { waiting };
    state.broker.publish_event::<crate::backend::mps_events::PacksChanged>(&event, vec![], 0);
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let st = state.clone();
    engine.register_typed("packs.list", move |_req: serde_json::Value, _ctx| {
        let st = st.clone();
        async move { packs_list(&st).await }
    });

    let st = state.clone();
    engine.register_typed("packs.stage", move |req: PackStageReq, ctx| {
        let st = st.clone();
        // An agent's own connection says so: its question must not read as the person's.
        let by = Some(ctx.agent_id.clone()).filter(|a| !a.is_empty());
        async move { packs_stage(&st, req, by).await }
    });

    let st = state.clone();
    engine.register_typed("packs.rollback", move |req: PackIdReq, ctx| {
        let st = st.clone();
        let by = Some(ctx.agent_id.clone()).filter(|a| !a.is_empty());
        async move { packs_rollback(&st, req, by).await }
    });
}

async fn packs_list(state: &AppState) -> Result<PackListResult, String> {
    with_store(state, |store, host| {
        let packs = store.list(host).map_err(|e| e.message)?;
        let waiting = store.waiting(host);
        Ok(PackListResult { packs, waiting, notice: store.notice() })
    })
    .await?
}

async fn packs_stage(state: &AppState, req: PackStageReq, by: Option<String>) -> Result<PackStageResult, String> {
    let source = PathBuf::from(req.path.trim());
    let staged = with_store(state, move |store, host| store.stage(&source, by.as_deref(), host)).await?;
    answer(state, staged).await
}

async fn packs_rollback(state: &AppState, req: PackIdReq, by: Option<String>) -> Result<PackStageResult, String> {
    let staged = with_store(state, move |store, host| store.stage_previous(&req.id, by.as_deref(), host)).await?;
    answer(state, staged).await
}

/// The question, or why there is none, in words for the person.
async fn answer(state: &AppState, staged: Result<PackAsk, crate::backend::pack::Refusal>) -> Result<PackStageResult, String> {
    let ask = staged.map_err(|refusal| refusal.message)?;
    publish(state).await;
    Ok(PackStageResult { ask })
}

/// A native agent's request to install the pack in `folder`: it is only kept waiting, and the person is asked.
pub(super) async fn stage_for_agent(state: &AppState, folder: PathBuf, agent: String, pane: Option<String>) -> Response {
    let by = agent.clone();
    let staged = with_store(state, move |store, host| store.stage(&folder, Some(&by), host)).await;
    let ask = match staged {
        Ok(Ok(ask)) => ask,
        Ok(Err(refusal)) => return (StatusCode::BAD_REQUEST, Json(json!({ "error": refusal.message, "code": refusal.code }))).into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e }))).into_response(),
    };
    let call = Asking::start(
        &state.broker,
        &state.mstore,
        pane.as_deref().unwrap_or(""),
        "widget",
        &format!("{agent} wants to install the pack {}", ask.name),
    );
    asking().insert(ask.id.clone(), call);
    publish(state).await;
    tracing::info!(pack = %ask.id, agent = %agent, "an agent asked to install a pack; waiting for the person");
    Json(json!({
        "status": "pending",
        "id": ask.id,
        "version": ask.version,
        "message": "This folder is a pack. The person has been asked; it installs when they approve it in Toolchain → AgentMux Packs. You can't approve it.",
    }))
    .into_response()
}

/// `POST /api/v1/host/pack_approval`: the person's answer (`approve`, `cancel` or `remove`), relayed by the CEF host
/// with its own token. The instance auth key, which every agent has, isn't enough.
pub(crate) async fn handle_host_pack_approval(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    let refused = |status: StatusCode, code: &str, message: &str| {
        (status, Json(json!({ "ok": false, "code": code, "error": message }))).into_response()
    };
    if !super::ui_handlers::from_host(&state, &headers).await {
        return refused(StatusCode::FORBIDDEN, "not-the-person", "only the AgentMux host can answer for the person");
    }
    let text = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let (decision, id, question, hash, signer) = (text("decision"), text("id"), text("question"), text("hash"), text("signer"));
    // The person's tick to delete what the widgets saved: only a plain yes deletes what could be kept.
    let delete = body.get("deleteData").and_then(|v| v.as_bool()) == Some(true);
    let done = match decision.as_str() {
        "approve" => with_store(&state, move |store, host| store.approve(&id, &question, &hash, &signer, host)).await,
        "cancel" => with_store(&state, move |store, _| {
            store.cancel(&id, &question);
            Ok(())
        })
        .await,
        "remove" => with_store(&state, move |store, host| store.remove(&id, delete, host)).await,
        _ => return refused(StatusCode::BAD_REQUEST, "failed", "unknown decision"),
    };
    publish(&state).await;
    match done {
        Ok(Ok(())) => (StatusCode::OK, Json(json!({ "ok": true }))).into_response(),
        Ok(Err(refusal)) => refused(StatusCode::CONFLICT, refusal.code, &refusal.message),
        Err(e) => refused(StatusCode::INTERNAL_SERVER_ERROR, "failed", &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::widget_handlers::{widgets_install, widgets_uninstall, WidgetIdReq, WidgetInstallReq};
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    async fn send(app: &axum::Router, uri: &str, headers: &[(&str, &str)], body: serde_json::Value) -> (StatusCode, serde_json::Value) {
        let mut b = Request::builder().uri(uri).method("POST").header("X-AuthKey", "test-secret-key").header("Content-Type", "application/json");
        for (k, v) in headers {
            b = b.header(*k, *v);
        }
        let resp = app.clone().oneshot(b.body(Body::from(body.to_string())).unwrap()).await.unwrap();
        let status = resp.status();
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap_or_default())
    }

    // An agent's pack only waits: its auth key can't answer for the person, and the host's answer installs it.
    #[tokio::test]
    async fn an_agents_pack_waits_and_only_the_host_installs_it() {
        let widgets = packages::WidgetPackages::for_tests();
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("desk");
        let widget = source.join("widgets").join("packroute.a");
        std::fs::create_dir_all(&widget).unwrap();
        std::fs::write(
            source.join("pack.yaml"),
            "manifestVersion: 1\nid: packroute.desk\nversion: 1.0.0\nname: A desk\nsummary: For a test.\nwidgets:\n  - widgets/packroute.a\n",
        )
        .unwrap();
        let manifest = json!({ "manifestVersion": 1, "id": "packroute.a", "name": "A", "version": "1.0.0", "permissions": ["storage"], "contributes": { "panes": [{ "name": "main" }] } });
        std::fs::write(widget.join("widget.json"), manifest.to_string()).unwrap();
        std::fs::write(widget.join("index.html"), "<p>a</p>").unwrap();

        let state = crate::server::tests::test_state();
        *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: "host-ipc-token".into() });
        let app = crate::server::build_router(state.clone());
        let path = source.to_string_lossy().into_owned();

        let (status, body) = send(&app, "/api/v1/widgets/install", &[], json!({ "path": path })).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["status"], "pending");
        assert!(widgets.list().iter().all(|w| w.id != "packroute.a"), "nothing is in place before the answer");

        let waiting = with_store(&state, |store, host| store.waiting(host)).await.unwrap();
        let ask = waiting.into_iter().find(|a| a.id == "packroute.desk").expect("the question waits");
        assert!(ask.staged_by.is_some());
        let answer = json!({ "decision": "approve", "id": ask.id, "question": ask.question, "hash": ask.hash, "signer": "" });
        for headers in [vec![], vec![("X-Host-Token", "guess")]] {
            let (status, _) = send(&app, "/api/v1/host/pack_approval", &headers, answer.clone()).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{headers:?}");
        }
        let host = [("X-Host-Token", "host-ipc-token")];
        let (status, body) = send(&app, "/api/v1/host/pack_approval", &host, answer).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let listed = widgets.list().into_iter().find(|w| w.id == "packroute.a").unwrap();
        assert_eq!(listed.state, packages::WidgetState::Approved);
        assert_eq!(listed.pack.as_deref(), Some("packroute.desk"));

        let err = widgets_uninstall(&state, WidgetIdReq { id: "packroute.a".into() }).await.err().unwrap();
        assert!(err.contains("came with the pack"), "{err}");
        let err = widgets_install(&state, WidgetInstallReq { path, replace: false }).await.err().unwrap();
        assert!(err.starts_with("is-a-pack"), "{err}");

        state.mstore.widget_storage_set("packroute.a", "note", "1", 1000).unwrap();
        state.mstore.widget_storage_move("packroute.a", "packroute.a@someone").unwrap();
        assert_eq!(state.mstore.widget_storage_get("packroute.a", "note").unwrap(), None);
        state.mstore.widget_storage_move("packroute.a@someone", "packroute.a").unwrap();
        assert_eq!(state.mstore.widget_storage_get("packroute.a", "note").unwrap().as_deref(), Some("1"));
        // Nobody signed it, so there is nobody to keep its data for.
        let remove = json!({ "decision": "remove", "id": "packroute.desk", "deleteData": false });
        let (status, body) = send(&app, "/api/v1/host/pack_approval", &host, remove).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(state.mstore.widget_storage_get("packroute.a", "note").unwrap(), None);
    }

    // What a removed pack left for its maker stays where it is until the person says yes to something else at that id,
    // and is then set aside, not handed over.
    #[tokio::test]
    async fn kept_data_moves_only_on_the_persons_yes() {
        let widgets = packages::WidgetPackages::for_tests();
        let tmp = tempfile::tempdir().unwrap();
        let manifest = json!({ "manifestVersion": 1, "id": "keptroute.a", "name": "A", "version": "1.0.0", "permissions": ["storage"], "contributes": { "panes": [{ "name": "main" }] } });
        let write = |dir: &std::path::Path, page: &str| {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("widget.json"), manifest.to_string()).unwrap();
            std::fs::write(dir.join("index.html"), page).unwrap();
        };
        let source = tmp.path().join("desk");
        write(&source.join("widgets").join("keptroute.a"), "<p>a</p>");
        std::fs::write(
            source.join("pack.yaml"),
            "manifestVersion: 1\nid: keptroute.desk\nversion: 1.0.0\nname: A desk\nsummary: For a test.\nwidgets:\n  - widgets/keptroute.a\n",
        )
        .unwrap();
        crate::backend::pack::sign_folder(&source, &[11; 32], env!("CARGO_PKG_VERSION")).unwrap();

        let state = crate::server::tests::test_state();
        *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: "host-ipc-token".into() });
        let app = crate::server::build_router(state.clone());
        let host = [("X-Host-Token", "host-ipc-token")];
        let note = |id: &str| state.mstore.widget_storage_get(id, "note").unwrap();

        let (status, body) = send(&app, "/api/v1/widgets/install", &[], json!({ "path": source.to_string_lossy() })).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let waiting = with_store(&state, |store, host| store.waiting(host)).await.unwrap();
        let ask = waiting.into_iter().find(|a| a.id == "keptroute.desk").expect("the question waits");
        let answer = json!({ "decision": "approve", "id": ask.id, "question": ask.question, "hash": ask.hash, "signer": ask.signature.fingerprint });
        let (status, body) = send(&app, "/api/v1/host/pack_approval", &host, answer).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        state.mstore.widget_storage_set("keptroute.a", "note", "1", 1000).unwrap();
        let (status, body) = send(&app, "/api/v1/host/pack_approval", &host, json!({ "decision": "remove", "id": "keptroute.desk" })).await;
        assert_eq!(status, StatusCode::OK, "{body}");

        // Another's plain widget at that id: nothing moves on the install, nor on a no.
        let lone = tmp.path().join("lone").join("keptroute.a");
        write(&lone, "<p>other</p>");
        widgets_install(&state, WidgetInstallReq { path: lone.to_string_lossy().into_owned(), replace: false }).await.unwrap();
        assert_eq!(note("keptroute.a").as_deref(), Some("1"));
        let listed = widgets.list().into_iter().find(|w| w.id == "keptroute.a").unwrap();
        let answer = |decision: &str| json!({ "decision": decision, "id": "keptroute.a", "hash": listed.hash, "signer": "", "kind": listed.kind, "permissions": listed.permissions });
        send(&app, "/api/v1/host/widget_approval", &host, answer("cancel")).await;
        assert_eq!(note("keptroute.a").as_deref(), Some("1"));
        // Nor does removing that widget take it.
        widgets_uninstall(&state, WidgetIdReq { id: "keptroute.a".into() }).await.unwrap();
        assert_eq!(note("keptroute.a").as_deref(), Some("1"));

        widgets_install(&state, WidgetInstallReq { path: lone.to_string_lossy().into_owned(), replace: false }).await.unwrap();
        let (status, body) = send(&app, "/api/v1/host/widget_approval", &host, answer("approve")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(note("keptroute.a"), None);
        let aside = format!("keptroute.a@{}", crate::backend::widget::signature::test_keys::public_key(11));
        assert_eq!(note(&aside).as_deref(), Some("1"));
    }
}

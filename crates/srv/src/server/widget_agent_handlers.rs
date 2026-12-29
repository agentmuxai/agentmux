// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What agents can do with widgets
//! (docs/specs/SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §10), for
//! agentmux-mcp's `WidgetList`, `WidgetInstall` and `OpenWidget`: list the
//! packages, and install one and wait for the user's answer. An agent never
//! approves: the prompt is the user's, and only the host carries the answer.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::json;

use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::sensitive_requests::Request;
use crate::backend::widget::packages::{self, WidgetKind, WidgetPackageInfo, WidgetState};
use crate::backend::widget::signature::SignatureState;
use crate::backend::widget::requests::{self, Answer, WidgetInstallRequest};

use super::sensitive_handlers::Beside;
use super::AppState;

const DEFAULT_WAIT: Duration = Duration::from_secs(300);
const MAX_WAIT: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, serde::Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetRequestsResult {
    pub requests: Vec<WidgetInstallRequest>,
}

/// Tells every UI the requests now waiting.
pub(crate) fn publish_requests(state: &AppState) {
    let event = crate::backend::mps_events::WidgetRequestsEvent { requests: requests::requests().list() };
    state.broker.publish_event::<crate::backend::mps_events::WidgetRequests>(&event, vec![], 0);
}

pub fn register(engine: &Arc<WshRpcEngine>) {
    // widgets.requests: the install requests waiting for the user, for a UI
    // that starts after they were made.
    engine.register_typed("widgets.requests", |_req: serde_json::Value, _ctx| async move {
        Ok(WidgetRequestsResult { requests: requests::requests().list() })
    });
}

fn error(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

/// Who the prompt says is asking: the agent the request proves, by its token (a container agent, which sends no
/// signature) or by its signature, or, without either, a plain "not a verified agent" (never a name the caller chose).
/// Its pane comes with it, the one the waiting tone plays for.
fn asking_agent(
    state: &AppState,
    caller: Option<&crate::server::caller::Caller>,
    auth: Option<&agentmux_common::api_types::UiAutomationAuth>,
) -> (String, Option<String>) {
    const UNVERIFIED: &str = "Something on this computer (not a verified agent)";
    match auth {
        Some(a) => match super::ui_handlers::verified_block_id(state, caller, a) {
            Ok(pane) => (a.agent_id.chars().take(64).collect(), Some(pane)),
            Err(e) => {
                tracing::warn!(claimed = %a.agent_id, error = %e, "a widget install's claimed identity didn't verify");
                (UNVERIFIED.to_string(), None)
            }
        },
        None => (UNVERIFIED.to_string(), None),
    }
}

/// The package an install request is for, kept sealed with the request: the runner approves
/// exactly this version and signer, so a package changed in the meantime is not approved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InstallTarget {
    pub id: String,
    pub hash: String,
    /// The fingerprint of the key it is signed with; empty when it is unsigned.
    pub signer: String,
}

impl InstallTarget {
    pub fn for_package(pkg: &WidgetPackageInfo) -> Self {
        Self { id: pkg.id.clone(), hash: pkg.hash.clone(), signer: pkg.signature.fingerprint.clone().unwrap_or_default() }
    }

    pub fn to_map(&self) -> std::collections::BTreeMap<String, String> {
        [("id", &self.id), ("hash", &self.hash), ("signer", &self.signer)].into_iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    /// The package `request` is for. `None` once it ended, and for one that names no package.
    pub fn of(request: &Request) -> Option<Self> {
        let named = |key: &str| request.target.get(key).cloned();
        let (id, hash) = (named("id")?, named("hash")?);
        (!id.is_empty() && !hash.is_empty()).then(|| Self { id, hash, signer: named("signer").unwrap_or_default() })
    }
}

/// What `Widget install` files: for a widget that isn't installed, and for a new version of one that is. The two differ in
/// what the person reads, and nothing else.
const INSTALL_OP: &str = "widget_install";
const UPDATE_OP: &str = "widget_update";
pub(crate) const INSTALL_OPS: [&str; 2] = [INSTALL_OP, UPDATE_OP];

/// The versions the person is saying no to at this moment, `(id, hash)`: their requests are being ended.
static REFUSING: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());
/// How often the requests of a refused version are looked for again when they can't be read. Well within the shortest countdown.
const REFUSE_RETRY: Duration = if cfg!(test) { Duration::from_millis(20) } else { Duration::from_secs(10) };

fn refusing() -> std::sync::MutexGuard<'static, Vec<(String, String)>> {
    REFUSING.lock().unwrap_or_else(|e| e.into_inner())
}

/// The person says no to this version, until this is dropped.
pub(crate) struct SayingNo(String, String);

pub(crate) fn saying_no_to(id: &str, hash: &str) -> SayingNo {
    refusing().push((id.to_string(), hash.to_string()));
    SayingNo(id.to_string(), hash.to_string())
}

impl Drop for SayingNo {
    fn drop(&mut self) {
        let mut all = refusing();
        if let Some(at) = all.iter().position(|(id, hash)| *id == self.0 && *hash == self.1) {
            all.swap_remove(at);
        }
    }
}

/// Whether the person just said no to `target`, and its requests have not all ended yet.
pub(crate) fn being_refused(target: &InstallTarget) -> bool {
    refusing().iter().any(|(id, hash)| *id == target.id && *hash == target.hash)
}

/// The person said no to version `hash` of `id`: the requests filed to install it end, so none installs it afterwards. While
/// they can't be read, none can run either, and they are looked for again.
pub(crate) fn refuse_installs(state: &AppState, id: &str, hash: &str) {
    let no = saying_no_to(id, hash);
    let Err(e) = refuse_now(state, &no) else { return };
    tracing::warn!(id, error = %e, "the requests to install a widget the person refused could not be read; looking again");
    let state = state.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(REFUSE_RETRY).await;
            if refuse_now(&state, &no).is_ok() {
                return;
            }
        }
    });
}

fn refuse_now(state: &AppState, SayingNo(id, hash): &SayingNo) -> Result<(), String> {
    let theirs = |r: &Request| InstallTarget::of(r).is_some_and(|t| t.id == *id && t.hash == *hash);
    for op in INSTALL_OPS {
        for request in crate::backend::sensitive_requests::registry().open_for(op, theirs)? {
            crate::sagas::sensitive_window::refused_by_person(state, &request.id);
        }
    }
    Ok(())
}

/// The facts a widget install request shows the person: every permission, who signed it, and
/// plainly when it is a trusted widget (full access to AgentMux).
pub(crate) fn install_facts(pkg: &WidgetPackageInfo, installed: Option<&str>) -> std::collections::BTreeMap<String, String> {
    let name: String = pkg.name.chars().take(80).collect();
    let publisher = match (&pkg.signature.state, &pkg.signature.fingerprint) {
        (SignatureState::Unsigned, _) | (_, None) => format!("{} (unsigned)", pkg.signature.publisher),
        (SignatureState::KeyChanged, Some(f)) => format!("{} (signed by a different key than before, {f})", pkg.signature.publisher),
        (_, Some(f)) => format!("{} (signed, key {f})", pkg.signature.publisher),
    };
    let permissions = if pkg.kind == WidgetKind::Trusted {
        "TRUSTED: full access to AgentMux".to_string()
    } else if pkg.permissions.is_empty() {
        "none".to_string()
    } else {
        pkg.permissions.join(", ")
    };
    // The start of the content's hash: different files are a different request, never a join.
    let content: String = pkg.hash.chars().take(12).collect();
    // An update names both versions, so whoever reviews it knows one is already installed.
    let version = match installed {
        Some(from) if from == pkg.version => format!("update of {from}, new files"),
        Some(from) => format!("update from {from} to {}", pkg.version),
        None => pkg.version.clone(),
    };
    [("widget", format!("{name} ({} {version}, content {content})", pkg.id)), ("publisher", publisher), ("permissions", permissions)]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect()
}

/// `GET /api/v1/widgets`: every package and its state.
pub(super) async fn handle_widgets_list() -> Response {
    match packages::service() {
        Some(s) => Json(json!({ "packages": s.list() })).into_response(),
        None => error(StatusCode::SERVICE_UNAVAILABLE, "widget packages aren't available on this AgentMux"),
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct InstallBody {
    path: String,
    #[serde(default)]
    replace: bool,
    /// The asking agent's identity, which names it in the prompt. Anything
    /// holding the auth key can call this route, so a name in the body proves
    /// nothing by itself: the request's agent token, or a signature only that
    /// agent can make, does.
    #[serde(default)]
    auth: Option<agentmux_common::api_types::UiAutomationAuth>,
    /// How long to wait for the user's answer.
    #[serde(default)]
    wait_secs: Option<u64>,
}

/// Copy the package at `path` into the widgets folder and answer its id.
async fn copy_package_in(
    state: &AppState,
    widgets_dir: std::path::PathBuf,
    grant: Option<axum::Extension<crate::backend::container::credential::ContainerGrant>>,
    mut path: String,
    replace: bool,
) -> Result<String, Response> {
    // A container agent builds the widget under its `/workspace`, a folder of the host's; nothing else of the host's is read,
    // and the copy checks every file it opens against that folder (`install_within`).
    let mut workspace = None;
    if let Some(axum::Extension(grant)) = grant {
        let host_path = super::container_workspace::workspace_of(state, &grant.block_id)
            .ok_or_else(|| "this container agent has no workspace folder to install from".to_string())
            .and_then(|w| super::container_workspace::inside(&w, &path).map(|p| (w, p)));
        match host_path {
            Ok((w, p)) => (workspace, path) = (Some(w), p),
            Err(e) => return Err(error(StatusCode::FORBIDDEN, format!("{e} Build the widget under /workspace and install it from there."))),
        }
    }
    let source = std::path::PathBuf::from(&path);
    if workspace.is_some() && crate::backend::pack::store::pack_folder(&source).is_some() {
        return Err(error(
            StatusCode::FORBIDDEN,
            "This folder is a pack, and a container agent can't ask to install one. Tell the person its folder in your workspace; they install it in Toolchain → AgentMux Packs.",
        ));
    }
    // An installed widget is never written over here: a new version of it waits for the person.
    let installed = tokio::task::spawn_blocking(move || {
        packages::pending::offer(&widgets_dir, replace, |into| match &workspace {
            Some(root) => packages::install_within(into, &source, true, root),
            None => packages::install(into, &source, true),
        })
    })
    .await;
    match installed {
        Ok(Ok(id)) => Ok(id),
        Ok(Err(e)) => Err(error(StatusCode::BAD_REQUEST, e)),
        Err(e) => Err(error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())),
    }
}

/// The views a package's panes open.
fn views_of(pkg: &WidgetPackageInfo) -> Vec<String> {
    pkg.panes.iter().map(|p| p.view.clone()).collect()
}

/// A verified agent's install is a sensitive request: the super agent decides and the person
/// can veto the countdown. Answered at once with the request's id.
async fn file_install_request(state: &AppState, uid: &str, agent: &str, pkg: &WidgetPackageInfo) -> Response {
    let id = &pkg.id;
    let installed = packages::service().and_then(|s| s.approved_version(id));
    let (op, verb) = match installed {
        Some(_) => (UPDATE_OP, "update"),
        None => (INSTALL_OP, "install"),
    };
    let reason = format!("{verb} the widget {} for the user", pkg.name);
    let facts = install_facts(pkg, installed.as_deref());
    // The person is shown every permission, never a shortened list: too many to show whole is
    // refused, and the agent is told what to do.
    if facts["permissions"].chars().count() > crate::backend::sensitive_ops::VALUE_MAX {
        return error(
            StatusCode::BAD_REQUEST,
            format!("{id} asks for too many permissions to show the person whole ({} characters, at most {}); ask for fewer and install again", facts["permissions"].chars().count(), crate::backend::sensitive_ops::VALUE_MAX),
        );
    }
    let beside = Beside { target: InstallTarget::for_package(pkg).to_map(), ..Default::default() };
    match super::sensitive_handlers::file_request_with(state, uid, agent, op, &facts, &reason, beside).await {
        Ok(filed) => Json(json!({
            "status": "requested",
            "id": id,
            "request": filed["id"],
            "views": views_of(pkg),
            "signature": pkg.signature.clone(),
            "review": filed["review"],
        }))
        .into_response(),
        Err(e) => error(StatusCode::BAD_REQUEST, e),
    }
}

/// Something that isn't a verified agent has no one to answer for it, so the person is asked and
/// this answers when they do, or when `wait_secs` runs out.
async fn ask_user_to_install(state: &AppState, agent: &str, pane: Option<&str>, pkg: &WidgetPackageInfo, wait_secs: Option<u64>) -> Response {
    let id = &pkg.id;
    let (views, signature) = (views_of(pkg), pkg.signature.clone());
    let declined = if packages::service().is_some_and(|s| s.waiting(id).is_some()) {
        "the user didn't approve it; the version already installed stays"
    } else {
        "the user didn't approve it; it stays in Settings → Widgets until they approve or remove it"
    };
    let installed = packages::service().and_then(|s| s.approved_version(id));
    let title = match &installed {
        Some(from) => format!("{agent} wants to update {} from {from} to {}", pkg.name, pkg.version),
        None => format!("{agent} wants to install {}", pkg.name),
    };
    let answer = requests::requests().ask(WidgetInstallRequest::of(pkg, agent, pane.unwrap_or("")).updating(installed));
    publish_requests(state);
    // The asking agent's pane (or, unverified, no pane) waits on the user
    // until this returns: the waiting tone and notification for it.
    let _asking = crate::backend::user_attention::Asking::start(
        &state.broker,
        &state.mstore,
        pane.unwrap_or(""),
        "widget",
        &title,
    );
    tracing::info!(id = %id, agent = %agent, "an agent asked to install a widget; waiting for the user");
    let wait = wait_secs.map(Duration::from_secs).unwrap_or(DEFAULT_WAIT).min(MAX_WAIT);
    match tokio::time::timeout(wait, answer).await {
        Ok(Ok(Answer::Approved)) => Json(json!({ "status": "installed", "id": id, "views": views, "signature": signature })).into_response(),
        Ok(Ok(Answer::Declined)) | Ok(Err(_)) => Json(json!({
            "status": "declined",
            "id": id,
            "signature": signature,
            "message": declined,
        }))
        .into_response(),
        Err(_) => Json(json!({
            "status": "pending",
            "id": id,
            "signature": signature,
            "message": "the user hasn't answered yet; the request stays open in AgentMux",
        }))
        .into_response(),
    }
}

/// `POST /api/v1/widgets/install`: copy the package in and, for a verified agent, file a
/// sensitive request to install it (answered at once with the request's id; the agent is told as
/// it goes). Without a verified agent, ask the user and answer when they do (or when the wait
/// runs out, with the request left for them to answer later in Settings → Widgets).
pub(super) async fn handle_widgets_install(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    grant: Option<axum::Extension<crate::backend::container::credential::ContainerGrant>>,
    Json(body): Json<InstallBody>,
) -> Response {
    let Some(svc) = packages::service() else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "widget packages aren't available on this AgentMux");
    };
    // A native agent's pack is only kept waiting: the person is asked, and nothing is put in place before they answer.
    if grant.is_none() {
        if let Some(folder) = crate::backend::pack::store::pack_folder(std::path::Path::new(body.path.trim())) {
            let (agent, pane) = asking_agent(&state, caller.as_deref(), body.auth.as_ref());
            return super::pack_handlers::stage_for_agent(&state, folder, agent, pane).await;
        }
    }
    let gone = svc.gone();
    let id = match copy_package_in(&state, svc.widgets_dir.clone(), grant, body.path, body.replace).await {
        Ok(id) => id,
        Err(response) => return response,
    };
    if let Err(e) = super::widget_handlers::start_clean(&state, svc, &gone, &id).await {
        return error(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    let packages = packages::refresh_off_thread(&state.config_watcher, &state.event_bus, &state.broker).await;
    let listed = packages.into_iter().find(|p| p.id == id);
    // A widget the person turned off stays as they left it: nothing waits for it and they are not asked.
    if svc.turned_off(&id) {
        svc.drop_waiting(&id);
        let (views, signature) = listed.map(|p| (views_of(&p), Some(p.signature))).unwrap_or_default();
        return Json(json!({ "status": "disabled", "id": id, "views": views, "signature": signature, "message": "the user turned this widget off; it stays off" }))
            .into_response();
    }
    // A new version of an installed widget waits beside it, while the list still shows the installed one.
    let Some(pkg) = svc.waiting(&id).or(listed) else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, format!("{id} was copied in but isn't listed"));
    };
    // Who signed it, so the agent can tell the user what the prompt says
    // (SPEC_WIDGET_SHARING_2026_10_10.md §2.3).
    let (views, signature) = (views_of(&pkg), pkg.signature.clone());
    match pkg.state {
        WidgetState::Approved => return Json(json!({ "status": "installed", "id": id, "views": views, "signature": signature })).into_response(),
        WidgetState::Invalid => {
            svc.drop_waiting(&id);
            return error(StatusCode::BAD_REQUEST, pkg.error.unwrap_or_else(|| "the package isn't valid".into()));
        }
        _ => {}
    }
    let (agent, pane) = asking_agent(&state, caller.as_deref(), body.auth.as_ref());
    if let Some(uid) = pane.as_ref().and_then(|_| crate::backend::reactive::get_global_handler().get_agent(&agent)).and_then(|r| r.uid) {
        return file_install_request(&state, &uid, &agent, &pkg).await;
    }
    ask_user_to_install(&state, &agent, pane.as_deref(), &pkg, body.wait_secs).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    async fn send(app: &axum::Router, req: Request<Body>) -> (StatusCode, serde_json::Value) {
        let resp = app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap_or_default())
    }

    fn post(uri: &str, headers: &[(&str, &str)], body: serde_json::Value) -> Request<Body> {
        let mut b = Request::builder().uri(uri).method("POST").header("X-AuthKey", "test-secret-key").header("Content-Type", "application/json");
        for (k, v) in headers {
            b = b.header(*k, *v);
        }
        b.body(Body::from(body.to_string())).unwrap()
    }

    // A container agent sends its name and no signature: its token is the proof, so the request names it.
    #[tokio::test]
    async fn a_container_agent_is_named_by_its_token_without_a_signature() {
        let state = crate::server::tests::test_state();
        let uid = uuid::Uuid::new_v4().to_string();
        let slug = format!("boxed-{}", uuid::Uuid::new_v4().simple());
        let mut def = crate::backend::storage::agents::test_agent_def(&uid, &slug, "claude", "agent", 1, "");
        def.slug = slug.clone();
        state.mstore.agent_def_insert(&mut def).unwrap();
        let block = uuid::Uuid::new_v4().to_string();
        state.reactive_handler.register_agent_full(&slug, &block, None, 1, Some(&slug), Some(&uid), "test.widgets").unwrap();
        let auth = agentmux_common::api_types::UiAutomationAuth { agent_id: slug.clone(), ts_secs: 0, sig: String::new() };
        let caller = crate::server::caller::Caller::Agent { uid };
        assert_eq!(asking_agent(&state, Some(&caller), Some(&auth)), (slug, Some(block)));
        assert_eq!(asking_agent(&state, None, Some(&auth)).1, None, "without the token, an unsigned name proves nothing");
    }

    // §10: an agent's install waits for the user; its auth key can't answer
    // for them, only the host can, and the agent then hears "installed".
    #[tokio::test]
    async fn an_agents_install_waits_for_the_users_answer_through_the_host() {
        let tmp = tempfile::tempdir().unwrap();
        packages::WidgetPackages::for_tests();
        let src = tmp.path().join("src").join("acme.agentmade");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(
            src.join("widget.json"),
            json!({ "manifestVersion": 1, "id": "acme.agentmade", "name": "Made by an agent", "version": "1.0.0", "kind": "sandboxed",
                    "permissions": ["storage"], "contributes": { "panes": [{ "name": "main" }] } })
                .to_string(),
        )
        .unwrap();
        std::fs::write(src.join("index.html"), "<p>hi</p>").unwrap();

        let state = crate::server::tests::test_state();
        *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: "host-ipc-token".into() });
        let app = crate::server::build_router(state);

        let install = {
            let app = app.clone();
            let path = src.to_string_lossy().into_owned();
            tokio::spawn(async move {
                // A name in the body is ignored: only a signed identity names the agent.
                send(&app, post("/api/v1/widgets/install", &[], json!({ "path": path, "agent": "AgentMux", "wait_secs": 20 }))).await
            })
        };
        // The request shows up for the user.
        let mut req = None;
        for _ in 0..100 {
            req = requests::requests().list().into_iter().find(|r| r.id == "acme.agentmade");
            if req.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let req = req.expect("the install asks the user");
        assert_eq!(req.agent, "Something on this computer (not a verified agent)");
        assert_eq!(req.permissions, ["storage".to_string()]);
        // Only the host can answer for the user.
        let decision = json!({ "id": "acme.agentmade", "hash": req.hash, "decision": "approve", "kind": req.kind, "permissions": req.permissions });
        let (s, _) = send(&app, post("/api/v1/host/widget_approval", &[], decision.clone())).await;
        assert_eq!(s, StatusCode::FORBIDDEN);
        assert!(!install.is_finished(), "still waiting");
        let (s, _) = send(&app, post("/api/v1/host/widget_approval", &[("X-Host-Token", "host-ipc-token")], decision)).await;
        assert_eq!(s, StatusCode::OK);
        let (s, body) = install.await.unwrap();
        assert_eq!(s, StatusCode::OK, "{body}");
        assert_eq!(body["status"], "installed");
        assert_eq!(body["views"], json!(["ext:acme.agentmade/main"]));
        // By then the list says so too, for the agent's next step, OpenWidget.
        let listed = packages::service().unwrap().list().into_iter().find(|p| p.id == "acme.agentmade").unwrap();
        assert_eq!(listed.state, WidgetState::Approved);
        assert!(requests::requests().list().iter().all(|r| r.id != "acme.agentmade"));
    }
    // A container agent installs from its `/workspace` (a folder of the host's) and from nowhere else on the host.
    #[tokio::test]
    async fn a_container_agent_installs_only_from_its_workspace() {
        packages::WidgetPackages::for_tests();
        let tmp = tempfile::tempdir().unwrap();
        let (ws, outside) = (tmp.path().join("ws"), tmp.path().join("outside"));
        std::fs::create_dir_all(ws.join("mine")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let state = crate::server::tests::test_state();
        let mut meta = crate::backend::obj::MetaMapType::new();
        meta.insert("cmd:cwd".to_string(), json!(ws.to_string_lossy()));
        let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), meta, ..Default::default() };
        state.mstore.insert(&mut block).unwrap();
        let token = crate::backend::container::credential::token_for_block(&block.oid, Some("agent-tok"));
        let app = crate::server::build_router(state);
        let install = |path: String| {
            let app = app.clone();
            let token = token.clone();
            async move {
                let req = Request::builder()
                    .uri("/api/v1/widgets/install")
                    .method("POST")
                    .header("X-AuthKey", token)
                    .header("Content-Type", "application/json")
                    .body(Body::from(json!({ "path": path }).to_string()))
                    .unwrap();
                send(&app, req).await
            }
        };
        let (status, body) = install(outside.to_string_lossy().into_owned()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert!(body.to_string().contains("under /workspace"), "{body}");
        // Nor can it ask to install a pack, even one in its workspace.
        std::fs::create_dir_all(ws.join("desk")).unwrap();
        std::fs::write(ws.join("desk").join("pack.yaml"), "manifestVersion: 1\n").unwrap();
        let (status, body) = install("/workspace/desk".to_string()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert!(body.to_string().contains("container agent"), "{body}");
        // Its own name for the folder reaches the install itself, which finds no widget in it.
        let (status, body) = install("/workspace/mine".to_string()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
}

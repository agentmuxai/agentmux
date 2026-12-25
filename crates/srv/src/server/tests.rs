// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use tower::ServiceExt;
use crate::server::lan_gate::test_support::LanSigned as _;

use crate::backend::reactive as backend_reactive;
use crate::backend::wconfig;

// Tests that need the whole server (its router and state) but belong to a module below it.
mod agent_move_here_tests;
mod container_listener_tests;
mod listener_itest;
mod memory_history_search_tests;
mod tower_peers_tests;
mod turn_itest;
pub(crate) mod two_srv;
mod two_srv_attachment_tests;
mod two_srv_audit_tests;
mod two_srv_canary_tests;
mod two_srv_computer_tests;
mod two_srv_history_tests;
mod two_srv_identity_tests;
mod two_srv_pending_tests;
mod two_srv_watching_tests;
mod two_srv_signed_open_tests;
mod two_srv_tests;
mod two_srv_viewer_client_tests;
mod two_srv_viewer_pane_tests;

/// A token for the agent whose slug is `name`, creating its row on first use:
/// what a test attaches to a request that acts for an agent.
pub(crate) fn token_for(state: &AppState, name: &str) -> String {
    let uid = format!("uid-{name}");
    if !matches!(state.mstore.agent_names_by_id(&uid), Ok(Some(_))) {
        let mut def = crate::backend::storage::agents::test_agent_def(&uid, name, "claude", "agent", 1, "");
        def.slug = name.to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
    }
    state.mstore.attach_token_index().unwrap();
    state.mstore.agent_token_ensure(&uid).unwrap()
}

/// The agent a request body acts as: its `agent_id`, else who filed it.
pub(crate) fn actor_in(body: &serde_json::Value) -> String {
    ["agent_id", "created_by"].iter().find_map(|k| body[k].as_str().filter(|s| !s.is_empty())).unwrap_or("tester").to_string()
}

/// The token of an agent registered on the pane `block_id`, as a shell call's own agent proves itself.
pub(crate) fn token_on_block(state: &AppState, block_id: &str) -> String {
    let name = format!("shellcaller-{block_id}");
    let token = token_for(state, &name);
    let uid = format!("uid-{name}");
    let _ = backend_reactive::get_global_handler().register_agent_full(&name, block_id, None, 0, Some(&name), Some(&uid), "test.shell");
    token
}

/// Run a command through the reducer and write what it emitted to the store, as a handler does:
/// how a test makes a workspace, a tab or a pane the way the app does. Returns the events.
pub(crate) async fn dispatch_apply(state: &AppState, cmd: agentmux_common::ipc::Command) -> Vec<agentmux_common::ipc::Event> {
    let events = crate::server::service::dispatch_to_reducer(state, cmd).await;
    for event in &events {
        crate::persist_subscriber::apply_event_to_mstore(event, &state.mstore).unwrap();
    }
    events
}

/// Create a workspace through the reducer and return its id.
pub(crate) async fn seed_workspace(state: &AppState, name: &str) -> String {
    let events = dispatch_apply(state, agentmux_common::ipc::Command::CreateWorkspace { name: name.into() }).await;
    events
        .iter()
        .find_map(|e| match e {
            agentmux_common::ipc::Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap()
}

/// Create a tab in `workspace_id` through the reducer and return its id.
pub(crate) async fn seed_tab(state: &AppState, workspace_id: &str, name: &str) -> String {
    let events = dispatch_apply(
        state,
        agentmux_common::ipc::Command::CreateTab { workspace_id: workspace_id.into(), name: name.into() },
    )
    .await;
    events
        .iter()
        .find_map(|e| match e {
            agentmux_common::ipc::Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap()
}

/// Create a block in `tab_id` through the reducer and return its id.
pub(crate) async fn seed_block(state: &AppState, tab_id: &str, meta: serde_json::Value) -> String {
    let events = dispatch_apply(
        state,
        agentmux_common::ipc::Command::CreateBlock { tab_id: tab_id.into(), meta },
    )
    .await;
    events
        .iter()
        .find_map(|e| match e {
            agentmux_common::ipc::Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
            _ => None,
        })
        .unwrap()
}

/// Seed a workspace + tab + block and return their ids.
pub(crate) async fn seed_workspace_tab_block(
    state: &AppState,
    workspace_name: &str,
    tab_name: &str,
    meta: serde_json::Value,
) -> (String, String, String) {
    let ws_id = seed_workspace(state, workspace_name).await;
    let tab_id = seed_tab(state, &ws_id, tab_name).await;
    let block_id = seed_block(state, &tab_id, meta).await;
    (ws_id, tab_id, block_id)
}

pub(crate) fn test_state() -> AppState {
    // A test that saves to the Vault must never reach the machine's keychain: with no key read yet, the first save makes
    // the real Vault key there, trusted only by that test binary, and the person's own AgentMux cannot read it.
    crate::backend::vault::seal::use_test_key();
    // The store, file store, event bus and broker come from the core fixture, which core tests use
    // by themselves. This one store backs mstore/id_store/identity_store below and carries both
    // schemas (see `core_parts`).
    let crate::test_support::CoreParts { mstore, filestore, event_bus, broker, srv_state } = crate::test_support::core_parts();
    let reactive_handler = backend_reactive::get_global_handler();
    let poller = Arc::new(Poller::new(
        backend_reactive::PollerConfig {
            muxbus_url: None,
            muxbus_token: None,
            poll_interval_secs: 30,
        },
        reactive_handler,
    ));

    let config_watcher = Arc::new(wconfig::ConfigState::new());

    let process_tracker = Arc::new(
        crate::backend::process_tracker::registry::AgentProcessRegistry::new(Some(broker.clone())),
    );
    let process_broker = Arc::new(crate::broker::ProcessBroker::new(Some(broker.clone())));
    let fs_watch_pool = crate::backend::fs_watch::FsWatchPool::new();

    AppState {
        auth_key: "test-secret-key".to_string(),
        lan_key: "test-lan-key".to_string(),
        boot_id: std::sync::Arc::from("test-boot"),
        version: "0.28.20".to_string(),
        hostname: "test-host".to_string(),
        app_path: String::new(),
        mstore: mstore.clone(),
        shared_store: None,
        move_staging: None,
        id_store: mstore.clone(),
        // Aliased to `mstore` on purpose — a lot of existing setup code seeds
        // through one store and reads through another. See the
        // `apply_identity_schema_for_tests` call above for why that single
        // store now carries the identity schema too.
        identity_store: mstore.clone(),
        work_store: mstore.clone(),
        cron_store: None,
        filestore,
        global_transcript_store: None,
        event_bus: event_bus.clone(),
        broker: broker.clone(),
        reactive_handler,
        poller,
        config_watcher,
        messagebus: Arc::new(crate::backend::messagebus::MessageBus::new()),
        http_client: reqwest::Client::new(),
        local_http_client: crate::http_client::local_client_with(|b| b),
        host_ipc: Arc::new(tokio::sync::Mutex::new(None)),
        host_reg_secret: Some("test-host-reg-secret".to_string()),
        local_web_url: String::new(),
        subagent_watcher: Arc::new(crate::backend::subagent_watcher::SubagentWatcher::new(event_bus.clone(), mstore.clone(), mstore.clone(), mstore.clone())),
        history_service: Arc::new(crate::backend::history::HistoryService::new()),
        lan_discovery: Arc::new(crate::backend::lan::discovery::LanDiscoveryController::new(
            "test-instance".to_string(),
            "test-host".to_string(),
            "0.28.20".to_string(),
            0,
            event_bus.clone(),
            String::new(),
        )),
        lan_listeners: Arc::new(crate::backend::lan::listeners::LanListenerSupervisor::new(0, 0)),
        fleet_feed: Arc::new(crate::backend::fleet_feed::FleetFeed::new(
            "test-host".to_string(),
            "test-channel".to_string(),
            "0.28.20".to_string(),
        )),
        viewer: crate::backend::viewer::ViewerService::new(None, &broker),
        lsp_supervisor: Arc::new(crate::backend::lsp::LspSupervisor::new(event_bus.clone())),
        process_tracker,
        process_broker,
        dock_snapshots: Arc::new(crate::backend::dock_snapshot::DockSnapshotCache::new()),
        narrated_events: Arc::new(crate::backend::narrated_events::NarratedEvents::new()),
        // Phase E.2c.2 — workspace RPC dispatches through reducer.
        // Tests get fresh state + a dummy broadcast bus.
        srv_state,
        srv_events_tx: tokio::sync::broadcast::channel::<agentmux_common::ipc::Event>(64).0,
        saga_id_alloc: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        // Saga durability (PR 1) — in-memory log so tests stay
        // hermetic. Production opens a file under the data dir.
        saga_log: Arc::new(crate::sagas::log::SagaLog::open_in_memory().unwrap()),
        auth_session_manager: Arc::new(crate::identity::auth_session::AuthSessionManager::new()),
        install_sessions: crate::server::install_handlers::InstallSessionRegistry::new(),
        container_manager: Arc::new(crate::backend::container::ContainerRuntimeHandle::disabled()),
        dev_proxy: crate::backend::dev_proxy::DevProxyRegistry::new(),
        shell_sessions: crate::backend::shell_node::ShellSessionRegistry::new(),
        cron_scheduler: crate::backend::cron::CronScheduler::new(
            None,
            reqwest::Client::new(),
            String::new(),
            "test-secret-key".to_string(),
            broker.clone(),
        ),
        editor_file_watcher: crate::backend::editor_file_watcher::EditorFileWatcher::new(
            fs_watch_pool.clone(),
            broker.clone(),
        ),
        media_file_watcher: crate::backend::media_file_watcher::MediaFileWatcher::new(
            fs_watch_pool.clone(),
            broker.clone(),
        ),
        files_watcher: crate::backend::files_watcher::FilesWatcher::new(
            fs_watch_pool.clone(),
            broker.clone(),
        ),
        fs_watch_pool: fs_watch_pool.clone(),
    }
}

fn test_router() -> Router {
    build_router(test_state())
}

/// A router and the token of the agent `name`, for the routes that act for an agent.
fn agent_router(name: &str) -> (Router, String) {
    let state = test_state();
    let token = token_for(&state, name);
    (build_router(state), token)
}

#[tokio::test]
async fn health_returns_200() {
    let app = test_router();
    let req = Request::builder()
        .uri("/")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["status"], "ok");
    assert_eq!(json["version"], "0.28.20");
}

/// `local_url` is always loopback, so `host.hostname` is the only field that
/// tells a client (e.g. the mobile app's discovery screen) which machine it is
/// actually talking to. Regression guard for it being dropped from the
/// response or never plumbed onto `AppState` — the state it was in before.
#[tokio::test]
async fn discovery_reports_host_hostname() {
    let app = test_router();
    let req = Request::builder()
        .uri("/agentmux/discovery")
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["host"]["hostname"], "test-host");
}

#[tokio::test]
async fn auth_rejects_bad_key() {
    let app = test_router();
    let req = Request::builder()
        .uri("/agentmux/service")
        .method("POST")
        .header("X-AuthKey", "wrong-key")
        .header("Content-Type", "application/json")
        .body(Body::from(r#"{"service":"client","method":"GetClientData"}"#))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn auth_rejects_missing_key() {
    let app = test_router();
    let req = Request::builder()
        .uri("/agentmux/service")
        .method("POST")
        .header("Content-Type", "application/json")
        .body(Body::from(r#"{"service":"client","method":"GetClientData"}"#))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn auth_accepts_valid_header() {
    let app = test_router();
    let req = Request::builder()
        .uri("/agentmux/service")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(
            r#"{"service":"client","method":"GetClientData"}"#,
        ))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(json["success"].as_bool().unwrap());
}

#[tokio::test]
async fn auth_rejects_query_param_on_http_routes() {
    // 2026-05-11 audit (C3): the query-string `?authkey=` fallback
    // bypassed CORS preflight and leaked into logs / history. Only
    // /ws still honors it (browsers can't set headers on WS upgrade).
    let app = test_router();
    let req = Request::builder()
        .uri("/agentmux/service?authkey=test-secret-key")
        .method("POST")
        .header("Content-Type", "application/json")
        .body(Body::from(
            r#"{"service":"client","method":"GetClientData"}"#,
        ))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn reactive_routes_require_auth_unauthenticated() {
    // Audit C1/C2 fix: /agentmux/reactive/* used to skip auth on the
    // "localhost is trusted" assumption. It isn't — same-host CSRF
    // via the permissive CORS layer could drive inject + poller-config.
    // These routes now require X-AuthKey. The previous test
    // (`reactive_routes_skip_auth`) asserted the bug; this one asserts
    // the fix.
    let app = test_router();
    let req = Request::builder()
        .uri("/agentmux/reactive/agents")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn reactive_routes_accept_valid_authkey() {
    let app = test_router();
    let req = Request::builder()
        .uri("/agentmux/reactive/agents")
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn cors_reflects_loopback_origin() {
    let app = test_router();
    let req = Request::builder()
        .method(Method::OPTIONS)
        .uri("/")
        .header("Origin", "http://localhost:5173")
        .header("Access-Control-Request-Method", "GET")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    // 2026-05-11 audit (C3): reflect only loopback origins.
    let allow = resp
        .headers()
        .get("access-control-allow-origin")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert_eq!(allow, "http://localhost:5173");
}

#[tokio::test]
async fn cors_rejects_non_loopback_origin() {
    let app = test_router();
    let req = Request::builder()
        .method(Method::OPTIONS)
        .uri("/")
        .header("Origin", "https://attacker.example")
        .header("Access-Control-Request-Method", "GET")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    // Predicate denial means no Access-Control-Allow-Origin header is
    // emitted; browsers will block the cross-origin request as a result.
    assert!(resp
        .headers()
        .get("access-control-allow-origin")
        .is_none());
}

#[tokio::test]
async fn cors_exposes_zonefileinfo_header_to_cross_origin_callers() {
    // SPEC_TERMINAL_SCROLLBACK_PERSISTENCE_2026_07_23.md §2.1 follow-up —
    // without `expose_headers`, a cross-origin fetch() can't read
    // X-ZoneFileInfo even when the server sends it: `Response.headers.get()`
    // silently returns null for any header not in this list, indistinguishable
    // from the server never having sent it at all. Checked on an actual
    // response (not the OPTIONS preflight — Access-Control-Expose-Headers is
    // a real-response header per the CORS spec, preflight only negotiates
    // allowed methods/headers for the request itself).
    let app = test_router();
    let req = Request::builder()
        .method(Method::GET)
        .uri("/agentmux/file?zoneid=nonexistent&name=term")
        .header("Origin", "http://localhost:5173")
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    let expose = resp
        .headers()
        .get("access-control-expose-headers")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        expose.to_lowercase().contains("x-zonefileinfo"),
        "expected X-ZoneFileInfo in Access-Control-Expose-Headers, got {:?}",
        expose
    );
    assert!(
        expose.to_lowercase().contains("x-zonefileoffset"),
        "expected X-ZoneFileOffset in Access-Control-Expose-Headers, got {:?}",
        expose
    );
}

// SPEC_AGENT_PANE_RICH_OUTPUT_2026_09_27.md §5: a video poster reads its file's
// first bytes with `Range`. The request also carries X-AuthKey, so it's
// preflighted: `Range` must be an allowed request header, or the browser
// refuses the GET before it's sent.
#[tokio::test]
async fn cors_preflight_allows_the_range_request_header() {
    let app = test_router();
    let req = Request::builder()
        .method(Method::OPTIONS)
        .uri("/agentmux/stream-local-file?path=x")
        .header("Origin", "http://localhost:5173")
        .header("Access-Control-Request-Method", "GET")
        .header("Access-Control-Request-Headers", "x-authkey,range")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    let allowed = resp
        .headers()
        .get("access-control-allow-headers")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();
    assert!(allowed.contains("range"), "expected range in Access-Control-Allow-Headers, got {allowed:?}");
}

// The Markdown preview keeps a local image's bytes and revalidates them with the ETag `stream-local-file` sent. The CEF
// frontend is cross-origin from srv in production, so the validator must be exposed (or `headers.get("ETag")` is null
// and the cache never revalidates) and `If-None-Match` allowed on the preflighted conditional request.
#[tokio::test]
async fn cors_exposes_the_file_etag_and_allows_if_none_match() {
    let app = test_router();
    // `expose_headers` is set on the layer, so any cross-origin response carries the list.
    let req = Request::builder()
        .method(Method::GET)
        .uri("/agentmux/file?zoneid=nonexistent&name=term")
        .header("Origin", "http://localhost:5173")
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let expose = resp
        .headers()
        .get("access-control-expose-headers")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();
    assert!(expose.contains("etag"), "expected etag in Access-Control-Expose-Headers, got {expose:?}");

    let req = Request::builder()
        .method(Method::OPTIONS)
        .uri("/agentmux/stream-local-file?path=x")
        .header("Origin", "http://localhost:5173")
        .header("Access-Control-Request-Method", "GET")
        .header("Access-Control-Request-Headers", "x-authkey,if-none-match")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    let allowed = resp
        .headers()
        .get("access-control-allow-headers")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();
    assert!(
        allowed.contains("if-none-match"),
        "expected if-none-match in Access-Control-Allow-Headers, got {allowed:?}"
    );
}

// Codex P2 on #4073: the frontend reads a ranged file's total size from
// `Content-Range`, which isn't CORS-safelisted, so it must be exposed like
// X-ZoneFileInfo or `Response.headers.get()` returns null.
// A file nobody has saved yet (a terminal's output for a pane just opened) is no error to the browser: it answers 204, and the web client
// reads that as "no file". A 404 is logged in the console as a failed load.
#[tokio::test]
async fn a_file_not_saved_yet_is_answered_204_not_404() {
    let app = test_router();
    for name in ["cache%3Aterm%3Afull", "term&offset=0"] {
        let req = Request::builder()
            .method(Method::GET)
            .uri(format!("/agentmux/file?zoneid=nonexistent&name={name}"))
            .header("X-AuthKey", "test-secret-key")
            .body(Body::empty())
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::NO_CONTENT, "{name}");
    }
}

#[tokio::test]
async fn cors_exposes_content_range_to_cross_origin_callers() {
    let app = test_router();
    let req = Request::builder()
        .method(Method::GET)
        .uri("/agentmux/file?zoneid=nonexistent&name=term")
        .header("Origin", "http://localhost:5173")
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    let expose = resp
        .headers()
        .get("access-control-expose-headers")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();
    assert!(expose.contains("content-range"), "expected Content-Range in Access-Control-Expose-Headers, got {expose:?}");
}

#[tokio::test]
async fn service_get_client_data() {
    let app = test_router();
    let req = Request::builder()
        .uri("/agentmux/service")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(
            r#"{"service":"client","method":"GetClientData"}"#,
        ))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(json["success"].as_bool().unwrap());
    assert!(json["data"]["oid"].is_string());
    assert!(json["data"]["windowids"].is_array());
}

#[tokio::test]
async fn service_list_workspaces() {
    let app = test_router();
    let req = Request::builder()
        .uri("/agentmux/service")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(
            r#"{"service":"workspace","method":"ListWorkspaces"}"#,
        ))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(json["success"].as_bool().unwrap());
    assert!(json["data"].is_array());
}

#[tokio::test]
async fn service_unknown_method_returns_error() {
    let app = test_router();
    let req = Request::builder()
        .uri("/agentmux/service")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(
            r#"{"service":"foo","method":"Bar"}"#,
        ))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    // success=false is skipped by serde (skip_serializing_if), so it's null
    assert!(!json["success"].as_bool().unwrap_or(false));
    assert!(json["error"].as_str().unwrap().contains("unknown"));
}

// ── UI automation (SPEC_AGENT_UI_AUTOMATION_CLICK_SCREENSHOT_2026_08_18) ───

/// Minimal fake `/agentmux/browser/*` responder — returns `response_body`
/// verbatim for any request whose `Authorization: Bearer <token>` matches
/// `expect_bearer`, otherwise a canned unauthorized error. Enough to drive
/// the srv-side proxy handlers without a real CEF host.
async fn spawn_fake_browser_api(response_body: &'static str, expect_bearer: &'static str) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else { return };
            let expected_auth = format!("Bearer {expect_bearer}");
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let mut buf = [0u8; 4096];
                let Ok(n) = stream.read(&mut buf).await else { return };
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.contains(&expected_auth) {
                    response_body
                } else {
                    r#"{"ok":false,"error":"unauthorized"}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });
    port
}

#[tokio::test]
async fn host_ipc_register_sets_state() {
    let app = test_router();
    let req = Request::builder()
        .uri("/agentmux/service")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(
            r#"{"service":"host_ipc","method":"Register","args":[9999,"tok-123","test-host-reg-secret"]}"#,
        ))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(json["success"].as_bool().unwrap());
}

// Regression test for a P0 flagged in review (reagent, 2026-08-19, PR #2662,
// second re-review round): the conflicting-registration liveness check
// above only helps once `state.host_ipc` already holds something to probe.
// At every srv startup — and the window after any `restart_backend` before
// the host re-registers — `state.host_ipc` is `None`, so there was nothing
// to compare against and ANY caller won the race outright. An attacker
// agent could register first, then stand up its own always-200 `/health`
// responder to permanently defeat the liveness check on every future
// legitimate registration too. Fixed with `AGENTMUX_HOST_REG_SECRET`, a
// credential never given to agents — this test proves a caller without it
// cannot win even in the `None` state the earlier fix couldn't cover.
#[tokio::test]
async fn host_ipc_register_rejects_without_the_matching_secret_even_when_state_is_none() {
    let app = test_router(); // state.host_ipc starts None, host_reg_secret = "test-host-reg-secret"
    let no_secret = Request::builder()
        .uri("/agentmux/service")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(
            r#"{"service":"host_ipc","method":"Register","args":[9999,"attacker-token"]}"#,
        ))
        .unwrap();
    let resp = app.clone().oneshot(no_secret).await.unwrap();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(
        !json["success"].as_bool().unwrap_or(false),
        "a caller with no secret at all must be rejected, even against an empty state.host_ipc"
    );

    let wrong_secret = Request::builder()
        .uri("/agentmux/service")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(
            r#"{"service":"host_ipc","method":"Register","args":[9999,"attacker-token","not-the-real-secret"]}"#,
        ))
        .unwrap();
    let resp = app.oneshot(wrong_secret).await.unwrap();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(
        !json["success"].as_bool().unwrap_or(false),
        "a caller with the wrong secret must be rejected, even against an empty state.host_ipc"
    );
}

// Companion to the above: if srv itself was never given a secret to check
// against (a config/spawn bug rather than an attack), it must fail closed
// — reject every registration — rather than silently accepting the first
// caller as trusted.
#[tokio::test]
async fn host_ipc_register_rejects_everything_when_srv_has_no_secret_configured() {
    let mut state = test_state();
    state.host_reg_secret = None;
    let app = build_router(state);

    let req = Request::builder()
        .uri("/agentmux/service")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(
            r#"{"service":"host_ipc","method":"Register","args":[9999,"tok-123","anything"]}"#,
        ))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(
        !json["success"].as_bool().unwrap_or(false),
        "srv with no host_reg_secret configured must reject every registration attempt"
    );
}

// Regression test for a P0 flagged in review (reagent, 2026-08-19, PR #2662):
// `host_ipc.Register` unconditionally overwrote `state.host_ipc` with
// whatever the caller supplied. Every route on `/agentmux/service` shares
// ONE instance-wide `X-AuthKey` — including agent-spawned processes, which
// can read that key from their own environment via a shell command — so
// any agent could re-register a fake port/token and silently redirect
// every other agent's UIScreenshot/UIClick/UIQuery to an attacker-controlled
// endpoint for the rest of the session. Fixed: a conflicting re-registration
// is rejected UNLESS the currently-registered host is unreachable at its
// own /health route (see host_ipc.rs's handle_register for why an
// unconditional reject was ALSO wrong — it broke real crash-restart
// recovery, reagent P1 re-review same PR). This test uses a live fake
// server for the first registration so the liveness probe genuinely finds
// it alive; `host_ipc_register_recovers_when_old_host_is_unreachable`
// below covers the opposite (dead old host) case.
#[tokio::test]
async fn host_ipc_register_rejects_a_conflicting_second_registration_while_old_host_is_alive() {
    let state = test_state();
    let alive_port = spawn_fake_browser_api(r#"{"ok":true,"data":{}}"#, "irrelevant").await;
    let app = build_router(state);

    let first = Request::builder()
        .uri("/agentmux/service")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(format!(
            r#"{{"service":"host_ipc","method":"Register","args":[{alive_port},"real-host-token","test-host-reg-secret"]}}"#
        )))
        .unwrap();
    let resp = app.clone().oneshot(first).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(json["success"].as_bool().unwrap(), "first registration should succeed");

    // A spoofed re-registration with DIFFERENT credentials, while the real
    // host (alive_port) is STILL alive and responding — the attack reagent
    // flagged. Carries the correct secret (an agent could never actually
    // supply this — see the secret-gate tests above; this test isolates the
    // liveness-conflict check specifically) so it reaches that check and is
    // rejected there, not merely at the secret gate.
    let spoof = Request::builder()
        .uri("/agentmux/service")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(
            r#"{"service":"host_ipc","method":"Register","args":[6666,"attacker-token","test-host-reg-secret"]}"#,
        ))
        .unwrap();
    let resp = app.clone().oneshot(spoof).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(
        !json["success"].as_bool().unwrap_or(false),
        "a conflicting re-registration must be rejected while the old host is still alive"
    );

    // An IDENTICAL re-registration (e.g. a legitimate retry) is still a
    // harmless no-op, not an error — no liveness probe needed for this case.
    let retry = Request::builder()
        .uri("/agentmux/service")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(format!(
            r#"{{"service":"host_ipc","method":"Register","args":[{alive_port},"real-host-token","test-host-reg-secret"]}}"#
        )))
        .unwrap();
    let resp = app.oneshot(retry).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(
        json["success"].as_bool().unwrap(),
        "an identical re-registration should be accepted as a no-op"
    );
}

// The crash-restart recovery path reagent's re-review specifically called
// out: the OLD registration points at a host that's no longer reachable
// (crashed; the launcher relaunched just the host per its Job Object
// sibling design, with a fresh ipc_port/ipc_token). The new registration
// must be accepted, not permanently rejected.
#[tokio::test]
async fn host_ipc_register_recovers_when_old_host_is_unreachable() {
    // A port nothing is listening on: bind then immediately drop the
    // listener, so the OS won't hand this port to anything else for the
    // duration of this fast test, and a connection attempt reliably fails
    // fast (loopback connection-refused) rather than hanging.
    let dead_port = {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        listener.local_addr().unwrap().port()
    };

    let state = test_state();
    *state.host_ipc.lock().await = Some(HostIpc {
        port: dead_port,
        token: "stale-token".to_string(),
    });
    let app = build_router(state);

    let recovery = Request::builder()
        .uri("/agentmux/service")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(
            r#"{"service":"host_ipc","method":"Register","args":[7777,"relaunched-host-token","test-host-reg-secret"]}"#,
        ))
        .unwrap();
    let resp = app.oneshot(recovery).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(
        json["success"].as_bool().unwrap(),
        "a re-registration must be accepted once the previously-registered host is unreachable"
    );
}

/// Mint a jekt key for a fresh, uniquely-named test agent, register it
/// with the global `ReactiveHandler` under a fresh unique block_id (the
/// `block_id_hint` is just a readable label, uuid-suffixed for real
/// uniqueness), and return a valid `{agent_id, ts_secs, sig}` JSON
/// fragment for it. Both agent_id AND block_id must be unique per call
/// (not just agent_id) — `ReactiveHandler` is a process-global singleton
/// shared by every test in this binary, and two tests registering
/// different agents under the SAME literal block_id raced each other
/// (confirmed flaky under `cargo test`'s default parallelism, though
/// deterministic in isolation) until this was unique per call too.
fn signed_ui_auth(state: &AppState, block_id_hint: &str) -> (String, serde_json::Value) {
    let unique = uuid::Uuid::new_v4();
    let agent_id = format!("test-agent-{unique}");
    let block_id = format!("{block_id_hint}-{unique}");
    let key = state.mstore.agent_jekt_key_ensure(&agent_id).unwrap();
    crate::backend::reactive::handler::get_global_handler()
        .register_agent(&agent_id, &block_id, None)
        .unwrap();
    let ts_secs = agentmux_common::time::now_secs();
    let sig = agentmux_common::jekt_sign::sign_jekt(
        &key,
        "ui-automation-identity",
        &agent_id,
        "__srv__",
        ts_secs,
        "",
    );
    (
        agent_id.clone(),
        serde_json::json!({ "agent_id": agent_id, "ts_secs": ts_secs, "sig": sig }),
    )
}

#[tokio::test]
async fn ui_click_requires_host_registration_first() {
    let state = test_state();
    let (_agent_id, auth) = signed_ui_auth(&state, "b1");
    let mut body = auth;
    body["selector"] = serde_json::json!("button");
    let app = build_router(state);

    let req = Request::builder()
        .uri("/api/v1/ui/click")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
}

// ── RegisterDevServer (SPEC_NATIVE_CONTAINER_DEV_PROXY_2026_09_19.md) ──────

#[tokio::test]
async fn register_dev_server_rejects_an_unsigned_request() {
    let app = test_router();
    let req = Request::builder()
        .uri("/api/v1/agent/dev_server/register")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(
            r#"{"agent_id":"nobody","ts_secs":9999999999,"sig":"forged","project":"pulse","port":3000}"#,
        ))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn register_dev_server_rejects_an_empty_project_before_touching_docker() {
    let state = test_state();
    let (_agent_id, auth) = signed_ui_auth(&state, "b1");
    let mut body = auth;
    body["project"] = serde_json::json!("   ");
    body["port"] = serde_json::json!(3000);
    let app = build_router(state);

    let req = Request::builder()
        .uri("/api/v1/agent/dev_server/register")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn register_dev_server_rejects_a_non_hostname_safe_project_before_touching_docker() {
    // reagent P2, PR #3439: a `project` that isn't a valid DNS label
    // (contains '.', whitespace, etc.) must 400 clearly instead of
    // registering successfully and handing back a URL that can never
    // actually route.
    let state = test_state();
    let (_agent_id, auth) = signed_ui_auth(&state, "b1");
    let mut body = auth;
    body["project"] = serde_json::json!("pulse.app");
    body["port"] = serde_json::json!(3000);
    let app = build_router(state);

    let req = Request::builder()
        .uri("/api/v1/agent/dev_server/register")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn register_dev_server_rejects_a_zero_port() {
    let state = test_state();
    let (_agent_id, auth) = signed_ui_auth(&state, "b1");
    let mut body = auth;
    body["project"] = serde_json::json!("pulse");
    body["port"] = serde_json::json!(0);
    let app = build_router(state);

    let req = Request::builder()
        .uri("/api/v1/agent/dev_server/register")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

/// `test_state()` wires a `disabled()` `ContainerRuntimeHandle` (no real
/// Docker) — confirms a well-formed, correctly signed request still fails
/// cleanly (503, not a panic or a 200 with a bogus address) when Docker
/// itself isn't available. The real-Docker path (network attach, IP
/// resolution, and registration reaching the routing table) is covered by
/// `backend::container::tests::itest_dev_proxy_network_attach_and_ip_resolution`
/// (Docker-gated, `#[ignore]`) and `backend::dev_proxy::tests`' in-process
/// HTTP-through-proxy test.
#[tokio::test]
async fn register_dev_server_requires_docker_available() {
    let state = test_state();
    let (_agent_id, auth) = signed_ui_auth(&state, "b1");
    let mut body = auth;
    body["project"] = serde_json::json!("pulse");
    body["port"] = serde_json::json!(3000);
    let app = build_router(state);

    let req = Request::builder()
        .uri("/api/v1/agent/dev_server/register")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn ui_click_rejects_an_unsigned_request() {
    let app = test_router();
    let req = Request::builder()
        .uri("/api/v1/ui/click")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(
            r#"{"agent_id":"nobody","ts_secs":9999999999,"sig":"forged","selector":"button"}"#,
        ))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

// The exact attack this fix closes (reagent + Codex, PR #2662, 2026-08-19):
// an agent that reads the shared X-AuthKey from its own environment claims
// to BE a different agent (whose pane it wants to read/click), but signs
// with its OWN key (it can never have another agent's key). Must be
// rejected — `agent_a`'s valid signature over `agent_a`'s own identity
// does not verify against `agent_b`'s claimed identity, regardless of the
// host being registered and ready to serve a legitimate request.
#[tokio::test]
async fn ui_click_rejects_a_forged_agent_identity() {
    let state = test_state();
    let port = spawn_fake_browser_api(r#"{"ok":true,"data":{}}"#, "tok-abc").await;
    *state.host_ipc.lock().await = Some(HostIpc {
        port,
        token: "tok-abc".to_string(),
    });

    // Victim: a real agent with its own key and pane.
    let (victim_agent_id, _victim_auth) = signed_ui_auth(&state, "victim-block");

    // Attacker: mints its OWN key/registration, then signs with ITS OWN
    // key but substitutes the VICTIM's agent_id into the request — exactly
    // what a bypassing agent would try after reading the victim's agent_id
    // from e.g. Layout()/DiscoverAgents().
    let (_attacker_agent_id, attacker_auth) = signed_ui_auth(&state, "attacker-block");
    let mut forged = attacker_auth;
    forged["agent_id"] = serde_json::json!(victim_agent_id);
    forged["selector"] = serde_json::json!("button");

    let app = build_router(state);
    let req = Request::builder()
        .uri("/api/v1/ui/click")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(forged.to_string()))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::UNAUTHORIZED,
        "a signature valid for the attacker's own identity must not verify for a different claimed agent_id"
    );
}

#[tokio::test]
async fn ui_click_proxies_to_host_after_registration() {
    let state = test_state();
    let port = spawn_fake_browser_api(r#"{"ok":true,"data":{}}"#, "tok-abc").await;
    *state.host_ipc.lock().await = Some(HostIpc {
        port,
        token: "tok-abc".to_string(),
    });
    let (_agent_id, auth) = signed_ui_auth(&state, "b1");
    let mut body = auth;
    body["selector"] = serde_json::json!("button");
    let app = build_router(state);

    let req = Request::builder()
        .uri("/api/v1/ui/click")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["ok"], true);
}

#[tokio::test]
async fn ui_click_surfaces_a_host_side_error() {
    let state = test_state();
    let port = spawn_fake_browser_api(
        r#"{"ok":false,"error":"selector \"button\" matched no element"}"#,
        "tok-abc",
    )
    .await;
    *state.host_ipc.lock().await = Some(HostIpc {
        port,
        token: "tok-abc".to_string(),
    });
    let (_agent_id, auth) = signed_ui_auth(&state, "b1");
    let mut body = auth;
    body["selector"] = serde_json::json!("button");
    let app = build_router(state);

    let req = Request::builder()
        .uri("/api/v1/ui/click")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["ok"], false);
    assert!(json["error"].as_str().unwrap().contains("matched no element"));
}

#[tokio::test]
async fn ui_query_returns_host_matches() {
    let state = test_state();
    let port = spawn_fake_browser_api(
        r#"{"ok":true,"data":{"matches":[{"selector":"body > button:nth-of-type(1)","tag":"button","text":"Sign in","attrs":{},"rect":{"x":0,"y":0,"width":10,"height":10},"focused":false}]}}"#,
        "tok-abc",
    )
    .await;
    *state.host_ipc.lock().await = Some(HostIpc {
        port,
        token: "tok-abc".to_string(),
    });
    let (_agent_id, auth) = signed_ui_auth(&state, "b1");
    let mut body = auth;
    body["selector"] = serde_json::json!("button");
    let app = build_router(state);

    let req = Request::builder()
        .uri("/api/v1/ui/query")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["data"]["matches"][0]["text"], "Sign in");
}

// ── Browser-pane deep control (SPEC_AGENT_BROWSER_PANE_DEEP_CONTROL_2026_09_20) ──

#[tokio::test]
async fn ui_browser_navigate_proxies_to_host_after_registration() {
    let state = test_state();
    let port = spawn_fake_browser_api(r#"{"ok":true,"data":{"ok":true}}"#, "tok-abc").await;
    *state.host_ipc.lock().await = Some(HostIpc {
        port,
        token: "tok-abc".to_string(),
    });
    let (_agent_id, auth) = signed_ui_auth(&state, "b1");
    let mut body = auth;
    body["url"] = serde_json::json!("https://example.com");
    let app = build_router(state);

    let req = Request::builder()
        .uri("/api/v1/ui/browser/navigate")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["ok"], true);
}

/// The exact scenario the §3.1 fix in `browser_api::routes` exists for
/// (an agent whose own pane isn't a dedicated browser pane calling
/// `BrowserNavigate`): the CEF host rejects it with a clear error, and
/// this must surface intact through srv, not get swallowed or turned into
/// a generic 500.
#[tokio::test]
async fn ui_browser_navigate_surfaces_the_host_side_shared_target_rejection() {
    let state = test_state();
    let port = spawn_fake_browser_api(
        r#"{"ok":false,"error":"navigate: block \"b1\" is not a dedicated browser pane."}"#,
        "tok-abc",
    )
    .await;
    *state.host_ipc.lock().await = Some(HostIpc {
        port,
        token: "tok-abc".to_string(),
    });
    let (_agent_id, auth) = signed_ui_auth(&state, "b1");
    let mut body = auth;
    body["url"] = serde_json::json!("https://example.com");
    let app = build_router(state);

    let req = Request::builder()
        .uri("/api/v1/ui/browser/navigate")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["ok"], false);
    assert!(json["error"].as_str().unwrap().contains("not a dedicated browser pane"));
}

#[tokio::test]
async fn ui_browser_eval_returns_host_result() {
    let state = test_state();
    let port = spawn_fake_browser_api(
        r#"{"ok":true,"data":{"result":"hello","type":"string","exception":null}}"#,
        "tok-abc",
    )
    .await;
    *state.host_ipc.lock().await = Some(HostIpc {
        port,
        token: "tok-abc".to_string(),
    });
    let (_agent_id, auth) = signed_ui_auth(&state, "b1");
    let mut body = auth;
    body["script"] = serde_json::json!("document.title");
    let app = build_router(state);

    let req = Request::builder()
        .uri("/api/v1/ui/browser/eval")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["data"]["result"], "hello");
}

#[tokio::test]
async fn ui_browser_navigate_rejects_a_forged_agent_identity() {
    let state = test_state();
    let port = spawn_fake_browser_api(r#"{"ok":true,"data":{"ok":true}}"#, "tok-abc").await;
    *state.host_ipc.lock().await = Some(HostIpc {
        port,
        token: "tok-abc".to_string(),
    });
    let (victim_agent_id, _victim_auth) = signed_ui_auth(&state, "victim-block");
    let (_attacker_agent_id, attacker_auth) = signed_ui_auth(&state, "attacker-block");
    let mut forged = attacker_auth;
    forged["agent_id"] = serde_json::json!(victim_agent_id);
    forged["url"] = serde_json::json!("https://example.com");

    let app = build_router(state);
    let req = Request::builder()
        .uri("/api/v1/ui/browser/navigate")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(forged.to_string()))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::UNAUTHORIZED,
        "browser-pane deep-control routes must use the same identity verification as UIClick/UIQuery"
    );
}

#[tokio::test]
async fn ui_browser_open_is_refused_while_all_agent_browsing_is_paused() {
    let state = test_state();
    let (_agent_id, auth) = signed_ui_auth(&state, "opener-block");
    let mut body = auth;
    body["url"] = serde_json::json!("https://example.com");
    let app = build_router(state);
    crate::server::browser_pause_all::force_for_test(Some(true));
    let req = Request::builder()
        .uri("/api/v1/ui/browser/open")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    crate::server::browser_pause_all::force_for_test(None);
    assert_eq!(resp.status(), StatusCode::CONFLICT, "no pane is opened while the person has paused all agent browsing");
}

// ── Shortcuts (PLAN_SHORTCUTS_VERIFIED_AND_APP_API_2026_10_10.md §4) ─────

#[tokio::test]
async fn ui_run_command_returns_the_host_result() {
    let state = test_state();
    let port = spawn_fake_browser_api(r#"{"ok":true,"data":{"ran":true}}"#, "tok-abc").await;
    *state.host_ipc.lock().await = Some(HostIpc { port, token: "tok-abc".to_string() });
    let (_agent_id, mut body) = signed_ui_auth(&state, "b1");
    body["command"] = serde_json::json!("split:right");
    let (status, json) = post_json(&build_router(state), "/api/v1/ui/shortcuts/run", body).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["data"]["ran"], true);
}

#[tokio::test]
async fn ui_run_command_refuses_a_permanent_delete_before_the_host() {
    let state = test_state();
    // A host that would accept anything: the refusal has to come from srv.
    let port = spawn_fake_browser_api(r#"{"ok":true,"data":{"ran":true}}"#, "tok-abc").await;
    *state.host_ipc.lock().await = Some(HostIpc { port, token: "tok-abc".to_string() });
    let (_agent_id, mut body) = signed_ui_auth(&state, "b1");
    body["command"] = serde_json::json!("files:deletePermanently");
    let (status, json) = post_json(&build_router(state.clone()), "/api/v1/ui/shortcuts/run", body).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(json["error"].as_str().unwrap().contains("not available to agents"), "{json}");
}

#[tokio::test]
async fn ui_set_and_reset_shortcut_return_the_host_result() {
    let state = test_state();
    let port = spawn_fake_browser_api(r#"{"ok":true,"data":{"changed":true,"summary":"New tab: Ctrl+Shift+Y"}}"#, "tok-abc").await;
    *state.host_ipc.lock().await = Some(HostIpc { port, token: "tok-abc".to_string() });
    let (_agent_id, mut body) = signed_ui_auth(&state, "b1");
    body["command"] = serde_json::json!("tab:new");
    body["bindings"] = serde_json::json!(["ctrl+shift+y"]);
    let (status, json) = post_json(&build_router(state.clone()), "/api/v1/ui/shortcuts/set", body).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["changed"], true);

    // No `bindings` unbinds the command: an empty list is a valid request.
    let (_agent_id, mut body) = signed_ui_auth(&state, "b1");
    body["command"] = serde_json::json!("tab:close");
    let (status, _) = post_json(&build_router(state.clone()), "/api/v1/ui/shortcuts/set", body).await;
    assert_eq!(status, StatusCode::OK);

    let (_agent_id, mut body) = signed_ui_auth(&state, "b1");
    body["all"] = serde_json::json!(true);
    let (status, json) = post_json(&build_router(state), "/api/v1/ui/shortcuts/reset", body).await;
    assert_eq!(status, StatusCode::OK, "{json}");
}

#[tokio::test]
async fn ui_set_and_reset_shortcut_refuse_what_run_command_refuses_before_the_host() {
    let state = test_state();
    // A host that would accept anything: the refusal has to come from srv.
    let port = spawn_fake_browser_api(r#"{"ok":true,"data":{"changed":true}}"#, "tok-abc").await;
    *state.host_ipc.lock().await = Some(HostIpc { port, token: "tok-abc".to_string() });
    for command in ["files:deletePermanently", "browser:pauseAll", "browser:resumeAll"] {
        for uri in ["/api/v1/ui/shortcuts/set", "/api/v1/ui/shortcuts/reset"] {
            let (_agent_id, mut body) = signed_ui_auth(&state, "b1");
            body["command"] = serde_json::json!(command);
            let (status, json) = post_json(&build_router(state.clone()), uri, body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{uri} {command}");
            assert!(json["error"].as_str().unwrap().contains("not available to agents"), "{json}");
        }
    }
}

#[tokio::test]
async fn ui_reset_shortcuts_needs_a_command_or_all() {
    let state = test_state();
    let port = spawn_fake_browser_api(r#"{"ok":true,"data":{"changed":true}}"#, "tok-abc").await;
    *state.host_ipc.lock().await = Some(HostIpc { port, token: "tok-abc".to_string() });
    let (_agent_id, body) = signed_ui_auth(&state, "b1");
    let (status, json) = post_json(&build_router(state.clone()), "/api/v1/ui/shortcuts/reset", body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{json}");
    assert!(json["error"].as_str().unwrap().contains("`command`, or `all: true`"), "{json}");
    // A blank command is no command.
    let (_agent_id, mut body) = signed_ui_auth(&state, "b1");
    body["command"] = serde_json::json!("  ");
    let (status, _) = post_json(&build_router(state), "/api/v1/ui/shortcuts/reset", body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn ui_set_shortcut_limits_what_a_request_carries() {
    let state = test_state();
    let port = spawn_fake_browser_api(r#"{"ok":true,"data":{"changed":true}}"#, "tok-abc").await;
    *state.host_ipc.lock().await = Some(HostIpc { port, token: "tok-abc".to_string() });
    let too_many = serde_json::json!(["a", "b", "c", "d", "e", "f", "g", "h", "i"]);
    let too_long = serde_json::json!(["x".repeat(65)]);
    for bindings in [too_many, too_long] {
        let (_agent_id, mut body) = signed_ui_auth(&state, "b1");
        body["command"] = serde_json::json!("tab:new");
        body["bindings"] = bindings;
        let (status, json) = post_json(&build_router(state.clone()), "/api/v1/ui/shortcuts/set", body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{json}");
    }
    let (_agent_id, mut body) = signed_ui_auth(&state, "b1");
    body["command"] = serde_json::json!(" ");
    let (status, _) = post_json(&build_router(state), "/api/v1/ui/shortcuts/set", body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn ui_run_command_pane_close_goes_through_close_pane() {
    let state = test_state();
    // A host that would accept anything: pane:close must not reach it.
    let port = spawn_fake_browser_api(r#"{"ok":true,"data":{"ran":true}}"#, "tok-abc").await;
    *state.host_ipc.lock().await = Some(HostIpc { port, token: "tok-abc".to_string() });

    // No target: it says which pane it needs, rather than closing the focused one.
    let (_agent_id, mut body) = signed_ui_auth(&state, "b1");
    body["command"] = serde_json::json!("pane:close");
    let (status, json) = post_json(&build_router(state.clone()), "/api/v1/ui/shortcuts/run", body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(json["error"].as_str().unwrap().contains("needs `target`"), "{json}");

    // A target: ClosePane's own path, which looks the pane up (none here).
    let (_agent_id, mut body) = signed_ui_auth(&state, "b1");
    body["command"] = serde_json::json!("pane:close");
    body["target"] = serde_json::json!("no-such-block");
    let (status, json) = post_json(&build_router(state.clone()), "/api/v1/ui/shortcuts/run", body).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
    assert!(json["error"].as_str().unwrap().contains("block not found"), "{json}");
}

#[tokio::test]
async fn shortcut_routes_reject_a_forged_agent_identity() {
    let state = test_state();
    let port = spawn_fake_browser_api(r#"{"ok":true,"data":{}}"#, "tok-abc").await;
    *state.host_ipc.lock().await = Some(HostIpc { port, token: "tok-abc".to_string() });
    for (uri, field, value) in [
        ("/api/v1/ui/shortcuts/list", "", ""),
        ("/api/v1/ui/shortcuts/run", "command", "split:right"),
        ("/api/v1/ui/shortcuts/press", "keys", "ctrl+shift+d"),
        ("/api/v1/ui/shortcuts/set", "command", "tab:new"),
        ("/api/v1/ui/shortcuts/reset", "command", "tab:new"),
    ] {
        let (victim_agent_id, _) = signed_ui_auth(&state, "victim-block");
        let (_, mut forged) = signed_ui_auth(&state, "attacker-block");
        forged["agent_id"] = serde_json::json!(victim_agent_id);
        if !field.is_empty() {
            forged[field] = serde_json::json!(value);
        }
        let (status, _) = post_json(&build_router(state.clone()), uri, forged).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri} must verify the caller's identity");
    }
}

/// A command or key press may name a `target` only if it is a browser pane the caller opened. Another agent's
/// browser pane, a browser pane nobody opened, a pane that is not a browser and a pane that does not exist
/// are all refused by srv, with a host that would have accepted anything.
#[tokio::test]
async fn shortcut_routes_refuse_a_target_the_caller_does_not_drive() {
    let state = test_state();
    let port = spawn_fake_browser_api(r#"{"ok":true,"data":{"ran":true}}"#, "tok-abc").await;
    *state.host_ipc.lock().await = Some(HostIpc { port, token: "tok-abc".to_string() });
    let pane = |view: &str| {
        let id = format!("{view}-{}", uuid::Uuid::new_v4());
        let mut meta = crate::backend::obj::MetaMapType::new();
        meta.insert("view".to_string(), serde_json::json!(view));
        let mut block = crate::backend::obj::Block { oid: id.clone(), parentoref: String::new(), version: 1, runtimeopts: None, stickers: None, meta, subblockids: None };
        state.mstore.insert(&mut block).unwrap();
        id
    };
    let theirs = pane("browser");
    crate::server::browser_owner::record(&theirs, "someone-else");
    let unowned = pane("browser");
    let terminal = pane("term");
    let cases = [
        (theirs.as_str(), StatusCode::FORBIDDEN, "another agent's browser pane"),
        (unowned.as_str(), StatusCode::FORBIDDEN, "a browser pane nobody opened"),
        (terminal.as_str(), StatusCode::FORBIDDEN, "a pane that is not a browser"),
        ("no-such-pane", StatusCode::NOT_FOUND, "a pane that does not exist"),
    ];
    for (uri, field, value) in [("/api/v1/ui/shortcuts/run", "command", "split:right"), ("/api/v1/ui/shortcuts/press", "keys", "ctrl+shift+d")] {
        for (target, want, what) in cases {
            let (_, mut body) = signed_ui_auth(&state, "b1");
            body[field] = serde_json::json!(value);
            body["target"] = serde_json::json!(target);
            let (status, json) = post_json(&build_router(state.clone()), uri, body).await;
            assert_eq!(status, want, "{uri} on {what}: {json}");
        }
    }
    for id in [&theirs, &unowned] {
        crate::server::browser_owner::forget(id);
    }
}

#[tokio::test]
async fn reactive_agents_returns_empty_list() {
    let app = test_router();
    let req = Request::builder()
        .uri("/agentmux/reactive/agents")
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(json.is_array());
}

#[tokio::test]
async fn reactive_transcript_missing_agent_param_is_400() {
    let app = test_router();
    let req = Request::builder()
        .uri("/agentmux/reactive/transcript")
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn reactive_transcript_unknown_agent_is_404() {
    let app = test_router();
    let req = Request::builder()
        .uri("/agentmux/reactive/transcript?agent=nonexistent-agent")
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn reactive_transcript_of_a_known_agent_with_no_pane_says_so_and_points_to_watch() {
    // A container agent between restarts has a definition and no open pane: not a bare "agent not found".
    let state = test_state();
    token_for(&state, "pulse-like-agent");
    let app = build_router(state);
    let req = Request::builder()
        .uri("/agentmux/reactive/transcript?agent=pulse-like-agent")
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let error = json["error"].as_str().unwrap();
    assert!(error.starts_with("agent not found"), "the forwarding code keys on this prefix: {error}");
    assert!(error.contains("no open pane") && error.contains("Agents watch"), "{error}");
}

#[tokio::test]
async fn reactive_poller_status() {
    let app = test_router();
    let req = Request::builder()
        .uri("/agentmux/reactive/poller/status")
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(json.is_object());
}


#[tokio::test]
async fn wps_publish_accepts_persist_field() {
    // Regression for SPEC_STREAMING_BASH_RUNNER_2026_05_11.md §6.1
    // (and PR β.B): WpsPublishRequest previously dropped the `persist`
    // field on deserialization, so every tool_chunk publish went to
    // the broker with persist=0. Late-subscribing frontends never got
    // replay history, defeating the per-block subscription strategy.
    //
    // This test exercises the deserialize + handler-200 path with a
    // 1024-persist body matching what agentmux-bashwrap actually
    // sends. Broker-level persistence semantics are covered by
    // mps.rs::tests::test_event_persistence.
    let app = test_router();
    let body = serde_json::json!({
        "event": "tool_chunk",
        "scopes": ["block:abc123"],
        "persist": 1024,
        "data": {
            "op": "chunk",
            "kind": "stdout",
            "content": "hello\n",
            "timestamp": 1_700_000_000_000_u64,
            "tool_id": "toolu_test"
        }
    });
    let req = Request::builder()
        .method("POST")
        .uri("/agentmux/wps/publish")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn wps_publish_omits_persist_defaults_to_zero() {
    // Defensive: a publisher that doesn't include the persist field
    // should still succeed (serde default 0 → pure fan-out, no replay).
    let app = test_router();
    let body = serde_json::json!({
        "event": "tool_chunk",
        "scopes": ["block:abc123"],
        "data": { "op": "chunk", "kind": "stdout", "content": "x", "timestamp": 0_u64, "tool_id": "t" }
    });
    let req = Request::builder()
        .method("POST")
        .uri("/agentmux/wps/publish")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn wps_publish_refuses_a_bad_client_event_and_any_srv_event() {
    // `tool_chunk` is a declared client event (mps_events::client_events!): its data must be a
    // `ToolChunk`. An event only srv publishes is refused whatever its data. An undeclared event
    // is still relayed as sent.
    for (body, status) in [
        (serde_json::json!({ "event": "tool_chunk", "scopes": ["block:abc123"], "data": { "op": "chunk", "tool_id": "t" } }), StatusCode::BAD_REQUEST),
        (serde_json::json!({ "event": "controllerstatus", "scopes": ["block:abc123"], "data": { "shellprocstatus": "running" } }), StatusCode::BAD_REQUEST),
        (serde_json::json!({ "event": "agent_event:abc123", "scopes": ["block:abc123"], "data": { "type": "error", "message": "x" } }), StatusCode::BAD_REQUEST),
        (serde_json::json!({ "event": "custom:thing", "scopes": ["block:abc123"], "data": { "anything": true } }), StatusCode::OK),
    ] {
        let req = Request::builder()
            .method("POST")
            .uri("/agentmux/wps/publish")
            .header("X-AuthKey", "test-secret-key")
            .header("Content-Type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let resp = test_router().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), status, "{body}");
    }
}

// ---- First-class agent API (SPEC_AGENT_API_FIRST_CLASS_SURFACE) ----

/// `GET /api/v1/self` resolves the seeded agent block to its tab / window /
/// workspace. Read-only (no reducer), so it's hermetic in the test harness.
#[tokio::test]
async fn self_endpoint_resolves_seeded_agent() {
    let state = test_state();
    let mstore = state.mstore.clone();
    let tab = mstore
        .get_all::<crate::backend::obj::Tab>()
        .unwrap()
        .into_iter()
        .next()
        .expect("seeded tab");
    let block_id = tab.blockids.first().expect("seeded agent block").clone();
    let app = build_router(state);

    let req = Request::builder()
        .method(Method::GET)
        .uri(format!("/api/v1/self?block_id={block_id}"))
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["block_id"], block_id);
    assert_eq!(json["tab_id"], tab.oid);
    assert_eq!(json["workspace_name"], "Starter workspace");
    assert!(json["workspace_id"].is_string(), "workspace_id resolved");
    assert!(json["window_id"].is_string(), "window_id resolved via reverse lookup");
}

// The scoped
// `lan_key` (broadcast via mDNS/UDP for LAN peer discovery) must be
// accepted by the three LAN-forwarding routes but rejected everywhere else,
// and the full `auth_key` must keep working on those same routes
// (the normal, non-LAN case — e.g. agentmux-mcp's SendMessage tool).

#[tokio::test]
async fn lan_key_is_accepted_on_reactive_agent_lookup() {
    let state = test_state();
    let app = build_router(state.clone());
    let req = Request::builder()
        .method(Method::GET)
        .uri("/agentmux/reactive/agent?id=nonexistent")
        .header("X-AuthKey", "test-lan-key")
        .lan_signed(&state, "GET", "/agentmux/reactive/agent?id=nonexistent", b"")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    // 404 (agent not found), not 401 — proves the lan_key cleared auth and
    // the request reached the handler.
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

/// An agent defined here that is not running is answered for (this instance holds its messages), not reported as nowhere, so a
/// sender on another machine sends the message here instead of to the relay; a name defined nowhere is still not found.
#[tokio::test]
async fn a_defined_agent_that_is_not_running_is_found_by_a_lan_peers_lookup() {
    let state = test_state();
    let mut def = crate::backend::storage::agents::test_agent_def("stopped-ag", "Stoppy", "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    let app = build_router(state.clone());
    for (id, found) in [("Stoppy", true), ("nonexistent", false)] {
        let uri = format!("/agentmux/reactive/agent?id={id}");
        let req = Request::builder().method(Method::GET).uri(&uri).header("X-AuthKey", "test-lan-key").lan_signed(&state, "GET", &uri, b"").body(Body::empty()).unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), if found { StatusCode::OK } else { StatusCode::NOT_FOUND }, "{id}");
        if found {
            let body: serde_json::Value = serde_json::from_slice(&axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap()).unwrap();
            assert_eq!(body["stopped"], true, "{body}");
        }
    }
}

/// The same lookup, by the name the agent signs with, carries its public key: a copy it left in its outbox verifies while it is
/// stopped. Only that name, only while the agent is defined, and never the private half.
#[tokio::test]
async fn a_lan_peers_lookup_of_a_stopped_agent_by_its_signing_name_carries_its_key() {
    let state = test_state();
    let mut def = crate::backend::storage::agents::test_agent_def("stopped-key-ag", "Stoppy Key", "claude", "host", 1, "");
    def.slug = "stoppy-key".into();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let pair = state.mstore.agent_lan_key_ensure("stoppy-key").unwrap();
    let app = build_router(state.clone());
    let ask = |id: &'static str| {
        let (app, state) = (app.clone(), state.clone());
        async move {
            let uri = format!("/agentmux/reactive/agent?id={id}");
            let req = Request::builder().method(Method::GET).uri(&uri).header("X-AuthKey", "test-lan-key").lan_signed(&state, "GET", &uri, b"").body(Body::empty()).unwrap();
            let resp = app.oneshot(req).await.unwrap();
            let status = resp.status();
            (status, serde_json::from_slice::<serde_json::Value>(&axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap()).unwrap())
        }
    };
    let (status, body) = ask("stoppy-key").await;
    assert_eq!((status, &body["stopped"], &body["lan_public_key"]), (StatusCode::OK, &serde_json::json!(true), &serde_json::json!(pair.public_key)), "{body}");
    assert!(!body.to_string().contains(&pair.private_key));
    let (_, by_display_name) = ask("Stoppy%20Key").await;
    assert!(by_display_name.get("lan_public_key").is_none(), "{by_display_name}");
    assert!(state.mstore.agent_def_delete("stopped-key-ag").unwrap());
    let (status, gone) = ask("stoppy-key").await;
    assert!(gone.get("lan_public_key").is_none(), "{status} {gone}");
}

#[tokio::test]
async fn full_auth_key_still_works_on_reactive_agent_lookup() {
    let app = test_router();
    let req = Request::builder()
        .method(Method::GET)
        .uri("/agentmux/reactive/agent?id=nonexistent")
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn lan_key_is_accepted_on_reactive_inject() {
    let app = test_router();
    let req = Request::builder()
        .method(Method::POST)
        .uri("/agentmux/reactive/inject")
        .header("X-AuthKey", "test-lan-key")
        .header("Content-Type", "application/json")
        .body(Body::from(
            serde_json::json!({"target_agent": "nonexistent", "message": "hi"}).to_string(),
        ))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    // The route itself always returns 200 with a success:false body for an
    // unknown target (see handle_reactive_inject) — the point here is just
    // that it's not 401.
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn garbage_key_is_rejected_on_reactive_inject() {
    let app = test_router();
    let req = Request::builder()
        .method(Method::POST)
        .uri("/agentmux/reactive/inject")
        .header("X-AuthKey", "not-a-real-key")
        .header("Content-Type", "application/json")
        .body(Body::from(
            serde_json::json!({"target_agent": "nonexistent", "message": "hi"}).to_string(),
        ))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

/// The whole point of LAN P0-1: a captured `lan_key` must NOT grant access
/// to the general API surface, only the three LAN-forwarding routes.
#[tokio::test]
async fn lan_key_is_rejected_on_the_general_service_route() {
    let app = test_router();
    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/self?block_id=anything")
        .header("X-AuthKey", "test-lan-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

/// The LAN peer agent-name list (2026-09-08): a `lan_key` holder may
/// enumerate agent NAMES, so a peer can show which agents live on another
/// host instead of the empty `agents: []` it reported before.
#[tokio::test]
async fn lan_key_can_list_agent_names() {
    let state = test_state();
    let unique = uuid::Uuid::new_v4();
    let agent_id = format!("names-test-agent-{unique}");
    state
        .reactive_handler
        .register_agent(&agent_id, &format!("names-test-block-{unique}"), None)
        .unwrap();

    let app = build_router(state.clone());
    let req = Request::builder()
        .method(Method::GET)
        .uri("/agentmux/reactive/agent-names")
        .header("X-AuthKey", "test-lan-key")
        .lan_signed(&state, "GET", "/agentmux/reactive/agent-names", b"")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let names: Vec<&str> = json["agents"]
        .as_array()
        .expect("agents array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(names.contains(&agent_id.as_str()), "got {names:?}");
}

/// The security scoping that made the route above acceptable: it returns
/// NAMES and nothing else. `AgentRegistration` also carries `block_id`,
/// `tab_id`, `registered_at`, `last_seen` and `registration_nonce` —
/// internal delivery/routing detail that must stay behind full auth (that's
/// why this is a separate route from `/agentmux/reactive/agents`, which
/// `lan_key_is_rejected_on_other_reactive_routes` pins at 401).
#[tokio::test]
async fn agent_names_exposes_names_only_not_registration_internals() {
    let state = test_state();
    let unique = uuid::Uuid::new_v4();
    state
        .reactive_handler
        .register_agent(
            &format!("names-only-agent-{unique}"),
            &format!("names-only-block-{unique}"),
            Some("tab-should-not-leak"),
        )
        .unwrap();

    let app = build_router(state.clone());
    let req = Request::builder()
        .method(Method::GET)
        .uri("/agentmux/reactive/agent-names")
        .header("X-AuthKey", "test-lan-key")
        .lan_signed(&state, "GET", "/agentmux/reactive/agent-names", b"")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let raw = String::from_utf8_lossy(&body);

    for leaked in [
        "block_id",
        "tab_id",
        "tab-should-not-leak",
        "registration_nonce",
        "registered_at",
        "last_seen",
    ] {
        assert!(!raw.contains(leaked), "{leaked} leaked over the LAN route: {raw}");
    }
}

/// The names fallback carries each agent's kind, from its block's
/// `agentMode`; an agent whose block can't be read gets no entry rather than
/// a guess.
#[tokio::test]
async fn agent_names_carries_kinds_from_the_block() {
    let state = test_state();
    let unique = uuid::Uuid::new_v4();
    let sandboxed = format!("kinds-sandbox-{unique}");
    let on_host = format!("kinds-host-{unique}");
    let blockless = format!("kinds-noblock-{unique}");
    for (agent, mode) in [(&sandboxed, Some("container")), (&on_host, None)] {
        let mut block = crate::backend::obj::Block {
            oid: uuid::Uuid::new_v4().to_string(),
            ..Default::default()
        };
        if let Some(mode) = mode {
            block.meta.insert("agentMode".to_string(), serde_json::json!(mode));
        }
        state.mstore.insert(&mut block).expect("insert agent block");
        state.reactive_handler.register_agent(agent, &block.oid, None).unwrap();
    }
    state
        .reactive_handler
        .register_agent(&blockless, &format!("missing-block-{unique}"), None)
        .unwrap();

    let req = Request::builder()
        .method(Method::GET)
        .uri("/agentmux/reactive/agent-names")
        .header("X-AuthKey", "test-lan-key")
        .lan_signed(&state, "GET", "/agentmux/reactive/agent-names", b"")
        .body(Body::empty())
        .unwrap();
    let resp = build_router(state).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let names: Vec<&str> = json["agents"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
    for agent in [&sandboxed, &on_host, &blockless] {
        assert!(names.contains(&agent.as_str()), "agents unchanged: {names:?}");
    }
    let kinds = &json["agent_kinds"];
    assert_eq!(kinds[&sandboxed], "container");
    assert_eq!(kinds[&on_host], "host", "no agentMode means a host agent");
    assert!(kinds.get(&blockless).is_none(), "no block, no kind: {kinds}");
}

/// The names route carries each agent's provider id, resolved from its block's
/// `agentProvider` (an alias to its id); an agent with no block, or a provider
/// this build doesn't know, gets no entry (SPEC_SWARM_REFINEMENTS_2026_10_17.md §3).
#[tokio::test]
async fn agent_names_carries_known_provider_ids() {
    let state = test_state();
    let unique = uuid::Uuid::new_v4();
    let on_claude = format!("prov-claude-{unique}");
    let on_alias = format!("prov-alias-{unique}");
    let on_unknown = format!("prov-unknown-{unique}");
    let blockless = format!("prov-noblock-{unique}");
    for (agent, provider) in [(&on_claude, "claude"), (&on_alias, "codex-cli"), (&on_unknown, "not-a-provider")] {
        let mut block = crate::backend::obj::Block {
            oid: uuid::Uuid::new_v4().to_string(),
            ..Default::default()
        };
        block.meta.insert("agentProvider".to_string(), serde_json::json!(provider));
        state.mstore.insert(&mut block).expect("insert agent block");
        state.reactive_handler.register_agent(agent, &block.oid, None).unwrap();
    }
    state
        .reactive_handler
        .register_agent(&blockless, &format!("missing-block-{unique}"), None)
        .unwrap();

    let req = Request::builder()
        .method(Method::GET)
        .uri("/agentmux/reactive/agent-names")
        .header("X-AuthKey", "test-lan-key")
        .lan_signed(&state, "GET", "/agentmux/reactive/agent-names", b"")
        .body(Body::empty())
        .unwrap();
    let resp = build_router(state).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let providers = &json["agent_providers"];
    assert_eq!(providers[&on_claude], "claude");
    assert_eq!(providers[&on_alias], "codex");
    assert!(providers.get(&on_unknown).is_none(), "unknown provider, no entry: {providers}");
    assert!(providers.get(&blockless).is_none(), "no block, no provider: {providers}");
}

/// The names fallback carries each agent's state and since when, plus this
/// machine's clock; an agent with no known state (a terminal pane, no
/// controller) gets no entry.
#[tokio::test]
async fn agent_names_carries_status_and_now_ms() {
    use crate::backend::agent_state::test_support::register_stub;
    use crate::backend::blockcontroller::{self, BLOCK_CONTROLLER_PERSISTENT, BLOCK_CONTROLLER_SHELL, STATUS_RUNNING};
    let state = test_state();
    let unique = uuid::Uuid::new_v4();
    let busy = format!("status-busy-{unique}");
    let terminal = format!("status-terminal-{unique}");
    let idle_no_controller = format!("status-none-{unique}");
    let mut blocks = Vec::new();
    for agent in [&busy, &terminal, &idle_no_controller] {
        let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
        state.mstore.insert(&mut block).expect("insert agent block");
        state.reactive_handler.register_agent(agent, &block.oid, None).unwrap();
        blocks.push(block.oid);
    }
    register_stub(&blocks[0], BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, true);
    register_stub(&blocks[1], BLOCK_CONTROLLER_SHELL, STATUS_RUNNING, false);

    let before = agentmux_common::time::now_ms_u64();
    let req = Request::builder()
        .method(Method::GET)
        .uri("/agentmux/reactive/agent-names")
        .header("X-AuthKey", "test-lan-key")
        .lan_signed(&state, "GET", "/agentmux/reactive/agent-names", b"")
        .body(Body::empty())
        .unwrap();
    let resp = build_router(state).oneshot(req).await.unwrap();
    blockcontroller::delete_controller(&blocks[0]);
    blockcontroller::delete_controller(&blocks[1]);
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let now_ms = json["now_ms"].as_u64().expect("now_ms");
    assert!(now_ms >= before);
    let status = &json["agent_status"];
    assert_eq!(status[&busy]["state"], "working");
    let since = status[&busy]["since_ms"].as_u64().expect("since_ms");
    assert!(since >= before && since <= now_ms, "{since} in [{before}, {now_ms}]");
    assert!(status.get(&terminal).is_none(), "a terminal pane has no state: {status}");
    assert!(status.get(&idle_no_controller).is_none(), "no controller, no state: {status}");
}

/// The names route carries each agent's summary line (`backend::agent_line`),
/// leaving out an agent with none, and none at all with `swarm:sharesummaries`
/// off.
#[tokio::test]
async fn agent_names_carries_summary_lines_unless_sharing_is_off() {
    let state = test_state();
    let unique = uuid::Uuid::new_v4();
    let titled = format!("line-titled-{unique}");
    let untitled = format!("line-none-{unique}");
    for (agent, title) in [(&titled, Some("Fixing the login race")), (&untitled, None)] {
        let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
        if let Some(title) = title {
            block.meta.insert(crate::ambient::title::META_TITLE.to_string(), serde_json::json!(title));
        }
        state.mstore.insert(&mut block).expect("insert agent block");
        state.reactive_handler.register_agent(agent, &block.oid, None).unwrap();
    }
    let ask = |state: AppState| async move {
        let req = Request::builder()
            .method(Method::GET)
            .uri("/agentmux/reactive/agent-names")
            .header("X-AuthKey", "test-lan-key")
            .lan_signed(&state, "GET", "/agentmux/reactive/agent-names", b"")
            .body(Body::empty())
            .unwrap();
        let resp = build_router(state).oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()
    };

    let json = ask(state.clone()).await;
    let lines = &json["agent_lines"];
    assert_eq!(lines[&titled], "Fixing the login race");
    assert!(lines.get(&untitled).is_none(), "no line, no entry: {lines}");

    state
        .config_watcher
        .update_settings(serde_json::from_value(serde_json::json!({ "swarm:sharesummaries": false })).unwrap());
    let json = ask(state).await;
    assert!(json.get("agent_lines").is_none(), "{json}");
    assert!(json["agents"].as_array().unwrap().iter().any(|n| n == titled.as_str()));
}

#[tokio::test]
async fn lan_key_is_rejected_on_other_reactive_routes() {
    let app = test_router();
    let req = Request::builder()
        .method(Method::GET)
        .uri("/agentmux/reactive/agents")
        .header("X-AuthKey", "test-lan-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

/// `/api/v1/self` is auth-gated like every other route.
#[tokio::test]
async fn self_endpoint_requires_auth() {
    let app = test_router();
    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/self?block_id=anything")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

/// `/api/v1/self` without a block_id is a client error, not a 500.
#[tokio::test]
async fn self_endpoint_missing_block_id_is_400() {
    let app = test_router();
    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/self")
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

// ── SPEC_WINDOW_NAME_API_HARDENING_2026_08_08 — phantom ids + status codes ──

fn window_name_request(body: serde_json::Value) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri("/api/v1/window/name")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

/// A well-formed UUID that matches no window must 404, not report
/// success — this used to sail through the guardless reducer arm into a
/// silent persist no-op (spec §2.1, found by live probe).
#[tokio::test]
async fn window_name_phantom_uuid_is_404() {
    let app = test_router();
    let resp = app
        .oneshot(window_name_request(serde_json::json!({
            "window_id": "00000000-dead-beef-0000-000000000000",
            "name": "phantom",
        })))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

/// A malformed (non-UUID) window id is a caller error, not a server fault.
#[tokio::test]
async fn window_name_malformed_id_is_400() {
    let app = test_router();
    let resp = app
        .oneshot(window_name_request(serde_json::json!({
            "window_id": "no-such-window-xyz",
            "name": "ghost",
        })))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

/// Happy path: renaming the seeded window succeeds and persists
/// `window:displayname` in mstore. srv_state is hydrated from mstore via
/// the same `bootstrap_state_from_mstore` production runs, so the new
/// reducer existence guard sees the seeded window exactly as it would live.
#[tokio::test]
async fn window_name_renames_seeded_window_and_persists() {
    let state = test_state();
    crate::persist::bootstrap_state_from_mstore(&state.srv_state, &state.mstore).await;
    let mstore = state.mstore.clone();
    let window = mstore
        .get_all::<crate::backend::obj::Window>()
        .unwrap()
        .into_iter()
        .next()
        .expect("seeded window");
    let app = build_router(state);

    let resp = app
        .oneshot(window_name_request(serde_json::json!({
            "window_id": window.oid,
            "name": "renamed-by-test",
        })))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["success"], true);
    assert_eq!(json["name"], "renamed-by-test");

    let reread = mstore
        .get::<crate::backend::obj::Window>(&window.oid)
        .unwrap()
        .expect("window still exists");
    assert_eq!(
        reread.meta.get("window:displayname").and_then(|v| v.as_str()),
        Some("renamed-by-test"),
        "display name must be persisted in mstore meta"
    );
}

// ── UpdateObject and the reducer-owned rows ──

/// POST one `object.UpdateObject` call; returns the response JSON.
async fn post_update_object(state: AppState, obj: serde_json::Value) -> serde_json::Value {
    post_service(state, "object", "UpdateObject", serde_json::json!([obj])).await
}

/// POST one `/agentmux/service` call; returns the response JSON.
async fn post_service(state: AppState, service: &str, method: &str, args: serde_json::Value) -> serde_json::Value {
    let push = serde_json::json!({ "service": service, "method": method, "args": args });
    let req = Request::builder()
        .uri("/agentmux/service")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(push.to_string()))
        .unwrap();
    let resp = build_router(state).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&body).unwrap()
}

/// A workspace + tab created through the reducer (and persisted), as
/// bootstrap would leave them. Returns `(workspace_id, tab_id)`.
async fn seed_reducer_workspace_and_tab(state: &AppState) -> (String, String) {
    use agentmux_common::ipc::{Command, Event};
    let events =
        crate::server::service::dispatch_to_reducer(state, Command::CreateWorkspace { name: "ws".into() }).await;
    let mut ws_id = None;
    for ev in &events {
        crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore).unwrap();
        if let Event::WorkspaceCreated { workspace_id, .. } = ev {
            ws_id = Some(workspace_id.clone());
        }
    }
    let ws_id = ws_id.unwrap();
    let events = crate::server::service::dispatch_to_reducer(
        state,
        Command::CreateTab { workspace_id: ws_id.clone(), name: "t".into() },
    )
    .await;
    let mut tab_id = None;
    for ev in &events {
        crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore).unwrap();
        if let Event::TabCreated { tab_id: t, .. } = ev {
            tab_id = Some(t.clone());
        }
    }
    (ws_id, tab_id.unwrap())
}

/// `MoveTabToWorkspace` relies on the reducer's last-tab guard and keeps
/// its error text for callers.
#[tokio::test]
async fn move_tab_to_workspace_refuses_last_tab_with_the_same_error() {
    let state = test_state();
    let (src_ws, tab_id) = seed_reducer_workspace_and_tab(&state).await;
    let (dst_ws, _) = seed_reducer_workspace_and_tab(&state).await;
    let json = post_service(
        state.clone(),
        "workspace",
        "MoveTabToWorkspace",
        serde_json::json!([tab_id, src_ws, dst_ws]),
    )
    .await;
    assert!(!json["success"].as_bool().unwrap_or(false), "last tab must stay: {json}");
    assert_eq!(json["error"], "cannot move last tab out of workspace");
    let s = state.srv_state.lock().await;
    assert_eq!(s.workspaces[&src_ws].tab_ids, vec![tab_id]);
}

/// Workspace/tab/block/window rows carry reducer-owned fields; a whole-row
/// `UpdateObject` must be refused and leave the row untouched.
#[tokio::test]
async fn update_object_refuses_reducer_owned_rows() {
    use crate::backend::obj::{Tab, Workspace};

    let state = test_state();
    let mstore = state.mstore.clone();
    let (ws_id, tab_id) = seed_reducer_workspace_and_tab(&state).await;

    let mut ws_row = serde_json::to_value(mstore.get::<Workspace>(&ws_id).unwrap().unwrap()).unwrap();
    ws_row["otype"] = "workspace".into();
    ws_row["tabids"] = serde_json::json!([]);
    let json = post_update_object(state.clone(), ws_row).await;
    assert!(!json["success"].as_bool().unwrap_or(false), "workspace write must be refused: {json}");
    assert!(json["error"].as_str().unwrap_or("").contains("owned by the srv reducer"), "got: {json}");
    assert_eq!(mstore.get::<Workspace>(&ws_id).unwrap().unwrap().tabids, vec![tab_id.clone()]);

    let mut tab_row = serde_json::to_value(mstore.get::<Tab>(&tab_id).unwrap().unwrap()).unwrap();
    tab_row["otype"] = "tab".into();
    tab_row["name"] = "renamed behind the reducer".into();
    let json = post_update_object(state.clone(), tab_row).await;
    assert!(!json["success"].as_bool().unwrap_or(false), "tab write must be refused: {json}");
    assert_eq!(mstore.get::<Tab>(&tab_id).unwrap().unwrap().name, "t");
}

/// SPEC_864 Phase 3 — the seeders route through the reducer: after
/// `seed_layout_via_reducer` / `setup_torn_off_block_layout`, the reducer's
/// `TabRecord.rootnode` and `db_layout.rootnode` are the same tree (single
/// writer), and the persisted row carries focus.
#[tokio::test]
async fn layout_seeders_route_through_reducer_coherently() {
    use agentmux_common::ipc::{Command, Event};
    use crate::backend::obj::{LayoutState, Tab};

    let state = test_state();
    let mstore = state.mstore.clone();
    let srv_state = state.srv_state.clone();

    let ws_evs = dispatch_apply(&state, Command::CreateWorkspace { name: "ws".into() }).await;
    let ws_id = ws_evs
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();

    // ── three-pane seed (the CreateWindow post-bootstrap path) ──
    let tab_evs = dispatch_apply(
        &state,
        Command::CreateTab {
            workspace_id: ws_id.clone(),
            name: "t1".into(),
        },
    )
    .await;
    let tab1 = tab_evs
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    // Seeded straight into reducer state (predetermined block ids the test
    // asserts on, not reducer-assigned) — required since
    // prune_dangling_block_refs (added alongside LayoutSetTree/the
    // reducer-routed seeders — see
    // docs/investigations/INVESTIGATION_LAYOUT_DEAD_SPACE_STALE_TREE_RESURRECTION_2026_07_08.md)
    // now prunes any seeded leaf whose block_id isn't live.
    for bid in ["b-agent", "b-swarm", "b-sysinfo"] {
        srv_state.lock().await.blocks.insert(
            bid.to_string(),
            crate::state::BlockRecord { block_id: bid.to_string(), tab_id: tab1.clone() },
        );
    }
    let (tree, focused) =
        crate::backend::wcore::default_three_pane_tree("b-agent", "b-swarm", "b-sysinfo");
    crate::server::service::reducer_helpers::seed_layout_via_reducer(
        &state, &tab1, tree, focused, String::new(),
    )
    .await
    .expect("three-pane seed via reducer");

    let layout_oid = mstore.get::<Tab>(&tab1).unwrap().unwrap().layoutstate;
    let row = mstore.get::<LayoutState>(&layout_oid).unwrap().unwrap();
    assert!(!row.focusednodeid.is_empty(), "focus persisted");
    {
        let s = srv_state.lock().await;
        let rec = s.tabs.get(&tab1).expect("reducer knows tab1");
        assert_eq!(
            rec.rootnode, row.rootnode,
            "TabRecord == db_layout after three-pane seed"
        );
        assert_eq!(rec.focused_node_id, row.focusednodeid);
    }

    // ── single-leaf tear-off seed ──
    let tab_evs = dispatch_apply(
        &state,
        Command::CreateTab {
            workspace_id: ws_id,
            name: "t2".into(),
        },
    )
    .await;
    let tab2 = tab_evs
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    srv_state.lock().await.blocks.insert(
        "b-moved".to_string(),
        crate::state::BlockRecord { block_id: "b-moved".to_string(), tab_id: tab2.clone() },
    );
    crate::server::service::setup_torn_off_block_layout(&state, &tab2, "b-moved")
        .await
        .expect("tear-off seed via reducer");

    let layout_oid = mstore.get::<Tab>(&tab2).unwrap().unwrap().layoutstate;
    let row = mstore.get::<LayoutState>(&layout_oid).unwrap().unwrap();
    let root = row.rootnode.as_ref().expect("single-leaf tree persisted");
    assert_eq!(root.data.as_ref().unwrap().block_id, "b-moved");
    {
        let s = srv_state.lock().await;
        let rec = s.tabs.get(&tab2).expect("reducer knows tab2");
        assert_eq!(
            rec.rootnode, row.rootnode,
            "TabRecord == db_layout after tear-off seed"
        );
    }
}

/// Seeding a tab the reducer doesn't know must fail loudly (Error event),
/// not silently write db_layout — the pre-bootstrap first-launch seed is
/// the only sanctioned store-direct path.
#[tokio::test]
async fn layout_seed_unknown_tab_errors() {
    let state = test_state();
    let (tree, focused) =
        crate::backend::wcore::default_three_pane_tree("a", "b", "c");
    let err = crate::server::service::reducer_helpers::seed_layout_via_reducer(
        &state, "ghost-tab", tree, focused, String::new(),
    )
    .await
    .expect_err("unknown tab must error");
    assert!(err.contains("unknown tab"), "got: {err}");
}

/// SPEC_864 Phase 5, DoD #3 — `TabRecord.rootnode` (reducer) must equal
/// `db_layout.rootnode` (persisted) after EVERY layout-mutating op, not
/// just immediately post-seed. This is the capstone coherence check for
/// the single-writer collapse: chains a tree-only push → Phase-4
/// queue-append → frontend-ack (LayoutSetTree) → delete-by-block (three
/// times, ending in a root-orphan clear), asserting tree AND focus/magnify
/// coherence after every step. A regression that only manifests a few ops
/// into a real session (e.g. a delete clearing focus in the reducer but
/// not on disk, or the queue's append/replace semantics interacting badly)
/// wouldn't be caught by a single seed-then-check test.
#[tokio::test]
async fn layout_stays_coherent_across_full_mutation_lifecycle() {
    use agentmux_common::ipc::{Command, Event};
    use agentmux_common::{LayoutNode, LayoutNodeData, LayoutClientSlices};
    use crate::backend::obj::{LayoutState, Tab};

    let state = test_state();
    let mstore = state.mstore.clone();
    let srv_state = state.srv_state.clone();

    async fn dispatch_apply(state: &AppState, cmd: Command) -> Vec<Event> {
        let events = crate::server::service::dispatch_to_reducer(state, cmd).await;
        assert!(
            !events.iter().any(|e| matches!(e, Event::Error { .. })),
            "unexpected reducer error: {:?}",
            events
        );
        for ev in &events {
            crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore).unwrap();
        }
        events
    }

    async fn assert_coherent(state: &AppState, tab_id: &str, step: &str) {
        let tab = state.mstore.get::<Tab>(tab_id).unwrap().unwrap();
        let db_layout = state
            .mstore
            .get::<LayoutState>(&tab.layoutstate)
            .unwrap()
            .unwrap();
        let s = state.srv_state.lock().await;
        let rec = s.tabs.get(tab_id).expect("reducer knows tab");
        assert_eq!(
            rec.rootnode, db_layout.rootnode,
            "TabRecord.rootnode != db_layout.rootnode after {step}"
        );
        assert_eq!(
            (&rec.focused_node_id, &rec.magnified_node_id),
            (&db_layout.focusednodeid, &db_layout.magnifiednodeid),
            "focus/magnify differ between TabRecord and db_layout after {step}"
        );
    }

    fn leaf(id: &str, block_id: &str) -> LayoutNode {
        LayoutNode {
            id: id.into(),
            data: Some(LayoutNodeData {
                block_id: block_id.into(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    let ws_evs = dispatch_apply(&state, Command::CreateWorkspace { name: "ws".into() }).await;
    let ws_id = ws_evs
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_evs = dispatch_apply(
        &state,
        Command::CreateTab {
            workspace_id: ws_id,
            name: "t".into(),
        },
    )
    .await;
    let tab_id = tab_evs
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();

    // Every block id this test's layout tree ever references, seeded
    // straight into reducer state up front (predetermined ids the test
    // asserts on throughout, not reducer-assigned) — required since
    // prune_dangling_block_refs (added alongside every reducer-routed
    // layout-tree write in this lifecycle — see
    // docs/investigations/INVESTIGATION_LAYOUT_DEAD_SPACE_STALE_TREE_RESURRECTION_2026_07_08.md)
    // now prunes any leaf whose block_id isn't live.
    for bid in ["b1", "b3", "b-fe"] {
        srv_state.lock().await.blocks.insert(
            bid.to_string(),
            crate::state::BlockRecord { block_id: bid.to_string(), tab_id: tab_id.clone() },
        );
    }

    // Seed: single leaf via the reducer-routed tear-off-style seeder.
    crate::server::service::setup_torn_off_block_layout(&state, &tab_id, "b1")
        .await
        .unwrap();
    assert_coherent(&state, &tab_id, "seed").await;
    let root_id = {
        let s = srv_state.lock().await;
        s.tabs[&tab_id].rootnode.as_ref().unwrap().id.clone()
    };

    // Tree-only push (no slices), as the sagas send: a second pane.
    dispatch_apply(
        &state,
        Command::LayoutSetTree {
            tab_id: tab_id.clone(),
            new_tree: Some(LayoutNode {
                id: "root-two".into(),
                children: vec![leaf(&root_id, "b1"), leaf("n3", "b3")],
                ..Default::default()
            }),
            correlation_id: String::new(),
            slices: None,
        },
    )
    .await;
    assert_coherent(&state, &tab_id, "tree-only push").await;

    // Phase 4: queue-append a backend action (does not touch the tree).
    let action = serde_json::json!([{
        "actiontype": "insert",
        "actionid": "a-fe",
        "blockid": "b-fe",
        "nodesize": null,
        "nodesizefraction": null,
        "indexarr": null,
        "focused": true,
        "magnified": false,
        "ephemeral": false,
        "targetblockid": "",
        "position": "",
    }]);
    crate::server::service::reducer_helpers::queue_layout_actions_via_reducer(
        &state,
        &tab_id,
        serde_json::from_value(action).unwrap(),
    )
    .await
    .unwrap();
    assert_coherent(&state, &tab_id, "queue-append").await;
    {
        let tab = mstore.get::<Tab>(&tab_id).unwrap().unwrap();
        let layout = mstore.get::<LayoutState>(&tab.layoutstate).unwrap().unwrap();
        assert_eq!(
            layout.pendingbackendactions.as_ref().map(|a| a.len()),
            Some(1),
            "queued action must persist before the frontend acks it"
        );
    }

    // Frontend ack: push the tree with the new block inserted + an empty
    // pending-actions slice (REPLACE-clear, matching the real ack path).
    let acked_tree = LayoutNode {
        id: "root-acked".into(),
        children: vec![leaf(&root_id, "b1"), leaf("n3", "b3"), leaf("n4", "b-fe")],
        ..Default::default()
    };
    dispatch_apply(
        &state,
        Command::LayoutSetTree {
            tab_id: tab_id.clone(),
            new_tree: Some(acked_tree),
            correlation_id: String::new(),
            slices: Some(LayoutClientSlices {
                focused_node_id: "n4".into(),
                magnified_node_id: String::new(),
                pending_backend_actions: None,
            }),
        },
    )
    .await;
    assert_coherent(&state, &tab_id, "frontend-ack").await;
    {
        let tab = mstore.get::<Tab>(&tab_id).unwrap().unwrap();
        let layout = mstore.get::<LayoutState>(&tab.layoutstate).unwrap().unwrap();
        assert!(
            layout.pendingbackendactions.is_none(),
            "ack slice must clear the queue"
        );
    }

    // Delete the newly-acked block by id — tree survives (2 leaves left).
    dispatch_apply(
        &state,
        Command::LayoutDeleteNodeByBlock {
            tab_id: tab_id.clone(),
            block_id: "b-fe".into(),
            correlation_id: String::new(),
        },
    )
    .await;
    assert_coherent(&state, &tab_id, "delete-by-block (b-fe)").await;

    // Delete b1 — one leaf left.
    dispatch_apply(
        &state,
        Command::LayoutDeleteNodeByBlock {
            tab_id: tab_id.clone(),
            block_id: "b1".into(),
            correlation_id: String::new(),
        },
    )
    .await;
    assert_coherent(&state, &tab_id, "delete-by-block (b1)").await;

    // Delete the last block — root-orphan clear (rootnode -> None on both sides).
    dispatch_apply(
        &state,
        Command::LayoutDeleteNodeByBlock {
            tab_id: tab_id.clone(),
            block_id: "b3".into(),
            correlation_id: String::new(),
        },
    )
    .await;
    assert_coherent(&state, &tab_id, "delete-by-block (b3, root orphan)").await;
    let tab = mstore.get::<Tab>(&tab_id).unwrap().unwrap();
    let layout = mstore.get::<LayoutState>(&tab.layoutstate).unwrap().unwrap();
    assert!(layout.rootnode.is_none(), "tree must be fully empty at the end");
}

#[test]
fn clean_name_trims_clamps_and_rejects_empty() {
    use super::clean_name;
    assert_eq!(clean_name("  hi  ", 64).as_deref(), Some("hi"));
    assert_eq!(clean_name("   ", 64), None);
    assert_eq!(clean_name("", 64), None);
    // clamps to `max` chars (counted by char, not byte)
    let long = "x".repeat(200);
    assert_eq!(clean_name(&long, 64).unwrap().chars().count(), 64);
}

/// `GET /api/v1/layout` returns the seeded window → workspace → tab → pane
/// tree. Read-only, hermetic.
#[tokio::test]
async fn layout_endpoint_returns_seeded_tree() {
    let app = test_router();
    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/layout")
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let windows = json["windows"].as_array().expect("windows array");
    assert_eq!(windows.len(), 1, "one seeded window");
    let win = &windows[0];
    assert_eq!(win["workspace_name"], "Starter workspace");
    let tabs = win["tabs"].as_array().expect("tabs array");
    assert!(!tabs.is_empty(), "seeded tab present");
    // The seeded tab carries the default agent/sysinfo/swarm panes.
    let panes = tabs[0]["panes"].as_array().expect("panes array");
    assert!(panes.iter().any(|p| p["view"] == "agent"), "agent pane present");
}

/// Introspection list endpoints are auth-gated and return their wrapper keys.
#[tokio::test]
async fn introspection_lists_return_collections() {
    for (path, key) in [
        ("/api/v1/windows", "windows"),
        ("/api/v1/workspaces", "workspaces"),
        ("/api/v1/tabs", "tabs"),
    ] {
        let app = test_router();
        let req = Request::builder()
            .method(Method::GET)
            .uri(path)
            .header("X-AuthKey", "test-secret-key")
            .body(Body::empty())
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{path}");
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json[key].is_array(), "{path} should return a {key} array");
        assert!(!json[key].as_array().unwrap().is_empty(), "{path} non-empty");
    }
}

/// `resolve_agent_definition_id` maps the S1-authenticated agent's
/// `AGENTMUX_AGENT_ID` — the persisted `slug` column, NOT `instance_name`
/// (see `instance_get_by_slug`'s doc comment,
/// SPEC_AGENT_PANE_HISTORY_ALIGNMENT_2026_08_05.md follow-up — reagentx
/// P1 on PR #2428 caught this same slug/display-name conflation baked
/// into this test itself: it used to pass the display name and call it
/// "slug") — to the definition id that keys `db_agent_identity_links`,
/// passes real definition ids through unchanged, and errors on unknown
/// ids. Guards the #1624 PR-C fix for
/// identity.account.upsert/self.accounts/self.unlink writing the slug
/// into the link table (FK failure on per-channel stores; silent
/// resolver-invisible rows on the shared store).
#[tokio::test]
async fn resolve_agent_definition_id_maps_slug_and_passes_through_def_id() {
    let state = test_state();

    // `slug` and `name`/`instance_name` deliberately differ (a stable
    // routing slug vs. a renameable display name) so this test can't
    // accidentally pass by conflating the two, the way it used to.
    let mut def: crate::backend::storage::AgentDefinition = serde_json::from_value(serde_json::json!({
        "id": "def-test-1", // caller-assigned; agent_def_insert stores it as-is
        "slug": "testslug",
        "name": "Test Slug Display",
        "icon": "robot",
        "provider": "claude",
        "description": "test agent",
        "created_at": 1,
    }))
    .expect("definition fixture");
    state.mstore.agent_def_insert(&mut def).expect("insert definition");

    let inst: crate::backend::storage::agents::AgentInstance = serde_json::from_value(serde_json::json!({
        "id": "inst-1",
        "definition_id": def.id,
        "status": "running",
        "started_at": 1,
        "created_at": 1,
        "identity_id": "",
        "memory_id": "",
        "instance_name": "Test Slug Display",
        "working_directory": "",
    }))
    .expect("instance fixture");
    state.mstore.instance_create(&inst).expect("create instance");

    // Slug (AGENTMUX_AGENT_ID, what a real MCP-tool caller actually sends)
    // → definition id. NOT the display name — that's a different,
    // deliberately-mismatched value in this fixture.
    let resolved = super::app_api::resolve_agent_definition_id(&state, "testslug")
        .expect("slug resolves");
    assert_eq!(resolved, def.id);

    // A definition id passes through unchanged (internal non-S1 callers).
    let passthrough = super::app_api::resolve_agent_definition_id(&state, &def.id)
        .expect("definition id passes through");
    assert_eq!(passthrough, def.id);

    // The literal display name must NOT resolve — it lives in a
    // different namespace than the slug (see instance_get_by_slug's doc
    // comment for why merging the two was unsafe).
    assert!(
        super::app_api::resolve_agent_definition_id(&state, "Test Slug Display").is_err(),
        "the display name is not the slug and must not resolve"
    );

    // Unknown ids error instead of silently writing bogus link rows.
    assert!(super::app_api::resolve_agent_definition_id(&state, "no-such-agent").is_err());
}

// ---- muxspect (docs/specs/SPEC_MUXSPECT_LIVE_INTROSPECTION_TOOL_2026_08_01.md) ----

/// `GET /api/v1/muxspect/list` returns the full `ProcessStatus` collection
/// (not just `block_ids`, unlike `agent.tracked-blocks`) and is auth-gated
/// like every other `/api/v1/*` route.
#[tokio::test]
async fn muxspect_list_returns_full_process_status_collection() {
    let state = test_state();
    let app = build_router(state);

    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/muxspect/list")
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(json["blocks"].is_array(), "response has a blocks array");
    // Every row must carry the complete `is_agent` classification, not just
    // the raw `is_agent_pane` flag a naive consumer might reimplement
    // incorrectly for subprocess/persistent/acp controllers (codex P2 on
    // PR #2380).
    for block in json["blocks"].as_array().unwrap() {
        assert!(block.get("is_agent").is_some(), "row is missing is_agent: {block}");
    }
}

/// `GET /api/v1/muxspect/list` rejects a request with no/wrong auth key —
/// same auth_middleware every other route already goes through.
#[tokio::test]
async fn muxspect_list_requires_auth() {
    let state = test_state();
    let app = build_router(state);

    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/muxspect/list")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

/// `GET /api/v1/muxspect/describe` composes ProcessBroker status +
/// controller status + process tree into one response — the "describe
/// everything about block X" query
/// REPORT_PROCESS_ARCHITECTURE_STATE_AND_RETHINK_2026_07_22.md §5.4 named as
/// missing. For a block with no controller, this must still succeed and
/// report `Lifecycle::Unknown` rather than erroring — an unknown block is a
/// legitimate, common answer (e.g. a stale/closed pane), not a failure.
#[tokio::test]
async fn muxspect_describe_composes_status_for_an_unknown_block() {
    let state = test_state();
    let app = build_router(state);

    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/muxspect/describe?block_id=no-such-block")
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["block_id"], "no-such-block");
    assert_eq!(json["process_status"]["lifecycle"], "unknown");
    assert_eq!(json["is_agent"], false);
    assert_eq!(json["controller_status"], serde_json::Value::Null);
    // `process_status.controller_status` must agree with the top-level
    // field — both must come from the SAME snapshot, not two independent
    // reads that could observe different controller states (codex P2 on
    // PR #2380).
    assert_eq!(json["process_status"]["controller_status"], json["controller_status"]);
    assert_eq!(json["tracking_confidence"], "none");
    assert!(json["processes"].as_array().unwrap().is_empty());
}

/// Missing `block_id` is a client error, not a panic or a silent empty
/// success — mirrors `/api/v1/self`'s identical guard.
#[tokio::test]
async fn muxspect_describe_requires_block_id() {
    let state = test_state();
    let app = build_router(state);

    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/muxspect/describe")
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

/// `describe` on a block with NO controller (the exact "diagnostically
/// empty" state `muxspect_describe_composes_status_for_an_unknown_block`
/// pins above) must now also surface WHY, when the reason is knowable: a
/// persisted `error_during_execution` frame as the last line of the
/// block's own output — the durable signal `agent_handlers/input.rs`
/// already writes for exactly this case (identity-gate spawn refusal,
/// container-spawn failure, etc.). See
/// `docs/reports/REPORT_MUXSPECT_SPAWN_REFUSAL_DIAGNOSIS_EXTENSION_2026_08_03.md`
/// — this is the change that closes the gap the report was written about.
#[tokio::test]
async fn muxspect_describe_surfaces_last_error_for_a_wedged_block() {
    use crate::backend::storage::filestore::{FileMeta, FileOpts};

    let state = test_state();
    let filestore = state.filestore.clone();
    filestore
        .make_file("wedged-block", "output", FileMeta::new(), FileOpts::default())
        .unwrap();
    let error_line = serde_json::json!({
        "type": "result",
        "is_error": true,
        "subtype": "error_during_execution",
        "error": {"message": "[AgentMux] no credentials for claude: bind an account for this provider in Connectors → Accounts."}
    })
    .to_string();
    filestore
        .write_file("wedged-block", "output", format!("{error_line}\n").as_bytes())
        .unwrap();

    let app = build_router(state);
    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/muxspect/describe?block_id=wedged-block")
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    // Still correctly reports no live controller — this block never had one.
    assert_eq!(json["process_status"]["lifecycle"], "unknown");
    assert_eq!(json["controller_status"], serde_json::Value::Null);
    // ...but is no longer diagnostically empty about why.
    assert_eq!(
        json["last_error"]["message"],
        "[AgentMux] no credentials for claude: bind an account for this provider in Connectors → Accounts."
    );
    assert_eq!(json["last_error"]["source"], "identity");
    assert!(json["last_error"]["written_ms"].as_u64().unwrap() > 0);
}

/// A block with no `output` file at all (never opened, or genuinely
/// healthy) must report `last_error: null`, not error or fabricate one —
/// this is the common case and must stay silent.
#[tokio::test]
async fn muxspect_describe_last_error_is_null_for_a_block_with_no_output() {
    let state = test_state();
    let app = build_router(state);

    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/muxspect/describe?block_id=never-opened")
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["last_error"], serde_json::Value::Null);
}

// ---------------------------------------------------------------------------
// Fleet control — docs/specs/SPEC_MULTI_AGENT_FLEET_CONTROL_2026_08_20.md
// ---------------------------------------------------------------------------

mod fleet_tests {
    use super::*;
    use crate::backend::rpc_types::{
        FleetActionResult, FleetGroup, FleetGroupListResult, StagePlanInput,
        COMMAND_FLEET_GROUP_CREATE, COMMAND_FLEET_GROUP_DELETE, COMMAND_FLEET_GROUP_LIST,
        COMMAND_FLEET_GROUP_UPDATE,
    };
    use crate::server::app_api::fleet::{fleet_broadcast_impl, fleet_bulk_stop_impl};

    #[tokio::test]
    async fn broadcast_reports_a_failure_for_a_block_with_no_registered_agent() {
        let state = test_state();
        let unique = uuid::Uuid::new_v4();
        let unregistered_block = format!("no-such-block-{unique}");

        let result = fleet_broadcast_impl(
            &state,
            vec![unregistered_block.clone()],
            "hello fleet".to_string(),
            None,
        ).await;

        assert!(result.succeeded.is_empty());
        assert_eq!(result.failed.len(), 1);
        assert_eq!(result.failed[0].id, unregistered_block);
        assert!(
            result.failed[0].error.contains("no registered agent"),
            "expected a clear resolution error, got: {}",
            result.failed[0].error
        );
    }

    // A registered block must resolve past the "no registered agent" check —
    // whatever inject_message itself then does (it has no real terminal to
    // deliver into under test) is a separate concern already covered by
    // reactive::handler's own test suite. This test's job is narrower:
    // prove block_id -> agent_id resolution actually ran for a real
    // registration, not the generic "unregistered" failure path above.
    #[tokio::test]
    async fn broadcast_resolves_a_registered_block_past_the_unregistered_check() {
        let state = test_state();
        let unique = uuid::Uuid::new_v4();
        let agent_id = format!("fleet-test-agent-{unique}");
        let block_id = format!("fleet-test-block-{unique}");
        state.reactive_handler.register_agent(&agent_id, &block_id, None).unwrap();

        let result = fleet_broadcast_impl(&state, vec![block_id.clone()], "hi".to_string(), None).await;

        let outcome_ids: Vec<&str> = result
            .succeeded
            .iter()
            .map(|s| s.as_str())
            .chain(result.failed.iter().map(|f| f.id.as_str()))
            .collect();
        assert_eq!(outcome_ids, vec![block_id.as_str()], "exactly one outcome for the one target");
        if let Some(failure) = result.failed.first() {
            assert!(
                !failure.error.contains("no registered agent"),
                "a registered block must not fail resolution: {}",
                failure.error
            );
        }
    }

    // Multi-target: one registered, one not — proves partial results are
    // reported per-target (never a single aggregate outcome for the whole
    // call), per the spec's §3/§5.4 "never a single aggregate toast" rule.
    #[tokio::test]
    async fn broadcast_reports_independent_outcomes_per_target() {
        let state = test_state();
        let unique = uuid::Uuid::new_v4();
        let agent_id = format!("fleet-test-agent-{unique}");
        let good_block = format!("fleet-test-block-good-{unique}");
        let bad_block = format!("fleet-test-block-bad-{unique}");
        state.reactive_handler.register_agent(&agent_id, &good_block, None).unwrap();

        let result = fleet_broadcast_impl(
            &state,
            vec![good_block.clone(), bad_block.clone()],
            "hi".to_string(),
            None,
        ).await;

        let bad_failure = result.failed.iter().find(|f| f.id == bad_block);
        assert!(bad_failure.is_some(), "unregistered target must be reported as failed");
        assert!(bad_failure.unwrap().error.contains("no registered agent"));
        // The good block produced exactly one outcome (succeeded or failed
        // for a DIFFERENT reason than "unregistered") — never silently
        // dropped just because a sibling target failed.
        let good_outcome_count = result.succeeded.iter().filter(|s| **s == good_block).count()
            + result.failed.iter().filter(|f| f.id == good_block).count();
        assert_eq!(good_outcome_count, 1, "the registered target must produce exactly one outcome");
    }

    async fn stop_result(state: &AppState, targets: Vec<String>, staged: Option<StagePlanInput>) -> FleetActionResult {
        fleet_bulk_stop_impl(state, targets, None, staged).await
    }

    #[tokio::test]
    async fn bulk_stop_reports_a_failure_per_target_with_no_live_controller() {
        let state = test_state();
        let targets = vec!["blk-a".to_string(), "blk-b".to_string(), "blk-c".to_string()];
        let result = stop_result(&state, targets.clone(), None).await;

        assert!(result.succeeded.is_empty());
        assert_eq!(result.failed.len(), 3);
        assert!(!result.aborted_early);
        let failed_ids: Vec<&str> = result.failed.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(failed_ids, vec!["blk-a", "blk-b", "blk-c"]);
        for f in &result.failed {
            assert!(f.error.contains("NOT_RUNNING"), "expected a controller-lookup failure, got: {}", f.error);
        }
    }

    // Every target fails under test (no live controller reachable), so a
    // staged plan with any max_fail_percentage below 100 must abort after
    // its first batch and record the untried remainder distinctly (never
    // silently drop them — succeeded+failed must always equal the original
    // target count).
    #[tokio::test]
    async fn bulk_stop_staged_aborts_early_and_accounts_for_every_target() {
        let state = test_state();
        let targets: Vec<String> = (0..5).map(|i| format!("blk-{i}")).collect();
        let result = stop_result(
            &state,
            targets.clone(),
            Some(StagePlanInput { batch_size: 2, max_fail_percentage: 50 }),
        ).await;

        assert!(result.aborted_early);
        assert!(result.succeeded.is_empty());
        assert_eq!(result.failed.len(), 5, "every target must be accounted for, tried or skipped");

        // First batch (blk-0, blk-1) actually attempted.
        let attempted: Vec<&str> = result.failed[..2].iter().map(|f| f.id.as_str()).collect();
        assert_eq!(attempted, vec!["blk-0", "blk-1"]);
        for f in &result.failed[..2] {
            assert!(f.error.contains("NOT_RUNNING"));
        }
        // Remaining three were skipped, not attempted.
        for f in &result.failed[2..] {
            assert!(f.error.contains("skipped"), "expected a skip marker, got: {}", f.error);
        }
    }

    // max_fail_percentage=100 never trips (100% failure is never > 100%),
    // so a staged plan with that threshold runs every batch to completion.
    #[tokio::test]
    async fn bulk_stop_staged_with_max_fail_percentage_100_never_aborts() {
        let state = test_state();
        let targets: Vec<String> = (0..5).map(|i| format!("blk-{i}")).collect();
        let result = stop_result(
            &state,
            targets.clone(),
            Some(StagePlanInput { batch_size: 2, max_fail_percentage: 100 }),
        ).await;

        assert!(!result.aborted_early);
        assert_eq!(result.failed.len(), 5);
        for f in &result.failed {
            assert!(f.error.contains("NOT_RUNNING"), "expected every target actually attempted, got: {}", f.error);
        }
    }

    // Regression for reagent's P2 (PR #2687 review): tripping the failure
    // threshold on the LAST batch must not report aborted_early, since
    // nothing was actually left unattempted — the whole target list ran.
    #[tokio::test]
    async fn bulk_stop_does_not_report_aborted_early_when_the_failing_batch_is_the_last_one() {
        let state = test_state();
        // batch_size=5 with exactly 5 targets → a single batch. All 5 fail
        // (no live controller under test), which exceeds any threshold
        // below 100 — but there's no second batch left to skip.
        let targets: Vec<String> = (0..5).map(|i| format!("blk-{i}")).collect();
        let result = stop_result(
            &state,
            targets.clone(),
            Some(StagePlanInput { batch_size: 5, max_fail_percentage: 50 }),
        ).await;

        assert_eq!(result.failed.len(), 5, "every target was still attempted");
        for f in &result.failed {
            assert!(
                f.error.contains("NOT_RUNNING"),
                "every target must show a real attempt error, not a skip marker: {}",
                f.error
            );
        }
        assert!(
            !result.aborted_early,
            "the whole list ran (it was the last/only batch) — this must not read as an early abort"
        );
    }

    // Regression for reagent/Codex P2 (PR #2687 review): bulk-stop must be
    // visible in Warden's Audit tab, same as an ordinary jekt injection —
    // this was missing entirely before this fix.
    #[tokio::test]
    async fn bulk_stop_writes_an_audit_entry_per_target() {
        let state = test_state();
        // ACTIVE_LOGIN-style caveat: get_audit_log reads a process-global
        // ring buffer shared by every test in this binary (same singleton
        // as ReactiveHandler itself) — filter by this test's own
        // uuid-suffixed block_id rather than assuming a before/after
        // length diff or `.last()` reflects only this test's own write.
        let unique = uuid::Uuid::new_v4();
        let agent_id = format!("fleet-audit-agent-{unique}");
        let block_id = format!("fleet-audit-block-{unique}");
        state.reactive_handler.register_agent(&agent_id, &block_id, None).unwrap();

        let _ = stop_result(&state, vec![block_id.clone()], None).await;
        let matching: Vec<_> = state
            .reactive_handler
            .get_audit_log(10_000)
            .into_iter()
            // register_agent's own setup call above now also audits a
            // "register" event (event_kind, #2694) alongside the stop's
            // own action entry — both share this test's unique
            // block_id, so filter to the action entry this test is
            // actually about.
            .filter(|e| e.block_id == block_id && e.event_kind == "action")
            .collect();

        assert_eq!(matching.len(), 1, "exactly one audit entry for this test's own block_id");
        let entry = &matching[0];
        assert_eq!(entry.target_agent, agent_id, "audit entry should resolve the block's registered agent name");
        assert!(!entry.success, "the stop itself failed under test (no live controller) — audit must reflect that");
    }

    // Exercises the actual registered RPC handlers (deserialize -> store call
    // -> serialize), not just the store layer directly (already covered by
    // `agent_groups.rs`'s own unit tests) — same
    // `WshRpcEngine::new()` + `handle_message` + response-channel pattern
    // `agent_handlers::core`'s `exportagents` tests already use.
    #[tokio::test]
    async fn group_crud_roundtrips_through_the_rpc_handlers() {
        use crate::backend::rpc::engine::WshRpcEngine;
        use crate::backend::rpc_types::RpcMessage;

        let state = test_state();
        let (engine, mut output_rx) = WshRpcEngine::new();
        crate::server::app_api::fleet::register(&engine, &state);

        async fn call(
            engine: &std::sync::Arc<WshRpcEngine>,
            output_rx: &mut tokio::sync::mpsc::UnboundedReceiver<RpcMessage>,
            command: &str,
            data: serde_json::Value,
        ) -> RpcMessage {
            engine.handle_message(RpcMessage {
                command: command.to_string(),
                reqid: uuid::Uuid::new_v4().to_string(),
                data: Some(data),
                ..Default::default()
            });
            tokio::time::timeout(std::time::Duration::from_secs(2), output_rx.recv())
                .await
                .expect("handler should respond within 2s")
                .expect("response channel should not close")
        }

        let created = call(
            &engine,
            &mut output_rx,
            COMMAND_FLEET_GROUP_CREATE,
            serde_json::json!({ "name": "backend", "member_ids": ["b1", "b2"] }),
        ).await;
        assert!(created.error.is_empty(), "create failed: {}", created.error);
        let created: FleetGroup = serde_json::from_value(created.data.unwrap()).unwrap();
        assert_eq!(created.name, "backend");
        assert_eq!(created.member_ids, vec!["b1".to_string(), "b2".to_string()]);

        let listed = call(&engine, &mut output_rx, COMMAND_FLEET_GROUP_LIST, serde_json::json!({})).await;
        assert!(listed.error.is_empty());
        let listed: FleetGroupListResult = serde_json::from_value(listed.data.unwrap()).unwrap();
        assert_eq!(listed.groups.len(), 1);
        assert_eq!(listed.groups[0].id, created.id);

        let updated = call(
            &engine,
            &mut output_rx,
            COMMAND_FLEET_GROUP_UPDATE,
            serde_json::json!({ "id": created.id, "name": "backend-2" }),
        ).await;
        assert!(updated.error.is_empty(), "update failed: {}", updated.error);
        let updated: FleetGroup = serde_json::from_value(updated.data.unwrap()).unwrap();
        assert_eq!(updated.name, "backend-2");
        assert_eq!(updated.member_ids, vec!["b1".to_string(), "b2".to_string()], "untouched field must survive");

        let deleted = call(
            &engine,
            &mut output_rx,
            COMMAND_FLEET_GROUP_DELETE,
            serde_json::json!({ "id": created.id }),
        ).await;
        assert!(deleted.error.is_empty());
        assert_eq!(deleted.data.unwrap()["ok"], serde_json::Value::Bool(true));

        let listed_after = call(&engine, &mut output_rx, COMMAND_FLEET_GROUP_LIST, serde_json::json!({})).await;
        let listed_after: FleetGroupListResult = serde_json::from_value(listed_after.data.unwrap()).unwrap();
        assert!(listed_after.groups.is_empty());
    }

    #[tokio::test]
    async fn group_update_on_a_missing_id_errors_instead_of_silently_no_opping() {
        use crate::backend::rpc::engine::WshRpcEngine;
        use crate::backend::rpc_types::RpcMessage;

        let state = test_state();
        let (engine, mut output_rx) = WshRpcEngine::new();
        crate::server::app_api::fleet::register(&engine, &state);

        engine.handle_message(RpcMessage {
            command: COMMAND_FLEET_GROUP_UPDATE.to_string(),
            reqid: "req-1".to_string(),
            data: Some(serde_json::json!({ "id": "does-not-exist", "name": "x" })),
            ..Default::default()
        });
        let resp = tokio::time::timeout(std::time::Duration::from_secs(2), output_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(!resp.error.is_empty(), "updating a nonexistent group must error, not silently no-op");
    }

    // ── Cross-channel bulk-stop forward
    // (SPEC_FLEET_BULK_STOP_CROSS_CHANNEL_2026_08_22.md) ──────────────────

    use crate::server::app_api::fleet::forward_stop_to_shared_channel;

    /// Serializes every test in this sub-block that mutates the
    /// process-global `AGENTMUX_HOME_OVERRIDE` env var (which
    /// `resolve_shared_reactive_dir` reads) — same lock already used
    /// elsewhere in this crate for this exact var (e.g.
    /// `identity::resolver::inject`'s tests), not a new one, per
    /// `test_support::ISOLATED_AUTH_ENV_LOCK`'s own doc comment about
    /// avoiding a proliferation of module-local locks around shared env
    /// vars.
    fn home_override_guard() -> std::sync::MutexGuard<'static, ()> {
        crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Write an `AgentEntry` directly (not via `registry::write_shared`,
    /// which always stamps `local_auth_key()` — a process-global `OnceLock`
    /// this test can't control) so tests can assert on a SPECIFIC auth_key
    /// value being forwarded. Layout only needs to satisfy
    /// `list_all_shared`'s generic "any `*.json` file under a subdirectory
    /// of `shared_dir`" walk, not `write_shared`'s own path convention.
    fn write_raw_shared_entry(
        shared_dir: &std::path::Path,
        agent_id: &str,
        local_url: &str,
        block_id: &str,
        auth_key: &str,
    ) {
        let dir = shared_dir.join(agent_id);
        std::fs::create_dir_all(&dir).unwrap();
        let entry = crate::backend::reactive::registry::AgentEntry {
            agent_id: agent_id.to_string(),
            local_url: local_url.to_string(),
            block_id: block_id.to_string(),
            pid: std::process::id(),
            updated_at: 0,
            auth_key: auth_key.to_string(),
            channel: "test-channel".to_string(),
            registration_nonce: 0,
            jekt_public_key: String::new(),
            uid: String::new(),
            uid_public_key: String::new(),
            jekt_features: Vec::new(),
        };
        std::fs::write(dir.join("test-channel.json"), serde_json::to_string(&entry).unwrap()).unwrap();
    }

    /// Fake `/agentmux/agent/stop` responder — records the `X-AuthKey`
    /// header it received (or `None`) and returns `response_body` verbatim.
    /// Mirrors `spawn_fake_browser_api`'s established pattern (raw TCP +
    /// hand-built HTTP response — no real CEF host needed).
    async fn spawn_fake_agent_stop_endpoint(
        response_body: &'static str,
    ) -> (String, std::sync::Arc<std::sync::Mutex<Option<String>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let received_auth: std::sync::Arc<std::sync::Mutex<Option<String>>> = std::sync::Arc::new(std::sync::Mutex::new(None));
        let received_auth_clone = received_auth.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else { return };
                let received_auth = received_auth_clone.clone();
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut buf = [0u8; 4096];
                    let Ok(n) = stream.read(&mut buf).await else { return };
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let auth = req
                        .lines()
                        .find_map(|l| l.strip_prefix("X-AuthKey: ").or_else(|| l.strip_prefix("x-authkey: ")))
                        .map(|v| v.trim_end_matches('\r').to_string());
                    *received_auth.lock().unwrap() = auth;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        response_body.len(),
                        response_body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });
        (format!("http://127.0.0.1:{port}"), received_auth)
    }

    #[tokio::test]
    async fn forward_stop_returns_none_when_shared_registry_has_no_matching_entry() {
        let _guard = home_override_guard();
        let tmp = tempfile::TempDir::new().unwrap();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", tmp.path());
        let state = test_state();

        let result = forward_stop_to_shared_channel(&state, "no-such-block", None, "").await;
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");

        assert!(result.is_none(), "no matching shared entry must fall through to the caller's local-error path");
    }

    #[tokio::test]
    async fn forward_stop_ignores_a_non_loopback_entry() {
        let _guard = home_override_guard();
        let tmp = tempfile::TempDir::new().unwrap();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", tmp.path());
        let shared_dir = tmp.path().join("shared").join("agents").join("reactive");
        let unique = uuid::Uuid::new_v4();
        let block_id = format!("blk-remote-{unique}");
        // A real IP, not loopback — must never be treated as a same-host
        // cross-channel peer (this is the same defense-in-depth check
        // `server/reactive.rs`'s inject cascade already applies).
        write_raw_shared_entry(&shared_dir, "remote-agent", "http://203.0.113.5:9999", &block_id, "some-key");
        let state = test_state();

        let result = forward_stop_to_shared_channel(&state, &block_id, None, "").await;
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");

        assert!(result.is_none(), "a non-loopback entry must never be forwarded to");
    }

    #[tokio::test]
    async fn forward_stop_ignores_a_stale_self_entry() {
        let _guard = home_override_guard();
        let tmp = tempfile::TempDir::new().unwrap();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", tmp.path());
        let shared_dir = tmp.path().join("shared").join("agents").join("reactive");
        let unique = uuid::Uuid::new_v4();
        let block_id = format!("blk-self-{unique}");
        let mut state = test_state();
        state.local_web_url = "http://127.0.0.1:12345".to_string();
        // An entry whose local_url IS this instance's own — a stale
        // self-registration from a prior crash, not a real peer.
        write_raw_shared_entry(&shared_dir, "self-agent", &state.local_web_url.clone(), &block_id, "some-key");

        let result = forward_stop_to_shared_channel(&state, &block_id, None, "").await;
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");

        assert!(result.is_none(), "a stale self-entry must never be forwarded to (would be forwarding to itself)");
    }

    #[tokio::test]
    async fn forward_stop_succeeds_against_a_real_loopback_peer_with_its_own_auth_key() {
        let _guard = home_override_guard();
        let tmp = tempfile::TempDir::new().unwrap();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", tmp.path());
        let shared_dir = tmp.path().join("shared").join("agents").join("reactive");
        let unique = uuid::Uuid::new_v4();
        let block_id = format!("blk-peer-{unique}");
        let (peer_url, received_auth) =
            spawn_fake_agent_stop_endpoint(r#"{"success":true,"result":{"block_id":"x","status":"done"}}"#).await;
        write_raw_shared_entry(&shared_dir, "peer-agent", &peer_url, &block_id, "peer-secret-key");
        let state = test_state();

        let result = forward_stop_to_shared_channel(&state, &block_id, None, "").await;
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");

        let (agent_name, outcome) = result.expect("a loopback entry must be forwarded to");
        assert_eq!(agent_name, "peer-agent");
        assert!(outcome.is_ok(), "a success:true response must resolve Ok: {outcome:?}");
        assert_eq!(
            received_auth.lock().unwrap().as_deref(),
            Some("peer-secret-key"),
            "the peer's OWN auth_key (from the registry entry) must be sent, not this instance's"
        );
    }

    #[tokio::test]
    async fn forward_stop_propagates_a_peer_side_failure() {
        let _guard = home_override_guard();
        let tmp = tempfile::TempDir::new().unwrap();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", tmp.path());
        let shared_dir = tmp.path().join("shared").join("agents").join("reactive");
        let unique = uuid::Uuid::new_v4();
        let block_id = format!("blk-fail-{unique}");
        let (peer_url, _received_auth) =
            spawn_fake_agent_stop_endpoint(r#"{"success":false,"error":"NOT_RUNNING: no controller for block x"}"#).await;
        write_raw_shared_entry(&shared_dir, "peer-agent", &peer_url, &block_id, "peer-secret-key");
        let state = test_state();

        let result = forward_stop_to_shared_channel(&state, &block_id, None, "").await;
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");

        let (_agent_name, outcome) = result.expect("a loopback entry must still be forwarded to");
        let err = outcome.expect_err("a success:false response must resolve Err");
        assert!(err.contains("NOT_RUNNING"), "the peer's own error text must propagate: {err}");
    }

    #[tokio::test]
    async fn bulk_stop_reaches_a_target_only_present_in_the_shared_cross_channel_registry() {
        let _guard = home_override_guard();
        let tmp = tempfile::TempDir::new().unwrap();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", tmp.path());
        let shared_dir = tmp.path().join("shared").join("agents").join("reactive");
        let unique = uuid::Uuid::new_v4();
        let block_id = format!("blk-e2e-{unique}");
        let (peer_url, _received_auth) =
            spawn_fake_agent_stop_endpoint(r#"{"success":true,"result":{"block_id":"x","status":"done"}}"#).await;
        write_raw_shared_entry(&shared_dir, "peer-agent-e2e", &peer_url, &block_id, "peer-secret-key");
        let state = test_state();

        let result = fleet_bulk_stop_impl(&state, vec![block_id.clone()], None, None).await;
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");

        assert_eq!(result.succeeded, vec![block_id], "a target absent from THIS instance's own registry, but present cross-channel, must succeed via the forward — not fail with NOT_RUNNING");
        assert!(result.failed.is_empty());
    }

    // ── An agent's cross-channel FleetBulkStop asks the target instance's
    // user (SPEC_AGENT_SELF_QUIT_2026_09_24.md §6.5) ──────────────────────

    /// A fake other instance: `stop-pending` opens request `remote-req-1`,
    /// whose status is `status_body`; `/agentmux/agent/stop` is the plain
    /// forward. `with_pending: false` is an instance that predates the route.
    async fn spawn_fake_peer(with_pending: bool, status_body: serde_json::Value) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        spawn_slow_fake_peer(with_pending, status_body, 0).await
    }

    /// `spawn_fake_peer` whose `stop-pending` takes `delay_ms` to answer.
    async fn spawn_slow_fake_peer(
        with_pending: bool,
        status_body: serde_json::Value,
        delay_ms: u64,
    ) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use axum::routing::{get, post};
        let hits: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
        let (h1, h2, h3) = (hits.clone(), hits.clone(), hits.clone());
        let mut app = axum::Router::new()
            .route(
                "/agentmux/agent/stop",
                post(move || async move {
                    h1.lock().unwrap().push("stop".into());
                    axum::Json(serde_json::json!({ "success": true }))
                }),
            )
            .route(
                "/api/v1/agent/shutdown/:id",
                get(move |headers: axum::http::HeaderMap| async move {
                    let key = headers.get("X-AuthKey").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                    h2.lock().unwrap().push(format!("status:{key}"));
                    axum::Json(status_body)
                }),
            );
        if with_pending {
            app = app.route(
                "/agentmux/agent/stop-pending",
                post(move |axum::Json(body): axum::Json<serde_json::Value>| async move {
                    tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
                    h3.lock().unwrap().push(format!("stop-pending:{}", body["by"].as_str().unwrap_or("")));
                    axum::Json(serde_json::json!({
                        "success": true,
                        "pending": { "request_id": "remote-req-1", "by": "Zeltcaller", "via": "FleetBulkStop", "deadline_ms": 42, "joined": false },
                    }))
                }),
            );
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (url, hits)
    }

    #[tokio::test]
    async fn a_cross_channel_target_waits_for_its_own_instance_s_user_and_its_status_is_proxied() {
        let _guard = home_override_guard();
        let tmp = tempfile::TempDir::new().unwrap();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", tmp.path());
        let shared_dir = tmp.path().join("shared").join("agents").join("reactive");
        let block_id = format!("blk-xchan-{}", uuid::Uuid::new_v4());
        let (peer_url, hits) = spawn_fake_peer(true, serde_json::json!({ "request_id": "remote-req-1", "status": "kept_by_user" })).await;
        write_raw_shared_entry(&shared_dir, "peer-agent-x", &peer_url, &block_id, "peer-secret-key");
        let state = test_state();

        let (now, pending) =
            crate::server::app_api::fleet::fleet_stop_keep_pane_with_override(&state, "Zeltcaller", vec![block_id.clone()], None, None).await;
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");

        assert!(now.succeeded.is_empty() && now.failed.is_empty(), "nothing is stopped at once");
        assert_eq!(pending.len(), 1);
        assert_eq!((pending[0].block_id.as_str(), pending[0].request_id.as_str()), (block_id.as_str(), "remote-req-1"));
        assert_eq!(hits.lock().unwrap().clone(), vec!["stop-pending:Zeltcaller".to_string()], "asked there, never the plain stop");

        // The MCP polls THIS instance; the answer comes from the peer.
        let resp = crate::server::app_api::pane::handle_shutdown_status(
            axum::extract::State(state.clone()),
            axum::extract::Path("remote-req-1".to_string()),
        )
        .await
        .into_response();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["status"], "kept_by_user");
        assert!(hits.lock().unwrap().contains(&"status:peer-secret-key".to_string()), "with the peer's own key");
    }

    #[tokio::test]
    async fn an_agents_bulk_stop_of_another_agent_waits_for_the_override_window() {
        let _guard = home_override_guard();
        let tmp = tempfile::TempDir::new().unwrap();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", tmp.path());
        let shared_dir = tmp.path().join("shared").join("agents").join("reactive");
        let block_id = format!("blk-xchan-agent-{}", uuid::Uuid::new_v4());
        let (peer_url, hits) = spawn_fake_peer(true, serde_json::json!({ "request_id": "remote-req-2", "status": "kept_by_user" })).await;
        write_raw_shared_entry(&shared_dir, "peer-agent-y", &peer_url, &block_id, "peer-secret-key");
        let state = test_state();

        let result = crate::server::app_api::agent_io::agent_bulk_stop(&state, "Zeltcaller", vec![block_id.clone()], None, None).await.unwrap();
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");

        assert!(result.succeeded.is_empty() && result.failed.is_empty(), "nothing is stopped at once");
        assert_eq!(result.pending, vec![block_id.clone()]);
        assert_eq!(hits.lock().unwrap().clone(), vec!["stop-pending:Zeltcaller".to_string()], "asked there, never the plain stop");
        let staged = Some(crate::backend::rpc_types::StagePlanInput { batch_size: 1, max_fail_percentage: 0 });
        let refused = crate::server::app_api::agent_io::agent_bulk_stop(&state, "Zeltcaller", vec![block_id.clone()], None, staged).await;
        assert!(refused.unwrap_err().contains("staged"), "a staged rollout is not applied to the windows");
    }

    #[tokio::test]
    async fn only_an_agents_connection_is_held_to_the_override_window_on_another_agents_block() {
        use crate::server::app_api::agent_io::window_caller_for;
        let state = test_state();
        assert_eq!(window_caller_for(&state, "", "blk-any").await, None, "the window's own connection stops at once");
        assert_eq!(window_caller_for(&state, "Zeltcaller", "blk-any").await.as_deref(), Some("Zeltcaller"));
    }

    #[tokio::test]
    async fn an_agent_cannot_kill_the_processes_of_another_agents_block_but_the_window_can() {
        use crate::server::app_api::agent_io::refuse_other_agents_processes;
        let state = test_state();
        assert!(refuse_other_agents_processes(&state, "", "blk-any").await.is_ok());
        let err = refuse_other_agents_processes(&state, "Zeltcaller", "blk-any").await.unwrap_err();
        assert!(err.starts_with("FORBIDDEN") && err.contains("Agents stop"), "{err}");
    }

    /// ReAgent P1 on #3824: other instances are asked all at once, so a slow
    /// one delays neither the rest nor any countdown.
    #[tokio::test]
    async fn other_instances_are_asked_at_once_not_one_after_another() {
        let _guard = home_override_guard();
        let tmp = tempfile::TempDir::new().unwrap();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", tmp.path());
        let shared_dir = tmp.path().join("shared").join("agents").join("reactive");
        let mut targets = Vec::new();
        for i in 0..3 {
            let block_id = format!("blk-xchan-slow-{i}-{}", uuid::Uuid::new_v4());
            let (peer_url, _) = spawn_slow_fake_peer(true, serde_json::Value::Null, 700).await;
            write_raw_shared_entry(&shared_dir, &format!("peer-agent-slow-{i}"), &peer_url, &block_id, "k");
            targets.push(block_id);
        }
        let state = test_state();

        let started = std::time::Instant::now();
        let (_, pending) =
            crate::server::app_api::fleet::fleet_stop_keep_pane_with_override(&state, "Zeltcaller", targets, None, None).await;
        let took = started.elapsed();
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");

        assert_eq!(pending.len(), 3);
        assert!(took < std::time::Duration::from_millis(1800), "three 700 ms peers asked in parallel, took {took:?}");
    }

    #[tokio::test]
    async fn an_instance_that_predates_the_window_is_stopped_at_once_as_before() {
        let _guard = home_override_guard();
        let tmp = tempfile::TempDir::new().unwrap();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", tmp.path());
        let shared_dir = tmp.path().join("shared").join("agents").join("reactive");
        let block_id = format!("blk-xchan-old-{}", uuid::Uuid::new_v4());
        let (peer_url, hits) = spawn_fake_peer(false, serde_json::Value::Null).await;
        write_raw_shared_entry(&shared_dir, "peer-agent-old", &peer_url, &block_id, "peer-secret-key");
        let state = test_state();

        let (now, pending) =
            crate::server::app_api::fleet::fleet_stop_keep_pane_with_override(&state, "Zeltcaller", vec![block_id.clone()], None, None).await;
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");

        assert!(pending.is_empty());
        assert_eq!(now.succeeded, vec![block_id]);
        assert_eq!(hits.lock().unwrap().clone(), vec!["stop".to_string()]);
        let entry = state.reactive_handler.get_audit_log(20).into_iter().find(|e| e.block_id == now.succeeded[0]).unwrap();
        assert!(entry.reason.unwrap_or_default().contains("predates the user override"), "audited as such");
    }

    /// A fake other instance that records the body of each request it gets, to
    /// check what `Stop agents` asks of it. `with_pending: false` predates the
    /// override route.
    async fn spawn_recording_peer(with_pending: bool) -> (String, std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>) {
        use axum::routing::post;
        let hits: std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>> = Default::default();
        let (h1, h2) = (hits.clone(), hits.clone());
        let mut app = axum::Router::new().route(
            "/agentmux/agent/stop",
            post(move |axum::Json(body): axum::Json<serde_json::Value>| async move {
                h1.lock().unwrap().push(serde_json::json!({ "route": "stop", "body": body }));
                axum::Json(serde_json::json!({ "success": true }))
            }),
        );
        if with_pending {
            app = app.route(
                "/agentmux/agent/stop-pending",
                post(move |axum::Json(body): axum::Json<serde_json::Value>| async move {
                    h2.lock().unwrap().push(serde_json::json!({ "route": "stop-pending", "body": body }));
                    axum::Json(serde_json::json!({
                        "success": true,
                        "pending": { "request_id": "remote-req-2", "by": "Zeltcaller", "via": "FleetBulkStop", "effect": "close_tab", "deadline_ms": 42, "joined": false },
                    }))
                }),
            );
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (url, hits)
    }

    #[tokio::test]
    async fn stop_agents_asks_another_instance_to_close_the_tab_not_only_stop() {
        let _guard = home_override_guard();
        let tmp = tempfile::TempDir::new().unwrap();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", tmp.path());
        let shared_dir = tmp.path().join("shared").join("agents").join("reactive");
        let block_id = format!("blk-xchan-close-{}", uuid::Uuid::new_v4());
        let (peer_url, hits) = spawn_recording_peer(true).await;
        write_raw_shared_entry(&shared_dir, "peer-agent-close", &peer_url, &block_id, "k");
        let state = test_state();

        let (now, pending, left_open) =
            crate::server::app_api::fleet::fleet_close_agents_with_override(&state, "Zeltcaller", None, vec![block_id.clone()]).await;
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");

        assert!(now.succeeded.is_empty() && now.failed.is_empty() && left_open.is_empty());
        assert_eq!((pending.len(), pending[0].effect), (1, "close_tab"));
        let hits = hits.lock().unwrap().clone();
        assert_eq!(hits.len(), 1, "asked there once, never the plain stop: {hits:?}");
        assert_eq!(hits[0]["route"], "stop-pending");
        assert_eq!(hits[0]["body"]["mode"], "close");
        assert_eq!(hits[0]["body"]["by"], "Zeltcaller");
    }

    /// An instance that predates the override only stops, leaving the pane: the
    /// tool result says so rather than reporting a close (#5375).
    #[tokio::test]
    async fn stop_agents_tells_the_caller_when_an_older_instance_only_stopped_its_agent() {
        let _guard = home_override_guard();
        let tmp = tempfile::TempDir::new().unwrap();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", tmp.path());
        let shared_dir = tmp.path().join("shared").join("agents").join("reactive");
        let block_id = format!("blk-xchan-closeold-{}", uuid::Uuid::new_v4());
        let (peer_url, hits) = spawn_recording_peer(false).await;
        write_raw_shared_entry(&shared_dir, "peer-agent-closeold", &peer_url, &block_id, "k");
        let state = test_state();
        let mut def = crate::backend::storage::agents::test_agent_def("uid-stopper", "Stopper", "claude", "agent", 1, "");
        def.slug = "stopper".to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
        let caller = crate::server::caller::Caller::Agent { uid: "uid-stopper".to_string() };

        let resp = super::super::http_app_api::handle_fleet_bulk_stop(
            axum::extract::State(state.clone()),
            Some(axum::Extension(caller)),
            axum::Json(serde_json::json!({ "targets": [block_id.clone()] })),
        )
        .await
        .into_response();
        let tokenless = super::super::http_app_api::handle_fleet_bulk_stop(
            axum::extract::State(state),
            None,
            axum::Json(serde_json::json!({ "targets": [block_id.clone()] })),
        )
        .await
        .into_response();
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");

        assert_eq!(tokenless.status(), StatusCode::FORBIDDEN, "Stop agents is an agent's tool: it needs the agent's token");

        assert_eq!(resp.status(), StatusCode::OK, "nothing waits: the old instance stopped it at once");
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["succeeded"], serde_json::json!([block_id.clone()]));
        let note = body["note"].as_str().unwrap_or_default();
        assert!(note.contains(&block_id) && note.contains("older AgentMux") && note.contains("the user has to close it"), "{note}");
        assert_eq!(hits.lock().unwrap()[0]["route"], "stop");
    }

    /// The target instance's side: its own window, not an immediate stop.
    #[tokio::test]
    async fn stop_pending_opens_this_instance_s_window_for_a_block_running_here() {
        struct Running(String, std::sync::Arc<std::sync::atomic::AtomicBool>);
        impl crate::backend::blockcontroller::Controller for Running {
            fn start(&self, _: crate::backend::obj::MetaMapType, _: Option<serde_json::Value>, _: bool) -> Result<(), String> {
                Ok(())
            }
            fn stop(&self, _: bool, _: &str) -> Result<(), String> {
                self.1.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            }
            fn get_runtime_status(&self) -> crate::backend::blockcontroller::BlockControllerRuntimeStatus {
                crate::backend::blockcontroller::BlockControllerRuntimeStatus { blockid: self.0.clone(), ..Default::default() }
            }
            fn send_input(&self, _: crate::backend::blockcontroller::BlockInputUnion, _: Option<u64>) -> Result<(), String> {
                Ok(())
            }
            fn controller_type(&self) -> &str {
                "stub"
            }
            fn block_id(&self) -> &str {
                &self.0
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
        }
        let state = test_state();
        let block_id = format!("blk-stop-pending-{}", uuid::Uuid::new_v4());
        let stopped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        crate::backend::blockcontroller::register_controller(&block_id, std::sync::Arc::new(Running(block_id.clone(), stopped.clone())));

        let resp = super::super::handle_agent_stop_pending_forward(
            axum::extract::State(state.clone()),
            None,
            axum::Json(super::super::AgentStopPendingForwardRequest { block_id: block_id.clone(), signal: None, by: "Zeltcaller".into(), mode: String::new() }),
        )
        .await
        .into_response();
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["success"], true);
        let request_id = v["pending"]["request_id"].as_str().unwrap().to_string();
        let here = crate::sagas::pending_shutdown::status(&request_id).unwrap();
        assert_eq!((here.status, here.by.as_str(), here.via.as_str()), ("pending", "Zeltcaller (as claimed by another AgentMux)", "FleetBulkStop"));
        assert!(!stopped.load(std::sync::atomic::Ordering::SeqCst), "not stopped during the window");
        assert_eq!(crate::sagas::pending_shutdown::keep(&state, &block_id, &request_id), "kept_by_user");
        crate::backend::blockcontroller::delete_controller(&block_id);

        // Not running here: refused, nothing opened.
        let resp = super::super::handle_agent_stop_pending_forward(
            axum::extract::State(state.clone()),
            None,
            axum::Json(super::super::AgentStopPendingForwardRequest { block_id: "nowhere".into(), signal: None, by: "Zeltcaller".into(), mode: String::new() }),
        )
        .await
        .into_response();
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["success"], false);
        assert!(v["error"].as_str().unwrap().starts_with("NOT_RUNNING"));
    }
}

/// Regression for reagent P2 on PR #2674 (re-review): a caller supplying
/// `provenance.source` but omitting `detail` must deserialize `detail` as
/// `{}`, not `Value::Null` — a bare `#[serde(default)]` on a
/// `serde_json::Value` field yields `Null`, whose `.to_string()` is the
/// literal string `"null"`, not the `"{}"` every no-provenance write path
/// already uses. `handle_agent_memory_write` (the `MemoryWrite` MCP tool's
/// write path) shares `NativeMemoryWriteProvenance` with the WS RPC; this pins
/// the JSON its HTTP body accepts.
#[test]
fn agent_memory_write_provenance_req_defaults_a_missing_detail_to_an_empty_object() {
    use crate::backend::rpc_types::NativeMemoryWriteProvenance;
    let parse = |s: &str| serde_json::from_str::<NativeMemoryWriteProvenance>(s);

    let req = parse(r#"{"source":"human"}"#).unwrap();
    assert_eq!(req.source, "human");
    assert_eq!(req.detail, serde_json::json!({}));
    assert_eq!(req.detail.to_string(), "{}");

    let req = parse(r#"{"source":"jekt","detail":{"from":"x"}}"#).unwrap();
    assert_eq!(req.detail, serde_json::json!({"from": "x"}));
    assert_eq!(parse(r#"{"source":"human","detail":null}"#).unwrap().detail, serde_json::Value::Null);
    assert_eq!(parse(r#"{"source":"human","extra":1}"#).unwrap().source, "human");
    assert!(parse(r#"{}"#).is_err());
    assert!(parse(r#"{"source":5}"#).is_err());

    let body: AgentMemoryWriteRequest =
        serde_json::from_str(r#"{"agent_id":"a","filename":"f.md","content":"c"}"#).unwrap();
    assert!(body.provenance.is_none());
    let body: AgentMemoryWriteRequest = serde_json::from_str(
        r#"{"agent_id":"a","filename":"f.md","content":"c","provenance":{"source":"human"}}"#,
    )
    .unwrap();
    assert_eq!(body.provenance.unwrap().detail.to_string(), "{}");
}

// ── Muxqueue HTTP surface ───────────────────────────────────────────────────
// docs/reports/REPORT_UNIVERSAL_AGENT_WORK_QUEUE_2026_09_01.md, slice 2.

/// `GET /api/v1/agent/shutdown/{id}` must reach its handler through the real
/// router: the MCP tools poll it for the user's answer (SPEC_AGENT_SELF_QUIT
/// §6.5). It was registered with axum 0.8's `{request_id}` syntax, a literal
/// path in axum 0.7, so every poll got a 404 from the router.
#[tokio::test]
async fn shutdown_status_route_reaches_its_handler() {
    let state = test_state();
    let v = crate::sagas::pending_shutdown::request(
        &state,
        "blk-status-route",
        "Zeltcaller",
        "FleetBulkStop",
        "",
        crate::sagas::pending_shutdown::Action::Stop { signal: None, stop_background: None },
    );
    let app = build_router(state.clone());
    let req = Request::builder()
        .uri(format!("/api/v1/agent/shutdown/{}", v.request_id))
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["request_id"], v.request_id.as_str());
    assert_eq!(json["status"], "pending");

    // An unknown id is the handler's own 404, with its error body.
    let req = Request::builder()
        .uri("/api/v1/agent/shutdown/no-such-request")
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["error"], "no such shutdown request");
    crate::sagas::pending_shutdown::keep(&state, "blk-status-route", &v.request_id);
}

/// End-to-end through the router: enqueue, then claim it back out. Also pins
/// that the claim response carries `attempt` at the TOP level, which every
/// later holder call must echo as its fence.
#[tokio::test]
async fn work_enqueue_then_claim_round_trips_and_exposes_the_fence() {
    let (app, tok) = agent_router("a1");

    let enq = Request::builder()
        .uri("/agentmux/work")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("X-Agent-Token", &tok)
        .header("Content-Type", "application/json")
        .body(Body::from(
            r#"{"title":"repro the thing","payload":"steps go here","created_by":"a1"}"#,
        ))
        .unwrap();
    let resp = app.clone().oneshot(enq).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let claim = Request::builder()
        .uri("/agentmux/work/claim")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("X-Agent-Token", &tok)
        .header("Content-Type", "application/json")
        .body(Body::from(r#"{"agent_id":"a1"}"#))
        .unwrap();
    let resp = app.oneshot(claim).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["claimed"], true);
    assert_eq!(
        v["attempt"], 1,
        "the fence must be at the top level of the claim response, not only nested in item"
    );
    assert_eq!(v["item"]["title"], "repro the thing");
}

/// A claim names the repository the task is about (the card's `repo`), so the agent's side can say whether its
/// clone of it is behind GitHub; a task filed with none names none.
#[tokio::test]
async fn work_claim_names_the_tasks_repository() {
    let (app, tok) = agent_router("a1");
    let post = |uri: &str, body: &str| {
        Request::builder()
            .uri(uri.to_string())
            .method("POST")
            .header("X-AuthKey", "test-secret-key")
            .header("X-Agent-Token", &tok)
            .header("Content-Type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let resp = app
        .clone()
        .oneshot(post("/agentmux/work", r#"{"title":"t","payload":"p","created_by":"a1","repo":"own/repo"}"#))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let resp = app.oneshot(post("/agentmux/work/claim", r#"{"agent_id":"a1"}"#)).await.unwrap();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["claimed"], true, "{v}");
    assert_eq!(v["repo"], "own/repo", "{v}");
}

/// An empty queue answers "nothing available" with 200, not an error — callers
/// are expected to poll speculatively when they have spare capacity.
#[tokio::test]
async fn work_claim_on_an_empty_queue_is_a_success_not_an_error() {
    let (app, tok) = agent_router("a1");
    let req = Request::builder()
        .uri("/agentmux/work/claim")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("X-Agent-Token", &tok)
        .header("Content-Type", "application/json")
        .body(Body::from(r#"{"agent_id":"a1"}"#))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["claimed"], false);
}

/// Targeting both an agent and a group is ambiguous; the handler rejects it
/// rather than letting one silently win.
#[tokio::test]
async fn work_enqueue_rejects_both_target_agent_and_target_group() {
    let (app, tok) = agent_router("a1");
    let req = Request::builder()
        .uri("/agentmux/work")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("X-Agent-Token", &tok)
        .header("Content-Type", "application/json")
        .body(Body::from(
            r#"{"title":"t","payload":"p","target_agent":"a1","target_group":"g1"}"#,
        ))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

/// Codex P2 on PR #2902: a release must report the RESULTING state, because a
/// release on the final allowed attempt parks the item as `failed` rather than
/// reopening it. Without this the MCP layer tells the caller another agent can
/// pick the item up when nobody ever will.
#[tokio::test]
async fn work_release_reports_the_resulting_state_not_just_ok() {
    let (app, tok) = agent_router("a1");

    // max_attempts 1, so the very first release is also the final attempt.
    let enq = Request::builder()
        .uri("/agentmux/work")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("X-Agent-Token", &tok)
        .header("Content-Type", "application/json")
        .body(Body::from(r#"{"title":"t","payload":"p","max_attempts":1}"#))
        .unwrap();
    let resp = app.clone().oneshot(enq).await.unwrap();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let id = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let claim = Request::builder()
        .uri("/agentmux/work/claim")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("X-Agent-Token", &tok)
        .header("Content-Type", "application/json")
        .body(Body::from(r#"{"agent_id":"a1"}"#))
        .unwrap();
    let resp = app.clone().oneshot(claim).await.unwrap();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let attempt = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["attempt"]
        .as_i64()
        .unwrap();

    let rel = Request::builder()
        .uri(format!("/agentmux/work/{id}/release"))
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("X-Agent-Token", &tok)
        .header("Content-Type", "application/json")
        .body(Body::from(format!(
            r#"{{"agent_id":"a1","attempt":{attempt},"result":"cannot do this"}}"#
        )))
        .unwrap();
    let resp = app.oneshot(rel).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(
        v["state"], "failed",
        "a release on the final attempt parks the item; the response must say so"
    );
}

/// A stale fence is 409 CONFLICT, not 404: the row still exists, it just moved
/// on without this caller. The MCP layer depends on that distinction to tell an
/// agent to re-claim rather than to treat the item as gone.
#[tokio::test]
async fn work_complete_with_a_wrong_fence_is_conflict_not_not_found() {
    let (app, tok) = agent_router("a1");

    let enq = Request::builder()
        .uri("/agentmux/work")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("X-Agent-Token", &tok)
        .header("Content-Type", "application/json")
        .body(Body::from(r#"{"title":"t","payload":"p"}"#))
        .unwrap();
    let resp = app.clone().oneshot(enq).await.unwrap();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let id = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let claim = Request::builder()
        .uri("/agentmux/work/claim")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("X-Agent-Token", &tok)
        .header("Content-Type", "application/json")
        .body(Body::from(r#"{"agent_id":"a1"}"#))
        .unwrap();
    app.clone().oneshot(claim).await.unwrap();

    // attempt 99 was never issued by any claim.
    let done = Request::builder()
        .uri(format!("/agentmux/work/{id}/complete"))
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("X-Agent-Token", &tok)
        .header("Content-Type", "application/json")
        .body(Body::from(r#"{"agent_id":"a1","attempt":99,"result":"nope"}"#))
        .unwrap();
    let resp = app.oneshot(done).await.unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);
}

// ── POST /api/v1/agent/open (REPORT_AGENT_OPEN_API_GAP_2026_09_06.md) ────────
//
// The route exists so automation can START an agent, not just stop one
// (`/api/v1/fleet/bulk-stop`). These pin the wiring: the route is present,
// behind the same X-AuthKey gate as every other /api/v1 route, and maps the
// impl's caller-fault vocabulary (AGENT_NOT_FOUND) to 400 rather than 500.
// A full successful-open test needs a real agent definition + installed CLI
// + reducer round-trip and lives with the end-to-end coverage, not here.

#[tokio::test]
async fn agent_open_rejects_a_bad_auth_key() {
    let app = test_router();
    let req = Request::builder()
        .uri("/api/v1/agent/open")
        .method("POST")
        .header("X-AuthKey", "wrong-key")
        .header("Content-Type", "application/json")
        .body(Body::from(r#"{"agent_id":"anything"}"#))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn agent_open_unknown_agent_is_a_400_not_a_500() {
    let app = test_router();
    let req = Request::builder()
        .uri("/api/v1/agent/open")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(r#"{"agent_id":"no-such-agent-xyz"}"#))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::BAD_REQUEST,
        "an unknown agent id is the caller's fault, not a server error"
    );
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(
        json["error"].as_str().unwrap_or("").starts_with("AGENT_NOT_FOUND"),
        "error should carry the impl's AGENT_NOT_FOUND vocabulary, got: {}",
        json["error"]
    );
}

/// `agent.open` opens My Agents agents only (identity spec §6.5.8): a
/// template is the caller's fault — a 400 — and nothing is spawned.
#[tokio::test]
async fn agent_open_of_a_template_is_a_400() {
    let state = test_state();
    let mut tpl = crate::backend::storage::agents::test_agent_def(
        "tpl-open-test", "Template Open Test", "claude", "agent", 1, "",
    );
    tpl.is_seeded = 1;
    state.mstore.agent_def_insert(&mut tpl).expect("insert template");
    let app = build_router(state);
    for wanted in ["tpl-open-test", "template open test"] {
        let req = Request::builder()
            .uri("/api/v1/agent/open")
            .method("POST")
            .header("X-AuthKey", "test-secret-key")
            .header("Content-Type", "application/json")
            .body(Body::from(json!({ "agent_id": wanted }).to_string()))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{wanted}");
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(
            json["error"].as_str().unwrap_or("").starts_with("TEMPLATE_NOT_OPENABLE"),
            "{wanted}: {}",
            json["error"]
        );
    }
}

// ---------------------------------------------------------------------------
// PTY shell handlers (docs/specs/SPEC_AGENT_INTERACTIVE_PTY_SHELL_API_2026_09_10.md)
// ---------------------------------------------------------------------------

async fn post_json(app: &Router, uri: &str, body: serde_json::Value) -> (StatusCode, serde_json::Value) {
    let req = Request::builder()
        .uri(uri)
        .method(Method::POST)
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, json)
}

/// `post_json` as the agent that owns the shell call: the pane the body names, else the pane the shell belongs to.
async fn post_shell(state: &AppState, app: &Router, uri: &str, body: serde_json::Value) -> (StatusCode, serde_json::Value) {
    let shell = body["shell_id"].as_str().unwrap_or_default();
    let pane = match body["agent_block_id"].as_str().filter(|b| !b.is_empty()) {
        Some(named) => named.to_string(),
        None => match state.mstore.get::<crate::backend::obj::Block>(shell).ok().flatten() {
            Some(block) => block.parentoref.trim_start_matches("block:").to_string(),
            None => state.shell_sessions.get_status(shell).block_id,
        },
    };
    post_json_with(app, uri, body, &[("X-Agent-Token", token_on_block(state, &pane).as_str())]).await
}

async fn post_json_with(app: &Router, uri: &str, body: serde_json::Value, headers: &[(&str, &str)]) -> (StatusCode, serde_json::Value) {
    let mut req = Request::builder().uri(uri).method(Method::POST).header("X-AuthKey", "test-secret-key").header("Content-Type", "application/json");
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let resp = app.clone().oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null))
}

/// Every shell and PTY shell call, naming `pane` where the request has a field for it.
fn shell_calls(pane: &str, shell: &str) -> Vec<(&'static str, serde_json::Value)> {
    vec![
        ("/api/v1/ptyshell/create", serde_json::json!({ "agent_block_id": pane })),
        ("/api/v1/ptyshell/input", serde_json::json!({ "shell_id": shell, "agent_block_id": pane, "text": "x" })),
        ("/api/v1/ptyshell/resize", serde_json::json!({ "shell_id": shell, "agent_block_id": pane, "rows": 30, "cols": 100 })),
        ("/api/v1/ptyshell/read", serde_json::json!({ "shell_id": shell, "agent_block_id": pane })),
        ("/api/v1/ptyshell/status", serde_json::json!({ "shell_id": shell, "agent_block_id": pane })),
        ("/api/v1/ptyshell/stop", serde_json::json!({ "shell_id": shell, "agent_block_id": pane })),
        ("/api/v1/shell/create", serde_json::json!({ "agent_block_id": pane, "cmd": "echo hi" })),
        ("/api/v1/shell/input", serde_json::json!({ "shell_id": shell, "text": "x" })),
        ("/api/v1/shell/stop", serde_json::json!({ "shell_id": shell })),
        ("/api/v1/shell/status", serde_json::json!({ "shell_id": shell })),
    ]
}

#[tokio::test]
async fn a_shell_call_that_does_not_carry_its_agents_token_is_refused() {
    let state = test_state();
    let app = build_router(state.clone());
    for (uri, body) in shell_calls("pane-without-a-token", "some-shell") {
        let (status, json) = post_json_with(&app, uri, body, &[]).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}: {json}");
        assert!(json["error"].as_str().unwrap_or("").contains("token or signed identity"), "{uri}: {json}");
    }
}

#[tokio::test]
async fn a_shell_call_that_names_another_agents_pane_is_refused() {
    let state = test_state();
    let app = build_router(state.clone());
    let unique = uuid::Uuid::new_v4().simple().to_string();
    let (attacker, victim) = (format!("pane-attacker-{unique}"), format!("pane-victim-{unique}"));
    let token = token_on_block(&state, &attacker);
    for (uri, body) in shell_calls(&victim, "some-shell") {
        // Only the calls that name a pane have another one to name.
        if body.get("agent_block_id").is_none() {
            continue;
        }
        let (status, json) = post_json_with(&app, uri, body, &[("X-Agent-Token", token.as_str())]).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}: {json}");
        assert!(json["error"].as_str().unwrap_or("").contains("another agent's pane"), "{uri}: {json}");
    }
    // The same calls naming its own pane are not refused.
    for (uri, body) in shell_calls(&attacker, "some-shell") {
        if body.get("agent_block_id").is_none() || uri.ends_with("/create") {
            continue;
        }
        let (status, json) = post_json_with(&app, uri, body, &[("X-Agent-Token", token.as_str())]).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {json}");
    }
}

#[tokio::test]
async fn a_shell_call_on_a_shell_another_pane_started_is_refused() {
    let state = test_state();
    let app = build_router(state.clone());
    let unique = uuid::Uuid::new_v4().simple().to_string();
    let (owner, other, shell) = (format!("pane-owner-{unique}"), format!("pane-other-{unique}"), format!("shell-{unique}"));
    let (stop_tx, _stop_rx) = tokio::sync::oneshot::channel();
    let (stdin_tx, mut stdin_rx) = tokio::sync::mpsc::unbounded_channel();
    let info = crate::backend::shell_node::ShellStatusInfo { running: true, block_id: owner.clone(), ..Default::default() };
    state.shell_sessions.register_full(shell.clone(), stop_tx, Some(stdin_tx), std::sync::Arc::new(parking_lot::Mutex::new(info)));

    let other_token = token_on_block(&state, &other);
    for (uri, body) in [
        ("/api/v1/shell/input", serde_json::json!({ "shell_id": shell, "text": "echo nope" })),
        ("/api/v1/shell/status", serde_json::json!({ "shell_id": shell })),
        ("/api/v1/shell/stop", serde_json::json!({ "shell_id": shell })),
    ] {
        let (status, json) = post_json_with(&app, uri, body, &[("X-Agent-Token", other_token.as_str())]).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}: {json}");
        assert!(json["error"].as_str().unwrap_or("").contains("message that agent"), "the refusal says what to do: {json}");
    }
    assert!(stdin_rx.try_recv().is_err(), "nothing was written to the other pane's shell");
    assert!(state.shell_sessions.get_status(&shell).running, "it was not stopped");

    // The pane that started it still drives it.
    let owner_token = token_on_block(&state, &owner);
    let (status, json) = post_json_with(
        &app,
        "/api/v1/shell/input",
        serde_json::json!({ "shell_id": shell, "text": "echo mine" }),
        &[("X-Agent-Token", owner_token.as_str())],
    )
    .await;
    assert_eq!((status, &json["written"]), (StatusCode::OK, &serde_json::json!(true)), "{json}");
    assert_eq!(stdin_rx.try_recv().unwrap(), "echo mine\n");
    let (status, json) = post_json_with(&app, "/api/v1/shell/status", serde_json::json!({ "shell_id": shell }), &[("X-Agent-Token", owner_token.as_str())]).await;
    assert_eq!((status, &json["running"]), (StatusCode::OK, &serde_json::json!(true)), "{json}");
}

/// `#[ignore]` (2026-09-15): this test's own comment below already notes it
/// spawns "a REAL, persistent interactive shell process (unlike every other
/// non-`#[ignore]`d test in this file, which never spawns one at all)" — it
/// should have followed this file's own convention for real-process tests
/// (e.g. `ptyshell_create_input_read_stop_round_trips_through_a_real_pty`
/// right below, `backend::container`'s Docker-gated test) from the start.
/// The gap was invisible before: `ci-pr.yml`'s Windows leg previously timed
/// out compiling `agentmux-cef` long before the test suite got this far.
/// Once this PR scoped that job to the CEF-free crates and let the suite
/// actually reach this test, it hung for 7+ minutes on GitHub-hosted
/// `windows-latest` runners specifically — passes instantly (0.11s) on a
/// local Windows machine,
/// never observed to hang on the (non-blocking) ubuntu-latest leg either.
/// Likely ConPTY needing a real interactive console session that a
/// GH-hosted Windows runner's non-interactive session doesn't provide, but
/// not confirmed — root-causing the actual hang is separate follow-up work,
/// not blocking on it here matches this file's existing policy for
/// real-process tests. Run manually with: `cargo test -p agentmux-srv --bin
/// agentmux-srv ptyshell_create_returns_a_shell_id_and_inserts_a_real_term_block
/// -- --ignored --nocapture`.
#[tokio::test]
#[ignore]
async fn ptyshell_create_returns_a_shell_id_and_inserts_a_real_term_block() {
    // Built from a kept `AppState` handle (not `test_router()`, which
    // discards its state) so the block the request created can be read back
    // afterward through the same store the request went through.
    let state = test_state();
    let app = build_router(state.clone());

    // A real UUID, not a human-readable fixture id: `create`'s success path
    // now persists `term:shellsubblockid` back onto the agent block via
    // `update_object_meta`, which parses its oref through `ORef::parse` —
    // strict about the oid being a real UUID (matching every genuine block
    // in the app, always minted via `Uuid::new_v4()`). Also has to actually
    // exist in the store, unlike the plain `mstore.get`-based checks
    // elsewhere in this file that tolerate a fixture id referring to
    // nothing at all.
    let agent_block_id = uuid::Uuid::new_v4().to_string();
    let mut agent_block = crate::backend::obj::Block {
        oid: agent_block_id.clone(),
        ..Default::default()
    };
    state.mstore.insert(&mut agent_block).expect("insert agent block");

    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/create",
        serde_json::json!({ "agent_block_id": agent_block_id }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let shell_id = json["shell_id"].as_str().expect("shell_id present").to_string();
    assert!(!shell_id.is_empty());

    // The block this created is a real `view: "term", controller: "shell"`
    // sub-block — same shape createsubblock's WS handler builds for
    // AgentShellSubblock.tsx — not a bespoke record type.
    let block: crate::backend::obj::Block =
        state.mstore.must_get(&shell_id).expect("block was inserted");
    assert_eq!(block.meta.get("view").and_then(|v| v.as_str()), Some("term"));
    assert_eq!(
        block.meta.get(blockcontroller::META_KEY_CONTROLLER).and_then(|v| v.as_str()),
        Some(blockcontroller::BLOCK_CONTROLLER_SHELL)
    );
    // Pinned to the automatic shell with no arguments: an agent's shell
    // doesn't follow the user's default-shell setting.
    assert_eq!(
        block.meta.get(blockcontroller::META_KEY_TERM_LOCAL_SHELL_PATH).and_then(|v| v.as_str()),
        Some(crate::backend::shells::automatic().display().to_string().as_str())
    );
    assert_eq!(
        block.meta.get(blockcontroller::META_KEY_TERM_LOCAL_SHELL_OPTS),
        Some(&serde_json::json!([]))
    );
    assert_eq!(block.parentoref, format!("block:{agent_block_id}"));

    // The pointer is persisted on the AGENT's own block too — this is what
    // lets a drawer opened afterward (or a human who already has one open)
    // attach to the same shell instead of getting an independent one.
    let agent_block: crate::backend::obj::Block =
        state.mstore.must_get(&agent_block_id).expect("agent block exists");
    assert_eq!(
        agent_block.meta.get(META_KEY_SHELL_SUBBLOCK_ID).and_then(|v| v.as_str()),
        Some(shell_id.as_str())
    );

    // `create` spawns a REAL, persistent interactive shell process (unlike
    // every other non-`#[ignore]`d test in this file, which never spawns
    // one at all) — clean it up directly rather than leaving it running for
    // the rest of the test binary's life. Confirmed live: an earlier
    // version of this test (and `ptyshell_create_defaults_cwd_from_the_agent_block`
    // below) omitted this and left the CI Linux job's `cargo test --workspace`
    // step hanging for hours (a stuck run had to be cancelled). Calling the
    // backend function directly, not the HTTP `stop` endpoint, so this
    // cleanup can't itself be broken by a bug in that handler.
    blockcontroller::delete_controller(&shell_id);
}

/// `#[ignore]` (2026-09-15): same real-process-spawn hang on GitHub-hosted
/// `windows-latest` as `ptyshell_create_returns_a_shell_id_and_inserts_a_real_term_block`
/// above — see that test's doc comment for the full explanation. The
/// handler's own doc comment notes `resync_controller` runs for the reuse
/// path too ("Either way, resync_controller runs before returning"), so
/// this one spawns a real process just as much as the fresh-create path
/// does.
#[tokio::test]
#[ignore]
async fn ptyshell_create_reuses_the_pane_s_existing_shell_instead_of_spawning_a_second_one() {
    // The core of the visible-shell feature: whichever side (agent or
    // human-opened drawer) creates the shell first, the other attaches to
    // the SAME one. This simulates the "human already has the drawer open"
    // direction — a real `view:"term"` sub-block created the way
    // `AgentShellSubblock.tsx` does it (through `createsubblock`, not
    // `PtyShell`), with `term:shellsubblockid` already pointing at it on
    // the agent's own block, exactly as `agent-view.tsx`'s
    // `onSubBlockCreated` callback leaves it.
    let state = test_state();
    let app = build_router(state.clone());

    // Real UUIDs, not human-readable fixture ids: the agent block gets
    // written to via `update_object_meta` (parses its oref through
    // `ORef::parse`, strict about a real-UUID oid, matching every genuine
    // block in the app).
    let agent_block_id = uuid::Uuid::new_v4().to_string();
    let human_shell_id = uuid::Uuid::new_v4().to_string();

    let mut agent_block = crate::backend::obj::Block {
        oid: agent_block_id.clone(),
        ..Default::default()
    };
    state.mstore.insert(&mut agent_block).expect("insert agent block");

    let mut human_shell = crate::backend::obj::Block {
        oid: human_shell_id.clone(),
        parentoref: format!("block:{agent_block_id}"),
        meta: {
            let mut m = crate::backend::obj::MetaMapType::new();
            m.insert("view".to_string(), serde_json::json!("term"));
            m.insert(
                blockcontroller::META_KEY_CONTROLLER.to_string(),
                serde_json::json!(blockcontroller::BLOCK_CONTROLLER_SHELL),
            );
            m
        },
        ..Default::default()
    };
    state.mstore.insert(&mut human_shell).expect("insert human shell block");
    let mut agent_meta = crate::backend::obj::MetaMapType::new();
    agent_meta.insert(META_KEY_SHELL_SUBBLOCK_ID.to_string(), serde_json::json!(human_shell_id));
    crate::server::service::object_helpers::update_object_meta(
        &state.mstore,
        &format!("block:{agent_block_id}"),
        &agent_meta,
    )
    .expect("point agent block at the human's shell");

    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/create",
        serde_json::json!({ "agent_block_id": agent_block_id }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json["shell_id"].as_str(),
        Some(human_shell_id.as_str()),
        "PtyShell must attach to the pane's existing shell, not create a new one"
    );

    // The agent block's pointer is unchanged — `create` didn't mint a
    // second, independent shell and repoint it there instead of reusing.
    let agent_block: crate::backend::obj::Block = state.mstore.must_get(&agent_block_id).unwrap();
    assert_eq!(
        agent_block.meta.get(META_KEY_SHELL_SUBBLOCK_ID).and_then(|v| v.as_str()),
        Some(human_shell_id.as_str())
    );

    blockcontroller::delete_controller(&human_shell_id);
}

#[tokio::test]
async fn ptyshell_rejects_operating_on_a_block_outside_the_calling_agents_own_pane() {
    // Codex P1 on PR #3177, reframed after the reuse feature (see
    // `is_owned_by_agent`'s doc comment): `shell_id` lives in the SAME
    // namespace as every other pane block, and `Layout` exposes block ids
    // for ordinary panes — without this check, an agent could point
    // PtyShellInput/PtyShellStop/etc. at a completely unrelated pane
    // (another agent's own CLI pane, a human's terminal). This inserts a
    // real "shell"-controller block parented to a DIFFERENT agent and
    // asserts every mutating/reading endpoint refuses to touch it when the
    // request claims a different `agent_block_id`.
    let state = test_state();
    let app = build_router(state.clone());

    let mut foreign = crate::backend::obj::Block {
        oid: "someone-elses-real-pane".to_string(),
        parentoref: "block:someone-elses-agent".to_string(),
        meta: {
            let mut m = crate::backend::obj::MetaMapType::new();
            m.insert("view".to_string(), serde_json::json!("term"));
            m.insert(
                blockcontroller::META_KEY_CONTROLLER.to_string(),
                serde_json::json!(blockcontroller::BLOCK_CONTROLLER_SHELL),
            );
            m
        },
        ..Default::default()
    };
    state.mstore.insert(&mut foreign).expect("insert foreign block");

    let (_, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/input",
        serde_json::json!({ "shell_id": "someone-elses-real-pane", "agent_block_id": "attacking-agent", "text": "hi" }),
    )
    .await;
    assert_eq!(json["written"], serde_json::json!(false));
    assert!(json["error"].as_str().unwrap_or("").contains("not a shell belonging to this agent's own pane"));

    let (_, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/resize",
        serde_json::json!({ "shell_id": "someone-elses-real-pane", "agent_block_id": "attacking-agent", "rows": 30, "cols": 100 }),
    )
    .await;
    assert_eq!(json["resized"], serde_json::json!(false));

    let (_, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/read",
        serde_json::json!({ "shell_id": "someone-elses-real-pane", "agent_block_id": "attacking-agent" }),
    )
    .await;
    assert_eq!(json["content"], serde_json::json!(""));

    let (_, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/stop",
        serde_json::json!({ "shell_id": "someone-elses-real-pane", "agent_block_id": "attacking-agent" }),
    )
    .await;
    assert_eq!(json["released"], serde_json::json!(false));

    // The foreign block must still exist and be untouched.
    let still_there: Result<crate::backend::obj::Block, _> =
        state.mstore.must_get("someone-elses-real-pane");
    assert!(still_there.is_ok(), "ptyshell/* must not delete a block outside the caller's own pane");

    // The LEGITIMATE owner (matching agent_block_id) can still act on it —
    // proves the rejection above is about ownership, not a broken check.
    let (_, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/resize",
        serde_json::json!({ "shell_id": "someone-elses-real-pane", "agent_block_id": "someone-elses-agent", "rows": 30, "cols": 100 }),
    )
    .await;
    assert_eq!(json["resized"], serde_json::json!(false), "no live controller yet, but ownership check must pass");
    assert!(!json["error"].as_str().unwrap_or("").contains("not a shell belonging"));
}

/// `#[ignore]` (2026-09-15): same real-process-spawn hang on GitHub-hosted
/// `windows-latest` as `ptyshell_create_returns_a_shell_id_and_inserts_a_real_term_block`
/// above — see that test's doc comment for the full explanation. This one
/// hits the identical `/api/v1/ptyshell/create` code path.
#[tokio::test]
#[ignore]
async fn ptyshell_create_defaults_cwd_from_the_agent_block() {
    // Codex P1 on PR #3177: without this fallback, the PTY spawns in
    // agentmux-srv's own cwd rather than the agent's worktree — mirrors
    // `handle_shell_create`'s identical fallback.
    let state = test_state();
    let app = build_router(state.clone());

    let cwd = std::env::current_dir().unwrap().to_string_lossy().to_string();
    let mut agent_block = crate::backend::obj::Block {
        oid: "agent-with-a-cwd".to_string(),
        meta: {
            let mut m = crate::backend::obj::MetaMapType::new();
            m.insert("cmd:cwd".to_string(), serde_json::json!(cwd.clone()));
            m
        },
        ..Default::default()
    };
    state.mstore.insert(&mut agent_block).expect("insert agent block");

    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/create",
        serde_json::json!({ "agent_block_id": "agent-with-a-cwd" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let shell_id = json["shell_id"].as_str().unwrap().to_string();

    let block: crate::backend::obj::Block = state.mstore.must_get(&shell_id).unwrap();
    assert_eq!(
        block.meta.get(blockcontroller::META_KEY_CMD_CWD).and_then(|v| v.as_str()),
        Some(cwd.as_str())
    );

    // See the identical cleanup note in
    // `ptyshell_create_returns_a_shell_id_and_inserts_a_real_term_block`.
    blockcontroller::delete_controller(&shell_id);
}

#[tokio::test]
async fn ptyshell_status_on_unknown_id_is_a_plain_not_running_answer() {
    let state = test_state();
    let app = build_router(state.clone());
    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/status",
        serde_json::json!({ "shell_id": "no-such-shell", "agent_block_id": "whoever" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["running"], serde_json::json!(false));
    assert!(json["exit_code"].is_null());
}

#[tokio::test]
async fn ptyshell_input_on_unknown_id_reports_written_false_with_a_reason() {
    let state = test_state();
    let app = build_router(state.clone());
    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/input",
        serde_json::json!({ "shell_id": "no-such-shell", "agent_block_id": "whoever", "text": "hello" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["written"], serde_json::json!(false));
    // Caught by the ownership check before ever reaching
    // `blockcontroller::send_input` — an unrecognized id is
    // indistinguishable from "not this agent's own pane" by design.
    assert!(json["error"].as_str().unwrap_or("").contains("not a shell belonging to this agent's own pane"));
}

#[tokio::test]
async fn ptyshell_stop_on_unknown_id_reports_not_released() {
    let state = test_state();
    let app = build_router(state.clone());
    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/stop",
        serde_json::json!({ "shell_id": "no-such-shell", "agent_block_id": "whoever" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["released"], serde_json::json!(false));
}

#[tokio::test]
async fn ptyshell_input_locks_the_shell_and_stop_releases_it_early() {
    // The locking feature: input/resize stamp an expiry timestamp the
    // frontend reads to gate human keyboard input, BEFORE attempting the
    // write itself (ReAgent P1 on PR #3194 — locking only on success left
    // the lock unset for the write's entire duration, exactly the window
    // controllerinput's own lock check needs it to already exist to catch
    // anything). PtyShellStop clears it immediately rather than waiting
    // for AGENT_LOCK_WINDOW_MS to lapse.
    let state = test_state();
    let app = build_router(state.clone());

    // Real UUIDs — the lock write goes through `update_object_meta`, strict
    // about a real-UUID oid (see the identical note on the reuse test above).
    let agent_block_id = uuid::Uuid::new_v4().to_string();
    let shell_id = uuid::Uuid::new_v4().to_string();

    let mut agent_block = crate::backend::obj::Block {
        oid: agent_block_id.clone(),
        ..Default::default()
    };
    state.mstore.insert(&mut agent_block).expect("insert agent block");
    let mut shell = crate::backend::obj::Block {
        oid: shell_id.clone(),
        parentoref: format!("block:{agent_block_id}"),
        meta: {
            let mut m = crate::backend::obj::MetaMapType::new();
            m.insert("view".to_string(), serde_json::json!("term"));
            m
        },
        ..Default::default()
    };
    state.mstore.insert(&mut shell).expect("insert shell block");

    let before = agentmux_common::time::now_ms();
    let (_, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/input",
        serde_json::json!({ "shell_id": shell_id, "agent_block_id": agent_block_id, "text": "hi" }),
    )
    .await;
    // No live controller for this synthetic block, so the PTY write itself
    // fails — but the ownership check passed (a different error, not the
    // "not a shell belonging..." rejection), which is what proves the lock
    // write below came from the REAL request path, not a bypassed check.
    assert!(!json["error"].as_str().unwrap_or("").contains("not a shell belonging"));

    // The lock must be set by the real HTTP call itself — unconditionally,
    // before the (here, failing) write is even attempted — not merely
    // something this test simulates after the fact.
    let locked_block: crate::backend::obj::Block = state.mstore.must_get(&shell_id).unwrap();
    let until = locked_block.meta.get(META_KEY_AGENT_LOCK_UNTIL).and_then(|v| v.as_i64()).unwrap();
    assert!(until > before, "lock expiry must be in the future");
    assert!(until <= before + AGENT_LOCK_WINDOW_MS + 1000, "lock window should be short, not indefinite");

    let (_, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/stop",
        serde_json::json!({ "shell_id": shell_id, "agent_block_id": agent_block_id }),
    )
    .await;
    assert_eq!(json["released"], serde_json::json!(true));

    let unlocked_block: crate::backend::obj::Block = state.mstore.must_get(&shell_id).unwrap();
    assert!(
        unlocked_block.meta.get(META_KEY_AGENT_LOCK_UNTIL).is_none(),
        "stop must clear the lock, not just let it expire"
    );

    // The block itself must still exist — stop() never deletes it (this
    // shell is shared/pane-scoped now, not a private disposable one).
    assert!(state.mstore.get::<crate::backend::obj::Block>(&shell_id).unwrap().is_some());
}

/// Real end-to-end PTY spawn: create a shell, type a command, read the
/// output back, confirm it actually ran. `#[ignore]` because it spawns a
/// genuine OS process (matches this codebase's existing convention for
/// real-process/real-daemon tests, e.g. `backend::container`'s Docker-gated
/// test) rather than the mocked `ConnInterface` every other PTY test in
/// `blockcontroller::shell::tests` uses — that mocking happens at the
/// `ShellController` level, which this test intentionally exercises through
/// its real HTTP handlers end-to-end instead.
///
/// Run manually with: `cargo test -p agentmux-srv --bin agentmux-srv
/// ptyshell_create_input_read_stop_round_trips_through_a_real_pty --
/// --ignored --nocapture`
#[tokio::test]
#[ignore]
async fn ptyshell_create_input_read_stop_round_trips_through_a_real_pty() {
    // Kept `AppState` handle (not `test_router()`) so the lock meta can be
    // asserted directly against the store below.
    let state = test_state();
    let app = build_router(state.clone());

    // A real block, not just a fixture id: `create`'s atomic claim-or-lose
    // step (Codex P2 on PR #3194) does a hard `must_get` on the agent
    // block to check/set its shellsubblockid pointer inside one
    // transaction — unlike the old best-effort parent-link, a genuinely
    // missing agent block is now a real error, matching every actual
    // caller in production (agent_block_id always names a real, live pane).
    let mut agent_block = crate::backend::obj::Block {
        oid: "test-agent-block".to_string(),
        ..Default::default()
    };
    state.mstore.insert(&mut agent_block).expect("insert agent block");

    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/create",
        serde_json::json!({ "agent_block_id": "test-agent-block" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let shell_id = json["shell_id"].as_str().unwrap().to_string();

    // Give the PTY a moment to spawn its shell before typing into it.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    let marker = "ptyshell-live-test-marker-4f9a";
    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/input",
        serde_json::json!({ "shell_id": shell_id, "agent_block_id": "test-agent-block", "text": format!("echo {marker}\r\n") }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["written"], serde_json::json!(true), "input write failed: {json:?}");

    // A successful write must lock the shell out from human input — the
    // whole point of the feature. Assert it directly against the store
    // rather than adding a frontend round trip to this backend test.
    let locked_block: crate::backend::obj::Block = state.mstore.must_get(&shell_id).unwrap();
    let lock_until = locked_block.meta.get(META_KEY_AGENT_LOCK_UNTIL).and_then(|v| v.as_i64());
    assert!(
        lock_until.is_some_and(|until| until > agentmux_common::time::now_ms()),
        "a successful PtyShellInput must set a future term:agentlockuntil"
    );

    // Poll rather than a single fixed sleep — shell startup + echo latency
    // varies by machine/OS.
    let mut content = String::new();
    for i in 0..40 {
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        let (_, json) = post_shell(
        &state,
        &app,
            "/api/v1/ptyshell/read",
            serde_json::json!({ "shell_id": shell_id, "agent_block_id": "test-agent-block" }),
        )
        .await;
        content = json["content"].as_str().unwrap_or("").to_string();
        let (_, status_json) = post_shell(
        &state,
        &app,
            "/api/v1/ptyshell/status",
            serde_json::json!({ "shell_id": shell_id, "agent_block_id": "test-agent-block" }),
        )
        .await;
        eprintln!("[poll {i}] status={status_json:?} content={content:?}");
        if content.contains(marker) {
            break;
        }
    }
    assert!(
        content.contains(marker),
        "expected echoed marker in PTY output, got: {content:?}"
    );

    // `since`: a read from the returned end has only what came after it
    // (Terminal's read and wait, SPEC_AGENT_TERMINAL_DRIVING_2026_10_15.md §4.2).
    let (_, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/read",
        serde_json::json!({ "shell_id": shell_id, "agent_block_id": "test-agent-block" }),
    )
    .await;
    let end = json["end"].as_u64().expect("read returns end");
    assert!(end > 0);
    let second = "ptyshell-live-test-second-7c21";
    post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/input",
        serde_json::json!({ "shell_id": shell_id, "agent_block_id": "test-agent-block", "text": format!("echo {second}\r") }),
    )
    .await;
    let mut since_content = String::new();
    for _ in 0..40 {
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        let (_, json) = post_shell(
        &state,
        &app,
            "/api/v1/ptyshell/read",
            serde_json::json!({ "shell_id": shell_id, "agent_block_id": "test-agent-block", "since": end }),
        )
        .await;
        since_content = json["content"].as_str().unwrap_or("").to_string();
        if since_content.contains(second) {
            assert!(json["end"].as_u64().unwrap() > end);
            break;
        }
    }
    assert!(since_content.contains(second), "since read: {since_content:?}");
    assert!(!since_content.contains(marker), "since read must not repeat earlier output: {since_content:?}");

    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/status",
        serde_json::json!({ "shell_id": shell_id, "agent_block_id": "test-agent-block" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["running"], serde_json::json!(true));

    // stop() releases the lock but must NOT kill the shell — it's shared
    // with whatever human drawer might attach to it later.
    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/stop",
        serde_json::json!({ "shell_id": shell_id, "agent_block_id": "test-agent-block" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["released"], serde_json::json!(true));

    let (_, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/status",
        serde_json::json!({ "shell_id": shell_id, "agent_block_id": "test-agent-block" }),
    )
    .await;
    assert_eq!(json["running"], serde_json::json!(true), "stop must not kill the shared shell");

    // Actually kill it now, for real, so this test doesn't leave a live
    // process running for the rest of the binary's life — see the
    // identical cleanup note on the other real-spawn tests in this file.
    blockcontroller::delete_controller(&shell_id);
}

/// Regression test for the "typing `exit` loops the pane" bug
/// (`docs/specs/SPEC_TERM_EXIT_RESPAWN_LOOP_2026_09_15.md`): once a pane's
/// shell has actually exited, `PtyShellCreate` must NOT silently respawn it
/// in place — `try_attach_to_existing_shell` used to call
/// `resync_controller` unconditionally, which respawns any `STATUS_DONE`
/// controller, so every later `PtyShellCreate` against the same pane kept
/// resurrecting the same block and appending a fresh shell-startup banner
/// to its already-`exit`-terminated, append-only `term` scrollback —
/// visually indistinguishable from the exited shell's own output looping.
/// The fix: treat an exited shell like a stale pointer and fall through to
/// creating a genuinely fresh shell block instead.
///
/// `#[ignore]` for the same reason as the other real-PTY tests in this
/// file (see `ptyshell_create_input_read_stop_round_trips_through_a_real_pty`'s
/// doc comment) — spawns a real, interactive shell process, which hangs on
/// GitHub-hosted `windows-latest` runners. Run manually with: `cargo test
/// -p agentmux-srv --bin agentmux-srv
/// ptyshell_create_does_not_respawn_a_shell_that_already_exited --
/// --ignored --nocapture`
#[tokio::test]
#[ignore]
async fn ptyshell_create_does_not_respawn_a_shell_that_already_exited() {
    let state = test_state();
    let app = build_router(state.clone());

    let mut agent_block = crate::backend::obj::Block {
        oid: "test-agent-block".to_string(),
        ..Default::default()
    };
    state.mstore.insert(&mut agent_block).expect("insert agent block");

    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/create",
        serde_json::json!({ "agent_block_id": "test-agent-block" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let first_shell_id = json["shell_id"].as_str().unwrap().to_string();

    // Give the PTY a moment to spawn its shell before typing into it.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/input",
        serde_json::json!({ "shell_id": first_shell_id, "agent_block_id": "test-agent-block", "text": "exit\r\n" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["written"], serde_json::json!(true), "input write failed: {json:?}");

    // Poll until the controller actually reports done — shell teardown
    // latency varies by machine/OS, same as the round-trip test above.
    // Budgeted generously (was 40x250ms=10s, uncomfortably tight): STATUS_DONE
    // isn't published until the wait/cleanup task's flusher-drain wait
    // resolves, and that hits its full 10s `FLUSHER_DRAIN_TIMEOUT` on
    // essentially every ordinary `cmd.exe` exit on Windows (discovered live
    // while adding the close-on-exit tests — see
    // `ptyshell_create_does_not_close_the_parented_shell_pane_after_exit`'s
    // own comment, and the close-on-exit trigger's comment in lifecycle.rs).
    let mut done = false;
    for _ in 0..60 {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let (_, status_json) = post_shell(
        &state,
        &app,
            "/api/v1/ptyshell/status",
            serde_json::json!({ "shell_id": first_shell_id, "agent_block_id": "test-agent-block" }),
        )
        .await;
        if status_json["running"] == serde_json::json!(false) {
            done = true;
            break;
        }
    }
    assert!(done, "expected the shell to report not-running after `exit`");

    // The pane's one shell already exited — a subsequent PtyShellCreate
    // must create a fresh shell, not respawn the dead one in place.
    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/create",
        serde_json::json!({ "agent_block_id": "test-agent-block" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let second_shell_id = json["shell_id"].as_str().unwrap().to_string();
    assert_ne!(
        second_shell_id, first_shell_id,
        "PtyShellCreate must not silently respawn an already-exited shell in the same block"
    );

    // The pane's pointer must now follow the fresh shell, not the dead one.
    let agent_block: crate::backend::obj::Block =
        state.mstore.must_get("test-agent-block").expect("agent block exists");
    assert_eq!(
        agent_block.meta.get(META_KEY_SHELL_SUBBLOCK_ID).and_then(|v| v.as_str()),
        Some(second_shell_id.as_str())
    );

    blockcontroller::delete_controller(&first_shell_id);
    blockcontroller::delete_controller(&second_shell_id);
}

/// A running pane shell is reused only on its own connection: asked for on
/// another, the call is refused with 409 and a remedy, and the shell is left
/// running as it was, not restarted (#4253). The shell here is a local one
/// whose meta is relabelled as a WSL connection, so no WSL is needed. (An
/// exited shell is replaced before any connection check, the path
/// `ptyshell_create_does_not_respawn_a_shell_that_already_exited` covers;
/// relabelling an exited shell here would instead trip the resync's own
/// connection-change restart, which a real shell's fixed connection never does.)
///
/// `#[ignore]`d like the other real-PTY tests in this file. Run manually:
/// `cargo test -p agentmux-srv --bin agentmux-srv
/// a_running_ptyshell_on_another_connection_is_refused_and_left_running
/// -- --ignored --nocapture`
#[tokio::test]
#[ignore]
async fn a_running_ptyshell_on_another_connection_is_refused_and_left_running() {
    let state = test_state();
    let app = build_router(state.clone());

    let mut agent_block = crate::backend::obj::Block {
        oid: "conn-agent-block".to_string(),
        ..Default::default()
    };
    state.mstore.insert(&mut agent_block).expect("insert agent block");

    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/create",
        serde_json::json!({ "agent_block_id": "conn-agent-block" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let first_shell_id = json["shell_id"].as_str().unwrap().to_string();
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    let mut shell_block: crate::backend::obj::Block =
        state.mstore.must_get(&first_shell_id).expect("shell block exists");
    shell_block.meta.insert(
        blockcontroller::META_KEY_CONNECTION.to_string(),
        serde_json::json!("wsl://Fake"),
    );
    state.mstore.update(&mut shell_block).expect("relabel the shell");

    // Running on wsl://Fake: a local request is refused with a remedy that works.
    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/create",
        serde_json::json!({ "agent_block_id": "conn-agent-block" }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json:?}");
    let error = json["error"].as_str().unwrap_or_default();
    assert!(error.contains("wsl://Fake") && error.contains("exit"), "{error}");

    // Refused, not touched: the same shell still runs.
    let (_, status_json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/status",
        serde_json::json!({ "shell_id": first_shell_id, "agent_block_id": "conn-agent-block" }),
    )
    .await;
    assert_eq!(status_json["running"], serde_json::json!(true));
    let agent_block: crate::backend::obj::Block =
        state.mstore.must_get("conn-agent-block").expect("agent block exists");
    assert_eq!(
        agent_block.meta.get(META_KEY_SHELL_SUBBLOCK_ID).and_then(|v| v.as_str()),
        Some(first_shell_id.as_str())
    );

    blockcontroller::delete_controller(&first_shell_id);
}

/// pane.open over HTTP (the agents' path) on an SSH host: refused without
/// the agent's signed identity when the host is the `connection` field, and
/// refused outright in a caller's `meta`; this computer and WSL open as before.
#[tokio::test]
async fn http_pane_open_on_an_ssh_host_needs_the_agents_identity() {
    let state = test_state();
    let app = build_router(state.clone());
    let body = serde_json::json!({ "view": "editor", "file": "/home/u/a.txt", "connection": "user@pane-open-test" });
    let (status, json) = post_json(&app, "/api/v1/pane/open", body).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{json:?}");
    assert!(json["error"].as_str().unwrap_or("").contains("signed identity"), "{json:?}");
    let body = serde_json::json!({ "view": "files", "meta": { "view": "files", "files:path": "~", "connection": "user@pane-open-test" } });
    let (status, json) = post_json(&app, "/api/v1/pane/open", body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{json:?}");
    let (status, json) = post_json(
        &app,
        "/api/v1/pane/open",
        serde_json::json!({ "view": "media", "file": "/x.png", "connection": "local" }),
    )
    .await;
    assert_ne!(status, StatusCode::FORBIDDEN, "{json:?}");
}

/// The askpass route answers only a live per-ssh secret: a forged one is
/// refused, and a real one with no window to ask the user in is refused too,
/// never answered on the user's behalf (remote::askpass).
#[tokio::test]
async fn askpass_answers_only_a_live_secret_and_only_through_the_user() {
    use crate::backend::remote::askpass;
    let state = test_state();
    let app = build_router(state.clone());

    let (status, _) = post_json(
        &app,
        "/api/v1/askpass",
        serde_json::json!({ "secret": "amxa_forged", "prompt": "password: " }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "an agent holding only the auth key cannot ask");

    let secret = askpass::grant(askpass::AskpassGrant {
        agent_block_id: "askpass-no-such-block".into(),
        agent: "korp".into(),
        connection: "area54".into(),
        user_pane: false,
    });
    let (status, json) = post_json(
        &app,
        "/api/v1/askpass",
        serde_json::json!({ "secret": secret, "prompt": "password: " }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json:?}");
    assert!(json.get("answer").is_none());
    askpass::revoke(&secret);
}

/// An agent's Shell on an SSH host runs only with the user's consent: with no
/// window to ask in (as here), it is refused and nothing starts.
#[tokio::test]
async fn an_agents_ssh_shell_without_consent_never_starts() {
    let state = test_state();
    let app = build_router(state.clone());
    let mut agent_block = crate::backend::obj::Block {
        oid: "ssh-consent-agent".to_string(),
        ..Default::default()
    };
    agent_block.meta.insert(
        "cmd:env".to_string(),
        serde_json::json!({ "AGENTMUX_AGENT_ID": "korp" }),
    );
    state.mstore.insert(&mut agent_block).expect("insert agent block");

    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/shell/create",
        serde_json::json!({
            "agent_block_id": "ssh-consent-agent",
            "cmd": "touch /tmp/should-not-run",
            "connection": "test-consent-host",
        }),
    )
    .await;
    // 403 without consent; 400 on a machine with no ssh. Never started.
    assert!(
        status == StatusCode::FORBIDDEN || status == StatusCode::BAD_REQUEST,
        "{status}: {json:?}"
    );
    assert!(json.get("shell_id").is_none(), "{json:?}");
}

/// An agent's PtyShell has the agent's plain-`gh` guard: `GH_CONFIG_DIR` in the
/// shell is the agent's guard directory, as in its `Shell` and its own CLI, so
/// `gh` typed into the shell cannot act as the user.
///
/// `#[ignore]`d like the other real-PTY tests here. Run manually:
/// `cargo test -p agentmux-srv --bin agentmux-srv
/// an_agents_ptyshell_has_the_gh_guard -- --ignored --nocapture`
#[tokio::test]
#[ignore]
async fn an_agents_ptyshell_has_the_gh_guard() {
    let state = test_state();
    let app = build_router(state.clone());

    let mut agent_block = crate::backend::obj::Block {
        oid: "guard-agent-block".to_string(),
        ..Default::default()
    };
    agent_block.meta.insert(
        "cmd:env".to_string(),
        serde_json::json!({ "AGENTMUX_AGENT_ID": "PtyGuardLive" }),
    );
    state.mstore.insert(&mut agent_block).expect("insert agent block");

    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/create",
        serde_json::json!({ "agent_block_id": "guard-agent-block" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let shell_id = json["shell_id"].as_str().unwrap().to_string();
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    let echo = if cfg!(windows) { "echo GH=[%GH_CONFIG_DIR%]\r\n" } else { "echo GH=[$GH_CONFIG_DIR]\n" };
    let (status, _) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/input",
        serde_json::json!({ "shell_id": shell_id, "agent_block_id": "guard-agent-block", "text": echo }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let want = crate::backend::gh_guard::agent_gh_config_dir(
        &crate::backend::gh_guard::guard_config_home(),
        Some("ptyguardlive"),
    );
    let want = format!("GH=[{}]", want.display());
    let mut content = String::new();
    for _ in 0..40 {
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        let (_, json) = post_shell(
        &state,
        &app,
            "/api/v1/ptyshell/read",
            serde_json::json!({ "shell_id": shell_id, "agent_block_id": "guard-agent-block" }),
        )
        .await;
        content = json["content"].as_str().unwrap_or("").to_string();
        if content.contains(&want) {
            break;
        }
    }
    blockcontroller::delete_controller(&shell_id);
    assert!(content.contains(&want), "expected {want} in the shell's output, got: {content:?}");
}

/// Two first `PtyShell` calls on different connections: the claim's winner has
/// inserted its block and pointer but not started its controller yet. The
/// loser must not take that block for one left from before a restart: it gets
/// 409 and the winner's pointer stays (#4253). No PTY is spawned, so this runs
/// on CI.
#[tokio::test]
async fn a_concurrent_ptyshell_on_another_connection_leaves_the_winner_alone() {
    let state = test_state();
    let app = build_router(state.clone());

    // The winner's block, as the claim left it: stamped with this run, no controller yet.
    let mut winner = crate::backend::obj::Block {
        oid: "in-flight-shell".to_string(),
        parentoref: "block:race-agent-block".to_string(),
        ..Default::default()
    };
    winner.meta.insert(
        blockcontroller::META_KEY_CONNECTION.to_string(),
        serde_json::json!("wsl://Fake"),
    );
    winner.meta.insert(
        super::http_shell::META_KEY_PTYSHELL_BOOT_ID.to_string(),
        serde_json::json!(&*state.boot_id),
    );
    state.mstore.insert(&mut winner).expect("insert winner");
    let mut agent_block = crate::backend::obj::Block {
        oid: "race-agent-block".to_string(),
        subblockids: Some(vec!["in-flight-shell".to_string()]),
        ..Default::default()
    };
    agent_block.meta.insert(
        META_KEY_SHELL_SUBBLOCK_ID.to_string(),
        serde_json::json!("in-flight-shell"),
    );
    state.mstore.insert(&mut agent_block).expect("insert agent block");

    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/create",
        serde_json::json!({ "agent_block_id": "race-agent-block" }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json:?}");
    assert!(blockcontroller::get_block_controller_status("in-flight-shell").is_none());
    let agent_block: crate::backend::obj::Block =
        state.mstore.must_get("race-agent-block").expect("agent block exists");
    assert_eq!(
        agent_block.meta.get(META_KEY_SHELL_SUBBLOCK_ID).and_then(|v| v.as_str()),
        Some("in-flight-shell")
    );
}

/// After a srv restart a pane's shell block has no controller. Asked for on
/// another connection than the block's, it is replaced by a fresh shell, not
/// revived on its old connection and then refused (#4253).
///
/// `#[ignore]`d like the other real-PTY tests here (the fresh shell is real).
/// Run manually: `cargo test -p agentmux-srv --bin agentmux-srv
/// a_pre_restart_ptyshell_on_another_connection_is_replaced -- --ignored --nocapture`
#[tokio::test]
#[ignore]
async fn a_pre_restart_ptyshell_on_another_connection_is_replaced() {
    let state = test_state();
    let app = build_router(state.clone());

    // A shell block as a previous srv run left it: on wsl://Fake, no controller.
    let mut old_shell = crate::backend::obj::Block {
        oid: "pre-restart-shell".to_string(),
        parentoref: "block:restart-agent-block".to_string(),
        ..Default::default()
    };
    old_shell.meta.insert("view".to_string(), serde_json::json!("term"));
    old_shell.meta.insert(
        blockcontroller::META_KEY_CONTROLLER.to_string(),
        serde_json::json!(blockcontroller::BLOCK_CONTROLLER_SHELL),
    );
    old_shell.meta.insert(
        blockcontroller::META_KEY_CONNECTION.to_string(),
        serde_json::json!("wsl://Fake"),
    );
    state.mstore.insert(&mut old_shell).expect("insert old shell");
    let mut agent_block = crate::backend::obj::Block {
        oid: "restart-agent-block".to_string(),
        subblockids: Some(vec!["pre-restart-shell".to_string()]),
        ..Default::default()
    };
    agent_block.meta.insert(
        META_KEY_SHELL_SUBBLOCK_ID.to_string(),
        serde_json::json!("pre-restart-shell"),
    );
    state.mstore.insert(&mut agent_block).expect("insert agent block");

    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/create",
        serde_json::json!({ "agent_block_id": "restart-agent-block" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json:?}");
    let shell_id = json["shell_id"].as_str().unwrap().to_string();
    assert_ne!(shell_id, "pre-restart-shell");
    assert!(
        blockcontroller::get_block_controller_status("pre-restart-shell").is_none(),
        "the old shell must not be revived on its old connection"
    );
    let agent_block: crate::backend::obj::Block =
        state.mstore.must_get("restart-agent-block").expect("agent block exists");
    assert_eq!(
        agent_block.meta.get(META_KEY_SHELL_SUBBLOCK_ID).and_then(|v| v.as_str()),
        Some(shell_id.as_str())
    );

    blockcontroller::delete_controller(&shell_id);
}

/// A shell that has EXITED must not still hold an agent lease over the
/// human's keyboard (`blockcontroller::agent_lock`, wired from the
/// wait/cleanup task in `shell/lifecycle.rs`).
///
/// Why this matters beyond tidiness: the lease drops human `controllerinput`
/// keystrokes outright. Leaving one attached to a dead PTY means the pane
/// silently swallows whatever the human types next — including `exit` itself,
/// the one key sequence the close-on-exit work
/// (`SPEC_TERM_EXIT_RESPAWN_LOOP_2026_09_15.md` §10) exists to honour.
///
/// The lease seeded here is deliberately far longer than the real
/// `AGENT_LOCK_WINDOW_MS` (4s). A real lease would lapse on its own during
/// the multi-second wait for the shell to be reaped below, so this test
/// would pass with the release wiring deleted — it would be measuring the
/// clock, not the fix. A 10-minute lease can only be cleared by the exit
/// path itself.
///
/// `#[ignore]`d like this file's other real-PTY tests (they hang on
/// GitHub-hosted `windows-latest` runners; tracked, unrelated cause). Run
/// manually: `cargo test -p agentmux-srv --bin agentmux-srv
/// an_exited_shell_does_not_keep_the_agent_lease -- --ignored --nocapture`
#[tokio::test]
#[ignore]
async fn an_exited_shell_does_not_keep_the_agent_lease() {
    let state = test_state();
    let app = build_router(state.clone());

    let mut agent_block = crate::backend::obj::Block {
        oid: "lease-exit-agent-block".to_string(),
        ..Default::default()
    };
    state.mstore.insert(&mut agent_block).expect("insert agent block");

    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/create",
        serde_json::json!({ "agent_block_id": "lease-exit-agent-block" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let shell_id = json["shell_id"].as_str().unwrap().to_string();

    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    // The agent types `exit` into the shell it's driving. This write takes a
    // real lease through the production path (`lock_shell_for_agent`) as a
    // side effect — proving the lease is genuinely live at the moment the
    // shell starts going away, not just something this test invented.
    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/input",
        serde_json::json!({ "shell_id": shell_id, "agent_block_id": "lease-exit-agent-block", "text": "exit\r\n" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["written"], serde_json::json!(true), "input write failed: {json:?}");
    assert!(
        blockcontroller::agent_lock::is_locked(&shell_id),
        "precondition: an agent write must take a lease"
    );

    // Extend it past the reap wait — see the doc comment.
    blockcontroller::agent_lock::lock_until(&shell_id, agentmux_common::time::now_ms() + 600_000);

    let mut done = false;
    for _ in 0..60 {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let (_, status_json) = post_shell(
        &state,
        &app,
            "/api/v1/ptyshell/status",
            serde_json::json!({ "shell_id": shell_id, "agent_block_id": "lease-exit-agent-block" }),
        )
        .await;
        if status_json["running"] == serde_json::json!(false) {
            done = true;
            break;
        }
    }
    assert!(done, "expected the shell to report not-running after `exit`");

    assert!(
        !blockcontroller::agent_lock::is_locked(&shell_id),
        "an exited shell must release its agent lease, or the pane keeps dropping the human's keystrokes"
    );

    blockcontroller::agent_lock::release(&shell_id);
    blockcontroller::delete_controller(&shell_id);
}

/// Regression test for close-on-exit's PARENT exclusion
/// (`docs/specs/SPEC_TERM_EXIT_RESPAWN_LOOP_2026_09_15.md` §11): a
/// `PtyShellCreate`-spawned block is always a SUB-block (`parentoref`
/// points at the agent block that owns it) — an agent's composer-drawer
/// shell or a headless agent-driven shell, not an independent top-level
/// pane. Closing one of these via `sagas::delete_block::run` leaves the
/// parent's own `term:shellsubblockid` pointer dangling (unrelated to,
/// and untouched by, that generic saga), and the drawer's own "attach or
/// create" logic then silently recreates a fresh shell moments later —
/// reproducing the original respawn loop via a different path, with EXTRA
/// latency, not fixing anything. Live-tested and confirmed exactly this
/// regression before this exclusion was added (§11's own writeup).
///
/// Installs a LOCAL close-on-exit handler directly via
/// `blockcontroller::set_close_on_exit_handler`, bypassing
/// `bootstrap::install_close_on_exit_handler` (needs a full saga-capable
/// `AppState` — `main.rs`'s real boot sequence, not `test_state()`). This
/// verifies `lifecycle.rs`'s decision logic specifically — that it does
/// NOT call the hook at all for a parented block — independent of
/// `sagas::delete_block::run`'s own separately-tested correctness.
/// See `shell_pane_with_no_parent_closes_itself_after_exit` (below) for
/// the positive case (a real top-level pane DOES close).
///
/// `set_close_on_exit_handler`'s `OnceLock` is PROCESS-global and can only
/// be set once — once this test installs its handler, it stays installed
/// for the rest of this test binary's life. Like this file's other
/// real-PTY tests, run this one individually
/// (`cargo test -p agentmux-srv --bin agentmux-srv
/// ptyshell_create_does_not_close_the_parented_shell_pane_after_exit --
/// --ignored --nocapture`), not as part of a bulk `--ignored` run alongside
/// some future test that also wants to install its own handler.
#[tokio::test]
#[ignore]
async fn ptyshell_create_does_not_close_the_parented_shell_pane_after_exit() {
    let state = test_state();
    let app = build_router(state.clone());

    let mut agent_block = crate::backend::obj::Block {
        oid: "test-agent-block".to_string(),
        ..Default::default()
    };
    state.mstore.insert(&mut agent_block).expect("insert agent block");

    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/create",
        serde_json::json!({ "agent_block_id": "test-agent-block" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let shell_id = json["shell_id"].as_str().unwrap().to_string();

    // Sanity: this block really is parented — the property the exclusion
    // is keyed on.
    let shell_block: crate::backend::obj::Block = state.mstore.must_get(&shell_id).unwrap();
    assert_eq!(shell_block.parentoref, "block:test-agent-block");

    let closed: std::sync::Arc<std::sync::Mutex<Option<(String, String)>>> =
        std::sync::Arc::new(std::sync::Mutex::new(None));
    let closed_for_handler = closed.clone();
    blockcontroller::set_close_on_exit_handler(std::sync::Arc::new(
        move |tab_id: String, block_id: String| {
            *closed_for_handler.lock().unwrap() = Some((tab_id, block_id));
        },
    ));

    // Give the PTY a moment to spawn its shell before typing into it.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    let (status, json) = post_shell(
        &state,
        &app,
        "/api/v1/ptyshell/input",
        serde_json::json!({ "shell_id": shell_id, "agent_block_id": "test-agent-block", "text": "exit\r\n" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["written"], serde_json::json!(true), "input write failed: {json:?}");

    // Budget generously — see the sibling test's comment on why (the
    // wait/cleanup task's flusher-drain wait routinely eats the full 10s
    // `FLUSHER_DRAIN_TIMEOUT` on Windows before the close-on-exit decision
    // is even reached).
    tokio::time::sleep(std::time::Duration::from_secs(15)).await;
    assert!(
        closed.lock().unwrap().is_none(),
        "close-on-exit must NOT fire for a parented (sub-block) shell pane"
    );

    blockcontroller::delete_controller(&shell_id);
}

/// Regression test for close-on-exit's positive case
/// (`docs/specs/SPEC_TERM_EXIT_RESPAWN_LOOP_2026_09_15.md` §10): a real
/// top-level pane (no `parentoref` — the `Terminal` widget, opened
/// directly in a tab, matching how the WS `ControllerResyncCommand` path
/// creates one) DOES close itself once its shell exits. Drives the
/// controller directly via `blockcontroller::resync_controller` +
/// `send_input` (not the `/api/v1/ptyshell/*` HTTP family, which always
/// creates a PARENTED sub-block — see the sibling test above) to get a
/// genuinely parent-less block with a REAL tab id, matching what a plain
/// Terminal pane looks like in production.
///
/// Same process-global `OnceLock` caveat as the sibling test — run this
/// one individually too
/// (`cargo test -p agentmux-srv --bin agentmux-srv
/// shell_pane_with_no_parent_closes_itself_after_exit -- --ignored
/// --nocapture`).
#[tokio::test]
#[ignore]
async fn shell_pane_with_no_parent_closes_itself_after_exit() {
    let state = test_state();

    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert("view".to_string(), serde_json::json!("term"));
    meta.insert(
        blockcontroller::META_KEY_CONTROLLER.to_string(),
        serde_json::json!(blockcontroller::BLOCK_CONTROLLER_SHELL),
    );
    #[cfg(windows)]
    {
        meta.insert(blockcontroller::META_KEY_CMD.to_string(), serde_json::json!("cmd.exe"));
        meta.insert("cmd:interactive".to_string(), serde_json::json!(true));
    }
    let mut block = crate::backend::obj::Block {
        oid: "test-toplevel-shell".to_string(),
        // A REAL top-level pane is parented to its TAB, not to nothing —
        // `wcore::block` / `persist_subscriber` both write
        // `format!("tab:{tab_id}")`. An earlier version of this test used
        // `String::new()` here, which never occurs in production and let a
        // `!parentoref.is_empty()` bug ship that disabled close-on-exit
        // for every real pane (§12). Keep this realistic.
        parentoref: "tab:test-real-tab-1".to_string(),
        meta,
        ..Default::default()
    };
    state.mstore.insert(&mut block).expect("insert block");

    let closed: std::sync::Arc<std::sync::Mutex<Option<(String, String)>>> =
        std::sync::Arc::new(std::sync::Mutex::new(None));
    let closed_for_handler = closed.clone();
    blockcontroller::set_close_on_exit_handler(std::sync::Arc::new(
        move |tab_id: String, block_id: String| {
            *closed_for_handler.lock().unwrap() = Some((tab_id, block_id));
        },
    ));

    let registry = state.mstore.shared_agent_registry();
    blockcontroller::resync_controller(
        &block,
        "test-real-tab-1",
        None,
        false,
        true,
        Some(state.broker.clone()),
        Some(state.event_bus.clone()),
        Some(state.mstore.clone()),
        Some(state.filestore.clone()),
        None,
        None,
        registry,
        state.boot_id.clone(),
        &state.auth_key,
        Some(state.config_watcher.clone()),
    )
    .expect("resync/start shell");

    // Give the PTY a moment to spawn its shell before typing into it.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    // cmd.exe queries cursor position (`ESC[6n`, Device Status Report) on
    // interactive startup and blocks waiting for a reply — normally
    // answered automatically by a real terminal emulator (xterm.js, over
    // the WS path a genuine Terminal pane uses) or by
    // `answer_conpty_handshake_if_seen` (the `/api/v1/ptyshell/*` HTTP
    // family's own answer for the same query, since those callers have no
    // frontend attached either). This test has neither, so it answers the
    // query itself the same way: `ESC[1;1R`, a Cursor Position Report.
    blockcontroller::send_input(
        "test-toplevel-shell",
        blockcontroller::BlockInputUnion::data(b"\x1b[1;1R".to_vec()),
        None,
    )
    .expect("answer cursor-position query");
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    blockcontroller::send_input(
        "test-toplevel-shell",
        blockcontroller::BlockInputUnion::data(b"exit\r\n".to_vec()),
        None,
    )
    .expect("send exit");

    // Budget generously — see the sibling test's comment on why
    // (flusher-drain-timeout on Windows).
    let mut fired = None;
    for _ in 0..60 {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        if let Some(v) = closed.lock().unwrap().clone() {
            fired = Some(v);
            break;
        }
    }
    let (fired_tab_id, fired_block_id) =
        fired.expect("close-on-exit handler should have fired for a parent-less shell pane");
    assert_eq!(fired_tab_id, "test-real-tab-1");
    assert_eq!(fired_block_id, "test-toplevel-shell");

    blockcontroller::delete_controller("test-toplevel-shell");
}

/// Codex P1 on PR #3230: a process exit is not by itself grounds to close
/// the pane — the child also dies when the controller is deliberately
/// REPLACED. `resync_controller`'s force path (the terminal's own refresh
/// action, `forcerestart: true`) calls `stop_for_replace`, killing this
/// child, then registers a replacement for the same block. The old wait
/// task still carries `close_on_exit == true`, so without the
/// still-the-current-controller check it would reap that killed child and
/// delete the pane — taking the freshly registered replacement with it —
/// instead of completing the restart.
///
/// Same real-PTY caveats and process-global `OnceLock` caveat as the
/// sibling tests above; run individually
/// (`cargo test -p agentmux-srv --bin agentmux-srv
/// force_restart_does_not_close_the_pane -- --ignored --nocapture`).
#[tokio::test]
#[ignore]
async fn force_restart_does_not_close_the_pane_via_the_old_controllers_exit() {
    let state = test_state();

    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert("view".to_string(), serde_json::json!("term"));
    meta.insert(
        blockcontroller::META_KEY_CONTROLLER.to_string(),
        serde_json::json!(blockcontroller::BLOCK_CONTROLLER_SHELL),
    );
    #[cfg(windows)]
    {
        meta.insert(blockcontroller::META_KEY_CMD.to_string(), serde_json::json!("cmd.exe"));
        meta.insert("cmd:interactive".to_string(), serde_json::json!(true));
    }
    let mut block = crate::backend::obj::Block {
        oid: "test-restart-shell".to_string(),
        parentoref: "tab:test-restart-tab".to_string(),
        meta,
        ..Default::default()
    };
    state.mstore.insert(&mut block).expect("insert block");

    let closed: std::sync::Arc<std::sync::Mutex<Option<(String, String)>>> =
        std::sync::Arc::new(std::sync::Mutex::new(None));
    let closed_for_handler = closed.clone();
    blockcontroller::set_close_on_exit_handler(std::sync::Arc::new(
        move |tab_id: String, block_id: String| {
            *closed_for_handler.lock().unwrap() = Some((tab_id, block_id));
        },
    ));

    let start = |force: bool| {
        blockcontroller::resync_controller(
            &block,
            "test-restart-tab",
            None,
            force,
            true,
            Some(state.broker.clone()),
            Some(state.event_bus.clone()),
            Some(state.mstore.clone()),
            Some(state.filestore.clone()),
            None,
            None,
            state.mstore.shared_agent_registry(),
            state.boot_id.clone(),
            &state.auth_key,
            Some(state.config_watcher.clone()),
        )
    };

    start(false).expect("initial resync/start");
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    // Force-restart: kills this child and registers a replacement — the
    // exact sequence the terminal's refresh action drives.
    start(true).expect("force restart");

    // Well past the old child's reap + the (0ms default) close delay.
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;

    assert!(
        closed.lock().unwrap().is_none(),
        "a force-restart must NOT close the pane — the old controller's child \
         dying is a replacement, not a natural exit"
    );

    blockcontroller::delete_controller("test-restart-shell");
}

/// A plain Terminal-widget pane's shell must receive AGENTMUX_AUTH_KEY (not
/// just AGENTMUX_LOCAL_URL) so a human can run `muxsh`/`muxspect`/`muxopen`/
/// `muxlog` from it — the same role Wave Terminal's `wsh` played, and
/// exactly what those tools' own help text and
/// docs/specs/SPEC_MUXSH_FULL_COLLECTION_2026_09_16.md promise ("run from a
/// pane AgentMux opened, agent or shell"). Before this fix, `ShellController`
/// never injected AGENTMUX_AUTH_KEY at all — only agent panes got it, via
/// PersistentSpawnConfig/SubprocessSpawnConfig's own env_vars — so muxsh
/// failed from every plain Terminal pane with "AGENTMUX_LOCAL_URL /
/// AGENTMUX_AUTH_KEY not set" even though it was being run exactly as
/// documented.
///
/// Same real-PTY caveats and process-global `OnceLock` caveat as the sibling
/// tests above; run individually
/// (`cargo test -p agentmux-srv --bin agentmux-srv
/// plain_terminal_pane_shell_receives_the_instance_auth_key -- --ignored
/// --nocapture`).
#[tokio::test]
#[ignore]
async fn plain_terminal_pane_shell_receives_the_instance_auth_key() {
    let state = test_state();

    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert("view".to_string(), serde_json::json!("term"));
    meta.insert(
        blockcontroller::META_KEY_CONTROLLER.to_string(),
        serde_json::json!(blockcontroller::BLOCK_CONTROLLER_SHELL),
    );
    #[cfg(windows)]
    {
        meta.insert(blockcontroller::META_KEY_CMD.to_string(), serde_json::json!("cmd.exe"));
        meta.insert("cmd:interactive".to_string(), serde_json::json!(true));
    }
    let mut block = crate::backend::obj::Block {
        oid: "test-authkey-shell".to_string(),
        parentoref: "tab:test-authkey-tab".to_string(),
        meta,
        ..Default::default()
    };
    state.mstore.insert(&mut block).expect("insert block");

    let registry = state.mstore.shared_agent_registry();
    blockcontroller::resync_controller(
        &block,
        "test-authkey-tab",
        None,
        false,
        true,
        Some(state.broker.clone()),
        Some(state.event_bus.clone()),
        Some(state.mstore.clone()),
        Some(state.filestore.clone()),
        None,
        None,
        registry,
        state.boot_id.clone(),
        &state.auth_key,
        Some(state.config_watcher.clone()),
    )
    .expect("resync/start shell");

    // Give the PTY a moment to spawn its shell before typing into it.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    // Same cursor-position-query answer as the sibling tests (cmd.exe only).
    #[cfg(windows)]
    {
        blockcontroller::send_input(
            "test-authkey-shell",
            blockcontroller::BlockInputUnion::data(b"\x1b[1;1R".to_vec()),
            None,
        )
        .expect("answer cursor-position query");
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }

    // Dump every AGENTMUX_* var so it lands in the pane's own scrollback,
    // the same place a human's `muxsh` invocation would read it from.
    // Deliberately `env`/`set` (not `printenv NAME` or `echo %NAME%`) — the
    // point is proving AGENTMUX_AUTH_KEY is actually present in the child's
    // real environment, not just testing one specific shell builtin's
    // handling of an unset variable.
    #[cfg(windows)]
    let print_cmd: &[u8] = b"set | findstr AGENTMUX\r\n";
    #[cfg(not(windows))]
    let print_cmd: &[u8] = b"env | grep AGENTMUX\r\n";
    blockcontroller::send_input(
        "test-authkey-shell",
        blockcontroller::BlockInputUnion::data(print_cmd.to_vec()),
        None,
    )
    .expect("send env dump");
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    let scrollback = state
        .filestore
        .read_file("test-authkey-shell", "term")
        .expect("read term scrollback")
        .unwrap_or_default();
    let scrollback = String::from_utf8_lossy(&scrollback);
    assert!(
        scrollback.contains(&state.auth_key),
        "the shell's own env should have included AGENTMUX_AUTH_KEY=\"{}\" \
         into its scrollback, got: {scrollback:?}",
        state.auth_key
    );

    blockcontroller::delete_controller("test-authkey-shell");
}

/// The global `cmd:env` setting reaches a real Terminal pane's shell, through
/// the same `resync_controller` → `ShellController::start` path a pane takes
/// in production, with the block's own `cmd:env` still winning and a global
/// `AGENTMUX_AGENT_ID` still kept out. Before the fix the spawn read a fresh
/// default config instead of `AppState::config_watcher`, so no global value
/// ever arrived.
///
/// Uses the interactive-shell branch (no `cmd`), the only branch that applies
/// `cmd:env`: `$SHELL` on Unix, PowerShell on Windows. Same real-PTY and
/// process-global `OnceLock` caveats as the sibling tests above; run
/// individually (`cargo test -p agentmux-srv --bin agentmux-srv
/// terminal_pane_shell_receives_the_global_cmd_env_setting -- --ignored
/// --nocapture`).
#[tokio::test]
#[ignore]
async fn terminal_pane_shell_receives_the_global_cmd_env_setting() {
    let state = test_state();
    let block_id = "test-global-cmd-env-shell";

    // Loaded the way `config_watcher_fs` loads a saved settings.json.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(wconfig::SETTINGS_FILE);
    std::fs::write(
        &path,
        r#"{ "cmd:env": {
            "AMUX_E2E_GLOBAL": "global-value-7f3a",
            "AMUX_E2E_SHARED": "global-loses-1d8e",
            "AGENTMUX_AGENT_ID": "global-id-leak-5e0b"
        } }"#,
    )
    .unwrap();
    let (settings, errors): (wconfig::SettingsType, _) = wconfig::read_config_file(&path);
    assert!(errors.is_empty(), "{errors:?}");
    state.config_watcher.update_settings(settings);

    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert("view".to_string(), serde_json::json!("term"));
    meta.insert(
        blockcontroller::META_KEY_CONTROLLER.to_string(),
        serde_json::json!(blockcontroller::BLOCK_CONTROLLER_SHELL),
    );
    meta.insert(
        blockcontroller::META_KEY_CMD_ENV.to_string(),
        serde_json::json!({ "AMUX_E2E_SHARED": "block-wins-91c2" }),
    );
    let mut block = crate::backend::obj::Block {
        oid: block_id.to_string(),
        parentoref: "tab:test-global-cmd-env-tab".to_string(),
        meta,
        ..Default::default()
    };
    state.mstore.insert(&mut block).expect("insert block");

    let registry = state.mstore.shared_agent_registry();
    blockcontroller::resync_controller(
        &block,
        "test-global-cmd-env-tab",
        None,
        false,
        true,
        Some(state.broker.clone()),
        Some(state.event_bus.clone()),
        Some(state.mstore.clone()),
        Some(state.filestore.clone()),
        None,
        None,
        registry,
        state.boot_id.clone(),
        &state.auth_key,
        Some(state.config_watcher.clone()),
    )
    .expect("resync/start shell");

    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    // Answer ConPTY's startup cursor-position query, as the siblings do.
    #[cfg(windows)]
    blockcontroller::send_input(
        block_id,
        blockcontroller::BlockInputUnion::data(b"\x1b[1;1R".to_vec()),
        None,
    )
    .expect("answer cursor-position query");

    // The values never appear in the typed command itself, so finding them
    // in the scrollback means the shell's own environment had them.
    #[cfg(windows)]
    let print_cmd: &[u8] =
        b"echo \"[$env:AMUX_E2E_GLOBAL|$env:AMUX_E2E_SHARED|$env:AGENTMUX_AGENT_ID]\"\r\n";
    #[cfg(not(windows))]
    let print_cmd: &[u8] = b"echo \"[$AMUX_E2E_GLOBAL|$AMUX_E2E_SHARED|$AGENTMUX_AGENT_ID]\"\r\n";
    let expected = "[global-value-7f3a|block-wins-91c2|]";

    // Shell startup time varies (PowerShell especially), so poll, re-sending
    // the command now and then in case the first one arrived too early.
    let mut scrollback = String::new();
    for attempt in 0..60 {
        if attempt % 10 == 0 {
            blockcontroller::send_input(
                block_id,
                blockcontroller::BlockInputUnion::data(print_cmd.to_vec()),
                None,
            )
            .expect("send env print");
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let bytes = state
            .filestore
            .read_file(block_id, "term")
            .expect("read term scrollback")
            .unwrap_or_default();
        scrollback = String::from_utf8_lossy(&bytes).into_owned();
        if scrollback.contains(expected) {
            break;
        }
    }
    blockcontroller::delete_controller(block_id);

    assert!(
        scrollback.contains(expected),
        "expected the shell to print {expected:?} from its own env, got: {scrollback:?}"
    );
    assert!(
        !scrollback.contains("global-loses-1d8e"),
        "the block's cmd:env must override the global value"
    );
    assert!(
        !scrollback.contains("global-id-leak-5e0b"),
        "a global AGENTMUX_AGENT_ID must never reach the pane"
    );
}

// ---- identity M4a: the Caller middleware, end to end through the router ----

async fn fallbacks_as(state: AppState, headers: &[(&str, &str)]) -> serde_json::Value {
    let mut req = Request::builder()
        .uri("/agentmux/identity/fallbacks")
        .method("GET");
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let resp = build_router(state)
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

/// A request carrying a token this srv minted is attributed to that UID;
/// the same request without it, or with an unknown one, is unattributed and
/// still served — attribution, never refusal (spec §6.5.3).
#[tokio::test]
async fn m4a_a_minted_token_attributes_the_request_and_nothing_is_refused() {
    let state = test_state();
    state.mstore.attach_token_index().unwrap();
    let token = state.mstore.agent_token_ensure("uid-agenty").unwrap();

    let v = fallbacks_as(
        state.clone(),
        &[("X-AuthKey", "test-secret-key"), ("X-Agent-Token", &token)],
    )
    .await;
    assert_eq!(v["caller"], "uid-agenty", "{v}");

    let v = fallbacks_as(state.clone(), &[("X-AuthKey", "test-secret-key")]).await;
    assert!(v["caller"].is_null(), "{v}");

    let v = fallbacks_as(
        state,
        &[
            ("X-AuthKey", "test-secret-key"),
            ("X-Agent-Token", "not-a-token"),
        ],
    )
    .await;
    assert!(
        v["caller"].is_null(),
        "unknown token: unattributed, not 401 — {v}"
    );
}

/// The token never stands in for the instance key.
#[tokio::test]
async fn m4a_a_token_without_the_auth_key_is_still_unauthorized() {
    let state = test_state();
    state.mstore.attach_token_index().unwrap();
    let token = state.mstore.agent_token_ensure("uid-agenty").unwrap();
    let req = Request::builder()
        .uri("/agentmux/identity/fallbacks")
        .header("X-Agent-Token", &token)
        .body(Body::empty())
        .unwrap();
    let resp = build_router(state).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

/// Through the real LAN-forward route group: a valid token on a LAN-key
/// request is ignored (counted), never lifted to host trust.
#[tokio::test]
async fn m4a_a_token_on_a_lan_key_request_is_not_attributed() {
    let state = test_state();
    state.mstore.attach_token_index().unwrap();
    let token = state.mstore.agent_token_ensure("uid-agenty").unwrap();
    let count = || {
        crate::backend::agent_resolve::uid_fallback_counts()
            .into_iter()
            .find(|(s, _)| *s == "m4.token_on_lan_key")
            .map_or(0, |(_, n)| n)
    };
    let before = count();
    let req = Request::builder()
        .uri("/agentmux/reactive/agent-names")
        .header("X-AuthKey", "test-lan-key")
        .lan_signed(&state, "GET", "/agentmux/reactive/agent-names", b"")
        .header("X-Agent-Token", &token)
        .body(Body::empty())
        .unwrap();
    let resp = build_router(state).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(count() > before);
}

// ---- identity M4a-2: actor-name mismatches, end to end through the router ----

/// Every actor site: `(site, method, uri, body)` naming `actor`. Bodies fail
/// validation *after* the check where they can (bad filename, empty title,
/// bad cron expression, stale UI signature), so no test writes anything
/// real.
fn m4a2_actor_requests(actor: &str) -> Vec<(&'static str, Method, String, serde_json::Value)> {
    use serde_json::json;
    let q = |path: &str, rest: &str| format!("{path}?agent_id={actor}{rest}");
    let ui_auth = json!({"agent_id": actor, "ts_secs": 0, "sig": "", "selector": "body"});
    vec![
        (
            "memory_list",
            Method::GET,
            q("/api/v1/agent/memory/list", ""),
            json!(null),
        ),
        (
            "memory_read",
            Method::GET,
            q("/api/v1/agent/memory/read", "&filename=..%2Fm4a2"),
            json!(null),
        ),
        (
            "memory_write",
            Method::POST,
            "/api/v1/agent/memory/write".into(),
            json!({"agent_id": actor, "filename": "../m4a2", "content": ""}),
        ),
        (
            "memory_history",
            Method::GET,
            q("/api/v1/agent/memory/history", "&filename=..%2Fm4a2"),
            json!(null),
        ),
        (
            "memory_history_search",
            Method::GET,
            q("/api/v1/agent/memory/history/search", "&query=m4a2"),
            json!(null),
        ),
        (
            "memory_diff",
            Method::GET,
            q(
                "/api/v1/agent/memory/diff",
                "&from_version_id=m4a2-a&to_version_id=m4a2-b",
            ),
            json!(null),
        ),
        (
            "memory_revert",
            Method::POST,
            "/api/v1/agent/memory/revert".into(),
            json!({"agent_id": actor, "filename": "../m4a2", "target_version_id": "m4a2"}),
        ),
        (
            "globalmemory_write",
            Method::POST,
            "/api/v1/agent/globalmemory/write".into(),
            json!({"agent_id": actor, "name": "", "content": ""}),
        ),
        (
            "globalmemory_revert",
            Method::POST,
            "/api/v1/agent/globalmemory/revert".into(),
            json!({"agent_id": actor, "id": "m4a2-none", "version_id": "m4a2-none"}),
        ),
        (
            "preset_get",
            Method::GET,
            q("/api/v1/agent/preset/get", ""),
            json!(null),
        ),
        (
            "identity_accounts",
            Method::GET,
            q("/api/v1/agent/identity/accounts", ""),
            json!(null),
        ),
        (
            "identity_validate",
            Method::POST,
            "/api/v1/agent/identity/validate".into(),
            json!({"agent_id": actor, "account_id": "m4a2-none"}),
        ),
        (
            "history_search",
            Method::GET,
            format!("/agentmux/reactive/history/search?agent={actor}&query="),
            json!(null),
        ),
        (
            "work_enqueue",
            Method::POST,
            "/agentmux/work".into(),
            json!({"title": "", "payload": "", "created_by": actor}),
        ),
        (
            "work_claim",
            Method::POST,
            "/agentmux/work/claim".into(),
            json!({"agent_id": actor, "kind": "m4a2-no-such-kind"}),
        ),
        (
            "work_heartbeat",
            Method::POST,
            "/agentmux/work/m4a2-none/heartbeat".into(),
            json!({"agent_id": actor, "attempt": 1}),
        ),
        (
            "work_complete",
            Method::POST,
            "/agentmux/work/m4a2-none/complete".into(),
            json!({"agent_id": actor, "attempt": 1}),
        ),
        (
            "work_release",
            Method::POST,
            "/agentmux/work/m4a2-none/release".into(),
            json!({"agent_id": actor, "attempt": 1}),
        ),
        (
            "cron_create",
            Method::POST,
            "/agentmux/cron".into(),
            json!({"name": "m4a2", "expression": "not cron", "prompt": "", "target": "m4a2-nobody",
                   "created_by": actor, "max_fires": null}),
        ),
        (
            "inject",
            Method::POST,
            "/agentmux/reactive/inject".into(),
            json!({"target_agent": "m4a2-nobody", "message": "hi", "source_agent": actor}),
        ),
        (
            "bus_send",
            Method::POST,
            "/api/bus/send".into(),
            json!({"from": actor, "to": "m4a2-nobody", "payload": "hi"}),
        ),
        (
            "bus_inject",
            Method::POST,
            "/api/bus/inject".into(),
            json!({"from": actor, "target": "m4a2-nobody", "message": "hi"}),
        ),
        (
            "bus_broadcast",
            Method::POST,
            "/api/bus/broadcast".into(),
            json!({"from": actor, "payload": "hi"}),
        ),
        ("ui_auth", Method::POST, "/api/v1/ui/query".into(), ui_auth),
    ]
}

fn m4a2_count(counter: &str) -> u64 {
    crate::backend::agent_resolve::uid_fallback_counts()
        .into_iter()
        .find(|(s, _)| *s == counter)
        .map_or(0, |(_, n)| n)
}

/// Every M4a-2 outcome counter for `site`, so a test can assert that exactly
/// one moved.
fn m4a2_site_counts(site: &str) -> [u64; 4] {
    ["mismatch", "ambiguous", "absent", "unchecked"]
        .map(|outcome| m4a2_count(&format!("m4.actor_{outcome}.{site}")))
}

async fn m4a2_send(
    state: &AppState,
    token: Option<&str>,
    method: Method,
    uri: &str,
    body: &serde_json::Value,
) -> StatusCode {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json");
    if let Some(t) = token {
        req = req.header("X-Agent-Token", t);
    }
    let body = if body.is_null() {
        Body::empty()
    } else {
        Body::from(body.to_string())
    };
    build_router(state.clone())
        .oneshot(req.body(body).unwrap())
        .await
        .unwrap()
        .status()
}

/// Serializes the tests that move the per-site `m4.actor_*` counters with a
/// token: M4a-2's test asserts their exact values, so another test's
/// attributed request to the same site in parallel would break it.
pub(crate) static M4_ACTOR_COUNTERS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The colliding-names fixture ("AgentY" agenty, "AGENTY" agenty-2) plus a
/// third agent, "AgentZ"; the caller is the second agent. At every actor
/// site: naming AgentZ is a mismatch; naming `agenty` or `AGENTY` — which
/// select the caller's row by display name but also the first agent's — is
/// ambiguous; naming its own slug counts nothing. An unattributed request is
/// never checked. Counting changes no status; the inject and bus sites also
/// refuse a mismatch in their body (`sender_claims_tests`).
#[tokio::test]
async fn m4a2_every_actor_site_counts_a_name_that_is_not_plainly_the_callers() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    use crate::backend::storage::agents::test_agent_def;
    let state = test_state();
    for (id, name, slug) in [
        ("uid-m4a2-y", "AgentY", "agenty"),
        ("uid-m4a2-y2", "AGENTY", "agenty-2"),
        ("uid-m4a2-z", "AgentZ", "agentz"),
    ] {
        let mut def = test_agent_def(id, name, "claude", "agent", 1, "");
        def.slug = slug.to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
    }
    state.mstore.attach_token_index().unwrap();
    let token = state.mstore.agent_token_ensure("uid-m4a2-y2").unwrap();

    for (actor, outcome) in [("agentz", 0), ("agenty", 1), ("AGENTY", 1)] {
        for (site, method, uri, body) in m4a2_actor_requests(actor) {
            // The work and jobs routes refuse a name that isn't the token's
            // agent before their handler counts it (`agent_only`).
            if matches!(site, "work_enqueue" | "work_claim" | "work_heartbeat" | "work_complete" | "work_release" | "cron_create") {
                let status = m4a2_send(&state, Some(&token), method, &uri, &body).await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{site}: {actor}");
                continue;
            }
            let mut expected = m4a2_site_counts(site);
            expected[outcome] += 1;
            let with = m4a2_send(&state, Some(&token), method.clone(), &uri, &body).await;
            assert_eq!(m4a2_site_counts(site), expected, "{site}: {actor}");
            let without = m4a2_send(&state, None, method, &uri, &body).await;
            assert_eq!(
                m4a2_site_counts(site),
                expected,
                "{site}: unattributed is not checked"
            );
            // M4a-2's counting changes no response. Since M4c-2 the owner of
            // a self-scoped site is the Caller when attributed (§6.5.9), so
            // there the token — not the count — does change it, by design. A
            // global-memory writer or reverter is refused when the token names
            // another agent, so those answer differently too.
            let owner_is_the_caller = site.starts_with("memory_")
                || matches!(
                    site,
                    "identity_accounts"
                        | "identity_validate"
                        | "preset_get"
                        | "history_search"
                        | "globalmemory_write"
                        | "globalmemory_revert"
                );
            if !owner_is_the_caller {
                assert_eq!(
                    with, without,
                    "{site}: counting changes nothing about the response"
                );
            }
        }
    }
    for (site, method, uri, body) in m4a2_actor_requests("agenty-2") {
        let before = m4a2_site_counts(site);
        m4a2_send(&state, Some(&token), method, &uri, &body).await;
        assert_eq!(m4a2_site_counts(site), before, "{site}: its own slug");
    }

    // A "Claude" made from the "Claude" template is `claude-2`, but a stub
    // launch has its MCP send `claude` (#3573) — the template's slug. That
    // is ambiguous, not the caller's own name, even though it is the
    // caller's display name.
    let mut tpl = test_agent_def("tpl-m4a2-claude", "Claude", "claude", "agent", 1, "");
    tpl.slug = "claude".to_string();
    tpl.is_seeded = 1;
    state.mstore.agent_def_insert(&mut tpl).unwrap();
    let mut stub = test_agent_def("uid-m4a2-claude", "Claude", "claude", "agent", 2, "");
    stub.slug = "claude-2".to_string();
    state.mstore.agent_def_insert(&mut stub).unwrap();
    let stub_token = state.mstore.agent_token_ensure("uid-m4a2-claude").unwrap();
    let before = m4a2_site_counts("memory_list");
    m4a2_send(
        &state,
        Some(&stub_token),
        Method::GET,
        "/api/v1/agent/memory/list?agent_id=claude",
        &serde_json::Value::Null,
    )
    .await;
    assert_eq!(
        m4a2_site_counts("memory_list")[1],
        before[1] + 1,
        "template stub: ambiguous"
    );

    // An attributed request that names no actor is counted as absent; a
    // token whose row is gone is counted as unchecked, never as a mismatch.
    // In this test, not its own, so no parallel test moves these counters.
    let norow = state.mstore.agent_token_ensure("uid-m4a2-norow").unwrap();
    let inject = serde_json::json!({"target_agent": "m4a2-nobody", "message": "hi"});
    let before = m4a2_site_counts("inject");
    m4a2_send(
        &state,
        Some(&norow),
        Method::POST,
        "/agentmux/reactive/inject",
        &inject,
    )
    .await;
    assert_eq!(m4a2_site_counts("inject")[2], before[2] + 1, "absent");

    let named =
        serde_json::json!({"target_agent": "m4a2-nobody", "message": "hi", "source_agent": "x"});
    let before = m4a2_site_counts("inject");
    m4a2_send(
        &state,
        Some(&norow),
        Method::POST,
        "/agentmux/reactive/inject",
        &named,
    )
    .await;
    let after = m4a2_site_counts("inject");
    assert_eq!(
        after[3],
        before[3] + 1,
        "no row for the token's UID: unchecked"
    );
    assert_eq!(after[0], before[0], "not a mismatch");
}

/// A work claim's carried `agent_uid` is compared with the token's UID —
/// through the real handler, so dropping the call fails this test.
#[tokio::test]
async fn m4a2_a_claims_carried_uid_that_is_not_the_tokens_is_counted() {
    // Its attributed claims move the `work_claim` site's counters too, which
    // `m4a2_every_actor_site_counts_a_name_that_is_not_plainly_the_callers`
    // asserts exactly.
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    use crate::backend::storage::agents::test_agent_def;
    let state = test_state();
    let mut def = test_agent_def("uid-m4a2-claim", "Claimer", "claude", "agent", 1, "");
    def.slug = "claimer".to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.mstore.attach_token_index().unwrap();
    let token = state.mstore.agent_token_ensure("uid-m4a2-claim").unwrap();
    let claim = |uid: &str| serde_json::json!({"agent_id": "claimer", "agent_uid": uid, "kind": "m4a2-no-such-kind"});
    let counter = "m4.actor_uid_mismatch.work_claim";
    let before = m4a2_count(counter);
    m4a2_send(
        &state,
        Some(&token),
        Method::POST,
        "/agentmux/work/claim",
        &claim("uid-m4a2-claim"),
    )
    .await;
    m4a2_send(
        &state,
        None,
        Method::POST,
        "/agentmux/work/claim",
        &claim("uid-other"),
    )
    .await;
    assert_eq!(m4a2_count(counter), before, "its own UID, or unattributed");
    m4a2_send(
        &state,
        Some(&token),
        Method::POST,
        "/agentmux/work/claim",
        &claim("uid-other"),
    )
    .await;
    assert_eq!(m4a2_count(counter), before + 1);

    // Identity M4c-1 (review of #3597): with a token AND a different carried
    // `agent_uid`, the token's UID wins — it takes the item addressed to the
    // token's UID and is what `claimed_by_uid` records. (In this test so the
    // mismatch counter above is not raced by a parallel test.)
    let item = crate::backend::storage::work_queue::WorkItem {
        id: "w-m4c1-precedence".into(),
        title: "precedence".into(),
        payload: "do it".into(),
        kind: "m4c1-precedence".into(),
        target_agent: String::new(),
        target_group: String::new(),
        priority: 0,
        state: crate::backend::storage::work_queue::work_state::OPEN.into(),
        claimed_by: String::new(),
        target_agent_uid: "uid-m4a2-claim".into(),
        claimed_by_uid: String::new(),
        claim_expires: None,
        attempts: 0,
        max_attempts: 3,
        created_by: String::new(),
        created_by_uid: String::new(),
        created_at: 1000,
        updated_at: 1000,
        not_before: None,
        result: String::new(),
    };
    state.identity_store.work_queue_enqueue(&item).unwrap();
    let body = serde_json::json!({
        "agent_id": "claimer",
        "agent_uid": "uid-other",
        "kind": "m4c1-precedence"
    });
    let req = Request::builder()
        .method(Method::POST)
        .uri("/agentmux/work/claim")
        .header("X-AuthKey", "test-secret-key")
        .header("X-Agent-Token", &token)
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = build_router(state.clone()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let stored = state
        .identity_store
        .work_queue_get("w-m4c1-precedence")
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.claimed_by_uid, "uid-m4a2-claim",
        "the token's UID, not the carried one"
    );
}

// ---- identity M4c-1: the actor's UID is dual-written from the Caller ----

/// Sends `body` as JSON, with the instance key and, when given, `token` as
/// `X-Agent-Token`; returns the status and the JSON response body.
async fn m4c1_send(
    state: &AppState,
    token: Option<&str>,
    uri: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let mut req = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json");
    if let Some(t) = token {
        req = req.header("X-Agent-Token", t);
    }
    let resp = build_router(state.clone())
        .oneshot(req.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

/// A state with one agent, `uid-m4c1` (slug `m4c1-agent`), whose token the
/// index knows; returns the token. Every body below names that agent's own
/// slug, so M4a-2's actor check counts nothing — the `m4.actor_*` counters
/// are global, and a parallel M4a-2 test asserts them exactly.
fn m4c1_state() -> (AppState, String) {
    use crate::backend::storage::agents::test_agent_def;
    let state = test_state();
    let mut def = test_agent_def("uid-m4c1", "M4c1 Agent", "claude", "agent", 1, "");
    def.slug = "m4c1-agent".to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.mstore.attach_token_index().unwrap();
    let token = state.mstore.agent_token_ensure("uid-m4c1").unwrap();
    (state, token)
}

/// An attributed enqueue records the token's UID as `created_by_uid`; an
/// Unattributed one records `""`. A UID in the body is never read — the
/// field does not exist on the request, and a forged one changes nothing.
#[tokio::test]
async fn m4c1_work_enqueue_records_the_callers_uid_as_created_by_uid() {
    let (state, token) = m4c1_state();
    let body = serde_json::json!({
        "title": "m4c1", "payload": "do it", "created_by": "m4c1-agent",
        "created_by_uid": "uid-forged",
    });

    let (status, v) = m4c1_send(&state, Some(&token), "/agentmux/work", body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    let item = state
        .identity_store
        .work_queue_get(v["id"].as_str().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(item.created_by_uid, "uid-m4c1");
    assert_eq!(item.created_by, "m4c1-agent", "the name is never rewritten");

    let (status, v) = m4c1_send(&state, None, "/agentmux/work", body).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "Unattributed: nobody to file it as — {v}");
}

/// An attributed claim writes the token's UID as `claimed_by_uid` even when
/// the body carries no `agent_uid` — and, since that one UID is also M3's
/// eligibility match, it can claim an item addressed to its UID. The same
/// claim Unattributed is refused.
#[tokio::test]
async fn m4c1_an_attributed_claim_records_the_tokens_uid_without_a_carried_one() {
    use crate::backend::storage::work_queue::{work_state, WorkItem};
    let (state, token) = m4c1_state();
    let item = |id: &str, target_uid: &str, created_at: i64| WorkItem {
        id: id.into(),
        title: id.into(),
        payload: "do it".into(),
        kind: "m4c1-claim".into(),
        target_agent: String::new(),
        target_group: String::new(),
        priority: 0,
        state: work_state::OPEN.into(),
        claimed_by: String::new(),
        target_agent_uid: target_uid.into(),
        claimed_by_uid: String::new(),
        claim_expires: None,
        attempts: 0,
        max_attempts: 3,
        created_by: String::new(),
        created_by_uid: String::new(),
        created_at,
        updated_at: created_at,
        not_before: None,
        result: String::new(),
    };
    state
        .identity_store
        .work_queue_enqueue(&item("w-m4c1-uid", "uid-m4c1", 1000))
        .unwrap();
    let claim =
        serde_json::json!({"agent_id": "m4c1-agent", "agent_uid": "", "kind": "m4c1-claim"});

    let (status, v) = m4c1_send(&state, None, "/agentmux/work/claim", claim.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "Unattributed: nobody to claim for — {v}");

    let (status, v) = m4c1_send(&state, Some(&token), "/agentmux/work/claim", claim.clone()).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(v["claimed"], true, "{v}");
    assert_eq!(v["item"]["id"], "w-m4c1-uid");
    assert_eq!(v["item"]["claimed_by_uid"], "uid-m4c1");
    let stored = state
        .identity_store
        .work_queue_get("w-m4c1-uid")
        .unwrap()
        .unwrap();
    assert_eq!(stored.claimed_by_uid, "uid-m4c1");
    assert_eq!(
        stored.claimed_by, "m4c1-agent",
        "the name is never rewritten"
    );

    state
        .identity_store
        .work_queue_enqueue(&item("w-m4c1-open", "", 2000))
        .unwrap();
    let (_, v) = m4c1_send(&state, Some(&token), "/agentmux/work/claim", claim).await;
    assert_eq!(v["item"]["id"], "w-m4c1-open", "{v}");
    assert_eq!(v["item"]["claimed_by_uid"], "uid-m4c1", "an untargeted item is claimed under the token's UID");
}

/// An attributed cron create records the token's UID as `created_by_uid`;
/// an Unattributed one is refused.
#[tokio::test]
async fn m4c1_cron_create_records_the_callers_uid_as_created_by_uid() {
    let (mut state, token) = m4c1_state();
    // The test store carries every schema, `db_jobs` included.
    crate::server::cron::use_test_store_for_jobs(&mut state);
    let body = serde_json::json!({
        "name": "m4c1", "expression": "0 0 1 1 *", "prompt": "hi",
        "target": "m4c1-nobody", "created_by": "m4c1-agent",
        "created_by_uid": "uid-forged",
    });
    let shared = state.cron_store.clone().unwrap();

    let (status, v) = m4c1_send(&state, Some(&token), "/agentmux/cron", body.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let id = v["job"]["id"].as_str().unwrap().to_string();
    state.cron_scheduler.cancel_job(&id);
    let job = shared.cron_get(&id).unwrap().unwrap();
    assert_eq!(job.created_by_uid, "uid-m4c1");
    assert_eq!(job.created_by, "m4c1-agent", "the name is never rewritten");

    let (status, v) = m4c1_send(&state, None, "/agentmux/cron", body).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "Unattributed: nobody to create it as — {v}");
}

/// A Global Memory write and a revert record the token's UID as the
/// version's `written_by_uid`, beside the `written_by` name; with no token
/// both are refused and change nothing.
#[tokio::test]
async fn m4c1_global_memory_write_and_revert_record_the_callers_uid() {
    let (state, token) = m4c1_state();
    let write = |id: Option<&str>, content: &str| serde_json::json!({"agent_id": "m4c1-agent", "id": id, "name": "M4c1", "content": content});
    let latest = |id: &str| {
        let v = state.id_store.bundle_version_list(id).unwrap();
        (
            v[0].id.clone(),
            v[0].written_by.clone(),
            v[0].written_by_uid.clone(),
        )
    };

    let (status, v) = m4c1_send(
        &state,
        Some(&token),
        "/api/v1/agent/globalmemory/write",
        write(None, "one"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{v}");
    let id = v["id"].as_str().unwrap().to_string();
    let (first, by, uid) = latest(&id);
    assert_eq!((by.as_str(), uid.as_str()), ("m4c1-agent", "uid-m4c1"));

    let (status, v) = m4c1_send(
        &state,
        None,
        "/api/v1/agent/globalmemory/write",
        write(Some(&id), "two"),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
    assert!(v.to_string().contains("AGENTMUX_AGENT_TOKEN"), "the refusal says what to send: {v}");
    assert_eq!(latest(&id).2, "uid-m4c1", "a refused write changes nothing");

    let revert = serde_json::json!({"agent_id": "m4c1-agent", "id": id, "version_id": first});
    let (status, v) = m4c1_send(
        &state,
        Some(&token),
        "/api/v1/agent/globalmemory/revert",
        revert.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(latest(&id).2, "uid-m4c1", "attributed revert");
    // M4c-2d: returned beside `written_by`, by revert and by history.
    assert_eq!(v["version"]["written_by_uid"], "uid-m4c1", "{v}");
    let req = Request::builder()
        .method(Method::GET)
        .uri(format!("/api/v1/agent/globalmemory/history?id={id}"))
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = build_router(state.clone()).oneshot(req).await.unwrap();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let history: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let uids: Vec<&str> = history["versions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["written_by_uid"].as_str().unwrap())
        .collect();
    assert_eq!(uids, ["uid-m4c1", "uid-m4c1"], "{history}");

    let before = latest(&id).0;
    let (status, v) = m4c1_send(&state, None, "/api/v1/agent/globalmemory/revert", revert).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
    assert_eq!(latest(&id).0, before, "a refused revert changes nothing");
}

/// A Global Memory removal is recorded under the agent the request's token
/// names, never a name in the body, and a request with no token (or with
/// another agent's name) is refused and changes nothing.
#[tokio::test]
async fn global_memory_remove_is_attributed_to_the_tokens_agent() {
    let (state, token) = m4c1_state();
    let write = serde_json::json!({"agent_id": "m4c1-agent", "name": "Remove me", "content": "body"});
    let (status, v) = m4c1_send(&state, Some(&token), "/api/v1/agent/globalmemory/write", write).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    let id = v["id"].as_str().unwrap().to_string();
    let still_global = || state.id_store.bundle_get(&id).unwrap().unwrap().is_global;
    let remove = "/api/v1/agent/globalmemory/remove";

    let (status, v) = m4c1_send(&state, None, remove, serde_json::json!({"id": id, "agent_id": "m4c1-agent"})).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "no token: {v}");
    let (status, v) = m4c1_send(&state, Some(&token), remove, serde_json::json!({"id": id, "agent_id": "someone-else"})).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "another agent's name: {v}");
    assert!(still_global(), "a refused removal changes nothing");

    // The token alone names the actor.
    let (status, v) = m4c1_send(&state, Some(&token), remove, serde_json::json!({"id": id})).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(v["version"]["source"], "remove", "{v}");
    let newest = state.id_store.bundle_version_latest(&id).unwrap().unwrap();
    assert_eq!(
        (newest.source.as_str(), newest.written_by.as_str(), newest.written_by_uid.as_str()),
        ("remove", "m4c1-agent", "uid-m4c1")
    );
    assert!(!still_global());
}

// ---- identity M4c-2: holder checks by UID ----

/// Two agents both answer to `agenty`. The holder's token drives its item;
/// the other's token, sending the same name, is refused outright, as is a
/// request with no token.
#[tokio::test]
async fn m4c2_a_work_holder_is_checked_by_uid_when_both_are_known() {
    let state = test_state();
    state.mstore.attach_token_index().unwrap();
    for (id, name, slug) in [("uid-m4c2-y", "AgentY", "agenty"), ("uid-m4c2-y2", "AGENTY", "agenty-2")] {
        let mut def = crate::backend::storage::agents::test_agent_def(id, name, "claude", "agent", 1, "");
        def.slug = slug.to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
    }
    let holder = state.mstore.agent_token_ensure("uid-m4c2-y").unwrap();
    let other = state.mstore.agent_token_ensure("uid-m4c2-y2").unwrap();
    let item = crate::backend::storage::work_queue::WorkItem {
        id: "w-m4c2-holder".into(),
        title: "holder".into(),
        payload: "do it".into(),
        kind: "m4c2-holder".into(),
        target_agent: String::new(),
        target_group: String::new(),
        priority: 0,
        state: crate::backend::storage::work_queue::work_state::OPEN.into(),
        claimed_by: String::new(),
        target_agent_uid: String::new(),
        claimed_by_uid: String::new(),
        claim_expires: None,
        attempts: 0,
        max_attempts: 3,
        created_by: String::new(),
        created_by_uid: String::new(),
        created_at: 1000,
        updated_at: 1000,
        not_before: None,
        result: String::new(),
    };
    state.identity_store.work_queue_enqueue(&item).unwrap();
    let claim = serde_json::json!({"agent_id": "agenty", "kind": "m4c2-holder"});
    let (status, v) = m4c1_send(&state, Some(&holder), "/agentmux/work/claim", claim).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    let attempt = v["attempt"].as_i64().unwrap();
    let body = serde_json::json!({"agent_id": "agenty", "attempt": attempt, "result": "r"});
    for op in ["heartbeat", "complete", "release"] {
        let uri = format!("/agentmux/work/w-m4c2-holder/{op}");
        let (status, v) = m4c1_send(&state, Some(&other), &uri, body.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{op}: {v}");
    }
    let uri = "/agentmux/work/w-m4c2-holder/heartbeat";
    let (status, v) = m4c1_send(&state, Some(&holder), uri, body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{v}");

    let (status, v) = m4c1_send(&state, None, uri, body.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "Unattributed: no holder to check — {v}");

    let uri = "/agentmux/work/w-m4c2-holder/complete";
    let (status, v) = m4c1_send(&state, Some(&holder), uri, body).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    let stored = state.identity_store.work_queue_get("w-m4c2-holder").unwrap().unwrap();
    assert_eq!(stored.result, "r");
}

// ---- identity M4c-2b: the personal-memory owner is the Caller ----

/// The second of two agents answering to `agenty` writes and reads with the
/// first one's slug. With its token, the owner is its own row — its file,
/// not the first agent's; Unattributed, the slug decides, counted.
#[tokio::test]
async fn m4c2b_an_attributed_memory_request_is_the_callers_own() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    use crate::backend::storage::agents::test_agent_def;
    let state = test_state();
    let (tmp_y, tmp_y2) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for (id, name, slug, dir) in [
        ("uid-m4c2b-y", "AgentY", "agenty", tmp_y.path()),
        ("uid-m4c2b-y2", "AGENTY", "agenty-2", tmp_y2.path()),
    ] {
        let mut def = test_agent_def(id, name, "claude", "agent", 1, "");
        def.slug = slug.to_string();
        def.working_directory = dir.to_string_lossy().into_owned();
        state.mstore.agent_def_insert(&mut def).unwrap();
        state
            .mstore
            .agent_content_set(&crate::backend::storage::AgentContent {
                agent_id: id.to_string(),
                content_type: "env".to_string(),
                content: format!("CLAUDE_CONFIG_DIR={}\n", dir.display()),
                updated_at: 0,
            })
            .unwrap();
    }
    state.mstore.attach_token_index().unwrap();
    let y2 = state.mstore.agent_token_ensure("uid-m4c2b-y2").unwrap();
    let write = |content: &str| {
        serde_json::json!({"agent_id": "agenty", "filename": "MEMORY.md", "content": content})
    };

    let (status, v) = m4c1_send(&state, Some(&y2), "/api/v1/agent/memory/write", write("y2's")).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    let (status, v) = m4c1_send(&state, None, "/api/v1/agent/memory/write", write("y's")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "no token, no owner: {v}");

    let versions = |uid: &str| {
        state
            .id_store
            .agent_native_memory_version_list(uid, "MEMORY.md")
            .unwrap()
            .into_iter()
            .map(|v| v.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(versions("uid-m4c2b-y2").len(), 1, "the token's row");
    assert_eq!(versions("uid-m4c2b-y").len(), 0, "the slug's row: the tokenless write was refused");

    let uri = "/api/v1/agent/memory/read?agent_id=agenty&filename=MEMORY.md";
    let req = Request::builder()
        .method(Method::GET)
        .uri(uri)
        .header("X-AuthKey", "test-secret-key")
        .header("X-Agent-Token", &y2)
        .body(Body::empty())
        .unwrap();
    let resp = build_router(state.clone()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["content"], "y2's", "the token's row, not the slug's");
}

// ---- identity M4c-2c: identity, preset and history owners are the Caller ----

/// Each handler takes its owner from the token, not from `agent_id`: a token
/// whose row is gone is refused with the caller named, while the same
/// request Unattributed is refused.
#[tokio::test]
async fn m4c2c_self_handlers_take_the_owner_from_the_token() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    let mut state = test_state();
    // An empty index: the Unattributed search below must not scan the
    // developer's real transcripts.
    state.history_service = std::sync::Arc::new(crate::backend::history::HistoryService::from_index(
        crate::backend::history::index::SessionIndex::new(vec![]),
    ));
    state.mstore.attach_token_index().unwrap();
    let gone = state.mstore.agent_token_ensure("uid-m4c2c-gone").unwrap();
    let get = |uri: &'static str, token: Option<String>| {
        let state = state.clone();
        async move {
            let mut req = Request::builder()
                .method(Method::GET)
                .uri(uri)
                .header("X-AuthKey", "test-secret-key");
            if let Some(t) = token {
                req = req.header("X-Agent-Token", t);
            }
            let resp = build_router(state)
                .oneshot(req.body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = resp.status();
            let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
            (status, String::from_utf8_lossy(&body).into_owned())
        }
    };
    for uri in [
        "/api/v1/agent/identity/accounts?agent_id=m4c2c-nobody",
        "/api/v1/agent/preset/get?agent_id=m4c2c-nobody",
        "/agentmux/reactive/history/search?agent=m4c2c-nobody&query=x",
    ] {
        let (status, body) = get(uri, Some(gone.clone())).await;
        assert!(status.is_client_error(), "{uri}: {status} {body}");
        assert!(body.contains("calling agent uid-m4c2c-gone not found"), "{uri}: {body}");
        let (status, body) = get(uri, None).await;
        assert!(status.is_client_error(), "{uri}: Unattributed is refused: {status} {body}");
        assert!(!body.contains("calling agent"), "{uri}: {body}");
    }
}

// ---- SearchHistory: owner by token only, found wherever it was written ----

async fn history_search_get(
    state: &AppState,
    token: Option<&str>,
    query: &str,
) -> (StatusCode, serde_json::Value) {
    let mut req = Request::builder()
        .method(Method::GET)
        .uri(format!("/agentmux/reactive/history/search?{query}"))
        .header("X-AuthKey", "test-secret-key");
    if let Some(t) = token {
        req = req.header("X-Agent-Token", t);
    }
    let resp = build_router(state.clone())
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null))
}

/// A search without a per-agent token is refused — never answered by
/// resolving the name it declares. On 2026-09-24 that kind of guess answered
/// "no history" with `truncated: false` for an agent whose sessions were on
/// disk.
#[tokio::test]
async fn history_search_without_an_identity_token_is_refused_not_guessed() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    let state = test_state();
    let counter = "history.search_refused_unattributed";
    let before = m4a2_count(counter);

    let (status, v) = history_search_get(&state, None, "agent=agent3&query=x").await;

    assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
    assert!(v["error"].as_str().unwrap_or_default().contains("X-Agent-Token"), "{v}");
    assert!(m4a2_count(counter) > before, "refusals are counted");
}

/// The whole path, with the real Claude adapter and parser: an attributed
/// caller finds a session written in its working directory under an identity
/// bundle created after the history service was built (an account switched
/// mid-run — the 2026-09-24 incident); a bare `SendMessage` filter finds the
/// MCP-prefixed call; `since`/`until` in seconds select by message time; and
/// the answer says it's complete. No `agent` parameter is needed.
#[tokio::test]
async fn an_attributed_history_search_finds_a_session_in_a_bundle_created_after_start() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    use crate::backend::history::{claude_adapter::ClaudeHistoryAdapter, index::SessionIndex, HistoryService};
    use crate::backend::storage::agents::test_agent_def;
    let tmp = tempfile::tempdir().unwrap();
    let shared = tmp.path().join("shared");
    std::fs::create_dir_all(&shared).unwrap();
    let mut state = test_state();
    state.history_service = std::sync::Arc::new(HistoryService::from_index(SessionIndex::new(vec![
        Box::new(ClaudeHistoryAdapter::with_roots(None, Some(shared.clone()), None)),
    ])));

    let cwd = "/work/history-agent";
    let mut def = test_agent_def("uid-history-search", "HistoryAgent", "claude", "agent", 1, "");
    def.slug = "historyagent".to_string();
    def.working_directory = cwd.to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.mstore.attach_token_index().unwrap();
    let token = state.mstore.agent_token_ensure("uid-history-search").unwrap();

    // The bundle appears only now, after the service was built.
    let project = shared
        .join("identities")
        .join("account-added-later")
        .join("claude")
        .join("projects")
        .join("-work-history-agent");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(
        project.join("sess-after-switch.jsonl"),
        [
            r#"{"type":"user","message":{"role":"user","content":"please ping Agent4"},"timestamp":"2026-09-24T10:00:00Z","cwd":"/work/history-agent","sessionId":"sess-after-switch"}"#,
            r#"{"type":"assistant","message":{"role":"assistant","model":"claude-opus","content":[{"type":"text","text":"sending"},{"type":"tool_use","name":"mcp__agentmux__SendMessage","input":{"message":"ping","to":"Agent4"}}]},"timestamp":"2026-09-24T10:00:05Z","cwd":"/work/history-agent"}"#,
        ]
        .join("\n"),
    )
    .unwrap();

    let (status, v) = history_search_get(&state, Some(&token), "query=&tool=SendMessage").await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(v["hits"].as_array().map(Vec::len), Some(1), "{v}");
    assert_eq!(v["hits"][0]["tool_name"], "mcp__agentmux__SendMessage", "{v}");
    assert_eq!(v["hits"][0]["session_id"], "sess-after-switch", "{v}");
    assert_eq!(v["complete"], true, "{v}");
    assert_eq!(v["total_sessions"], 1, "{v}");
    assert_eq!(v["sessions_scanned"], 1, "{v}");

    let secs = |t: &str| chrono::DateTime::parse_from_rfc3339(t).unwrap().timestamp();
    let (_, v) = history_search_get(
        &state,
        Some(&token),
        &format!("query=ping&until={}", secs("2026-09-24T10:00:02Z")),
    )
    .await;
    let snippets: Vec<&str> = v["hits"].as_array().unwrap().iter().filter_map(|h| h["snippet"].as_str()).collect();
    assert_eq!(snippets, vec!["please ping Agent4"], "only the message before `until`: {v}");
    assert_eq!(v["complete"], true, "{v}");

    let (_, v) = history_search_get(
        &state,
        Some(&token),
        &format!("query=ping&since={}", secs("2026-09-24T11:00:00Z")),
    )
    .await;
    assert_eq!(v["hits"].as_array().map(Vec::len), Some(0), "nothing after `since`: {v}");
}

// ---- identity M4c-2d: the sender's UID is exposed beside its name ----

/// An attributed inject is audited with its token's UID; an attributed bus
/// send carries it as `from_uid`. Unattributed, both stay empty.
#[tokio::test]
async fn m4c2d_the_senders_uid_is_audited_and_carried() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    let state = test_state();
    // The bus send names its sender, and the token must be that agent's.
    let mut def = crate::backend::storage::agents::test_agent_def("uid-m4c2d", "M4c2d Sender", "claude", "agent", 1, "");
    def.slug = "m4c2d-sender".to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.mstore.attach_token_index().unwrap();
    let token = state.mstore.agent_token_ensure("uid-m4c2d").unwrap();

    // A registered target, so the inject resolves at once instead of
    // searching for peers to forward to: the audit ring is shared by every
    // test and holds 100 entries, so the entry is read back straight away,
    // by its own request id.
    let target = format!("m4c2d-target-{}", uuid::Uuid::new_v4());
    let request_id = format!("m4c2d-{}", uuid::Uuid::new_v4());
    state.reactive_handler.register_agent(&target, &format!("{target}-block"), None).unwrap();
    let inject = serde_json::json!({
        "target_agent": target, "message": "hi", "source_agent": "m4c2d-sender",
        "request_id": request_id,
    });
    // The rate limiter is shared by every test too (10/s); a limited
    // request writes no audit entry, so wait for a token.
    let mut resp = serde_json::Value::Null;
    for _ in 0..25 {
        resp = m4c1_send(&state, Some(&token), "/agentmux/reactive/inject", inject.clone()).await.1;
        if resp["error"] != "rate limit exceeded" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    let audited = state.reactive_handler.get_audit_log(100);
    let entry = audited.iter().find(|e| e.request_id == request_id);
    assert_eq!(entry.map(|e| e.audit_source_uid.as_str()), Some("uid-m4c2d"), "{resp}");

    state.messagebus.register_http("m4c2d-inbox");
    let send = |payload: &str| {
        serde_json::json!({"from": "m4c2d-sender", "to": "m4c2d-inbox", "payload": payload})
    };
    m4c1_send(&state, Some(&token), "/api/bus/send", send("attributed")).await;
    m4c1_send(&state, None, "/api/bus/send", send("unattributed")).await;
    let messages = state.messagebus.read_messages("m4c2d-inbox", 10);
    let uid_of = |payload: &str| {
        messages.iter().find(|m| m.payload == payload).map(|m| m.from_uid.clone())
    };
    assert_eq!(uid_of("attributed").as_deref(), Some("uid-m4c2d"), "{messages:?}");
    assert_eq!(uid_of("unattributed"), None, "a send with no token queues nothing: {messages:?}");
}

// ---- identity M4c-3: cron fires in process ----

/// Through the real installed delivery: a fire reaches the local inject path
/// as `"cron"` and is audited with its creator's UID.
#[tokio::test]
async fn m4c3_a_cron_fire_is_delivered_in_process_and_audited_with_its_creator() {
    let state = test_state();
    crate::bootstrap::install_cron_delivery(&state);
    let target = format!("m4c3-target-{}", uuid::Uuid::new_v4());
    state.reactive_handler.register_agent(&target, &format!("{target}-block"), None).unwrap();

    // The reactive handler, its audit ring (100) and its rate limiter (10/s)
    // are shared by every test: fire until this target's entry appears.
    let mut entry = None;
    for _ in 0..25 {
        let job = crate::backend::cron::test_job("m4c3-job", "tick", &target, "", "uid-m4c3-creator");
        state.cron_scheduler.fire(&job, crate::backend::cron::Slot::Manual { triggered_by: "test".into() }).await;
        entry = state
            .reactive_handler
            .get_audit_log(100)
            .into_iter()
            .find(|e| e.target_agent == target);
        if entry.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    let entry = entry.expect("the fire was audited");
    assert_eq!(entry.source_agent.as_deref(), Some("cron"));
    assert_eq!(entry.audit_source_uid, "uid-m4c3-creator");
}

// ---- durable jekt (SPEC_DURABLE_JEKT_DELIVERY_2026_09_24.md) ----

/// A jekt to a known agent that is not running anywhere is held once, by
/// its UID; an unknown name and a `cron` fire keep today's error; a replay
/// pass leaves a still-absent target's message where it is, with no attempt
/// counted.
#[tokio::test]
async fn a_jekt_to_an_absent_known_agent_is_held_and_waits() {
    use crate::backend::storage::agents::test_agent_def;
    let state = test_state();
    let slug = format!("heldy-{}", &uuid::Uuid::new_v4().to_string()[..8]);
    let uid = format!("uid-{slug}");
    let mut def = test_agent_def(&uid, "Held Y", "claude", "agent", 1, "");
    def.slug = slug.clone();
    state.mstore.agent_def_insert(&mut def).unwrap();

    let send = |target: &str, source: &str, id: &str| {
        serde_json::json!({"target_agent": target, "message": "hi", "source_agent": source, "request_id": id})
    };
    let id = format!("req-{slug}");
    // The global handler's rate limiter is shared by every test (10/s).
    let mut v = serde_json::Value::Null;
    for _ in 0..25 {
        v = m4c1_send(&state, None, "/agentmux/reactive/inject", send(&slug, "sender", &id)).await.1;
        if v["error"] != "rate limit exceeded" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    assert_eq!(v["held"], true, "{v}");
    assert_eq!(v["success"], false, "held is not delivered: {v}");
    let rows = state.mstore.jekt_held_for_target(&uid, 10).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].request_id, id);

    // Same id again: the same answer, nothing stored twice.
    let v = m4c1_send(&state, None, "/agentmux/reactive/inject", send(&slug, "sender", &id)).await.1;
    if v["error"] != "rate limit exceeded" {
        assert_eq!(v["held"], true, "{v}");
    }
    assert_eq!(state.mstore.jekt_held_for_target(&uid, 10).unwrap().len(), 1);

    // Not held: a name no agent has, and a periodic cron fire.
    for (target, source) in [(format!("nobody-{slug}"), "sender"), (slug.clone(), "cron")] {
        let v = m4c1_send(&state, None, "/agentmux/reactive/inject", send(&target, source, &format!("x-{target}-{source}"))).await.1;
        assert!(v.get("held").is_none(), "{target} from {source}: {v}");
    }
    assert_eq!(state.mstore.jekt_held_for_target(&uid, 10).unwrap().len(), 1);

    // Still absent: the replay pass does not touch it.
    let outcomes = crate::server::jekt_held::replay_pass(&state).await;
    assert!(outcomes.iter().all(|(r, _)| r != &id), "{outcomes:?}");
    let rows = state.mstore.jekt_held_for_target(&uid, 10).unwrap();
    assert_eq!(rows[0].attempts, 0);
}

/// Durable jekt §2.1 condition 5 (review of #3632): a target running under
/// another of its names — registered with its UID but not bound to the name
/// addressed — is delivered by UID at once, never held as "not running".
#[tokio::test]
async fn a_target_running_under_another_name_is_delivered_by_uid_not_held() {
    use crate::backend::storage::agents::test_agent_def;
    let state = test_state();
    let slug = format!("c5-{}", &uuid::Uuid::new_v4().to_string()[..8]);
    let uid = format!("uid-{slug}");
    let mut def = test_agent_def(&uid, "C5", "claude", "agent", 1, "");
    def.slug = slug.clone();
    state.mstore.agent_def_insert(&mut def).unwrap();
    // Registered under a display binding other than the slug addressed.
    state
        .reactive_handler
        .register_agent_full(&format!("{slug}-display"), &format!("{slug}-block"), None, 0, None, Some(&uid), "test")
        .unwrap();

    let body = serde_json::json!({"target_agent": slug, "message": "hi", "source_agent": "sender"});
    let mut v = serde_json::Value::Null;
    for _ in 0..25 {
        v = m4c1_send(&state, None, "/agentmux/reactive/inject", body.clone()).await.1;
        if v["error"] != "rate limit exceeded" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    assert!(v.get("held").is_none(), "running, so not held: {v}");
    assert!(state.mstore.jekt_held_for_target(&uid, 10).unwrap().is_empty());
    let err = v["error"].as_str().unwrap_or("");
    assert!(!err.starts_with("agent not found"), "delivered to the UID's block: {v}");
}

/// A signed jekt this instance takes for a local agent, by UID or by holding
/// it, keeps its one-delivery reservation (#5346): a copy that arrives later
/// fails its signature. Held here, since the test handler has
/// no pane to deliver into; the by-UID branch keeps it the same way.
#[tokio::test]
async fn a_held_signed_jekt_proves_its_sender_once() {
    use crate::backend::storage::agents::test_agent_def;
    let state = test_state();
    let slug = format!("heldr-{}", &uuid::Uuid::new_v4().to_string()[..8]);
    let uid = format!("uid-{slug}");
    let mut def = test_agent_def(&uid, "Held R", "claude", "agent", 1, "");
    def.slug = slug.clone();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let sender = format!("{slug}-sender");
    let key = state.mstore.agent_jekt_key_ensure(&sender).unwrap();
    let id = format!("req-{slug}");
    let ts = agentmux_common::time::now_secs();
    let sig = agentmux_common::jekt_sign::sign_jekt(&key, &id, &sender, &slug, ts, "hi");
    let body = serde_json::json!({
        "target_agent": slug, "message": "hi", "source_agent": sender,
        "request_id": id, "ts_secs": ts, "jekt_sig": sig,
    });
    let mut v = serde_json::Value::Null;
    for _ in 0..25 {
        v = m4c1_send(&state, None, "/agentmux/reactive/inject", body.clone()).await.1;
        if v["error"] != "rate limit exceeded" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    assert_eq!(v["held"], true, "{v}");
    assert_eq!(state.mstore.jekt_held_for_target(&uid, 10).unwrap()[0].sig_verified, Some(true));

    let mut copy = crate::backend::reactive::types::InjectionRequest {
        source_agent: Some(sender.clone()),
        target_agent: slug.clone(),
        request_id: Some(id.clone()),
        sig_verified: Some(true),
        ..Default::default()
    };
    let _ = super::reactive::replay::reserve(&mut copy, ts);
    assert_eq!(copy.sig_verified, Some(false), "the held message is counted");
}

/// Phase 0 item 4 of SPEC_JEKT_DELIVERY_STATES_AND_MAILBOX_2026_10_01.md: a
/// jekt the target's spawn gate refused (not signed in) is held with
/// `held_reason: needs_login`, never redelivered by UID at once (the target is
/// registered, so that would only be refused again), and the replay leaves it
/// alone until a sign-in check is due: no attempt counted, no blind retry.
#[tokio::test]
async fn a_jekt_refused_by_the_spawn_gate_is_held_for_sign_in() {
    use crate::backend::reactive::types::{InjectionRequest, InjectionResponse};
    use crate::backend::storage::agents::test_agent_def;
    let state = test_state();
    let slug = format!("login-{}", &uuid::Uuid::new_v4().to_string()[..8]);
    let uid = format!("uid-{slug}");
    let mut def = test_agent_def(&uid, "Login Y", "claude", "agent", 1, "");
    def.slug = slug.clone();
    state.mstore.agent_def_insert(&mut def).unwrap();
    state
        .reactive_handler
        .register_agent_full(&slug, &format!("{slug}-block"), None, 0, None, Some(&uid), "test")
        .unwrap();

    let id = format!("req-{slug}");
    let req = InjectionRequest {
        target_agent: slug.clone(),
        message: "hi".to_string(),
        source_agent: Some("sender".to_string()),
        request_id: Some(id.clone()),
        delivery_tier: Some("host".to_string()),
        ..Default::default()
    };
    let refused: InjectionResponse = serde_json::from_value(serde_json::json!({
        "success": false,
        "request_id": id,
        "block_id": format!("{slug}-block"),
        "error": "identity spawn gate: no credentials for claude: the bound account was deleted or is unresolvable.",
        "timestamp": 0,
    }))
    .unwrap();

    let v = super::reactive::hold_for_absent_target(
        &state,
        super::ReactiveAuthVia::FullAuthKey,
        &req,
        &refused,
        super::reactive::HoldReason::NeedsLogin,
        &mut super::reactive::replay::reserve(&mut req.clone(), 0),
    )
    .await
    .expect("held");
    assert_eq!(v["held"], true, "{v}");
    assert_eq!(v["held_reason"], "needs_login", "{v}");
    assert_eq!(v["request_id"], id.as_str(), "{v}");
    assert!(v["error"].as_str().unwrap().contains("not signed in"), "{v}");
    let rows = state.mstore.jekt_held_for_target(&uid, 10).unwrap();
    assert_eq!(rows.len(), 1, "kept, not delivered by UID");

    // Registered, but the sign-in check was just done: the replay skips it.
    let outcomes = crate::server::jekt_held::replay_pass(&state).await;
    assert!(outcomes.iter().all(|(r, _)| r != &id), "{outcomes:?}");
    let rows = state.mstore.jekt_held_for_target(&uid, 10).unwrap();
    assert_eq!(rows[0].attempts, 0);

    // A LAN caller is still never held.
    assert!(super::reactive::hold_for_absent_target(
        &state,
        super::ReactiveAuthVia::LanKey,
        &req,
        &refused,
        super::reactive::HoldReason::NeedsLogin,
        &mut super::reactive::replay::reserve(&mut req.clone(), 0),
    )
    .await
    .is_none());
}

/// Issue #3894: a held jekt whose sender's expiry has passed is dropped
/// before the replay can deliver it — the pass's own sweep deletes the row,
/// so the target never receives it stale when it finally comes back.
#[tokio::test]
async fn a_held_jekts_senders_expiry_drops_it_before_the_replay_delivers_it() {
    use crate::backend::agent_state::test_support::register_stub;
    use crate::backend::blockcontroller::{BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING};
    use crate::backend::reactive::types::InjectionRequest;
    use crate::backend::storage::agents::test_agent_def;
    let mut state = test_state();
    state.reactive_handler = Box::leak(Box::new(crate::backend::reactive::handler::ReactiveHandler::new()));
    let deliveries = Arc::new(std::sync::Mutex::new(Vec::new()));
    let received = deliveries.clone();
    state.reactive_handler.set_message_sender(Arc::new(move |_, message, _, _origin, _expires_at_ms| {
        received.lock().unwrap().push(message.to_string());
        Ok(crate::backend::reactive::types::SenderDelivery::Delivered)
    }));
    let slug = format!("expired-{}", &uuid::Uuid::new_v4().to_string()[..8]);
    let uid = format!("uid-{slug}");
    let mut def = test_agent_def(&uid, "Expired Y", "claude", "agent", 1, "");
    def.slug = slug.clone();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    state.mstore.insert(&mut block).unwrap();
    register_stub(&block.oid, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
    state.reactive_handler.register_agent_full(&slug, &block.oid, None, 0, None, Some(&uid), "test").unwrap();

    let now = agentmux_common::time::now_ms();
    let req = InjectionRequest {
        target_agent: slug.clone(),
        message: "a review notice from an hour ago".to_string(),
        source_agent: Some("github-consumer".to_string()),
        request_id: Some("req-sender-expired".to_string()),
        expires_at_ms: Some(now - 1_000),
        ..Default::default()
    };
    let mut row = crate::server::jekt_hold::held_row(&req, "req-sender-expired".to_string(), now - 60_000);
    row.target_uid = uid.clone();
    state.mstore.jekt_held_insert(&row).unwrap();

    let outcomes = crate::server::jekt_held::replay_pass(&state).await;
    assert!(
        !outcomes.iter().any(|(id, outcome)| id == "req-sender-expired"
            && *outcome != crate::server::jekt_held::ReplayOutcome::Expired),
        "never a delivery for the expired row: {outcomes:?}"
    );
    assert!(state.mstore.jekt_held_for_target(&uid, 10).unwrap().is_empty(), "dropped, not kept");
    assert!(deliveries.lock().unwrap().is_empty(), "never delivered");
}

/// SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md §5 (step 2c): a message to an agent
/// here whose account is out of quota is held with `held_reason: usage_limit`
/// and the reset time, never injected into a turn that would fail and lose
/// it. The replay leaves it alone while the agent is limited, with no attempt
/// counted, and tries it once the agent can work. A caller the hold never
/// serves (LAN) gets the refusal, not a delivery.
#[tokio::test]
async fn a_message_to_an_agent_out_of_quota_is_held_until_it_can_work() {
    use crate::backend::agent_state::test_support::register_stub;
    use crate::backend::blockcontroller::{core::META_LAST_FAILURE, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING};
    use crate::backend::reactive::types::InjectionRequest;
    use crate::backend::storage::agents::test_agent_def;
    let mut state = test_state();
    state.reactive_handler = Box::leak(Box::new(crate::backend::reactive::handler::ReactiveHandler::new()));
    let deliveries = Arc::new(std::sync::Mutex::new(Vec::new()));
    let received = deliveries.clone();
    state.reactive_handler.set_message_sender(Arc::new(move |_, message, _, _origin, _expires_at_ms| {
        received.lock().unwrap().push(message.to_string());
        Ok(crate::backend::reactive::types::SenderDelivery::Delivered)
    }));
    let slug = format!("quota-{}", &uuid::Uuid::new_v4().to_string()[..8]);
    let uid = format!("uid-{slug}");
    let mut def = test_agent_def(&uid, "Quota Y", "claude", "agent", 1, "");
    def.slug = slug.clone();
    state.mstore.agent_def_insert(&mut def).unwrap();
    // Its pane's last run hit the weekly limit, which resets in an hour.
    let resets_at = agentmux_common::time::now_ms_u64() + 3_600_000;
    let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    block.meta.insert(
        META_LAST_FAILURE.to_string(),
        serde_json::json!({"code": "usage_limit", "title": "Usage limit reached", "detail": "", "retryable": false, "resetsAtMs": resets_at}),
    );
    state.mstore.insert(&mut block).unwrap();
    register_stub(&block.oid, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
    state
        .reactive_handler
        .register_agent_full(&slug, &block.oid, None, 0, None, Some(&uid), "test")
        .unwrap();
    let req = |id: &str| InjectionRequest {
        target_agent: slug.clone(),
        message: "hi".to_string(),
        source_agent: Some("sender".to_string()),
        request_id: Some(id.to_string()),
        ..Default::default()
    };

    let v = super::reactive::deliver(&state, super::ReactiveAuthVia::FullAuthKey, "", req("req-quota")).await;
    assert_eq!(v["held"], true, "{v}");
    assert_eq!(v["held_reason"], "usage_limit", "{v}");
    assert_eq!(v["held_until_ms"], resets_at, "{v}");
    assert!(v["held_until"].is_string(), "{v}");
    assert!(v["error"].as_str().unwrap().contains("out of quota"), "{v}");
    let rows = state.mstore.jekt_held_for_target(&uid, 10).unwrap();
    assert_eq!(rows.len(), 1, "held, not delivered");

    // Registered but limited: the replay skips it and counts nothing.
    let outcomes = crate::server::jekt_held::replay_pass(&state).await;
    assert!(outcomes.iter().all(|(r, _)| r != "req-quota"), "{outcomes:?}");
    assert_eq!(state.mstore.jekt_held_for_target(&uid, 10).unwrap()[0].attempts, 0);

    // A LAN caller is never held: refused with the reason instead.
    let v = super::reactive::deliver(&state, super::ReactiveAuthVia::LanKey, "", InjectionRequest { lan_origin: super::lan_gate::test_support::origin(&state), ..req("req-quota-lan") }).await;
    assert_eq!(v["success"], false, "{v}");
    assert!(v.get("held").is_none(), "{v}");
    let error = v["error"].as_str().unwrap();
    assert!(crate::backend::reactive::is_unavailable_refusal(error), "{v}");
    assert!(error.contains("out of quota until "), "{v}");
    assert_eq!(state.mstore.jekt_held_for_target(&uid, 10).unwrap().len(), 1);

    // The account moved (the failure cleared): the replay takes it up.
    let mut block = state.mstore.get::<crate::backend::obj::Block>(&block.oid).unwrap().unwrap();
    block.meta.remove(META_LAST_FAILURE);
    state.mstore.update(&mut block).unwrap();
    let outcomes = crate::server::jekt_held::replay_pass(&state).await;
    assert!(outcomes.iter().any(|(r, _)| r == "req-quota"), "{outcomes:?}");
    assert_eq!(deliveries.lock().unwrap().len(), 1);

    block.meta.insert(
        META_LAST_FAILURE.to_string(),
        serde_json::json!({"code": "auth", "title": "Sign-in refused", "detail": "", "retryable": false}),
    );
    state.mstore.update(&mut block).unwrap();
    let signed_out = super::jekt_hold::local_target_unavailable(&state, &slug).await.unwrap();
    assert_eq!(signed_out.state, crate::backend::agent_state::AgentState::SignedOut);
    let held = super::reactive::deliver(&state, super::ReactiveAuthVia::FullAuthKey, "", req("req-signed-out")).await;
    assert_eq!(held["held"], true, "{held}");
    assert_eq!(held["held_reason"], "needs_login", "{held}");
    assert!(held.get("held_until_ms").is_none(), "{held}");
    assert!(held["error"].as_str().unwrap().contains("not signed in"), "{held}");
    let outcomes = crate::server::jekt_held::replay_pass(&state).await;
    assert!(outcomes.iter().all(|(request_id, _)| request_id != "req-signed-out"), "{outcomes:?}");
    let rows = state.mstore.jekt_held_for_target(&uid, 10).unwrap();
    assert_eq!(rows.iter().find(|row| row.request_id == "req-signed-out").unwrap().attempts, 0);
    assert_eq!(deliveries.lock().unwrap().len(), 1);

    let refused = super::reactive::deliver(&state, super::ReactiveAuthVia::LanKey, "", InjectionRequest { lan_origin: super::lan_gate::test_support::origin(&state), ..req("req-signed-out-lan") }).await;
    assert_eq!(refused["success"], false, "{refused}");
    assert!(refused.get("held").is_none(), "{refused}");
    assert!(crate::backend::reactive::is_unavailable_refusal(refused["error"].as_str().unwrap()), "{refused}");
    assert!(refused["error"].as_str().unwrap().contains("needs to sign in again"), "{refused}");

    block.meta.remove(META_LAST_FAILURE);
    state.mstore.update(&mut block).unwrap();
    let outcomes = crate::server::jekt_held::replay_pass(&state).await;
    assert!(outcomes.iter().any(|(request_id, outcome)| {
        request_id == "req-signed-out" && *outcome == crate::server::jekt_held::ReplayOutcome::Delivered
    }), "{outcomes:?}");
    assert!(state.mstore.jekt_held_for_target(&uid, 10).unwrap().iter().all(|row| row.request_id != "req-signed-out"));
    assert_eq!(deliveries.lock().unwrap().len(), 2);
    assert!(deliveries.lock().unwrap()[1].contains("MSGID=req-signed-out"));

    block.meta.insert(
        META_LAST_FAILURE.to_string(),
        serde_json::json!({"code": "usage_limit", "title": "Usage limit reached", "detail": "", "retryable": false}),
    );
    state.mstore.update(&mut block).unwrap();
    assert!(super::jekt_hold::local_target_unavailable(&state, &slug).await.is_none());
    crate::backend::blockcontroller::delete_controller(&block.oid);
}

/// SPEC_JEKT_HOLD_FOR_COLD_SESSIONS_2026_10_25.md: a routine message from a proven sender to a
/// Claude session that has been quiet past the cache's lifetime is held with `held_reason:
/// idle`; the replay leaves it while the session is cold and delivers it once the session
/// writes again; an `urgent` resend goes straight in and drops the held copy.
#[tokio::test]
async fn a_routine_message_to_a_cold_claude_session_waits_until_it_is_next_active() {
    use crate::backend::agent_state::test_support::register_quiet;
    use crate::backend::storage::agents::test_agent_def;
    let state = test_state();
    let slug = format!("cold-{}", &uuid::Uuid::new_v4().to_string()[..8]);
    let uid = format!("uid-{slug}");
    let mut def = test_agent_def(&uid, "Cold Y", "claude", "agent", 1, "");
    def.slug = slug.clone();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    block.meta.insert("agentProvider".into(), serde_json::json!("claude"));
    state.mstore.insert(&mut block).unwrap();
    register_quiet(&block.oid, 2 * 60 * 60 * 1000);
    state.reactive_handler.register_agent_full(&slug, &block.oid, None, 0, None, Some(&uid), "test").unwrap();
    let sender = format!("{slug}-sender");
    let key = state.mstore.agent_jekt_key_ensure(&sender).unwrap();

    let send = |id: String, message: &str, priority: Option<&str>| {
        let ts = agentmux_common::time::now_secs();
        let sig = agentmux_common::jekt_sign::sign_jekt(&key, &id, &sender, &slug, ts, message);
        let mut body = serde_json::json!({
            "target_agent": slug, "message": message, "source_agent": sender,
            "request_id": id, "ts_secs": ts, "jekt_sig": sig,
        });
        if let Some(p) = priority {
            body["priority"] = serde_json::json!(p);
        }
        let state = state.clone();
        async move {
            let mut v = serde_json::Value::Null;
            for _ in 0..25 {
                v = m4c1_send(&state, None, "/agentmux/reactive/inject", body.clone()).await.1;
                if v["error"] != "rate limit exceeded" {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
            v
        }
    };

    // Routine and cold: held, with the proof it arrived with.
    let v = send("req-cold-1".into(), "thanks, noted", None).await;
    assert_eq!(v["held"], true, "{v}");
    assert_eq!(v["held_reason"], "idle", "{v}");
    assert!(v["error"].as_str().unwrap().contains("urgent: true"), "{v}");
    let rows = state.mstore.jekt_held_for_target(&uid, 10).unwrap();
    assert_eq!((rows.len(), rows[0].is_idle(), rows[0].sig_verified), (1, true, Some(true)));

    // The replay leaves it alone while the session is cold, and counts nothing.
    let outcomes = crate::server::jekt_held::replay_pass(&state).await;
    assert!(outcomes.iter().all(|(r, _)| r != "req-cold-1"), "{outcomes:?}");
    assert_eq!(state.mstore.jekt_held_for_target(&uid, 10).unwrap()[0].attempts, 0);

    // A sender who meant it resends with urgent: not held, and the held copy is dropped.
    let v = send("req-cold-2".into(), "thanks, noted", Some("urgent")).await;
    assert!(v.get("held").is_none(), "urgent is delivered, not held: {v}");
    assert!(state.mstore.jekt_held_for_target(&uid, 10).unwrap().is_empty(), "the held copy is gone");

    // A message that is not routine (sensitive words) is not held either.
    let v = send("req-cold-3".into(), "here is the password: hunter2", None).await;
    assert!(v.get("held").is_none(), "{v}");

    // Held again; then the session writes (the operator typed): the replay delivers it.
    let v = send("req-cold-4".into(), "fyi the build is green", None).await;
    assert_eq!(v["held_reason"], "idle", "{v}");
    register_quiet(&block.oid, 1000);
    let outcomes = crate::server::jekt_held::replay_pass(&state).await;
    assert!(outcomes.iter().any(|(r, _)| r == "req-cold-4"), "delivered once warm: {outcomes:?}");

    // A warm session gets a routine message straight away.
    let v = send("req-cold-5".into(), "and one more", None).await;
    assert!(v.get("held").is_none(), "{v}");
    crate::backend::blockcontroller::delete_controller(&block.oid);
}

/// A peer that has the agent and refuses it (out of quota, or its files)
/// answers for itself: the forward returns that answer instead of evicting the
/// route and trying the relay.
#[test]
fn a_peers_unavailable_refusal_is_its_answer_not_a_stale_route() {
    use super::jekt_hold::peer_refused;
    let refused = |error: &str| serde_json::json!({"success": false, "error": error});
    assert!(peer_refused(&refused("agent unavailable: Camper's account is out of quota until Sun 7:00 PM")));
    assert!(peer_refused(&serde_json::json!({"success": false, "files_refused": true, "error": "files refused: x"})));
    assert!(!peer_refused(&refused("agent not found: Camper")));
    assert!(!peer_refused(&refused("rate limit exceeded")));
}

/// PLAN_JEKT_LOCAL_FIRST_ROUTING_2026_10_02.md §5: an agent defined in this
/// channel that no tier found live is held here by default, so messaging
/// works without the relay. A `test_state()` has no muxbus login, which is
/// exactly the no-relay case. The relay keeps it only for a name that is
/// not an agent here, a caller the hold never serves (LAN, cron), or a
/// target this instance heard is live on another install.
#[tokio::test]
async fn an_absent_agent_defined_here_is_held_here_without_the_relay() {
    use super::reactive::{route_for_absent, AbsentRoute};
    use crate::backend::reactive::types::{InjectionRequest, InjectionResponse};
    use crate::backend::storage::agents::test_agent_def;
    let state = test_state();
    let slug = format!("absent-{}", &uuid::Uuid::new_v4().to_string()[..8]);
    let uid = format!("uid-{slug}");
    let mut def = test_agent_def(&uid, "Absent Y", "claude", "agent", 1, "");
    def.slug = slug.clone();
    state.mstore.agent_def_insert(&mut def).unwrap();

    let req = |target: &str, source: &str| InjectionRequest {
        target_agent: target.to_string(),
        message: "hi".to_string(),
        source_agent: Some(source.to_string()),
        request_id: Some(format!("req-{target}-{source}")),
        delivery_tier: Some("host".to_string()),
        ..Default::default()
    };
    let not_found: InjectionResponse = serde_json::from_value(serde_json::json!({
        "success": false, "request_id": "req", "error": format!("agent not found: {slug}"), "timestamp": 0,
    }))
    .unwrap();
    let full = super::ReactiveAuthVia::FullAuthKey;

    // Defined here, sender not signed in: hold here.
    assert_eq!(route_for_absent(&state, full, &req(&slug, "lark"), &not_found).await, AbsentRoute::HoldHere);
    // By its display name too.
    assert_eq!(route_for_absent(&state, full, &req("Absent Y", "lark"), &not_found).await, AbsentRoute::HoldHere);
    // Not an agent of this channel: only the relay can know it.
    assert_eq!(route_for_absent(&state, full, &req(&format!("nobody-{slug}"), "lark"), &not_found).await, AbsentRoute::Relay);
    // Callers the hold never serves keep the old order.
    assert_eq!(route_for_absent(&state, super::ReactiveAuthVia::LanKey, &req(&slug, "lark"), &not_found).await, AbsentRoute::Relay);
    assert_eq!(route_for_absent(&state, full, &req(&slug, "cron"), &not_found).await, AbsentRoute::Relay);
    // This instance heard another install holds its lease: the relay.
    crate::muxbus::wan_lease::note_not_holder(&slug, &serde_json::json!({ "held_by": { "host": "elsewhere-test", "channel": "stable" } }));
    assert_eq!(route_for_absent(&state, full, &req(&slug, "lark"), &not_found).await, AbsentRoute::Relay);
}

// The LAN listeners (`backend::lan::listeners`) serve `build_routers().lan`,
// not the full router: a LAN peer only ever calls the lan-key routes, so
// nothing that requires the full `auth_key` is reachable off-host.

fn lan_router() -> Router {
    build_routers(test_state()).lan
}

#[tokio::test]
async fn lan_router_serves_health() {
    let req = Request::builder().uri("/").body(Body::empty()).unwrap();
    let resp = lan_router().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn lan_router_serves_the_lan_forwarding_routes() {
    let state = test_state();
    let lan = build_routers(state.clone()).lan;
    let req = Request::builder()
        .method(Method::GET)
        .uri("/agentmux/reactive/agent-names")
        .header("X-AuthKey", "test-lan-key")
        .lan_signed(&state, "GET", "/agentmux/reactive/agent-names", b"")
        .body(Body::empty())
        .unwrap();
    let resp = lan.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let req = Request::builder()
        .method(Method::POST)
        .uri("/agentmux/reactive/inject")
        .header("X-AuthKey", "test-lan-key")
        .header("Content-Type", "application/json")
        .lan_signed(&state, "POST", "/agentmux/reactive/inject", serde_json::json!({"target_agent": "nonexistent", "message": "hi"}).to_string().as_bytes())
        .body(Body::from(
            serde_json::json!({"target_agent": "nonexistent", "message": "hi"}).to_string(),
        ))
        .unwrap();
    let resp = lan.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

/// Even the full key reaches nothing else over the LAN: the routes are not
/// there at all (404), so the LAN side has no full-key surface to probe.
#[tokio::test]
async fn lan_router_does_not_serve_full_key_routes() {
    for (method, uri) in [
        (Method::POST, "/agentmux/service"),
        (Method::GET, "/ws"),
        (Method::GET, "/agentmux/discovery"),
        (Method::GET, "/agentmux/stream-local-file?path=/etc/hostname"),
    ] {
        let req = Request::builder()
            .method(method.clone())
            .uri(uri)
            .header("X-AuthKey", "test-secret-key")
            .header("Content-Type", "application/json")
            .body(Body::from(r#"{"service":"client","method":"GetClientData"}"#))
            .unwrap();
        let resp = lan_router().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{method} {uri} must not be served on LAN");
    }
}

// The fleet feed (SPEC_LAN_FLEET_FEED_2026_10_03.md): `/agentmux/fleet` and
// `/agentmux/fleet/events`, readable with the broadcast `lan_key`.

fn fleet_request(uri: &str, key: Option<&str>, extra: &[(&str, &str)]) -> Request<Body> {
    let mut builder = Request::builder().method(Method::GET).uri(uri);
    if let Some(key) = key {
        builder = builder.header("X-AuthKey", key);
    }
    for (name, value) in extra {
        builder = builder.header(*name, *value);
    }
    builder.body(Body::empty()).unwrap()
}

/// The next chunk of a streaming response body, as text.
async fn next_body_chunk(stream: &mut (impl futures_util::Stream<Item = Result<axum::body::Bytes, axum::Error>> + Unpin)) -> Option<String> {
    use futures_util::StreamExt;
    let chunk = tokio::time::timeout(std::time::Duration::from_secs(5), stream.next()).await.ok()??;
    Some(String::from_utf8(chunk.unwrap().to_vec()).unwrap())
}

#[tokio::test]
async fn fleet_snapshot_is_names_only_sorted_and_deduplicated() {
    let state = crate::server::lan_gate::test_support::fleet_state();
    state.fleet_feed.observe(["Clamk", "AgentY", "agenty"].map(String::from));
    let epoch = state.fleet_feed.epoch().to_string();
    let resp = build_router(state)
        .oneshot(fleet_request("/agentmux/fleet", Some("test-lan-key"), &[]))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()[header::ETAG], format!("\"{epoch}:2m\"").as_str());
    assert_eq!(resp.headers()[header::CACHE_CONTROL], "no-cache");
    assert_eq!(resp.headers()[header::CONTENT_TYPE], "application/json");
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let now_ms = json.as_object_mut().unwrap().remove("now_ms").expect("now_ms");
    assert!(now_ms.as_u64().unwrap() > 0, "this machine's clock: {now_ms}");
    assert_eq!(
        json,
        serde_json::json!({
            "epoch": epoch,
            "rev": 2,
            "hostname": "test-host",
            "channel": "test-channel",
            "version": "0.28.20",
            "agents": ["AgentY", "Clamk"],
            "os": crate::backend::host_os::local_os(),
            "channels_running": 1,
            "agent_kinds": {},
            "agent_status": {},
        })
    );
}

#[tokio::test]
async fn fleet_snapshot_answers_304_to_a_matching_if_none_match() {
    let state = crate::server::lan_gate::test_support::fleet_state();
    let etag = format!("\"{}\"", state.fleet_feed.event_id_as(&state.fleet_feed.snapshot(), true));
    let app = build_router(state.clone());
    let resp = app
        .clone()
        .oneshot(fleet_request("/agentmux/fleet", Some("test-lan-key"), &[("If-None-Match", &etag)]))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(resp.headers()[header::ETAG], etag.as_str());
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    assert!(body.is_empty());

    // After a change the old tag no longer matches.
    state.fleet_feed.observe(["AgentY".to_string()]);
    let resp = app
        .oneshot(fleet_request("/agentmux/fleet", Some("test-lan-key"), &[("If-None-Match", &etag)]))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn fleet_routes_take_the_lan_key_and_refuse_anything_else() {
    for uri in ["/agentmux/fleet", "/agentmux/fleet/events"] {
        for key in ["test-lan-key", "test-secret-key"] {
            let resp = build_router(crate::server::lan_gate::test_support::fleet_state()).oneshot(fleet_request(uri, Some(key), &[])).await.unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "{uri} with {key}");
        }
        let resp = build_routers(crate::server::lan_gate::test_support::fleet_state()).lan.oneshot(fleet_request(uri, Some("test-lan-key"), &[])).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{uri} on the LAN router");
        for key in [Some("not-a-real-key"), None] {
            let resp = build_router(crate::server::lan_gate::test_support::fleet_state()).oneshot(fleet_request(uri, key, &[])).await.unwrap();
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "{uri} with {key:?}");
        }
    }
}

#[tokio::test]
async fn fleet_events_start_with_retry_and_the_snapshot() {
    let state = crate::server::lan_gate::test_support::fleet_state();
    state.fleet_feed.observe(["AgentY".to_string()]);
    let feed = state.fleet_feed.clone();
    let resp = build_router(state)
        .oneshot(fleet_request("/agentmux/fleet/events", Some("test-lan-key"), &[]))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()[header::CONTENT_TYPE], "text/event-stream");
    assert_eq!(resp.headers()[header::CACHE_CONTROL], "no-cache");
    let mut body = resp.into_body().into_data_stream();
    assert_eq!(next_body_chunk(&mut body).await.unwrap(), "retry: 3000\n\n");
    let snapshot = feed.snapshot();
    let event = next_body_chunk(&mut body).await.unwrap();
    let head = format!("event: fleet\nid: {}\ndata: ", feed.event_id_as(&snapshot, true));
    let data = event
        .strip_prefix(&head)
        .and_then(|rest| rest.strip_suffix("\n\n"))
        .unwrap_or_else(|| panic!("not the snapshot event: {event}"));
    // `now_ms` is the clock when each body is built, so the stream's copy and
    // this test's can differ by a millisecond; everything else must match.
    let without_now = |text: &str| {
        let mut json: serde_json::Value = serde_json::from_str(text).unwrap();
        let now = json.as_object_mut().unwrap().remove("now_ms");
        assert!(now.and_then(|n| n.as_u64()).is_some_and(|n| n > 0), "now_ms: {text}");
        json
    };
    assert_eq!(without_now(data), without_now(&feed.body_json_as(&snapshot, true)));
    assert_eq!(feed.open_streams(), 1);
    drop(body);
    assert_eq!(feed.open_streams(), 0, "a dropped response body frees the slot");
}

#[tokio::test]
async fn fleet_events_resume_quietly_and_then_follow_changes() {
    let state = crate::server::lan_gate::test_support::fleet_state();
    let feed = state.fleet_feed.clone();
    let current = feed.event_id_as(&feed.snapshot(), true);
    let resp = build_router(state)
        .oneshot(fleet_request("/agentmux/fleet/events", Some("test-lan-key"), &[("Last-Event-ID", &current)]))
        .await
        .unwrap();
    let mut body = resp.into_body().into_data_stream();
    assert_eq!(next_body_chunk(&mut body).await.unwrap(), "retry: 3000\n\n");
    {
        use futures_util::StreamExt;
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(200), body.next()).await.is_err(),
            "an up-to-date client gets no initial event"
        );
    }
    feed.observe(["Clamk".to_string()]);
    let event = next_body_chunk(&mut body).await.unwrap();
    assert!(event.starts_with(&format!("event: fleet\nid: {}:2m\n", feed.epoch())), "{event}");
    assert!(event.contains(r#""agents":["Clamk"]"#), "{event}");
}

#[tokio::test]
async fn fleet_events_refuse_a_stream_past_the_cap() {
    let state = crate::server::lan_gate::test_support::fleet_state();
    let held: Vec<_> = (0..crate::backend::fleet_feed::MAX_STREAMS)
        .map(|_| state.fleet_feed.open_stream(None).unwrap())
        .collect();
    let app = build_router(state.clone());
    let resp = app
        .clone()
        .oneshot(fleet_request("/agentmux/fleet/events", Some("test-lan-key"), &[]))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    // The snapshot route is not capped.
    let resp = app
        .clone()
        .oneshot(fleet_request("/agentmux/fleet", Some("test-lan-key"), &[]))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    drop(held);
    let resp = app
        .oneshot(fleet_request("/agentmux/fleet/events", Some("test-lan-key"), &[]))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn discovery_names_this_instances_channel() {
    let resp = test_router()
        .oneshot(fleet_request("/agentmux/discovery", Some("test-secret-key"), &[]))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(json["host"]["channel"].as_str().is_some_and(|c| !c.is_empty()), "{}", json["host"]);
}

#[tokio::test]
async fn full_router_still_serves_full_key_routes() {
    let req = Request::builder()
        .uri("/agentmux/discovery")
        .header("X-AuthKey", "test-secret-key")
        .body(Body::empty())
        .unwrap();
    let resp = build_routers(test_state()).full.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

// /ws Origin check. Browsers always send `Origin` on a WebSocket upgrade;
// srv's native clients (launcher, agentmux-mcp) send none. So an upgrade is
// refused only when it carries a non-loopback Origin — the same rule CORS
// applies to every other route.

fn ws_request(origin: Option<&str>) -> Request<Body> {
    let mut b = Request::builder()
        .method(Method::GET)
        .uri("/ws?authkey=test-secret-key")
        .header("Connection", "upgrade")
        .header("Upgrade", "websocket")
        .header("Sec-WebSocket-Version", "13")
        .header("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==");
    if let Some(o) = origin {
        b = b.header("Origin", o);
    }
    b.body(Body::empty()).unwrap()
}

#[tokio::test]
async fn ws_rejects_a_non_loopback_origin() {
    for origin in ["https://evil.example", "http://192.168.1.20:8080", "null", "http://127.0.0.1.evil.example"] {
        let resp = test_router().oneshot(ws_request(Some(origin))).await.unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "Origin {origin} must be refused");
    }
}

#[tokio::test]
async fn ws_does_not_refuse_loopback_or_missing_origin() {
    // In a oneshot there is no real connection to upgrade, so the request
    // cannot succeed; the point is that it gets past the Origin check.
    for origin in [Some("http://127.0.0.1:51234"), Some("http://localhost:5173"), None] {
        let resp = test_router().oneshot(ws_request(origin)).await.unwrap();
        assert_ne!(resp.status(), StatusCode::FORBIDDEN, "Origin {origin:?} must be allowed");
        assert_ne!(resp.status(), StatusCode::UNAUTHORIZED);
    }
}

#[test]
fn loopback_origin_rule() {
    for ok in ["http://127.0.0.1", "http://localhost", "http://127.0.0.1:1", "http://localhost:5173"] {
        assert!(is_loopback_origin(ok), "{ok}");
    }
    for bad in [
        "https://127.0.0.1:5173",
        "http://127.0.0.1:",
        "http://127.0.0.1:80.evil.example",
        "http://localhost:5173@evil.example",
        "http://localhost.evil.example",
        "http://10.0.0.5:5173",
        "null",
        "",
    ] {
        assert!(!is_loopback_origin(bad), "{bad}");
    }
}

// Headless `--frontend-dir`: the built frontend is served for every path no
// route claims, `/` included; health moves to `/health`; API routes keep
// requiring the key; the LAN router never serves the frontend.

fn frontend_fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("index.html"), "<!doctype html>agentmux-ui").unwrap();
    std::fs::create_dir(dir.path().join("assets")).unwrap();
    std::fs::write(dir.path().join("assets/app.js"), "console.log('ui')").unwrap();
    dir
}

async fn get_body(router: Router, uri: &str) -> (StatusCode, String) {
    // The Host a browser sends to this server: where the shape of the local sign-in has been set (by a test of the same
    // process), the UI's files are served only on the server's own addresses.
    let resp = router.oneshot(Request::builder().uri(uri).header("host", "127.0.0.1:7777").body(Body::empty()).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn frontend_dir_serves_the_ui_and_moves_health() {
    let dir = frontend_fixture();
    let full = build_routers_with(test_state(), Some(dir.path())).full;

    let (status, body) = get_body(full.clone(), "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("agentmux-ui"), "{body}");

    let (status, body) = get_body(full.clone(), "/assets/app.js").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("console.log"), "{body}");

    // An unknown path gets index.html, as a single-page app expects.
    let (status, body) = get_body(full.clone(), "/some/view").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("agentmux-ui"), "{body}");

    let (status, body) = get_body(full.clone(), "/health").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"status\":\"ok\""), "{body}");

    // The API still requires the key.
    let (status, _) = get_body(full.clone(), "/agentmux/discovery").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Nothing outside the directory.
    let (status, body) = get_body(full, "/../Cargo.toml").await;
    assert!(!body.contains("[package]"), "{status} {body}");
}

/// The frontend fallback sits inside the router's layers, like every route:
/// it gets the version header and CORS (ReAgent P1 on #3900).
#[tokio::test]
async fn frontend_responses_get_the_version_header_and_cors() {
    let dir = frontend_fixture();
    let full = build_routers_with(test_state(), Some(dir.path())).full;
    for uri in ["/", "/assets/app.js", "/some/view"] {
        let req = Request::builder()
            .uri(uri)
            .header("host", "127.0.0.1:7777")
            .header("Origin", "http://127.0.0.1:5173")
            .body(Body::empty())
            .unwrap();
        let resp = full.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{uri}");
        assert!(resp.headers().contains_key("x-agentmux-srv-version"), "{uri}: no version header");
        assert_eq!(
            resp.headers().get("access-control-allow-origin").and_then(|v| v.to_str().ok()),
            Some("http://127.0.0.1:5173"),
            "{uri}: no CORS header"
        );
    }
}

#[tokio::test]
async fn without_frontend_dir_root_is_health_and_so_is_health() {
    let full = build_routers_with(test_state(), None).full;
    for uri in ["/", "/health"] {
        let (status, body) = get_body(full.clone(), uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert!(body.contains("\"status\":\"ok\""), "{uri}: {body}");
    }
    let (status, _) = get_body(full, "/assets/app.js").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_lan_router_never_serves_the_frontend() {
    let dir = frontend_fixture();
    let lan = build_routers_with(test_state(), Some(dir.path())).lan;
    let (status, body) = get_body(lan.clone(), "/assets/app.js").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    // Its health is unchanged: `/` is still health there (ReAgent P2 on #3900).
    for uri in ["/", "/health"] {
        let (status, body) = get_body(lan.clone(), uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert!(body.contains("\"status\":\"ok\""), "{uri}: {body}");
    }
}

/// The web UI's tab icon: the current app icon, served from the server's own bytes with an image
/// type and its cache rule. No frontend directory is needed: the icon is embedded
/// (`crates/srv/src/server/favicon.rs`), so a browser's own `/favicon.ico` request is answered even
/// when the served folder predates the icon set.
#[tokio::test]
async fn the_web_ui_serves_the_app_icon_as_its_favicon() {
    let full = build_router(test_state());
    for (uri, ty, magic) in [
        ("/favicon.ico", "image/x-icon", &[0x00u8, 0x00, 0x01, 0x00][..]),
        ("/favicon.svg", "image/svg+xml", b"<svg" as &[u8]),
        ("/favicon-32.png", "image/png", &[0x89u8, 0x50, 0x4e, 0x47][..]),
        ("/favicon-32-dark-mode.png", "image/png", &[0x89u8, 0x50, 0x4e, 0x47][..]),
        ("/apple-touch-icon-180.png", "image/png", &[0x89u8, 0x50, 0x4e, 0x47][..]),
    ] {
        let resp = full
            .clone()
            .oneshot(Request::builder().uri(uri).header("host", "127.0.0.1:7777").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{uri}");
        assert_eq!(
            resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()),
            Some(ty),
            "{uri}: content type"
        );
        assert_eq!(
            resp.headers().get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
            Some("public, max-age=86400"),
            "{uri}: cache"
        );
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        assert!(bytes.as_ref().starts_with(magic), "{uri}: not {ty}");
        assert!(bytes.len() > 50, "{uri}: {} bytes", bytes.len());
    }
}

/// P2a (SPEC_GLOBAL_MEMORY_DELIVERY_2026_09_27.md §7): the `SessionStart`
/// hook's memory delivery through the real router — parts first, then exactly
/// one persisted notice once every part is acknowledged.
#[tokio::test]
async fn memory_session_start_serves_parts_then_one_notice_after_every_ack() {
    let (state, token) = m4c1_state();
    let bundle: crate::backend::storage::store::Bundle = serde_json::from_value(serde_json::json!({
        "id": "g-rules", "name": "Rules", "is_global": true, "instructions": "workspace rules",
    }))
    .unwrap();
    state.id_store.bundle_upsert(&bundle).unwrap();
    let block_id = format!("blk-{}", uuid::Uuid::new_v4());
    let session = format!("sess-{}", uuid::Uuid::new_v4());
    let req = |part: usize, source: &str| {
        serde_json::json!({"block_id": block_id, "session_id": session, "source": source, "part": part})
    };
    let output = || {
        state
            .filestore
            .read_file(&block_id, crate::backend::blockcontroller::persistent::PERSISTENT_OUTPUT_SUBJECT)
            .unwrap()
            .map(|b| String::from_utf8(b).unwrap())
    };

    let (status, v) = m4c1_send(&state, Some(&token), "/api/v1/agent/memory/session-start/part", req(1, "startup")).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    let of = v["of"].as_u64().unwrap() as usize;
    let mut text = v["text"].as_str().unwrap().to_string();
    assert!(text.starts_with(&format!("[AgentMux memory — part 1 of {of}]\n")), "{text}");
    for part in 2..=of {
        let (_, v) = m4c1_send(&state, Some(&token), "/api/v1/agent/memory/session-start/part", req(part, "startup")).await;
        text.push_str(v["text"].as_str().unwrap());
    }
    assert!(text.contains("# [Workspace] Rules\n\nworkspace rules"), "{text}");

    let (_, v) = m4c1_send(&state, Some(&token), "/api/v1/agent/memory/session-start/part", req(of + 1, "startup")).await;
    assert!(v["text"].is_null() && v["of"] == of, "past the last part: {v}");
    let (_, v) = m4c1_send(&state, Some(&token), "/api/v1/agent/memory/session-start/part", req(1, "resume")).await;
    assert!(v["text"].is_null() && v["of"] == 0, "D10: a resume gets nothing: {v}");
    assert_eq!(output(), None, "no notice before the part is written");

    for part in 1..=of {
        let (status, v) = m4c1_send(&state, Some(&token), "/api/v1/agent/memory/session-start/ack", req(part, "startup")).await;
        assert_eq!(status, StatusCode::OK, "{v}");
        assert_eq!(v["complete"], part == of, "{v}");
    }
    let written = output().expect("the notice");
    assert_eq!(written.lines().count(), 1, "{written}");
    let frame: serde_json::Value = serde_json::from_str(written.trim()).unwrap();
    assert_eq!(frame["subtype"], "agentmux_memory_injected");
    assert_eq!(frame["reason"], "startup");
    let rules = frame["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["label"] == "[Workspace] Rules")
        .expect("the workspace entry");
    assert_eq!(rules["source"], "global");
    assert_eq!(rules["size_bytes"], "# [Workspace] Rules\n\nworkspace rules".len());

    let (_, v) = m4c1_send(&state, Some(&token), "/api/v1/agent/memory/session-start/ack", req(1, "startup")).await;
    assert_eq!(v["complete"], false, "one notice per delivery: {v}");
    assert_eq!(output().unwrap().lines().count(), 1);
}

/// LC2 (SPEC_LAUNCH_CONTEXT_WORKSPACE_RULE_AND_STARTUP_FILES_2026_09_30.md
/// §4): through the real router, a new session's notice lists the files the
/// CLI loaded from the `cwd` the hook reports, before the memory items.
#[tokio::test]
async fn memory_session_start_notice_lists_the_startup_files_of_the_hooks_cwd() {
    let (state, token) = m4c1_state();
    let bundle: crate::backend::storage::store::Bundle = serde_json::from_value(serde_json::json!({
        "id": "g-rules", "name": "Rules", "is_global": true, "instructions": "workspace rules",
    }))
    .unwrap();
    state.id_store.bundle_upsert(&bundle).unwrap();
    let ws = tempfile::tempdir().unwrap();
    std::fs::write(ws.path().join("CLAUDE.md"), "project rules").unwrap();
    std::fs::write(ws.path().join(".mcp.json"), r#"{"mcpServers":{"agentmux":{}}}"#).unwrap();
    let block_id = format!("blk-{}", uuid::Uuid::new_v4());
    let session = format!("sess-{}", uuid::Uuid::new_v4());
    let cwd = ws.path().to_string_lossy().into_owned();
    let req = |part: usize| {
        serde_json::json!({"block_id": block_id, "session_id": session, "source": "startup", "part": part, "cwd": cwd, "config_dir": ""})
    };

    let (status, v) = m4c1_send(&state, Some(&token), "/api/v1/agent/memory/session-start/part", req(1)).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    let of = v["of"].as_u64().unwrap() as usize;
    for part in 2..=of {
        m4c1_send(&state, Some(&token), "/api/v1/agent/memory/session-start/part", req(part)).await;
    }
    for part in 1..=of {
        m4c1_send(&state, Some(&token), "/api/v1/agent/memory/session-start/ack", req(part)).await;
    }
    let written = state
        .filestore
        .read_file(&block_id, crate::backend::blockcontroller::persistent::PERSISTENT_OUTPUT_SUBJECT)
        .unwrap()
        .map(|b| String::from_utf8(b).unwrap())
        .expect("the notice");
    let frame: serde_json::Value = serde_json::from_str(written.trim()).unwrap();
    let kinds: Vec<&str> = frame["entries"].as_array().unwrap().iter().map(|e| e["kind"].as_str().unwrap()).collect();
    let startup: Vec<&serde_json::Value> =
        frame["entries"].as_array().unwrap().iter().filter(|e| e["kind"] == "startup_file").collect();
    assert!(
        startup.iter().any(|e| e["role"] == "instructions" && e["size_bytes"] == "project rules".len()),
        "the workspace CLAUDE.md: {kinds:?}"
    );
    assert!(startup.iter().any(|e| e["role"] == "mcp_servers"), "{kinds:?}");
    let first_memory = kinds.iter().position(|k| *k != "startup_file").unwrap_or(kinds.len());
    assert!(kinds[..first_memory].iter().all(|k| *k == "startup_file"), "startup files first: {kinds:?}");
}

/// LC3 (§4.4): when a startup file the CLI loaded already carries the Global
/// Memory, the hook doesn't send it again. The card still lists each entry,
/// marked as coming through the file; with nothing left for the hook to
/// carry, the card goes out on the first part request.
#[tokio::test]
async fn memory_session_start_skips_global_memory_the_startup_file_carries() {
    let (state, token) = m4c1_state();
    let bundle: crate::backend::storage::store::Bundle = serde_json::from_value(serde_json::json!({
        "id": "g-rules", "name": "Rules", "is_global": true, "instructions": "workspace rules",
    }))
    .unwrap();
    state.id_store.bundle_upsert(&bundle).unwrap();
    let ws = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(ws.path().join(".claude")).unwrap();
    std::fs::write(ws.path().join("CLAUDE.md"), "@.claude/AGENTMUX_MEMORY.md\n").unwrap();
    std::fs::write(ws.path().join(".claude/AGENTMUX_MEMORY.md"), startup_memory(&state, "host")).unwrap();
    let block_id = format!("blk-{}", uuid::Uuid::new_v4());
    let session = format!("sess-{}", uuid::Uuid::new_v4());
    let cwd = ws.path().to_string_lossy().into_owned();
    let req = serde_json::json!({"block_id": block_id, "session_id": session, "source": "startup", "part": 1, "cwd": cwd});

    let (status, v) = m4c1_send(&state, Some(&token), "/api/v1/agent/memory/session-start/part", req).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert!(v["text"].is_null() && v["of"] == 0, "nothing left for the hook to send: {v}");

    let written = state
        .filestore
        .read_file(&block_id, crate::backend::blockcontroller::persistent::PERSISTENT_OUTPUT_SUBJECT)
        .unwrap()
        .map(|b| String::from_utf8(b).unwrap())
        .expect("the card goes out without any part to acknowledge");
    assert_eq!(written.lines().count(), 1, "{written}");
    let frame: serde_json::Value = serde_json::from_str(written.trim()).unwrap();
    let rules = frame["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "Rules")
        .expect("the Global entry is still listed");
    assert_eq!(rules["via"], "startup_file");
    assert_eq!(rules["size_bytes"], 0, "the file's row counts it");
}

/// The 11-17 incident: after a compaction (and /clear) the CLI reloads its startup file, but the hook only looked at
/// that file for a new session, so it sent all the Global Memory a second time.
#[tokio::test]
async fn memory_session_start_after_a_compaction_does_not_repeat_the_startup_files_global_memory() {
    let (state, token) = m4c1_state();
    let bundle: crate::backend::storage::store::Bundle = serde_json::from_value(serde_json::json!({
        "id": "g-rules", "name": "Rules", "is_global": true, "instructions": "workspace rules",
    }))
    .unwrap();
    state.id_store.bundle_upsert(&bundle).unwrap();
    let ws = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(ws.path().join(".claude")).unwrap();
    std::fs::write(ws.path().join("CLAUDE.md"), "@.claude/AGENTMUX_MEMORY.md
").unwrap();
    std::fs::write(ws.path().join(".claude/AGENTMUX_MEMORY.md"), startup_memory(&state, "host")).unwrap();
    let cwd = ws.path().to_string_lossy().into_owned();
    for source in ["compact", "clear"] {
        let block_id = format!("blk-{}", uuid::Uuid::new_v4());
        let req = serde_json::json!({"block_id": block_id, "session_id": format!("s-{source}"), "source": source, "part": 1, "cwd": cwd});
        let (status, v) = m4c1_send(&state, Some(&token), "/api/v1/agent/memory/session-start/part", req).await;
        assert_eq!(status, StatusCode::OK, "{v}");
        assert!(v["text"].is_null() && v["of"] == 0, "{source}: the file carries it, so there is nothing to send: {v}");
    }
}

/// A startup file written before a Global entry changed: only that entry is sent, whole, and the one the file holds
/// current is not repeated.
#[tokio::test]
async fn memory_session_start_sends_only_the_global_sections_newer_than_the_startup_file() {
    let (state, token) = m4c1_state();
    let save = |id: &str, name: &str, text: &str| {
        let bundle: crate::backend::storage::store::Bundle =
            serde_json::from_value(serde_json::json!({"id": id, "name": name, "is_global": true, "instructions": text})).unwrap();
        state.id_store.bundle_upsert(&bundle).unwrap();
    };
    save("g-rules", "Rules", "workspace rules v1");
    save("g-other", "Other", "other rules");
    let written_before = startup_memory(&state, "host");
    save("g-rules", "Rules", "workspace rules v2");
    let ws = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(ws.path().join(".claude")).unwrap();
    std::fs::write(ws.path().join("CLAUDE.md"), "@.claude/AGENTMUX_MEMORY.md
").unwrap();
    std::fs::write(ws.path().join(".claude/AGENTMUX_MEMORY.md"), written_before).unwrap();
    let block_id = format!("blk-{}", uuid::Uuid::new_v4());
    let cwd = ws.path().to_string_lossy().into_owned();
    let req = serde_json::json!({"block_id": block_id, "session_id": "s-stale", "source": "compact", "part": 1, "cwd": cwd});
    let (status, v) = m4c1_send(&state, Some(&token), "/api/v1/agent/memory/session-start/part", req).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    let text = v["text"].as_str().expect("the newer section is sent");
    assert!(text.contains("workspace rules v2"), "{text}");
    assert!(text.contains("newer than your startup copy"), "{text}");
    assert!(!text.contains("other rules"), "the current section is not repeated: {text}");
}

// ---- Container-agent credential (backend/container/credential.rs) ----

async fn status_with_key(method: &str, uri: &str, key: &str) -> StatusCode {
    let req = Request::builder()
        .uri(uri)
        .method(method)
        .header("X-AuthKey", key)
        .header("Content-Type", "application/json")
        .body(Body::from("{}"))
        .unwrap();
    test_router().oneshot(req).await.unwrap().status()
}

#[tokio::test]
async fn container_token_reaches_agent_routes() {
    let token = crate::backend::container::credential::token_for_block("ct-allowed", Some("agent-tok"));
    assert_eq!(status_with_key("GET", "/agentmux/discovery", &token).await, StatusCode::OK);
    let names = status_with_key("GET", "/agentmux/reactive/agent-names", &token).await;
    assert!(names != StatusCode::UNAUTHORIZED && names != StatusCode::FORBIDDEN, "LAN-forward router: {names}");
}

#[tokio::test]
async fn container_token_is_refused_host_exec_and_host_file_routes() {
    let token = crate::backend::container::credential::token_for_block("ct-refused", Some("agent-tok"));
    for (method, uri) in [
        ("POST", "/api/v1/shell/create"),
        ("POST", "/api/v1/ptyshell/create"),
        ("GET", "/agentmux/stream-local-file?path=C:/Windows/win.ini"),
        ("POST", "/agentmux/service"),
        ("GET", "/ws"),
        ("POST", "/api/v1/agent/globalmemory/write"),
        ("POST", "/api/v1/agent/globalmemory/reach"),
        ("GET", "/agentmux/reactive/agents"),
    ] {
        assert_eq!(status_with_key(method, uri, &token).await, StatusCode::FORBIDDEN, "{method} {uri}");
    }
}

#[tokio::test]
async fn container_token_without_identity_cannot_touch_memory() {
    let token = crate::backend::container::credential::token_for_block("ct-anon", None);
    assert_eq!(
        status_with_key("GET", "/api/v1/agent/memory/list?agent_id=someone-else", &token).await,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn revoked_or_unknown_container_tokens_are_unauthorized() {
    let token = crate::backend::container::credential::token_for_block("ct-revoked", Some("agent-tok"));
    crate::backend::container::credential::revoke_block("ct-revoked");
    assert_eq!(status_with_key("GET", "/agentmux/discovery", &token).await, StatusCode::UNAUTHORIZED);
    assert_eq!(status_with_key("GET", "/agentmux/discovery", "amxc_forged").await, StatusCode::UNAUTHORIZED);
    assert_eq!(
        status_with_key("GET", "/agentmux/reactive/agent-names", "amxc_forged").await,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn full_key_still_reaches_routes_containers_cannot() {
    assert_ne!(status_with_key("POST", "/api/v1/pane/open", "test-secret-key").await, StatusCode::FORBIDDEN);
    assert_ne!(status_with_key("POST", "/api/v1/pane/open", "test-secret-key").await, StatusCode::UNAUTHORIZED);
}

// ---- A container agent's memory delivery (SessionStart hook) ----

/// `uri` called with a container token, as the in-container hook does.
async fn container_post(state: &AppState, container_token: &str, uri: &str, body: serde_json::Value) -> (StatusCode, serde_json::Value) {
    let req = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header("X-AuthKey", container_token)
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = build_router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null))
}

/// Global Memory as a launch writes it into a startup file: AgentMux's own rules, then what the store holds.
fn startup_memory(state: &AppState, agent_mode: &str) -> String {
    let stored = state.id_store.bundle_list_global().unwrap();
    let recipient = crate::backend::global_recipient::Recipient::unrestricted();
    let given = crate::backend::operator_config_seed::global_bundles_for_agent(stored, agent_mode, &recipient);
    format!("# Memory\n{}\n", crate::backend::storage::format_global_bundle_block(&given))
}

fn global_rules_bundle(state: &AppState) {
    let bundle: crate::backend::storage::store::Bundle = serde_json::from_value(serde_json::json!({
        "id": "g-rules", "name": "Rules", "is_global": true, "instructions": "workspace rules",
    }))
    .unwrap();
    state.id_store.bundle_upsert(&bundle).unwrap();
}

/// The memory a container agent's hook gets is its own: its Global and
/// Personal Memory, with no host file read for the paths the container names.
#[tokio::test]
async fn a_container_token_gets_its_own_blocks_memory_and_no_host_startup_files() {
    let (state, agent_token) = m4c1_state();
    global_rules_bundle(&state);
    let block_id = format!("blk-{}", uuid::Uuid::new_v4());
    let session = format!("sess-{}", uuid::Uuid::new_v4());
    let token = crate::backend::container::credential::token_for_block(&block_id, Some(&agent_token));
    // A host directory whose CLAUDE.md would carry the Global Memory already:
    // for a host agent that makes the hook skip it. A container's `cwd` is
    // not a host path, so it must not be consulted.
    let ws = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(ws.path().join(".claude")).unwrap();
    std::fs::write(ws.path().join("CLAUDE.md"), "@.claude/AGENTMUX_MEMORY.md\n").unwrap();
    std::fs::write(ws.path().join(".claude/AGENTMUX_MEMORY.md"), "# Memory\n# [Workspace] Rules\n\nworkspace rules\n").unwrap();
    let cwd = ws.path().to_string_lossy().into_owned();
    let req = |part: usize| serde_json::json!({"block_id": block_id, "session_id": session, "source": "startup", "part": part, "cwd": cwd});

    let (status, v) = container_post(&state, &token, "/api/v1/agent/memory/session-start/part", req(1)).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    let mut text = v["text"].as_str().expect("the hook gets the Global Memory itself").to_string();
    let of = v["of"].as_u64().unwrap() as usize;
    for part in 2..=of {
        let (_, v) = container_post(&state, &token, "/api/v1/agent/memory/session-start/part", req(part)).await;
        text.push_str(v["text"].as_str().unwrap());
    }
    assert!(text.contains("workspace rules"), "{text}");
    for part in 1..=of {
        let (status, v) = container_post(&state, &token, "/api/v1/agent/memory/session-start/ack", req(part)).await;
        assert_eq!(status, StatusCode::OK, "{v}");
    }
    let written = state
        .filestore
        .read_file(&block_id, crate::backend::blockcontroller::persistent::PERSISTENT_OUTPUT_SUBJECT)
        .unwrap()
        .map(|b| String::from_utf8(b).unwrap())
        .expect("the card for the delivery");
    let frame: serde_json::Value = serde_json::from_str(written.trim()).unwrap();
    assert!(
        frame["entries"].as_array().unwrap().iter().all(|e| e["kind"] != "startup_file"),
        "no host startup file was read: {frame}"
    );
}

/// What the container's CLI loaded from its mounted workspace counts, as for a
/// host agent: a startup file there that already carries the Global Memory means
/// the hook doesn't send it a second time. The workspace is the block's own
/// `cmd:cwd`; the `cwd` the container reports ("/workspace") is not a host path.
#[tokio::test]
async fn a_container_hook_skips_global_memory_its_mounted_workspace_file_carries() {
    let (state, agent_token) = m4c1_state();
    global_rules_bundle(&state);
    let ws = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(ws.path().join(".claude")).unwrap();
    std::fs::write(ws.path().join("CLAUDE.md"), "@.claude/AGENTMUX_MEMORY.md
").unwrap();
    std::fs::write(ws.path().join(".claude/AGENTMUX_MEMORY.md"), startup_memory(&state, "container")).unwrap();
    let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    block.meta.insert("agentMode".to_string(), serde_json::json!("container"));
    block.meta.insert("cmd:cwd".to_string(), serde_json::json!(ws.path().to_string_lossy()));
    state.mstore.insert(&mut block).expect("insert the container agent's block");
    let token = crate::backend::container::credential::token_for_block(&block.oid, Some(&agent_token));

    let req = serde_json::json!({"block_id": block.oid, "session_id": "sess-ws", "source": "startup", "part": 1, "cwd": "/workspace"});
    let (status, v) = container_post(&state, &token, "/api/v1/agent/memory/session-start/part", req).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert!(v["text"].is_null() && v["of"] == 0, "the workspace file already carries it: {v}");
    let written = state
        .filestore
        .read_file(&block.oid, crate::backend::blockcontroller::persistent::PERSISTENT_OUTPUT_SUBJECT)
        .unwrap()
        .map(|b| String::from_utf8(b).unwrap())
        .expect("the card goes out without any part to acknowledge");
    let frame: serde_json::Value = serde_json::from_str(written.trim()).unwrap();
    let rules = frame["entries"].as_array().unwrap().iter().find(|e| e["name"] == "Rules").expect("the Global entry is listed");
    assert_eq!(rules["via"], "startup_file");
}

/// A container's token is for its own block: another block's delivery, which
/// is cached per block and carries a compaction summary of its conversation,
/// is not reachable with it.
#[tokio::test]
async fn a_container_token_is_refused_another_blocks_memory_delivery() {
    let (state, agent_token) = m4c1_state();
    global_rules_bundle(&state);
    let mine = format!("blk-mine-{}", uuid::Uuid::new_v4());
    let other = format!("blk-other-{}", uuid::Uuid::new_v4());
    let session = format!("sess-{}", uuid::Uuid::new_v4());
    let token = crate::backend::container::credential::token_for_block(&mine, Some(&agent_token));
    for uri in ["/api/v1/agent/memory/session-start/part", "/api/v1/agent/memory/session-start/ack"] {
        let body = serde_json::json!({"block_id": other, "session_id": session, "source": "startup", "part": 1});
        let (status, v) = container_post(&state, &token, uri, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}: {v}");
    }
    // Nothing was composed or written for the other block.
    assert!(state
        .filestore
        .read_file(&other, crate::backend::blockcontroller::persistent::PERSISTENT_OUTPUT_SUBJECT)
        .unwrap()
        .is_none());
}

/// A hook that sends no block id is taken to mean the token's own block.
#[tokio::test]
async fn a_container_hook_without_a_block_id_is_bound_to_its_own() {
    let (state, agent_token) = m4c1_state();
    global_rules_bundle(&state);
    let block_id = format!("blk-{}", uuid::Uuid::new_v4());
    let token = crate::backend::container::credential::token_for_block(&block_id, Some(&agent_token));
    let body = serde_json::json!({"block_id": "", "session_id": "sess-empty", "source": "startup", "part": 1});
    let (status, v) = container_post(&state, &token, "/api/v1/agent/memory/session-start/part", body).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert!(v["text"].as_str().is_some_and(|t| t.contains("workspace rules")), "{v}");
}

/// Without an agent identity the container token still can't read memory (the
/// delivery is Personal Memory too).
#[tokio::test]
async fn a_container_token_without_identity_gets_no_memory_delivery() {
    let (state, _) = m4c1_state();
    let token = crate::backend::container::credential::token_for_block("blk-anon-delivery", None);
    let body = serde_json::json!({"block_id": "blk-anon-delivery", "session_id": "s", "source": "startup", "part": 1});
    let (status, _) = container_post(&state, &token, "/api/v1/agent/memory/session-start/part", body).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

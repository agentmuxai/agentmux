// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `app.update-status`: what srv knows about newer AgentMux releases
//! (`backend::update::check`), for a window that opens after the last
//! `app:updatestatus` event. Downloading the release it found
//! (`backend::update::download`), restarting into it once agents are idle and
//! stopping that wait (`backend::update::restart`) are the user's clicks only:
//! they come through the host (`POST /api/v1/host/app_update`), which agents,
//! holding the instance auth key, can't impersonate.
//! `app.upgrade-requests`: agents' requests waiting for the user
//! (`backend::upgrade_request`); the user's answer comes only through the
//! host (`POST /api/v1/host/upgrade_request`), which agents can't impersonate.
//! And the agent's side over HTTP: the `App` tool's `version`
//! (`GET /api/v1/app/update-status`) and `upgrade`
//! (`POST /api/v1/agent/self/upgrade`).

use super::*;

pub fn register(engine: &Arc<WshRpcEngine>, _state: &AppState) {
    engine.register_typed(COMMAND_APP_UPDATE_STATUS, move |_req: Option<NoArgsReq>, ctx: RpcContext| async move {
        Ok::<_, String>(as_seen_by(crate::backend::update::check::current_status(), &ctx).await)
    });
    // Read-only, and rate-limited inside: anyone may ask.
    engine.register_typed(COMMAND_APP_UPDATE_CHECK, move |_req: Option<NoArgsReq>, ctx: RpcContext| async move {
        let status = crate::backend::update::check::check_now().await?;
        Ok::<_, String>(as_seen_by(status, &ctx).await)
    });
    engine.register_typed(COMMAND_APP_UPGRADE_REQUESTS, move |_req: Option<NoArgsReq>, _ctx| async move {
        Ok::<_, String>(crate::backend::upgrade_request::UpgradeRequestsEvent {
            requests: crate::backend::upgrade_request::list(),
        })
    });
}

/// `status` as the connection may see it: the person's window gets all of it, any other connection (an agent's, or one that
/// only holds the instance key) what an agent is told, without the person's terminal commands.
async fn as_seen_by(status: crate::backend::update::check::AppUpdateStatus, ctx: &RpcContext) -> crate::backend::update::check::AppUpdateStatus {
    if ctx.operator_only("read what a restart stops").is_ok() {
        status
    } else {
        crate::backend::update::restart::for_an_agent(status).await
    }
}

/// The user's click in the version panel, relayed by the host.
#[derive(Debug, serde::Deserialize)]
pub(crate) struct HostAppUpdateAction {
    /// `download`, `restart`, `cancel` or `dismiss_notice`.
    action: String,
    /// `restart`: without waiting for agents to finish their turn.
    #[serde(default)]
    now: bool,
}

/// `POST /api/v1/host/app_update`: Download, Upgrade & restart (or Restart
/// now) and Cancel in the version panel, relayed by the CEF host with its own
/// token. Answers the status after the action, as `data`.
pub(crate) async fn handle_host_app_update(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
    axum::Json(body): axum::Json<HostAppUpdateAction>,
) -> axum::response::Response {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::Json;
    if !crate::server::ui_handlers::from_host(&state, &headers).await {
        return (StatusCode::FORBIDDEN, Json(json!({ "ok": false, "error": "only the AgentMux host can do that" })))
            .into_response();
    }
    app_update_action(&body)
}

/// The click itself, whoever relays it: the host (desktop) or the person's own browser session (Headless).
fn app_update_action(body: &HostAppUpdateAction) -> axum::response::Response {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::Json;
    let result = match body.action.as_str() {
        "download" => crate::backend::update::download::start(),
        "restart" => crate::backend::update::restart::start_pressed(body.now),
        "cancel" => crate::backend::update::restart::cancel(),
        // The notice of an upgrade that did not finish (`update::desktop_notice`): Dismiss takes it, and its record, away.
        "dismiss_notice" => {
            crate::backend::update::desktop_notice::dismiss();
            Ok(crate::backend::update::check::current_status())
        }
        other => Err(format!("unknown action {other:?}")),
    };
    match result {
        Ok(status) => Json(json!({ "ok": true, "data": status })).into_response(),
        Err(e) => (StatusCode::CONFLICT, Json(json!({ "ok": false, "error": e }))).into_response(),
    }
}

/// `POST /api/v1/person/app_update`: the same clicks, from the person's own confirmed browser on a Headless instance, which has
/// no host. The route class (`PersonSession`) takes the session pair and the browser's same-origin word; this refuses what did
/// not come in as a session, such as the instance key.
pub(crate) async fn handle_person_app_update(
    session: Option<axum::Extension<crate::server::local_session::SessionId>>,
    axum::Json(body): axum::Json<HostAppUpdateAction>,
) -> axum::response::Response {
    if let Err(refused) = crate::server::local_session_routes::require_person(session.as_ref().map(|s| &s.0)) {
        return refused;
    }
    app_update_action(&body)
}

/// `POST /api/v1/host/upgrade_request`: the user's Upgrade now / Later on an
/// agent's upgrade request, relayed by the CEF host with its own token. The
/// instance auth key, which every agent has, isn't enough.
pub(crate) async fn handle_host_upgrade_request(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
    axum::Json(body): axum::Json<crate::backend::upgrade_request::UpgradeRequestAnswer>,
) -> axum::response::Response {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::Json;
    if !crate::server::ui_handlers::from_host(&state, &headers).await {
        return (StatusCode::FORBIDDEN, Json(json!({ "ok": false, "error": "only the AgentMux host can answer an upgrade request" })))
            .into_response();
    }
    answer_upgrade_request(&state, &body)
}

fn answer_upgrade_request(state: &AppState, body: &crate::backend::upgrade_request::UpgradeRequestAnswer) -> axum::response::Response {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::Json;
    match crate::backend::upgrade_request::answer(&state.broker, &state.mstore, &body.id, &body.version, body.accept) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::CONFLICT, Json(json!({ "ok": false, "error": e }))).into_response(),
    }
}

/// `POST /api/v1/person/upgrade_request`: the person's Upgrade now / Later on an agent's upgrade request, from their own
/// confirmed browser on a Headless instance (see [`handle_person_app_update`]).
pub(crate) async fn handle_person_upgrade_request(
    axum::extract::State(state): axum::extract::State<AppState>,
    session: Option<axum::Extension<crate::server::local_session::SessionId>>,
    axum::Json(body): axum::Json<crate::backend::upgrade_request::UpgradeRequestAnswer>,
) -> axum::response::Response {
    if let Err(refused) = crate::server::local_session_routes::require_person(session.as_ref().map(|s| &s.0)) {
        return refused;
    }
    answer_upgrade_request(&state, &body)
}

/// Query of `GET /api/v1/app/update-status`.
#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct UpdateStatusQuery {
    /// Ask GitHub now (`update::check::check_now`) rather than answer what the
    /// last check found.
    #[serde(default)]
    check: Option<String>,
}

/// `GET /api/v1/app/update-status`: the `App` tool's `version`, which asks
/// with `check=1`. A check that can't reach GitHub answers what srv knew.
pub(crate) async fn handle_update_status(
    axum::extract::Query(q): axum::extract::Query<UpdateStatusQuery>,
) -> axum::Json<crate::backend::update::check::AppUpdateStatus> {
    use crate::backend::update::{check, restart::for_an_agent};
    if matches!(q.check.as_deref(), Some("1" | "true")) {
        if let Ok(status) = check::check_now().await {
            return axum::Json(for_an_agent(status).await);
        }
    }
    axum::Json(for_an_agent(check::current_status()).await)
}

/// Start the upgrade to `version` on the person's word (their own turn, or their own run of `agentmux update`): prompts other
/// agents raised for this release are answered by it, and `askers` (panes) hear if it stops short. `now` skips the wait for
/// agents to finish their turns.
pub(crate) async fn begin_upgrade(state: &AppState, version: String, mut askers: Vec<String>, now: bool) -> crate::backend::upgrade_request::Outcome {
    use crate::backend::upgrade_request;
    askers.extend(upgrade_request::resolve_started(&state.broker, &state.mstore, &version));
    crate::sagas::sensitive_window::answered_by_another(state, "upgrade", "version", &version, "The person's own request started this upgrade");
    upgrade_request::start_upgrade_with(version.clone(), askers, now);
    upgrade_request::Outcome::Started { version, stopping: crate::backend::update::restart::stopping_of_agents_now().await }
}

/// `POST /api/v1/agent/self/upgrade`: the `App` tool's `upgrade`. Starts the
/// upgrade when the user's own turn asked for it (`self_quit::gate_upgrade`: as
/// for `QuitSelf`, but not a Swarm broadcast), otherwise files a sensitive
/// request: the super agent decides and the person can veto the countdown.
pub(crate) async fn handle_request_upgrade(
    axum::extract::State(state): axum::extract::State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    axum::Json(req): axum::Json<agentmux_common::api_types::RequestUpgradeRequest>,
) -> axum::response::Response {
    use crate::backend::upgrade_request::{self, Outcome};
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::Json;

    let block_id = match crate::server::ui_handlers::verified_block_id(&state, caller.as_deref(), &req.auth) {
        Ok(b) => b,
        Err(e) => return (StatusCode::UNAUTHORIZED, Json(json!({ "error": e }))).into_response(),
    };
    let reason = req.reason.trim();
    if reason.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "a reason is required" }))).into_response();
    }
    // Ask GitHub first: nothing checks on its own.
    let status = crate::backend::update::check::check_now()
        .await
        .unwrap_or_else(|_| crate::backend::update::check::current_status());
    let version = match upgrade_request::installable(&status, req.version.as_deref()) {
        Ok(v) => v,
        Err(outcome) => return Json(outcome).into_response(),
    };
    let agent = req.auth.agent_id.as_str();
    let provenance = crate::backend::blockcontroller::get_controller(&block_id).and_then(|c| c.turn_provenance());
    let outcome = match crate::sagas::self_quit::gate_upgrade(provenance.as_ref(), &req.user_instruction) {
        Ok(()) => {
            tracing::info!(agent, version = %version, reason, "upgrade: the user's own turn asked; starting");
            begin_upgrade(&state, version, vec![block_id.clone()], false).await
        }
        Err(refusal) => {
            tracing::info!(agent, version = %version, reason, why = refusal.as_str(), "upgrade: asking as a sensitive request");
            // The agent acting on its own word: the super agent decides, and the person can veto
            // the countdown (`SPEC_SUPER_AGENT_2026_10_25.md`).
            let uid = caller
                .as_deref()
                .and_then(crate::server::caller::Caller::uid)
                .map(str::to_string)
                .or_else(|| crate::backend::reactive::get_global_handler().get_agent(agent).and_then(|r| r.uid))
                .unwrap_or_default();
            if uid.is_empty() {
                return (StatusCode::FORBIDDEN, Json(json!({ "error": "FORBIDDEN: this acts for an agent, so the request must carry that agent's token" }))).into_response();
            }
            let facts = std::collections::BTreeMap::from([("version".to_string(), version.clone())]);
            match crate::server::sensitive_handlers::file_request(&state, &uid, agent, "upgrade", &facts, reason).await {
                Ok(filed) => Outcome::Requested {
                    version,
                    id: filed["id"].as_str().unwrap_or_default().to_string(),
                    review: filed["review"].as_str().unwrap_or_default().to_string(),
                },
                Err(e) => return (StatusCode::CONFLICT, Json(json!({ "error": e }))).into_response(),
            }
        }
    };
    Json(outcome).into_response()
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use serde_json::json;
    use tower::ServiceExt;

    async fn post(app: &axum::Router, host_token: Option<&str>, body: serde_json::Value) -> (StatusCode, serde_json::Value) {
        let mut b = Request::builder()
            .uri("/api/v1/host/app_update")
            .method("POST")
            .header("X-AuthKey", "test-secret-key")
            .header("Content-Type", "application/json");
        if let Some(token) = host_token {
            b = b.header("X-Host-Token", token);
        }
        let resp = app.clone().oneshot(b.body(Body::from(body.to_string())).unwrap()).await.unwrap();
        let status = resp.status();
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap_or_default())
    }

    #[tokio::test]
    async fn only_the_persons_window_is_answered_with_what_a_restart_stops() {
        use super::as_seen_by;
        use crate::backend::rpc_types::RpcContext;
        use crate::backend::update::check::{current_status, DownloadStatus};
        const TYPED: &str = "Terminal: `deploy --token abc`";
        let waiting = || {
            let mut status = current_status();
            status.download = Some(DownloadStatus {
                version: "0.60.55".into(),
                state: "waiting".into(),
                received: 0,
                total: 0,
                error: None,
                folder: None,
                installer: None,
                waiting_for: 1,
                waiting_on: Vec::new(),
                stopping: vec![TYPED.to_string()],
                not_confirmed_at: None,
                not_confirmed: None,
                ready_at: None,
            });
            status
        };
        let told = |status: crate::backend::update::check::AppUpdateStatus| status.download.unwrap().stopping.iter().any(|l| l == TYPED);
        let agent = RpcContext { agent_id: "agent9".to_string(), ..Default::default() };
        assert!(!told(as_seen_by(waiting(), &agent).await), "an agent's connection");
        assert!(!told(as_seen_by(waiting(), &RpcContext::default()).await), "a connection that only holds the instance key");
        assert!(told(as_seen_by(waiting(), &RpcContext::operator_for_tests()).await), "the person's window");
    }

    // §4.1: the version panel's clicks come only through the host. The
    // instance auth key, which every agent has, isn't enough.
    #[tokio::test]
    async fn only_the_host_can_click_in_the_version_panel() {
        let state = crate::server::tests::test_state();
        *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: "host-ipc-token".into() });
        let app = crate::server::build_router(state);
        for action in ["download", "restart", "cancel"] {
            let (s, body) = post(&app, None, json!({ "action": action })).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{action}: {body}");
            let (s, _) = post(&app, Some("not-the-token"), json!({ "action": action, "now": true })).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{action}");
        }
        // The host gets through to the action itself.
        let (s, body) = post(&app, Some("host-ipc-token"), json!({ "action": "launch" })).await;
        assert_eq!(s, StatusCode::CONFLICT, "{body}");
        assert!(body["error"].as_str().unwrap_or_default().contains("unknown action"), "{body}");
    }
}

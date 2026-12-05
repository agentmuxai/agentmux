// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /api/v1/agent/dev_server/register` — backs the `RegisterDevServer`
//! MCP tool. See docs/specs/SPEC_NATIVE_CONTAINER_DEV_PROXY_2026_09_19.md.
//!
//! Identity is verified the same way `ClosePane`/`UIClick`/`UIQuery` do
//! (`ui_handlers::verified_block_id`) — the calling agent proves it IS
//! `auth.agent_id` via its own `AGENTMUX_JEKT_KEY` signature; there is no
//! client-supplied agent id to spoof. The container's internal dev-proxy
//! network address is then resolved server-side from THAT agent's own
//! container (`ContainerManager::agent_network_ip`) — never a
//! client-supplied address, so there is nothing left to spoof there either.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use serde_json::json;

use agentmux_common::api_types::{RegisterDevServerRequest, RegisterDevServerResponse};

use crate::backend::container::ContainerManager;
use crate::backend::dev_keepalive::{self, clean_command, clean_dir, route_target, route_when_listening, start, wait_listening, RouteError, Spec};

use super::AppState;

pub(crate) async fn handle_register_dev_server(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<RegisterDevServerRequest>,
) -> impl IntoResponse {
    // Verifies `req.auth`'s signature against the claimed agent_id's own key on file; the pane it
    // proves is the one whose container this registers. See this module's doc comment.
    let block_id = match crate::server::ui_handlers::verified_block_id(&state, caller.as_deref(), &req.auth) {
        Ok(b) => b,
        Err(e) => return error_response(StatusCode::UNAUTHORIZED, e),
    };
    let agent_id = req.auth.agent_id.clone();

    let project = match clean_project(&req.project) {
        Ok(p) => p,
        Err(e) => return error_response(StatusCode::BAD_REQUEST, e),
    };
    if req.port == 0 {
        return error_response(StatusCode::BAD_REQUEST, "port must be nonzero");
    }

    let Some(cm) = state.container_manager.get().await else {
        return error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "Docker is not available — RegisterDevServer only works from a \
             container-type agent's own container",
        );
    };

    // Named from the pane's `agentId` (the definition's uuid), as the launch path names it; the
    // slug in `auth.agent_id` names no container.
    let Some(container_name) = container_of_pane(&state, &block_id) else {
        return error_response(
            StatusCode::NOT_FOUND,
            "RegisterDevServer only works from inside a container-type agent's own container",
        );
    };
    // With a command, AgentMux starts the server if nothing is listening yet and keeps it up (`dev_keepalive`).
    let keep = match keep_spec(req.command.as_deref(), req.dir.as_deref(), &agent_id, &container_name, &project, req.port) {
        Ok(keep) => keep,
        Err(e) => return error_response(StatusCode::BAD_REQUEST, e),
    };
    // Room for it first, so a refusal leaves nothing started or registered. A server that listens within a request's
    // patience is registered now; a slower one is registered when it does listen.
    let mut starting = false;
    if let Some(spec) = &keep {
        match start_kept_server(&cm, spec, &container_name).await {
            Ok(still_starting) => starting = still_starting,
            Err(refusal) => return refusal,
        }
    }
    if let (true, Some(spec)) = (starting, &keep) {
        // Kept before the task that routes it can look, so it can tell the project is still wanted.
        if let Err(e) = remember(&keep, &container_name, &project) {
            return error_response(StatusCode::BAD_REQUEST, e);
        }
        route_when_listening(&cm, spec.clone());
    } else {
        // Where the proxy reaches it. On Linux the container's own address; where the daemon runs in a VM
        // (Docker Desktop) that address is not routable from here, so the dev relay joins the two.
        let target = match route_target(&cm, &container_name, req.port).await {
            Ok(t) => t,
            Err(e) => return route_error_response(e, &agent_id),
        };
        state.dev_proxy.register_from(&project, &agent_id, Some(&container_name), target).await;
        if let Err(e) = remember(&keep, &container_name, &project) {
            return error_response(StatusCode::BAD_REQUEST, e);
        }
    }
    let url = browse_url(&project, &agent_id);
    (StatusCode::OK, Json(RegisterDevServerResponse { url, starting })).into_response()
}

/// A refusal: `{"error": message}` with `status`.
fn error_response(status: StatusCode, message: impl Into<String>) -> axum::response::Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

/// The project name as the DNS label it becomes in `<project>-<agent>.localhost` (see
/// `DevProxyRegistry::routing_key`): trimmed and lowercased, then checked as a label instead of only for
/// non-empty. An unvalidated value containing e.g. '.' or whitespace would register successfully and hand the
/// caller back a URL that can never route, discovered only when they tried to open it.
fn clean_project(raw: &str) -> Result<String, &'static str> {
    let project = raw.trim().to_lowercase();
    if project.is_empty() {
        return Err("project must not be empty");
    }
    let is_hostname_label = project.len() <= 63
        && !project.starts_with('-')
        && !project.ends_with('-')
        && project.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !is_hostname_label {
        return Err("project must be a valid hostname label: lowercase \
                    letters, digits, and hyphens only, not starting or \
                    ending with a hyphen, 63 characters or fewer");
    }
    Ok(project)
}

/// What to keep up, when the request carries a command: its checked command and folder. Without one, nothing.
fn keep_spec(command: Option<&str>, dir: Option<&str>, agent_id: &str, container: &str, project: &str, port: u16) -> Result<Option<Spec>, String> {
    let Some(command) = command else { return Ok(None) };
    let command = clean_command(command)?;
    let dir = clean_dir(dir)?;
    Ok(Some(Spec { agent_id: agent_id.to_string(), container: container.to_string(), project: project.to_string(), port, command, dir, seen: 0 }))
}

/// Starts the kept server when the container is up, once the store has room for it; says whether it is still
/// starting after a request's patience. A refusal is the response to send.
async fn start_kept_server(cm: &ContainerManager, spec: &Spec, container_name: &str) -> Result<bool, axum::response::Response> {
    if let Err(e) = dev_keepalive::store().can_keep(spec) {
        return Err(error_response(StatusCode::BAD_REQUEST, e));
    }
    if cm.agent_network_ip(container_name).await.is_none() {
        return Ok(false);
    }
    if let Err(e) = start(cm, spec, false).await {
        return Err(error_response(StatusCode::BAD_GATEWAY, e));
    }
    Ok(!wait_listening(cm, spec, std::time::Duration::from_secs(6)).await)
}

/// The refusal for a route that couldn't be made.
fn route_error_response(error: RouteError, agent_id: &str) -> axum::response::Response {
    match error {
        RouteError::NoContainer => error_response(
            StatusCode::NOT_FOUND,
            format!(
                "no running container found for agent {agent_id:?} on the dev-proxy \
                 network — RegisterDevServer only works from inside a container-type \
                 agent's own container"
            ),
        ),
        RouteError::Relay(e) => error_response(StatusCode::BAD_GATEWAY, format!("the dev proxy's relay is not available: {e}")),
        RouteError::Address(e) => error_response(StatusCode::BAD_REQUEST, format!("invalid address {e}")),
    }
}

/// What a browser should be pointed at. Lowercased to match the actual routing key
/// (`DevProxyRegistry::routing_key` lowercases both halves), not necessarily `agent_id`'s on-disk casing. The
/// port is the one the proxy bound, which is not 8090 when another instance on this host holds it.
fn browse_url(project: &str, agent_id: &str) -> String {
    format!("http://{project}-{}.localhost:{}", agent_id.to_lowercase(), crate::backend::dev_proxy::port())
}

/// What is kept up for `project` in `container` after this registration: the spec if there is a command; registered
/// again without one, nothing.
fn remember(keep: &Option<Spec>, container: &str, project: &str) -> Result<(), String> {
    match keep {
        Some(spec) => dev_keepalive::store().keep(spec.clone()),
        None => {
            dev_keepalive::store().drop_project(container, project);
            Ok(())
        }
    }
}

/// The container the verified pane `block_id` runs in.
fn container_of_pane(state: &AppState, block_id: &str) -> Option<String> {
    let block = state.mstore.get::<crate::backend::obj::Block>(block_id).ok().flatten()?;
    crate::server::agent_resources::container_of(&block)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(state: &AppState, meta: &[(&str, &str)]) -> String {
        let meta = meta.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
        let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), meta, ..Default::default() };
        state.mstore.insert(&mut block).unwrap();
        block.oid
    }

    #[tokio::test]
    async fn the_container_is_named_from_the_panes_definition_id_not_the_slug() {
        let state = crate::server::tests::test_state();
        let block = pane(&state, &[("agentMode", "container"), ("agentId", "5d2c7e1a-0000-4000-8000-000000000001")]);
        assert_eq!(container_of_pane(&state, &block).as_deref(), Some("agentmux-5d2c7e1a-0000-4000-8000-000000000001"));
    }

    #[tokio::test]
    async fn a_host_agent_or_an_unknown_pane_has_no_container() {
        let state = crate::server::tests::test_state();
        let host = pane(&state, &[("agentMode", "host"), ("agentId", "lark")]);
        assert_eq!(container_of_pane(&state, &host), None);
        assert_eq!(container_of_pane(&state, "no-such-pane"), None);
    }

    #[test]
    fn a_project_is_trimmed_and_lowercased_into_a_dns_label() {
        assert_eq!(clean_project("  My-App2 "), Ok("my-app2".to_string()));
        assert_eq!(clean_project(&"a".repeat(63)), Ok("a".repeat(63)));
    }

    #[test]
    fn an_empty_project_is_refused_by_name() {
        assert_eq!(clean_project("   "), Err("project must not be empty"));
        assert_eq!(clean_project(""), Err("project must not be empty"));
    }

    #[test]
    fn a_project_that_is_not_a_hostname_label_is_refused() {
        let long = "a".repeat(64);
        for bad in ["my.app", "my app", "-app", "app-", "app_1", "ä", long.as_str()] {
            let e = clean_project(bad).unwrap_err();
            assert!(e.starts_with("project must be a valid hostname label"), "{bad}: {e}");
        }
    }

    #[test]
    fn without_a_command_nothing_is_kept() {
        assert_eq!(keep_spec(None, Some("not even checked"), "lark", "agentmux-c1", "web", 3000), Ok(None));
    }

    #[test]
    fn a_command_is_kept_with_the_agent_container_project_and_port() {
        let spec = keep_spec(Some("  npm run dev "), None, "lark", "agentmux-c1", "web", 3000).unwrap().unwrap();
        assert_eq!(spec.agent_id, "lark");
        assert_eq!(spec.container, "agentmux-c1");
        assert_eq!(spec.project, "web");
        assert_eq!(spec.port, 3000);
        assert_eq!(spec.command, clean_command("npm run dev").unwrap());
        assert_eq!(spec.dir, clean_dir(None).unwrap());
        assert_eq!(spec.seen, 0);
    }

    #[test]
    fn a_command_or_folder_that_fails_its_check_is_refused_with_its_reason() {
        assert_eq!(keep_spec(Some("  "), None, "lark", "c", "web", 1), Err(clean_command("  ").unwrap_err()));
        assert_eq!(keep_spec(Some("npm start"), Some("/etc"), "lark", "c", "web", 1), Err(clean_dir(Some("/etc")).unwrap_err()));
    }

    #[test]
    fn a_route_that_cannot_be_made_is_answered_by_its_cause() {
        let status = |e| route_error_response(e, "lark").status();
        assert_eq!(status(RouteError::NoContainer), StatusCode::NOT_FOUND);
        assert_eq!(status(RouteError::Relay("down".into())), StatusCode::BAD_GATEWAY);
        assert_eq!(status(RouteError::Address("x".into())), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn a_refusal_is_an_error_object_with_its_status() {
        let response = error_response(StatusCode::BAD_GATEWAY, "nope");
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        let body = axum::body::to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&body).unwrap(), json!({ "error": "nope" }));
    }
}

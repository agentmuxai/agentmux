// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /api/v1/github/workflow-grant`: an agent asks, with a reason, to push one repository's workflow files.
//!
//! GitHub refuses a push that creates or changes `.github/workflows/*` unless the token has workflows write, and an agent's
//! token has it only where the person listed the agent for it. A container agent could therefore not push such a branch at
//! all, and handed a patch to an agent that could. This is the way to ask for that one push, like `gh-agent sudo`: a
//! repository and a reason, answered with ten minutes (`identity::workflow_grants`) in which that agent's `git` push tokens for
//! that repository carry workflows write. The request is recorded as the agent, with the reason.
//!
//! It does take the person out of one decision: until now only an agent the person listed (`workflows_agents`) could
//! change workflows, and a push whose workflow runs on `push` runs with the repository's CI access. So the person can turn
//! the ask off for the account (`workflows_self_service`: anything but `true` is off). It widens nothing else: no
//! other repository, no `gh` token, not the publish guard, not the repository's own rules for `main`.
//!
//! Who is asking is the agent its `X-Agent-Token` was minted for.

use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::json;

use super::AppState;
use crate::identity::github_connect;
use crate::identity::workflow_grants;
use crate::server::caller::Caller;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WorkflowGrantRequest {
    owner: String,
    repo: String,
    /// Why: what workflow change the push carries. Required to grant.
    #[serde(default)]
    reason: String,
    /// End the grant now instead of asking for one.
    #[serde(default)]
    revoke: bool,
}

/// `POST /api/v1/github/workflow-grant`
pub(crate) async fn handle_workflow_grant(State(state): State<AppState>, caller: Option<Extension<Caller>>, Json(req): Json<WorkflowGrantRequest>) -> Response {
    let refuse = |status: StatusCode, message: String| (status, Json(json!({ "error": message }))).into_response();
    let Some(uid) = caller.as_ref().and_then(|Extension(c)| c.uid()).map(str::to_string) else {
        return refuse(StatusCode::UNAUTHORIZED, "no agent token: a workflow push is for an agent's own command".to_string());
    };
    let mstore = state.mstore.clone();
    let slug = match tokio::task::spawn_blocking(move || mstore.agent_def_get(&uid)).await {
        Ok(Ok(Some(def))) => def.slug,
        Ok(Ok(None)) => return refuse(StatusCode::UNAUTHORIZED, "the agent token names no agent on this machine".to_string()),
        _ => return refuse(StatusCode::INTERNAL_SERVER_ERROR, "couldn't read the agent".to_string()),
    };
    // The person can turn the self-service ask off for the account (`workflows_self_service`); then only the agents they
    // listed (`workflows_agents`) change workflows.
    let accounts = state.id_store.clone();
    let account = tokio::task::spawn_blocking(move || accounts.identity_list(Some(github_connect::PROVIDER)).unwrap_or_default().into_iter().find(github_connect::is_brokered))
        .await
        .ok()
        .flatten();
    if !req.revoke && !github_connect::workflows_self_service_allowed(account.as_ref()) {
        tracing::info!(target: "identity", agent = %slug, owner = %req.owner, repo = %req.repo, "identity.github: a workflow push ask was refused: the person turned it off");
        return refuse(StatusCode::FORBIDDEN, "the person turned off asking for a workflow push on this AgentMux account: ask your leader to push the workflow change, or to list you for workflows".to_string());
    }
    if req.revoke {
        let ended = workflow_grants::revoke(&slug, &req.owner, &req.repo);
        tracing::info!(target: "identity", agent = %slug, owner = %req.owner, repo = %req.repo, ended, "identity.github: an agent ended its workflow push grant");
        let message = if ended { "workflow push ended: no new workflow token is issued for it (one already issued works until GitHub expires it, about an hour)" } else { "there was no workflow push to end" };
        return Json(json!({ "ok": true, "message": message })).into_response();
    }
    match workflow_grants::grant(&slug, &req.owner, &req.repo, &req.reason) {
        Ok(reason) => {
            tracing::info!(target: "identity", agent = %slug, owner = %req.owner, repo = %req.repo, reason = %reason, "identity.github: an agent was granted a workflow push");
            let minutes = workflow_grants::TTL.as_secs() / 60;
            let message = format!("{}/{}: new git push tokens for it can change .github/workflows for the next {minutes} minutes (this repository only; recorded with your reason; a token issued in that time works until GitHub expires it, about an hour). Push the branch now, then open the pull request as usual.", req.owner, req.repo);
            Json(json!({ "ok": true, "message": message })).into_response()
        }
        Err(why) => refuse(StatusCode::BAD_REQUEST, why.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    #[test]
    fn a_request_names_a_repository_and_a_reason_and_nothing_else() {
        let r: WorkflowGrantRequest = serde_json::from_str(r#"{"owner":"o","repo":"r","reason":"fix the cron"}"#).unwrap();
        assert_eq!((r.owner.as_str(), r.repo.as_str(), r.reason.as_str(), r.revoke), ("o", "r", "fix the cron", false));
        for body in [r#"{"owner":"o","repo":"r","reason":"x","scope":"admin"}"#, r#"{"repo":"r","reason":"x"}"#, r#"{"owner":"o","reason":"x"}"#] {
            assert!(serde_json::from_str::<WorkflowGrantRequest>(body).is_err(), "{body}");
        }
    }

    async fn ask(body: &str, with_token: bool) -> (StatusCode, serde_json::Value) {
        let state = crate::server::tests::test_state();
        let token = crate::server::tests::token_for(&state, "aria");
        let app = crate::server::build_router(state);
        let mut req = Request::builder().uri("/api/v1/github/workflow-grant").method("POST").header("X-AuthKey", "test-secret-key").header("Content-Type", "application/json");
        if with_token {
            req = req.header("X-Agent-Token", token);
        }
        let resp = app.oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    #[tokio::test]
    async fn an_agent_with_a_reason_gets_ten_minutes_for_that_repository_only() {
        let (status, answer) = ask(r#"{"owner":"octo","repo":"wf-grant-ok","reason":"change the nightly cron"}"#, true).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert!(answer["message"].as_str().unwrap().contains("10 minutes"), "{answer}");
        assert!(workflow_grants::active("aria", "octo", "wf-grant-ok"));
        assert!(!workflow_grants::active("aria", "octo", "another"));
        assert!(!workflow_grants::active("tansy", "octo", "wf-grant-ok"));
        let (status, _) = ask(r#"{"owner":"octo","repo":"wf-grant-ok","revoke":true}"#, true).await;
        assert_eq!(status, StatusCode::OK);
        assert!(!workflow_grants::active("aria", "octo", "wf-grant-ok"));
    }

    #[tokio::test]
    async fn no_reason_no_agent_token_or_no_repository_grants_nothing() {
        let (status, _) = ask(r#"{"owner":"octo","repo":"wf-grant-none","reason":""}"#, true).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = ask(r#"{"owner":"octo","repo":"wf-grant-none","reason":"change the nightly cron"}"#, false).await;
        assert!(status.is_client_error(), "{status}");
        let (status, _) = ask(r#"{"owner":"--x","repo":"r","reason":"change the nightly cron"}"#, true).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(!workflow_grants::active("aria", "octo", "wf-grant-none"));
    }
}

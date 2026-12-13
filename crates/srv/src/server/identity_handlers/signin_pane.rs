// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `auth.openpane`: sign-in test mode opens a harness's sign-in page in an AgentMux browser pane the agent owns.
//!
//! The setting `browser:signintestmode` (off by default) is read here, not trusted from the window: with it off the
//! command refuses, and the window opens the page as it always did. With it on, the pane is the one `Browser open`
//! makes for that agent (its own profile, placement and owner), so the agent can drive it with the `Browser` tools and
//! sign in without a person. Only an https page opens. The sign-in autonomy spec's section on test mode has the
//! reasoning.

use agentmux_common::api_types::{UiAutomationAuth, UiBrowserOpenRequest};
use axum::extract::State;
use axum::response::IntoResponse;
use axum::Json;

use super::{OpenSignInPaneReq, OpenSignInPaneResp};
use crate::server::AppState;

/// The setting that turns sign-in test mode on.
pub(crate) const SETTING_SIGNIN_TEST_MODE: &str = "browser:signintestmode";

/// Whether sign-in test mode is on.
pub(crate) fn test_mode_on(state: &AppState) -> bool {
    state.config_watcher.get_settings().extra.get(SETTING_SIGNIN_TEST_MODE).and_then(serde_json::Value::as_bool).unwrap_or(false)
}

/// Why `req` may not open a pane, or `None` when it may (the setting is on, an agent is named, the page is https).
fn refusal(on: bool, req: &OpenSignInPaneReq) -> Option<&'static str> {
    if !on {
        return Some("sign-in test mode is off");
    }
    if req.agent_id.trim().is_empty() {
        return Some("no agent to own the sign-in pane");
    }
    if !req.url.trim().starts_with("https://") {
        return Some("only an https:// sign-in page opens in the AgentMux browser");
    }
    None
}

/// Open the sign-in page for the agent in a browser pane it owns.
pub(crate) async fn open(state: &AppState, req: OpenSignInPaneReq) -> Result<OpenSignInPaneResp, String> {
    if let Some(why) = refusal(test_mode_on(state), &req) {
        return Err(why.to_string());
    }
    let agent = req.agent_id.trim().to_string();
    // A key is minted for a name the first time it signs, so only a running agent's name gets one.
    if !matches!(crate::backend::reactive::handler::get_global_handler().lookup_by_name(&agent), crate::backend::reactive::handler::LookupOutcome::One(_)) {
        return Err(format!("no running agent named {agent} to own the sign-in pane"));
    }
    // The request `Browser open` takes, signed with the agent's own identity key as the agent's tool call is.
    let key = state.mstore.agent_jekt_key_ensure(&agent).map_err(|e| format!("the agent's identity key: {e:?}"))?;
    let ts_secs = agentmux_common::time::now_secs();
    let sig = agentmux_common::jekt_sign::sign_jekt(&key, "ui-automation-identity", &agent, "__srv__", ts_secs, "");
    let open = UiBrowserOpenRequest {
        auth: UiAutomationAuth { agent_id: agent.clone(), ts_secs, sig },
        url: req.url.trim().to_string(),
        split: None,
        title: Some("Sign in".to_string()),
        allowed_origins: None,
        profile: None,
        floating: None,
        visible: None,
        place: Default::default(),
    };
    let answer = crate::server::ui_handlers::handle_ui_browser_open(State(state.clone()), None, None, Json(open)).await.into_response();
    let status = answer.status();
    let bytes = axum::body::to_bytes(answer.into_body(), 1 << 20).await.map_err(|e| format!("the pane's answer: {e}"))?;
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    if !status.is_success() {
        let said = body.get("error").and_then(|v| v.as_str()).unwrap_or("the browser pane did not open");
        return Err(said.to_string());
    }
    let pane = body.pointer("/data/pane").and_then(|v| v.as_str()).map(str::to_string);
    tracing::info!(agent_id = %agent, pane = ?pane, "[signin-test-mode] opened the sign-in page in the agent's browser pane");
    Ok(OpenSignInPaneResp { pane })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(agent: &str, url: &str) -> OpenSignInPaneReq {
        OpenSignInPaneReq { agent_id: agent.to_string(), url: url.to_string() }
    }

    #[test]
    fn it_refuses_while_the_setting_is_off() {
        assert_eq!(refusal(false, &req("korp", "https://example.com/login")), Some("sign-in test mode is off"));
    }

    #[test]
    fn it_needs_an_agent_and_an_https_page() {
        assert_eq!(refusal(true, &req("  ", "https://example.com/")), Some("no agent to own the sign-in pane"));
        for url in ["http://example.com/", "file:///etc/passwd", "javascript:alert(1)", "", "example.com"] {
            assert!(refusal(true, &req("korp", url)).is_some(), "{url}");
        }
        assert_eq!(refusal(true, &req("korp", "  https://example.com/login  ")), None);
    }
}

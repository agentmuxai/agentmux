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
use crate::backend::obj::MetaMapType;
use crate::server::AppState;

/// The setting that turns sign-in test mode on.
pub(crate) const SETTING_SIGNIN_TEST_MODE: &str = "browser:signintestmode";

/// The setting that lists the agents allowed to drive a sign-in test pane without asking the person (empty by default).
pub(crate) const SETTING_SIGNIN_TEST_DRIVERS: &str = "browser:signintestdrivers";

/// The pane meta that says test mode opened it. srv's alone (`browser_owner::srv_only_keys`): a client that could write
/// it could make any pane skip the person's ask.
pub(crate) const SIGNIN_TEST_META_KEY: &str = "browser:signintest";

/// Whether sign-in test mode is on.
pub(crate) fn test_mode_on(state: &AppState) -> bool {
    state.config_watcher.get_settings().extra.get(SETTING_SIGNIN_TEST_MODE).and_then(serde_json::Value::as_bool).unwrap_or(false)
}

/// The agents the person listed as allowed to drive test-mode sign-in panes.
fn listed_drivers(state: &AppState) -> Vec<String> {
    let settings = state.config_watcher.get_settings();
    let list = settings.extra.get(SETTING_SIGNIN_TEST_DRIVERS).and_then(serde_json::Value::as_array);
    list.map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

/// Whether `agent` may take this pane without the person's say: test mode is on, the pane was opened by it and shows
/// its owner's own profile (never the person's Personal sign-ins), and the person listed the agent.
fn may_drive_without_ask(on: bool, drivers: &[String], meta: &MetaMapType, agent: &str) -> bool {
    let agent = agent.trim();
    on && !agent.is_empty()
        && meta.get(SIGNIN_TEST_META_KEY).and_then(serde_json::Value::as_bool) == Some(true)
        && crate::server::browser_identity::browsing_as(meta) != "personal"
        && drivers.iter().any(|d| d.trim().eq_ignore_ascii_case(agent))
}

/// [`may_drive_without_ask`] with the settings as they are now. `Browser take_control` on a test-mode sign-in pane skips
/// the ask for a listed agent, and for those panes only.
pub(crate) fn may_take_without_ask(state: &AppState, meta: &MetaMapType, agent: &str) -> bool {
    may_drive_without_ask(test_mode_on(state), &listed_drivers(state), meta, agent)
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
    if let Some(pane) = &pane {
        // Which panes test mode opened, for the listed drivers; without it a take_control asks the person as usual.
        let mut meta = MetaMapType::new();
        meta.insert(SIGNIN_TEST_META_KEY.to_string(), serde_json::json!(true));
        if let Err(e) = crate::server::http_shell::broadcast_meta_update(state, pane, &meta) {
            tracing::warn!(pane = %pane, error = %e, "[signin-test-mode] couldn't mark the pane");
        }
    }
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

    /// A pane test mode opened: marked, and browsing as the agent's own profile.
    fn test_pane() -> MetaMapType {
        let mut m = MetaMapType::new();
        m.insert(SIGNIN_TEST_META_KEY.to_string(), serde_json::json!(true));
        m.insert(crate::server::browser_identity::IDENTITY_META_KEY.to_string(), serde_json::json!("profile:agent-test"));
        m
    }

    fn listed(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn a_listed_agent_takes_a_test_pane_without_asking() {
        assert!(may_drive_without_ask(true, &listed(&["qtest"]), &test_pane(), "qtest"));
        assert!(may_drive_without_ask(true, &listed(&[" QTest "]), &test_pane(), "qtest"), "case and spaces do not matter");
    }

    #[test]
    fn an_unlisted_agent_or_an_empty_list_still_asks() {
        assert!(!may_drive_without_ask(true, &[], &test_pane(), "qtest"), "the list is empty by default");
        assert!(!may_drive_without_ask(true, &listed(&["qtest"]), &test_pane(), "korp"));
        assert!(!may_drive_without_ask(true, &listed(&["qtest"]), &test_pane(), "  "));
    }

    #[test]
    fn only_a_pane_test_mode_opened_skips_the_ask_and_only_while_it_is_on() {
        let drivers = listed(&["qtest"]);
        let mut ordinary = test_pane();
        ordinary.remove(SIGNIN_TEST_META_KEY);
        assert!(!may_drive_without_ask(true, &drivers, &ordinary, "qtest"), "an ordinary pane asks");
        let mut not_true = test_pane();
        not_true.insert(SIGNIN_TEST_META_KEY.to_string(), serde_json::json!("true"));
        assert!(!may_drive_without_ask(true, &drivers, &not_true, "qtest"));
        assert!(!may_drive_without_ask(false, &drivers, &test_pane(), "qtest"), "test mode off: back to asking");
    }

    #[test]
    fn a_pane_showing_the_persons_own_sign_ins_always_asks() {
        let mut personal = test_pane();
        personal.remove(crate::server::browser_identity::IDENTITY_META_KEY);
        assert_eq!(crate::server::browser_identity::browsing_as(&personal), "personal");
        assert!(!may_drive_without_ask(true, &listed(&["qtest"]), &personal, "qtest"));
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

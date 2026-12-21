// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! `POST /api/v1/ui/browser/close`: backs Browser's `close`. An agent closes a browser tab it drives, when
//! its job is done. The tab goes through the same check every other agent browser call does
//! (`target_block_id`: it must still be the agent's, not taken over, paused or another agent's), then the
//! shared close path, where the user has a few seconds to keep it. Only that tab closes: the pane's other
//! tabs, the person's or another agent's, stay, and the pane goes with it only when it was the last tab.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;

use crate::server::ui_handlers::{err_response, target_block_id};
use crate::server::AppState;

pub(crate) async fn handle_ui_browser_close(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<agentmux_common::api_types::UiBrowserCloseRequest>,
) -> impl IntoResponse {
    // Without a pane, the check would resolve to the caller's own, and closing that ends the caller.
    let Some(pane) = req.pane.as_deref().map(str::trim).filter(|p| !p.is_empty()) else {
        return err_response(StatusCode::BAD_REQUEST, "Browser close needs pane: the id Browser open gave you".to_string());
    };
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, Some(pane)) {
        Ok(b) => b,
        Err((StatusCode::FORBIDDEN, e)) => {
            return err_response(StatusCode::FORBIDDEN, format!("{e}. Browser close closes only tabs you opened with Browser open; for this one, ask the user to close it"));
        }
        Err((code, e)) => return err_response(code, e),
    };
    // Closing the profile's last signed-in pane for a site ends that session: say so first, unless the agent insists.
    let mut at_stake = crate::server::browser_signed_in::only_session_sites(&block_id);
    if !at_stake.is_empty() && another_tab_shares_incognito_jar(&state, &block_id).await {
        at_stake.clear();
    }
    if !at_stake.is_empty() && req.force != Some(true) {
        return err_response(StatusCode::CONFLICT, crate::server::browser_signed_in::warning(&at_stake));
    }
    let reason = "the agent is done with its browser tab";
    let (code, body) = crate::server::app_api::pane::close_pane_as(&state, &req.auth.agent_id, &block_id, Some(reason), "Browser close").await;
    (code, Json(body)).into_response()
}

/// Whether another open tab browses in the same Incognito jar as `block_id` (a popup shares its opener's), so closing
/// this one leaves the jar and its session alive.
async fn another_tab_shares_incognito_jar(state: &AppState, block_id: &str) -> bool {
    use crate::server::browser_identity::{is_incognito, IDENTITY_META_KEY};
    let identity_of = |b: &crate::backend::obj::Block| b.meta.get(IDENTITY_META_KEY).and_then(|v| v.as_str()).filter(|i| is_incognito(i)).map(str::to_string);
    let Some(mine) = state.mstore.get::<crate::backend::obj::Block>(block_id).ok().flatten().and_then(|b| identity_of(&b)) else { return false };
    let open = state.srv_state.lock().await;
    let all = state.mstore.get_all::<crate::backend::obj::Block>().unwrap_or_default();
    all.iter().any(|b| b.oid != block_id && open.blocks.contains_key(&b.oid) && identity_of(b).as_deref() == Some(mine.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::tests::test_state;
    use agentmux_common::api_types::{UiAutomationAuth, UiBrowserCloseRequest};
    use agentmux_common::ipc::{Command, Event};

    async fn apply(state: &AppState, cmd: Command) -> Vec<Event> {
        let evs = crate::server::service::dispatch_to_reducer(state, cmd).await;
        for ev in &evs {
            crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore).unwrap();
        }
        evs
    }

    /// Two blocks in one new tab: `(tab, first, second)`.
    async fn two_blocks(state: &AppState) -> (String, String, String) {
        let ws = apply(state, Command::CreateWorkspace { name: "w".into() }).await;
        let ws = ws.iter().find_map(|e| if let Event::WorkspaceCreated { workspace_id, .. } = e { Some(workspace_id.clone()) } else { None }).unwrap();
        let tab = apply(state, Command::CreateTab { workspace_id: ws, name: "t".into() }).await;
        let tab = tab.iter().find_map(|e| if let Event::TabCreated { tab_id, .. } = e { Some(tab_id.clone()) } else { None }).unwrap();
        let mut ids = Vec::new();
        for _ in 0..2 {
            let evs = apply(state, Command::CreateBlock { tab_id: tab.clone(), meta: serde_json::json!({ "view": "term" }) }).await;
            ids.push(evs.iter().find_map(|e| if let Event::BlockCreated { block_id, .. } = e { Some(block_id.clone()) } else { None }).unwrap());
        }
        (tab, ids.remove(0), ids.remove(0))
    }

    fn auth(state: &AppState, agent_id: &str) -> UiAutomationAuth {
        let key = state.mstore.agent_jekt_key_ensure(agent_id).unwrap();
        let ts_secs = agentmux_common::time::now_secs();
        let sig = agentmux_common::jekt_sign::sign_jekt(&key, "ui-automation-identity", agent_id, "__srv__", ts_secs, "");
        UiAutomationAuth { agent_id: agent_id.to_string(), ts_secs, sig }
    }

    async fn status_of(state: &AppState, req: UiBrowserCloseRequest) -> StatusCode {
        handle_ui_browser_close(State(state.clone()), None, Json(req)).await.into_response().status()
    }

    #[tokio::test]
    async fn close_needs_a_pane_and_only_closes_a_browser_pane_the_agent_drives() {
        let state = test_state();
        let (tab, own, other) = two_blocks(&state).await;
        let agent = format!("close-browser-{}", uuid::Uuid::new_v4());
        state.reactive_handler.register_agent(&agent, &own, Some(&tab)).unwrap();
        let ask = |pane: Option<&str>| UiBrowserCloseRequest { auth: auth(&state, &agent), pane: pane.map(str::to_string), force: None };

        assert_eq!(status_of(&state, ask(None)).await, StatusCode::BAD_REQUEST, "no pane would mean the caller's own");
        assert_eq!(status_of(&state, ask(Some("  "))).await, StatusCode::BAD_REQUEST);
        // The agent's own pane, and a pane that is no browser pane it opened, are refused, not scheduled.
        for pane in [own.as_str(), other.as_str(), "no-such-pane"] {
            let code = status_of(&state, ask(Some(pane))).await;
            assert!(code == StatusCode::FORBIDDEN || code == StatusCode::NOT_FOUND, "{pane}: {code}");
        }
        let s = state.srv_state.lock().await;
        assert!(s.blocks.contains_key(&own) && s.blocks.contains_key(&other), "nothing was closed");
    }

    /// A browser block in `tab`, opened by `owner` (recorded as Browser open does).
    async fn browser_block(state: &AppState, tab: &str, owner: &str) -> String {
        let meta = serde_json::json!({ "view": "browser", crate::server::browser_owner::OWNER_META_KEY: owner });
        let evs = apply(state, Command::CreateBlock { tab_id: tab.to_string(), meta }).await;
        let id = evs.iter().find_map(|e| if let Event::BlockCreated { block_id, .. } = e { Some(block_id.clone()) } else { None }).unwrap();
        crate::server::browser_owner::record(&id, owner);
        id
    }

    /// One pane holding `stack` as tabs, the first showing.
    async fn stack_in_one_pane(state: &AppState, tab: &str, stack: &[&str]) {
        let tree = agentmux_common::LayoutNode {
            id: "leaf".into(),
            data: Some(agentmux_common::LayoutNodeData {
                block_id: stack[0].to_string(),
                block_stack: stack.iter().map(|b| b.to_string()).collect(),
                active_block_id: stack[0].to_string(),
                ..Default::default()
            }),
            ..Default::default()
        };
        apply(state, Command::LayoutSetTree { tab_id: tab.to_string(), new_tree: Some(tree), correlation_id: String::new(), slices: None }).await;
    }

    async fn close_and_settle(state: &AppState, agent: &str, pane: &str) -> serde_json::Value {
        let resp = handle_ui_browser_close(State(state.clone()), None, Json(UiBrowserCloseRequest { auth: auth(state, agent), pane: Some(pane.to_string()), force: None }))
            .await
            .into_response();
        assert_eq!(resp.status(), StatusCode::ACCEPTED);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let id = body["request_id"].as_str().unwrap().to_string();
        crate::sagas::pending_shutdown::expire_now(&id);
        crate::sagas::pending_shutdown::settled(&id).await;
        body
    }

    #[tokio::test]
    async fn an_agents_tab_closes_alone_when_the_pane_holds_a_tab_that_is_not_its_own() {
        let state = test_state();
        let (tab, caller, persons) = two_blocks(&state).await;
        let agent = format!("close-tab-{}", uuid::Uuid::new_v4());
        state.reactive_handler.register_agent(&agent, &caller, Some(&tab)).unwrap();
        let mine = browser_block(&state, &tab, &agent).await;
        stack_in_one_pane(&state, &tab, &[&mine, &persons]).await;

        let body = close_and_settle(&state, &agent, &mine).await;

        assert_eq!(body["tab"], mine.as_str(), "the answer names the tab");
        assert_eq!(body["pane_closes"], false, "the person's tab keeps the pane");
        let s = state.srv_state.lock().await;
        assert!(!s.blocks.contains_key(&mine), "its own tab closed");
        assert!(s.blocks.contains_key(&persons), "the other tab is untouched");
        assert!(s.tabs[&tab].rootnode.is_some(), "the pane stays");
    }

    #[tokio::test]
    async fn the_last_tab_takes_its_pane_with_it() {
        let state = test_state();
        let (tab, caller, _) = two_blocks(&state).await;
        let agent = format!("close-last-{}", uuid::Uuid::new_v4());
        state.reactive_handler.register_agent(&agent, &caller, Some(&tab)).unwrap();
        let mine = browser_block(&state, &tab, &agent).await;
        stack_in_one_pane(&state, &tab, &[&mine]).await;

        let body = close_and_settle(&state, &agent, &mine).await;

        assert_eq!(body["pane_closes"], true);
        let s = state.srv_state.lock().await;
        assert!(!s.blocks.contains_key(&mine));
        assert!(s.tabs[&tab].rootnode.is_none(), "the pane went with its last tab");
    }

    #[tokio::test]
    async fn a_tab_another_agent_opened_is_refused_and_stays() {
        let state = test_state();
        let (tab, caller, _) = two_blocks(&state).await;
        let agent = format!("close-mine-{}", uuid::Uuid::new_v4());
        state.reactive_handler.register_agent(&agent, &caller, Some(&tab)).unwrap();
        let mine = browser_block(&state, &tab, &agent).await;
        let theirs = browser_block(&state, &tab, "somebody-else").await;
        stack_in_one_pane(&state, &tab, &[&mine, &theirs]).await;

        let resp = handle_ui_browser_close(State(state.clone()), None, Json(UiBrowserCloseRequest { auth: auth(&state, &agent), pane: Some(theirs.clone()), force: None }))
            .await
            .into_response();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("not a browser pane you own"));
        assert!(state.srv_state.lock().await.blocks.contains_key(&theirs));
    }

    async fn close_status(state: &AppState, agent: &str, pane: &str, force: Option<bool>) -> (StatusCode, String) {
        let resp = handle_ui_browser_close(State(state.clone()), None, Json(UiBrowserCloseRequest { auth: auth(state, agent), pane: Some(pane.to_string()), force }))
            .await
            .into_response();
        let code = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        (code, String::from_utf8_lossy(&bytes).to_string())
    }

    #[tokio::test]
    async fn the_only_signed_in_pane_of_a_profile_is_not_closed_without_force() {
        let state = test_state();
        let (tab, caller, _) = two_blocks(&state).await;
        let agent = format!("close-signed-{}", uuid::Uuid::new_v4());
        state.reactive_handler.register_agent(&agent, &caller, Some(&tab)).unwrap();
        let first = browser_block(&state, &tab, &agent).await;
        let second = browser_block(&state, &tab, &agent).await;
        let (jar, site) = (format!("profile:{agent}"), "https://site.example");
        crate::server::browser_signed_in::record(&first, &jar, site);

        // Alone, it warns and nothing closes; `force: false` is no force.
        for force in [None, Some(false)] {
            let (code, text) = close_status(&state, &agent, &first, force).await;
            assert_eq!(code, StatusCode::CONFLICT, "{text}");
            assert!(text.contains("only signed-in session for https://site.example") && text.contains("force: true"), "{text}");
        }
        assert!(state.srv_state.lock().await.blocks.contains_key(&first), "nothing closed");
        // A pane that signed in nowhere closes as ever.
        assert_ne!(close_status(&state, &agent, &second, None).await.0, StatusCode::CONFLICT);

        // With another signed-in pane of the profile for the same site, the session stays: no warning.
        crate::server::browser_signed_in::record(&second, &jar, site);
        assert_ne!(close_status(&state, &agent, &first, None).await.0, StatusCode::CONFLICT);
        crate::server::browser_signed_in::forget(&second);

        // And with force it goes to the close path (which asks the pane's user), warning or not.
        let (code, text) = close_status(&state, &agent, &first, Some(true)).await;
        assert_eq!(code, StatusCode::ACCEPTED, "{text}");
        crate::server::browser_signed_in::forget(&first);
    }

    #[tokio::test]
    async fn a_tab_of_an_incognito_jar_is_covered_by_another_open_tab_of_the_same_jar() {
        let state = test_state();
        let (tab, caller, _) = two_blocks(&state).await;
        let agent = format!("close-incog-{}", uuid::Uuid::new_v4());
        state.reactive_handler.register_agent(&agent, &caller, Some(&tab)).unwrap();
        let identity = format!("incognito:{}", uuid::Uuid::new_v4());
        let mut panes = Vec::new();
        for _ in 0..2 {
            let meta = serde_json::json!({ "view": "browser", crate::server::browser_owner::OWNER_META_KEY: agent, crate::server::browser_identity::IDENTITY_META_KEY: identity });
            let evs = apply(&state, Command::CreateBlock { tab_id: tab.clone(), meta }).await;
            let id = evs.iter().find_map(|e| if let Event::BlockCreated { block_id, .. } = e { Some(block_id.clone()) } else { None }).unwrap();
            crate::server::browser_owner::record(&id, &agent);
            panes.push(id);
        }
        let jar = crate::server::browser_signed_in::jar_of("personal", Some(&identity));
        crate::server::browser_signed_in::record(&panes[0], &jar, "https://site.example");
        // The popup (not signed in by Browser signin) shares the jar: closing the signed-in tab keeps the session.
        assert_ne!(close_status(&state, &agent, &panes[0], None).await.0, StatusCode::CONFLICT);
        // Once the other tab is gone, the first is the jar's only tab.
        state.srv_state.lock().await.blocks.remove(&panes[1]);
        assert_eq!(close_status(&state, &agent, &panes[0], None).await.0, StatusCode::CONFLICT);
        crate::server::browser_signed_in::forget(&panes[0]);
    }
}

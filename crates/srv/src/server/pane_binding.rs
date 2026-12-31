// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A pane belongs to one agent. The window registers and unregisters panes
//! over HTTP with no token, so these checks hang on the pane, not on who asks:
//! a registration must name the agent the pane belongs to, and a request that
//! does carry an agent's token acts on that agent's own panes only.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;

use super::actor;
use super::caller::Caller;
use super::AppState;

fn forbidden(error: &str) -> Response {
    (StatusCode::FORBIDDEN, Json(serde_json::json!({ "success": false, "error": error }))).into_response()
}

const WINDOW_ONLY: &str = "FORBIDDEN: the window does this over its own socket; an agent does it for its own panes, with its token (AGENTMUX_AGENT_TOKEN)";

const NOT_YOUR_PANE: &str = "FORBIDDEN: an agent acts on its own panes only";

/// `POST /agentmux/reactive/unregister`: an agent, for its own pane. The window unregisters over its socket.
pub(super) async fn handle_unregister(
    State(state): State<AppState>,
    caller: Option<axum::Extension<Caller>>,
    Json(req): Json<super::reactive::UnregisterRequest>,
) -> Response {
    if caller.as_deref().and_then(Caller::uid).is_none() {
        return forbidden(WINDOW_ONLY);
    }
    if let Some(refusal) = unregister_refusal(&state, caller.as_deref(), &req.block_id, &req.agent_id).await {
        return refusal;
    }
    super::reactive::unregister_pane(&state, req).await
}

/// `POST /api/v1/agent/takeover`: an agent, for its own pane. The window takes an agent over through its socket.
pub(super) async fn handle_takeover(
    State(state): State<AppState>,
    caller: Option<axum::Extension<Caller>>,
    Json(req): Json<super::agent_takeover::TakeoverRequest>,
) -> Response {
    if caller.as_deref().and_then(Caller::uid).is_none() {
        return forbidden(WINDOW_ONLY);
    }
    super::agent_takeover::take_over(&state, caller.as_deref(), req).await
}

/// Why a `register` request is refused, if it is: `pane_uid` is the agent the pane belongs to (`None`
/// for a pane with no agent, which the window may register under a name that is no agent's and no
/// agent's token may), `sent` the name as sent and `routed` after sanitising. A pane for an agent another live pane of this
/// AgentMux already holds is refused too.
pub(super) async fn register_refusal(
    state: &AppState,
    caller: Option<&Caller>,
    block_id: &str,
    pane_uid: Option<&str>,
    sent: &str,
    routed: &str,
) -> Option<Response> {
    let Some(uid) = pane_uid else {
        if caller.and_then(Caller::uid).is_some() {
            return Some(forbidden(NOT_YOUR_PANE));
        }
        let (mstore, sent, routed) = (state.mstore.clone(), sent.to_string(), routed.to_string());
        let taken = tokio::task::spawn_blocking(move || mstore.name_is_an_agents(&sent) || mstore.name_is_an_agents(&routed)).await.unwrap_or(true);
        return taken.then(|| forbidden("FORBIDDEN: an agent's name registers only that agent's own pane"));
    };
    let (mstore, uid_owned, sent, routed) = (state.mstore.clone(), uid.to_string(), sent.to_string(), routed.to_string());
    let own = tokio::task::spawn_blocking(move || {
        actor::names_the_caller(&mstore, &uid_owned, &sent) || actor::names_the_caller(&mstore, &uid_owned, &routed)
    })
    .await
    .unwrap_or(true);
    if !own {
        return Some(forbidden("FORBIDDEN: this pane belongs to another agent than the name sent"));
    }
    if let Some(refusal) = actor::own_agent_only(caller, Some(uid)).err() {
        return Some(forbidden(&refusal));
    }
    let store = crate::backend::agent_admission::lease_store_for(state.mstore.shared_agent_registry());
    let (mstore, uid_owned, own_block) = (state.mstore.clone(), uid.to_string(), block_id.to_string());
    let (leased, had_by) = tokio::task::spawn_blocking(move || {
        let leased = store.and_then(|s| s.live_holder_block(&uid_owned).ok().flatten());
        // Before anything of the agent runs or is registered, after a restart, only what the pane itself says tells.
        let had_by = leased.is_none().then(|| crate::backend::blockcontroller::one_live_pane::had_by(&mstore, &own_block)).flatten();
        (leased, had_by)
    })
    .await
    .unwrap_or_default();
    let holder = match had_by {
        Some(holder) => {
            super::agent_move_here::address_at(state, uid, &holder).await;
            holder
        }
        None => live_holder_elsewhere(&state.reactive_handler, leased, uid, block_id, |b| crate::backend::blockcontroller::get_controller(b).is_some())?,
    };
    tracing::warn!(uid, block_id, holder_block = %holder, "reactive register refused: the agent is already open in another pane of this AgentMux");
    let error = crate::backend::blockcontroller::persistent::held_elsewhere_error(&holder, false);
    Some((StatusCode::CONFLICT, Json(serde_json::json!({ "success": false, "error": error }))).into_response())
}

/// The pane that holds `uid` right now, when it is not `block_id` and still runs. Registering a second
/// pane for the agent would move the agent's name, UID and relay entry to a pane that is refused its
/// turns (identity eviction treats the newcomer as a respawn), and every message to the agent would
/// then be refused at the pane it was routed to. The pane that holds the agent's lease is the holder;
/// the registry's own entry stands in until one has claimed it.
fn live_holder_elsewhere(
    registry: &crate::backend::reactive::handler::ReactiveHandler,
    leased: Option<String>,
    uid: &str,
    block_id: &str,
    is_live: impl Fn(&str) -> bool,
) -> Option<String> {
    let holder = match leased {
        Some(block) => block,
        None => registry.get_agent(uid)?.block_id,
    };
    (holder != block_id && is_live(&holder)).then_some(holder)
}

/// Why an `unregister` request is refused, if it is: a caller with a token may unregister its own panes only.
/// The panes a name stands for are the ones the registry itself would tear down for it (`unregister_agent`).
pub(super) async fn unregister_refusal(state: &AppState, caller: Option<&Caller>, block_id: &str, agent: &str) -> Option<Response> {
    let me = caller?.uid()?;
    let blocks: Vec<String> = if block_id.trim().is_empty() {
        state.reactive_handler.blocks_named(agent)
    } else {
        vec![block_id.trim().to_string()]
    };
    let mstore = state.mstore.clone();
    let owners = tokio::task::spawn_blocking(move || {
        blocks.iter().map(|block| crate::backend::agent_resolve::uid_for_block(&mstore, block)).collect::<Vec<_>>()
    })
    .await;
    let own = owners.is_ok_and(|owners| owners.iter().all(|owner| owner.as_deref() == Some(me)));
    (!own).then(|| forbidden(NOT_YOUR_PANE))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Method, Request, StatusCode};
    use serde_json::{json, Value};
    use tower::ServiceExt;

    use crate::backend::storage::agents::test_agent_def;
    use crate::server::routes::build_router;
    use crate::server::tests::test_state;
    use crate::server::AppState;

    /// Panes "pb-block-a" and "pb-block-b" belong to the agents "pb-alpha" and "pb-beta"; alpha's token.
    fn world() -> (AppState, String) {
        let state = test_state();
        for (uid, slug, block) in [("uid-pb-alpha", "pb-alpha", "pb-block-a"), ("uid-pb-beta", "pb-beta", "pb-block-b")] {
            let mut def = test_agent_def(uid, slug, "claude", "agent", 1, "");
            def.slug = slug.to_string();
            state.mstore.agent_def_insert(&mut def).unwrap();
            let mut pane = crate::backend::obj::Block { oid: block.to_string(), ..Default::default() };
            pane.meta.insert("agentId".to_string(), json!(uid));
            state.mstore.insert(&mut pane).unwrap();
        }
        state.mstore.attach_token_index().unwrap();
        let token = state.mstore.agent_token_ensure("uid-pb-alpha").unwrap();
        (state, token)
    }

    async fn post(state: &AppState, token: Option<&str>, uri: &str, body: Value) -> (StatusCode, Value) {
        let mut req = Request::builder().method(Method::POST).uri(uri).header("X-AuthKey", "test-secret-key").header("Content-Type", "application/json");
        if let Some(t) = token {
            req = req.header("X-Agent-Token", t);
        }
        let resp = build_router(state.clone()).oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    #[tokio::test]
    async fn a_pane_registers_only_as_its_own_agent() {
        let (state, token) = world();
        let register = "/agentmux/reactive/register";
        let (status, v) = post(&state, None, register, json!({ "agent_id": "pb-beta", "block_id": "pb-block-a" })).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "another agent's name on this pane: {v}");
        let (status, v) = post(&state, Some(&token), register, json!({ "agent_id": "pb-beta", "block_id": "pb-block-b" })).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "an agent registers its own pane only: {v}");
        let (status, v) = post(&state, None, register, json!({ "agent_id": "pb-alpha", "block_id": "pb-block-a" })).await;
        assert_ne!(status, StatusCode::FORBIDDEN, "the window registers a pane as its agent: {v}");
        let (status, v) = post(&state, Some(&token), register, json!({ "agent_id": "pb-alpha", "block_id": "pb-block-a" })).await;
        assert_ne!(status, StatusCode::FORBIDDEN, "an agent registers its own pane: {v}");
        let _ = state.reactive_handler.unregister_block("pb-block-a");
    }

    #[tokio::test]
    async fn a_view_of_another_computers_agent_is_not_registered_as_an_agent_here() {
        let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _data = crate::data_env_tests::DataEnv::new();
        let (state, _token) = world();
        let mut view = crate::backend::obj::Block { oid: "pb-block-view".to_string(), ..Default::default() };
        view.meta.insert("view".to_string(), json!("agent"));
        view.meta.insert("remote:computer".to_string(), json!("c1"));
        view.meta.insert("remote:agent".to_string(), json!("pb-viewed"));
        state.mstore.insert(&mut view).unwrap();

        // What the window sends when the pane mounts, as for any agent pane.
        let (status, v) = post(&state, None, "/agentmux/reactive/register", json!({ "agent_id": "pb-viewed", "block_id": "pb-block-view" })).await;
        assert_eq!(status, StatusCode::OK, "{v}");
        assert!(state.reactive_handler.get_agent_by_block("pb-block-view").is_none(), "nothing to announce or send to");
        assert!(state.reactive_handler.get_agent("pb-viewed").is_none());
    }

    #[tokio::test]
    async fn an_agents_token_neither_registers_nor_unregisters_a_pane_with_no_agent() {
        let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _data = crate::data_env_tests::DataEnv::new();
        let (state, token) = world();
        let mut plain = crate::backend::obj::Block { oid: "pb-block-plain".to_string(), ..Default::default() };
        state.mstore.insert(&mut plain).unwrap();
        let (register, unregister) = ("/agentmux/reactive/register", "/agentmux/reactive/unregister");

        for name in ["pb-beta", "pb-alpha", "pb-plain-shell"] {
            let (status, v) = post(&state, Some(&token), register, json!({ "agent_id": name, "block_id": "pb-block-plain" })).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{name}: {v}");
        }
        assert!(state.reactive_handler.get_agent_by_block("pb-block-plain").is_none(), "nothing was registered");

        // The window, which sends no token, registers what runs in a plain terminal.
        let (status, v) = post(&state, None, register, json!({ "agent_id": "pb-plain-shell", "block_id": "pb-block-plain" })).await;
        assert_eq!(status, StatusCode::OK, "{v}");

        for body in [json!({ "agent_id": "", "block_id": "pb-block-plain" }), json!({ "agent_id": "pb-plain-shell" })] {
            let (status, v) = post(&state, Some(&token), unregister, body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
        }
        assert!(state.reactive_handler.get_agent_by_block("pb-block-plain").is_some(), "nothing was torn down");
        let _ = state.reactive_handler.unregister_block("pb-block-plain");
    }

    #[tokio::test]
    async fn a_pane_with_no_agent_does_not_register_under_an_agents_name() {
        let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _data = crate::data_env_tests::DataEnv::new();
        let (state, _token) = world();
        let mut fork = test_agent_def("uid-pb-fork", "pb-loap-3", "claude", "agent", 1, "");
        fork.name = "PB Loap #3".to_string();
        fork.slug = "pb-loap-3".to_string();
        state.mstore.agent_def_insert(&mut fork).unwrap();
        let mut plain = crate::backend::obj::Block { oid: "pb-block-shell".to_string(), ..Default::default() };
        state.mstore.insert(&mut plain).unwrap();
        let register = "/agentmux/reactive/register";

        for name in ["pb-beta", "PB-Beta", "uid-pb-beta", "PB Loap #3", "PB-Loap-3", "pb-loap-3"] {
            let (status, v) = post(&state, None, register, json!({ "agent_id": name, "block_id": "pb-block-shell" })).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{name}: {v}");
        }
        assert!(state.reactive_handler.get_agent_by_block("pb-block-shell").is_none(), "nothing was registered");

        let (status, v) = post(&state, None, register, json!({ "agent_id": "pb-scratch", "block_id": "pb-block-shell" })).await;
        assert_eq!(status, StatusCode::OK, "a name that is no agent's: {v}");
        let _ = state.reactive_handler.unregister_block("pb-block-shell");
    }

    #[test]
    fn a_second_pane_does_not_displace_the_live_pane_that_holds_the_agent() {
        let registry = crate::backend::reactive::handler::ReactiveHandler::new();
        registry.register_agent_full("Masty", "holder-block", None, 1, Some("masty"), Some("uid-masty"), "test").unwrap();
        let holder = |block: &str, live: bool| super::live_holder_elsewhere(&registry, None, "uid-masty", block, |_| live);
        assert_eq!(holder("second-block", true).as_deref(), Some("holder-block"), "the second pane is refused");
        assert_eq!(holder("holder-block", true), None, "the holder re-registers itself");
        assert_eq!(holder("second-block", false), None, "a holder whose pane is gone is replaced");
        assert_eq!(super::live_holder_elsewhere(&registry, None, "uid-other", "second-block", |_| true), None, "another agent");
    }

    /// An old pane of the agent that registered first, with a controller that was never admitted, must not
    /// shut the pane that holds the lease out of the registry.
    #[test]
    fn the_pane_that_holds_the_lease_registers_over_an_older_pane_that_does_not() {
        let registry = crate::backend::reactive::handler::ReactiveHandler::new();
        registry.register_agent_full("Masty", "stale-block", None, 0, Some("masty"), Some("uid-masty"), "test").unwrap();
        let leased = || Some("holder-block".to_string());
        assert_eq!(super::live_holder_elsewhere(&registry, leased(), "uid-masty", "holder-block", |_| true), None);
        assert_eq!(
            super::live_holder_elsewhere(&registry, leased(), "uid-masty", "stale-block", |_| true).as_deref(),
            Some("holder-block"),
            "the older pane is the one refused"
        );
    }

    #[tokio::test]
    async fn a_token_unregisters_releases_and_takes_over_its_own_agent_only() {
        let (state, token) = world();
        let (status, v) = post(&state, Some(&token), "/agentmux/reactive/unregister", json!({ "agent_id": "", "block_id": "pb-block-b" })).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
        // By name: the pane is registered under a stable name other than its display name.
        state.reactive_handler.register_agent_full("PB Beta Display", "pb-block-b", None, 0, Some("pb-beta"), Some("uid-pb-beta"), "test").unwrap();
        for name in ["pb-beta", "PB Beta Display", "Pb-Beta"] {
            let (status, v) = post(&state, Some(&token), "/agentmux/reactive/unregister", json!({ "agent_id": name })).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "by name {name}: {v}");
        }
        assert!(state.reactive_handler.get_agent_by_block("pb-block-b").is_some(), "nothing was torn down");
        let _ = state.reactive_handler.unregister_block("pb-block-b");
        // A name that is also another agent's UID still means the pane registered under it.
        state.reactive_handler.register_agent_full("uid-pb-alpha", "pb-block-b", None, 0, Some("pb-beta"), Some("uid-pb-beta"), "test").unwrap();
        state.reactive_handler.register_agent_full("pb-alpha", "pb-block-a", None, 0, Some("pb-alpha"), Some("uid-pb-alpha"), "test").unwrap();
        let (status, v) = post(&state, Some(&token), "/agentmux/reactive/unregister", json!({ "agent_id": "uid-pb-alpha" })).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
        assert!(state.reactive_handler.get_agent_by_block("pb-block-b").is_some(), "nothing was torn down");
        let _ = state.reactive_handler.unregister_block("pb-block-b");
        let _ = state.reactive_handler.unregister_block("pb-block-a");
        let (status, v) = post(&state, None, "/agentmux/reactive/unregister", json!({ "agent_id": "", "block_id": "pb-block-b" })).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "the window unregisters over its socket, not here: {v}");
        let (status, v) = post(&state, None, "/api/v1/agent/takeover", json!({ "block_id": "pb-block-b" })).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
        let (status, v) = post(&state, Some(&token), "/agentmux/agent/release", json!({ "uid": "uid-pb-beta" })).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
        let (status, v) = post(&state, Some(&token), "/api/v1/agent/takeover", json!({ "block_id": "pb-block-b" })).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
        let (status, v) = post(&state, Some(&token), "/agentmux/agent/release", json!({ "uid": "uid-pb-alpha", "agent": "pb-beta" })).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "its uid but another agent's relay name: {v}");
        let (status, v) = post(&state, Some(&token), "/agentmux/agent/release", json!({ "uid": "uid-pb-alpha", "agent": "pb-alpha" })).await;
        assert_ne!(status, StatusCode::FORBIDDEN, "an agent's own: {v}");
        let (status, v) = post(&state, None, "/agentmux/agent/release", json!({ "uid": "uid-pb-alpha", "agent": "pb-alpha" })).await;
        assert_ne!(status, StatusCode::FORBIDDEN, "a peer instance asks by uid and name: {v}");
    }
}

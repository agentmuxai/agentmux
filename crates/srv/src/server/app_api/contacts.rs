// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Secure Lobby's commands (`contacts.*`): the person reads the requests of people they have not accepted and decides
//! about each. **Only the person's own window.** An agent reads nothing here, not even how many wait, and accepts nobody:
//! that widens who can reach the person's agents, and what a request says is a stranger's words.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::*;
use crate::backend::storage::contact_lobby::{name_key, Acceptance};
use crate::backend::storage::StoreError;
use crate::server::reactive::lan_continuity::fingerprint;
use crate::server::AppState;

const DAY_SECS: i64 = 24 * 60 * 60;

fn operator(ctx: &RpcContext) -> Result<(), String> {
    ctx.operator_only("only the user reads or answers contact requests")
}

fn view(state: &AppState) -> Result<ContactsView, String> {
    let now = agentmux_common::time::now_secs();
    let failed = |e: StoreError| format!("contacts: could not read the Lobby: {e}");
    let store = &state.identity_store;
    let requests = store.contact_requests(now).map_err(failed)?;
    let contacts = store.contacts(now).map_err(failed)?;
    let blocked = store.contact_blocked().map_err(failed)?;
    let agents = agent_names(state).map_err(failed)?;
    let names: HashSet<String> = agents.iter().chain(contacts.iter().map(|c| &c.name)).map(|n| name_key(n)).collect();
    let mut from: HashMap<String, u32> = HashMap::new();
    for request in &requests {
        *from.entry(request.instance_key.clone()).or_default() += 1;
    }
    Ok(ContactsView {
        requests: requests
            .into_iter()
            .map(|r| ContactRequestInfo {
                id: r.id,
                fingerprint: fingerprint(&r.instance_key),
                from_sender: from.get(&r.instance_key).copied().unwrap_or(1),
                name_in_use: names.contains(&name_key(&r.name)),
                instance_key: r.instance_key,
                name: r.name,
                intro: r.intro,
                invited: r.invitation.is_some(),
                received_at: r.received_at,
            })
            .collect(),
        contacts: contacts
            .into_iter()
            .map(|c| ContactInfo { fingerprint: fingerprint(&c.instance_key), instance_key: c.instance_key, name: c.name, agents: c.scope, ceiling: c.ceiling, expires_at: c.expires_at })
            .collect(),
        blocked: blocked.into_iter().map(|(instance_key, blocked_at)| BlockedContactInfo { fingerprint: fingerprint(&instance_key), instance_key, blocked_at }).collect(),
    })
}

/// The names of the agents here: no contact is saved under one of them.
fn agent_names(state: &AppState) -> Result<Vec<String>, StoreError> {
    Ok(state.mstore.agent_def_list()?.into_iter().map(|a| a.name).collect())
}

fn accept(state: &AppState, chosen: &CommandContactsAcceptData) -> Result<(), String> {
    let now = agentmux_common::time::now_secs();
    let agents = agent_names(state).map_err(|e| format!("contacts: not accepted: {e}"))?;
    let choice = Acceptance {
        request_id: chosen.request_id,
        name: &chosen.name,
        scope: &chosen.agents,
        ceiling: &chosen.ceiling,
        expires_at: chosen.days.map(|days| now + i64::from(days) * DAY_SECS),
        agent_names: &agents,
    };
    match state.identity_store.contact_accept(&choice, now) {
        Ok(Some(contact)) => {
            tracing::info!(fingerprint = %fingerprint(&contact.instance_key), "contacts: the user accepted a request");
            Ok(())
        }
        Ok(None) => Err("contacts: that request is not waiting any more".to_string()),
        Err(e) => Err(format!("contacts: not accepted: {e}")),
    }
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let st = state.clone();
    engine.register_typed(COMMAND_CONTACTS_VIEW, move |_req: CommandContactsViewData, ctx| {
        let state = st.clone();
        async move {
            operator(&ctx)?;
            view(&state)
        }
    });

    let st = state.clone();
    engine.register_typed(COMMAND_CONTACTS_ACCEPT, move |req: CommandContactsAcceptData, ctx| {
        let state = st.clone();
        async move {
            operator(&ctx)?;
            accept(&state, &req)?;
            view(&state)
        }
    });

    let st = state.clone();
    engine.register_typed(COMMAND_CONTACTS_IGNORE, move |req: CommandContactsRequestData, ctx| {
        let state = st.clone();
        async move {
            operator(&ctx)?;
            state.identity_store.contact_ignore(req.request_id).map_err(|e| format!("contacts: not ignored: {e}"))?;
            view(&state)
        }
    });

    let st = state.clone();
    engine.register_typed(COMMAND_CONTACTS_BLOCK, move |req: CommandContactsKeyData, ctx| {
        let state = st.clone();
        async move {
            operator(&ctx)?;
            state.identity_store.contact_block(&req.instance_key, agentmux_common::time::now_secs()).map_err(|e| format!("contacts: not blocked: {e}"))?;
            view(&state)
        }
    });

    let st = state.clone();
    engine.register_typed(COMMAND_CONTACTS_UNBLOCK, move |req: CommandContactsKeyData, ctx| {
        let state = st.clone();
        async move {
            operator(&ctx)?;
            state.identity_store.contact_unblock(&req.instance_key).map_err(|e| format!("contacts: not unblocked: {e}"))?;
            view(&state)
        }
    });

    let st = state.clone();
    engine.register_typed(COMMAND_CONTACTS_REVOKE, move |req: CommandContactsKeyData, ctx| {
        let state = st.clone();
        async move {
            operator(&ctx)?;
            state.identity_store.contact_revoke(&req.instance_key).map_err(|e| format!("contacts: not revoked: {e}"))?;
            view(&state)
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    async fn call(state: &AppState, ctx: Option<RpcContext>, command: &'static str, data: Value) -> (String, Option<Value>) {
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, state);
        if let Some(ctx) = ctx {
            engine.set_rpc_context(ctx);
        }
        engine.handle_message(RpcMessage { command: command.into(), reqid: "r".into(), data: Some(data), ..Default::default() });
        let resp = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv()).await.unwrap().unwrap();
        (resp.error, resp.data)
    }

    fn every_command() -> [(&'static str, Value); 6] {
        [
            (COMMAND_CONTACTS_VIEW, json!({})),
            (COMMAND_CONTACTS_ACCEPT, json!({ "request_id": 1, "name": "Dana", "agents": ["front"], "ceiling": "coord" })),
            (COMMAND_CONTACTS_IGNORE, json!({ "request_id": 1 })),
            (COMMAND_CONTACTS_BLOCK, json!({ "instance_key": "k" })),
            (COMMAND_CONTACTS_UNBLOCK, json!({ "instance_key": "k" })),
            (COMMAND_CONTACTS_REVOKE, json!({ "instance_key": "k" })),
        ]
    }

    #[tokio::test]
    async fn only_the_person_s_window_reads_or_answers_the_lobby() {
        let state = crate::server::tests::test_state();
        state.identity_store.apply_identity_schema_for_tests().unwrap();
        for (command, data) in every_command() {
            let (unproven, answer) = call(&state, None, command, data.clone()).await;
            assert!(unproven.starts_with("FORBIDDEN"), "{command}: {unproven}");
            assert_eq!(answer, None, "{command}");
            let agent = RpcContext { agent_id: "AgentX".into(), ..Default::default() };
            let (err, answer) = call(&state, Some(agent), command, data).await;
            assert!(err.starts_with("FORBIDDEN"), "{command}: {err}");
            assert_eq!(answer, None, "{command}");
        }
    }

    #[tokio::test]
    async fn the_person_s_window_reads_an_empty_lobby_and_is_told_when_a_request_is_gone() {
        let state = crate::server::tests::test_state();
        state.identity_store.apply_identity_schema_for_tests().unwrap();
        let window = || Some(RpcContext::operator_for_tests());
        let (err, answer) = call(&state, window(), COMMAND_CONTACTS_VIEW, json!({})).await;
        assert_eq!(err, "");
        assert_eq!(answer, Some(json!({ "requests": [], "contacts": [], "blocked": [] })));
        let (err, _) = call(&state, window(), COMMAND_CONTACTS_ACCEPT, json!({ "request_id": 7, "name": "Dana", "agents": ["front"], "ceiling": "coord" })).await;
        assert!(err.contains("not waiting any more"), "{err}");
    }
}

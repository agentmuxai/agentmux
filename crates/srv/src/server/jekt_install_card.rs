// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `GET /api/v1/agent/identity/install-card`: this install's Jekt identity card and fingerprint, for the person to pin it in a
//! standalone `jekt` (`jekt peer add`). Backs `Identity` with action `install_card`.

use super::*;
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{JektInstallCardResult, NoArgsReq, COMMAND_JEKT_INSTALL_CARD};

/// This install's card and fingerprint: the same values `Identity install_card` gives an agent.
async fn read(state: &AppState) -> Result<JektInstallCardResult, String> {
    let me = super::lan_pairing::me(state).await?;
    let card = crate::backend::jekt_card::card_of(&me.host, &me.key);
    Ok(JektInstallCardResult { card: card.json, name: card.name, instance: card.instance, key: card.key, fingerprint: card.fingerprint })
}

/// `jekt.install_card`: the operator's window and any registered agent may read it. It is public: a card names this install
/// and its public key. A connection that is neither is refused.
pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_JEKT_INSTALL_CARD, move |_req: Option<NoArgsReq>, ctx| {
        let s = s.clone();
        async move {
            if ctx.agent_id.is_empty() {
                ctx.operator_only("only the AgentMux window or an agent reads this install's Jekt card")?;
            }
            read(&s).await
        }
    });
}

pub(super) async fn handle_agent_identity_install_card(
    State(state): State<AppState>,
    caller: Option<Extension<caller::Caller>>,
    Query(q): Query<AgentIdentityAccountsQuery>,
) -> impl IntoResponse {
    if let Err(e) = actor::require_token(&state, caller.as_deref(), actor::ActorSite::IdentityAccounts, &q.agent_id) {
        return app_api_response::<()>(Err(e));
    }
    match read(&state).await {
        Ok(card) => (StatusCode::OK, Json(card)).into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, Json(json!({ "error": e }))).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::rpc_types::{RpcContext, RpcMessage};

    async fn call(state: &AppState, ctx: RpcContext) -> Result<serde_json::Value, String> {
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, state);
        engine.set_rpc_context(ctx);
        engine.handle_message(RpcMessage { command: COMMAND_JEKT_INSTALL_CARD.to_string(), reqid: "req-1".to_string(), data: Some(serde_json::json!({})), ..Default::default() });
        let resp = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv()).await.unwrap().unwrap();
        if resp.error.is_empty() { Ok(resp.data.unwrap_or_default()) } else { Err(resp.error) }
    }

    #[tokio::test]
    async fn the_window_is_told_when_there_is_no_card_and_a_connection_that_is_neither_it_nor_an_agent_is_refused() {
        let state = crate::server::tests::test_state();
        let no_card = call(&state, RpcContext::operator_for_tests()).await.unwrap_err();
        assert!(no_card.contains("no identity store"), "the window is told why there is no card: {no_card}");
        let refused = call(&state, RpcContext::default()).await.unwrap_err();
        assert!(refused.contains("only the AgentMux window or an agent"), "a connection that is neither the window nor an agent is refused: {refused}");
    }
}

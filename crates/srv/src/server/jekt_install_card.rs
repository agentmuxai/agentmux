// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `GET /api/v1/agent/identity/install-card`: this install's Jekt identity card and fingerprint, for the person to pin it in a
//! standalone `jekt` (`jekt peer add`). Backs `Identity` with action `install_card`.

use super::*;

pub(super) async fn handle_agent_identity_install_card(
    State(state): State<AppState>,
    caller: Option<Extension<caller::Caller>>,
    Query(q): Query<AgentIdentityAccountsQuery>,
) -> impl IntoResponse {
    if let Err(e) = actor::require_token(&state, caller.as_deref(), actor::ActorSite::IdentityAccounts, &q.agent_id) {
        return app_api_response::<()>(Err(e));
    }
    match super::lan_pairing::me(&state).await {
        Ok(me) => {
            let card = crate::backend::jekt_card::card_of(&me.host, &me.key);
            let body = json!({ "card": card.json, "name": card.name, "instance": card.instance, "key": card.key, "fingerprint": card.fingerprint });
            (StatusCode::OK, Json(body)).into_response()
        }
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, Json(json!({ "error": e }))).into_response(),
    }
}

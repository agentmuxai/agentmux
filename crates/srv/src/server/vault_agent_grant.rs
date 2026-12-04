// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! "Accept always for <Agent>" as srv keeps it (the keys and what ends them are in `backend::vault::agent_grants`): the
//! agent's permanent uid, whether its use of an entry is held, and the line in the entry's history when the person gives
//! one. A use that goes ahead on one is recorded by the flow that ran it, as "done, under its standing grant".

use crate::backend::vault::{self, agent_grants};

use super::AppState;

/// The Activity outcome of a use that went ahead on a standing grant: it starts with `done`, so the pane's Log reads it
/// as allowed.
pub(super) const USED: &str = "done, under its standing grant";

/// The uid a standing grant for `agent` is kept under, when it may have one for an entry of `kind`: none for an agent
/// with no uid, and none for an ID or a card, which ask each time.
pub(super) fn uid_for(state: &AppState, agent: &str, kind: &str) -> Option<String> {
    if !agent_grants::allowed_kind(kind) {
        return None;
    }
    let uid = state.reactive_handler.get_agent(agent).and_then(|a| a.uid)?;
    (!uid.is_empty() && !uid.contains('|')).then_some(uid)
}

/// Whether `uid` holds a standing grant of `what` on `scope` for `entry`.
pub(super) async fn held(state: &AppState, entry: &str, uid: &str, what: &'static str, scope: &str) -> bool {
    let (store, entry, uid, scope) = (state.identity_store.clone(), entry.to_string(), uid.to_string(), scope.to_string());
    tokio::task::spawn_blocking(move || agent_grants::held(&store, &entry, &uid, what, &scope)).await.unwrap_or(false)
}

/// The entry a grant is for, as the person was asked about it.
pub(super) struct Entry<'a> {
    pub id: &'a str,
    pub label: &'a str,
    /// Which incarnation of the id the person was asked about.
    pub created_at: i64,
}

/// The person said "Always": keep `uid`'s (called `agent`) grant of `what` on `scope`, and say so in the entry's history.
pub(super) async fn give(state: &AppState, entry: &Entry<'_>, (uid, agent): (&str, &str), what: &'static str, scope: &str) {
    let (store, id, key, created) = (state.identity_store.clone(), entry.id.to_string(), agent_grants::key(uid, what, scope), entry.created_at);
    let written = tokio::task::spawn_blocking(move || store.vault_grant_add(&id, &key, agentmux_common::time::now_ms(), created).is_ok()).await.unwrap_or(false);
    if !written {
        return;
    }
    let (action, target) = match what {
        agent_grants::COMMAND => ("let an agent run commands with it without asking", format!("{agent}: {scope}")),
        _ => ("let an agent fill it without asking", format!("{agent} on {scope}")),
    };
    vault::record(&state.identity_store, entry.id, entry.label, vault::PERSON, action, &target, "done");
    super::vault_handlers::publish(state);
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! "Accept always for <Agent>" as srv keeps it (the keys and what ends them are in `backend::vault::agent_grants`): the
//! agent's permanent uid, whether its use of an entry is held, and the line in the entry's history when the person gives
//! one. A use that goes ahead on one is recorded by the flow that ran it, as "done, under its standing grant".

use crate::backend::browser_profiles_store::agent_profile_id;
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

/// Whether the agent (`name`, `uid`) holds a standing grant of `what` on `scope` for `entry` that still counts.
pub(super) async fn held(state: &AppState, entry: &str, (name, uid): (&str, &str), what: &'static str, scope: &str) -> bool {
    let (store, entry, name, uid, scope) = (state.identity_store.clone(), entry.to_string(), name.to_string(), uid.to_string(), scope.to_string());
    tokio::task::spawn_blocking(move || agent_grants::held(&store, &entry, (&name, &uid), what, &scope)).await.unwrap_or(false)
}

/// The person turned `agent` off: ends what `vault::agent_off::turn_off` can't find from the name alone, the grants kept
/// under the agent's uid and the remembered sign-ins of its own browser profile.
pub(super) fn end_for_off_agent(state: &AppState, agent: &str, entry_id: &str) -> Result<(), String> {
    let agent = vault::history::agent_of(agent.trim());
    let defs = state.mstore.agent_def_list().map_err(|e| e.to_string())?;
    let Some(def) = defs.into_iter().find(|d| d.slug == agent || d.id == agent) else { return Ok(()) };
    vault::agent_off::forget_yeses(&state.identity_store, &[def.id.clone()], entry_id)?;
    let profile = format!("profile:{}", agent_profile_id(&def.id));
    vault::signins::forget_profile_uses(&state.identity_store, &profile, entry_id)
}

/// The entry a grant is for, as the person was asked about it.
pub(super) struct Entry<'a> {
    pub id: &'a str,
    pub label: &'a str,
    /// Which incarnation of the id the person was asked about.
    pub created_at: i64,
    /// The entry's revision as the person was shown it. An edit that keeps `created_at` gets no grant.
    pub updated_at: i64,
}

/// The person said "Always": keep `uid`'s (called `agent`) grant of `what` on `scope`, and say so in the entry's history.
pub(super) async fn give(state: &AppState, entry: &Entry<'_>, (uid, agent): (&str, &str), what: &'static str, scope: &str) {
    let (store, id, key, created, updated) = (state.identity_store.clone(), entry.id.to_string(), agent_grants::key(uid, what, scope), entry.created_at, entry.updated_at);
    let written = tokio::task::spawn_blocking(move || store.vault_grant_add_unchanged(&id, &key, agentmux_common::time::now_ms(), created, updated).unwrap_or(0)).await.unwrap_or(0) > 0;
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

/// Standing sign-ins kept under an agent's name move to its uid when the name is exactly one current agent, and end
/// otherwise (see `agent_grants::migrate_signin_names`). Run when the host registers; running again changes nothing.
pub(crate) fn migrate_signin_names(state: &AppState) {
    use agent_grants::Who;
    let ids: std::collections::HashSet<String> = state.mstore.agent_def_list().unwrap_or_default().into_iter().map(|d| d.id).collect();
    let who = |name: &str| {
        if ids.contains(name) || uuid::Uuid::parse_str(name).is_ok() {
            return Who::Uid;
        }
        match state.mstore.agent_defs_for_target(name).unwrap_or_default().as_slice() {
            [one] => Who::One(one.id.clone()),
            _ => Who::NotFound,
        }
    };
    match agent_grants::migrate_signin_names(&state.identity_store, &who) {
        Ok((0, 0)) => {}
        Ok((moved, ended)) => {
            tracing::info!(moved, ended, "[vault] standing sign-ins kept under an agent's name moved to its uid");
            super::vault_handlers::publish(state);
        }
        Err(e) => tracing::warn!(error = %e, "[vault] couldn't move standing sign-ins to agents' uids"),
    }
}

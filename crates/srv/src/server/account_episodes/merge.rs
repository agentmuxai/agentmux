// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! One login per email per provider: carrying out the merge `identity::account_merge` plans.
//!
//! Signing in again to an account used to add a second login slot, and two logins of one account
//! share a refresh token, so using one signed the other out. Each pass finds the logins of one
//! account, keeps the one with a valid sign-in (the newest, if several) and removes the others:
//!
//! - the agents on a removed login move to the one kept, after their turn, like any account switch
//!   (`AfterTurn`): an agent in a turn is never restarted under it;
//! - the removed login goes only once no agent is linked to it and no pane runs on it. Until then it
//!   stays, and the next pass finishes the job;
//! - nothing is revoked at the provider: a copy of a login shares the refresh token, so revoking the
//!   copy would sign the login kept out;
//! - the removed login's credentials folder is removed only while the one kept holds a valid
//!   sign-in, through the same containment-guarded cleanup an account delete uses, which keeps the
//!   conversation history. Nothing here prints a path from the credential store.

use crate::backend::storage::store::{IdentityAccount, SecretRef};
use crate::identity::account_merge::{plan, Merge};
use crate::identity::account_email::identity_key_from_oauth_dir;
use crate::server::AppState;

use super::switch::AccountSwitchWhen;
use super::{canonical, fresh, moves::signed_in, tab_blocks};

/// Recorded as the one who moved the agents (`agent.account.switch` audit).
pub(super) const ACTOR: &str = "account merge";

/// Whether `actor` is the merge: it moves agents without asking them to prepare, since there is
/// nothing for them to save and each moves only after its turn.
pub(super) fn is_actor(actor: &str) -> bool {
    actor == ACTOR
}

fn key_of(a: &IdentityAccount) -> Option<String> {
    match &a.secret_ref {
        SecretRef::OAuthConfigDir { dir } => identity_key_from_oauth_dir(&a.provider, dir),
        _ => None,
    }
}

/// The logins to merge now. The cheap look at the stored statuses finds nothing in the common case
/// (one login per account), so the sign-in files are read only when a pair of logins may be copies.
fn planned(state: &AppState) -> (Vec<IdentityAccount>, Vec<Merge>) {
    let all: Vec<IdentityAccount> = state
        .id_store
        .identity_list(None)
        .unwrap_or_default()
        .into_iter()
        .filter(|a| crate::backend::providers::get_provider(&canonical(&a.provider)).is_some())
        .collect();
    if plan(&all, key_of, |a| signed_in(&a.status)).is_empty() {
        return (all, Vec::new());
    }
    let all = fresh::refreshed(all, agentmux_common::time::now_ms());
    let merges = plan(&all, key_of, |a| signed_in(&a.status));
    (all, merges)
}

/// One pass. BLOCKING (store and file reads). Safe to run again at any time: it does what is left.
pub(super) fn run(state: &AppState) {
    let root = agentmux_common::DataPaths::from_env().map(|p| p.identities_dir());
    run_in(state, root.as_deref());
}

/// [`run`], with the folder a removed login's credentials must be inside (`None`: none is removed).
pub(super) fn run_in(state: &AppState, identities_root: Option<&std::path::Path>) {
    let (all, merges) = planned(state);
    for m in merges {
        merge(state, identities_root, &all, &m);
    }
}

fn merge(state: &AppState, root: Option<&std::path::Path>, all: &[IdentityAccount], m: &Merge) {
    let Some(keep) = all.iter().find(|a| a.id == m.keep) else { return };
    let provider = canonical(&keep.provider);
    let same_provider: Vec<IdentityAccount> = all.iter().filter(|a| canonical(&a.provider) == provider).cloned().collect();
    for dup in m.drop.iter().filter_map(|id| all.iter().find(|a| a.id == *id)) {
        let linked = agents_on(state, &dup.id);
        let mut moved = Vec::new();
        for agent in &linked {
            match super::switch::switch_to(state, ACTOR, agent, keep, &provider, &same_provider, AccountSwitchWhen::AfterTurn) {
                Ok(_) => moved.push(agent.clone()),
                Err(e) => tracing::warn!(target: "identity", agent = %agent, error = %e, "identity.merge: could not move an agent to the login kept"),
            }
        }
        // Still wanted: an agent not moved yet (its turn runs), or a pane launched on it.
        if !agents_on(state, &dup.id).is_empty() || pane_runs_on(state, &dup.id) {
            continue;
        }
        remove(state, root, keep, dup, &provider, moved.len());
    }
}

/// The agents linked to account `id`.
fn agents_on(state: &AppState, id: &str) -> Vec<String> {
    let mut agents: Vec<String> =
        state.identity_store.agent_identity_list_all().unwrap_or_default().into_iter().filter(|l| l.account_id == id).map(|l| l.agent_id).collect();
    agents.sort();
    agents.dedup();
    agents
}

/// Whether a pane's run launched on account `id` (`agent:run_account`).
fn pane_runs_on(state: &AppState, id: &str) -> bool {
    tab_blocks(&state.mstore).iter().any(|b| b.meta.get(crate::backend::agent_state::RUN_ACCOUNT_META_KEY).and_then(|v| v.as_str()) == Some(id))
}

/// Remove the login `dup`, a copy of `keep`: its credentials (while `keep` holds a valid sign-in, and
/// never `keep`'s own folder), then its rows. Logs the provider, the address and how many agents moved.
fn remove(state: &AppState, root: Option<&std::path::Path>, keep: &IdentityAccount, dup: &IdentityAccount, provider: &str, agents_moved: usize) {
    let keep_valid = signed_in(&keep.status);
    let same_dir = match (&keep.secret_ref, &dup.secret_ref) {
        (SecretRef::OAuthConfigDir { dir: a }, SecretRef::OAuthConfigDir { dir: b }) => same_path(a, b),
        _ => false,
    };
    let mut credentials = "kept";
    if keep_valid && !same_dir {
        let outcome = crate::identity::cleanup::cleanup_account_secrets(dup, root);
        credentials = if matches!(outcome, crate::identity::cleanup::SecretCleanup::OAuthDirRemoved(_) | crate::identity::cleanup::SecretCleanup::OAuthDirHistoryKept { .. }) {
            if let SecretRef::OAuthConfigDir { dir } = &dup.secret_ref {
                crate::identity::resolver::release_sign_in(dir);
            }
            "removed"
        } else {
            "kept"
        };
    }
    for store in [&state.id_store, &state.identity_store] {
        if let Err(e) = store.identity_delete(&dup.id) {
            tracing::warn!(target: "identity", error = %e, "identity.merge: could not remove a duplicate login's row");
            return;
        }
    }
    let email = dup.context.get("email").and_then(|e| e.as_str()).unwrap_or("");
    tracing::info!(
        target: "identity",
        provider = %provider,
        email = %email,
        agents_moved,
        credentials,
        "identity.merge: a duplicate login of one account was merged into the one kept"
    );
    state.broker.publish_event::<crate::backend::mps_events::IdentityAccountsChanged>(&(), vec![], 0);
    super::refresh_soon();
}

/// Whether two config dirs are the same folder.
fn same_path(a: &str, b: &str) -> bool {
    let canon = |p: &str| std::fs::canonicalize(p).unwrap_or_else(|_| std::path::PathBuf::from(p));
    canon(a) == canon(b)
}

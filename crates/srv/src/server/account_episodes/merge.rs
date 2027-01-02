// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! One login per email per provider: carrying out the merge `identity::account_merge` plans.
//!
//! Signing in again to an account used to add a second login slot, and two logins of one account
//! share a refresh token, so using one signed the other out. Each pass finds the logins of one
//! account, keeps the one its agents are on, with a newer sign-in moved into it (`renew`), and removes the others:
//!
//! - the agents on a removed login move to the one kept, after their turn, like any account switch
//!   (`AfterTurn`): an agent in a turn is never restarted under it;
//! - the removed login goes only once no agent is linked to it, no pane runs on it and no newest
//!   sign-in is still to be moved out of it (`renew`). Until then it
//!   stays, and the next pass finishes the job;
//! - nothing is revoked at the provider: a copy of a login shares the refresh token, so revoking the
//!   copy would sign the login kept out;
//! - the removed login's credentials folder is removed only while the one kept holds a valid
//!   sign-in, through the same containment-guarded cleanup an account delete uses, which keeps the
//!   conversation history. Nothing here prints a path from the credential store.

use std::sync::Mutex;

use crate::backend::storage::store::{IdentityAccount, SecretRef};
use crate::identity::account_merge::{plan, Merge};
use crate::identity::account_email::{merge_key_from_oauth_dir, refresh_account_email};
use crate::server::AppState;

use super::key_account::is_link_of;
use super::renew;
use super::switch::AccountSwitchWhen;
use super::{canonical, fresh, moves::signed_in, tab_blocks};

/// The logins removed since srv started, each with the login kept for it.
static FOLDED: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
/// One pass at a time: the episodes' pass and a sign-in both run one.
static PASS: Mutex<()> = Mutex::new(());

/// The login that stands for `id` now: itself, or the one it was folded into.
pub(super) fn kept_for(id: &str) -> String {
    let folded = FOLDED.lock().unwrap_or_else(|e| e.into_inner());
    folded.iter().rev().find(|(gone, _)| gone == id).map_or_else(|| id.to_string(), |(_, kept)| kept.clone())
}

/// Recorded as the one who moved the agents (`agent.account.switch` audit).
pub(super) const ACTOR: &str = "account merge";

/// Whether `actor` is the merge: it moves agents without asking them to prepare, since there is
/// nothing for them to save and each moves only after its turn.
pub(super) fn is_actor(actor: &str) -> bool {
    actor == ACTOR
}

pub(super) fn key_of(a: &IdentityAccount) -> Option<String> {
    match &a.secret_ref {
        SecretRef::OAuthConfigDir { dir } => merge_key_from_oauth_dir(&canonical(&a.provider), dir),
        _ => None,
    }
}

/// A sign-in's CLI records the address in its folder. The account's row has none until something reads it, and
/// logins are paired by it: read it now.
pub(super) fn read_address(state: &AppState, id: &str) {
    let Some(mut account) = state.id_store.identity_get(id).ok().flatten() else { return };
    if let Some(email) = refresh_account_email(&mut account) {
        for store in [&state.id_store, &state.identity_store] {
            if let Err(e) = store.identity_set_context_email(id, &email) {
                tracing::warn!(target: "identity", error = %e, "identity.merge: could not save a login's address");
            }
        }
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
/// Answers, for each login left as it is because a newer sign-in could not be moved, the login to stay on.
pub(super) fn run(state: &AppState) -> Vec<(String, String)> {
    let root = agentmux_common::DataPaths::from_env().map(|p| p.identities_dir());
    run_in(state, root.as_deref())
}

/// [`run`], with the folder a removed login's credentials must be inside (`None`: none is removed).
pub(super) fn run_in(state: &AppState, identities_root: Option<&std::path::Path>) -> Vec<(String, String)> {
    let _pass = PASS.lock().unwrap_or_else(|e| e.into_inner());
    let (mut all, merges) = planned(state);
    let mut waiting = Vec::new();
    for m in merges {
        match renew::in_place(state, &mut all, m) {
            renew::Plan::Keep(m, hold) => merge(state, identities_root, &all, &m, hold.as_deref()),
            renew::Plan::Wait { kept, logins } => waiting.extend(logins.into_iter().map(|login| (login, kept.clone()))),
        }
    }
    waiting
}

fn merge(state: &AppState, root: Option<&std::path::Path>, all: &[IdentityAccount], m: &Merge, hold: Option<&str>) {
    let Some(keep) = all.iter().find(|a| a.id == m.keep) else { return };
    let provider = canonical(&keep.provider);
    let same_provider: Vec<IdentityAccount> = all.iter().filter(|a| canonical(&a.provider) == provider).cloned().collect();
    for dup in m.drop.iter().filter_map(|id| all.iter().find(|a| a.id == *id)) {
        retarget_queued_switches(state, &dup.id, &keep.id);
        let linked = agents_on(state, &dup.id);
        let mut moved = Vec::new();
        for agent in &linked {
            // A container agent's sign-in is its own (`container::own_login`): it stays where it is, and the login it is linked to stays too.
            if super::switch::runs_in_container(state, agent) {
                continue;
            }
            match standing(state, agent, &keep.id) {
                // Someone asked for a move to another account and it hasn't landed: it stays theirs,
                // and the next pass tries again.
                Standing::Asked => {}
                // No pane wants to run: link it and leave it stopped (a switch would start it).
                Standing::Idle => match super::moves::relink(state, agent, keep, &provider) {
                    Ok(_) => {
                        follow_to(state, agent, dup, keep, &provider);
                        moved.push(agent.clone());
                    }
                    Err(e) => tracing::warn!(target: "identity", agent = %agent, error = %e, "identity.merge: could not link an agent to the login kept"),
                },
                Standing::Running => {
                    match super::switch::switch_to(state, ACTOR, agent, keep, &provider, &same_provider, AccountSwitchWhen::AfterTurn) {
                        Ok(_) => moved.push(agent.clone()),
                        Err(e) => tracing::warn!(target: "identity", agent = %agent, error = %e, "identity.merge: could not move an agent to the login kept"),
                    }
                }
            }
        }
        settle_pinned(state, all, dup, &provider);
        // Still wanted: a sign-in not moved yet, an agent not moved yet (its turn runs), or a pane launched on it.
        if hold == Some(dup.id.as_str()) || !agents_on(state, &dup.id).is_empty() || pane_runs_on(state, &dup.id) {
            continue;
        }
        remove(state, root, keep, dup, &provider, moved.len());
    }
}

/// The agents linked to account `id`.
pub(super) fn agents_on(state: &AppState, id: &str) -> Vec<String> {
    let mut agents: Vec<String> =
        state.identity_store.agent_identity_list_all().unwrap_or_default().into_iter().filter(|l| l.account_id == id).map(|l| l.agent_id).collect();
    agents.sort();
    agents.dedup();
    agents
}

/// How an agent's panes stand towards a move to the login kept.
enum Standing {
    /// A switch to another account is queued on one of its panes (`agent:pending_account`).
    Asked,
    /// Every pane was stopped on purpose, or it has none open: nothing runs.
    Idle,
    /// A pane runs, or is meant to: it moves after its turn.
    Running,
}

/// A pane the person (or an agent) stopped on purpose stays stopped.
pub(super) fn stopped(block: &crate::backend::obj::Block) -> bool {
    crate::server::app_api::agent_attach::desired_of(block).as_deref() == Some(crate::server::app_api::agent_attach::DESIRED_STOPPED)
        || crate::server::app_api::agent_attach::stopped_this_run(&block.oid)
}

fn standing(state: &AppState, agent: &str, keep_id: &str) -> Standing {
    let panes = super::switch::open_panes(state, agent);
    let queued_elsewhere =
        |b: &crate::backend::obj::Block| b.meta.get(super::switch::META_PENDING_ACCOUNT).and_then(|v| v.as_str()).is_some_and(|to| to != keep_id);
    if panes.iter().any(queued_elsewhere) {
        Standing::Asked
    } else if panes.iter().all(stopped) {
        Standing::Idle
    } else {
        Standing::Running
    }
}

/// A switch someone queued to the login removed (`agent:pending_account`, for an agent mid-turn on another
/// account) lands on the login kept, so the removal doesn't drop it.
fn retarget_queued_switches(state: &AppState, from: &str, to: &str) {
    let ids: Vec<String> = tab_blocks(&state.mstore)
        .into_iter()
        .filter(|b| b.meta.get(super::switch::META_PENDING_ACCOUNT).and_then(|v| v.as_str()) == Some(from))
        .map(|b| b.oid)
        .collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    crate::server::prep::set_block_meta(state, &ids, &[(super::switch::META_PENDING_ACCOUNT, serde_json::json!(to))]);
}

/// An agent's stopped panes that launched on, or are set to use, the login removed follow it to the login
/// kept without starting: the pane names the login kept, and its config-dir variable points at that login's
/// folder, so a later sign-in check or recovery doesn't look in a folder that is gone.
fn follow_to(state: &AppState, agent: &str, dup: &IdentityAccount, keep: &IdentityAccount, provider: &str) {
    let dup_dir = match &dup.secret_ref {
        SecretRef::OAuthConfigDir { dir } => Some(dir.as_str()),
        _ => None,
    };
    let env_var = crate::backend::providers::get_provider(provider).map(|p| p.auth_config_dir_env_var).filter(|v| !v.is_empty());
    for pane in super::switch::open_panes(state, agent) {
        let launched_on_dup = pane.meta.get(crate::backend::agent_state::RUN_ACCOUNT_META_KEY).and_then(|v| v.as_str()) == Some(dup.id.as_str());
        let env_on_dup = match (dup_dir, env_var) {
            (Some(dir), Some(var)) => crate::backend::blockcontroller::cmd_env_of(&pane.meta).get(var).is_some_and(|v| v == dir),
            _ => false,
        };
        if !launched_on_dup && !env_on_dup {
            continue;
        }
        super::switch::refresh_auth_env(state, &pane, keep, provider);
        if launched_on_dup {
            crate::server::prep::set_block_meta(state, &[pane.oid.as_str()], &[(crate::backend::agent_state::RUN_ACCOUNT_META_KEY, serde_json::json!(keep.id))]);
        }
    }
}

/// The login `agent` is linked to for `provider`, when it is one and the same.
fn linked_login<'a>(state: &AppState, all: &'a [IdentityAccount], agent: &str, provider: &str) -> Option<&'a IdentityAccount> {
    let mut ids: Vec<String> = state
        .identity_store
        .agent_identity_list_for_agent(agent)
        .unwrap_or_default()
        .into_iter()
        .filter(|l| is_link_of(provider, &l.provider))
        .map(|l| l.account_id)
        .collect();
    ids.sort();
    ids.dedup();
    match ids.as_slice() {
        [one] => all.iter().find(|a| a.id == *one),
        _ => None,
    }
}

/// Panes launched on `dup` (`agent:run_account`) whose agent is no longer linked to it: the agent moved
/// to another login (a switch, a failover, a sign-in by `stable_id`) while its pane stayed on the folder it
/// started with. The agent loop above never visits them, and `pane_runs_on` keeps the login for as long as
/// one names it, so without this it would stay for good. Each pane follows its agent's own login:
///
/// - a stopped pane is only pointed at it (nothing starts);
/// - a running pane restarts on it once it is not in a turn and then names it (a spawn does too, but a
///   lazy controller has none yet); one in a turn is left for the next pass;
/// - a pane with a switch queued is left to that switch, and an agent with no single login of its own
///   is left as it is.
fn settle_pinned(state: &AppState, all: &[IdentityAccount], dup: &IdentityAccount, provider: &str) {
    let on_dup = agents_on(state, &dup.id);
    for pane in tab_blocks(&state.mstore) {
        if pane.meta.get(crate::backend::agent_state::RUN_ACCOUNT_META_KEY).and_then(|v| v.as_str()) != Some(dup.id.as_str()) {
            continue;
        }
        let agent = crate::backend::obj::meta_get_string(&pane.meta, "agentId", "");
        if agent.is_empty() || on_dup.contains(&agent) || pane.meta.get(super::switch::META_PENDING_ACCOUNT).is_some_and(|v| v.as_str().is_some()) {
            continue;
        }
        let Some(login) = linked_login(state, all, &agent, provider).filter(|l| l.id != dup.id) else { continue };
        // Its old login's failure is not the new login's: cleared as a relink clears it, before the pane names
        // another account (the episode scan charges a stored failure to the account the pane runs on).
        if super::blocking_failure(&pane).is_some() {
            crate::backend::blockcontroller::core::persist_last_failure(&pane.oid, None, &Some(state.mstore.clone()), &Some(state.event_bus.clone()));
            super::after_clearing();
        }
        if stopped(&pane) {
            super::switch::refresh_auth_env(state, &pane, login, provider);
            crate::server::prep::set_block_meta(state, &[pane.oid.as_str()], &[(crate::backend::agent_state::RUN_ACCOUNT_META_KEY, serde_json::json!(login.id))]);
        } else if !super::moves::busy(state, &pane.oid) {
            super::switch::refresh_auth_env(state, &pane, login, provider);
            match super::moves::restart(state, &pane) {
                // The old process is gone. A controller that starts lazily (a container agent, one that
                // declines an eager resume) has no new one yet, so nothing has written the account the
                // pane runs on: name it here, or the pane is replaced again on every pass and the
                // duplicate is never freed. What starts next reads the login and the env set above.
                Ok(()) => crate::server::prep::set_block_meta(state, &[pane.oid.as_str()], &[(crate::backend::agent_state::RUN_ACCOUNT_META_KEY, serde_json::json!(login.id))]),
                Err(e) => tracing::warn!(target: "identity", agent = %agent, error = %e, "identity.merge: could not restart a pane that was still on a duplicate login"),
            }
        }
    }
}

/// Whether a pane that may run launched on account `id` (`agent:run_account`).
pub(super) fn pane_runs_on(state: &AppState, id: &str) -> bool {
    tab_blocks(&state.mstore)
        .iter()
        .filter(|b| !stopped(b))
        .any(|b| b.meta.get(crate::backend::agent_state::RUN_ACCOUNT_META_KEY).and_then(|v| v.as_str()) == Some(id))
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
    // The person's "never fail over to this" survives the merge: the login kept takes the mark.
    if super::failover::is_never(dup) && !super::failover::is_never(keep) {
        for store in [&state.id_store, &state.identity_store] {
            if let Err(e) = store.identity_set_never_failover(&keep.id, true) {
                tracing::warn!(target: "identity", error = %e, "identity.merge: could not carry the never-fail-over mark to the login kept");
            }
        }
    }
    for store in [&state.id_store, &state.identity_store] {
        if let Err(e) = store.identity_delete(&dup.id) {
            tracing::warn!(target: "identity", error = %e, "identity.merge: could not remove a duplicate login's row");
            return;
        }
    }
    FOLDED.lock().unwrap_or_else(|e| e.into_inner()).push((dup.id.clone(), keep.id.clone()));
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

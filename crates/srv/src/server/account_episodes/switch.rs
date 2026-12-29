// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! `agent.account.switch`: change which account an agent runs on
//! (`docs/specs/SPEC_ACCOUNT_SWITCH_FROM_THE_COMPOSER_NO_BIND_2026_10_26.md` §3.1, §3.2, §3.4).
//!
//! The one door for the composer's login email, the failure row, and agents
//! (`Identity` `switch`). It does what `bindAccountToAgent` did in the window
//! (replace the link, clear the old account's limits, restart the panes with
//! `--resume`), in srv, so every caller gets the same result and the same audit
//! row. An agent in a turn is not restarted under it: the choice waits on its
//! panes (`agent:pending_account`) and is applied when none of them is in a turn.

use serde::{Deserialize, Serialize};

use crate::backend::agent_resolve::resolve_agent_id;
use crate::backend::blockcontroller;
use crate::backend::eventbus::EventBus;
use crate::backend::obj::{self, Block};
use crate::backend::storage::identities::{IdentityAccount, SecretRef};
use crate::backend::storage::store::Store;
use crate::server::app_api::agent_spawn::account_label_in;
use crate::server::AppState;

use super::accounts::pick;
use super::conversations;
use super::key_account::{can_take_a_key, is_key, is_link_of, serves};
use super::switch_error::{SwitchError, SwitchRefusal};
use super::moves::{busy, can_receive, relink, restart, signed_in};
use super::{agent_name, canonical, tab_blocks};

/// A pane's pending switch: the account id the agent moves to once none of its
/// panes is in a turn. The pane's meta carries it, so the composer chip shows it
/// live and it survives a restart.
pub const META_PENDING_ACCOUNT: &str = "agent:pending_account";
/// Who asked for it, for the audit row written when it is applied.
const META_PENDING_BY: &str = "agent:pending_account_by";
/// Where the agent moved from and to, written on the panes a switch restarted: the pane's one
/// "agent can't run" panel reads it to say "Moved to {account}" after a failover
/// (the agent pane's one can't-run panel, §10). `{from, from_label, to, to_label, at, by}`;
/// overwritten by the next switch, and cleared by the first turn the pane completes on the new account
/// ([`clear_move_after_turn`]).
pub const META_ACCOUNT_MOVE: &str = "agent:account_move";

/// The pane's own record of its last completed turn, written by the pane up to the release that moved the move
/// notice's ending into srv ([`clear_move_after_turn`]). Read only by the start-up migration ([`migrate_completed_moves`]),
/// so an upgrading install does not revive a notice the previous client had already hidden.
pub const META_LAST_COMPLETED_TURN: &str = "agent:last_completed_turn";

/// A move the pane already lived through under the old client (its `agent:last_completed_turn` is at or after the
/// move's `at`): clear it once at start, since the pane no longer compares the two. Cheap (one pass over the blocks,
/// one write per stale notice) and idempotent.
pub(crate) fn migrate_completed_moves(state: &AppState) {
    let Ok(blocks) = state.mstore.get_all::<Block>() else {
        return;
    };
    for block in blocks {
        let at = block.meta.get(META_ACCOUNT_MOVE).and_then(|m| m.get("at")).and_then(serde_json::Value::as_u64);
        let last = block.meta.get(META_LAST_COMPLETED_TURN).and_then(serde_json::Value::as_u64);
        let (Some(at), Some(last)) = (at, last) else {
            continue;
        };
        if last >= at {
            crate::server::prep::set_block_meta(state, &[block.oid.as_str()], &[(META_ACCOUNT_MOVE, serde_json::Value::Null)]);
        }
    }
}

/// The move notice stops being news with the first turn the pane completes on the account it moved to: a turn that
/// started at or after the move (`at`) ran on the new login, so the person has seen the agent work there. srv does
/// this, not the pane, so a turn that finishes with no pane open ends the notice too; a turn that started before the
/// move ran on the old login and leaves it, and so does one that ends cancelled or errored (the caller only reports
/// completed turns).
pub(crate) fn clear_move_after_turn(state: &AppState, block_id: &str, turn_started_at_ms: u64) {
    let Ok(Some(block)) = state.mstore.get::<Block>(block_id) else {
        return;
    };
    let Some(moved) = block.meta.get(META_ACCOUNT_MOVE) else {
        return;
    };
    if moved.get("at").and_then(serde_json::Value::as_u64).unwrap_or(0) > turn_started_at_ms {
        return;
    }
    tracing::debug!(block_id, "account move: ended by the pane's first completed turn on the new account");
    crate::server::prep::set_block_meta(state, &[block_id], &[(META_ACCOUNT_MOVE, serde_json::Value::Null)]);
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub enum AccountSwitchWhen {
    /// Restart the agent's panes now, ending a turn in progress.
    Now,
    /// Apply when none of its panes is in a turn (at once when none is).
    #[default]
    AfterTurn,
}

/// `agent.account.switch`.
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentAccountSwitchReq {
    /// The agent (slug or definition id). An agent connection may leave it out for itself.
    #[serde(default)]
    pub agent_id: Option<String>,
    /// The account: its stable or local id, the label the pane shows (`email (Acme Team)` when two share an email), an email
    /// that names exactly one account with quota, or `any with quota` (another account of the
    /// agent's provider that can run now).
    pub account: String,
    #[serde(default)]
    pub when: AccountSwitchWhen,
}

/// What `agent.account.switch` did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub enum AccountSwitchStatus {
    /// Linked, and the open panes restarted on it.
    Switched,
    /// An agent's pane is in a turn: the switch waits for the turn to end.
    Queued,
    /// The agent was asked to reach a safe point and leave a handoff first
    /// (`server::prep`); the switch runs when it has, or when its window ends.
    Preparing,
    /// The agent is already on that account (a queued switch is cancelled).
    Unchanged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentAccountSwitchResult {
    pub status: AccountSwitchStatus,
    pub account_id: String,
    pub account_label: String,
    /// Panes restarted on the new account.
    pub restarted: u32,
    /// Panes linked but not restarted, with why.
    pub failed: Vec<String>,
}

pub(super) fn open_panes(state: &AppState, def_id: &str) -> Vec<Block> {
    open_panes_in(&state.mstore, def_id)
}

pub fn open_panes_in(mstore: &Store, def_id: &str) -> Vec<Block> {
    tab_blocks(mstore).into_iter().filter(|b| obj::meta_get_string(&b.meta, "agentId", "") == def_id).collect()
}

/// Whether the agent `def_id` runs in a container. A container agent signs in on its own (`container::own_login`), so no login of
/// the host's says whether it can run, and a move to another account would leave its container without a sign-in: AgentMux
/// never moves one by itself (failover, a lost login, a merge). A person's own switch still can.
pub(super) fn runs_in_container(state: &AppState, def_id: &str) -> bool {
    let panes = open_panes(state, def_id);
    if !panes.is_empty() {
        return panes.iter().any(|b| crate::backend::container::container_of_meta(&b.meta).is_some());
    }
    // With no pane, the agent's definition says where it runs.
    let defs = state.mstore.agent_def_list().unwrap_or_default();
    defs.iter().any(|d| d.id == def_id && crate::backend::runtime_adapter::RuntimeKind::of_agent_type(&d.agent_type).is_container())
}

fn set_pending(state: &AppState, blocks: &[Block], pending: Option<(&str, &str)>) {
    // Clearing touches only the panes that carry one.
    let ids: Vec<&str> =
        blocks.iter().filter(|b| pending.is_some() || b.meta.get(META_PENDING_ACCOUNT).is_some_and(|v| !v.is_null())).map(|b| b.oid.as_str()).collect();
    let null = serde_json::Value::Null;
    let updates = [
        (META_PENDING_ACCOUNT, pending.map_or(null.clone(), |(a, _)| serde_json::json!(a))),
        (META_PENDING_BY, pending.map_or(null, |(_, by)| serde_json::json!(by))),
    ];
    crate::server::prep::set_block_meta(state, &ids, &updates);
}

/// Point the pane's own `cmd:env` config-dir variable at `to`. The spawn injects the linked
/// account over it, but the window's auth re-check and login recovery read `cmd:env` as it is.
pub(super) fn refresh_auth_env(state: &AppState, block: &Block, to: &IdentityAccount, provider: &str) {
    refresh_auth_env_in(&state.mstore, &state.event_bus, block, to, provider);
}

/// [`refresh_auth_env`], taking the stores directly.
pub fn refresh_auth_env_in(mstore: &Store, event_bus: &EventBus, block: &Block, to: &IdentityAccount, provider: &str) {
    let SecretRef::OAuthConfigDir { dir } = &to.secret_ref else { return };
    let Some(var) = crate::backend::providers::get_provider(provider).map(|p| p.auth_config_dir_env_var).filter(|v| !v.is_empty()) else { return };
    // The write below replaces `cmd:env` whole: with a value the Vault key could not open in it, the map read here would
    // lose that value for good. The spawn injects the linked account over `cmd:env`, so leaving it is safe.
    if let Err(why) = blockcontroller::refuse_sealed_env(&block.oid, &block.meta) {
        tracing::warn!(block_id = %block.oid, error = %why, "agent.account.switch: the pane's auth env was left as it is");
        return;
    }
    let mut env = blockcontroller::cmd_env_of(&block.meta);
    env.insert(var.to_string(), dir.clone());
    if canonical(provider) == "agy" {
        env.insert(crate::backend::agy_signin::FILE_STORAGE_VAR.to_string(), "1".to_string());
    }
    let mut update = obj::MetaMapType::new();
    update.insert("cmd:env".to_string(), serde_json::json!(env));
    match crate::server::service::update_object_meta(mstore, &format!("block:{}", block.oid), &update) {
        Ok(()) => blockcontroller::core::broadcast_block_update(mstore, event_bus, &block.oid),
        Err(e) => tracing::warn!(block_id = %block.oid, error = %e, "agent.account.switch: the pane's auth env was not updated"),
    }
}

/// When an account is linked to an agent, update each of its open panes with the new account's
/// config directory, so that in-pane auth rechecks and retries run against the right folder.
pub fn refresh_linked_auth_env(
    panes: &Store,
    event_bus: &EventBus,
    identity_store: &Store,
    agent_id: &str,
    account_id: &str,
    provider: &str,
) {
    if account_id.is_empty() {
        return;
    }
    let account = identity_store
        .identity_get(account_id)
        .ok()
        .flatten()
        .or_else(|| panes.identity_get(account_id).ok().flatten());
    let Some(to) = account else { return };
    let blocks = open_panes_in(panes, agent_id);
    for block in blocks {
        refresh_auth_env_in(panes, event_bus, &block, &to, provider);
    }
}

/// End the pane's turn by replacing its process. A forced resync of a persistent pane in a turn
/// only defers the restart to the turn's end, which is `after_turn`, not `now`.
fn stop_turn(block: &Block) {
    if let Some(ctrl) = blockcontroller::take_controller(&block.oid) {
        let _ = crate::sagas::agent_teardown::replace_now(ctrl.as_ref());
    }
}

/// The account the agent was on for `provider`, as its id and the label the pane shows, before a
/// switch relinks it. `None` when no account of that provider is linked (a first bind).
fn account_before(state: &AppState, def_id: &str, provider: &str) -> Option<(String, String)> {
    let links = state.identity_store.agent_identity_list_for_agent(def_id).ok()?;
    // The agent may be linked under the API-key spelling of its provider rather than the plan's.
    let link = links.into_iter().find(|l| super::key_account::is_link_of(provider, &l.provider))?;
    let accounts = super::fresh::identity_list(state).ok()?;
    let account = accounts.iter().find(|a| a.id == link.account_id)?;
    Some((account.id.clone(), account_label_in(account, &accounts)))
}

/// Whether the agent `def_id` was moved off `account_id` since a check read it there: it is linked, and none of its links is
/// `account_id`. An agent with no link at all has not been moved.
pub(super) fn moved_off(state: &AppState, def_id: &str, account_id: &str) -> bool {
    let Some(def) = state.mstore.agent_def_list().ok().and_then(|defs| defs.into_iter().find(|d| d.id == def_id)) else { return false };
    let links = crate::identity::resolver::effective_identity_links(&state.mstore, &state.identity_store, &def).unwrap_or_default();
    !links.is_empty() && links.iter().all(|l| l.account_id != account_id)
}

/// Whether `actor` is AgentMux moving an agent by itself (a failover, an expired login, a merge of two logins).
fn is_automatic(actor: &str) -> bool {
    super::failover::is_actor(actor) || super::merge::is_actor(actor)
}

/// Link `agent` to `to` and restart each of `blocks` on it. `actor` is recorded. `now` ends a
/// turn in progress; otherwise the caller has seen that no pane is in one.
fn apply(state: &AppState, actor: &str, def_id: &str, to: &IdentityAccount, provider: &str, blocks: &[Block], all: &[IdentityAccount], now: bool) -> AgentAccountSwitchResult {
    // Before the relink replaces the link: where the pane's move notice says the agent came from.
    let previous = account_before(state, def_id, provider);
    let left = conversations::account_in_effect(state, def_id, provider);
    set_pending(state, blocks, None);
    // Before the relink clears it: the panes whose turn died on what AgentMux is moving the agent for.
    let expired = actor == super::failover::ACTOR_EXPIRED;
    let interrupted = if super::failover::is_actor(actor) { super::login_expiry::interrupted(blocks, expired) } else { Vec::new() };
    let label = account_label_in(to, all);
    let mut result = AgentAccountSwitchResult { status: AccountSwitchStatus::Switched, account_id: to.id.clone(), account_label: label.clone(), restarted: 0, failed: Vec::new() };
    let linked = relink(state, def_id, to, provider);
    if linked.is_ok() {
        let latest = crate::server::app_api::agent_open::newest_session(&state.mstore, def_id);
        conversations::remember(state, def_id, provider, left.as_deref(), &to.id, blocks, latest);
    }
    let signed_out = linked.clone().unwrap_or_default();
    let mut restarted_ok: Vec<&str> = Vec::new();
    let request_id = uuid::Uuid::new_v4().to_string();
    let reason = format!("switched to {label}");
    for block in blocks {
        // A move AgentMux makes by itself relinks an agent stopped on purpose and leaves it stopped: it is on the new
        // account when it is next started. Only a move a person asks for starts it.
        if is_automatic(actor) && super::merge::stopped(block) {
            match &linked {
                Ok(_) => {
                    refresh_auth_env(state, block, to, provider);
                    conversations::follow(state, block, provider, left.as_deref(), &to.id);
                }
                // Said once: with every pane stopped, nothing else would report that the link was not made.
                Err(e) if !result.failed.contains(e) => result.failed.push(e.clone()),
                Err(_) => {}
            }
            continue;
        }
        let mut moved_conversation = conversations::Moved::Unchanged;
        let outcome = linked.clone().and_then(|_| {
            refresh_auth_env(state, block, to, provider);
            if now && busy(state, &block.oid) {
                stop_turn(block);
            }
            let (moved, block) = conversations::follow(state, block, provider, left.as_deref(), &to.id);
            moved_conversation = moved;
            restart(state, &block).map_err(|e| format!("linked, but its pane didn't restart ({e}); it uses the new account when it next starts"))
        });
        state.reactive_handler.log_fleet_action_audit(
            Some(actor),
            &agent_name(&state.mstore, block),
            &block.oid,
            "agent.account.switch",
            outcome.is_ok(),
            outcome.as_ref().err().map(String::as_str),
            &request_id,
            Some(&reason),
        );
        match outcome {
            Ok(()) => {
                conversations::say(&block.oid, moved_conversation, &label);
                result.restarted += 1;
                restarted_ok.push(&block.oid);
            }
            Err(e) => result.failed.push(e),
        }
    }
    tell_signed_out(actor, signed_out, &restarted_ok);
    // The pane's move notice (the panel reads it for a failover): only where the switch took effect, so a
    // pane that still runs the old login never says it moved.
    if let Some((from_id, from_label)) = previous {
        if !restarted_ok.is_empty() {
            let moved = serde_json::json!({
                "from": from_id,
                "from_label": from_label,
                "to": to.id,
                "to_label": label,
                "at": agentmux_common::time::now_ms(),
                "by": actor,
            });
            crate::server::prep::set_block_meta(state, &restarted_ok, &[(META_ACCOUNT_MOVE, moved)]);
        }
    }
    // A pane whose controller has no spawn step reading the handoff gets it as a held note.
    crate::server::prep::hold_for_other_panes(def_id, &restarted_ok);
    if blocks.is_empty() {
        if let Err(e) = linked {
            result.failed.push(e);
        }
    }
    if super::failover::is_actor(actor) && result.restarted > 0 {
        let (moved, cut_off) = restarted_only(blocks, interrupted, &restarted_ok);
        super::failover::notify(state, def_id, &label, &moved, expired, &cut_off);
        super::login_expiry::resume(&cut_off, &label, expired);
    }
    tracing::info!(agent = %actor, def_id = %def_id, restarted = result.restarted, failed = result.failed.len(), "agent.account.switch: switched an agent's account");
    super::refresh_soon();
    result
}

/// Of `blocks` and the `interrupted` ones among them, those in `restarted`. A pane that didn't restart still runs the
/// old process on the account that is out: it is neither told it moved nor given a turn there.
pub(super) fn restarted_only(blocks: &[Block], interrupted: Vec<String>, restarted: &[&str]) -> (Vec<Block>, Vec<String>) {
    let did = |id: &str| restarted.contains(&id);
    (blocks.iter().filter(|b| did(&b.oid)).cloned().collect(), interrupted.into_iter().filter(|id| did(id)).collect())
}

/// Tell the panes of `signed_out` (whose last turn failed on the login the move left) that they are signed in, now
/// that each has restarted on the new account: before the restart the note would reach the old process, still on the
/// expired login, and mark a turn active that defers or kills the restart. A pane that didn't restart is not told: it
/// keeps its failure's notice and runs on the new account when it next starts. The login-expiry failover tells its own
/// interrupted panes ([`super::login_expiry::resume`]).
fn tell_signed_out(actor: &str, signed_out: Vec<super::resume::Failed>, restarted: &[&str]) {
    super::resume::start(panes_to_tell(actor, signed_out, restarted), agentmux_common::time::now_ms());
}

/// The panes of `signed_out` to tell: those in `restarted`, and none when `actor` is the login-expiry failover.
pub(super) fn panes_to_tell(actor: &str, signed_out: Vec<super::resume::Failed>, restarted: &[&str]) -> Vec<super::resume::Failed> {
    if actor == super::failover::ACTOR_EXPIRED {
        return Vec::new();
    }
    signed_out.into_iter().filter(|f| restarted.contains(&f.block_id.as_str())).collect()
}

/// One agent's outcome in an `all limited` switch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AccountSwitchAllEntry {
    pub agent_id: String,
    pub agent_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub result: Option<AgentAccountSwitchResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}

/// `Identity` `switch` with the agent `all limited`: every agent with a pane out of quota.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AccountSwitchAllResult {
    pub agents: Vec<AccountSwitchAllEntry>,
}

/// Whether `agent` is the target `all limited`, in the words an agent may type.
pub fn is_all_limited(agent: &str) -> bool {
    agent.trim().to_lowercase().replace(['_', '-'], " ") == "all limited"
}

/// Move every agent that has a pane out of quota (a usage limit that hasn't reset) to `req.account`
/// (`any with quota` is chosen per agent, so each lands on an account that can run). One agent that
/// can't move doesn't stop the others. `req.agent_id` is ignored. BLOCKING.
pub(super) fn switch_all_limited(state: &AppState, caller: &str, req: &AgentAccountSwitchReq) -> Result<AccountSwitchAllResult, String> {
    let now = agentmux_common::time::now_ms_u64();
    let mut limited: Vec<(String, String)> = Vec::new();
    for pane in super::scan(state, now).into_iter().filter(|p| p.state == crate::backend::agent_state::AgentState::Limited) {
        if !pane.agent_id.is_empty() && !limited.iter().any(|(id, _)| *id == pane.agent_id) {
            limited.push((pane.agent_id, pane.agent_name));
        }
    }
    let mut agents = Vec::new();
    for (agent_id, agent_name) in limited {
        // A container agent has a sign-in of its own, which another account's says nothing of: left where it is, and said so.
        if runs_in_container(state, &agent_id) {
            let error = Some("it runs in a container with its own Claude sign-in, so it is not moved by `all limited`; name an account for it, and it needs a sign-in inside its container there".to_string());
            agents.push(AccountSwitchAllEntry { agent_id, agent_name, result: None, error });
            continue;
        }
        let one = AgentAccountSwitchReq { agent_id: Some(agent_id.clone()), account: req.account.clone(), when: req.when };
        let (result, error) = match switch(state, caller, &one) {
            Ok(r) => (Some(r), None),
            Err(e) => (None, Some(e.to_string())),
        };
        agents.push(AccountSwitchAllEntry { agent_id, agent_name, result, error });
    }
    Ok(AccountSwitchAllResult { agents })
}

/// The agent a person or agent named: by id or slug, else by the display name the panes show
/// ("Camper-2") when exactly one agent has it.
fn resolve_named(store: &crate::backend::storage::store::Store, named: &str) -> Result<String, SwitchError> {
    let err = match resolve_agent_id(store, named) {
        Ok(id) => return Ok(id),
        Err(e) => e,
    };
    let defs = store.agent_def_list().map_err(|e| e.to_string())?;
    let mut by_name = defs.iter().filter(|d| d.name.trim().eq_ignore_ascii_case(named));
    match (by_name.next(), by_name.next()) {
        (Some(d), None) => Ok(d.id.clone()),
        (Some(_), Some(_)) => Err(SwitchError::new(SwitchRefusal::AgentNameShared, format!("more than one agent is named '{named}'; use its agent_id"))),
        // The resolver's store failure is AgentMux failing, not a name nobody has.
        _ if err.starts_with("resolve_agent_id: store:") => Err(SwitchError::from(err)),
        _ => Err(SwitchError::new(SwitchRefusal::UnknownAgent, err)),
    }
}

/// How a switch names who asked: the person for the window, else the agent with its prefix, so no agent id can
/// read as the person or as AgentMux's own failover.
fn actor_named(caller: &str) -> String {
    if caller.is_empty() { "operator".to_string() } else { crate::backend::rpc::actor::Actor::Agent(caller.to_string()).label() }
}


/// `agent.account.switch`. `caller` is the connection's agent slug, empty for the window.
/// BLOCKING (store reads, link writes, restarts).
pub(super) fn switch(state: &AppState, caller: &str, req: &AgentAccountSwitchReq) -> Result<AgentAccountSwitchResult, SwitchError> {
    let named = req.agent_id.as_deref().map(str::trim).filter(|a| !a.is_empty()).unwrap_or(caller);
    if named.is_empty() {
        return Err(SwitchError::new(SwitchRefusal::NoAgentNamed, "agent.account.switch: say which agent"));
    }
    let def_id = resolve_named(&state.mstore, named).map_err(|e| e.under("agent.account.switch"))?;
    let provider = agent_provider(state, &def_id).ok_or_else(|| SwitchError::new(SwitchRefusal::UnknownAgent, "agent.account.switch: no such agent"))?;
    let accounts: Vec<IdentityAccount> = super::fresh::identity_list(state)
        .map_err(|e| format!("agent.account.switch: accounts: {e}"))?
        .into_iter()
        .filter(|a| serves(&provider, a))
        .collect();
    // `any with quota` doesn't pick the account the agent is on already.
    let on: Vec<String> = state
        .identity_store
        .agent_identity_list_for_agent(&def_id)
        .map_err(|e| format!("agent.account.switch: {e}"))?
        .into_iter()
        .filter(|l| is_link_of(&provider, &l.provider))
        .map(|l| l.account_id)
        .collect();
    // A container agent signs in on its own, so which account "has quota" says nothing of where it can run: a person or lead names one.
    if runs_in_container(state, &def_id) && super::accounts::is_any_with_quota(req.account.trim()) {
        return Err(SwitchError::new(
            SwitchRefusal::CantRun,
            "agent.account.switch: this agent runs in a container with its own Claude sign-in, so AgentMux does not pick an account for it; name one (it needs a sign-in inside its container there)",
        ));
    }
    let to = pick(state, &accounts, req.account.trim(), &on, &provider)?;
    if is_key(to) {
        can_take_a_key(state, &def_id).map_err(|e| SwitchError::new(SwitchRefusal::CantRun, e))?;
    }
    if !(signed_in(&to.status) || (is_key(to) && can_receive(&to.status))) {
        let why = match to.status.as_str() {
            _ if is_key(to) => "its key was rejected; replace it in Connectors > Accounts",
            "expired" => "its access token has lapsed and AgentMux cannot tell that it will renew; sign in to it again",
            _ => "it is not signed in; sign in to it first",
        };
        return Err(SwitchError::new(SwitchRefusal::CantRun, format!("ACCOUNT_CANT_RUN: {}: {why}", account_label_in(to, &accounts))));
    }
    let actor = actor_named(caller);
    let result = switch_to(state, &actor, &def_id, to, &provider, &accounts, req.when)?;
    // Someone asked for this account: a route a moved agent still waits for is not put over it. srv's own moves (a
    // failover, a merge of two logins) go through `switch_to` and choose nothing.
    crate::backend::model_gateway::pending_route::forget_for_account(&state.mstore, &def_id, &provider);
    if matches!(result.status, AccountSwitchStatus::Switched | AccountSwitchStatus::Queued) && runs_in_container(state, &def_id) {
        say_container_needs_sign_in(state, &def_id, &result.account_label);
    }
    Ok(result)
}

/// A named move of a container agent is allowed, and the agent is told what the move leaves to do: its container signs in on
/// its own, so on the new account it has a sign-in only if someone made one there.
fn say_container_needs_sign_in(state: &AppState, def_id: &str, label: &str) {
    let to = crate::backend::reactive::sanitize::quote_in_system_note(label);
    let text = format!("[AgentMux] You were moved to {to}. A container agent signs in on its own: if your container has no Claude sign-in on that account yet, your turn stops and asks for one; open your Shell drawer and run `claude auth login`.");
    for block in open_panes(state, def_id) {
        crate::backend::blockcontroller::system_note_into_turn_or_hold(&block.oid, "container:sign-in", &text);
    }
}

/// Move the agent `def_id` to `to` (a signed-in account of `provider`; `accounts` are all of the
/// provider's, for the labels): at once, or queued while a pane of it is in a turn. Also the door
/// for the account strip's move of a whole episode (`moves::move_agents`).
pub(super) fn switch_to(state: &AppState, actor: &str, def_id: &str, to: &IdentityAccount, provider: &str, accounts: &[IdentityAccount], when: AccountSwitchWhen) -> Result<AgentAccountSwitchResult, SwitchError> {
    if is_key(to) && provider != "claude" {
        return Err(SwitchError::new(SwitchRefusal::KeyNotForThisAgent, "agent.account.switch: an API key is chosen from a Claude agent's own account menu"));
    }
    let blocks = open_panes(state, def_id);
    // Every link stored for the provider, an alias row (`claude-code`) included. Only when all of
    // them are the target is there nothing to do: a stale alias row to another account would
    // otherwise win at the next spawn, and the relink is what removes it.
    let links: Vec<String> = state
        .identity_store
        .agent_identity_list_for_agent(def_id)
        .map_err(|e| format!("agent.account.switch: {e}"))?
        .into_iter()
        .filter(|l| is_link_of(provider, &l.provider))
        .map(|l| l.account_id)
        .collect();
    let label = account_label_in(to, accounts);
    let result = |status| AgentAccountSwitchResult { status, account_id: to.id.clone(), account_label: label.clone(), restarted: 0, failed: Vec::new() };
    if !links.is_empty() && links.iter().all(|a| *a == to.id) {
        set_pending(state, &blocks, None);
        // The change the agent was asked to prepare for isn't going to happen.
        crate::server::prep::cancel(state, def_id);
        return Ok(result(AccountSwitchStatus::Unchanged));
    }
    if is_asked(state, actor, def_id, &blocks, to, &label, when) {
        let prep = prep_of(state, actor, def_id, &blocks, to, &label, when);
        let (s, actor_c, def, to_id) = (state.clone(), actor.to_string(), def_id.to_string(), to.id.clone());
        let now = when == AccountSwitchWhen::Now;
        // The window first, then the choice it waits on: `apply_pending` skips an agent in a window, so
        // a refresh between the two can't apply the choice before the agent was asked. The choice is
        // written inside `open_with`, before the window can end: written after, it could outlive a window
        // that had already settled and be applied a second time.
        crate::server::prep::open_with(state, prep, Box::new(move |how| settle(&s, &actor_c, &def, &to_id, now || how == crate::server::prep::How::PersonSaidNow)), || {
            set_pending(state, &blocks, Some((&to.id, actor)));
        });
        return Ok(result(AccountSwitchStatus::Preparing));
    }
    if when == AccountSwitchWhen::AfterTurn && blocks.iter().any(|b| busy(state, &b.oid)) {
        set_pending(state, &blocks, Some((&to.id, actor)));
        return Ok(result(AccountSwitchStatus::Queued));
    }
    Ok(apply(state, actor, def_id, to, provider, &blocks, accounts, when == AccountSwitchWhen::Now))
}

/// Whether the agent is asked to prepare before this switch (`server::prep`): a switch already waiting on
/// its window is the window's, a failover never asks (AgentMux acts because the account failed, and the
/// agent can seldom answer), and any other agent is asked when it has something to lose.
fn is_asked(state: &AppState, actor: &str, def_id: &str, blocks: &[Block], to: &IdentityAccount, label: &str, when: AccountSwitchWhen) -> bool {
    if super::failover::is_actor(actor) || super::merge::is_actor(actor) || blocks.is_empty() {
        return false;
    }
    crate::server::prep::is_open(def_id) || crate::server::prep::decide(state, &prep_of(state, actor, def_id, blocks, to, label, when)) == crate::server::prep::Decision::Ask
}

fn prep_of(state: &AppState, actor: &str, def_id: &str, blocks: &[Block], to: &IdentityAccount, label: &str, when: AccountSwitchWhen) -> crate::server::prep::Prep {
    crate::server::prep::Prep {
        def_id: def_id.to_string(),
        agent_name: blocks.first().map(|b| agent_name(&state.mstore, b)).unwrap_or_default(),
        blocks: blocks.iter().map(|b| b.oid.clone()).collect(),
        action: "account_switch",
        target: to.id.clone(),
        what: format!("move you to the account {label}"),
        actor: actor.to_string(),
        cuts_turn: when == AccountSwitchWhen::Now,
    }
}

/// What a switch does when its window ends: as it would have without one. A turn still running waits for
/// its end, unless the switch ends turns (`now`: the caller said `when: now`, or the person pressed
/// "Switch now"). BLOCKING.
fn settle(state: &AppState, actor: &str, def_id: &str, account_id: &str, now: bool) {
    let blocks = open_panes(state, def_id);
    // The account is read again: it may have signed out or gone in the window.
    let Some((to, provider, accounts)) = receiving(state, def_id, account_id) else {
        tracing::info!(def_id = %def_id, "agent.account.switch: a prepared switch was dropped, its account is gone or signed out");
        set_pending(state, &blocks, None);
        return;
    };
    if !now && blocks.iter().any(|b| busy(state, &b.oid)) {
        // Still queued in the panes' meta: `apply_pending` runs it when the turn ends.
        set_pending(state, &blocks, Some((&to.id, actor)));
        return;
    }
    apply(state, actor, def_id, &to, &provider, &blocks, &accounts, now);
}

/// The account `account_id` as it is now, when it can take an agent: it, its provider and the provider's accounts.
pub(super) fn receiving(state: &AppState, def_id: &str, account_id: &str) -> Option<(IdentityAccount, String, Vec<IdentityAccount>)> {
    let provider = agent_provider(state, def_id)?;
    let all: Vec<IdentityAccount> = super::fresh::identity_list(state).unwrap_or_default();
    let to = all.iter().find(|a| a.id == account_id && can_receive(&a.status) && serves(&provider, a))?.clone();
    // A switch that waited for a turn or a window to end meets the rules of a key again: the agent may have moved since.
    if super::key_account::is_key(&to) && super::key_account::can_take_a_key(state, def_id).is_err() {
        return None;
    }
    let same_provider = all.into_iter().filter(|a| serves(&provider, a)).collect();
    Some((to, provider, same_provider))
}

/// The provider the agent `def_id` launches on: its own, or its bundle's when it has none.
fn agent_provider(state: &AppState, def_id: &str) -> Option<String> {
    let defs = state.mstore.agent_def_list().ok()?;
    defs.into_iter().find(|d| d.id == def_id).map(|d| canonical(&state.mstore.resolve_effective_provider_id(&d)))
}

/// Clear the chip's countdown from panes whose window is gone: srv restarted in it, so the choice it
/// waited on is applied by `apply_pending` from the pane's own meta, without a window.
fn clear_stale_prep(state: &AppState) {
    for pane in tab_blocks(&state.mstore).iter().filter(|b| b.meta.get(crate::server::prep::META_PREP).is_some_and(|v| !v.is_null())) {
        if !crate::server::prep::is_open(&obj::meta_get_string(&pane.meta, "agentId", "")) {
            crate::server::prep::set_block_meta(state, &[pane.oid.as_str()], &[(crate::server::prep::META_PREP, serde_json::Value::Null)]);
        }
    }
}

/// Apply each queued switch whose agent has no pane in a turn. Runs with every
/// episode refresh (a turn ending pokes it). BLOCKING.
pub(super) fn apply_pending(state: &AppState) {
    clear_stale_prep(state);
    let panes: Vec<Block> = tab_blocks(&state.mstore).into_iter().filter(|b| b.meta.get(META_PENDING_ACCOUNT).is_some_and(|v| v.is_string())).collect();
    let mut done = std::collections::HashSet::new();
    for first in &panes {
        let def_id = obj::meta_get_string(&first.meta, "agentId", "");
        let account_id = obj::meta_get_string(&first.meta, META_PENDING_ACCOUNT, "");
        let by = obj::meta_get_string(&first.meta, META_PENDING_BY, "operator");
        // An agent in its window is applied by the window, which also carries what it left.
        if def_id.is_empty() || crate::server::prep::is_open(&def_id) || !done.insert(def_id.clone()) {
            continue;
        }
        let blocks = open_panes(state, &def_id);
        // A move AgentMux queued by itself before container agents had a sign-in of their own is not carried out now: the
        // agent stays where it is. A person's or a lead's queued move still is.
        if (super::failover::is_actor(&by) || super::merge::is_actor(&by)) && runs_in_container(state, &def_id) {
            tracing::info!(def_id = %def_id, "agent.account.switch: a queued automatic move of a container agent was dropped");
            set_pending(state, &blocks, None);
            continue;
        }
        if blocks.iter().any(|b| busy(state, &b.oid)) {
            continue;
        }
        let Some((to, provider, accounts)) = receiving(state, &def_id, &account_id) else {
            tracing::info!(def_id = %def_id, "agent.account.switch: a queued switch was dropped, its account is gone or signed out");
            set_pending(state, &blocks, None);
            continue;
        };
        if let Some(why) = super::failover::is_actor(&by).then(|| dropped_failover(state, &def_id, &to, &provider, &accounts)).flatten() {
            tracing::info!(def_id = %def_id, "agent.account.switch: a queued failover was dropped, {why}");
            set_pending(state, &blocks, None);
            continue;
        }
        apply(state, &by, &def_id, &to, &provider, &blocks, &accounts, false);
    }
}

/// Why a failover queued under a turn is not to be made after all, looked at again before it is: the account the agent is
/// on can run it again (and other agents may then move to that account once more), or the one it would go to no longer can.
fn dropped_failover(state: &AppState, def_id: &str, to: &IdentityAccount, provider: &str, accounts: &[IdentityAccount]) -> Option<&'static str> {
    let blocked = crate::server::app_api::agent_spawn::account_blocks(state, accounts);
    let def = state.mstore.agent_def_list().ok().and_then(|defs| defs.into_iter().find(|d| d.id == def_id));
    let links = def.map(|def| crate::identity::resolver::effective_identity_links(&state.mstore, &state.identity_store, &def).unwrap_or_default());
    let on: Vec<&IdentityAccount> =
        links.unwrap_or_default().iter().filter(|l| is_link_of(provider, &l.provider)).filter_map(|l| accounts.iter().find(|a| a.id == l.account_id)).collect();
    if !on.is_empty() && on.iter().all(|a| !blocked.contains_key(&a.id) && can_receive(&a.status)) {
        on.iter().for_each(|a| super::failover::forget_left(&a.id));
        return Some("the account it is on can run it again");
    }
    (super::failover::is_never(to) || blocked.contains_key(&to.id)).then_some("the account it would go to can't take it now")
}

#[cfg(test)]
mod actor_tests {
    use super::actor_named;

    #[test]
    fn an_agent_is_named_with_its_prefix_whatever_it_is_called() {
        assert_eq!(actor_named(""), "operator");
        assert_eq!(actor_named("wren"), "agent:wren");
        assert_eq!(actor_named("operator"), "agent:operator");
        assert_eq!(actor_named("failover"), "agent:failover");
        assert_ne!(actor_named("operator"), actor_named(""));
    }
}

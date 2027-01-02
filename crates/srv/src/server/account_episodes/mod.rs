// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One notice per account episode, and the move to another account
//! (`docs/specs/SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md` §6).
//!
//! An **episode** is every agent pane that is `limited` or `signed_out` on one
//! account (`agent_state::unavailable_of_block`, which reads the account its
//! run launched on through `run_accounts_of_block`), from the first until none
//! is: the reset passed, the agents moved, or they recovered. srv keeps them
//! in memory ([`machine::Episodes`]) and rebuilds them from block meta on
//! start; a failure stored before the start is the episode rebuilt, not news.
//!
//! **What follows** from an episode:
//! - the `accountavailability` event when it opens, changes or closes (`ok`),
//!   and `identity.account.availability` for the open ones, which the Kanban
//!   and Swarm strips show with the move action;
//! - one OS toast (`NotifyKind::AccountUnavailable`) for a sign-in problem or
//!   a weekly (or unknown) limit, never for a session limit, and no per-pane
//!   `AgentCrashed` or "finished" toast for a pane it covers ([`covers_block`]);
//! - one `[AgentMux]` note to the agent that requested each task a newly
//!   blocked agent holds. A worker's leader already hears from
//!   `backend::worker_notes`.
//!
//! An agent that hits a usage limit moves by itself to an account with quota after its turn
//! ([`failover`]); so do the agents of a login that expired, to a valid login of the same account
//! first, and the one that was mid-turn carries on ([`login_expiry`]).
//!
//! `identity.account.move_agents` ([`moves`]) links an episode's idle agents
//! to another signed-in account of the same provider and restarts their
//! panes; any link change clears the failure its old account caused
//! ([`failed_panes`], [`after_rebind`]), and a sign-in that proves an
//! account works clears its panes' "signed out" ([`after_sign_in`]).

mod accounts;
mod conversations;
mod early_lift;
pub(crate) mod clear_stale;
pub mod failover;
mod login_expiry;
mod login_recheck;
mod fresh;
mod key_account;
mod link_unlinked;
mod machine;
mod merge;
mod moves;
mod put_right;
mod resume;
mod switch;
mod switch_error;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::agents::failure::FailureClass;
use crate::backend::agent_state::{self, failure_of_block, run_accounts_of_block, AgentState};
use crate::backend::eventbus::EventBus;
use crate::backend::mps::MuxEvent;
use crate::backend::obj::{self, Block, Tab};
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{NoArgsReq, COMMAND_IDENTITY_ACCOUNT_AVAILABILITY, COMMAND_IDENTITY_ACCOUNT_USAGE, COMMAND_AGENT_ACCOUNT_SWITCH, COMMAND_IDENTITY_ACCOUNT_MOVE_AGENTS, COMMAND_IDENTITY_ACCOUNT_SET_FAILOVER, COMMAND_IDENTITY_ACCOUNT_SIGNED_IN};
use crate::backend::spawn_env::run_account::stored_failure_is_the_accounts;
use crate::backend::storage::store::Store;
use crate::server::AppState;

use machine::{BlockedPane, Effect, Episode, Episodes};
use put_right::FailedPane;
use resume::{Failed, FailedReason};

pub use put_right::failed_panes;
pub(crate) use put_right::{after_route_change, process_runs};

pub use crate::backend::account_availability::{
    AccountAvailabilityEvent, AccountEpisodeAgent, AccountEpisodeTask,
};
pub use switch::refresh_linked_auth_env;

/// How often the episodes are rebuilt without a prompt: a reset passing
/// changes them with no event.
const TICK: Duration = Duration::from_secs(15);
/// After a failure or a turn end, how long to wait for the other to land.
const SETTLE: Duration = Duration::from_millis(1_500);

/// An account the agents can move to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AccountMoveCandidate {
    pub account_id: String,
    pub label: String,
    /// Its last known sign-in status (`valid`, `ok`, `unknown`, …).
    pub status: String,
}

/// One account's episode, as `identity.account.availability` lists it for the
/// operator's windows and for agents. The label never goes in a toast or an
/// event; it reaches another machine only through the proven `identity.accounts`
/// remote operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AccountAvailability {
    pub account_id: String,
    pub account_label: String,
    pub provider: String,
    #[ts(type = r#""limited" | "signed_out" | "ok""#)]
    pub state: String,
    /// When the last of its limits lifts (unix ms), when known.
    #[ts(type = "number | null")]
    pub resets_at_ms: Option<u64>,
    /// The provider's name for that limit's window (`five_hour`, `seven_day`, …).
    pub limit_window: Option<String>,
    /// When the episode opened (unix ms).
    #[ts(type = "number")]
    pub since_ms: u64,
    pub agents: Vec<AccountEpisodeAgent>,
    pub tasks: Vec<AccountEpisodeTask>,
    /// Where the agents can move, the first valid one first.
    pub candidates: Vec<AccountMoveCandidate>,
    /// The agents it covers, by definition id and by pane, so a view can tell
    /// whether a task's holder is in it without another call (the Kanban's
    /// Needs-you count, which counts an episode once, not each holder).
    pub agent_ids: Vec<String>,
    pub block_ids: Vec<String>,
}

impl From<AccountAvailability> for AccountAvailabilityEvent {
    fn from(a: AccountAvailability) -> Self {
        AccountAvailabilityEvent { account_id: a.account_id, provider: a.provider, state: a.state, resets_at_ms: a.resets_at_ms, agents: a.agents, tasks: a.tasks }
    }
}

/// `identity.account.availability`: the open episodes. Open to agents (spec §4.4): it names
/// accounts and their limits, never a credential.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct IdentityAccountAvailabilityResult {
    pub episodes: Vec<AccountAvailability>,
}

/// `identity.account.signed_in`: the window's sign-in to this account
/// completed and its CLI confirmed the credential (#2237).
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct IdentityAccountSignedInReq {
    pub account_id: String,
}

/// `identity.account.signed_in`: how many of the account's panes stopped
/// being signed out.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct IdentityAccountSignedInResult {
    pub cleared: u32,
}

use failover::IdentityAccountSetFailoverReq;
use moves::IdentityAccountMoveAgentsReq;
pub(crate) use accounts::IdentityAccountsResult;
pub(crate) use conversations::seed as conversation_to_resume;
pub(crate) use key_account::{is_bad_key, key_passed};
pub(crate) use switch_error::{SwitchError, SwitchRefusal};
pub(crate) use switch::{is_all_limited, AccountSwitchAllResult, AccountSwitchWhen, AgentAccountSwitchReq, AgentAccountSwitchResult};

struct Runtime {
    state: AppState,
    episodes: Mutex<Episodes>,
    wake: tokio::sync::Notify,
}

static RUNTIME: OnceLock<Runtime> = OnceLock::new();

/// The pane and the turn's start, from a published agent turn that **completed**: only a completed turn ran to the end
/// on the account the pane moved to, so only it ends a move notice (a cancelled or exited turn did not). AgentMux's own
/// hidden turns (the memory reinjection) are nobody's move.
fn completed_turn(data: Option<&serde_json::Value>) -> Option<(String, u64)> {
    let d = data?;
    if d.get("end").and_then(|e| e.as_str()) != Some("completed") {
        return None;
    }
    if d.pointer("/trigger/kind").and_then(|k| k.as_str()) == Some("system") {
        return None;
    }
    Some((d.get("block_id")?.as_str()?.to_string(), d.get("started_at_ms").and_then(|s| s.as_u64()).unwrap_or(0)))
}

/// Start following the episodes. Call once at startup.
pub fn install(state: AppState) {
    crate::identity::sign_in_hook::set_after_sign_in(after_sign_in);
    // An agent that was moved off a limited account may go back once a turn has run on it.
    crate::backend::limit_evidence::set_on_clean_turn(|account| failover::worked(account, agentmux_common::time::now_ms_u64()));
    crate::backend::limit_wake::set_person_waits(|block_id| crate::server::person_hold::kept_count(block_id) > 0);
    crate::backend::account_availability::set_covers_block(covers_block);
    let baseline = baseline(&state.mstore);
    let broker = state.broker.clone();
    let sign_in_watch = (state.fs_watch_pool.clone(), state.id_store.clone(), state.identity_store.clone());
    // The account homes a running agent is bound to: the sign-in reconcile releases a
    // materialized file whose last run ended (SPEC_HARNESS_SIGN_IN_ENCRYPTED_AT_REST_2026_12_13.md).
    let in_use_state = state.clone();
    let in_use: crate::identity::sign_in_watch::InUse = Arc::new(move || {
        let mut dirs = std::collections::HashSet::new();
        for uid in crate::server::agent_lifecycle::running_agent_ids(&in_use_state) {
            if let Ok(Some(instance)) = in_use_state.mstore.instance_get(&uid) {
                if let Some(dir) = crate::identity::resolver::inject::bound_oauth_config_dir(
                    &in_use_state.mstore,
                    &in_use_state.id_store,
                    &in_use_state.identity_store,
                    &instance,
                ) {
                    dirs.insert(dir.to_string_lossy().to_string());
                }
            }
        }
        dirs
    });
    // Put back sealed anything a crash left materialized before anything starts.
    let swept = crate::identity::signin_seal::sweep_startup(&state.identity_store);
    if swept > 0 {
        tracing::info!(files = swept, "sign-in: swept materialized files left by a previous run");
    }
    // A move a pane already lived through under the previous client is cleared before anything reads it.
    switch::migrate_completed_moves(&state);
    if RUNTIME.set(Runtime { state, episodes: Mutex::new(Episodes::new(baseline)), wake: tokio::sync::Notify::new() }).is_err() {
        return;
    }
    // A move notice ends with the pane's first completed turn on the new account ([`switch::clear_move_after_turn`]):
    // the observer only queues, since it runs under the broker's locks; the task writes the meta off them.
    let (turns_tx, mut turns_rx) = tokio::sync::mpsc::unbounded_channel::<(String, u64)>();
    // Observers run inside `Broker::publish`, under its locks: only a poke.
    broker.add_observer(Arc::new(move |ev: &MuxEvent| {
        if ev.event == crate::backend::mps::EVENT_AGENT_TURN {
            if let Some(turn) = completed_turn(ev.data.as_ref()) {
                let _ = turns_tx.send(turn);
            }
        }
        if ev.event == crate::backend::mps::EVENT_AGENT_FAILURE || ev.event == crate::backend::mps::EVENT_AGENT_TURN {
            refresh_soon();
        }
    }));
    if tokio::runtime::Handle::try_current().is_err() {
        return;
    }
    tokio::spawn(async move {
        while let Some((block_id, started_at_ms)) = turns_rx.recv().await {
            let Some(rt) = RUNTIME.get() else { return };
            let state = rt.state.clone();
            let _ = tokio::task::spawn_blocking(move || switch::clear_move_after_turn(&state, &block_id, started_at_ms)).await;
        }
    });
    // The copies of the host's login that an earlier version staged for containers: nothing uses them, so they go.
    tokio::task::spawn_blocking(crate::backend::container::own_login::remove_old_staging);
    crate::identity::sign_in_watch::start(sign_in_watch.0, sign_in_watch.1, sign_in_watch.2, in_use);
    tokio::spawn(async {
        let Some(rt) = RUNTIME.get() else { return };
        loop {
            tokio::select! {
                _ = tokio::time::sleep(TICK) => {}
                _ = rt.wake.notified() => tokio::time::sleep(SETTLE).await,
            }
            let _ = tokio::task::spawn_blocking(refresh).await;
        }
    });
}

/// `agent.account.switch` for a caller that is not on the RPC engine (the `Identity` tool's HTTP
/// route). `caller` is the agent's slug. Runs off the async workers.
pub(crate) async fn switch_account(state: AppState, caller: String, req: AgentAccountSwitchReq) -> Result<AgentAccountSwitchResult, SwitchError> {
    tokio::task::spawn_blocking(move || switch::switch(&state, &caller, &req)).await.map_err(|e| SwitchError::new(SwitchRefusal::Failed, e.to_string()))?
}

/// `Identity` `switch` with the agent `all limited`. `caller` is the agent's slug. Runs off the async workers.
pub(crate) async fn switch_all_limited(state: AppState, caller: String, req: AgentAccountSwitchReq) -> Result<AccountSwitchAllResult, String> {
    tokio::task::spawn_blocking(move || switch::switch_all_limited(&state, &caller, &req)).await.map_err(|e| e.to_string())?
}

/// `identity.accounts`: every signed-in account here with its stable id and quota. Runs off the async workers.
pub(crate) async fn identity_accounts(state: AppState) -> Result<IdentityAccountsResult, String> {
    tokio::task::spawn_blocking(move || accounts::accounts(&state, agentmux_common::time::now_ms_u64())).await.map_err(|e| e.to_string())?
}

/// Rebuild the episodes soon (a failure, a turn end, a rebind).
pub(crate) fn refresh_soon() {
    if let Some(rt) = RUNTIME.get() {
        rt.wake.notify_one();
    }
}

/// Rebuild the episodes now and act on what changed. BLOCKING (store reads).
fn refresh() {
    let Some(rt) = RUNTIME.get() else { return };
    let now = agentmux_common::time::now_ms_u64();
    let panes = scan(&rt.state, now);
    let effects = rt.episodes.lock().unwrap_or_else(|e| e.into_inner()).update(panes.clone(), now);
    for effect in effects {
        apply(&rt.state, effect);
    }
    switch::apply_pending(&rt.state);
    merge::run(&rt.state);
    failover::run(&rt.state, &panes);
    login_expiry::run(&rt.state, &panes);
    login_recheck::run(&rt.state, &panes);
    early_lift::run(&rt.state, &panes);
    crate::identity::credential_watch::check(&rt.state.id_store, &rt.state.identity_store, Some(&rt.state.broker));
}

/// The failure kinds an episode is made of: a usage limit or a refused sign-in.
fn blocking_failure(block: &Block) -> Option<agent_state::StoredFailure> {
    // A route out of credits is no account's limit: no account moves or wakes for it (`backend::route_credits`).
    failure_of_block(block)
        .filter(|f| matches!(f.code, FailureClass::UsageLimit | FailureClass::Auth) && f.title != crate::agents::failure::ROUTE_CREDITS_TITLE)
        // A container agent's own sign-in is no mark against the host's account (`agent_state::counts_against_account`).
        .filter(|f| agent_state::counts_against_account(block, f))
}

fn signature(f: &agent_state::StoredFailure) -> String {
    format!("{:?}|{:?}|{}", f.code, f.resets_at_ms, f.title)
}

/// Every pane in a tab, and every parked agent block: one in no tab whose agent keeps running with
/// no pane showing it. Its limit or sign-in refusal is as much an episode as a shown pane's.
pub(super) fn tab_blocks(mstore: &Store) -> Vec<Block> {
    let Ok(tabs) = mstore.get_all::<Tab>() else {
        return Vec::new();
    };
    let mut out: Vec<Block> = tabs.iter().flat_map(|t| t.blockids.iter()).filter_map(|id| mstore.get::<Block>(id).ok().flatten()).collect();
    let parked = mstore.get_all::<Block>().unwrap_or_default().into_iter().filter(|b| obj::meta_get_bool(&b.meta, crate::persist_subscriber::parked::PARKED_META_KEY, false));
    out.extend(parked);
    out
}

/// The failures already stored when srv starts, whether or not their panes
/// have a controller yet.
fn baseline(mstore: &Store) -> HashMap<String, String> {
    tab_blocks(mstore).into_iter().filter_map(|b| blocking_failure(&b).map(|f| (b.oid.clone(), signature(&f)))).collect()
}

/// `p` canonical, or as given when it isn't a known provider.
fn canonical(provider: &str) -> String {
    match crate::backend::providers::resolve_provider_alias(provider) {
        "" => provider.to_lowercase(),
        c => c.to_string(),
    }
}

fn agent_name(mstore: &Store, block: &Block) -> String {
    let name = obj::meta_get_string(&block.meta, "agentName", "");
    if !name.trim().is_empty() {
        return name;
    }
    let def_id = obj::meta_get_string(&block.meta, "agentId", "");
    mstore
        .agent_def_list()
        .ok()
        .and_then(|defs| defs.into_iter().find(|d| d.id == def_id))
        .map(|d| d.name)
        .unwrap_or(def_id)
}

/// The pane's account and state while its stored failure keeps it in an
/// episode: a usage limit whose reset (if known) hasn't passed, or a refused
/// sign-in, on an account. Read from the stored failure, not the live state:
/// a retry turn shows the pane `working` for a moment, and that must not
/// close its episode and open a new one with a second toast when the turn
/// fails again. Only a clean turn, a rebind or the reset clears it.
fn membership(identity: &Store, block: &Block, failure: &agent_state::StoredFailure, now_ms: u64) -> Option<(String, AgentState)> {
    let state = match failure.code {
        FailureClass::UsageLimit if failure.resets_at_ms.is_none_or(|r| r > now_ms) => AgentState::Limited,
        FailureClass::Auth => AgentState::SignedOut,
        _ => return None,
    };
    let account = run_accounts_of_block(identity, block).into_iter().next()?;
    // A pane on an API key is in no episode: nothing moves an agent off or onto a key but a person's choice, and its
    // failure (a rejected key, no credit, the daily cap) stands on the pane, with its own toast.
    if identity.identity_get(&account).ok().flatten().is_some_and(|a| key_account::is_key(&a)) {
        return None;
    }
    Some((account, state))
}

/// Every agent pane whose stored failure puts it in an account's episode now.
fn scan(state: &AppState, now_ms: u64) -> Vec<BlockedPane> {
    let accounts = state.id_store.identity_list(None).unwrap_or_default();
    let mut out = Vec::new();
    for block in tab_blocks(&state.mstore) {
        let Some(failure) = blocking_failure(&block) else { continue };
        let Some((account_id, pane_state)) = membership(&state.identity_store, &block, &failure, now_ms) else { continue };
        let provider = accounts
            .iter()
            .find(|a| a.id == account_id)
            .map(|a| a.provider.clone())
            .unwrap_or_else(|| obj::meta_get_string(&block.meta, "agentProvider", ""));
        let limit_window = block
            .meta
            .get(crate::backend::blockcontroller::core::META_LAST_FAILURE)
            .and_then(|f| f.get("limitWindow"))
            .and_then(|w| w.as_str())
            .map(str::to_string);
        out.push(BlockedPane {
            agent_id: obj::meta_get_string(&block.meta, "agentId", ""),
            agent_name: agent_name(&state.mstore, &block),
            block_id: block.oid.clone(),
            account_id,
            provider: canonical(&provider),
            state: pane_state,
            resets_at_ms: failure.resets_at_ms,
            limit_window,
            signature: signature(&failure),
        });
    }
    out
}

/// Whether an account episode speaks for this pane's failure, so its own
/// `AgentCrashed` or "finished" toast is left out (spec §6.2): its stored
/// failure is a usage limit that hasn't reset or a refused sign-in, on an
/// account. A pane with no account keeps its own toast. BLOCKING.
pub fn covers_block(block_id: &str) -> bool {
    let Some(rt) = RUNTIME.get() else { return false };
    covers(&rt.state.mstore, &rt.state.identity_store, block_id, agentmux_common::time::now_ms_u64())
}

/// [`covers_block`] against these stores at `now_ms`.
fn covers(mstore: &Store, identity: &Store, block_id: &str, now_ms: u64) -> bool {
    let Some(block) = mstore.get::<Block>(block_id).ok().flatten() else { return false };
    blocking_failure(&block).is_some_and(|f| membership(identity, &block, &f, now_ms).is_some())
}

/// The toast's key for an account: its group, and the id it is taken down by.
/// Hashed, so the account id isn't in the notification.
fn toast_key(account_id: &str) -> String {
    format!("account:{}", crate::backend::notify::policy::tag_for(account_id))
}

fn apply(state: &AppState, effect: Effect) {
    match effect {
        Effect::Changed(ep) => {
            tracing::info!(provider = %ep.provider, agents = ep.panes.len(), state = ep.state().as_str(), "account episode: changed");
            publish(state, AccountAvailabilityEvent::from(view(state, &ep)));
        }
        Effect::Closed { account_id, provider } => {
            tracing::info!(provider = %provider, "account episode: closed");
            let ok = AccountAvailabilityEvent {
                account_id: account_id.clone(),
                provider,
                state: "ok".to_string(),
                resets_at_ms: None,
                agents: Vec::new(),
                tasks: Vec::new(),
            };
            publish(state, ok);
            if let Some(router) = crate::backend::notify::router::get(&state.broker) {
                router.resolve(&toast_key(&account_id), crate::backend::notify::policy::Family::Account);
            }
        }
        Effect::Toast(ep) => match crate::backend::notify::router::get(&state.broker) {
            Some(router) => router.account_unavailable(&toast_key(&ep.account_id), machine::toast_body(&ep)),
            None => tracing::info!("account episode: no notification router yet (no window connected); the strip shows it"),
        },
        Effect::Announce { episode, panes } => announce(state, &episode.account_id, &panes),
    }
}

fn publish(state: &AppState, payload: AccountAvailabilityEvent) {
    state.broker.publish_event::<crate::backend::mps_events::AccountAvailability>(&payload, vec![], 0);
}

fn label_of(state: &AppState, account_id: &str) -> String {
    let all = state.id_store.identity_list(None).unwrap_or_default();
    all.iter()
        .find(|a| a.id == account_id)
        .map(|a| crate::server::app_api::agent_spawn::account_label_in(a, &all))
        .unwrap_or_else(|| "an account no longer in AgentMux".to_string())
}

/// The claimed or blocked tasks each of `block_ids` holds, by block, and who
/// requested each one.
fn held_tasks(state: &AppState, block_ids: &[&str]) -> HashMap<String, Vec<(AccountEpisodeTask, String)>> {
    use crate::backend::storage::work_board::requested;
    use crate::backend::storage::work_queue::work_state;
    let regs = state.reactive_handler.list_agents();
    let now = agentmux_common::time::now_ms();
    let tasks = state
        .work_store
        .work_board_list(now - crate::backend::kanban::FINISHED_WINDOW_MS, 500, now)
        .unwrap_or_default();
    let mut out: HashMap<String, Vec<(AccountEpisodeTask, String)>> = HashMap::new();
    for t in tasks.iter().filter(|t| t.item.state == work_state::CLAIMED || t.item.state == work_state::BLOCKED) {
        let holder = regs.iter().find(|r| {
            if t.item.claimed_by_uid.is_empty() {
                !t.item.claimed_by.is_empty() && r.agent_id.eq_ignore_ascii_case(&t.item.claimed_by)
            } else {
                r.uid.as_deref() == Some(t.item.claimed_by_uid.as_str())
            }
        });
        let Some(holder) = holder.filter(|h| block_ids.contains(&h.block_id.as_str())) else { continue };
        let requester = if t.card.requested_by_kind == requested::AGENT && !t.card.requested_by.eq_ignore_ascii_case(&holder.agent_id) {
            t.card.requested_by.clone()
        } else {
            String::new()
        };
        let task = AccountEpisodeTask { id: t.item.id.clone(), number: t.card.num, task_ref: t.card.name(), title: t.item.title.clone() };
        out.entry(holder.block_id.clone()).or_default().push((task, requester));
    }
    out
}

/// What the strips and the event show for `ep`.
fn view(state: &AppState, ep: &Episode) -> AccountAvailability {
    let ids: Vec<&str> = ep.panes.iter().map(|p| p.block_id.as_str()).collect();
    let held = held_tasks(state, &ids);
    let mut tasks: Vec<AccountEpisodeTask> = ids.iter().flat_map(|b| held.get(*b).into_iter().flatten().map(|(t, _)| t.clone())).collect();
    tasks.sort_by_key(|t| t.number);
    tasks.dedup_by(|a, b| a.id == b.id);
    AccountAvailability {
        account_id: ep.account_id.clone(),
        account_label: label_of(state, &ep.account_id),
        provider: ep.provider.clone(),
        state: ep.state().as_str().to_string(),
        resets_at_ms: ep.resets_at_ms(),
        limit_window: ep.limit_window(),
        since_ms: ep.opened_at_ms,
        agents: ep
            .panes
            .iter()
            .map(|p| AccountEpisodeAgent { block_id: p.block_id.clone(), agent_id: p.agent_id.clone(), agent_name: p.agent_name.clone() })
            .collect(),
        tasks,
        candidates: moves::candidates(state, &ep.account_id, &ep.provider),
        agent_ids: {
            let mut ids: Vec<String> = ep.panes.iter().map(|p| p.agent_id.clone()).filter(|a| !a.is_empty()).collect();
            ids.sort();
            ids.dedup();
            ids
        },
        block_ids: ep.panes.iter().map(|p| p.block_id.clone()).collect(),
    }
}

/// For each requester of a task the newly blocked `panes` hold: the panes,
/// and the refs of that requester's tasks each one holds.
fn requester_items(state: &AppState, panes: &[BlockedPane]) -> std::collections::BTreeMap<String, Vec<(BlockedPane, Vec<String>)>> {
    let ids: Vec<&str> = panes.iter().map(|p| p.block_id.as_str()).collect();
    let held = held_tasks(state, &ids);
    let mut out: std::collections::BTreeMap<String, Vec<(BlockedPane, Vec<String>)>> = Default::default();
    for pane in panes {
        let mut by_requester: std::collections::BTreeMap<String, Vec<(i64, String)>> = Default::default();
        for (task, requester) in held.get(&pane.block_id).into_iter().flatten() {
            if !requester.is_empty() {
                by_requester.entry(requester.clone()).or_default().push((task.number, task.task_ref.clone()));
            }
        }
        for (requester, mut held) in by_requester {
            held.sort_unstable();
            out.entry(requester).or_default().push((pane.clone(), held.into_iter().map(|(_, r)| r).collect()));
        }
    }
    out
}

/// The notes to send for the newly blocked `panes` of `account_id`'s episode:
/// one per requester per episode (spec §6.2), naming each of its agents and
/// tasks. A requester already told in this episode gets nothing more when
/// another agent joins: the strip shows the rest.
fn requester_notes(state: &AppState, episodes: &Mutex<Episodes>, account_id: &str, panes: &[BlockedPane]) -> Vec<(String, String)> {
    let items = requester_items(state, panes);
    let fresh = episodes.lock().unwrap_or_else(|e| e.into_inner()).first_notes(account_id, items.keys().cloned());
    items
        .into_iter()
        .filter(|(requester, _)| fresh.contains(requester))
        .map(|(requester, items)| {
            let refs: Vec<(&BlockedPane, &[String])> = items.iter().map(|(p, n)| (p, n.as_slice())).collect();
            let text = format!("[AgentMux] {}", crate::backend::reactive::sanitize::quote_in_system_note(&machine::leader_note(&refs)));
            (requester, text)
        })
        .collect()
}

fn announce(state: &AppState, account_id: &str, panes: &[BlockedPane]) {
    let Some(rt) = RUNTIME.get() else { return };
    for (requester, text) in requester_notes(state, &rt.episodes, account_id, panes) {
        if let Err(e) = state.reactive_handler.deliver_system_note(&requester, &text) {
            tracing::info!(requester = %requester, error = %e, "account episode: requester note not delivered");
        }
    }
}

/// The open episodes, as the strips show them. BLOCKING.
fn availability(state: &AppState) -> IdentityAccountAvailabilityResult {
    let open: Vec<Episode> = match RUNTIME.get() {
        Some(rt) => rt.episodes.lock().unwrap_or_else(|e| e.into_inner()).list().cloned().collect(),
        None => Vec::new(),
    };
    let shown: Vec<String> = open.iter().map(|ep| ep.account_id.clone()).collect();
    let mut episodes: Vec<AccountAvailability> = open.iter().map(|ep| view(state, ep)).collect();
    episodes.extend(login_expiry::rows(state, &shown));
    IdentityAccountAvailabilityResult { episodes }
}

/// An agent was linked to `account_id` (spec §6.3, "on rebind"): clear the
/// stored failure of each of `before` ([`failed_panes`]) that account didn't
/// cause, then wake held messages and the episodes. Returns how many
/// were cleared.
pub fn after_rebind(mstore: &Arc<Store>, identity: &Store, event_bus: &Arc<EventBus>, before: Vec<FailedPane>, account_id: &str) -> usize {
    after_rebind_telling(mstore, identity, event_bus, before, account_id, false)
}

/// [`after_rebind`], and with `tell` set the agents whose last turn failed on the old login are told they are
/// signed in ([`resume::start`]). Set it only when the new login is known to work: a move to an account the
/// choice found valid, or a key that just passed its check. Not for an unlink (no account at all) or a key
/// nobody has checked, whose next turn could fail again.
pub fn after_rebind_telling(mstore: &Arc<Store>, identity: &Store, event_bus: &Arc<EventBus>, before: Vec<FailedPane>, account_id: &str, tell: bool) -> usize {
    let (cleared, signed_out) = rebind_clearing(mstore, identity, event_bus, before, account_id, tell);
    resume::start(signed_out, agentmux_common::time::now_ms());
    cleared
}

/// [`after_rebind_telling`] without the telling: how many failures were cleared, and the panes among them (with
/// `tell` set) whose last turn failed on the login, for the caller to pass to [`resume::start`] once the pane is
/// running on the new account. A move restarts its panes after the relink, so telling at the relink would reach
/// the old process, still on the expired login.
pub(super) fn rebind_clearing(mstore: &Arc<Store>, identity: &Store, event_bus: &Arc<EventBus>, before: Vec<FailedPane>, account_id: &str, tell: bool) -> (usize, Vec<Failed>) {
    let mut cleared = 0;
    let mut signed_out = Vec::new();
    let linked = !account_id.is_empty();
    let key = given_to_containers(identity, account_id);
    for FailedPane { block_id, accounts, own_link } in before {
        // Only a failure [`failed_panes`] picks by itself goes: a pane picked for its mark keeps any other one.
        let block = mstore.get::<Block>(&block_id).ok().flatten();
        let clear_mark = linked && (key || block.as_ref().is_none_or(|b| crate::backend::container::container_of_meta(&b.meta).is_none()));
        let failure = block.filter(stored_failure_is_the_accounts);
        let failure = failure.and_then(|b| failure_of_block(&b).map(|f| (agent_state::counts_against_account(&b, &f), f)));
        // A failure of a run on this account stays: linking it again proves nothing. A send refused for want of
        // any account, and a launch that stopped at sign-in, ran on none, whatever the pane last ran on.
        let own = failure.as_ref().is_some_and(|(_, f)| f.title != crate::agents::failure::NO_ACCOUNT_LINKED_TITLE);
        if own && accounts.iter().any(|a| a == account_id) {
            continue;
        }
        let clear_failure = failure.is_some();
        // The agent now runs on a login that works: one whose last turn failed on the old login is told. Not a container's agent,
        // whose own sign-in no account of the host's proves, nor one that only uses its template's account.
        let tell = tell && own_link && !account_id.is_empty();
        if let Some((_, failure)) = failure.filter(|(on_the_login, f)| tell && *on_the_login && f.code == FailureClass::Auth) {
            signed_out.push(Failed {
                block_id: block_id.clone(),
                failed_at_ms: failure.at_ms,
                reason: FailedReason::from_title(&failure.title),
            });
        }
        if clear_pane_failure_and_mark(mstore, event_bus, &block_id, clear_failure, clear_mark) {
            cleared += 1;
        }
    }
    if cleared > 0 {
        tracing::info!(cleared, "account episode: a rebind cleared its old account's failures");
        after_clearing();
    }
    (cleared, signed_out)
}

/// Clear the stored failure when `clear_failure` is set and, when `clear_mark` is set (a working account link
/// or proven sign-in, not an unlink or an invalid key), the launch-blocked mark and time.
/// Broadcasts the block update and wakes held messages if anything was cleared.
pub(crate) fn clear_pane_failure_and_mark(
    store: &Store,
    event_bus: &EventBus,
    block_id: &str,
    clear_failure: bool,
    clear_mark: bool,
) -> bool {
    let Ok(block) = store.must_get::<Block>(block_id) else {
        return false;
    };
    let has_failure = clear_failure && block
        .meta
        .get(crate::backend::blockcontroller::core::META_LAST_FAILURE)
        .is_some_and(|v| !v.is_null());
    let has_mark = clear_mark
        && (block
            .meta
            .get(agent_state::LAUNCH_BLOCKED_META_KEY)
            .is_some_and(|v| !v.is_null())
            || block
                .meta
                .get(agent_state::LAUNCH_BLOCKED_AT_META_KEY)
                .is_some_and(|v| !v.is_null()));
    if !has_failure && !has_mark {
        return false;
    }
    if has_failure {
        crate::backend::limit_evidence::check_over(block_id);
    }

    let oref_str = format!("block:{}", block_id);
    let mut meta_update = crate::backend::obj::MetaMapType::new();
    if has_failure {
        meta_update.insert(
            crate::backend::blockcontroller::core::META_LAST_FAILURE.to_string(),
            serde_json::Value::Null,
        );
    }
    if has_mark {
        meta_update.insert(
            agent_state::LAUNCH_BLOCKED_META_KEY.to_string(),
            serde_json::Value::Null,
        );
        meta_update.insert(
            agent_state::LAUNCH_BLOCKED_AT_META_KEY.to_string(),
            serde_json::Value::Null,
        );
    }
    if let Err(e) = crate::backend::wcore::object_meta::update_object_meta(store, &oref_str, &meta_update) {
        tracing::warn!(block_id = %block_id, error = %e, "failed to clear auth failure/mark");
        return false;
    }

    crate::backend::reactive::start_wait::end(block_id);
    crate::backend::reactive::held_jekt_wake().notify_one();
    crate::backend::blockcontroller::core::broadcast_block_update(store, event_bus, block_id);
    true
}

/// Failures were cleared: replay what was held for those agents, and let the
/// episodes see that their panes left.
fn after_clearing() {
    crate::backend::reactive::held_jekt_wake().notify_one();
    refresh_soon();
}

/// `account_id`'s credentials were just proven good: a sign-in to it
/// completed, or a validate of it passed (#2237). A rebind to the same
/// account clears nothing ([`after_rebind`]), so without this its panes
/// stayed signed out until a turn ran. A token refresh isn't a proof and
/// doesn't call this. Runs off the async workers; does nothing before
/// [`install`].
pub fn after_sign_in(account_id: &str) {
    // The Supervisor tries a sign-in of this account again that a judge call had found unusable.
    crate::backend::supervisor::runner::sign_in_confirmed(account_id);
    let Some(rt) = RUNTIME.get() else { return };
    let account_id = account_id.to_string();
    let run = move || {
        resume::start(clear_signed_out_panes(&rt.state.mstore, &rt.state.identity_store, &rt.state.event_bus, &account_id), agentmux_common::time::now_ms());
        crate::server::restart_resume::sign_in_returned(&rt.state);
    };
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => drop(handle.spawn_blocking(run)),
        Err(_) => run(),
    }
}

/// Saving a new key value on an account lifts the refused sign-in stored on each pane
/// whose run was on `account_id`, without telling the agents they are signed in.
pub fn lift_refused_sign_in(account_id: &str) {
    let Some(rt) = RUNTIME.get() else { return };
    let account_id = account_id.to_string();
    let run = move || {
        clear_signed_out_panes(&rt.state.mstore, &rt.state.identity_store, &rt.state.event_bus, &account_id);
        crate::server::restart_resume::sign_in_returned(&rt.state);
    };
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => drop(handle.spawn_blocking(run)),
        Err(_) => run(),
    }
}

/// Clear the refused sign-in stored on each pane whose run was on
/// `account_id`, and the launch-stopped mark of each pane whose agent uses it
/// ([`uses_for_pane`]), then wake held messages and the episodes. A usage limit
/// stays: it ends at the reset or a move. Returns how many were cleared.
/// BLOCKING.
pub(crate) fn clear_signed_out(mstore: &Arc<Store>, identity: &Store, event_bus: &Arc<EventBus>, account_id: &str) -> usize {
    clear_signed_out_panes(mstore, identity, event_bus, account_id).len()
}

/// Whether `account_id` is the account `block`'s agent is linked to now for the pane's own provider, its template's link
/// included. A launch that stopped at sign-in ran on no account, so only this says whose sign-in answers its mark.
fn uses_for_pane(mstore: &Store, identity: &Store, block: &Block, account_id: &str) -> bool {
    linked_accounts(mstore, identity, block).iter().any(|a| a == account_id)
}

/// The accounts `block`'s agent is linked to now for the pane's own provider.
fn linked_accounts(mstore: &Store, identity: &Store, block: &Block) -> Vec<String> {
    let agent = obj::meta_get_string(&block.meta, "agentId", "");
    let provider = canonical(&obj::meta_get_string(&block.meta, "agentProvider", ""));
    let links = match mstore.agent_def_list().unwrap_or_default().into_iter().find(|d| d.id == agent) {
        Some(def) => crate::identity::resolver::effective_identity_links(mstore, identity, &def),
        None => identity.agent_identity_list_for_agent(&agent),
    };
    links.unwrap_or_default().into_iter().filter(|l| key_account::is_link_of(&provider, &l.provider)).map(|l| l.account_id).collect()
}

/// A container agent's sign-in in the pane `block_id` was confirmed: [`clear_signed_out_containers`], off the async
/// workers. Does nothing before [`install`].
pub(crate) fn after_container_sign_in(block_id: &str) {
    let Some(rt) = RUNTIME.get() else { return };
    let block_id = block_id.to_string();
    let run = move || {
        clear_signed_out_containers(&rt.state.mstore, &rt.state.identity_store, &rt.state.event_bus, &block_id);
    };
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => drop(handle.spawn_blocking(run)),
        Err(_) => run(),
    }
}

/// A container's sign-in reported the address of the account whose folder is `config_dir`.
pub(crate) fn after_container_address(config_dir: &str, email: &str) {
    let Some(rt) = RUNTIME.get() else { return };
    let (config_dir, email) = (config_dir.to_string(), email.to_string());
    let run = move || keep_address(&rt.state, &config_dir, &email);
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => drop(handle.spawn_blocking(run)),
        Err(_) => run(),
    }
}

/// An account never signed in on this computer has no address but the container's, and the pane's footer names it by
/// that. One that has an address keeps it. BLOCKING.
fn keep_address(state: &AppState, config_dir: &str, email: &str) {
    use crate::backend::storage::store::{IdentityAccount, SecretRef};
    let of_folder = |a: &IdentityAccount| matches!(&a.secret_ref, SecretRef::OAuthConfigDir { dir } if dir == config_dir);
    let reported = |a: &IdentityAccount| a.context.get("email").and_then(|e| e.as_str()).is_some_and(|e| e.contains('@'));
    for account in state.id_store.identity_list(None).unwrap_or_default().iter().filter(|a| of_folder(a) && !reported(a)) {
        for store in [&state.id_store, &state.identity_store] {
            if let Err(e) = store.identity_set_context_email(&account.id, email) {
                tracing::warn!(target: "identity", error = %e, "container sign-in: could not save the account's address");
            }
        }
        state.broker.publish_event::<crate::backend::mps_events::IdentityAccountsChanged>(&(), vec![], 0);
    }
}

/// The container panes of the account that `block_id` signed in, that one too, stop saying they are signed out, so they
/// take messages again. A kept message is sent by its own watch, and no turn is started here. This computer's own panes
/// have their own sign-in, which this says nothing of. Returns how many were cleared. BLOCKING.
fn clear_signed_out_containers(mstore: &Arc<Store>, identity: &Store, event_bus: &Arc<EventBus>, block_id: &str) -> usize {
    let Some(signed) = mstore.get::<Block>(block_id).ok().flatten() else { return 0 };
    let accounts = linked_accounts(mstore, identity, &signed);
    let ours = |ids: Vec<String>| ids.iter().any(|a| accounts.contains(a));
    let mut cleared = 0;
    for block in tab_blocks(mstore) {
        if crate::backend::container::container_of_meta(&block.meta).is_none() {
            continue;
        }
        let refused = failure_of_block(&block).is_some_and(|f| f.code == FailureClass::Auth) && ours(run_accounts_of_block(identity, &block));
        let marked = agent_state::launch_blocked_on_sign_in(&block) && ours(linked_accounts(mstore, identity, &block));
        if (refused || marked) && clear_pane_failure_and_mark(mstore, event_bus, &block.oid, refused, marked) {
            cleared += 1;
        }
    }
    if cleared > 0 {
        tracing::info!(cleared, "a container sign-in cleared its account's signed-out container panes");
        after_clearing();
    }
    cleared
}

/// Whether `account_id` is an API key: of what is linked to a container agent, only that is given to it.
fn given_to_containers(identity: &Store, account_id: &str) -> bool {
    identity.identity_get(account_id).ok().flatten().is_some_and(|a| a.kind == "api_key")
}

/// [`clear_signed_out`], returning the panes it cleared with when their turn failed, for
/// [`resume::start`], which tells those agents. BLOCKING.
fn clear_signed_out_panes(mstore: &Arc<Store>, identity: &Store, event_bus: &Arc<EventBus>, account_id: &str) -> Vec<Failed> {
    let key = given_to_containers(identity, account_id);
    let mut cleared = Vec::new();
    let mut cleared_panes = 0;
    for block in tab_blocks(mstore) {
        let auth_failure = failure_of_block(&block)
            .filter(|f| f.code == FailureClass::Auth && agent_state::counts_against_account(&block, f))
            .filter(|_| run_accounts_of_block(identity, &block).iter().any(|a| a == account_id));
        // A container agent signs in on its own, so a host account's sign-in says nothing of its mark either.
        let marked = agent_state::launch_blocked_on_sign_in(&block)
            && (key || crate::backend::container::container_of_meta(&block.meta).is_none())
            && uses_for_pane(mstore, identity, &block, account_id);
        if auth_failure.is_none() && !marked {
            continue;
        }
        if clear_pane_failure_and_mark(mstore, event_bus, &block.oid, auth_failure.is_some(), marked) {
            cleared_panes += 1;
            if let Some(failure) = auth_failure {
                cleared.push(Failed {
                    block_id: block.oid.clone(),
                    failed_at_ms: failure.at_ms,
                    reason: FailedReason::from_title(&failure.title),
                });
            }
        }
    }
    if cleared_panes > 0 {
        tracing::info!(cleared = cleared_panes, "account episode: a sign-in cleared its account's signed-out panes");
        after_clearing();
    }
    cleared
}

/// Restarts every open pane of the agent with its conversation resumed. A persistent pane in a turn is restarted when the
/// turn ends. A one-shot (subprocess) pane, a container agent's, is not restarted: a restart would end the turn it is in,
/// and its next turn reads the agent's choice anyway; nor is a stopped agent, which would be started by it. Those are counted apart. Returns how many were restarted, how many
/// pick the change up at their next turn, and why the others were not restarted.
pub(crate) fn restart_panes_of(state: &AppState, def_id: &str) -> (u32, u32, Vec<String>) {
    let (mut restarted, mut next_turn, mut failed) = (0, 0, Vec::new());
    for block in switch::open_panes(state, def_id) {
        // No controller, or one that a stop left: the agent is stopped, and a restart would start it. It reads the choice when
        // it is started.
        let one_shot = crate::server::app_api::agent_attach::stopped_on_purpose(&block)
            || crate::backend::blockcontroller::get_controller(&block.oid)
                .is_none_or(|c| c.controller_type() == crate::backend::blockcontroller::BLOCK_CONTROLLER_SUBPROCESS);
        if one_shot {
            next_turn += 1;
            continue;
        }
        match moves::restart(state, &block) {
            Ok(()) => restarted += 1,
            Err(e) => failed.push(e),
        }
    }
    (restarted, next_turn, failed)
}

/// Signed in again, maybe as someone else: no address from before stays, typed or reported. The window is told after
/// the clearing, and the account list reads the new address from the login's folder, where it names one.
fn forget_address(state: &AppState, account_id: &str) {
    for store in [&state.id_store, &state.identity_store] {
        if let Err(e) = store.identity_forget_address(account_id) {
            tracing::warn!(target: "identity", account_id, error = %e, "identity.account.signed_in: old address not removed");
        }
    }
    state.broker.publish_event::<crate::backend::mps_events::IdentityAccountsChanged>(&(), vec![], 0);
}

/// The panes (open, or parked) an agent's definition has: what a change to the agent's runtime is written to.
pub(crate) fn panes_of(state: &AppState, def_id: &str) -> Vec<Block> {
    switch::open_panes(state, def_id)
}

/// These RPCs are the operator's, except `agent.account.switch` and
/// `identity.account.availability`: an agent connection (`bus:register`) is refused for the
/// others, since the move relinks and restarts other agents and a sign-in clears other agents'
/// state. A switch is open to agents (the caller is `ctx.agent_id`) and is audited under their
/// name. The availability names accounts and their limits, never a credential, and an agent has
/// to see it to choose where to move (spec §4.4).
pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_IDENTITY_ACCOUNT_SIGNED_IN, move |req: IdentityAccountSignedInReq, ctx| {
        let s = s.clone();
        async move {
            ctx.operator_only("only the operator's window reports a sign-in")?;
            if req.account_id.is_empty() {
                return Err("identity.account.signed_in: account_id is required".to_string());
            }
            // The agents of the account's provider that have no account are linked to it first, so the clearing reaches them (#50889).
            let server = s.clone();
            let cleared = tokio::task::spawn_blocking(move || {
                link_unlinked::link(&s, &req.account_id);
                forget_address(&s, &req.account_id);
                clear_signed_out_panes(&s.mstore, &s.identity_store, &s.event_bus, &req.account_id)
            })
            .await
            .map_err(|e| e.to_string())?;
            let count = cleared.len();
            resume::start(cleared, agentmux_common::time::now_ms());
            crate::server::restart_resume::sign_in_returned(&server);
            Ok(IdentityAccountSignedInResult { cleared: u32::try_from(count).unwrap_or(u32::MAX) })
        }
    });
    // The mark is for the operator's window and for agents: it changes where agents are moved
    // when they run out, not any credential.
    let s = state.clone();
    engine.register_typed(COMMAND_IDENTITY_ACCOUNT_SET_FAILOVER, move |req: IdentityAccountSetFailoverReq, ctx| {
        let s = s.clone();
        async move {
            if ctx.agent_id.is_empty() {
                ctx.operator_only("only the AgentMux window or an agent marks an account never to fail over to")?;
            }
            tokio::task::spawn_blocking(move || failover::set_failover(&s, &req)).await.map_err(|e| e.to_string())?
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_IDENTITY_ACCOUNT_AVAILABILITY, move |_req: Option<NoArgsReq>, ctx| {
        let s = s.clone();
        async move {
            // A registered agent may read it; any other connection must be the proven window.
            if ctx.agent_id.is_empty() {
                ctx.operator_only("only the AgentMux window or an agent sees which accounts can't run")?;
            }
            tokio::task::spawn_blocking(move || availability(&s)).await.map_err(|e| e.to_string())
        }
    });
    // The usage is as open as the availability: accounts and how much of their windows is used, never a credential.
    let s = state.clone();
    engine.register_typed(COMMAND_IDENTITY_ACCOUNT_USAGE, move |_req: Option<NoArgsReq>, ctx| {
        let s = s.clone();
        async move {
            if ctx.agent_id.is_empty() {
                ctx.operator_only("only the AgentMux window or an agent sees how much of an account is used")?;
            }
            identity_accounts(s).await
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_IDENTITY_ACCOUNT_MOVE_AGENTS, move |req: IdentityAccountMoveAgentsReq, ctx| {
        let s = s.clone();
        async move {
            ctx.operator_only("only the operator moves agents to another account")?;
            let result = tokio::task::spawn_blocking(move || moves::move_agents(&s, &req)).await.map_err(|e| e.to_string())??;
            refresh_soon();
            Ok(result)
        }
    });
    // Open to agents (spec §3.4): an agent switches itself or another; the
    // audit row names the caller. The window's calls are recorded as the operator.
    let s = state.clone();
    engine.register_typed(COMMAND_AGENT_ACCOUNT_SWITCH, move |req: AgentAccountSwitchReq, ctx| {
        let s = s.clone();
        async move {
            let caller = ctx.agent_id.clone();
            // Not a registered agent: only the proven window may, and it is recorded as the operator.
            if caller.is_empty() {
                ctx.operator_only("changing an agent's account is for the AgentMux window or an agent")?;
            }
            tokio::task::spawn_blocking(move || switch::switch(&s, &caller, &req)).await.map_err(|e| e.to_string())?.map_err(String::from)
        }
    });
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
#[cfg(test)]
#[path = "start_after_sign_in_tests.rs"]
mod start_after_sign_in_tests;

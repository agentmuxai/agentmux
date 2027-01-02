// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One pane runs an agent at a time, whatever kind of controller it has.
//!
//! A pane that was closed because its agent is open in another pane carries the failure `open_in_other_pane`, which names
//! that pane. While it is true, showing the pane starts nothing (`resync_steps::leaves_stopped`). It is over once the other
//! pane is gone or shows another agent, and the pane is an ordinary one again.
//!
//! Claude's controller holds a lease on its agent, which refuses a second pane. The ACP, MSP and app-server controllers hold
//! none, so their `start` asks here ([`claim`]). What counts is only a process that runs now, read from the controllers
//! themselves: nothing is written down that could outlive a pane, a crash or this srv.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use super::{core, persistent};
use crate::backend::eventbus::EventBus;
use crate::backend::mps::Broker;
use crate::backend::obj::{self, Block, MetaMapType};
use crate::backend::storage::filestore::FileStore;
use crate::backend::storage::store::Store;

/// The agent `block` belongs to: the one it names, else the one launched in it (a pane launched from a template names the
/// template). `None` for a pane with no agent.
pub fn agent_of(store: &Store, block_id: &str, meta: &MetaMapType) -> Option<String> {
    if obj::is_empty_agent_pane(meta) || obj::is_history_reader(meta) {
        return None;
    }
    let named = obj::block_meta_agent_id(meta).map(str::trim).filter(|id| !id.is_empty());
    if let Some(id) = named.filter(|id| store.instance_get(id).ok().flatten().is_some()) {
        return Some(id.to_string());
    }
    let launched = Some(obj::meta_get_string(meta, "agentInstanceId", "")).filter(|id| !id.is_empty());
    let launched = launched.or_else(|| store.instance_get_by_block_id(block_id).ok().flatten().map(|i| i.id));
    let template = |id: &&str| store.agent_def_get(id).ok().flatten().is_some_and(|d| d.is_seeded == 1);
    launched.or_else(|| named.filter(|id| !template(id)).map(str::to_string))
}

/// The pane that `meta` says has this pane's agent.
pub fn named_holder(meta: &MetaMapType) -> Option<String> {
    if !core::closed_for_another_pane(meta) {
        return None;
    }
    meta.get(core::META_LAST_FAILURE)?.get("holderBlockId")?.as_str().filter(|id| !id.is_empty()).map(str::to_string)
}

/// Whether `block` still says its agent is open in another pane although that pane is gone or shows another agent.
pub fn mark_is_over(store: &Store, block: &Block) -> bool {
    let Some(holder) = named_holder(&block.meta) else { return false };
    match store.get::<Block>(&holder) {
        Ok(Some(other)) => match agent_of(store, &block.oid, &block.meta) {
            Some(agent) => agent_of(store, &holder, &other.meta) != Some(agent),
            None => false,
        },
        Ok(None) => true,
        Err(_) => false,
    }
}

/// `block`, with its mark dropped when it is over.
pub fn settled(block: Block, store: &Arc<Store>, event_bus: &Arc<EventBus>, broker: &Broker) -> Block {
    if !mark_is_over(store, &block) {
        return block;
    }
    tracing::info!(block_id = %block.oid, "the pane that had this pane's agent is gone: this pane is an ordinary one again");
    crate::backend::open_here_mark::settle_after_move(&block.oid, store, &Some(event_bus.clone()), broker);
    store.get::<Block>(&block.oid).ok().flatten().unwrap_or(block)
}

/// The panes `deleted` are gone: a pane that says one of them has its agent is an ordinary one again, and its window hears it.
pub fn forget_holders(deleted: &[String], store: &Arc<Store>, event_bus: &Arc<EventBus>, broker: &Broker) {
    for block in store.get_all::<Block>().unwrap_or_default() {
        if named_holder(&block.meta).is_some_and(|holder| deleted.contains(&holder)) {
            tracing::info!(block_id = %block.oid, "the pane that had this pane's agent was closed: this pane is an ordinary one again");
            crate::backend::open_here_mark::settle_after_move(&block.oid, store, &Some(event_bus.clone()), broker);
        }
    }
}

/// [`forget_holders`] whenever a pane, a tab or a workspace is deleted.
pub fn spawn_holder_watch(mut events: tokio::sync::broadcast::Receiver<agentmux_common::ipc::Event>, store: Arc<Store>, event_bus: Arc<EventBus>, broker: Arc<Broker>) {
    use agentmux_common::ipc::Event;
    use tokio::sync::broadcast::error::RecvError;
    tokio::spawn(async move {
        loop {
            let deleted = match events.recv().await {
                Ok(Event::BlockDeleted { block_id, .. }) => vec![block_id],
                Ok(Event::TabDeleted { block_ids, .. } | Event::WorkspaceDeleted { block_ids, .. }) => block_ids,
                Ok(_) | Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            };
            let (store, event_bus, broker) = (store.clone(), event_bus.clone(), broker.clone());
            let _ = tokio::task::spawn_blocking(move || forget_holders(&deleted, &store, &event_bus, &broker)).await;
        }
    });
}

/// The controllers that run an agent.
const RUNS_AN_AGENT: [&str; 5] =
    [super::BLOCK_CONTROLLER_PERSISTENT, super::BLOCK_CONTROLLER_SUBPROCESS, super::BLOCK_CONTROLLER_ACP, super::BLOCK_CONTROLLER_MSP, super::BLOCK_CONTROLLER_APP_SERVER];

/// How many agent processes have not ended, by the pane they were started in. A controller says `done` as soon as it is told
/// to stop, and its process ends after that: Codex's app-server has two seconds for it.
static PROCESSES: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Default::default);

/// An agent's process in a pane, held by what waits for it until it has ended.
pub struct Process(String);

impl Process {
    pub fn started_in(block_id: &str) -> Self {
        *PROCESSES.lock().unwrap_or_else(|e| e.into_inner()).entry(block_id.to_string()).or_default() += 1;
        Self(block_id.to_string())
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let mut processes = PROCESSES.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(count) = processes.get_mut(&self.0) {
            *count -= 1;
            if *count == 0 {
                processes.remove(&self.0);
            }
        }
    }
}

fn has_process(block_id: &str) -> bool {
    PROCESSES.lock().unwrap_or_else(|e| e.into_inner()).contains_key(block_id)
}

/// The pane of this AgentMux, other than `except`, that runs `agent` now: its controller says so, or was told to stop and the
/// process has not ended yet.
pub fn runs_in(store: &Store, agent: &str, except: &str) -> Option<String> {
    persistent::lifecycle::local_holder_of(agent, except).or_else(|| {
        super::get_all_controllers().into_iter().find_map(|(block_id, ctrl)| {
            let runs = block_id != except && RUNS_AN_AGENT.contains(&ctrl.controller_type()) && (ctrl.get_runtime_status().shellprocstatus == super::STATUS_RUNNING || has_process(&block_id));
            let block = runs.then(|| store.get::<Block>(&block_id).ok().flatten()).flatten()?;
            (agent_of(store, &block_id, &block.meta).as_deref() == Some(agent)).then_some(block_id)
        })
    })
}

/// The pane that has the agent of pane `block_id` while that one has not: the agent runs there, or pane `block_id` says that it
/// is open there and that is not over.
pub fn had_by(store: &Store, block_id: &str) -> Option<String> {
    let block = store.get::<Block>(block_id).ok().flatten()?;
    let agent = agent_of(store, block_id, &block.meta)?;
    runs_in(store, &agent, block_id).or_else(|| named_holder(&block.meta).filter(|_| !mark_is_over(store, &block)))
}

/// Wait for a process of pane `block_id`'s agent that is ending in another pane, for as long as a stop gives it: what is asked
/// of this pane meanwhile is not refused for a pane that is about to be done.
pub async fn until_ended_elsewhere(store: &Store, block_id: &str, meta: &MetaMapType) {
    let Some(agent) = agent_of(store, block_id, meta) else { return };
    let deadline = std::time::Instant::now() + super::SHUTDOWN_GRACE;
    let ending = |pane: String| super::get_controller(&pane).is_some_and(|ctrl| ctrl.get_runtime_status().shellprocstatus != super::STATUS_RUNNING);
    while runs_in(store, &agent, block_id).is_some_and(ending) && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
}

/// Why the agent of pane `block_id` is not started there: another pane runs it.
pub fn refusal(store: &Store, block_id: &str, meta: &MetaMapType) -> Option<String> {
    let agent = agent_of(store, block_id, meta)?;
    runs_in(store, &agent, block_id).map(|other| persistent::held_elsewhere_error(&other, false))
}

/// The agents being started now, and the pane each is started in, with how many starts there: between a start's check and its
/// process being up, a second start of the agent finds it here.
static STARTING: LazyLock<Mutex<HashMap<String, (String, usize)>>> = LazyLock::new(Default::default);

/// The pane, other than `except`, that is starting `agent` now or preparing a turn of it. It has no process yet, so [`runs_in`]
/// does not know it.
pub fn starting_in(agent: &str, except: &str) -> Option<String> {
    let starting = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    starting.get(agent).map(|(pane, _)| pane.clone()).filter(|pane| pane != except)
}

/// Held by a controller's `start` until its process runs (its status says so from then on) or did not start.
pub struct Claim(String);

impl Drop for Claim {
    fn drop(&mut self) {
        let mut starting = STARTING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, starts)) = starting.get_mut(&self.0) {
            *starts -= 1;
            if *starts == 0 {
                starting.remove(&self.0);
            }
        }
    }
}

/// Start the agent of pane `block_id` there, or the refusal when another pane runs it or is starting it. `None` for a pane
/// whose agent is not known: nothing can be said about a second one. A controller starts once at a time, so a start this pane
/// has already is by the controller that is replacing the one that asks: refused, and not as open in another pane.
pub fn claim(store: &Option<Arc<Store>>, block_id: &str, meta: &MetaMapType) -> Result<Option<Claim>, String> {
    store.as_ref().map_or(Ok(None), |store| claim_for(store, block_id, meta, false))
}

/// [`claim`] for a turn of an agent that runs one process per turn, held until the turn has its process. A second message in the
/// same pane is not refused: its controller queues it behind the first.
pub fn claim_turn(store: &Store, block_id: &str, meta: &MetaMapType) -> Result<Option<Claim>, String> {
    claim_for(store, block_id, meta, true)
}

fn claim_for(store: &Store, block_id: &str, meta: &MetaMapType, again: bool) -> Result<Option<Claim>, String> {
    let Some(agent) = agent_of(store, block_id, meta) else { return Ok(None) };
    let mut starting = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, starts)) = starting.get_mut(&agent).filter(|(pane, _)| pane == block_id) {
        if !again {
            return Err("This pane is starting its agent. Try again in a few seconds.".to_string());
        }
        *starts += 1;
        return Ok(Some(Claim(agent)));
    }
    let other = starting.get(&agent).map(|(pane, _)| pane.clone()).or_else(|| runs_in(store, &agent, block_id));
    if let Some(other) = other {
        tracing::warn!(block_id, agent, holder_block = %other, "the agent is not started: it is open in another pane");
        return Err(persistent::held_elsewhere_error(&other, false));
    }
    starting.insert(agent.clone(), (block_id.to_string(), 1));
    Ok(Some(Claim(agent)))
}

/// What a controller with no lease asks before it starts its agent's CLI: the agent was not handed to another computer, no
/// other pane has it ([`claim`]), and no container agent can write its folder (`mcp_folder_rule`).
pub fn may_start(store: &Option<Arc<Store>>, block_id: &str, meta: &MetaMapType) -> Result<Option<Claim>, String> {
    if let Some(refusal) = super::resync_steps::handed_over_start_refusal(store, meta) {
        return Err(refusal);
    }
    let claim = claim(store, block_id, meta)?;
    crate::backend::mcp_folder_rule::not_refused(meta)?;
    Ok(claim)
}

/// The agent's process runs in pane `block_id` now: the pane does not go on saying that the agent is open in another one, and
/// it is the agent's address, whichever pane was before.
pub fn runs_here(block_id: &str, store: &Option<Arc<Store>>, event_bus: &Option<Arc<EventBus>>, broker: Option<&Broker>) {
    let Some(store) = store else { return };
    address_is_here(block_id, store);
    let Some(broker) = broker else { return };
    if store.get::<Block>(block_id).ok().flatten().is_some_and(|block| named_holder(&block.meta).is_some()) {
        crate::backend::open_here_mark::settle_after_move(block_id, store, event_bus, broker);
    }
}

/// File pane `block_id` as the address of its agent, as Claude's controller does when it starts one (`register_with_muxbus`).
/// Not while the registry is locked: that is a message being delivered to this pane, which is the address already.
fn address_is_here(block_id: &str, store: &Store) {
    let Some(block) = store.get::<Block>(block_id).ok().flatten() else { return };
    let Some(name) = crate::backend::reactive::sanitize::route_name(&obj::meta_get_string(&block.meta, "agentName", "")) else { return };
    let Some(agent) = agent_of(store, block_id, &block.meta) else { return };
    let slug = store.agent_def_get(&agent).ok().flatten().map(|d| d.slug).filter(|s| !s.is_empty());
    let registry = crate::backend::reactive::get_global_handler();
    match registry.try_register_agent_full(&name, block_id, None, 0, slug.as_deref(), Some(&agent), "registration.no_uid.runs_here") {
        Ok(()) => persistent::spawn::mirror_registration_to_files(&name, block_id, 0),
        Err(e) => tracing::debug!(block_id, "the agent's address was not filed at its start: {e}"),
    }
}

/// Whether `refusal` is told by the pane's recovery notice alone, not as a line in the history.
/// Open in another pane: every pane of the agent reads the history, and a line shows an idle pane at work.
/// No account linked and no history: a first start, not an error. With history, the account was lost, and the line stays.
pub fn only_in_the_notice(refusal: &str, filestore: &FileStore, store: &Store, block_id: &str) -> bool {
    if crate::agents::failure::open_in_other_pane_holder(refusal).is_some() {
        return true;
    }
    crate::identity::resolver::errors::is_no_account_linked(refusal)
        && !has_conversation(filestore, store, block_id)
}

/// How much of a transcript's end is read for [`has_conversation`]: a longer file counts as one.
const NOTICES_ONLY_BYTES: i64 = 64 * 1024;

/// Whether the transcript holds more than AgentMux's own notice rows: the CLI's install card comes before a first start.
fn has_conversation(filestore: &FileStore, store: &Store, block_id: &str) -> bool {
    let transcript = crate::backend::transcript::source::TranscriptSource::resolve(filestore, store, block_id);
    let Some(tail) = transcript.tail(NOTICES_ONLY_BYTES) else { return false };
    let is_notice = |line: &str| {
        serde_json::from_str::<serde_json::Value>(line)
            .is_ok_and(|row| row["type"] == "system" && row["subtype"].as_str().is_some_and(|s| s.starts_with("agentmux_")))
    };
    tail.size > tail.bytes.len() as i64
        || String::from_utf8_lossy(&tail.bytes).lines().any(|line| !line.trim().is_empty() && !is_notice(line))
}

/// Say `refusal` in pane `block_id`: the notice with Go there and Move here, stored and live.
pub fn tell(block_id: &str, refusal: &str, store: &Option<Arc<Store>>, event_bus: &Option<Arc<EventBus>>, broker: Option<&Broker>) {
    let failure = crate::agents::failure::classify(None, None, refusal, None);
    core::persist_last_failure(block_id, Some(&failure), store, event_bus);
    if let Some(broker) = broker {
        broker.publish_event::<crate::backend::mps_events::AgentFailed>(&failure, vec![format!("block:{block_id}")], 1);
    }
}

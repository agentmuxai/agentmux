// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What is sent to a pane while its agent goes to another one (`agent_move_here`).
//!
//! A message typed while the agent works waits in the pane's window, which sends it by itself once the turn ends. A move ends
//! the turn, so that message would start the agent again in the pane it leaves. From the start of a move until its words are
//! handed over, nothing typed starts anything there: it is kept here and goes to the message box the other waiting words go
//! to. A window that is slower than the move says that it held the message, and that one goes after them.
//!
//! What another agent, a schedule or AgentMux sends meanwhile would start the agent there as well, and be cut off with it or keep
//! it from leaving. It is kept too, and goes with the agent (`blockcontroller::waiting_others`).

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};

use super::agent_handlers::AgentTurnDeps;
use super::held_input::Typed;
use crate::backend::blockcontroller::health::TriggerKind;
use crate::backend::blockcontroller::waiting_others::{self, WaitingOther};
use crate::backend::blockcontroller::{self, one_live_pane, persistent};
use crate::backend::message_origin::{MessageOrigin, OriginRelation};
use crate::backend::obj::{meta_get_string, Block};
use crate::backend::rpc_types::{AttachmentRef, CommandAgentInputData, MessageState};
use crate::sagas::return_typed;

/// A pane its agent is leaving.
struct Move {
    agent: String,
    /// The pane the agent goes to.
    to: String,
    /// What was typed since, each with the id it was sent with.
    kept: Vec<(Option<String>, Typed)>,
    /// What others sent since.
    others: Vec<WaitingOther>,
}

impl Move {
    fn carry_others(&mut self) {
        waiting_others::carry(&self.agent, std::mem::take(&mut self.others), agentmux_common::time::now_ms());
    }
}

static LEAVING: LazyLock<Mutex<HashMap<String, Move>>> = LazyLock::new(Default::default);

/// The panes a move took their agent from, until it comes back, and that agent: the pane can be given another one since.
static LEFT: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

fn left() -> MutexGuard<'static, HashMap<String, String>> {
    LEFT.lock().unwrap_or_else(|e| e.into_inner())
}

/// A move took `agent` from pane `from` to pane `to`.
pub(crate) fn moved(agent: &str, from: &str, to: &str) {
    let mut left = left();
    left.remove(to);
    left.insert(from.to_string(), agent.to_string());
}

/// Whether a move took the agent that pane `block_id` is for.
fn left_by_its_agent(deps: &AgentTurnDeps, block_id: &str) -> bool {
    let Some(agent) = left().get(block_id).cloned() else { return false };
    let block = deps.mstore.get::<Block>(block_id).ok().flatten();
    block.and_then(|b| one_live_pane::agent_of(&deps.mstore, block_id, &b.meta)) == Some(agent)
}

fn leaving() -> MutexGuard<'static, HashMap<String, Move>> {
    LEAVING.lock().unwrap_or_else(|e| e.into_inner())
}

/// The agent of this pane is leaving it, until [`Leaving::hand_over`] has given everything.
pub(crate) struct Leaving(String);

impl Leaving {
    pub(crate) fn start(agent: &str, from: &str, to: &str) -> Self {
        leaving().entry(from.to_string()).or_insert_with(|| Move { agent: agent.to_string(), to: to.to_string(), kept: Vec::new(), others: Vec::new() });
        Self(from.to_string())
    }

    /// Give `waiting`, and behind it what was typed here meanwhile, with `give`. What is typed while it is given goes as well,
    /// after that: only once nothing is left is the pane an ordinary one again. What others sent is carried for the agent.
    pub(crate) fn hand_over(self, mut waiting: Vec<Typed>, give: impl Fn(Vec<Typed>)) {
        waiting.extend(self.take());
        give(waiting);
        loop {
            let more = self.take_or_end();
            if more.is_empty() {
                return;
            }
            give(more);
        }
    }

    fn take(&self) -> Vec<Typed> {
        let kept = leaving()
            .get_mut(&self.0)
            .map(|m| {
                m.carry_others();
                std::mem::take(&mut m.kept)
            })
            .unwrap_or_default();
        // Each is on its way to a message box: the window that shows it as waiting may ask.
        kept.iter().filter_map(|(id, _)| id.as_deref()).for_each(blockcontroller::message_states::note_returned);
        kept.into_iter().map(|(_, typed)| typed).collect()
    }

    fn take_or_end(&self) -> Vec<Typed> {
        let mut all = leaving();
        if all.get(&self.0).is_some_and(|m| m.kept.is_empty()) {
            all.remove(&self.0).into_iter().for_each(|mut m| m.carry_others());
        }
        drop(all);
        self.take()
    }
}

impl Drop for Leaving {
    fn drop(&mut self) {
        leaving().remove(&self.0).into_iter().for_each(|mut m| m.carry_others());
    }
}

/// Whether the agent of pane `block_id` is on its way to another one.
pub(crate) fn is_leaving(block_id: &str) -> bool {
    leaving().contains_key(block_id)
}

/// A message on its way to the agent in pane `block_id`, whoever sent it and by whatever way, before anything takes it. Kept
/// (`true`) when the agent is leaving that pane.
pub(crate) fn keep(block_id: &str, message: &str, from: &MessageOrigin, files: &[AttachmentRef], expires_at_ms: Option<i64>, resend: bool) -> bool {
    let mut all = leaving();
    let Some(going) = all.get_mut(block_id) else { return false };
    let persons = from.kind == TriggerKind::User && !from.person.as_ref().is_some_and(|p| p.relation == OriginRelation::Other);
    if persons {
        going.kept.push((None, Typed { text: message.to_string(), files: files.to_vec(), ..Default::default() }));
    } else {
        from.copy.queued();
        going.others.push(WaitingOther { text: message.to_string(), origin: from.clone(), files: files.to_vec(), notes: Vec::new(), recorded: resend, expires_at_ms });
    }
    tracing::info!(block_id, to = %going.to, persons, "sent to a pane its agent is leaving: it goes with the agent");
    true
}

/// Drop what another person under one of `person_ids` sent that no agent here has been given yet, also to a pane its agent is
/// leaving. That first: what is kept here goes on to what `blockcontroller::drop_queued_from` looks through, and never back.
pub(crate) fn drop_queued_from(person_ids: &[String]) -> usize {
    let mut dropped = 0;
    for going in leaving().values_mut() {
        let before = going.others.len();
        going.others.retain(|m| {
            let theirs = m.from_person_in(person_ids);
            if theirs {
                m.origin.copy.discarded();
            }
            !theirs
        });
        dropped += before - going.others.len();
    }
    if dropped > 0 {
        tracing::info!(dropped, "messages of a removed person do not go with the agent that is leaving its pane");
    }
    dropped + blockcontroller::drop_queued_from(person_ids)
}

/// A message for pane `cmd.blockid`, before anything runs for it. `None`: the pane has its agent, and the message is an
/// ordinary one. Otherwise nothing is to start there: srv has the message (`Ok`), or it was not the person's (`Err`).
pub(crate) fn catch(deps: &AgentTurnDeps, cmd: &CommandAgentInputData) -> Option<Result<(), String>> {
    let persons = cmd.hidden != Some(true) && cmd.system != Some(true);
    let typed = || Typed { text: cmd.message.clone(), files: cmd.attachments.clone().unwrap_or_default(), lost_files: false, held_id: cmd.held_id.clone() };
    if persons && cmd.held_id.as_deref().is_some_and(|id| return_typed::went_before_it_came(&cmd.blockid, id)) {
        tracing::info!(block_id = %cmd.blockid, "on its way while the agent left: it went with the agent already");
        return Some(Ok(()));
    }
    let kept = leaving().get_mut(&cmd.blockid).map(|going| {
        if persons {
            going.kept.push((cmd.message_id.clone(), typed()));
        }
        (going.to.clone(), going.kept.len())
    });
    if let Some((to, waiting)) = kept {
        if !persons {
            return Some(Err(persistent::held_elsewhere_error(&to, false)));
        }
        let ahead = waiting - 1;
        tracing::info!(block_id = %cmd.blockid, to, ahead, "typed in a pane its agent is leaving: it goes with the agent");
        if let Some(id) = &cmd.message_id {
            // The window shows it as waiting, and not as taken by the agent.
            blockcontroller::publish_message_queued(&deps.broker, &cmd.blockid, id, ahead);
        }
        return Some(Ok(()));
    }
    // One held for an outage only from a pane the agent has left: a second pane that was refused names a holder too, and what
    // it holds is refused again and stays there.
    if !persons || !(cmd.held == Some(true) || cmd.held_id.is_some() && left_by_its_agent(deps, &cmd.blockid)) {
        return None;
    }
    let to = went_to(deps, &cmd.blockid)?;
    let box_of = deps.mstore.get::<Block>(&to).ok().flatten().map(|b| meta_get_string(&b.meta, "agentId", ""))?;
    tracing::info!(block_id = %cmd.blockid, to, "held by the window of a pane its agent has left: it goes after the agent");
    let stayed = return_typed::hand_over(&deps.mstore, &deps.event_bus_gate, &deps.broker, &box_of, &cmd.blockid, &to, vec![typed()]);
    // The draft has no room for it: it is held here as before, and the window says so.
    Some(if stayed.is_empty() { Ok(()) } else { Err(persistent::held_elsewhere_error(&to, false)) })
}

/// The pane the agent of `block_id` is in now, when it is not this one any more: the one that runs it. When none does, the
/// last one it went to: this pane names the pane it went to from here, and that one the next, if it went on since.
fn went_to(deps: &AgentTurnDeps, block_id: &str) -> Option<String> {
    let runs_here = blockcontroller::get_controller(block_id).is_some_and(|c| c.get_runtime_status().shellprocstatus == blockcontroller::STATUS_RUNNING);
    let block = deps.mstore.get::<Block>(block_id).ok().flatten().filter(|_| !runs_here)?;
    let next = |block: &Block| one_live_pane::named_holder(&block.meta).filter(|_| !one_live_pane::mark_is_over(&deps.mstore, block));
    let mut to = next(&block)?;
    let agent = one_live_pane::agent_of(&deps.mstore, block_id, &block.meta);
    if let Some(runs) = agent.and_then(|agent| one_live_pane::runs_in(&deps.mstore, &agent, block_id)) {
        return Some(runs);
    }
    let mut seen = vec![block_id.to_string()];
    while let Some(on) = deps.mstore.get::<Block>(&to).ok().flatten().and_then(|b| next(&b)).filter(|on| *on != to && !seen.contains(on)) {
        seen.push(std::mem::replace(&mut to, on));
    }
    Some(to)
}

/// How many messages are in front of the one sent as `message_id` among what is kept for the pane the agent of `block_id`
/// goes to.
pub(crate) fn ahead_of(block_id: &str, message_id: &str) -> Option<usize> {
    leaving().get(block_id)?.kept.iter().position(|(id, _)| id.as_deref() == Some(message_id))
}

/// Where the message pane `block_id` sent as `message_id` is. What srv took from the queue of a pane whose agent left went
/// after the agent, not back to that pane. Until the move ends, the agent can still stay.
pub(crate) fn message_state(block_id: &str, message_id: &str) -> MessageState {
    if let Some(ahead) = ahead_of(block_id, message_id) {
        return MessageState::Waiting { ahead };
    }
    match blockcontroller::message_states::message_state(block_id, message_id) {
        MessageState::Returned if is_leaving(block_id) => MessageState::Starting,
        MessageState::Returned if left().contains_key(block_id) => MessageState::Moved,
        state => state,
    }
}

/// Take back the message sent as `message_id` that is kept for the pane the agent of `block_id` goes to.
pub(crate) fn withdraw(block_id: &str, message_id: &str) -> bool {
    let mut all = leaving();
    let Some(going) = all.get_mut(block_id) else { return false };
    let before = going.kept.len();
    going.kept.retain(|(id, _)| id.as_deref() != Some(message_id));
    going.kept.len() < before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_taken_from_a_pane_its_agent_left_went_with_the_agent() {
        let (from, to, id) = ("states-left-from", "states-left-to", "states-left-1");
        let state = || message_state(from, id);
        blockcontroller::message_states::note_returned(id);
        let leaving = Leaving::start("states-left-agent", from, to);
        assert_eq!(state(), MessageState::Starting, "the agent can still stay");
        drop(leaving);
        assert_eq!(state(), MessageState::Returned, "it stayed: the words came back to this pane");
        moved("states-left-agent", from, to);
        assert_eq!(state(), MessageState::Moved);
        moved("states-left-agent", to, from);
        assert_eq!(state(), MessageState::Returned, "the agent is back");
    }
}

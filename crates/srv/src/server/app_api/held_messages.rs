// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agent.held-messages`: the messages a pane holds while its agent works, kept for the agent
//! (`storage/agent_held_messages.rs`) so a reload, an update or a restart doesn't lose them. The window's alone:
//! a kept message is later sent as the person's own words. A message is delivered once: `agentinput` claims its id
//! here ([`claim`]), so the same id sent again by a reloaded page does nothing. A message taken back ([`taken_back`])
//! is refused, so another page still holding it (the web beside the desktop) does not send it after all.
//!
//! The saved copy is the message until the agent has it or the person does. Every waiting message of the person's has
//! one: the pane makes it for what it holds, `agentinput` for any other ([`begin`]). It is deleted only when the agent
//! accepts the message, or the person takes it back, removes it or sends it again (and deleting the agent deletes its
//! copies). One that couldn't be sent stays, marked unsent, and never goes by itself. A pane that leaves its agent also
//! takes these messages off srv's queues (`agentstop` with `leaving`), so the agent gets them where it is next opened.

use std::collections::VecDeque;
use std::sync::Mutex;

use super::*;
use crate::backend::storage::agent_held_messages::HeldMessage;

/// What has become of a message id in this srv.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Taken {
    /// `agentinput` is delivering it.
    Claimed,
    /// srv has it.
    Delivered,
    /// The person took it back.
    Back,
}

/// The ids `agentinput` has claimed or the person took back, newest last. A page reloads within moments of its send,
/// so a short memory is enough. Keeping a message and claiming it both happen under this lock.
static TAKEN: Mutex<VecDeque<(String, Taken)>> = Mutex::new(VecDeque::new());
const TAKEN_MAX: usize = 1024;

/// What `agentinput` answers for a message that was taken back; the pane drops its row on it.
pub(crate) const TAKEN_BACK: &str = "message taken back: not sent";

fn taken() -> std::sync::MutexGuard<'static, VecDeque<(String, Taken)>> {
    TAKEN.lock().unwrap_or_else(|e| e.into_inner())
}

/// A message id being delivered. Dropped without [`Claim::delivered`] (the send failed), the id is free again.
pub(crate) struct Claim(Option<String>);

/// What [`claim`] found.
pub(crate) enum Claimed {
    /// The id is this caller's to deliver.
    New(Claim),
    /// It is already with the agent, or with its queue.
    Already,
    /// Another send of the id is under way, and may yet fail ([`claim_settled`] waits it out).
    InFlight,
    /// The person took the message back.
    TakenBack,
}

impl Claimed {
    #[cfg(test)]
    pub(crate) fn new_claim(self) -> Option<Claim> {
        match self {
            Claimed::New(claim) => Some(claim),
            _ => None,
        }
    }
}

fn remember(ids: &mut VecDeque<(String, Taken)>, message_id: &str, state: Taken) {
    ids.push_back((message_id.to_string(), state));
    while ids.len() > TAKEN_MAX {
        ids.pop_front();
    }
}

pub(crate) fn claim(message_id: &str) -> Claimed {
    let mut ids = taken();
    match ids.iter().find(|(id, _)| id == message_id) {
        Some((_, Taken::Back)) => Claimed::TakenBack,
        Some((_, Taken::Claimed)) => Claimed::InFlight,
        Some((_, Taken::Delivered)) => Claimed::Already,
        None => {
            remember(&mut ids, message_id, Taken::Claimed);
            Claimed::New(Claim(Some(message_id.to_string())))
        }
    }
}

/// [`claim`], once no other send of the id is under way: if that one fails, this caller's delivers the message.
pub(crate) async fn claim_settled(message_id: &str) -> Claimed {
    loop {
        match claim(message_id) {
            Claimed::InFlight => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
            settled => return settled,
        }
    }
}

/// The message left a queue unsent (ArrowUp, a refusal): a later send of its id does nothing. A retry has a new id.
pub(crate) fn taken_back(message_id: &str) {
    let mut ids = taken();
    match ids.iter_mut().find(|(id, _)| id == message_id) {
        Some(entry) => entry.1 = Taken::Back,
        None => remember(&mut ids, message_id, Taken::Back),
    }
}

/// Run `keep` unless `agentinput` has the id already. The lock is held across both: a claim can't come between the
/// check and the insert and leave a row that would send the message again after a restart.
fn keep_unless_claimed<T>(message_id: &str, keep: impl FnOnce() -> T) -> Option<T> {
    let ids = taken();
    if ids.iter().any(|(id, _)| id == message_id) {
        return None;
    }
    Some(keep())
}

/// A delivered id whose row is still kept, and that no queue holds, never reached the agent: it left with its
/// controller (a quit that stopped the agent, a torn-down pane). The id is free again, so the send delivers it.
pub(crate) fn release_abandoned(mstore: &Store, message_id: &str) {
    let mut ids = taken();
    let delivered = ids.iter().any(|(id, state)| id == message_id && *state == Taken::Delivered);
    if delivered && mstore.held_message_kept(message_id).unwrap_or(false) && !blockcontroller::is_queued_anywhere(message_id) {
        ids.retain(|(id, _)| id != message_id);
    }
}

impl Claim {
    /// srv has the message.
    pub(crate) fn delivered(mut self, mstore: &Store, block_id: &str) {
        let Some(id) = self.0.take() else { return };
        if let Some(entry) = taken().iter_mut().find(|(t, state)| *t == id && *state == Taken::Claimed) {
            entry.1 = Taken::Delivered;
        }
        // A controller that queues deletes the copy itself, where it writes the message into the conversation.
        if !blockcontroller::deletes_on_return(block_id) {
            return;
        }
        forget(mstore, &id);
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if let Some(id) = self.0.take() {
            // Taken back meanwhile stays taken back.
            taken().retain(|(t, state)| *state == Taken::Back || *t != id);
        }
    }
}

fn forget(mstore: &Store, message_id: &str) {
    if let Err(e) = mstore.held_message_remove(message_id) {
        tracing::warn!(error = %e, "held messages: couldn't forget a delivered one");
    }
}

/// `agentinput`'s refusal of a message for an agent its pane no longer shows.
pub(crate) const AGENT_LEFT: &str = "the pane no longer shows that agent: not sent";

/// A send `agentinput` has under way: its claim on the id, and what becomes of the saved copy.
pub(crate) struct Sending {
    claim: Option<Claim>,
    message_id: Option<String>,
}

/// `agentinput` starting on a message: `None` when it has been sent already. Refuses one taken back, and one for an
/// agent the pane no longer shows. A message of the person's gets its saved copy here, before it is dispatched.
pub(crate) async fn begin(mstore: &Store, cmd: &CommandAgentInputData, by_person: bool) -> Result<Option<Sending>, String> {
    let Some(id) = cmd.message_id.as_deref() else {
        return match shown_agent(mstore, &cmd.blockid) {
            shown if cmd.agent_id.as_ref().is_some_and(|sent_to| *sent_to != shown) => Err(AGENT_LEFT.to_string()),
            _ => Ok(Some(Sending { claim: None, message_id: None })),
        };
    };
    // A reloaded page sends a kept message again when it didn't see the first send land: by its id, it goes once.
    release_abandoned(mstore, id);
    let claim = match claim_settled(id).await {
        Claimed::Already | Claimed::InFlight => return Ok(None),
        Claimed::TakenBack => return Err(TAKEN_BACK.to_string()),
        Claimed::New(claim) => claim,
    };
    // Read after the wait for another send of the id: the person may have left the agent meanwhile.
    let shown = shown_agent(mstore, &cmd.blockid);
    if let Some(sent_to) = cmd.agent_id.as_deref().filter(|sent_to| *sent_to != shown) {
        // Kept for the agent it was for, unless a copy is there already.
        if by_person && !mstore.held_message_kept(id).unwrap_or(false) {
            save(mstore, sent_to, cmd, id, true);
        }
        return Err(AGENT_LEFT.to_string());
    }
    if by_person && !shown.is_empty() {
        save(mstore, &shown, cmd, id, false);
    }
    Ok(Some(Sending { claim: Some(claim), message_id: Some(id.to_string()) }))
}

fn shown_agent(mstore: &Store, block_id: &str) -> String {
    let block = mstore.get::<crate::backend::obj::Block>(block_id).ok().flatten();
    block.map(|b| crate::backend::obj::meta_get_string(&b.meta, "agentId", "")).unwrap_or_default()
}

/// Keep `cmd`'s message for `agent_id`. The send goes ahead without a copy rather than fail on the store.
fn save(mstore: &Store, agent_id: &str, cmd: &CommandAgentInputData, id: &str, unsent: bool) {
    let message = HeldMessage {
        message_id: id.to_string(),
        text: cmd.message.clone(),
        attachments: serde_json::to_string(cmd.attachments.as_deref().unwrap_or_default()).unwrap_or_else(|_| "[]".into()),
        resend: cmd.resend.unwrap_or(false),
        queued_at_ms: 0,
        block_id: cmd.blockid.clone(),
        unsent,
    };
    if let Err(e) = mstore.held_message_add(agent_id, &message, agentmux_common::time::now_ms()) {
        tracing::warn!(error = %e, "held messages: couldn't keep a message being sent");
    }
}

impl Sending {
    /// The dispatch took it: with the agent, or in its queue.
    pub(crate) fn delivered(self, mstore: &Store, block_id: &str) {
        if let Some(claim) = self.claim {
            claim.delivered(mstore, block_id);
        }
    }

    /// Acted on by srv itself (`/new`), so no agent will accept it.
    pub(crate) fn consumed(self, mstore: &Store, block_id: &str) {
        if let Some(id) = self.message_id.as_deref() {
            forget(mstore, id);
        }
        self.delivered(mstore, block_id);
    }

    /// The dispatch refused it: its copy stays for the person, and the id is free to send again.
    pub(crate) fn refused(self, mstore: &Store) {
        let Some(id) = self.message_id.as_deref() else { return };
        if let Err(e) = mstore.held_message_mark_unsent(id) {
            tracing::warn!(error = %e, "held messages: couldn't mark one unsent");
        }
    }
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_AGENT_HELD_MESSAGES, move |cmd: CommandHeldMessagesData, ctx| {
        let s = s.clone();
        async move {
            ctx.operator_only("only the person's own messages wait in their composer")?;
            held_messages(&s, cmd)
        }
    });
}

/// The kept messages that are the pane `block_id`'s: the ones it holds, and the ones held by a pane that no longer shows
/// the agent, which are its own from then on. Another pane showing the agent keeps its own, so each message is sent from
/// one place.
fn for_pane(
    mstore: &Store,
    kept: Vec<HeldMessage>,
    agent_id: &str,
    block_id: &str,
) -> Result<Vec<HeldMessage>, crate::backend::storage::error::StoreError> {
    let mut mine = Vec::with_capacity(kept.len());
    for message in kept {
        if !message.block_id.is_empty() && message.block_id != block_id {
            let shown_there = mstore
                .get::<crate::backend::obj::Block>(&message.block_id)?
                .is_some_and(|b| crate::backend::obj::meta_get_string(&b.meta, "agentId", "") == agent_id);
            // A stop holds it in that pane's queue, which would refuse this pane's send as already queued: it leaves
            // the queue first. Not taken while being started there, or once another pane has taken it over.
            if shown_there
                || !blockcontroller::release_queued_message(&message.block_id, &message.message_id)
                || !mstore.held_message_move(&message.message_id, &message.block_id, block_id)?
            {
                continue;
            }
        }
        mine.push(message);
    }
    Ok(mine)
}

/// `agent.held-messages`: keep `add`, forget `remove`, and answer with what is kept for the agent; with `blockid`, what of
/// it is that pane's ([`for_pane`]).
pub(crate) fn held_messages(s: &AppState, cmd: CommandHeldMessagesData) -> Result<HeldMessagesResult, String> {
    let failed = |e: crate::backend::storage::error::StoreError| format!("agent.held-messages: {e}");
    // A message already claimed by `agentinput` is on its way: keeping it now would send it again after a reload.
    if let Some(add) = cmd.add {
        let message = HeldMessage {
            attachments: serde_json::to_string(&add.attachments).map_err(|e| format!("agent.held-messages: {e}"))?,
            message_id: add.message_id,
            text: add.text,
            resend: add.resend,
            queued_at_ms: 0,
            block_id: cmd.blockid.clone().unwrap_or_default(),
            unsent: add.unsent.unwrap_or(false),
        };
        keep_unless_claimed(&message.message_id, || {
            s.mstore.held_message_add(&cmd.agent_id, &message, agentmux_common::time::now_ms())
        })
        .transpose()
        .map_err(failed)?;
    }
    let mut removed = false;
    if let Some(id) = &cmd.remove {
        taken_back(id);
        removed = s.mstore.held_message_remove(id).map_err(failed)?;
    }
    let mut kept = s.mstore.held_messages(&cmd.agent_id).map_err(failed)?;
    if let Some(block) = &cmd.blockid {
        kept = for_pane(&s.mstore, kept, &cmd.agent_id, block).map_err(failed)?;
    }
    let messages = kept
        .into_iter()
        .map(|m| HeldMessageEntry {
            attachments: serde_json::from_str(&m.attachments).unwrap_or_default(),
            waiting_ahead: cmd
                .blockid
                .as_deref()
                .and_then(|block| blockcontroller::queued_ahead(block, &m.message_id))
                // One being delivered is in no queue, and is not to be sent again either.
                .or_else(|| blockcontroller::delivery_in_hand(&m.message_id).then_some(0))
                .map(|ahead| ahead as u32),
            message_id: m.message_id,
            text: m.text,
            resend: m.resend,
            queued_at_ms: Some(m.queued_at_ms),
            unsent: m.unsent.then_some(true),
        })
        .collect();
    Ok(HeldMessagesResult { messages, removed })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_id_is_delivered_once() {
        let store = Store::open_in_memory().unwrap();
        claim("held-test-once").new_claim().unwrap().delivered(&store, "no-such-block");
        assert!(matches!(claim("held-test-once"), Claimed::Already));
    }

    #[tokio::test]
    async fn a_second_send_waits_for_the_first_and_takes_over_when_it_fails() {
        let first = claim("held-test-flight").new_claim().unwrap();
        assert!(matches!(claim("held-test-flight"), Claimed::InFlight));
        let second = tokio::spawn(claim_settled("held-test-flight"));
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        assert!(!second.is_finished(), "the first send's outcome is not known yet");
        drop(first);
        assert!(second.await.unwrap().new_claim().is_some());
    }

    #[test]
    fn a_message_is_kept_with_the_claim_lock_held_and_not_once_claimed() {
        assert!(keep_unless_claimed("held-test-lock", || TAKEN.try_lock().is_err()).unwrap());
        let _claim = claim("held-test-lock").new_claim().unwrap();
        assert!(keep_unless_claimed("held-test-lock", || ()).is_none());
    }

    #[test]
    fn a_queueing_controllers_copy_is_not_dropped_because_the_message_left_its_queue() {
        use crate::backend::blockcontroller::subprocess::SubprocessController;
        let store = Store::open_in_memory().unwrap();
        store.conn().lock().unwrap().execute("INSERT INTO db_agents (id, name, provider) VALUES ('a', 'A', 'codex')", []).unwrap();
        let block = "held-test-queueing";
        let ctrl = SubprocessController::new("tab".into(), block.into(), None, None, None, None, None, std::sync::Arc::from("boot"));
        blockcontroller::register_controller(block, std::sync::Arc::new(ctrl));
        let row = HeldMessage {
            message_id: "held-test-released".into(),
            text: "hi".into(),
            attachments: "[]".into(),
            resend: false,
            queued_at_ms: 0,
            block_id: block.into(),
            unsent: false,
        };
        let claimed = claim("held-test-released").new_claim().unwrap();
        store.held_message_add("a", &row, 1).unwrap();
        // Another pane, or a leaving one, took it off the queue before the send returned.
        claimed.delivered(&store, block);
        assert!(store.held_message_kept("held-test-released").unwrap(), "only acceptance deletes it");
        blockcontroller::delete_controller(block);
    }

    #[test]
    fn a_delivered_message_that_no_queue_holds_and_is_still_kept_can_be_sent_again() {
        let store = Store::open_in_memory().unwrap();
        store
            .conn()
            .lock()
            .unwrap()
            .execute("INSERT INTO db_agents (id, name, provider) VALUES ('a', 'A', 'claude')", [])
            .unwrap();
        let row = HeldMessage {
            message_id: "held-test-dropped".into(),
            text: "hi".into(),
            attachments: "[]".into(),
            resend: false,
            queued_at_ms: 0,
            block_id: String::new(),
            unsent: false,
        };
        // Delivered with no row kept: the agent has it, so the id stays taken.
        claim("held-test-dropped").new_claim().unwrap().delivered(&store, "no-such-block");
        release_abandoned(&store, "held-test-dropped");
        assert!(matches!(claim("held-test-dropped"), Claimed::Already));
        // Still kept, and no queue has it: it was dropped with its controller.
        store.held_message_add("a", &row, 1).unwrap();
        release_abandoned(&store, "held-test-dropped");
        assert!(claim("held-test-dropped").new_claim().is_some());
    }

    #[test]
    fn a_send_that_failed_can_be_tried_again() {
        drop(claim("held-test-retry").new_claim().unwrap());
        assert!(claim("held-test-retry").new_claim().is_some());
    }

    #[test]
    fn a_message_taken_back_is_refused_whether_or_not_it_was_claimed() {
        taken_back("held-test-back");
        assert!(matches!(claim("held-test-back"), Claimed::TakenBack));
        let claimed = claim("held-test-back-later").new_claim().unwrap();
        taken_back("held-test-back-later");
        drop(claimed);
        assert!(matches!(claim("held-test-back-later"), Claimed::TakenBack));
    }

    #[test]
    fn a_pane_gets_its_own_messages_and_those_of_a_pane_that_is_gone() {
        let store = Store::open_in_memory().unwrap();
        store.conn().lock().unwrap().execute("INSERT INTO db_agents (id, name, provider) VALUES ('a', 'A', 'claude')", []).unwrap();
        // One pane still shows the agent; another has left it and stays open.
        for (oid, shown) in [("block-other", "a"), ("block-moved-on", "")] {
            let mut pane = crate::backend::obj::Block { oid: oid.into(), ..Default::default() };
            pane.meta.insert("agentId".into(), serde_json::json!(shown));
            store.insert(&mut pane).unwrap();
        }
        for (id, block) in [("mine", "block-me"), ("theirs", "block-other"), ("left", "block-gone"), ("moved", "block-moved-on")] {
            let row = HeldMessage {
                message_id: id.into(),
                text: id.into(),
                attachments: "[]".into(),
                resend: false,
                queued_at_ms: 0,
                block_id: block.into(),
                unsent: false,
            };
            store.held_message_add("a", &row, 1).unwrap();
        }
        let got = for_pane(&store, store.held_messages("a").unwrap(), "a", "block-me").unwrap();
        assert_eq!(got.iter().map(|m| m.message_id.as_str()).collect::<Vec<_>>(), ["mine", "left", "moved"]);
        let now = store.held_messages("a").unwrap();
        assert_eq!(now.iter().map(|m| m.block_id.as_str()).collect::<Vec<_>>(), ["block-me", "block-other", "block-me", "block-me"]);
        assert!(!store.held_message_move("theirs", "block-gone", "block-me").unwrap(), "moved only from the pane it was read at");
    }
}

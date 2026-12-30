// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Accept and send back: the two decisions on a task in Review, whoever makes them (the operator from the Kanban, or an agent
//! through `server/work_delegate.rs`).

use serde_json::{json, Value};

use crate::backend::reactive::sanitize::quote_in_system_note;
use crate::backend::reactive::types::AgentRegistration;
use crate::backend::storage::work_board::BoardTask;
use crate::backend::storage::work_done_rules::as_sentence;
use crate::backend::storage::work_queue::work_state;
use crate::server::work_tasks::record;

use super::factory_operate::reachable;
use super::kanban::{holder_of, quoted, tell, Actor, LEASE_MS, OPERATOR};
use super::AppState;

/// Who is accepting or sending back a task in Review. The operator does it
/// from the Kanban; any agent may do it too (`server/work_delegate.rs`). Both
/// run the same moves below, and the history names who.
pub(crate) struct Decider<'a> {
    /// Whose name the history carries: `operator`, or the agent's id.
    pub actor: &'a str,
    /// `operator`, or `delegate` for an agent.
    pub kind: &'static str,
    /// The task was the deciding agent's own work.
    pub own_work: bool,
}

impl<'a> Decider<'a> {
    pub(crate) fn operator() -> Decider<'static> {
        Decider { actor: OPERATOR, kind: OPERATOR, own_work: false }
    }

    pub(crate) fn agent(name: &'a str, own_work: bool) -> Self {
        Decider { actor: name, kind: "delegate", own_work }
    }

    /// The history line's body: the note, and plainly when an agent decided on its own work.
    pub(super) fn body(&self, text: &str) -> String {
        match (self.own_work, text.is_empty()) {
            (false, _) => text.to_string(),
            (true, true) => "its own work".to_string(),
            (true, false) => format!("its own work ({text})"),
        }
    }

    /// How the holder is told who sent its task back.
    pub(super) fn sender(&self) -> String {
        if self.kind == OPERATOR { "the operator".to_string() } else { quote_in_system_note(self.actor) }
    }
}

/// Review to done, and what that unlocks. The one Accept, whoever decides.
pub(crate) fn accept_task(state: &AppState, t: &BoardTask, by: &Decider<'_>, note: &str, now: i64) -> Result<Value, String> {
    let store = &state.work_store;
    // An agent says why it accepts past an unmet point; the person is asked in the card.
    let unmet = store.work_done_unmet(&t.item.id).map_err(|e| e.to_string())?.join(", ");
    if !unmet.is_empty() && by.kind != OPERATOR && note.trim().is_empty() {
        return Err(format!("not met: {unmet}. Accepting it needs a reason, kept in its history"));
    }
    let said = if unmet.is_empty() { note.to_string() } else { format!("accepted with {unmet} not met. {}", as_sentence(note)) };
    let m = store.work_accept(&t.item.id, now).map_err(|e| e.to_string())?.ok_or("only a task in Review can be accepted")?;
    record(state, &t.item.id, by.actor, by.kind, "accepted", &m.from, &m.to, &by.body(&said));
    let unlocked = crate::backend::kanban::notify_unlocked(store, &state.mstore, &t.item.id);
    Ok(json!({ "ok": true, "unlocked": unlocked }))
}

/// Review back to its holder with the reason, or to the Backlog when the
/// holder is gone. The one Send back, whoever decides.
pub(crate) async fn send_back_task(
    state: &AppState,
    regs: &[AgentRegistration],
    t: &BoardTask,
    by: &Decider<'_>,
    reason: &str,
    now: i64,
) -> Result<Value, String> {
    let store = &state.work_store;
    if t.item.state != work_state::REVIEW {
        return Err("only a task in Review can be sent back".into());
    }
    // A point sent back too often puts the task on hold instead.
    let held = crate::server::work_done::count_round(state, t, (by.actor, by.kind), reason, now)?;
    match holder_of(regs, &t.item).cloned().filter(|r| reachable(state, r)) {
        _ if held.is_some() => {}
        Some(reg) => {
            let m = store.work_send_back(&t.item.id, now, LEASE_MS).map_err(|e| e.to_string())?.ok_or("it moved meanwhile")?;
            let msg = send_back_text(t, by, reason);
            let from = Actor { name: by.actor.to_string(), uid: String::new(), is_operator: by.kind == OPERATOR };
            if let Err(e) = tell(state, &reg, &from, msg).await {
                tracing::info!(error = %e, "kanban: send-back not delivered");
            }
            record(state, &t.item.id, by.actor, by.kind, "sent_back", &m.from, &m.to, &by.body(reason));
        }
        None => {
            let m = store.work_send_back_waiting(&t.item.id, now).map_err(|e| e.to_string())?.ok_or("it moved meanwhile")?;
            record(state, &t.item.id, by.actor, by.kind, "sent_back", &m.from, &m.to, &by.body(reason));
        }
    }
    // Sending a task back undoes its factory gate marks (the store does it): tell the watchers of a gate that was the last failure.
    super::factory_gates::after_send_back_notes(state.work_store.clone(), t.item.id.clone());
    Ok(held.unwrap_or_else(|| json!({ "ok": true })))
}

/// What the holder receives when its task is sent back. From the Kanban it arrives as the operator's
/// turn; from an agent it arrives as that agent's, and the reason is that agent's text, quoted.
pub(super) fn send_back_text(t: &BoardTask, by: &Decider<'_>, reason: &str) -> String {
    let why = match (by.kind == OPERATOR, reason.is_empty()) {
        (_, true) => ": see the Kanban".to_string(),
        (true, false) => format!(": {reason}"),
        (false, false) => format!("; {}
{}", crate::backend::kanban_delegate::RELAYED_REASON_MARK, quoted(reason)),
    };
    format!(
        "Task {} \"{}\" was sent back from review by {}{}

Fix that before anything else, then submit it again (id {}, attempt {}).",
        t.card.name(),
        quote_in_system_note(&t.item.title),
        by.sender(),
        why,
        t.card.id_arg(),
        t.item.attempts
    )
}

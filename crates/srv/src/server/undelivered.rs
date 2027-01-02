// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A held, carried or queued message that is given up: the agent it was for is told, and so is its sender, by a note for its
//! next turn when it is an agent here and by a receipt when it is on another computer. A note is not a message, so nothing
//! answers it.

use super::AppState;
use crate::backend::jekt_receipts::State;
use crate::backend::reactive::queued_copy::Undelivered;
use crate::backend::reactive::sanitize::quote_in_system_note;
use crate::backend::storage::jekt_held::HeldJekt;

/// The receipt `row`'s sender on another computer is owed.
pub(super) fn receipt(row: &HeldJekt, why: Undelivered) {
    for owed in row.all_owed() {
        match why {
            Undelivered::Expired => owed.send(State::Expired),
            Undelivered::Refused | Undelivered::Failed | Undelivered::Stopped => owed.send_refused(crate::backend::jekt_dedup::Refusal::NotPermitted),
        }
    }
}

/// Whether `row` came from an agent of this AgentMux that can be told by name.
fn sender_is_here(row: &HeldJekt) -> bool {
    row.delivery_tier == "host" && !row.unproven
}

/// The notes for a held row that is given up.
pub(super) fn row_note(state: &AppState, row: &HeldJekt, why: Undelivered) {
    say(state, &row.source_agent, sender_is_here(row), &row.target_uid, why);
}

/// A message from `from` for the agent `to_uid` was given up. `tell_sender`: `from` is an agent here, and proven. A pane
/// keeps only a few notes, so there is one for each other party and reason, however many messages end that way.
pub(super) fn say(state: &AppState, from: &str, tell_sender: bool, to_uid: &str, why: Undelivered) {
    if from.is_empty() {
        return;
    }
    let because = match why {
        Undelivered::Refused => "the agent can't run as it is set up",
        Undelivered::Expired => "its time to be delivered passed",
        Undelivered::Failed => "every try to deliver it failed",
        Undelivered::Stopped => "the turn was stopped",
    };
    // The agent hears it at its next turn, after a start if it is stopped.
    let note = format!("One or more messages from {} were not delivered to you: {because}.", quote_in_system_note(from));
    state.reactive_handler.hold_system_note_for_agent(to_uid, &format!("undelivered-from:{from}:{why:?}"), &note);
    if tell_sender {
        let defs = state.mstore.agent_def_list().unwrap_or_default();
        let to = defs.into_iter().find(|def| def.id == to_uid).map_or_else(|| "another agent".to_string(), |def| def.slug);
        let note = format!("One or more of your messages to {} were not delivered: {because}.", quote_in_system_note(&to));
        let _ = state.reactive_handler.hold_system_note(from, &format!("undelivered-to:{to_uid}:{why:?}"), &note);
    }
}

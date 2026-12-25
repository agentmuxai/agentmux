// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A lead on another computer and a message that waits on the person (`leader_waiting`): the two closed messages that cross the
//! LAN, what each side keeps, and which remote leads can be reached. `srv` sends and checks them (`server::lead_remote`).
//!
//! - The agent's computer tells the lead's with a [`Told`]: which agent, which message id, how far it was proven. None of the
//!   message's words.
//! - The lead's computer asks back with an [`Ask`], signed as the lead: `verify`, `dismiss` or `raise`, and the id.
//!   A confirm is not given from another computer.
//!
//! A text with any other field is neither.

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

use super::reactive::sanitize::quote_in_system_note;

/// What the text of a [`Told`] starts with; one JSON object follows.
pub const TOLD_PREFIX: &str = "LEAD-TOLD ";
/// What the text of an [`Ask`] starts with; one JSON object follows.
pub const ASK_PREFIX: &str = "LEAD-ASK ";
/// The longest message id and name that are taken.
const MAX_TEXT: usize = 200;
/// Messages waiting to be sent, and remembered on the lead's side, at most: the oldest is dropped.
const MAX_KEPT: usize = 64;

/// The agent's computer to the lead's: a message waits on your agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Told {
    /// The agent the message waits on, by its name on the LAN.
    pub agent: String,
    pub msg_id: String,
    /// How far the message was proven, in AgentMux's word for it.
    pub trust: String,
}

/// The lead's computer to the agent's: what the lead does with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ask {
    pub act: String,
    pub msg_id: String,
}

fn fits(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= MAX_TEXT
}

impl Told {
    pub fn wire(&self) -> String {
        format!("{TOLD_PREFIX}{}", serde_json::to_string(self).unwrap_or_default())
    }

    /// The message in `text`, or `None` when it is not exactly one.
    pub fn parse(text: &str) -> Option<Told> {
        let told: Told = serde_json::from_str(text.strip_prefix(TOLD_PREFIX)?).ok()?;
        let whole = fits(&told.agent) && fits(&told.msg_id) && fits(&told.trust);
        whole.then_some(told)
    }

    /// What the lead reads, written by the lead's own AgentMux from the fields, each quoted again here. `machine` is the
    /// computer that told it, as this one knows it.
    pub fn note(&self, machine: &str) -> String {
        format!(
            "[AgentMux] On your LAN peer {}, a message to your agent {} is waiting for you (id {}, trust {}): the sender was not proven. Message with action verify and this id shows that computer's record of it; then dismiss or raise it (a confirm is not given from another computer). Unanswered for 30 minutes it goes to the person there.",
            quote_in_system_note(machine),
            quote_in_system_note(&self.agent),
            quote_in_system_note(&self.msg_id),
            quote_in_system_note(&self.trust)
        )
    }
}

impl Ask {
    pub fn wire(&self) -> String {
        format!("{ASK_PREFIX}{}", serde_json::to_string(self).unwrap_or_default())
    }

    pub fn parse(text: &str) -> Option<Ask> {
        let ask: Ask = serde_json::from_str(text.strip_prefix(ASK_PREFIX)?).ok()?;
        (fits(&ask.act) && fits(&ask.msg_id)).then_some(ask)
    }
}

/// Whether `text` claims to be one of the two.
pub fn is_lead_message(text: &str) -> bool {
    text.starts_with(TOLD_PREFIX) || text.starts_with(ASK_PREFIX)
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|e| e.into_inner())
}

static OUTBOX: LazyLock<Mutex<Vec<(String, Told)>>> = LazyLock::new(Default::default);

/// Queue `told` for the lead `lead` (`Name@machine`).
pub fn queue(lead: &str, told: Told) {
    let mut outbox = lock(&OUTBOX);
    if outbox.len() >= MAX_KEPT {
        outbox.remove(0);
    }
    outbox.push((lead.to_string(), told));
}

/// Everything waiting to be sent, oldest first.
pub fn drain() -> Vec<(String, Told)> {
    std::mem::take(&mut *lock(&OUTBOX))
}

static REACHABLE: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

/// The remote leads (`Name@machine`) that are one approved, pinned LAN peer now, as `srv` last found.
pub fn set_reachable(leads: impl IntoIterator<Item = String>) {
    *lock(&REACHABLE) = leads.into_iter().map(|lead| lead.to_lowercase()).collect();
}

/// Whether the remote lead `lead` can be told and heard. Nobody can until `srv` has looked.
pub fn is_reachable(lead: &str) -> bool {
    lock(&REACHABLE).contains(&lead.to_lowercase())
}

/// A message on another computer that waits for a lead here, as this computer remembers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    /// The lead here: its uid, and the name the other computer knows it by.
    pub lead_uid: String,
    pub lead_name: String,
    /// The agent there.
    pub agent: String,
    pub msg_id: String,
    /// The other computer's own sender name.
    pub sender_id: String,
}

static KEPT: LazyLock<Mutex<Vec<Kept>>> = LazyLock::new(Default::default);

pub fn remember(kept: Kept) {
    let mut all = lock(&KEPT);
    all.retain(|k| !(k.lead_uid == kept.lead_uid && k.msg_id == kept.msg_id && k.sender_id == kept.sender_id));
    if all.len() >= MAX_KEPT {
        all.remove(0);
    }
    all.push(kept);
}

/// The message `msg_id` another computer told the lead `lead_uid` about, the latest when two did. Only that lead finds it.
pub fn find(lead_uid: &str, msg_id: &str) -> Option<Kept> {
    lock(&KEPT).iter().rev().find(|k| k.lead_uid.eq_ignore_ascii_case(lead_uid) && k.msg_id == msg_id).cloned()
}

#[cfg(test)]
#[path = "lead_remote_tests.rs"]
mod tests;

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The messages this machine delivered to each agent (Jekt 2.2, section 4.3): what a link of a provenance chain is made from.
//!
//! An agent that sends a message on the strength of one it received names that message (`act_on`, by the `MSGID=` its marker
//! showed), never the sender, the words, the trust value or a quote. The sending machine looks the message up here and reads
//! all of those from its own record of the delivery, so an agent cannot act on a message it was not delivered, claim a better
//! trust value than the machine gave it, or point a link at another message.
//!
//! The record holds nothing the marker did not already show the agent, plus a digest of the words. It is in memory, like the
//! record of what a person typed (`jekt_quotes`): a restart drops it, and an agent then cannot act on an older message.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard, OnceLock};

use serde_json::Value;

use crate::backend::reactive::types::InjectionRequest;

/// Messages kept per agent: the newest.
pub const PER_AGENT: usize = 64;
/// How long a delivered message can be acted on: seven days, as a person's message can be quoted.
pub const MAX_AGE_SECS: i64 = jekt_core::quote::MAX_QUOTE_AGE_SECS;

/// A message delivered to an agent.
#[derive(Debug, Clone, PartialEq)]
pub struct Delivered {
    /// The id its marker showed (`MSGID=`).
    pub msg: String,
    /// The agent that sent it, as the envelope names it.
    pub from: String,
    /// The first 16 bytes of the SHA-256 of its text, unpadded base64url ([`jekt_core::chain::text_digest`]).
    pub digest: String,
    /// The `TRUST=` value this machine gave it.
    pub trust: String,
    /// The plain quote it carried, when it carried one and this machine did not find it invalid (the root of a chain made from it).
    pub quote: Option<Value>,
    /// What this machine made of that quote (`person-attested`, `person-attested-stale` or `unattested`).
    pub quote_status: Option<String>,
    /// The chain it carried and its status, when it carried one this machine did not find broken (Jekt 2.2): a message sent on the
    /// strength of this one carries the chain on.
    pub chain: Option<Value>,
    pub chain_status: Option<String>,
    /// Another message was delivered to the same agent under the same id: the id no longer names one message, so it is not acted on.
    pub conflict: bool,
    /// When it was delivered (Unix seconds).
    pub at: i64,
}

type Record = HashMap<String, VecDeque<Delivered>>;

fn record_lock() -> MutexGuard<'static, Record> {
    static RECORD: OnceLock<Mutex<Record>> = OnceLock::new();
    RECORD.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// The key an agent's messages are kept under: its name, in lower case.
fn key_of(agent: &str) -> String {
    agent.trim().to_ascii_lowercase()
}

/// Note a message just delivered to `agents` (the names the recipient goes by: a send names it by either). A message that names
/// no sender is not noted: there would be no one for a link to say it acted on a message from.
pub fn note(agents: &[&str], delivered: Delivered) {
    if delivered.from.is_empty() || delivered.msg.is_empty() {
        return;
    }
    let mut all = record_lock();
    for agent in agents.iter().filter(|a| !a.trim().is_empty()) {
        let kept = all.entry(key_of(agent)).or_default();
        // A message delivered twice (a held one that comes back) is one message. A different message under the same id (the id was
        // chosen by its sender) makes the id name neither: it is kept as a conflict, never resolved to the later one.
        let mut entry = delivered.clone();
        if let Some(earlier) = kept.iter().find(|d| d.msg == delivered.msg) {
            entry.conflict = earlier.conflict || earlier.from != delivered.from || earlier.digest != delivered.digest;
        }
        kept.retain(|d| d.msg != delivered.msg);
        kept.push_back(entry);
        while kept.len() > PER_AGENT {
            kept.pop_front();
        }
    }
}

/// Note the delivery of `req` to the agent in pane `block_id`, as its marker showed it: `msgid` is the marker's `MSGID`, `trust` its
/// `TRUST` label and `now` the clock. Called once the message was handed to the agent.
pub fn note_delivery(req: &InjectionRequest, block_id: &str, msgid: &str, trust: &str, now: i64) {
    let Some(from) = req.source_agent.as_deref().filter(|s| !s.is_empty()) else { return };
    let carried = req.v2.as_ref().and_then(|d| d.quote.as_deref()).filter(|q| q.raw.is_some());
    let (quote, quote_status) = (carried.and_then(|q| q.raw.clone()), carried.map(|q| q.status.to_string()));
    let chained = req.v2.as_ref().and_then(|d| d.chain.as_deref()).filter(|c| c.status != "broken");
    let (chain, chain_status) = (chained.map(|c| c.raw.clone()), chained.map(|c| c.status.to_string()));
    let delivered = Delivered { msg: msgid.to_string(), from: from.to_string(), digest: jekt_core::chain::text_digest(&req.message), trust: trust.to_string(), quote, quote_status, chain, chain_status, conflict: false, at: now };
    let ctrl = crate::backend::blockcontroller::get_controller(block_id);
    let (live, stable) = ctrl.map(|c| (c.agent_id(), c.stable_agent_id())).unwrap_or_default();
    note(&[req.target_agent.as_str(), live.as_deref().unwrap_or_default(), stable.as_deref().unwrap_or_default()], delivered);
}

/// The message `act_on` names, delivered to `agent`, or the sentence to tell the agent why a message cannot be acted on.
pub fn find(agent: &str, act_on: &str, now: i64) -> Result<Delivered, String> {
    let act_on = act_on.trim();
    let all = record_lock();
    let found = all.get(&key_of(agent)).and_then(|kept| kept.iter().rev().find(|d| d.msg == act_on));
    match found {
        None => Err("this machine did not deliver a message with that id to you (`act_on` is the MSGID of a message you were shown; after a restart older ones are no longer known)".to_string()),
        Some(d) if d.conflict => Err("more than one message was delivered to you with that id, so it does not name one of them".to_string()),
        Some(d) if now - d.at > MAX_AGE_SECS => Err("that message is older than seven days and can no longer be acted on".to_string()),
        Some(d) => Ok(d.clone()),
    }
}

/// Forget everything noted for `agent`.
pub fn forget(agent: &str) {
    record_lock().remove(&key_of(agent));
}

#[cfg(test)]
#[path = "jekt_delivered_tests.rs"]
mod tests;

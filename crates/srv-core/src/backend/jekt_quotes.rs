// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a person typed to an agent, kept by the machine that heard it, and the signed quote made from it (Jekt v2 draft,
//! section 8, sender side).
//!
//! The machine writes the header that says a person typed a message (`[USER:FROM=user TS=...]`), so only the machine knows
//! what the person said. Each such message is noted here with its words, the person and the time: the record holds genuine
//! person input only (the pane's composer and the Chat pane), never a jekt, a schedule, a broadcast or AgentMux's own input.
//!
//! An agent that wants the receiver to see the words gives a message by the number after `TS=` in the header it was shown
//! (`quote_of`), never the words. [`attest`] looks that message up here, copies the exact text from this record, and signs it with
//! the install's instance key for the one message and recipient it is made for. No route lets an agent supply the text.
//!
//! The record is in memory and also, sealed with the Vault key, in the channel's identity store (`wan.db`), so a message
//! stays quotable for its seven days across a restart and an upgrade. Without the Vault key it is in memory only.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard, OnceLock};

use jekt_core::quote::{self, QuoteError, QuoteSource, MAX_QUOTE_AGE_SECS, MAX_QUOTE_TEXT_BYTES, NONCE_BYTES};
use serde_json::Value;

use crate::backend::storage::wan_identity::{self, WanIdentityStore};
use crate::backend::vault::seal;

/// Messages kept per agent: the newest.
const PER_AGENT: usize = 64;

/// A message a person typed to an agent.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Heard {
    pub person: String,
    /// The exact words, as the person typed them; `None` when they are too long to be quoted.
    pub text: Option<String>,
    /// The second the header carried (`TS=`).
    pub at: i64,
}

type Record = HashMap<String, VecDeque<Heard>>;

fn record_lock() -> MutexGuard<'static, Record> {
    static RECORD: OnceLock<Mutex<Record>> = OnceLock::new();
    RECORD.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// The key an agent's messages are kept under: its name, in lower case, as the envelope names it.
fn key_of(agent: &str) -> String {
    agent.trim().to_ascii_lowercase()
}

/// The copy on disk: the channel's store and the Vault key, when this process holds both.
type Disk<'a> = Option<(&'a WanIdentityStore, &'a seal::Key)>;

fn with_disk<T>(f: impl FnOnce(Disk<'_>) -> T) -> T {
    let (store, key) = (wan_identity::global(), seal::cached());
    f(store.as_deref().zip(key.as_ref()))
}

/// Note that `person` typed `text` to `agent` at second `at`. Called where the machine writes the person's header, with the
/// words the person typed (the header is not part of them).
pub fn record(agent: &str, person: &str, text: &str, at: i64) {
    with_disk(|disk| record_in(disk, agent, person, text, at));
}

fn record_in(disk: Disk<'_>, agent: &str, person: &str, text: &str, at: i64) {
    if agent.trim().is_empty() || person.is_empty() {
        return;
    }
    let text = (!text.is_empty() && text.len() <= MAX_QUOTE_TEXT_BYTES).then(|| text.to_string());
    let mut all = record_lock();
    let kept = all.entry(key_of(agent)).or_default();
    // The same words noted twice (two delivery paths for one message) are one message, not two in the same second.
    if kept.iter().any(|h| h.at == at && h.person == person && h.text == text) {
        return;
    }
    let heard = Heard { person: person.to_string(), text, at };
    kept.push_back(heard.clone());
    while kept.len() > PER_AGENT {
        kept.pop_front();
    }
    drop(all);
    if let Some((store, key)) = disk {
        if let Err(e) = store.person_heard_keep(key, &key_of(agent), &heard, MAX_QUOTE_AGE_SECS, PER_AGENT) {
            tracing::warn!(agent = %agent, "what the person typed was not kept on disk, so a restart will drop it: {e}");
        }
    }
}

/// The second the person's header carries, read from the text srv marked: `None` when it does not start with the mark.
pub fn mark_seconds(marked: &str) -> Option<i64> {
    let line = marked.lines().next()?;
    if !line.starts_with("[USER:FROM=user ") {
        return None;
    }
    line.rsplit("TS=").next()?.strip_suffix(']')?.parse().ok()
}

/// Note a message the machine just marked as the person's own, if it is one: `typed` is what the person wrote and `marked` what
/// the agent receives (`MessageOrigin::as_model_text`). Anything else the machine delivers is not noted. `agents` are the
/// names the agent goes by (its live name and the id it was started with): a send names it by either, so it is kept under each.
pub fn note_person_input(from: &crate::backend::message_origin::MessageOrigin, agents: &[&str], typed: &str, marked: &str) {
    if from.kind != crate::backend::blockcontroller::health::TriggerKind::User {
        return;
    }
    if let Some(at) = mark_seconds(marked) {
        let person = local_person_handle();
        for agent in agents {
            record(agent, &person, typed, at);
        }
    }
}

/// The message `quote_of` names, or the sentence to tell the agent why it cannot be quoted (draft 8.3 step 1).
pub fn find(agent: &str, quote_of: &str, now: i64) -> Result<Heard, String> {
    with_disk(|disk| find_in(disk, agent, quote_of, now))
}

fn find_in(disk: Disk<'_>, agent: &str, quote_of: &str, now: i64) -> Result<Heard, String> {
    let at: i64 = quote_of
        .trim()
        .trim_start_matches("TS=")
        .parse()
        .map_err(|_| "`quote_of` is the number after TS= in the header of a message your person typed to you".to_string())?;
    let name = key_of(agent);
    let mut same: Vec<Heard> = record_lock().get(&name).map(|k| k.iter().filter(|h| h.at == at).cloned().collect()).unwrap_or_default();
    // With what an earlier run heard: both, so two messages in one second still name neither.
    if let Some((store, key)) = disk {
        match store.person_heard_at(key, &name, at) {
            Ok(kept) => kept.into_iter().for_each(|h| {
                if !same.contains(&h) {
                    same.push(h);
                }
            }),
            Err(e) => tracing::warn!(agent = %agent, "what the person typed could not be read from disk: {e}"),
        }
    }
    match same.as_slice() {
        [] => Err("this machine has no message your person typed to you at that time (a jekt, a schedule or your own words cannot be quoted)".to_string()),
        [one] if now - one.at > MAX_QUOTE_AGE_SECS => Err("that message is older than seven days and can no longer be quoted".to_string()),
        [one] => Ok(one.clone()),
        _ => Err("your person typed more than one message to you in that second, so the number does not name one of them".to_string()),
    }
}

/// The signed quote of the message `quote_of` names, for the envelope `msg` going to the agent `to` (draft 8.3 steps 2 and 3).
/// `instance_seed` is the install's instance key. The agent supplied only the number: the words come from this machine's record.
pub fn attest(agent: &str, quote_of: &str, msg: &str, to: &str, now: i64, instance_seed: &[u8]) -> Result<Value, String> {
    attest_as(agent, quote_of, msg, to, now, instance_seed, None)
}

/// [`attest`], naming the person by `known_as`: the id the receiving computer knows this one by, when that is not the one noted
/// with the words.
fn attest_as(agent: &str, quote_of: &str, msg: &str, to: &str, now: i64, instance_seed: &[u8], known_as: Option<&str>) -> Result<Value, String> {
    let heard = find(agent, quote_of, now)?;
    let text = heard.text.as_deref().ok_or_else(|| "that message is too long to quote (16 KiB at most)".to_string())?;
    let seed: [u8; 32] = instance_seed.try_into().map_err(|_| "this machine has no instance key to sign a quote with".to_string())?;
    let key = ed25519_dalek::SigningKey::from_bytes(&seed);
    let mut nonce = [0u8; NONCE_BYTES];
    nonce.copy_from_slice(&uuid::Uuid::new_v4().as_bytes()[..NONCE_BYTES]);
    let source = QuoteSource { person: known_as.unwrap_or(&heard.person), agent, at: heard.at, text, nonce: &nonce, msg, to, now };
    let signed = quote::sign(&source, &key).map_err(|e| match e {
        QuoteError::BadText => "that message cannot be quoted (it has a control character)".to_string(),
        other => format!("that message cannot be quoted ({other})"),
    })?;
    serde_json::to_value(&signed).map_err(|e| e.to_string())
}

/// The quote to carry on the envelope `msg` for `to`, when the agent asked for one (`quote_of`). A quote that cannot be made now
/// (the record or the key changed since the send was accepted) is left off and logged: the message goes without it.
pub fn for_send(source: &str, quote_of: Option<&str>, msg: &str, to: &str, now: i64, instance_seed: Option<&[u8]>) -> Option<Value> {
    for_send_as(source, quote_of, msg, to, now, instance_seed, None)
}

/// [`for_send`] to a computer that knows this one by `known_as`.
pub fn for_send_as(source: &str, quote_of: Option<&str>, msg: &str, to: &str, now: i64, instance_seed: Option<&[u8]>, known_as: Option<&str>) -> Option<Value> {
    let quote_of = quote_of?;
    match attest_as(source, quote_of, msg, to, now, instance_seed.unwrap_or_default(), known_as) {
        Ok(quote) => Some(quote),
        Err(why) => {
            tracing::warn!(source = %source, target = %to, "a quote was asked for and left off: {why}");
            None
        }
    }
}

/// This machine's person as the quote names it: the person id its pairings use, or `local` before it has paired.
pub fn local_person_handle() -> String {
    crate::backend::storage::wan_identity::global()
        .and_then(|w| w.lan_person_get().ok().flatten())
        .map(|(id, _)| id)
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| "local".to_string())
}

#[cfg(test)]
#[path = "jekt_quotes_tests.rs"]
mod tests;

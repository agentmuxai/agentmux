// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The outbox (Jekt 2.1, section 4): a Jekt v2 message to a LAN peer that asked for receipts is kept here, as it was sent, until
//! its end. The schedule is `jekt_core::reliable`; what this module adds is keeping it (`storage::jekt_outbox`), across a
//! restart, and putting the ledger of sent messages (`jekt_receipts`) back from it.
//!
//! A message is sent again by the scheduler in srv (`server::lan_outbox`) with the same id, a new `created` and `attempt` set, and what
//! the first envelope fixed (its times and quote) said again, so a copy has the same digest and the receiver takes it for a copy.

use std::sync::{Arc, OnceLock};

use jekt_core::reliable::{self, Phase, SenderEntry};
use serde::{Deserialize, Serialize};

use crate::backend::jekt_receipts::{self, Restored};
use crate::backend::jekt_v2::Again;
use crate::backend::storage::store::Store;

/// Entries kept live at most: past this, a new message is refused to the agent, and no entry is dropped to make room (section 4.8).
pub const MAX_LIVE: usize = 10_000;
/// How long a message with no `expires` of its own is kept in the outbox (section 4.1, item 1).
pub const LIFETIME_SECS: u64 = 24 * 60 * 60;

static STORE: OnceLock<Arc<Store>> = OnceLock::new();

/// Keep the outbox in `store`, and put what it kept back in the ledger.
pub fn attach_store(store: Arc<Store>) {
    if STORE.set(Arc::clone(&store)).is_ok() {
        restore_all(&store);
    }
}

/// A message in the outbox: how it stands, and what it takes to send it again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub state: Restored,
    /// The message as the agent sent it (`InjectionRequest`, as JSON): its words are put in a new envelope for each attempt.
    pub request: String,
    /// The agent's attributed uid, which the envelope's signer is found by.
    pub caller_uid: String,
    /// What the first envelope fixed: the times it asked for, and the quote it carried.
    pub pin_expires: Option<i64>,
    pub pin_reply_by: Option<i64>,
    pub pin_quote: Option<serde_json::Value>,
    /// The number the message has in its conversation, as the first envelope gave it.
    #[serde(default)]
    pub pin_seq: Option<u64>,
    /// The chain and the action the first envelope carried (Jekt 2.2): a copy says the same.
    #[serde(default)]
    pub pin_chain: Option<serde_json::Value>,
    #[serde(default)]
    pub pin_action: Option<String>,
    /// The sending agent has been told how it ended (`gave up`, or expired with no receipt).
    #[serde(default)]
    pub told: bool,
    /// How it ended, while the sending agent is still to be told ([`owe_note`]).
    #[serde(default)]
    pub tell: Option<String>,
}

/// How long until a row whose sender is still to be told is looked at again.
const TELL_AGAIN_SECS: i64 = 60;

impl Row {
    /// What a later attempt keeps of the first envelope (section 3), with the number of the attempt about to be made.
    pub fn again(&self) -> Again {
        Again { attempt: u64::from(self.state.attempts) + 1, expires: self.pin_expires, reply_by: self.pin_reply_by, quote: self.pin_quote.clone(), seq: self.pin_seq, chain: self.pin_chain.clone(), action: self.pin_action.clone() }
    }
}

/// The part of a jittered delay that is chance, in thousandths, for attempt `attempts` of `msg`: the same each time it is asked, so a
/// schedule read twice says the same time, and different between messages, so senders do not resend in step.
pub fn jitter(msg: &str, attempts: u32) -> i64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in msg.bytes().chain(attempts.to_le_bytes()) {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    i64::try_from(h % (reliable::MAX_JITTER_PER_MILLE as u64 + 1)).unwrap_or(0)
}

/// When the outbox next has to look at an entry: the next attempt, or if none is to be made, the end.
pub fn due_at(entry: &SenderEntry, msg: &str) -> i64 {
    reliable::next_attempt_at(entry, jitter(msg, entry.attempts)).unwrap_or_else(|| end_at(entry))
}

/// When an entry with no further attempt ends: at `expires` for a message the receiver took (`accepted`) or one sent once, and for the
/// rest after the last attempt has had its delay to be answered (never past `expires`).
pub fn end_at(entry: &SenderEntry) -> i64 {
    if entry.accepted || entry.max_attempts <= 1 {
        entry.expires
    } else {
        entry.last_at.saturating_add(reliable::delay_secs(entry.attempts, 0)).min(entry.expires)
    }
}

/// Whether `msg` may be sent now: the outbox has room, or `msg` already has its live entry there. A message tried on a second
/// candidate (the first answered stale, silent, or inconclusive) reuses the entry the first candidate registered, even when
/// that entry took the last slot: refusing it `outbox_full` there would end its resends for want of room it already occupies.
/// An ended row still kept for asking does not count: reusing it would register the message live again past the limit.
pub fn may_send(msg: &str) -> bool {
    room_for(STORE.get().map(|store| &**store), msg)
}

fn room_for(store: Option<&Store>, msg: &str) -> bool {
    store.is_none_or(|s| s.jekt_outbox_live().is_ok_and(|n| n < MAX_LIVE) || s.jekt_outbox_has_live(msg).is_ok_and(|live| live))
}

/// A message was sent (its first attempt is `wire_text`, the envelope text) and is kept: it will be sent again by the schedule when
/// `resend` (its peer advertises it). `request` is the message as the agent sent it. False when nothing could be kept.
pub fn register(request: &str, caller_uid: &str, msg: &str, wire_text: &str, resend: bool, now: i64) -> bool {
    let Some(store) = STORE.get() else { return false };
    let Some(pinned) = crate::backend::jekt_v2::pinned_by(wire_text) else { return false };
    let Some(expires) = pinned.expires else { return false };
    jekt_receipts::put_in_outbox(msg, expires, resend, 0);
    let Some(state) = jekt_receipts::to_keep(msg) else { return false };
    let row = Row { state, request: request.to_string(), caller_uid: caller_uid.to_string(), pin_expires: pinned.expires, pin_reply_by: pinned.reply_by, pin_quote: pinned.quote, pin_seq: pinned.seq, pin_chain: pinned.chain, pin_action: pinned.action, told: false, tell: None };
    keep_in(store, &row, now)
}

fn keep_in(store: &Store, row: &Row, now: i64) -> bool {
    let msg = row.state.msg.as_str();
    let entry = SenderEntry {
        attempts: row.state.attempts,
        max_attempts: row.state.max_attempts,
        last_at: row.state.last_at,
        hop_life_secs: row.state.hop_life_secs,
        expires: row.state.expires,
        accepted: row.state.kept.as_ref().is_some_and(|k| k.state == jekt_core::receipt::State::Accepted),
        terminal: row.state.kept.as_ref().is_some_and(|k| k.state.is_terminal()),
    };
    let owes = row.tell.is_some() && !row.told;
    let ended = row.told || (entry.terminal && !owes);
    let (due, ended_at) = if ended {
        (None, Some(now))
    } else if owes {
        (Some(now + TELL_AGAIN_SECS), None)
    } else {
        (Some(due_at(&entry, msg)), None)
    };
    let Ok(json) = serde_json::to_string(row) else { return false };
    store.jekt_outbox_put(msg, due, ended_at, &json, now).is_ok()
}

/// The row kept for `msg`, if there is one.
pub fn row_of(msg: &str) -> Option<Row> {
    let json = STORE.get()?.jekt_outbox_get(msg).ok().flatten()?;
    serde_json::from_str(&json).ok()
}

/// Something changed for `msg` (an attempt was made, a receipt came): keep what the ledger now says. A message the ledger no longer
/// knows is ended, so it is not looked at again.
pub fn changed(msg: &str, now: i64) {
    let Some(store) = STORE.get() else { return };
    let Some(row) = row_of(msg) else { return };
    keep_in(store, &with_ledger(row, jekt_receipts::to_keep(msg)), now);
}

/// `row` as the ledger now has it, or as told and ended when the ledger has nothing for it.
fn with_ledger(mut row: Row, ledger: Option<Restored>) -> Row {
    match ledger {
        Some(state) => row.state = state,
        None => row.told = true,
    }
    row
}

/// `msg` cannot be sent at this time (its peer is not found): look at it again at `until`, with no attempt counted.
pub fn postpone(msg: &str, until: i64, now: i64) {
    let Some(store) = STORE.get() else { return };
    let Some(row) = row_of(msg) else { return };
    postponed_in(store, &row, until, now);
}

fn postponed_in(store: &Store, row: &Row, until: i64, now: i64) -> bool {
    let Ok(json) = serde_json::to_string(row) else { return false };
    store.jekt_outbox_put(&row.state.msg, Some(until), None, &json, now).is_ok()
}

/// The sending agent is to be told `how` `msg` ended and could not be now (it is not here): the row stays and is looked at again.
pub fn owe_note(msg: &str, how: &str, now: i64) {
    let Some(store) = STORE.get() else { return };
    let Some(row) = row_of(msg) else { return };
    owed_in(store, row, how, now);
}

fn owed_in(store: &Store, mut row: Row, how: &str, now: i64) -> bool {
    row.tell = Some(how.to_string());
    let msg = row.state.msg.clone();
    keep_in(store, &with_ledger(row, jekt_receipts::to_keep(&msg)), now)
}

/// Mark `msg` as told to its sender, and ended. The ledger is told too, so the entry stops counting as pending there and may
/// give way to make room (Jekt 2.1, section 4.8).
pub fn ended(msg: &str, now: i64) {
    jekt_receipts::note_ended(msg);
    let Some(store) = STORE.get() else { return };
    let Some(mut row) = row_of(msg) else { return };
    if let Some(state) = jekt_receipts::to_keep(msg) {
        row.state = state;
    }
    row.told = true;
    keep_in(store, &row, now);
}

/// The agent `from` cancels its message `msg`: the entry is ended, so it is sent no more (the scheduler finds it settled), and it is kept so
/// that the state can still be asked for. `None` for a message that is not from `from`; any state but `cancelled` in the answer says why nothing was cancelled.
pub fn cancel(from: &str, msg: &str, now: i64) -> Option<jekt_receipts::Status> {
    let status = jekt_receipts::cancel(from, msg)?;
    if status.state == "cancelled" {
        ended(msg, now);
    }
    Some(status)
}

/// `msg` was refused with no receipt to say so (`reason`, when the refusal has one): the ledger says refused, and it is not sent again.
/// True when this gave the message its verdict (no receipt had).
pub fn refused(msg: &str, reason: Option<&str>, now: i64) -> bool {
    let first = jekt_receipts::refused_here(msg, reason, now);
    changed(msg, now);
    first
}

/// The live rows whose attempt or end is due at `now`, at most `limit`.
pub fn due(now: i64, limit: usize) -> Vec<Row> {
    let Some(store) = STORE.get() else { return Vec::new() };
    store.jekt_outbox_due(now, limit).unwrap_or_default().iter().filter_map(|json| serde_json::from_str(json).ok()).collect()
}

/// What the scheduler does with an entry now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Send the next attempt.
    Send,
    /// Nothing is due yet: look again at `due_at`.
    Wait,
    /// The entry ends without a receipt: tell the sending agent (`gave up`, or `expired` for a message the receiver took and never ended).
    End(&'static str),
    /// A terminal receipt already ended it.
    Done,
}

/// The step for `msg` at `now`.
pub fn step(msg: &str, now: i64) -> Step {
    let Some(entry) = jekt_receipts::schedule_of(msg) else { return Step::Done };
    let chance = jitter(msg, entry.attempts);
    match reliable::phase(&entry, now, chance) {
        Phase::Done => Step::Done,
        Phase::GaveUp => Step::End("gave up"),
        Phase::Expired => Step::End("expired"),
        Phase::Accepted => Step::Wait,
        Phase::Sent | Phase::Resending { .. } => match reliable::next_attempt_at(&entry, chance) {
            Some(at) if at <= now => Step::Send,
            _ => Step::Wait,
        },
    }
}

fn restore_all(store: &Store) {
    for json in store.jekt_outbox_all().unwrap_or_default() {
        if let Ok(row) = serde_json::from_str::<Row>(&json) {
            let told = row.told;
            let msg = row.state.msg.clone();
            jekt_receipts::restore(row.state);
            // A row told before `ended` was recorded in its kept state comes back not pending, as it ended.
            if told {
                jekt_receipts::note_ended(&msg);
            }
        }
    }
}

#[cfg(test)]
#[path = "jekt_outbox_tests.rs"]
mod tests;

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One delivery, every copy answered (Jekt 2.1, section 4.4): this machine keeps a record of each Jekt v2 message it took that
//! asked for receipts, and answers a copy of one from the record (`jekt_core::reliable::decide_copy`) instead of delivering it
//! again or refusing it as replayed.
//!
//! The record is made when the message is taken: delivered to its agent (`Owed::send`, the one place a receipt for how a
//! message ended is made) or held for it. It is written after the message is durable (the hold row, or the agent's
//! conversation), so what it says `accepted` is always a message this machine still holds; a copy arriving in the instant a
//! crash lands between injecting and recording is a first copy.

use std::sync::{Arc, Mutex, OnceLock};

pub use jekt_core::reliable::Answer;
pub use jekt_core::Refusal;
use jekt_core::receipt::State;
use jekt_core::reliable::{self, Arrival, DedupRecord};

use crate::backend::jekt_receipts::Owed;
use crate::backend::storage::error::StoreError;
use crate::backend::storage::store::Store;

/// Records kept at most; a message past it is refused `busy` (section 4.8), and no record is ever dropped to make room.
const MAX_RECORDS: usize = 20_000;

static STORE: OnceLock<Arc<Store>> = OnceLock::new();
/// Reads and writes of a record happen under this lock, so two copies arriving together cannot both change it.
static RECORDS: Mutex<()> = Mutex::new(());

/// Keep the records in `store`, so a restart does not lose what was taken.
pub fn attach_store(store: Arc<Store>) {
    let _ = STORE.set(store);
}

fn records() -> std::sync::MutexGuard<'static, ()> {
    RECORDS.lock().unwrap_or_else(|e| e.into_inner())
}

/// What to do with a copy of the message `msg` from `source` to `target` that arrived at `now`: its `digest` is what was said
/// and `env` the hash of this attempt's signed bytes. A copy that is answered with a receipt is counted in the record.
/// `Err` when the record can't be read: the message is then neither a first copy nor a later one.
pub fn answer_for(source: &str, target: &str, msg: &str, digest: &str, env: &str, now: i64) -> Result<Answer, StoreError> {
    match STORE.get() {
        Some(store) => answer_in(store, source, target, msg, digest, env, now),
        None => Ok(Answer::First),
    }
}

fn answer_in(store: &Store, source: &str, target: &str, msg: &str, digest: &str, env: &str, now: i64) -> Result<Answer, StoreError> {
    let _together = records();
    let record = store.jekt_dedup_get(source, target, msg, now)?;
    let store_full = record.is_none() && store.jekt_dedup_count(now)? >= MAX_RECORDS;
    let answer = reliable::decide_copy(record.as_ref(), &Arrival { digest, env, now, store_full });
    if let (Answer::Receipt { .. }, Some(mut record)) = (&answer, record) {
        record.note_answer(env);
        if let Err(e) = store.jekt_dedup_put(source, target, msg, &record, now) {
            tracing::warn!(error = %e, "could not count an answer in the dedup record of a jekt");
        }
    }
    Ok(answer)
}

/// A proven message came here after its deadline: how it stands. What is on record, when another copy of it was taken here, whichever
/// way that one came: the id is the sender's and the same on each, the rest of the envelope need not be. Else it has ended now, as
/// expired, and that is kept. `Err` when the record can't be read.
pub fn came_late(owed: &Owed, now: i64) -> Result<(State, Option<Refusal>), StoreError> {
    STORE.get().map_or(Ok((State::Expired, None)), |store| came_late_in(store, owed, now))
}

fn came_late_in(store: &Store, owed: &Owed, now: i64) -> Result<(State, Option<Refusal>), StoreError> {
    let _together = records();
    let (source, target) = (owed.to.as_str(), owed.from.as_str());
    if let Some(kept) = store.jekt_dedup_get(source, target, &owed.msg, now)? {
        return Ok((kept.state, kept.reason.as_deref().and_then(Refusal::from_code)));
    }
    if let Err(e) = store.jekt_dedup_put(source, target, &owed.msg, &new_record(owed, State::Expired, now), now) {
        crate::backend::delivered_record::write_failed();
        tracing::warn!(error = %e, "could not keep the dedup record of a jekt");
    }
    Ok((State::Expired, None))
}

fn new_record(owed: &Owed, state: State, now: i64) -> DedupRecord {
    DedupRecord::new(state, &owed.digest, &owed.env, owed.expires, now, agentmux_common::jekt_windows::REPLAY_MEMORY_SECS)
}

/// The message `owed` is about reached `state` (taken for its agent, delivered, expired): keep it. The record is made on the first
/// state and changed after; a row from before the digest was kept is not recorded.
pub fn note(owed: &Owed, state: State, reason: Option<Refusal>, now: i64) {
    if let Some(store) = STORE.get() {
        note_in(store, owed, state, reason, now);
    }
}

fn note_in(store: &Store, owed: &Owed, state: State, reason: Option<Refusal>, now: i64) {
    // A refusal with no reason is still how the message ended: recorded, so a copy is answered `refused` and not
    // `accepted` for a message this machine has already refused. Only a row from before the digest was kept makes
    // no record (there is nothing to answer a copy against).
    if owed.digest.is_empty() {
        return;
    }
    let _together = records();
    let source = owed.to.as_str();
    let target = owed.from.as_str();
    let kept = match store.jekt_dedup_get(source, target, &owed.msg, now) {
        Ok(kept) => kept,
        Err(e) => {
            tracing::warn!(error = %e, "could not read the dedup record of a jekt");
            return;
        }
    };
    let mut record = kept.unwrap_or_else(|| new_record(owed, state, now));
    if record.state.is_terminal() && !state.is_terminal() {
        return; // `accepted` after the end changes nothing
    }
    record.state = state;
    record.reason = reason.map(|r| r.code().to_string());
    if let Err(e) = store.jekt_dedup_put(source, target, &owed.msg, &record, now) {
        crate::backend::delivered_record::write_failed();
        tracing::warn!(error = %e, "could not keep the dedup record of a jekt");
    }
}

#[cfg(test)]
#[path = "jekt_dedup_tests.rs"]
mod tests;

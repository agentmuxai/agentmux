// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What srv delivered to a provider that echoes the prompt into its own output, and where each
//! message came from (docs/specs/SPEC_MESSAGE_ORIGIN_AND_ONE_CONTAINER_2026_10_25.md §8, P3).
//!
//! srv writes no user record for such a provider, so the line in its transcript is the provider's
//! own, and nothing in it says who sent the words. The delivery path says which text it handed to
//! which block ([`expect`]); the place that stores the provider's output asks whether a user line
//! is one of those ([`take`]) and, when it is, signs the origin onto the line
//! (`append::append_output_line`). Matching is by block and exact text, oldest first, the way
//! `viewer::origin` pairs a phone's message. A line nobody expected gets no origin: it is untyped,
//! and a viewer shows it in the container, never as the human.
//!
//! A block's entries are dropped when its process ends ([`forget`]): it will echo nothing more. One
//! nobody takes within [`KEEP`] goes too, and a block holds at most [`PER_BLOCK`], so words typed
//! faster than a provider echoes them can't grow it.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::backend::message_origin::RecordOrigin;

/// How long a delivered message waits for the provider's echo. A message sent during a long turn is
/// echoed only when its own turn starts, so this is long.
pub const KEEP: Duration = Duration::from_secs(24 * 60 * 60);

/// The most entries kept for one block; the oldest goes first.
pub const PER_BLOCK: usize = 64;

struct Expected {
    /// Which call of [`expect`] made it, for [`retract`].
    id: u64,
    block_id: String,
    text: String,
    record: RecordOrigin,
    at: Instant,
}

static EXPECTED: OnceLock<parking_lot::Mutex<Vec<Expected>>> = OnceLock::new();
/// Entries waiting, read without the lock so storing a line costs nothing while none are.
static WAITING: AtomicUsize = AtomicUsize::new(0);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn expected() -> &'static parking_lot::Mutex<Vec<Expected>> {
    EXPECTED.get_or_init(|| parking_lot::Mutex::new(Vec::new()))
}

fn prune(list: &mut Vec<Expected>, now: Instant) {
    list.retain(|e| now.duration_since(e.at) < KEEP);
}

/// `text` was delivered to `block_id`'s provider, from `record`. Returns the entry, for [`retract`].
pub fn expect(block_id: &str, text: &str, record: RecordOrigin) -> u64 {
    let mut list = expected().lock();
    let now = Instant::now();
    prune(&mut list, now);
    if list.iter().filter(|e| e.block_id == block_id).count() >= PER_BLOCK {
        if let Some(oldest) = list.iter().position(|e| e.block_id == block_id) {
            list.remove(oldest);
        }
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    list.push(Expected { id, block_id: block_id.to_string(), text: text.trim().to_string(), record, at: now });
    WAITING.store(list.len(), Ordering::Release);
    id
}

/// The delivery behind `entry` failed after all: that entry is taken back, not an older one with the same words.
pub fn retract(entry: u64) {
    let mut list = expected().lock();
    list.retain(|e| e.id != entry);
    WAITING.store(list.len(), Ordering::Release);
}

/// `block_id`'s process ended: what still waits for its echo will not get one.
pub fn forget(block_id: &str) {
    if WAITING.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut list = expected().lock();
    list.retain(|e| e.block_id != block_id);
    WAITING.store(list.len(), Ordering::Release);
}

/// The record for the user line `text` of `block_id`'s output, taken out of the ledger; `None`
/// when srv delivered no such message (or already paired it).
pub fn take(block_id: &str, text: &str) -> Option<RecordOrigin> {
    if WAITING.load(Ordering::Acquire) == 0 {
        return None;
    }
    let text = text.trim();
    let mut list = expected().lock();
    prune(&mut list, Instant::now());
    WAITING.store(list.len(), Ordering::Release);
    let at = list.iter().position(|e| e.block_id == block_id && e.text == text)?;
    let record = list.remove(at).record;
    WAITING.store(list.len(), Ordering::Release);
    Some(record)
}

#[cfg(test)]
#[path = "origin_ledger_tests.rs"]
mod tests;

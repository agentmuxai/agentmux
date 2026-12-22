// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The same message arriving twice, once over the LAN and once through the cloud relay.
//!
//! A sender that does not hear the LAN delivery's answer in time sends the message again through the relay, so the receiver
//! gets two copies (each with its own message id) and each one starts a turn. A copy that arrives by the other network tier
//! within [`WINDOW_MS`] of one with the same sender, recipient and words is that duplicate and is not delivered again; the
//! sender is told it was delivered, which it was. Two copies by the same tier are never merged: a person or agent that says
//! the same thing twice over one path meant to.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, OnceLock};

use super::types::{InjectionRequest, InjectionResponse};

/// How long a delivered message is remembered: the relay's retry lands within this.
pub const WINDOW_MS: u64 = 120_000;

/// The most messages kept; the oldest go first.
const MAX_KEPT: usize = 512;

struct Seen {
    tier: &'static str,
    at: u64,
}

fn seen() -> &'static Mutex<HashMap<(String, String, u64), Seen>> {
    static SEEN: OnceLock<Mutex<HashMap<(String, String, u64), Seen>>> = OnceLock::new();
    SEEN.get_or_init(Default::default)
}

/// The sender's name as it arrived, in lower case. Not shortened at an `@`: a person's agent reaches a LAN peer as `name@handle`
/// (apart from the recipient's own fleet's `name`), and the two must never be taken for one sender.
fn sender_key(source: &str) -> String {
    source.trim().to_ascii_lowercase()
}

fn words_hash(text: &str) -> u64 {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

fn key_of(target: &str, source: &str, text: &str) -> (String, String, u64) {
    (target.trim().to_ascii_lowercase(), sender_key(source), words_hash(text))
}

fn tier_of(tier: &str) -> Option<&'static str> {
    match tier {
        "lan" => Some("lan"),
        "wan" => Some("wan"),
        _ => None,
    }
}

/// Whether the other network tier already delivered this message to `target` (the resolved pane's id, not a name that can be re-bound): `tier` is the tier of the copy that has just
/// arrived (`"lan"` or `"wan"`; any other is never a duplicate). Nothing is noted here: a copy is a duplicate only of a
/// message that was delivered ([`note_delivered`]), so a delivery that failed is still retried by the other tier. A match is
/// used up: one delivered message makes one copy a duplicate, never every later message with the same words.
pub fn is_cross_tier_duplicate(target: &str, source: &str, tier: &str, text: &str, now_ms: u64) -> bool {
    let Some(tier) = tier_of(tier) else { return false };
    if text.trim().is_empty() {
        return false;
    }
    let mut kept = seen().lock().unwrap_or_else(|e| e.into_inner());
    let key = key_of(target, source, text);
    let matched = kept.get(&key).is_some_and(|earlier| earlier.tier != tier && now_ms.saturating_sub(earlier.at) <= WINDOW_MS);
    if matched {
        kept.remove(&key);
    }
    matched
}

/// Note that a message was delivered to `target` over `tier`, so the other tier's copy of it is dropped.
pub fn note_delivered(target: &str, source: &str, tier: &str, text: &str, now_ms: u64) {
    let Some(tier) = tier_of(tier) else { return };
    if text.trim().is_empty() {
        return;
    }
    let mut kept = seen().lock().unwrap_or_else(|e| e.into_inner());
    kept.retain(|_, s| now_ms.saturating_sub(s.at) <= WINDOW_MS);
    if kept.len() >= MAX_KEPT {
        if let Some(oldest) = kept.iter().min_by_key(|(_, s)| s.at).map(|(k, _)| k.clone()) {
            kept.remove(&oldest);
        }
    }
    kept.insert(key_of(target, source, text), Seen { tier, at: now_ms });
}

/// Whether a message carries files: the words alone then do not say a copy of it is the same message.
pub fn carries_files(req: &InjectionRequest) -> bool {
    req.files.as_ref().is_some_and(|f| !f.is_empty()) || req.files_delivery.is_some()
}

/// The answer for the other network tier's copy of a message already delivered (the relay's retry of a LAN message whose answer
/// was late), which is not delivered again: the sender is told it was delivered, which it was (this module). Keyed by the
/// resolved pane, not the name, and never for a message that carries files. `None` for every other message.
pub fn duplicate_response(req: &InjectionRequest, sanitized: &str, request_id: &str, block_id: &str, now: u64) -> Option<InjectionResponse> {
    let source = req.source_agent.as_deref().unwrap_or("");
    let tier = req.delivery_tier.as_deref().unwrap_or("host");
    if carries_files(req) || !super::cross_tier_dup::is_cross_tier_duplicate(block_id, source, tier, sanitized, now) {
        return None;
    }
    tracing::info!(target = %req.target_agent, source = %source, tier, "a copy of a message the other network tier delivered: not delivered again");
    Some(InjectionResponse {
        deferred: None,
        success: true,
        request_id: request_id.to_string(),
        block_id: Some(block_id.to_string()),
        error: None,
        timestamp: now,
        effective_tier: None,
        requires_stop: None,
        channel_verified: req.channel_verified,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_797_281_392_000;

    #[test]
    fn the_other_tiers_copy_of_a_delivered_message_is_a_duplicate() {
        assert!(!is_cross_tier_duplicate("dup-narko-a", "Masty", "lan", "the result", T0), "nothing was delivered yet");
        note_delivered("dup-narko-a", "Masty", "lan", "the result", T0);
        assert!(is_cross_tier_duplicate("dup-narko-a", "MASTY", "wan", "the result", T0 + 28_000));
        assert!(!is_cross_tier_duplicate("dup-narko-a", "masty", "wan", "the result", T0 + 29_000), "one delivery makes one copy a duplicate, not every later message");
    }

    #[test]
    fn another_persons_agent_is_not_the_recipients_own_agent_of_the_same_name() {
        note_delivered("dup-narko-g", "helper@pat", "lan", "same words", T0);
        assert!(!is_cross_tier_duplicate("dup-narko-g", "helper", "wan", "same words", T0 + 1_000));
    }

    #[test]
    fn a_message_whose_delivery_failed_is_not_a_duplicate_of_anything() {
        // Nothing noted: the relay's retry of a message the LAN did not deliver goes through.
        assert!(!is_cross_tier_duplicate("dup-narko-f", "masty", "wan", "retry me", T0));
    }

    #[test]
    fn the_same_tier_twice_is_two_messages_and_a_late_copy_is_a_new_one() {
        note_delivered("dup-narko-b", "masty", "lan", "ok", T0);
        assert!(!is_cross_tier_duplicate("dup-narko-b", "masty", "lan", "ok", T0 + 5_000));
        assert!(!is_cross_tier_duplicate("dup-narko-b", "masty", "wan", "ok", T0 + WINDOW_MS + 1), "a copy long after is a new message");
    }

    #[test]
    fn other_words_another_sender_another_recipient_or_a_local_tier_are_not_duplicates() {
        note_delivered("dup-narko-c", "masty", "lan", "one", T0);
        assert!(!is_cross_tier_duplicate("dup-narko-c", "masty", "wan", "two", T0 + 1_000));
        assert!(!is_cross_tier_duplicate("dup-narko-c", "posa", "wan", "one", T0 + 1_000));
        assert!(!is_cross_tier_duplicate("dup-narko-d", "masty", "wan", "one", T0 + 1_000));
        assert!(!is_cross_tier_duplicate("dup-narko-c", "masty", "host", "one", T0 + 1_000));
        note_delivered("dup-narko-e", "masty", "lan", "  ", T0);
        assert!(!is_cross_tier_duplicate("dup-narko-e", "masty", "wan", "  ", T0 + 1));
    }
}

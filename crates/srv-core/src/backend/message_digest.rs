// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The message digest: a status that needs no answer waits for a warm, idle agent and goes with others, instead of
//! starting a turn of its own (`SPEC_JEKT_HOLD_FOR_COLD_SESSIONS_2026_10_25.md` §10). Off unless the agent's own
//! `message_digest` setting is on. This module is the setting, the rules and the limits; `server/jekt_digest.rs`
//! applies them, and the held rows are the durable-jekt hold's, with the reason [`REASON_DIGEST`].

use std::sync::atomic::{AtomicBool, Ordering};

use super::reactive::types::InjectionRequest;
use super::storage::store::Store;

/// The held row's reason, and `held_reason` in the sender's answer.
pub const REASON_DIGEST: &str = "digest";

/// The agent definition's content that switches the digest on for one agent.
pub const CONTENT_TYPE: &str = "agent:message_digest";

/// The longest a message waits before it goes by itself.
pub const WAIT_MS: i64 = 10 * 60 * 1000;

/// As many waiting messages as this go at once.
pub const MAX_WAITING: i64 = 8;

/// Whether the digest is on for the agent `uid`. Off by default, and off when the store cannot say.
pub fn enabled(store: &Store, uid: &str) -> bool {
    store.agent_content_get(uid, CONTENT_TYPE).ok().flatten().is_some_and(|c| c.content == "on")
}

/// Switch the digest on or off for the agent `uid`.
pub fn set(store: &Store, uid: &str, on: bool) -> Result<(), String> {
    if on {
        let content = super::storage::AgentContent {
            agent_id: uid.to_string(),
            content_type: CONTENT_TYPE.to_string(),
            content: "on".to_string(),
            updated_at: agentmux_common::time::now_ms(),
        };
        store.agent_content_set(&content).map_err(|e| e.to_string())
    } else {
        store.agent_content_delete(uid, CONTENT_TYPE).map(|_| ()).map_err(|e| e.to_string())
    }
}

/// The kind of a message as its sender named it: from the checked envelope, or from the terms of a message made here.
/// A message that names none has none, whatever its reply says.
fn named_kind(req: &InjectionRequest) -> Option<&str> {
    match req.v2.as_ref() {
        Some(delivery) => Some(delivery.kind),
        None => req.terms.as_deref().and_then(|t| t.kind.as_deref()),
    }
}

/// When the sender's message stops being deliverable (ms), by whichever of its expiries comes first.
pub fn expiry_of(req: &InjectionRequest, now_ms: i64) -> Option<i64> {
    let asked = req.terms.as_deref().and_then(|t| t.expires_in).map(|secs| now_ms.saturating_add(i64::try_from(secs).unwrap_or(i64::MAX).saturating_mul(1000)));
    let proven = req.v2.as_ref().and_then(|d| d.expires).map(|secs| secs.saturating_mul(1000));
    [req.expires_at_ms, asked, proven].into_iter().flatten().min()
}

/// Why `req` goes at once, or `None` when it may wait in a digest. Only a plain `info`, `status` or `result` that asked
/// for no reply, from a proven sender, with nothing a held row would lose and nothing that could be a reason to act.
/// `proven_peer`: the LAN or WAN checks proved the sender. Anything unclear goes at once.
pub fn why_at_once(req: &InjectionRequest, proven_peer: bool, now_ms: i64) -> Option<&'static str> {
    if super::cold_hold::asks_to_wake(req.priority.as_deref()) {
        return Some("it is urgent");
    }
    if !matches!(named_kind(req), Some("info" | "status" | "result")) {
        return Some("its kind is not info, status or result");
    }
    if req.reply.as_deref() != Some("none") {
        return Some("it may want a reply");
    }
    if let Some(why) = super::cold_hold::why_not_routine(req, proven_peer) {
        return Some(why);
    }
    if req.in_reply_to.is_some() {
        return Some("it answers a message");
    }
    if req.terms.as_deref().is_some_and(|t| t.quote_of.is_some() || t.act_on.is_some() || t.action.is_some()) {
        return Some("it carries a person's words or asks for an action");
    }
    // What a held row does not keep: a message that has any of it goes now, whole.
    if req.v2.as_ref().is_some_and(|d| d.quote.is_some() || d.chain.is_some()) {
        return Some("it carries a quote or a chain");
    }
    if req.v2.as_ref().is_some_and(|d| d.service.is_some()) {
        return Some("it is a service's message");
    }
    if req.v2.as_ref().is_some_and(|d| d.due.is_some()) {
        return Some("its sender is owed a receipt");
    }
    if req.v2.as_ref().is_some_and(|d| d.order.is_some()) {
        return Some("it is numbered in its conversation");
    }
    if req.chat.is_some() || req.scheduler_fire.is_some() || req.drone_run.is_some() {
        return Some("it comes from a chat, a schedule or a drone");
    }
    if req.lan_person.is_some() {
        return Some("it is from another person's agent");
    }
    if req.reagent_sig.is_some() || req.reagent_verified.is_some() {
        return Some("it is a signed service notice");
    }
    if expiry_of(req, now_ms).is_some_and(|at| at <= now_ms.saturating_add(WAIT_MS)) {
        return Some("it would expire before the digest goes");
    }
    None
}

/// Whether `count` waiting messages, the oldest sent at `oldest_ms`, have waited enough to go by themselves.
pub fn due(count: i64, oldest_ms: i64, now_ms: i64) -> bool {
    count >= MAX_WAITING || now_ms.saturating_sub(oldest_ms) >= WAIT_MS
}

/// Whether any message may be waiting in a digest. Only a hint that spares a wake-up of the replay on every turn: the
/// rows are the truth, and every replay pass sets it from them.
static WAITING: AtomicBool = AtomicBool::new(false);

pub fn note_waiting(any: bool) {
    WAITING.store(any, Ordering::Relaxed);
}

pub fn any_waiting() -> bool {
    WAITING.load(Ordering::Relaxed)
}

/// An agent's turn has just started: wake the replay, so what waits for it joins that turn.
pub fn turn_started() {
    if any_waiting() {
        super::reactive::held_jekt_wake().notify_one();
    }
}

#[cfg(test)]
#[path = "message_digest_tests.rs"]
mod tests;

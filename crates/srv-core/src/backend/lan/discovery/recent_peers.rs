// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Peers that dropped out of the list but were heard from not long ago, kept to look a sender's key up with.
//!
//! A peer is listed only while its mDNS record is fresh (`peer_staleness_window_secs`), and a peer that announces itself
//! rarely drops out of the list for a while although it is running and reachable. A message it sends in that time arrives
//! signed, and the receiver asks every listed peer for the sender's key: none has it, the answer "no key" is remembered
//! for a minute, and the message is shown as `network-claimed` although the sender is a paired machine. So a key lookup
//! that found nothing among the listed peers asks the ones that went quiet most recently as well.
//!
//! Only the question is widened. What the answer is worth is decided as before: a key is pinned only when a trusted
//! install vouches for it, and a key that differs from the pin is refused.

use std::collections::HashMap;
use std::sync::Mutex;

use super::{peer_staleness_window_secs, LanInstance};

/// How long after it went quiet a peer is still asked for a sender's key.
const KEEP_SECS: u64 = 6 * 3600;
/// At most this many quiet peers are remembered; the oldest go first.
const MAX_KEPT: usize = 64;

type Kept = HashMap<(String, u16), (LanInstance, u64)>;

#[cfg(not(test))]
fn kept() -> std::sync::MutexGuard<'static, Kept> {
    static KEPT: std::sync::OnceLock<Mutex<Kept>> = std::sync::OnceLock::new();
    KEPT.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Each test has a list of its own (it runs on a thread of its own), so none asks the quiet peers of another.
#[cfg(test)]
fn kept() -> std::sync::MutexGuard<'static, Kept> {
    thread_local!(static KEPT: &'static Mutex<Kept> = Box::leak(Box::default()));
    KEPT.with(|k| *k).lock().unwrap_or_else(|e| e.into_inner())
}

/// `instances` without the peers stale at `now` (what the periodic sweep does), the ones removed being remembered as quiet.
/// Whether any was removed.
pub(super) fn sweep(instances: &mut HashMap<String, LanInstance>, now: u64) -> bool {
    let before = instances.len();
    let mut quiet = Vec::new();
    instances.retain(|_, inst| {
        let fresh = now.saturating_sub(inst.last_seen) <= peer_staleness_window_secs(inst.other_ttl_secs);
        if !fresh {
            quiet.push(inst.clone());
        }
        fresh
    });
    remember(quiet, now);
    instances.len() != before
}

pub(super) fn remember(quiet: Vec<LanInstance>, now: u64) {
    if quiet.is_empty() {
        return;
    }
    let mut kept = kept();
    for inst in quiet.into_iter().filter(|i| !i.address.is_empty() && !i.auth_key.is_empty()) {
        let heard = inst.last_seen;
        kept.insert((inst.address.clone(), inst.port), (inst, heard));
    }
    kept.retain(|_, (_, heard)| now.saturating_sub(*heard) <= KEEP_SECS + super::LAN_PEER_STALE_TIMEOUT_CEIL_SECS);
    while kept.len() > MAX_KEPT {
        let Some(oldest) = kept.iter().min_by_key(|(_, (_, heard))| *heard).map(|(k, _)| k.clone()) else { break };
        kept.remove(&oldest);
    }
}

/// The quiet peers worth asking for a sender's key at `now`: heard from within [`KEEP_SECS`] of going quiet, and not
/// among `listed` (those were just asked).
pub(super) fn to_ask(listed: &[LanInstance], now: u64) -> Vec<LanInstance> {
    let mut quiet: Vec<LanInstance> = kept()
        .values()
        .filter(|(inst, heard)| {
            let went_quiet = heard.saturating_add(peer_staleness_window_secs(inst.other_ttl_secs));
            now.saturating_sub(went_quiet) <= KEEP_SECS
        })
        .filter(|(inst, _)| !listed.iter().any(|l| l.address == inst.address && l.port == inst.port))
        .map(|(inst, _)| inst.clone())
        .collect();
    quiet.sort_by(|a, b| b.last_seen.cmp(&a.last_seen));
    quiet
}

/// Every quiet peer kept, for a directed probe to a swept peer's last-known
/// address ([`super::udp_peers`]): the sweep drops the entry from the live
/// table, but the peer may still be running and answering.
pub(super) fn kept_peers() -> Vec<LanInstance> {
    kept().values().map(|(inst, _)| inst.clone()).collect()
}

#[cfg(test)]
#[path = "recent_peers_tests.rs"]
mod tests;

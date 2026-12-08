// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an unpaired machine tried to do here, counted for the Swarm ("<host> tried to reach you (3 times)",
//! `SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` section 5.2). Only counts and the last reason are kept: no text of a refused
//! message, and no agent is woken.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// At most this many machines are remembered at once.
const MAX_SOURCES: usize = 64;

/// One machine that was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Refused {
    /// The install id when the request proved one, else `""`.
    pub install_id: String,
    pub count: u32,
    pub last_at: i64,
    pub reason: String,
}

static REFUSED: LazyLock<Mutex<HashMap<String, Refused>>> = LazyLock::new(Default::default);

fn refused() -> std::sync::MutexGuard<'static, HashMap<String, Refused>> {
    REFUSED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Count one refusal of `install_id` (empty for a request that proved none).
pub(crate) fn note(install_id: &str, reason: &str) {
    let now = agentmux_common::time::now_secs();
    let mut seen = refused();
    if seen.len() >= MAX_SOURCES && !seen.contains_key(install_id) {
        // Forget the one not heard from for longest, so a flood of new ids cannot grow this.
        if let Some(oldest) = seen.iter().min_by_key(|(_, r)| r.last_at).map(|(k, _)| k.clone()) {
            seen.remove(&oldest);
        }
    }
    let entry = seen.entry(install_id.to_string()).or_insert_with(|| Refused { install_id: install_id.to_string(), count: 0, last_at: now, reason: String::new() });
    entry.count = entry.count.saturating_add(1);
    entry.last_at = now;
    entry.reason = reason.to_string();
}

/// Every machine refused, most recent first.
#[allow(dead_code)] // read by the Swarm panel of the pairing screens
pub(crate) fn list() -> Vec<Refused> {
    let mut all: Vec<Refused> = refused().values().cloned().collect();
    all.sort_by_key(|r| std::cmp::Reverse(r.last_at));
    all
}

/// The count for one install.
#[cfg(test)]
pub(crate) fn count_of(install_id: &str) -> u32 {
    refused().get(install_id).map_or(0, |r| r.count)
}

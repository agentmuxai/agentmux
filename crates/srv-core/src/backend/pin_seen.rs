// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! When the key or install a name is pinned to was last seen speaking for it. A change of a pin that another install is asking for
//! is refused at once when both speak for the name in the same short window (`SPEC_UNVOUCHED_PIN_CHANGES_REVIEWED_BY_THE_SUPER_AGENT`,
//! section 5), and this is the pinned side of that comparison; the refused side is what the refusal itself records. Kept in memory
//! only: it is a few minutes' fact, and a restart starts it empty, which refuses nothing.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// Names remembered at most; a full list drops its oldest.
const MAX_KEPT: usize = 4096;

static SEEN: LazyLock<Mutex<HashMap<String, i64>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn key(kind: &str, agent: &str, channel: &str) -> String {
    format!("{kind}\u{1f}{}\u{1f}{channel}", agent.to_lowercase())
}

/// The pinned key (`lan`) or install (`wan`) of this name spoke for it just now.
pub fn note(kind: &str, agent: &str, channel: &str) {
    note_at(kind, agent, channel, agentmux_common::time::now_secs());
}

/// [`note`] at a given time, in seconds.
pub fn note_at(kind: &str, agent: &str, channel: &str, now: i64) {
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.len() >= MAX_KEPT && !seen.contains_key(&key(kind, agent, channel)) {
        if let Some(oldest) = seen.iter().min_by_key(|(_, t)| **t).map(|(k, _)| k.clone()) {
            seen.remove(&oldest);
        }
    }
    seen.insert(key(kind, agent, channel), now);
}

/// Seconds since the pinned key or install of this name was last seen, if it was seen since this srv started.
pub fn age_secs(kind: &str, agent: &str, channel: &str, now: i64) -> Option<i64> {
    SEEN.lock().unwrap_or_else(|e| e.into_inner()).get(&key(kind, agent, channel)).map(|t| (now - t).max(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_remembered_by_kind_agent_and_channel_and_ages() {
        note_at("lan", "Seen-A", "", 1_000);
        assert_eq!(age_secs("lan", "seen-a", "", 1_030), Some(30));
        assert_eq!(age_secs("wan", "seen-a", "", 1_030), None, "another kind is another name");
        assert_eq!(age_secs("wan", "seen-a", "stable", 1_030), None);
        note_at("wan", "seen-a", "stable", 1_020);
        assert_eq!(age_secs("wan", "seen-a", "stable", 1_030), Some(10));
        assert_eq!(age_secs("lan", "seen-never", "", 1_030), None);
    }
}

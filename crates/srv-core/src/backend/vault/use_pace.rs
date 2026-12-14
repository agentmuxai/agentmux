// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How much an agent may use the Vault in an hour (docs/specs/SPEC_VAULT_AGENTS_USE_SECRETS_WITHOUT_APPROVAL_RECORDED_2026_12_14.md
//! §5). A use that needs no card is bounded by a pace instead: never a permission, only how fast one misled agent can go
//! before the person looks. A call over the budget is refused at once with the time the budget next has room. The budget
//! resets by itself as the hour slides.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::pace::{room_at, when, WINDOW_MS};

/// Uses of any entry by one agent in the window.
pub const USES: usize = 120;
/// Uses of one entry by one agent in the window.
pub const USES_PER_ENTRY: usize = 60;
/// Different entries one agent uses in the window.
pub const ENTRIES: usize = 20;

/// Whole minutes from `now` to `at` (ms), at least one.
fn minutes_until(now: i64, at: i64) -> u32 {
    u32::try_from(((at - now).max(0) + 59_999) / 60_000).unwrap_or(u32::MAX).max(1)
}

#[derive(Default)]
pub struct UsePace {
    log: Mutex<HashMap<String, Vec<(i64, String)>>>,
}

impl UsePace {
    /// Counts one use of `entry` by `agent` at `now` (ms), or refuses it, saying when there is room.
    pub fn admit(&self, agent: &str, entry: &str, now: i64) -> Result<(), (String, u32)> {
        let mut log = self.log.lock().unwrap_or_else(|p| p.into_inner());
        let mine = log.entry(agent.to_string()).or_default();
        mine.retain(|(at, _)| now - at < WINDOW_MS);
        let of_entry: Vec<i64> = mine.iter().filter(|(_, e)| e == entry).map(|(t, _)| *t).collect();
        let refuse = |what: String, at: i64| Err((format!("this agent has {what}; the Vault's pace for uses gives it room again {}", when(now, at)), minutes_until(now, at)));
        if mine.len() >= USES {
            return refuse(format!("used the Vault {} times in the last hour (at most {USES})", mine.len()), room_at(mine.iter().map(|(t, _)| *t).collect(), USES, 1));
        }
        if of_entry.len() >= USES_PER_ENTRY {
            return refuse(format!("used one entry {} times in the last hour (at most {USES_PER_ENTRY})", of_entry.len()), room_at(of_entry, USES_PER_ENTRY, 1));
        }
        let mut distinct: Vec<&str> = mine.iter().map(|(_, e)| e.as_str()).collect();
        distinct.sort_unstable();
        distinct.dedup();
        if of_entry.is_empty() && distinct.len() >= ENTRIES {
            let firsts: Vec<i64> = distinct.iter().filter_map(|d| mine.iter().filter(|(_, e)| e == d).map(|(t, _)| *t).max()).collect();
            return refuse(format!("used {} different entries in the last hour (at most {ENTRIES})", distinct.len()), room_at(firsts, ENTRIES, 1));
        }
        mine.push((now, entry.to_string()));
        Ok(())
    }
}

/// The one budget every use counts against.
pub fn use_pace() -> &'static UsePace {
    static PACE: OnceLock<UsePace> = OnceLock::new();
    PACE.get_or_init(UsePace::default)
}

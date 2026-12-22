// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How often an agent may have one login's one-time code made in an hour
//! (docs/specs/SPEC_VAULT_AUTHENTICATOR_CODES_AND_PASSKEYS_2026_12_16.md §4.1). A code goes ahead on the agent's reason with
//! no card, so this is the bound on one misled agent: a pace for each login, never a permission. It sits beside the
//! Vault's pace for every use and is counted when a code is made, whether it is typed into a page or handed to a command.
//! A call over the budget is refused at once with the time there is room again. The budget slides by itself.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::pace::{room_at, when, WINDOW_MS};

/// Codes of one login in the window, for every agent together: a sign-in needs a few, never twenty-one.
pub const CODES_PER_LOGIN: usize = 20;

#[derive(Default)]
pub struct CodePace {
    log: Mutex<HashMap<String, Vec<i64>>>,
}

impl CodePace {
    /// Counts one code of `entry` made at `now` (ms), or refuses it, saying when there is room.
    pub fn admit(&self, entry: &str, now: i64) -> Result<(), String> {
        let mut log = self.log.lock().unwrap_or_else(|p| p.into_inner());
        let mine = log.entry(entry.to_string()).or_default();
        mine.retain(|at| now - at < WINDOW_MS);
        if mine.len() >= CODES_PER_LOGIN {
            let at = room_at(mine.clone(), CODES_PER_LOGIN, 1);
            return Err(format!("{} one-time codes of this login were made in the last hour (at most {CODES_PER_LOGIN}); the Vault gives it room again {}", mine.len(), when(now, at)));
        }
        mine.push(now);
        Ok(())
    }

    /// Gives back the code `admit` counted for `entry` at `now`: a code that was never made (the seed failed) is not a use.
    pub fn refund(&self, entry: &str, now: i64) {
        let mut log = self.log.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(mine) = log.get_mut(entry) {
            if let Some(i) = mine.iter().rposition(|t| *t == now) {
                mine.remove(i);
            }
        }
    }
}

/// The one budget every code counts against.
pub fn code_pace() -> &'static CodePace {
    static PACE: OnceLock<CodePace> = OnceLock::new();
    PACE.get_or_init(CodePace::default)
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_000_000_000;

    #[test]
    fn the_twenty_first_code_of_a_login_in_an_hour_is_refused_with_the_time_there_is_room() {
        let p = CodePace::default();
        for i in 0..CODES_PER_LOGIN {
            p.admit("login-a", T + i as i64).unwrap();
        }
        let why = p.admit("login-a", T + 1000).unwrap_err();
        assert!(why.contains("at most 20") && why.contains("room again"), "{why}");
        p.admit("login-b", T + 1000).expect("another login has its own budget");
    }

    #[test]
    fn the_budget_slides_with_the_hour_and_a_refund_gives_one_back() {
        let p = CodePace::default();
        for i in 0..CODES_PER_LOGIN {
            p.admit("login-a", T + i as i64).unwrap();
        }
        p.admit("login-a", T + WINDOW_MS + 1).expect("the oldest codes have left the window");
        let q = CodePace::default();
        for _ in 0..CODES_PER_LOGIN {
            q.admit("login-a", T).unwrap();
        }
        q.refund("login-a", T);
        q.admit("login-a", T).expect("a refunded code is room");
    }
}

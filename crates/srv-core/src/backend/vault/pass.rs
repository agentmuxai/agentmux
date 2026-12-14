// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The pass: what a confirmation of the person leaves behind
// (docs/specs/SPEC_VAULT_LINUX_CONFIRM_ITS_YOU_AND_PROTECTED_STORAGE_2026_12_05.md §4.4).
//
// The host makes one when the person has confirmed it is them, for one entry, part and use; srv asks for
// it before it gives a value. Single use, 30 seconds, never on disk.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a pass can be spent after it is made.
pub const LIFETIME: Duration = Duration::from_secs(30);
/// The most passes held at once; an older one is dropped for a newer.
const MOST: usize = 16;

/// The unencrypted export is for the whole Vault, so its pass names no entry and no part.
pub const EXPORTED: &str = "exported";

struct Pass {
    id: String,
    part: String,
    action: String,
    made: Instant,
}

static HELD: Mutex<Vec<Pass>> = Mutex::new(Vec::new());

fn held() -> std::sync::MutexGuard<'static, Vec<Pass>> {
    HELD.lock().unwrap_or_else(|e| e.into_inner())
}

/// Drops every pass held (a restore of a Vault key ends the confirmations given for the old key).
pub fn clear() {
    held().clear();
}

/// Makes a pass for `action` (`revealed`, `copied` or `exported`) on one part of one entry.
pub fn issue(id: &str, part: &str, action: &str) {
    issue_at(id, part, action, Instant::now());
}

/// Spends the pass for exactly this entry, part and use: true if there was a fresh one.
pub fn spend(id: &str, part: &str, action: &str) -> bool {
    spend_at(id, part, action, Instant::now())
}

fn issue_at(id: &str, part: &str, action: &str, now: Instant) {
    let mut all = held();
    all.retain(|p| now.saturating_duration_since(p.made) <= LIFETIME);
    all.retain(|p| !(p.id == id && p.part == part && p.action == action));
    if all.len() >= MOST {
        all.remove(0);
    }
    all.push(Pass { id: id.into(), part: part.into(), action: action.into(), made: now });
}

fn spend_at(id: &str, part: &str, action: &str, now: Instant) -> bool {
    let mut all = held();
    all.retain(|p| now.saturating_duration_since(p.made) <= LIFETIME);
    match all.iter().position(|p| p.id == id && p.part == part && p.action == action) {
        Some(at) => {
            all.remove(at);
            true
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pass_is_spent_once() {
        issue("pass-a", "value", "revealed");
        assert!(spend("pass-a", "value", "revealed"));
        assert!(!spend("pass-a", "value", "revealed"));
    }

    #[test]
    fn a_pass_is_for_one_entry_part_and_use() {
        issue("pass-b", "value", "revealed");
        assert!(!spend("pass-other", "value", "revealed"));
        assert!(!spend("pass-b", "username", "revealed"));
        assert!(!spend("pass-b", "value", "copied"));
        assert!(spend("pass-b", "value", "revealed"));
    }

    #[test]
    fn a_pass_lapses_after_thirty_seconds() {
        let at = Instant::now();
        issue_at("pass-c", "value", "copied", at);
        assert!(!spend_at("pass-c", "value", "copied", at + LIFETIME + Duration::from_millis(1)));
        issue_at("pass-d", "value", "copied", at);
        assert!(spend_at("pass-d", "value", "copied", at + LIFETIME));
    }

    #[test]
    fn a_new_pass_for_the_same_use_does_not_pile_up() {
        issue("pass-e", "value", "revealed");
        issue("pass-e", "value", "revealed");
        assert!(spend("pass-e", "value", "revealed"));
        assert!(!spend("pass-e", "value", "revealed"));
    }

    #[test]
    fn only_so_many_are_held() {
        let at = Instant::now();
        for n in 0..MOST + 4 {
            issue_at(&format!("pass-many-{n}"), "value", "revealed", at);
        }
        assert!(!spend_at("pass-many-0", "value", "revealed", at));
        assert!(spend_at(&format!("pass-many-{}", MOST + 3), "value", "revealed", at));
    }

    #[test]
    fn the_export_pass_names_no_entry() {
        issue("", "", EXPORTED);
        assert!(!spend("pass-f", "value", EXPORTED));
        assert!(spend("", "", EXPORTED));
    }
}

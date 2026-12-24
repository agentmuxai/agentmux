// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How far patches have carried a skill (spec §7.2 rule 7). Each patch may be small and good while the sum is neither,
//! so a proposed text is measured against the skill as first written. One that has moved too far, or been patched too
//! often, is held for the nightly pass instead of patched again.

use std::collections::HashMap;

/// The most of the first version's bytes that may have changed, in percent.
pub const MAX_CHANGED_PERCENT: usize = 60;
/// More patches than this within [`WINDOW_MS`] is too often.
pub const MAX_PATCHES: usize = 4;
pub const WINDOW_MS: i64 = 14 * 24 * 60 * 60 * 1000;

fn lines(text: &str) -> HashMap<&str, usize> {
    let mut counts = HashMap::new();
    for line in text.lines().map(str::trim_end) {
        *counts.entry(line).or_insert(0) += 1;
    }
    counts
}

/// The bytes of the lines of `a` that `b` doesn't have, counting each repeat.
fn only_in(a: &HashMap<&str, usize>, b: &HashMap<&str, usize>) -> usize {
    a.iter().map(|(line, n)| n.saturating_sub(b.get(line).copied().unwrap_or(0)) * (line.len() + 1)).sum()
}

/// Whether `proposed` has changed more of `first` than allowed: what was removed or what was added, whichever is more.
pub fn moved_too_far(first: &str, proposed: &str) -> bool {
    let (was, now) = (lines(first), lines(proposed));
    let changed = only_in(&was, &now).max(only_in(&now, &was));
    let size: usize = first.lines().map(|l| l.trim_end().len() + 1).sum();
    size > 0 && changed * 100 > size * MAX_CHANGED_PERCENT
}

pub fn patched_too_often(patched_ms: &[i64], now_ms: i64) -> bool {
    patched_ms.iter().filter(|&&at| at > now_ms - WINDOW_MS).count() > MAX_PATCHES
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: &str = "one line here\ntwo line here\nthree line he\nfour line her\nfive line her\n";

    #[test]
    fn a_small_patch_is_near_and_a_rewrite_is_not() {
        assert!(!moved_too_far(FIRST, FIRST));
        assert!(!moved_too_far(FIRST, &FIRST.replace("two line here", "two line, new")));
        assert!(moved_too_far(FIRST, "something else entirely\n"));
        assert!(!moved_too_far("", "anything"));
    }

    #[test]
    fn small_steps_add_up_against_the_first_version() {
        let mut text = FIRST.to_string();
        for (old, new) in [("one line here", "uno"), ("two line here", "dos"), ("three line he", "tres")] {
            text = text.replace(old, new);
            assert!(!moved_too_far(&text.replace(new, old), &text), "each step alone is small");
        }
        assert!(!moved_too_far(FIRST, &text.replace("tres", "three line he")));
        text = text.replace("four line her", "cuatro");
        assert!(moved_too_far(FIRST, &text), "together they are not");
    }

    #[test]
    fn text_piled_on_top_counts_too() {
        let grown = format!("{FIRST}{}", "a new long instruction\n".repeat(3));
        assert!(moved_too_far(FIRST, &grown));
    }

    #[test]
    fn five_patches_in_two_weeks_is_too_often() {
        let now = 10 * WINDOW_MS;
        let four: Vec<i64> = (0..4).map(|i| now - i).collect();
        assert!(!patched_too_often(&four, now));
        assert!(patched_too_often(&[four.clone(), vec![now - 5]].concat(), now));
        assert!(!patched_too_often(&[four, vec![now - WINDOW_MS - 1]].concat(), now), "an old one doesn't count");
    }
}

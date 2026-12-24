// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The index every agent loads at the start of a session: one line a skill, built here and never by a model, under a
//! fixed cap (spec §4.3). Each line costs tokens in every session, so the cap is the library's price signal.

use super::rules::MAX_DESCRIPTION;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    pub lines: usize,
    pub bytes: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self { lines: 40, bytes: 5 * 1024 }
    }
}

/// One skill's line. A description of several lines, or a longer one than a learned skill may have (a catalog skill's),
/// is flattened and cut.
pub fn line(name: &str, description: &str) -> String {
    let flat = description.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = if flat.chars().count() <= MAX_DESCRIPTION {
        flat
    } else {
        flat.chars().take(MAX_DESCRIPTION - 1).chain(std::iter::once('…')).collect()
    };
    format!("- {name}: {cut}")
}

/// The index of `(name, description)` pairs, in name order so that it is the same however they were listed. Protected
/// and catalog skills count: they are in the same index.
pub fn build(skills: &[(&str, &str)]) -> String {
    let mut sorted = skills.to_vec();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    sorted.iter().map(|(name, description)| line(name, description) + "\n").collect()
}

pub fn fits(index: &str, budget: Budget) -> bool {
    index.lines().count() <= budget.lines && index.len() <= budget.bytes
}

/// Whether adding a skill keeps the index under its cap. A pass that would not is held until the nightly pass has made
/// room.
pub fn room_for(skills: &[(&str, &str)], new: (&str, &str), budget: Budget) -> bool {
    let mut with = skills.to_vec();
    with.push(new);
    fits(&build(&with), budget)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_index_is_one_line_a_skill_in_name_order() {
        assert_eq!(build(&[("b", "Second\nthing"), ("a", "First  thing")]), "- a: First thing\n- b: Second thing\n");
        let long = line("x", &"d".repeat(400));
        assert_eq!(long.chars().count(), MAX_DESCRIPTION + 5);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn a_skill_over_either_cap_has_no_room() {
        let budget = Budget { lines: 2, bytes: 40 };
        let have = [("a", "one")];
        assert!(room_for(&have, ("b", "two"), budget));
        assert!(!room_for(&[("a", "one"), ("b", "two")], ("c", "three"), budget), "too many lines");
        assert!(!room_for(&have, ("b", "a description long enough to pass forty bytes"), budget), "too many bytes");
        assert_eq!(Budget::default(), Budget { lines: 40, bytes: 5120 });
    }
}

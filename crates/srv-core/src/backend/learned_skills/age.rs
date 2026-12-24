// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! When an unused learned skill goes stale, then is archived (spec §10). Archiving moves it out of every index; its text
//! and history stay. A skill is never archived on missing evidence: where its use can't be seen in an agent's
//! transcripts, it can go stale by age and no further.

use super::record::{Record, State};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ages {
    pub stale_days: i64,
    pub archive_days: i64,
}

impl Default for Ages {
    fn default() -> Self {
        Self { stale_days: 30, archive_days: 90 }
    }
}

/// The state `record` should be in now. `use_measured`: whether this agent's harness shows when a skill is used. A
/// pinned skill stays pinned, and an archived one stays archived until someone restores it.
pub fn state_at(record: &Record, use_measured: bool, now_ms: i64, ages: Ages) -> State {
    if matches!(record.state, State::Pinned | State::Archived) {
        return record.state;
    }
    let since = record.last_used_ms.unwrap_or(record.created_ms).max(record.restored_ms.unwrap_or(0));
    let idle_days = (now_ms - since) / DAY_MS;
    if use_measured && idle_days >= ages.archive_days {
        State::Archived
    } else if idle_days >= ages.stale_days {
        State::Stale
    } else {
        State::Active
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000 * DAY_MS;

    fn used(days_ago: i64) -> Record {
        Record { last_used_ms: Some(NOW - days_ago * DAY_MS), ..Record::default() }
    }

    fn at(record: &Record, measured: bool) -> State {
        state_at(record, measured, NOW, Ages::default())
    }

    #[test]
    fn idle_skills_go_stale_then_archived() {
        assert_eq!(at(&used(29), true), State::Active);
        assert_eq!(at(&used(30), true), State::Stale);
        assert_eq!(at(&used(90), true), State::Archived);
        assert_eq!(at(&Record { state: State::Stale, ..used(1) }, true), State::Active, "used again");
    }

    #[test]
    fn a_skill_never_used_ages_from_when_it_was_written() {
        let new = Record { created_ms: NOW - 40 * DAY_MS, ..Record::default() };
        assert_eq!(at(&new, true), State::Stale);
    }

    #[test]
    fn a_restored_skill_ages_from_when_it_was_brought_back() {
        assert_eq!(at(&Record { restored_ms: Some(NOW - DAY_MS), ..used(400) }, true), State::Active);
    }

    #[test]
    fn nothing_is_archived_where_use_cannot_be_seen() {
        assert_eq!(at(&used(400), false), State::Stale);
    }

    #[test]
    fn pinned_and_archived_stay() {
        assert_eq!(at(&Record { state: State::Pinned, ..used(400) }, true), State::Pinned);
        assert_eq!(at(&Record { state: State::Archived, ..used(0) }, true), State::Archived);
    }
}

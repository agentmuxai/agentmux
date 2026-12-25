// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What is kept about a learned skill outside its `SKILL.md` (spec §6.1). Task numbers and agent names live here and
//! never in the file, so exporting a skill carries none of them.

use serde::{Deserialize, Serialize};

/// Who a learned skill reaches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/", rename = "LearnedSkillScope")]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// The agent that did the task: what a task review writes.
    #[default]
    Agent,
    /// Every agent on this AgentMux.
    Workspace,
}

/// Where a learned skill stands. `Pinned` is the person's switch: no pass may then touch it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/", rename = "LearnedSkillState")]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Active,
    Stale,
    Archived,
    Pinned,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub scope: Scope,
    pub state: State,
    /// The agent the skill was learned from.
    pub agent: String,
    /// The numbers of the tasks that taught it, oldest first.
    pub taught_by: Vec<u64>,
    /// The `SKILL.md` as first written: every later patch is measured against it, so a skill can't drift away one small
    /// step at a time.
    pub first_content: String,
    pub created_ms: i64,
    /// When each patch was applied.
    pub patched_ms: Vec<i64>,
    pub last_used_ms: Option<i64>,
    pub use_count: u64,
    /// A person changed it. That pins it unless they let the loop keep patching.
    pub person_edited: bool,
    /// It was pinned when it was archived, so restoring it pins it again.
    pub was_pinned: bool,
    /// When it was last brought back from the archive: it ages from there, not from a use long ago.
    pub restored_ms: Option<i64>,
}

impl Record {
    /// Whether a pass may change this skill at all.
    pub fn open_to_passes(&self) -> bool {
        !matches!(self.state, State::Pinned | State::Archived)
    }

    /// Take it out of every index. False when it is already archived.
    pub fn archive(&mut self) -> bool {
        if self.state == State::Archived {
            return false;
        }
        self.was_pinned = self.state == State::Pinned;
        self.state = State::Archived;
        true
    }

    /// Bring it back from the archive. False when it isn't archived.
    pub fn restore(&mut self, now_ms: i64) -> bool {
        if self.state != State::Archived {
            return false;
        }
        self.state = if std::mem::take(&mut self.was_pinned) { State::Pinned } else { State::Active };
        self.restored_ms = Some(now_ms);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_from_an_older_build_reads_with_defaults_and_a_pinned_skill_is_closed() {
        let old: Record = serde_json::from_str(r#"{"agent":"a","taught_by":[7]}"#).unwrap();
        assert_eq!((old.scope, old.state, old.use_count, old.last_used_ms), (Scope::Agent, State::Active, 0, None));
        assert!(old.open_to_passes());
        assert!(!Record { state: State::Pinned, ..old.clone() }.open_to_passes());
        assert!(!Record { state: State::Archived, ..old }.open_to_passes());
    }

    #[test]
    fn restoring_gives_back_the_pin_and_only_an_archived_skill_is_restored() {
        let mut record = Record { state: State::Pinned, ..Record::default() };
        assert!(!record.restore(9), "not archived");
        assert!(record.archive());
        assert!(!record.archive(), "already archived");
        assert!(record.restore(9));
        assert_eq!((record.state, record.restored_ms, record.was_pinned), (State::Pinned, Some(9), false));
        let mut plain = Record::default();
        plain.archive();
        plain.restore(9);
        assert_eq!(plain.state, State::Active);
    }
}

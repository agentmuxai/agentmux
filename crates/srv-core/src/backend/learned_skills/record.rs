// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What is kept about a learned skill outside its `SKILL.md` (spec §6.1). Task numbers and agent names live here and
//! never in the file, so exporting a skill carries none of them.

use serde::{Deserialize, Serialize};

/// Who a learned skill reaches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// The agent that did the task: what a task review writes.
    #[default]
    Agent,
    /// Every agent on this AgentMux.
    Workspace,
}

/// Where a learned skill stands. `Pinned` is the person's switch: no pass may then touch it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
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
}

impl Record {
    /// Whether a pass may change this skill at all.
    pub fn open_to_passes(&self) -> bool {
        self.state != State::Pinned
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
        assert!(!Record { state: State::Pinned, ..old }.open_to_passes());
    }
}

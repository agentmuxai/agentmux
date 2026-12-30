// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the close of a terminal the person opened is told.

use super::*;

/// A terminal's job as a poll and then a close see it: what it lists, and what the close was told about a program.
struct Remembering {
    members: Mutex<Vec<TrackedProcess>>,
    below_the_editor: Mutex<Vec<u32>>,
}

impl TrackerHandle for Remembering {
    fn assign_process(&self, _pid: u32) -> Result<(), String> {
        Ok(())
    }
    fn list_members(&self) -> Vec<TrackedProcess> {
        self.members.lock().clone()
    }
    fn kill_tree(&self) {}
    fn kill_pid(&self, _pid: u32) -> bool {
        false
    }
    fn confidence(&self) -> TrackingConfidence {
        TrackingConfidence::None
    }
    fn leave_programs_with_windows(&self, remembered: &crate::backend::process_tracker::ancestry::Ancestry) -> Vec<u32> {
        *self.below_the_editor.lock() = remembered.descendants(20, &self.list_members());
        Vec::new()
    }
}

#[test]
fn a_terminals_close_is_told_who_started_whom_while_it_could_be_seen() {
    let member = |pid: u32, parent: u32| TrackedProcess {
        pid,
        command: String::new(),
        rss_bytes: 0,
        started_at_ms: 0,
        parent_pid: Some(parent),
        exe: String::new(),
    };
    let tracker = Arc::new(Remembering {
        members: Mutex::new(vec![member(20, 10), member(21, 20), member(22, 21)]),
        below_the_editor: Mutex::new(Vec::new()),
    });
    let reg = AgentProcessRegistry::new(None);
    reg.inner.lock().insert("term".to_string(), RegistryEntry::new(tracker.clone(), false));
    reg.mark_persons_terminal("term");
    reg.poll_and_emit();
    // The process between the editor and what it started ends before the pane is closed.
    *tracker.members.lock() = vec![member(20, 10), member(22, 21)];
    reg.remove("term");
    assert_eq!(*tracker.below_the_editor.lock(), [22]);
}

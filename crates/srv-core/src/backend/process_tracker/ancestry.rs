// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who started whom in a pane's process tree, kept after the starter has gone.
//!
//! A process's parent pid stays what it was when the parent exits, but a tree read from the pane's job lists only the
//! members that are alive: with harness 10 → runner 11 → worker 12, once the runner has exited the job holds worker 12
//! with parent 11 and nothing that leads from 11 to 10. So the tracker's polls note each member's parent while the
//! intermediates are alive, and what a stopped harness left behind is found by walking those notes together with the
//! members now listed.

use std::collections::{HashMap, HashSet};

use super::TrackedProcess;

/// A note about a pid that is no longer a member is dropped after this long.
const KEEP_MS: u64 = 60 * 60 * 1000;
/// The most notes kept for one pane.
const MOST_NOTES: usize = 2048;

/// Each pid seen in the pane's tree with its parent and when it was last seen.
#[derive(Debug, Default)]
pub struct Ancestry {
    seen: HashMap<u32, (u32, u64)>,
}

impl Ancestry {
    /// Notes the members listed now, and lets go of old notes about pids that are gone.
    pub fn note(&mut self, members: &[TrackedProcess], now_ms: u64) {
        for m in members {
            match m.parent_pid {
                Some(parent) => {
                    self.seen.insert(m.pid, (parent, now_ms));
                }
                // The tracker says a listed process has no known parent when the pid was reused: what was noted about the
                // pid before belongs to another process.
                None => {
                    self.seen.remove(&m.pid);
                }
            }
        }
        // A note a listed member's chain still goes through is kept however old: it is the only link to whoever started it.
        let needed = self.on_a_chain_of(members);
        self.seen.retain(|pid, (_, at)| needed.contains(pid) || now_ms.saturating_sub(*at) <= KEEP_MS);
        if self.seen.len() > MOST_NOTES {
            // Those a chain goes through are the last to go, then the newest.
            let mut by_age: Vec<(bool, u64, u32)> = self.seen.iter().map(|(pid, (_, at))| (needed.contains(pid), *at, *pid)).collect();
            by_age.sort_unstable();
            for (_, _, pid) in by_age.into_iter().take(self.seen.len() - MOST_NOTES) {
                self.seen.remove(&pid);
            }
        }
    }

    /// Every pid above a listed member, by the notes.
    fn on_a_chain_of(&self, members: &[TrackedProcess]) -> HashSet<u32> {
        let mut above = HashSet::new();
        for m in members {
            let mut at = m.parent_pid;
            while let Some(pid) = at.filter(|pid| above.insert(*pid)) {
                at = self.seen.get(&pid).map(|(parent, _)| *parent);
            }
        }
        above
    }

    /// The members of `members` that descend from `root_pid` (which need not be listed: it has usually exited), by the notes
    /// and by the members' own parent pids. A member's own parent pid wins over an older note for the same pid, since a
    /// pid can be reused.
    pub fn descendants(&self, root_pid: u32, members: &[TrackedProcess]) -> Vec<u32> {
        // A listed process is told by its own parent pid alone, known or not: a note is for a pid that is no longer listed.
        let parent_of = |pid: u32| -> Option<u32> {
            match members.iter().find(|m| m.pid == pid) {
                Some(listed) => listed.parent_pid,
                None => self.seen.get(&pid).map(|(parent, _)| *parent),
            }
        };
        members
            .iter()
            .filter(|m| m.pid != root_pid && self.descends(m.pid, root_pid, &parent_of))
            .map(|m| m.pid)
            .collect()
    }

    /// Whether following parent pids from `pid` reaches `root_pid`, in at most as many steps as there are notes and members.
    fn descends(&self, pid: u32, root_pid: u32, parent_of: &dyn Fn(u32) -> Option<u32>) -> bool {
        let mut at = pid;
        for _ in 0..=self.seen.len() + 64 {
            match parent_of(at) {
                Some(parent) if parent == root_pid => return true,
                Some(parent) if parent != at => at = parent,
                _ => return false,
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(pid: u32, parent: u32) -> TrackedProcess {
        TrackedProcess { pid, command: String::new(), rss_bytes: 0, started_at_ms: 0, parent_pid: Some(parent), exe: String::new() }
    }

    fn sorted(mut v: Vec<u32>) -> Vec<u32> {
        v.sort_unstable();
        v
    }

    #[test]
    fn what_a_stopped_harness_left_is_every_descendant_of_its_pid_though_the_pid_is_gone() {
        // The harness (10) has exited and is not listed. It left a runner (11) with a shell (12), and an MCP server (13);
        // a harness started since (20) has its own children (21), which are not touched.
        let members = [member(11, 10), member(12, 11), member(13, 10), member(21, 20), member(20, 1), member(30, 99)];
        let tree = Ancestry::default();
        assert_eq!(sorted(tree.descendants(10, &members)), [11, 12, 13]);
        assert_eq!(tree.descendants(20, &members), [21]);
        assert!(tree.descendants(10, &[]).is_empty());
    }

    #[test]
    fn a_worker_whose_runner_has_exited_is_still_the_harnesss() {
        // Harness 10 -> runner 11 -> worker 12. The poll saw all three; then the runner and the harness exited.
        let mut tree = Ancestry::default();
        tree.note(&[member(10, 1), member(11, 10), member(12, 11)], 1_000);
        let now = [member(12, 11)];
        assert_eq!(tree.descendants(10, &now), [12], "the note about the runner links 12 back to 10");
        assert!(Ancestry::default().descendants(10, &now).is_empty(), "without the note nothing leads from 11 to 10");
    }

    #[test]
    fn an_unrelated_worker_and_a_reused_pid_are_not_the_harnesss() {
        let mut tree = Ancestry::default();
        tree.note(&[member(11, 10), member(12, 11)], 1_000);
        // Pid 11 is reused by a process that another parent started; the member's own parent pid wins over the note.
        let now = [member(12, 11), member(11, 99), member(40, 41)];
        assert_eq!(tree.descendants(10, &now), [] as [u32; 0]);
        assert_eq!(sorted(tree.descendants(99, &now)), [11, 12], "12's parent 11 is now a member of 99's");
    }

    #[test]
    fn a_listed_process_of_unknown_parent_does_not_take_the_parent_an_old_note_gave_its_pid() {
        let mut tree = Ancestry::default();
        tree.note(&[member(11, 10), member(12, 11)], 1_000);
        // Pid 11 is a new process now, and the tracker could not say whose child (it was reused). Worker 12 is still listed.
        let reused = TrackedProcess { parent_pid: None, ..member(11, 0) };
        let now = [reused.clone(), member(12, 11)];
        assert!(tree.descendants(10, &now).is_empty(), "the reused pid is not the harness's, and nor is what hangs from it");
        tree.note(&now, 2_000);
        assert!(!tree.seen.contains_key(&11), "the old note about the pid is dropped");
        assert!(tree.descendants(10, &[reused]).is_empty());
    }

    #[test]
    fn a_parent_pid_loop_or_the_root_listed_as_its_own_child_ends() {
        let tree = Ancestry::default();
        assert!(tree.descendants(10, &[member(10, 10), member(11, 12), member(12, 11)]).is_empty());
    }

    #[test]
    fn old_notes_are_let_go_and_the_notes_are_bounded() {
        let mut tree = Ancestry::default();
        tree.note(&[member(11, 10)], 1_000);
        tree.note(&[], 1_000 + KEEP_MS + 1);
        assert!(tree.seen.is_empty(), "a note about a pid not seen for an hour is dropped");
        let many: Vec<TrackedProcess> = (0..(MOST_NOTES as u32 + 100)).map(|p| member(p + 1000, 1)).collect();
        tree.note(&many, 5_000);
        assert_eq!(tree.seen.len(), MOST_NOTES);
    }

    #[test]
    fn a_note_a_listed_process_still_hangs_from_outlives_the_others() {
        let mut tree = Ancestry::default();
        tree.note(&[member(11, 10), member(12, 11), member(13, 10)], 1_000);
        // 11 and 13 have exited, and 12 runs on for longer than a note is otherwise kept.
        tree.note(&[member(12, 11)], 1_000 + KEEP_MS + 1);
        assert_eq!(tree.descendants(10, &[member(12, 11)]), [12]);
        assert!(!tree.seen.contains_key(&13), "nothing hangs from 13");
    }
}

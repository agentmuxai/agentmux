// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/// See `AppState::ui_thread_gate`: how the windows of a window process that is gone are opened again. There are two
/// ways, from the launcher's snapshot (it has their places) or else from srv's rows, and one of them runs, once.
///
/// Both wait for "main" to register the saved window it holds (`commands::window::meta`): only then is it known which
/// row is taken. By then the UI thread is also pumping posted tasks, so windows can be created (a task posted before
/// that is silently dropped).
#[derive(Default)]
pub struct UiThreadGate {
    /// The launcher's snapshot, kept until "main" has its row.
    pub stashed: Option<Vec<agentmux_common::ipc::WindowSnapshot>>,
    /// The same `Event::Snapshot`'s label → srv window id, stashed under the same lock so the two never drift apart.
    pub stashed_backend_window_ids: Option<Vec<(String, String)>>,
    /// Set once either way has been taken, so only one of them ever creates windows.
    pub reprojected: bool,
}

/// What the caller of `UiThreadGate::on_main_row_known` should do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainRowAction {
    /// The launcher's snapshot lists windows beyond "main": open those.
    ReplayFastPath,
    /// It does not (a new launcher, none, or its answer has not arrived): go by srv's rows.
    SlowPath,
    /// Already done.
    Noop,
}

/// What the caller of `UiThreadGate::on_snapshot` should do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotAction {
    /// Keep the snapshot until "main" has its row.
    Stash,
    /// The windows were already opened again.
    Skip,
}

impl UiThreadGate {
    /// Called for every `Event::Snapshot` from the launcher.
    pub fn on_snapshot(&self) -> SnapshotAction {
        if self.reprojected {
            SnapshotAction::Skip
        } else {
            SnapshotAction::Stash
        }
    }

    /// Called from `register_backend_window`'s "main" branch. `has_extra`: the stashed snapshot lists a window beyond
    /// "main"; a snapshot that lists none (a new launcher sends an empty one) does not stand in for srv's rows.
    pub fn on_main_row_known(&mut self, has_extra: bool) -> MainRowAction {
        if self.reprojected {
            return MainRowAction::Noop;
        }
        self.reprojected = true;
        if has_extra {
            MainRowAction::ReplayFastPath
        } else {
            MainRowAction::SlowPath
        }
    }
}

#[cfg(test)]
mod ui_thread_gate_tests {
    use super::*;

    #[test]
    fn a_snapshot_waits_until_main_has_its_row() {
        let mut gate = UiThreadGate::default();
        assert_eq!(gate.on_snapshot(), SnapshotAction::Stash);
        assert!(!gate.reprojected);
        assert_eq!(gate.on_main_row_known(true), MainRowAction::ReplayFastPath);
        assert!(gate.reprojected);
    }

    #[test]
    fn without_a_snapshot_to_go_by_srvs_rows_are() {
        let mut gate = UiThreadGate::default();
        assert_eq!(gate.on_main_row_known(false), MainRowAction::SlowPath);
        assert!(gate.reprojected);
    }

    #[test]
    fn it_happens_once() {
        let mut gate = UiThreadGate::default();
        gate.on_main_row_known(false);
        assert_eq!(gate.on_main_row_known(true), MainRowAction::Noop, "a reload of \"main\"");
        assert_eq!(gate.on_snapshot(), SnapshotAction::Skip, "a late snapshot");
    }
}

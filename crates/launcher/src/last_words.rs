// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the person is told when the launcher ends on its own after its programs were started. A launch that never opened
//! a window, or one that gave up for lack of memory, would otherwise just vanish. Also the one record of whether a window
//! has opened.

use std::sync::atomic::{AtomicBool, Ordering};

use agentmux_common::ipc::Event;

use crate::mem_supervisor::{OOM_GIVEUP_BODY, OOM_GIVEUP_TITLE};

/// Set once the launcher has accepted a window of this run.
static WINDOW_OPENED: AtomicBool = AtomicBool::new(false);
/// The launcher is ending for lack of memory and has not said so yet.
static OUT_OF_MEMORY: AtomicBool = AtomicBool::new(false);
/// A box at the moment of giving up already said why.
static SAID: AtomicBool = AtomicBool::new(false);

/// Told the events of every report the launcher accepted.
pub(crate) fn note(events: &[Event]) {
    note_in(&WINDOW_OPENED, events);
}

fn note_in(opened: &AtomicBool, events: &[Event]) {
    if events.iter().any(|e| matches!(e, Event::WindowOpened { .. })) {
        opened.store(true, Ordering::Release);
    }
}

pub(crate) fn window_has_opened() -> bool {
    WINDOW_OPENED.load(Ordering::Acquire)
}

/// The launcher is giving up because memory did not come back: say so once it has stopped everything.
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub(crate) fn out_of_memory() {
    OUT_OF_MEMORY.store(true, Ordering::Release);
}

/// A box has said why the launcher is ending.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn said() {
    SAID.store(true, Ordering::Release);
}

/// The box to show, if any, as the launcher ends with `exit_code`.
pub(crate) fn at_the_end(exit_code: i32) -> Option<(&'static str, String)> {
    words(exit_code, window_has_opened(), OUT_OF_MEMORY.load(Ordering::Acquire), SAID.load(Ordering::Acquire), &crate::logging::log_path())
}

fn words(exit_code: i32, window_opened: bool, out_of_memory: bool, said: bool, log: &std::path::Path) -> Option<(&'static str, String)> {
    if said {
        return None;
    }
    if out_of_memory {
        return Some((OOM_GIVEUP_TITLE, OOM_GIVEUP_BODY.to_string()));
    }
    // A blocked sandbox ends a start nobody is at (`supervisor::is_sandbox_unavailable_exit`).
    if window_opened || exit_code == 0 || exit_code == agentmux_common::process::HOST_EXIT_SANDBOX_UNAVAILABLE {
        return None;
    }
    Some((
        "AgentMux couldn't start",
        format!(
            "A part of AgentMux kept failing, so AgentMux stopped before it opened a window. Start AgentMux again; if this \
             keeps happening, install it again.{}",
            crate::logging::log_note_for(log)
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_opened_window_counts() {
        let opened = AtomicBool::new(false);
        note_in(&opened, &[]);
        note_in(&opened, &[Event::WindowClosed { label: "main".into(), version: 1, crash_detected: true }]);
        assert!(!opened.load(Ordering::Acquire), "no window has opened");
        let window = Event::WindowOpened { label: "main".into(), kind: agentmux_common::ipc::WindowKind::FullInstance, parent_label: None, version: 2 };
        note_in(&opened, &[window]);
        assert!(opened.load(Ordering::Acquire));
    }

    #[test]
    fn a_launch_that_gives_up_before_any_window_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("agentmux-launcher.log");
        std::fs::write(&log, "line").unwrap();
        let (title, body) = words(1, false, false, false, &log).expect("a box");
        assert_eq!(title, "AgentMux couldn't start");
        assert!(body.contains(&log.display().to_string()) && body.contains("Start AgentMux again"), "{body}");
    }

    #[test]
    fn an_ordinary_end_or_one_after_a_window_says_nothing() {
        let log = std::path::Path::new("no-log");
        assert_eq!(words(0, false, false, false, log), None, "a clean quit");
        assert_eq!(words(1, true, false, false, log), None, "after a window was up");
        assert_eq!(words(agentmux_common::process::HOST_EXIT_SANDBOX_UNAVAILABLE, false, false, false, log), None);
        assert_eq!(words(1, false, false, true, log), None, "a box already said it");
    }

    #[test]
    fn running_out_of_memory_is_said_once() {
        let log = std::path::Path::new("no-log");
        assert_eq!(words(1, true, true, false, log).map(|w| w.0), Some(OOM_GIVEUP_TITLE));
        assert_eq!(words(1, false, true, true, log), None);
    }
}

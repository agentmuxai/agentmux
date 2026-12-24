// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The portable Linux tarball's `agentmux` command moves to a new version only once that version has opened a window.
//! Until then the command stays with the version that works. The window program connecting is not enough: it connects
//! before its browser engine starts, and a version whose engine fails would take the command.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use agentmux_common::ipc::Event;

/// Set once the launcher has accepted a window of this run.
static WINDOW_OPENED: AtomicBool = AtomicBool::new(false);

/// Told the events of every report the launcher accepted.
pub(crate) fn note(events: &[Event]) {
    note_in(&WINDOW_OPENED, events);
}

fn note_in(opened: &AtomicBool, events: &[Event]) {
    if events.iter().any(|e| matches!(e, Event::WindowOpened { .. })) {
        opened.store(true, Ordering::Release);
    }
}

/// Whether this launch came through the tarball's start script, which alone has a command to move.
fn is_start_script(started_by: &Path) -> bool {
    started_by.file_name().is_some_and(|name| name == "agentmux.sh")
}

/// Once a window has opened, ask the start script to move the command here. Best effort.
pub(crate) fn follow_once_up() {
    let Ok(started_by) = crate::autostart::stable_target() else { return };
    if !is_start_script(&started_by) {
        return;
    }
    tokio::spawn(async move {
        while !WINDOW_OPENED.load(Ordering::Acquire) {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
        if let Err(e) = tokio::process::Command::new("bash").arg(&started_by).arg("--follow-upgrade").status().await {
            crate::log(&format!("the agentmux command could not be moved to this version: {e}"));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_opened_window_says_the_new_version_is_up() {
        let opened = AtomicBool::new(false);
        note_in(&opened, &[]);
        note_in(&opened, &[Event::WindowClosed { label: "main".into(), version: 1, crash_detected: true }]);
        assert!(!opened.load(Ordering::Acquire), "no window has opened");
        let window = Event::WindowOpened { label: "main".into(), kind: agentmux_common::ipc::WindowKind::FullInstance, parent_label: None, version: 2 };
        note_in(&opened, &[window]);
        assert!(opened.load(Ordering::Acquire));
    }

    #[test]
    fn only_the_tarballs_start_script_is_asked_to_move_the_command() {
        assert!(is_start_script(Path::new("/home/u/.local/share/agentmux/AgentMux-1.2.3/agentmux.sh")));
        for other in ["/usr/bin/agentmux", "/home/u/AgentMux.AppImage", "/opt/agentmux-launcher"] {
            assert!(!is_start_script(Path::new(other)), "{other}");
        }
    }
}

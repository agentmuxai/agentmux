// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the person is told when the launcher ends on its own after its programs were started. A launch that never opened
//! a window, one that closed AgentMux under them, or a fault in the launcher would otherwise just vanish. Also the one
//! record of whether a window has opened.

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
    // Programs that end while Windows logs off or shuts down have not failed, and a box would hold the shutdown.
    #[cfg(windows)]
    if unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(windows_sys::Win32::UI::WindowsAndMessaging::SM_SHUTTINGDOWN) } != 0 {
        return None;
    }
    words(exit_code, window_has_opened(), OUT_OF_MEMORY.load(Ordering::Acquire), SAID.load(Ordering::Acquire), &crate::logging::log_path())
}

fn words(exit_code: i32, window_opened: bool, out_of_memory: bool, said: bool, log: &std::path::Path) -> Option<(&'static str, String)> {
    if said {
        return None;
    }
    if out_of_memory {
        return Some((OOM_GIVEUP_TITLE, OOM_GIVEUP_BODY.to_string()));
    }
    // A clean end, or a blocked sandbox, which ends a start nobody is at (`supervisor::is_sandbox_unavailable_exit`).
    if exit_code == 0 || exit_code == agentmux_common::process::HOST_EXIT_SANDBOX_UNAVAILABLE {
        return None;
    }
    let (title, what, advice) = if window_opened {
        // The teardown backstop ends a run whose windows had all been closed.
        if exit_code == crate::teardown_backstop::EXIT_CODE {
            return None;
        }
        ("AgentMux stopped", "so AgentMux closed", "install it again")
    } else {
        ("AgentMux couldn't start", "so AgentMux stopped before it opened a window", "restart the computer or install AgentMux again")
    };
    Some((
        title,
        format!(
            "A part of AgentMux failed, {what}. Start AgentMux again; if this keeps happening, {advice}.{}",
            crate::logging::log_note_for(log)
        ),
    ))
}

/// The launcher's exit code when its window program ended by itself with `code` and AgentMux is to end with it. A "clean"
/// exit before any window ever showed, though one was expected, is a failed start. `upgrading`: a confirmed upgrade is
/// waiting for a clean end.
pub(crate) fn host_left_code(code: i32, upgrading: bool) -> i32 {
    if code != 0 || upgrading {
        return code;
    }
    clean_code(window_has_opened(), crate::host_quit::quit_requested(), crate::tray::background_service_from_env())
}

fn clean_code(window_opened: bool, quit_asked: bool, background: bool) -> i32 {
    i32::from(!(window_opened || quit_asked || background))
}

/// The launcher's exit code when it gives up on a program that keeps ending: never 0, even when the last exit was.
pub(crate) fn give_up_code(code: i32) -> i32 {
    if code == 0 {
        1
    } else {
        code
    }
}

/// Runs the launcher's work. A panic that ends it is in the log already (`logging::install_panic_hook`). What the
/// launcher started is ended (`fault_stop`), then the fault is said, and the launcher ends.
pub(crate) fn run_or_say(work: impl FnOnce()) {
    let end = || {
        #[cfg(unix)]
        crate::fault_stop::STARTED.end();
    };
    if faulted(work, end, crate::install_gate::show_start_failure) {
        std::process::exit(1);
    }
}

/// [`run_or_say`] without the exit: whether `work` panicked. If it did, `end` has run, and then `say`.
pub(crate) fn faulted(work: impl FnOnce(), end: impl FnOnce(), say: impl FnOnce(&str, &str)) -> bool {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).is_ok() {
        return false;
    }
    end();
    let body = format!(
        "AgentMux stopped because of a fault. Start it again; if this keeps happening, install it again.{}",
        crate::logging::log_note()
    );
    say("AgentMux stopped", &body);
    true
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
    fn an_ordinary_end_says_nothing() {
        let log = std::path::Path::new("no-log");
        assert_eq!(words(0, false, false, false, log), None, "a clean quit");
        assert_eq!(words(0, true, false, false, log), None, "a clean quit after a window was up");
        assert_eq!(words(crate::teardown_backstop::EXIT_CODE, true, false, false, log), None, "every window had been closed");
        assert_eq!(words(agentmux_common::process::HOST_EXIT_SANDBOX_UNAVAILABLE, false, false, false, log), None);
        assert_eq!(words(1, false, false, true, log), None, "a box already said it");
        assert_eq!(words(1, true, false, true, log), None, "a box already said it");
    }

    #[test]
    fn giving_up_after_a_window_was_up_says_so() {
        let (title, body) = words(1, true, false, false, std::path::Path::new("no-log")).expect("a box");
        assert_eq!(title, "AgentMux stopped");
        assert!(body.contains("so AgentMux closed") && body.contains("Start AgentMux again"), "{body}");
    }

    #[test]
    fn a_window_program_that_leaves_before_any_window_is_a_failed_start() {
        assert_ne!(clean_code(false, false, false), 0, "no window, none asked to quit, one expected");
        assert_eq!(clean_code(true, false, false), 0, "a window had opened");
        assert_eq!(clean_code(false, true, false), 0, "a quit was asked for");
        assert_eq!(clean_code(false, false, true), 0, "a background start opens no window");
    }

    /// The ways a start opens no window on purpose, each as the launcher learns of it. None is a failed start.
    #[test]
    fn a_start_that_opens_no_window_on_purpose_is_not_a_failed_start() {
        use crate::background_config::{resolve, Settings};
        // Started with the computer: every login entry passes `--background`.
        let login: Vec<String> = vec!["agentmux".into(), crate::autostart::BACKGROUND_FLAG.into()];
        let login = resolve(false, false, crate::autostart::background_requested(&login), Settings::default());
        // Set to keep running in the background, with or without the tray setting.
        let set = resolve(false, false, false, Settings { run_in_background: true, show_tray: false });
        for background in [login.background, set.background] {
            assert!(background);
            assert_eq!(clean_code(false, false, background), 0);
        }
        // Quit from the tray before the first window: `host_quit::quit_host` notes the request before anything else.
        assert_eq!(clean_code(false, true, false), 0);
    }

    #[test]
    fn a_give_up_never_ends_as_a_clean_exit() {
        assert_ne!(give_up_code(0), 0);
        assert_eq!(give_up_code(3), 3);
        assert_eq!(give_up_code(-1_073_741_819), -1_073_741_819, "a Windows fault code is kept");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_fault_in_the_launcher_is_said_in_a_box() {
        if crate::install_gate::box_probe::inside() {
            run_or_say(|| panic!("test fault"));
            return;
        }
        let test = concat!(module_path!(), "::a_fault_in_the_launcher_is_said_in_a_box");
        let (shown, start_window_closed) = crate::install_gate::box_probe::shown_by(test, &[]);
        assert!(shown.contains("because of a fault"), "{shown}");
        assert!(start_window_closed);
    }

    #[test]
    fn running_out_of_memory_is_said_once() {
        let log = std::path::Path::new("no-log");
        assert_eq!(words(1, true, true, false, log).map(|w| w.0), Some(OOM_GIVEUP_TITLE));
        assert_eq!(words(1, false, true, true, log), None);
    }
}

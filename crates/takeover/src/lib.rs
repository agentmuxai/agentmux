// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A desktop takeover's guard (docs/specs/SPEC_DESKTOP_TAKEOVER_2026_12_31.md).
//!
//! srv starts it as a process of its own for one takeover, so that the input
//! hooks and the overlays live and die together: Windows removes both when the
//! process exits, however it exits. [`rules`] decides what each input event
//! does; [`protocol`] is what srv and the guard say to each other.

pub mod protocol;
pub mod rules;

#[cfg(windows)]
mod guard_windows;

/// The argument that makes srv run as the guard.
pub const CHILD_ARG: &str = "--takeover-guard";

pub const DEFAULT_MINUTES: u64 = 10;
pub const MAX_MINUTES: u64 = 30;
/// Input actions one takeover allows.
pub const MAX_ACTIONS: u32 = 1_000;
pub const COUNTDOWN_MS: u64 = 3_000;
/// How long the start waits for the person to let go of every key and button.
pub const IDLE_WAIT_MS: u64 = 2_000;
/// The longest input stays blocked after Esc while the key is held down.
pub const ESC_RELEASE_MS: u64 = 2_000;
/// How long after the end the agent's leftover input is still dropped.
pub const DRAIN_MS: u64 = 2_000;
pub const HEARTBEAT_MS: u64 = 1_000;
/// srv and the guard each give up on the other after this long without a word.
pub const HEARTBEAT_LOST_MS: u64 = 3_000;

/// Whether this system can block the person's input and still hand it back on Esc.
pub const fn supported() -> bool {
    cfg!(windows)
}

/// Runs the guard until the takeover ends; returns the process's exit code.
pub fn run_guard() -> i32 {
    #[cfg(windows)]
    {
        guard_windows::run()
    }
    #[cfg(not(windows))]
    {
        use std::io::Write;
        let ended = protocol::FromGuard::Ended { reason: rules::EndReason::NotSupported };
        let _ = writeln!(std::io::stdout(), "{}", protocol::line(&ended));
        1
    }
}

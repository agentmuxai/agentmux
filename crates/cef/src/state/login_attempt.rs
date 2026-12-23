// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which sign-in holds the one CLI login slot (`commands::cli_login`), shared by every pane and window.

use std::sync::atomic::AtomicU64;

use parking_lot::Mutex;

#[derive(Default)]
pub struct LoginAttempt {
    /// Monotonic login-attempt counter. `run_cli_login` bumps it on every
    /// attempt. A login's reaper task captures the value at spawn and only
    /// clears the shared `cli_login_*` slots if it still matches — so a
    /// SUPERSEDED login (whose child is killed by the next attempt) cannot
    /// null out the slots the new attempt just repopulated. Clearing the new
    /// login's stdin handle out from under it is exactly the "stuck login"
    /// bug, where the pasted code has nowhere to be delivered.
    pub generation: AtomicU64,

    /// The id the running sign-in was asked for under (`run_cli_login`'s
    /// `loginId`): `cancel_cli_login` ignores a cancel that names another one.
    pub id: Mutex<Option<String>>,

    /// The attempt number a cancel ended last, so an attempt cancelled while its
    /// CLI was spawning ends that CLI instead of taking the slot.
    pub cancelled: AtomicU64,
}

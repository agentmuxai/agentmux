// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Saying so while the launcher restarts the host.
//!
//! When the backend is started again the launcher stops the host and starts a
//! new one. For the seconds in between there is no window to open and nothing
//! for a click to reach. Until now the tray offered "Start AgentMux" as if the
//! app had never run, and a click on an agent's notification found nothing to
//! talk to and was dropped. The supervisor now says a restart is under way, the
//! tray says so, and a click waits for the new host and then does what it was
//! asked.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use agentmux_common::time::now_ms;

/// How long a restart is taken to be under way, counted from when the old host
/// was stopped. Past it the tray goes back to what it can see, so a restart
/// that never completes is not described as one for ever.
const UNDER_WAY_MS: u64 = 60_000;

/// How long a click on a notification waits for the host to come back.
const CLICK_WAITS_FOR: Duration = Duration::from_secs(20);
const CLICK_POLL: Duration = Duration::from_millis(500);

static STOPPED_AT_MS: AtomicU64 = AtomicU64::new(0);

/// The supervisor stopped the host to start another.
pub fn begin() {
    STOPPED_AT_MS.store(now_ms() as u64, Ordering::Relaxed);
}

/// The host answered. A restart is over once a host answers that was not the one just stopped, so
/// the answer counts only after some seconds: right after the old host was told to stop it may still
/// be the one answering. From then on the tray offers "Start AgentMux" the moment the host is gone again.
pub fn host_reachable() {
    let stopped_at = STOPPED_AT_MS.load(Ordering::Relaxed);
    if over_by_answer(stopped_at, now_ms() as u64) {
        STOPPED_AT_MS.store(0, Ordering::Relaxed);
    }
}

/// How long after the old host was stopped a host that answers is taken to be its replacement.
///
/// Longer than the time the supervisor lets a stopped host take before it starts the replacement
/// (`host_stop_wait::REPLACE_AFTER`, 10 s), with a margin: until then the host that answers can be the
/// slow-to-stop old one.
const SETTLE_MS: u64 = 15_000;

fn over_by_answer(stopped_at_ms: u64, now_ms: u64) -> bool {
    stopped_at_ms != 0 && now_ms.saturating_sub(stopped_at_ms) >= SETTLE_MS
}

/// Is a restart under way?
pub fn under_way() -> bool {
    under_way_at(STOPPED_AT_MS.load(Ordering::Relaxed), now_ms() as u64)
}

fn under_way_at(stopped_at_ms: u64, now_ms: u64) -> bool {
    stopped_at_ms != 0 && now_ms.saturating_sub(stopped_at_ms) < UNDER_WAY_MS
}

/// The tray's first item: what it offers, given what the launcher can see.
pub fn first_item_label(host_reachable: bool, restarting: bool) -> &'static str {
    match (host_reachable, restarting) {
        (true, _) => "New Window",
        (false, true) => "AgentMux is restarting\u{2026}",
        (false, false) => "Start AgentMux",
    }
}

/// Waits, a poll at a time, until `reachable` says the host is there. False if
/// it is not there after `polls` tries. `pause` is the wait between them.
fn wait_for(mut reachable: impl FnMut() -> bool, mut pause: impl FnMut(), polls: u32) -> bool {
    for _ in 0..polls {
        if reachable() {
            return true;
        }
        pause();
    }
    reachable()
}

/// For a click that needs the host: if a restart is under way and the host is
/// not there yet, waits for it (up to 20 s, in the click's own thread). Says
/// whether the host is there to take the click.
pub fn host_for_click(data_dir: &std::path::Path, dir_hash: &str) -> bool {
    let reachable = || crate::tray::service_reachable(data_dir, dir_hash);
    if reachable() {
        return true;
    }
    if !under_way() {
        return false;
    }
    crate::log("notify: AgentMux is restarting; the click waits for it");
    let polls = (CLICK_WAITS_FOR.as_millis() / CLICK_POLL.as_millis()) as u32;
    wait_for(reachable, || std::thread::sleep(CLICK_POLL), polls)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restart_is_under_way_for_a_minute_after_the_host_was_stopped() {
        assert!(under_way_at(10_000, 10_000));
        assert!(under_way_at(10_000, 10_000 + UNDER_WAY_MS - 1));
        assert!(!under_way_at(10_000, 10_000 + UNDER_WAY_MS));
    }

    #[test]
    fn a_host_that_answers_after_the_old_one_was_stopped_ends_the_restart() {
        assert!(!over_by_answer(10_000, 10_000 + SETTLE_MS - 1), "the old host may still be the one answering");
        assert!(over_by_answer(10_000, 10_000 + SETTLE_MS));
        assert!(!over_by_answer(0, 99_000), "no restart to end");
    }

    #[cfg(windows)]
    #[test]
    fn the_settle_time_outlasts_the_time_a_stopped_host_is_given_to_go() {
        assert!(SETTLE_MS > crate::host_stop_wait::REPLACE_AFTER.as_millis() as u64);
    }

    #[test]
    fn once_the_restart_is_over_the_label_goes_back_to_start() {
        // `under_way_at` with the stored time cleared to 0.
        assert!(!under_way_at(0, 20_000));
        assert_eq!(first_item_label(false, under_way_at(0, 20_000)), "Start AgentMux");
    }

    #[test]
    fn no_restart_is_under_way_before_one_has_begun() {
        assert!(!under_way_at(0, 5_000));
    }

    #[test]
    fn the_tray_says_restarting_only_when_there_is_no_host_and_one_is_coming() {
        assert_eq!(first_item_label(true, false), "New Window");
        assert_eq!(first_item_label(true, true), "New Window");
        assert_eq!(first_item_label(false, false), "Start AgentMux");
        assert_eq!(first_item_label(false, true), "AgentMux is restarting\u{2026}");
    }

    #[test]
    fn a_click_waits_until_the_host_is_back() {
        let mut calls = 0;
        let mut pauses = 0;
        let back = wait_for(
            || {
                calls += 1;
                calls > 3
            },
            || pauses += 1,
            40,
        );
        assert!(back);
        assert_eq!(pauses, 3);
    }

    #[test]
    fn a_click_gives_up_when_the_host_never_comes_back() {
        let mut pauses = 0;
        let back = wait_for(|| false, || pauses += 1, 40);
        assert!(!back);
        assert_eq!(pauses, 40);
    }
}

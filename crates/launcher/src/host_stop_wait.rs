// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Not waiting for a host the launcher has already stopped.
//!
//! When the backend is started again the launcher stops the host and starts
//! another against the new backend. Stopping a process under heavy memory
//! pressure can take a long time (its threads cannot finish while they wait for
//! memory), and until it is gone the supervisor used to wait, so there was no
//! host, no window and nothing to quit for as long as that took. The
//! replacement does not need the old process to be gone, so the wait has a
//! limit: past it the old process is stopped again and given up on, and the
//! supervisor goes on to start the replacement.

use std::future::Future;
use std::time::Duration;

use tokio::time::Instant;

/// How long a host that was told to stop may take before the replacement is
/// started anyway.
pub const REPLACE_AFTER: Duration = Duration::from_secs(10);

/// What the wait ended with.
#[derive(Debug, PartialEq, Eq)]
pub enum Waited<T> {
    /// The host's wait finished.
    Exited(T),
    /// The limit passed first.
    GaveUp,
}

/// Waits for `exit` until `give_up_at`, if there is one.
pub async fn wait_until<T>(exit: impl Future<Output = T>, give_up_at: Option<Instant>) -> Waited<T> {
    match give_up_at {
        None => Waited::Exited(exit.await),
        Some(at) => match tokio::time::timeout_at(at, exit).await {
            Ok(v) => Waited::Exited(v),
            Err(_) => Waited::GaveUp,
        },
    }
}

/// Waits for a host that was told to stop. When it has not gone by `give_up_at`
/// it is stopped once more, the way it ended is logged, and the result is a
/// plain failure exit, so the supervisor starts the replacement as it does after
/// any host that was stopped by the launcher.
#[cfg(windows)]
pub async fn wait_host(child: &mut tokio::process::Child, give_up_at: Option<Instant>) -> std::io::Result<std::process::ExitStatus> {
    use std::os::windows::process::ExitStatusExt;
    match wait_until(child.wait(), give_up_at).await {
        Waited::Exited(r) => r,
        Waited::GaveUp => {
            note_given_up_on(child.id().unwrap_or(0));
            crate::log(&format!(
                "the host (pid {:?}) is still running {}s after it was stopped: stopping it again ({:?}) and starting the next one now",
                child.id(),
                REPLACE_AFTER.as_secs(),
                child.start_kill()
            ));
            Ok(std::process::ExitStatus::from_raw(1))
        }
    }
}

/// The host that was given up on, until it is seen to be gone: its pid and when it started (a
/// Windows file time), because a pid can be given to another process after this one is gone.
/// A pid of 0 is none.
#[cfg(windows)]
static GAVE_UP_ON: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
#[cfg(windows)]
static GAVE_UP_ON_STARTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Whether the process now holding a pid is the one that was recorded: it started at the same time.
/// No start time now means the process is gone (or cannot be read), so it is not.
fn same_process(recorded_start: u64, start_now: Option<u64>) -> bool {
    start_now == Some(recorded_start)
}

/// Opens `pid` and reads when it started and whether it is still running.
#[cfg(windows)]
fn read_process(pid: u32) -> Option<(u64, bool)> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let (mut create, mut exit, mut kernel, mut user): (FILETIME, FILETIME, FILETIME, FILETIME) = std::mem::zeroed();
        let times = GetProcessTimes(h, &mut create, &mut exit, &mut kernel, &mut user) != 0;
        let mut code = 0u32;
        let running = GetExitCodeProcess(h, &mut code) != 0 && code == STILL_ACTIVE as u32;
        CloseHandle(h);
        times.then(|| (((create.dwHighDateTime as u64) << 32) | create.dwLowDateTime as u64, running))
    }
}

/// Records the host that was given up on.
#[cfg(windows)]
fn note_given_up_on(pid: u32) {
    use std::sync::atomic::Ordering;
    let started = read_process(pid).map_or(0, |(s, _)| s);
    GAVE_UP_ON_STARTED.store(started, Ordering::Relaxed);
    GAVE_UP_ON.store(pid, Ordering::Relaxed);
}

/// Is the host that was given up on still running? A replacement that starts beside it can
/// lose the profile to it and leave at once. Another process that has taken its pid is not it.
#[cfg(windows)]
pub fn old_host_running() -> bool {
    use std::sync::atomic::Ordering;
    let pid = GAVE_UP_ON.load(Ordering::Relaxed);
    if pid == 0 {
        return false;
    }
    let now = read_process(pid);
    let running = now.is_some_and(|(_, alive)| alive) && same_process(GAVE_UP_ON_STARTED.load(Ordering::Relaxed), now.map(|(s, _)| s));
    if !running {
        GAVE_UP_ON.store(0, Ordering::Relaxed);
    }
    running
}

/// A host that exited with code 0 when nobody asked it to quit, while the host given up on is
/// still running: the replacement most likely lost the profile to it. That is not a finish.
#[cfg(windows)]
pub fn lost_to_old_host() -> bool {
    old_host_running() && !crate::host_quit::quit_requested()
}

/// How long to wait for the host given up on to be gone before starting the next replacement.
const OLD_HOST_GONE_WITHIN: Duration = Duration::from_secs(120);
const OLD_HOST_POLL: Duration = Duration::from_millis(500);

/// Waits until `running` says no more, at most `within`. True if it is gone.
pub async fn until_gone(mut running: impl FnMut() -> bool, poll: Duration, within: Duration) -> bool {
    let ends = Instant::now() + within;
    while running() {
        if Instant::now() >= ends {
            return false;
        }
        tokio::time::sleep(poll).await;
    }
    true
}

/// Before starting a replacement after one that lost to the host given up on: waits for that host
/// to go, so the next one finds the profile free. Returns at once when there is none.
#[cfg(windows)]
pub async fn until_old_host_gone() {
    if !old_host_running() {
        return;
    }
    crate::log("the replacement host left while the old one is still running: waiting for the old one to go before starting another");
    let gone = until_gone(old_host_running, OLD_HOST_POLL, OLD_HOST_GONE_WITHIN).await;
    crate::log(&format!("the old host is {}", if gone { "gone" } else { "still running: starting another anyway" }));
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHORT: Duration = Duration::from_millis(60);

    #[tokio::test]
    async fn a_host_that_never_goes_is_given_up_on() {
        let hung = std::future::pending::<u32>();
        let got = wait_until(hung, Some(Instant::now() + SHORT)).await;
        assert_eq!(got, Waited::GaveUp);
    }

    #[tokio::test]
    async fn a_host_that_goes_in_time_is_waited_for() {
        let goes = async {
            tokio::time::sleep(Duration::from_millis(5)).await;
            7u32
        };
        let got = wait_until(goes, Some(Instant::now() + Duration::from_secs(5))).await;
        assert_eq!(got, Waited::Exited(7));
    }

    #[tokio::test]
    async fn without_a_limit_the_wait_is_not_cut_short() {
        let slow = async {
            tokio::time::sleep(SHORT * 2).await;
            3u32
        };
        assert_eq!(wait_until(slow, None).await, Waited::Exited(3));
    }

    #[tokio::test]
    async fn a_limit_already_passed_gives_up_at_once() {
        let hung = std::future::pending::<u32>();
        let started = std::time::Instant::now();
        let got = wait_until(hung, Some(Instant::now())).await;
        assert_eq!(got, Waited::GaveUp);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn a_process_that_took_the_pid_later_is_not_the_old_host() {
        assert!(same_process(100, Some(100)));
        assert!(!same_process(100, Some(250)), "another process, started later, holds the pid");
        assert!(!same_process(100, None), "nothing readable there: gone");
    }

    #[cfg(windows)]
    #[test]
    fn the_host_given_up_on_is_known_by_its_start_time_and_its_pid_is_dropped_when_it_is_not_it() {
        use std::sync::atomic::Ordering;
        // This test's own process stands for the old host: it is running.
        note_given_up_on(std::process::id());
        assert!(old_host_running(), "the recorded process is running");
        // The same pid with another start time is another process that took the pid.
        GAVE_UP_ON_STARTED.store(GAVE_UP_ON_STARTED.load(Ordering::Relaxed) + 1, Ordering::Relaxed);
        assert!(!old_host_running());
        assert_eq!(GAVE_UP_ON.load(Ordering::Relaxed), 0, "the pid is dropped");
    }

    #[tokio::test]
    async fn waiting_for_the_old_host_ends_when_it_is_gone() {
        let mut left = 3;
        let gone = until_gone(
            || {
                left -= 1;
                left > 0
            },
            Duration::from_millis(5),
            Duration::from_secs(5),
        )
        .await;
        assert!(gone);
    }

    #[tokio::test]
    async fn waiting_for_an_old_host_that_stays_ends_at_the_limit() {
        let gone = until_gone(|| true, Duration::from_millis(5), SHORT).await;
        assert!(!gone);
    }

    #[tokio::test]
    async fn no_old_host_means_no_wait() {
        let started = std::time::Instant::now();
        assert!(until_gone(|| false, Duration::from_secs(5), Duration::from_secs(5)).await);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn the_limit_is_short_enough_to_matter_and_long_enough_for_a_normal_exit() {
        assert!(REPLACE_AFTER >= Duration::from_secs(5));
        assert!(REPLACE_AFTER <= Duration::from_secs(20));
    }
}

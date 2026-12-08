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
    fn the_limit_is_short_enough_to_matter_and_long_enough_for_a_normal_exit() {
        assert!(REPLACE_AFTER >= Duration::from_secs(5));
        assert!(REPLACE_AFTER <= Duration::from_secs(20));
    }
}

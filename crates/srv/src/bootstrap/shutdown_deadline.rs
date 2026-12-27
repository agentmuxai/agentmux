// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The deadline a shutdown has to meet, and the moment it starts.
//!
//! A server that is asked to stop and does not leave keeps the install, its port and the shared folder for as long as it
//! lasts, and the upgrade helper or the person is waiting on the process. So a server that is not gone within
//! [`SHUTDOWN_DEADLINE`] of the request ends itself.
//!
//! The clock starts when the request is made, not when the shutdown code gets to run: whatever sits between the two (a log
//! line that blocks because nothing reads stderr, a runtime that is stuck) must not be able to hold the exit. Everything
//! that asks for a shutdown cancels the server's token first and says so in the log after, and a thread of its own waits on
//! that token ([`watch_for_shutdown`]). It uses no runtime and writes no log line before it arms the deadline.

use std::future::Future;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

/// How long a shutdown may take in all: the agents' teardown cap and a few seconds for the rest.
pub(super) const SHUTDOWN_DEADLINE: Duration = Duration::from_secs(agentmux_common::process::SRV_APP_EXIT_CAP.as_secs() + 4);

/// When, after the request, the server means to be gone: a second before the launcher stops waiting and kills it.
const EXIT_BY: Duration = Duration::from_secs(agentmux_common::process::SRV_EXIT_WAIT.as_secs() - 1);
/// What a last step still gets when the steps before it used the time up.
const LAST_STEP_AT_LEAST: Duration = Duration::from_millis(250);

/// `step`, shortened to what is left before [`EXIT_BY`].
fn bounded(step: Duration, since_asked: Option<Duration>) -> Duration {
    match since_asked {
        Some(since) => step.min(EXIT_BY.saturating_sub(since)).max(LAST_STEP_AT_LEAST),
        None => step,
    }
}

/// How long a step at the end of the shutdown may wait: `step`, or less when the launcher's wait is nearly over.
pub(super) fn within_exit_wait(step: Duration) -> Duration {
    bounded(step, ASKED_AT.get().map(Instant::elapsed))
}

/// Run `then` once, after `wait`, on a thread of its own, unless this has been done before for `armed`. A thread, not a task:
/// what hangs may be the runtime itself. Says whether this call armed it.
fn arm_once(armed: &AtomicBool, wait: Duration, then: impl FnOnce() + Send + 'static) -> bool {
    if armed.swap(true, Ordering::SeqCst) {
        return false;
    }
    let started = std::thread::Builder::new().name("shutdown-deadline".into()).spawn(move || {
        std::thread::sleep(wait);
        then();
    });
    if started.is_err() {
        // No thread now: a later request may still get one.
        armed.store(false, Ordering::SeqCst);
        return false;
    }
    true
}

/// End the process. The process gives up its place among the writers of the shared folder only here, at the instant it
/// ends (a srv that is still shutting down can still write, and keeps its place); the log line goes from another thread, so
/// a blocked stderr cannot hold the exit.
fn end_the_process() {
    let _ = std::thread::Builder::new().name("shutdown-deadline-log".into()).spawn(|| {
        tracing::error!(seconds = SHUTDOWN_DEADLINE.as_secs(), "shutdown: did not finish in time; ending the process");
    });
    std::thread::sleep(Duration::from_millis(200));
    super::shared_guard::release_this_process();
    std::process::exit(0);
}

static ARMED: AtomicBool = AtomicBool::new(false);
/// When the shutdown was asked for.
static ASKED_AT: OnceLock<Instant> = OnceLock::new();

/// End the process when the shutdown has not finished in [`SHUTDOWN_DEADLINE`]. Once: the first call starts the clock and the
/// others find it running.
pub fn arm_shutdown_deadline() {
    let _ = ASKED_AT.set(Instant::now());
    arm_once(&ARMED, SHUTDOWN_DEADLINE, end_the_process);
}

/// Wakes the thread that waits.
struct Unpark(std::thread::Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Block this thread until `token` is cancelled. The token's future needs no runtime: `cancel()` wakes it from whatever
/// thread called it.
fn wait_until_cancelled(token: &tokio_util::sync::CancellationToken) {
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut cancelled = pin!(token.cancelled());
    while cancelled.as_mut().poll(&mut cx) == Poll::Pending {
        std::thread::park();
    }
}

/// Run `arm` on a thread of its own the moment `token` is cancelled.
fn arm_when_cancelled(token: tokio_util::sync::CancellationToken, arm: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name("shutdown-watch".into()).spawn(move || {
        wait_until_cancelled(&token);
        arm();
    });
}

/// Start the deadline at the instant the server's token is cancelled, which is the instant a shutdown is requested.
pub fn watch_for_shutdown(token: tokio_util::sync::CancellationToken) {
    arm_when_cancelled(token, || {
        crate::backend::stall_watch::shutting_down();
        arm_shutdown_deadline();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    const SOON: Duration = Duration::from_millis(20);
    const LONG: Duration = Duration::from_secs(10);

    #[test]
    fn the_last_steps_end_before_the_launcher_stops_waiting() {
        let step = Duration::from_secs(2);
        assert_eq!(bounded(step, None), step, "no shutdown was asked for");
        assert_eq!(bounded(step, Some(Duration::ZERO)), step);
        assert_eq!(bounded(step, Some(EXIT_BY - Duration::from_millis(500))), Duration::from_millis(500));
        assert_eq!(bounded(step, Some(EXIT_BY + Duration::from_secs(1))), LAST_STEP_AT_LEAST);
        // The longest way: the teardown's whole cap, then the gateway and the runtime at their least.
        let longest = agentmux_common::process::SRV_APP_EXIT_CAP + LAST_STEP_AT_LEAST * 2;
        assert!(longest < agentmux_common::process::SRV_EXIT_WAIT);
    }

    #[test]
    fn the_deadline_is_armed_once_however_many_ask() {
        let armed = AtomicBool::new(false);
        let (ended, rx) = mpsc::channel();
        let again = ended.clone();
        assert!(arm_once(&armed, SOON, move || ended.send(1).unwrap()));
        assert!(!arm_once(&armed, SOON, move || again.send(2).unwrap()), "the second request finds it running");
        assert_eq!(rx.recv_timeout(LONG), Ok(1));
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "and only the first one ends anything");
    }

    #[test]
    fn the_deadline_does_not_fire_before_its_time() {
        let armed = AtomicBool::new(false);
        let (ended, rx) = mpsc::channel();
        assert!(arm_once(&armed, Duration::from_millis(400), move || ended.send(()).unwrap()));
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        assert!(rx.recv_timeout(LONG).is_ok());
    }

    #[test]
    fn cancelling_the_token_starts_the_clock_from_a_plain_thread_with_no_runtime() {
        let token = tokio_util::sync::CancellationToken::new();
        let armed = Arc::new(AtomicBool::new(false));
        let (ended, rx) = mpsc::channel();
        arm_when_cancelled(token.clone(), {
            let armed = armed.clone();
            move || {
                arm_once(&armed, SOON, move || ended.send(()).unwrap());
            }
        });
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err(), "nothing was asked: the clock is not running");
        assert!(!armed.load(Ordering::SeqCst));
        // The request is the cancel and nothing else: no log line, no runtime, no task.
        token.cancel();
        assert!(rx.recv_timeout(LONG).is_ok(), "the deadline ran out");
        assert!(armed.load(Ordering::SeqCst));
    }

    #[test]
    fn a_token_cancelled_before_the_watch_starts_still_arms_it() {
        let token = tokio_util::sync::CancellationToken::new();
        token.cancel();
        let (ended, rx) = mpsc::channel();
        arm_when_cancelled(token, move || ended.send(()).unwrap());
        assert!(rx.recv_timeout(LONG).is_ok());
    }

    #[test]
    fn a_request_that_arrives_while_the_runtime_is_busy_still_arms_it() {
        // The runtime's only worker is held for the whole test: a task could not have started the clock.
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let token = tokio_util::sync::CancellationToken::new();
        let (ended, rx) = mpsc::channel();
        arm_when_cancelled(token.clone(), move || ended.send(()).unwrap());
        rt.block_on(async {
            token.cancel();
            // Blocks the runtime's thread; the watch thread does not need it.
            assert!(rx.recv_timeout(LONG).is_ok());
        });
    }
}

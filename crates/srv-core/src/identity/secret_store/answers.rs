// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether the Linux Secret Service answers at all.
//!
//! A D-Bus call has no deadline: a keyring daemon that owns its name and never replies holds every call until it dies.
//! srv's start makes several, one after another, and a write waits for as long as it takes. So a keychain call first
//! asks the service to open a session, which it answers without the person. The first caller waits up to [`WAIT`] for
//! that; while nothing has come back, every later call fails at once, and the first answer lets them through again.
//! An error is an answer: the call that follows then says what is wrong.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::lock;

/// How long the service has to answer. Time for a daemon that is started by the question, and well inside the deadline
/// the launcher gives srv's start (30 s).
const WAIT: Duration = Duration::from_secs(8);
/// For how long an answer counts, so that a run of calls asks once.
const FRESH: Duration = Duration::from_secs(5);

/// What a keychain call fails with meanwhile.
const SILENT: &str = "keychain unavailable: the system's secrets service (the keyring) is not answering, so saved keys and \
     sign-ins can't be read or saved; restart the keyring or sign in to the desktop again, then restart AgentMux";

enum State {
    Unknown,
    /// Asked then, and nothing has come back yet.
    Asking(Instant),
    /// It did not answer in time, and the question is still open.
    Silent,
    Answered(Instant),
}

/// The service's state, and the one question that is open at a time.
#[derive(Clone)]
struct Service(Arc<(Mutex<State>, Condvar)>);

impl Service {
    fn new() -> Self {
        Self(Arc::new((Mutex::new(State::Unknown), Condvar::new())))
    }

    fn is_silent(&self) -> bool {
        matches!(*lock(&self.0 .0), State::Silent)
    }

    /// Whether the service answers, asking it with `ask` when that isn't known. `ask` returns when it has an answer,
    /// however long that takes: it runs on a thread of its own, and nobody waits for it past `wait`.
    fn answers(&self, wait: Duration, ask: impl FnOnce() + Send + 'static) -> bool {
        let (state, answered) = &*self.0;
        let mut now = lock(state);
        let asked = match *now {
            State::Silent => return false,
            State::Answered(at) if at.elapsed() < FRESH => return true,
            State::Asking(at) => at,
            State::Unknown | State::Answered(_) => {
                let service = self.clone();
                let started = std::thread::Builder::new().name("keyring-ask".into()).spawn(move || {
                    let _ = catch_unwind(AssertUnwindSafe(ask));
                    service.answer();
                });
                if started.is_err() {
                    return true; // Not asked: the call itself reports what it meets.
                }
                let at = Instant::now();
                *now = State::Asking(at);
                at
            }
        };
        let left = wait.saturating_sub(asked.elapsed());
        let (mut now, _) = answered
            .wait_timeout_while(now, left, |s| matches!(s, State::Asking(_)))
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if matches!(*now, State::Asking(_)) {
            tracing::warn!(waited = ?wait, "{SILENT}");
            *now = State::Silent;
        }
        !matches!(*now, State::Silent)
    }

    fn answer(&self) {
        let (state, answered) = &*self.0;
        if matches!(std::mem::replace(&mut *lock(state), State::Answered(Instant::now())), State::Silent) {
            tracing::info!("keychain: the system's secrets service answers again");
        }
        answered.notify_all();
    }
}

fn service() -> &'static Service {
    static SERVICE: OnceLock<Service> = OnceLock::new();
    SERVICE.get_or_init(Service::new)
}

/// An error while the Secret Service is not answering. Called before every keychain call, on that call's own thread.
pub(super) fn check() -> Result<(), String> {
    let ask = || {
        // Opening a session never shows a dialog, and with a plain one there is nothing to compute.
        let _ = secret_service::blocking::SecretService::connect(secret_service::EncryptionType::Plain);
    };
    if service().answers(WAIT, ask) {
        Ok(())
    } else {
        Err(SILENT.to_string())
    }
}

/// Whether the service is known not to answer, without asking it.
pub(crate) fn is_silent() -> bool {
    service().is_silent()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    const SHORT: Duration = Duration::from_millis(50);
    const LONG: Duration = Duration::from_secs(20);

    /// A service that says nothing until the sender is used or dropped.
    fn quiet() -> (mpsc::Sender<()>, impl FnOnce() + Send + 'static) {
        let (tx, rx) = mpsc::channel::<()>();
        (tx, move || drop(rx.recv()))
    }

    #[test]
    fn a_silent_service_is_waited_for_once() {
        let service = Service::new();
        let (speak, ask) = quiet();
        assert!(!service.answers(SHORT, ask));
        let started = Instant::now();
        for _ in 0..5 {
            assert!(!service.answers(LONG, || panic!("asked again while the first question is open")));
        }
        assert!(started.elapsed() < Duration::from_secs(2), "later calls fail at once");
        drop(speak);
    }

    #[test]
    fn calls_go_through_again_once_it_answers() {
        let service = Service::new();
        let (speak, ask) = quiet();
        assert!(!service.answers(SHORT, ask));
        speak.send(()).unwrap();
        let deadline = Instant::now() + LONG;
        while service.is_silent() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(service.answers(SHORT, || ()));
    }

    #[test]
    fn callers_share_one_question_and_its_deadline() {
        let service = Service::new();
        let asked = Arc::new(AtomicUsize::new(0));
        let (speak, ask) = quiet();
        let ask = Arc::new(Mutex::new(Some(ask)));
        let callers: Vec<_> = (0..3)
            .map(|_| {
                let (service, asked, ask) = (service.clone(), asked.clone(), ask.clone());
                std::thread::spawn(move || {
                    service.answers(LONG, move || {
                        asked.fetch_add(1, Ordering::SeqCst);
                        let ask = lock(&ask).take();
                        ask.expect("one question")();
                    })
                })
            })
            .collect();
        std::thread::sleep(Duration::from_millis(200));
        speak.send(()).unwrap();
        assert!(callers.into_iter().all(|c| c.join().unwrap()));
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_question_that_fails_or_panics_is_an_answer() {
        assert!(Service::new().answers(LONG, || ()));
        assert!(Service::new().answers(LONG, || panic!("simulated")));
    }
}

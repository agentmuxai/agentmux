// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Looking at the Linux Secret Service without reading a secret: over one kept connection to the session bus, with no
//! session opened. Callers at once share one question, and "locked" is shared for a few seconds after it came.
//!
//! Every look used to be a connection of its own, with a session opened on it and dropped a moment later, and srv looks
//! often. A keyring daemon should not have to set up and tear down a client for each question. A question is never
//! abandoned half way either: a caller that runs out of time stops waiting, and the question goes on to its answer.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use zbus::zvariant::{OwnedObjectPath, OwnedValue};

const SERVICE: &str = "org.freedesktop.secrets";
const SERVICE_PATH: &str = "/org/freedesktop/secrets";

/// For how long "locked", or no answer, counts for the next caller. Short: an unlock by the person is seen this soon.
/// "Unlocked" is never kept: a read made on a stale one could bring up the keyring's dialog.
const FRESH: Duration = Duration::from_secs(2);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Default)]
struct State {
    /// When the one open question was asked.
    asking: Option<Instant>,
    /// The last answer and when it came.
    answer: Option<(Instant, Option<bool>)>,
}

/// One question at a time, and an answer of "locked" for whoever asks soon after.
#[derive(Clone, Default)]
struct Shared(Arc<(Mutex<State>, Condvar)>);

impl Shared {
    /// The kept answer, or the answer to `ask`, which runs on a thread of its own when no question is open. `None` when
    /// none came within `wait` of the question being asked.
    fn get(&self, wait: Duration, fresh: Duration, ask: impl FnOnce() -> Option<bool> + Send + 'static) -> Option<bool> {
        let (state, answered) = &*self.0;
        let mut now = lock(state);
        if let Some((at, value)) = now.answer {
            if at.elapsed() < fresh && value != Some(false) {
                return value;
            }
        }
        let asked = match now.asking {
            Some(at) => at,
            None => {
                let shared = self.clone();
                let started = std::thread::Builder::new().name("keyring-look".into()).spawn(move || {
                    let value = catch_unwind(AssertUnwindSafe(ask)).ok().flatten();
                    let (state, answered) = &*shared.0;
                    *lock(state) = State { asking: None, answer: Some((Instant::now(), value)) };
                    answered.notify_all();
                });
                if started.is_err() {
                    return None;
                }
                let at = Instant::now();
                now.asking = Some(at);
                at
            }
        };
        let left = wait.saturating_sub(asked.elapsed());
        let (now, _) = answered
            .wait_timeout_while(now, left, |s| s.asking.is_some())
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match (now.asking, now.answer) {
            (None, Some((_, value))) => value,
            _ => None,
        }
    }

    fn forget(&self) {
        lock(&self.0 .0).answer = None;
    }
}

fn shared() -> &'static Shared {
    static SHARED: OnceLock<Shared> = OnceLock::new();
    SHARED.get_or_init(Shared::default)
}

static CONNECTION: Mutex<Option<zbus::blocking::Connection>> = Mutex::new(None);

fn connection() -> zbus::Result<zbus::blocking::Connection> {
    let mut kept = lock(&CONNECTION);
    if let Some(connection) = &*kept {
        return Ok(connection.clone());
    }
    let connection = zbus::blocking::Connection::session()?;
    *kept = Some(connection.clone());
    Ok(connection)
}

/// One method call on the kept connection. A connection that broke is let go, and the next call makes another.
fn call<B, R>(to: &str, path: &str, interface: &str, method: &str, body: &B) -> zbus::Result<R>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
    R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
{
    let reply = connection()?.call_method(Some(to), path, Some(interface), method, body);
    if matches!(reply, Err(zbus::Error::InputOutput(_))) {
        *lock(&CONNECTION) = None;
    }
    let body = reply?.body();
    let value = body.deserialize::<R>()?;
    Ok(value)
}

fn default_collection() -> zbus::Result<OwnedObjectPath> {
    call(SERVICE, SERVICE_PATH, "org.freedesktop.Secret.Service", "ReadAlias", &("default",))
}

/// Whether the default collection is locked, asked of the service now. Reading the property never prompts.
fn look() -> Option<bool> {
    let collection = default_collection().ok()?;
    if collection.as_str() == "/" {
        return None;
    }
    let locked: OwnedValue = call(
        SERVICE,
        collection.as_str(),
        "org.freedesktop.DBus.Properties",
        "Get",
        &("org.freedesktop.Secret.Collection", "Locked"),
    )
    .ok()?;
    bool::try_from(locked).ok()
}

/// Whether the default collection is locked, waiting at most `wait` for the answer. Blocks the thread.
pub(crate) fn locked(wait: Duration) -> Option<bool> {
    shared().get(wait, FRESH, look)
}

/// Drop the kept answer: the lock has just been changed.
pub(crate) fn forget() {
    shared().forget();
}

/// Ask the service anything, to learn that it answers. An error is an answer. Not for use inside an async task.
pub(crate) fn ping() {
    let _ = default_collection();
}

/// The bus name that holds the Secret Service now: another after the daemon restarts. Does not start the daemon.
pub(crate) fn owner() -> Option<String> {
    call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "GetNameOwner", &(SERVICE,)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    const LONG: Duration = Duration::from_secs(20);

    #[test]
    fn callers_at_once_make_one_question() {
        let shared = Shared::default();
        let asked = Arc::new(AtomicUsize::new(0));
        let (speak, hear) = mpsc::channel::<()>();
        let hear = Arc::new(Mutex::new(Some(hear)));
        let callers: Vec<_> = (0..8)
            .map(|_| {
                let (shared, asked, hear) = (shared.clone(), asked.clone(), hear.clone());
                std::thread::spawn(move || {
                    shared.get(LONG, LONG, move || {
                        asked.fetch_add(1, Ordering::SeqCst);
                        let _ = lock(&hear).take().expect("one question").recv();
                        Some(true)
                    })
                })
            })
            .collect();
        std::thread::sleep(Duration::from_millis(200));
        speak.send(()).unwrap();
        for caller in callers {
            assert_eq!(caller.join().unwrap(), Some(true));
        }
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn an_answer_counts_for_a_while_and_is_then_asked_again() {
        let shared = Shared::default();
        assert_eq!(shared.get(LONG, LONG, || Some(true)), Some(true));
        assert_eq!(shared.get(LONG, LONG, || panic!("asked again while the answer is fresh")), Some(true));
        assert_eq!(shared.get(LONG, Duration::ZERO, || Some(false)), Some(false), "an old answer is asked again");
        assert_eq!(shared.get(LONG, LONG, || Some(true)), Some(true), "an open keyring is asked about every time");
        shared.forget();
        assert_eq!(shared.get(LONG, LONG, || Some(false)), Some(false), "a forgotten answer is asked again");
    }

    #[test]
    fn a_caller_out_of_time_leaves_the_question_to_its_end() {
        let shared = Shared::default();
        let (speak, hear) = mpsc::channel::<()>();
        let (done, ended) = mpsc::channel::<()>();
        let short = Duration::from_millis(50);
        assert_eq!(
            shared.get(short, LONG, move || {
                let _ = hear.recv();
                let _ = done.send(());
                Some(true)
            }),
            None
        );
        assert_eq!(shared.get(short, LONG, || panic!("a second question beside the open one")), None);
        speak.send(()).unwrap();
        ended.recv_timeout(LONG).expect("the question ran to its end");
        let deadline = Instant::now() + LONG;
        while shared.get(short, LONG, || None) != Some(true) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(shared.get(short, LONG, || panic!("its answer was not kept")), Some(true));
    }
}

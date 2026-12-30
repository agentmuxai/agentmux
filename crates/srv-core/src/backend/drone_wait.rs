// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The event a Drone run's Wait block (`on`) waits for
//! (docs/specs/SPEC_DRONE_GENERAL_AUTOMATION_2026_11_11.md §3.3, "Waiting").
//!
//! The wait is a random key made when it starts, not derived from anything an
//! outsider can see. Whoever holds the key can end the wait, once, and what they
//! send with it is outside text: the run reads it as tainted. The key goes out in
//! the run's `Waiting` event and is kept in the run's checkpoint, so a restart
//! takes the same wait up again; an event that arrives while AgentMux is stopped
//! is not kept, its source sends it again. It lives in the core so the RPC handler
//! can answer without reaching up into `drone/`; the executor is the one that waits.
//!
//! An Approval block waits here too, but its wait is the person's ([`open_for_person`]):
//! [`signal`] does not end it, only the answer from their own window does.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use serde_json::Value;
use tokio::sync::oneshot;

/// An open wait, and who may end it.
struct Open {
    tx: oneshot::Sender<Value>,
    /// An Approval's wait: only the person's answer ends it.
    persons: bool,
}

/// The waits that are open, by key.
static WAITING: LazyLock<Mutex<HashMap<String, Open>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn waiting() -> std::sync::MutexGuard<'static, HashMap<String, Open>> {
    WAITING.lock().unwrap_or_else(|e| e.into_inner())
}

/// A new key: 256 random bits as hex, so it cannot be guessed.
pub fn new_key() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

fn open_as(key: &str, persons: bool) -> oneshot::Receiver<Value> {
    let (tx, rx) = oneshot::channel();
    waiting().insert(key.to_string(), Open { tx, persons });
    rx
}

/// A wait on `key` is open: the receiver gets what the event brings.
pub fn open(key: &str) -> oneshot::Receiver<Value> {
    open_as(key, false)
}

/// An Approval's wait on `key` is open: [`signal`] does not end it, so the receiver gets only what
/// [`answer_as_person`] sends.
pub fn open_for_person(key: &str) -> oneshot::Receiver<Value> {
    open_as(key, true)
}

/// Whether the wait open on `key` is one only the person ends.
pub fn is_for_person(key: &str) -> bool {
    waiting().get(key).is_some_and(|o| o.persons)
}

/// The wait on `key` is over (it was answered, or its run ended).
pub fn close(key: &str) {
    waiting().remove(key);
}

fn end(key: &str, payload: Value, as_person: bool) -> Result<(), String> {
    let none = || "no run is waiting on that key".to_string();
    let open = {
        let mut all = waiting();
        let persons = all.get(key).map(|o| o.persons).ok_or_else(none)?;
        // Refused calls leave the wait open: they do not take the person's question from them.
        if persons && !as_person {
            return Err("that wait is an Approval: only the person answers it, in their AgentMux window".to_string());
        }
        if !persons && as_person {
            return Err("that wait is not an Approval".to_string());
        }
        all.remove(key).ok_or_else(none)?
    };
    open.tx.send(payload).map_err(|_| "the run stopped waiting".to_string())
}

/// End the wait for an event on `key` with `payload`. `Err` when none is open (the key is wrong, the
/// wait was answered already, or its run ended), and for an Approval's wait, which stays open.
pub fn signal(key: &str, payload: Value) -> Result<(), String> {
    end(key, payload, false)
}

/// The person's answer to the Approval that waits on `key`. Only
/// [`drone_approval::answer`](crate::backend::drone_approval::answer) calls this, for the handler that
/// takes answers from the person's own window: so who the record says answered comes from there.
pub(crate) fn answer_as_person(key: &str, answer: Value) -> Result<(), String> {
    end(key, answer, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keys_are_long_and_never_repeat() {
        let (a, b) = (new_key(), new_key());
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
    }

    #[tokio::test]
    async fn a_wait_is_answered_once_with_what_the_event_brought() {
        let key = new_key();
        let rx = open(&key);
        signal(&key, json!({ "ok": true })).unwrap();
        assert_eq!(rx.await.unwrap(), json!({ "ok": true }));
        assert!(signal(&key, json!(1)).is_err(), "a second answer finds nothing waiting");
    }

    #[tokio::test]
    async fn an_approvals_wait_is_ended_only_by_the_persons_answer() {
        let key = new_key();
        let mut rx = open_for_person(&key);
        assert!(is_for_person(&key));
        let err = signal(&key, json!({ "approve": true, "by": "operator" })).unwrap_err();
        assert!(err.contains("only the person answers it"), "{err}");
        assert!(rx.try_recv().is_err(), "nothing reached the run");
        answer_as_person(&key, json!({ "approve": true })).unwrap();
        assert_eq!(rx.await.unwrap(), json!({ "approve": true }));

        let event = new_key();
        let _rx = open(&event);
        assert!(!is_for_person(&event));
        assert!(answer_as_person(&event, json!(1)).is_err(), "an event's wait takes no answer");
        signal(&event, json!(1)).unwrap();
    }

    #[test]
    fn a_wrong_key_or_a_closed_wait_is_refused() {
        assert!(signal("not-a-key", json!(1)).is_err());
        let key = new_key();
        let _rx = open(&key);
        close(&key);
        assert!(signal(&key, json!(1)).is_err());
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Tests of the register-if-absent registration.

use super::*;

fn register(h: &ReactiveHandler, name: &str, block: &str, nonce: u64, uid: &str) -> Result<bool, IfAbsentError> {
    h.try_register_agent_full_if_absent(name, block, Some("tab"), nonce, Some(name), Some(uid), "test.no_uid")
}

/// An agent with no registration is registered, once.
#[test]
fn an_unregistered_agent_is_registered_once() {
    let h = ReactiveHandler::new();
    assert_eq!(register(&h, "lanza", "block-1", 7, "uid-lanza"), Ok(true));
    assert_eq!(h.get_agent_by_block("block-1").map(|a| a.registration_nonce), Some(7));
    assert_eq!(register(&h, "lanza", "block-1", 8, "uid-lanza"), Ok(false), "the same block is left as it is");
    assert_eq!(h.get_agent_by_block("block-1").map(|a| a.registration_nonce), Some(7));
}

/// A second pane of the same agent, registered since, is not evicted.
#[test]
fn another_blocks_registration_of_the_same_agent_is_not_evicted() {
    let h = ReactiveHandler::new();
    h.try_register_agent_full("lanza", "block-2", Some("tab"), 5, Some("lanza"), Some("uid-lanza"), "test.no_uid").unwrap();
    assert_eq!(register(&h, "lanza", "block-1", 9, "uid-lanza"), Ok(false));
    assert_eq!(h.get_agent_by_block("block-2").map(|a| a.registration_nonce), Some(5));
    assert!(h.get_agent_by_block("block-1").is_none());
    // Another agent is not in its way.
    assert_eq!(register(&h, "maricon", "block-3", 6, "uid-maricon"), Ok(true));
}

/// A spawn with no uid is bound by name: a name another block holds is not taken from it.
#[test]
fn a_name_held_by_another_block_is_not_taken() {
    let h = ReactiveHandler::new();
    h.try_register_agent_full("lanza", "block-2", Some("tab"), 5, Some("lanza"), None, "test.no_uid").unwrap();
    let late = h.try_register_agent_full_if_absent("lanza", "block-1", Some("tab"), 9, Some("lanza"), None, "test.no_uid");
    assert_eq!(late, Ok(false));
    assert_eq!(h.get_agent_by_block("block-2").map(|a| a.registration_nonce), Some(5));
    assert!(h.get_agent_by_block("block-1").is_none());
}

/// A uid that registration would not keep is no uid: the name another block holds is still not taken from it.
#[test]
fn an_invalid_uid_is_no_uid_and_takes_no_name() {
    for uid in ["bad.uid", "  ", ""] {
        let h = ReactiveHandler::new();
        h.try_register_agent_full("lanza", "block-2", Some("tab"), 5, Some("lanza"), None, "test.no_uid").unwrap();
        assert_eq!(register(&h, "lanza", "block-1", 9, uid), Ok(false), "{uid:?}");
        assert_eq!(h.get_agent_by_block("block-2").map(|a| a.registration_nonce), Some(5), "{uid:?}");
        assert!(h.get_agent_by_block("block-1").is_none(), "{uid:?}");
    }
}

/// Two agents with distinct uids may share a name: a retry for one is not stopped by the other's registration.
#[test]
fn two_uids_that_share_a_name_both_register() {
    let h = ReactiveHandler::new();
    h.try_register_agent_full("lanza", "block-2", Some("tab"), 5, Some("lanza"), Some("uid-one"), "test.no_uid").unwrap();
    assert_eq!(register(&h, "lanza", "block-1", 9, "uid-two"), Ok(true));
    assert_eq!(h.get_agent_by_block("block-1").map(|a| a.registration_nonce), Some(9));
    assert_eq!(h.get_agent_by_block("block-2").map(|a| a.registration_nonce), Some(5), "the first is left as it is");
}

/// A refusal of the registration itself is told apart from a busy lock.
#[test]
fn a_registration_that_is_refused_is_not_a_busy_lock() {
    let h = ReactiveHandler::new();
    let refused = h.try_register_agent_full_if_absent("", "block-1", Some("tab"), 7, Some(""), Some("uid-empty"), "test.no_uid");
    assert!(matches!(refused, Err(IfAbsentError::Refused(_))), "{refused:?}");
}

/// A busy lock is an error to try again, not a registration and not a wait.
#[test]
fn a_busy_lock_is_an_error() {
    let h = ReactiveHandler::new();
    let held = h.inner.lock();
    assert!(matches!(register(&h, "lanza", "block-1", 7, "uid-lanza"), Err(IfAbsentError::Busy(_))));
    drop(held);
    assert_eq!(register(&h, "lanza", "block-1", 7, "uid-lanza"), Ok(true));
}

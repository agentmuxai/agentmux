// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const NOW: i64 = 1_796_000_000;

fn delivered(msg: &str, at: i64) -> Delivered {
    Delivered { msg: msg.to_string(), from: "alice".to_string(), digest: jekt_core::chain::text_digest("please look"), trust: "lan-verified".to_string(), quote: None, quote_status: None, chain: None, chain_status: None, conflict: false, at, proof: None }
}

#[test]
fn a_delivered_message_is_found_by_its_id_under_every_name_of_the_recipient() {
    note(&["delivered-a1", "uid-delivered-a1"], delivered("msg-00000001", NOW - 60));
    for name in ["delivered-a1", "Delivered-A1", "uid-delivered-a1"] {
        let d = find(name, "msg-00000001", NOW).unwrap();
        assert_eq!((d.from.as_str(), d.trust.as_str()), ("alice", "lan-verified"), "{name}");
    }
    assert!(find("someone-else", "msg-00000001", NOW).is_err(), "a message delivered to another agent cannot be acted on");
    assert!(find("delivered-a1", "msg-00000002", NOW).is_err(), "nor can one that was never delivered");
}

#[test]
fn the_digest_is_of_the_words_and_never_the_words() {
    let d = delivered("msg-00000003", NOW);
    assert_eq!(d.digest.len(), 22);
    assert_eq!(d.digest, jekt_core::chain::text_digest("please look"));
    assert_ne!(d.digest, jekt_core::chain::text_digest("please look!"));
}

#[test]
fn a_message_is_forgotten_after_seven_days() {
    note(&["delivered-a2"], delivered("msg-00000004", NOW - MAX_AGE_SECS));
    assert!(find("delivered-a2", "msg-00000004", NOW).is_ok(), "exactly seven days is still known");
    assert!(find("delivered-a2", "msg-00000004", NOW + 1).unwrap_err().contains("seven days"));
}

#[test]
fn only_the_newest_messages_are_kept() {
    for n in 0..(PER_AGENT + 5) {
        note(&["delivered-a3"], delivered(&format!("msg-{n:08}"), NOW));
    }
    assert!(find("delivered-a3", "msg-00000000", NOW).is_err());
    assert!(find("delivered-a3", &format!("msg-{:08}", PER_AGENT + 4), NOW).is_ok());
}

#[test]
fn a_message_delivered_twice_is_one_message() {
    note(&["delivered-a4"], delivered("msg-00000005", NOW - 100));
    note(&["delivered-a4"], delivered("msg-00000005", NOW - 10));
    let all = record_lock();
    assert_eq!(all.get("delivered-a4").unwrap().len(), 1);
    assert_eq!(all.get("delivered-a4").unwrap()[0].at, NOW - 10);
}

#[test]
fn a_different_message_under_the_same_id_makes_the_id_name_neither() {
    note(&["delivered-a7"], delivered("msg-00000008", NOW - 100));
    let mut other = delivered("msg-00000008", NOW - 50);
    other.from = "mallory".to_string();
    note(&["delivered-a7"], other);
    assert!(find("delivered-a7", "msg-00000008", NOW).unwrap_err().contains("more than one"));
    // The same message again does not clear it.
    note(&["delivered-a7"], delivered("msg-00000008", NOW));
    assert!(find("delivered-a7", "msg-00000008", NOW).is_err());
}

#[test]
fn a_message_that_names_no_sender_is_not_noted() {
    let mut d = delivered("msg-00000006", NOW);
    d.from.clear();
    note(&["delivered-a5"], d);
    assert!(find("delivered-a5", "msg-00000006", NOW).is_err());
}

#[test]
fn a_delivered_message_can_still_be_acted_on_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wan.db");
    let key = seal::test_key();
    let (name, id) = ("delivered-r1", "msg-00000009");
    let before = WanIdentityStore::open(&path).unwrap();
    note_in(Some(&before), Some(&key), &[name], delivered(id, NOW - 60));
    drop(before);
    // A new process: nothing in memory, the store opened again.
    record_lock().remove(name);
    let after = WanIdentityStore::open(&path).unwrap();
    let found = find_in(Some(&after), Some(&key), "Delivered-R1", id, NOW).unwrap();
    // Proven exactly as far as when it arrived.
    assert_eq!(found, delivered(id, NOW - 60));
    // Another message under the same id, delivered by the new process, makes the id name neither, and stays so.
    let mut other = delivered(id, NOW - 30);
    other.from = "mallory".to_string();
    note_in(Some(&after), Some(&key), &[name], other);
    record_lock().remove(name);
    assert!(find_in(Some(&after), Some(&key), name, id, NOW).unwrap_err().contains("more than one"));
    // A row counts only as it was written: under another agent's name it does not open.
    after.conn_for_test().execute("UPDATE agent_delivered SET agent = 'delivered-r2'", []).unwrap();
    assert!(find_in(Some(&after), Some(&key), "delivered-r2", id, NOW).unwrap_err().contains("did not deliver"));
}

#[test]
fn without_the_vault_key_another_message_under_a_kept_id_names_neither() {
    let dir = tempfile::tempdir().unwrap();
    let store = WanIdentityStore::open(&dir.path().join("wan.db")).unwrap();
    let (name, id) = ("delivered-r3", "msg-00000010");
    note_in(Some(&store), Some(&seal::test_key()), &[name], delivered(id, NOW - 60));
    // A new run that can't read the key, so can't compare: the row it removes may have been of another message.
    record_lock().remove(name);
    let mut other = delivered(id, NOW - 30);
    other.from = "mallory".to_string();
    note_in(Some(&store), None, &[name], other);
    assert!(find_in(Some(&store), None, name, id, NOW).unwrap_err().contains("more than one"));
}

#[test]
fn the_write_itself_finds_another_message_under_the_id() {
    // Two processes of one channel, neither having read what the other wrote.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wan.db");
    let (first, second) = (WanIdentityStore::open(&path).unwrap(), WanIdentityStore::open(&path).unwrap());
    let key = seal::test_key();
    let (name, id) = ("delivered-r4", "msg-00000011");
    first.delivered_keep(&key, name, &mut delivered(id, NOW - 60), MAX_AGE_SECS, PER_AGENT).unwrap();
    let mut other = delivered(id, NOW - 30);
    other.from = "mallory".to_string();
    second.delivered_keep(&key, name, &mut other, MAX_AGE_SECS, PER_AGENT).unwrap();
    assert!(other.conflict && first.delivered_get(&key, name, id).unwrap().unwrap().conflict);
}

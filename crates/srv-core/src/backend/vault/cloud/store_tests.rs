// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! What is kept of a cloud copy, and what it allows next. Every value is invented.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use rusqlite::Connection;
use zeroize::Zeroizing;

use super::*;
use crate::backend::vault::cloud::push::{founding, Founder, Item};
use crate::backend::vault::cloud::read::Snapshot;
use crate::backend::vault::cloud::record::Content;
use crate::backend::vault::cloud::write::{self, Written};
use crate::backend::vault::sync_seal::Version;

const VAULT: &str = "vault-made-up";
const ACCOUNT: &str = "account-a";
const NOW: i64 = 1_800_000_000_000;

/// A keychain stand-in that can be told to fail.
#[derive(Default)]
struct Mem {
    kept: RefCell<BTreeMap<String, Kept>>,
    gone: Cell<bool>,
    stuck: Cell<bool>,
}

impl KeptStore for Mem {
    fn read(&self, vault_id: &str) -> Result<Option<Kept>, Unread> {
        if self.gone.get() {
            return Err(Unread);
        }
        Ok(self.kept.borrow().get(vault_id).cloned())
    }

    fn write(&self, vault_id: &str, kept: &Kept) -> bool {
        if self.gone.get() || self.stuck.get() {
            return false;
        }
        self.kept.borrow_mut().insert(vault_id.to_string(), kept.clone());
        true
    }

    fn remove(&self, vault_id: &str) -> bool {
        self.kept.borrow_mut().remove(vault_id);
        true
    }
}

impl Mem {
    fn entry(&self) -> Kept {
        self.kept.borrow().get(VAULT).cloned().expect("an entry is kept")
    }
}

fn vault_key() -> Key {
    Zeroizing::new([5u8; 32])
}

fn built(collection: &str) -> Founding {
    founding(&Founder { collection, seed: &[3u8; 32] }, &[]).ok().expect("it is built")
}

fn id(digit: &str) -> String {
    digit.repeat(32)
}

struct Case {
    conn: Connection,
    marks: Mem,
    collection: String,
    founding: Founding,
}

impl Case {
    fn new() -> Case {
        let collection = id("a");
        Case { conn: Connection::open_in_memory().unwrap(), marks: Mem::default(), founding: built(&collection), collection }
    }

    fn begin(&self) -> Result<Vec<u8>, String> {
        begin(&self.conn, &self.marks, &vault_key(), VAULT, ACCOUNT, &self.founding, NOW)
    }

    fn next_at(&self, account: &str, now: i64) -> Next {
        next(&self.conn, &self.marks, VAULT, account, now).unwrap()
    }

    fn next(&self) -> Next {
        self.next_at(ACCOUNT, NOW)
    }

    fn taken(&self) {
        taken(&self.conn, &self.marks, VAULT, &self.founding.mark).unwrap();
    }

    fn rows(&self, table: &str) -> i64 {
        self.conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).unwrap()
    }

    fn resend(&self, body: &[u8]) -> Next {
        Next::Resend { collection: self.collection.clone(), body: body.to_vec() }
    }
}

#[test]
fn a_founding_kept_and_never_sent_is_treated_as_an_answer_lost() {
    let case = Case::new();
    assert_eq!(case.next(), Next::Found { collection: None });
    let body = case.begin().unwrap();
    assert_eq!(body, serde_json::to_vec(&case.founding.push).unwrap());
    assert_eq!(case.next(), case.resend(&body));
    assert_eq!(case.next(), case.resend(&body), "and the same bytes again");
    assert!(case.begin().is_err(), "no second one beside it");
}

#[test]
fn a_founding_whose_keychain_entry_is_gone_is_sent_again_too() {
    let case = Case::new();
    let body = case.begin().unwrap();
    case.marks.kept.borrow_mut().clear();
    assert_eq!(case.next(), case.resend(&body));
    assert_eq!(case.marks.entry().pending.as_deref(), Some(case.founding.mark.head_hash.as_str()), "and the keychain knows of it again");
}

#[test]
fn the_keys_are_kept_sealed_and_open_with_the_vault_key_only() {
    let case = Case::new();
    case.begin().unwrap();
    let stored: Vec<u8> = case.conn.query_row("SELECT key FROM db_vault_cloud", [], |r| r.get(0)).unwrap();
    assert!(!stored.windows(32).any(|w| w == case.founding.key.as_slice()));
    let got = held(&case.conn, &vault_key(), VAULT).unwrap().expect("it opens");
    assert_eq!((got.collection.as_str(), got.epoch), (case.collection.as_str(), 1));
    assert_eq!(*got.key, *case.founding.key);
    assert_eq!(got.secret.bytes(), IdSecret::derive(&case.founding.key, &case.collection).bytes());
    assert!(held(&case.conn, &Zeroizing::new([6u8; 32]), VAULT).unwrap().is_none());
}

#[test]
fn a_push_that_was_taken_leaves_a_mark() {
    let case = Case::new();
    case.begin().unwrap();
    assert_eq!(mark(&case.conn, &case.marks, VAULT).unwrap(), None);
    case.taken();
    assert_eq!(case.next(), Next::Ready { collection: case.collection.clone() });
    assert_eq!(case.rows("db_vault_cloud_pending"), 0);
    assert_eq!(mark(&case.conn, &case.marks, VAULT).unwrap(), Some(case.founding.mark.clone()));
}

#[test]
fn a_crash_after_the_keychain_said_taken_sends_nothing_again() {
    let case = Case::new();
    case.begin().unwrap();
    let mark = &case.founding.mark;
    let seen = Seen { generation: 1, head_hash: mark.head_hash.clone(), epoch: 1, members_hash: mark.members.hash().unwrap() };
    let mut kept = case.marks.entry();
    (kept.seen, kept.pending) = (Some(seen), None);
    case.marks.write(VAULT, &kept);
    assert_eq!(case.next(), Next::Ready { collection: case.collection.clone() });
    assert_eq!(case.rows("db_vault_cloud_pending"), 0);
}

#[test]
fn without_a_keychain_to_write_nothing_is_kept_or_sent() {
    let case = Case::new();
    case.marks.stuck.set(true);
    assert!(case.begin().is_err());
    assert_eq!((case.rows("db_vault_cloud"), case.rows("db_vault_cloud_pending")), (0, 0));
    case.marks.stuck.set(false);
    case.marks.gone.set(true);
    assert_eq!(case.next(), Next::Unmarked { collection: None });
    assert!(case.begin().is_err());
}

#[test]
fn another_account_is_offered_nothing_pending_or_taken() {
    let case = Case::new();
    case.begin().unwrap();
    assert_eq!(case.next_at("account-b", NOW), Next::OtherAccount);
    case.taken();
    assert_eq!(case.next_at("account-b", NOW), Next::OtherAccount);
}

#[test]
fn bytes_kept_too_long_go_and_the_service_is_read_first() {
    let case = Case::new();
    case.begin().unwrap();
    let look = Next::Look { collection: case.collection.clone(), head_hash: case.founding.mark.head_hash.clone() };
    assert_eq!(case.next_at(ACCOUNT, NOW + PENDING_KEPT_MS + 1), look);
    assert_eq!(case.rows("db_vault_cloud_pending"), 0);
    assert_eq!(case.next(), look, "until the service has been read");
}

#[test]
fn a_founding_that_was_not_taken_is_tried_again_under_the_same_id() {
    let case = Case::new();
    case.begin().unwrap();
    not_taken(&case.conn, &case.marks, VAULT).unwrap();
    assert_eq!(case.next(), Next::Found { collection: Some(case.collection.clone()) });
    assert_eq!(case.rows("db_vault_cloud"), 0);
    let other = begin(&case.conn, &case.marks, &vault_key(), VAULT, ACCOUNT, &built(&id("b")), NOW);
    assert!(other.is_err(), "another id could make a second copy");
    assert!(begin(&case.conn, &case.marks, &vault_key(), VAULT, ACCOUNT, &built(&case.collection), NOW).is_ok());
}

#[test]
fn a_data_folder_brought_back_without_the_copy_reads_before_it_builds() {
    let case = Case::new();
    case.begin().unwrap();
    case.taken();
    case.conn.execute("DELETE FROM db_vault_cloud", []).unwrap();
    let head_hash = case.founding.mark.head_hash.clone();
    assert_eq!(case.next(), Next::Look { collection: case.collection.clone(), head_hash });
}

#[test]
fn forgetting_it_here_takes_the_keys_the_pending_push_and_the_keychain_entry() {
    let case = Case::new();
    case.begin().unwrap();
    forget(&case.conn, &case.marks, VAULT).unwrap();
    assert_eq!((case.rows("db_vault_cloud"), case.rows("db_vault_cloud_pending")), (0, 0));
    assert!(case.marks.kept.borrow().is_empty());
    assert_eq!(case.next(), Next::Found { collection: None });
}

#[test]
fn the_longest_entry_fits_a_keychain_that_takes_1280_characters() {
    let digest = "f".repeat(64);
    let seen = Seen { generation: u64::MAX, head_hash: digest.clone(), epoch: u32::MAX, members_hash: digest.clone() };
    let kept = Kept { collection: "f".repeat(32), account: "a".repeat(128), seen: Some(seen), pending: Some(digest) };
    let text = serde_json::to_string(&kept).unwrap();
    assert!(text.is_ascii() && text.len() < 1280, "{}", text.len());
}

#[test]
fn a_refusal_cut_short_after_the_keychain_leaves_a_vault_that_can_be_founded() {
    let case = Case::new();
    case.begin().unwrap();
    let mut kept = case.marks.entry();
    kept.pending = None;
    case.marks.write(VAULT, &kept);
    assert_eq!(case.next(), Next::Found { collection: Some(case.collection.clone()) });
    assert_eq!((case.rows("db_vault_cloud"), case.rows("db_vault_cloud_pending")), (0, 0));
    assert!(case.begin().is_ok());
}

#[test]
fn a_second_founding_cut_short_before_the_keychain_leaves_a_vault_that_can_be_founded() {
    let case = Case::new();
    case.begin().unwrap();
    not_taken(&case.conn, &case.marks, VAULT).unwrap();
    let as_refused = case.marks.entry();
    case.begin().unwrap();
    case.marks.write(VAULT, &as_refused);
    assert_eq!(case.next(), Next::Found { collection: Some(case.collection.clone()) });
    assert_eq!(case.rows("db_vault_cloud"), 0);

    let other = built(&id("b"));
    begin(&case.conn, &case.marks, &vault_key(), VAULT, "account-b", &other, NOW).unwrap();
    case.marks.write(VAULT, &as_refused);
    assert_eq!(case.next_at("account-b", NOW), Next::Found { collection: None });
}

#[test]
fn the_mark_never_goes_back() {
    let case = Case::new();
    case.begin().unwrap();
    case.taken();
    let seen = case.marks.entry().seen;
    let mut forked = case.founding.mark.clone();
    forked.head_hash = "0".repeat(64);
    let mut older = case.founding.mark.clone();
    older.generation = 0;
    for behind in [&forked, &older] {
        assert!(taken(&case.conn, &case.marks, VAULT, behind).is_err());
        assert_eq!(case.marks.entry().seen, seen);
    }
    let mut later = forked;
    later.generation = 2;
    taken(&case.conn, &case.marks, VAULT, &later).unwrap();
    assert_eq!(case.marks.entry().seen.map(|s| s.generation), Some(2));
}

/// A push that adds one record to the empty copy of `case`.
fn one_more(case: &Case) -> Written {
    let from = Snapshot { head: case.founding.push.head.clone(), headers: Vec::new(), parts: BTreeMap::new() };
    let version = Version::new(1_800_000_000_000, 0, "machine-a");
    let add = Item { id: "e_0000000000000001", version: &version, base: None, seq: 1, content: Content::Body(b"made-up") };
    write::changes(&[3u8; 32], &case.founding.mark, &from, &[add], &[]).ok().expect("it is built")
}

#[test]
fn a_later_push_is_kept_until_it_is_taken_and_starts_from_the_head_last_seen() {
    let case = Case::new();
    case.begin().unwrap();
    case.taken();
    let written = one_more(&case);
    let send = || begin_next(&case.conn, &case.marks, VAULT, ACCOUNT, &written.push, NOW);
    let body = send().unwrap();
    assert_eq!(body, serde_json::to_vec(&written.push).unwrap());
    assert_eq!(case.next(), case.resend(&body));
    assert!(send().is_err(), "one push at a time");
    taken(&case.conn, &case.marks, VAULT, &written.mark).unwrap();
    assert_eq!(case.next(), Next::Ready { collection: case.collection.clone() });
    assert!(send().is_err(), "it starts from a head that is no longer the last seen");
}

#[test]
fn a_later_push_the_keychain_cannot_record_is_not_kept() {
    let case = Case::new();
    case.begin().unwrap();
    case.taken();
    case.marks.stuck.set(true);
    let written = one_more(&case);
    assert!(begin_next(&case.conn, &case.marks, VAULT, ACCOUNT, &written.push, NOW).is_err());
    assert_eq!(case.rows("db_vault_cloud_pending"), 0);
}

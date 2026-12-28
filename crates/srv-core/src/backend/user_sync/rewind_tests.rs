// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// When a machine may write before it has heard from every member: a mark of its own records kept outside the database frees a collection
// that is not behind it, holds one that is, and a machine with no mark waits for every member as before. A board is held the same as a Vault.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use rusqlite::Connection;

use super::hlc::Clock;
use super::log::{self, Signer};
use super::rewind::{after_a_round, look, Look, MarkStore, Marks};

const NOW: i64 = 1_800_000_000_000;
const SEED: [u8; 32] = [7; 32];

/// A store of marks kept in memory: `Some` is one that works (empty: nothing kept yet), `None` is one that cannot be read.
struct Mem(Mutex<Option<BTreeMap<String, u64>>>);

impl Mem {
    fn working() -> Mem {
        Mem(Mutex::new(Some(BTreeMap::new())))
    }
}

impl MarkStore for Mem {
    fn read(&self) -> Option<BTreeMap<String, u64>> {
        self.0.lock().unwrap().clone()
    }

    fn write(&self, marks: &BTreeMap<String, u64>) -> bool {
        *self.0.lock().unwrap() = Some(marks.clone());
        true
    }
}

/// One machine's log with a collection of the given kind in it.
struct Log {
    id: String,
    conn: Connection,
    clock: Clock,
    collection: String,
}

fn log_of(kind: &str) -> Log {
    let id = "machine-me".to_string();
    let conn = Connection::open_in_memory().unwrap();
    log::init(&conn).unwrap();
    let collection = format!("{kind}.c");
    log::ensure_collection(&conn, &collection, kind, NOW).unwrap();
    Log { clock: Clock::new(&id), id, conn, collection }
}

impl Log {
    fn write(&mut self, n: usize) -> Result<(), super::log::SyncError> {
        for i in 0..n {
            let mut signer = Signer { machine: &self.id, private: &SEED, clock: &mut self.clock };
            log::append_local(&self.conn, &mut signer, &self.collection, &format!("record-{i}"), vec![i as u8], false, NOW)?;
        }
        Ok(())
    }

    fn look(&self, marks: &mut Marks, verified: &[&str], now: i64) -> Look {
        let heard: BTreeSet<String> = verified.iter().map(|c| c.to_string()).collect();
        look(&self.conn, &self.id, std::slice::from_ref(&self.collection), marks, &heard, now).unwrap()[&self.collection]
    }
}

#[test]
fn a_machine_with_no_mark_waits_for_every_member_and_is_clean_after_and_on_the_next_start() {
    let mut mine = log_of("vault");
    mine.write(3).unwrap();
    let store = Mem::working();
    let mut marks = Marks::load(&store);
    assert_eq!(mine.look(&mut marks, &[], NOW), Look::Unknown, "no mark is kept, and no member has been heard");
    assert_eq!(mine.look(&mut marks, &["vault.c"], NOW), Look::Clean, "every member was heard: the mark is made");
    marks.save(&store);
    let mut next_start = Marks::load(&store);
    assert_eq!(mine.look(&mut next_start, &[], NOW), Look::Clean, "the next start needs no round, and a member that is off stops nothing");
}

#[test]
fn a_store_that_cannot_be_read_leaves_a_machine_unknown_whatever_it_has_heard() {
    let mut mine = log_of("vault");
    mine.write(2).unwrap();
    let mut marks = Marks::load(&Mem(Mutex::new(None)));
    assert_eq!(mine.look(&mut marks, &["vault.c"], NOW), Look::Unknown);
}

#[test]
fn the_mark_follows_what_the_machine_writes_and_a_log_found_behind_it_is_held_for_a_board_as_for_a_vault() {
    for kind in ["vault", "kanban"] {
        let mut mine = log_of(kind);
        let collection = mine.collection.clone();
        let store = Mem::working();
        let mut marks = Marks::load(&store);
        mine.write(2).unwrap();
        assert_eq!(mine.look(&mut marks, &[collection.as_str()], NOW), Look::Clean);
        mine.write(3).unwrap();
        // More was written: the mark went up with it, with no member heard.
        assert_eq!(mine.look(&mut marks, &[], NOW), Look::Clean, "{kind}");
        marks.save(&store);
        // The same machine after its data was put back as it was with fewer records: it is behind its mark.
        let restored = log_of(kind);
        let mut restored = restored;
        restored.write(1).unwrap();
        let mut marks = Marks::load(&store);
        assert_eq!(restored.look(&mut marks, &[], NOW), Look::Behind, "{kind}");
        assert!(log::is_held(&restored.conn, &collection).unwrap(), "{kind}: its writes are held");
        assert!(restored.write(1).is_err(), "{kind}: and a write is refused");
    }
}

#[test]
fn a_hold_the_mark_made_is_let_go_once_every_member_was_heard_and_none_showed_more() {
    let store = Mem::working();
    let mut marks = Marks::load(&store);
    let mut mine = log_of("vault");
    mine.write(4).unwrap();
    assert_eq!(mine.look(&mut marks, &["vault.c"], NOW), Look::Clean);
    marks.save(&store);
    let mut restored = log_of("vault");
    restored.write(1).unwrap();
    let mut marks = Marks::load(&store);
    assert_eq!(restored.look(&mut marks, &[], NOW), Look::Behind);
    assert!(log::is_held(&restored.conn, "vault.c").unwrap());
    // Every member was heard and none holds more of this machine's records: what the mark says is gone, and the mark comes down.
    assert_eq!(restored.look(&mut marks, &["vault.c"], NOW + 1), Look::Clean);
    assert!(!log::is_held(&restored.conn, "vault.c").unwrap());
    restored.write(1).unwrap();
    // A member that has shown it holds more of this machine's records than the log does keeps the hold, even when every member has been heard
    // and whatever number it showed: a number equal to the mark included, with the pull not finished.
    let mut again = log_of("vault");
    again.write(1).unwrap();
    let mut marks = Marks::load(&store);
    assert_eq!(again.look(&mut marks, &[], NOW), Look::Behind);
    let theirs: log::Vector = [(again.id.clone(), 4)].into();
    assert!(log::settle_hold(&again.conn, "vault.c", &again.id, &theirs, NOW).unwrap());
    assert_eq!(again.look(&mut marks, &["vault.c"], NOW + 1), Look::Behind, "a member shows exactly the mark and the pull has not finished");
    assert!(log::is_held(&again.conn, "vault.c").unwrap());
}

#[test]
fn a_clean_collection_with_other_machines_is_written_only_after_one_round_with_a_peer() {
    let set = |names: &[&str]| -> BTreeSet<String> { names.iter().map(|n| n.to_string()).collect() };
    let clean = set(&["shared", "alone"]);
    let others = set(&["shared"]);
    assert_eq!(after_a_round(clean.clone(), &others, &set(&[])), set(&["alone"]), "the mark and the log agree, and no peer has been heard: held");
    assert_eq!(after_a_round(clean.clone(), &others, &set(&["shared"])), set(&["shared", "alone"]), "a round with one peer has finished");
    assert_eq!(after_a_round(set(&[]), &others, &set(&["shared"])), set(&[]), "a collection that is not clean is not made clean by a round");
}

/// Marks a locked keyring kept from being read are read again, so the run isn't left without them after the unlock.
#[test]
fn marks_not_read_for_a_locked_keyring_are_read_again() {
    let unreadable = Mem(Mutex::new(None));
    assert!(Marks::load(&unreadable).kept(true).is_none(), "read again after the unlock");
    assert!(Marks::load(&unreadable).kept(false).is_some(), "no store for them: not asked again");
    assert!(Marks::load(&Mem::working()).kept(true).is_some(), "read before the lock: kept");
}

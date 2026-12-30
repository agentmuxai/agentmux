// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A record from another machine, taken into the Vault: two machines, each with a store of its own, write with
//! `sync_capture` and take with [`Taker`]. Every value is invented.

use std::collections::BTreeMap;

use agentmux_common::jekt_sign::generate_lan_keypair;
use zeroize::Zeroizing;

use super::*;
use crate::backend::storage::vault::{VaultInfoRow, VaultRow};
use crate::backend::user_sync::log::{Signer, Vector};
use crate::backend::storage::vault_sync::TakeWrite;
use crate::backend::user_sync::seal::KeyRing;
use crate::backend::vault::sync_capture::{self, capture};
use crate::backend::vault::sync_record::Known;
use crate::backend::vault::sync_adapter::VaultSource;
use crate::backend::user_sync::adapter::AdapterSource;
use crate::backend::user_sync::floor;
use crate::backend::vault::{sync_activity, sync_grant};

const NOW: i64 = 1_800_000_000_000;
const VAULT: &str = "vault-a";
const DAY: i64 = 24 * 60 * 60 * 1000;

struct Machine {
    id: String,
    store: Store,
    public: [u8; 32],
    private: [u8; 32],
    clock: Clock,
    ring: KeyRing,
}

fn ring() -> KeyRing {
    let mut ring = KeyRing::new();
    ring.insert(0, Zeroizing::new([7u8; 32]));
    ring
}

fn key() -> Key {
    seal::test_key()
}

fn machine(name: &str, seed: u8) -> Machine {
    let store = Store::open_in_memory().unwrap();
    store.apply_identity_schema_for_tests().unwrap();
    {
        let conn = store.conn().lock().unwrap();
        sync_capture::init(&conn).unwrap();
        log::ensure_collection(&conn, VAULT, sync_capture::KIND, NOW).unwrap();
        log::ensure_collection(&conn, "vault-b", sync_capture::KIND, NOW).unwrap();
    }
    for id in [VAULT, "vault-b"] {
        store.vault_add(&VaultInfoRow { id: id.into(), name: id.into(), agents: "all".into(), agent_ids: "[]".into(), position: 1, created_at: 1 }).ok();
    }
    let (public, private) = generate_lan_keypair([seed; 32]);
    Machine { id: name.to_string(), store, public, private, clock: Clock::new(name), ring: ring() }
}

fn parts(value: &str) -> Parts {
    Parts(BTreeMap::from([("value".to_string(), value.to_string())]))
}

fn entry(id: &str, label: &str, kind: &str, value: &str, tags: &str) -> VaultRow {
    VaultRow {
        id: id.into(),
        kind: kind.into(),
        label: label.into(),
        fields: "{\"service\":\"payments\"}".into(),
        tags: tags.into(),
        sealed: seal::seal(&key(), id, &parts(value)).unwrap(),
        created_at: 1,
        updated_at: 1,
        last_used_at: 0,
        vault_id: VAULT.into(),
    }
}

impl Machine {
    fn capture(&mut self, vault: &str, at: i64) -> sync_capture::Captured {
        let mut signer = Signer { machine: &self.id, private: &self.private, clock: &mut self.clock };
        capture(&self.store, &mut signer, vault, &self.ring, &key(), &Known(&[]), at).unwrap()
    }

    /// Changes an entry here as a person would.
    fn edit(&self, entry_id: &str, value: &str, tags: &str, at: i64) {
        let mut row = self.store.vault_get(entry_id).unwrap().unwrap();
        row.sealed = seal::seal(&key(), entry_id, &parts(value)).unwrap();
        row.tags = tags.into();
        row.updated_at = at;
        self.store.vault_update(&row).unwrap();
    }

    fn value(&self, entry_id: &str) -> Option<String> {
        let row = self.store.vault_get(entry_id).unwrap()?;
        seal::open(&key(), entry_id, &row.sealed).unwrap().get("value").map(str::to_string)
    }

    /// The entry here that has `link` as one of its ids.
    fn entry_of(&self, link: &str) -> Option<String> {
        self.store.vault_entry_of_link(link).unwrap()
    }

    fn link(&self, entry_id: &str) -> String {
        self.store.vault_link_primary(entry_id).unwrap().unwrap()
    }

    /// The versions the entry has here, newest first: state and whether it holds a value.
    fn versions(&self, entry_id: &str) -> Vec<(String, bool)> {
        let row = self.store.vault_get(entry_id).unwrap().unwrap();
        self.store.vault_versions(entry_id, row.created_at).unwrap().into_iter().map(|v| (v.state, !v.sealed.is_empty())).collect()
    }
}

fn pins(a: &Machine, b: &Machine) -> Pins {
    [(a.id.clone(), a.public), (b.id.clone(), b.public)].into_iter().collect()
}

/// Sends what `from` holds and `to` lacks, the way a transport would, and takes each record in.
fn ship(from: &Machine, to: &mut Machine, pins: &Pins, at: i64) -> Vec<Taken> {
    let vector: Vector = log::vector(&to.store.conn().lock().unwrap(), VAULT).unwrap();
    let mut records = log::since(&from.store.conn().lock().unwrap(), VAULT, &vector, 100).unwrap();
    let other: Vector = log::vector(&to.store.conn().lock().unwrap(), "vault-b").unwrap();
    records.extend(log::since(&from.store.conn().lock().unwrap(), "vault-b", &other, 100).unwrap());
    records.sort_by(|x, y| x.header.version.cmp(&y.header.version));
    let own = key();
    let taker = Taker { machine: &to.id, store: &to.store, ring: &to.ring, key: &own, profiles: &Known(&[]) };
    records.iter().map(|r| taker.receive(r, pins, &mut to.clock, at).unwrap()).collect()
}

/// What a sync round does first: takes again what was deferred in the last one, which settles the deletes that waited.
fn settle(to: &Machine, at: i64) -> Vec<(String, Result<Effect, String>)> {
    let own = key();
    Taker { machine: &to.id, store: &to.store, ring: &to.ring, key: &own, profiles: &Known(&[]) }.retake(VAULT, at).unwrap()
}

/// Two machines that both hold one entry, written on `a` and taken by `b`.
fn both_hold_one() -> (Machine, Machine, Pins, String, String) {
    let mut a = machine("a", 1);
    let mut b = machine("b", 2);
    let p = pins(&a, &b);
    a.store.vault_insert(&entry("entry-a", "Invoice provider key", "api-key", "sk_test_invented_0001", "[\"prod\"]")).unwrap();
    a.capture(VAULT, NOW);
    let taken = ship(&a, &mut b, &p, NOW + 5);
    assert_eq!(taken.len(), 1);
    let link = a.link("entry-a");
    let on_b = b.entry_of(&link).expect("b has the entry under the record's id");
    (a, b, p, "entry-a".to_string(), on_b)
}

#[test]
fn a_new_entry_is_made_here_with_the_record_s_id_and_is_not_written_back() {
    let (a, mut b, _p, _on_a, on_b) = both_hold_one();
    let row = b.store.vault_get(&on_b).unwrap().unwrap();
    assert_eq!((row.label.as_str(), row.kind.as_str(), row.vault_id.as_str()), ("Invoice provider key", "api-key", VAULT));
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_0001"), "the value is sealed under b's own key");
    assert_eq!(b.link(&on_b), a.link("entry-a"), "the entry has the id the record names, so a link made on a opens it on b");
    assert_ne!(on_b, "entry-a", "the entry's own id is made here");
    // Taking it was not a change made here: a capture finds nothing to write.
    assert_eq!(b.capture(VAULT, NOW + 20), sync_capture::Captured::default());
}

#[test]
fn a_change_that_follows_on_replaces_the_value_and_keeps_the_old_one_for_7_days() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    a.edit("entry-a", "sk_test_invented_0002", "[\"prod\",\"billing\"]", NOW + 100);
    a.capture(VAULT, NOW + 100);
    let taken = ship(&a, &mut b, &p, NOW + 110);
    assert_eq!(taken[0].outcome, Outcome::Applied);
    assert_eq!(taken[0].effect, Effect::Wrote { entry: on_b.clone() });
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_0002"));
    assert_eq!(b.store.vault_get(&on_b).unwrap().unwrap().tags, "[\"prod\",\"billing\"]");
    assert_eq!(b.versions(&on_b), [(PREVIOUS.to_string(), true)], "the value it replaced is kept");
    assert_eq!(b.capture(VAULT, NOW + 120), sync_capture::Captured::default());
    // A change that left the value as it was keeps no version.
    a.edit("entry-a", "sk_test_invented_0002", "[\"prod\"]", NOW + 200);
    a.capture(VAULT, NOW + 200);
    ship(&a, &mut b, &p, NOW + 210);
    assert_eq!(b.versions(&on_b).len(), 1);
}

#[test]
fn two_changes_made_apart_keep_both_values_and_every_machine_ends_on_the_same_one() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    a.edit("entry-a", "sk_test_invented_from_a", "[\"prod\",\"master\"]", NOW + 100);
    b.edit(&on_b, "sk_test_invented_from_b", "[\"prod\",\"person-only\"]", NOW + 200);
    a.capture(VAULT, NOW + 100);
    b.capture(VAULT, NOW + 200);
    let on_b_taken = ship(&a, &mut b, &p, NOW + 300);
    let on_a_taken = ship(&b, &mut a, &p, NOW + 300);
    assert_eq!(on_b_taken[0].outcome, Outcome::Conflict);
    assert_eq!(on_a_taken[0].outcome, Outcome::Conflict);
    // The later version, b's, is the entry's value on both machines.
    assert_eq!(a.value("entry-a").as_deref(), Some("sk_test_invented_from_b"));
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_from_b"));
    // The other is kept on each, not pruned after 7 days, and says where it was made.
    let (kept_a, kept_b) = (a.versions("entry-a"), b.versions(&on_b));
    assert_eq!(kept_a, [(format!("{KEPT_PREFIX}changed on a at the same time"), true)]);
    assert_eq!(kept_b, [(format!("{KEPT_PREFIX}changed on a at the same time"), true)]);
    assert_eq!(on_a_taken[0].kept.as_deref(), Some("changed on a at the same time"));
    // Only tags are merged, and only those that ask the person more.
    for (m, id) in [(&a, "entry-a"), (&b, on_b.as_str())] {
        let tags: Vec<String> = serde_json::from_str(&m.store.vault_get(id).unwrap().unwrap().tags).unwrap();
        assert!(["prod", "master", "person-only"].iter().all(|t| tags.iter().any(|x| x == t)), "tags on {}: {tags:?}", m.id);
    }
    // Neither side's taking is written back as a change of the entry: each sends the tag it added, on its own.
    assert_eq!(a.capture(VAULT, NOW + 400), sync_capture::Captured { written: 1, ..Default::default() });
    assert_eq!(b.capture(VAULT, NOW + 400), sync_capture::Captured { written: 1, ..Default::default() });
    ship(&b, &mut a, &p, NOW + 410);
    assert_eq!(a.capture(VAULT, NOW + 420), sync_capture::Captured::default());
    assert_eq!(b.capture(VAULT, NOW + 420), sync_capture::Captured::default());
    // A month later the value that lost is still there, and the person can put it back.
    b.store.vault_versions_prune(NOW + 30 * DAY, KEPT_PREFIX, versions::SENT).unwrap();
    assert_eq!(b.versions(&on_b).len(), 1);
    let seq = b.store.vault_versions(&on_b, 1).unwrap()[0].seq;
    versions::restore(&b.store, &on_b, seq).unwrap();
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_from_a"));
}

#[test]
fn a_change_written_here_before_an_arrived_one_is_taken_stays_and_the_other_is_kept_beside_it() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    b.edit(&on_b, "sk_test_invented_from_b", "[\"prod\"]", NOW + 100);
    b.capture(VAULT, NOW + 100);
    a.edit("entry-a", "sk_test_invented_from_a", "[\"prod\"]", NOW + 150);
    // b's record reaches a's log, as a round brings it, and a's next pass writes a's edit before taking it.
    let vector = log::vector(&a.store.conn().lock().unwrap(), VAULT).unwrap();
    let records = log::since(&b.store.conn().lock().unwrap(), VAULT, &vector, 100).unwrap();
    {
        let conn = a.store.conn().lock().unwrap();
        VaultSource.with(&conn, &mut |adapter| {
            for r in &records {
                log::apply_remote(&conn, r, &p, &mut a.clock, NOW + 200, adapter).unwrap();
            }
        });
    }
    a.capture(VAULT, NOW + 210);
    let own = key();
    Taker { machine: &a.id, store: &a.store, ring: &a.ring, key: &own, profiles: &Known(&[]) }.take_arrived(VAULT, NOW + 220).unwrap();
    assert_eq!(a.value("entry-a").as_deref(), Some("sk_test_invented_from_a"));
    assert_eq!(a.versions("entry-a"), [(format!("{KEPT_PREFIX}changed on b at the same time"), true)]);
    ship(&a, &mut b, &p, NOW + 300);
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_from_a"), "both end on one value");
    assert_eq!(b.versions(&on_b), [(format!("{KEPT_PREFIX}changed on b at the same time"), true)], "and b keeps its own beside it");
}

#[test]
fn a_delete_removes_the_entry_with_its_versions_and_a_second_delete_changes_nothing() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    a.edit("entry-a", "sk_test_invented_0002", "[\"prod\"]", NOW + 100);
    a.capture(VAULT, NOW + 100);
    ship(&a, &mut b, &p, NOW + 110);
    assert_eq!(b.versions(&on_b).len(), 1);
    let link = a.link("entry-a");
    a.store.vault_delete("entry-a").unwrap();
    a.capture(VAULT, NOW + 200);
    let taken = ship(&a, &mut b, &p, NOW + 210);
    // The delete waits one round, in case the entry moved to another Vault: the next round's start takes it.
    assert!(matches!(&taken[0].effect, Effect::Deferred(why) if why.contains("moved")), "{taken:?}");
    assert!(b.store.vault_get(&on_b).unwrap().is_some());
    assert!(matches!(&settle(&b, NOW + 220)[..], [(_, Ok(Effect::Deleted { entry }))] if *entry == on_b));
    assert!(b.store.vault_get(&on_b).unwrap().is_none());
    assert!(b.store.vault_versions(&on_b, 1).unwrap().is_empty());
    assert_eq!(b.entry_of(&link), None);
    // Its id is retired here: no other entry is given it.
    assert!(b.store.vault_link_retired(&link).unwrap());
    assert_eq!(b.capture(VAULT, NOW + 300), sync_capture::Captured::default(), "b does not end a record that is already ended");
}

#[test]
fn a_delete_sets_aside_an_entry_that_has_a_value_only_this_machine_holds() {
    let states = [versions::SENT.to_string(), versions::INTERRUPTED.to_string(), versions::OVERTAKEN.to_string(), versions::failed_at(2), format!("{KEPT_PREFIX}changed on a")];
    for state in states {
        let (mut a, mut b, p, _, on_b) = both_hold_one();
        let row = b.store.vault_get(&on_b).unwrap().unwrap();
        let beside = VaultVersionRow { seq: 0, entry_id: on_b.clone(), entry_created_at: row.created_at, sealed: row.sealed.clone(), replaced_at: NOW + 50, replaced_by: "you".into(), how: "password change".into(), state: state.clone() };
        b.store.vault_version_add(&beside).unwrap();
        a.store.vault_delete("entry-a").unwrap();
        a.capture(VAULT, NOW + 100);
        ship(&a, &mut b, &p, NOW + 110);
        assert!(matches!(&settle(&b, NOW + 200)[..], [(_, Ok(Effect::Deleted { .. }))]), "{state}");
        assert!(crate::backend::vault::tidy::is_set_aside(&b.store, &on_b).unwrap(), "{state}");
        assert_eq!(b.store.vault_versions(&on_b, row.created_at).unwrap().len(), 1, "{state}");
    }
}

#[test]
fn a_change_made_after_a_delete_brings_the_entry_back_and_keeps_the_delete() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    let link = a.link("entry-a");
    // b deletes it, and a, not having heard, changes it later.
    b.store.vault_delete(&on_b).unwrap();
    b.capture(VAULT, NOW + 100);
    a.edit("entry-a", "sk_test_invented_changed_later", "[\"prod\"]", NOW + 200);
    a.capture(VAULT, NOW + 200);
    let taken = ship(&a, &mut b, &p, NOW + 300);
    assert_eq!(taken[0].outcome, Outcome::Conflict);
    let back = b.entry_of(&link).expect("the entry is back under the id the record names");
    assert_eq!(b.value(&back).as_deref(), Some("sk_test_invented_changed_later"));
    assert_eq!(b.versions(&back), [(format!("{KEPT_PREFIX}deleted on b while it was changed elsewhere"), false)], "the delete is kept, and holds no value");
    // A delete that holds no value is not something to put back.
    let seq = b.store.vault_versions(&back, 1).unwrap()[0].seq;
    assert!(versions::restore(&b.store, &back, seq).is_err());
    // And a, which took the delete, ends on the same entry: the change is later, so it is current there as well.
    ship(&b, &mut a, &p, NOW + 310);
    assert_eq!(a.value("entry-a").as_deref(), Some("sk_test_invented_changed_later"));
}

#[test]
fn a_change_that_beats_a_delete_has_its_own_tags_on_both_machines() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    let link = a.link("entry-a");
    // b deletes it, and a, not having heard, changes it later and adds a tag.
    b.store.vault_delete(&on_b).unwrap();
    b.capture(VAULT, NOW + 100);
    a.edit("entry-a", "sk_test_invented_changed_later", "[\"prod\",\"billing\"]", NOW + 200);
    a.capture(VAULT, NOW + 200);
    ship(&a, &mut b, &p, NOW + 300);
    let back = b.entry_of(&link).expect("the entry is back");
    ship(&b, &mut a, &p, NOW + 310);
    let tags = |m: &Machine, id: &str| m.store.vault_get(id).unwrap().unwrap().tags;
    assert_eq!(tags(&b, &back), "[\"prod\",\"billing\"]", "the tags of the change that came back");
    assert_eq!(tags(&a, "entry-a"), tags(&b, &back), "both machines agree");
}

#[test]
fn a_delete_made_apart_from_a_change_does_not_end_the_entry_on_either_machine() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    // a changes it, and b, not having heard, deletes it later.
    a.edit("entry-a", "sk_test_invented_changed_first", "[\"prod\"]", NOW + 100);
    a.capture(VAULT, NOW + 100);
    b.store.vault_delete(&on_b).unwrap();
    b.capture(VAULT, NOW + 200);
    let link = a.link("entry-a");
    // The delete is later by the clock but had not seen the change, so it removes only what it had seen: b takes a's change and the
    // entry is back there, and a keeps the entry when it takes the delete.
    ship(&a, &mut b, &p, NOW + 300);
    assert!(b.entry_of(&link).is_some(), "the change is not lost to a delete that had not seen it");
    ship(&b, &mut a, &p, NOW + 310);
    settle(&a, NOW + 320);
    assert!(a.store.vault_get("entry-a").unwrap().is_some(), "the entry stays on the machine that changed it");
}

#[test]
fn a_delete_does_not_take_an_entry_that_moved_to_another_vault() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    assert!(a.store.vault_move_entry("entry-a", "vault-b").unwrap());
    a.capture("vault-b", NOW + 100);
    let taken = ship(&a, &mut b, &p, NOW + 200);
    // The record in the new Vault moves b's entry, and the old Vault's tombstone, whichever came first, leaves it.
    assert!(taken.iter().all(|t| !matches!(t.effect, Effect::Deleted { .. })), "{taken:?}");
    let row = b.store.vault_get(&on_b).unwrap().expect("the entry is still on b");
    assert_eq!(row.vault_id, "vault-b");
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_0001"));
}

/// `from`'s records reach `to`'s log, as a round brings them, and are not taken yet.
fn arrive(from: &Machine, to: &mut Machine, pins: &Pins, at: i64) {
    let vector = log::vector(&to.store.conn().lock().unwrap(), VAULT).unwrap();
    let records = log::since(&from.store.conn().lock().unwrap(), VAULT, &vector, 100).unwrap();
    let conn = to.store.conn().lock().unwrap();
    VaultSource.with(&conn, &mut |adapter| {
        for r in &records {
            log::apply_remote(&conn, r, pins, &mut to.clock, at, adapter).unwrap();
        }
    });
}

#[test]
fn a_move_to_a_vault_that_is_not_shared_leaves_a_change_that_was_not_taken_yet() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    b.edit(&on_b, "sk_test_invented_from_b", "[\"prod\"]", NOW + 100);
    b.capture(VAULT, NOW + 100);
    arrive(&b, &mut a, &p, NOW + 150);
    assert!(a.store.vault_move_entry("entry-a", "vault-b").unwrap());
    sync_capture::moved_to(&a.store, "entry-a", "vault-b", true).unwrap();
    assert_eq!(a.capture(VAULT, NOW + 200).tombstoned, 1);
    ship(&a, &mut b, &p, NOW + 300);
    settle(&b, NOW + 310);
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_from_b"), "the change stays where it was made");
}

#[test]
fn a_move_to_a_shared_vault_does_not_end_the_old_record_over_a_change_not_taken_yet() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    let link = a.link("entry-a");
    b.edit(&on_b, "sk_test_invented_from_b", "[\"prod\"]", NOW + 100);
    b.capture(VAULT, NOW + 100);
    arrive(&b, &mut a, &p, NOW + 150);
    let current = |m: &Machine| log::current(&m.store.conn().lock().unwrap(), VAULT, &link).unwrap().unwrap().header;
    let change = current(&a).version;
    assert!(a.store.vault_move_entry("entry-a", "vault-b").unwrap());
    assert_eq!(a.capture("vault-b", NOW + 200).tombstoned, 1);
    let end = current(&a);
    assert!(end.tombstone);
    assert_ne!(end.base, Some(change), "the end does not say it replaced the change");
}

#[test]
fn a_rotation_started_while_a_delete_waited_is_not_deleted_with_the_entry() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    a.store.vault_delete("entry-a").unwrap();
    a.capture(VAULT, NOW + 100);
    let taken = ship(&a, &mut b, &p, NOW + 110);
    assert!(matches!(&taken[0].effect, Effect::Deferred(_)), "{taken:?}");
    // A rotation starts here before the next round: its new value waits beside the entry.
    let row = b.store.vault_get(&on_b).unwrap().unwrap();
    let pending = VaultVersionRow { seq: 0, entry_id: on_b.clone(), entry_created_at: row.created_at, sealed: row.sealed.clone(), replaced_at: NOW + 150, replaced_by: "you".into(), how: "rotation".into(), state: versions::PENDING.into() };
    b.store.vault_version_add(&pending).unwrap();
    let again = settle(&b, NOW + 200);
    assert!(matches!(&again[..], [(_, Ok(Effect::Wrote { .. }))]), "{again:?}");
    assert!(b.store.vault_get(&on_b).unwrap().is_some(), "the entry and its pending value stay");
    // The delete holds no value, so there is nothing in it to put back: the flag is false, as for any kept delete.
    assert!(b.versions(&on_b).iter().any(|(s, v)| s == &format!("{KEPT_PREFIX}deleted on a while this was being rotated") && !*v), "{:?}", b.versions(&on_b));
}

#[test]
fn the_new_vaults_record_taken_before_the_old_vaults_history_keeps_the_entry_in_the_new_vault() {
    let mut a = machine("a", 1);
    let mut c = machine("c", 3);
    let p = pins(&a, &c);
    a.store.vault_insert(&entry("entry-a", "Invoice provider key", "api-key", "sk_test_invented_0001", "[]")).unwrap();
    a.capture(VAULT, NOW);
    a.edit("entry-a", "sk_test_invented_moved", "[]", NOW + 50);
    a.store.vault_move_entry("entry-a", "vault-b").unwrap();
    a.capture(VAULT, NOW + 100);
    a.capture("vault-b", NOW + 100);
    // A machine that is new: it takes the new Vault first, then the old Vault's whole history (a live record, then the tombstone).
    let own = key();
    let taker = Taker { machine: &c.id, store: &c.store, ring: &c.ring, key: &own, profiles: &Known(&[]) };
    let all = |vault: &str| log::since(&a.store.conn().lock().unwrap(), vault, &Vector::default(), 100).unwrap();
    for rec in all("vault-b").iter().chain(all(VAULT).iter()) {
        taker.receive(rec, &p, &mut c.clock, NOW + 200).unwrap();
    }
    let on_c = c.entry_of(&a.link("entry-a")).expect("the entry is on c");
    let row = c.store.vault_get(&on_c).unwrap().unwrap();
    assert_eq!(row.vault_id, "vault-b", "the old Vault's earlier record does not move it back");
    assert_eq!(c.value(&on_c).as_deref(), Some("sk_test_invented_moved"), "nor does it put the older value back");
    assert_eq!(settle(&c, NOW + 300).len(), 0);
}

#[test]
fn the_old_vaults_tombstone_taken_before_the_new_vaults_record_does_not_delete_the_entry() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    // A kept earlier value the entry has on b: a delete and a re-make would lose it.
    let held = b.store.vault_get(&on_b).unwrap().unwrap();
    let earlier = VaultVersionRow { seq: 0, entry_id: on_b.clone(), entry_created_at: held.created_at, sealed: held.sealed.clone(), replaced_at: NOW + 90, replaced_by: "you".into(), how: "edit".into(), state: "kept".into() };
    b.store.vault_version_add(&earlier).unwrap();
    a.store.vault_move_entry("entry-a", "vault-b").unwrap();
    a.capture(VAULT, NOW + 100);
    a.capture("vault-b", NOW + 100);
    let own = key();
    let taker = Taker { machine: &b.id, store: &b.store, ring: &b.ring, key: &own, profiles: &Known(&[]) };
    let first = |vault: &str| log::since(&a.store.conn().lock().unwrap(), vault, &Vector::default(), 100).unwrap();
    // The old Vault's tombstone comes first, on its own.
    let old = first(VAULT);
    let tomb = old.iter().find(|r| r.header.tombstone).expect("the old Vault ends the record");
    let taken = taker.receive(tomb, &p, &mut b.clock, NOW + 200).unwrap();
    assert!(matches!(taken.effect, Effect::Deferred(_)), "{taken:?}");
    assert_eq!(b.store.vault_get(&on_b).unwrap().unwrap().vault_id, VAULT, "still there");
    // Then the new Vault's record: it moves the same entry.
    for rec in first("vault-b") {
        taker.receive(&rec, &p, &mut b.clock, NOW + 210).unwrap();
    }
    let row = b.store.vault_get(&on_b).unwrap().expect("the entry is the same one, not made again");
    assert_eq!(row.vault_id, "vault-b");
    assert_eq!(b.versions(&on_b).len(), 1, "its kept value is still there");
    // The next round takes the delete again, and finds the entry in another Vault: nothing is deleted.
    let again = taker.retake(VAULT, NOW + 300).unwrap();
    assert!(matches!(&again[..], [(_, Ok(Effect::None))]), "{again:?}");
    assert!(b.store.vault_get(&on_b).unwrap().is_some());
}

#[test]
fn a_rotation_waiting_here_is_not_overwritten_and_the_change_waits_beside_it() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    let row = b.store.vault_get(&on_b).unwrap().unwrap();
    b.store
        .vault_version_add(&VaultVersionRow {
            seq: 0,
            entry_id: on_b.clone(),
            entry_created_at: row.created_at,
            sealed: row.sealed.clone(),
            replaced_at: NOW + 150,
            replaced_by: "you".into(),
            how: "rotation".into(),
            state: versions::PENDING.into(),
        })
        .unwrap();
    a.edit("entry-a", "sk_test_invented_changed_apart", "[\"prod\"]", NOW + 100);
    a.capture(VAULT, NOW + 100);
    let taken = ship(&a, &mut b, &p, NOW + 200);
    assert_eq!(taken[0].kept.as_deref(), Some("changed on a while this was being rotated"));
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_0001"), "the entry still holds the value being rotated");
    assert!(b.versions(&on_b).iter().any(|(s, v)| s == &format!("{KEPT_PREFIX}changed on a while this was being rotated") && *v));
}

#[test]
fn a_change_here_that_is_in_no_log_yet_is_kept_when_a_record_replaces_the_entry() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    a.edit("entry-a", "sk_test_invented_from_a", "[\"prod\"]", NOW + 100);
    a.capture(VAULT, NOW + 100);
    b.edit(&on_b, "sk_test_invented_from_b", "[\"prod\"]", NOW + 150);
    ship(&a, &mut b, &p, NOW + 200);
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_from_a"));
    assert_eq!(b.versions(&on_b), [(format!("{KEPT_PREFIX}changed on b at the same time"), true)], "kept for good, not for 7 days");
}

#[test]
fn a_delete_does_not_take_a_change_here_that_is_in_no_log_yet() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    a.store.vault_delete("entry-a").unwrap();
    a.capture(VAULT, NOW + 100);
    b.edit(&on_b, "sk_test_invented_from_b", "[\"prod\"]", NOW + 150);
    ship(&a, &mut b, &p, NOW + 200);
    settle(&b, NOW + 210);
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_from_b"), "the entry stays");
    assert_eq!(b.capture(VAULT, NOW + 220).written, 1, "and is written again");
}

#[test]
fn a_kind_this_machine_does_not_know_is_not_taken() {
    let mut a = machine("a", 1);
    let mut b = machine("b", 2);
    let p = pins(&a, &b);
    a.store.vault_insert(&entry("odd", "From a newer version", "hologram", "x", "[]")).unwrap();
    a.capture(VAULT, NOW);
    let taken = ship(&a, &mut b, &p, NOW + 5);
    assert!(matches!(&taken[0].effect, Effect::Deferred(why) if why.contains("hologram")), "{taken:?}");
    assert!(b.store.vault_list().unwrap().is_empty());
    // The log holds it, so it is not sent again: it stays noted, and a retake (after an upgrade) tries it again.
    let again = Taker { machine: &b.id, store: &b.store, ring: &b.ring, key: &key(), profiles: &Known(&[]) }.retake(VAULT, NOW + 10).unwrap();
    assert!(matches!(&again[..], [(_, Ok(Effect::Deferred(_)))]), "{again:?}");
    // One more round's retake is nothing to tell of yet; after a few it is counted for the pane.
    assert_eq!(sync_capture::stuck(&b.store.conn().lock().unwrap(), VAULT), 0);
    for at in 1..sync_capture::STUCK_AFTER {
        Taker { machine: &b.id, store: &b.store, ring: &b.ring, key: &key(), profiles: &Known(&[]) }.retake(VAULT, NOW + 10 + i64::from(at)).unwrap();
    }
    assert_eq!(sync_capture::stuck(&b.store.conn().lock().unwrap(), VAULT), 1);
}

#[test]
fn a_record_the_store_could_not_take_is_taken_again_from_the_log_by_retake() {
    let mut a = machine("a", 1);
    let mut b = machine("b", 2);
    let p = pins(&a, &b);
    a.store.vault_insert(&entry("entry-a", "Invoice provider key", "api-key", "sk_test_invented_0001", "[]")).unwrap();
    a.capture(VAULT, NOW);
    // b has no key for the record's epoch yet: the layer holds the record, and the store cannot open it.
    let vector: Vector = log::vector(&b.store.conn().lock().unwrap(), VAULT).unwrap();
    let records = log::since(&a.store.conn().lock().unwrap(), VAULT, &vector, 100).unwrap();
    let (own, none) = (key(), KeyRing::new());
    let blind = Taker { machine: &b.id, store: &b.store, ring: &none, key: &own, profiles: &Known(&[]) };
    let failed: Vec<_> = records.iter().map(|r| blind.receive(r, &p, &mut b.clock, NOW + 5)).collect();
    assert!(failed.iter().all(|r| r.as_ref().is_err_and(|e| e.contains("no key for epoch") && e.contains("retake"))), "{failed:?}");
    assert!(b.store.vault_list().unwrap().is_empty());
    // A resend finds nothing to send: the log has the record. The key comes, and the retake takes it.
    assert!(ship(&a, &mut b, &p, NOW + 6).is_empty());
    let sighted = Taker { machine: &b.id, store: &b.store, ring: &b.ring, key: &own, profiles: &Known(&[]) };
    let again = sighted.retake(VAULT, NOW + 10).unwrap();
    assert!(matches!(&again[..], [(_, Ok(Effect::Wrote { .. }))]), "{again:?}");
    let on_b = b.entry_of(&a.link("entry-a")).expect("the entry is taken");
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_0001"));
    // Taken once: nothing is left to retake.
    assert!(sighted.retake(VAULT, NOW + 20).unwrap().is_empty());
}

#[test]
fn a_conflict_won_by_a_record_that_could_not_be_taken_is_kept_as_a_conflict_when_retaken() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    // Changed apart: a's change is the later one, so it wins on b, and what b held is kept.
    b.edit(&on_b, "sk_test_invented_from_b", "[\"prod\",\"master\"]", NOW + 100);
    a.edit("entry-a", "sk_test_invented_from_a", "[\"prod\",\"a\"]", NOW + 200);
    b.capture(VAULT, NOW + 100);
    a.capture(VAULT, NOW + 200);
    let vector: Vector = log::vector(&b.store.conn().lock().unwrap(), VAULT).unwrap();
    let records = log::since(&a.store.conn().lock().unwrap(), VAULT, &vector, 100).unwrap();
    let (own, none) = (key(), KeyRing::new());
    let blind = Taker { machine: &b.id, store: &b.store, ring: &none, key: &own, profiles: &Known(&[]) };
    assert!(records.iter().all(|r| blind.receive(r, &p, &mut b.clock, NOW + 300).is_err()));
    // The retake takes it as the conflict it was: the value b held is kept for good, not for 7 days, and so is its "master".
    let again = settle(&b, NOW + 400);
    assert!(matches!(&again[..], [(_, Ok(Effect::Wrote { .. }))]), "{again:?}");
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_from_a"));
    assert_eq!(b.versions(&on_b), [(format!("{KEPT_PREFIX}changed on b at the same time"), true)]);
    let tags: Vec<String> = serde_json::from_str(&b.store.vault_get(&on_b).unwrap().unwrap().tags).unwrap();
    assert!(["prod", "a", "master"].iter().all(|x| tags.iter().any(|t| t == x)), "{tags:?}");
}

#[test]
fn a_label_edited_here_between_the_read_and_the_write_is_not_overwritten() {
    let (_a, b, _p, _, on_b) = both_hold_one();
    let read = b.store.vault_get(&on_b).unwrap().unwrap();
    // A change made here after the read that touches neither the value nor the time of change.
    let mut edited = read.clone();
    edited.label = "Renamed here".into();
    b.store.vault_update(&edited).unwrap();
    let mut next = read.clone();
    next.tags = "[\"from-the-record\"]".into();
    let write = TakeWrite { row: &next, was: Some(&read), primary: None, aliases: &[], revive: None, kept: &[] };
    assert!(!b.store.vault_take_write(&write).unwrap(), "the write sees that the entry is no longer as it was read");
    let now = b.store.vault_get(&on_b).unwrap().unwrap();
    assert_eq!((now.label.as_str(), now.tags.as_str()), ("Renamed here", read.tags.as_str()));
}

#[test]
fn what_is_kept_to_the_machine_is_not_replaced_by_a_record() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    // The agents b shares the entry with, and when it was last used there, are b's own.
    b.store.vault_set_fields(&on_b, "{\"service\":\"payments\",\"shared\":\"agent-x\"}").unwrap();
    b.run_last_used(&on_b, 4242);
    b.capture(VAULT, NOW + 50);
    a.edit("entry-a", "sk_test_invented_0003", "[\"prod\"]", NOW + 100);
    a.capture(VAULT, NOW + 100);
    ship(&a, &mut b, &p, NOW + 110);
    let after = b.store.vault_get(&on_b).unwrap().unwrap();
    assert!(after.fields.contains("agent-x"), "{}", after.fields);
    assert_eq!(after.last_used_at, 4242);
}

impl Machine {
    fn run_last_used(&self, entry_id: &str, at: i64) {
        self.store.vault_run_sql_for_tests(&format!("UPDATE db_vault_entries SET last_used_at = {at} WHERE id = '{entry_id}'"));
    }
}

/// Writes `body`, sealed for the place the record will have, as the machine's own record.
fn write_sealed<T: serde::Serialize>(m: &mut Machine, record: &str, body: &T, at: i64) {
    let bytes = serde_json::to_vec(body).unwrap();
    let mut signer = Signer { machine: &m.id, private: &m.private, clock: &mut m.clock };
    let conn = m.store.conn().lock().unwrap();
    log::append_local_with(&conn, &mut signer, VAULT, record, false, at, sync_capture::sealer(&m.ring, &bytes)).unwrap();
}

fn line(label: &str) -> ActivityBody {
    ActivityBody {
        at: NOW,
        entry_id: "entry-a".into(),
        entry_label: label.into(),
        actor: "you".into(),
        action: "used".into(),
        target: "example.com".into(),
        outcome: "done".into(),
        version: 1,
        actor_kind: "person".into(),
        host: "a".into(),
        reason: String::new(),
        refs: String::new(),
    }
}

#[test]
fn an_activity_line_from_another_machine_is_added_once_beside_this_machine_s_own() {
    let mut a = machine("a", 1);
    let mut b = machine("b", 2);
    let p = pins(&a, &b);
    write_sealed(&mut a, &sync_activity::record_id("a", 1), &line("Invoice provider key"), NOW);
    let taken = ship(&a, &mut b, &p, NOW + 5);
    assert_eq!(taken[0].effect, Effect::Line { machine: "a".into(), seq: 1 });
    let shown = b.store.vault_activity_remote_list(10).unwrap();
    assert_eq!(shown.len(), 1);
    assert_eq!((shown[0].0.as_str(), shown[0].1.seq, shown[0].1.entry_label.as_str()), ("a", 1, "Invoice provider key"));
    // Sent again, it is the same line: the layer holds it, and nothing is added.
    let again = ship(&a, &mut b, &p, NOW + 10);
    assert!(again.is_empty());
    assert_eq!(b.store.vault_activity_remote_list(10).unwrap().len(), 1);
}

#[test]
fn an_activity_line_named_for_another_machine_or_ended_is_not_taken() {
    let mut a = machine("a", 1);
    let mut b = machine("b", 2);
    let p = pins(&a, &b);
    // a makes a line that says machine b made it.
    write_sealed(&mut a, &sync_activity::record_id("b", 1), &line("Forged"), NOW);
    let taken = ship(&a, &mut b, &p, NOW + 5);
    assert!(matches!(&taken[0].effect, Effect::Skipped(why) if why.contains("another machine")), "{taken:?}");
    assert!(b.store.vault_activity_remote_list(10).unwrap().is_empty());
}

#[test]
fn a_grant_that_is_not_its_entry_s_and_site_s_or_a_record_that_is_not_an_entry_s_is_kept_in_the_log_and_not_taken_into_the_store() {
    let mut a = machine("a", 1);
    let mut b = machine("b", 2);
    let p = pins(&a, &b);
    // A grant record whose id is not the one its entry and site make.
    let grant = format!("g-{}", "0123456789abcdef0123456789abcdef");
    write_sealed(&mut a, &grant, &sync_grant::GrantBody::new("entry-a", "https://example.com", NOW, 1), NOW);
    write_sealed(&mut a, "plain-name", &serde_json::json!({ "label": "Not an entry" }), NOW + 1);
    let taken = ship(&a, &mut b, &p, NOW + 5);
    assert_eq!(taken.len(), 2);
    assert!(taken.iter().all(|t| matches!(t.effect, Effect::Skipped(_))), "{taken:?}");
    assert!(b.store.vault_list().unwrap().is_empty());
    // The layer still holds both, so the other members get them from here.
    let conn = b.store.conn().lock().unwrap();
    assert!(log::current(&conn, VAULT, &grant).unwrap().is_some());
}

const P_A: &str = "e_0000000000000001";
const P_B: &str = "e_0000000000000002";

/// Two machines that hold the same entry under different link ids, and b knows a's as its alias (as when the person has said
/// the two are one entry). The ids are picked so that a's is the smaller. Each has written its own record.
fn diverged(value_on_b: &str) -> (Machine, Machine, Pins) {
    let mut a = machine("a", 1);
    let mut b = machine("b", 2);
    let p = pins(&a, &b);
    a.store.vault_insert(&entry("entry-a", "Invoice provider key", "api-key", "sk_test_invented_0001", "[\"prod\"]")).unwrap();
    b.store.vault_insert(&entry("entry-b", "Invoice provider key", "api-key", value_on_b, "[\"prod\"]")).unwrap();
    a.store.vault_link_id_assign("entry-a", P_A).unwrap();
    b.store.vault_link_id_assign("entry-b", P_B).unwrap();
    b.store.vault_links_set("entry-b", Some(P_B), &[P_A.to_string()]).unwrap();
    a.capture(VAULT, NOW);
    b.capture(VAULT, NOW + 1);
    (a, b, p)
}

#[test]
fn an_entry_with_two_ids_is_followed_under_the_smaller_one_and_the_larger_record_is_ended() {
    let (mut a, mut b, p) = diverged("sk_test_invented_0001");
    // b's record is the larger: a does not take it, but learns its id, so a link made on b opens the entry.
    let on_a = ship(&b, &mut a, &p, NOW + 10);
    assert!(matches!(&on_a[0].effect, Effect::Skipped(why) if why.contains("smaller id")), "{on_a:?}");
    assert_eq!(a.entry_of(P_B).as_deref(), Some("entry-a"));
    assert_eq!(a.store.vault_list().unwrap().len(), 1);
    // b takes a's record, which it holds as an alias: it follows that record from now on.
    let on_b = ship(&a, &mut b, &p, NOW + 20);
    assert_eq!(on_b[0].effect, Effect::Wrote { entry: "entry-b".into() });
    assert_eq!(b.store.vault_list().unwrap().len(), 1, "one entry, not two");
    assert_eq!(b.capture(VAULT, NOW + 30), sync_capture::Captured { tombstoned: 1, ..Default::default() }, "its own record is ended");
    // The end of the larger record does not delete the entry on a, which follows the smaller.
    let ended = ship(&b, &mut a, &p, NOW + 40);
    assert_eq!(ended[0].effect, Effect::None);
    assert!(a.store.vault_get("entry-a").unwrap().is_some());
    // An edit on either end is taken by the other, as one record.
    a.edit("entry-a", "sk_test_invented_0002", "[\"prod\"]", NOW + 100);
    a.capture(VAULT, NOW + 100);
    ship(&a, &mut b, &p, NOW + 110);
    assert_eq!(b.value("entry-b").as_deref(), Some("sk_test_invented_0002"));
    b.edit("entry-b", "sk_test_invented_0003", "[\"prod\"]", NOW + 200);
    b.capture(VAULT, NOW + 200);
    ship(&b, &mut a, &p, NOW + 210);
    assert_eq!(a.value("entry-a").as_deref(), Some("sk_test_invented_0003"));
}

#[test]
fn a_delete_made_under_the_followed_record_ends_the_entry_on_both_machines() {
    let (mut a, mut b, p) = diverged("sk_test_invented_0001");
    ship(&b, &mut a, &p, NOW + 10);
    ship(&a, &mut b, &p, NOW + 20);
    b.capture(VAULT, NOW + 30);
    ship(&b, &mut a, &p, NOW + 40);
    a.store.vault_delete("entry-a").unwrap();
    a.capture(VAULT, NOW + 100);
    // A delete in a Vault waits one round, in case the entry moved: the next round deletes it.
    let on_b = ship(&a, &mut b, &p, NOW + 110);
    assert!(matches!(on_b.last().unwrap().effect, Effect::Deferred(_)), "{on_b:?}");
    let settled = settle(&b, NOW + 120);
    assert_eq!(settled.last().unwrap().1, Ok(Effect::Deleted { entry: "entry-b".into() }));
    assert!(b.store.vault_list().unwrap().is_empty());
}

#[test]
fn what_this_machine_held_under_its_larger_record_is_kept_beside_the_smaller_one() {
    let (mut a, mut b, p) = diverged("sk_test_invented_only_on_b");
    ship(&b, &mut a, &p, NOW + 10);
    let on_b = ship(&a, &mut b, &p, NOW + 20);
    assert_eq!(b.value("entry-b").as_deref(), Some("sk_test_invented_0001"), "the smaller record's value is current");
    let kept = b.versions("entry-b");
    assert_eq!(kept, [(format!("{KEPT_PREFIX}changed on b at the same time"), true)], "b's own value is still there");
    assert_eq!(b.capture(VAULT, NOW + 30).written, 0, "and taking it is not a change to write back");
}

const SITE: &str = "https://billing.example.com";

/// Sends what `from` holds and `to` lacks, the records `first` made before all the others (each machine's own in order, as
/// the layer requires).
fn ship_first_from(from: &Machine, to: &mut Machine, pins: &Pins, first: &str, at: i64) -> Vec<Taken> {
    let vector: Vector = log::vector(&to.store.conn().lock().unwrap(), VAULT).unwrap();
    let mut records = log::since(&from.store.conn().lock().unwrap(), VAULT, &vector, 100).unwrap();
    records.sort_by(|x, y| (x.header.origin != first, &x.header.version).cmp(&(y.header.origin != first, &y.header.version)));
    let own = key();
    let taker = Taker { machine: &to.id, store: &to.store, ring: &to.ring, key: &own, profiles: &Known(&[]) };
    records.iter().map(|r| taker.receive(r, pins, &mut to.clock, at).unwrap()).collect()
}

#[test]
fn a_grant_that_comes_before_its_entry_waits_and_is_made_when_the_entry_is_taken() {
    // a makes the entry; c takes it and grants a site; b gets c's records, the grant among them, before a's entry.
    let mut a = machine("a", 1);
    let mut b = machine("b", 2);
    let mut c = machine("c", 3);
    let p: Pins = [(a.id.clone(), a.public), (b.id.clone(), b.public), (c.id.clone(), c.public)].into_iter().collect();
    a.store.vault_insert(&entry("entry-a", "Invoice provider key", "api-key", "sk_test_invented_0001", "[]")).unwrap();
    a.capture(VAULT, NOW);
    ship(&a, &mut c, &p, NOW + 5);
    let on_c = c.entry_of(&a.link("entry-a")).unwrap();
    c.store.vault_grant_add(&on_c, SITE, NOW + 6, 1).unwrap();
    c.capture(VAULT, NOW + 7);
    let taken = ship_first_from(&c, &mut b, &p, "c", NOW + 10);
    assert!(taken.iter().any(|t| matches!(&t.effect, Effect::Skipped(why) if why.contains("waits"))), "{taken:?}");
    let on_b = b.entry_of(&a.link("entry-a")).expect("the entry came after the grant");
    assert!(b.store.vault_grant_check(&on_b, SITE).unwrap(), "the grant is made once the entry is here");
}

#[test]
fn a_grant_made_for_another_entry_of_the_same_name_is_not_made_here() {
    let mut a = machine("a", 1);
    let mut b = machine("b", 2);
    let p = pins(&a, &b);
    a.store.vault_insert(&entry("entry-a", "Invoice provider key", "api-key", "sk_test_invented_0001", "[]")).unwrap();
    a.capture(VAULT, NOW);
    ship(&a, &mut b, &p, NOW + 10);
    let on_b = b.entry_of(&a.link("entry-a")).unwrap();
    // A grant for the entry as it was made at another time.
    let body = sync_grant::GrantBody::new(&a.link("entry-a"), SITE, NOW, 2);
    write_sealed(&mut a, &body.record_id(), &body, NOW + 20);
    let taken = ship(&a, &mut b, &p, NOW + 30);
    assert!(matches!(&taken[0].effect, Effect::Skipped(why) if why.contains("another entry")), "{taken:?}");
    assert!(!b.store.vault_grant_check(&on_b, SITE).unwrap());
}

#[test]
fn an_activity_line_names_its_entry_by_the_id_it_has_on_the_machine_that_takes_it() {
    let mut a = machine("a", 1);
    let mut b = machine("b", 2);
    let p = pins(&a, &b);
    a.store.vault_insert(&entry("entry-a", "Invoice provider key", "api-key", "sk_test_invented_0001", "[]")).unwrap();
    a.store.vault_activity_add(&crate::backend::storage::vault::VaultActivityRow { at: NOW, entry_id: "entry-a".into(), entry_label: "Invoice provider key".into(), action: "revealed".into(), actor: "you".into(), ..Default::default() }).unwrap();
    a.capture(VAULT, NOW);
    ship(&a, &mut b, &p, NOW + 10);
    let on_b = b.entry_of(&a.link("entry-a")).unwrap();
    let lines = b.store.vault_activity_remote_list(10).unwrap();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].1.entry_id, on_b, "b's own id for the entry, not a's");
}

#[test]
fn a_grant_record_for_an_agent_or_a_setting_is_not_made_here_and_its_revoke_ends_nothing() {
    let mut a = machine("a", 1);
    let mut b = machine("b", 2);
    let p = pins(&a, &b);
    a.store.vault_insert(&entry("entry-a", "Invoice provider key", "api-key", "sk_test_invented_0001", "[]")).unwrap();
    a.capture(VAULT, NOW);
    ship(&a, &mut b, &p, NOW + 10);
    let on_b = b.entry_of(&a.link("entry-a")).unwrap();
    // Grants of this machine's own that no record may make or end.
    let agent_key = "signin:agent-x|profile-y|https://billing.example.com";
    b.store.vault_grant_add(&on_b, agent_key, NOW + 11, 1).unwrap();
    // A record from a machine that says it grants an agent key.
    let body = sync_grant::GrantBody::new(&a.link("entry-a"), "setting:example-setting", NOW, 1);
    write_sealed(&mut a, &body.record_id(), &body, NOW + 20);
    let taken = ship(&a, &mut b, &p, NOW + 30);
    assert!(matches!(&taken[0].effect, Effect::Skipped(why) if why.contains("not a site")), "{taken:?}");
    assert!(!b.store.vault_grant_check(&on_b, "setting:example-setting").unwrap());
    // A revoke of the record an agent key would make ends nothing here.
    let agent = sync_grant::GrantBody::new(&a.link("entry-a"), agent_key, NOW, 1);
    write_sealed(&mut a, &agent.record_id(), &agent, NOW + 40);
    ship(&a, &mut b, &p, NOW + 50);
    {
        let mut signer = Signer { machine: &a.id, private: &a.private, clock: &mut a.clock };
        let conn = a.store.conn().lock().unwrap();
        log::append_local(&conn, &mut signer, VAULT, &agent.record_id(), Vec::new(), true, NOW + 60).unwrap();
    }
    ship(&a, &mut b, &p, NOW + 70);
    assert!(b.store.vault_grant_check(&on_b, agent_key).unwrap(), "this machine's own agent grant is still there");
}

#[test]
fn a_record_does_not_move_an_entry_out_of_a_vault_that_is_not_shared_nor_change_it_there() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    // On b the entry now lives in a Vault that has no collection: nothing of it is shared.
    b.store.vault_add(&VaultInfoRow { id: "vault-local".into(), name: "Local".into(), agents: "all".into(), agent_ids: "[]".into(), position: 2, created_at: 1 }).unwrap();
    assert!(b.store.vault_move_entry(&on_b, "vault-local").unwrap());
    a.edit("entry-a", "sk_test_invented_0002", "[]", NOW + 100);
    a.capture(VAULT, NOW + 100);
    let taken = ship(&a, &mut b, &p, NOW + 110);
    assert!(matches!(&taken[0].effect, Effect::Skipped(_)), "{taken:?}");
    let row = b.store.vault_get(&on_b).unwrap().unwrap();
    assert_eq!(row.vault_id, "vault-local", "the entry stays where it is");
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_0001"), "and keeps the value it has");
}

#[test]
fn a_shared_vault_that_has_not_told_of_an_entry_yet_is_waited_for_before_the_entry_is_moved() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    // On b the entry sits in a shared Vault whose log does not hold its record yet (it has not arrived).
    b.store.conn().lock().unwrap().execute("DELETE FROM db_sync_log WHERE collection = ?1", [VAULT]).unwrap();
    assert!(a.store.vault_move_entry("entry-a", "vault-b").unwrap());
    a.capture("vault-b", NOW + 100);
    let records = log::since(&a.store.conn().lock().unwrap(), "vault-b", &Vector::default(), 100).unwrap();
    let own = key();
    let taker = Taker { machine: &b.id, store: &b.store, ring: &b.ring, key: &own, profiles: &Known(&[]) };
    let taken = taker.receive(&records[0], &p, &mut b.clock, NOW + 120).unwrap();
    assert!(matches!(taken.effect, Effect::Deferred(_)), "{taken:?}");
    assert_eq!(b.store.vault_get(&on_b).unwrap().unwrap().vault_id, VAULT, "the entry stays until its own Vault has told of it");
}

#[test]
fn a_value_changed_apart_from_a_delete_is_set_aside_with_its_entry_and_can_be_restored() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    let link = a.link("entry-a");
    // b changes it; a, not having heard, changes it later and then deletes it.
    b.edit(&on_b, "sk_test_invented_from_b", "[\"prod\"]", NOW + 100);
    b.capture(VAULT, NOW + 100);
    a.edit("entry-a", "sk_test_invented_from_a", "[\"prod\"]", NOW + 200);
    a.capture(VAULT, NOW + 200);
    a.store.vault_delete("entry-a").unwrap();
    a.capture(VAULT, NOW + 300);
    ship(&a, &mut b, &p, NOW + 400);
    settle(&b, NOW + 420);
    assert!(b.store.vault_get(&on_b).unwrap().is_none(), "the delete still ends it");
    // Only the line that says it was set aside goes out: no record is written or ended.
    let sent = b.capture(VAULT, NOW + 430);
    assert_eq!((sent.written, sent.tombstoned), (0, 0));

    crate::backend::vault::tidy::restore(&b.store, &on_b).unwrap();
    let row = b.store.vault_get(&on_b).unwrap().unwrap();
    let kept = b.store.vault_versions(&on_b, row.created_at).unwrap().into_iter().find(|v| v.state.starts_with(KEPT_PREFIX) && !v.sealed.is_empty()).expect("b's value is kept");
    versions::restore(&b.store, &on_b, kept.seq).unwrap();
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_from_b"));
    assert_eq!(b.entry_of(&link), Some(on_b.clone()));
    assert_eq!(b.capture(VAULT, NOW + 500).written, 1, "what the person restored is sent again");
}

#[test]
fn the_log_keeps_a_delete_the_vault_has_not_taken() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    a.store.vault_delete("entry-a").unwrap();
    a.capture(VAULT, NOW + 100);
    ship(&a, &mut b, &p, NOW + 200);
    // Long after the delete's keeping time, with a's word that it holds everything b does, b sweeps its log.
    let late = NOW + 200 * 86_400_000;
    {
        let conn = b.store.conn().lock().unwrap();
        let held = log::vector(&conn, VAULT).unwrap();
        floor::record_ack(&conn, VAULT, &a.id, &held, late).unwrap();
        floor::compact(&conn, VAULT, std::slice::from_ref(&a.id), late).unwrap();
    }
    settle(&b, late);
    assert!(b.store.vault_get(&on_b).unwrap().is_none(), "the delete is still taken");
}

#[test]
fn clearing_an_old_archived_entry_deletes_it_on_this_machine_only() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    // Archived long enough ago to be cleared, while the other machine goes on changing it.
    a.store.vault_archive("entry-a", 0, "Vault", "no longer used").unwrap();
    b.edit(&on_b, "sk_test_invented_from_b", "[\"prod\"]", NOW + 100);
    b.capture(VAULT, NOW + 100);
    crate::backend::vault::tidy::purge(&a.store);
    assert!(a.store.vault_get_any("entry-a").unwrap().is_none(), "gone here");
    assert_eq!(a.capture(VAULT, NOW + 200).tombstoned, 0, "no delete is written for the others");
    ship(&a, &mut b, &p, NOW + 300);
    settle(&b, NOW + 320);
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_from_b"));
}

/// The entry's tags here, sorted.
fn tags_on(m: &Machine, id: &str) -> Vec<String> {
    let mut tags: Vec<String> = serde_json::from_str(&m.store.vault_get(id).unwrap().unwrap().tags).unwrap();
    tags.sort();
    tags
}

#[test]
fn tags_merged_by_a_conflict_are_not_lost_to_a_change_made_without_seeing_them() {
    // a changes the entry, b changes it twice later, and neither has heard of the other. Either side may be heard first.
    for b_hears_first in [false, true] {
        let (mut a, mut b, p, _, on_b) = both_hold_one();
        a.edit("entry-a", "sk_test_invented_from_a", "[\"prod\",\"master\"]", NOW + 100);
        a.capture(VAULT, NOW + 100);
        b.edit(&on_b, "sk_test_invented_from_b", "[\"prod\",\"person-only\"]", NOW + 200);
        b.capture(VAULT, NOW + 200);
        b.edit(&on_b, "sk_test_invented_from_b_again", "[\"prod\",\"person-only\"]", NOW + 250);
        b.capture(VAULT, NOW + 250);
        if b_hears_first {
            ship(&a, &mut b, &p, NOW + 300);
            ship(&b, &mut a, &p, NOW + 300);
        } else {
            ship(&b, &mut a, &p, NOW + 300);
            ship(&a, &mut b, &p, NOW + 300);
        }
        // Another round each way: what was merged on one reaches the other.
        b.capture(VAULT, NOW + 400);
        ship(&b, &mut a, &p, NOW + 410);
        a.capture(VAULT, NOW + 420);
        ship(&a, &mut b, &p, NOW + 430);
        assert_eq!(tags_on(&a, "entry-a"), ["master", "person-only", "prod"], "on a, b hears first: {b_hears_first}");
        assert_eq!(tags_on(&b, &on_b), ["master", "person-only", "prod"], "on b, b hears first: {b_hears_first}");
        assert_eq!(a.value("entry-a").as_deref(), Some("sk_test_invented_from_b_again"));
        assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_from_b_again"));
    }
}

#[test]
fn a_value_that_lost_and_could_not_be_kept_is_kept_by_a_later_pass() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    // b changes it, and a later: a's is the entry's value, and b's is the one to keep.
    b.edit(&on_b, "sk_test_invented_from_b", "[\"prod\"]", NOW + 100);
    b.capture(VAULT, NOW + 100);
    a.edit("entry-a", "sk_test_invented_from_a", "[\"prod\"]", NOW + 200);
    a.capture(VAULT, NOW + 200);
    arrive(&b, &mut a, &p, NOW + 300);
    let (own, none) = (key(), KeyRing::new());
    let blind = Taker { machine: &a.id, store: &a.store, ring: &none, key: &own, profiles: &Known(&[]) };
    let failed = blind.take_arrived(VAULT, NOW + 310).unwrap();
    assert!(matches!(&failed[..], [(_, Err(_))]), "{failed:?}");
    assert!(a.versions("entry-a").is_empty());
    // The next pass, with the key.
    let sighted = Taker { machine: &a.id, store: &a.store, ring: &a.ring, key: &own, profiles: &Known(&[]) };
    sighted.retake(VAULT, NOW + 320).unwrap();
    sighted.take_arrived(VAULT, NOW + 330).unwrap();
    assert_eq!(a.value("entry-a").as_deref(), Some("sk_test_invented_from_a"));
    assert_eq!(a.versions("entry-a"), [(format!("{KEPT_PREFIX}changed on b at the same time"), true)]);
}

#[test]
fn an_entry_that_moves_to_the_smaller_id_keeps_its_site_grant_on_both_machines() {
    let (mut a, mut b, p) = diverged("sk_test_invented_0001");
    b.store.vault_grant_add("entry-b", SITE, NOW + 2, 1).unwrap();
    b.capture(VAULT, NOW + 3);
    ship(&b, &mut a, &p, NOW + 10);
    assert!(a.store.vault_grant_check("entry-a", SITE).unwrap(), "a takes b's grant");
    // b takes a's record, and writes the entry and its grant under the smaller id from now on.
    ship(&a, &mut b, &p, NOW + 20);
    b.capture(VAULT, NOW + 30);
    ship(&b, &mut a, &p, NOW + 40);
    assert!(a.store.vault_grant_check("entry-a", SITE).unwrap(), "the move to the smaller id does not end the grant");
    assert!(b.store.vault_grant_check("entry-b", SITE).unwrap());
    // Revoked, it ends on both, whatever ids it was written under.
    b.store.vault_grant_revoke("entry-b", SITE).unwrap();
    b.capture(VAULT, NOW + 50);
    ship(&b, &mut a, &p, NOW + 60);
    assert!(!a.store.vault_grant_check("entry-a", SITE).unwrap(), "a revoke still ends it");
}

#[test]
fn a_grant_that_waited_for_an_id_is_made_when_the_id_turns_out_to_be_an_entry_s_second() {
    let (mut a, b, _) = diverged("sk_test_invented_0001");
    let mut c = machine("c", 3);
    let p: Pins = [(a.id.clone(), a.public), (b.id.clone(), b.public), (c.id.clone(), c.public)].into_iter().collect();
    // c takes b's entry, under b's id, and grants a site.
    ship(&b, &mut c, &p, NOW + 5);
    let on_c = c.entry_of(P_B).expect("c has b's entry");
    c.store.vault_grant_add(&on_c, SITE, NOW + 6, 1).unwrap();
    c.capture(VAULT, NOW + 7);
    // a gets the grant, named by b's id, before it has heard that the id is its own entry's.
    let taken = ship_first_from(&c, &mut a, &p, "c", NOW + 10);
    assert!(taken.iter().any(|t| matches!(&t.effect, Effect::Skipped(why) if why.contains("waits"))), "{taken:?}");
    assert_eq!(a.entry_of(P_B).as_deref(), Some("entry-a"), "the id is now one of a's entry's");
    assert!(a.store.vault_grant_check("entry-a", SITE).unwrap(), "and the grant that waited for it is made");
}

/// One round each way: what each holds reaches the other and is taken, then what each has to say goes out.
fn a_round(a: &mut Machine, b: &mut Machine, p: &Pins, at: i64) {
    a.capture(VAULT, at);
    b.capture(VAULT, at + 1);
    ship(a, b, p, at + 2);
    ship(b, a, p, at + 3);
    settle(a, at + 4);
    settle(b, at + 5);
}

#[test]
fn a_merge_adds_only_the_tags_that_ask_the_person_more() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    a.edit("entry-a", "sk_test_invented_from_a", "[\"prod\",\"test-account\",\"person-only\"]", NOW + 100);
    a.capture(VAULT, NOW + 100);
    // Later, so b's value and tags are the entry's, on both.
    b.edit(&on_b, "sk_test_invented_from_b", "[\"prod\"]", NOW + 200);
    b.capture(VAULT, NOW + 200);
    ship(&a, &mut b, &p, NOW + 300);
    ship(&b, &mut a, &p, NOW + 310);
    a_round(&mut a, &mut b, &p, NOW + 400);
    assert_eq!(tags_on(&a, "entry-a"), ["person-only", "prod"]);
    assert_eq!(tags_on(&b, &on_b), ["person-only", "prod"]);
}

#[test]
fn a_tag_added_by_a_merge_never_brings_a_deleted_entry_back() {
    // The delete may reach the other machine before its next pass, or after it.
    for delete_heard_first in [false, true] {
        let (mut a, mut b, p, _, on_b) = both_hold_one();
        a.edit("entry-a", "sk_test_invented_from_a", "[\"prod\",\"master\"]", NOW + 100);
        a.capture(VAULT, NOW + 100);
        b.edit(&on_b, "sk_test_invented_from_b", "[\"prod\"]", NOW + 200);
        b.capture(VAULT, NOW + 200);
        // b adds a's tag to its own, newer, value; a takes that value and deletes the entry.
        ship(&a, &mut b, &p, NOW + 300);
        ship(&b, &mut a, &p, NOW + 310);
        a.store.vault_delete("entry-a").unwrap();
        a.capture(VAULT, NOW + 400);
        if delete_heard_first {
            ship(&a, &mut b, &p, NOW + 410);
        }
        for round in 0..3 {
            a_round(&mut a, &mut b, &p, NOW + 500 + round * 100);
        }
        assert!(a.store.vault_get("entry-a").unwrap().is_none(), "deleted on a, delete heard first: {delete_heard_first}");
        assert!(b.store.vault_get(&on_b).unwrap().is_none(), "and on b, delete heard first: {delete_heard_first}");
    }
}

#[test]
fn a_tag_taken_off_by_the_person_after_a_merge_stays_off() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    a.edit("entry-a", "sk_test_invented_from_a", "[\"prod\",\"master\"]", NOW + 100);
    a.capture(VAULT, NOW + 100);
    b.edit(&on_b, "sk_test_invented_from_b", "[\"prod\"]", NOW + 200);
    b.capture(VAULT, NOW + 200);
    ship(&a, &mut b, &p, NOW + 300);
    ship(&b, &mut a, &p, NOW + 310);
    a_round(&mut a, &mut b, &p, NOW + 400);
    assert_eq!(tags_on(&b, &on_b), ["master", "prod"]);
    a.edit("entry-a", "sk_test_invented_from_b", "[\"prod\"]", NOW + 500);
    for round in 0..2 {
        a_round(&mut a, &mut b, &p, NOW + 600 + round * 100);
    }
    assert_eq!(tags_on(&a, "entry-a"), ["prod"]);
    assert_eq!(tags_on(&b, &on_b), ["prod"]);
}

#[test]
fn a_grant_withdrawn_here_is_not_made_again_by_an_older_record_of_it() {
    // b granted the site under its own, larger, id and is not heard from again. a, which has never had that record, grants
    // and withdraws under its id.
    let (mut a, mut b, p) = diverged("sk_test_invented_0001");
    b.store.vault_grant_add("entry-b", SITE, NOW + 2, 1).unwrap();
    b.capture(VAULT, NOW + 3);
    a.store.vault_grant_add("entry-a", SITE, NOW + 4, 1).unwrap();
    a.capture(VAULT, NOW + 5);
    a.store.vault_grant_revoke("entry-a", SITE).unwrap();
    a.capture(VAULT, NOW + 6);
    ship(&b, &mut a, &p, NOW + 10);
    assert_eq!(a.entry_of(P_B).as_deref(), Some("entry-a"), "a has learned b's id");
    assert!(!a.store.vault_grant_check("entry-a", SITE).unwrap(), "the older record does not make the grant again");
    a.capture(VAULT, NOW + 20);
    // A machine that joins gets a's records, the older one among them.
    let mut c = machine("c", 3);
    let all: Pins = [(a.id.clone(), a.public), (b.id.clone(), b.public), (c.id.clone(), c.public)].into_iter().collect();
    ship(&a, &mut c, &all, NOW + 30);
    let on_c = c.entry_of(P_A).expect("c has the entry");
    assert!(!c.store.vault_grant_check(&on_c, SITE).unwrap(), "nor on a machine that joins");
}

#[test]
fn a_grant_made_again_after_its_withdrawal_was_heard_is_taken() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    a.store.vault_grant_add("entry-a", SITE, NOW + 1, 1).unwrap();
    a.capture(VAULT, NOW + 2);
    ship(&a, &mut b, &p, NOW + 3);
    a.store.vault_grant_revoke("entry-a", SITE).unwrap();
    a.capture(VAULT, NOW + 10);
    ship(&a, &mut b, &p, NOW + 11);
    assert!(!b.store.vault_grant_check(&on_b, SITE).unwrap());
    b.store.vault_grant_add(&on_b, SITE, NOW + 20, 1).unwrap();
    b.capture(VAULT, NOW + 21);
    ship(&b, &mut a, &p, NOW + 22);
    assert!(a.store.vault_grant_check("entry-a", SITE).unwrap(), "made knowing of the withdrawal");
}

#[test]
fn a_grant_made_without_having_heard_of_the_withdrawal_is_not_taken_whatever_its_clock_says() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    a.store.vault_grant_add("entry-a", SITE, NOW + 1, 1).unwrap();
    a.capture(VAULT, NOW + 2);
    ship(&a, &mut b, &p, NOW + 3);
    a.store.vault_grant_revoke("entry-a", SITE).unwrap();
    a.capture(VAULT, NOW + 10);
    // b has not heard, and its clock is minutes ahead, about as far as one is let be.
    b.store.vault_grant_add(&on_b, SITE, NOW + 3 * 60_000, 1).unwrap();
    b.capture(VAULT, NOW + 3 * 60_000);
    ship(&b, &mut a, &p, NOW + 20);
    assert!(!a.store.vault_grant_check("entry-a", SITE).unwrap());
}

/// `on` lets go of what its log no longer needs, `other` having said it holds all of it.
fn sweep(on: &Machine, other: &str, at: i64) {
    let conn = on.store.conn().lock().unwrap();
    let held = log::vector(&conn, VAULT).unwrap();
    floor::record_ack(&conn, VAULT, other, &held, at).unwrap();
    floor::compact(&conn, VAULT, &[other.to_string()], at).unwrap();
}

/// A machine that joins gets everything `from` still holds, what `from` let go of being skipped by the floors it states,
/// and takes it.
fn join(from: &Machine, to: &mut Machine, pins: &Pins, at: i64) {
    let (records, floors) = {
        let conn = from.store.conn().lock().unwrap();
        let records = log::since(&conn, VAULT, &Vector::default(), 1000).unwrap();
        let (floors, _) = floor::floors_for(&conn, VAULT, &records, &to.id).unwrap();
        (records, floors)
    };
    {
        let conn = to.store.conn().lock().unwrap();
        VaultSource.with(&conn, &mut |adapter| {
            for r in &records {
                log::apply_remote_floored(&conn, r, pins, &mut to.clock, at, adapter, &floors).unwrap();
            }
        });
    }
    let own = key();
    Taker { machine: &to.id, store: &to.store, ring: &to.ring, key: &own, profiles: &Known(&[]) }.take_arrived(VAULT, at).unwrap();
    settle(to, at);
}

/// Long after the keeping time of anything ended at the start of a test.
const LATE: i64 = NOW + 200 * DAY;

#[test]
fn a_grant_record_refused_as_withdrawn_is_ended_for_a_machine_that_joins_much_later() {
    let (mut a, mut b, p) = diverged("sk_test_invented_0001");
    b.store.vault_grant_add("entry-b", SITE, NOW + 2, 1).unwrap();
    b.capture(VAULT, NOW + 3);
    a.store.vault_grant_add("entry-a", SITE, NOW + 4, 1).unwrap();
    a.capture(VAULT, NOW + 5);
    a.store.vault_grant_revoke("entry-a", SITE).unwrap();
    a.capture(VAULT, NOW + 6);
    ship(&b, &mut a, &p, NOW + 10);
    a.capture(VAULT, NOW + 20);
    sweep(&a, &b.id, LATE);
    let mut c = machine("c", 3);
    let all: Pins = [(a.id.clone(), a.public), (b.id.clone(), b.public)].into_iter().collect();
    join(&a, &mut c, &all, LATE);
    let on_c = c.entry_of(P_A).expect("c has the entry");
    assert!(!c.store.vault_grant_check(&on_c, SITE).unwrap());
}

#[test]
fn withdrawing_a_grant_ends_its_record_under_every_id_the_entry_has() {
    let (mut a, mut b, p) = diverged("sk_test_invented_0001");
    ship(&b, &mut a, &p, NOW + 2);
    assert_eq!(a.entry_of(P_B).as_deref(), Some("entry-a"), "a has learned b's id");
    // b's grant is in a's log and not taken yet when a grants the site and withdraws it.
    b.store.vault_grant_add("entry-b", SITE, NOW + 3, 1).unwrap();
    b.capture(VAULT, NOW + 4);
    arrive(&b, &mut a, &p, NOW + 5);
    a.store.vault_grant_add("entry-a", SITE, NOW + 6, 1).unwrap();
    a.capture(VAULT, NOW + 7);
    a.store.vault_grant_revoke("entry-a", SITE).unwrap();
    a.capture(VAULT, NOW + 8);
    for id in [P_A, P_B] {
        let now = log::current(&a.store.conn().lock().unwrap(), VAULT, &sync_grant::record_id(id, SITE)).unwrap();
        assert!(now.expect("written").header.tombstone, "the record under {id} is ended");
    }
}

#[test]
fn an_ending_is_not_let_go_while_an_older_row_of_its_record_is_held() {
    let (mut a, b, _p, _, _) = both_hold_one();
    a.store.vault_grant_add("entry-a", SITE, NOW + 1, 1).unwrap();
    a.capture(VAULT, NOW + 2);
    let grant = sync_grant::record_id(&a.link("entry-a"), SITE);
    let made = log::current(&a.store.conn().lock().unwrap(), VAULT, &grant).unwrap().expect("written").header;
    a.store.vault_grant_revoke("entry-a", SITE).unwrap();
    a.capture(VAULT, NOW + 10);
    // The grant's row is held for another look, so a sweep does not let it go.
    a.store.vault_run_sql_for_tests(&format!("INSERT INTO db_sync_recheck (collection, origin, seq) VALUES ('{VAULT}', '{}', {})", made.origin, made.seq));
    sweep(&a, &b.id, LATE);
    let mut c = machine("c", 3);
    let all: Pins = [(a.id.clone(), a.public), (b.id.clone(), b.public)].into_iter().collect();
    join(&a, &mut c, &all, LATE);
    let on_c = c.entry_of(&a.link("entry-a")).expect("c has the entry");
    assert!(!c.store.vault_grant_check(&on_c, SITE).unwrap());
}

/// What `ship` sends, with the ends of grant records held back to the last: a new grant made after them is taken first.
/// They are the last things their origin wrote, so each origin's records still arrive in its own order.
fn ship_grant_ends_last(from: &Machine, to: &mut Machine, pins: &Pins, at: i64) {
    let vector: Vector = log::vector(&to.store.conn().lock().unwrap(), VAULT).unwrap();
    let mut records = log::since(&from.store.conn().lock().unwrap(), VAULT, &vector, 100).unwrap();
    records.sort_by_key(|r| r.header.tombstone && sync_grant::is_record_id(&r.header.record));
    let own = key();
    let taker = Taker { machine: &to.id, store: &to.store, ring: &to.ring, key: &own, profiles: &Known(&[]) };
    for r in &records {
        taker.receive(r, pins, &mut to.clock, at).unwrap();
    }
}

fn pins_of(machines: &[&Machine]) -> Pins {
    machines.iter().map(|m| (m.id.clone(), m.public)).collect()
}

/// Whether the site is granted on `m` for the entry it has under `P_A`.
fn granted(m: &Machine) -> bool {
    let entry = m.entry_of(P_A).expect("the entry is here");
    m.store.vault_grant_check(&entry, SITE).unwrap()
}

#[test]
fn a_site_granted_again_after_a_withdrawal_stays_granted_whichever_of_the_two_is_taken_first() {
    for ends_last in [false, true] {
        let deliver = |from: &Machine, to: &mut Machine, pins: &Pins, at: i64| {
            if ends_last {
                ship_grant_ends_last(from, to, pins, at);
            } else {
                ship(from, to, pins, at);
            }
        };
        let (mut a, mut b, p) = diverged("sk_test_invented_0001");
        b.store.vault_grant_add("entry-b", SITE, NOW + 2, 1).unwrap();
        b.capture(VAULT, NOW + 3);
        a_round(&mut a, &mut b, &p, NOW + 10);
        a_round(&mut a, &mut b, &p, NOW + 20);
        let (mut away, mut joiner) = (machine("d", 4), machine("c", 3));
        let all = pins_of(&[&a, &b, &away, &joiner]);
        ship(&a, &mut away, &all, NOW + 30);
        assert!(granted(&away), "it holds the first grant");
        // Withdrawn on b, under both ids; a, having heard, grants the site again. The away member hears none of it yet.
        b.store.vault_grant_revoke("entry-b", SITE).unwrap();
        b.capture(VAULT, NOW + 40);
        ship(&b, &mut a, &p, NOW + 50);
        assert!(!a.store.vault_grant_check("entry-a", SITE).unwrap());
        a.store.vault_grant_add("entry-a", SITE, NOW + 60, 1).unwrap();
        a.capture(VAULT, NOW + 70);
        deliver(&a, &mut away, &all, NOW + 80);
        assert!(granted(&away), "a member that was away, ends last: {ends_last}");
        deliver(&a, &mut joiner, &all, NOW + 80);
        assert!(granted(&joiner), "a machine that joins, ends last: {ends_last}");
        // And the one that joined withdraws it from nobody.
        joiner.capture(VAULT, NOW + 90);
        ship(&joiner, &mut a, &all, NOW + 100);
        assert!(a.store.vault_grant_check("entry-a", SITE).unwrap(), "ends last: {ends_last}");
    }
}

#[test]
fn a_grant_taken_drops_the_end_still_to_be_written_for_any_of_its_records() {
    let (mut a, mut b, p) = diverged("sk_test_invented_0001");
    let (mut e, mut joiner, mut later) = (machine("e", 5), machine("c", 3), machine("d", 4));
    let all = pins_of(&[&a, &b, &e, &joiner, &later]);
    ship(&a, &mut e, &all, NOW + 2);
    // b grants under its own id; a grants and withdraws without having heard of that; e hears a's withdrawal and grants again.
    b.store.vault_grant_add("entry-b", SITE, NOW + 3, 1).unwrap();
    b.capture(VAULT, NOW + 4);
    a.store.vault_grant_add("entry-a", SITE, NOW + 5, 1).unwrap();
    a.capture(VAULT, NOW + 6);
    a.store.vault_grant_revoke("entry-a", SITE).unwrap();
    a.capture(VAULT, NOW + 8);
    ship(&a, &mut e, &all, NOW + 10);
    let on_e = e.entry_of(P_A).expect("e has the entry");
    e.store.vault_grant_add(&on_e, SITE, NOW + 20, 1).unwrap();
    e.capture(VAULT, NOW + 21);
    // In one pass a takes b's older grant, which it refuses, and then e's.
    ship(&b, &mut a, &p, NOW + 25);
    ship(&e, &mut a, &all, NOW + 26);
    assert!(a.store.vault_grant_check("entry-a", SITE).unwrap(), "e's grant is taken");
    a.capture(VAULT, NOW + 30);
    ship(&a, &mut joiner, &all, NOW + 40);
    assert!(granted(&joiner), "nothing withdraws it");
    // Withdrawn now, it ends under every id.
    a.store.vault_grant_revoke("entry-a", SITE).unwrap();
    a.capture(VAULT, NOW + 50);
    for id in [P_A, P_B] {
        let now = log::current(&a.store.conn().lock().unwrap(), VAULT, &sync_grant::record_id(id, SITE)).unwrap();
        assert!(now.expect("written").header.tombstone, "the record under {id} is ended");
    }
    ship(&a, &mut later, &all, NOW + 60);
    assert!(!granted(&later));
}

#[test]
fn two_endings_made_while_a_clock_is_held_behind_are_told_apart() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    // b's time is three minutes ahead of a's, and a has heard from b: a's clock stays at b's time until its own passes it.
    let ahead = NOW + 3 * 60_000;
    b.edit(&on_b, "sk_test_invented_0002", "[\"prod\"]", ahead);
    b.capture(VAULT, ahead);
    ship(&b, &mut a, &p, NOW + 10);
    let record = sync_grant::record_id(&a.link("entry-a"), SITE);
    let ending = |m: &Machine| log::current(&m.store.conn().lock().unwrap(), VAULT, &record).unwrap().expect("written").header.version;
    a.store.vault_grant_add("entry-a", SITE, NOW + 20, 1).unwrap();
    a.capture(VAULT, NOW + 21);
    a.store.vault_grant_revoke("entry-a", SITE).unwrap();
    a.capture(VAULT, NOW + 22);
    let first = ending(&a);
    // b hears of that withdrawal and grants the site again.
    ship(&a, &mut b, &p, ahead + 10);
    b.store.vault_grant_add(&on_b, SITE, ahead + 20, 1).unwrap();
    b.capture(VAULT, ahead + 21);
    // Before a hears of that, a grants and withdraws once more.
    a.store.vault_grant_add("entry-a", SITE, NOW + 30, 1).unwrap();
    a.capture(VAULT, NOW + 31);
    a.store.vault_grant_revoke("entry-a", SITE).unwrap();
    a.capture(VAULT, NOW + 32);
    let second = ending(&a);
    assert_eq!(first.wall_ms, second.wall_ms, "a's clock had not moved");
    assert_ne!(first, second);
    ship(&b, &mut a, &p, NOW + 40);
    assert!(!a.store.vault_grant_check("entry-a", SITE).unwrap(), "made without hearing of the second ending");
}

/// What a recheck brings into `to`'s Vault: the records it announced, taken.
fn recheck_and_take(to: &Machine, at: i64) -> usize {
    {
        let conn = to.store.conn().lock().unwrap();
        let source: &dyn AdapterSource = &VaultSource;
        source.using(&conn, |adapter| log::recheck(&conn, VAULT, &to.id, adapter)).unwrap();
    }
    let own = key();
    let taker = Taker { machine: &to.id, store: &to.store, ring: &to.ring, key: &own, profiles: &Known(&[]) };
    taker.take_arrived(VAULT, at).unwrap().len()
}

/// The values kept beside the entry as the losing side of a conflict.
fn kept_values(to: &Machine, entry_id: &str) -> Vec<Option<String>> {
    let row = to.store.vault_get(entry_id).unwrap().unwrap();
    let versions = to.store.vault_versions(entry_id, row.created_at).unwrap();
    versions.into_iter().filter(|v| v.state.starts_with(KEPT_PREFIX)).map(|v| seal::open(&key(), entry_id, &v.sealed).unwrap().get("value").map(str::to_string)).collect()
}

/// `to` now holds that each machine had written `ended` records at the first key epoch, or (with none) that the epoch never ended.
fn ends(to: &Machine, ended: Option<&Vector>) {
    let conn = to.store.conn().lock().unwrap();
    match ended {
        Some(ended) => log::reset_epochs(&conn, VAULT, 1, &[(0, ended)]).unwrap(),
        None => log::reset_epochs(&conn, VAULT, 0, &[]).unwrap(),
    }
}

#[test]
fn a_member_s_standing_moving_away_and_back_writes_nothing_into_an_entry_whose_conflict_is_settled() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    let first: Vector = log::vector(&b.store.conn().lock().unwrap(), VAULT).unwrap();
    a.edit("entry-a", "sk_test_invented_from_a", "[\"prod\"]", NOW + 100);
    b.edit(&on_b, "sk_test_invented_from_b", "[\"prod\"]", NOW + 200);
    a.capture(VAULT, NOW + 100);
    b.capture(VAULT, NOW + 200);
    ship(&a, &mut b, &p, NOW + 300);
    b.edit(&on_b, "sk_test_invented_settled", "[\"prod\"]", NOW + 400);
    b.capture(VAULT, NOW + 400);
    let (value, versions) = (b.value(&on_b), b.versions(&on_b));

    // a's later write is void: it had written only its first when the epoch ended.
    let mine = log::vector(&b.store.conn().lock().unwrap(), VAULT).unwrap();
    let mut ended = first.clone();
    ended.insert(b.id.clone(), mine[&b.id]);
    ends(&b, Some(&ended));
    assert_eq!(recheck_and_take(&b, NOW + 500), 0, "what stands did not change");
    assert_eq!((b.value(&on_b), b.versions(&on_b)), (value.clone(), versions.clone()));
    ends(&b, None);
    assert_eq!(recheck_and_take(&b, NOW + 600), 0);
    assert_eq!((b.value(&on_b), b.versions(&on_b)), (value, versions));
}

#[test]
fn a_recheck_that_changes_what_stands_brings_the_newest_version_once_and_no_earlier_one() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    for (i, value) in ["sk_test_invented_0002", "sk_test_invented_0003"].into_iter().enumerate() {
        let at = NOW + 100 * (i as i64 + 1);
        a.edit("entry-a", value, "[\"prod\"]", at);
        a.capture(VAULT, at);
        ship(&a, &mut b, &p, at + 5);
    }
    let all = log::vector(&b.store.conn().lock().unwrap(), VAULT).unwrap();
    let mut ended = all.clone();
    ended.insert(a.id.clone(), all[&a.id] - 1);
    ends(&b, Some(&ended));
    assert_eq!(recheck_and_take(&b, NOW + 500), 1, "the version before the void one, alone");
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_0002"));
    ends(&b, None);
    assert_eq!(recheck_and_take(&b, NOW + 600), 1);
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_0003"));
}

#[test]
fn a_change_that_was_void_when_it_arrived_and_loses_once_it_counts_is_kept_beside_the_entry_once() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    let first: Vector = log::vector(&b.store.conn().lock().unwrap(), VAULT).unwrap();
    a.edit("entry-a", "sk_test_invented_from_a", "[\"prod\"]", NOW + 100);
    b.edit(&on_b, "sk_test_invented_from_b", "[\"prod\"]", NOW + 200);
    a.capture(VAULT, NOW + 100);
    b.capture(VAULT, NOW + 200);
    let mine = log::vector(&b.store.conn().lock().unwrap(), VAULT).unwrap();
    let mut ended = first.clone();
    ended.insert(b.id.clone(), mine[&b.id]);
    ends(&b, Some(&ended));
    let taken = ship(&a, &mut b, &p, NOW + 300);
    assert_eq!(taken[0].outcome, Outcome::Void, "b has never taken a's change");

    ends(&b, None);
    assert_eq!(recheck_and_take(&b, NOW + 400), 1);
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_from_b"), "what stands is b's later change");
    assert_eq!(kept_values(&b, &on_b), [Some("sk_test_invented_from_a".to_string())]);

    // Nothing more, however often its standing moves again.
    assert_eq!(recheck_and_take(&b, NOW + 500), 0);
    ends(&b, Some(&ended));
    assert_eq!(recheck_and_take(&b, NOW + 600), 0);
    ends(&b, None);
    assert_eq!(recheck_and_take(&b, NOW + 700), 0);
    assert_eq!(kept_values(&b, &on_b), [Some("sk_test_invented_from_a".to_string())]);
}

#[test]
fn two_later_changes_made_apart_that_count_again_leave_the_value_made_here_as_a_conflict() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    let first: Vector = log::vector(&b.store.conn().lock().unwrap(), VAULT).unwrap();
    b.edit(&on_b, "sk_test_invented_from_b", "[\"prod\"]", NOW + 100);
    b.capture(VAULT, NOW + 100);
    a.edit("entry-a", "sk_test_invented_from_a_1", "[\"prod\"]", NOW + 200);
    a.capture(VAULT, NOW + 200);
    a.edit("entry-a", "sk_test_invented_from_a_2", "[\"prod\"]", NOW + 300);
    a.capture(VAULT, NOW + 300);
    let mine = log::vector(&b.store.conn().lock().unwrap(), VAULT).unwrap();
    let mut ended = first.clone();
    ended.insert(b.id.clone(), mine[&b.id]);
    ends(&b, Some(&ended));
    let taken = ship(&a, &mut b, &p, NOW + 400);
    assert!(taken.iter().all(|t| t.outcome == Outcome::Void), "b has taken neither of a's changes");

    ends(&b, None);
    assert_eq!(recheck_and_take(&b, NOW + 500), 1);
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_from_a_2"));
    assert_eq!(kept_values(&b, &on_b), [Some("sk_test_invented_from_b".to_string())], "no later change was built on it");
}

#[test]
fn a_change_taken_here_then_voided_edited_over_and_counted_again_is_kept_beside_the_entry_once() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    // b writes while the epoch is ended.
    b.ring.insert(1, Zeroizing::new([8u8; 32]));
    let first: Vector = log::vector(&b.store.conn().lock().unwrap(), VAULT).unwrap();
    a.edit("entry-a", "sk_test_invented_from_a", "[\"prod\"]", NOW + 100);
    a.capture(VAULT, NOW + 100);
    ship(&a, &mut b, &p, NOW + 200);
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_from_a"));

    ends(&b, Some(&first));
    recheck_and_take(&b, NOW + 300);
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_0001"), "a's change no longer counts");
    b.edit(&on_b, "sk_test_invented_from_b", "[\"prod\"]", NOW + 400);
    b.capture(VAULT, NOW + 400);

    ends(&b, None);
    recheck_and_take(&b, NOW + 500);
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_from_b"));
    assert_eq!(kept_values(&b, &on_b), [Some("sk_test_invented_from_a".to_string())]);

    // Nothing more, however often its standing moves again.
    assert_eq!(recheck_and_take(&b, NOW + 600), 0);
    ends(&b, Some(&first));
    recheck_and_take(&b, NOW + 700);
    ends(&b, None);
    recheck_and_take(&b, NOW + 800);
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_from_b"));
    assert_eq!(kept_values(&b, &on_b), [Some("sk_test_invented_from_a".to_string())]);
}

#[test]
fn an_earlier_change_taken_here_that_alone_counts_again_is_kept_beside_the_entry() {
    let (mut a, mut b, p, _, on_b) = both_hold_one();
    // b writes while the epoch is ended.
    b.ring.insert(1, Zeroizing::new([8u8; 32]));
    let first: Vector = log::vector(&b.store.conn().lock().unwrap(), VAULT).unwrap();
    a.edit("entry-a", "sk_test_invented_from_a_1", "[\"prod\"]", NOW + 100);
    a.capture(VAULT, NOW + 100);
    ship(&a, &mut b, &p, NOW + 150);
    let after_one: Vector = log::vector(&b.store.conn().lock().unwrap(), VAULT).unwrap();
    a.edit("entry-a", "sk_test_invented_from_a_2", "[\"prod\"]", NOW + 200);
    a.capture(VAULT, NOW + 200);
    ship(&a, &mut b, &p, NOW + 250);

    ends(&b, Some(&first));
    recheck_and_take(&b, NOW + 300);
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_0001"), "neither change counts");
    b.edit(&on_b, "sk_test_invented_from_b", "[\"prod\"]", NOW + 400);
    b.capture(VAULT, NOW + 400);

    ends(&b, Some(&after_one));
    recheck_and_take(&b, NOW + 500);
    assert_eq!(b.value(&on_b).as_deref(), Some("sk_test_invented_from_b"));
    assert_eq!(kept_values(&b, &on_b), [Some("sk_test_invented_from_a_1".to_string())], "the later one still does not count");
}

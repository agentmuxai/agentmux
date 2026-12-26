// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A Vault's entries written into the sync layer's log: one record per entry under its link id, sealed, only when the entry
//! changed, with a tombstone when it is gone. Two machines stand for two stores. Every value is invented.

use std::collections::BTreeMap;

use agentmux_common::jekt_sign::generate_lan_keypair;
use zeroize::Zeroizing;

use super::*;
use crate::backend::storage::vault::{VaultActivityRow, VaultInfoRow, VaultRow};
use crate::backend::user_sync::hlc::Clock;
use crate::backend::user_sync::log::{Outcome, Pins};
use crate::backend::user_sync::record::Record;
use crate::backend::vault::seal::Parts;
use crate::backend::vault::signins::PROFILE;
use crate::backend::vault::sync_activity;
use crate::backend::vault::sync_adapter::{Rotations, VaultAdapter};
use crate::backend::vault::sync_grant;
use crate::backend::vault::sync_record::Known;
use crate::backend::vault::tidy;
use crate::backend::vault::vaults::{self, VaultAgents};

const NOW: i64 = 1_800_000_000_000;
const VAULT: &str = "vault-a";
const VALUE: &str = "sk_test_invented_value_0001";

struct Never;
impl Rotations for Never {
    fn rotating(&self, _: &str) -> bool {
        false
    }
}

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

fn machine(name: &str, seed: u8) -> Machine {
    let store = Store::open_in_memory().unwrap();
    store.apply_identity_schema_for_tests().unwrap();
    init(&store.conn().lock().unwrap()).unwrap();
    for id in [VAULT, "vault-b"] {
        store.vault_add(&VaultInfoRow { id: id.into(), name: id.into(), agents: "all".into(), agent_ids: "[]".into(), position: 1, created_at: 1 }).ok();
    }
    let (public, private) = generate_lan_keypair([seed; 32]);
    Machine { id: name.to_string(), store, public, private, clock: Clock::new(name), ring: ring() }
}

fn key() -> Key {
    seal::test_key()
}

fn row(id: &str, label: &str, vault: &str, fields: &str) -> VaultRow {
    let parts = Parts(BTreeMap::from([("secret".to_string(), VALUE.to_string())]));
    VaultRow {
        id: id.into(),
        kind: "api-key".into(),
        label: label.into(),
        fields: fields.into(),
        tags: "[\"prod\"]".into(),
        sealed: seal::seal(&key(), id, &parts).unwrap(),
        created_at: 1,
        updated_at: 1,
        last_used_at: 0,
        vault_id: vault.into(),
    }
}

impl Machine {
    fn capture(&mut self, vault: &str, at: i64) -> Captured {
        let mut signer = Signer { machine: &self.id, private: &self.private, clock: &mut self.clock };
        capture(&self.store, &mut signer, vault, &self.ring, &key(), &Known(&[]), at).unwrap()
    }

    fn record(&self, vault: &str, entry: &str) -> Option<Record> {
        let link = self.store.vault_link_primary(entry).unwrap()?;
        log::current(&self.store.conn().lock().unwrap(), vault, &link).unwrap()
    }
}

/// The body of a record, opened with the Vault's key at the place its header names.
fn opened(ring: &KeyRing, r: &Record) -> EntryBody {
    opened_body(ring, r)
}

#[test]
fn a_new_entry_is_one_sealed_record_under_its_link_id_and_an_unchanged_one_is_not_written_again() {
    let mut a = machine("a", 1);
    a.store.vault_insert(&row("entry-1", "Invoice provider key", VAULT, "{}")).unwrap();
    assert_eq!(a.capture(VAULT, NOW), Captured { written: 1, ..Captured::default() });
    let first = a.record(VAULT, "entry-1").expect("the entry has a record");
    assert!(sync_links::is_link_id(&first.header.record), "the record is named by the link id, not the entry's own id");
    // The log holds the label and the value only sealed.
    let text = String::from_utf8_lossy(&first.body).to_string();
    assert!(!text.contains("Invoice provider key") && !text.contains(VALUE));
    let body = opened(&a.ring, &first);
    assert_eq!((body.label.as_str(), body.parts.get("secret").map(String::as_str)), ("Invoice provider key", Some(VALUE)));
    assert_eq!(body.link_ids, vec![first.header.record.clone()]);
    assert_eq!(a.capture(VAULT, NOW + 10), Captured::default(), "nothing changed");
    // An edit is a new version on top of the first.
    let mut edited = a.store.vault_get("entry-1").unwrap().unwrap();
    edited.label = "Invoice provider key (live)".into();
    a.store.vault_update(&edited).unwrap();
    assert_eq!(a.capture(VAULT, NOW + 20), Captured { written: 1, ..Captured::default() });
    let second = a.record(VAULT, "entry-1").unwrap();
    assert_eq!(second.header.base.as_ref(), Some(&first.header.version));
    assert_eq!(opened(&a.ring, &second).label, "Invoice provider key (live)");
}

#[test]
fn what_is_kept_to_tell_a_change_is_keyed_not_a_bare_hash_of_the_body() {
    let (one, two) = (Zeroizing::new([1u8; 32]), Zeroizing::new([2u8; 32]));
    let body = b"{\"secret\":\"guessable\"}";
    assert_eq!(digest(&one, body), digest(&one, body));
    assert_ne!(digest(&one, body), digest(&two, body), "another machine's key gives another digest");
    let bare: String = ring::digest::digest(&ring::digest::SHA256, body).as_ref().iter().map(|b| format!("{b:02x}")).collect();
    assert_ne!(digest(&one, body), bare, "and it is not the hash of the body");
}

#[test]
fn an_entry_that_is_deleted_ends_its_record_once() {
    let mut a = machine("a", 1);
    a.store.vault_insert(&row("entry-1", "Invoice provider key", VAULT, "{}")).unwrap();
    a.capture(VAULT, NOW);
    a.store.vault_delete("entry-1").unwrap();
    assert_eq!(a.capture(VAULT, NOW + 10), Captured { tombstoned: 1, ..Captured::default() });
    assert_eq!(a.capture(VAULT, NOW + 20), Captured::default());
}

#[test]
fn a_deleted_entry_leaves_no_tag_waiting_to_be_sent() {
    let mut a = machine("a", 1);
    a.store.vault_insert(&row("entry-1", "Invoice provider key", VAULT, "{}")).unwrap();
    a.capture(VAULT, NOW);
    kinds::note_merged_tag(&a.store.conn().lock().unwrap(), VAULT, "entry-1", "master", false).unwrap();
    a.store.vault_delete("entry-1").unwrap();
    assert!(kinds::merged_tags(&a.store.conn().lock().unwrap(), VAULT, "entry-1").unwrap().is_empty());
}

#[test]
fn what_is_in_another_vault_or_stays_on_this_machine_is_not_written() {
    let mut a = machine("a", 1);
    a.store.vault_insert(&row("elsewhere", "Other Vault key", "vault-b", "{}")).unwrap();
    // A sign-in for a profile this machine cannot name stays here.
    a.store.vault_insert(&row("signin", "A sign-in", VAULT, &format!("{{\"{PROFILE}\":\"profile:agent-own\"}}"))).unwrap();
    assert_eq!(a.capture(VAULT, NOW), Captured::default());
    assert!(a.record(VAULT, "signin").is_none() && a.record("vault-b", "elsewhere").is_none());
}

#[test]
fn an_entry_moved_to_another_vault_is_written_there_and_ended_in_the_first() {
    let mut a = machine("a", 1);
    a.store.vault_insert(&row("entry-1", "Invoice provider key", VAULT, "{}")).unwrap();
    a.capture(VAULT, NOW);
    let link = a.store.vault_link_primary("entry-1").unwrap().unwrap();
    assert!(a.store.vault_move_entry("entry-1", "vault-b").unwrap());
    // The first Vault's capture leaves it alone: it still exists, in another Vault.
    assert_eq!(a.capture(VAULT, NOW + 10), Captured::default());
    // The second writes it and ends the record in the first.
    assert_eq!(a.capture("vault-b", NOW + 20), Captured { written: 1, tombstoned: 1, ..Captured::default() });
    let old = log::current(&a.store.conn().lock().unwrap(), VAULT, &link).unwrap().unwrap();
    assert!(old.header.tombstone);
    assert_eq!(a.capture("vault-b", NOW + 30), Captured::default());
    assert_eq!(a.capture(VAULT, NOW + 30), Captured::default(), "and the first does not end it a second time");
}

#[test]
fn an_entry_moved_to_a_vault_that_is_not_shared_is_ended_at_the_move_and_a_later_delete_ends_nothing() {
    let mut a = machine("a", 1);
    a.store.vault_insert(&row("entry-1", "Invoice provider key", VAULT, "{}")).unwrap();
    a.capture(VAULT, NOW);
    let link = a.store.vault_link_primary("entry-1").unwrap().unwrap();
    let spare = vaults::create(&a.store, "Spare", VaultAgents::All).unwrap();
    vaults::move_entry(&a.store, "entry-1", &spare.id).unwrap();
    assert_eq!(a.capture(VAULT, NOW + 10).tombstoned, 1);
    assert!(log::current(&a.store.conn().lock().unwrap(), VAULT, &link).unwrap().unwrap().header.tombstone);
    a.store.vault_delete("entry-1").unwrap();
    assert_eq!(a.capture(VAULT, NOW + 20).tombstoned, 0, "and nothing done to it later reaches the Vault it left");
}

#[test]
fn another_machine_takes_the_record_through_the_layer_and_opens_it() {
    let mut a = machine("a", 1);
    let b = machine("b", 2);
    a.store.vault_insert(&row("entry-1", "Invoice provider key", VAULT, "{\"site\":\"example.com\"}")).unwrap();
    a.capture(VAULT, NOW);
    let all: Pins = [(a.id.clone(), a.public), (b.id.clone(), b.public)].into_iter().collect();
    let conn = b.store.conn().lock().unwrap();
    log::ensure_collection(&conn, VAULT, KIND, NOW).unwrap();
    let mut clock = Clock::new("b");
    let adapter = VaultAdapter { conn: &conn, rotations: &Never };
    let sent = log::since(&a.store.conn().lock().unwrap(), VAULT, &log::vector(&conn, VAULT).unwrap(), 100).unwrap();
    let got: Vec<_> = sent.iter().map(|r| log::apply_remote(&conn, r, &all, &mut clock, NOW + 5, &adapter).unwrap()).collect();
    assert_eq!(got, [Outcome::Applied]);
    let held = log::current(&conn, VAULT, &sent[0].header.record).unwrap().unwrap();
    let body = opened(&b.ring, &held);
    assert_eq!((body.label.as_str(), body.fields.get("site").map(String::as_str)), ("Invoice provider key", Some("example.com")));
}

fn made(entry: &str, label: &str, action: &str) -> VaultActivityRow {
    VaultActivityRow { at: NOW, entry_id: entry.into(), entry_label: label.into(), actor: "you".into(), action: action.into(), target: "example.com".into(), actor_kind: "person".into(), host: "a".into(), ..Default::default() }
}

impl Machine {
    fn line_record(&self, vault: &str, seq: i64) -> Option<Record> {
        log::current(&self.store.conn().lock().unwrap(), vault, &sync_activity::record_id(&self.id, seq)).unwrap()
    }
}

#[test]
fn an_activity_line_of_an_entry_is_written_once_sealed_and_a_line_with_no_entry_stays_here() {
    let mut a = machine("a", 1);
    a.store.vault_insert(&row("entry-1", "Invoice provider key", VAULT, "{}")).unwrap();
    let first = a.store.vault_activity_add(&made("entry-1", "Invoice provider key", "revealed")).unwrap();
    a.store.vault_activity_add(&made("", "", "locked")).unwrap();
    assert_eq!(a.capture(VAULT, NOW), Captured { written: 1, lines: 1, ..Captured::default() });
    let record = a.line_record(VAULT, first.seq).expect("the line is a record named for the machine and its number");
    assert!(!String::from_utf8_lossy(&record.body).contains("Invoice provider key"), "the label is sealed");
    let link = a.store.vault_link_primary("entry-1").unwrap().unwrap();
    assert_eq!(opened_body::<sync_activity::ActivityBody>(&a.ring, &record).entry_id, link, "the line names its entry by its link id");
    assert!(a.line_record(VAULT, first.seq + 1).is_none(), "a line of no entry is not written");
    // Nothing new, nothing written; a later line is.
    assert_eq!(a.capture(VAULT, NOW + 10), Captured::default());
    let later = a.store.vault_activity_add(&made("entry-1", "Invoice provider key", "copied")).unwrap();
    assert_eq!(a.capture(VAULT, NOW + 20), Captured { lines: 1, ..Captured::default() });
    assert!(a.line_record(VAULT, later.seq).is_some());
}

#[test]
fn the_last_lines_of_an_entry_that_was_deleted_are_written_and_a_line_of_another_vault_is_not() {
    let mut a = machine("a", 1);
    a.store.vault_insert(&row("entry-1", "Invoice provider key", VAULT, "{}")).unwrap();
    a.store.vault_insert(&row("elsewhere", "Other Vault key", "vault-b", "{}")).unwrap();
    a.capture(VAULT, NOW);
    let gone = a.store.vault_activity_add(&made("entry-1", "Invoice provider key", "deleted")).unwrap();
    let other = a.store.vault_activity_add(&made("elsewhere", "Other Vault key", "revealed")).unwrap();
    a.store.vault_delete("entry-1").unwrap();
    assert_eq!(a.capture(VAULT, NOW + 10), Captured { tombstoned: 1, lines: 1, ..Captured::default() });
    assert!(a.line_record(VAULT, gone.seq).is_some(), "the delete's own line goes with the tombstone");
    assert!(a.line_record(VAULT, other.seq).is_none(), "a line of an entry in another Vault does not go here");
    assert_eq!(a.capture("vault-b", NOW + 20), Captured { written: 1, lines: 1, ..Captured::default() });
    assert!(a.line_record("vault-b", other.seq).is_some());
}

/// The grant's record: named for the entry's link id and the site, not for the id the entry has here.
fn grant_record(m: &Machine, vault: &str, entry: &str, origin: &str) -> Option<Record> {
    let link = m.store.vault_link_primary(entry).unwrap().expect("the entry has a link id");
    log::current(&m.store.conn().lock().unwrap(), vault, &sync_grant::record_id(&link, origin)).unwrap()
}

fn opened_body<T: serde::de::DeserializeOwned>(ring: &KeyRing, r: &Record) -> T {
    serde_json::from_slice(&crate::backend::user_sync::seal::open(ring, &r.header, &r.body).unwrap()).unwrap()
}

#[test]
fn a_site_grant_is_written_once_sealed_and_ended_when_it_is_revoked() {
    let mut a = machine("a", 1);
    a.store.vault_insert(&row("entry-1", "Invoice provider key", VAULT, "{}")).unwrap();
    a.store.vault_grant_add("entry-1", "https://billing.example.com", NOW, 1).unwrap();
    assert_eq!(a.capture(VAULT, NOW), Captured { written: 1, grants: 1, ..Captured::default() });
    let record = grant_record(&a, VAULT, "entry-1", "https://billing.example.com").expect("a record named for the entry and the site");
    assert!(!String::from_utf8_lossy(&record.body).contains("billing.example.com"), "the site is sealed, the id says neither");
    let link = a.store.vault_link_primary("entry-1").unwrap().unwrap();
    assert_eq!(opened_body::<sync_grant::GrantBody>(&a.ring, &record).entry_id, link, "the grant names its entry by its link id");
    assert_eq!(a.capture(VAULT, NOW + 10), Captured::default(), "an unchanged grant is not written again");
    a.store.vault_grant_revoke("entry-1", "https://billing.example.com").unwrap();
    assert_eq!(a.capture(VAULT, NOW + 20), Captured { tombstoned: 1, ..Captured::default() });
    assert!(grant_record(&a, VAULT, "entry-1", "https://billing.example.com").unwrap().header.tombstone);
    assert_eq!(a.capture(VAULT, NOW + 30), Captured::default(), "the revoke is written once");
    // Granted again: a newer version of the same record.
    a.store.vault_grant_add("entry-1", "https://billing.example.com", NOW + 40, 1).unwrap();
    assert_eq!(a.capture(VAULT, NOW + 40), Captured { grants: 1, ..Captured::default() });
    assert!(!grant_record(&a, VAULT, "entry-1", "https://billing.example.com").unwrap().header.tombstone);
}

#[test]
fn archiving_an_entry_here_ends_nothing_for_the_other_machines() {
    let mut a = machine("a", 1);
    a.store.vault_insert(&row("entry-1", "Invoice provider key", VAULT, "{}")).unwrap();
    a.store.vault_grant_add("entry-1", "https://billing.example.com", NOW, 1).unwrap();
    assert_eq!(a.capture(VAULT, NOW), Captured { written: 1, grants: 1, ..Captured::default() });
    assert!(a.store.vault_archive("entry-1", NOW + 5, "builder", "tidying test entries for task 31020").unwrap());
    assert_eq!(a.capture(VAULT, NOW + 10), Captured::default(), "neither the entry's record nor its grant is ended");
    assert!(!grant_record(&a, VAULT, "entry-1", "https://billing.example.com").unwrap().header.tombstone);
    a.store.vault_unarchive("entry-1").unwrap();
    assert_eq!(a.capture(VAULT, NOW + 20), Captured::default(), "and restoring it writes nothing new");
}

/// A machine with one shared entry and its site grant written, and the two records' ids.
fn shared_entry() -> (Machine, String, String) {
    let mut a = machine("a", 1);
    a.store.vault_insert(&row("entry-1", "Invoice provider key", VAULT, "{}")).unwrap();
    a.store.vault_grant_add("entry-1", "https://billing.example.com", NOW, 1).unwrap();
    assert_eq!(a.capture(VAULT, NOW), Captured { written: 1, grants: 1, ..Captured::default() });
    let entry = a.record(VAULT, "entry-1").unwrap().header.record;
    let grant = grant_record(&a, VAULT, "entry-1", "https://billing.example.com").unwrap().header.record;
    (a, entry, grant)
}

impl Machine {
    fn ended(&self, record: &str) -> bool {
        log::current(&self.store.conn().lock().unwrap(), VAULT, record).unwrap().expect("the record is in the log").header.tombstone
    }

    /// Archived long enough ago that the cleanup takes it.
    fn archive_long_ago(&self, entry: &str) {
        assert!(self.store.vault_archive(entry, 1, "builder", "tidying test entries for task 31020").unwrap());
    }

    fn line(&self, entry: &str, action: &str) {
        crate::backend::vault::record(&self.store, entry, "Invoice provider key", "Vault", action, "", "done");
    }
}

#[test]
fn cleaning_up_an_archived_entry_ends_nothing_for_the_other_machines() {
    let (mut a, entry, grant) = shared_entry();
    a.archive_long_ago("entry-1");
    tidy::purge(&a.store);
    assert!(a.store.vault_get_any("entry-1").unwrap().is_none(), "it is gone here");
    assert_eq!(a.capture(VAULT, NOW + 10).tombstoned, 0);
    assert!(!a.ended(&entry) && !a.ended(&grant));
}

#[test]
fn the_cleanup_forgets_what_was_written_even_with_no_history_line_for_it() {
    let (mut a, entry, grant) = shared_entry();
    a.archive_long_ago("entry-1");
    assert_eq!(a.store.vault_purge_archived(NOW, |_| false).unwrap().len(), 1);
    assert_eq!(a.capture(VAULT, NOW + 10).tombstoned, 0);
    assert!(!a.ended(&entry) && !a.ended(&grant));
}

#[test]
fn an_entry_cleaned_up_before_an_upgrade_and_not_yet_captured_ends_nothing() {
    let (mut a, entry, grant) = shared_entry();
    // What an earlier version's cleanup left: the entry gone and its line written, with what was written of it still noted.
    a.store.vault_delete("entry-1").unwrap();
    a.line("entry-1", tidy::REMOVED);
    assert_eq!(a.capture(VAULT, NOW + 10).tombstoned, 0);
    assert!(!a.ended(&entry) && !a.ended(&grant));
}

#[test]
fn deleting_an_entry_still_ends_it_for_the_other_machines() {
    let (mut a, entry, grant) = shared_entry();
    // An earlier cleanup of the same id does not make a later Delete stay here.
    a.line("entry-1", tidy::REMOVED);
    a.archive_long_ago("entry-1");
    crate::backend::vault::delete(&a.store, "entry-1").unwrap();
    assert_eq!(a.capture(VAULT, NOW + 10).tombstoned, 2);
    assert!(a.ended(&entry) && a.ended(&grant));
}

#[test]
fn a_grant_follows_its_entry_out_of_a_vault_and_one_of_an_entry_that_stays_here_is_kept() {
    let mut a = machine("a", 1);
    a.store.vault_insert(&row("entry-1", "Invoice provider key", VAULT, "{}")).unwrap();
    let own = format!("{{\"{PROFILE}\":\"profile:agent-own\"}}");
    a.store.vault_insert(&row("signin", "A sign-in", VAULT, &own)).unwrap();
    a.store.vault_grant_add("entry-1", "https://billing.example.com", NOW, 1).unwrap();
    a.store.vault_grant_add("signin", "https://billing.example.com", NOW, 1).unwrap();
    assert_eq!(a.capture(VAULT, NOW).grants, 1, "the grant of an entry that stays here does not go");
    assert!(a.store.vault_link_primary("signin").unwrap().is_none());
    // The entry moves to another Vault: its grant ends here and is written there.
    a.store.vault_move_entry("entry-1", "vault-b").unwrap();
    assert_eq!(a.capture(VAULT, NOW + 10).tombstoned, 1);
    assert!(grant_record(&a, VAULT, "entry-1", "https://billing.example.com").unwrap().header.tombstone);
    assert_eq!(a.capture("vault-b", NOW + 20).grants, 1);
    assert!(!grant_record(&a, "vault-b", "entry-1", "https://billing.example.com").unwrap().header.tombstone);
}

#[test]
fn only_a_site_grant_is_written_and_an_agent_s_or_a_setting_s_never_leaves_the_machine() {
    let mut a = machine("a", 1);
    a.store.vault_insert(&row("entry-1", "Invoice provider key", VAULT, "{}")).unwrap();
    a.store.vault_grant_add("entry-1", "https://billing.example.com", NOW, 1).unwrap();
    a.store.vault_grant_add("entry-1", "signin:agent-x|profile-y|https://billing.example.com", NOW, 1).unwrap();
    a.store.vault_grant_add("entry-1", "setting:example-setting", NOW, 1).unwrap();
    a.store.vault_grant_add("entry-1", "shell:agent-x|prompt:0123", NOW, 1).unwrap();
    assert_eq!(a.capture(VAULT, NOW), Captured { written: 1, grants: 1, ..Captured::default() });
    assert!(grant_record(&a, VAULT, "entry-1", "https://billing.example.com").is_some());
    for key in ["signin:agent-x|profile-y|https://billing.example.com", "setting:example-setting", "shell:agent-x|prompt:0123"] {
        assert!(grant_record(&a, VAULT, "entry-1", key).is_none(), "{key} is not written");
    }
    assert_eq!(a.capture(VAULT, NOW + 10), Captured::default());
}

#[test]
fn a_line_made_after_its_entry_moved_to_another_vault_goes_to_that_vault_and_not_to_this_one() {
    let mut a = machine("a", 1);
    a.store.vault_insert(&row("entry-1", "Invoice provider key", VAULT, "{}")).unwrap();
    a.capture(VAULT, NOW);
    assert!(a.store.vault_move_entry("entry-1", "vault-b").unwrap());
    let line = a.store.vault_activity_add(&made("entry-1", "Invoice provider key", "revealed")).unwrap();
    assert_eq!(a.capture(VAULT, NOW + 10), Captured::default(), "the first Vault leaves the entry and its line alone");
    assert!(a.line_record(VAULT, line.seq).is_none());
    assert_eq!(a.capture("vault-b", NOW + 20), Captured { written: 1, tombstoned: 1, lines: 1, ..Captured::default() });
    assert!(a.line_record("vault-b", line.seq).is_some());
}

#[test]
fn a_line_of_an_entry_that_stays_on_this_machine_is_not_written_even_after_it_was_written_before() {
    let mut a = machine("a", 1);
    a.store.vault_insert(&row("entry-1", "Invoice provider key", VAULT, "{}")).unwrap();
    a.capture(VAULT, NOW);
    // The entry's profile is gone: it stays here from now on.
    a.store.vault_run_sql_for_tests(&format!("UPDATE db_vault_entries SET fields = '{{\"{PROFILE}\":\"profile:agent-own\"}}' WHERE id = 'entry-1'"));
    let line = a.store.vault_activity_add(&made("entry-1", "Invoice provider key", "revealed")).unwrap();
    assert_eq!(a.capture(VAULT, NOW + 10), Captured::default());
    assert!(a.line_record(VAULT, line.seq).is_none());
}

#[test]
fn the_delete_line_of_an_entry_is_written_though_a_capture_ran_before_it_was_made() {
    let mut a = machine("a", 1);
    a.store.vault_insert(&row("entry-1", "Invoice provider key", VAULT, "{}")).unwrap();
    a.capture(VAULT, NOW);
    // A delete takes the entry first and writes its line after: a capture can run between the two.
    a.store.vault_delete("entry-1").unwrap();
    assert_eq!(a.capture(VAULT, NOW + 10), Captured { tombstoned: 1, ..Captured::default() });
    let line = a.store.vault_activity_add(&made("entry-1", "Invoice provider key", "deleted")).unwrap();
    assert_eq!(a.capture(VAULT, NOW + 20), Captured { lines: 1, ..Captured::default() });
    assert!(a.line_record(VAULT, line.seq).is_some());
    // A later entry of the same id in another Vault keeps its lines to itself.
    a.store.vault_insert(&row("entry-1", "Invoice provider key", "vault-b", "{}")).unwrap();
    let other = a.store.vault_activity_add(&made("entry-1", "Invoice provider key", "revealed")).unwrap();
    assert_eq!(a.capture(VAULT, NOW + 30), Captured::default());
    assert!(a.line_record(VAULT, other.seq).is_none());
}

#[test]
fn a_grant_read_before_its_entry_was_deleted_and_made_again_is_not_given_to_the_new_one() {
    let (mut a, _, _) = shared_entry();
    // A capture reads the grants before the entries. The entry is deleted and made again between the two reads.
    let read = kinds::read(&a.store, VAULT).unwrap();
    a.store.vault_delete("entry-1").unwrap();
    let mut again = row("entry-1", "Invoice provider key", VAULT, "{}");
    again.created_at = 2;
    a.store.vault_insert(&again).unwrap();
    let mut prepared = prepare(&a.store, VAULT, &key(), &Known(&[])).unwrap();
    prepared.more = read;
    {
        let mut signer = Signer { machine: &a.id, private: &a.private, clock: &mut a.clock };
        write_prepared(&a.store.conn().lock().unwrap(), &mut signer, &a.ring, &prepared, NOW + 10).unwrap();
    }
    assert!(grant_record(&a, VAULT, "entry-1", "https://billing.example.com").is_none(), "nothing gives the new entry the site");
}

#[test]
fn what_a_machine_wrote_beyond_a_removal_is_written_again_at_the_new_epoch_by_the_layer_and_still_opens() {
    let mut a = machine("a", 1);
    a.store.vault_insert(&row("entry-1", "Invoice provider key", VAULT, "{}")).unwrap();
    a.capture(VAULT, NOW);
    a.store.vault_insert(&row("entry-2", "Second key", VAULT, "{}")).unwrap();
    a.capture(VAULT, NOW + 10);
    let second = a.record(VAULT, "entry-2").unwrap();
    assert_eq!(second.header.epoch, 0);
    // A member is removed: the others had a's first record and not the second, so the second is cut off.
    a.ring.insert(1, Zeroizing::new([9u8; 32]));
    log::set_epoch(&a.store.conn().lock().unwrap(), VAULT, 1, &[("a".to_string(), 1u64)].into_iter().collect()).unwrap();
    let again = {
        let mut signer = Signer { machine: &a.id, private: &a.private, clock: &mut a.clock };
        crate::backend::user_sync::ops::reissue(&a.store.conn().lock().unwrap(), &mut signer, &a.ring, VAULT, NOW + 20).unwrap()
    };
    assert_eq!(again, 1, "only the record the others never had is written again");
    let now = a.record(VAULT, "entry-2").unwrap();
    assert_eq!(now.header.epoch, 1, "at the new epoch");
    assert_eq!(opened(&a.ring, &now).label, "Second key", "and it opens with the new key, whole");
    assert_eq!(a.record(VAULT, "entry-1").unwrap().header.epoch, 0, "what the others had stays as it was");
}

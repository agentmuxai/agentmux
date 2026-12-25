// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A Vault shared on the LAN between two in-process installs, each with its own store: turning LAN on makes the collection,
//! a machine proven to be the person's own is offered it and joins at once, the Vault appears there labelled with the machine
//! it came from and with no agent allowed, and the records of its entries follow through a real round. A Vault and its
//! collection have different ids, so two machines can both share Personal. An unproven machine is offered nothing. Every
//! value is invented.

use std::collections::BTreeMap;

use agentmux_common::jekt_sign::generate_lan_keypair;

use super::*;
use crate::backend::storage::store::Store;
use crate::backend::storage::vault::{VaultActivityRow, VaultInfoRow, VaultRow};
use crate::backend::storage::vault_versions::VaultVersionRow;
use crate::backend::user_sync::adapter::AdapterSource;
use crate::backend::user_sync::hlc::Clock;
use crate::backend::user_sync::lock::{self, LEASE_MS};
use crate::backend::user_sync::log::{self, Signer};
use crate::backend::user_sync::members::{Change, Policy};
use crate::backend::user_sync::served;
use crate::backend::user_sync::ops::{Held, JoinReq, Joined, KeysAns, KeysReq, MembersAns, MembersReq, PullAns, PullReq, PushAns, PushReq, Trust};
use crate::backend::user_sync::round::{still_names, sync_collection, tell_removed, CallError, Ended, PeerCalls, Round, Session};
use crate::backend::user_sync::status;
use crate::backend::user_sync::within::{within_keyed, Identity};
use crate::backend::vault::seal::{self, Parts};
use crate::backend::vault::sync_adapter::VaultSource;
use crate::backend::vault::sharing_rejoin;
use crate::backend::vault::sharing_question;
use crate::backend::vault::sharing_remove;
use crate::backend::vault::sharing_review;
use crate::backend::vault::sharing_stop;
use crate::backend::vault::versions::KEPT_PREFIX;
use crate::backend::vault::sync_pass::{self, Pass};
use crate::backend::vault::vaults;
use crate::backend::vault::sync_record::Known;
use crate::backend::vault::endpoint_key;

const NOW: i64 = 1_800_000_000_000;
const WORK: &str = "vault-aaaaaaaaaaaa";
const VALUE: &str = "sk_test_invented_value_0001";

struct Machine {
    id: String,
    private: [u8; 32],
    public: [u8; 32],
    store: Store,
}

fn machine(seed: u8) -> Machine {
    let store = Store::open_in_memory().unwrap();
    store.apply_identity_schema_for_tests().unwrap();
    let (_, private) = generate_lan_keypair([seed; 32]);
    let public = ed25519_dalek::SigningKey::from_bytes(&private).verifying_key().to_bytes();
    let id = Subject::machine(&private, &[seed.wrapping_add(100); 32], "label").unwrap().id;
    Machine { id, private, public, store }
}

impl Machine {
    /// One step of the layer on this machine, the other side being proven (or not) to be the person's own.
    fn step<R>(&self, proven: impl Into<Trust>, f: impl FnOnce(&mut Ctx) -> R) -> R {
        let me = Identity { instance_id: &self.id, public_key: self.public, private_key: self.private };
        within_keyed(&self.store, &me, proven, NOW, Some(seal::test_key()), f).unwrap()
    }

    fn add_vault(&self, id: &str, name: &str) {
        self.store.vault_add(&VaultInfoRow { id: id.into(), name: name.into(), agents: "all".into(), agent_ids: "[]".into(), position: 1, created_at: 1 }).unwrap();
    }

    fn add_entry(&self, id: &str, label: &str, vault: &str) {
        let parts = Parts(BTreeMap::from([("value".to_string(), VALUE.to_string())]));
        let row = VaultRow {
            id: id.into(),
            kind: "api-key".into(),
            label: label.into(),
            fields: "{}".into(),
            tags: "[]".into(),
            sealed: seal::seal(&seal::test_key(), id, &parts).unwrap(),
            created_at: 1,
            updated_at: 1,
            last_used_at: 0,
            vault_id: vault.into(),
        };
        self.store.vault_insert(&row).unwrap();
    }

    /// Turns LAN on for the Vault; the collection's id.
    fn share(&self, vault: &str, label: &str) -> String {
        self.step(true, |ctx| turn_on_lan(ctx, vault, label)).unwrap()
    }

    /// Writes what changed in the Vault into its collection, as the capture does.
    fn capture(&self, vault: &str, at: i64) -> usize {
        let collection = collection_of(&self.store, vault);
        let ring = self.step(false, |ctx| ctx.keys.ring(&collection));
        let mut clock = Clock::new(&self.id);
        let mut signer = Signer { machine: &self.id, private: &self.private, clock: &mut clock };
        sync_capture::capture(&self.store, &mut signer, vault, &ring, &seal::test_key(), &Known(&[]), at).unwrap().written
    }

    /// One pass of the Vault's side of sync: what changed here into the log, and what the rounds brought into the Vault.
    fn pass(&self, at: i64) -> Pass {
        let me = Identity { instance_id: &self.id, public_key: self.public, private_key: self.private };
        sync_pass::run(&self.store, &me, &seal::test_key(), &Known(&[]), at, true, None).unwrap()
    }

    /// A pass with no round since the last record was put off.
    fn pass_before_a_round(&self, at: i64) -> Pass {
        let me = Identity { instance_id: &self.id, public_key: self.public, private_key: self.private };
        sync_pass::run(&self.store, &me, &seal::test_key(), &Known(&[]), at, false, None).unwrap()
    }

    /// A pass that may write only for the collections in `verified` (a round has finished in them).
    fn pass_in(&self, at: i64, verified: &std::collections::BTreeSet<String>) -> Pass {
        let me = Identity { instance_id: &self.id, public_key: self.public, private_key: self.private };
        sync_pass::run(&self.store, &me, &seal::test_key(), &Known(&[]), at, true, Some(verified)).unwrap()
    }

    /// The label of the entry the Vault `vault` holds as `link`, if it is there.
    fn label_in(&self, vault: &str, link: &str) -> Option<String> {
        let id = self.store.vault_entry_of_link(link).unwrap()?;
        self.store.vault_get_any(&id).unwrap().filter(|r| r.vault_id == vault).map(|r| r.label)
    }

    /// How many records of the collection this machine's log holds.
    fn records(&self, collection: &str) -> usize {
        log::since(&self.store.conn().lock().unwrap(), collection, &log::Vector::new(), 1000).unwrap().len()
    }
}

/// The calls of `asker` to `host`, answered by the real ops of `host`, which proves the asker to be the person's own.
struct Link<'a> {
    asker: String,
    host: &'a Machine,
}

fn refused(e: OpError) -> CallError {
    CallError::Refused(e.code().to_string())
}

impl PeerCalls for Link<'_> {
    fn hello(&mut self, collections: &[String]) -> Result<Vec<Held>, CallError> {
        self.host.step(true, |ctx| ops::hello(ctx, &self.asker, collections)).map_err(refused)
    }
    fn members(&mut self, req: &MembersReq) -> Result<MembersAns, CallError> {
        self.host.step(true, |ctx| ops::members(ctx, &self.asker, req)).map_err(refused)
    }
    fn keys(&mut self, req: &KeysReq) -> Result<KeysAns, CallError> {
        self.host.step(true, |ctx| ops::keys(ctx, &self.asker, req)).map_err(refused)
    }
    fn pull(&mut self, req: &PullReq) -> Result<PullAns, CallError> {
        self.host.step(true, |ctx| ops::pull(ctx, &self.asker, req)).map_err(refused)
    }
    fn push(&mut self, req: &PushReq) -> Result<PushAns, CallError> {
        let source: &dyn AdapterSource = &VaultSource;
        self.host
            .step(true, |ctx| {
                let conn = ctx.conn;
                source.using(conn, |adapter| ops::push(ctx, &self.asker, req, adapter))
            })
            .map_err(refused)
    }
}

/// A machine as the asking side of a round.
struct Mine<'a>(&'a Machine);

impl Session for Mine<'_> {
    fn with<R>(&mut self, f: impl FnOnce(&mut Ctx) -> R) -> Result<R, String> {
        let me = Identity { instance_id: &self.0.id, public_key: self.0.public, private_key: self.0.private };
        within_keyed(&self.0.store, &me, false, NOW, Some(seal::test_key()), f)
    }
}

/// `asker` runs one round of `collection` with `host`.
fn round(asker: &Machine, host: &Machine, collection: &str) -> Round {
    // As the loop asks: a round only with a computer the asker lists. One it has removed is only told that it was.
    let listed = sharing_remove::machines(&asker.store.conn().lock().unwrap(), collection).iter().any(|m| m.id == host.id);
    if !listed {
        return tell(asker, host, collection);
    }
    let r = sync_collection(&mut Mine(asker), &mut Link { asker: asker.id.clone(), host }, collection, &VaultSource);
    // As the loop notes it, for what stopping may delete.
    status::note_same(collection, &host.id, NOW, &r.ended);
    r
}

/// The call the loop makes to a computer that `asker` has removed.
fn tell(asker: &Machine, host: &Machine, collection: &str) -> Round {
    tell_removed(&mut Mine(asker), &mut Link { asker: asker.id.clone(), host }, collection)
}

/// `b` joins a Vault `a` offers, as the loop does: asks what is offered, joins, and takes the chain and the keys.
fn b_joins(a: &Machine, b: &Machine, a_label: &str) -> Arrival {
    let offer = a.step(true, |ctx| offers(ctx, &b.id)).unwrap().remove(0);
    assert!(b.step(false, |ctx| wants(ctx, &offer)));
    let me = b.step(false, |ctx| me(ctx, "b-host")).unwrap();
    let joined = a.step(true, |ctx| ops::join(ctx, &b.id, &JoinReq { collection: offer.collection.clone(), subject: me })).unwrap();
    let Joined::Added { entries, keys, sigs } = joined else { panic!("a proven machine joins at once") };
    b.step(false, |ctx| arrive(ctx, &a.id, a_label, &offer, entries, keys, sigs)).unwrap()
}

fn shared_work_on_a(a: &Machine) -> String {
    a.add_vault(WORK, "Work");
    a.add_entry("entry-1", "Invoice provider key", WORK);
    a.share(WORK, "maple-laptop")
}

#[path = "sharing_rejoin_tests.rs"]
mod rejoin;

#[test]
fn a_vault_turned_on_for_the_lan_appears_on_the_other_machine_with_no_agent_allowed_and_its_records_follow() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    assert!(collection.starts_with("vsync-") && collection != WORK, "the collection has an id of its own");
    let here = get(&a.store.conn().lock().unwrap(), WORK).unwrap().unwrap();
    assert_eq!((here.role, here.collection.as_str()), (Role::Origin, collection.as_str()));
    assert_eq!(a.capture(WORK, NOW), 1, "the entry is a record of the collection");
    assert_eq!(a.records(&collection), 1);
    assert_eq!(a.records(WORK), 0, "nothing is written under the Vault's own id");

    let arrival = b_joins(&a, &b, "maple-laptop");
    assert_eq!((arrival.name.as_str(), arrival.collection.as_str()), ("Work (from maple-laptop)", collection.as_str()));
    assert_ne!(arrival.vault_id, WORK, "the Vault here has an id of its own");
    let info = b.store.vault_info(&arrival.vault_id).unwrap().expect("the Vault is on b");
    assert_eq!((info.name.as_str(), info.agents.as_str()), ("Work (from maple-laptop)", "none"), "agents on b cannot use it until the person allows them");
    let there = get(&b.store.conn().lock().unwrap(), &arrival.vault_id).unwrap().unwrap();
    assert_eq!((there.role, there.collection.as_str(), there.from_machine.as_str(), there.from_label.as_str()), (Role::Replica, collection.as_str(), a.id.as_str(), "maple-laptop"));

    // A real round: b asks a for what it lacks.
    let first = round(&b, &a, &collection);
    assert!(matches!(first.ended, Ended::Synced), "the round finished");
    assert!(!first.rewound);
    assert_eq!(b.records(&collection), 1, "the entry's sealed record reached b");

    // An entry changed on a reaches b the same way, as the next version of the same record.
    let mut edited = a.store.vault_get("entry-1").unwrap().unwrap();
    edited.label = "Invoice provider key (live)".into();
    a.store.vault_update(&edited).unwrap();
    assert_eq!(a.capture(WORK, NOW + 10), 1);
    let again = round(&b, &a, &collection);
    assert!(matches!(again.ended, Ended::Synced) && again.pulled == 1, "the round took the new version");
    assert_eq!(b.records(&collection), 2, "the new version is kept beside the first");
}

#[test]
fn two_machines_that_both_share_personal_hold_two_collections_and_neither_mixes_into_the_other() {
    let (a, b) = (machine(1), machine(2));
    a.add_entry("a-entry", "A's key", "personal");
    b.add_entry("b-entry", "B's key", "personal");
    let (ca, cb) = (a.share("personal", "maple-laptop"), b.share("personal", "b-host"));
    assert_ne!(ca, cb, "each machine's Personal is a collection of its own");
    assert_eq!((a.capture("personal", NOW), b.capture("personal", NOW)), (1, 1));

    let on_b = b_joins(&a, &b, "maple-laptop");
    let on_a = b_joins(&b, &a, "b-host");
    assert_eq!(on_b.name, "Personal (from maple-laptop)");
    assert_eq!(on_a.name, "Personal (from b-host)");
    assert_ne!((on_b.vault_id.as_str(), on_a.vault_id.as_str()), ("personal", "personal"), "each is a Vault beside the one that is already there");

    assert!(matches!(round(&b, &a, &ca).ended, Ended::Synced));
    assert!(matches!(round(&a, &b, &cb).ended, Ended::Synced));
    assert_eq!((b.records(&ca), b.records(&cb)), (1, 1), "b holds a's entry under a's collection and its own under its own");
    assert_eq!((a.records(&ca), a.records(&cb)), (1, 1));
    // What came from the other machine is not written back as a version made here.
    assert_eq!((a.capture("personal", NOW + 10), b.capture("personal", NOW + 10)), (0, 0));
    assert_eq!(b.records(&cb), 1);
}

#[test]
fn a_machine_that_is_not_proven_to_be_the_persons_own_is_offered_nothing_and_does_not_join() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    assert!(a.step(false, |ctx| offers(ctx, &b.id)).unwrap().is_empty(), "it is not told a Vault exists");
    let me = b.step(false, |ctx| me(ctx, "b-host")).unwrap();
    let joined = a.step(false, |ctx| ops::join(ctx, &b.id, &JoinReq { collection: collection.clone(), subject: me }));
    assert_eq!(joined, Err(ops::OpError::NotMember), "it is answered as a stranger is, and no person is asked about it");
    assert!(a.step(false, |ctx| ctx.pending.is_empty()));
    assert!(list(&b.store.conn().lock().unwrap()).unwrap().is_empty());
}

#[test]
fn a_machine_that_is_already_a_member_is_not_offered_the_vault_again() {
    let (a, b) = (machine(1), machine(2));
    shared_work_on_a(&a);
    b_joins(&a, &b, "maple-laptop");
    assert!(a.step(true, |ctx| offers(ctx, &b.id)).unwrap().is_empty());
}

#[test]
fn a_vault_is_turned_on_once_and_only_if_it_is_here() {
    let a = machine(1);
    a.add_vault(WORK, "Work");
    assert_eq!(a.step(true, |ctx| turn_on_lan(ctx, "vault-bbbbbbbbbbbb", "x")), Err(ShareError::NoSuchVault));
    assert!(a.step(true, |ctx| turn_on_lan(ctx, WORK, "x")).is_ok());
    assert_eq!(a.step(true, |ctx| turn_on_lan(ctx, WORK, "x")), Err(ShareError::AlreadyShared));
}

#[test]
fn an_install_that_does_not_hold_the_computers_sync_lock_shares_nothing() {
    let a = machine(1);
    a.add_vault(WORK, "Work");
    log::init(&a.store.conn().lock().unwrap()).unwrap();
    lock::acquire(&a.store.conn().lock().unwrap(), "another-install", NOW, LEASE_MS).unwrap();
    assert_eq!(a.step(true, |ctx| turn_on_lan(ctx, WORK, "x")), Err(ShareError::NotActive));
    assert!(get(&a.store.conn().lock().unwrap(), WORK).unwrap().is_none(), "no row, no collection");
}

#[test]
fn a_vault_this_machine_declined_or_already_has_or_that_is_not_a_vaults_collection_is_not_taken() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    let offer = a.step(true, |ctx| offers(ctx, &b.id)).unwrap().remove(0);
    assert!(b.step(false, |ctx| wants(ctx, &offer)));
    crate::backend::user_sync::declined::decline(&b.store.conn().lock().unwrap(), &collection, NOW).unwrap();
    assert!(!b.step(false, |ctx| wants(ctx, &offer)), "declined: not asked for again");
    crate::backend::user_sync::declined::clear(&b.store.conn().lock().unwrap(), &collection).unwrap();
    assert!(b.step(false, |ctx| wants(ctx, &offer)));
    b_joins(&a, &b, "maple-laptop");
    assert!(!b.step(false, |ctx| wants(ctx, &offer)), "it is a member already");
    let odd = Offer { collection: "personal".into(), kind: "vault".into(), name: "Personal".into() };
    assert!(!b.step(false, |ctx| wants(ctx, &odd)), "an offer cannot name a Vault's own id");
    let kanban = Offer { collection: "vsync-cccccccccccccccccccccccccccccccc".into(), kind: "kanban".into(), name: String::new() };
    assert!(!b.step(false, |ctx| wants(ctx, &kanban)));
}

#[test]
fn two_vaults_named_alike_arrive_under_names_that_say_where_from() {
    let (a, b) = (machine(1), machine(2));
    shared_work_on_a(&a);
    b.add_vault("vault-dddddddddddd", "Work (from maple-laptop)");
    let arrival = b_joins(&a, &b, "maple-laptop");
    assert_eq!(arrival.name, "Work (from maple-laptop) 2", "the name is never one another Vault has");
}

#[test]
fn what_a_pass_writes_and_a_round_brings_reaches_the_vault_on_the_other_machine_whatever_was_done() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    let record = crate::backend::vault::link_ids(&a.store, &["entry-1"]).unwrap()["entry-1"].clone();
    assert_eq!(a.pass(NOW).captured.written, 1, "the pass writes the entry into the log");
    let arrival = b_joins(&a, &b, "maple-laptop");

    // The round brings the record into b's log, and the next pass puts it in the Vault there.
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert_eq!(b.label_in(&arrival.vault_id, &record), None, "a round writes the log, not the Vault");
    let taken = b.pass(NOW + 1);
    assert_eq!(taken.taken, 1, "the pass over b: {taken:?}");
    assert_eq!(b.label_in(&arrival.vault_id, &record).as_deref(), Some("Invoice provider key"));
    assert!(!b.pass(NOW + 2).changed(), "what was taken is not written back as a change made here, and is not taken twice");

    // A change on a follows on, as the entry's next value.
    let mut edited = a.store.vault_get("entry-1").unwrap().unwrap();
    edited.label = "Invoice provider key (live)".into();
    a.store.vault_update(&edited).unwrap();
    assert_eq!(a.pass(NOW + 10).captured.written, 1);
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert_eq!(b.pass(NOW + 11).taken, 1);
    assert_eq!(b.label_in(&arrival.vault_id, &record).as_deref(), Some("Invoice provider key (live)"));
    assert_eq!(b.pass(NOW + 12).captured.written, 0);

    // A delete on a waits one round on b, in case the entry moved to another Vault, and then removes it.
    a.store.vault_delete("entry-1").unwrap();
    assert_eq!(a.pass(NOW + 20).captured.tombstoned, 1);
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    let put_off = b.pass_before_a_round(NOW + 21);
    assert_eq!((put_off.waiting, put_off.put_off), (1, 1));
    let again = b.pass_before_a_round(NOW + 22);
    assert_eq!((again.taken, again.put_off), (0, 0), "no round since: it waits");
    assert_eq!(b.label_in(&arrival.vault_id, &record).as_deref(), Some("Invoice provider key (live)"));
    assert_eq!(b.pass(NOW + 23).taken, 1);
    assert_eq!(b.label_in(&arrival.vault_id, &record), None, "the entry is gone from b's Vault");
}

#[test]
fn a_vault_not_yet_verified_takes_no_record_until_it_is() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    b_joins(&a, &b, "maple-laptop");
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    let mut verified = std::collections::BTreeSet::new();
    assert_eq!(b.pass_in(NOW + 1, &verified).taken, 0);
    assert!(b.store.vault_list().unwrap().is_empty());
    verified.insert(collection.clone());
    assert_eq!(b.pass_in(NOW + 2, &verified).taken, 1);
}

#[test]
fn a_machine_that_shares_nothing_does_nothing_in_a_pass_and_makes_no_table() {
    let a = machine(1);
    a.add_vault(WORK, "Work");
    a.add_entry("entry-1", "Invoice provider key", WORK);
    assert_eq!(a.pass(NOW), Pass::default());
    let made: i64 = a.store.conn().lock().unwrap().query_row("SELECT COUNT(*) FROM sqlite_master WHERE name = 'db_vault_sharing'", [], |r| r.get(0)).unwrap();
    assert_eq!(made, 0);
}

fn identity(m: &Machine) -> Identity<'_> {
    Identity { instance_id: &m.id, public_key: m.public, private_key: m.private }
}

/// Stop syncing on `m`, its Vault open.
fn stop(m: &Machine, vault: &str, at: i64) -> Result<sharing_stop::Stopped, ShareError> {
    sharing_stop::stop(&m.store, &identity(m), Some(&seal::test_key()), &Known(&[]), vault, at, true)
}

#[test]
fn stopping_syncing_where_a_vault_arrived_deletes_the_copy_and_the_vault_is_not_taken_again() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let arrival = b_joins(&a, &b, "maple-laptop");
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert_eq!(b.pass(NOW + 1).taken, 1);

    let stopped = stop(&b, &arrival.vault_id, NOW + 2).unwrap();
    assert_eq!((stopped.role, stopped.entries_deleted), (Role::Replica, Some(1)));
    assert!(b.store.vault_info(&arrival.vault_id).unwrap().is_none(), "the Vault is gone here");
    assert!(b.store.vault_list().unwrap().is_empty(), "so are its entries");
    assert_eq!(b.records(&collection), 0, "the log holds nothing of it");
    assert!(list(&b.store.conn().lock().unwrap()).unwrap().is_empty());
    let keys: i64 = b.store.conn().lock().unwrap().query_row("SELECT COUNT(*) FROM db_sync_keys WHERE collection = ?1", [&collection], |r| r.get(0)).unwrap();
    assert_eq!(keys, 0, "nothing is left here that opens a later round");
    let offered = Offer { collection: collection.clone(), kind: "vault".into(), name: "Work".into() };
    assert!(!b.step(false, |ctx| wants(ctx, &offered)), "it is not taken again by itself");
    assert_eq!(b.pass(NOW + 3), Pass::default(), "a pass finds nothing to do");
    assert_eq!(a.store.vault_list().unwrap().len(), 1, "the Vault stays where it is on the other machine");
}

#[test]
fn an_edit_not_yet_sent_is_kept_whatever_the_clocks_say() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let arrival = b_joins(&a, &b, "maple-laptop");
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert_eq!(b.pass(NOW + 1).taken, 1);
    // b's clock is behind a's: its edit is stamped earlier than the version it took.
    let mut row = b.store.vault_list().unwrap().remove(0);
    row.label = "Changed here".into();
    row.updated_at = 2;
    b.store.vault_update(&row).unwrap();

    let locked = sharing_stop::stop(&b.store, &identity(&b), None, &Known(&[]), &arrival.vault_id, NOW + 2, true);
    assert_eq!(locked, Err(ShareError::Locked), "what is only here cannot be told: nothing is stopped");
    assert!(b.store.vault_info(&arrival.vault_id).unwrap().is_some());

    let stopped = stop(&b, &arrival.vault_id, NOW + 3).unwrap();
    assert_eq!((stopped.entries_deleted, stopped.entries_kept), (Some(0), 1));
    assert_eq!(b.store.vault_get(&row.id).unwrap().unwrap().label, "Changed here");
}

#[test]
fn an_entry_with_a_later_record_not_yet_in_the_vault_is_kept() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let arrival = b_joins(&a, &b, "maple-laptop");
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert_eq!(b.pass(NOW + 1).taken, 1);
    let mine = b.store.vault_list().unwrap().remove(0);
    let mut row = a.store.vault_list().unwrap().remove(0);
    row.label = "Changed on a".into();
    row.updated_at = NOW + 2;
    a.store.vault_update(&row).unwrap();
    assert_eq!(a.pass(NOW + 3).captured.written, 1);
    // It is in b's log and not yet in b's Vault.
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));

    let stopped = stop(&b, &arrival.vault_id, NOW + 4).unwrap();
    assert_eq!((stopped.entries_deleted, stopped.entries_kept), (Some(0), 1));
    assert_eq!(b.store.vault_get(&mine.id).unwrap().unwrap().label, mine.label, "what b had is what it keeps");
}

#[test]
fn stopping_syncing_keeps_an_entry_that_holds_a_value_a_conflict_kept() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let on_b = b_joins(&a, &b, "maple-laptop").vault_id;
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert_eq!(b.pass(NOW + 1).taken, 1);
    let (id, _) = held(&b, &on_b, "Invoice provider key").unwrap();
    change_value(&a, "entry-1", "changed on a", NOW + 2);
    a.pass(NOW + 2);
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    // b changes the value before it takes a's record: the change is in no log, and the take keeps it beside a's.
    change_value(&b, &id, "changed on b", NOW + 3);
    let ring = b.step(false, |ctx| ctx.keys.ring(&collection));
    let taker = crate::backend::vault::sync_take::Taker { machine: &b.id, store: &b.store, ring: &ring, key: &seal::test_key(), profiles: &Known(&[]) };
    taker.take_arrived(&collection, NOW + 4).unwrap();
    let kept = |id: &str| -> Vec<String> {
        let row = b.store.vault_get(id).unwrap().unwrap();
        b.store.vault_versions(id, row.created_at).unwrap().into_iter().filter(|v| v.state.starts_with(KEPT_PREFIX) && !v.sealed.is_empty()).map(|v| v.state).collect()
    };
    assert_eq!(held(&b, &on_b, "Invoice provider key").unwrap().1, "changed on a", "the entry is as a has it");
    assert_eq!(kept(&id).len(), 1, "and b's own value is only kept here");

    let stopped = stop(&b, &on_b, NOW + 5).unwrap();
    assert_eq!((stopped.entries_deleted, stopped.entries_kept), (Some(0), 1));
    assert_eq!(kept(&id).len(), 1, "neither the entry nor the kept value is gone");
}

#[test]
fn stopping_syncing_keeps_an_entry_that_has_a_value_only_this_machine_holds() {
    use crate::backend::vault::versions;
    let states = [versions::PENDING.to_string(), versions::SENT.to_string(), versions::INTERRUPTED.to_string(), versions::OVERTAKEN.to_string(), versions::failed_at(3), versions::PREVIOUS.to_string()];
    for state in states {
        let (a, b) = (machine(1), machine(2));
        let collection = shared_work_on_a(&a);
        a.pass(NOW);
        let on_b = b_joins(&a, &b, "maple-laptop").vault_id;
        assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
        assert_eq!(b.pass(NOW + 1).taken, 1);
        let (id, _) = held(&b, &on_b, "Invoice provider key").unwrap();
        let row = b.store.vault_get(&id).unwrap().unwrap();
        let beside = VaultVersionRow { seq: 0, entry_id: row.id.clone(), entry_created_at: row.created_at, sealed: row.sealed.clone(), replaced_at: NOW, replaced_by: "you".into(), how: "password change".into(), state: state.clone() };
        b.store.vault_version_add(&beside).unwrap();

        let stopped = stop(&b, &on_b, NOW + 5).unwrap();
        // A plain earlier value goes with the copy.
        let (deleted, kept) = if state == versions::PREVIOUS { (1, 0) } else { (0, 1) };
        assert_eq!((stopped.entries_deleted, stopped.entries_kept), (Some(deleted), kept), "{state}");
        assert_eq!(b.store.vault_get(&id).unwrap().is_some(), kept == 1, "{state}");
    }
}

#[test]
fn an_entry_that_cannot_be_opened_is_left_out_and_the_rest_is_shared() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.add_entry("entry-2", "Second key", WORK);
    a.pass(NOW);
    let on_b = b_joins(&a, &b, "maple-laptop").vault_id;
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    b.pass(NOW + 1);
    let mut row = a.store.vault_get("entry-1").unwrap().unwrap();
    row.sealed = vec![0; 16];
    a.store.vault_update(&row).unwrap();
    change_value(&a, "entry-2", "changed on a", NOW + 2);

    let pass = a.pass(NOW + 2);
    assert_eq!((pass.captured.written, pass.captured.tombstoned, pass.unreadable), (1, 0, 1));
    let line = crate::backend::vault::sharing_history::sync_line(&a.store.conn().lock().unwrap(), &collection, false, NOW + 2).unwrap();
    assert_eq!((line.state.as_str(), line.behind), ("unreadable", 1));
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    b.pass(NOW + 3);
    b.pass(NOW + 4);
    assert!(held(&b, &on_b, "Invoice provider key").is_some(), "what cannot be read here is not ended elsewhere");
    assert_eq!(held(&b, &on_b, "Second key").unwrap().1, "changed on a");
}

#[test]
fn two_passes_in_a_row_that_do_not_finish_are_not_in_sync() {
    let a = machine(1);
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    // Nothing more can be written into the log.
    a.store.conn().lock().unwrap().execute_batch("CREATE TRIGGER no_log BEFORE INSERT ON db_sync_log BEGIN SELECT RAISE(ABORT, 'no'); END").unwrap();
    change_value(&a, "entry-1", "changed", NOW + 1);
    let run = || sync_pass::run(&a.store, &identity(&a), &seal::test_key(), &Known(&[]), NOW + 1, true, None);
    let state = || crate::backend::vault::sharing_history::sync_line(&a.store.conn().lock().unwrap(), &collection, false, NOW + 1).map(|l| l.state);
    assert!(run().is_err());
    assert_ne!(state().as_deref(), Some("stalled"), "one alone may pass");
    assert!(run().is_err());
    assert_eq!(state().as_deref(), Some("stalled"));
    a.store.conn().lock().unwrap().execute_batch("DROP TRIGGER no_log").unwrap();
    run().unwrap();
    assert_ne!(state().as_deref(), Some("stalled"));
}

#[test]
fn a_value_kept_after_an_entry_was_judged_keeps_it_from_being_deleted() {
    let a = machine(1);
    a.add_vault(WORK, "Work");
    a.add_entry("entry-1", "Left as it was", WORK);
    let key = seal::test_key();
    let judged = sharing_stop::held_now(&a.store, vec!["entry-1".into()], &key, &Known(&[])).unwrap();
    // Between the judging and the delete: the entry is as it was, and a conflict has kept a value beside it.
    let row = a.store.vault_get("entry-1").unwrap().unwrap();
    let version = VaultVersionRow { seq: 0, entry_id: row.id.clone(), entry_created_at: row.created_at, sealed: row.sealed.clone(), replaced_at: NOW, replaced_by: "b".into(), how: "synced".into(), state: format!("{KEPT_PREFIX}changed on b") };
    a.store.vault_version_add(&version).unwrap();

    assert_eq!(sharing_stop::delete_judged(&a.store, WORK, &judged, &key, &Known(&[])).unwrap(), (0, 1));
    assert!(a.store.vault_get("entry-1").unwrap().is_some());
}

#[test]
fn an_entry_added_or_changed_after_it_was_judged_is_kept_not_deleted() {
    let a = machine(1);
    a.add_vault(WORK, "Work");
    a.add_entry("entry-same", "Left as it was", WORK);
    a.add_entry("entry-changed", "Before", WORK);
    let key = seal::test_key();
    let judged = sharing_stop::held_now(&a.store, vec!["entry-same".into(), "entry-changed".into()], &key, &Known(&[])).unwrap();
    // Between the judging and the delete.
    let mut row = a.store.vault_get("entry-changed").unwrap().unwrap();
    row.label = "After".into();
    a.store.vault_update(&row).unwrap();
    a.add_entry("entry-late", "Added late", WORK);

    assert_eq!(sharing_stop::delete_judged(&a.store, WORK, &judged, &key, &Known(&[])).unwrap(), (1, 2));
    assert!(a.store.vault_get("entry-same").unwrap().is_none());
    for id in ["entry-changed", "entry-late"] {
        assert_eq!(a.store.vault_get(id).unwrap().unwrap().vault_id, WORK, "{id}");
    }
}

#[test]
fn stopping_syncing_keeps_what_no_other_machine_has() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let arrival = b_joins(&a, &b, "maple-laptop");
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert_eq!(b.pass(NOW + 1).taken, 1);
    b.add_entry("entry-new", "Made here", &arrival.vault_id);
    assert_eq!(b.pass(NOW + 2).captured.written, 1, "written, but no machine has asked for it");
    vaults::update(&b.store, &arrival.vault_id, "Work", vaults::VaultAgents::All).unwrap();

    let stopped = stop(&b, &arrival.vault_id, NOW + 3).unwrap();
    assert_eq!((stopped.entries_deleted, stopped.entries_kept), (Some(1), 1));
    let left: Vec<(String, String)> = b.store.vault_list().unwrap().into_iter().map(|r| (r.id, r.vault_id)).collect();
    assert_eq!(left, [("entry-new".to_string(), arrival.vault_id.clone())]);
    assert!(b.store.vault_info(&arrival.vault_id).unwrap().is_some(), "the Vault stays with what it kept");
    assert!(get(&b.store.conn().lock().unwrap(), &arrival.vault_id).unwrap().is_none(), "and is not shared");
}

#[test]
fn an_entry_kept_from_a_vault_closed_to_agents_stays_closed_to_them() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let arrival = b_joins(&a, &b, "maple-laptop");
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert_eq!(b.pass(NOW + 1).taken, 1);
    b.add_entry("entry-new", "Made here", &arrival.vault_id);

    assert_eq!(stop(&b, &arrival.vault_id, NOW + 2).unwrap().entries_kept, 1);
    assert_eq!(b.store.vault_get("entry-new").unwrap().unwrap().vault_id, arrival.vault_id);
    assert_eq!(b.store.vault_info(&arrival.vault_id).unwrap().unwrap().agents, "none");
    assert!(endpoint_key::problem(&b.store, "entry-new", "uid-1").is_some(), "an agent is still refused it");
}

#[test]
fn a_stop_that_ended_half_way_is_finished_by_stopping_again() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let arrival = b_joins(&a, &b, "maple-laptop");
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert_eq!(b.pass(NOW + 1).taken, 1);
    b.add_entry("entry-new", "Made here", &arrival.vault_id);
    // As an error after the first step leaves it: the collection is forgotten, the Vault still says it is shared.
    crate::backend::user_sync::forget::forget_collection(&b.store.conn().lock().unwrap(), &collection).unwrap();

    let stopped = stop(&b, &arrival.vault_id, NOW + 2).unwrap();
    // Nothing says any more which entries another machine has, so all are kept.
    assert_eq!((stopped.entries_deleted, stopped.entries_kept), (Some(0), 2));
    assert!(b.store.vault_info(&arrival.vault_id).unwrap().is_some(), "the Vault stays with them");
    assert!(list(&b.store.conn().lock().unwrap()).unwrap().is_empty(), "and no longer says it is shared");
}

/// A Vault that arrived on `b` with two entries of `a`'s, taken; its id there.
fn arrived_with_two_entries(a: &Machine, b: &Machine) -> String {
    let collection = shared_work_on_a(a);
    a.add_entry("entry-2", "Second key", WORK);
    a.pass(NOW);
    let arrival = b_joins(a, b, "maple-laptop");
    assert!(matches!(round(b, a, &collection).ended, Ended::Synced));
    assert_eq!(b.pass(NOW + 1).taken, 2);
    arrival.vault_id
}

#[test]
fn an_entry_kept_on_stop_is_never_put_in_a_shared_vault() {
    let (a, b, c) = (machine(1), machine(2), machine(3));
    // Personal of b's goes to c before b has any other Vault to offer it.
    let personal = b.share("personal", "b-host");
    b_joins(&b, &c, "b-host");
    let on_b = arrived_with_two_entries(&a, &b);
    b.add_entry("entry-new", "Made here", &on_b);

    let stopped = stop(&b, &on_b, NOW + 2).unwrap();
    assert_eq!((stopped.entries_deleted, stopped.entries_kept), (Some(2), 1));
    assert_eq!(b.store.vault_get("entry-new").unwrap().unwrap().vault_id, on_b, "it stays where it was");
    assert!(get(&b.store.conn().lock().unwrap(), &on_b).unwrap().is_none(), "and that Vault is not shared");
    // What b then sends of Personal to the third computer.
    b.pass(NOW + 3);
    assert!(matches!(round(&c, &b, &personal).ended, Ended::Synced));
    c.pass(NOW + 4);
    assert!(c.store.vault_list().unwrap().is_empty(), "the third computer does not have it");
}

#[test]
fn a_part_way_stop_taken_up_long_after_keeps_every_entry_left() {
    let (a, b) = (machine(1), machine(2));
    let on_b = arrived_with_two_entries(&a, &b);
    let trigger = "BEFORE DELETE ON db_vault_entries WHEN old.label = 'Second key'";
    b.store.conn().lock().unwrap().execute_batch(&format!("CREATE TRIGGER fails {trigger} BEGIN SELECT RAISE(ABORT, 'no'); END")).unwrap();
    assert!(stop(&b, &on_b, NOW + 2).is_err());
    b.store.conn().lock().unwrap().execute_batch("DROP TRIGGER fails").unwrap();

    let stopped = stop(&b, &on_b, NOW + 3 + status::STALE_MS).unwrap();
    assert_eq!(stopped.entries_deleted, Some(0));
    assert!(held(&b, &on_b, "Second key").is_some(), "the others may not have it any more");
}

#[test]
fn a_stop_that_failed_at_any_step_ends_as_one_that_did_not_when_asked_again() {
    // With an entry only b has the Vault stays with it; with none the Vault goes.
    for made_here in [true, false] {
        for trigger in [
            "BEFORE DELETE ON db_sync_collections",
            "BEFORE DELETE ON db_vault_sync_members",
            "BEFORE DELETE ON db_vault_entries WHEN old.label = 'Invoice provider key'",
            "BEFORE DELETE ON db_vault_entries WHEN old.label = 'Second key'",
            "BEFORE DELETE ON db_vaults",
            "BEFORE DELETE ON db_vault_sharing",
        ] {
            // The Vault is not removed while it holds an entry, so there is no removal to fail.
            if made_here && trigger.ends_with("ON db_vaults") {
                continue;
            }
            let (a, b) = (machine(1), machine(2));
            let on_b = arrived_with_two_entries(&a, &b);
            if made_here {
                b.add_entry("entry-new", "Made here", &on_b);
            }
            b.store.conn().lock().unwrap().execute_batch(&format!("CREATE TRIGGER fails {trigger} BEGIN SELECT RAISE(ABORT, 'no'); END")).unwrap();
            assert!(stop(&b, &on_b, NOW + 2).is_err(), "{trigger}");
            b.store.conn().lock().unwrap().execute_batch("DROP TRIGGER fails").unwrap();

            stop(&b, &on_b, NOW + 3).unwrap();
            let left: Vec<String> = b.store.vault_list().unwrap().into_iter().map(|r| r.id).collect();
            let expected: &[&str] = if made_here { &["entry-new"] } else { &[] };
            assert_eq!(left, expected, "{trigger}");
            assert_eq!(b.store.vault_info(&on_b).unwrap().is_some(), made_here, "{trigger}: the Vault stays only with what it kept");
            assert!(list(&b.store.conn().lock().unwrap()).unwrap().is_empty(), "{trigger}: and no longer says it is shared");
        }
    }
}

#[test]
fn stopping_on_two_computers_one_after_the_other_leaves_an_entry_made_on_one_of_them_on_both() {
    let (a, b, c, collection, on_b, on_c) = three_in_work();
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    // The computer that made the Vault is off from here.
    b.add_entry("entry-new", "Made here", &on_b);
    assert_eq!(b.pass(NOW + 2).captured.written, 1);
    assert!(matches!(round(&c, &b, &collection).ended, Ended::Synced));
    assert_eq!(c.pass(NOW + 3).taken, 1);
    // Each has said to the other what it holds.
    assert!(matches!(round(&c, &b, &collection).ended, Ended::Synced));
    assert!(matches!(round(&b, &c, &collection).ended, Ended::Synced));

    stop(&b, &on_b, NOW + 4).unwrap();
    stop(&c, &on_c, NOW + 5).unwrap();
    assert!(held(&b, &on_b, "Made here").is_some(), "b still has it");
    assert!(held(&c, &on_c, "Made here").is_some(), "c still has it");
    assert!(held(&c, &on_c, "Invoice provider key").is_none(), "what the computer that made the Vault wrote is a copy");
}

#[test]
fn an_entry_written_by_the_computer_that_made_the_vault_is_kept_once_that_computer_is_removed() {
    let (a, b, c, collection, on_b, on_c) = three_in_work();
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    sharing_remove::remove_machine(&b.store, &identity(&b), &seal::test_key(), &on_b, &a.id, NOW + 2).unwrap();
    // Each asks the other, so c knows of the removal and has heard what b holds.
    assert!(matches!(round(&c, &b, &collection).ended, Ended::Synced));
    assert!(matches!(round(&b, &c, &collection).ended, Ended::Synced));
    c.pass(NOW + 3);

    let stopped = stop(&c, &on_c, NOW + 4).unwrap();
    assert_eq!((stopped.entries_deleted, stopped.entries_kept), (Some(0), 1));
    assert!(held(&c, &on_c, "Invoice provider key").is_some());
}

#[test]
fn an_entry_deleted_on_another_computer_and_still_here_is_kept() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let on_b = b_joins(&a, &b, "maple-laptop").vault_id;
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert_eq!(b.pass(NOW + 1).taken, 1);
    crate::backend::vault::delete(&a.store, "entry-1").unwrap();
    assert_eq!(a.pass(NOW + 2).captured.tombstoned, 1);
    // The delete is in b's log and not yet in b's Vault.
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));

    let stopped = stop(&b, &on_b, NOW + 3).unwrap();
    assert_eq!((stopped.entries_deleted, stopped.entries_kept), (Some(0), 1));
}

#[test]
fn an_entry_held_only_by_a_computer_since_removed_is_kept() {
    let (_a, b, c, collection, on_b, _) = three_in_work();
    b.add_entry("entry-new", "Made here", &on_b);
    assert_eq!(b.pass(NOW + 2).captured.written, 1);
    // Twice: the second time c says it holds what the first brought.
    for _ in 0..2 {
        assert!(matches!(round(&c, &b, &collection).ended, Ended::Synced));
    }
    sharing_remove::remove_machine(&b.store, &identity(&b), &seal::test_key(), &on_b, &c.id, NOW + 3).unwrap();

    let stopped = stop(&b, &on_b, NOW + 4).unwrap();
    assert_eq!((stopped.entries_deleted, stopped.entries_kept), (Some(1), 1));
    assert_eq!(b.store.vault_get("entry-new").unwrap().unwrap().vault_id, on_b);
}

#[test]
fn stopping_syncing_where_a_vault_was_shared_keeps_it_and_stops_offering_it() {
    let a = machine(1);
    let collection = shared_work_on_a(&a);
    let stopped = stop(&a, WORK, NOW).unwrap();
    assert_eq!((stopped.role, stopped.entries_deleted), (Role::Origin, None));
    assert!(a.store.vault_info(WORK).unwrap().is_some(), "the Vault stays");
    assert_eq!(a.store.vault_list().unwrap().len(), 1, "with its entry");
    assert!(get(&a.store.conn().lock().unwrap(), WORK).unwrap().is_none());
    assert!(a.step(true, |ctx| offers(ctx, "another-machine")).unwrap().is_empty());
    assert_eq!(stop(&a, WORK, NOW + 1), Err(ShareError::NotShared));
    assert_ne!(a.share(WORK, "maple-laptop"), collection, "turned on again, it is a collection of its own");
}

#[test]
fn the_pane_lists_which_vaults_are_shared_and_which_personal_is_which() {
    let (a, b) = (machine(1), machine(2));
    a.add_entry("a-entry", "A's key", "personal");
    a.share("personal", "maple-laptop");
    b_joins(&a, &b, "maple-laptop");
    let listed = vaults::list(&b.store).unwrap();
    let local = listed.iter().find(|v| v.name == "Personal").unwrap();
    assert_eq!((local.label.as_str(), local.sharing.is_none()), ("Personal (this machine)", true));
    let came = listed.iter().find(|v| v.name == "Personal (from maple-laptop)").unwrap();
    let there = came.sharing.as_ref().unwrap();
    assert_eq!((came.label.as_str(), there.tier.as_str(), there.role.as_str(), there.from.as_str()), ("Personal (from maple-laptop)", "lan", "replica", "maple-laptop"));
    let here = vaults::list(&a.store).unwrap();
    let personal = here.iter().find(|v| v.name == "Personal").unwrap();
    assert_eq!((personal.label.as_str(), personal.sharing.as_ref().map(|s| s.role.as_str())), ("Personal", Some("origin")));
}

#[test]
fn a_pass_writes_a_vaults_changes_into_its_log_only_after_a_round_has_finished_for_it() {
    let a = machine(1);
    a.add_vault(WORK, "Work");
    a.add_entry("e-0123456789abcdef0123456789abcdef", "key", WORK);
    let collection = a.share(WORK, "a-host");
    let mut verified = std::collections::BTreeSet::new();
    assert_eq!(a.pass_in(NOW, &verified).captured.written, 0, "nothing is written before a peer has been talked to: this machine may have been restored");
    assert_eq!(a.records(&collection), 0);
    verified.insert(collection.clone());
    assert_eq!(a.pass_in(NOW + 1, &verified).captured.written, 1);
    assert_eq!(a.records(&collection), 1);
    // A collection whose writes are held is not written either, round or no round.
    a.add_entry("e-1123456789abcdef0123456789abcdef", "second", WORK);
    a.step(false, |ctx| log::hold(ctx.conn, &collection, NOW, 1).unwrap());
    assert_eq!(a.pass_in(NOW + 2, &verified).captured.written, 0);
    assert_eq!(a.records(&collection), 1);
}

#[test]
fn a_machine_the_account_lists_but_that_was_not_paired_is_offered_the_vault_and_waits_for_one_yes_to_join() {
    let (a, b) = (machine(1), machine(2));
    shared_work_on_a(&a);
    let offer = a.step(Trust::Account, |ctx| offers(ctx, &b.id)).unwrap().remove(0);
    let me = b.step(false, |ctx| me(ctx, "b-host")).unwrap();
    let req = JoinReq { collection: offer.collection.clone(), subject: me };
    assert_eq!(a.step(Trust::Account, |ctx| ops::join(ctx, &b.id, &req)).unwrap(), Joined::Pending, "no key goes before a person says yes");
    a.step(Trust::Account, |ctx| ops::approve(ctx, &offer.collection, &b.id)).unwrap();
    assert!(matches!(a.step(Trust::Account, |ctx| ops::join(ctx, &b.id, &req)).unwrap(), Joined::Added { .. }));
}

#[test]
fn a_machine_that_joins_a_shared_vault_is_a_line_in_the_history_of_every_member_and_the_ones_there_before_are_not() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW + 1);
    b_joins(&a, &b, "maple-laptop");
    a.pass(NOW + 2);
    b.pass(NOW + 3);
    let lines = |m: &Machine| m.step(false, |ctx| joined_lines(ctx.conn, &collection)).unwrap();
    let on_a = lines(&a);
    assert_eq!(on_a.iter().map(|l| l.machine.as_str()).collect::<Vec<_>>(), [b.id.as_str()], "a saw b join");
    assert_eq!(on_a[0].seen_ms, NOW + 2);
    assert!(lines(&b).is_empty(), "b found a there when it first looked");
}

/// Three machines in one shared Vault: `a` made it, `b` and `c` joined and have taken the entry. The Vault's id on `b` and on `c` comes with them.
fn three_in_work() -> (Machine, Machine, Machine, String, String, String) {
    let (a, b, c) = (machine(1), machine(2), machine(3));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let (on_b, on_c) = (b_joins(&a, &b, "maple-laptop").vault_id, b_joins(&a, &c, "maple-laptop").vault_id);
    for m in [&b, &c] {
        assert!(matches!(round(m, &a, &collection).ended, Ended::Synced));
        assert_eq!(m.pass(NOW + 1).taken, 1);
    }
    (a, b, c, collection, on_b, on_c)
}

#[test]
fn removing_a_machine_starts_a_key_it_is_never_given_and_the_machines_left_go_on_without_it() {
    let (a, b, c, collection, on_b, _) = three_in_work();
    let record = crate::backend::vault::link_ids(&a.store, &["entry-1"]).unwrap()["entry-1"].clone();
    let ids = |m: &Machine| -> Vec<String> {
        let mut v: Vec<String> = sharing_remove::machines(&m.store.conn().lock().unwrap(), &collection).into_iter().map(|x| x.id).collect();
        v.sort();
        v
    };
    assert_eq!(ids(&a).len(), 3);
    let removed = sharing_remove::remove_machine(&a.store, &identity(&a), &seal::test_key(), WORK, &c.id, NOW + 5).unwrap();
    assert_eq!((removed.epoch, removed.machine.as_str()), (1, c.id.as_str()), "the Vault is at the next key epoch");
    assert_eq!(removed.held.iter().map(|h| h.label.as_str()).collect::<Vec<_>>(), ["Invoice provider key"], "what the machine could read");
    let mut left = vec![a.id.clone(), b.id.clone()];
    left.sort();
    assert_eq!(ids(&a), left, "it is out of the list here");

    // A change made after the removal is sealed with the new key: the machines left are given it, and take the change.
    let mut edited = a.store.vault_get("entry-1").unwrap().unwrap();
    edited.label = "Invoice provider key (after)".into();
    a.store.vault_update(&edited).unwrap();
    assert_eq!(a.pass(NOW + 10).captured.written, 1);
    let rb = round(&b, &a, &collection);
    assert!(matches!(rb.ended, Ended::Synced), "{rb:?}");
    assert_eq!(rb.keys_taken, 1, "b was given the new key");
    assert_eq!(b.pass(NOW + 11).taken, 1);
    assert_eq!(b.label_in(&on_b, &record).as_deref(), Some("Invoice provider key (after)"));
    assert_eq!(ids(&b), left, "and b's list says the same");

    // The machine removed learns that it was, is given no key and nothing after, and keeps what it had.
    let rc = round(&c, &a, &collection);
    assert!(matches!(rc.ended, Ended::Removed { .. }), "{rc:?}");
    assert_eq!(rc.keys_taken, 0);
    assert!(sharing_remove::was_removed(&c.store.conn().lock().unwrap(), &collection, &c.id));
    assert_eq!(c.store.vault_list().unwrap().len(), 1, "it keeps the entry it had");
    assert!(!c.pass(NOW + 12).changed(), "a machine that was removed writes nothing of the Vault into the log");
}

#[test]
fn a_removal_names_another_machine_in_the_vault_and_is_made_by_one_that_still_is() {
    let (a, b, c, collection, on_b, on_c) = three_in_work();
    let key = seal::test_key();
    let (ra, rb, rc) = (identity(&a), identity(&b), identity(&c));
    assert_eq!(sharing_remove::remove_machine(&a.store, &ra, &key, WORK, &a.id, NOW + 1), Err(ShareError::ThisMachine), "this machine is stopped, not removed");
    assert_eq!(sharing_remove::remove_machine(&a.store, &ra, &key, WORK, "nobody", NOW + 1), Err(ShareError::NoSuchMachine));
    assert_eq!(sharing_remove::remove_machine(&a.store, &ra, &key, "no-such-vault", &b.id, NOW + 1), Err(ShareError::NotShared));
    // b removes c; c learns of it and can no longer remove anyone.
    sharing_remove::remove_machine(&b.store, &rb, &key, &on_b, &c.id, NOW + 2).unwrap();
    assert!(matches!(round(&c, &b, &collection).ended, Ended::Removed { .. }));
    assert_eq!(sharing_remove::remove_machine(&c.store, &rc, &key, &on_c, &a.id, NOW + 3), Err(ShareError::Removed));
    // The list says which machine is here, and a machine that was removed says so.
    let listed = |m: &Machine, vault: &str| vaults::list_for(&m.store, Some(&m.id)).unwrap().into_iter().find(|v| v.id == vault).unwrap().sharing.unwrap();
    let on_a = listed(&a, WORK);
    assert_eq!(on_a.machines.iter().filter(|m| m.here).map(|m| m.id.clone()).collect::<Vec<_>>(), vec![a.id.clone()], "a is the machine that is here");
    assert!(!on_a.removed);
    let gone = listed(&c, &on_c);
    assert!(gone.removed, "it reads removed");
}

#[test]
fn a_change_to_a_shared_vault_is_always_saved_in_the_vault_and_only_its_capture_into_the_log_waits() {
    let a = machine(1);
    a.add_vault(WORK, "Work");
    a.add_entry("entry-1", "key", WORK);
    let collection = a.share(WORK, "a-host");
    let mut edited = a.store.vault_get("entry-1").unwrap().unwrap();
    edited.label = "key (changed)".into();
    a.store.vault_update(&edited).unwrap();
    let none = std::collections::BTreeSet::new();
    assert_eq!(a.pass_in(NOW, &none).captured.written, 0, "no member has been heard and nothing says the log is clean: the capture waits");
    assert_eq!(a.store.vault_get("entry-1").unwrap().unwrap().label, "key (changed)", "but the change is saved in the Vault");
    // The collection is found clean (the log holds what the machine kept): the change is written with no round.
    let clean: std::collections::BTreeSet<String> = [collection.clone()].into();
    assert_eq!(a.pass_in(NOW + 1, &clean).captured.written, 1);
    assert_eq!(a.records(&collection), 1);
}

#[test]
fn a_vault_name_and_a_machine_label_another_machine_sent_arrive_without_direction_marks_or_control_characters() {
    let (a, b) = (machine(1), machine(2));
    a.add_vault(WORK, "Wo\u{202E}rk\u{0007}\u{200B}");
    a.share(WORK, "maple-laptop");
    let arrival = b_joins(&a, &b, "maple\u{202E}-lap\u{2066}top\u{FEFF}");
    assert_eq!(arrival.name, "Work (from maple-laptop)");
}

#[test]
fn refused_records_are_counted_by_the_machine_that_sent_them_named_when_the_vault_lists_it() {
    let names = vec![("id-a".to_string(), "maple-laptop".to_string())];
    let lines = crate::backend::vault::sharing_history::name_forks(vec![("id-a".into(), 3), ("0123456789abcdef".into(), 1)], &names);
    assert_eq!(lines.iter().map(|l| (l.machine.as_str(), l.count)).collect::<Vec<_>>(), vec![("maple-laptop", 3), ("01234567", 1)]);
    assert!(crate::backend::vault::sharing_history::name_forks(Vec::new(), &names).is_empty());
}

#[test]
fn a_name_arrives_without_line_separators_soft_hyphens_mongolian_vowel_separators_or_tag_characters() {
    let (a, b) = (machine(1), machine(2));
    a.add_vault(WORK, "Wo\u{2028}r\u{2029}k\u{00AD}\u{180E}\u{E0041}\u{E007F}");
    a.share(WORK, "maple-laptop");
    let arrival = b_joins(&a, &b, "ma\u{2028}ple\u{E0001}-laptop");
    assert_eq!(arrival.name, "Work (from maple-laptop)");
}

#[test]
fn a_vault_arrives_only_with_keys_the_offering_machine_signed_for_this_machine() {
    let (a, b, c) = (machine(1), machine(2), machine(3));
    a.add_vault(WORK, "Work");
    a.share(WORK, "maple-laptop");
    let offer = a.step(true, |ctx| offers(ctx, &b.id)).unwrap().remove(0);
    let join_of = |who: &Machine| {
        let subject = who.step(false, |ctx| me(ctx, "host")).unwrap();
        let req = JoinReq { collection: offer.collection.clone(), subject };
        let Joined::Added { entries, keys, sigs } = a.step(true, |ctx| ops::join(ctx, &who.id, &req)).unwrap() else { panic!("a proven machine joins at once") };
        (entries, keys, sigs)
    };
    let (entries, keys, sigs) = join_of(&b);
    let (_, other_keys, other_sigs) = join_of(&c);
    let arrive_with = |keys: Vec<(u32, String)>, sigs: Vec<String>| b.step(false, |ctx| arrive(ctx, &a.id, "maple-laptop", &offer, entries.clone(), keys, sigs));
    assert!(matches!(arrive_with(keys.clone(), Vec::new()), Err(ShareError::Unsigned)), "keys nobody signed");
    assert!(matches!(arrive_with(keys.clone(), other_sigs.clone()), Err(ShareError::Unsigned)), "signed for another machine");
    assert!(matches!(arrive_with(other_keys, sigs.clone()), Err(ShareError::Unsigned)), "a key that is not the one that was signed");
    assert!(matches!(arrive_with(Vec::new(), Vec::new()), Err(ShareError::Unsigned)), "no key at all");
    assert!(arrive_with(keys, sigs).is_ok(), "nothing was kept by the refusals, and the signed keys are taken");
}

#[test]
fn the_pane_reads_the_machines_that_were_removed_how_this_machine_stands_and_what_it_waits_for() {
    let (a, b, c, collection, _, _) = three_in_work();
    let listed = |m: &Machine| vaults::list_for(&m.store, Some(&m.id)).unwrap().into_iter().find(|v| v.id == WORK).unwrap().sharing.unwrap();
    let before = listed(&a);
    assert!(before.sync.is_none() && before.held.is_none(), "nothing is said before a round, and nothing is held");
    sharing_remove::remove_machine(&a.store, &identity(&a), &seal::test_key(), WORK, &c.id, NOW + 5).unwrap();
    let after = listed(&a);
    let name_of = |id: &str| after.machines.iter().find(|m| m.id == id).map(|m| m.name.clone()).unwrap();
    let removed: Vec<_> = after.history.clone().unwrap_or_default().into_iter().filter(|l| l.kind == "removed").collect();
    assert_eq!(removed.len(), 1, "the removal is in the history");
    assert_eq!((removed[0].by.as_str(), removed[0].at), (name_of(&a.id).as_str(), 0), "named by who made it, and not dated");
    assert!(!removed[0].machine.is_empty() && removed[0].machine != removed[0].by, "and it names the machine removed");

    let now = agentmux_common::time::now_ms();
    status::note(&collection, &b.id, now, &Ended::Synced, 4);
    let line = listed(&a).sync.unwrap();
    assert_eq!((line.state.as_str(), line.behind), ("behind", 4));
    status::note(&collection, &b.id, now, &Ended::Synced, 0);
    assert_eq!(listed(&a).sync.unwrap().state, "in_sync");
    status::note(&collection, &b.id, now, &Ended::Unreachable("no route".into()), 0);
    assert_eq!(listed(&a).sync.unwrap().state, "unreachable");
    status::forget(&collection);
    assert!(listed(&a).sync.is_none());

    // b shows it holds more of a's own records than a does: the pane says how many a is missing and which machine shows them.
    let mine = {
        let conn = a.store.conn().lock().unwrap();
        let mine = log::vector(&conn, &collection).unwrap().get(&a.id).copied().unwrap_or(0);
        let theirs = std::collections::BTreeMap::from([(a.id.clone(), mine + 9)]);
        assert!(log::settle_hold(&conn, &collection, &a.id, &theirs, NOW).unwrap());
        log::note_peer_who(&conn, &collection, &b.id).unwrap();
        mine
    };
    let held = listed(&a).held.expect("held");
    assert_eq!((held.missing, held.by.as_str()), (9, name_of(&b.id).as_str()), "mine was {mine}");
    a.store.conn().lock().unwrap().execute("DELETE FROM db_sync_hold", []).unwrap();
    a.store.conn().lock().unwrap().execute("DELETE FROM db_sync_hold_peer", []).unwrap();
    assert!(listed(&a).held.is_none(), "let go: nothing is said");
}

/// `b` edits the entry it holds as `record` and writes it into the collection: its next record of its own.
fn b_edits(b: &Machine, vault: &str, record: &str, label: &str, at: i64) {
    let id = b.store.vault_entry_of_link(record).unwrap().unwrap();
    let mut edited = b.store.vault_get(&id).unwrap().unwrap();
    edited.label = label.into();
    b.store.vault_update(&edited).unwrap();
    assert_eq!(b.capture(vault, at), 1);
}

#[test]
fn a_machine_that_was_removed_is_told_asks_to_join_again_is_allowed_and_the_others_take_what_it_wrote_with_no_fork_or_gap() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let on_b = b_joins(&a, &b, "maple-laptop").vault_id;
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert_eq!(b.pass(NOW + 1).taken, 1);
    let record = crate::backend::vault::link_ids(&a.store, &["entry-1"]).unwrap()["entry-1"].clone();
    let listed = |m: &Machine, vault: &str| vaults::list_for(&m.store, Some(&m.id)).unwrap().into_iter().find(|v| v.id == vault).unwrap().sharing.unwrap();

    // b writes two records of its own: a takes the first, and the second only b holds.
    b_edits(&b, &on_b, &record, "from b, first", NOW + 2);
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert_eq!(a.pass(NOW + 3).taken, 1);
    b_edits(&b, &on_b, &record, "from b, second", NOW + 4);

    // a removes b. A machine that was not removed cannot ask to join again.
    sharing_remove::remove_machine(&a.store, &identity(&a), &seal::test_key(), WORK, &b.id, NOW + 5).unwrap();
    assert!(matches!(sharing_rejoin::ask(&a.store, &identity(&a), WORK, NOW + 5), Err(ShareError::NotRemoved)));
    assert!(!listed(&b, &on_b).removed, "b has not heard yet");

    // a tells b: it reads removed now, with no round of its own and no record exchanged.
    let told = tell_removed(&mut Mine(&a), &mut Link { asker: a.id.clone(), host: &b }, &collection);
    assert!(matches!(told.ended, Ended::Synced), "{told:?}");
    assert_eq!((told.pulled, told.pushed), (0, 0));
    assert!(told.entries_given > 0, "{told:?}");
    assert!(listed(&b, &on_b).removed, "b reads removed");
    let again = tell_removed(&mut Mine(&a), &mut Link { asker: a.id.clone(), host: &b }, &collection);
    assert_eq!(again.entries_given, 0, "told once: nothing new the second time");

    // b asks. a does not offer it the Vault, and a person on a has to allow the ask.
    assert!(sharing_rejoin::ask(&b.store, &identity(&b), &on_b, NOW + 6).is_ok());
    assert!(listed(&b, &on_b).rejoining);
    let subject = b.step(false, |ctx| me(ctx, "b-host")).unwrap();
    let join = JoinReq { collection: collection.clone(), subject };
    assert!(a.step(true, |ctx| offers(ctx, &b.id)).unwrap().is_empty(), "a machine that was removed is never offered the Vault again");
    assert_eq!(a.step(true, |ctx| ops::join(ctx, &b.id, &join)).unwrap(), Joined::Pending);
    assert_eq!(listed(&a, WORK).joins.len(), 1, "the ask is shown to a person on a");
    a.step(true, |ctx| ops::approve(ctx, &collection, &b.id)).unwrap();
    let Joined::Added { entries, keys, sigs } = a.step(true, |ctx| ops::join(ctx, &b.id, &join)).unwrap() else { panic!("allowed, it is let in") };
    b.step(false, |ctx| sharing_rejoin::rejoined(ctx, &a.id, &collection, entries, keys, sigs)).unwrap();
    let back = listed(&b, &on_b);
    assert!(!back.removed && !back.rejoining, "b is in the Vault again");

    // The round after: a takes the record b wrote after the last one a held, as one that changes nothing, and what b writes again at the new
    // key epoch; neither is refused as a fork or a gap.
    let r = round(&b, &a, &collection);
    assert!(matches!(r.ended, Ended::Synced), "{r:?}");
    assert!(r.refused.is_empty(), "{r:?}");
    assert_eq!((r.reissued, r.pushed), (1, 1), "{r:?}");
    assert_eq!(a.pass(NOW + 8).taken, 1);
    assert_eq!(a.label_in(WORK, &record).as_deref(), Some("from b, second"), "a holds b's last write as an edit of the same entry");
    let back_again = round(&a, &b, &collection);
    assert!(matches!(back_again.ended, Ended::Synced) && back_again.refused.is_empty(), "{back_again:?}");
}

#[test]
fn what_a_removed_machine_wrote_before_the_removal_stays_with_the_machines_that_took_it() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let on_b = b_joins(&a, &b, "maple-laptop").vault_id;
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert_eq!(b.pass(NOW + 1).taken, 1);
    let record = crate::backend::vault::link_ids(&a.store, &["entry-1"]).unwrap()["entry-1"].clone();
    b_edits(&b, &on_b, &record, "from b", NOW + 2);
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert_eq!(a.pass(NOW + 3).taken, 1);
    sharing_remove::remove_machine(&a.store, &identity(&a), &seal::test_key(), WORK, &b.id, NOW + 5).unwrap();
    assert_eq!(a.label_in(WORK, &record).as_deref(), Some("from b"), "the removal does not take b's earlier write from a");
    assert_eq!(a.pass(NOW + 6).taken, 0);
    assert_eq!(a.label_in(WORK, &record).as_deref(), Some("from b"));
}

#[test]
fn the_pane_does_not_say_in_sync_while_changes_wait_and_its_history_names_whose_clock_was_ahead() {
    let (a, b, c, collection, _, _) = three_in_work();
    let listed = |m: &Machine| vaults::list_for(&m.store, Some(&m.id)).unwrap().into_iter().find(|v| v.id == WORK).unwrap().sharing.unwrap();
    let now = agentmux_common::time::now_ms();
    status::note(&collection, &b.id, now, &Ended::Synced, 0);
    status::note(&collection, &c.id, now, &Ended::Synced, 0);
    for _ in 0..sync_capture::STUCK_AFTER {
        sync_capture::retake_mark(&a.store, &collection, "a-record", None).unwrap();
        sync_capture::retried(&a.store, &collection, "a-record").unwrap();
    }
    let line = listed(&a).sync.unwrap();
    assert_eq!((line.state.as_str(), line.behind), ("waiting", 1));
    sync_capture::retake_clear(&a.store, &collection, "a-record").unwrap();
    assert_eq!(listed(&a).sync.unwrap().state, "in_sync");
    status::refused(&collection, &b.id, &["skew".to_string()]);
    assert_eq!(listed(&a).sync.unwrap().state, "clock");
    status::refused(&collection, &b.id, &["fork".to_string()]);
    assert_eq!(listed(&a).sync.unwrap().state, "refused");
    status::forget(&collection);

    for (whose, at) in [(&b.id, now), (&a.id, now + 1), (&b.id, now + 2)] {
        note_clock(&a.store.conn().lock().unwrap(), &collection, whose, at).unwrap();
    }
    let history = listed(&a).history.unwrap();
    let mut clocks: Vec<(&str, i64)> = history.iter().filter(|l| l.kind.starts_with("clock")).map(|l| (l.kind.as_str(), l.at)).collect();
    clocks.sort();
    assert_eq!(clocks, vec![("clock", now + 2), ("clockHere", now + 1)], "one line for each machine, at the last time");
    assert!(history.iter().find(|l| l.kind == "clock").is_some_and(|l| !l.machine.is_empty()), "and the other one is named");
}

/// A moment longer ago than removals are kept for, and then some.
const LONG_AGO: i64 = NOW - 91 * 86_400_000;

/// `m`'s last round of `collection` ended long ago.
fn was_away(m: &Machine, collection: &str) {
    let changed = m.store.conn().lock().unwrap().execute("UPDATE db_sync_contact SET at_ms = ?2 WHERE collection = ?1", rusqlite::params![collection, LONG_AGO]).unwrap();
    assert_eq!(changed, 1, "a round that finished was noted");
}

/// b holds a's entry; then a deletes it and lets the removal go, as it does once it is old enough. The entry's record, the
/// Vault's id on b, and the collection.
fn b_misses_a_removal(a: &Machine, b: &Machine) -> (String, String, String) {
    let collection = shared_work_on_a(a);
    a.pass(NOW);
    let on_b = b_joins(a, b, "maple-laptop").vault_id;
    assert!(matches!(round(b, a, &collection).ended, Ended::Synced));
    assert_eq!(b.pass(NOW + 1).taken, 1);
    let record = crate::backend::vault::link_ids(&a.store, &["entry-1"]).unwrap()["entry-1"].clone();
    crate::backend::vault::delete(&a.store, "entry-1").unwrap();
    a.pass(NOW + 2);
    let gone = crate::backend::user_sync::floor::compact(&a.store.conn().lock().unwrap(), &collection, &[], NOW + 91 * 86_400_000).unwrap();
    assert!(gone > 0, "a let the removal go");
    (record, on_b, collection)
}

fn waiting(m: &Machine, vault: &str) -> (Vec<String>, Option<String>) {
    let shared = vaults::list_for(&m.store, Some(&m.id)).unwrap().into_iter().find(|v| v.id == vault).unwrap().sharing.unwrap();
    (shared.only_here.unwrap_or_default().into_iter().map(|l| l.label).collect(), shared.sync.map(|l| l.state))
}

#[test]
fn a_machine_back_after_the_horizon_lists_what_the_others_no_longer_have_and_sends_nothing_until_answered() {
    let (a, b) = (machine(1), machine(2));
    let (record, on_b, collection) = b_misses_a_removal(&a, &b);
    // Changed and added on b while it was away.
    b_edits(&b, &on_b, &record, "changed while away", NOW + 3);
    b.add_entry("entry-2", "Added while away", &on_b);
    b.pass(NOW + 4);
    was_away(&b, &collection);

    // a asks b first: b has not looked yet, so it gives nothing.
    assert_eq!(round(&a, &b, &collection).pulled, 0);

    let r = round(&b, &a, &collection);
    assert!(matches!(r.ended, Ended::Synced), "{r:?}");
    assert_eq!(r.pushed, 0, "{r:?}");
    assert_eq!(waiting(&b, &on_b), (vec!["changed while away".to_string()], Some("review".to_string())), "what b added itself is not asked about");
    let asked = round(&a, &b, &collection);
    assert_eq!(asked.pulled, 0, "nothing is given while the answer is waited for");
    assert_eq!((asked.peer_asks, asked.behind), (true, 0), "a is told why, and does not count itself behind: {asked:?}");
    let now = agentmux_common::time::now_ms();
    status::note(&collection, &b.id, now, &asked.ended, asked.behind);
    status::asking(&collection, &b.id);
    let line = vaults::list_for(&a.store, Some(&a.id)).unwrap().into_iter().find(|v| v.id == WORK).unwrap().sharing.unwrap().sync.unwrap();
    assert_eq!(line.state, "peer_review");
    assert!(line.machine.is_some_and(|name| !name.is_empty()), "and the other one is named");
    status::forget(&collection);
    a.pass(NOW + 5);
    assert!(a.store.vault_list().unwrap().is_empty(), "nothing came back by itself");
}

#[test]
fn an_entry_that_is_kept_reaches_the_others_again_and_one_that_is_deleted_goes_here() {
    for keep in [true, false] {
        let (a, b) = (machine(1), machine(2));
        let (record, on_b, collection) = b_misses_a_removal(&a, &b);
        was_away(&b, &collection);
        round(&b, &a, &collection);
        let id = b.store.vault_entry_of_link(&record).unwrap().unwrap();
        if keep {
            sharing_review::keep(&b.store, &identity(&b), &seal::test_key(), &on_b, &id, NOW + 3).unwrap();
        } else {
            sharing_review::delete(&b.store, &identity(&b), &on_b, &id, NOW + 3).unwrap();
        }
        assert_eq!(waiting(&b, &on_b).0, Vec::<String>::new());
        b.pass(NOW + 4);
        let r = round(&b, &a, &collection);
        assert!(matches!(r.ended, Ended::Synced) && r.refused.is_empty(), "{r:?}");
        a.pass(NOW + 5);
        assert_eq!(a.store.vault_list().unwrap().len(), usize::from(keep), "keep: {keep}");
        assert_eq!(b.store.vault_list().unwrap().len(), usize::from(keep), "keep: {keep}");
    }
}

#[test]
fn an_entry_that_waits_and_is_deleted_or_moved_out_in_the_list_no_longer_holds_the_vault() {
    for moved in [false, true] {
        let (a, b) = (machine(1), machine(2));
        let (record, on_b, collection) = b_misses_a_removal(&a, &b);
        was_away(&b, &collection);
        round(&b, &a, &collection);
        let id = b.store.vault_entry_of_link(&record).unwrap().unwrap();
        if moved {
            b.add_vault("vault-cccccccccccc", "Private");
            vaults::move_entry(&b.store, &id, "vault-cccccccccccc").unwrap();
            assert!(sharing_review::delete(&b.store, &identity(&b), &on_b, &id, NOW + 3).is_err(), "the card does not delete what was moved");
        } else {
            crate::backend::vault::delete(&b.store, &id).unwrap();
        }
        let (card, line) = waiting(&b, &on_b);
        assert_eq!(card, Vec::<String>::new(), "moved: {moved}");
        assert_ne!(line.as_deref(), Some("review"), "moved: {moved}");
        b.pass(NOW + 4);
        assert!(!crate::backend::user_sync::away::holds(&b.store.conn().lock().unwrap(), &collection, NOW + 4).unwrap(), "moved: {moved}");
        b.add_entry("entry-2", "Added after", &on_b);
        b.pass(NOW + 5);
        assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
        a.pass(NOW + 6);
        assert_eq!(a.store.vault_list().unwrap().len(), 1, "the Vault sends again; moved: {moved}");
        assert_eq!(b.store.vault_list().unwrap().len(), 1 + usize::from(moved), "moved: {moved}");
    }
}

#[test]
fn a_machine_away_that_missed_nothing_is_asked_nothing() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let on_b = b_joins(&a, &b, "maple-laptop").vault_id;
    round(&b, &a, &collection);
    b.pass(NOW + 1);
    b.add_entry("entry-2", "Added while away", &on_b);
    b.pass(NOW + 2);
    was_away(&b, &collection);
    let r = round(&b, &a, &collection);
    assert_eq!(waiting(&b, &on_b).0, Vec::<String>::new(), "{r:?}");
    a.pass(NOW + 3);
    assert_eq!(a.store.vault_list().unwrap().len(), 2, "what b added reaches a");
}

#[test]
fn stopping_syncing_keeps_an_entry_that_waits_for_an_answer() {
    let (a, b) = (machine(1), machine(2));
    let (_, on_b, collection) = b_misses_a_removal(&a, &b);
    was_away(&b, &collection);
    round(&b, &a, &collection);
    let stopped = stop(&b, &on_b, NOW + 3).unwrap();
    assert_eq!((stopped.entries_deleted, stopped.entries_kept), (Some(0), 1));
}

#[test]
fn an_entry_its_use_and_its_site_grant_reach_nobody_while_a_removal_is_not_settled() {
    let (a, b, c, collection, on_b, _) = three_in_work();
    let d = machine(4);
    let on_d = b_joins(&a, &d, "maple-laptop").vault_id;
    let key = seal::test_key();
    assert!(matches!(round(&d, &a, &collection).ended, Ended::Synced));
    d.pass(NOW + 1);
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert!(matches!(round(&c, &a, &collection).ended, Ended::Synced));
    // b removes c and d learns it; a changes the policy apart, for the same place, and d learns that too.
    sharing_remove::remove_machine(&b.store, &identity(&b), &key, &on_b, &c.id, NOW + 2).unwrap();
    assert!(matches!(round(&d, &b, &collection).ended, Ended::Synced));
    a.step(false, |ctx| ops::change(ctx, &collection, Change::SetPolicy { policy: Policy::Approve }).map(drop)).unwrap();
    // Every member that knows the removal lost its place waits until it is signed again, the signer of it or not.
    assert!(matches!(round(&d, &a, &collection).ended, Ended::Paused));
    let (had_a, had_c) = (a.records(&collection), c.records(&collection));

    d.add_entry("entry-2", "Mail login", &on_d);
    let line = d.store.vault_activity_add(&VaultActivityRow { at: NOW, entry_id: "entry-2".into(), entry_label: "Mail login".into(), actor: "you".into(), action: "revealed".into(), ..Default::default() }).unwrap();
    d.store.vault_grant_add("entry-2", "https://mail.example.com", NOW, 1).unwrap();
    let written = d.pass(NOW + 10).captured;
    assert_eq!((written.written, written.lines, written.grants), (1, 1, 1));
    assert!(matches!(round(&a, &d, &collection).ended, Ended::Paused));
    assert!(matches!(round(&c, &d, &collection).ended, Ended::Paused));
    assert!(matches!(round(&c, &a, &collection).ended, Ended::Paused));
    assert_eq!((a.records(&collection), c.records(&collection)), (had_a, had_c), "none of the three is sent");

    // The machine that signed the removal signs it again, and all three go to the machines that are left.
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert!(matches!(round(&a, &b, &collection).ended, Ended::Synced));
    assert!(matches!(round(&d, &b, &collection).ended, Ended::Synced));
    assert!(matches!(round(&a, &d, &collection).ended, Ended::Synced));
    a.pass(NOW + 20);
    let link = crate::backend::vault::link_ids(&d.store, &["entry-2"]).unwrap()["entry-2"].clone();
    assert_eq!(a.label_in(WORK, &link).as_deref(), Some("Mail login"));
    let conn = a.store.conn().lock().unwrap();
    for record in [crate::backend::vault::sync_activity::record_id(&d.id, line.seq), crate::backend::vault::sync_grant::record_id(&link, "https://mail.example.com")] {
        assert!(log::current(&conn, &collection, &record).unwrap().is_some(), "{record}");
    }
}

#[test]
fn a_removed_machine_that_another_lets_back_in_is_said_with_the_history_of_it() {
    let (a, b, c, collection, on_b, _) = three_in_work();
    let key = seal::test_key();
    // a and b each remove c, neither having heard of the other's removal, and a lets c back in on top of its own.
    sharing_remove::remove_machine(&a.store, &identity(&a), &key, WORK, &c.id, NOW + 2).unwrap();
    sharing_remove::remove_machine(&b.store, &identity(&b), &key, &on_b, &c.id, NOW + 3).unwrap();
    a.step(false, |ctx| {
        let member = ctx.chains[&collection].subject_of(&c.id).unwrap().clone();
        ops::change(ctx, &collection, Change::Add { member }).map(drop)
    })
    .unwrap();
    let r = round(&b, &a, &collection);
    assert!(matches!(r.ended, Ended::Synced), "{r:?}");
    b.pass(NOW + 4);
    let listed = |m: &Machine, vault: &str| vaults::list_for(&m.store, Some(&m.id)).unwrap().into_iter().find(|v| v.id == vault).unwrap().sharing.unwrap();
    let said = listed(&b, &on_b).let_back.unwrap_or_default();
    assert_eq!(said.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), [c.id.as_str()]);
    assert!(listed(&a, WORK).let_back.is_none(), "a's own removal was not passed over");
    let noted = |m: &Machine, vault: &str| listed(m, vault).history.unwrap_or_default().iter().filter(|l| l.kind == "letBack").count();
    assert_eq!(noted(&b, &on_b), 1);

    // Removed again from there: the line goes, the history of it stays.
    sharing_remove::remove_machine(&b.store, &identity(&b), &key, &on_b, &c.id, NOW + 5).unwrap();
    assert!(listed(&b, &on_b).let_back.is_none());
    assert_eq!(noted(&b, &on_b), 1);
}

#[test]
fn while_members_have_removed_each_other_the_pane_says_paused_and_a_removal_that_does_not_take_says_so() {
    let (a, b, c, collection, on_b, on_c) = three_in_work();
    let key = seal::test_key();
    sharing_remove::remove_machine(&b.store, &identity(&b), &key, &on_b, &a.id, NOW + 2).unwrap();
    assert!(matches!(round(&c, &b, &collection).ended, Ended::Synced));
    sharing_remove::remove_machine(&a.store, &identity(&a), &key, WORK, &b.id, NOW + 3).unwrap();
    takes_its_removal_on_the_call(&c, &on_c, &a, &collection);

    // What the pane lists.
    let shown = vaults::list_for(&c.store, Some(&c.id)).unwrap().into_iter().find(|v| v.id == on_c).unwrap().sharing.unwrap();
    assert_eq!(shown.sync.map(|line| line.state).as_deref(), Some("paused"));

    // a hears what b did, and its person presses Remove again.
    let _ = round(&a, &c, &collection);
    let _ = round(&c, &a, &collection);
    let again = sharing_remove::remove_machine(&a.store, &identity(&a), &key, WORK, &b.id, NOW + 4);
    let still = sharing_remove::machines(&a.store.conn().lock().unwrap(), &collection).iter().any(|m| m.id == b.id);
    assert_eq!(again.is_err(), still, "it says it removed b only when b is out: {again:?}");
}

/// The shared Vault as the pane of `m` lists it.
fn shown(m: &Machine, vault: &str) -> vaults::VaultSharing {
    vaults::list_for(&m.store, Some(&m.id)).unwrap().into_iter().find(|v| v.id == vault).unwrap().sharing.unwrap()
}

/// The person on `m` picks the choice of its open question that takes out exactly `out`.
fn say(m: &Machine, vault: &str, out: &[&Machine], at: i64) -> Result<(), ShareError> {
    let question = shown(m, vault).question.expect("a question");
    let mut out: Vec<String> = out.iter().map(|x| x.id.clone()).collect();
    out.sort();
    sharing_question::answer(&m.store, &identity(m), &seal::test_key(), vault, &question.asked, &out, at)
}

/// `m` has put `gone` out on another's word, so the loop's call to it is the one that tells a removed computer. That call
/// ends as synced and brings `gone`'s own removal: `m` is asked.
fn takes_its_removal_on_the_call(m: &Machine, vault: &str, gone: &Machine, collection: &str) {
    let r = round(m, gone, collection);
    assert!(matches!(r.ended, Ended::Synced), "{r:?}");
    assert!(shown(m, vault).question.is_some(), "a person is asked: {r:?}");
    assert!(r.entries_taken > 0, "what was learned is counted, so the pane hears of it: {r:?}");
}

/// `a` and `b` have each removed the other before hearing of it, and `c` has heard both.
fn two_removed_each_other() -> (Machine, Machine, Machine, String, String, String) {
    let (a, b, c, collection, on_b, on_c) = three_in_work();
    sharing_remove::remove_machine(&b.store, &identity(&b), &seal::test_key(), &on_b, &a.id, NOW + 2).unwrap();
    assert!(matches!(round(&c, &b, &collection).ended, Ended::Synced));
    sharing_remove::remove_machine(&a.store, &identity(&a), &seal::test_key(), WORK, &b.id, NOW + 3).unwrap();
    takes_its_removal_on_the_call(&c, &on_c, &a, &collection);
    (a, b, c, collection, on_b, on_c)
}

#[test]
fn the_question_names_both_computers_and_only_one_of_its_answers_is_taken() {
    let (a, b, c, _, _, on_c) = two_removed_each_other();
    let question = shown(&c, &on_c).question.expect("c is asked");
    let mut both = vec![a.id.clone(), b.id.clone()];
    both.sort();
    assert_eq!(question.computers.iter().map(|x| x.id.clone()).collect::<Vec<_>>(), both);
    assert_eq!(question.choices.iter().map(|x| x.out.len()).collect::<Vec<_>>(), [1, 1], "either leaves");

    let other = sharing_question::answer(&c.store, &identity(&c), &seal::test_key(), &on_c, &question.asked, &both, NOW + 4);
    assert_eq!(other, Err(ShareError::NoQuestion), "not one of the answers offered");
    say(&c, &on_c, &[&b], NOW + 5).unwrap();
    assert!(shown(&c, &on_c).question.is_none());
    assert_eq!(shown(&c, &on_c).answered.expect("others still to answer").waiting.len(), 1);
}

#[test]
fn once_answered_here_nothing_the_computer_put_out_signs_pauses_the_vault_again() {
    let (a, b, c, collection, on_b, on_c) = two_removed_each_other();
    say(&c, &on_c, &[&b], NOW + 4).unwrap();
    // b has not heard. It goes on removing: the others, whatever it dates them.
    sharing_remove::remove_machine(&b.store, &identity(&b), &seal::test_key(), &on_b, &c.id, NOW + 5).unwrap();
    let _ = round(&c, &b, &collection);
    let _ = round(&b, &c, &collection);
    assert!(shown(&c, &on_c).question.is_none(), "c is not asked again");
    assert!(shown(&c, &on_c).machines.iter().all(|m| m.id != b.id), "b stays out");

    // a answers for itself, and the two go on syncing while b keeps at it.
    let _ = round(&c, &a, &collection);
    say(&a, WORK, &[&b], NOW + 6).unwrap();
    let _ = round(&c, &a, &collection);
    let _ = round(&c, &b, &collection);
    let _ = round(&a, &b, &collection);
    c.add_entry("entry-2", "Mail login", &on_c);
    c.pass(NOW + 10);
    assert!(matches!(round(&c, &a, &collection).ended, Ended::Synced));
    assert!(matches!(round(&c, &a, &collection).ended, Ended::Synced));
    a.pass(NOW + 11);
    let link = crate::backend::vault::link_ids(&c.store, &["entry-2"]).unwrap()["entry-2"].clone();
    assert_eq!(a.label_in(WORK, &link).as_deref(), Some("Mail login"));
    assert!(shown(&a, WORK).question.is_none() && shown(&c, &on_c).question.is_none());
}

#[test]
fn answering_differently_on_two_computers_shows_each_the_other_as_left() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let on_b = b_joins(&a, &b, "maple-laptop").vault_id;
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    b.pass(NOW + 1);
    sharing_remove::remove_machine(&a.store, &identity(&a), &seal::test_key(), WORK, &b.id, NOW + 2).unwrap();
    sharing_remove::remove_machine(&b.store, &identity(&b), &seal::test_key(), &on_b, &a.id, NOW + 3).unwrap();
    let _ = round(&b, &a, &collection);
    let _ = round(&a, &b, &collection);

    say(&a, WORK, &[&b], NOW + 4).unwrap();
    say(&b, &on_b, &[&a], NOW + 5).unwrap();
    let _ = round(&a, &b, &collection);
    let _ = round(&b, &a, &collection);

    assert!(shown(&a, WORK).machines.iter().all(|m| m.id != b.id), "a shows b as left");
    assert!(shown(&b, &on_b).machines.iter().all(|m| m.id != a.id), "b shows a as left");
    assert!(shown(&a, WORK).question.is_none() && shown(&b, &on_b).question.is_none());
    let out: Vec<String> = shown(&a, WORK).history.unwrap_or_default().into_iter().filter(|l| l.kind == "removed").map(|l| l.machine).collect();
    let once: std::collections::BTreeSet<&String> = out.iter().collect();
    assert_eq!(out.len(), once.len(), "each computer put out is said once: {out:?}");
}

/// A round of `m`'s with each of `peers` has just finished, as the loop notes it, and left nothing behind.
fn reached(collection: &str, peers: &[&Machine]) {
    for peer in peers {
        status::note(collection, &peer.id, agentmux_common::time::now_ms(), &Ended::Synced, 0);
    }
}

fn line_of(m: &Machine, vault: &str) -> String {
    shown(m, vault).sync.expect("a line").state
}

#[test]
fn a_vault_is_not_in_sync_until_every_computer_in_it_has_been_reached() {
    let (a, b, c, collection, _, on_c) = three_in_work();
    reached(&collection, &[&a]);
    assert_eq!(line_of(&c, &on_c), "not_reached");
    reached(&collection, &[&b]);
    assert_eq!(line_of(&c, &on_c), "in_sync");
}

#[test]
fn a_vault_with_a_change_not_applied_or_writes_held_here_is_not_in_sync() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let on_b = b_joins(&a, &b, "maple-laptop").vault_id;
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    b.pass(NOW + 1);
    reached(&collection, &[&a]);
    assert_eq!(line_of(&b, &on_b), "in_sync");

    // Tried once and not taken.
    b.store.conn().lock().unwrap().execute("INSERT INTO db_sync_vault_retries (vault, record, tries) VALUES (?1, 'r', 1)", [&collection]).unwrap();
    assert_eq!(line_of(&b, &on_b), "waiting");
    b.store.conn().lock().unwrap().execute("DELETE FROM db_sync_vault_retries", []).unwrap();

    // Held after a restore.
    log::hold(&b.store.conn().lock().unwrap(), &collection, NOW + 2, 99).unwrap();
    assert_eq!(line_of(&b, &on_b), "holding");
}

#[test]
fn a_change_a_removal_left_to_be_written_again_is_not_in_sync() {
    let (a, b, c, collection, on_b, _) = three_in_work();
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    b.add_entry("entry-new", "Made here", &on_b);
    assert_eq!(b.pass(NOW + 2).captured.written, 1);
    sharing_remove::remove_machine(&a.store, &identity(&a), &seal::test_key(), WORK, &c.id, NOW + 3).unwrap();
    // b hears of the removal from a, before a round of its own writes the change again.
    let _ = round(&a, &b, &collection);
    reached(&collection, &[&a]);
    assert_eq!(line_of(&b, &on_b), "unsent");
}

#[test]
fn members_that_removed_each_other_apart_share_nothing_until_each_has_its_answer() {
    let (a, b, c, collection, on_b, on_c) = three_in_work();
    let key = seal::test_key();
    // a and b remove each other apart; c takes b's first, then learns of a's.
    sharing_remove::remove_machine(&b.store, &identity(&b), &key, &on_b, &a.id, NOW + 2).unwrap();
    assert!(matches!(round(&c, &b, &collection).ended, Ended::Synced));
    sharing_remove::remove_machine(&a.store, &identity(&a), &key, WORK, &b.id, NOW + 3).unwrap();
    takes_its_removal_on_the_call(&c, &on_c, &a, &collection);
    c.add_entry("entry-2", "Mail login", &on_c);
    c.pass(NOW + 10);
    let had = a.records(&collection);
    assert!(matches!(round(&c, &a, &collection).ended, Ended::Paused));
    assert_eq!(a.records(&collection), had, "nothing goes out before a person answers");

    let out = std::collections::BTreeSet::from([b.id.clone()]);
    let asked = c.step(false, |ctx| ctx.chains[&collection].verdict(&collection, ctx.me.id).questions[0].asked.clone());
    c.step(false, |ctx| ops::answer(ctx, &collection, &asked, &out).map(drop)).unwrap();
    // c's answer ends the quarrel of two. a is still asked about what b did to it.
    let _ = round(&c, &a, &collection);
    a.step(false, |ctx| ops::answer(ctx, &collection, &out, &out).map(drop)).unwrap();
    let r = round(&c, &a, &collection);
    assert!(matches!(r.ended, Ended::Synced), "{r:?}");
    c.pass(NOW + 11);
    let r = round(&c, &a, &collection);
    assert!(matches!(r.ended, Ended::Synced), "{r:?}");
    a.pass(NOW + 12);
    let link = crate::backend::vault::link_ids(&c.store, &["entry-2"]).unwrap()["entry-2"].clone();
    assert_eq!(a.label_in(WORK, &link).as_deref(), Some("Mail login"));
}

const SITE: &str = "https://billing.example.com";
const AGENT_KEY: &str = "signin:agent-x|profile-y|https://billing.example.com";
const EDITED: &str = "sk_test_invented_value_0002";

fn change_value(m: &Machine, entry: &str, value: &str, at: i64) {
    let mut row = m.store.vault_get(entry).unwrap().unwrap();
    row.sealed = seal::seal(&seal::test_key(), entry, &Parts(BTreeMap::from([("value".to_string(), value.to_string())]))).unwrap();
    row.updated_at = at;
    m.store.vault_update(&row).unwrap();
}

/// The id and value of the entry of `vault` labelled `label`, if there is one.
fn held(m: &Machine, vault: &str, label: &str) -> Option<(String, String)> {
    let row = m.store.vault_list().unwrap().into_iter().find(|r| r.vault_id == vault && r.label == label)?;
    let value = seal::open(&seal::test_key(), &row.id, &row.sealed).unwrap().get("value")?.to_string();
    Some((row.id, value))
}

/// `b` has `a`'s two entries, the first with a site and an agent allowed on `a`, and has changed both; the changes have
/// reached `a`'s log and `a` has not taken them. The collection, and the Vault's id on `b`.
fn edits_arrived_and_not_taken(a: &Machine, b: &Machine) -> (String, String) {
    let collection = shared_work_on_a(a);
    a.add_entry("entry-2", "Second key", WORK);
    a.store.vault_grant_add("entry-1", SITE, NOW, 1).unwrap();
    a.store.vault_grant_add("entry-1", AGENT_KEY, NOW, 1).unwrap();
    a.pass(NOW);
    let on_b = b_joins(a, b, "maple-laptop").vault_id;
    assert!(matches!(round(b, a, &collection).ended, Ended::Synced));
    b.pass(NOW + 1);
    for label in ["Invoice provider key", "Second key"] {
        change_value(b, &held(b, &on_b, label).unwrap().0, EDITED, NOW + 2);
    }
    b.pass(NOW + 2);
    assert!(matches!(round(b, a, &collection).ended, Ended::Synced));
    (collection, on_b)
}

/// The entry deleted on `a` before it took `b`'s edit is back on both, with that edit, with nothing allowed on it, and says so.
fn assert_back_on_both(a: &Machine, b: &Machine, collection: &str, on_b: &str) {
    let (id, value) = held(a, WORK, "Invoice provider key").expect("the delete had not seen the edit, so the entry is back");
    assert_ne!(id, "entry-1");
    assert_eq!(value, EDITED);
    assert!(a.store.vault_grant_rows().unwrap().is_empty(), "what the delete removed stays removed");
    let row = a.store.vault_get(&id).unwrap().unwrap();
    let versions: Vec<(String, bool)> = a.store.vault_versions(&id, row.created_at).unwrap().into_iter().map(|v| (v.state, !v.sealed.is_empty())).collect();
    assert_eq!(versions, [(format!("{KEPT_PREFIX}deleted on {} while it was changed elsewhere", a.id), false)]);
    let kept = a.store.vault_kept_counts(KEPT_PREFIX).unwrap();
    assert_eq!(kept.get(&id).map(|(_, n)| *n), Some(1), "the row says there is something to look at");

    assert_eq!(a.pass(NOW + 20).captured.written, 0, "taking it writes nothing new");
    assert!(matches!(round(b, a, collection).ended, Ended::Synced));
    b.pass(NOW + 21);
    let (on_b_id, value) = held(b, on_b, "Invoice provider key").expect("and it is still on the other machine");
    assert_eq!(value, EDITED);
    assert!(!b.store.vault_grant_check(&on_b_id, SITE).unwrap(), "the site the delete removed is removed there too");
}

#[test]
fn a_delete_made_before_an_arrived_edit_is_taken_keeps_the_edit_on_every_machine() {
    let (a, b) = (machine(1), machine(2));
    let (collection, on_b) = edits_arrived_and_not_taken(&a, &b);
    crate::backend::vault::delete(&a.store, "entry-1").unwrap();
    a.pass(NOW + 10);
    assert_back_on_both(&a, &b, &collection, &on_b);
}

#[test]
fn a_delete_made_while_the_vault_is_not_yet_writing_keeps_an_arrived_edit_too() {
    let (a, b) = (machine(1), machine(2));
    let (collection, on_b) = edits_arrived_and_not_taken(&a, &b);
    crate::backend::vault::delete(&a.store, "entry-1").unwrap();
    let mut verified = std::collections::BTreeSet::new();
    let waiting = a.pass_in(NOW + 10, &verified);
    assert_eq!((waiting.captured.written, waiting.captured.tombstoned, waiting.taken), (0, 0, 0));
    assert!(held(&a, WORK, "Invoice provider key").is_none(), "the delete holds until the Vault is written again");
    verified.insert(collection.clone());
    a.pass_in(NOW + 11, &verified);
    assert_back_on_both(&a, &b, &collection, &on_b);
}

#[test]
fn an_arrived_edit_that_cannot_be_opened_brings_nothing_back_and_holds_up_nothing_else() {
    let (a, b) = (machine(1), machine(2));
    // Added before the set-up shares the Vault, which the set-up makes.
    a.add_entry("entry-3", "Third key", WORK);
    let (_, on_b) = edits_arrived_and_not_taken(&a, &b);
    assert!(held(&b, &on_b, "Third key").is_some(), "the other machine has it before it is deleted here");
    let record = crate::backend::vault::link_ids(&a.store, &["entry-1"]).unwrap()["entry-1"].clone();
    let damaged = a.store.conn().lock().unwrap().execute("UPDATE db_sync_log SET body = X'00' WHERE record = ?1 AND machine = ?2", [&record, &b.id]).unwrap();
    assert_eq!(damaged, 1);
    let collection = collection_of(&a.store, WORK);
    crate::backend::vault::delete(&a.store, "entry-1").unwrap();
    crate::backend::vault::delete(&a.store, "entry-3").unwrap();
    a.pass(NOW + 10);
    a.pass(NOW + 11);
    assert!(held(&a, WORK, "Invoice provider key").is_none(), "the delete stays in force here");
    assert_eq!(held(&a, WORK, "Second key").unwrap().1, EDITED, "another arrived edit is taken");
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    b.pass(NOW + 12);
    // A delete another machine made waits one round, in case the entry moved.
    b.pass(NOW + 13);
    assert!(held(&b, &on_b, "Third key").is_none(), "and another delete is sent");
}

#[test]
fn a_delete_made_after_an_edit_is_taken_wins_on_every_machine() {
    let (a, b) = (machine(1), machine(2));
    let (collection, on_b) = edits_arrived_and_not_taken(&a, &b);
    a.pass(NOW + 10);
    let (id, value) = held(&a, WORK, "Invoice provider key").unwrap();
    assert_eq!(value, EDITED);
    crate::backend::vault::delete(&a.store, &id).unwrap();
    a.pass(NOW + 11);
    assert!(held(&a, WORK, "Invoice provider key").is_none());
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    b.pass(NOW + 12);
    b.pass(NOW + 13);
    assert!(held(&b, &on_b, "Invoice provider key").is_none());
}

#[test]
fn a_machine_let_in_by_a_change_that_lost_can_be_refused_and_is_not_asked_about_again() {
    let (a, b, _c, collection, on_b, _) = three_in_work();
    let d = machine(4);
    let key = seal::test_key();
    // b lets d in while a changes the policy, apart, for the same place.
    let on_d = b_joins(&b, &d, "birch-desktop").vault_id;
    a.step(false, |ctx| ops::change(ctx, &collection, Change::SetPolicy { policy: Policy::Approve }).map(drop)).unwrap();
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    let listed = |m: &Machine, vault: &str| vaults::list_for(&m.store, Some(&m.id)).unwrap().into_iter().find(|v| v.id == vault).unwrap().sharing.unwrap();
    let asked = listed(&a, WORK).joins;
    assert_eq!(asked.iter().map(|j| (j.machine.clone(), j.left_out)).collect::<Vec<_>>(), vec![(d.id.clone(), true)], "offered to the person again");

    let had = a.step(false, |ctx| ctx.keys.held(&collection));
    let refused = sharing_remove::remove_machine(&a.store, &identity(&a), &key, WORK, &d.id, NOW + 5).unwrap();
    assert!(had.iter().all(|e| *e < refused.epoch), "a key d was never given: {had:?} and {}", refused.epoch);
    assert!(listed(&a, WORK).joins.is_empty());
    assert!(a.step(true, |ctx| ops::approve(ctx, &collection, &d.id)).is_err(), "no longer on offer");
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert!(listed(&b, &on_b).joins.is_empty(), "nor on the person's other computers");
    assert!(matches!(round(&d, &a, &collection).ended, Ended::Removed { .. }));
    assert!(listed(&d, &on_d).removed);
}

/// `a` changes the policy until one more entry fits in the chain of `collection`, and the two of taking a machine in and
/// out do not.
fn fill_the_chain(a: &Machine, collection: &str) {
    for i in 0.. {
        if a.step(false, |ctx| ctx.chains[collection].entries.len()) + 1 >= ops::MAX_ENTRIES {
            break;
        }
        let policy = if i % 2 == 0 { Policy::Approve } else { Policy::AutoProven };
        a.step(false, |ctx| ops::change(ctx, collection, Change::SetPolicy { policy }).map(drop)).unwrap();
    }
}

#[test]
fn a_vault_whose_list_of_machine_changes_is_full_says_so() {
    let (a, b, _c, collection, on_b, _) = three_in_work();
    let d = machine(4);
    b_joins(&b, &d, "birch-desktop");
    sharing_remove::remove_machine(&b.store, &identity(&b), &seal::test_key(), &on_b, &d.id, NOW + 2).unwrap();
    // a's changes take the place of b's, and leave no room to let d in and out again.
    fill_the_chain(&a, &collection);
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    b.add_entry("entry-2", "Mail login", &on_b);
    b.pass(NOW + 10);
    let listed = vaults::list_for(&b.store, Some(&b.id)).unwrap().into_iter().find(|v| v.id == on_b).unwrap();
    assert_eq!(listed.sharing.unwrap().sync.expect("the pane says it").state, "full");
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced), "the rest goes on");
}

#[test]
fn refusing_a_machine_where_the_list_is_full_says_why_it_cannot_be_done() {
    let (a, b, _c, collection, _, _) = three_in_work();
    let d = machine(4);
    b_joins(&b, &d, "birch-desktop");
    fill_the_chain(&a, &collection);
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    let refused = sharing_remove::remove_machine(&a.store, &identity(&a), &seal::test_key(), WORK, &d.id, NOW + 11);
    assert!(refused.is_err_and(|e| e.to_string().contains("full")));
}

#[test]
fn a_vault_with_no_key_for_its_change_waits_alone() {
    use crate::backend::user_sync::keys::{KeyStore, SqlKeys};
    let a = machine(1);
    let work = shared_work_on_a(&a);
    a.add_vault("home", "Home");
    a.add_entry("entry-home", "Home key", "home");
    let home = a.share("home", "maple-laptop");
    a.pass(NOW);
    SqlKeys(&a.store.conn().lock().unwrap()).forget(&work, 0);
    change_value(&a, "entry-1", "changed", NOW + 1);
    change_value(&a, "entry-home", "changed too", NOW + 1);

    let pass = a.pass(NOW + 1);
    assert_eq!(pass.captured.written, 1, "the other Vault goes on");
    let state = |collection: &str| crate::backend::vault::sharing_history::sync_line(&a.store.conn().lock().unwrap(), collection, false, NOW + 1).map(|l| l.state);
    assert_eq!(state(&work).as_deref(), Some("stalled"));
    assert_ne!(state(&home).as_deref(), Some("stalled"));
}

#[test]
fn two_computers_alone_that_removed_each_other_apart_are_both_asked() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let on_b = b_joins(&a, &b, "maple-laptop").vault_id;
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    b.pass(NOW + 1);
    sharing_remove::remove_machine(&a.store, &identity(&a), &seal::test_key(), WORK, &b.id, NOW + 2).unwrap();
    sharing_remove::remove_machine(&b.store, &identity(&b), &seal::test_key(), &on_b, &a.id, NOW + 3).unwrap();

    // Neither lists the other, so the call that tells a removed computer is the only one the loop makes between them.
    let _ = tell(&a, &b, &collection);
    let _ = tell(&b, &a, &collection);
    assert!(shown(&a, WORK).question.is_some(), "a is asked");
    assert!(shown(&b, &on_b).question.is_some(), "b is asked");
}

#[test]
fn the_removal_call_gives_a_removed_computer_its_own_removal_and_a_stranger_nothing() {
    let (a, b, c, collection, _, _) = three_in_work();
    sharing_remove::remove_machine(&a.store, &identity(&a), &seal::test_key(), WORK, &b.id, NOW + 2).unwrap();
    let ask = MembersReq { collection: collection.clone(), have_n: 0, offered: Vec::new(), beside: Vec::new(), own_removal: true };

    let told = a.step(true, |ctx| ops::members(ctx, &b.id, &ask)).unwrap();
    assert_eq!(told.entries.iter().map(|e| e.change.puts_out()).collect::<Vec<_>>(), [vec![b.id.as_str()]], "its removal and nothing else");
    assert!(told.beside.is_empty() && told.taken.is_empty());
    assert!(a.step(true, |ctx| ops::members(ctx, &c.id, &ask)).unwrap().entries.is_empty(), "a member has nothing to be told");

    let stranger = machine(9);
    assert_eq!(a.step(true, |ctx| ops::members(ctx, &stranger.id, &ask)), Err(OpError::NotMember));
    assert!(a.step(true, |ctx| ops::hello(ctx, &stranger.id, std::slice::from_ref(&collection))).unwrap().is_empty());
}

/// What the loop does between each two of `computers`, a few times over.
fn all_hear(computers: &[(Machine, String)], collection: &str) {
    for _ in 0..3 {
        for (x, _) in computers {
            for (y, _) in computers.iter().filter(|(y, _)| y.id != x.id) {
                let _ = round(x, y, collection);
            }
        }
    }
}

/// Two computers that removed each other apart, each with the Vault's id there.
fn two_apart_asked() -> Vec<(Machine, String)> {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let on_b = b_joins(&a, &b, "maple-laptop").vault_id;
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    b.pass(NOW + 1);
    sharing_remove::remove_machine(&a.store, &identity(&a), &seal::test_key(), WORK, &b.id, NOW + 2).unwrap();
    sharing_remove::remove_machine(&b.store, &identity(&b), &seal::test_key(), &on_b, &a.id, NOW + 3).unwrap();
    let computers = vec![(a, WORK.to_string()), (b, on_b)];
    all_hear(&computers, &collection);
    computers
}

/// Three computers: `b` removed both others, and `a`, not having heard, removed `b`.
fn one_removed_both_others() -> Vec<(Machine, String)> {
    let (a, b, c, collection, on_b, on_c) = three_in_work();
    sharing_remove::remove_machine(&b.store, &identity(&b), &seal::test_key(), &on_b, &a.id, NOW + 2).unwrap();
    sharing_remove::remove_machine(&b.store, &identity(&b), &seal::test_key(), &on_b, &c.id, NOW + 3).unwrap();
    sharing_remove::remove_machine(&a.store, &identity(&a), &seal::test_key(), WORK, &b.id, NOW + 4).unwrap();
    let computers = vec![(a, WORK.to_string()), (b, on_b), (c, on_c)];
    all_hear(&computers, &collection);
    computers
}

/// `a` removed `b`, and `b`, not having heard, removed `c`.
fn removed_one_that_had_removed_another() -> Vec<(Machine, String)> {
    let (a, b, c, collection, on_b, on_c) = three_in_work();
    sharing_remove::remove_machine(&b.store, &identity(&b), &seal::test_key(), &on_b, &c.id, NOW + 2).unwrap();
    sharing_remove::remove_machine(&a.store, &identity(&a), &seal::test_key(), WORK, &b.id, NOW + 3).unwrap();
    let computers = vec![(a, WORK.to_string()), (b, on_b), (c, on_c)];
    all_hear(&computers, &collection);
    computers
}

#[test]
fn an_answer_names_a_computer_that_is_already_out() {
    let computers = removed_one_that_had_removed_another();
    let (a, on_a) = &computers[0];
    let question = shown(a, on_a).question.expect("a is asked");
    let mut named: Vec<usize> = question.choices.iter().map(|c| c.names.len()).collect();
    named.sort();
    assert_eq!(named, [1, 2], "b stays out, alone or with c: {:?}", question.choices);
}

/// Presses each answer each computer of `setup` offers, on a fresh set of them each time.
fn every_offered_answer_is_taken(setup: fn() -> Vec<(Machine, String)>) {
    let mut pressed = 0;
    for computer in 0..setup().len() {
        for choice in 0.. {
            let computers = setup();
            let (m, vault) = &computers[computer];
            let Some(question) = shown(m, vault).question else { break };
            let Some(out) = question.choices.get(choice).map(|c| c.out.clone()) else { break };
            assert!(!out.contains(&m.id), "computer {computer}: taking itself out is no answer to give there");
            let taken = sharing_question::answer(&m.store, &identity(m), &seal::test_key(), vault, &question.asked, &out, NOW + 10);
            assert_eq!(taken, Ok(()), "computer {computer}, choice {choice}");
            assert!(shown(m, vault).question.is_none(), "computer {computer}, choice {choice} leaves it asked");
            pressed += 1;
        }
    }
    assert!(pressed > 1);
}

#[test]
fn every_answer_two_computers_are_offered_is_taken() {
    every_offered_answer_is_taken(two_apart_asked);
}

#[test]
fn every_answer_three_computers_are_offered_is_taken_when_one_removed_both_others() {
    every_offered_answer_is_taken(one_removed_both_others);
}

#[test]
fn once_answered_with_two_computers_the_one_answered_out_is_named_as_maybe_still_asking() {
    let computers = two_apart_asked();
    let ((a, on_a), (b, on_b)) = (&computers[0], &computers[1]);
    let collection = get(&a.store.conn().lock().unwrap(), on_a).unwrap().expect("shared").collection;
    say(a, on_a, &[b], NOW + 4).unwrap();
    let may_ask = shown(a, on_a).answered.expect("something left to say").may_ask.expect("b may still ask");
    assert!(!may_ask.maker, "a made the Vault, b did not");
    // b hears a's answer and goes on asking its own person, who takes it out by stopping there.
    all_hear(&computers, &collection);
    assert!(shown(b, on_b).question.is_some(), "b still asks");
    sharing_stop::stop(&b.store, &identity(b), Some(&seal::test_key()), &Known(&[]), on_b, NOW + 10, true).unwrap();
    assert!(vaults::list_for(&b.store, Some(&b.id)).unwrap().iter().all(|v| v.sharing.is_none()), "nothing is shared on b, nor asked");
    assert!(shown(a, on_a).question.is_none());
}

#[test]
fn an_entry_is_kept_when_the_computer_that_made_the_vault_was_not_reached_lately() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let on_b = b_joins(&a, &b, "maple-laptop").vault_id;
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert_eq!(b.pass(NOW + 1).taken, 1);

    let stopped = stop(&b, &on_b, NOW + 20 * 60_000).unwrap();
    assert_eq!((stopped.entries_deleted, stopped.entries_kept), (Some(0), 1), "it may be the last copy");
}

#[test]
fn a_stop_asks_the_maker_and_keeps_everything_when_it_no_longer_shares() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let on_b = b_joins(&a, &b, "maple-laptop").vault_id;
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert_eq!(b.pass(NOW + 1).taken, 1);
    let asks = || still_names(&mut Link { asker: b.id.clone(), host: &a }, &collection);
    assert!(asks(), "a maker that shares names it");
    stop(&a, WORK, NOW + 2).unwrap();
    crate::backend::vault::delete(&a.store, "entry-1").unwrap();
    // No round in between.
    let shares = asks();
    assert!(!shares);
    let said = sharing_stop::preview(&b.store, &identity(&b), &seal::test_key(), &Known(&[]), &on_b, NOW + 3, shares).unwrap();
    assert_eq!(said, (1, 1), "the count says so");

    let stopped = sharing_stop::stop(&b.store, &identity(&b), Some(&seal::test_key()), &Known(&[]), &on_b, NOW + 3, shares).unwrap();
    assert_eq!((stopped.entries_deleted, stopped.entries_kept), (Some(0), 1), "it may be the last copy");
}

#[test]
fn a_computer_removed_long_before_does_not_hide_that_the_other_may_still_ask() {
    let (a, b, c, collection, on_b, _) = three_in_work();
    sharing_remove::remove_machine(&a.store, &identity(&a), &seal::test_key(), WORK, &c.id, NOW + 2).unwrap();
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    sharing_remove::remove_machine(&a.store, &identity(&a), &seal::test_key(), WORK, &b.id, NOW + 3).unwrap();
    sharing_remove::remove_machine(&b.store, &identity(&b), &seal::test_key(), &on_b, &a.id, NOW + 4).unwrap();
    let computers = vec![(a, WORK.to_string()), (b, on_b)];
    all_hear(&computers, &collection);
    let ((a, on_a), (b, _)) = (&computers[0], &computers[1]);
    say(a, on_a, &[b], NOW + 5).unwrap();
    assert!(shown(a, on_a).answered.expect("something left to say").may_ask.is_some(), "b may still ask");
}

#[test]
fn what_the_computer_that_made_the_vault_wrote_stays_after_it_stopped_and_deleted_it() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let on_b = b_joins(&a, &b, "maple-laptop").vault_id;
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert_eq!(b.pass(NOW + 1).taken, 1);
    stop(&a, WORK, NOW + 2).unwrap();
    crate::backend::vault::delete(&a.store, "entry-1").unwrap();
    // b asks once more, as the loop would, and is not answered as a member.
    assert!(!matches!(round(&b, &a, &collection).ended, Ended::Synced));

    let stopped = stop(&b, &on_b, NOW + 3).unwrap();
    assert_eq!((stopped.entries_deleted, stopped.entries_kept), (Some(0), 1), "it may be the last copy");
}

#[test]
fn a_vault_this_computer_is_alone_in_does_not_say_in_sync() {
    let computers = two_apart_asked();
    let ((a, on_a), (b, _)) = (&computers[0], &computers[1]);
    let collection = get(&a.store.conn().lock().unwrap(), on_a).unwrap().expect("shared").collection;
    status::note(&collection, &b.id, agentmux_common::time::now_ms(), &Ended::Paused, 0);
    say(a, on_a, &[b], NOW + 4).unwrap();
    assert_ne!(shown(a, on_a).sync.map(|line| line.state).as_deref(), Some("in_sync"));
}

#[test]
fn remove_pressed_again_after_something_was_written_says_it_did_not_take() {
    let (a, b, c, collection, _, _) = two_removed_each_other();
    // a hears what b did, and writes something before its person presses Remove again.
    let _ = round(&a, &c, &collection);
    a.add_entry("entry-2", "Mail login", WORK);
    a.pass(NOW + 4);
    let again = sharing_remove::remove_machine(&a.store, &identity(&a), &seal::test_key(), WORK, &b.id, NOW + 5);
    assert_eq!(again.map(|_| ()), Err(ShareError::NotTaken));
}

/// Whether `m` serves `collection`, and whether it is marked as being in the cloud.
fn served_and_cloud(m: &Machine, collection: &str) -> (bool, bool) {
    let conn = m.store.conn().lock().unwrap();
    (served::is(&conn, collection).unwrap(), served::is_cloud(&conn, collection).unwrap())
}

#[test]
fn a_vault_turned_on_for_the_cloud_only_is_not_served_until_the_network_is_turned_on() {
    let (a, b) = (machine(1), machine(2));
    a.add_vault(WORK, "Work");
    a.add_entry("entry-1", "Invoice provider key", WORK);
    let collection = a.step(false, |ctx| turn_on_cloud(ctx, WORK, "maple-laptop")).unwrap();
    assert_eq!(served_and_cloud(&a, &collection), (false, true));
    assert_eq!(a.capture(WORK, NOW), 1, "its entries are written into it all the same");
    let work = vaults::list(&a.store).unwrap().into_iter().find(|v| v.id == WORK).unwrap();
    assert!(work.sharing.is_none(), "it is not shown as shared with other computers");
    assert_eq!(a.share(WORK, "maple-laptop"), collection, "the network turned on later serves the same collection");
    assert_eq!(served_and_cloud(&a, &collection), (true, true));
    b_joins(&a, &b, "maple-laptop");
}

#[test]
fn stopping_the_network_on_a_vault_that_is_also_in_the_cloud_keeps_its_collection_and_entries() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let arrival = b_joins(&a, &b, "maple-laptop");
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert_eq!(b.pass(NOW + 1).taken, 1);
    served::set_cloud(&b.store.conn().lock().unwrap(), &collection, true).unwrap();

    let stopped = stop(&b, &arrival.vault_id, NOW + 2).unwrap();
    assert_eq!((stopped.entries_deleted, stopped.entries_kept), (None, 0));
    assert_eq!(b.store.vault_list().unwrap().len(), 1, "the entry stays");
    assert!(b.records(&collection) > 0, "so does the log");
    assert_eq!(served_and_cloud(&b, &collection), (false, true));
    assert_eq!(stop(&b, &arrival.vault_id, NOW + 3), Err(ShareError::NotShared));
}

#[test]
fn a_stop_on_a_vault_that_is_also_in_the_cloud_counts_every_entry_as_staying_and_asks_nobody() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let on_b = b_joins(&a, &b, "maple-laptop").vault_id;
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    assert_eq!(b.pass(NOW + 1).taken, 1);
    served::set_cloud(&b.store.conn().lock().unwrap(), &collection, true).unwrap();

    let said = sharing_stop::preview(&b.store, &identity(&b), &seal::test_key(), &Known(&[]), &on_b, NOW + 2, true).unwrap();
    assert_eq!(said, (1, 1), "nothing of it is deleted");
    assert_eq!(sharing_stop::maker_to_ask(&b.store, &identity(&b), &on_b, NOW + 2), None, "nothing depends on its answer");
}

/// How many entries the membership chain of `collection` holds on `m`.
fn chain_len(m: &Machine, collection: &str) -> usize {
    crate::backend::user_sync::chain_store::load_all(&m.store.conn().lock().unwrap()).unwrap()[collection].entries.len()
}

#[test]
fn stopping_and_starting_again_signs_nothing_into_the_chain() {
    let a = machine(1);
    a.add_vault(WORK, "Work");
    let collection = a.step(false, |ctx| turn_on_cloud(ctx, WORK, "a")).unwrap();
    let founded = chain_len(&a, &collection);
    a.share(WORK, "a");
    assert_eq!(chain_len(&a, &collection), founded + 1, "founded for the cloud: its first turn on the network opens it");
    stop(&a, WORK, NOW + 1).unwrap();
    a.share(WORK, "a");
    stop(&a, WORK, NOW + 2).unwrap();
    assert_eq!(chain_len(&a, &collection), founded + 1);
}

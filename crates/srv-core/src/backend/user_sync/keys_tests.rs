// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A collection's keys between machines with real sealing: a key reaches a joiner sealed to it and opens nowhere else,
// a removal starts a new key that only the machines left are given, a removal that loses a fork leaves no key behind, a
// removal that cannot be given a key is not signed, and a join waiting for a person is still there in the next call.

use std::collections::BTreeMap;

use rusqlite::Connection;

use super::adapter::NewestWins;
use super::chain_store;
use super::hlc::Clock;
use super::keys::{self, KeyStore, SqlKeys, StoreKeys};
use super::log::{self, Outcome, Signer};
use super::members::{Change, Chain, Entry, Policy, Subject};
use super::ops::{self, Ctx, JoinReq, Joined, KeyDelivery, KeysAns, KeysReq, Me, MembersReq, OpError, PendingJoin, Proof};
use super::seal;

const NOW: i64 = 1_800_000_000_000;
const C: &str = "board.k";

struct Yes;
impl Proof for Yes {
    fn auto_proven(&self, _: &str) -> bool {
        true
    }
    fn paired(&self, _: &str) -> bool {
        true
    }
}

/// A delivery that cannot make a key.
struct Cannot;
impl KeyDelivery for Cannot {
    fn keys_for(&self, _: &str, _: &Subject) -> Vec<(u32, String)> {
        Vec::new()
    }
    fn mint(&self, _: &str, _: u32) -> bool {
        false
    }
}

struct N {
    id: String,
    seed: [u8; 32],
    public: [u8; 32],
    subject: Subject,
    conn: Connection,
    chains: BTreeMap<String, Chain>,
    clock: Clock,
    pending: Vec<PendingJoin>,
}

fn n(seed: u8) -> N {
    let seed = [seed; 32];
    let public = ed25519_dalek::SigningKey::from_bytes(&seed).verifying_key().to_bytes();
    let subject = Subject::machine(&seed, &crate::backend::jekt_seal::box_public(&seed).unwrap(), "label").unwrap();
    let conn = Connection::open_in_memory().unwrap();
    log::init(&conn).unwrap();
    N { id: subject.id.clone(), clock: Clock::new(&subject.id), seed, public, subject, conn, chains: BTreeMap::new(), pending: Vec::new() }
}

impl N {
    /// Runs `f` with this machine's real key delivery over its own store.
    fn with<R>(&mut self, f: impl FnOnce(&mut Ctx) -> R) -> R {
        let store = SqlKeys(&self.conn);
        let delivery = StoreKeys { store: &store, wan_public: self.public, wan_seed: self.seed };
        let mut ctx = Ctx {
            conn: &self.conn,
            chains: &mut self.chains,
            clock: &mut self.clock,
            pending: &mut self.pending,
            me: Me { id: &self.id, private: &self.seed },
            proof: &Yes,
            keys: &delivery,
            now_ms: NOW,
            chain_cap: ops::MAX_ENTRIES,
            active: true,
        };
        f(&mut ctx)
    }

    fn found(&mut self, kind: &str, policy: Policy) {
        let store = SqlKeys(&self.conn);
        let delivery = StoreKeys { store: &store, wan_public: self.public, wan_seed: self.seed };
        ops::found(&self.conn, &mut self.chains, &delivery, C, kind, &self.subject, &self.seed, policy, NOW).unwrap();
    }

    fn epochs(&self) -> Vec<u32> {
        SqlKeys(&self.conn).epochs(C)
    }

    fn write(&mut self, record: &str, body: &str) -> super::record::Record {
        let ring = keys::ring(&SqlKeys(&self.conn), C);
        let mut signer = Signer { machine: &self.id, private: &self.seed, clock: &mut self.clock };
        log::append_local_with(&self.conn, &mut signer, C, record, false, NOW, seal::sealer(&ring, body.as_bytes())).unwrap()
    }

    fn open(&self, rec: &super::record::Record) -> Option<Vec<u8>> {
        let ring = keys::ring(&SqlKeys(&self.conn), C);
        seal::open(&ring, &rec.header, &rec.body).ok().map(|b| b.to_vec())
    }
}

/// `joiner` joins `host`'s collection, takes the chain and the keys it is given.
fn join(host: &mut N, joiner: &mut N, kind: &str) -> Vec<(u32, String)> {
    let req = JoinReq { collection: C.into(), subject: joiner.subject.clone() };
    let id = joiner.id.clone();
    let Joined::Added { entries, keys, sigs } = host.with(|ctx| ops::join(ctx, &id, &req)).unwrap() else { panic!("added") };
    let host_id = host.id.clone();
    let chain = ops::take_join(C, &joiner.id, entries, &|m| m == host_id).unwrap();
    assert!(ops::join_keys_signed(&chain, C, &host_id, &id, &keys, &sigs), "the host signed the keys it gave");
    ops::adopt(&joiner.conn, &mut joiner.chains, C, kind, chain, NOW).unwrap();
    let taken = joiner.with(|ctx| ctx.keys.take(C, &keys));
    assert_eq!(taken, keys.len());
    keys
}

fn catch_up(to: &mut N, from: &mut N) {
    let have = to.chains[C].entries.len() as u64;
    let id = to.id.clone();
    let ans = from.with(|ctx| ops::members(ctx, &id, &MembersReq { collection: C.into(), have_n: have, offered: vec![] })).unwrap();
    let chain = to.chains.get_mut(C).unwrap();
    for e in ans.entries {
        chain.take(C, e).unwrap();
    }
    ops::sync_epoch(&to.conn, C, chain).unwrap();
    chain_store::save(&to.conn, C, chain).unwrap();
}

fn pins_of(n: &N) -> log::Pins {
    n.chains[C].state(C).unwrap().pins()
}

fn take_record(to: &mut N, rec: &super::record::Record) {
    let pins = pins_of(to);
    let out = log::apply_remote(&to.conn, rec, &pins, &mut to.clock, NOW, &NewestWins).unwrap();
    assert!(matches!(out, Outcome::Applied | Outcome::Duplicate), "{out:?}");
}

fn ended(pairs: &[(&N, u64)]) -> BTreeMap<String, u64> {
    pairs.iter().map(|(n, s)| (n.id.clone(), *s)).collect()
}

#[test]
fn a_key_reaches_a_joiner_sealed_to_it_and_opens_nowhere_else() {
    let (mut a, mut b, c) = (n(1), n(2), n(3));
    a.found("kanban", Policy::AutoProven);
    assert_eq!(a.epochs(), vec![0], "the founder made the first key");
    let rec = a.write("card", "hello");
    let sealed = join(&mut a, &mut b, "kanban");
    assert_eq!(sealed.len(), 1);
    take_record(&mut b, &rec);
    assert_eq!(b.open(&rec).as_deref(), Some(&b"hello"[..]), "the new member opens what was written before it joined");
    let (epoch, text) = &sealed[0];
    assert!(keys::open_sealed(text, &b.public, &b.seed, C, *epoch).is_some());
    assert!(keys::open_sealed(text, &c.public, &c.seed, C, *epoch).is_none(), "another machine cannot open it");
    assert!(keys::open_sealed(text, &b.public, &b.seed, "board.other", *epoch).is_none(), "nor for another collection");
    assert!(keys::open_sealed(text, &b.public, &b.seed, C, epoch + 1).is_none(), "nor for another epoch");
    let stranger = c.id.clone();
    let ask = KeysReq { collection: C.into(), have: vec![] };
    assert_eq!(a.with(|ctx| ops::keys(ctx, &stranger, &ask)), Err(OpError::NotMember));
}

#[test]
fn a_removal_starts_a_new_key_that_only_the_machines_left_are_given() {
    let (mut a, mut b, mut c) = (n(1), n(2), n(3));
    a.found("kanban", Policy::AutoProven);
    join(&mut a, &mut b, "kanban");
    join(&mut a, &mut c, "kanban");
    catch_up(&mut b, &mut a);
    let gone = ended(&[(&a, 0), (&b, 0)]);
    let cid = c.id.clone();
    a.with(|ctx| ops::change(ctx, C, Change::Remove { id: cid, ended: gone })).unwrap();
    assert_eq!(a.epochs(), vec![0, 1], "the removal made the next key before it was signed");
    let after = a.write("card", "after the removal");
    catch_up(&mut b, &mut a);
    take_record(&mut b, &after);
    assert_eq!(b.open(&after), None, "B has no key for the new epoch yet");
    let (bid, cid) = (b.id.clone(), c.id.clone());
    let ask = KeysReq { collection: C.into(), have: vec![0] };
    let given = a.with(|ctx| ops::keys(ctx, &bid, &ask)).unwrap();
    assert_eq!(given.keys.iter().map(|(e, _)| *e).collect::<Vec<_>>(), vec![1], "only what B lacks");
    assert_eq!(b.with(|ctx| ctx.keys.take(C, &given.keys)), 1);
    assert_eq!(b.open(&after).as_deref(), Some(&b"after the removal"[..]));
    // The removed machine is given nothing, and a key of an epoch the chain has not reached is withheld.
    assert_eq!(a.with(|ctx| ops::keys(ctx, &cid, &KeysReq { collection: C.into(), have: vec![] })), Err(OpError::NotMember));
    assert!(keys::mint(&SqlKeys(&a.conn), C, 2));
    let again = a.with(|ctx| ops::keys(ctx, &bid, &KeysReq { collection: C.into(), have: vec![] })).unwrap();
    assert_eq!(again.keys.iter().map(|(e, _)| *e).collect::<Vec<_>>(), vec![0, 1]);
}

#[test]
fn a_removal_that_loses_a_fork_leaves_no_key_behind_and_one_that_cannot_be_given_a_key_is_not_signed() {
    let (mut a, mut b, mut c) = (n(1), n(2), n(3));
    a.found("kanban", Policy::AutoProven);
    join(&mut a, &mut b, "kanban");
    join(&mut a, &mut c, "kanban");
    catch_up(&mut b, &mut a);
    let policy = a.with(|ctx| ops::change(ctx, C, Change::SetPolicy { policy: Policy::Approve })).unwrap();
    let (gone, cid, aid) = (ended(&[(&a, 0), (&b, 0)]), c.id.clone(), a.id.clone());
    b.with(|ctx| ops::change(ctx, C, Change::Remove { id: cid, ended: gone })).unwrap();
    assert_eq!(b.epochs(), vec![0, 1]);
    // The earlier member's entry wins at B: the removal is gone, and with it the key B made for it.
    let offer = MembersReq { collection: C.into(), have_n: 3, offered: vec![policy] };
    let ans = b.with(|ctx| ops::members(ctx, &aid, &offer)).unwrap();
    assert!(matches!(ans.taken[0], Ok(super::members::Taken::Replaced(_))));
    assert_eq!(b.epochs(), vec![0], "the key of the lost removal is forgotten");

    // A removal that cannot be given a key is not signed.
    let before = a.chains[C].entries.len();
    let mut ctx_cannot = Ctx {
        conn: &a.conn,
        chains: &mut a.chains,
        clock: &mut a.clock,
        pending: &mut a.pending,
        me: Me { id: &a.id, private: &a.seed },
        proof: &Yes,
        keys: &Cannot,
        now_ms: NOW,
        chain_cap: ops::MAX_ENTRIES,
        active: true,
    };
    let cid = c.id.clone();
    let gone = ended(&[(&b, 0)]);
    assert_eq!(ops::change(&mut ctx_cannot, C, Change::Remove { id: cid, ended: gone }), Err(OpError::NoKey));
    assert_eq!(ctx_cannot.chains[C].entries.len(), before);
}

#[test]
fn a_removal_another_machine_made_and_gave_its_key_for_leaves_no_key_when_it_loses_a_fork() {
    let (mut a, mut b, mut c, mut d) = (n(1), n(2), n(3), n(4));
    a.found("kanban", Policy::AutoProven);
    join(&mut a, &mut b, "kanban");
    join(&mut a, &mut c, "kanban");
    join(&mut a, &mut d, "kanban");
    catch_up(&mut b, &mut a);
    catch_up(&mut c, &mut a);
    let policy = a.with(|ctx| ops::change(ctx, C, Change::SetPolicy { policy: Policy::Approve })).unwrap();
    let (gone, did, aid, cid) = (ended(&[(&a, 0), (&b, 0), (&c, 0)]), d.id.clone(), a.id.clone(), c.id.clone());
    b.with(|ctx| ops::change(ctx, C, Change::Remove { id: did, ended: gone })).unwrap();
    // C learns of B's removal and is given the key B made for it.
    catch_up(&mut c, &mut b);
    let given = b.with(|ctx| ops::keys(ctx, &cid, &KeysReq { collection: C.into(), have: vec![0] })).unwrap();
    assert_eq!(c.with(|ctx| ctx.keys.take(C, &given.keys)), 1);
    assert_eq!(c.epochs(), vec![0, 1]);
    // A's earlier entry wins at C: the removal is gone, and with it the key B made, which C did not sign.
    let offer = MembersReq { collection: C.into(), have_n: 4, offered: vec![policy] };
    let ans = c.with(|ctx| ops::members(ctx, &aid, &offer)).unwrap();
    assert!(matches!(ans.taken[0], Ok(super::members::Taken::Replaced(_))));
    assert_eq!(c.epochs(), vec![0], "the key of the lost removal is forgotten here too, so the winner's key can be taken");
}

#[test]
fn two_removals_that_lose_in_one_batch_each_leave_no_key_whichever_is_replaced_first() {
    let (mut a, mut b, mut c, mut d) = (n(1), n(2), n(3), n(4));
    a.found("kanban", Policy::AutoProven);
    join(&mut a, &mut b, "kanban");
    join(&mut a, &mut c, "kanban");
    join(&mut a, &mut d, "kanban");
    catch_up(&mut b, &mut a);
    // B removes C and then D: two removals in a row, at the epochs 1 and 2.
    let (cid, did, aid) = (c.id.clone(), d.id.clone(), a.id.clone());
    let (with_d, without_d) = (ended(&[(&a, 0), (&b, 0), (&d, 0)]), ended(&[(&a, 0), (&b, 0)]));
    b.with(|ctx| ops::change(ctx, C, Change::Remove { id: cid, ended: with_d })).unwrap();
    b.with(|ctx| ops::change(ctx, C, Change::Remove { id: did, ended: without_d })).unwrap();
    assert_eq!(b.epochs(), vec![0, 1, 2]);
    // The earlier member's entries win at both places: one follows the first removal, one follows the chain they share.
    let policy = Change::SetPolicy { policy: Policy::Approve };
    let first_removal = b.chains[C].entries[4].clone();
    let mut other = a.chains[C].clone();
    let late = {
        other.take(C, first_removal).unwrap();
        other.next(&a.seed, C, &aid, policy.clone()).unwrap()
    };
    let early = a.chains[C].next(&a.seed, C, &aid, policy).unwrap();
    // The one at the later place is offered first, so by the time the earlier one replaces the first removal the chain
    // no longer holds the entries that lost with it.
    let offer = MembersReq { collection: C.into(), have_n: 4, offered: vec![late, early] };
    let ans = b.with(|ctx| ops::members(ctx, &aid, &offer)).unwrap();
    assert!(ans.taken.iter().all(|t| matches!(t, Ok(super::members::Taken::Replaced(_)))), "{:?}", ans.taken);
    assert_eq!(b.epochs(), vec![0], "the keys of both lost removals are forgotten, not the first one twice");
}

#[test]
fn a_join_waiting_for_a_person_is_still_there_in_the_next_call() {
    let (mut a, b) = (n(1), n(2));
    a.found("kanban", Policy::Approve);
    let req = JoinReq { collection: C.into(), subject: b.subject.clone() };
    let id = b.id.clone();
    assert_eq!(a.with(|ctx| ops::join(ctx, &id, &req)), Ok(Joined::Pending));
    chain_store::save_pending(&a.conn, &a.pending).unwrap();
    a.pending = chain_store::load_pending(&a.conn).unwrap();
    assert_eq!(a.pending.len(), 1);
    let entry: Entry = a.with(|ctx| ops::approve(ctx, C, &id)).unwrap();
    assert_eq!(entry.signer, a.id);
    chain_store::save_pending(&a.conn, &a.pending).unwrap();
    assert!(chain_store::load_pending(&a.conn).unwrap().is_empty());
}

#[test]
fn a_removal_that_is_not_taken_leaves_no_key_and_a_joiner_is_never_given_an_epoch_the_chain_has_not_reached() {
    let (mut a, mut b, mut c) = (n(1), n(2), n(3));
    a.found("kanban", Policy::AutoProven);
    join(&mut a, &mut b, "kanban");
    // A removal that cannot be taken (it names no member, and a stale end) leaves no key for the epoch it would start.
    let bad = a.with(|ctx| ops::change(ctx, C, Change::Remove { id: "nobody".into(), ended: BTreeMap::new() }));
    assert_eq!(bad, Err(OpError::Bad));
    assert_eq!(a.epochs(), vec![0], "no key was left for an epoch that has not started");
    // Even a key that is there (made some other way) is not handed to a joiner: only the epochs the chain has reached.
    assert!(keys::mint(&SqlKeys(&a.conn), C, 1));
    let given = join(&mut a, &mut c, "kanban");
    assert_eq!(given.iter().map(|(e, _)| *e).collect::<Vec<_>>(), vec![0]);
    // A real removal then makes its own key, not the one that was left.
    let stale = SqlKeys(&a.conn).get(C, 1).unwrap();
    let (gone, bid) = (ended(&[(&a, 0), (&c, 0)]), b.id.clone());
    a.with(|ctx| ops::change(ctx, C, Change::Remove { id: bid, ended: gone })).unwrap();
    let fresh = SqlKeys(&a.conn).get(C, 1).unwrap();
    assert_ne!(stale.as_slice(), fresh.as_slice(), "the removed machine never held the key of the epoch that excludes it");
}

#[test]
fn a_delivered_key_is_kept_only_when_a_member_signed_it_for_this_machine_and_it_opens_what_is_held() {
    let (mut a, mut b, mut c) = (n(1), n(2), n(3));
    a.found("kanban", Policy::AutoProven);
    join(&mut a, &mut b, "kanban");
    join(&mut a, &mut c, "kanban");
    catch_up(&mut b, &mut a);
    // Removing c starts the next epoch; a writes at it, and b takes the record without the key.
    let (gone, cid) = (ended(&[(&a, 0), (&b, 0)]), c.id.clone());
    a.with(|ctx| ops::change(ctx, C, Change::Remove { id: cid, ended: gone })).unwrap();
    let after = a.write("card", "after the removal");
    catch_up(&mut b, &mut a);
    take_record(&mut b, &after);
    let bid = b.id.clone();
    let ans = a.with(|ctx| ops::keys(ctx, &bid, &KeysReq { collection: C.into(), have: vec![0] })).unwrap();
    assert_eq!((ans.keys.len(), ans.sigs.len(), ans.signer.as_str()), (1, 1, a.id.as_str()), "a delivery is signed by the member that makes it");

    // Not signed, signed in the name of a machine that is no member, or signed for another machine: nothing is kept.
    let unsigned = KeysAns { sigs: Vec::new(), ..ans.clone() };
    assert_eq!(b.with(|ctx| ops::accept_keys(ctx, C, &unsigned)), 0);
    let by_a_removed_machine = KeysAns { signer: c.id.clone(), ..ans.clone() };
    assert_eq!(b.with(|ctx| ops::accept_keys(ctx, C, &by_a_removed_machine)), 0);
    let for_c = a.with(|ctx| ops::keys(ctx, &c.id, &KeysReq { collection: C.into(), have: vec![0] }));
    assert_eq!(for_c, Err(OpError::NotMember), "a machine that is removed is given none");
    let meant_for_another = KeysAns { sigs: vec![keys::sign_delivery(&a.seed, C, 1, &ans.keys[0].1, &c.id).unwrap()], ..ans.clone() };
    assert_eq!(b.with(|ctx| ops::accept_keys(ctx, C, &meant_for_another)), 0);

    // A member signs a key that is not the epoch's: it does not open the record b holds at that epoch, so it is not kept.
    let wrong = seal::generate_key().unwrap();
    let sealed = keys::seal_to(&wrong, C, 1, &b.subject).unwrap();
    let sig = keys::sign_delivery(&a.seed, C, 1, &sealed, &bid).unwrap();
    let evil = KeysAns { keys: vec![(1, sealed)], signer: a.id.clone(), sigs: vec![sig] };
    assert_eq!(b.with(|ctx| ops::accept_keys(ctx, C, &evil)), 0);
    assert_eq!(b.epochs(), vec![0], "the wrong key was not kept, so the right one can still come");

    // The honest delivery is kept, and opens the record.
    assert_eq!(b.with(|ctx| ops::accept_keys(ctx, C, &ans)), 1);
    assert_eq!(b.open(&after).as_deref(), Some(&b"after the removal"[..]));
}

#[test]
fn a_recovery_member_is_given_the_keys_though_it_has_no_signing_key() {
    let secret = [9u8; 32];
    let box_key = curve25519_dalek::montgomery::MontgomeryPoint::mul_base_clamped(secret).to_bytes();
    let recovery = Subject::recovery(&box_key, "sealed");
    let key = seal::generate_key().unwrap();
    let sealed = keys::seal_to(&key, C, 0, &recovery).unwrap();
    assert_eq!(*keys::open_recovery(&sealed, secret, C, 0).unwrap(), *key);
    assert!(keys::open_recovery(&sealed, [8; 32], C, 0).is_none(), "nobody else opens it");
    assert!(keys::open_recovery(&sealed, secret, C, 1).is_none(), "nor at another epoch");

    let mut a = n(1);
    a.found("kanban", Policy::Approve);
    assert_eq!(a.with(|ctx| ctx.keys.keys_for(C, &recovery)).len(), 1);
}

#[test]
fn a_lost_removals_key_comes_back_when_that_removal_wins_again() {
    // f founds; b, a and c join in that order, so b is the earliest of the three.
    let (mut f, mut b, mut a, mut c) = (n(1), n(2), n(3), n(4));
    f.found("kanban", Policy::AutoProven);
    join(&mut f, &mut b, "kanban");
    join(&mut f, &mut a, "kanban");
    join(&mut f, &mut c, "kanban");
    catch_up(&mut b, &mut f);
    catch_up(&mut a, &mut f);
    let gone = ended(&[(&f, 0)]);
    let (aid, bid, cid) = (a.id.clone(), b.id.clone(), c.id.clone());
    // Each removes another at the same position.
    let by_b = b.with(|ctx| ops::change(ctx, C, Change::Remove { id: cid, ended: gone.clone() })).unwrap();
    let by_a = a.with(|ctx| ops::change(ctx, C, Change::Remove { id: bid, ended: gone.clone() })).unwrap();
    let by_c = c.with(|ctx| ops::change(ctx, C, Change::Remove { id: aid.clone(), ended: gone.clone() })).unwrap();
    let written = b.write("card", "under b's removal");
    assert_eq!(b.chains[C].entries.last(), Some(&by_b));
    // a's removal takes b out, so b's own no longer stands.
    let offer = |entry| MembersReq { collection: C.into(), have_n: 4, offered: vec![entry] };
    b.with(|ctx| ops::members(ctx, &aid, &offer(by_a.clone()))).unwrap();
    assert_eq!(b.chains[C].entries.last(), Some(&by_a));
    assert_eq!(b.epochs(), vec![0], "the lost removal's key is not the epoch's");
    assert_eq!(b.open(&written), None);
    // c's takes a out: every one of the three is now removed by another, and the earliest, b, wins.
    b.with(|ctx| ops::members(ctx, &aid, &offer(by_c))).unwrap();
    assert_eq!(b.chains[C].entries.last(), Some(&by_b));
    assert_eq!(b.epochs(), vec![0, 1]);
    assert_eq!(b.open(&written).as_deref(), Some(&b"under b's removal"[..]));
}

#[test]
fn what_was_written_under_a_removal_that_lost_is_written_again_and_the_others_open_it() {
    let (mut a, mut b, mut c) = (n(1), n(2), n(3));
    a.found("kanban", Policy::AutoProven);
    join(&mut a, &mut b, "kanban");
    join(&mut a, &mut c, "kanban");
    catch_up(&mut b, &mut a);
    let gone = ended(&[(&a, 0), (&b, 0)]);
    let (aid, bid, cid) = (a.id.clone(), b.id.clone(), c.id.clone());
    // a and b remove c at the same time, each making its own key; b writes under its own.
    let by_a = a.with(|ctx| ops::change(ctx, C, Change::Remove { id: cid.clone(), ended: gone.clone() })).unwrap();
    b.with(|ctx| ops::change(ctx, C, Change::Remove { id: cid.clone(), ended: gone.clone() })).unwrap();
    let written = b.write("card", "under the removal that lost");
    b.with(|ctx| ops::members(ctx, &aid, &MembersReq { collection: C.into(), have_n: 3, offered: vec![by_a] })).unwrap();
    assert_eq!(b.epochs(), vec![0]);
    // a's key is taken although b holds a record at that epoch which it does not open.
    let given = a.with(|ctx| ops::keys(ctx, &bid, &KeysReq { collection: C.into(), have: vec![0] })).unwrap();
    assert_eq!(b.with(|ctx| ops::accept_keys(ctx, C, &given)), 1);
    let again = b.with(|ctx| {
        let (ring, lost) = (ctx.keys.ring(C), ctx.keys.aside(C));
        let mut signer = Signer { machine: ctx.me.id, private: ctx.me.private, clock: &mut *ctx.clock };
        ops::reissue_with(ctx.conn, &mut signer, &ring, &lost, C, NOW).unwrap()
    });
    assert_eq!(again, 1);
    let new = log::current(&b.conn, C, "card").unwrap().unwrap();
    take_record(&mut a, &written);
    take_record(&mut a, &new);
    assert_eq!(a.open(&written), None, "a never had that key");
    assert_eq!(a.open(&new).as_deref(), Some(&b"under the removal that lost"[..]));
    // The key stays set aside, and nothing is left to write with it.
    assert_eq!(b.with(|ctx| ctx.keys.aside(C).len()), 1);
    assert_eq!(log::own_current(&b.conn, C, &b.id).unwrap(), vec![new]);
}

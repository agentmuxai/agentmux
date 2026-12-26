// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A round of sync with one peer against in-memory fake machines: two machines that wrote apart end up holding the
// same in one round, a long backlog comes over in batches, a machine without the lock asks and answers nothing, a
// stranger gets nothing, a removed machine learns who removed it and stops, a lying answer is not taken, and an
// unreachable peer ends the round without harm.

use super::adapter::NewestWins;
use super::aside;
use super::log::{self, Refused};
use super::chain_store;
use super::members::{Change, Entry, Policy};
use super::ops::{self, Held, KeysAns, KeysReq, MembersAns, MembersReq, OpError, PullAns, PullReq, PushAns, PushReq};
use super::ops_tests::{ended, node, three, Node, C, NOW};
use super::ops::{Ctx, KeyDelivery};
use super::hlc::{Version, MAX_SKEW_MS};
use super::record::{Header, FloorProof, Record};
use super::members::Subject;
use super::seal::KeyRing;
use zeroize::Zeroizing;
use super::round::{sync_collection, tell_removed, CallError, Ended, PeerCalls, Round, Session};

/// The calls of `asker` to `host`, answered by the real ops of `host`.
struct Link<'a> {
    asker: String,
    host: &'a mut Node,
    down: bool,
    /// Answers a pull with more records than were asked for.
    pad_pull: bool,
    keys_asked: usize,
    /// Answers a key ask with this many epochs, as a peer does after many removals.
    many_keys: u32,
    /// Answers `hello` as a version from before the member list's rules had a number.
    older: bool,
}

fn link<'a>(asker: &Node, host: &'a mut Node) -> Link<'a> {
    Link { asker: asker.id.clone(), host, down: false, pad_pull: false, keys_asked: 0, many_keys: 0, older: false }
}

fn refused(e: OpError) -> CallError {
    CallError::Refused(e.code().to_string())
}

impl PeerCalls for Link<'_> {
    fn hello(&mut self, collections: &[String]) -> Result<Vec<Held>, CallError> {
        if self.down {
            return Err(CallError::Unreachable("no route".into()));
        }
        let mut held = ops::hello(&self.host.ctx(), &self.asker, collections).map_err(refused)?;
        if self.older {
            held.iter_mut().for_each(|h| h.rules = 0);
        }
        Ok(held)
    }
    fn members(&mut self, req: &MembersReq) -> Result<MembersAns, CallError> {
        ops::members(&mut self.host.ctx(), &self.asker, req).map_err(refused)
    }
    fn keys(&mut self, req: &KeysReq) -> Result<KeysAns, CallError> {
        self.keys_asked += 1;
        let mut ans = ops::keys(&self.host.ctx(), &self.asker, req).map_err(refused)?;
        if self.many_keys > 0 {
            ans.keys = (0..self.many_keys).map(|epoch| (epoch, "sealed-key".to_string())).collect();
            ans.sigs = vec![String::new(); ans.keys.len()];
        }
        Ok(ans)
    }
    fn pull(&mut self, req: &PullReq) -> Result<PullAns, CallError> {
        let mut ans = ops::pull(&self.host.ctx(), &self.asker, req).map_err(refused)?;
        if self.pad_pull {
            let first = ans.records[0].clone();
            ans.records = vec![first; ops::MAX_BATCH_RECORDS + 1];
        }
        Ok(ans)
    }
    fn push(&mut self, req: &PushReq) -> Result<PushAns, CallError> {
        ops::push(&mut self.host.ctx(), &self.asker, req, &NewestWins).map_err(refused)
    }
}

/// A node as the asking side of a round: its state, lent for one closure.
struct Mine<'a>(&'a mut Node);

/// The keys every test node holds (epochs 0 and 1), and a sealed key for any member.
struct RingKeys;

impl KeyDelivery for RingKeys {
    fn keys_for(&self, _: &str, _: &Subject) -> Vec<(u32, String)> {
        vec![(0, "sealed-key".to_string())]
    }
    fn ring(&self, _: &str) -> KeyRing {
        let mut ring = KeyRing::new();
        ring.insert(0, Zeroizing::new([7u8; 32]));
        ring.insert(1, Zeroizing::new([8u8; 32]));
        ring
    }
}

impl Session for Mine<'_> {
    fn with<R>(&mut self, f: impl FnOnce(&mut Ctx) -> R) -> Result<R, String> {
        let keys = RingKeys;
        let mut ctx = self.0.ctx();
        ctx.keys = &keys;
        Ok(f(&mut ctx))
    }
}

fn round(asker: &mut Node, host: &mut Node) -> Round {
    let mut l = link(asker, host);
    sync_collection(&mut Mine(asker), &mut l, C, &NewestWins)
}

#[test]
fn a_peer_holding_more_of_a_machines_own_records_than_it_does_means_it_was_restored() {
    let (mut a, mut b, _) = three("kanban");
    b.write(C, "task.1", "one");
    b.write(C, "task.2", "two");
    assert!(!round(&mut b, &mut a).rewound, "an ordinary round is not a restore");
    // b comes back from a backup that held none of its own later records; a still holds them.
    b.conn.execute("DELETE FROM db_sync_log WHERE collection = ?1 AND origin = ?2", rusqlite::params![C, b.id]).unwrap();
    assert!(round(&mut b, &mut a).rewound);
    let theirs = log::Vector::from([("m".to_string(), 3u64)]);
    assert!(log::rewound("m", &log::Vector::from([("m".to_string(), 1u64)]), &theirs));
    assert!(!log::rewound("m", &theirs, &theirs));
    assert!(!log::rewound("m", &theirs, &log::Vector::new()), "a peer that holds none of ours is not a restore");
}

#[test]
fn machines_that_wrote_apart_hold_the_same_after_one_round() {
    let (mut a, mut b, _) = three("kanban");
    a.write(C, "task.1", "from a");
    b.write(C, "task.2", "from b");
    let r = round(&mut b, &mut a);
    assert_eq!(r.ended, Ended::Synced);
    assert_eq!((r.pulled, r.pushed), (1, 1));
    assert_eq!(a.vector(C), b.vector(C));
    assert_eq!(log::current(&a.conn, C, "task.2").unwrap().unwrap().header.origin, b.id);
    assert_eq!(log::current(&b.conn, C, "task.1").unwrap().unwrap().header.origin, a.id);
    let again = round(&mut b, &mut a);
    assert!(!again.changed(), "a second round with nothing new changes nothing: {again:?}");
}

#[test]
fn a_backlog_longer_than_one_batch_comes_over_in_one_round() {
    let (mut a, mut b, _) = three("kanban");
    for i in 0..(ops::MAX_BATCH_RECORDS * 2 + 50) {
        a.write(C, &format!("task.{i}"), "x");
    }
    let r = round(&mut b, &mut a);
    assert_eq!(r.ended, Ended::Synced);
    assert_eq!(r.pulled, ops::MAX_BATCH_RECORDS * 2 + 50);
    assert_eq!(a.vector(C), b.vector(C));
}

/// Loses the computer's lock after `left` steps.
struct Losing<'a> {
    node: Mine<'a>,
    left: usize,
}

impl Session for Losing<'_> {
    fn with<R>(&mut self, f: impl FnOnce(&mut Ctx) -> R) -> Result<R, String> {
        match self.left.checked_sub(1) {
            Some(left) => self.left = left,
            None => (self.node.0).active = false,
        }
        self.node.with(f)
    }
}

#[test]
fn a_round_that_loses_the_lock_takes_no_further_step() {
    let (mut a, mut b, _) = three("kanban");
    a.write(C, "task.1", "x");
    let mut l = link(&b, &mut a);
    let r = sync_collection(&mut Losing { node: Mine(&mut b), left: 1 }, &mut l, C, &NewestWins);
    assert_eq!(r.ended, Ended::NotActive);
    assert!(b.vector(C).is_empty(), "nothing was taken after the lock was gone");
}

#[test]
fn a_member_that_holds_many_key_epochs_may_still_ask_for_keys() {
    let (mut a, b, _) = three("kanban");
    let ask = |n: u32| KeysReq { collection: C.into(), have: (0..n).collect() };
    assert!(ops::keys(&a.ctx(), &b.id, &ask(200)).is_ok());
    assert_eq!(ops::keys(&a.ctx(), &b.id, &ask(ops::MAX_KEY_EPOCHS as u32 + 1)).err(), Some(OpError::TooBig));
}

#[test]
fn a_machine_that_lacks_many_key_epochs_takes_the_answer() {
    let (mut a, mut b, _) = three("kanban");
    let mut l = link(&b, &mut a);
    l.many_keys = 70;
    assert_eq!(sync_collection(&mut Mine(&mut b), &mut l, C, &NewestWins).ended, Ended::Synced);
}

#[test]
fn an_install_without_the_lock_neither_asks_nor_answers() {
    let (mut a, mut b, _) = three("kanban");
    a.write(C, "task.1", "x");
    b.active = false;
    assert_eq!(round(&mut b, &mut a).ended, Ended::NotActive);
    b.active = true;
    a.active = false;
    assert_eq!(round(&mut b, &mut a).ended, Ended::PeerIdle);
    assert!(b.vector(C).is_empty(), "nothing was taken from a peer that does not hold its lock");
}

#[test]
fn a_peer_that_settles_the_member_list_by_other_rules_is_not_synced_with() {
    let (mut a, mut b, _) = three("kanban");
    a.write(C, "task.1", "x");
    let mut l = link(&b, &mut a);
    l.older = true;
    let r = sync_collection(&mut Mine(&mut b), &mut l, C, &NewestWins);
    assert!(matches!(r.ended, Ended::Distrusted(_)), "{r:?}");
    assert!(!r.changed());
    assert!(b.vector(C).is_empty());
}

#[test]
fn a_peer_that_does_not_list_this_machine_is_reported_and_nothing_is_taken() {
    let (mut a, b, _) = three("kanban");
    let mut stranger = node(9);
    a.write(C, "task.1", "x");
    // The stranger holds the collection by name (it was never added), and the host answers it as for one that does not exist.
    stranger.found(C, "kanban", super::members::Policy::Approve);
    let r = round(&mut stranger, &mut a);
    assert_eq!(r.ended, Ended::NotAMemberThere);
    assert!(!r.changed());
    assert!(b.vector(C).is_empty());
}

#[test]
fn a_machine_removed_while_away_learns_who_removed_it_and_gets_nothing_after_it() {
    let (mut a, b, mut c) = three("kanban");
    let gone = ended(&[(&a, 0), (&b, 0)]);
    ops::change(&mut a.ctx(), C, Change::Remove { id: c.id.clone(), ended: gone }).unwrap();
    a.write(C, "task.after", "never for c");
    c.write(C, "task.mine", "kept here");
    let r = round(&mut c, &mut a);
    assert_eq!(r.ended, Ended::Removed { by: a.id.clone() });
    assert_eq!(r.entries_taken, 1);
    assert_eq!((r.pulled, r.pushed), (0, 0), "nothing after the removal is read or written");
    assert!(log::current(&c.conn, C, "task.mine").unwrap().is_some(), "its own records stay readable here");
    assert!(log::current(&a.conn, C, "task.mine").unwrap().is_none());
    assert!(log::current(&c.conn, C, "task.after").unwrap().is_none());
    let again = round(&mut c, &mut a);
    assert_eq!(again.ended, Ended::NotHere, "once removed, the machine no longer syncs the collection");
}

#[test]
fn a_removed_machine_hears_it_from_a_member_that_is_not_the_remover() {
    let (mut a, mut b, mut c) = three("kanban");
    let gone = ended(&[(&a, 0), (&b, 0)]);
    let remove = ops::change(&mut a.ctx(), C, Change::Remove { id: c.id.clone(), ended: gone }).unwrap();
    let ans = ops::members(&mut b.ctx(), &a.id, &MembersReq { collection: C.into(), have_n: 3, offered: vec![remove], beside: Vec::new(), own_removal: false }).unwrap();
    assert_eq!(ans.taken.len(), 1);
    let r = round(&mut c, &mut b);
    assert_eq!(r.ended, Ended::Removed { by: a.id.clone() });
}

#[test]
fn an_answer_over_the_cap_is_not_taken() {
    let (mut a, mut b, _) = three("kanban");
    a.write(C, "task.1", "x");
    let mut l = link(&b, &mut a);
    l.pad_pull = true;
    let r = sync_collection(&mut Mine(&mut b), &mut l, C, &NewestWins);
    assert!(matches!(r.ended, Ended::Distrusted(_)), "{:?}", r.ended);
    assert!(b.vector(C).is_empty(), "nothing from a padded answer was applied");
}

#[test]
fn an_unreachable_peer_ends_the_round_and_changes_nothing() {
    let (mut a, mut b, _) = three("kanban");
    b.write(C, "task.1", "x");
    let mut l = link(&b, &mut a);
    l.down = true;
    let r = sync_collection(&mut Mine(&mut b), &mut l, C, &NewestWins);
    assert_eq!(r.ended, Ended::Unreachable("no route".into()));
    assert!(!r.changed());
    assert!(a.vector(C).is_empty());
}

#[test]
fn a_machine_that_lacks_a_key_asks_for_it_once() {
    let (mut a, mut b, _) = three("kanban");
    // The fake key store holds nothing, so the round asks once.
    let mut l = link(&b, &mut a);
    let r = sync_collection(&mut Mine(&mut b), &mut l, C, &NewestWins);
    assert_eq!(r.ended, Ended::Synced);
    assert_eq!(l.keys_asked, 1);
}

#[test]
fn a_record_for_another_collection_is_refused_alone_and_the_one_beside_it_is_taken() {
    let (mut a, mut b, _) = three("kanban");
    a.write(C, "task.1", "x");
    let mut o = node(9);
    o.found("board.other", "kanban", super::members::Policy::Approve);
    let rec = o.write("board.other", "task.9", "y");
    // A record for another collection in a push to a: refused on its own, and the valid one beside it is taken.
    let valid = b.write(C, "task.2", "z");
    let ans = ops::push(&mut a.ctx(), &b.id, &PushReq { collection: C.into(), records: vec![rec, valid], ..Default::default() }, &NewestWins).unwrap();
    assert_eq!(ans.results[0], Err(Refused::UnknownCollection));
    assert!(ans.results[1].is_ok());
}

/// A peer whose answer to a membership ask is the given entries, as when its chain moved between this machine's ask and
/// the answer; every other call goes to the real ops.
struct Answering<'a> {
    inner: Link<'a>,
    entries: Vec<Entry>,
    /// What it answers a pull with, in place of the real answer.
    pulled: Option<Vec<Record>>,
}

impl PeerCalls for Answering<'_> {
    fn hello(&mut self, collections: &[String]) -> Result<Vec<Held>, CallError> {
        self.inner.hello(collections)
    }
    fn members(&mut self, _: &MembersReq) -> Result<MembersAns, CallError> {
        Ok(MembersAns { entries: self.entries.clone(), n: 4, taken: vec![], beside: vec![] })
    }
    fn keys(&mut self, req: &KeysReq) -> Result<KeysAns, CallError> {
        self.inner.keys(req)
    }
    fn pull(&mut self, req: &PullReq) -> Result<PullAns, CallError> {
        match &self.pulled {
            Some(records) => Ok(PullAns { records: records.clone(), more: false, epoch: 0, n: 3, floors: Default::default(), floor_proof: None, asking: false }),
            None => self.inner.pull(req),
        }
    }
    fn push(&mut self, req: &PushReq) -> Result<PushAns, CallError> {
        self.inner.push(req)
    }
}

#[test]
fn an_entry_only_held_beside_the_chain_is_a_change_to_tell_of() {
    // Apart: A removes B, C removes B, and B removes A. B's removal does not count, and A's person is asked.
    let (mut a, mut b, mut c) = three("kanban");
    let without_b = ended(&[(&a, 0), (&c, 0)]);
    ops::change(&mut a.ctx(), C, Change::Remove { id: b.id.clone(), ended: without_b.clone() }).unwrap();
    ops::change(&mut c.ctx(), C, Change::Remove { id: b.id.clone(), ended: without_b }).unwrap();
    let without_a = ended(&[(&b, 0), (&c, 0)]);
    ops::change(&mut b.ctx(), C, Change::Remove { id: a.id.clone(), ended: without_a }).unwrap();
    round(&mut a, &mut c);
    let chain = a.chains[C].entries.clone();
    let mut l = link(&a, &mut b);
    let r = tell_removed(&mut Mine(&mut a), &mut l, C);
    assert_eq!(a.chains[C].entries, chain, "the chain is as it was");
    assert_eq!(r.entries_taken, 0, "{r:?}");
    assert!(a.chains[C].verdict(C, &a.id).asks());
    assert!(r.changed(), "{r:?}");
}

#[test]
fn an_entry_that_loses_a_fork_is_a_result_of_the_round_not_a_reason_to_distrust_the_peer() {
    let (mut a, mut b, c) = three("kanban");
    ops::change(&mut a.ctx(), C, Change::SetPolicy { policy: Policy::Approve }).unwrap();
    let gone = ended(&[(&a, 0), (&b, 0)]);
    let remove = ops::change(&mut b.ctx(), C, Change::Remove { id: c.id.clone(), ended: gone }).unwrap();
    // The peer's answer holds an entry beside this machine's head that loses to it.
    let mut peer = Answering { inner: link(&a, &mut b), entries: vec![remove.clone()], pulled: None };
    let r = sync_collection(&mut Mine(&mut a), &mut peer, C, &NewestWins);
    // The removal that lost is still to be signed again, so the round stops after the member list.
    assert_eq!(r.ended, Ended::Paused, "{:?}", r.ended);
    assert_eq!(a.chains[C].forks(), &[remove], "the fork is kept, unsettled");
    assert_eq!(chain_store::load_all(&a.conn).unwrap(), a.chains, "and stored");
}

#[test]
fn entries_taken_before_one_that_does_not_verify_are_stored() {
    let (mut a, mut b, _) = three("kanban");
    let good = ops::change(&mut b.ctx(), C, Change::SetPolicy { policy: Policy::Approve }).unwrap();
    let mut bad = good.clone();
    bad.n = 5;
    let mut peer = Answering { inner: link(&a, &mut b), entries: vec![good, bad], pulled: None };
    let r = sync_collection(&mut Mine(&mut a), &mut peer, C, &NewestWins);
    assert!(matches!(r.ended, Ended::Distrusted(_)), "{:?}", r.ended);
    assert_eq!(a.chains[C].entries.len(), 4, "the entry before it was taken");
    assert_eq!(chain_store::load_all(&a.conn).unwrap(), a.chains, "and stored, with its epoch");
    assert_eq!(r.entries_taken, 1);
}

#[test]
fn machines_that_appended_different_entries_at_the_same_position_settle_on_one_chain() {
    let (mut a, mut b, c) = three("kanban");
    ops::change(&mut a.ctx(), C, Change::SetPolicy { policy: Policy::Approve }).unwrap();
    let gone = ended(&[(&a, 0), (&b, 0)]);
    ops::change(&mut b.ctx(), C, Change::Remove { id: c.id.clone(), ended: gone }).unwrap();
    assert_eq!(a.chains[C].entries.len(), b.chains[C].entries.len());
    assert_ne!(a.chains[C].entries, b.chains[C].entries, "each holds its own entry at the fourth place");
    // The chains are as long as each other, so what separates them is the head: it is what the round compares.
    let r = round(&mut b, &mut a);
    assert_eq!(r.ended, Ended::Synced, "{:?}", r.ended);
    assert_eq!(a.chains[C].entries, b.chains[C].entries, "one of the two entries won on both machines");
    assert_eq!(chain_store::load_all(&b.conn).unwrap(), b.chains);
    let again = round(&mut b, &mut a);
    assert!(!again.changed(), "{again:?}");
}

#[test]
fn a_machine_whose_chain_is_shorter_settles_a_fork_with_the_longer_chain_that_won_it() {
    let (mut a, mut b, c) = three("kanban");
    ops::change(&mut a.ctx(), C, Change::SetPolicy { policy: Policy::Approve }).unwrap();
    let gone = ended(&[(&a, 0), (&b, 0)]);
    let remove = ops::change(&mut b.ctx(), C, Change::Remove { id: c.id.clone(), ended: gone }).unwrap();
    // Which of the two entries at the fourth place wins is the same everywhere: the machine that wrote it goes on from
    // there, and the other is left holding a chain one entry shorter than the winner's.
    let mut probe = a.chains[C].clone();
    let b_wins = matches!(probe.take(C, "", remove), Ok(super::members::Taken::Replaced(_)));
    let (mut winner, mut loser, next) = if b_wins { (b, a, Policy::Approve) } else { (a, b, Policy::AutoProven) };
    ops::change(&mut winner.ctx(), C, Change::SetPolicy { policy: next }).unwrap();
    assert_eq!(winner.chains[C].entries.len(), loser.chains[C].entries.len() + 1);
    let r = round(&mut loser, &mut winner);
    assert_eq!(r.ended, Ended::Synced, "{:?}", r.ended);
    assert_eq!(winner.chains[C].entries, loser.chains[C].entries);
    assert_eq!(chain_store::load_all(&loser.conn).unwrap(), loser.chains);
}

#[test]
fn a_peer_that_cannot_be_asked_for_membership_is_not_reported_as_one_that_does_not_list_this_machine() {
    let (mut a, _, _) = three("kanban");
    let mut stranger = node(9);
    stranger.found(C, "kanban", Policy::Approve);
    // The peer leaves the stranger out of its hello and then goes silent: the round says what happened.
    struct Silent<'a>(Link<'a>);
    impl PeerCalls for Silent<'_> {
        fn hello(&mut self, c: &[String]) -> Result<Vec<Held>, CallError> {
            self.0.hello(c)
        }
        fn members(&mut self, _: &MembersReq) -> Result<MembersAns, CallError> {
            Err(CallError::Unreachable("gone quiet".into()))
        }
        fn keys(&mut self, r: &KeysReq) -> Result<KeysAns, CallError> {
            self.0.keys(r)
        }
        fn pull(&mut self, r: &PullReq) -> Result<PullAns, CallError> {
            self.0.pull(r)
        }
        fn push(&mut self, r: &PushReq) -> Result<PushAns, CallError> {
            self.0.push(r)
        }
    }
    let mut peer = Silent(link(&stranger, &mut a));
    let r = sync_collection(&mut Mine(&mut stranger), &mut peer, C, &NewestWins);
    assert_eq!(r.ended, Ended::Unreachable("gone quiet".into()));
}

#[test]
fn a_record_for_another_collection_in_a_pull_is_refused_even_when_this_machine_holds_that_collection() {
    let (mut a, mut b, _) = three("kanban");
    // Both machines hold a second collection; b is in the first (the one being synced) and writes into the second.
    a.found("board.other", "kanban", Policy::Approve);
    b.found("board.other", "kanban", Policy::Approve);
    let rec = b.write("board.other", "task.9", "y");
    let mut peer = Answering { inner: link(&a, &mut b), entries: vec![], pulled: Some(vec![rec]) };
    let r = sync_collection(&mut Mine(&mut a), &mut peer, C, &NewestWins);
    assert!(log::current(&a.conn, "board.other", "task.9").unwrap().is_none(), "not applied to a collection the peer was not asked about");
    assert!(r.refused.iter().any(|x| x == "unknown_collection"), "{:?}", r.refused);
}

#[test]
fn a_write_cut_off_by_a_removal_is_written_again_in_the_round_that_learns_of_the_removal() {
    let (mut a, mut b, c) = three("kanban");
    a.write(C, "card", "first");
    round(&mut b, &mut a);
    // A writes again before it hears of the removal; B removes C having seen only A's first write.
    a.write(C, "card", "second");
    let gone = ended(&[(&a, 1), (&b, 0)]);
    ops::change(&mut b.ctx(), C, Change::Remove { id: c.id.clone(), ended: gone }).unwrap();
    let r = round(&mut a, &mut b);
    assert_eq!(r.ended, Ended::Synced);
    assert_eq!(r.reissued, 1, "{r:?}");
    let held = log::current(&b.conn, C, "card").unwrap().unwrap();
    let plain = super::seal::open(&b.ring, &held.header, &held.body).unwrap();
    assert_eq!(&plain[..], b"second", "the others now hold the write the removal cut off");
    assert_eq!(a.vector(C), b.vector(C));
    let again = round(&mut a, &mut b);
    assert_eq!(again.reissued, 0, "nothing is written twice");
}

#[test]
fn a_write_held_as_void_under_a_removal_the_chain_no_longer_has_is_applied_in_the_next_round() {
    let (mut a, mut b, _) = three("kanban");
    a.write(C, "card", "first");
    round(&mut b, &mut a);
    let second = a.write(C, "card", "second");
    // B was told of a removal (that has since lost its fork) saying A had written one record at the first epoch: A's
    // second write reaches B as void, and B's vector then counts it as held.
    let ended = log::Vector::from([(a.id.clone(), 1)]);
    log::reset_epochs(&b.conn, C, 1, &[(0, &ended)]).unwrap();
    let pins = b.chains[C].state(C).unwrap().pins();
    let outcome = log::apply_remote(&b.conn, &second, &pins, &mut b.clock, b.now, &NewestWins).unwrap();
    assert_eq!(outcome, log::Outcome::Void);
    // B's chain has no removal: the round puts the epoch where the chain says, and the write counts.
    let r = round(&mut b, &mut a);
    assert_eq!(r.ended, Ended::Synced, "{:?}", r.ended);
    let held = log::current(&b.conn, C, "card").unwrap().unwrap();
    let plain = super::seal::open(&b.ring, &held.header, &held.body).unwrap();
    assert_eq!(&plain[..], b"second", "the write is the record's state, though the peer never sends it again");
    assert!(!round(&mut b, &mut a).changed(), "nothing is left to settle");
}

#[test]
fn a_write_cut_off_by_a_removal_is_not_written_again_over_a_later_write_of_another_machine() {
    let (mut a, mut b, c) = three("kanban");
    a.write(C, "card", "first");
    round(&mut b, &mut a);
    a.write(C, "card", "second");
    let gone = ended(&[(&a, 1), (&b, 0)]);
    ops::change(&mut b.ctx(), C, Change::Remove { id: c.id.clone(), ended: gone }).unwrap();
    // B then writes the same record at the new epoch, after A's cut-off write. A's clock is ahead of B's, so a write
    // A signs again before it has seen B's would take a newer version than B's and win with the older content.
    b.write(C, "card", "third");
    b.write(C, "card", "third, again");
    a.now += 60_000;
    let r = round(&mut a, &mut b);
    assert_eq!(r.ended, Ended::Synced, "{:?}", r.ended);
    for node in [&a, &b] {
        let held = log::current(&node.conn, C, "card").unwrap().unwrap();
        let plain = super::seal::open(&node.ring, &held.header, &held.body).unwrap();
        assert_eq!(&plain[..], b"third, again", "the later write stands on both machines");
    }
    assert_eq!(r.reissued, 0, "{r:?}");
}


#[test]
fn machines_that_went_on_from_different_entries_settle_on_one_chain_in_one_round() {
    // `a` appended two entries and `b` one at the same place as `a`'s first: the chains differ two places back from
    // `a`'s head, and `b`'s head is not `a`'s.
    let (mut a, mut b, _) = three("kanban");
    ops::change(&mut a.ctx(), C, Change::SetPolicy { policy: Policy::Approve }).unwrap();
    ops::change(&mut a.ctx(), C, Change::SetPolicy { policy: Policy::AutoProven }).unwrap();
    ops::change(&mut b.ctx(), C, Change::SetPolicy { policy: Policy::AutoProven }).unwrap();
    assert_eq!((a.chains[C].entries.len(), b.chains[C].entries.len()), (5, 4));
    assert_ne!(a.chains[C].entries[3], b.chains[C].entries[3]);
    // Whichever way the hash falls, both end on the one chain, and the round does not distrust the other.
    let r = round(&mut a, &mut b);
    assert_eq!(r.ended, Ended::Synced, "{:?}", r.ended);
    let r = round(&mut b, &mut a);
    assert_eq!(r.ended, Ended::Synced, "{:?}", r.ended);
    assert_eq!(a.chains[C].entries, b.chains[C].entries, "one chain on both");
    assert_eq!(chain_store::load_all(&a.conn).unwrap(), a.chains, "stored");
    assert_eq!(chain_store::load_all(&b.conn).unwrap(), b.chains, "stored");
    let again = round(&mut b, &mut a);
    assert!(!again.changed(), "{again:?}");
}

/// `a`'s chain grown to `len` entries by policy changes `a` signs, built whole (each one is checked once).
fn grow(a: &mut Node, len: usize) {
    let mut entries = a.chains[C].entries.clone();
    while entries.len() < len {
        let policy = if entries.len() % 2 == 0 { Policy::Approve } else { Policy::AutoProven };
        let prev = entries.last().map(Entry::hash);
        entries.push(Entry::sign(&a.private, C, entries.len() as u64 + 1, prev, Change::SetPolicy { policy }, &a.id).unwrap());
    }
    let chain = super::members::Chain::from_entries(C, entries).unwrap();
    chain_store::save(&a.conn, C, &chain).unwrap();
    a.chains.insert(C.to_string(), chain);
}

#[test]
fn a_chain_over_the_cap_comes_over_in_batches_both_ways() {
    let over = ops::MAX_ENTRIES + 20;
    // The short chain asks the long one, and the long one asks the short one.
    for long_asks in [false, true] {
        let (mut a, mut b, _) = three("kanban");
        grow(&mut a, over);
        let r = if long_asks { round(&mut a, &mut b) } else { round(&mut b, &mut a) };
        assert_eq!(r.ended, Ended::Synced, "{:?}", r.ended);
        for _ in 0..3 {
            if a.chains[C].entries == b.chains[C].entries {
                break;
            }
            let r = if long_asks { round(&mut a, &mut b) } else { round(&mut b, &mut a) };
            assert_eq!(r.ended, Ended::Synced, "{:?}", r.ended);
        }
        assert_eq!(a.chains[C].entries.len(), over, "long_asks {long_asks}");
        assert_eq!(a.chains[C].entries, b.chains[C].entries, "long_asks {long_asks}");
    }
}

#[test]
fn a_peer_that_says_it_is_locked_is_asked_again_later_and_is_not_read_as_having_removed_this_machine() {
    use super::round::{stop, CallError};
    assert_eq!(stop(CallError::Refused("locked".into())), Ended::PeerIdle);
    assert_eq!(stop(CallError::Refused("not_member".into())), Ended::NotAMemberThere);
    for code in ["unknown_sender", "unverified_sender", "needs_certificate", "install_not_trusted"] {
        assert_eq!(stop(CallError::Refused(code.into())), Ended::PeerIdle, "{code}: the peer has not let this machine's agent in yet");
    }
    assert!(matches!(stop(CallError::Refused("bad_signature".into())), Ended::Distrusted(_)));
}

#[test]
fn a_machine_restored_from_a_backup_takes_back_its_own_records_before_it_writes_and_never_reuses_a_sequence() {
    let (mut a, mut b, _) = three("kanban");
    b.write(C, "task.1", "one");
    b.write(C, "task.2", "two");
    assert_eq!(round(&mut b, &mut a).ended, Ended::Synced);
    b.conn.execute("DELETE FROM db_sync_log WHERE collection = ?1 AND origin = ?2", rusqlite::params![C, b.id]).unwrap();
    b.conn.execute("DELETE FROM db_sync_state WHERE collection = ?1 AND origin = ?2", rusqlite::params![C, b.id]).unwrap();
    let r = round(&mut b, &mut a);
    assert!(r.rewound && r.ended == Ended::Synced);
    assert_eq!(r.taken_back, 2, "the round says how many of its own records it took back");
    assert_eq!(b.vector(C).get(&b.id), a.vector(C).get(&b.id), "its own records are taken back");
    assert!(!log::is_held(&b.conn, C).unwrap(), "and its writes are let go once none is left to take");
    let next = b.write(C, "task.3", "three");
    assert_eq!(next.header.seq, 3, "the next write follows what the peers hold");
    let r = round(&mut b, &mut a);
    assert!(matches!(r.ended, Ended::Synced) && r.pushed == 1 && r.refused.is_empty(), "pushed {} refused {:?}", r.pushed, r.refused);
}

// The floor: what a log lets go of once every member holds it, and what a machine without it is told.

/// A peer whose answers to a pull state the given floors in place of the real ones (a peer that does not know the field states none).
struct Saying<'a> {
    inner: Link<'a>,
    floors: log::Vector,
    proof: Option<FloorProof>,
}

impl PeerCalls for Saying<'_> {
    fn hello(&mut self, collections: &[String]) -> Result<Vec<Held>, CallError> {
        self.inner.hello(collections)
    }
    fn members(&mut self, req: &MembersReq) -> Result<MembersAns, CallError> {
        self.inner.members(req)
    }
    fn keys(&mut self, req: &KeysReq) -> Result<KeysAns, CallError> {
        self.inner.keys(req)
    }
    fn pull(&mut self, req: &PullReq) -> Result<PullAns, CallError> {
        let mut ans = self.inner.pull(req)?;
        ans.floors = self.floors.clone();
        ans.floor_proof = self.proof.clone();
        Ok(ans)
    }
    fn push(&mut self, req: &PushReq) -> Result<PushAns, CallError> {
        self.inner.push(req)
    }
}

fn round_hearing(asker: &mut Node, host: &mut Node, floors: log::Vector, proof: Option<FloorProof>) -> Round {
    let mut l = Saying { inner: link(asker, host), floors, proof };
    sync_collection(&mut Mine(asker), &mut l, C, &NewestWins)
}

fn rows(n: &Node) -> usize {
    n.conn.query_row("SELECT COUNT(*) FROM db_sync_log WHERE collection = ?1", [C], |r| r.get::<_, i64>(0)).unwrap() as usize
}

fn has_row(n: &Node, origin: &str, seq: u64) -> bool {
    log::get(&n.conn, C, origin, seq).unwrap().is_some()
}

fn delete_record(n: &mut Node, record: &str) {
    let mut signer = log::Signer { machine: &n.id, private: &n.private, clock: &mut n.clock };
    log::append_local(&n.conn, &mut signer, C, record, Vec::new(), true, NOW).unwrap();
}

/// Everyone hears everyone, twice (what a machine asks with is what it says it holds), then `a` runs a round, which is when it sweeps.
fn let_go(a: &mut Node, b: &mut Node, c: &mut Node) {
    for _ in 0..2 {
        assert_eq!(round(b, a).ended, Ended::Synced);
        assert_eq!(round(c, a).ended, Ended::Synced);
    }
    assert_eq!(round(a, b).ended, Ended::Synced);
}

/// Three members of a collection where `a` wrote a record twice and let go of the first version.
fn compacted() -> (Node, Node, Node) {
    let (mut a, mut b, mut c) = three("kanban");
    a.write(C, "task.1", "old");
    a.write(C, "task.1", "new");
    let_go(&mut a, &mut b, &mut c);
    (a, b, c)
}

#[test]
fn a_superseded_record_is_let_go_of_once_every_member_holds_it_and_the_machine_still_counts_it_as_held() {
    let (mut a, mut b, mut c) = three("kanban");
    a.write(C, "task.1", "old");
    a.write(C, "task.1", "new");
    // Only b has said it holds both: c has said nothing yet, so nothing goes.
    for _ in 0..2 {
        assert_eq!(round(&mut b, &mut a).ended, Ended::Synced);
    }
    assert_eq!(round(&mut a, &mut b).ended, Ended::Synced);
    assert!(has_row(&a, &a.id, 1) && has_row(&a, &a.id, 2), "a member that has said nothing holds everything back");
    for _ in 0..2 {
        assert_eq!(round(&mut c, &mut a).ended, Ended::Synced);
    }
    assert_eq!(round(&mut a, &mut b).ended, Ended::Synced);
    assert!(!has_row(&a, &a.id, 1), "the old version is gone once every member holds it");
    assert!(has_row(&a, &a.id, 2), "the current one stays");
    assert_eq!(a.vector(C).get(&a.id), Some(&2), "what was let go of still counts as held");
    assert_eq!(super::floor::floor(&a.conn, C, &a.id).unwrap(), 1);
    assert_eq!(super::floor::floor(&b.conn, C, &a.id).unwrap(), 0, "another machine lets go of its own copy only once it has heard from every member");
    // The next write follows on, and the others take it.
    a.write(C, "task.1", "newer");
    assert_eq!(a.vector(C).get(&a.id), Some(&3));
    assert_eq!(round(&mut b, &mut a).pulled, 1);
    assert_eq!(round(&mut c, &mut a).pulled, 1);
}

#[test]
fn a_machine_that_joins_later_gets_exactly_the_current_records_and_later_changes_apply() {
    let (mut a, _b, _c) = compacted();
    a.write(C, "task.2", "other");
    let mut d = node(4);
    super::ops_tests::join(&mut a, &mut d, C, "kanban");
    let r = round(&mut d, &mut a);
    assert_eq!(r.ended, Ended::Synced);
    assert!(r.refused.is_empty(), "{:?}", r.refused);
    assert_eq!(rows(&d), 2, "the two current records, and not the one that was let go of");
    assert_eq!(d.vector(C), a.vector(C), "it holds as much as the others say they do");
    assert_eq!(super::floor::floor(&d.conn, C, &a.id).unwrap(), 1);
    a.write(C, "task.1", "newer");
    let r = round(&mut d, &mut a);
    assert_eq!((r.pulled, r.refused.len()), (1, 0));
    assert_eq!(log::current(&d.conn, C, "task.1").unwrap().unwrap().header.seq, 4);
}

#[test]
fn a_floor_that_claims_more_than_the_records_reach_is_refused_and_recorded_and_the_vector_does_not_rise() {
    let (mut a, _b, _c) = compacted();
    let mut d = node(4);
    super::ops_tests::join(&mut a, &mut d, C, "kanban");
    let lie = log::Vector::from([(a.id.clone(), 50u64)]);
    let r = round_hearing(&mut d, &mut a, lie, None);
    assert!(r.refused.iter().any(|n| n == "floor"), "{:?}", r.refused);
    assert!(r.refused.iter().any(|n| n == "gap"), "the record after the hole is not taken on a claim that fails: {:?}", r.refused);
    assert_eq!(d.vector(C).get(&a.id).copied().unwrap_or(0), 0, "the vector does not rise above what is held");
    assert_eq!(super::floor::floor(&d.conn, C, &a.id).unwrap(), 0);
    assert_eq!(log::forks(&d.conn, C).unwrap().len(), 1, "recorded once");
    // The same claim again is not recorded twice, and the honest answer after it is taken.
    let liar = log::Vector::from([(a.id.clone(), 50u64)]);
    round_hearing(&mut d, &mut a, liar, None);
    assert_eq!(log::forks(&d.conn, C).unwrap().len(), 1);
    let r = round(&mut d, &mut a);
    assert!(r.refused.is_empty(), "{:?}", r.refused);
    assert_eq!(d.vector(C), a.vector(C));
}

#[test]
fn a_peer_that_does_not_state_floors_still_syncs_once_it_holds_what_was_let_go_of() {
    let (mut a, mut b, _c) = compacted();
    // b is a member that held everything; it ignores the field, as a version that does not know it does.
    a.write(C, "task.1", "newer");
    let r = round_hearing(&mut b, &mut a, log::Vector::new(), None);
    assert_eq!(r.ended, Ended::Synced);
    assert!(r.refused.is_empty(), "{:?}", r.refused);
    assert_eq!(b.vector(C), a.vector(C));
    let empty = PullAns { records: vec![], more: false, epoch: 0, n: 1, floors: Default::default(), floor_proof: None, asking: false };
    assert!(!serde_json::to_string(&empty).unwrap().contains("floors"), "an answer with no floors is the answer an older version sends");
    let older = r#"{"records":[],"more":false,"epoch":0,"n":1}"#;
    assert!(serde_json::from_str::<PullAns>(older).unwrap().floors.is_empty());
}

#[test]
fn a_member_that_was_removed_no_longer_holds_anything_back() {
    let (mut a, mut b, _c) = three("kanban");
    a.write(C, "task.1", "old");
    a.write(C, "task.1", "new");
    for _ in 0..2 {
        round(&mut b, &mut a);
    }
    // c has said nothing, so nothing goes while it is a member; with only b named as a member, it does.
    assert_eq!(super::floor::compact(&a.conn, C, &[b.id.clone(), "c-gone".to_string()], NOW).unwrap(), 0);
    super::floor::record_ack(&a.conn, C, "c-gone", &log::Vector::new(), NOW).unwrap();
    assert_eq!(super::floor::compact(&a.conn, C, &[b.id.clone()], NOW).unwrap(), 1);
    let left: i64 = a.conn.query_row("SELECT COUNT(*) FROM db_sync_peer_ack WHERE collection = ?1 AND machine = 'c-gone'", [C], |r| r.get(0)).unwrap();
    assert_eq!(left, 0, "the word of a machine that is not a member is dropped");
}

#[test]
fn a_deleted_record_is_let_go_of_after_the_horizon_and_not_before() {
    let (mut a, mut b, mut c) = three("kanban");
    a.write(C, "task.1", "x");
    delete_record(&mut a, "task.1");
    let_go(&mut a, &mut b, &mut c);
    assert!(has_row(&a, &a.id, 2), "a tombstone younger than the horizon stays");
    a.now = NOW + (log::horizon_days("kanban") + 1) * 86_400_000;
    assert_eq!(round(&mut a, &mut b).ended, Ended::Synced);
    assert!(!has_row(&a, &a.id, 2) && !has_row(&a, &a.id, 1));
    assert!(log::current(&a.conn, C, "task.1").unwrap().is_none());
    assert_eq!(a.vector(C).get(&a.id), Some(&2));
}

/// `b` wrote a record twice, `a` wrote it over, and `a` let go of both of `b`'s versions; then `b` came back from a backup that held none
/// of its own records. Its peers hold two of them (as a number) and none as a row.
fn restored() -> (Node, Node, Node) {
    let (mut a, mut b, mut c) = three("kanban");
    b.write(C, "task.1", "one");
    b.write(C, "task.1", "two");
    assert_eq!(round(&mut a, &mut b).ended, Ended::Synced);
    a.write(C, "task.1", "three");
    let_go(&mut a, &mut b, &mut c);
    assert!(!has_row(&a, &b.id, 1) && !has_row(&a, &b.id, 2));
    assert_eq!(a.vector(C).get(&b.id), Some(&2));
    b.conn.execute("DELETE FROM db_sync_log WHERE collection = ?1 AND origin = ?2", rusqlite::params![C, b.id]).unwrap();
    b.conn.execute("DELETE FROM db_sync_floor WHERE collection = ?1", [C]).unwrap();
    (a, b, c)
}

#[test]
fn a_machine_restored_from_a_backup_goes_on_from_what_the_others_held_of_it_even_when_they_let_go_of_all_of_it() {
    let (mut a, mut b, _c) = restored();
    let r = round(&mut b, &mut a);
    assert!(r.rewound && r.ended == Ended::Synced && r.refused.is_empty(), "{r:?}");
    assert!(!log::is_held(&b.conn, C).unwrap(), "its writes are let go once it holds as many as the others do");
    assert_eq!(b.vector(C).get(&b.id), Some(&2));
    assert_eq!(b.write(C, "task.2", "after").header.seq, 3, "the next write does not reuse a sequence the others held");
    let r = round(&mut b, &mut a);
    assert!(r.refused.is_empty() && r.pushed == 1, "{r:?}");
}

#[test]
fn a_floor_for_a_machines_own_records_without_the_signed_header_of_one_is_refused_and_does_not_move_its_sequence() {
    let (mut a, mut b, _c) = restored();
    let own = log::Vector::from([(b.id.clone(), 4_000_000_000u64)]);
    let r = round_hearing(&mut b, &mut a, own, None);
    assert!(r.refused.iter().any(|n| n == "floor"), "{:?}", r.refused);
    assert!(log::is_held(&b.conn, C).unwrap(), "it still holds its writes: nothing proved what the others held");
    assert_eq!(b.vector(C).get(&b.id).copied().unwrap_or(0), 0);
    assert_eq!(log::forks(&b.conn, C).unwrap().len(), 1);
}

#[test]
fn a_header_of_a_machines_own_records_signed_by_another_key_is_refused() {
    let (mut a, mut b, _c) = restored();
    let bid = b.id.clone();
    let header = |seq: u64| Header {
        collection: C.to_string(),
        record: "task.9".to_string(),
        version: Version { wall_ms: NOW, counter: 0, machine: bid.clone() },
        base: None,
        origin: bid.clone(),
        seq,
        epoch: 0,
        tombstone: false,
        size: 0,
    };
    // Signed by a, naming b as the origin; and signed by b, but for another collection.
    let by_a = FloorProof::of(&Record::sign(&a.private, header(50), Vec::new()).unwrap());
    let r = round_hearing(&mut b, &mut a, log::Vector::new(), Some(by_a));
    assert!(r.refused.iter().any(|n| n == "floor"), "{:?}", r.refused);
    let mut elsewhere = header(60);
    elsewhere.collection = "board.other".to_string();
    let by_b = FloorProof::of(&Record::sign(&b.private, elsewhere, Vec::new()).unwrap());
    let r = round_hearing(&mut b, &mut a, log::Vector::new(), Some(by_b));
    assert!(r.refused.iter().any(|n| n == "floor"), "{:?}", r.refused);
    assert!(log::is_held(&b.conn, C).unwrap());
    assert_eq!(b.vector(C).get(&b.id).copied().unwrap_or(0), 0);
    assert_eq!(log::forks(&b.conn, C).unwrap().len(), 2);
    assert!(log::fork_counts(&b.conn, C).unwrap().is_empty(), "a refused floor is not a record");
}

#[test]
fn a_floor_near_the_top_of_the_number_range_is_refused_whoever_signed_it() {
    let (mut a, _b, _c) = compacted();
    let mut d = node(4);
    super::ops_tests::join(&mut a, &mut d, C, "kanban");
    let high = log::Vector::from([(a.id.clone(), u64::MAX - 5)]);
    let r = round_hearing(&mut d, &mut a, high, None);
    assert!(r.refused.iter().any(|n| n == "floor"), "{:?}", r.refused);
    assert_eq!(super::floor::floor(&d.conn, C, &a.id).unwrap(), 0);
}

const DAY: i64 = 24 * 60 * 60 * 1000;

/// A change `node` makes while its clock reads `at`.
fn write_at(node: &mut Node, record: &str, body: &str, at: i64) {
    let mut signer = log::Signer { machine: &node.id, private: &node.private, clock: &mut node.clock };
    log::append_local_with(&node.conn, &mut signer, C, record, false, at, super::seal::sealer(&node.ring, body.as_bytes())).unwrap();
}

fn dated(node: &Node, record: &str) -> i64 {
    log::current(&node.conn, C, record).unwrap().expect("the record is here").header.version.wall_ms
}

#[test]
fn a_change_dated_ahead_is_said_and_goes_through_once_the_clock_is_right() {
    let (mut a, mut b, _) = three("kanban");
    // b's clock is a day ahead when it writes and syncs: a refuses, and the round says so.
    b.now = NOW + DAY;
    write_at(&mut b, "task.1", "early", NOW + DAY);
    let r = round(&mut b, &mut a);
    assert_eq!(r.ended, Ended::Synced);
    assert!(r.refused.iter().any(|k| k == "skew"), "{r:?}");
    assert_eq!(r.skewed, vec![b.id.clone()], "whose changes were dated ahead");
    assert!(log::current(&a.conn, C, "task.1").unwrap().is_none());
    // The clock is put right, and one more change is made.
    b.now = NOW;
    write_at(&mut b, "task.2", "right", NOW);
    let r = round(&mut b, &mut a);
    assert!(r.refused.is_empty(), "{r:?}");
    for record in ["task.1", "task.2"] {
        assert!(dated(&a, record) <= NOW + MAX_SKEW_MS, "{record} is taken with a date from the right clock");
    }
    assert_eq!(a.vector(C), b.vector(C));
    // And what follows is ordinary: nothing is dated ahead any more, on either side.
    write_at(&mut b, "task.1", "later", NOW + 1);
    write_at(&mut a, "task.3", "from a", NOW + 1);
    let r = round(&mut b, &mut a);
    assert!(r.refused.is_empty(), "{r:?}");
    assert_eq!((r.pulled, r.pushed), (1, 1));
    assert!(dated(&a, "task.1") <= NOW + MAX_SKEW_MS && dated(&a, "task.3") <= NOW + MAX_SKEW_MS);
}

#[test]
fn a_peer_with_a_slow_clock_has_nothing_rewritten_or_set_aside_and_takes_it_all_once_put_right() {
    let (mut a, mut b, _) = three("kanban");
    a.now = NOW - DAY;
    write_at(&mut b, "task.1", "one", NOW);
    write_at(&mut b, "task.2", "two", NOW + 1);
    let before = b.vector(C);
    let r = round(&mut b, &mut a);
    assert!(r.refused.iter().any(|k| k == "skew"), "{r:?}");
    assert_eq!(b.vector(C), before, "b's clock says its records are not ahead, so none is written again");
    assert!(log::current(&a.conn, C, "task.1").unwrap().is_none());
    a.now = NOW;
    let r = round(&mut b, &mut a);
    assert!(r.refused.is_empty(), "{r:?}");
    assert_eq!(dated(&a, "task.1"), NOW);
    assert_eq!(a.vector(C), b.vector(C));
}

#[test]
fn a_stuck_backlog_longer_than_one_batch_still_goes_through() {
    let (mut a, mut b, _) = three("kanban");
    b.now = NOW + DAY;
    for i in 0..(ops::MAX_BATCH_RECORDS + 20) {
        write_at(&mut b, &format!("task.{i}"), "x", NOW + DAY);
    }
    b.now = NOW;
    let r = round(&mut b, &mut a);
    assert!(r.refused.is_empty(), "{r:?}");
    assert_eq!(a.vector(C), b.vector(C));
    assert!(dated(&a, "task.0") <= NOW + MAX_SKEW_MS);
}

/// What `node` holds as `record`: which of its origin's records, and the date on it.
fn holds(node: &Node, record: &str) -> (String, u64, i64) {
    let h = log::current(&node.conn, C, record).unwrap().expect("the record is here").header;
    (h.origin, h.seq, h.version.wall_ms)
}

#[test]
fn a_machine_that_syncs_after_the_wrong_date_has_passed_ends_where_the_others_did() {
    for a_first in [true, false] {
        let (mut a, mut b, mut c) = three("kanban");
        b.now = NOW + DAY;
        write_at(&mut b, "task.1", "early", NOW + DAY);
        assert!(round(&mut b, &mut a).refused.iter().any(|k| k == "skew"));
        b.now = NOW;
        write_at(&mut b, "task.2", "right", NOW);
        round(&mut b, &mut a);
        // c was off, and syncs once the wrong date is no longer ahead of anyone's clock.
        (a.now, b.now, c.now) = (NOW + 2 * DAY, NOW + 2 * DAY, NOW + 2 * DAY);
        if a_first {
            round(&mut c, &mut a);
            round(&mut c, &mut b);
        } else {
            round(&mut c, &mut b);
            round(&mut c, &mut a);
        }
        for record in ["task.1", "task.2"] {
            assert_eq!(holds(&b, record), holds(&a, record), "{record}, a first: {a_first}");
            assert_eq!(holds(&c, record), holds(&a, record), "{record}, a first: {a_first}");
        }
        // An edit dated before the wrong date wins there too.
        write_at(&mut a, "task.1", "after", NOW + 10);
        round(&mut c, &mut a);
        assert_eq!(holds(&c, "task.1"), holds(&a, "task.1"), "a first: {a_first}");
    }
}

#[test]
fn a_machine_that_had_taken_the_wrong_date_gives_it_up_for_what_its_origin_signed_after() {
    let (mut a, mut b, mut c) = three("kanban");
    // c's clock is ahead too, so it takes the change dated ahead at once.
    (b.now, c.now) = (NOW + DAY, NOW + DAY);
    write_at(&mut b, "task.1", "early", NOW + DAY);
    round(&mut c, &mut b);
    assert_eq!(dated(&c, "task.1"), NOW + DAY);
    (b.now, c.now) = (NOW, NOW);
    write_at(&mut b, "task.2", "right", NOW);
    round(&mut b, &mut a);
    round(&mut c, &mut a);
    for record in ["task.1", "task.2"] {
        assert_eq!(holds(&c, record), holds(&a, record), "{record}");
    }
    // Nor is c's own clock left at the wrong date.
    write_at(&mut c, "task.3", "from c", NOW + 1);
    assert!(dated(&c, "task.3") <= NOW + MAX_SKEW_MS);
}

#[test]
fn a_change_dated_ahead_that_a_peer_already_took_is_written_again_with_the_rest() {
    let (mut a, mut b, _) = three("kanban");
    // Both clocks are a day ahead, so a takes b's change.
    (a.now, b.now) = (NOW + DAY, NOW + DAY);
    write_at(&mut b, "task.1", "early", NOW + DAY);
    round(&mut b, &mut a);
    (a.now, b.now) = (NOW, NOW);
    // b's next change is still dated ahead, since its clock never goes back by itself.
    write_at(&mut b, "task.2", "also early", NOW);
    round(&mut b, &mut a);
    for record in ["task.1", "task.2"] {
        assert!(dated(&a, record) <= NOW + MAX_SKEW_MS, "{record}");
        assert_eq!(holds(&a, record), holds(&b, record), "{record}");
    }
    write_at(&mut a, "task.1", "a's own", NOW + 1);
    round(&mut b, &mut a);
    assert_eq!(holds(&b, "task.1"), holds(&a, "task.1"));
    assert_eq!(holds(&b, "task.1").0, a.id);
}

#[test]
fn a_record_dated_a_little_ahead_is_written_again_with_the_ones_dated_far_ahead() {
    let (mut a, mut b, mut c) = three("kanban");
    write_at(&mut b, "task.2", "a little", NOW + 2 * 60 * 1000);
    round(&mut b, &mut a);
    assert_eq!(dated(&a, "task.2"), NOW + 2 * 60 * 1000, "within what a receiver takes");
    b.now = NOW + DAY;
    write_at(&mut b, "task.1", "early", NOW + DAY);
    round(&mut b, &mut a);
    b.now = NOW;
    round(&mut b, &mut a);
    (a.now, b.now, c.now) = (NOW + 2 * DAY, NOW + 2 * DAY, NOW + 2 * DAY);
    round(&mut c, &mut a);
    round(&mut c, &mut b);
    for record in ["task.1", "task.2"] {
        assert_eq!(dated(&a, record), NOW, "{record}");
        assert_eq!(holds(&b, record), holds(&a, record), "{record}");
        assert_eq!(holds(&c, record), holds(&a, record), "{record}");
    }
}

#[test]
fn only_so_many_records_dated_ahead_are_kept_aside() {
    let (mut a, mut b, _) = three("kanban");
    b.now = NOW + DAY;
    for i in 0..=aside::MAX_ASIDE_RECORDS {
        write_at(&mut b, &format!("task.{i}"), "x", NOW + DAY);
    }
    b.now = NOW;
    let r = round(&mut b, &mut a);
    assert!(r.refused.iter().any(|k| k == "capped"), "{r:?}");
    let kept: i64 = a.conn.query_row("SELECT COUNT(*) FROM db_sync_aside", [], |row| row.get(0)).unwrap();
    assert_eq!(kept, aside::MAX_ASIDE_RECORDS);
}

#[test]
fn a_peer_whose_longer_list_does_not_join_is_asked_once() {
    let (mut a, mut b, c) = three("kanban");
    ops::change(&mut a.ctx(), C, Change::SetPolicy { policy: Policy::Approve }).unwrap();
    let gone = ended(&[(&a, 0), (&b, 0)]);
    let remove = ops::change(&mut b.ctx(), C, Change::Remove { id: c.id.clone(), ended: gone }).unwrap();
    // It says its list is longer and sends an entry that loses to this machine's own, however often it is asked.
    struct Longer<'a> {
        inner: Link<'a>,
        entry: Entry,
        asks: usize,
    }
    impl PeerCalls for Longer<'_> {
        fn hello(&mut self, c: &[String]) -> Result<Vec<Held>, CallError> {
            self.inner.hello(c)
        }
        fn members(&mut self, _: &MembersReq) -> Result<MembersAns, CallError> {
            self.asks += 1;
            Ok(MembersAns { entries: vec![self.entry.clone()], n: 9, taken: vec![], beside: vec![] })
        }
        fn keys(&mut self, r: &KeysReq) -> Result<KeysAns, CallError> {
            self.inner.keys(r)
        }
        fn pull(&mut self, r: &PullReq) -> Result<PullAns, CallError> {
            self.inner.pull(r)
        }
        fn push(&mut self, r: &PushReq) -> Result<PushAns, CallError> {
            self.inner.push(r)
        }
    }
    let mut peer = Longer { inner: link(&a, &mut b), entry: remove, asks: 0 };
    let r = sync_collection(&mut Mine(&mut a), &mut peer, C, &NewestWins);
    assert_eq!(peer.asks, 1, "{r:?}");
}

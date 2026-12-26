// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What a machine sealed under a key epoch whose removal lost its place to a change made apart, with real keys: it is
// sealed again under the epoch that stands and reaches the others, whichever side starts the round, and a machine
// that held the unreadable copy lets it go and takes the new key.

use std::collections::BTreeMap;

use super::adapter::NewestWins;
use super::floor;
use super::keys::{KeyStore, SqlKeys};
use super::keys_tests::{catch_up, ended, join, n, C, N};
use super::log::{self, Refused};
use super::members::{Change, Policy};
use super::ops::{self, Held, JoinReq, Joined, KeysAns, KeysReq, MembersAns, MembersReq, OpError, PullAns, PullReq, PushAns, PushReq};
use super::round::{sync_collection, CallError, Ended, PeerCalls, Round, Session};

struct Mine<'a>(&'a mut N);

impl Session for Mine<'_> {
    fn with<R>(&mut self, f: impl FnOnce(&mut ops::Ctx) -> R) -> Result<R, String> {
        Ok(self.0.with(f))
    }
}

/// The calls of `asker` to `host`, answered by the real ops of `host`.
struct Link<'a> {
    asker: String,
    host: &'a mut N,
}

fn refused(e: OpError) -> CallError {
    CallError::Refused(e.code().to_string())
}

impl PeerCalls for Link<'_> {
    fn hello(&mut self, collections: &[String]) -> Result<Vec<Held>, CallError> {
        let asker = self.asker.clone();
        self.host.with(|ctx| ops::hello(ctx, &asker, collections)).map_err(refused)
    }
    fn members(&mut self, req: &MembersReq) -> Result<MembersAns, CallError> {
        let asker = self.asker.clone();
        self.host.with(|ctx| ops::members(ctx, &asker, req)).map_err(refused)
    }
    fn keys(&mut self, req: &KeysReq) -> Result<KeysAns, CallError> {
        let asker = self.asker.clone();
        self.host.with(|ctx| ops::keys(ctx, &asker, req)).map_err(refused)
    }
    fn pull(&mut self, req: &PullReq) -> Result<PullAns, CallError> {
        let asker = self.asker.clone();
        self.host.with(|ctx| ops::pull(ctx, &asker, req)).map_err(refused)
    }
    fn push(&mut self, req: &PushReq) -> Result<PushAns, CallError> {
        let asker = self.asker.clone();
        self.host.with(|ctx| ops::push(ctx, &asker, req, &NewestWins)).map_err(refused)
    }
}

#[track_caller]
fn round(asker: &mut N, host: &mut N) -> Round {
    let mut link = Link { asker: asker.id.clone(), host };
    let r = sync_collection(&mut Mine(asker), &mut link, C, &NewestWins);
    assert_eq!(r.ended, Ended::Synced, "{r:?}");
    r
}

/// A round that goes no further than the member list: a removal waits to be signed again, or a person is asked.
#[track_caller]
fn waits(asker: &mut N, host: &mut N) {
    let mut link = Link { asker: asker.id.clone(), host };
    let r = sync_collection(&mut Mine(asker), &mut link, C, &NewestWins);
    assert_eq!(r.ended, Ended::Paused, "{r:?}");
}

/// What `node` reads as the record's current content; `None` when it holds none it can open.
fn read(node: &N, record: &str) -> Option<String> {
    let rec = log::current(&node.conn, C, record).unwrap()?;
    node.open(&rec).map(|b| String::from_utf8(b).unwrap())
}

/// Three machines of one collection; `a` joined first, so its change wins a place two changes were made for.
fn three() -> (N, N, N) {
    let (mut a, mut b, mut c) = (n(1), n(2), n(3));
    a.found("kanban", Policy::AutoProven);
    join(&mut a, &mut b, "kanban");
    join(&mut a, &mut c, "kanban");
    catch_up(&mut b, &mut a);
    (a, b, c)
}

fn remove(by: &mut N, gone: &str, seen: BTreeMap<String, u64>) {
    let change = Change::Remove { id: gone.to_string(), ended: seen };
    by.with(|ctx| ops::change(ctx, C, change)).unwrap();
}

/// `a` makes a change, apart, for the place the other side's removal took.
fn changes_apart(a: &mut N) {
    a.with(|ctx| ops::change(ctx, C, Change::SetPolicy { policy: Policy::Approve })).unwrap();
}

#[test]
fn an_edit_made_under_a_removal_that_lost_its_place_reaches_the_others() {
    let (mut a, mut b, c) = three();
    let seen = ended(&[(&a, 0), (&b, 0)]);
    remove(&mut b, &c.id, seen);
    b.write("task.1", "first");
    let edit = b.write("task.1", "edited on b");
    changes_apart(&mut a);
    // b learns that its removal lost, and signs it again.
    round(&mut b, &mut a);
    let r = round(&mut a, &mut b);
    assert_eq!(read(&a, "task.1").as_deref(), Some("edited on b"), "{r:?}");
    let held = log::current(&a.conn, C, "task.1").unwrap().unwrap().header;
    assert_eq!((held.version, held.base), (edit.header.version, edit.header.base), "it is the same change, not a new one");
    assert_eq!(read(&b, "task.1").as_deref(), Some("edited on b"));
    assert!(!round(&mut a, &mut b).changed());
}

#[test]
fn an_edit_is_readable_before_the_removal_is_signed_again() {
    let (mut a, mut b, c) = three();
    let seen = ended(&[(&a, 0), (&b, 0)]);
    remove(&mut b, &c.id, seen);
    b.write("task.1", "edited on b");
    changes_apart(&mut a);
    // a asks first: b learns from the offer that its removal lost, and has not run a round of its own.
    round(&mut a, &mut b);
    assert_eq!(read(&a, "task.1").as_deref(), Some("edited on b"));
    round(&mut b, &mut a);
    round(&mut a, &mut b);
    assert_eq!(read(&a, "task.1").as_deref(), Some("edited on b"));
    assert_eq!(read(&b, "task.1").as_deref(), Some("edited on b"));
}

#[test]
fn a_machine_that_held_what_was_sealed_under_the_lost_removal_lets_it_go_and_takes_the_new_key() {
    let (mut a, mut b, c) = three();
    let mut d = n(4);
    join(&mut a, &mut d, "kanban");
    catch_up(&mut b, &mut a);
    let seen = ended(&[(&a, 0), (&b, 0), (&d, 0)]);
    remove(&mut b, &c.id, seen);
    b.write("task.1", "edited on b");
    round(&mut d, &mut b);
    assert_eq!(read(&d, "task.1").as_deref(), Some("edited on b"));
    changes_apart(&mut a);
    round(&mut b, &mut a);
    round(&mut d, &mut b);
    assert_eq!(d.epochs(), vec![0, 1], "d signed neither removal, so it keeps no key of the one that lost");
    let key_of = |m: &N| SqlKeys(&m.conn).get(C, 1).map(|k| *k);
    assert_eq!(key_of(&d), key_of(&b), "d holds the key of the removal as signed again");
    assert_eq!(read(&d, "task.1").as_deref(), Some("edited on b"));
    // And what d writes at that epoch is read by the others.
    d.write("task.2", "from d");
    round(&mut d, &mut b);
    round(&mut a, &mut b);
    assert_eq!(read(&a, "task.1").as_deref(), Some("edited on b"));
    assert_eq!(read(&a, "task.2").as_deref(), Some("from d"));
}

#[test]
fn an_edit_reaches_the_others_when_the_change_that_won_the_place_was_itself_a_removal() {
    let (mut a, mut b, c) = three();
    let mut d = n(4);
    join(&mut a, &mut d, "kanban");
    catch_up(&mut b, &mut a);
    // Both remove a machine, apart: the same epoch number, two keys.
    let seen = ended(&[(&a, 0), (&b, 0), (&d, 0)]);
    remove(&mut b, &c.id, seen);
    b.write("task.1", "edited on b");
    let seen = ended(&[(&a, 0), (&b, 0), (&c, 0)]);
    remove(&mut a, &d.id, seen);
    round(&mut b, &mut a);
    round(&mut b, &mut a);
    round(&mut a, &mut b);
    assert_eq!(read(&a, "task.1").as_deref(), Some("edited on b"));
    assert_eq!(read(&b, "task.1").as_deref(), Some("edited on b"));
}

/// Asks `host` as `asker`, however that ends (a removed machine is told it was).
fn ask(asker: &mut N, host: &mut N) {
    let mut link = Link { asker: asker.id.clone(), host };
    sync_collection(&mut Mine(asker), &mut link, C, &NewestWins);
}

/// `c` has asked for all it can: it neither holds the record nor opens what `holder` keeps as it.
fn kept_from(c: &N, holder: &N, record: &str) {
    assert_eq!(read(c, record), None);
    let rec = log::current(&holder.conn, C, record).unwrap().unwrap();
    assert_eq!(c.open(&rec), None);
}

/// `c` has asked for all it can and holds nothing of `record`.
fn not_sent(c: &N, record: &str) {
    assert!(log::current(&c.conn, C, record).unwrap().is_none(), "{record}");
}

/// Makes `node` hold its writes, as one taking back what it wrote does: it can sign no removal meanwhile.
fn hold(node: &N) {
    let more = BTreeMap::from([(node.id.clone(), 100)]);
    log::settle_hold(&node.conn, C, &node.id, &more, 0).unwrap();
    assert!(log::is_held(&node.conn, C).unwrap());
}

fn release(node: &N) {
    node.conn.execute("DELETE FROM db_sync_hold WHERE collection = ?1", [C]).unwrap();
    node.conn.execute("DELETE FROM db_sync_hold_peer WHERE collection = ?1", [C]).unwrap();
}

#[test]
fn what_waits_for_a_removal_is_not_given_to_the_machine_it_takes_out() {
    for winner_removes_another in [false, true] {
        let (mut a, mut b, mut c) = three();
        let mut d = n(4);
        join(&mut a, &mut d, "kanban");
        catch_up(&mut b, &mut a);
        catch_up(&mut c, &mut a);
        let seen = ended(&[(&a, 0), (&b, 0), (&d, 0)]);
        remove(&mut b, &c.id, seen);
        b.write("task.1", "edited on b");
        if winner_removes_another {
            let seen = ended(&[(&a, 0), (&b, 0), (&c, 0)]);
            remove(&mut a, &d.id, seen);
        } else {
            changes_apart(&mut a);
        }
        // b learns that its removal lost and cannot sign it again yet; c, a member still, asks it and a.
        hold(&b);
        round(&mut b, &mut a);
        // A key kept only to open what waits is not one b says it holds.
        assert!(b.epochs().iter().any(|e| *e >= 1 << 31));
        assert!(b.with(|ctx| ctx.keys.held(C)).iter().all(|e| *e < 1 << 31));
        catch_up(&mut c, &mut a);
        ask(&mut c, &mut b);
        ask(&mut c, &mut a);
        kept_from(&c, &b, "task.1");
        assert_eq!(read(&a, "task.1"), None, "no other machine is sent it meanwhile");
        assert_eq!(read(&b, "task.1").as_deref(), Some("edited on b"), "it is still here");
        release(&b);
        round(&mut b, &mut a);
        round(&mut a, &mut b);
        assert_eq!(read(&a, "task.1").as_deref(), Some("edited on b"), "winner removes another: {winner_removes_another}");
        ask(&mut c, &mut a);
        ask(&mut c, &mut b);
        kept_from(&c, &a, "task.1");
    }
}

/// `e` writes under the removal `b` signs, then learns from `a` that it lost.
fn written_by_one_that_did_not_sign() -> (N, N, N, N) {
    let (mut a, mut b, mut c) = three();
    let mut e = n(4);
    join(&mut a, &mut e, "kanban");
    catch_up(&mut b, &mut a);
    catch_up(&mut c, &mut a);
    let seen = ended(&[(&a, 0), (&b, 0), (&e, 0)]);
    remove(&mut b, &c.id, seen);
    round(&mut e, &mut b);
    e.write("task.2", "from e");
    changes_apart(&mut a);
    waits(&mut e, &mut a);
    (a, b, c, e)
}

#[test]
fn a_change_by_a_machine_that_did_not_sign_the_removal_waits_then_reaches_the_others() {
    let (mut a, mut b, mut c, mut e) = written_by_one_that_did_not_sign();
    assert_eq!(super::reseal::held_back(&e.conn, C), Some((1, vec![c.id.clone()])));
    // e knows the removal lost, so what it writes from here waits too, whatever record it is of.
    e.write("task.3", "after");
    assert_eq!(super::reseal::held_back(&e.conn, C), Some((2, vec![c.id.clone()])));
    // a did not sign the removal either: it waits too.
    waits(&mut a, &mut e);
    assert_eq!(read(&a, "task.2"), None);
    assert_eq!(read(&a, "task.3"), None);
    catch_up(&mut c, &mut a);
    ask(&mut c, &mut e);
    ask(&mut c, &mut a);
    kept_from(&c, &e, "task.2");
    not_sent(&c, "task.3");
    // The machine that signed the removal signs it again.
    round(&mut b, &mut a);
    round(&mut e, &mut b);
    round(&mut b, &mut e);
    round(&mut a, &mut b);
    assert_eq!(super::reseal::held_back(&e.conn, C), None);
    for node in [&a, &b, &e] {
        assert_eq!(read(node, "task.2").as_deref(), Some("from e"));
        assert_eq!(read(node, "task.3").as_deref(), Some("after"));
    }
    ask(&mut c, &mut a);
    kept_from(&c, &a, "task.2");
    kept_from(&c, &a, "task.3");
}

#[test]
fn an_edit_made_once_the_loss_is_known_waits_though_nothing_was_written_under_the_removal() {
    let (mut a, mut b, mut c) = three();
    let mut e = n(4);
    join(&mut a, &mut e, "kanban");
    catch_up(&mut b, &mut a);
    catch_up(&mut c, &mut a);
    let seen = ended(&[(&a, 0), (&b, 0), (&e, 0)]);
    remove(&mut b, &c.id, seen);
    round(&mut e, &mut b);
    changes_apart(&mut a);
    waits(&mut e, &mut a);
    assert_eq!(super::reseal::held_back(&e.conn, C), None, "nothing waits yet");
    e.write("task.3", "a new password");
    assert_eq!(super::reseal::held_back(&e.conn, C), Some((1, vec![c.id.clone()])));
    waits(&mut a, &mut e);
    catch_up(&mut c, &mut a);
    ask(&mut c, &mut e);
    ask(&mut c, &mut a);
    not_sent(&c, "task.3");
    // The machine that signed the removal signs it again, and what waited goes.
    round(&mut b, &mut a);
    round(&mut e, &mut b);
    round(&mut b, &mut e);
    round(&mut a, &mut b);
    for node in [&a, &b, &e] {
        assert_eq!(read(node, "task.3").as_deref(), Some("a new password"));
    }
    // And later writes are sent as ever.
    e.write("task.4", "after it stood");
    assert_eq!(super::reseal::held_back(&e.conn, C), None);
    round(&mut a, &mut e);
    assert_eq!(read(&a, "task.4").as_deref(), Some("after it stood"));
    ask(&mut c, &mut a);
    kept_from(&c, &a, "task.3");
}

#[test]
fn removing_the_machine_here_sends_what_waited_for_it() {
    let (mut a, b, c, mut e) = written_by_one_that_did_not_sign();
    // A record that waits goes on waiting, however often it is written.
    e.write("task.2", "from e, again");
    waits(&mut a, &mut e);
    assert_eq!(read(&a, "task.2"), None);
    let seen = ended(&[(&a, 0), (&b, 0), (&e, 0)]);
    remove(&mut e, &c.id, seen);
    round(&mut e, &mut a);
    round(&mut a, &mut e);
    assert_eq!(read(&a, "task.2").as_deref(), Some("from e, again"));
    assert_eq!(read(&e, "task.2").as_deref(), Some("from e, again"));
}

#[test]
fn the_machine_taken_out_is_given_nothing_once_another_has_told_the_signer_it_lost() {
    let (mut a, mut b, mut c) = three();
    let seen = ended(&[(&a, 0), (&b, 0)]);
    remove(&mut b, &c.id, seen);
    b.write("task.1", "edited on b");
    changes_apart(&mut a);
    // a asks first, so b learns of the loss from what a offers, with no round of its own; then c asks.
    round(&mut a, &mut b);
    ask(&mut c, &mut b);
    ask(&mut c, &mut a);
    kept_from(&c, &b, "task.1");
    kept_from(&c, &a, "task.1");
}

#[test]
fn a_machine_the_winning_change_had_already_removed_is_not_waited_for() {
    let (mut a, mut b, c) = three();
    let mut d = n(4);
    join(&mut a, &mut d, "kanban");
    catch_up(&mut b, &mut a);
    // b removes d and then c; a removes c, for the place of b's first removal.
    let seen = ended(&[(&a, 0), (&b, 0), (&c, 0)]);
    remove(&mut b, &d.id, seen);
    let seen = ended(&[(&a, 0), (&b, 0)]);
    remove(&mut b, &c.id, seen);
    b.write("task.1", "edited on b");
    let seen = ended(&[(&a, 0), (&b, 0), (&d, 0)]);
    remove(&mut a, &c.id, seen);
    // b takes a's removal and signs d's again.
    round(&mut b, &mut a);
    round(&mut b, &mut a);
    round(&mut a, &mut b);
    assert_eq!(super::reseal::held_back(&b.conn, C), None);
    assert_eq!(read(&a, "task.1").as_deref(), Some("edited on b"));
    b.write("task.2", "after");
    round(&mut a, &mut b);
    assert_eq!(read(&a, "task.2").as_deref(), Some("after"));
}

/// b lets `e` in, apart from a change `a` makes for the same place, and `b` takes it out again when `removed`.
fn let_in_on_the_losing_side(removed: bool) -> (N, N, N, N) {
    let (mut a, mut b, c) = three();
    let mut e = n(4);
    join(&mut b, &mut e, "kanban");
    if removed {
        let seen = ended(&[(&a, 0), (&b, 0), (&c, 0)]);
        remove(&mut b, &e.id, seen);
    }
    changes_apart(&mut a);
    (a, b, c, e)
}

#[test]
fn a_machine_only_the_lost_branch_had_and_removed_never_holds_the_key_that_follows() {
    let (mut a, mut b, _c, e) = let_in_on_the_losing_side(true);
    b.write("task.1", "edited on b");
    let had = e.epochs();
    // b learns that the change lost, and takes e out again: e is in no chain to be removed from.
    round(&mut b, &mut a);
    round(&mut a, &mut b);
    assert_eq!(super::reseal::held_back(&b.conn, C), None);
    assert_eq!(read(&a, "task.1").as_deref(), Some("edited on b"));
    let sealed = log::current(&a.conn, C, "task.1").unwrap().unwrap().header;
    assert!(!had.contains(&sealed.epoch), "{} is a key e holds: {had:?}", sealed.epoch);
    assert_eq!(e.open(&log::current(&a.conn, C, "task.1").unwrap().unwrap()), None, "no key of e's opens it");
    let state = a.chains[C].state(C).unwrap();
    assert!(!state.members.contains_key(&e.id));
    // It is a machine that was removed now: proven the person's own, it still comes back only with a yes.
    let (eid, subject) = (e.id.clone(), a.chains[C].subject_of(&e.id).unwrap().clone());
    let req = JoinReq { collection: C.into(), subject };
    assert_eq!(b.with(|ctx| ops::join(ctx, &eid, &req)), Ok(Joined::Pending));
    assert!(a.chains[C].left_out(C).is_empty(), "a removed machine is not offered again");
    b.write("task.2", "after");
    round(&mut a, &mut b);
    assert_eq!(read(&a, "task.2").as_deref(), Some("after"));
}

#[test]
fn a_change_waits_until_that_machine_is_removed_again() {
    let (mut a, mut b, mut c, e) = let_in_on_the_losing_side(true);
    // c takes b's change first, then learns from a that it lost.
    round(&mut c, &mut b);
    round(&mut c, &mut a);
    c.write("task.1", "written on c");
    assert_eq!(super::reseal::held_back(&c.conn, C), Some((1, vec![e.id.clone()])), "c signed no removal of e");
    round(&mut c, &mut a);
    assert_eq!(read(&a, "task.1"), None);
    // b removes it again and a takes that, then c does, and what waited goes.
    round(&mut b, &mut a);
    round(&mut a, &mut b);
    round(&mut c, &mut a);
    round(&mut a, &mut c);
    assert_eq!(super::reseal::held_back(&c.conn, C), None);
    assert_eq!(read(&a, "task.1").as_deref(), Some("written on c"));
}

#[test]
fn a_new_removal_that_loses_its_place_too_is_signed_again() {
    let (mut a, mut b, _c, e) = let_in_on_the_losing_side(true);
    // b learns of the loss while it can sign nothing, then signs where only it sees it.
    hold(&b);
    round(&mut b, &mut a);
    release(&b);
    assert_eq!(b.with(|ctx| ops::redo_removals(ctx, C)), Ok(1));
    // a changes something for the same place, apart again.
    a.with(|ctx| ops::change(ctx, C, Change::SetPolicy { policy: Policy::AutoProven })).unwrap();
    b.write("task.1", "edited on b");
    round(&mut b, &mut a);
    round(&mut a, &mut b);
    assert_eq!(super::reseal::held_back(&b.conn, C), None);
    assert_eq!(read(&a, "task.1").as_deref(), Some("edited on b"));
    assert_eq!(e.open(&log::current(&a.conn, C, "task.1").unwrap().unwrap()), None);
    assert!(!a.chains[C].state(C).unwrap().members.contains_key(&e.id));
}

/// A write under way when the loss is learned seals with the keys it read before, and is appended after.
#[test]
fn a_write_sealed_with_keys_read_before_the_loss_was_learned_is_held_and_sealed_again() {
    let (mut a, mut b, _c, e) = let_in_on_the_losing_side(true);
    let ring = b.ring();
    // b learns that the change lost while it can sign nothing yet.
    hold(&b);
    round(&mut b, &mut a);
    release(&b);
    let rec = b.write_with(&ring, "task.1", "under way");
    assert!(e.open(&rec).is_some(), "sealed under the key that stands, which e holds");
    assert_eq!(super::reseal::held_back(&b.conn, C), Some((1, vec![e.id.clone()])));
    let served = log::since(&b.conn, C, &Default::default(), 100).unwrap();
    assert!(served.iter().all(|r| r.header.record != "task.1"), "nobody is sent it");
    // b removes e again, and the write goes under the key that removal starts.
    round(&mut b, &mut a);
    round(&mut a, &mut b);
    assert_eq!(super::reseal::held_back(&b.conn, C), None);
    assert_eq!(read(&a, "task.1").as_deref(), Some("under way"));
    let sent = log::current(&a.conn, C, "task.1").unwrap().unwrap();
    assert!(!e.epochs().contains(&sent.header.epoch));
    assert_eq!(e.open(&sent), None);
}

/// Both entries of the second removal are one step: with no key to start, neither is made, however often it is tried.
#[test]
fn a_second_removal_that_can_start_no_key_leaves_nothing_behind() {
    let (mut a, mut b, _c, e) = let_in_on_the_losing_side(true);
    hold(&b);
    round(&mut b, &mut a);
    release(&b);
    b.write("task.1", "waiting");
    b.conn.execute_batch("CREATE TEMP TRIGGER no_key BEFORE INSERT ON db_sync_keys BEGIN SELECT RAISE(ABORT, 'no key'); END").unwrap();
    let length = b.chains[C].entries.len();
    for _ in 0..2 {
        assert_eq!(b.with(|ctx| ops::redo_removals(ctx, C)), Err(OpError::NoKey));
    }
    assert_eq!(b.chains[C].entries.len(), length);
    assert!(!b.chains[C].state(C).unwrap().members.contains_key(&e.id));
    b.conn.execute_batch("DROP TRIGGER no_key").unwrap();
    round(&mut b, &mut a);
    round(&mut a, &mut b);
    assert_eq!(super::reseal::held_back(&b.conn, C), None);
    assert_eq!(read(&a, "task.1").as_deref(), Some("waiting"));
}

/// No member can sign the removal again only where the machine that signed it was let in by the losing branch too.
#[test]
fn a_machine_that_is_no_member_and_has_no_remover_left_can_only_be_removed() {
    let (mut a, mut b, c) = three();
    let (mut s, mut e) = (n(5), n(4));
    join(&mut b, &mut s, "kanban");
    join(&mut b, &mut e, "kanban");
    catch_up(&mut s, &mut b);
    let seen = ended(&[(&a, 0), (&b, 0), (&c, 0), (&s, 0)]);
    remove(&mut s, &e.id, seen);
    round(&mut s, &mut b);
    changes_apart(&mut a);
    round(&mut b, &mut a);
    assert_eq!(super::reseal::to_decide(&b.conn, C), vec![e.id.clone()]);
    b.write("task.1", "written on b");
    round(&mut b, &mut a);
    assert_eq!(read(&a, "task.1"), None);
    let eid = e.id.clone();
    assert_eq!(b.with(|ctx| super::reseal::keep(ctx, C, &eid)), Err(OpError::Bad), "there is nothing to keep");
    b.with(|ctx| ops::remove_again(ctx, C, &eid)).unwrap();
    round(&mut b, &mut a);
    round(&mut a, &mut b);
    assert!(super::reseal::to_decide(&b.conn, C).is_empty());
    assert_eq!(read(&a, "task.1").as_deref(), Some("written on b"));
    assert_eq!(e.open(&log::current(&a.conn, C, "task.1").unwrap().unwrap()), None);
}

#[test]
fn a_machine_only_the_lost_branch_had_and_kept_is_offered_to_the_person_again() {
    let (mut a, mut b, _c, mut e) = let_in_on_the_losing_side(false);
    round(&mut b, &mut a);
    round(&mut a, &mut b);
    let offered: Vec<String> = b.chains[C].left_out(C).into_iter().filter(|(_, by_a_member)| *by_a_member).map(|(m, _)| m.id).collect();
    assert_eq!(offered, vec![e.id.clone()]);
    assert!(!b.chains[C].state(C).unwrap().members.contains_key(&e.id), "not let in without a yes");
    let eid = e.id.clone();
    b.with(|ctx| ops::approve(ctx, C, &eid)).unwrap();
    assert!(b.chains[C].left_out(C).is_empty());
    round(&mut a, &mut b);
    b.write("task.1", "after it is back");
    round(&mut e, &mut b);
    assert_eq!(read(&e, "task.1").as_deref(), Some("after it is back"));
}

/// A Vault writes a use of an entry and a site grant as records of their own, under ids of their own.
#[test]
fn what_is_written_about_an_entry_that_waits_waits_with_it() {
    let (mut a, mut b, mut c) = three();
    let mut e = n(4);
    join(&mut a, &mut e, "kanban");
    catch_up(&mut b, &mut a);
    catch_up(&mut c, &mut a);
    let seen = ended(&[(&a, 0), (&b, 0), (&e, 0)]);
    remove(&mut b, &c.id, seen);
    round(&mut e, &mut b);
    e.write("entry.1", "a login");
    changes_apart(&mut a);
    waits(&mut e, &mut a);
    let line = format!("a.{}.1", e.id);
    e.write(&line, "used");
    e.write("g-site", "granted");
    assert_eq!(super::reseal::held_back(&e.conn, C), Some((3, vec![c.id.clone()])));
    waits(&mut a, &mut e);
    catch_up(&mut c, &mut a);
    ask(&mut c, &mut e);
    ask(&mut c, &mut a);
    kept_from(&c, &e, "entry.1");
    for record in ["entry.1", line.as_str(), "g-site"] {
        not_sent(&c, record);
        assert_eq!(read(&a, record), None);
    }
    // The machine that signed the removal signs it again.
    round(&mut b, &mut a);
    round(&mut e, &mut b);
    round(&mut b, &mut e);
    round(&mut a, &mut b);
    assert_eq!(read(&a, "entry.1").as_deref(), Some("a login"));
    assert_eq!(read(&a, &line).as_deref(), Some("used"));
    assert_eq!(read(&a, "g-site").as_deref(), Some("granted"));
}

#[test]
fn compaction_keeps_a_delete_that_waits() {
    let (mut a, mut b, c) = three();
    b.write("task.1", "first");
    round(&mut b, &mut a);
    let seen = ended(&[(&a, 0), (&b, 1)]);
    remove(&mut b, &c.id, seen);
    b.delete("task.1");
    changes_apart(&mut a);
    hold(&b);
    round(&mut b, &mut a);
    // a says it holds everything b wrote, the row b holds back among it, and the delete is past its horizon.
    let said = BTreeMap::from([(b.id.clone(), 2)]);
    floor::record_ack(&b.conn, C, &a.id, &said, 0).unwrap();
    let later = 1_800_000_000_000 + 31 * 86_400_000;
    floor::compact(&b.conn, C, &[a.id.clone()], later).unwrap();
    assert_eq!(super::reseal::held_back(&b.conn, C), Some((1, vec![c.id.clone()])));
    release(&b);
    round(&mut b, &mut a);
    round(&mut a, &mut b);
    assert!(log::current(&a.conn, C, "task.1").unwrap().unwrap().header.tombstone);
}

#[test]
fn members_that_remove_each_other_apart_wait_for_a_persons_answer() {
    let (mut a, mut b, mut c) = three();
    // a and b remove each other apart; c takes b's first, then learns of a's.
    let seen = ended(&[(&b, 0), (&c, 0)]);
    remove(&mut b, &a.id, seen);
    round(&mut c, &mut b);
    let seen = ended(&[(&a, 0), (&c, 0)]);
    remove(&mut a, &b.id, seen);
    waits(&mut c, &mut a);
    assert!(c.with(|ctx| ops::paused(ctx, C)));
    assert!(a.with(|ctx| ops::paused(ctx, C)), "it was offered b's removal of it");
    c.write("task.1", "written on c");
    waits(&mut c, &mut a);
    assert_eq!(read(&a, "task.1"), None, "nothing goes out before the person says");
    let asked = c.with(|ctx| ctx.chains[C].verdict(C, ctx.me.id).questions[0].asked.clone());
    let out = std::collections::BTreeSet::from([b.id.clone()]);
    c.with(|ctx| ops::answer(ctx, C, &asked, &out)).unwrap();
    assert!(!c.with(|ctx| ops::paused(ctx, C)));
    // c's answer ends the quarrel of two. a is still asked about what b did to it.
    ask(&mut c, &mut a);
    let asked = std::collections::BTreeSet::from([b.id.clone()]);
    assert_eq!(a.with(|ctx| ctx.chains[C].verdict(C, ctx.me.id).questions[0].asked.clone()), asked);
    a.with(|ctx| ops::answer(ctx, C, &asked, &asked)).unwrap();
    assert!(!a.with(|ctx| ops::paused(ctx, C)));
    round(&mut c, &mut a);
    round(&mut c, &mut a);
    assert_eq!(read(&a, "task.1").as_deref(), Some("written on c"));
}

#[test]
fn a_removal_whose_signer_is_still_a_member_is_not_the_persons_to_keep() {
    let (_a, _b, c, mut e) = written_by_one_that_did_not_sign();
    assert!(super::reseal::to_decide(&e.conn, C).is_empty());
    let cid = c.id.clone();
    assert_eq!(e.with(|ctx| super::reseal::keep(ctx, C, &cid)), Err(OpError::Bad));
}

/// `to` is offered, by `from`, the last `n` entries of the chain `of` holds, and nothing else passes between them.
fn offered(to: &mut N, from: &str, of: &N, n: usize) {
    let entries = &of.chains[C].entries;
    let req = MembersReq { collection: C.into(), have_n: to.chains[C].entries.len() as u64, offered: entries[entries.len() - n..].to_vec(), beside: Vec::new(), own_removal: false };
    to.with(|ctx| ops::members(ctx, from, &req)).unwrap();
}

/// `e` holds a's change in its chain, and `b`'s removal of `c` only beside it.
fn held_only_beside() -> (N, N, N, N) {
    let (mut a, mut b, mut c) = three();
    let mut e = n(4);
    join(&mut a, &mut e, "kanban");
    catch_up(&mut b, &mut a);
    catch_up(&mut c, &mut a);
    let seen = ended(&[(&a, 0), (&b, 0), (&e, 0)]);
    remove(&mut b, &c.id, seen);
    changes_apart(&mut a);
    round(&mut e, &mut a);
    let aid = a.id.clone();
    offered(&mut e, &aid, &b, 1);
    (a, b, c, e)
}

#[test]
fn a_machine_that_only_held_the_lost_removal_beside_its_chain_waits_too() {
    let (mut a, mut b, mut c, mut e) = held_only_beside();
    e.write("task.1", "written on e");
    assert_eq!(super::reseal::held_back(&e.conn, C), Some((1, vec![c.id.clone()])));
    waits(&mut a, &mut e);
    catch_up(&mut c, &mut a);
    ask(&mut c, &mut e);
    ask(&mut c, &mut a);
    not_sent(&c, "task.1");
    // The machine that signed the removal signs it again, and what waited goes.
    round(&mut b, &mut a);
    round(&mut e, &mut b);
    round(&mut b, &mut e);
    round(&mut a, &mut b);
    assert_eq!(super::reseal::held_back(&e.conn, C), None);
    for node in [&a, &b, &e] {
        assert_eq!(read(node, "task.1").as_deref(), Some("written on e"));
    }
    ask(&mut c, &mut a);
    kept_from(&c, &a, "task.1");
}

#[test]
fn removing_the_machine_ends_a_wait_that_came_from_beside_the_chain() {
    let (mut a, b, c, mut e) = held_only_beside();
    e.write("task.1", "written on e");
    let seen = ended(&[(&a, 0), (&b, 0), (&e, 0)]);
    remove(&mut e, &c.id, seen);
    assert_eq!(super::reseal::held_back(&e.conn, C), None);
    round(&mut a, &mut e);
    assert_eq!(read(&a, "task.1").as_deref(), Some("written on e"));
}

/// On `e` and on `a`: each person keeps what `gone`, which is out, had removed, and what waited reaches `a`.
fn keep_and_send(e: &mut N, a: &mut N, gone: &str) {
    assert!(e.with(|ctx| ops::paused(ctx, C)), "the person is asked about what it had removed");
    let asked = std::collections::BTreeSet::from([gone.to_string()]);
    e.with(|ctx| ops::answer(ctx, C, &asked, &asked)).unwrap();
    // a holds that removal too, and its own person is asked the same.
    a.with(|ctx| ops::answer(ctx, C, &asked, &asked)).unwrap();
    round(e, a);
    assert_eq!(super::reseal::held_back(&e.conn, C), None);
    assert_eq!(read(a, "task.1").as_deref(), Some("written on e"));
}

#[test]
fn a_removal_beside_the_chain_stops_counting_once_its_signer_is_out() {
    let (mut a, b, c, mut e) = held_only_beside();
    e.write("task.1", "written on e");
    let seen = ended(&[(&a, 0), (&c, 0), (&e, 0)]);
    remove(&mut a, &b.id, seen);
    waits(&mut e, &mut a);
    assert_eq!(super::reseal::held_back(&e.conn, C), None);
    assert!(super::reseal::to_decide(&e.conn, C).is_empty());
    keep_and_send(&mut e, &mut a, &b.id);
}

#[test]
fn a_removal_beside_the_chain_by_a_machine_that_is_out_is_asked_about_and_holds_nothing_back() {
    let (mut a, mut b, mut c) = three();
    let mut e = n(4);
    join(&mut a, &mut e, "kanban");
    catch_up(&mut b, &mut a);
    catch_up(&mut c, &mut a);
    let seen = ended(&[(&a, 0), (&b, 0), (&e, 0)]);
    remove(&mut b, &c.id, seen);
    let seen = ended(&[(&a, 0), (&c, 0), (&e, 0)]);
    remove(&mut a, &b.id, seen);
    round(&mut e, &mut a);
    let aid = a.id.clone();
    offered(&mut e, &aid, &b, 1);
    e.write("task.1", "written on e");
    assert_eq!(super::reseal::held_back(&e.conn, C), None);
    waits(&mut a, &mut e);
    assert_eq!(read(&a, "task.1"), None, "nothing goes out before the person says");
    keep_and_send(&mut e, &mut a, &b.id);
}

#[test]
fn a_machine_let_in_and_removed_beside_the_chain_is_waited_for_there_too() {
    let (mut a, mut b, mut c, e) = let_in_on_the_losing_side(true);
    round(&mut c, &mut a);
    let aid = a.id.clone();
    offered(&mut c, &aid, &b, 2);
    c.write("task.1", "written on c");
    assert_eq!(super::reseal::held_back(&c.conn, C), Some((1, vec![e.id.clone()])));
    round(&mut a, &mut c);
    assert_eq!(read(&a, "task.1"), None);
    // b takes e out again, and what waited goes, under a key e never had.
    round(&mut b, &mut a);
    round(&mut c, &mut b);
    round(&mut a, &mut c);
    assert_eq!(super::reseal::held_back(&c.conn, C), None);
    assert_eq!(read(&a, "task.1").as_deref(), Some("written on c"));
    assert_eq!(e.open(&log::current(&a.conn, C, "task.1").unwrap().unwrap()), None);
}

#[test]
fn a_chain_with_no_room_to_remove_it_again_holds_the_writes_and_syncs_the_rest() {
    let (mut a, mut b, _c, e) = let_in_on_the_losing_side(true);
    // a's chain grows to where one more entry fits, and the two it takes to let e in and out do not.
    for i in 0.. {
        if a.chains[C].entries.len() + 1 >= ops::MAX_ENTRIES {
            break;
        }
        let policy = if i % 2 == 0 { Policy::AutoProven } else { Policy::Approve };
        a.with(|ctx| ops::change(ctx, C, Change::SetPolicy { policy })).unwrap();
    }
    a.write("task.a", "from a");
    // b learns that its changes lost, and the round goes on to its end.
    round(&mut b, &mut a);
    assert_eq!(read(&b, "task.a").as_deref(), Some("from a"));
    assert_eq!(b.with(|ctx| ops::redo_removals(ctx, C)), Ok(0), "nothing it can sign");
    assert_eq!(b.with(|ctx| ops::remove_again(ctx, C, &e.id)), Err(OpError::TooBig));
    b.write("task.b", "from b");
    assert_eq!(super::reseal::held_back(&b.conn, C), Some((1, vec![e.id.clone()])));
    assert!(super::reseal::no_room(&b.conn, C));
    round(&mut b, &mut a);
    round(&mut a, &mut b);
    assert_eq!(read(&a, "task.b"), None, "it stays here");
}

#[test]
fn a_peer_that_only_hosts_gets_rows_past_a_hole_by_push_alone() {
    let (mut a, mut b) = (n(1), n(2));
    a.found("kanban", Policy::AutoProven);
    join(&mut a, &mut b, "kanban");
    a.write("task.1", "first");
    a.write("task.1", "second");
    a.write("task.2", "two");
    a.write("task.3", "three");
    // The rewritten row is let go of: b has nothing of a's, so what a sends starts past a hole.
    floor::let_go(&a.conn, C, &[(a.id.clone(), 1)]).unwrap();
    let r = round(&mut a, &mut b);
    assert!(r.refused.is_empty(), "{r:?}");
    assert_eq!(r.pushed, 3, "{r:?}");
    for (record, body) in [("task.1", "second"), ("task.2", "two"), ("task.3", "three")] {
        assert_eq!(read(&b, record).as_deref(), Some(body), "{record}");
    }
}

#[test]
fn a_peer_that_only_hosts_is_given_its_own_rows_back_past_a_hole_by_push() {
    let (mut a, mut h) = (n(1), n(2));
    a.found("kanban", Policy::AutoProven);
    join(&mut a, &mut h, "kanban");
    h.write("task.1", "first");
    h.write("task.1", "second");
    h.write("task.2", "two");
    round(&mut a, &mut h);
    floor::let_go(&a.conn, C, &[(h.id.clone(), 1)]).unwrap();
    // h is put back to before it wrote any of them.
    for table in ["db_sync_log", "db_sync_state"] {
        h.conn.execute(&format!("DELETE FROM {table} WHERE collection = ?1"), [C]).unwrap();
    }
    let r = round(&mut a, &mut h);
    assert!(r.refused.is_empty(), "{r:?}");
    assert_eq!(read(&h, "task.1").as_deref(), Some("second"));
    assert_eq!(read(&h, "task.2").as_deref(), Some("two"));
    assert_eq!(log::have(&h.conn, C, &h.id).unwrap(), 3, "it goes on from what the others held of it");
}

/// Answers the first push with its first record refused, as a peer that could not take it would.
struct FirstRefused<'a> {
    inner: Link<'a>,
    /// What each push said of the ones before it.
    said: Vec<bool>,
    refuse: bool,
}

impl PeerCalls for FirstRefused<'_> {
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
        self.inner.pull(req)
    }
    fn push(&mut self, req: &PushReq) -> Result<PushAns, CallError> {
        let mut ans = self.inner.push(req)?;
        if self.refuse && self.said.is_empty() {
            ans.results[0] = Err(Refused::Capped { origin: self.inner.host.id.clone() });
        }
        self.said.push(req.refused_before);
        Ok(ans)
    }
}

#[test]
fn a_push_that_had_a_record_refused_does_not_move_the_receivers_own_sequence_on() {
    for refuse in [false, true] {
        let (mut a, mut h) = (n(1), n(2));
        a.found("kanban", Policy::AutoProven);
        join(&mut a, &mut h, "kanban");
        // More than one batch of h's own, and a last one of h's that a writes over and lets go of.
        let filled = ops::MAX_BATCH_RECORDS as u64;
        for i in 0..filled {
            h.write(&format!("task.{i}"), "x");
        }
        h.write("task.last", "from h");
        round(&mut a, &mut h);
        a.write("task.last", "from a");
        floor::let_go(&a.conn, C, &[(h.id.clone(), filled + 1)]).unwrap();
        // h is put back to before it wrote any of them.
        for table in ["db_sync_log", "db_sync_state"] {
            h.conn.execute(&format!("DELETE FROM {table} WHERE collection = ?1"), [C]).unwrap();
        }
        let asker = a.id.clone();
        let mut peer = FirstRefused { inner: Link { asker, host: &mut h }, said: Vec::new(), refuse };
        let r = sync_collection(&mut Mine(&mut a), &mut peer, C, &NewestWins);
        assert_eq!(r.ended, Ended::Synced, "{r:?}");
        let said = peer.said;
        assert!(said.len() > 1, "{said:?}");
        assert_eq!(said, (0..said.len()).map(|i| refuse && i > 0).collect::<Vec<_>>());
        let moved_on = if refuse { filled } else { filled + 1 };
        assert_eq!(log::have(&h.conn, C, &h.id).unwrap(), moved_on, "refuse: {refuse}");
    }
}

/// Answers a first pull with a record of another collection ahead of the real ones, which is refused.
struct FirstStray<'a> {
    inner: Link<'a>,
    pulls: usize,
    stray: bool,
}

impl PeerCalls for FirstStray<'_> {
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
        let first = self.pulls == 0;
        self.pulls += 1;
        // Room is left for the stray one, so the answer stays within what was asked.
        let mut asked = req.clone();
        if first {
            asked.limit -= 1;
        }
        let mut ans = self.inner.pull(&asked)?;
        if first && self.stray {
            let mut other = ans.records[0].clone();
            other.header.collection = "board.other".into();
            ans.records.insert(0, other);
        }
        Ok(ans)
    }
    fn push(&mut self, req: &PushReq) -> Result<PushAns, CallError> {
        self.inner.push(req)
    }
}

#[test]
fn a_pull_that_had_a_record_refused_does_not_move_the_askers_own_sequence_on() {
    for stray in [false, true] {
        let (mut a, mut h) = (n(1), n(2));
        a.found("kanban", Policy::AutoProven);
        join(&mut a, &mut h, "kanban");
        // More than one page of h's own, and a last one of h's that a writes over and lets go of.
        let filled = ops::MAX_BATCH_RECORDS as u64;
        for i in 0..filled {
            h.write(&format!("task.{i}"), "x");
        }
        h.write("task.last", "from h");
        round(&mut a, &mut h);
        a.write("task.last", "from a");
        floor::let_go(&a.conn, C, &[(h.id.clone(), filled + 1)]).unwrap();
        // h is put back to before it wrote any of them, and asks.
        for table in ["db_sync_log", "db_sync_state"] {
            h.conn.execute(&format!("DELETE FROM {table} WHERE collection = ?1"), [C]).unwrap();
        }
        let asker = h.id.clone();
        let mut peer = FirstStray { inner: Link { asker, host: &mut a }, pulls: 0, stray };
        let r = sync_collection(&mut Mine(&mut h), &mut peer, C, &NewestWins);
        assert_eq!(r.ended, Ended::Synced, "{r:?}");
        assert!(peer.pulls > 1, "{}", peer.pulls);
        assert_eq!(r.refused.is_empty(), !stray, "{r:?}");
        let moved_on = if stray { filled } else { filled + 1 };
        assert_eq!(log::have(&h.conn, C, &h.id).unwrap(), moved_on, "stray: {stray}");
    }
}

/// b changes the policy; a and c remove each other on top of that, and a's person answers. e, not having heard, removes b
/// beside the change: everything built on it is off the chain, a's own removal and answer with it.
#[test]
fn a_removal_of_this_machines_own_that_fell_off_the_chain_is_signed_again() {
    let (mut a, mut b, mut c) = three();
    let mut e = n(4);
    join(&mut a, &mut e, "kanban");
    catch_up(&mut b, &mut a);
    catch_up(&mut c, &mut a);
    changes_apart(&mut b);
    catch_up(&mut a, &mut b);
    catch_up(&mut c, &mut b);
    let (aid, cid, eid) = (a.id.clone(), c.id.clone(), e.id.clone());
    let seen = ended(&[(&a, 0), (&b, 0), (&e, 0)]);
    remove(&mut a, &cid, seen);
    let seen = ended(&[(&b, 0), (&c, 0), (&e, 0)]);
    remove(&mut c, &aid, seen);
    offered(&mut a, &aid, &c, 1);
    let asked = a.with(|ctx| ctx.chains[C].verdict(C, ctx.me.id).questions[0].asked.clone());
    a.with(|ctx| ops::answer(ctx, C, &asked, &std::collections::BTreeSet::from([cid.clone()]))).unwrap();

    let seen = ended(&[(&a, 0), (&c, 0), (&e, 0)]);
    remove(&mut e, &b.id, seen);
    offered(&mut a, &eid, &e, 1);
    assert!(!a.chains[C].state(C).unwrap().members.contains_key(&cid), "c is not back in");
    assert!(!a.with(|ctx| ops::owed(ctx, C) || ops::paused(ctx, C)));

    // e did not answer: it is asked, or c is out there too.
    let mut link = Link { asker: eid, host: &mut a };
    let _ = sync_collection(&mut Mine(&mut e), &mut link, C, &NewestWins);
    assert!(e.with(|ctx| ops::paused(ctx, C) || !ctx.chains[C].state(C).unwrap().members.contains_key(&cid)));
}

#[test]
fn an_answer_to_another_question_leaves_the_first_one_counting() {
    let (mut a, mut b, mut c) = three();
    let mut d = n(4);
    join(&mut a, &mut d, "kanban");
    catch_up(&mut b, &mut a);
    catch_up(&mut c, &mut a);
    let (aid, bid, cid, did) = (a.id.clone(), b.id.clone(), c.id.clone(), d.id.clone());
    let answer_out = |a: &mut N, gone: &str| {
        let asked = a.with(|ctx| ctx.chains[C].verdict(C, ctx.me.id).questions[0].asked.clone());
        a.with(|ctx| ops::answer(ctx, C, &asked, &std::collections::BTreeSet::from([gone.to_string()]))).unwrap();
    };
    let seen = ended(&[(&a, 0), (&b, 0), (&d, 0)]);
    remove(&mut b, &cid, seen);
    let seen = ended(&[(&a, 0), (&c, 0), (&d, 0)]);
    remove(&mut c, &bid, seen);
    offered(&mut a, &aid, &b, 1);
    offered(&mut a, &aid, &c, 1);
    answer_out(&mut a, &cid);
    catch_up(&mut b, &mut a);
    catch_up(&mut d, &mut a);
    let seen = ended(&[(&a, 0), (&b, 0)]);
    remove(&mut b, &did, seen);
    let seen = ended(&[(&a, 0), (&d, 0)]);
    remove(&mut d, &bid, seen);
    offered(&mut a, &aid, &b, 1);
    offered(&mut a, &aid, &d, 1);
    answer_out(&mut a, &did);

    assert!(!a.with(|ctx| ops::paused(ctx, C)));
    let members = a.chains[C].state(C).unwrap().members;
    assert_eq!((members.contains_key(&bid), members.contains_key(&cid), members.contains_key(&did)), (true, false, false));
}

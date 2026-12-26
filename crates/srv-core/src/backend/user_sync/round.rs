// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! One round of sync with one peer, for one collection (SPEC_USER_DATA_SYNC_LAYER §4.2, the loop's body): the asking
//! side of the `sync.*` ops. A round learns the membership changes each side lacks (`sync.members`), takes the keys of
//! any epoch this machine lacks (`sync.keys`), pulls the records it lacks, and pushes the ones the peer lacks. It is
//! pure over a [`PeerCalls`] (the calls to the peer) and a [`Session`] (this machine's own state): a transport hands
//! it both and it never opens a connection, so it is tested against in-memory machines. A [`Session`] lends the
//! round this machine's [`Ctx`] only for the length of one closure, so a transport that keeps the store locked while
//! a closure runs never keeps it locked across a call to the peer (which is itself asking this machine for the same
//! store). Which peers, when, and what wakes the loop belong to the transport.
//!
//! A round never gives up the others' records because one is refused: each record is checked and applied on its own,
//! the refusals are counted by kind, and a refusal that is the peer's news (an epoch this machine has not reached, a
//! sequence skipped) ends the pull so the next round takes it again from the membership step.

use super::adapter::AdapterSource;
use super::aside;
use super::away;
use super::floor;
use super::log::{self, Outcome, Refused, Signer, SyncError, Vector};
use super::members::{put_out_at, Chain, Entry, Kind, MemberError, Taken, RULES};
use super::resolve::MAX_HELD;
use super::ops::{self, Ctx, Held, KeysAns, KeysReq, MembersAns, MembersReq, OpError, PullAns, PullReq, PushAns, PushReq};

/// The most batches one round pulls or pushes: a peer with more waits for the next round.
pub const MAX_BATCHES: usize = 64;
/// The most times one round asks for membership entries (a longer chain than one answer carries).
pub const MAX_MEMBER_ASKS: usize = 8;

/// Why a call to the peer did not give an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallError {
    /// The peer could not be reached or did not answer.
    Unreachable(String),
    /// The peer answered with a refusal; the code is the op's (`OpError::code`) or the transport's.
    Refused(String),
}

/// This machine's side: its sync state, lent to one closure at a time.
pub trait Session {
    /// Runs `f` with this machine's state, or says why it could not be had (the store is busy, say): `f` did not run.
    fn with<R>(&mut self, f: impl FnOnce(&mut Ctx) -> R) -> Result<R, String>;
}

/// The calls to one peer. Each is one remote op; the transport signs and carries it.
pub trait PeerCalls {
    fn hello(&mut self, collections: &[String]) -> Result<Vec<Held>, CallError>;
    fn members(&mut self, req: &MembersReq) -> Result<MembersAns, CallError>;
    fn keys(&mut self, req: &KeysReq) -> Result<KeysAns, CallError>;
    fn pull(&mut self, req: &PullReq) -> Result<PullAns, CallError>;
    fn push(&mut self, req: &PushReq) -> Result<PushAns, CallError>;
}

/// How a round ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// Both sides now hold the same, as far as this round could tell.
    Synced,
    /// This install does not hold the computer's sync lock: nothing was asked.
    NotActive,
    /// The peer's install does not hold its lock right now: try again later.
    PeerIdle,
    /// The peer could not be reached.
    Unreachable(String),
    /// This machine does not hold the collection, or is not in it.
    NotHere,
    /// The peer does not list this machine as a member (it was removed there, or never added): nothing was exchanged
    /// beyond what a former member may learn.
    NotAMemberThere,
    /// This machine learned it was removed from the collection, and by whom. Nothing after that was asked.
    Removed { by: String },
    /// A question about the members waits for a person here: membership entries were exchanged, nothing else.
    Paused,
    /// The peer sent something this machine will not take (an answer over a cap, an unsound chain).
    Distrusted(String),
    /// A local store error: the round stopped.
    Failed(String),
}

/// What a round did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Round {
    pub ended: Ended,
    /// Membership entries taken from the peer, and how many of ours the peer took.
    pub entries_taken: usize,
    pub entries_given: usize,
    pub keys_taken: usize,
    /// Records this machine wrote again at the new key epoch, because a removal cut them off.
    pub reissued: usize,
    /// Records pulled and applied (not counting ones already held), kept as the older side, or in conflict.
    pub pulled: usize,
    pub kept_local: usize,
    pub conflicts: usize,
    /// Records the peer took from this machine.
    pub pushed: usize,
    /// Records refused on either side, by kind (the refusal's name).
    pub refused: Vec<String>,
    /// The machines (by id) whose records were refused for being dated ahead, on either side: theirs, or this one.
    pub skewed: Vec<String>,
    /// The peer holds more of this machine's own records than this machine does: it looks restored from a backup.
    pub rewound: bool,
    /// For a round that found this machine restored from a backup, how many of its own records it took back from the peer: the ones the log
    /// holds now above what it held when the round began (a version the others had let go of is not among them).
    pub taken_back: u64,
    /// How many changes the peer's last answer showed that this machine had not taken when the round's pulls ended.
    pub behind: u64,
    /// The peer sends nothing until its person answers what it asks of them.
    pub peer_asks: bool,
    /// How many of this machine's own changes the peer did not hold when the round ended.
    pub unsent: u64,
    /// A membership entry is newly held beside the chain: it counts as none taken, and can still put a question to the person.
    pub set_aside: bool,
}

impl Round {
    fn new() -> Round {
        Round { ended: Ended::Synced, entries_taken: 0, entries_given: 0, keys_taken: 0, reissued: 0, pulled: 0, kept_local: 0, conflicts: 0, pushed: 0, refused: Vec::new(), skewed: Vec::new(), rewound: false, taken_back: 0, behind: 0, peer_asks: false, unsent: 0, set_aside: false }
    }

    fn end(mut self, ended: Ended) -> Round {
        self.ended = ended;
        self
    }

    fn refuse(&mut self, why: &Refused) {
        let name = match why {
            Refused::UnknownCollection => "unknown_collection",
            Refused::UnknownOrigin => "unknown_origin",
            Refused::Bad(_) => "bad_record",
            Refused::Epoch { .. } => "epoch",
            Refused::Skew(_) => "skew",
            Refused::Gap { .. } => "gap",
            Refused::Rollback => "rollback",
            Refused::Fork { .. } => "fork",
            Refused::Held => "held",
            Refused::Floor { .. } => "floor",
            Refused::Capped { .. } => "capped",
        };
        if !self.refused.iter().any(|r| r == name) {
            self.refused.push(name.to_string());
        }
    }

    fn dated_ahead(&mut self, origin: &str) {
        if !self.skewed.iter().any(|m| m == origin) {
            self.skewed.push(origin.to_string());
        }
    }

    /// Whether anything changed on either side.
    pub fn changed(&self) -> bool {
        self.set_aside || self.entries_taken + self.entries_given + self.keys_taken + self.reissued + self.pulled + self.kept_local + self.conflicts + self.pushed > 0
    }
}

pub(super) fn stop(e: CallError) -> Ended {
    match e {
        CallError::Unreachable(why) => Ended::Unreachable(why),
        CallError::Refused(code) if [OpError::NotActive.code(), OpError::Locked.code(), OpError::Paused.code()].contains(&code.as_str()) => Ended::PeerIdle,
        CallError::Refused(code) if code == OpError::NotMember.code() => Ended::NotAMemberThere,
        // The peer's door did not let this machine's agent in yet (it has not heard of the agent, or has not judged its install): asked again
        // later, as a peer that is not ready, and not read as something the peer sent.
        CallError::Refused(code) if ["unknown_sender", "unverified_sender", "needs_certificate", "install_not_trusted"].contains(&code.as_str()) => Ended::PeerIdle,
        CallError::Refused(code) => Ended::Distrusted(format!("the peer refused: {code}")),
    }
}

/// What `peer` says it holds of `collection`, none where it leaves this machine out. A peer that settles the member list
/// by other [`RULES`] is not synced with.
fn held_by<P: PeerCalls>(peer: &mut P, collection: &str) -> Result<Option<Held>, Ended> {
    match peer.hello(&[collection.to_string()]).map_err(stop)?.into_iter().find(|h| h.collection == collection) {
        Some(held) if held.rules != RULES => Err(Ended::Distrusted("the peer settles the member list by other rules".to_string())),
        held => Ok(held),
    }
}

fn db(e: impl std::fmt::Display) -> Ended {
    Ended::Failed(e.to_string())
}

/// The machine that signed this machine's removal, when the chain removes it.
fn removed_by(entries: &[Entry], me: &str) -> Option<String> {
    put_out_at(entries, me).map(|at| entries[at].signer.clone())
}

/// [`Session::with`], its failure as the end of the round. No step is taken once this install has lost the computer's
/// lock: another install may be writing by then.
fn lent<S: Session, R>(s: &mut S, f: impl FnOnce(&mut Ctx) -> R) -> Result<R, Ended> {
    s.with(|ctx| ctx.active.then(|| f(ctx))).map_err(Ended::Failed)?.ok_or(Ended::NotActive)
}

/// The highest sequence this machine holds of its own records.
fn own_held<S: Session>(s: &mut S, collection: &str) -> Result<u64, Ended> {
    lent(s, |ctx| log::own_held(ctx.conn, collection, ctx.me.id))?.map_err(db)
}

/// How many of this machine's own records it holds above the sequence `above`.
fn own_taken<S: Session>(s: &mut S, collection: &str, above: u64) -> Result<u64, Ended> {
    lent(s, |ctx| log::own_taken(ctx.conn, collection, ctx.me.id, above))?.map_err(db)
}

/// Holds this machine's writes to the collection while `theirs` (a peer's vector) has more of its own records than it does, and lets
/// them go once it holds as many as any peer has shown (`log::settle_hold`). Whether this peer has more.
fn settle_hold<S: Session>(s: &mut S, collection: &str, theirs: &log::Vector) -> Result<bool, Ended> {
    lent(s, |ctx| log::settle_hold(ctx.conn, collection, ctx.me.id, theirs, ctx.now_ms))?.map_err(db)
}

fn is_member(ctx: &Ctx, collection: &str) -> bool {
    ctx.chains.get(collection).and_then(|c| c.state(collection).ok()).is_some_and(|s| s.members.get(ctx.me.id).is_some_and(|m| m.kind == Kind::Machine))
}

/// Whether an entry is held beside `chain` that was not among `before`.
fn newly_aside(before: &[Entry], chain: &Chain) -> bool {
    chain.side().any(|e| !before.contains(e))
}

fn taken_count(taken: &[Result<Taken, MemberError>]) -> usize {
    taken.iter().filter(|t| matches!(t, Ok(Taken::Extended | Taken::Replaced(_)))).count()
}

/// What to say to the peer next, read from this machine's state.
struct Ask {
    have: u64,
    offered: Vec<Entry>,
    beside: Vec<Entry>,
    /// Only the end of a long chain was asked for, so an entry may follow one that is not held.
    windowed: bool,
}

/// Learns the membership entries each side lacks. A removal of this machine ends the round.
fn exchange_members<S: Session, P: PeerCalls>(s: &mut S, peer: &mut P, collection: &str, mut peer_n: u64, mut peer_head: Option<String>, mut left_out: bool, out: &mut Round) -> Result<(), Ended> {
    for _ in 0..MAX_MEMBER_ASKS {
        let ask = lent(s, |ctx| {
            let chain = ctx.chains.get(collection).ok_or(Ended::NotHere)?;
            let len = chain.entries.len();
            // The chains are the same only when they are as long as each other with the same head, or the peer says nothing
            // of its head. When the heads are known to differ, the peer may hold a different entry anywhere the chains
            // differ (a fork that one side has since gone on from), so each side is given the other's chain from half the
            // cap back from where the shorter ends: held entries are only duplicates, and a fork is settled where it is. Later
            // asks (the head is no longer known) go on from where the peer is.
            let same = peer_n as usize == len && chain.entries.last().map(Entry::hash) == peer_head;
            let divergent = !same && peer_head.is_some();
            let start = (len.min(peer_n as usize)).saturating_sub(ops::MAX_ENTRIES / 2);
            let (have, skip) = if divergent { (start, start) } else { (len, peer_n as usize) };
            // A machine the peer leaves out may hold an entry that lost its place, which nothing after its own length
            // would join on to: it asks from as far back, and offers nothing.
            let back = len.saturating_sub(ops::MAX_ENTRIES / 2);
            let (have, skip, windowed) = if left_out { (back, len, back > 0) } else { (have, skip, divergent && start > 0) };
            let beside = if left_out { Vec::new() } else { chain.beside() };
            let offered = chain.entries.iter().skip(skip).take(ops::MAX_ENTRIES).cloned().collect();
            Ok::<_, Ended>(Ask { have: have as u64, offered, beside, windowed })
        })??;
        peer_head = None;
        left_out = false;
        let windowed = ask.windowed;
        let ans = peer.members(&MembersReq { collection: collection.to_string(), have_n: ask.have, offered: ask.offered, beside: ask.beside, own_removal: false }).map_err(stop)?;
        if ans.entries.len() > ops::MAX_ENTRIES || ans.beside.len() > MAX_HELD + 1 {
            return Err(Ended::Distrusted("a membership answer over the cap".into()));
        }
        out.entries_given += taken_count(&ans.taken);
        let (took, grew, aside, now, removed, unsound) = lent(s, |ctx| {
            let chain = ctx.chains.get_mut(collection).ok_or(Ended::NotHere)?;
            let before = chain.beside();
            let long = chain.entries.len();
            let mut taken: Vec<Result<Taken, MemberError>> = Vec::new();
            let mut unsound = None;
            let mut lost = Vec::new();
            for entry in ans.entries.iter().cloned() {
                let epochs = ops::removals_before(chain);
                match chain.take(collection, ctx.me.id, entry) {
                    Ok(t) => {
                        lost.extend(ops::lost_removals(chain, collection, &epochs, &Ok(t.clone())));
                        taken.push(Ok(t));
                    }
                    // An entry on a branch that loses is a result, as `ops::members` records it. So is one that follows no entry
                    // held, when only the end of a long chain was asked for: its start is not here to join to.
                    Err(MemberError::ForkLost) => taken.push(Err(MemberError::ForkLost)),
                    Err(MemberError::DoesNotExtend) if windowed => taken.push(Err(MemberError::DoesNotExtend)),
                    Err(e) => {
                        unsound = Some(e);
                        break;
                    }
                }
            }
            // What the peer holds beside its chain is taken where it can be.
            for entry in ans.beside.iter().cloned() {
                let epochs = ops::removals_before(chain);
                let t = chain.take(collection, ctx.me.id, entry);
                lost.extend(ops::lost_removals(chain, collection, &epochs, &t));
                // One that changes the chain counts as any other: the pane is told of what was learned.
                taken.push(t);
            }
            let aside = newly_aside(&before, chain);
            let grew = chain.entries.len() > long;
            // What was taken before an entry that does not verify is stored as it is for any other.
            ops::store_taken(ctx.conn, ctx.keys, &ctx.me, collection, chain, &lost).map_err(|e| Ended::Failed(format!("{e:?}")))?;
            let removed = if is_member(ctx, collection) { None } else { Some(removed_by(&ctx.chains[collection].entries, ctx.me.id).unwrap_or_default()) };
            Ok((taken_count(&taken), grew, aside, ctx.chains[collection].entries.len() as u64, removed, unsound))
        })??;
        out.entries_taken += took;
        out.set_aside |= aside;
        if let Some(e) = unsound {
            return Err(Ended::Distrusted(format!("a membership entry that does not verify: {e:?}")));
        }
        if let Some(by) = removed {
            return Err(Ended::Removed { by });
        }
        // Another ask only when the peer has more of its chain than it sent and this machine advanced: two that disagree
        // send each other entries that change nothing, and asking again would bring the same ones.
        if ans.entries.is_empty() || now >= ans.n || !(grew || took > 0) {
            break;
        }
        peer_n = peer_n.max(now.min(ans.n));
    }
    Ok(())
}

/// Takes the keys of epochs this machine lacks.
fn take_keys<S: Session, P: PeerCalls>(s: &mut S, peer: &mut P, collection: &str, out: &mut Round) -> Result<(), Ended> {
    let have = lent(s, |ctx| {
        let epoch = ctx.chains.get(collection).and_then(|c| c.state(collection).ok()).map_or(0, |st| st.epoch);
        let have = ctx.keys.held(collection);
        if (0..=epoch).all(|e| have.contains(&e)) {
            None
        } else {
            Some(have)
        }
    })?;
    let Some(have) = have else { return Ok(()) };
    let ans = peer.keys(&KeysReq { collection: collection.to_string(), have }).map_err(stop)?;
    if ans.keys.len() > ops::MAX_KEY_EPOCHS {
        return Err(Ended::Distrusted("a key answer over the cap".into()));
    }
    out.keys_taken += lent(s, |ctx| ops::accept_keys(ctx, collection, &ans))?;
    Ok(())
}

/// Settles the records a change of the membership chain moved in or out of the key epochs' ends (a write stored as void
/// under a removal that lost a fork, say): the chain changes in the exchange of entries, before anything is pulled.
fn settle_voids<S: Session>(s: &mut S, collection: &str, source: &dyn AdapterSource, out: &mut Round) -> Result<(), Ended> {
    let moved = lent(s, |ctx| source.using(ctx.conn, |adapter| log::recheck(ctx.conn, collection, ctx.me.id, adapter)))?.map_err(db)?;
    out.pulled += moved;
    Ok(())
}

/// Writes again, at the collection's current key epoch, what this machine wrote after the others had stopped at an
/// older one (a removal cut it off): the peer would refuse it as it stands. Not while the removal is still contested, and
/// not before the key of the new epoch has arrived: the next round does it. Only what is still the record's state, so a
/// later write of another machine is not written over.
fn reissue<S: Session>(s: &mut S, collection: &str, out: &mut Round) -> Result<(), Ended> {
    let done = lent(s, |ctx| {
        if !ops::may_seal(ctx, collection) {
            return Ok(0);
        }
        let ring = ctx.keys.ring(collection);
        let mut signer = Signer { machine: ctx.me.id, private: ctx.me.private, clock: &mut *ctx.clock };
        ops::reissue(ctx.conn, &mut signer, &ring, collection, ctx.now_ms)
    })?;
    match done {
        Ok(n) => out.reissued += n,
        Err(SyncError::Db(e)) => return Err(db(e)),
        Err(_) => {}
    }
    Ok(())
}

/// A machine that was away longer than removals are kept looks at everything the peer holds, applying none of it, before it
/// sends anything, and lists what the peers had and no longer do (`away`). A look that did not reach the end is made again.
fn look_if_away<S: Session, P: PeerCalls>(s: &mut S, peer: &mut P, collection: &str, have: &Vector, source: &dyn AdapterSource) -> Result<(), Ended> {
    if !lent(s, |ctx| away::is_away(ctx.conn, collection, ctx.now_ms))?.map_err(db)? {
        return Ok(());
    }
    let mut theirs = away::Theirs::default();
    for _ in 0..MAX_BATCHES {
        let req = PullReq { collection: collection.to_string(), vector: theirs.asked.clone(), limit: ops::MAX_BATCH_RECORDS, compare: true };
        let ans = peer.pull(&req).map_err(stop)?;
        ops::check_pull_answer(&ans, req.limit).map_err(|_| Ended::Distrusted("a pull answer over the cap".into()))?;
        let moved = lent(s, |ctx| theirs.read(ctx.conn, collection, &ans))?.map_err(db)?;
        if !ans.more {
            lent(s, |ctx| {
                let conn = ctx.conn;
                source.using(conn, |adapter| away::list_missing(conn, collection, &theirs, have, |record| adapter.asks_about(record), ctx.now_ms))
            })?
            .map_err(db)?;
            break;
        }
        if !moved {
            break;
        }
    }
    Ok(())
}

/// Pulls and applies, batch by batch, until the peer has no more or a batch changes nothing.
fn pull_all<S: Session, P: PeerCalls>(s: &mut S, peer: &mut P, collection: &str, source: &dyn AdapterSource, out: &mut Round) -> Result<(), Ended> {
    // Whether anything of this pull was refused, on any page.
    let mut refused = false;
    for _ in 0..MAX_BATCHES {
        let before = lent(s, |ctx| log::vector(ctx.conn, collection))?.map_err(db)?;
        let req = PullReq { collection: collection.to_string(), vector: before.clone(), limit: ops::MAX_BATCH_RECORDS, compare: false };
        let ans = peer.pull(&req).map_err(stop)?;
        ops::check_pull_answer(&ans, req.limit).map_err(|_| Ended::Distrusted("a pull answer over the cap".into()))?;
        out.peer_asks |= ans.asking;
        let (after, stalled) = lent(s, |ctx| {
            let state = ctx.chains.get(collection).and_then(|c| c.state(collection).ok()).ok_or(Ended::NotHere)?;
            let pins = state.pins();
            let mut stalled = false;
            let conn = ctx.conn;
            // The floors the peer states are used only as far as the records it sends (and what is held) reach.
            let claims = floor::check_claims(conn, collection, &ans.records, &ans.floors, ans.floor_proof.as_ref(), &pins, ctx.me.id, ctx.me.private, ctx.now_ms).map_err(db)?;
            for origin in &claims.inflated {
                refused = true;
                out.refuse(&Refused::Floor { origin: origin.clone() });
            }
            source.using(conn, |adapter| {
                for (i, rec) in ans.records.iter().enumerate() {
                    // Only the collection asked about: its members' pins say nothing of another collection's.
                    if rec.header.collection != collection {
                        refused = true;
                        out.refuse(&Refused::UnknownCollection);
                        continue;
                    }
                    match aside::apply_in_batch(conn, rec, &ans.records[i + 1..], &pins, ctx.clock, ctx.now_ms, adapter, &claims.usable) {
                        Ok(outcome @ (Outcome::Applied | Outcome::KeptLocal | Outcome::Conflict)) => {
                            match outcome {
                                Outcome::Applied => out.pulled += 1,
                                Outcome::KeptLocal => out.kept_local += 1,
                                _ => out.conflicts += 1,
                            }
                            // The peer has the record after all: nothing to ask about.
                            away::resolve(conn, collection, &rec.header.record).map_err(db)?;
                        }
                        Ok(Outcome::Duplicate | Outcome::Void) => {}
                        Err(SyncError::Refused(why)) => {
                            refused = true;
                            out.refuse(&why);
                            if matches!(why, Refused::Skew(_)) {
                                out.dated_ahead(&rec.header.origin);
                            }
                            // A skipped sequence or an epoch not reached yet: what follows from that origin would be
                            // refused the same way, so the round leaves it for the next one.
                            stalled |= matches!(why, Refused::Gap { .. } | Refused::Epoch { .. });
                        }
                        Err(SyncError::Db(e)) => return Err(db(e)),
                        Err(SyncError::Seal(e)) => return Err(Ended::Failed(e)),
                    }
                }
                // This machine is the only writer of its own origin: once the last page has brought its records back, it goes on
                // from what the others hold of it, whatever they have let go of. Not after a refusal, on this page or an earlier one.
                if let (false, false, Some(own)) = (ans.more, refused, claims.own) {
                    floor::raise_floor(conn, collection, ctx.me.id, own).map_err(db)?;
                }
                Ok((log::vector(conn, collection).map_err(db)?, stalled))
            })
        })??;
        if !ans.more || after == before || stalled {
            break;
        }
    }
    Ok(())
}

/// Lets go of what every other member has said it holds and no record needs any more (see `floor`).
fn sweep<S: Session>(s: &mut S, collection: &str) -> Result<(), Ended> {
    lent(s, |ctx| -> rusqlite::Result<usize> {
        let Some(state) = ctx.chains.get(collection).and_then(|c| c.state(collection).ok()) else { return Ok(0) };
        let others: Vec<String> = state.members.values().filter(|m| m.kind == Kind::Machine && m.id != ctx.me.id).map(|m| m.id.clone()).collect();
        floor::compact(ctx.conn, collection, &others, ctx.now_ms)
    })?
    .map_err(db)?;
    Ok(())
}

/// The next batch for the machine `to`, which holds `theirs`, and whether its last record is only there to show that this
/// machine's clock was put back (`aside::proof`). The batch states the floors and the proof a pull answer would
/// (`floor::floors_for`), so rows past a hole are taken by push too. A peer that does not say which machine it is takes
/// neither, and is sent only what follows on from what it holds.
fn next_push(ctx: &mut Ctx, collection: &str, theirs: &log::Vector, to: &str) -> Result<(PushReq, bool), Ended> {
    let mut records = log::since(ctx.conn, collection, theirs, ops::MAX_BATCH_RECORDS + 1).map_err(db)?;
    let mut more = records.len() > ops::MAX_BATCH_RECORDS;
    records.truncate(ops::MAX_BATCH_RECORDS);
    if to.is_empty() {
        floor::keep_contiguous(ctx.conn, collection, &mut records, theirs).map_err(db)?;
    }
    more |= ops::cap_bytes(&mut records);
    let clock_proof = aside::proof(ctx.conn, collection, ctx.me.id, &records).map_err(db)?;
    let proof = clock_proof.is_some();
    if let Some(record) = clock_proof {
        records.push(record);
        // Room for it is made before it, from the end: what is left out comes in the next batch.
        while records.len() > 2 && !ops::within_caps(&records) {
            records.remove(records.len() - 2);
            more = true;
        }
    }
    let (floors, floor_proof) = if to.is_empty() {
        Default::default()
    } else {
        floor::floors_for(ctx.conn, collection, &records[..records.len() - usize::from(proof)], to).map_err(db)?
    };
    Ok((PushReq { collection: collection.to_string(), records, floors, floor_proof, more, refused_before: false }, proof))
}

/// Writes again what the peer refused as dated ahead, where this machine's clock says so too (`aside::restamp`): the peer
/// holds `peer_has` of this machine's records. Whether anything was set aside. Not while nothing may be sealed.
fn write_again<S: Session>(s: &mut S, collection: &str, peer_has: u64, out: &mut Round) -> Result<bool, Ended> {
    let done = lent(s, |ctx| {
        if !ops::may_seal(ctx, collection) {
            return Ok(0);
        }
        let ring = ctx.keys.ring(collection);
        let mut signer = Signer { machine: ctx.me.id, private: ctx.me.private, clock: &mut *ctx.clock };
        aside::restamp(ctx.conn, &mut signer, &ring, collection, peer_has, ctx.now_ms)
    })?;
    match done {
        Ok(n) => {
            out.reissued += n;
            Ok(n > 0)
        }
        Err(SyncError::Db(e)) => Err(db(e)),
        Err(_) => Ok(false),
    }
}

/// Pushes what the peer lacks, batch by batch, until it holds all of it or a batch moves nothing.
fn push_all<S: Session, P: PeerCalls>(s: &mut S, peer: &mut P, collection: &str, to: &str, mut theirs: log::Vector, out: &mut Round) -> Result<log::Vector, Ended> {
    let me = lent(s, |ctx| ctx.me.id.to_string())?;
    let mut written_again = false;
    let mut refused_before = false;
    for _ in 0..MAX_BATCHES {
        let (mut req, proof) = lent(s, |ctx| next_push(ctx, collection, &theirs, to))??;
        req.refused_before = refused_before;
        if req.records.is_empty() {
            break;
        }
        let ans = peer.push(&req).map_err(stop)?;
        let records = req.records;
        if ans.results.len() != records.len() {
            return Err(Ended::Distrusted("a push answer that does not match the request".into()));
        }
        let mut refusals = Vec::new();
        // Whether one of them is not made good by writing this machine's own records again.
        let mut stays_refused = false;
        // The proof's own answer (the last) says nothing: it is out of sequence on purpose.
        for (rec, result) in records.iter().zip(&ans.results).take(records.len() - usize::from(proof)) {
            match result {
                Ok(Outcome::Applied | Outcome::KeptLocal | Outcome::Conflict) => out.pushed += 1,
                Ok(Outcome::Duplicate | Outcome::Void) => {}
                Err(why) => {
                    if matches!(why, Refused::Skew(_)) {
                        out.dated_ahead(&rec.header.origin);
                    }
                    stays_refused |= !(matches!(why, Refused::Skew(_)) && rec.header.origin == me);
                    refusals.push(why);
                }
            }
        }
        // Once a round: what was refused for its date is written again, and these refusals are not the round's last word.
        if !written_again && refusals.iter().any(|why| matches!(why, Refused::Skew(_))) {
            let peer_has = ans.vector.get(&me).copied().unwrap_or(0);
            written_again = write_again(s, collection, peer_has, out)?;
            if written_again {
                refused_before |= stays_refused;
                theirs = ans.vector;
                continue;
            }
        }
        refused_before |= !refusals.is_empty();
        for why in refusals {
            out.refuse(why);
        }
        let moved = ans.vector != theirs;
        theirs = ans.vector;
        if !moved {
            break;
        }
    }
    Ok(theirs)
}

/// How many of this machine's own changes the peer (`theirs`) does not hold.
fn unsent<S: Session>(s: &mut S, collection: &str, theirs: &Vector) -> Result<u64, Ended> {
    lent(s, |ctx| {
        let me = ctx.me.id.to_string();
        log::vector(ctx.conn, collection).map(|mine| mine.get(&me).copied().unwrap_or(0).saturating_sub(theirs.get(&me).copied().unwrap_or(0)))
    })?
    .map_err(db)
}

/// How many changes the peer showed (`theirs`) that this machine does not hold now.
fn behind_by<S: Session>(s: &mut S, collection: &str, theirs: &Vector) -> Result<u64, Ended> {
    let mine = lent(s, |ctx| log::vector(ctx.conn, collection))?.map_err(db)?;
    Ok(theirs.iter().map(|(origin, n)| n.saturating_sub(mine.get(origin).copied().unwrap_or(0))).sum())
}

/// Tells a machine this machine removed, and that may not know yet, that it was: the membership entries it lacks, the removal among them, are
/// offered to it as any member's are, so it reads removed now and not at its next round of its own. Nothing else is exchanged: no record is
/// pulled or pushed, and no key is given. A machine that already knows is offered nothing new, which ends the same. One that no longer names
/// the collection to this machine may have removed it, apart: it is asked for that removal and nothing else.
pub fn tell_removed<S: Session, P: PeerCalls>(s: &mut S, peer: &mut P, collection: &str) -> Round {
    let mut out = Round::new();
    let start = lent(s, |ctx| if !ctx.active { Err(Ended::NotActive) } else if !is_member(ctx, collection) { Err(Ended::NotHere) } else { Ok(()) }).and_then(|r| r);
    if let Err(ended) = start {
        return out.end(ended);
    }
    let held = match held_by(peer, collection) {
        Ok(held) => held,
        Err(ended) => return out.end(ended),
    };
    let Some(held) = held else {
        return match take_own_removal(s, peer, collection, &mut out) {
            Ok(()) => out,
            Err(ended) => out.end(ended),
        };
    };
    match exchange_members(s, peer, collection, held.n, held.head, false, &mut out) {
        Ok(()) => out,
        Err(ended) => out.end(ended),
    }
}

/// Whether `peer` names `collection` to this machine now: it holds it and has not left this machine out. Nothing else is asked.
pub fn still_names<P: PeerCalls>(peer: &mut P, collection: &str) -> bool {
    matches!(held_by(peer, collection), Ok(Some(_)))
}

/// Asks a peer for its removal of this machine, and takes it: only an entry that names this machine, verified as any other.
fn take_own_removal<S: Session, P: PeerCalls>(s: &mut S, peer: &mut P, collection: &str, out: &mut Round) -> Result<(), Ended> {
    let have_n = lent(s, |ctx| ctx.chains.get(collection).map(|c| c.entries.len() as u64).ok_or(Ended::NotHere))??;
    let ask = MembersReq { collection: collection.to_string(), have_n, offered: Vec::new(), beside: Vec::new(), own_removal: true };
    let ans = peer.members(&ask).map_err(stop)?;
    let (took, aside) = lent(s, |ctx| {
        let me = ctx.me.id;
        let chain = ctx.chains.get_mut(collection).ok_or(Ended::NotHere)?;
        let before = chain.beside();
        let (mut taken, mut lost) = (Vec::new(), Vec::new());
        if let Some(entry) = ans.entries.into_iter().find(|e| e.change.puts_out().contains(&me)) {
            let epochs = ops::removals_before(chain);
            let t = chain.take(collection, me, entry);
            lost.extend(ops::lost_removals(chain, collection, &epochs, &t));
            taken.push(t);
        }
        let aside = newly_aside(&before, chain);
        ops::store_taken(ctx.conn, ctx.keys, &ctx.me, collection, chain, &lost).map_err(|e| Ended::Failed(format!("{e:?}")))?;
        Ok::<_, Ended>((taken_count(&taken), aside))
    })??;
    out.entries_taken += took;
    out.set_aside |= aside;
    Ok(())
}

/// One round with one peer for one collection.
pub fn sync_collection<S: Session, P: PeerCalls>(s: &mut S, peer: &mut P, collection: &str, source: &dyn AdapterSource) -> Round {
    let mut out = Round::new();
    let start = lent(s, |ctx| {
        if !ctx.active {
            Err(Ended::NotActive)
        } else if !is_member(ctx, collection) {
            Err(Ended::NotHere)
        } else {
            Ok(ctx.chains[collection].entries.len() as u64)
        }
    })
    .and_then(|r| r);
    let mine = match start {
        Ok(n) => n,
        Err(ended) => return out.end(ended),
    };
    let held = match held_by(peer, collection) {
        Ok(held) => held,
        Err(ended) => return out.end(ended),
    };
    let Some(held) = held else {
        // The peer leaves this machine out of what it answers, which is also how it answers a machine it removed. A
        // former member may still ask for the membership entries up to its own removal, so ask: that is how a removed
        // machine learns it was, and by whom.
        return match exchange_members(s, peer, collection, mine, None, true, &mut out) {
            // Only what the peer's refusal says is "not a member there"; any other end is what happened.
            Ok(()) | Err(Ended::NotAMemberThere) => out.end(Ended::NotAMemberThere),
            Err(ended) => out.end(ended),
        };
    };
    // A peer that holds more of this machine's own records than it does: this machine's writes to the collection wait until it has
    // taken them back (a write now would reuse a sequence the peers hold).
    let held_before = match own_held(s, collection) {
        Ok(n) => n,
        Err(ended) => return out.end(ended),
    };
    out.rewound = match settle_hold(s, collection, &held.vector) {
        Ok(rewound) => rewound,
        Err(ended) => return out.end(ended),
    };
    let steps = (|| {
        exchange_members(s, peer, collection, held.n, held.head.clone(), false, &mut out)?;
        // A removal this machine signed that lost its place is signed again, and offered to this peer at once.
        if lent(s, |ctx| ops::redo_removals(ctx, collection))?.map_err(|e| Ended::Failed(e.code().to_string()))? > 0 {
            exchange_members(s, peer, collection, held.n, held.head.clone(), false, &mut out)?;
        }
        if lent(s, |ctx| ops::round_waits(ctx, collection))? {
            return Err(Ended::Paused);
        }
        take_keys(s, peer, collection, &mut out)?;
        // What was held back for a removal goes out once that stands and its key is here.
        lent(s, |ctx| super::reseal::settle(ctx, collection))?.map_err(|e| Ended::Failed(e.code().to_string()))?;
        settle_voids(s, collection, source, &mut out)?;
        look_if_away(s, peer, collection, &held.vector, source)?;
        pull_all(s, peer, collection, source, &mut out)?;
        // What a peer holds back until its person answers is not still to come.
        out.behind = if out.peer_asks { 0 } else { behind_by(s, collection, &held.vector)? };
        // What the peer held of this machine's own records is taken now: its writes are let go again when none is left to take.
        settle_hold(s, collection, &held.vector)?;
        if out.rewound {
            out.taken_back = own_taken(s, collection, held_before)?;
        }
        // After the pull: what the others wrote to the same record meanwhile is then in its state, and a write this
        // machine made that it no longer is the state of is not written again over it.
        // Nothing is sent while a look after being away is not finished, or its person has not answered.
        let mut theirs = held.vector.clone();
        if !lent(s, |ctx| away::holds(ctx.conn, collection, ctx.now_ms))?.map_err(db)? {
            reissue(s, collection, &mut out)?;
            theirs = push_all(s, peer, collection, &held.machine, theirs, &mut out)?;
        }
        out.unsent = unsent(s, collection, &theirs)?;
        sweep(s, collection)?;
        // A round that finished has brought every removal here. One that could not finish its look stays away.
        lent(s, |ctx| -> rusqlite::Result<()> {
            if !away::is_away(ctx.conn, collection, ctx.now_ms)? {
                away::contacted(ctx.conn, collection, ctx.now_ms)?;
            }
            Ok(())
        })?
        .map_err(db)
    })();
    match steps {
        Ok(()) => out,
        Err(ended) => out.end(ended),
    }
}

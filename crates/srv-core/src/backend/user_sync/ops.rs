// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The bodies of the `sync.*` ops as pure functions (SPEC_USER_DATA_SYNC_LAYER §3.1, §4): `hello`, `pull`, `push`,
//! `members` and `join`, over the log, the membership chains and the caller's proven machine id. Nothing here opens a
//! connection or sends anything: a request comes in, an answer goes out, and what a function may touch is what
//! [`Ctx`] hands it. The transport (the remote-ops route on the LAN) is wired to these separately.
//!
//! Every op starts with the same two checks: this install holds the computer's sync lock (otherwise it answers
//! nothing), and the caller is a current member of the collection it names (a stranger, and a collection this
//! machine does not hold, get the same refusal). Both answers are capped: at the handler on the way out, and by
//! [`check_pull_answer`] on the way in.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::adapter::Adapter;
use super::aside;
use super::away;
use super::chain_store;
use super::floor;
use super::hlc::Clock;
use super::log::{self, Outcome, Refused, Signer, SyncError, Vector};
use super::members::{put_out_at, Chain, Change, Entry, Kind, MemberError, Policy, State, Subject, Taken, RULES};
use super::record::{FloorProof, Record, MAX_RECORD_BYTES};
use super::reseal::Lost;
use super::resolve::{chain_without, MAX_HELD};
use super::seal::{self, KeyRing};

/// Most collections one `hello` may ask about, and most origins one vector may name.
pub const MAX_NAMES: usize = 64;
/// Most records in one `pull` answer or `push` request.
pub const MAX_BATCH_RECORDS: usize = 200;
/// Most bytes in one batch, counting each record's body and a fixed amount for its header. One record larger than
/// this goes alone (up to `MAX_RECORD_BYTES`).
pub const MAX_BATCH_BYTES: usize = 256 * 1024;
/// Most entries of a membership chain one answer carries; a longer chain is not served until it is compacted.
#[cfg(not(test))]
pub const MAX_ENTRIES: usize = 256;
/// Small under test, so a chain over it is built with a few entries.
#[cfg(test)]
pub const MAX_ENTRIES: usize = 16;
/// Most join requests one collection keeps waiting for a person.
pub const MAX_PENDING: usize = 16;
/// How long a join waits for a person before it is dropped (the machine asks again).
pub const PENDING_TTL_MS: i64 = 24 * 60 * 60 * 1000;
/// Kinds of collection whose joins may go ahead without a person confirming, when the caller is proven (the account, or a
/// pairing as the person's own machine: never a pin's age).
pub const AUTO_JOIN_KINDS: [&str; 2] = ["kanban", "vault"];
/// The kinds that hold secrets: a machine proven only by the account's directory waits for a person on a member, as any other join does.
pub const PAIRED_ONLY_KINDS: [&str; 1] = ["vault"];

/// The most bytes of JSON params a sync op takes: a batch at its largest as base64, its headers, and what is around
/// them. A record too large for a push is pulled by the peer instead (an answer is not held to this).
pub const MAX_WIRE_BYTES: usize = MAX_BATCH_BYTES / 3 * 4 + MAX_BATCH_RECORDS * 1024 + 64 * 1024;

const HEADER_WEIGHT: usize = 512;

/// Why an op did not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpError {
    /// This install does not hold the computer's sync lock.
    NotActive,
    /// The caller is not a member of the collection, or this machine does not hold it.
    NotMember,
    /// This machine has not read its Vault key yet: it cannot serve a Vault's collection until it has. Not a removal: the caller asks again later.
    Locked,
    /// A request or an answer over a cap.
    TooBig,
    /// A request that is not what it says (a join for another machine, an entry that does not sign or extend).
    Bad,
    /// A member was added but no key could be sealed to it: nothing was done.
    NoKey,
    /// A question about the members waits for a person here: no record moves and no key is given until it is answered.
    Paused,
    Db(String),
}

impl OpError {
    /// The code an op's refusal carries to the asker.
    pub fn code(&self) -> &'static str {
        match self {
            OpError::NotActive => "not_active",
            OpError::NotMember => "not_member",
            OpError::Locked => "locked",
            OpError::TooBig => "too_big",
            OpError::Bad => "bad_request",
            OpError::NoKey => "no_key",
            OpError::Paused => "paused",
            OpError::Db(_) => "failed",
        }
    }
}

impl From<rusqlite::Error> for OpError {
    fn from(e: rusqlite::Error) -> Self {
        OpError::Db(e.to_string())
    }
}

/// This machine as a member: its id and its signing key's seed (held only while it holds the lock).
pub struct Me<'a> {
    pub id: &'a str,
    pub private: &'a [u8; 32],
}

/// Whether a machine asking to join is proven enough for a join without a person: the account's directory lists its
/// install, or it was paired as the person's own machine (never a pin's age). The transport supplies it.
pub trait Proof {
    fn auto_proven(&self, machine: &str) -> bool;
    /// Whether the machine was paired as the person's own (not only listed in the account's directory).
    fn paired(&self, machine: &str) -> bool;
}

/// What the transport proved of the machine on the other side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    Unproven,
    /// The account's directory lists its install.
    Account,
    /// It was paired as the person's own machine.
    Paired,
}

impl Trust {
    /// Whether it is proven to be the person's own at all.
    pub fn proves(self) -> bool {
        self != Trust::Unproven
    }
}

impl From<bool> for Trust {
    fn from(proven: bool) -> Trust {
        if proven {
            Trust::Paired
        } else {
            Trust::Unproven
        }
    }
}

/// Seals the collection's keys to a new member's box key: one sealed key for each epoch the member needs.
pub trait KeyDelivery {
    fn keys_for(&self, collection: &str, to: &Subject) -> Vec<(u32, String)>;
    /// Makes and keeps the key of an epoch before a change that starts it is signed: false if it could not be made.
    fn mint(&self, _collection: &str, _epoch: u32) -> bool {
        true
    }
    /// Opens keys another member sealed to this machine and keeps them: how many were taken.
    fn take(&self, _collection: &str, _keys: &[(u32, String)]) -> usize {
        0
    }
    /// Forgets the key this machine made for an epoch whose removal lost a fork to another entry.
    fn discard(&self, _collection: &str, _epoch: u32) {}
    /// The epochs this machine holds a key for.
    fn held(&self, _collection: &str) -> Vec<u32> {
        Vec::new()
    }
    /// The keys this machine holds for a collection, to open what it wrote at an older epoch and seal it again.
    fn ring(&self, _collection: &str) -> KeyRing {
        KeyRing::new()
    }
    /// Moves the key of an epoch whose removal lost a fork out of the epoch's place: it still opens what was sealed with
    /// it, and is neither sealed with nor given to anyone. False if it could not be kept.
    fn park(&self, _collection: &str, _epoch: u32) -> bool {
        true
    }
    /// Forgets the keys `park` kept.
    fn drop_parked(&self, _collection: &str) {}
}

/// A machine waiting for a person to confirm its join on this member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingJoin {
    pub collection: String,
    pub subject: Subject,
    pub asked_at: i64,
}

/// Everything an op may touch.
pub struct Ctx<'a> {
    pub conn: &'a Connection,
    pub chains: &'a mut BTreeMap<String, Chain>,
    pub clock: &'a mut Clock,
    pub pending: &'a mut Vec<PendingJoin>,
    pub me: Me<'a>,
    pub proof: &'a dyn Proof,
    pub keys: &'a dyn KeyDelivery,
    pub now_ms: i64,
    /// The longest chain this machine hands over (`MAX_ENTRIES` unless a caller sets less).
    pub chain_cap: usize,
    /// Whether this install holds the computer's sync lock right now.
    pub active: bool,
}

enum Standing {
    Current(State),
    /// Was a member and is not now: may learn how it was removed, and nothing else.
    Former,
    Stranger,
}

fn standing(ctx: &Ctx, collection: &str, caller: &str) -> Standing {
    let Some(chain) = ctx.chains.get(collection) else { return Standing::Stranger };
    let Ok(state) = chain.state(collection) else { return Standing::Stranger };
    if state.members.get(caller).is_some_and(|m| m.kind == Kind::Machine) {
        return Standing::Current(state);
    }
    let was = chain.entries.iter().any(|e| matches!(&e.change, Change::Found { member, .. } | Change::Add { member } if member.id == caller));
    if was {
        Standing::Former
    } else {
        Standing::Stranger
    }
}

fn gate(ctx: &Ctx) -> Result<(), OpError> {
    if ctx.active {
        Ok(())
    } else {
        Err(OpError::NotActive)
    }
}

/// The state of a collection whose current member the caller is: the check made before any op that reads or writes.
fn member(ctx: &Ctx, collection: &str, caller: &str) -> Result<State, OpError> {
    gate(ctx)?;
    match standing(ctx, collection, caller) {
        Standing::Current(state) => Ok(state),
        _ => Err(OpError::NotMember),
    }
}

/// The checks every op that reads or writes makes first (this install holds the lock, the caller is a current member),
/// for a caller that has more to look up before the op itself: nothing about a collection (its kind, whether this build
/// merges it) is told to a caller that fails them.
pub fn admit(ctx: &Ctx, collection: &str, caller: &str) -> Result<(), OpError> {
    member(ctx, collection, caller).map(|_| ())
}

fn weight(r: &Record) -> usize {
    r.body.len() + HEADER_WEIGHT
}

pub(super) fn within_caps(records: &[Record]) -> bool {
    let bytes: usize = records.iter().map(weight).sum();
    records.len() <= MAX_BATCH_RECORDS
        && (records.len() <= 1 || bytes <= MAX_BATCH_BYTES)
        && records.iter().all(|r| r.body.len() as u64 <= MAX_RECORD_BYTES)
}

/// What a machine holds of one collection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub collection: String,
    pub n: u64,
    pub head: Option<String>,
    pub epoch: u32,
    pub vector: Vector,
    /// The machine answering, so what is pushed to it can state the floors and the proof it needs (see `floor`). A version
    /// that does not say is pushed only what follows on from what it holds.
    #[serde(default)]
    pub machine: String,
    /// [`RULES`] as that machine has it. A version that says none is from before them.
    #[serde(default)]
    pub rules: u32,
}

/// Whether nothing of `collection` is to be sent, applied or given here ([`Verdict::paused`]): a person is asked, or a
/// removal is still owed.
pub fn paused(ctx: &Ctx, collection: &str) -> bool {
    ctx.chains.get(collection).is_some_and(|c| c.verdict(collection, ctx.me.id).paused())
}

/// Whether this machine has a removal of its own to sign again ([`redo_removals`]).
pub fn owed(ctx: &Ctx, collection: &str) -> bool {
    ctx.chains.get(collection).is_some_and(|c| !c.displaced_removals(collection, ctx.me.id).is_empty())
}

/// Whether a round of this machine's goes no further than the member list. A removal still owed does not stop one while
/// this machine is taking back what it wrote: it is signed only once that is done.
pub(super) fn round_waits(ctx: &Ctx, collection: &str) -> bool {
    let Some(verdict) = ctx.chains.get(collection).map(|c| c.verdict(collection, ctx.me.id)) else { return false };
    verdict.asks() || (!verdict.owed.is_empty() && !log::is_held(ctx.conn, collection).unwrap_or(false))
}

/// Refuses `caller` while the collection is paused. A machine whose removals alone are waited for is served all the same:
/// it may have records of its own to take back before it can sign. Not one that a removal which holds names
/// ([`Verdict::named`](super::resolve::Verdict::named)).
fn not_paused(ctx: &Ctx, collection: &str, caller: &str) -> Result<(), OpError> {
    let Some(chain) = ctx.chains.get(collection) else { return Ok(()) };
    let verdict = chain.verdict(collection, ctx.me.id);
    let waited_for = !verdict.asks() && !verdict.named.contains(caller) && verdict.owed.values().all(|by| by.contains(caller) && !by.contains(ctx.me.id));
    if verdict.paused() && !waited_for {
        return Err(OpError::Paused);
    }
    Ok(())
}

/// `sync.hello`: for each named collection the caller is a member of, the chain position, the key epoch and what this
/// machine holds. A collection the caller is not a member of is left out, as if it did not exist.
pub fn hello(ctx: &Ctx, caller: &str, collections: &[String]) -> Result<Vec<Held>, OpError> {
    gate(ctx)?;
    if collections.len() > MAX_NAMES {
        return Err(OpError::TooBig);
    }
    let mut out = Vec::new();
    for c in collections {
        if let Standing::Current(state) = standing(ctx, c, caller) {
            out.push(Held { collection: c.clone(), n: state.n, head: state.head.clone(), epoch: state.epoch, vector: log::vector(ctx.conn, c)?, machine: ctx.me.id.to_string(), rules: RULES });
        }
    }
    Ok(out)
}

/// A collection this machine would take the caller into at once, were it to ask.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offered {
    pub collection: String,
    pub kind: String,
}

/// `sync.offers`: the collections of a kind that joins without a person, which this machine is a member of, and the caller
/// is not. Only for a caller that is proven to be the person's own machine: to any other, the answer is empty, as if there
/// were none. A machine that was a member and was removed is not offered the collection again.
pub fn offers(ctx: &Ctx, caller: &str) -> Result<Vec<Offered>, OpError> {
    gate(ctx)?;
    if !ctx.proof.auto_proven(caller) {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for (collection, chain) in ctx.chains.iter() {
        let Ok(state) = chain.state(collection) else { continue };
        if state.policy != Policy::AutoProven || !state.members.get(ctx.me.id).is_some_and(|m| m.kind == Kind::Machine) {
            continue;
        }
        if !matches!(standing(ctx, collection, caller), Standing::Stranger) || chain.removed_beside(caller) {
            continue;
        }
        let kind = kind_of(ctx.conn, collection)?;
        if AUTO_JOIN_KINDS.contains(&kind.as_str()) {
            out.push(Offered { collection: collection.clone(), kind });
        }
        if out.len() >= MAX_NAMES {
            break;
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullReq {
    pub collection: String,
    pub vector: Vector,
    pub limit: usize,
    /// The asker only looks at what is held here and applies none of it (`away`): it is answered in full even while this machine
    /// sends nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub compare: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullAns {
    pub records: Vec<Record>,
    /// More remain: ask again with the vector after applying these.
    pub more: bool,
    pub epoch: u32,
    pub n: u64,
    /// For an origin whose older records were let go of here, the sequence up to which that was done (see `floor`). A peer that does not know the
    /// field takes the records as before.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub floors: Vector,
    /// For the asker's own origin, the signed header of its last record this machine let go of, in place of a number (see `floor`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_proof: Option<FloorProof>,
    /// This machine holds something back until its person or another change settles it (`away`, `reseal`): what it holds
    /// beyond the asker is not on its way.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asking: bool,
}

/// `sync.pull`: the records the caller lacks, capped in count and bytes.
pub fn pull(ctx: &Ctx, caller: &str, req: &PullReq) -> Result<PullAns, OpError> {
    let state = member(ctx, &req.collection, caller)?;
    not_paused(ctx, &req.collection, caller)?;
    if req.vector.len() > MAX_NAMES {
        return Err(OpError::TooBig);
    }
    if !req.compare {
        // While this machine has not looked, or waits for an answer, after being away, it sends nothing.
        let asking = !away::pending(ctx.conn, &req.collection)?.is_empty();
        if asking || away::is_away(ctx.conn, &req.collection, ctx.now_ms)? {
            return Ok(PullAns { records: Vec::new(), more: false, epoch: state.epoch, n: state.n, floors: Vector::new(), floor_proof: None, asking });
        }
        // What the caller asks with is what it holds: that is what lets this machine let go of what it no longer needs.
        floor::record_ack(ctx.conn, &req.collection, caller, &req.vector, ctx.now_ms)?;
    }
    let cap = req.limit.clamp(1, MAX_BATCH_RECORDS);
    let mut records = log::since(ctx.conn, &req.collection, &req.vector, cap + 1)?;
    let mut more = records.len() > cap;
    records.truncate(cap);
    more |= cap_bytes(&mut records);
    let (floors, floor_proof) = floor::floors_for(ctx.conn, &req.collection, &records, caller)?;
    let asking = super::reseal::any_waiting(ctx.conn, &req.collection)?;
    Ok(PullAns { records, more, epoch: state.epoch, n: state.n, floors, floor_proof, asking })
}

/// Cuts a batch to the byte cap (a first record always stays): whether anything was cut.
pub fn cap_bytes(records: &mut Vec<Record>) -> bool {
    let (mut bytes, mut keep) = (0, 0);
    for r in records.iter() {
        if keep > 0 && bytes + weight(r) > MAX_BATCH_BYTES {
            break;
        }
        bytes += weight(r);
        keep += 1;
    }
    let cut = keep < records.len();
    records.truncate(keep);
    cut
}

/// The asker's side of the cap: an answer over what was asked, or over the byte cap, is refused whole.
pub fn check_pull_answer(ans: &PullAns, asked: usize) -> Result<(), OpError> {
    if ans.records.len() > asked.clamp(1, MAX_BATCH_RECORDS) || !within_caps(&ans.records) || ans.floors.len() > MAX_NAMES {
        return Err(OpError::TooBig);
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushReq {
    pub collection: String,
    pub records: Vec<Record>,
    /// As a pull answer's: the sequence up to which each origin's older records were let go of by the pusher.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub floors: Vector,
    /// As a pull answer's: for the receiver's own origin, the signed header of its last record the pusher let go of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_proof: Option<FloorProof>,
    /// More follows these.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
    /// Something sent earlier in this push was refused and stays so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refused_before: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushAns {
    /// One result per record, in order.
    pub results: Vec<Result<Outcome, Refused>>,
    /// What this machine holds now, so the pusher sends what is still lacking (after a `Gap`, or a cut-off write
    /// re-issued at the new epoch).
    pub vector: Vector,
    pub epoch: u32,
}

/// `sync.push`: records from the caller (its own, or ones it forwards). A request over the caps is refused before
/// anything is applied; each record is checked and applied on its own.
pub fn push(ctx: &mut Ctx, caller: &str, req: &PushReq, adapter: &dyn Adapter) -> Result<PushAns, OpError> {
    let state = member(ctx, &req.collection, caller)?;
    not_paused(ctx, &req.collection, caller)?;
    if !within_caps(&req.records) || req.floors.len() > MAX_NAMES {
        return Err(OpError::TooBig);
    }
    let pins = state.pins();
    // The floors stated are used only as far as the records sent (and what is held) reach, as a pull answer's are.
    let claims = floor::check_claims(ctx.conn, &req.collection, &req.records, &req.floors, req.floor_proof.as_ref(), &pins, ctx.me.id, ctx.me.private, ctx.now_ms)?;
    let mut results = Vec::with_capacity(req.records.len());
    for (i, rec) in req.records.iter().enumerate() {
        if rec.header.collection != req.collection {
            results.push(Err(Refused::UnknownCollection));
            continue;
        }
        match aside::apply_in_batch(ctx.conn, rec, &req.records[i + 1..], &pins, ctx.clock, ctx.now_ms, adapter, &claims.usable) {
            Ok(o) => results.push(Ok(o)),
            Err(SyncError::Refused(r)) => results.push(Err(r)),
            Err(SyncError::Db(e)) => return Err(e.into()),
            Err(SyncError::Seal(e)) => return Err(OpError::Db(e)),
        }
    }
    // This machine goes on from what the pusher held of it once every record of the push is taken. A later batch may not
    // carry a record refused earlier (a floor can put it past), so the pusher says that one was.
    if let (false, false, Some(own)) = (req.more, req.refused_before, claims.own) {
        if results.iter().all(Result::is_ok) {
            floor::raise_floor(ctx.conn, &req.collection, ctx.me.id, own)?;
        }
    }
    Ok(PushAns { results, vector: log::vector(ctx.conn, &req.collection)?, epoch: state.epoch })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MembersReq {
    pub collection: String,
    /// How many entries the caller holds.
    pub have_n: u64,
    /// Entries the caller offers (a member only).
    pub offered: Vec<Entry>,
    /// The entries the caller holds beside its chain (`Chain::beside`). A dispute is only seen by a machine that has
    /// both sides, and neither side is in a chain.
    #[serde(default)]
    pub beside: Vec<Entry>,
    /// Ask only for the removal that names the caller (`round::tell_removed`): nothing else is given or taken.
    #[serde(default)]
    pub own_removal: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MembersAns {
    pub entries: Vec<Entry>,
    pub n: u64,
    /// One result per offered entry, in order.
    pub taken: Vec<Result<Taken, MemberError>>,
    /// The entries held beside this machine's chain.
    #[serde(default)]
    pub beside: Vec<Entry>,
}

/// Puts the log's key epoch, and the end each remaining member had at each epoch left, exactly where the chain says
/// (one removal moves it one epoch): in either direction, so a removal that lost a fork to another entry leaves
/// nothing behind. Called after every change to a chain.
pub fn sync_epoch(conn: &Connection, collection: &str, chain: &Chain) -> Result<(), OpError> {
    atomically(conn, |c| epoch_to_chain(c, collection, chain))
}

/// Runs `f` as one change to the store: all of what it wrote stays, or (when it fails) none of it.
pub(super) fn atomically<T>(conn: &Connection, f: impl FnOnce(&Connection) -> Result<T, OpError>) -> Result<T, OpError> {
    conn.execute_batch("SAVEPOINT sync_atomic")?;
    match f(conn) {
        Ok(v) => {
            conn.execute_batch("RELEASE sync_atomic")?;
            Ok(v)
        }
        Err(e) => {
            // Undone, then closed: a savepoint left open would hold the store's write lock.
            let _ = conn.execute_batch("ROLLBACK TO sync_atomic; RELEASE sync_atomic");
            Err(e)
        }
    }
}

/// The key epoch and the stored chain, moved together: the log never keeps an epoch its stored chain does not say, nor
/// a chain whose epoch was not moved with it, whatever stops the write part-way.
fn store_chain(conn: &Connection, collection: &str, chain: &Chain) -> Result<(), OpError> {
    atomically(conn, |c| {
        epoch_to_chain(c, collection, chain)?;
        chain_store::save_in(c, collection, chain)?;
        Ok(())
    })
}

fn epoch_to_chain(conn: &Connection, collection: &str, chain: &Chain) -> Result<(), OpError> {
    let removals: Vec<&BTreeMap<String, u64>> = chain.entries.iter().filter_map(|e| e.change.ends_epoch()).collect();
    let cuts: Vec<(u32, &log::Vector)> = removals.iter().enumerate().map(|(i, ended)| (i as u32, *ended)).collect();
    log::reset_epochs(conn, collection, removals.len() as u32, &cuts)?;
    Ok(())
}

/// Stores a chain that has just taken entries from another machine. What was sealed under an epoch that lost its place
/// (`lost`, from [`lost_removals`]) is dealt with, and those keys are forgotten, in the same change: the store never holds
/// the new chain beside a key of an epoch that lost, and nothing is forgotten for a chain it does not hold. A key that
/// still opens something held back is moved out of its epoch's place first, so it is neither forgotten nor taken for the
/// epoch's key.
pub(super) fn store_taken(conn: &Connection, keys: &dyn KeyDelivery, me: &Me, collection: &str, chain: &Chain, lost: &[Lost]) -> Result<(), OpError> {
    atomically(conn, |c| {
        // The keys as the chain stored until now names them: what a branch that lost sealed with is read before it goes.
        let ring = keys.ring(collection);
        store_chain(c, collection, chain)?;
        // While a question is open nothing is lost for good: what a removal started is kept until the answer.
        let waits = chain.verdict(collection, me.id).asks();
        let (now, deferred) = if waits {
            super::reseal::defer(c, collection, lost)?;
            (&[][..], Vec::new())
        } else {
            (lost, super::reseal::take_deferred(c, collection, chain)?)
        };
        let gone: Vec<Lost> = now.iter().chain(&deferred).cloned().collect();
        for epoch in super::reseal::carry_over(c, &ring, me, collection, &gone)? {
            if !keys.park(collection, epoch) {
                return Err(OpError::NoKey);
            }
        }
        super::reseal::note_beside(c, me, collection, chain)?;
        // Last, so nothing after it can undo the change with a key already gone. A key kept through a wait goes unless the
        // chain has since started its epoch with another and that one's key is here.
        let named = keys.held(collection);
        let stale = deferred.iter().filter(|l| !named.contains(&l.epoch));
        for l in now.iter().chain(stale) {
            keys.discard(collection, l.epoch);
        }
        Ok(())
    })
}

/// Takes the chain `sent` by the machine that let this one in again: only one that begins with every entry held here, this
/// machine's removal included, and goes on from there. Entries held beside the chain stay beside it. False if it is not
/// taken, and nothing is stored then.
pub fn take_again(ctx: &mut Ctx, collection: &str, sent: &Chain) -> Result<bool, OpError> {
    let mut chain = ctx.chains.get(collection).ok_or(OpError::NotMember)?.clone();
    let held = chain.entries.len();
    if sent.entries.len() <= held || !sent.entries.starts_with(&chain.entries) {
        return Ok(false);
    }
    for e in &sent.entries[held..] {
        let _ = chain.take(collection, ctx.me.id, e.clone());
    }
    if chain.entries != sent.entries {
        return Ok(false);
    }
    store_taken(ctx.conn, ctx.keys, &ctx.me, collection, &chain, &[])?;
    ctx.chains.insert(collection.to_string(), chain);
    Ok(true)
}

/// How many removals each prefix of the chain holds: `[k]` is the epoch a branch that starts at entry `k + 1` begins at.
/// Read before an entry is taken, because taking it can replace the very entries the epoch is counted from.
pub(super) fn removals_before(chain: &Chain) -> Vec<u32> {
    let mut counts = vec![0u32];
    for e in &chain.entries {
        let last = counts.last().copied().unwrap_or(0);
        counts.push(last + u32::from(e.change.ends_epoch().is_some()));
    }
    counts
}

/// The removals one taken entry displaced, each with the key epoch it started. A removal that lost a fork to another entry leaves no key
/// behind for its epoch, whichever machine signed it or made the key: the winner's key is the one that counts, and is taken
/// when it is offered. A branch that lost may hold several removals, each at the epoch the entries before it on that branch
/// made. `before` is [`removals_before`] of the chain as it was just before this entry was taken, so the epoch the displaced
/// branch started at is the one that chain had there, whatever later entries of the same batch replace.
pub(super) fn lost_removals(chain: &Chain, collection: &str, before: &[u32], taken: &Result<Taken, MemberError>) -> Vec<Lost> {
    let Ok(Taken::Replaced(lost)) = taken else {
        return Vec::new();
    };
    // The entries before the first one lost are the chain's own, which the lost branch shared.
    let fork = lost.first().map_or(0, |e| e.n);
    let shared = fork.saturating_sub(1) as usize;
    let mut epoch = before.get(shared).or(before.last()).copied().unwrap_or(0);
    let mut out = Vec::new();
    for e in lost {
        epoch += u32::from(e.change.ends_epoch().is_some());
        for id in chain.took_out(collection, e) {
            out.push(Lost { epoch, target: id.to_string(), signer: e.signer.clone(), at: fork, entry: e.hash() });
        }
    }
    out
}

/// A former member is told how it was removed and nothing that came after.
fn visible_to_former(entries: &[Entry], caller: &str) -> usize {
    put_out_at(entries, caller).map_or(0, |i| i + 1)
}

/// `sync.members`: takes the entries a member offers (each one verified against the chain, so an entry no member
/// signed is refused), and answers with the entries after the caller's position. A machine that was removed may ask
/// too, and learns up to its own removal.
pub fn members(ctx: &mut Ctx, caller: &str, req: &MembersReq) -> Result<MembersAns, OpError> {
    gate(ctx)?;
    if req.offered.len() > MAX_ENTRIES || req.beside.len() > MAX_HELD + 1 {
        return Err(OpError::TooBig);
    }
    let was_current = match standing(ctx, &req.collection, caller) {
        Standing::Current(_) => true,
        Standing::Former => false,
        Standing::Stranger => return Err(OpError::NotMember),
    };
    if req.own_removal {
        // The signed removal that names a computer no longer listed, and nothing else of the collection.
        let chain = ctx.chains.get(&req.collection).ok_or(OpError::NotMember)?;
        let removal = chain.entries.iter().rev().find(|e| e.change.puts_out().contains(&caller)).filter(|_| !was_current);
        return Ok(MembersAns { entries: removal.into_iter().cloned().collect(), n: 0, taken: Vec::new(), beside: Vec::new() });
    }
    let mut taken = Vec::new();
    let mut lost: Vec<Lost> = Vec::new();
    if was_current {
        let chain = ctx.chains.get_mut(&req.collection).ok_or(OpError::NotMember)?;
        let before = chain.clone();
        taken = req
            .offered
            .iter()
            .map(|e| {
                let epochs = removals_before(chain);
                let t = chain.take(&req.collection, ctx.me.id, e.clone());
                lost.extend(lost_removals(chain, &req.collection, &epochs, &t));
                t
            })
            .collect();
        // What the caller holds beside its chain is taken where it can be; what cannot is not held.
        for e in &req.beside {
            let epochs = removals_before(chain);
            let t = chain.take(&req.collection, ctx.me.id, e.clone());
            lost.extend(lost_removals(chain, &req.collection, &epochs, &t));
        }
        if let Err(e) = store_taken(ctx.conn, ctx.keys, &ctx.me, &req.collection, chain, &lost) {
            // Not stored: the chain held here stays what the store says.
            *chain = before;
            return Err(e);
        }
        // What this machine holds back for a removal of its own that lost goes out as soon as that is signed again: now,
        // if it can be. If not, it stays held.
        if super::reseal::waiting(ctx.conn, &req.collection)? || owed(ctx, &req.collection) {
            if let Err(e) = redo_removals(ctx, &req.collection).and_then(|_| super::reseal::settle(ctx, &req.collection)) {
                tracing::warn!(error = ?e, "sync: a change held back for a removal stays held");
            }
        }
    }
    // What the caller may read is decided after its offers are taken: one that removes the caller itself ends what it sees.
    let still_current = matches!(standing(ctx, &req.collection, caller), Standing::Current(_));
    let chain = &ctx.chains[&req.collection];
    let upto = if still_current { chain.entries.len() } else { visible_to_former(&chain.entries, caller) };
    let from = (req.have_n as usize).min(upto);
    let entries: Vec<Entry> = chain.entries[from..upto].iter().take(MAX_ENTRIES).cloned().collect();
    let beside = if still_current { chain.beside() } else { Vec::new() };
    Ok(MembersAns { entries, n: chain.entries.len() as u64, taken, beside })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeysReq {
    pub collection: String,
    /// The epochs the caller already holds a key for.
    pub have: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeysAns {
    /// The keys the caller lacks, each sealed to the caller's box key as the chain lists it, for its epoch only.
    pub keys: Vec<(u32, String)>,
    /// The member that delivers them.
    #[serde(default)]
    pub signer: String,
    /// That member's signature over each key, in the same order (`keys::sign_delivery`): a key nobody signed is not taken.
    #[serde(default)]
    pub sigs: Vec<String>,
}

/// `sync.keys`: the collection's keys a current member lacks (it learned of a removal, or lost one), sealed to it. A
/// machine that is not a current member is given none, and never a key of an epoch the chain has not reached.
pub fn keys(ctx: &Ctx, caller: &str, req: &KeysReq) -> Result<KeysAns, OpError> {
    let state = member(ctx, &req.collection, caller)?;
    not_paused(ctx, &req.collection, caller)?;
    if req.have.len() > MAX_NAMES {
        return Err(OpError::TooBig);
    }
    let to = state.members.get(caller).ok_or(OpError::NotMember)?;
    let keys: Vec<(u32, String)> = ctx.keys.keys_for(&req.collection, to).into_iter().filter(|(epoch, _)| *epoch <= state.epoch && !req.have.contains(epoch)).collect();
    let sigs: Vec<String> = keys.iter().filter_map(|(epoch, sealed)| super::keys::sign_delivery(ctx.me.private, &req.collection, *epoch, sealed, caller)).collect();
    if sigs.len() != keys.len() {
        return Err(OpError::NoKey);
    }
    Ok(KeysAns { keys, signer: ctx.me.id.to_string(), sigs })
}

/// Whether a delivered key opens what this machine holds at its epoch: a record written at that epoch is opened with it, and a key that
/// does not is not the epoch's key. With nothing held at the epoch there is nothing to prove it with, and the signature stands alone.
fn opens_what_is_held(ctx: &Ctx, collection: &str, epoch: u32, sealed: &str) -> bool {
    let public = ed25519_dalek::SigningKey::from_bytes(ctx.me.private).verifying_key().to_bytes();
    let entry = super::keys::entry_of(ctx.conn, collection, epoch);
    let Some(key) = super::keys::open_sealed(sealed, &public, ctx.me.private, collection, epoch, &entry) else { return false };
    match log::held_at(ctx.conn, collection, epoch) {
        Ok(None) => true,
        Ok(Some(rec)) => {
            let mut ring = KeyRing::new();
            ring.insert(epoch, key);
            seal::open(&ring, &rec.header, &rec.body).is_ok()
        }
        Err(_) => false,
    }
}

/// Takes the keys a member delivered in answer to a `sync.keys` ask, and keeps the ones that stand: signed for this machine by a machine
/// the chain lists as a member now, for an epoch the chain has reached, and (when this machine holds a record at that epoch) opening it.
/// How many were kept.
pub fn accept_keys(ctx: &Ctx, collection: &str, ans: &KeysAns) -> usize {
    let Some(state) = ctx.chains.get(collection).and_then(|c| c.state(collection).ok()) else { return 0 };
    let Some(from) = state.members.get(&ans.signer).filter(|m| m.kind == Kind::Machine) else { return 0 };
    if ans.sigs.len() != ans.keys.len() {
        return 0;
    }
    let standing: Vec<(u32, String)> = ans
        .keys
        .iter()
        .zip(&ans.sigs)
        .filter(|((epoch, sealed), sig)| {
            *epoch <= state.epoch && super::keys::verify_delivery(from, collection, *epoch, sealed, ctx.me.id, sig) && opens_what_is_held(ctx, collection, *epoch, sealed)
        })
        .map(|(key, _)| key.clone())
        .collect();
    ctx.keys.take(collection, &standing)
}

/// Whether this machine may seal a new record for the collection. Not while a removal at the chain's head is
/// contested: the key epoch it would seal at may be replaced by another's.
pub fn may_seal(ctx: &Ctx, collection: &str) -> bool {
    ctx.chains.get(collection).is_some_and(|c| !c.epoch_contested())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinReq {
    pub collection: String,
    pub subject: Subject,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Joined {
    /// The caller is a member: the whole chain, and the collection's keys sealed to it, each signed by the machine that answers
    /// (`keys::sign_delivery`, in the same order): a key nobody signed is not taken (`join_keys_signed`).
    Added {
        entries: Vec<Entry>,
        keys: Vec<(u32, String)>,
        #[serde(default)]
        sigs: Vec<String>,
    },
    /// A person must confirm on a member before it is added.
    Pending,
}

pub fn kind_of(conn: &Connection, collection: &str) -> Result<String, OpError> {
    Ok(conn.query_row("SELECT kind FROM db_sync_collections WHERE id = ?1", [collection], |r| r.get(0))?)
}

/// The removal of `target` as this machine would sign it now: with each machine that remains, and `target`, the last record of
/// it held here, which is what each had written at the epoch the removal ends.
pub fn removal(ctx: &Ctx, collection: &str, target: &str) -> Result<Change, OpError> {
    let chain = ctx.chains.get(collection).ok_or(OpError::NotMember)?;
    let state = chain.state(collection).map_err(|_| OpError::Bad)?;
    let held = log::vector(ctx.conn, collection)?;
    let remaining = state.members.values().filter(|m| m.kind == Kind::Machine).map(|m| m.id.as_str()).chain([target]);
    let ended = remaining.map(|id| (id.to_string(), held.get(id).copied().unwrap_or(0))).collect();
    Ok(Change::Remove { id: target.to_string(), ended })
}

/// A person's answer to a question about the members ([`Question`](super::resolve::Question)): the machines of `out`
/// leave. `asked` names the question. Signed with this machine's key it decides here, and reaches the others as this
/// machine's removal. The entry, the key it starts and the end of the pause are one change to the store.
pub fn answer(ctx: &mut Ctx, collection: &str, asked: &BTreeSet<String>, out: &BTreeSet<String>) -> Result<Entry, OpError> {
    gate(ctx)?;
    let me = ctx.me.id;
    let mut chain = ctx.chains.get(collection).ok_or(OpError::NotMember)?.clone();
    let verdict = chain.verdict(collection, me);
    let question = verdict.questions.iter().find(|q| q.asked == *asked).ok_or(OpError::Bad)?;
    // Whoever was put out and had removed a member stays out whichever way it is answered, or it is asked again.
    if !question.mutual && !question.asked.is_subset(out) {
        return Err(OpError::Bad);
    }
    let entry = sign_answer(ctx, collection, &chain, asked, out)?;
    let epochs = removals_before(&chain);
    let taken = chain.take(collection, me, entry.clone());
    if !chain.entries.contains(&entry) {
        return Err(OpError::Bad);
    }
    let lost = lost_removals(&chain, collection, &epochs, &taken);
    let state = chain.state(collection).map_err(|_| OpError::Bad)?;
    let (conn, keys) = (ctx.conn, ctx.keys);
    atomically(conn, |c| {
        store_taken(c, keys, &ctx.me, collection, &chain, &lost)?;
        if entry.change.ends_epoch().is_some() {
            keys.discard(collection, state.epoch);
            if !keys.mint(collection, state.epoch) {
                return Err(OpError::NoKey);
            }
        }
        // Who the answer keeps is waited for no longer.
        for member in state.members.keys() {
            c.execute("DELETE FROM db_sync_waiting_for WHERE collection = ?1 AND target = ?2", rusqlite::params![collection, member])?;
        }
        Ok(())
    })?;
    ctx.chains.insert(collection.to_string(), chain);
    if let Err(e) = super::reseal::settle(ctx, collection) {
        tracing::warn!(error = ?e, "sync: a change held back for a removal stays held");
    }
    Ok(entry)
}

/// Who would be out if `me` answered the question `asked` by putting `out` out: [`answer`] tried on a copy, with nothing
/// signed or stored. `None` when it would be refused, would leave the question open or would put `me` out.
pub fn would_leave(chain: &Chain, collection: &str, me: &str, asked: &BTreeSet<String>, out: &BTreeSet<String>) -> Option<BTreeSet<String>> {
    let question = chain.verdict(collection, me).questions.into_iter().find(|q| q.asked == *asked)?;
    if out.contains(me) || (!question.mutual && !question.asked.is_subset(out)) {
        return None;
    }
    let machines = |state: &State| state.members.values().filter(|m| m.kind == Kind::Machine).map(|m| m.id.clone()).collect::<BTreeSet<_>>();
    let held: Vec<Entry> = chain.entries.iter().chain(chain.side()).cloned().collect();
    let base = chain_without(collection, &held, me, out);
    let without = Chain::from_entries(collection, base.clone()).and_then(|c| c.state(collection)).ok()?;
    let over = replaced_answers(&held, me, asked, out);
    let ended = if out.iter().any(|m| without.members.contains_key(m)) { machines(&without).into_iter().map(|id| (id, 0)).collect() } else { BTreeMap::new() };
    let change = Change::Settle { asked: asked.iter().cloned().collect(), out: out.iter().cloned().collect(), over, ended };
    let prev = base.last().map(Entry::hash);
    let entry = Entry { collection: collection.to_string(), n: base.len() as u64 + 1, prev, change, signer: me.to_string(), sig: String::new() };
    let (after, open) = super::resolve::tried(collection, &held, me, &entry)?;
    let left = machines(&after);
    if !left.contains(me) || open.iter().any(|q| !q.asked.is_disjoint(asked)) {
        return None;
    }
    // Those of `out` too: one of them may be out already.
    let now = machines(&chain.state(collection).ok()?);
    Some(now.union(out).filter(|m| !left.contains(*m)).cloned().collect())
}

/// This machine's (`me`) earlier answers that one to `asked` putting `out` out replaces: those to the same question that
/// put out no one this one keeps.
fn replaced_answers(held: &[Entry], me: &str, asked: &BTreeSet<String>, out: &BTreeSet<String>) -> Vec<String> {
    let replaces = |e: &&Entry| {
        let Change::Settle { asked: earlier, out: put, .. } = &e.change else { return false };
        e.signer == me && earlier.iter().any(|x| asked.contains(x)) && put.iter().all(|m| out.contains(m))
    };
    held.iter().filter(replaces).map(Entry::hash).collect()
}

/// The entry of an answer: signed where the chain would be with `out` gone, naming the answers it replaces.
fn sign_answer(ctx: &Ctx, collection: &str, chain: &Chain, asked: &BTreeSet<String>, out: &BTreeSet<String>) -> Result<Entry, OpError> {
    let me = ctx.me.id;
    let held: Vec<Entry> = chain.entries.iter().chain(chain.side()).cloned().collect();
    let base = chain_without(collection, &held, me, out);
    let state = Chain::from_entries(collection, base.clone()).and_then(|c| c.state(collection)).map_err(|_| OpError::Bad)?;
    // An earlier answer is named, and so replaced, only by one to the same question that puts out everyone it did.
    let over = replaced_answers(&held, me, asked, out);
    let mut ended = BTreeMap::new();
    if out.iter().any(|m| state.members.contains_key(m)) {
        let written = log::vector(ctx.conn, collection)?;
        let machines = state.members.values().filter(|m| m.kind == Kind::Machine);
        ended = machines.map(|m| (m.id.clone(), written.get(&m.id).copied().unwrap_or(0))).collect();
    }
    let change = Change::Settle { asked: asked.iter().cloned().collect(), out: out.iter().cloned().collect(), over, ended };
    Entry::sign(ctx.me.private, collection, base.len() as u64 + 1, base.last().map(Entry::hash), change, me).ok_or(OpError::Bad)
}

/// Signs again each removal this machine signed that lost its place in the chain to another entry: two changes made apart hold
/// one place and only one stands, so without this a removed machine would be a member again. Where the machine taken out is no
/// member at all any more, it is taken out again ([`remove_again`]). Not while this machine is taking back what it wrote
/// (the ends it would name are not known yet). How many were signed.
pub fn redo_removals(ctx: &mut Ctx, collection: &str) -> Result<usize, OpError> {
    gate(ctx)?;
    let Some(chain) = ctx.chains.get(collection) else { return Ok(0) };
    if chain.verdict(collection, ctx.me.id).asks() {
        return Ok(0);
    }
    let targets = chain.displaced_removals(collection, ctx.me.id);
    let gone = super::reseal::gone_to_remove(ctx.conn, collection, chain, ctx.me.id)?;
    if (targets.is_empty() && gone.is_empty()) || log::is_held(ctx.conn, collection)? {
        return Ok(0);
    }
    for target in &targets {
        let entry = removal(ctx, collection, target)?;
        change(ctx, collection, entry)?;
    }
    // A removal signed just above started a new key, which shuts these out as well.
    let gone = match ctx.chains.get(collection) {
        Some(chain) => super::reseal::gone_to_remove(ctx.conn, collection, chain, ctx.me.id)?,
        None => Vec::new(),
    };
    // One is enough: the key its removal starts is one none of them was given. At the chain's cap there is no room to let
    // it in and out again: it stays waited for and what is written here stays held (`reseal::no_room`, which the person is
    // told), and the round goes on.
    let room = ctx.chains.get(collection).is_some_and(|c| room_to_remove_again(c, ctx.chain_cap));
    let again = gone.first().filter(|_| room);
    if let Some(machine) = again {
        remove_again(ctx, collection, machine)?;
    }
    Ok(targets.len() + usize::from(again.is_some()))
}

/// Whether the two entries [`remove_again`] signs still fit under `cap`.
pub(super) fn room_to_remove_again(chain: &Chain, cap: usize) -> bool {
    chain.entries.len() + 2 <= cap
}

/// Takes `machine` out of a collection it is no member of: only a branch that lost had let it in, and it was removed there, so
/// it holds the key that stands. Its subject is added as it was and removed again, in one change. No key is sealed to it in
/// between (keys are given when asked for, and nothing is asked during a step), a peer takes both entries together (a chain
/// is never longer than one answer carries), and the removal starts a key it never had. It is then a machine that was removed,
/// which comes back only with a person's yes.
pub fn remove_again(ctx: &mut Ctx, collection: &str, machine: &str) -> Result<(), OpError> {
    gate(ctx)?;
    let chain = ctx.chains.get(collection).ok_or(OpError::NotMember)?;
    let subject = chain.subject_of(machine).cloned().ok_or(OpError::Bad)?;
    if !room_to_remove_again(chain, ctx.chain_cap) {
        return Err(OpError::TooBig);
    }
    let before = chain.clone();
    let conn = ctx.conn;
    let done = atomically(conn, |_| {
        change(ctx, collection, Change::Add { member: subject })?;
        let entry = removal(ctx, collection, machine)?;
        change(ctx, collection, entry)?;
        Ok(())
    });
    if done.is_err() {
        // Not stored: the chain held here stays what the store says.
        ctx.chains.insert(collection.to_string(), before);
    }
    done
}

/// A membership change signed by this machine and taken into its own chain (the key epoch moves too, for a removal):
/// the entry to hand to the other members. Nothing is signed unless this install holds the lock.
pub fn change(ctx: &mut Ctx, collection: &str, change: Change) -> Result<Entry, OpError> {
    gate(ctx)?;
    // A removal starts the next key epoch, with a key made fresh (one left by an earlier attempt is never reused). The
    // entry and the key are one change to the store: no member is removed that cannot be given one, and no key is kept for
    // an epoch that has not started, whatever stops the write part-way.
    let starts = if change.ends_epoch().is_some() { Some(chain_epoch(ctx, collection)? + 1) } else { None };
    let conn = ctx.conn;
    let before = ctx.chains.get(collection).cloned();
    let done = atomically(conn, |_| {
        let entry = sign_and_take(ctx, collection, change)?;
        // The key after the entry that starts its epoch, so it is kept as that entry's. Without it the entry is undone.
        if let Some(next) = starts {
            ctx.keys.discard(collection, next);
            if !ctx.keys.mint(collection, next) {
                return Err(OpError::NoKey);
            }
        }
        Ok(entry)
    });
    if let (Err(_), Some(before)) = (&done, before) {
        ctx.chains.insert(collection.to_string(), before);
    }
    // A removal signed here may be the one something held back waits for.
    if done.is_ok() {
        if let Err(e) = super::reseal::settle(ctx, collection) {
            tracing::warn!(error = ?e, "sync: a change held back for a removal stays held");
        }
    }
    done
}

fn chain_epoch(ctx: &Ctx, collection: &str) -> Result<u32, OpError> {
    let chain = ctx.chains.get(collection).ok_or(OpError::NotMember)?;
    Ok(chain.state(collection).map_err(|_| OpError::Bad)?.epoch)
}

/// A computer joining for the first time takes the answers of the computer it joins through (`from`): it signs each as its
/// own, so what they put out stays out here and nothing is asked that was answered there. One that a later answer of
/// `from`'s replaces is left, and so is one naming a computer that is a member again. How many were signed.
pub fn take_answers(ctx: &mut Ctx, collection: &str, from: &str) -> Result<usize, OpError> {
    let chain = ctx.chains.get(collection).ok_or(OpError::NotMember)?;
    let state = chain.state(collection).map_err(|_| OpError::Bad)?;
    let theirs: Vec<&Entry> = chain.entries.iter().filter(|e| e.signer == from).collect();
    let replaced: BTreeSet<&str> = theirs
        .iter()
        .filter_map(|e| match &e.change {
            Change::Settle { over, .. } => Some(over),
            _ => None,
        })
        .flatten()
        .map(String::as_str)
        .collect();
    let answers: Vec<Change> = theirs
        .iter()
        .filter(|e| !replaced.contains(e.hash().as_str()))
        .filter_map(|e| match &e.change {
            Change::Settle { asked, out, .. } if !out.is_empty() && !out.iter().any(|m| state.members.contains_key(m)) => {
                Some(Change::Settle { asked: asked.clone(), out: out.clone(), over: Vec::new(), ended: BTreeMap::new() })
            }
            _ => None,
        })
        .collect();
    let taken = answers.len();
    for answer in answers {
        change(ctx, collection, answer)?;
    }
    Ok(taken)
}

fn sign_and_take(ctx: &mut Ctx, collection: &str, change: Change) -> Result<Entry, OpError> {
    let chain = ctx.chains.get_mut(collection).ok_or(OpError::NotMember)?;
    let entry = chain.next(ctx.me.private, collection, ctx.me.id, change).ok_or(OpError::Bad)?;
    let before = chain.clone();
    chain.take(collection, ctx.me.id, entry.clone()).map_err(|_| OpError::Bad)?;
    if let Err(e) = store_chain(ctx.conn, collection, chain) {
        *chain = before;
        return Err(e);
    }
    Ok(entry)
}

fn added(ctx: &Ctx, collection: &str, keys: Vec<(u32, String)>, to: &str) -> Result<Joined, OpError> {
    let chain = &ctx.chains[collection];
    if chain.entries.len() > ctx.chain_cap {
        return Err(OpError::TooBig);
    }
    let sigs: Vec<String> = keys.iter().filter_map(|(epoch, sealed)| super::keys::sign_delivery(ctx.me.private, collection, *epoch, sealed, to)).collect();
    if sigs.len() != keys.len() {
        return Err(OpError::NoKey);
    }
    Ok(Joined::Added { entries: chain.entries.clone(), keys, sigs })
}

/// Whether every key a machine was handed on joining is signed for this machine by `from`, the machine that answered, as `chain` lists it
/// (its id is the hash of the key that signed, and the chain was taken only because `from` anchors it): a key that is not, or none at all, is
/// not taken, so the machine never seals a record with a key that no member gave it.
pub fn join_keys_signed(chain: &Chain, collection: &str, from: &str, me: &str, keys: &[(u32, String)], sigs: &[String]) -> bool {
    let Ok(state) = chain.state(collection) else { return false };
    let Some(signer) = state.members.get(from).filter(|m| m.kind == Kind::Machine) else { return false };
    !keys.is_empty()
        && sigs.len() == keys.len()
        && keys.iter().zip(sigs).all(|((epoch, sealed), sig)| *epoch <= state.epoch && super::keys::verify_delivery(signer, collection, *epoch, sealed, me, sig))
}

/// The keys to hand a machine that is about to be a member: none means nothing is done.
fn keys_or_refuse(ctx: &Ctx, collection: &str, subject: &Subject) -> Result<Vec<(u32, String)>, OpError> {
    // Only the epochs the chain has reached: a key for one that has not started is never handed out.
    let reached = chain_epoch(ctx, collection)?;
    let keys: Vec<(u32, String)> = ctx.keys.keys_for(collection, subject).into_iter().filter(|(epoch, _)| *epoch <= reached).collect();
    if keys.is_empty() {
        return Err(OpError::NoKey);
    }
    Ok(keys)
}

/// `sync.join`: a machine asks to be added. The caller must be the machine the subject names. If it is already a
/// member it is answered again (a retry after a person confirmed). Otherwise it joins at once only when the
/// collection's policy is `auto_proven`, the collection is of a kind that allows it and the caller is proven; any
/// other join waits for a person to confirm on a member ([`approve`]).
pub fn join(ctx: &mut Ctx, caller: &str, req: &JoinReq) -> Result<Joined, OpError> {
    gate(ctx)?;
    let state = ctx.chains.get(&req.collection).and_then(|c| c.state(&req.collection).ok()).ok_or(OpError::NotMember)?;
    if !state.members.contains_key(ctx.me.id) {
        return Err(OpError::NotMember);
    }
    if req.subject.kind != Kind::Machine || req.subject.id != caller {
        return Err(OpError::Bad);
    }
    if !req.subject.valid() {
        return Err(OpError::Bad);
    }
    let kind = kind_of(ctx.conn, &req.collection)?;
    let already = state.members.get(caller) == Some(&req.subject);
    let proof_enough = ctx.proof.auto_proven(caller) && (!PAIRED_ONLY_KINDS.contains(&kind.as_str()) || ctx.proof.paired(caller));
    // A machine that was removed does not come back because it is still proven the person's own: a person says yes again.
    let removed_before = matches!(standing(ctx, &req.collection, caller), Standing::Former) || ctx.chains.get(&req.collection).is_some_and(|c| c.removed_beside(caller));
    let at_once = !removed_before && state.policy == Policy::AutoProven && AUTO_JOIN_KINDS.contains(&kind.as_str()) && proof_enough;
    if !already && !at_once {
        // A Vault holds secrets: a machine that is not proven to be the person's own is not queued for a person to be asked about; it is
        // answered as a stranger is.
        if PAIRED_ONLY_KINDS.contains(&kind.as_str()) && !ctx.proof.auto_proven(caller) {
            return Err(OpError::NotMember);
        }
        return wait_for_person(ctx, &req.collection, &req.subject);
    }
    // Joining gives keys.
    not_paused(ctx, &req.collection, caller)?;
    let keys = keys_or_refuse(ctx, &req.collection, &req.subject)?;
    if !already {
        room_for_one_more(ctx, &req.collection)?;
        change(ctx, &req.collection, Change::Add { member: req.subject.clone() })?;
        ctx.pending.retain(|p| !(p.collection == req.collection && p.subject.id == caller));
    }
    added(ctx, &req.collection, keys, caller)
}

/// Refuses before anything is signed when one more entry would make the chain longer than an answer may carry (a
/// member added whose chain could then not be handed over is never left behind).
fn room_for_one_more(ctx: &Ctx, collection: &str) -> Result<(), OpError> {
    let len = ctx.chains.get(collection).map_or(0, |c| c.entries.len());
    if len + 1 > ctx.chain_cap {
        return Err(OpError::TooBig);
    }
    Ok(())
}

fn wait_for_person(ctx: &mut Ctx, collection: &str, subject: &Subject) -> Result<Joined, OpError> {
    let now = ctx.now_ms;
    ctx.pending.retain(|p| now - p.asked_at < PENDING_TTL_MS);
    let waiting = ctx.pending.iter().filter(|p| p.collection == collection).count();
    let already = ctx.pending.iter().any(|p| p.collection == collection && p.subject.id == subject.id);
    if !already {
        if waiting >= MAX_PENDING {
            return Err(OpError::TooBig);
        }
        ctx.pending.push(PendingJoin { collection: collection.to_string(), subject: subject.clone(), asked_at: ctx.now_ms });
    }
    Ok(Joined::Pending)
}

/// A person confirmed, on this member, that a waiting machine may join: the signed `Add` (the member then answers the
/// machine's next `join` with the chain and keys).
pub fn approve(ctx: &mut Ctx, collection: &str, machine: &str) -> Result<Entry, OpError> {
    gate(ctx)?;
    let at = ctx.pending.iter().position(|p| p.collection == collection && p.subject.id == machine);
    let subject = match at {
        Some(at) => ctx.pending[at].subject.clone(),
        // A machine let in by a change that lost its place is offered to the person again (`Chain::left_out`).
        None => {
            let left = ctx.chains.get(collection).map(|c| c.left_out(collection)).unwrap_or_default();
            left.into_iter().find(|(m, by_a_member)| *by_a_member && m.id == machine).ok_or(OpError::Bad)?.0
        }
    };
    keys_or_refuse(ctx, collection, &subject)?;
    if let Some(at) = at {
        ctx.pending.remove(at);
    }
    room_for_one_more(ctx, collection)?;
    change(ctx, collection, Change::Add { member: subject })
}

/// Why a joiner did not take the chain it was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinNo {
    /// A chain that does not verify entry by entry.
    Unsound(MemberError),
    /// It does not list this machine.
    NotInIt,
    /// No member of it is one this machine itself trusts (its own LAN pin and account check).
    NoAnchor,
}

/// The joiner's side: takes a chain only if every entry verifies, it lists this machine and at least one of its
/// machine members is one this machine itself trusts. The peer that sent it is not taken on its word.
pub fn take_join(collection: &str, me: &str, entries: Vec<Entry>, trusted: &dyn Fn(&str) -> bool) -> Result<Chain, JoinNo> {
    let chain = Chain::from_entries(collection, entries).map_err(JoinNo::Unsound)?;
    let state = chain.state(collection).map_err(JoinNo::Unsound)?;
    if !state.members.contains_key(me) {
        return Err(JoinNo::NotInIt);
    }
    if !state.anchored(trusted) {
        return Err(JoinNo::NoAnchor);
    }
    Ok(chain)
}

/// Founds a collection here: its first entry, signed by this machine, and the collection in the log.
pub fn found(conn: &Connection, chains: &mut BTreeMap<String, Chain>, keys: &dyn KeyDelivery, collection: &str, kind: &str, me: &Subject, private: &[u8; 32], policy: Policy, now_ms: i64) -> Result<(), OpError> {
    if !keys.mint(collection, 0) {
        return Err(OpError::NoKey);
    }
    log::ensure_collection(conn, collection, kind, now_ms)?;
    let first = Entry::sign(private, collection, 1, None, Change::Found { member: me.clone(), policy }, &me.id).ok_or(OpError::Bad)?;
    let chain = Chain::from_entries(collection, vec![first]).map_err(|_| OpError::Bad)?;
    // A savepoint, not a transaction of its own: a caller may keep the collection and what goes with it as one change.
    atomically(conn, |c| Ok(chain_store::save_in(c, collection, &chain)?))?;
    chains.insert(collection.to_string(), chain);
    Ok(())
}

/// A joiner keeps the chain it took ([`take_join`]): the collection in the log, the chain in the store, and the log's
/// key epoch where the chain says it is.
pub fn adopt(conn: &Connection, chains: &mut BTreeMap<String, Chain>, collection: &str, kind: &str, chain: Chain, now_ms: i64) -> Result<(), OpError> {
    log::ensure_collection(conn, collection, kind, now_ms)?;
    store_chain(conn, collection, &chain)?;
    chains.insert(collection.to_string(), chain);
    Ok(())
}

/// Writes again, at the collection's current key epoch, what this machine wrote at an older epoch beyond the end its
/// removal-of-another entry named (those writes are refused by the others): each record whose current state is one of
/// them is opened with the key of its epoch and sealed with the current one. Returns how many were re-issued.
pub fn reissue(conn: &Connection, signer: &mut Signer, ring: &KeyRing, collection: &str, now_ms: i64) -> Result<usize, SyncError> {
    let cut = log::cut_off(conn, collection, signer.machine)?;
    for rec in &cut {
        write_over_counted(conn, signer, ring, collection, rec, now_ms)?;
    }
    Ok(cut.len())
}

/// Writes `rec`'s content again at the current key epoch, on top of the newest version of the record that counts: the one the
/// others hold, not `rec`'s own, which they never had or have let go of.
pub(super) fn write_over_counted(conn: &Connection, signer: &mut Signer, ring: &KeyRing, collection: &str, rec: &Record, now_ms: i64) -> Result<(), SyncError> {
    let base = log::counted_version(conn, collection, &rec.header.record)?;
    if rec.header.tombstone {
        log::append_local_after(conn, signer, collection, &rec.header.record, true, now_ms, base, |_| Ok(Vec::new()))?;
    } else {
        let plain = seal::open(ring, &rec.header, &rec.body).map_err(|e| SyncError::Seal(format!("{e:?}")))?;
        log::append_local_after(conn, signer, collection, &rec.header.record, false, now_ms, base, seal::sealer(ring, &plain))?;
    }
    Ok(())
}

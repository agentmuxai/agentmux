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

use std::collections::BTreeMap;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::adapter::Adapter;
use super::chain_store;
use super::floor;
use super::hlc::Clock;
use super::log::{self, Outcome, Refused, Signer, SyncError, Vector};
use super::members::{Chain, Change, Entry, Kind, MemberError, Policy, State, Subject, Taken};
use super::record::{FloorProof, Record, MAX_RECORD_BYTES};
use super::seal::{self, KeyRing};
use crate::backend::vault::seal::Key;

/// Most collections one `hello` may ask about, and most origins one vector may name.
pub const MAX_NAMES: usize = 64;
/// The most key epochs one ask or answer names: more than a membership chain has removals to make.
pub const MAX_KEY_EPOCHS: usize = 1024;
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
    /// Sets aside the key of an epoch whose removal lost a fork to another entry ([`super::keys::KeyStore::set_aside`]);
    /// a delivery that cannot keep it forgets it.
    fn set_aside(&self, collection: &str, epoch: u32, _removal: &str) {
        self.discard(collection, epoch);
    }
    /// Puts the key set aside under `removal` back ([`super::keys::KeyStore::restore`]).
    fn restore(&self, _collection: &str, _epoch: u32, _removal: &str) {}
    /// The keys set aside, each with its epoch.
    fn aside(&self, _collection: &str) -> Vec<(u32, Key)> {
        Vec::new()
    }
    /// Drops the keys set aside under a removal that is not in `held`.
    fn keep_aside(&self, _collection: &str, _held: &[String]) {}
    /// Forgets the key this machine made for an epoch: one whose removal was not signed after all.
    fn discard(&self, _collection: &str, _epoch: u32) {}
    /// The epochs this machine holds a key for.
    fn held(&self, _collection: &str) -> Vec<u32> {
        Vec::new()
    }
    /// The keys this machine holds for a collection, to open what it wrote at an older epoch and seal it again.
    fn ring(&self, _collection: &str) -> KeyRing {
        KeyRing::new()
    }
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

fn within_caps(records: &[Record]) -> bool {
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
            out.push(Held { collection: c.clone(), n: state.n, head: state.head.clone(), epoch: state.epoch, vector: log::vector(ctx.conn, c)? });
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
        if !matches!(standing(ctx, collection, caller), Standing::Stranger) {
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
}

/// `sync.pull`: the records the caller lacks, capped in count and bytes.
pub fn pull(ctx: &Ctx, caller: &str, req: &PullReq) -> Result<PullAns, OpError> {
    let state = member(ctx, &req.collection, caller)?;
    if req.vector.len() > MAX_NAMES {
        return Err(OpError::TooBig);
    }
    // What the caller asks with is what it holds: that is what lets this machine let go of what it no longer needs.
    floor::record_ack(ctx.conn, &req.collection, caller, &req.vector, ctx.now_ms)?;
    let cap = req.limit.clamp(1, MAX_BATCH_RECORDS);
    let mut records = log::since(ctx.conn, &req.collection, &req.vector, cap + 1)?;
    let mut more = records.len() > cap;
    records.truncate(cap);
    more |= cap_bytes(&mut records);
    let (floors, floor_proof) = floor::floors_for(ctx.conn, &req.collection, &records, caller)?;
    Ok(PullAns { records, more, epoch: state.epoch, n: state.n, floors, floor_proof })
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
    if ans.records.len() > asked.clamp(1, MAX_BATCH_RECORDS) || !within_caps(&ans.records) {
        return Err(OpError::TooBig);
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushReq {
    pub collection: String,
    pub records: Vec<Record>,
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
    if !within_caps(&req.records) {
        return Err(OpError::TooBig);
    }
    let pins = state.pins();
    let mut results = Vec::with_capacity(req.records.len());
    for rec in &req.records {
        if rec.header.collection != req.collection {
            results.push(Err(Refused::UnknownCollection));
            continue;
        }
        match log::apply_remote(ctx.conn, rec, &pins, ctx.clock, ctx.now_ms, adapter) {
            Ok(o) => results.push(Ok(o)),
            Err(SyncError::Refused(r)) => results.push(Err(r)),
            Err(SyncError::Db(e)) => return Err(e.into()),
            Err(SyncError::Seal(e)) => return Err(OpError::Db(e)),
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MembersAns {
    pub entries: Vec<Entry>,
    pub n: u64,
    /// One result per offered entry, in order.
    pub taken: Vec<Result<Taken, MemberError>>,
}

/// Puts the log's key epoch, and the end each remaining member had at each epoch left, exactly where the chain says
/// (one removal moves it one epoch): in either direction, so a removal that lost a fork to another entry leaves
/// nothing behind. Called after every change to a chain.
pub fn sync_epoch(conn: &Connection, collection: &str, chain: &Chain) -> Result<(), OpError> {
    atomically(conn, |c| epoch_to_chain(c, collection, chain))
}

/// Runs `f` as one change to the store: all of what it wrote stays, or (when it fails) none of it.
fn atomically<T>(conn: &Connection, f: impl FnOnce(&Connection) -> Result<T, OpError>) -> Result<T, OpError> {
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
    let removals: Vec<&BTreeMap<String, u64>> = chain.entries.iter().filter_map(|e| if let Change::Remove { ended, .. } = &e.change { Some(ended) } else { None }).collect();
    let cuts: Vec<(u32, &log::Vector)> = removals.iter().enumerate().map(|(i, ended)| (i as u32, *ended)).collect();
    log::reset_epochs(conn, collection, removals.len() as u32, &cuts)?;
    Ok(())
}

/// How many removals each prefix of the chain holds: `[k]` is the epoch a branch that starts at entry `k + 1` begins at.
/// Read before an entry is taken, because taking it can replace the very entries the epoch is counted from.
pub(super) fn removals_before(chain: &Chain) -> Vec<u32> {
    let mut counts = vec![0u32];
    for e in &chain.entries {
        let last = counts.last().copied().unwrap_or(0);
        counts.push(last + u32::from(matches!(e.change, Change::Remove { .. })));
    }
    counts
}

/// The key epochs of the removals one taken entry displaced, each with the removal's hash. A removal that lost a fork to
/// another entry keeps no key as its epoch's, whichever machine signed it or made the key: the winner's key is the one that
/// counts, and is taken when it is offered. A branch that lost may hold several removals, each at the epoch the entries before it on that branch
/// made. `before` is [`removals_before`] of the chain as it was just before this entry was taken, so the epoch the displaced
/// branch started at is the one that chain had there, whatever later entries of the same batch replace.
pub(super) fn lost_epochs(before: &[u32], taken: &Result<Taken, MemberError>) -> Vec<(u32, String)> {
    let Ok(Taken::Replaced(lost)) = taken else {
        return Vec::new();
    };
    // The entries before the first one lost are the chain's own, which the lost branch shared.
    let shared = lost.first().map_or(0, |e| e.n.saturating_sub(1) as usize);
    let mut epoch = before.get(shared).or(before.last()).copied().unwrap_or(0);
    let mut out = Vec::new();
    for e in lost.iter().filter(|e| matches!(e.change, Change::Remove { .. })) {
        epoch += 1;
        out.push((epoch, e.hash()));
    }
    out
}

/// Puts the keys where the chain now stored says they are, after entries were taken: the key of a removal that
/// `lost_epochs` named is set aside, one whose removal is in the chain (won after all) comes back, and one whose removal the
/// chain no longer holds at all is dropped. Three members removing one another can make each removal win in turn.
pub(super) fn settle_keys(keys: &dyn KeyDelivery, collection: &str, lost: &[(u32, String)], chain: &Chain) {
    // In the order they were displaced: an epoch's key belongs to the first, and the later ones then find none.
    for (epoch, removal) in lost {
        keys.set_aside(collection, *epoch, removal);
    }
    let removals = chain.entries.iter().filter(|e| matches!(e.change, Change::Remove { .. }));
    for (epoch, removal) in (1u32..).zip(removals) {
        keys.restore(collection, epoch, &removal.hash());
    }
    let held: Vec<String> = chain.entries.iter().chain(chain.side()).map(Entry::hash).collect();
    keys.keep_aside(collection, &held);
}

/// A former member is told how it was removed and nothing that came after.
fn visible_to_former(entries: &[Entry], caller: &str) -> usize {
    entries.iter().position(|e| matches!(&e.change, Change::Remove { id, .. } if id == caller)).map_or(0, |i| i + 1)
}

/// `sync.members`: takes the entries a member offers (each one verified against the chain, so an entry no member
/// signed is refused), and answers with the entries after the caller's position. A machine that was removed may ask
/// too, and learns up to its own removal.
pub fn members(ctx: &mut Ctx, caller: &str, req: &MembersReq) -> Result<MembersAns, OpError> {
    gate(ctx)?;
    if req.offered.len() > MAX_ENTRIES {
        return Err(OpError::TooBig);
    }
    let was_current = match standing(ctx, &req.collection, caller) {
        Standing::Current(_) => true,
        Standing::Former => false,
        Standing::Stranger => return Err(OpError::NotMember),
    };
    let mut taken = Vec::new();
    let mut lost: Vec<(u32, String)> = Vec::new();
    if was_current {
        let chain = ctx.chains.get_mut(&req.collection).ok_or(OpError::NotMember)?;
        let before = chain.clone();
        taken = req
            .offered
            .iter()
            .map(|e| {
                let epochs = removals_before(chain);
                let t = chain.take(&req.collection, e.clone());
                lost.extend(lost_epochs(&epochs, &t));
                t
            })
            .collect();
        if let Err(e) = store_chain(ctx.conn, &req.collection, chain) {
            // Not stored: the chain held here stays what the store says, and no key is discarded for it.
            *chain = before;
            return Err(e);
        }
        settle_keys(ctx.keys, &req.collection, &lost, chain);
    }
    // What the caller may read is decided after its offers are taken: one that removes the caller itself ends what it sees.
    let still_current = matches!(standing(ctx, &req.collection, caller), Standing::Current(_));
    let chain = &ctx.chains[&req.collection];
    let upto = if still_current { chain.entries.len() } else { visible_to_former(&chain.entries, caller) };
    let from = (req.have_n as usize).min(upto);
    let entries: Vec<Entry> = chain.entries[from..upto].iter().take(MAX_ENTRIES).cloned().collect();
    Ok(MembersAns { entries, n: chain.entries.len() as u64, taken })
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
    if req.have.len() > MAX_KEY_EPOCHS {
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

/// A record opened with one key, taken as the key of the record's own epoch.
fn open_with(key: &Key, rec: &Record) -> Option<zeroize::Zeroizing<Vec<u8>>> {
    let mut ring = KeyRing::new();
    ring.insert(rec.header.epoch, key.clone());
    seal::open(&ring, &rec.header, &rec.body).ok()
}

/// Whether a delivered key opens what this machine holds at its epoch: a key that opens none of it is not the epoch's key.
/// What a key set aside opens was written under a removal that lost, and says nothing of this one. With nothing else held at
/// the epoch there is nothing to prove it with, and the signature stands alone.
fn opens_what_is_held(ctx: &Ctx, collection: &str, epoch: u32, sealed: &str) -> bool {
    let public = ed25519_dalek::SigningKey::from_bytes(ctx.me.private).verifying_key().to_bytes();
    let Some(key) = super::keys::open_sealed(sealed, &public, ctx.me.private, collection, epoch) else { return false };
    let Ok(held) = log::held_at(ctx.conn, collection, epoch) else { return false };
    let lost: Vec<Key> = ctx.keys.aside(collection).into_iter().filter_map(|(at, key)| (at == epoch).then_some(key)).collect();
    let mut proof = held.iter().filter(|rec| !lost.iter().any(|old| open_with(old, rec).is_some())).peekable();
    proof.peek().is_none() || proof.any(|rec| open_with(&key, rec).is_some())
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

/// A membership change signed by this machine and taken into its own chain (the key epoch moves too, for a removal):
/// the entry to hand to the other members. Nothing is signed unless this install holds the lock.
pub fn change(ctx: &mut Ctx, collection: &str, change: Change) -> Result<Entry, OpError> {
    gate(ctx)?;
    // A removal starts the next key epoch: its key is made first, fresh (one left by an earlier attempt is never
    // reused), so no member is removed that cannot be given one. If the removal is not then signed and taken, the key
    // is forgotten again, so no key exists for an epoch that has not started.
    let starts = if matches!(change, Change::Remove { .. }) { Some(chain_epoch(ctx, collection)? + 1) } else { None };
    if let Some(next) = starts {
        ctx.keys.discard(collection, next);
        if !ctx.keys.mint(collection, next) {
            return Err(OpError::NoKey);
        }
    }
    let done = sign_and_take(ctx, collection, change);
    if let (Err(_), Some(next)) = (&done, starts) {
        ctx.keys.discard(collection, next);
    }
    done
}

fn chain_epoch(ctx: &Ctx, collection: &str) -> Result<u32, OpError> {
    let chain = ctx.chains.get(collection).ok_or(OpError::NotMember)?;
    Ok(chain.state(collection).map_err(|_| OpError::Bad)?.epoch)
}

fn sign_and_take(ctx: &mut Ctx, collection: &str, change: Change) -> Result<Entry, OpError> {
    let chain = ctx.chains.get_mut(collection).ok_or(OpError::NotMember)?;
    let entry = chain.next(ctx.me.private, collection, ctx.me.id, change).ok_or(OpError::Bad)?;
    let before = chain.clone();
    chain.take(collection, entry.clone()).map_err(|_| OpError::Bad)?;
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
    let removed_before = matches!(standing(ctx, &req.collection, caller), Standing::Former);
    let at_once = !removed_before && state.policy == Policy::AutoProven && AUTO_JOIN_KINDS.contains(&kind.as_str()) && proof_enough;
    if !already && !at_once {
        // A Vault holds secrets: a machine that is not proven to be the person's own is not queued for a person to be asked about; it is
        // answered as a stranger is.
        if PAIRED_ONLY_KINDS.contains(&kind.as_str()) && !ctx.proof.auto_proven(caller) {
            return Err(OpError::NotMember);
        }
        return wait_for_person(ctx, &req.collection, &req.subject);
    }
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
    let at = ctx.pending.iter().position(|p| p.collection == collection && p.subject.id == machine).ok_or(OpError::Bad)?;
    let subject = ctx.pending[at].subject.clone();
    keys_or_refuse(ctx, collection, &subject)?;
    ctx.pending.remove(at);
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
    reissue_with(conn, signer, ring, &[], collection, now_ms)
}

/// [`reissue`], and also what this machine sealed with a key since set aside (`lost`, each with its epoch), its removal
/// having lost a fork: the others do not have that key, so each such record is opened with it and sealed with the current one.
pub fn reissue_with(conn: &Connection, signer: &mut Signer, ring: &KeyRing, lost: &[(u32, Key)], collection: &str, now_ms: i64) -> Result<usize, SyncError> {
    let under_lost_key = |rec: &Record| lost.iter().filter(|(at, _)| *at == rec.header.epoch).find_map(|(_, key)| open_with(key, rec));
    let cut = log::cut_off(conn, collection, signer.machine)?;
    for rec in &cut {
        // On top of the newest version of the record the others hold, which is not the one that was cut off: they never had it.
        let base = log::counted_version(conn, collection, &rec.header.record)?;
        if rec.header.tombstone {
            log::append_local_after(conn, signer, collection, &rec.header.record, true, now_ms, base, |_| Ok(Vec::new()))?;
        } else {
            let plain = match under_lost_key(rec) {
                Some(plain) => plain,
                None => seal::open(ring, &rec.header, &rec.body).map_err(|e| SyncError::Seal(format!("{e:?}")))?,
            };
            log::append_local_after(conn, signer, collection, &rec.header.record, false, now_ms, base, seal::sealer(ring, &plain))?;
        }
    }
    let mut written = cut.len();
    if !lost.is_empty() {
        // The others may hold these as they stand, so the new write goes on top of them.
        for rec in log::own_current(conn, collection, signer.machine)? {
            let Some(plain) = under_lost_key(&rec) else { continue };
            let base = Some(rec.header.version.clone());
            log::append_local_after(conn, signer, collection, &rec.header.record, false, now_ms, base, seal::sealer(ring, &plain))?;
            written += 1;
        }
    }
    Ok(written)
}

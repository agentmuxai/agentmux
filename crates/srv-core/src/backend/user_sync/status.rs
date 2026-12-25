// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! What the last rounds of each collection said, kept in memory for the Vault pane's state line: in sync, behind by some changes, some made
//! here not with another machine yet, or the other machines not reached. Nothing here is kept across a start: a machine that has not had a round yet says nothing, and a line
//! older than [`STALE_MS`] is not shown (the loop looks again every few minutes, so a silent loop is itself worth not claiming "in sync").

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::round::Ended;

/// How long a round's word counts: a few of the loop's looks.
pub const STALE_MS: i64 = 15 * 60 * 1000;

/// What the Vault pane says of a collection's other machines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// The last round with a machine that answered left nothing behind.
    InSync { at_ms: i64 },
    /// The machines that answered hold this many more changes than this machine has taken yet.
    Behind { by: u64, at_ms: i64 },
    /// A machine that answered lacks this many changes made here.
    Unsent { by: u64, at_ms: i64 },
    /// The machine `peer` sends nothing until its person answers what it asks of them.
    PeerAsks { peer: String, at_ms: i64 },
    /// No machine answered.
    Unreachable { at_ms: i64 },
    /// The machine `peer` answered that it does not share this collection with this machine.
    NotListed { peer: String, at_ms: i64 },
    /// A machine that answered took not all it was given, or gave what was not taken; `clock` when for a date ahead.
    Refused { clock: bool, at_ms: i64 },
}

#[derive(Debug, Clone, Copy)]
struct Seen {
    at_ms: i64,
    reached: bool,
    /// The round ended waiting for a person: nothing but the member entries was exchanged.
    paused: bool,
    behind: u64,
    /// Something was refused in the round; `true` when for a date ahead.
    refused: Option<bool>,
    /// The peer waits for its person (`Round::peer_asks`).
    asks: bool,
    /// Changes made here that the peer did not hold (`Round::unsent`).
    unsent: u64,
    /// The peer answered that it does not list this machine. Kept past [`STALE_MS`]: it may be asked again only that much later.
    left_out: bool,
}

static SEEN: Mutex<BTreeMap<(String, String), Seen>> = Mutex::new(BTreeMap::new());

fn seen() -> MutexGuard<'static, BTreeMap<(String, String), Seen>> {
    SEEN.lock().unwrap_or_else(|e| e.into_inner())
}

/// When a round with a machine of a collection ended with both holding the same; gone once a later one ends otherwise.
static SAME: Mutex<BTreeMap<(String, String), i64>> = Mutex::new(BTreeMap::new());

fn same() -> MutexGuard<'static, BTreeMap<(String, String), i64>> {
    SAME.lock().unwrap_or_else(|e| e.into_inner())
}

/// Notes what a round of `collection` with `peer` says of the two holding the same.
pub fn note_same(collection: &str, peer: &str, at_ms: i64, ended: &Ended) {
    let key = (collection.to_string(), peer.to_string());
    if matches!(ended, Ended::Synced) {
        same().insert(key, at_ms);
    } else {
        same().remove(&key);
    }
}

/// Whether the latest round of `collection` with `peer` ended with both holding the same, and lately.
pub fn same_lately(collection: &str, peer: &str, now_ms: i64) -> bool {
    same().get(&(collection.to_string(), peer.to_string())).is_some_and(|at| now_ms - at <= STALE_MS)
}

/// The machines that answered once that they do not list this one, and have not been heard otherwise since.
static SAID_ONCE: Mutex<BTreeSet<(String, String)>> = Mutex::new(BTreeSet::new());

fn said_once() -> MutexGuard<'static, BTreeSet<(String, String)>> {
    SAID_ONCE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Notes how a round of `collection` with the machine `peer` ended and how many changes it left behind. A round that says nothing of the
/// machines' reach (this install does not hold the lock, the collection is not here, the machine was removed, a store error) is not noted.
pub fn note(collection: &str, peer: &str, at_ms: i64, ended: &Ended, behind: u64) {
    note_same(collection, peer, at_ms, ended);
    let reached = match ended {
        Ended::Synced | Ended::Paused | Ended::Distrusted(_) => true,
        Ended::Unreachable(_) | Ended::PeerIdle | Ended::NotAMemberThere => false,
        _ => return,
    };
    let left_out = matches!(ended, Ended::NotAMemberThere);
    let key = (collection.to_string(), peer.to_string());
    // One such answer can come from a computer that has not heard of this one yet, so it is said from the second in a row.
    // Until then nothing is said of that computer.
    if !left_out {
        said_once().remove(&key);
    } else if said_once().insert(key.clone()) {
        seen().remove(&key);
        return;
    }
    let distrusted = matches!(ended, Ended::Distrusted(_)).then_some(false);
    seen().insert(key, Seen { at_ms, reached, paused: matches!(ended, Ended::Paused), behind: if reached { behind } else { 0 }, refused: distrusted, asks: false, unsent: 0, left_out });
}

/// Adds to the round just noted the kinds of the records it had refused (`Round::refused`), if it had any.
pub fn refused(collection: &str, peer: &str, kinds: &[String]) {
    if kinds.is_empty() {
        return;
    }
    // Nor does such a round count as both holding the same.
    same().remove(&(collection.to_string(), peer.to_string()));
    if let Some(s) = seen().get_mut(&(collection.to_string(), peer.to_string())) {
        s.refused = Some(kinds.iter().any(|k| k == "skew"));
    }
}

/// Adds to the round just noted that the peer sends nothing until its person answers.
pub fn asking(collection: &str, peer: &str) {
    if let Some(s) = seen().get_mut(&(collection.to_string(), peer.to_string())) {
        s.asks = true;
    }
}

/// Adds to the round just noted how many changes made here the peer did not hold when it ended.
pub fn unsent(collection: &str, peer: &str, by: u64) {
    if let Some(s) = seen().get_mut(&(collection.to_string(), peer.to_string())) {
        s.unsent = by;
    }
}

/// Why this machine cannot share a Vault at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    /// This machine has no agent to sign its requests with.
    NoAgent,
    /// The Vault key could not be read or made here.
    NoKey,
}

static NO_AGENT: AtomicBool = AtomicBool::new(false);
static NO_KEY: AtomicBool = AtomicBool::new(false);

/// Sets or clears a reason this machine cannot share. Whether that changed it, so the loop says it once.
pub fn set_blocked(block: Block, on: bool) -> bool {
    let flag = match block {
        Block::NoAgent => &NO_AGENT,
        Block::NoKey => &NO_KEY,
    };
    flag.swap(on, Ordering::SeqCst) != on
}

/// The reason this machine cannot share, if there is one.
pub fn blocked() -> Option<Block> {
    first_block(NO_AGENT.load(Ordering::SeqCst), NO_KEY.load(Ordering::SeqCst))
}

fn first_block(no_agent: bool, no_key: bool) -> Option<Block> {
    if no_agent {
        Some(Block::NoAgent)
    } else if no_key {
        Some(Block::NoKey)
    } else {
        None
    }
}

static LAST_ENDED: Mutex<BTreeMap<(String, String), &'static str>> = Mutex::new(BTreeMap::new());

/// Notes how the latest round of `collection` with `peer` ended (`label`): whether that is not what the round before it said, so the loop
/// writes a line when a machine stops answering or answers again, and not at every look.
pub fn ended_changed(collection: &str, peer: &str, label: &'static str) -> bool {
    let mut last = LAST_ENDED.lock().unwrap_or_else(|e| e.into_inner());
    last.insert((collection.to_string(), peer.to_string()), label) != Some(label)
}

/// How long a restore that a round put right stays in the pane's word.
pub const RESTORED_MS: i64 = 60 * 60 * 1000;

/// What a round that found this machine restored from a backup took back: how many of its own records, from which machine (its id), when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restored {
    pub count: u64,
    pub by: String,
    pub at_ms: i64,
}

static RESTORED: Mutex<BTreeMap<String, Restored>> = Mutex::new(BTreeMap::new());

fn restored_map() -> MutexGuard<'static, BTreeMap<String, Restored>> {
    RESTORED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Notes that a round with the machine `by` took back `count` of this machine's own records of `collection`, which it had lost. It is
/// kept for [`RESTORED_MS`] and not across a start: the hold that kept this machine's writes back lasts only as long as the round that ends it.
pub fn note_restored(collection: &str, count: u64, by: &str, at_ms: i64) {
    if count > 0 {
        restored_map().insert(collection.to_string(), Restored { count, by: by.to_string(), at_ms });
    }
}

/// The restore a round put right in `collection` within [`RESTORED_MS`], if there was one.
pub fn restored(collection: &str, now_ms: i64) -> Option<Restored> {
    restored_map().get(collection).filter(|r| now_ms - r.at_ms <= RESTORED_MS).cloned()
}

/// Forgets what was noted of `collection` (it was stopped here).
pub fn forget(collection: &str) {
    restored_map().remove(collection);
    seen().retain(|(c, _), _| c != collection);
    same().retain(|(c, _), _| c != collection);
    told().remove(collection);
    said_once().retain(|(c, _)| c != collection);
    LAST_ENDED.lock().unwrap_or_else(|e| e.into_inner()).retain(|(c, _), _| c != collection);
}

/// How much later than what the pane was told the line's time may get before it is told again: it counts up from that time.
pub const TELL_AGAIN_MS: i64 = 5 * 60 * 1000;

/// What the pane was last told of a collection: its line, without the time; that time; and the machines reached.
struct Shown {
    line: Option<Line>,
    at_ms: i64,
    reached: BTreeSet<String>,
}
static TOLD: Mutex<BTreeMap<String, Shown>> = Mutex::new(BTreeMap::new());

fn told() -> MutexGuard<'static, BTreeMap<String, Shown>> {
    TOLD.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the pane is to read what the rounds say of `collection` again, asked with the peers it `listed` now: what they say
/// differs from what it was told, so a computer that stops answering is told of; or its time is more than [`TELL_AGAIN_MS`]
/// later. The pane reads it again only when told to.
pub fn changed_since_told(collection: &str, now_ms: i64, listed: impl Fn(&str) -> bool) -> bool {
    let mut line = line_among(collection, now_ms, &listed);
    let at_ms = line.as_mut().map_or(0, Line::take_time);
    let reached: BTreeSet<String> = reached(collection, now_ms).into_iter().filter(|peer| listed(peer)).collect();
    let mut told = told();
    let same = told.get(collection).is_some_and(|t| t.line == line && t.reached == reached && at_ms - t.at_ms <= TELL_AGAIN_MS);
    if !same {
        told.insert(collection.to_string(), Shown { line, at_ms, reached });
    }
    !same
}

impl Line {
    /// The line's time, leaving none in it, so that two lines can be compared without it.
    fn take_time(&mut self) -> i64 {
        match self {
            Line::InSync { at_ms }
            | Line::Behind { at_ms, .. }
            | Line::Unsent { at_ms, .. }
            | Line::PeerAsks { at_ms, .. }
            | Line::Unreachable { at_ms }
            | Line::NotListed { at_ms, .. }
            | Line::Refused { at_ms, .. } => std::mem::take(at_ms),
        }
    }
}

/// The machines a round of `collection` has reached within [`STALE_MS`].
pub fn reached(collection: &str, now_ms: i64) -> BTreeSet<String> {
    seen().iter().filter(|((c, _), s)| c == collection && s.reached && !s.paused && now_ms - s.at_ms <= STALE_MS).map(|((_, peer), _)| peer.clone()).collect()
}

/// What to say of `collection` at `now_ms`, from the rounds noted within [`STALE_MS`]; none when there are none.
pub fn line(collection: &str, now_ms: i64) -> Option<Line> {
    line_among(collection, now_ms, |_| true)
}

/// [`line`] from the rounds with the peers `listed` answers for: one that is no longer in the collection says nothing of it.
pub fn line_among(collection: &str, now_ms: i64, listed: impl Fn(&str) -> bool) -> Option<Line> {
    let (peers, recent): (Vec<String>, Vec<Seen>) = seen().iter().filter(|((c, peer), s)| c == collection && listed(peer) && (s.left_out || now_ms - s.at_ms <= STALE_MS)).map(|((_, peer), s)| (peer.clone(), *s)).unzip();
    let newest = recent.iter().map(|s| s.at_ms).max()?;
    let answered: Vec<&Seen> = recent.iter().filter(|s| s.reached).collect();
    let left_out = peers.iter().zip(&recent).filter(|(_, s)| s.left_out).max_by_key(|(_, s)| s.at_ms).map(|(peer, s)| Line::NotListed { peer: peer.clone(), at_ms: s.at_ms });
    if answered.is_empty() {
        return Some(left_out.unwrap_or(Line::Unreachable { at_ms: newest }));
    }
    // A date ahead is said first: the person can put it right.
    if let Some((clock, at_ms)) = answered.iter().filter_map(|s| s.refused.map(|clock| (clock, s.at_ms))).max() {
        return Some(Line::Refused { clock, at_ms });
    }
    let by = answered.iter().map(|s| s.behind).max().unwrap_or(0);
    let at_ms = answered.iter().map(|s| s.at_ms).max().unwrap_or(newest);
    if by > 0 {
        return Some(Line::Behind { by, at_ms });
    }
    if left_out.is_some() {
        return left_out;
    }
    let asks = peers.into_iter().zip(&recent).filter(|(_, s)| s.reached && s.asks).max_by_key(|(_, s)| s.at_ms);
    let unsent = answered.iter().map(|s| s.unsent).max().unwrap_or(0);
    Some(match asks {
        Some((peer, s)) => Line::PeerAsks { peer, at_ms: s.at_ms },
        None if unsent > 0 => Line::Unsent { by: unsent, at_ms },
        None => Line::InSync { at_ms },
    })
}

#[cfg(test)]
#[path = "status_tests.rs"]
mod tests;

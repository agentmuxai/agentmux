// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The turn gate (docs/specs/SPEC_SENSITIVE_JEKT_TURN_GATE_2026_11_26.md): an agent that was sent a message AgentMux could not
//! prove (`ESCALATE=required`) is marked, and until the person speaks in its own pane a call of the agent to a dangerous operation is
//! refused by AgentMux, whatever the agent was told or decided.
//!
//! - **The mark** is set where the message is delivered, by the decision that renders the marker, and lifted by the person's own
//!   input in the agent's pane ([`person_spoke`]). It is kept with the agent's block and survives a restart of AgentMux. Under
//!   `shadow` a message of the agent's own also ends a day after the last of them, and the mark of a block that no longer
//!   exists is removed ([`expire_marks`]).
//! - **The calls** are the rows of [`ROWS`]: one table, by method and route. A call that is on no row is free.
//! - **The mode** is the setting `turn_gate`: `off`, `shadow` (the default: the gate only counts what it would refuse) or `enforce`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::blockcontroller::health::TurnOrigin;
use super::message_origin::MessageOrigin;
pub use super::turn_gate_rows::{harness_matcher, harness_row, BODY_ROWS, HARNESS_TOOLS, REMOTE_READS, ROWS};
use super::turn_gate_rows::{REMOTE_OP_ROUTE, REMOTE_OP_ROW};

/// The setting that says whether the gate counts, refuses or does nothing.
pub const SETTING: &str = "turn_gate";

/// What a refused call is told: it needs the person, and where the person answers.
pub const NEEDS_PERSON: &str =
    "needs_person: a message AgentMux could not prove reached this agent, so this call waits for the person, who is asked in this agent's pane. Message with action verify and no msgid shows which messages hold this. Carry on with other work, tell the person here what you were asked to do, and try the call again once they have answered";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateMode {
    Off,
    Shadow,
    Enforce,
}

impl GateMode {
    /// The mode a setting's value stands for: `off` and `enforce` by name, anything else (including no value) `shadow`.
    pub fn from_setting(value: Option<&serde_json::Value>) -> Self {
        match value.and_then(serde_json::Value::as_str).map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("off") => Self::Off,
            Some("enforce") => Self::Enforce,
            _ => Self::Shadow,
        }
    }
}

/// What marked an agent: the message that did, by who sent it and how far it was proven. Never its body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Stored")]
pub struct Mark {
    pub from: String,
    pub trust: String,
    pub msg_id: String,
    pub at_ms: u64,
    /// The roots of the message this mark names: the agents (their blocks) whose own unproven messages it was carried from.
    /// Empty when a message AgentMux could not prove marked this agent itself.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub roots: Vec<String>,
    /// As [`Holder::since_ms`], for the message the mark names.
    pub since_ms: u64,
    /// As [`Holder::ended`], for the message the mark names.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ended: Vec<Ended>,
    /// The other messages that hold this mark, besides the one it names. The mark stands while any message holds it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<Holder>,
}

/// A message that holds a mark besides the one the mark names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holder {
    pub from: String,
    pub trust: String,
    pub msg_id: String,
    /// As [`Mark::roots`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roots: Vec<String>,
    /// When it arrived; for carried messages that stand as one, when the first of them did. 0 when that was not recorded.
    #[serde(default)]
    pub since_ms: u64,
    /// The roots it was carried from that ended while it still held the mark.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ended: Vec<Ended>,
}

/// A root of a carried message that ended, and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ended {
    pub root: String,
    pub at_ms: u64,
}

/// A mark as the file holds it. One written before a mark had `roots` names the one `root` its whole mark was carried from.
#[derive(Deserialize)]
struct Stored {
    from: String,
    trust: String,
    msg_id: String,
    at_ms: u64,
    #[serde(default)]
    roots: Vec<String>,
    #[serde(default)]
    root: String,
    #[serde(default)]
    since_ms: u64,
    #[serde(default)]
    ended: Vec<Ended>,
    #[serde(default)]
    earlier: Vec<Holder>,
}

impl From<Stored> for Mark {
    fn from(s: Stored) -> Self {
        // A mark written before it had `since_ms` says when by `at_ms`.
        let since_ms = if s.since_ms == 0 { s.at_ms } else { s.since_ms };
        let mut mark = Mark { from: s.from, trust: s.trust, msg_id: s.msg_id, at_ms: s.at_ms, roots: s.roots, since_ms, ended: s.ended, earlier: s.earlier };
        if !s.root.is_empty() {
            for roots in std::iter::once(&mut mark.roots).chain(mark.earlier.iter_mut().map(|h| &mut h.roots)) {
                if roots.is_empty() {
                    roots.push(s.root.clone());
                }
            }
        }
        mark
    }
}

/// How many other messages a mark keeps by id. Past this it keeps one holder with no id and no root, which no confirm names
/// and no root ends, so only the person lifts it.
const MAX_EARLIER: usize = 32;

/// The roots of one message seen twice (a task started and then claimed): every root of either, or none, the agent's own,
/// when either was its own.
fn merge_roots(have: &mut Vec<String>, more: &[String]) {
    if have.is_empty() || more.is_empty() {
        have.clear();
        return;
    }
    have.extend_from_slice(more);
    have.sort_unstable();
    have.dedup();
}

/// Keep that `root` ended at `now_ms`: one entry a root, its latest end, however often it is carried again and ends again.
fn note_ended(ended: &mut Vec<Ended>, root: &str, now_ms: u64) {
    ended.retain(|e| e.root != root);
    ended.push(Ended { root: root.to_string(), at_ms: now_ms });
}

/// Take `root`, which ended at `now_ms`, out of one message's roots. Whether the message still holds the mark: one carried
/// from nothing else does not.
fn still_holds(roots: &mut Vec<String>, ended: &mut Vec<Ended>, root: &str, now_ms: u64) -> bool {
    let before = roots.len();
    roots.retain(|r| r != root);
    if roots.len() == before {
        return true;
    }
    if roots.is_empty() {
        return false;
    }
    note_ended(ended, root, now_ms);
    true
}

impl Mark {
    /// Keep `holder` among the messages that hold this mark.
    fn hold(&mut self, mut holder: Holder) {
        if holder.msg_id == self.msg_id {
            merge_roots(&mut self.roots, &holder.roots);
            self.since_ms = self.since_ms.min(holder.since_ms);
            return;
        }
        if let Some(same) = self.earlier.iter_mut().find(|h| h.msg_id == holder.msg_id) {
            merge_roots(&mut same.roots, &holder.roots);
            same.since_ms = same.since_ms.min(holder.since_ms);
            return;
        }
        // Messages carried from the same roots end together: one of them stands for all, since the first of them.
        if !holder.roots.is_empty() {
            if self.roots == holder.roots {
                self.since_ms = self.since_ms.min(holder.since_ms);
                return;
            }
            if let Some(same) = self.earlier.iter_mut().find(|h| h.roots == holder.roots) {
                same.since_ms = same.since_ms.min(holder.since_ms);
                return;
            }
        }
        if self.earlier.len() >= MAX_EARLIER {
            if self.earlier.iter().any(|h| h.msg_id.is_empty()) {
                return;
            }
            holder.msg_id = String::new();
            holder.roots = Vec::new();
        }
        self.earlier.push(holder);
    }

    /// The message this mark names, as a holder.
    fn named(&self) -> Holder {
        Holder { from: self.from.clone(), trust: self.trust.clone(), msg_id: self.msg_id.clone(), roots: self.roots.clone(), since_ms: self.since_ms, ended: self.ended.clone() }
    }

    /// Every message that holds this mark, the one it names among them, the oldest first.
    pub fn messages(&self) -> Vec<Holder> {
        let mut all: Vec<Holder> = self.earlier.iter().cloned().chain(std::iter::once(self.named())).collect();
        all.sort_by_key(|h| h.since_ms);
        all
    }

    /// The message it names holds it no more: name the next that does. Whether there is one.
    fn name_next(&mut self) -> bool {
        let Some(next) = self.earlier.pop() else { return false };
        (self.from, self.trust, self.msg_id, self.roots) = (next.from, next.trust, next.msg_id, next.roots);
        (self.since_ms, self.ended) = (next.since_ms, next.ended);
        true
    }

    /// Whether a message of the agent's own holds this mark, so that what it passes on is rooted at it.
    fn is_root(&self) -> bool {
        self.roots.is_empty() || self.earlier.iter().any(|h| h.roots.is_empty())
    }

    /// The roots a message of work from this agent (`block_id`) carries: itself when a message of its own holds the mark, and
    /// every root of what was carried to it.
    fn roots_passed_on(&self, block_id: &str) -> Vec<String> {
        let carried = self.roots.iter().chain(self.earlier.iter().flat_map(|h| &h.roots)).cloned();
        let mut roots: Vec<String> = carried.chain(self.is_root().then(|| block_id.to_string())).collect();
        roots.sort_unstable();
        roots.dedup();
        roots
    }
}

/// What a root's end did to the other marks: the agents whose marks ended with it, and those whose mark names another message now.
#[derive(Default)]
struct Touched {
    ended: Vec<String>,
    renamed: Vec<String>,
}

/// How long a message of the agent's own holds its mark under `shadow` after the last of them, with nobody to lift it: a mark
/// that never ends marks every agent it was carried to for good, and then says nothing. What was carried ends with its roots.
pub const EXPIRE_MS: u64 = 24 * 60 * 60 * 1000;

/// The marks, by the agent's block.
#[derive(Default)]
struct Marks {
    held: HashMap<String, Mark>,
    file: Option<PathBuf>,
    /// How many times the marks changed: a write of an older state never replaces a newer one.
    version: u64,
    /// The version last written to the file, shared with the writes that are waiting.
    written: std::sync::Arc<Mutex<u64>>,
}

/// The marks as they were after one change, to be written to their file once the lock on the marks is let go.
struct Snapshot {
    file: PathBuf,
    text: String,
    version: u64,
    written: std::sync::Arc<Mutex<u64>>,
}

impl Snapshot {
    /// Write the file: a write that fails is logged, and the marks stay held in memory.
    fn write(self) {
        let mut written = self.written.lock().unwrap_or_else(|e| e.into_inner());
        if self.version <= *written {
            return;
        }
        let temp = self.file.with_extension("tmp");
        match std::fs::write(&temp, &self.text).and_then(|()| std::fs::rename(&temp, &self.file)) {
            Ok(()) => *written = self.version,
            Err(error) => tracing::warn!(%error, "[gate] could not write the marks of agents that need the person"),
        }
    }
}

impl Marks {
    fn set(&mut self, block_id: &str, mut mark: Mark) -> Option<Snapshot> {
        // The newest message names the mark; the ones that held it before still do.
        if let Some(old) = self.held.get(block_id) {
            for holder in old.earlier.iter().cloned().chain(std::iter::once(old.named())) {
                mark.hold(holder);
            }
        }
        self.held.insert(block_id.to_string(), mark);
        self.snapshot()
    }

    /// The person released the agent in `block_id`: its mark goes, and what was carried from it. Whether it had a mark, what
    /// that did to the others, and what to write.
    fn clear(&mut self, block_id: &str) -> (bool, Touched, Option<Snapshot>) {
        if self.held.remove(block_id).is_none() {
            return (false, Touched::default(), None);
        }
        let mut touched = Touched::default();
        self.end_root(block_id, agentmux_common::time::now_ms_u64(), &mut touched);
        (true, touched, self.snapshot())
    }

    /// Another message holds the mark the agent in `block_id` has, which keeps naming the one it named. One of the agent's
    /// own starts the mark's day again; a carried one does not, or two agents that send each other work would never see it end.
    fn hold(&mut self, block_id: &str, holder: Holder, at_ms: u64) -> Option<Snapshot> {
        let mark = self.held.get_mut(block_id)?;
        if holder.roots.is_empty() {
            mark.at_ms = mark.at_ms.max(at_ms);
        }
        mark.hold(holder);
        self.snapshot()
    }

    /// `root` ended at `now_ms` (the person released it, its day is over, or no message of its own holds its mark): every
    /// message carried from it alone holds nothing more, and a mark no message holds is gone.
    fn end_root(&mut self, root: &str, now_ms: u64, touched: &mut Touched) {
        self.held.retain(|block, mark| {
            mark.earlier.retain_mut(|h| still_holds(&mut h.roots, &mut h.ended, root, now_ms));
            if still_holds(&mut mark.roots, &mut mark.ended, root, now_ms) {
                return true;
            }
            let held = mark.name_next();
            let list = if held { &mut touched.renamed } else { &mut touched.ended };
            list.push(block.clone());
            held
        });
    }

    /// End the messages of its own that a mark holds once its day is over at `now_ms`, then what was carried from an agent
    /// that is no root: what was carried from one that still is ends with it, however old. What the other marks lost.
    fn expire(&mut self, now_ms: u64) -> (Touched, Option<Snapshot>) {
        let mut touched = Touched::default();
        let mut changed = false;
        self.held.retain(|block, mark| {
            if now_ms.saturating_sub(mark.at_ms) < EXPIRE_MS || !mark.is_root() {
                return true;
            }
            changed = true;
            mark.earlier.retain(|h| !h.roots.is_empty());
            if !mark.roots.is_empty() {
                return true;
            }
            let held = mark.name_next();
            let list = if held { &mut touched.renamed } else { &mut touched.ended };
            list.push(block.clone());
            held
        });
        let carried = self.held.values().flat_map(|m| m.roots.iter().chain(m.earlier.iter().flat_map(|h| &h.roots)));
        let mut stale: Vec<String> = carried.filter(|root| !self.held.get(root.as_str()).is_some_and(Mark::is_root)).cloned().collect();
        stale.sort_unstable();
        stale.dedup();
        for root in &stale {
            self.end_root(root, now_ms, &mut touched);
        }
        let snapshot = if changed || !stale.is_empty() { self.snapshot() } else { None };
        (touched, snapshot)
    }

    /// Remove the marks of the blocks in `blocks`, which no longer exist. A message carried from one of them, alone or with
    /// others, can no longer be answered at every root: it stays, as its receiver's own, with a day from `now_ms`.
    fn drop_blocks(&mut self, blocks: &[String], now_ms: u64) -> (Vec<String>, Option<Snapshot>) {
        let gone: Vec<String> = blocks.iter().filter(|block| self.held.remove(block.as_str()).is_some()).cloned().collect();
        for mark in self.held.values_mut() {
            let mut orphaned = false;
            let messages = std::iter::once((&mut mark.roots, &mut mark.ended)).chain(mark.earlier.iter_mut().map(|h| (&mut h.roots, &mut h.ended)));
            for (roots, ended) in messages {
                if roots.iter().any(|root| gone.contains(root)) {
                    for root in roots.iter().filter(|root| gone.contains(root)) {
                        note_ended(ended, root, now_ms);
                    }
                    roots.clear();
                    orphaned = true;
                }
            }
            if orphaned {
                mark.at_ms = mark.at_ms.max(now_ms);
            }
        }
        let snapshot = if gone.is_empty() { None } else { self.snapshot() };
        (gone, snapshot)
    }

    /// The message `msg_id` was confirmed: it holds the mark on `block_id` no more. Whether that lifted the mark (no other
    /// message held it), what it did to the others, and what to write. A message carried from another agent is not confirmed
    /// here: it ends with its roots.
    fn confirm(&mut self, block_id: &str, msg_id: &str) -> (bool, Touched, Option<Snapshot>) {
        let mut touched = Touched::default();
        let Some(mark) = self.held.get_mut(block_id).filter(|_| !msg_id.is_empty()) else { return (false, touched, None) };
        let before = mark.earlier.len();
        mark.earlier.retain(|h| h.msg_id != msg_id || !h.roots.is_empty());
        let named = mark.msg_id == msg_id && mark.roots.is_empty();
        if !named && mark.earlier.len() == before {
            return (false, touched, None);
        }
        let lifted = named && !mark.name_next();
        // With no message of its own left, the agent is no root any more.
        let ended_as_root = lifted || !mark.is_root();
        if named && !lifted {
            touched.renamed.push(block_id.to_string());
        }
        if lifted {
            self.held.remove(block_id);
        }
        if ended_as_root {
            self.end_root(block_id, agentmux_common::time::now_ms_u64(), &mut touched);
        }
        (lifted, touched, self.snapshot())
    }

    /// Read the marks kept in `file`, and keep writing them there.
    fn open(&mut self, file: PathBuf) {
        self.held = std::fs::read_to_string(&file).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        self.file = Some(file);
    }

    fn snapshot(&mut self) -> Option<Snapshot> {
        let file = self.file.clone()?;
        self.version += 1;
        serde_json::to_string(&self.held).ok().map(|text| Snapshot { file, text, version: self.version, written: self.written.clone() })
    }
}

static MARKS: Mutex<Option<Marks>> = Mutex::new(None);

fn with_marks<T>(f: impl FnOnce(&mut Marks) -> T) -> T {
    f(MARKS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Marks::default))
}

/// Keep the marks in `file` from now on, and take the ones it holds (the marks survive a restart).
pub fn open(file: PathBuf) {
    with_marks(|marks| marks.open(file));
}

/// Mark the agent in `block_id`: a message AgentMux could not prove was delivered to it.
pub fn mark(block_id: &str, from: &str, trust: &str, msg_id: &str, at_ms: u64) {
    set(block_id, Mark { from: from.to_string(), trust: trust.to_string(), msg_id: msg_id.to_string(), at_ms, roots: Vec::new(), since_ms: at_ms, ended: Vec::new(), earlier: Vec::new() });
}

/// Mark the agent in `block_id` with the marks of `roots`, which a message of work from a marked agent carried to it. An agent
/// that is already marked keeps the mark it has, which this message now holds too.
pub fn mark_carried(block_id: &str, from: &str, trust: &str, msg_id: &str, at_ms: u64, roots: &[String]) {
    let mut roots: Vec<String> = roots.iter().filter(|r| !r.is_empty() && *r != block_id).cloned().collect();
    roots.sort_unstable();
    roots.dedup();
    if roots.is_empty() {
        return;
    }
    if mark_of(block_id).is_some() {
        let holder = Holder { from: from.to_string(), trust: trust.to_string(), msg_id: msg_id.to_string(), roots, since_ms: at_ms, ended: Vec::new() };
        if let Some(snapshot) = with_marks(|marks| marks.hold(block_id, holder, at_ms)) {
            snapshot.write();
        }
        return;
    }
    set(block_id, Mark { from: from.to_string(), trust: trust.to_string(), msg_id: msg_id.to_string(), at_ms, roots, since_ms: at_ms, ended: Vec::new(), earlier: Vec::new() });
}

/// The blocks whose marks a message of work from the agent in `block_id` carries on: none when it is not marked.
pub fn roots_of(block_id: &str) -> Vec<String> {
    mark_of(block_id).map(|m| m.roots_passed_on(block_id)).unwrap_or_default()
}

/// Whether a message of its own holds the mark of the agent in `block_id`, so that it still stands as a root.
pub fn stands_as_root(block_id: &str) -> bool {
    mark_of(block_id).is_some_and(|m| m.is_root())
}

fn set(block_id: &str, mark: Mark) {
    let (from, trust) = (mark.from.clone(), mark.trust.clone());
    // The file is written after the lock on the marks is let go: a lookup never waits on the disk.
    if let Some(snapshot) = with_marks(|marks| marks.set(block_id, mark)) {
        snapshot.write();
    }
    tracing::info!(block_id, from, trust, "[gate] agent marked: a message that needs the person reached it");
    super::turn_gate_panel::announce(block_id);
}

/// The mark on the agent in `block_id`, if it has one.
pub fn mark_of(block_id: &str) -> Option<Mark> {
    with_marks(|marks| marks.held.get(block_id).cloned())
}

/// The panels and Allows of the marks that ended go, and the panels of those that name another message are told again.
fn tell(touched: &Touched) {
    for block in &touched.ended {
        super::turn_gate_panel::forget(block);
        super::turn_gate_send::forget(block);
    }
    for block in &touched.renamed {
        super::turn_gate_panel::announce(block);
    }
}

/// Every mark, with the block of the agent that holds it.
pub fn all_marks() -> Vec<(String, Mark)> {
    with_marks(|marks| marks.held.iter().map(|(block, mark)| (block.clone(), mark.clone())).collect())
}

/// Lift the mark on the agent in `block_id`. Whether it had one.
pub fn clear(block_id: &str) -> bool {
    let (was, touched, snapshot) = with_marks(|marks| marks.clear(block_id));
    if let Some(snapshot) = snapshot {
        snapshot.write();
    }
    // The person's release (their typing, or the panel's Clear) is the answer to every message that waited in these panes.
    for block in std::iter::once(block_id).chain(touched.ended.iter().map(String::as_str)) {
        super::leader_waiting::person_released(block);
    }
    if was {
        // Its panel and the Allows it was given go with the mark.
        super::turn_gate_panel::forget(block_id);
        super::turn_gate_send::forget(block_id);
        tell(&touched);
    }
    was
}

/// A leader confirmed the single message `msg_id` delivered to the agent in `block_id`. The mark is lifted only when no other
/// message holds it, and with it what was carried from that agent and from nothing else. Whether it was lifted.
pub fn confirm_message(block_id: &str, msg_id: &str) -> bool {
    let (lifted, touched, snapshot) = with_marks(|marks| marks.confirm(block_id, msg_id));
    let changed = snapshot.is_some();
    if let Some(snapshot) = snapshot {
        snapshot.write();
    }
    if lifted {
        super::turn_gate_panel::forget(block_id);
        super::turn_gate_send::forget(block_id);
    } else if changed {
        super::turn_gate_panel::announce(block_id);
    }
    tell(&touched);
    lifted
}

/// End the marks that end without the person, each with its panel and Allows: under `shadow`, those no message holds once
/// the day of their own messages is over at `now_ms`; in every mode, those of blocks for which `gone` says the block no
/// longer exists. Not the person's answer: a message that waits on them still does. How many ended.
pub fn expire_marks(mode: GateMode, now_ms: u64, gone: impl Fn(&str) -> bool) -> usize {
    // `gone` reads the store and the registrations, whose locks are held while a mark is set: asked with the marks let go.
    let marked: Vec<String> = with_marks(|marks| marks.held.keys().cloned().collect());
    let missing: Vec<String> = marked.into_iter().filter(|block| gone(block)).collect();
    let (dropped, snapshot) = with_marks(|marks| marks.drop_blocks(&missing, now_ms));
    if let Some(snapshot) = snapshot {
        snapshot.write();
    }
    super::turn_gate_send::roots_gone(&dropped);
    let mut touched = Touched { ended: dropped, renamed: Vec::new() };
    if mode == GateMode::Shadow {
        let (aged, snapshot) = with_marks(|marks| marks.expire(now_ms));
        if let Some(snapshot) = snapshot {
            snapshot.write();
        }
        touched.ended.extend(aged.ended);
        touched.renamed.extend(aged.renamed);
    }
    tell(&touched);
    for block in &touched.ended {
        tracing::info!(block_id = %block, "[gate] mark ended without the person");
    }
    touched.ended.len()
}

/// An input reached the agent in `block_id`: the person's own, typed in the agent's pane or sent to every pane from the Swarm, lifts
/// the mark. Nothing else does (the agent's reply, another agent's message, a schedule's fire, the person's message from a Chat pane).
pub fn person_spoke(block_id: &str, from: &MessageOrigin) {
    // Two agents' exchange (`exchange_limit`) starts again when a person speaks to either, in a Chat conversation too.
    if from.turn_origin() == TurnOrigin::User {
        crate::backend::exchange_limit::person_spoke(block_id);
    }
    if from.turn_origin() == TurnOrigin::User && !from.is_chat_user() && clear(block_id) {
        tracing::info!(block_id, "[gate] mark lifted: the person spoke in the agent's pane");
    }
}

/// Whether a call is gated, and which row of the table it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Gated(&'static str),
    Free,
}

fn matches(pattern: &str, path: &str) -> bool {
    let mut want = pattern.split('/');
    let mut have = path.split('/');
    loop {
        match (want.next(), have.next()) {
            (None, None) => return true,
            (Some(w), Some(h)) if w.starts_with(':') && !h.is_empty() => {}
            (Some(w), Some(h)) if w == h => {}
            _ => return false,
        }
    }
}

/// The row a call is by its route alone: gated, with the tool and action it is, or free.
pub fn classify(method: &str, path: &str) -> Row {
    ROWS.iter()
        .find(|(m, pattern, _)| *m == method && matches(pattern, path))
        .map_or(Row::Free, |(_, _, label)| Row::Gated(label))
}

/// Whether a route serves calls that only their body tells apart, so a marked agent's call to it is read before it is decided.
pub fn needs_body(method: &str, path: &str) -> bool {
    BODY_ROWS.iter().any(|(m, route, ..)| *m == method && *route == path) || (method == "POST" && path == REMOTE_OP_ROUTE)
}

/// The row a call is: its route's, else the one its body says.
pub fn classify_call(method: &str, path: &str, body: &[u8]) -> Row {
    if let Row::Gated(label) = classify(method, path) {
        return Row::Gated(label);
    }
    if !needs_body(method, path) {
        return Row::Free;
    }
    let json = serde_json::from_slice::<serde_json::Value>(body).ok();
    let field = |name: &str| json.as_ref().and_then(|v| v.get(name)).and_then(serde_json::Value::as_str);
    if method == "POST" && path == REMOTE_OP_ROUTE {
        return if field("op").is_some_and(|op| REMOTE_READS.contains(&op)) { Row::Free } else { Row::Gated(REMOTE_OP_ROW) };
    }
    BODY_ROWS
        .iter()
        .filter(|(m, route, ..)| *m == method && *route == path)
        .find(|(_, _, name, value, _)| match field(name) {
            Some(seen) => *value == "*" || seen == *value,
            None => *value == "*",
        })
        .map_or(Row::Free, |(.., label)| Row::Gated(label))
}

/// What the gate decided for one call of a marked or unmarked agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing to refuse: the agent is not marked, the call is free, or the gate is off.
    Allow,
    /// The call is refused, and in `shadow` it runs anyway: only counted.
    Refuse { row: &'static str, mark: Mark, enforced: bool },
}

/// What the gate does with `method` `path` and `body`, called by the agent in `block_id`.
pub fn check(mode: GateMode, block_id: &str, method: &str, path: &str, body: &[u8]) -> Verdict {
    if mode == GateMode::Off {
        return Verdict::Allow;
    }
    let Row::Gated(row) = classify_call(method, path, body) else { return Verdict::Allow };
    match mark_of(block_id) {
        Some(mark) => Verdict::Refuse { row, mark, enforced: mode == GateMode::Enforce },
        None => Verdict::Allow,
    }
}

static ENFORCING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Record the mode the setting names now, for the code that builds an agent's command line and has no settings to read.
pub fn note_mode(mode: GateMode) {
    ENFORCING.store(mode == GateMode::Enforce, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the gate was last seen on `enforce`.
pub fn enforcing() -> bool {
    ENFORCING.load(std::sync::atomic::Ordering::Relaxed)
}

/// What the agent list says of the gate for an agent on `provider`: `muxapi_only` when the gate is on and the provider's own tools are
/// not covered (only Claude Code's are, section 4A of the spec), else none.
pub fn scope_of(mode: GateMode, provider: &str) -> Option<&'static str> {
    (mode != GateMode::Off && !provider.eq_ignore_ascii_case("claude")).then_some("muxapi_only")
}

/// What the gate does with a harness tool the agent in `block_id` is about to run (`digest` identifies the call, `summary` is it in
/// words for the person): whether the call is refused. Under `shadow` it is only counted; under `enforce` it is put on the agent's
/// panel unless the person allowed this very call.
pub fn check_harness(mode: GateMode, block_id: &str, tool: &str, digest: &str, summary: &str, now_ms: u64) -> bool {
    use super::turn_gate_panel as panel;
    let Some(row) = harness_row(tool).filter(|_| mode != GateMode::Off) else { return false };
    let Some(mark) = mark_of(block_id) else { return false };
    note_refusal(row, &mark, mode == GateMode::Enforce);
    if mode != GateMode::Enforce {
        return false;
    }
    let id = panel::call_digest("HARNESS", tool, digest.as_bytes());
    if panel::take_harness_grant(block_id, &id, now_ms) {
        return false;
    }
    panel::refused(block_id, row, summary, &id);
    true
}

/// What the hook is told under `enforce` when the call is from a caller AgentMux cannot place as an agent here: it cannot tell whether
/// that agent waits for the person, so the call is not made until it can.
pub const UNPLACED: &str = "AgentMux could not tell which agent this call is from; retry";

/// Whether a check of one of the agent's own tools from a caller that names no agent known here is refused: under `enforce` it is, as
/// the answer cannot be told from "this agent needs the person"; under `shadow` it is counted as one that would be.
pub fn unplaced_harness(mode: GateMode, tool: &str) -> bool {
    let Some(row) = harness_row(tool).filter(|_| mode != GateMode::Off) else { return false };
    let count = bump(&format!("{row}|unplaced"));
    if count.is_power_of_two() {
        let what = if mode == GateMode::Enforce { "refused" } else { "would refuse" };
        tracing::warn!(row, count, "[gate] {what} a call of an agent AgentMux cannot place");
    }
    mode == GateMode::Enforce
}

/// What the hook is told under `enforce` for a call it could not read: it does not say which tool is about to run.
pub const UNREADABLE: &str = "AgentMux could not read this call; retry";

/// Whether a check of a call the hook could not read is refused: under `enforce` it is; under `shadow` it is counted as one that would be.
pub fn unreadable_harness(mode: GateMode) -> bool {
    if mode == GateMode::Off {
        return false;
    }
    let count = bump("Harness|unreadable");
    if count.is_power_of_two() {
        let what = if mode == GateMode::Enforce { "refused" } else { "would refuse" };
        tracing::warn!(count, "[gate] {what} a call the hook could not read");
    }
    mode == GateMode::Enforce
}

fn bump(key: &str) -> u64 {
    let mut guard = COUNTS.lock().unwrap_or_else(|e| e.into_inner());
    let count = guard.get_or_insert_with(HashMap::new).entry(key.to_string()).or_insert(0);
    *count += 1;
    *count
}

/// How many times each row was refused or would have been, by the source of the mark.
static COUNTS: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);

/// Count a refusal, and write one `[gate]` line for the first and then for each power of two: the tool and action and the source of
/// the mark, never the arguments.
pub fn note_refusal(row: &str, mark: &Mark, enforced: bool) {
    let count = bump(&format!("{row}|{}", mark.from));
    if count.is_power_of_two() {
        let what = if enforced { "refused" } else { "would refuse" };
        tracing::warn!(row, from = %mark.from, trust = %mark.trust, count, "[gate] {what} a call of an agent that needs the person");
    }
}

/// How many times the gate has counted a refusal on `row` of an agent marked by a message from `from`, since this AgentMux started.
pub fn refusals_counted(row: &str, from: &str) -> u64 {
    COUNTS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|counts| counts.get(&format!("{row}|{from}"))).copied().unwrap_or(0)
}

#[cfg(test)]
#[path = "turn_gate_tests.rs"]
mod tests;

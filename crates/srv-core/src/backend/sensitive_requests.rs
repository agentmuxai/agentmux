// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The requests for sensitive operations (`SPEC_SUPER_AGENT_2026_10_25.md` §4):
//! who asked for what, what became of it. A request is `asked` until the super
//! agent answers; `approve` makes it `pending` (the countdown runs); the rest
//! are the ways it ends.
//!
//! The requests are rows in `objects.db` (`storage::approvals`), so a restart
//! doesn't lose one in silence. **Nothing in storage counts as permission:** when
//! AgentMux starts, nothing it finds open is run ([`Registry::settle_after_restart`]).
//! A few operations are asked again from the beginning, by the super agent and with a
//! whole new countdown (`sensitive_ops::asked_again_after_restart`); every other request
//! ends, and the agents that asked are told (`backend::sensitive_restart`).
//!
//! What a request asks for is sealed with the Vault key, and the seal covers the
//! rest of the row: an open row that is not exactly what AgentMux wrote doesn't
//! open, and its request ends. With no key to seal with, nothing is written and
//! the request lives in memory until AgentMux stops.
//!
//! Of two answers at the same instant one wins: a change names the state and the
//! revision it was made from (`approvals::replace`).
//!
//! While AgentMux runs it also remembers how far each request had come. An open row that says less than that is an
//! earlier copy: its request ends, and one that had ended stays ended as it was. So does one that asks for something else
//! than what the request `id` was for when it was first read or written here: what was shown is what runs.
//!
//! This holds the state and its rules only. The `Sensitive` routes
//! (`server/sensitive_handlers.rs`) decide who may file, approve or deny, and the
//! countdown is `sagas/sensitive_window.rs`. Not every way a request ends has a
//! caller yet (a request nobody reviewed arrives with a later step of that
//! spec's §9).
#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock};

use rusqlite::Connection;
use sha2::{Digest, Sha256};

use crate::backend::sensitive_ops::{self, OpSpec};
use crate::backend::storage::approvals::{self, ApprovalRow};
use crate::backend::storage::store::Store;
use crate::backend::storage::StoreError;
use crate::backend::vault::seal;

/// Requests one agent may have open (asked or pending) at once.
/// A request filed by an agent of another machine is owned by `remote:<agent>@<machine>`: there is no agent here to tell.
pub const REMOTE_OWNER_PREFIX: &str = "remote:";
pub const MAX_OPEN_PER_REQUESTER: usize = 8;
/// Requests open at once, all agents together.
pub const MAX_OPEN: usize = 200;
/// A finished request stays answerable this long, then is dropped.
const KEEP_FINISHED_MS: i64 = 10 * 60 * 1000;
/// Its row, without what it asked for, stays in the database this long.
const KEEP_ROW_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// The most a request's subject may take.
const SUBJECT_MAX: usize = 64 * 1024;
/// The version of every operation's subject ([`Subject`]).
const OP_VERSION: i64 = 1;
/// The restart that ends a request which the ones before it asked again.
const LAST_RESTART: i64 = 3;
/// A request is asked again after a restart only this long after it was first asked.
pub const ASKED_AGAIN_FOR_MS: i64 = 24 * 60 * 60 * 1000;
/// How often a change is tried again when somebody else changed the request first.
const TRIES: usize = 8;
/// How many requests are remembered until AgentMux stops: far more than a run files. The oldest that ended go first.
const REMEMBERED: usize = 10_000;
/// Stands for the person in the list of who still has to be told how a request ended. No agent has this id.
pub const PERSON: &str = "@person";

/// Why a request ended without an answer, as `deny_reason` says it: AgentMux's own words.
pub const RESTARTED: &str = "AgentMux restarted before it was decided";
pub const CUT_OFF: &str = "AgentMux stopped while it was under way, and can't say whether it happened";
pub const OTHER_VERSION: &str = "AgentMux started again, and it is not that version";
pub const UNREADABLE: &str = "its stored record could not be read";
/// The same while there is no key to open it with: nothing is known to be wrong with the record.
pub const NO_KEY: &str = "AgentMux could not open its record before it was decided";
/// Its record can't be read while AgentMux is doing it, or has just done it.
pub const LOST_UNDER_WAY: &str = "it was under way, and its record can't be read; check before you ask again";

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Waiting for the super agent.
    Asked,
    /// Approved: the countdown runs and the person can still stop it.
    Pending,
    /// The countdown ended and the operation is under way: no longer cancellable.
    Running,
    Denied,
    /// The requester withdrew it.
    Cancelled,
    /// The person stopped it in the window.
    Vetoed,
    Done,
    Failed,
    /// Nobody answered in time, or AgentMux restarted first.
    Expired,
    /// AgentMux stopped while it was under way, or its record can't be read any more: it may have happened or not.
    Unknown,
}

impl Status {
    /// Not ended: undecided, counting down or under way.
    pub fn is_open(self) -> bool {
        matches!(self, Status::Asked | Status::Pending | Status::Running)
    }
}

/// What a request is for, as its record keeps it.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct Subject {
    /// What the person is shown.
    facts: BTreeMap<String, String>,
    /// What the operation's runner needs beside them: exactly what will run.
    target: BTreeMap<String, String>,
}

/// An agent that asked for something already asked for.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Asker {
    pub uid: String,
    pub slug: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Request {
    pub id: String,
    pub requester_uid: String,
    pub requester_slug: String,
    pub op: String,
    /// The checked facts the banner is built from. Gone once the request ended; the call that ends it still returns them.
    pub facts: BTreeMap<String, String>,
    /// What its runner needs beside the facts, by a name of the operation's own. Gone with them. Never shown, and never a secret.
    #[serde(skip)]
    pub target: BTreeMap<String, String>,
    /// What the banner says, from `facts`.
    pub summary: String,
    /// The requester's own words, cleaned. Shown as theirs, never as the operator's.
    pub reason: String,
    pub status: Status,
    /// The super agent that approved or denied it.
    pub decided_by: Option<String>,
    /// Why it was denied, or ended without an answer.
    pub deny_reason: String,
    /// Other agents that asked for the same thing while it was open.
    pub also_asked_by: Vec<Asker>,
    pub created_ms: i64,
    /// When it was approved, or ended.
    pub decided_ms: Option<i64>,
    /// When its countdown began, and when it ends.
    pub opened_ms: Option<i64>,
    pub deadline_ms: Option<i64>,
    pub ended_ms: Option<i64>,
    /// How many restarts of AgentMux it was asked again after.
    pub restarts: i64,
    /// It is in the database. False: it lives in memory only.
    pub on_disk: bool,
}

/// An ended request that somebody still has to be told about: its agents, or the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Untold {
    pub id: String,
    pub op: String,
    pub status: Status,
    pub why: String,
    pub uids: Vec<String>,
    /// When it was asked. A note can come weeks later: each version has its own database, and going back to one finds what it left.
    pub created_ms: i64,
}

/// What filing a request came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filed {
    pub id: String,
    /// It joined a request for the same thing that was already open, whose clock
    /// keeps running.
    pub joined: bool,
}

/// What ending a request came to ([`Registry::end`]).
#[derive(Debug, Clone)]
pub enum End {
    /// It has ended, now or before. If now, its facts are still there.
    Ended(Request),
    /// There is no such request any more.
    Gone,
    /// It could not be ended now, and why; the request as it stands, unless it can't even be read. To be tried again.
    NotYet(String, Option<Request>),
}

/// Which of the two databases a request is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// `objects.db`, its subject sealed.
    Disk,
    /// This process's own in-memory database: the same rows, for a request that can't be sealed.
    Memory,
}

/// How far a request had come, as this process last wrote or read it. No row can take it back.
#[derive(Debug, Clone, Default)]
struct Known {
    rev: i64,
    /// What it is for, as it was first read or written open here ([`digest`]).
    digest: Option<String>,
    /// The last run left it open, and this one asks it again. Never settled a second time.
    asked_again: bool,
    /// It was started in this run. A row that doesn't open can't be asked: its state may be what was changed.
    started: bool,
    ended: Option<Ended>,
}

#[derive(Debug, Clone)]
struct Ended {
    status: Status,
    why: String,
    /// Who still had to be told, as the row says it.
    to_tell: String,
}

#[derive(Default)]
struct Memory {
    of: HashMap<String, Known>,
    order: VecDeque<String>,
}

impl Memory {
    fn note(&mut self, id: &str, rev: i64, edit: impl FnOnce(&mut Known)) {
        if !self.of.contains_key(id) {
            self.order.push_back(id.to_string());
        }
        let known = self.of.entry(id.to_string()).or_default();
        known.rev = known.rev.max(rev);
        edit(known);
        self.keep_at_most(REMEMBERED);
    }

    /// Forget the oldest that ended. An open one is never forgotten: there are at most `MAX_OPEN` of them.
    fn keep_at_most(&mut self, most: usize) {
        for _ in 0..self.order.len() {
            if self.of.len() <= most {
                return;
            }
            let Some(oldest) = self.order.pop_front() else { return };
            if self.of.get(&oldest).is_some_and(|k| k.ended.is_none()) {
                self.order.push_back(oldest);
            } else {
                self.of.remove(&oldest);
            }
        }
    }
}

pub struct Registry {
    memory: Mutex<Connection>,
    disk: OnceLock<Arc<Store>>,
    /// The Vault key, if this process has it already. It never asks the keychain.
    key: fn() -> Option<seal::Key>,
    /// The same at a start, when there are requests to end: read from where it is stored, if that can't wait on a person.
    key_at_start: fn() -> Option<seal::Key>,
    /// The version to settle by and when this start was, while requests the last run left open could not all be settled. Until
    /// they are, the database is left alone, so none of them can be answered or joined.
    unsettled: Mutex<Option<(String, i64)>>,
    /// Held while a request is filed: whether one like it is open, and how many are, is still true when it is written.
    filing: Mutex<()>,
    known: Mutex<Memory>,
    /// Which of the next readings and changes of a request fail, by its id.
    #[cfg(any(test, feature = "test-support"))]
    failing: Mutex<HashMap<String, [VecDeque<bool>; 2]>>,
}

impl Default for Registry {
    fn default() -> Self {
        Self::with_keys(seal::cached, stored_key)
    }
}

/// The stored Vault key, where a start may read it (`storage::may_run_boot_pass`).
fn stored_key() -> Option<seal::Key> {
    if let Some(key) = seal::cached() {
        return Some(key);
    }
    if !crate::backend::storage::may_run_boot_pass() {
        return None;
    }
    seal::stored_key().unwrap_or_else(|e| {
        tracing::warn!(error = %e, "sensitive requests: the Vault key could not be read at start");
        None
    })
}

static GLOBAL: LazyLock<Registry> = LazyLock::new(Registry::default);

/// The registry of this srv.
pub fn registry() -> &'static Registry {
    &GLOBAL
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    fn with_keys(key: fn() -> Option<seal::Key>, key_at_start: fn() -> Option<seal::Key>) -> Self {
        let memory = Connection::open_in_memory().expect("an in-memory database");
        memory.execute_batch(approvals::SCHEMA).expect("the approvals table");
        Self {
            memory: Mutex::new(memory),
            disk: OnceLock::new(),
            key,
            key_at_start,
            unsettled: Mutex::new(None),
            filing: Mutex::new(()),
            known: Mutex::default(),
            #[cfg(any(test, feature = "test-support"))]
            failing: Mutex::default(),
        }
    }

    /// Whether each of the next readings, and each of the next changes, of the request `id` fails, as with a busy database.
    #[cfg(any(test, feature = "test-support"))]
    pub fn fail_next(&self, id: &str, readings: &[bool], changes: &[bool]) {
        let next = [readings, changes].map(|fails| fails.iter().copied().collect());
        self.failing.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), next);
    }

    /// The open request `id`, as one that AgentMux asks again after a restart.
    #[cfg(any(test, feature = "test-support"))]
    pub fn as_after_a_restart(&self, id: &str) -> Request {
        self.change(id, |r| {
            r.restarts += 1;
            Ok(())
        })
        .expect("an open request")
    }

    #[cfg(any(test, feature = "test-support"))]
    fn fails_now(&self, id: &str, change: bool) -> Result<(), StoreError> {
        let mut failing = self.failing.lock().unwrap_or_else(|e| e.into_inner());
        let fails = failing.get_mut(id).and_then(|next| next[usize::from(change)].pop_front()).unwrap_or(false);
        if fails { Err(StoreError::Sqlite(rusqlite::Error::InvalidQuery)) } else { Ok(()) }
    }

    #[cfg(not(any(test, feature = "test-support")))]
    fn fails_now(&self, _id: &str, _change: bool) -> Result<(), StoreError> {
        Ok(())
    }

    /// Keep requests in `store`, with nothing settled first: another AgentMux that has the file open.
    #[cfg(test)]
    fn attach_store(&self, store: Arc<Store>) {
        let _ = self.disk.set(store);
    }

    fn memory_of_requests(&self) -> MutexGuard<'_, Memory> {
        self.known.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn known(&self, id: &str) -> Known {
        self.memory_of_requests().of.get(id).cloned().unwrap_or_default()
    }

    /// `row` is what the database says now, or was just told: remember it.
    fn remember(&self, row: &ApprovalRow) {
        let status = status_of(&row.state);
        self.memory_of_requests().note(&row.id, row.rev, |known| {
            known.started |= status == Some(Status::Running);
            if status.is_some_and(Status::is_open) {
                known.digest.get_or_insert_with(|| row.digest.clone());
            }
            if let Some(status) = status.filter(|s| !s.is_open()) {
                known.ended = Some(Ended { status, why: row.deny_reason.clone(), to_tell: row.to_tell.clone() });
            }
        });
    }

    /// Where requests are kept now: the database once there is one, and nothing the last run left open is still in it.
    fn places(&self) -> Vec<Place> {
        if self.disk.get().is_some() && self.settled() {
            vec![Place::Disk, Place::Memory]
        } else {
            vec![Place::Memory]
        }
    }

    fn with<T>(&self, place: Place, f: impl FnOnce(&Connection) -> Result<T, StoreError>) -> Result<T, StoreError> {
        match place {
            Place::Memory => {
                let conn = self.memory.lock().unwrap_or_else(|e| e.into_inner());
                f(&conn)
            }
            Place::Disk => {
                let store = self.disk.get().ok_or(StoreError::NotFound)?;
                let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
                f(&conn)
            }
        }
    }

    /// Every row `read` finds, in both databases. A database that can't be read now is logged and left out.
    fn rows(&self, read: fn(&Connection) -> Result<Vec<ApprovalRow>, StoreError>) -> Vec<(Place, ApprovalRow)> {
        let mut found = Vec::new();
        for place in self.places() {
            match self.with(place, read) {
                Ok(rows) => found.extend(rows.into_iter().map(|r| (place, r))),
                Err(e) => tracing::warn!(error = %e, "sensitive requests: the stored requests could not be read"),
            }
        }
        found
    }

    /// The row of `id`, or `None` when there is none. An error means that a database can't be read now, and the row isn't in the
    /// other one: then nobody knows.
    fn find(&self, id: &str) -> Result<Option<(Place, ApprovalRow)>, StoreError> {
        self.fails_now(id, false)?;
        let mut unread = None;
        for place in self.places() {
            match self.with(place, |c| approvals::get(c, id)) {
                Ok(Some(row)) => return Ok(Some((place, row))),
                Ok(None) => {}
                Err(e) => unread = Some(e),
            }
        }
        unread.map_or(Ok(None), Err)
    }

    /// The request a row stands for. An open one whose row can't be opened, is not what AgentMux wrote, or is an earlier copy of
    /// it, ends here. One that was started may be happening or done, so its agents are told to check, never to ask again.
    fn read(&self, place: Place, row: &ApprovalRow) -> Request {
        if !is_open(row) {
            return request_of(place, row, Subject::default());
        }
        // The row was read before what is known of it. If it falls behind that, somebody may have changed it in between: only a
        // row that still falls behind when it is read once more is an earlier copy.
        let known = self.known(&row.id);
        let behind = known.ended.is_some() || row.rev < known.rev;
        let again = if behind { self.with(place, |c| approvals::get(c, &row.id)).ok().flatten() } else { None };
        let earlier_copy = again.as_ref().is_some_and(|r| r.rev < known.rev);
        let row = again.as_ref().unwrap_or(row);
        if !is_open(row) {
            return request_of(place, row, Subject::default());
        }
        let now_ms = agentmux_common::time::now_ms();
        if let Some(before) = &known.ended {
            return self.end_again(place, row, known.rev, before, now_ms);
        }
        let status = status_of(&row.state);
        let for_something_else = known.digest.as_ref().is_some_and(|d| *d != row.digest);
        let unread = match self.subject_of(place, row) {
            Ok(subject) if status.is_some() && !earlier_copy && !for_something_else => {
                self.remember(row);
                return request_of(place, row, subject);
            }
            Ok(_) => UNREADABLE,
            Err(why) => why,
        };
        let started = status == Some(Status::Running) || known.started;
        let (outcome, why) = if started { (Status::Unknown, LOST_UNDER_WAY) } else { (Status::Expired, unread) };
        let ended = self.end_unreadable(place, row, outcome, why, now_ms);
        crate::backend::sensitive_restart::ended_late(&ended);
        ended
    }

    /// The row is open, and its request had ended: end it again as it had ended. Nobody is told a second time.
    fn end_again(&self, place: Place, row: &ApprovalRow, known_rev: i64, before: &Ended, now_ms: i64) -> Request {
        let mut ended = ended_row(row, before.status, &before.why, now_ms);
        ended.rev = known_rev.max(row.rev).wrapping_add(1);
        ended.to_tell = before.to_tell.clone();
        tracing::warn!(id = %row.id, op = %row.op, "sensitive request: it had ended, and its stored record was open again; ended as before");
        let request = request_of(place, &ended, Subject::default());
        match self.with(place, |c| approvals::replace(c, row, &ended)) {
            Ok(true) => {
                self.remember(&ended);
                crate::backend::sensitive_restart::ended_late(&request);
            }
            Ok(false) => {}
            Err(e) => tracing::warn!(id = %row.id, error = %e, "sensitive request: that it had ended could not be written again"),
        }
        request
    }

    /// What an open row asks for, if the row is exactly what was written, or else why that can't be said.
    fn subject_of(&self, place: Place, row: &ApprovalRow) -> Result<Subject, &'static str> {
        let subject = match place {
            Place::Memory => row.subject.as_deref().and_then(|plain| subject_in(row, plain)),
            Place::Disk => opened(&(self.key)().ok_or(NO_KEY)?, row),
        };
        subject.ok_or(UNREADABLE)
    }

    /// End a request whose row doesn't open. The agents told are the ones the row names: all they hear is that it ended.
    fn end_unreadable(&self, place: Place, row: &ApprovalRow, outcome: Status, why: &str, now_ms: i64) -> Request {
        let mut ended = ended_row(row, outcome, why, now_ms);
        let request = request_of(place, &ended, Subject::default());
        ended.to_tell = to_json(&to_be_told(&request));
        tracing::warn!(id = %row.id, op = %row.op, why, "sensitive request: ended, because its stored record can't be opened or is not what AgentMux wrote");
        match self.with(place, |c| approvals::replace(c, row, &ended)) {
            Ok(true) => self.remember(&ended),
            // Somebody else changed it first: how it stands is read again by whoever asks next.
            Ok(false) => {}
            Err(e) => tracing::warn!(id = %row.id, error = %e, "sensitive request: that it ended could not be written"),
        }
        request
    }

    /// The row for `next`, one revision after `was`: sealed again with `key` while it is open, without its subject once it ended.
    /// Whoever changes a request tells its agents, so the row owes nobody anything.
    fn row_after(&self, place: Place, was: &ApprovalRow, next: &Request, key: Option<seal::Key>) -> Result<ApprovalRow, String> {
        let mut row = ApprovalRow {
            subject: None,
            requester_uid: next.requester_uid.clone(),
            requester: next.requester_slug.clone(),
            also_asked: to_json(&next.also_asked_by),
            state: status_word(next.status),
            rev: was.rev + 1,
            decided_by: next.decided_by.clone(),
            deny_reason: next.deny_reason.clone(),
            decided: next.decided_ms,
            opened: next.opened_ms,
            deadline: next.deadline_ms,
            ended: next.ended_ms,
            restarts: next.restarts,
            to_tell: "[]".to_string(),
            ..was.clone()
        };
        if next.status.is_open() {
            let plain = to_json(&Subject { facts: next.facts.clone(), target: next.target.clone() });
            row.subject = Some(subject_for(place, &row, &plain, key)?);
        }
        Ok(row)
    }

    /// Write a new request: on disk if it can be sealed and written there, else in memory.
    fn insert(&self, mut row: ApprovalRow, plain: &str) -> Result<(), String> {
        if self.places().contains(&Place::Disk) {
            let written = match subject_for(Place::Disk, &row, plain, (self.key)()) {
                Ok(sealed) => {
                    row.subject = Some(sealed);
                    self.with(Place::Disk, |c| approvals::insert(c, &row)).map_err(|e| e.to_string())
                }
                Err(e) => Err(e),
            };
            match written {
                Ok(()) => {
                    self.remember(&row);
                    return Ok(());
                }
                Err(e) => tracing::warn!(id = %row.id, op = %row.op, error = %e, "sensitive request: kept in memory only, so it is gone if AgentMux restarts"),
            }
        }
        row.subject = Some(plain.as_bytes().to_vec());
        self.with(Place::Memory, |c| approvals::insert(c, &row)).map_err(|e| format!("the request could not be recorded: {e}"))?;
        self.remember(&row);
        Ok(())
    }

    /// [`request_for`](Self::request_for) an operation whose runner needs no more than the facts.
    pub fn request(&self, requester_uid: &str, requester_slug: &str, op: &str, given: &BTreeMap<String, String>, reason: &str, now_ms: i64) -> Result<Filed, String> {
        self.request_for(requester_uid, requester_slug, op, given, &BTreeMap::new(), reason, now_ms)
    }

    /// File a request for `op` from the agent `requester_uid`/`requester_slug`. `target` is what its runner will get beside
    /// the facts: AgentMux's own record of what will run, never the requester's words.
    /// A second request for the same operation, facts and target while one is open joins it.
    #[allow(clippy::too_many_arguments)]
    pub fn request_for(
        &self,
        requester_uid: &str,
        requester_slug: &str,
        op: &str,
        given: &BTreeMap<String, String>,
        target: &BTreeMap<String, String>,
        reason: &str,
        now_ms: i64,
    ) -> Result<Filed, String> {
        let spec: &OpSpec = sensitive_ops::spec(op).ok_or_else(|| {
            let known: Vec<&str> = sensitive_ops::OPS.iter().filter(|o| o.reviewed).map(|o| o.op).collect();
            format!("INVALID_ARG: unknown operation '{}'; one of: {}", op.chars().take(40).collect::<String>(), known.join(", "))
        })?;
        if !spec.reviewed {
            return Err(format!("INVALID_ARG: {} has its own window and no super agent in front of it", spec.op));
        }
        let facts = spec.check_facts(given)?;
        let card = spec.summary(&facts);
        let plain = to_json(&Subject { facts, target: target.clone() });
        if plain.len() > SUBJECT_MAX {
            return Err("INVALID_ARG: the facts are too long".to_string());
        }
        let digest = digest(spec.op, plain.as_bytes(), &card);
        let _filing = self.filing.lock().unwrap_or_else(|e| e.into_inner());
        self.prune(now_ms - KEEP_FINISHED_MS, now_ms);
        let mut open: Vec<(Request, String)> = self.rows(approvals::listed).into_iter().map(|(place, row)| (self.read(place, &row), row.digest)).collect();
        open.retain(|(r, _)| r.status.is_open());
        for (same, _) in open.iter().filter(|(_, d)| *d == digest) {
            let joined = self.change(&same.id, |r| {
                if !r.status.is_open() {
                    return Err(has_ended(r));
                }
                if !r.asked_by(requester_uid) {
                    r.also_asked_by.push(Asker { uid: requester_uid.to_string(), slug: requester_slug.to_string() });
                }
                Ok(())
            });
            // One that ended just now is not joined: this is a new request.
            if joined.is_ok() {
                return Ok(Filed { id: same.id.clone(), joined: true });
            }
        }
        if open.iter().filter(|(r, _)| r.requester_uid == requester_uid).count() >= MAX_OPEN_PER_REQUESTER {
            return Err(format!("LIMIT: you have {MAX_OPEN_PER_REQUESTER} requests open; cancel or wait for one"));
        }
        if open.len() >= MAX_OPEN {
            return Err("LIMIT: too many sensitive requests are open; try again shortly".to_string());
        }
        let id = uuid::Uuid::new_v4().to_string();
        let row = ApprovalRow {
            id: id.clone(),
            op: spec.op.to_string(),
            op_version: OP_VERSION,
            subject: None,
            digest,
            card,
            requester_uid: requester_uid.to_string(),
            requester: requester_slug.to_string(),
            also_asked: "[]".to_string(),
            reason: crate::backend::shutdown_events::clean_reason(reason),
            state: status_word(Status::Asked),
            rev: 0,
            made_by: made_by(env!("CARGO_PKG_VERSION")),
            decided_by: None,
            deny_reason: String::new(),
            created: now_ms,
            decided: None,
            opened: None,
            deadline: None,
            ended: None,
            restarts: 0,
            to_tell: "[]".to_string(),
            listed: true,
        };
        self.insert(row, &plain)?;
        Ok(Filed { id, joined: false })
    }

    /// The super agent approves: `asked` becomes `pending`.
    pub fn approve(&self, id: &str, approver_slug: &str, now_ms: i64) -> Result<Request, String> {
        self.change(id, |r| {
            if r.status != Status::Asked {
                return Err(not_asked(r));
            }
            r.status = Status::Pending;
            r.decided_by = Some(approver_slug.to_string());
            r.decided_ms = Some(now_ms);
            Ok(())
        })
    }

    /// Nobody reviewed it in time: `asked` becomes `pending` with no approver, and the person's
    /// veto is the only check.
    pub fn fallback(&self, id: &str, now_ms: i64) -> Result<Request, String> {
        self.change(id, |r| {
            if r.status != Status::Asked {
                return Err(not_asked(r));
            }
            r.status = Status::Pending;
            r.decided_by = None;
            r.decided_ms = Some(now_ms);
            Ok(())
        })
    }

    /// Its countdown begins: when it began and when it ends become part of the record. One that has a countdown keeps it: the
    /// clock never starts again.
    pub fn count_down(&self, id: &str, opened_ms: i64, deadline_ms: i64) -> Result<Request, String> {
        self.change(id, |r| {
            if r.status != Status::Pending {
                return Err(format!("request {id} has not been approved"));
            }
            if r.deadline_ms.is_none() {
                (r.opened_ms, r.deadline_ms) = (Some(opened_ms), Some(deadline_ms));
            }
            Ok(())
        })
    }

    /// The super agent denies: `asked` ends, with its reason for the requester.
    pub fn deny(&self, id: &str, approver_slug: &str, reason: &str, now_ms: i64) -> Result<Request, String> {
        self.change(id, |r| {
            if r.status != Status::Asked {
                return Err(not_asked(r));
            }
            r.status = Status::Denied;
            r.decided_by = Some(approver_slug.to_string());
            r.deny_reason = crate::backend::shutdown_events::clean_reason(reason);
            r.decided_ms = Some(now_ms);
            r.ended_ms = Some(now_ms);
            Ok(())
        })
    }

    /// An agent that asked withdraws its own ask while the request is open. The
    /// request goes on for the others that asked; it ends when the last one withdraws.
    pub fn cancel(&self, id: &str, requester_uid: &str, now_ms: i64) -> Result<Request, String> {
        self.change(id, |r| {
            if !r.asked_by(requester_uid) {
                return Err("FORBIDDEN: only an agent that asked can cancel it".to_string());
            }
            if r.status == Status::Running {
                return Err(format!("request {} is already under way", r.id));
            }
            if !r.status.is_open() {
                return Err(has_ended(r));
            }
            if r.requester_uid != requester_uid {
                r.also_asked_by.retain(|a| a.uid != requester_uid);
            } else if r.also_asked_by.is_empty() {
                r.status = Status::Cancelled;
                r.ended_ms = Some(now_ms);
            } else {
                let next = r.also_asked_by.remove(0);
                r.requester_uid = next.uid;
                r.requester_slug = next.slug;
            }
            Ok(())
        })
    }

    /// The countdown ended: `pending` becomes `running`, atomically, so a
    /// request withdrawn or vetoed meanwhile is not run. It is on the disk before
    /// this returns, so a crash can't lead to a second start; an error means it was
    /// not started.
    pub fn start(&self, id: &str) -> Result<Request, String> {
        self.change(id, |r| {
            if r.status != Status::Pending {
                return Err(format!("request {} is {}, not approved", r.id, status_word(r.status)));
            }
            r.status = Status::Running;
            Ok(())
        })
    }

    /// End an open request as `outcome` (vetoed, done, failed or expired). One under
    /// way can no longer be vetoed or expire. The answer still has the facts, which
    /// the row loses here.
    ///
    /// One whose record was lost while it ran is `unknown` until the run ends: how it came out is known then after all, and
    /// is written over it. Its facts are gone by then.
    pub fn finish(&self, id: &str, outcome: Status, now_ms: i64) -> Result<Request, String> {
        if !matches!(outcome, Status::Vetoed | Status::Done | Status::Failed | Status::Expired) {
            return Err(format!("{} is not a way a request ends", status_word(outcome)));
        }
        let ran_here = matches!(outcome, Status::Done | Status::Failed) && self.known(id).started;
        let was_lost = std::cell::Cell::new(false);
        let ended = self.change(id, |r| {
            was_lost.set(ran_here && r.status == Status::Unknown);
            if was_lost.get() {
                r.deny_reason = String::new();
            } else if !r.status.is_open() {
                return Err(has_ended(r));
            }
            if r.status == Status::Running && matches!(outcome, Status::Vetoed | Status::Expired) {
                return Err(format!("request {} is already under way", r.id));
            }
            r.status = outcome;
            r.ended_ms = Some(now_ms);
            Ok(())
        })?;
        if was_lost.get() {
            crate::backend::sensitive_restart::known_after_all();
        }
        Ok(ended)
    }

    /// [`finish`](Self::finish) for a caller that can't leave the request open: whether it has ended, is gone, or has to be tried
    /// again. A request that can't be read now is not gone.
    pub fn end(&self, id: &str, outcome: Status, now_ms: i64) -> End {
        let error = match self.finish(id, outcome, now_ms) {
            Ok(request) => return End::Ended(request),
            Err(e) => e,
        };
        match self.look(id) {
            Ok(None) => End::Gone,
            Ok(Some(request)) if !request.status.is_open() => End::Ended(request),
            Ok(open) => End::NotYet(error, open),
            Err(_) => End::NotYet(error, None),
        }
    }

    /// The open requests for `op` whose fact `key` is `value`.
    pub fn open_matching(&self, op: &str, key: &str, value: &str) -> Vec<Request> {
        let mut found = self.all();
        found.retain(|r| r.status.is_open() && r.status != Status::Running && r.op == op && r.facts.get(key).is_some_and(|v| v == value));
        found
    }

    /// The open requests for `op` that `wanted` picks and that have not started. An error when they can't all be read now.
    pub fn open_for(&self, op: &str, wanted: impl Fn(&Request) -> bool) -> Result<Vec<Request>, String> {
        let places = self.places();
        if self.disk.get().is_some() && !places.contains(&Place::Disk) {
            return Err("the requests the last run left open can't be read yet".to_string());
        }
        let mut found = Vec::new();
        for place in places {
            let rows = self.with(place, approvals::open).map_err(|e| e.to_string())?;
            found.extend(rows.iter().filter(|row| row.op == op).map(|row| self.read(place, row)));
        }
        found.retain(|r| matches!(r.status, Status::Asked | Status::Pending) && wanted(r));
        Ok(found)
    }

    /// The request `id`. `None` when there is none, and also when it can't be read now: a caller that must tell the two apart
    /// uses [`look`](Self::look).
    pub fn get(&self, id: &str) -> Option<Request> {
        self.look(id).unwrap_or_else(|e| {
            tracing::warn!(id, error = %e, "sensitive request: its record could not be read");
            None
        })
    }

    /// The request `id`, `None` when there is none, or an error when that can't be read now.
    pub fn look(&self, id: &str) -> Result<Option<Request>, String> {
        let found = self.find(id).map_err(|e| e.to_string())?;
        Ok(found.map(|(place, row)| self.read(place, &row)))
    }

    /// The requests `viewer_uid` may see: those it asked for, or all of them (the super agent).
    pub fn list(&self, viewer_uid: &str, all: bool) -> Vec<Request> {
        let mut found = self.all();
        found.retain(|r| all || r.asked_by(viewer_uid));
        found
    }

    fn all(&self) -> Vec<Request> {
        self.rows(approvals::listed).into_iter().map(|(place, row)| self.read(place, &row)).collect()
    }

    /// `edit` the request and write it, if it is still as it was read. If somebody else changed it first, it is read and
    /// edited again, and `edit` then says what became of it.
    fn change(&self, id: &str, edit: impl Fn(&mut Request) -> Result<(), String>) -> Result<Request, String> {
        let not_recorded = |e: String| format!("request {id} could not be recorded: {e}");
        for _ in 0..TRIES {
            let found = self.find(id).map_err(|e| format!("request {id} could not be read now: {e}"))?;
            let (place, row) = found.ok_or_else(|| format!("no request {id}"))?;
            let mut next = self.read(place, &row);
            edit(&mut next)?;
            let after = self.row_after(place, &row, &next, (self.key)()).map_err(not_recorded)?;
            let starts = next.status == Status::Running && place == Place::Disk;
            let write = |c: &Connection| {
                if starts {
                    approvals::with_full_sync(c, || approvals::replace(c, &row, &after))
                } else {
                    approvals::replace(c, &row, &after)
                }
            };
            let written = self.fails_now(id, true).and_then(|()| self.with(place, write));
            if written.map_err(|e| not_recorded(e.to_string()))? {
                self.remember(&after);
                return Ok(next);
            }
        }
        Err(format!("request {id} is being answered by others; try again"))
    }

    /// AgentMux just started: keep requests in `store` (`objects.db`) from now on, and settle every request found open there.
    /// Until this is called they live in memory. It is one step: nobody can use the database before what the last run left
    /// open is settled.
    ///
    /// One that was asked or counting down is asked again ([`to_ask_again`](Self::to_ask_again)) or expires. One that was under way may have
    /// happened, and is never started again; an upgrade or a rollback is settled by the version now running. Returns the
    /// requests that ended here, and those that are asked again, which are open: somebody has to look after them.
    ///
    /// Those stay answerable for a while. One that had ended before, and an upgrade that this start completed, is not
    /// answered for any more: another machine that asked for an upgrade takes that as "it restarted" and then reads the
    /// version (`remote_ops::upgrade_watch`).
    ///
    /// If one can't be settled (the database is busy or can't be written), this is tried again before the database is next used.
    pub fn settle_after_restart(&self, store: Arc<Store>, running_version: &str, now_ms: i64) -> Vec<Request> {
        // Held from before the database is there until its open requests are settled: `places` waits for it.
        let mut unsettled = self.unsettled.lock().unwrap_or_else(|e| e.into_inner());
        *unsettled = Some((running_version.to_string(), now_ms));
        let _ = self.disk.set(store);
        let (settled, all) = self.settle_left_open(running_version, now_ms, now_ms);
        if all {
            *unsettled = None;
        }
        settled
    }

    /// Whether everything the last run left open is settled. What could not be settled at the start is tried again here.
    fn settled(&self) -> bool {
        let mut unsettled = self.unsettled.lock().unwrap_or_else(|e| e.into_inner());
        let Some((version, started_ms)) = unsettled.clone() else { return true };
        let (settled, all) = self.settle_left_open(&version, started_ms, agentmux_common::time::now_ms());
        if all {
            *unsettled = None;
        }
        drop(unsettled);
        settled.iter().for_each(crate::backend::sensitive_restart::ended_late);
        all
    }

    /// The request of an undecided `row` as it is asked again after a restart, and its row; `None` when it ends instead. It is
    /// as if it had just been asked: nobody has approved it, and no countdown has begun.
    ///
    /// It ends when its operation isn't one that is asked again; when another install or version wrote it (an upgrade copies the
    /// database, so the same request can be open in two versions); at its third restart; a day after it was first asked; and
    /// when no agent of this computer that asked for it is left. An agent of another computer can't be looked up here, so it
    /// doesn't keep a request alive.
    fn to_ask_again(&self, row: &ApprovalRow, subject: &Subject, running_version: &str, key: Option<seal::Key>, now_ms: i64) -> Option<(ApprovalRow, Request)> {
        let undecided = matches!(status_of(&row.state), Some(Status::Asked | Status::Pending));
        let in_time = now_ms.saturating_sub(row.created).saturating_abs() < ASKED_AGAIN_FOR_MS;
        let ours = row.made_by == made_by(running_version);
        if !undecided || !in_time || !ours || row.restarts + 1 >= LAST_RESTART || !sensitive_ops::asked_again_after_restart(&row.op) {
            return None;
        }
        let was = request_of(Place::Disk, row, subject.clone());
        let mut askers = was.also_asked_by.clone();
        askers.insert(0, Asker { uid: was.requester_uid.clone(), slug: was.requester_slug.clone() });
        askers.retain(|a| is_remote(&a.uid) || self.agent_exists(&a.uid));
        let first = askers.iter().position(|a| !is_remote(&a.uid))?;
        let first = askers.remove(first);
        let request = Request {
            requester_uid: first.uid,
            requester_slug: first.slug,
            also_asked_by: askers,
            status: Status::Asked,
            decided_by: None,
            decided_ms: None,
            opened_ms: None,
            deadline_ms: None,
            restarts: was.restarts + 1,
            ..was
        };
        match self.row_after(Place::Disk, row, &request, key) {
            Ok(next) => Some((next, request)),
            Err(e) => {
                tracing::warn!(id = %row.id, error = %e, "sensitive request: not asked again after the restart, because it could not be sealed");
                None
            }
        }
    }

    /// Whether the agent `uid` still exists on this computer. When that can't be read, it does: at worst the person is asked.
    fn agent_exists(&self, uid: &str) -> bool {
        let Some(store) = self.disk.get() else { return true };
        store.agent_def_get_strict(uid).map_or_else(
            |e| {
                tracing::warn!(uid, error = %e, "sensitive requests: whether the agent that asked still exists could not be read");
                true
            },
            |def| def.is_some(),
        )
    }

    /// Whether an agent of this computer that asked for `r` still exists. For a request that was asked again after a restart:
    /// it is looked up once more just before it runs.
    pub fn still_asked_for(&self, r: &Request) -> bool {
        r.askers().into_iter().any(|uid| !is_remote(uid) && self.agent_exists(uid))
    }

    /// Settle what the last run left open in the database: the requests that ended or are asked again, and whether that is all of
    /// them. It uses the database directly, never through `places`, which waits for this.
    ///
    /// What had ended before this start (`started_ms`) leaves the list. What this start itself ended stays on it, also when the
    /// rest is tried again later.
    fn settle_left_open(&self, running_version: &str, started_ms: i64, now_ms: i64) -> (Vec<Request>, bool) {
        if let Err(e) = self.with(Place::Disk, |c| approvals::prune(c, started_ms - 1, now_ms - KEEP_ROW_MS)) {
            tracing::warn!(error = %e, "sensitive requests: old ones could not be cleared at start");
        }
        let left_open = || {
            let mut rows = self.with(Place::Disk, approvals::open)?;
            rows.retain(|row| !self.known(&row.id).asked_again);
            Ok::<_, StoreError>(rows)
        };
        let rows = match left_open() {
            Ok(rows) => rows,
            Err(e) => {
                tracing::warn!(error = %e, "sensitive requests: the stored requests could not be read at start");
                return (Vec::new(), false);
            }
        };
        if rows.is_empty() {
            return (Vec::new(), true);
        }
        let key = (self.key_at_start)();
        let mut settled = Vec::new();
        for row in rows {
            let state = status_of(&row.state);
            let was_running = state == Some(Status::Running);
            let Some(subject) = key.as_ref().and_then(|k| opened(k, &row)) else {
                // With no key to open it, nothing is known to be wrong with the row: it ends as any other.
                let undecided = if key.is_some() { UNREADABLE } else { RESTARTED };
                // A state AgentMux never writes for an open request says nothing, so it may have been under way.
                let not_started = matches!(state, Some(Status::Asked | Status::Pending));
                let (outcome, why) = if not_started { (Status::Expired, undecided) } else { (Status::Unknown, CUT_OFF) };
                settled.push(self.end_unreadable(Place::Disk, &row, outcome, why, now_ms));
                continue;
            };
            // Whether AgentMux is now the version an upgrade or a rollback asked for; `None` for every other operation.
            let there = matches!(row.op.as_str(), "upgrade" | "rollback").then(|| subject.facts.get("version").is_some_and(|v| v.trim_start_matches('v') == running_version.trim_start_matches('v')));
            let (outcome, why) = match (there, was_running) {
                (Some(true), _) => (Status::Done, ""),
                (Some(false), true) => (Status::Failed, OTHER_VERSION),
                (None, true) => (Status::Unknown, CUT_OFF),
                (_, false) => (Status::Expired, RESTARTED),
            };
            // An upgrade to the version that runs now has happened, whoever made it.
            let again = if outcome == Status::Expired { self.to_ask_again(&row, &subject, running_version, key.clone(), now_ms) } else { None };
            let (next, request) = again.unwrap_or_else(|| {
                let mut ended = ended_row(&row, outcome, why, now_ms);
                let request = request_of(Place::Disk, &ended, subject);
                if outcome == Status::Done {
                    ended.listed = false;
                } else {
                    ended.to_tell = to_json(&to_be_told(&request));
                }
                (ended, request)
            });
            match self.with(Place::Disk, |c| approvals::replace(c, &row, &next)) {
                Ok(true) => {
                    self.remember(&next);
                    let asked_again = request.status.is_open();
                    self.memory_of_requests().note(&row.id, next.rev, |known| known.asked_again = asked_again);
                    settled.push(request);
                }
                Ok(false) => {}
                Err(e) => tracing::warn!(id = %row.id, error = %e, "sensitive request: one left open could not be settled"),
            }
        }
        // Those already asked again have to be handed on, also when the rest can't be read now.
        let left = left_open().map(|rows| rows.into_iter().map(|row| row.id).collect::<Vec<_>>());
        settled.retain(|r| r.status.is_open() || left.as_ref().is_ok_and(|left| !left.contains(&r.id)));
        (settled, left.is_ok_and(|left| left.is_empty()))
    }

    /// The ended requests whose agents still have to be told.
    pub fn untold(&self) -> Vec<Untold> {
        let mut found = self.owed();
        found.iter_mut().for_each(|u| u.uids.retain(|uid| uid != PERSON));
        found.retain(|u| !u.uids.is_empty());
        found
    }

    /// The requests of which AgentMux can't say whether they happened, and the person hasn't answered that they saw it.
    pub fn untold_to_person(&self) -> Vec<Untold> {
        let mut found = self.owed();
        found.retain(|u| u.status == Status::Unknown && u.uids.iter().any(|uid| uid == PERSON));
        found
    }

    fn owed(&self) -> Vec<Untold> {
        let mut found = Vec::new();
        for (_, row) in self.rows(approvals::untold) {
            let uids: Vec<String> = serde_json::from_str(&row.to_tell).unwrap_or_default();
            if let Some(status) = status_of(&row.state) {
                found.push(Untold { id: row.id, op: row.op, status, why: row.deny_reason, uids, created_ms: row.created });
            }
        }
        found
    }

    /// The agent `uid` was told how the request `id` ended, or the person was ([`PERSON`]).
    pub fn told(&self, id: &str, uid: &str) {
        for _ in 0..TRIES {
            let Some((place, row)) = self.rows(approvals::untold).into_iter().find(|(_, r)| r.id == id) else { return };
            let mut uids: Vec<String> = serde_json::from_str(&row.to_tell).unwrap_or_default();
            uids.retain(|u| u != uid);
            let left = to_json(&uids);
            match self.with(place, |c| approvals::set_to_tell(c, id, &row.to_tell, &left)) {
                Ok(true) => {
                    if let Some(ended) = self.memory_of_requests().of.get_mut(id).and_then(|known| known.ended.as_mut()) {
                        ended.to_tell = left;
                    }
                    return;
                }
                // Another agent of the same request was told just now: read who is left again.
                Ok(false) => {}
                Err(e) => {
                    tracing::warn!(id, error = %e, "sensitive request: that its agent was told could not be written");
                    return;
                }
            }
        }
    }

    /// Stop answering for what ended at or before `ended_by`, and delete what ended long ago.
    fn prune(&self, ended_by: i64, now_ms: i64) {
        for place in self.places() {
            if let Err(e) = self.with(place, |c| approvals::prune(c, ended_by, now_ms - KEEP_ROW_MS)) {
                tracing::warn!(error = %e, "sensitive requests: old ones could not be cleared");
            }
        }
    }
}

/// `plain`, as `row` keeps it in `place`: sealed with `key` on the disk.
fn subject_for(place: Place, row: &ApprovalRow, plain: &str, key: Option<seal::Key>) -> Result<Vec<u8>, String> {
    match place {
        Place::Memory => Ok(plain.as_bytes().to_vec()),
        Place::Disk => seal::seal_bytes(&key.ok_or("the Vault key isn't open")?, &context(row), plain.as_bytes()),
    }
}

/// What a sealed row asks for, if `key` opens it and it is exactly what was written.
fn opened(key: &seal::Key, row: &ApprovalRow) -> Option<Subject> {
    subject_in(row, &seal::open_bytes(key, &context(row), row.subject.as_deref()?)?)
}

/// What `plain` asks for, if it is what `row` was filed with.
fn subject_in(row: &ApprovalRow, plain: &[u8]) -> Option<Subject> {
    if row.op_version != OP_VERSION || digest(&row.op, plain, &row.card) != row.digest {
        return None;
    }
    serde_json::from_slice(plain).ok()
}

impl Request {
    /// The agents that asked for this: the first, then those that joined.
    pub fn askers(&self) -> Vec<&str> {
        std::iter::once(self.requester_uid.as_str()).chain(self.also_asked_by.iter().map(|a| a.uid.as_str())).collect()
    }

    /// Whether `uid` asked for this, first or by joining.
    pub fn asked_by(&self, uid: &str) -> bool {
        self.requester_uid == uid || self.also_asked_by.iter().any(|a| a.uid == uid)
    }

    /// What it asks for, as whoever decides reads it: with when it was asked, if AgentMux restarted since.
    pub fn said(&self) -> String {
        if self.restarts == 0 {
            return self.summary.clone();
        }
        let when = crate::backend::person_zone::format(self.created_ms, "%b %-d at %-I:%M %p").map_or_else(String::new, |at| format!(" on {at}"));
        format!("{}; asked{when}, before AgentMux restarted", self.summary)
    }
}

/// Whether `uid` is an agent of another computer.
fn is_remote(uid: &str) -> bool {
    uid.starts_with(REMOTE_OWNER_PREFIX)
}

fn not_asked(r: &Request) -> String {
    format!("request {} is {}, not waiting for an answer", r.id, status_word(r.status))
}

fn has_ended(r: &Request) -> String {
    format!("request {} has ended ({})", r.id, status_word(r.status))
}

fn status_word(s: Status) -> String {
    serde_json::to_value(s).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

fn status_of(word: &str) -> Option<Status> {
    serde_json::from_value(serde_json::Value::String(word.to_string())).ok()
}

fn to_json(v: &impl serde::Serialize) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

fn request_of(place: Place, row: &ApprovalRow, subject: Subject) -> Request {
    Request {
        id: row.id.clone(),
        requester_uid: row.requester_uid.clone(),
        requester_slug: row.requester.clone(),
        op: row.op.clone(),
        facts: subject.facts,
        target: subject.target,
        summary: row.card.clone(),
        reason: row.reason.clone(),
        status: status_of(&row.state).unwrap_or(Status::Expired),
        decided_by: row.decided_by.clone(),
        deny_reason: row.deny_reason.clone(),
        also_asked_by: serde_json::from_str(&row.also_asked).unwrap_or_default(),
        created_ms: row.created,
        decided_ms: row.decided,
        opened_ms: row.opened,
        deadline_ms: row.deadline,
        ended_ms: row.ended,
        restarts: row.restarts,
        on_disk: place == Place::Disk,
    }
}

/// `row`, ended by AgentMux itself: at a restart, or because it can't be read.
fn ended_row(row: &ApprovalRow, outcome: Status, why: &str, now_ms: i64) -> ApprovalRow {
    ApprovalRow { subject: None, state: status_word(outcome), rev: row.rev.wrapping_add(1), deny_reason: why.to_string(), ended: Some(now_ms), ..row.clone() }
}

/// Whether a row says that its request has not ended. A state that is no word of AgentMux's counts as open.
fn is_open(row: &ApprovalRow) -> bool {
    status_of(&row.state).is_none_or(Status::is_open)
}

/// Who has to be told that AgentMux itself ended a request: the agents of this AgentMux that asked (one of another machine reads
/// how it ended itself, `sensitive_window::tell_one`), and the person when nobody can say whether it happened.
fn to_be_told(r: &Request) -> Vec<String> {
    let mut who: Vec<String> = r.askers().into_iter().filter(|uid| !is_remote(uid) && *uid != PERSON).map(str::to_string).collect();
    if r.status == Status::Unknown {
        who.push(PERSON.to_string());
    }
    who
}

/// The install and the version, `version`, that file a request.
fn made_by(version: &str) -> String {
    format!("{}/{version}", crate::backend::fleet_source::install_id().unwrap_or_default())
}

/// What is asked for and what is shown for it, as one value. Each part goes in with its length, so text can't move from one
/// part to the next and give the same value.
fn digest(op: &str, subject: &[u8], card: &str) -> String {
    let mut h = Sha256::new();
    let version = OP_VERSION.to_be_bytes();
    let parts: [&[u8]; 5] = [b"agentmux-approval-v1", op.as_bytes(), &version, subject, card.as_bytes()];
    for part in parts {
        h.update((part.len() as u64).to_be_bytes());
        h.update(part);
    }
    hex::encode(h.finalize())
}

/// What a sealed subject is tied to: every other field of its open row, so none can be changed without it showing. Left out
/// are whether it is listed and who has to be told, which only matter once it ended.
fn context(r: &ApprovalRow) -> String {
    let filed = serde_json::json!([r.id, r.op, r.op_version, r.digest, r.card, r.reason, r.made_by, r.created]);
    let now = serde_json::json!([r.requester_uid, r.requester, r.also_asked, r.state, r.rev, r.decided_by, r.deny_reason, r.decided, r.opened, r.deadline, r.ended, r.restarts]);
    format!("sensitive-request:{filed}{now}")
}

#[cfg(test)]
#[path = "sensitive_requests_stored_tests.rs"]
mod stored_tests;

#[cfg(test)]
#[path = "sensitive_requests_tests.rs"]
mod tests;

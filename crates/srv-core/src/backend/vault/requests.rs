// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Agents' requests for a new Vault entry, waiting for the person
//! (docs/specs/SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md §5.4).
//!
//! `Vault` `request` asks here; the pane shows each request and the person
//! fills the entry in or dismisses it, through the host. The agent hears the
//! new entry's id, never its value. An agent can ask; it can never answer.
//!
//! An agent's session can end while it waits (a restart, a resume, an upgrade),
//! and the agent then asks again. The same verified agent asking for the same
//! entry (kind, label, Vault and plain details) is that retry, so it joins the
//! request already open, or gets the entry the person already saved, rather than
//! opening a second form. A dismissed form isn't kept: asking again after it
//! opens a new one.
//!
//! A verified agent's own request stays until the person answers it, for [`KEPT_FOR_MS`] at most: it is on disk
//! (`storage::vault_requests`), so a restart or an upgrade doesn't lose it. Its answer is kept until the agent has been
//! told: by a call of its own whose reply went out ([`ForCall`]), else by a note (`request_notes`). Every other request
//! lives in memory, for an hour.
//!
//! Such a request is its agent's by the agent's permanent id, not only by its name: a new agent that takes a deleted one's name
//! neither joins its request nor hears its answer. It goes when its agent is deleted ([`Requests::agent_gone`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use serde::Serialize;
use tokio::sync::oneshot;

use crate::backend::storage::store::Store;
use crate::backend::storage::vault_requests::{VaultRequestRow, OPEN};

#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct VaultRequest {
    pub id: String,
    /// The agent that asked, as its verified identity names it.
    pub agent: String,
    /// The asking agent's permanent id, empty when it has none. A window finds an agent's own row by this, never
    /// by a name, which two agents can share.
    pub agent_uid: String,
    pub kind: String,
    pub label: String,
    /// The agent's reason, shown to the person.
    pub why: String,
    #[ts(type = "number")]
    pub requested_ms: u64,
    /// The asking agent's own pane, where the person answers it; empty when
    /// the agent's identity didn't verify.
    pub block_id: String,
    /// The asking agent's own pane, shown by a window or not: its card is there when the pane opens.
    pub pane: String,
    /// The Vault the agent asked the entry to go in (its id), if it named one: the form
    /// starts on it. Empty when it didn't.
    pub vault: String,
    /// Plain details the agent gave for the entry (a login's site and user name): the form starts with them, for the person to keep or
    /// change. Never a value.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub fields: Option<BTreeMap<String, String>>,
}

/// What an agent is told when its request found entries it may already use, and nobody was asked.
pub const FOUND_MESSAGE: &str = "The Vault already holds what you asked for, so nobody was asked. Use one: Browser signin (a login with shared_with_you true), Browser fill with vault, or a Terminal secrets rule. A login that is not shared with your browser profile needs Vault share (the person is asked once). To ask for a different entry anyway, make the request name it apart from these: for a login, give the user name the new account is for in fields.username; for anything else, put the words that tell it apart in the label (a request fits an entry only when every word of its label is in the entry's label or tags)";

/// The plain details a request may start an entry with: where it is used and who it is for, never a value.
const REQUEST_FIELDS: [&str; 4] = ["site", "username", "realm", "proxy"];
/// Longest one detail an agent gives a request.
const MAX_FIELD_CHARS: usize = 300;
/// The line the person's answer leaves on the entry it made for an agent's request (the target is the agent): it is how a later
/// update knows the agent asked for the entry.
pub const FILLED: &str = "filled a request";

/// The details an agent gave a request, checked: only the plain details above that the kind has, each short, a site one exact
/// origin. A detail the kind cannot take is refused by name, never dropped, so the agent knows what the person was not given.
pub fn clean_fields(kind: &str, asked: &BTreeMap<String, String>) -> Result<Option<BTreeMap<String, String>>, String> {
    let have: &[&str] = super::kinds::kind(kind).map(|k| k.fields).unwrap_or(&[]);
    let allowed: Vec<&str> = REQUEST_FIELDS.iter().copied().filter(|f| have.contains(f)).collect();
    let mut out = BTreeMap::new();
    for (name, value) in asked {
        if !allowed.contains(&name.as_str()) {
            let can = if allowed.is_empty() { format!("a {kind} entry takes none") } else { format!("a {kind} entry can start with {}", allowed.join(", ")) };
            return Err(format!("a request can't give {name:?}: {can}"));
        }
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        if value.chars().count() > MAX_FIELD_CHARS {
            return Err(format!("{name} is longer than {MAX_FIELD_CHARS} characters"));
        }
        let value = if name == "site" { super::inspect::agent_origin(value)? } else { value.to_string() };
        out.insert(name.clone(), value);
    }
    Ok((!out.is_empty()).then_some(out))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The person saved it as this entry.
    Created(String),
    Declined,
}

/// What asking gave: a request to wait on, or the answer an earlier ask of the
/// same entry already got. Each carries the request's id.
#[derive(Debug)]
pub enum Asked<'a> {
    /// A new request (`new`), or the one already open from this agent for the same entry.
    /// `stays`: it waits for the person also after this call and a restart, and the agent is told how it ended.
    Waiting { request_id: String, new: bool, stays: bool, call: ForCall<'a> },
    Answered { request_id: String, answer: Answer, call: ForCall<'a> },
    /// It ended, and a note that says how is being handed to the agent at this moment ([`Requests::for_note`]).
    OnItsWay { request_id: String },
}

struct Pending {
    req: VaultRequest,
    /// Whether a retry may join it: only a verified agent's request.
    joinable: bool,
    /// A request Move in opened for the person (an "add to Vault" item): shown like an agent's request, but it
    /// has no asking agent and no waiter, and it is not pruned on the agent request's hour.
    external: bool,
    /// The asking agent's permanent id, when it is known.
    uid: Option<String>,
    /// Whether it is on disk.
    kept: bool,
    /// The calls that wait for its answer, each by its number.
    waiters: Vec<(u64, oneshot::Sender<Answer>)>,
}

impl Pending {
    fn is_over(&self, now: u64) -> bool {
        let most = if self.kept { KEPT_FOR_MS } else { MAX_AGE_MS };
        !self.external && now.saturating_sub(self.req.requested_ms) >= most
    }

    /// Whether `req`, asked by the verified agent `uid`, is a retry of this one.
    fn is_joined_by(&self, req: &VaultRequest, uid: Option<&str>) -> bool {
        self.joinable && self.uid.as_deref() == uid && same(&self.req, req)
    }
}

/// How a request ended that its agent hasn't heard about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    Answered(Answer),
    /// Nobody answered it for [`KEPT_FOR_MS`].
    Expired,
}

impl Ended {
    /// The words a row keeps it by: the state, and the entry's id.
    fn words(&self) -> (&'static str, &str) {
        match self {
            Ended::Answered(Answer::Created(id)) => ("created", id),
            Ended::Answered(Answer::Declined) => ("dismissed", ""),
            Ended::Expired => ("expired", ""),
        }
    }

    fn of(row: &VaultRequestRow) -> Self {
        match row.state.as_str() {
            "created" => Ended::Answered(Answer::Created(row.entry_id.clone())),
            "dismissed" => Ended::Answered(Answer::Declined),
            _ => Ended::Expired,
        }
    }
}

/// An ended request its agent has to be told of.
#[derive(Debug, Clone, PartialEq)]
pub struct Untold {
    pub uid: String,
    pub req: VaultRequest,
    pub ended: Ended,
}

struct Answered {
    req: VaultRequest,
    /// As [`Pending::uid`].
    uid: Option<String>,
    answer: Answer,
    at_ms: u64,
}

impl Answered {
    /// Whether it answers `req`, asked by the verified agent `uid`.
    fn is_for(&self, req: &VaultRequest, uid: Option<&str>) -> bool {
        self.uid.as_deref() == uid && same(&self.req, req)
    }
}

/// Both lists under one lock, so a retry never falls between a request leaving
/// `pending` and its answer reaching `answered`.
#[derive(Default)]
struct Lists {
    pending: Vec<Pending>,
    answered: Vec<Answered>,
    /// Each stays here, and on disk, until a call of its agent or a note has told it.
    untold: Vec<Untold>,
    /// Who tells one of them at this moment, by its id: a note never tells what a call has, nor a call what a note has.
    telling: HashMap<String, Teller>,
    /// The number of the newest call.
    calls: u64,
}

impl Lists {
    fn next_call(&mut self) -> u64 {
        self.calls += 1;
        self.calls
    }

    /// The call `call` has the answer of the request `id` from now on.
    fn with_call(&mut self, id: &str, call: u64) {
        if let Teller::Calls(calls) = self.telling.entry(id.to_string()).or_insert_with(|| Teller::Calls(HashSet::new())) {
            calls.insert(call);
        }
    }
}

enum Teller {
    /// For the length of one try to hand it over.
    Note,
    /// Every call that waited for it, or asked for it since, until the reply of one of them went out.
    Calls(HashSet<u64>),
}

/// An agent's call that asked for an entry, and the answer it may have. Dropped before [`ForCall::told`], it leaves the answer
/// owed: the agent's session ended, or its wait ran out just then. The answer is on disk until then, so it is owed after a
/// restart too. The agent is told at least once: after a stop it may hear an answer again.
pub struct ForCall<'a> {
    requests: &'a Requests,
    request_id: String,
    call: u64,
    answer: Option<oneshot::Receiver<Answer>>,
}

impl std::fmt::Debug for ForCall<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "call {} for {}", self.call, self.request_id)
    }
}

impl ForCall<'_> {
    /// The person's answer; none when the request ended without one.
    pub async fn answer(&mut self) -> Option<Answer> {
        self.answer.as_mut()?.await.ok()
    }

    /// The reply with the answer went out to the agent. Writes to the disk.
    pub fn told(self) {
        let has_it = matches!(self.requests.lists().telling.get(&self.request_id), Some(Teller::Calls(calls)) if calls.contains(&self.call));
        if has_it {
            self.requests.told(&self.request_id);
        }
    }
}

impl Drop for ForCall<'_> {
    fn drop(&mut self) {
        // First, so that no answer goes to this call any more.
        self.answer = None;
        let uid = {
            let mut lists = self.requests.lists();
            let Some(Teller::Calls(calls)) = lists.telling.get_mut(&self.request_id) else { return };
            if !calls.remove(&self.call) || !calls.is_empty() {
                return;
            }
            lists.telling.remove(&self.request_id);
            lists.untold.iter().find(|u| u.req.id == self.request_id).map(|u| u.uid.clone())
        };
        if let Some(uid) = uid {
            self.requests.owed_to(&uid);
        }
    }
}

/// What one try of a note has to tell ([`Requests::for_note`]). No call and no other note tells any of it meanwhile. Dropped, it
/// gives back what the agent wasn't told; that is on disk all along, so AgentMux stopping in the middle loses none.
pub struct ForNote<'a> {
    requests: &'a Requests,
    pub untold: Vec<Untold>,
}

impl ForNote<'_> {
    /// The agent got the note.
    pub fn told(self) {
        self.untold.iter().for_each(|u| self.requests.told(&u.req.id));
    }
}

impl Drop for ForNote<'_> {
    fn drop(&mut self) {
        let mut lists = self.requests.lists();
        for u in &self.untold {
            lists.telling.remove(&u.req.id);
        }
    }
}

/// Where the requests that stay are kept, and who is told that an agent has something to hear.
struct Disk {
    store: Arc<Store>,
    channel: String,
    owed: fn(&str),
}

#[derive(Default)]
pub struct Requests {
    lists: Mutex<Lists>,
    disk: OnceLock<Disk>,
    /// Held while one that stays is looked for and filed, so the same ask twice at once files one, and while one is answered
    /// or closed, so it ends one way and the disk says how before anybody hears it. The disk is written under this lock and
    /// never under `lists`, which every window's list needs.
    filing: Mutex<()>,
}

pub fn requests() -> &'static Requests {
    static REQUESTS: OnceLock<Requests> = OnceLock::new();
    REQUESTS.get_or_init(Requests::default)
}

/// At most this many requests wait at once; the oldest is declined.
const MAX_PENDING: usize = 16;
/// At most this many Move in requests shown beside them.
const MAX_EXTERNAL: usize = 64;
const MAX_AGE_MS: u64 = 60 * 60 * 1000;
/// How long a request that is on disk waits for the person.
pub const KEPT_FOR_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// At most this many of those wait at once, for one agent and in all: one more is refused, and none is dropped for it.
const MAX_KEPT_PER_AGENT: usize = 8;
const MAX_KEPT: usize = 64;
/// Most answers kept for a retry to find.
const MAX_ANSWERED: usize = 64;

/// Whether two asks are for one entry: one agent, one kind, label and Vault, and the same plain details (a login for
/// another user name or site is another entry), letter case aside. A name is not one agent for ever: whoever asks this
/// compares the agents' permanent ids too.
fn same(a: &VaultRequest, b: &VaultRequest) -> bool {
    let details = |r: &VaultRequest| r.fields.iter().flatten().map(|(k, v)| (k.clone(), v.to_lowercase())).collect::<Vec<_>>();
    a.agent == b.agent && a.kind == b.kind && a.vault == b.vault && a.label.trim().to_lowercase() == b.label.trim().to_lowercase() && details(a) == details(b)
}

fn now() -> u64 {
    agentmux_common::time::now_ms_u64()
}

/// `req`, as `uid`'s open request in `channel` is kept.
fn row_of(req: &VaultRequest, uid: &str, channel: &str) -> VaultRequestRow {
    VaultRequestRow {
        id: req.id.clone(),
        channel: channel.to_string(),
        uid: uid.to_string(),
        agent: req.agent.clone(),
        kind: req.kind.clone(),
        label: req.label.clone(),
        why: req.why.clone(),
        requested_ms: req.requested_ms as i64,
        vault_id: req.vault.clone(),
        fields: serde_json::to_string(&req.fields.clone().unwrap_or_default()).unwrap_or_default(),
        state: OPEN.to_string(),
        entry_id: String::new(),
        ended_ms: 0,
    }
}

/// The request a row keeps. Its agent's pane isn't kept: a restart gives the agent a new one ([`Requests::moved`]).
fn request_of(row: &VaultRequestRow) -> VaultRequest {
    let fields: BTreeMap<String, String> = serde_json::from_str(&row.fields).unwrap_or_default();
    VaultRequest {
        id: row.id.clone(),
        agent: row.agent.clone(),
        agent_uid: row.uid.clone(),
        kind: row.kind.clone(),
        label: row.label.clone(),
        why: row.why.clone(),
        requested_ms: row.requested_ms.max(0) as u64,
        block_id: String::new(),
        pane: String::new(),
        vault: row.vault_id.clone(),
        fields: (!fields.is_empty()).then_some(fields),
    }
}

impl Requests {
    fn lists(&self) -> MutexGuard<'_, Lists> {
        self.lists.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Writes to the disk, if there is one. What can't be written is logged: the request goes on in memory.
    fn on_disk<T>(&self, what: &str, write: impl FnOnce(&Disk) -> Result<T, crate::backend::storage::error::StoreError>) -> Option<T> {
        write(self.disk.get()?).map_err(|e| tracing::warn!(error = %e, "vault requests: {what} could not be written")).ok()
    }

    /// At start, before any agent asks: keep requests in `store` from now on, and take up the ones `channel` left there.
    /// One whose agent is gone goes. `owed` is called with an agent's id whenever it has something to hear.
    pub fn keep_in(&self, store: Arc<Store>, channel: String, agent_exists: impl Fn(&str) -> bool, owed: fn(&str)) {
        let left = store.vault_requests(&channel);
        if self.disk.set(Disk { store, channel, owed }).is_err() {
            return;
        }
        let rows = left.unwrap_or_else(|e| {
            tracing::warn!(error = %e, "vault requests: the ones left open could not be read");
            Vec::new()
        });
        for row in rows {
            if !agent_exists(&row.uid) {
                self.on_disk("that an agent is gone", |d| d.store.vault_request_remove(&row.id));
                continue;
            }
            let req = request_of(&row);
            if row.state == OPEN {
                self.lists().pending.push(Pending { req, joinable: true, external: false, uid: Some(row.uid), kept: true, waiters: Vec::new() });
            } else {
                let ended = Ended::of(&row);
                self.lists().untold.push(Untold { uid: row.uid, req, ended });
            }
        }
        self.close_old();
    }

    /// Asks the person for `req`, for the verified agent `uid`: the request stays until it is answered. Refused, in words for
    /// the agent, when it has too many open. An answer the agent hasn't heard is given here, unless a note has it.
    pub fn ask_kept(&self, req: VaultRequest, uid: &str) -> Result<Asked<'_>, String> {
        if self.disk.get().is_none() {
            return Ok(self.ask_as(req, true, Some(uid), false));
        }
        let _filing = self.filing.lock().unwrap_or_else(|p| p.into_inner());
        self.close_old_ones();
        // Nobody answered this one: the agent asks again instead of hearing that.
        let mut unanswered = None;
        {
            let mut lists = self.lists();
            if let Some(at) = lists.untold.iter().position(|u| u.uid == uid && same(&u.req, &req)) {
                let id = lists.untold[at].req.id.clone();
                if matches!(lists.telling.get(&id), Some(Teller::Note)) {
                    return Ok(Asked::OnItsWay { request_id: id });
                }
                match lists.untold[at].ended.clone() {
                    Ended::Answered(answer) => {
                        let call = lists.next_call();
                        lists.with_call(&id, call);
                        return Ok(Asked::Answered { request_id: id.clone(), answer, call: ForCall { requests: self, request_id: id, call, answer: None } });
                    }
                    Ended::Expired => unanswered = Some(lists.untold.remove(at)),
                }
            }
        }
        if let Err(too_many) = self.has_room(&req, uid) {
            self.lists().untold.extend(unanswered);
            return Err(too_many);
        }
        // On disk first: a request the person can see is never one a restart loses.
        let kept = !self.is_known(&req, uid) && self.on_disk("a new one", |d| d.store.vault_request_add(&row_of(&req, uid, &d.channel))).is_some();
        if let Some(u) = unanswered {
            self.on_disk("that its agent asked again", |d| d.store.vault_request_remove(&u.req.id));
        }
        Ok(self.ask_as(req, true, Some(uid), kept))
    }

    /// Refused, in words for the agent `uid`, when `req` would be one more than may wait at once.
    fn has_room(&self, req: &VaultRequest, uid: &str) -> Result<(), String> {
        let lists = self.lists();
        let open = |p: &&Pending| p.kept;
        let new = !lists.pending.iter().any(|p| p.is_joined_by(req, Some(uid)));
        let mine = lists.pending.iter().filter(open).filter(|p| p.uid.as_deref() == Some(uid)).count();
        if new && mine >= MAX_KEPT_PER_AGENT {
            return Err(format!("{mine} of your requests already wait for the person, which is the most: wait for an answer, or ask them which they still want to fill in"));
        }
        if new && lists.pending.iter().filter(open).count() >= MAX_KEPT {
            return Err(format!("{MAX_KEPT} requests of agents already wait for the person, which is the most: tell them, and ask again when some are answered"));
        }
        Ok(())
    }

    /// Whether the agent `uid`'s ask for `req`'s entry was answered within the hour, or is open.
    fn is_known(&self, req: &VaultRequest, uid: &str) -> bool {
        let lists = self.lists();
        let now = now();
        lists.answered.iter().any(|a| now.saturating_sub(a.at_ms) < MAX_AGE_MS && a.is_for(req, Some(uid)))
            || lists.pending.iter().any(|p| !p.is_over(now) && p.is_joined_by(req, Some(uid)))
    }

    /// Ends the requests on disk that nobody answered for [`KEPT_FOR_MS`]; their agents are told.
    pub fn close_old(&self) {
        // One that is being answered is not old any more.
        let _filing = self.filing.lock().unwrap_or_else(|p| p.into_inner());
        self.close_old_ones();
    }

    /// [`Requests::close_old`], for a caller that holds `filing`.
    fn close_old_ones(&self) {
        let now = now();
        let over: Vec<Untold> = {
            let mut lists = self.lists();
            let (over, open): (Vec<Pending>, Vec<Pending>) = std::mem::take(&mut lists.pending).into_iter().partition(|p| p.kept && p.is_over(now));
            lists.pending = open;
            let over: Vec<Untold> = over.into_iter().filter_map(|p| Some(Untold { uid: p.uid?, req: p.req, ended: Ended::Expired })).collect();
            lists.untold.extend(over.iter().cloned());
            over
        };
        for u in &over {
            self.write_ended(&u.req.id, &u.ended);
            self.owed_to(&u.uid);
        }
    }

    fn write_ended(&self, id: &str, ended: &Ended) {
        let (state, entry) = ended.words();
        self.on_disk("how one ended", |d| d.store.vault_request_end(id, state, entry, now() as i64));
    }

    /// Whoever tells agents hears that the agent `uid` has something to hear.
    fn owed_to(&self, uid: &str) {
        if let Some(d) = self.disk.get() {
            (d.owed)(uid);
        }
    }

    /// Whether the agent of some pane may have a request here, or something to hear. Cheap: every agent that starts asks.
    pub fn any_kept(&self) -> bool {
        let lists = self.lists();
        !lists.untold.is_empty() || lists.pending.iter().any(|p| p.kept)
    }

    /// The agent `uid` was deleted: nobody is asked for it any more, and nobody is left to hear an answer. Whether the person
    /// was being asked for it.
    pub fn agent_gone(&self, uid: &str) -> bool {
        // None of its asks is between the disk and the list meanwhile.
        let _filing = self.filing.lock().unwrap_or_else(|p| p.into_inner());
        let (open, untold) = {
            let mut lists = self.lists();
            lists.answered.retain(|a| a.uid.as_deref() != Some(uid));
            let (open, others): (Vec<Pending>, Vec<Pending>) = std::mem::take(&mut lists.pending).into_iter().partition(|p| p.uid.as_deref() == Some(uid));
            lists.pending = others;
            let (untold, others): (Vec<Untold>, Vec<Untold>) = std::mem::take(&mut lists.untold).into_iter().partition(|u| u.uid == uid);
            lists.untold = others;
            for u in &untold {
                lists.telling.remove(&u.req.id);
            }
            (open, untold)
        };
        for id in open.iter().filter(|p| p.kept).map(|p| &p.req.id).chain(untold.iter().map(|u| &u.req.id)) {
            self.on_disk("that an agent is gone", |d| d.store.vault_request_remove(id));
        }
        !open.is_empty()
    }

    /// The agent `uid` runs in the pane `pane` now: its open requests are answered there. Whether that changed any.
    pub fn moved(&self, uid: &str, pane: &str) -> bool {
        let mut changed = false;
        for p in self.lists().pending.iter_mut().filter(|p| p.kept && p.uid.as_deref() == Some(uid) && p.req.pane != pane) {
            p.req.pane = pane.to_string();
            p.req.block_id = String::new();
            changed = true;
        }
        changed
    }

    /// Takes what the agent `uid` still has to hear for one try of a note. None when it has heard everything; empty when
    /// a call or another note has all of it now.
    pub fn for_note(&self, uid: &str) -> Option<ForNote<'_>> {
        let mut lists = self.lists();
        let Lists { untold, telling, .. } = &mut *lists;
        let mut owed = untold.iter().filter(|u| u.uid == uid).peekable();
        owed.peek()?;
        let untold: Vec<Untold> = owed.filter(|u| !telling.contains_key(&u.req.id)).cloned().collect();
        telling.extend(untold.iter().map(|u| (u.req.id.clone(), Teller::Note)));
        Some(ForNote { requests: self, untold })
    }

    /// What the agent `uid` still has to hear.
    #[cfg(test)]
    pub(super) fn untold(&self, uid: &str) -> Vec<Untold> {
        self.lists().untold.iter().filter(|u| u.uid == uid).cloned().collect()
    }

    /// The agents that still have something to hear.
    pub fn owed(&self) -> Vec<String> {
        let mut uids: Vec<String> = self.lists().untold.iter().map(|u| u.uid.clone()).collect();
        uids.sort();
        uids.dedup();
        uids
    }

    /// The agent of the request `id` was told how it ended.
    pub fn told(&self, id: &str) {
        {
            let mut lists = self.lists();
            lists.untold.retain(|u| u.req.id != id);
            lists.telling.remove(id);
        }
        self.on_disk("that its agent was told", |d| d.store.vault_request_remove(id));
    }

    /// Asks the person for `req`. `verified` says the agent's identity was proven:
    /// only then is an ask for the same entry taken as a retry, since
    /// every unverified caller shares one name. The request lives in memory, for an hour.
    pub fn ask(&self, req: VaultRequest, verified: bool) -> Asked<'_> {
        self.ask_as(req, verified, None, false)
    }

    fn ask_as(&self, req: VaultRequest, verified: bool, uid: Option<&str>, kept: bool) -> Asked<'_> {
        let mut lists = self.lists();
        let now = now();
        let call = lists.next_call();
        let for_call = |request_id: &str, answer| ForCall { requests: self, request_id: request_id.to_string(), call, answer };
        lists.answered.retain(|a| now.saturating_sub(a.at_ms) < MAX_AGE_MS);
        if verified {
            if let Some(a) = lists.answered.iter().rev().find(|a| a.is_for(&req, uid)) {
                // The agent heard it before, so nothing is owed whatever becomes of this call.
                return Asked::Answered { request_id: a.req.id.clone(), answer: a.answer.clone(), call: for_call(&a.req.id, None) };
            }
        }
        let (tx, rx) = oneshot::channel();
        let pending = &mut lists.pending;
        // One on disk ends only by `close_old`, which tells its agent.
        pending.retain(|p| p.kept || !p.is_over(now));
        if verified {
            if let Some(open) = pending.iter_mut().find(|p| p.is_joined_by(&req, uid)) {
                open.waiters.push((call, tx));
                return Asked::Waiting { request_id: open.req.id.clone(), new: false, stays: open.kept, call: for_call(&open.req.id, Some(rx)) };
            }
        }
        let in_memory = |p: &Pending| !p.external && !p.kept;
        if !kept && pending.iter().filter(|p| in_memory(p)).count() >= MAX_PENDING {
            if let Some(index) = pending.iter().position(in_memory) {
                let oldest = pending.remove(index);
                for (_, w) in oldest.waiters {
                    let _ = w.send(Answer::Declined);
                }
            }
        }
        let request_id = req.id.clone();
        pending.push(Pending { req, joinable: verified, external: false, uid: uid.map(str::to_string), kept, waiters: vec![(call, tx)] });
        let call = for_call(&request_id, Some(rx));
        Asked::Waiting { request_id, new: true, stays: kept, call }
    }

    /// Show a request that has no asking agent or waiter (a Move in "add to Vault" item). Registering the
    /// same id again is a no-op, so syncing from the plan is safe.
    pub fn register(&self, req: VaultRequest) {
        let mut lists = self.lists();
        let pending = &mut lists.pending;
        if pending.iter().any(|p| p.req.id == req.id) {
            return;
        }
        if pending.iter().filter(|p| p.external).count() >= MAX_EXTERNAL {
            return;
        }
        pending.push(Pending { req, joinable: false, external: true, uid: None, kept: false, waiters: Vec::new() });
    }

    /// Take a request out of the list without it being answered as an entry (a deferral or an undo).
    pub fn remove(&self, id: &str) {
        let mut lists = self.lists.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(index) = lists.pending.iter().position(|p| p.req.id == id) {
            let open = lists.pending.remove(index);
            for (_, w) in open.waiters {
                let _ = w.send(Answer::Declined);
            }
        }
    }

    /// The person's answer; false if nothing waits under `id`. Every agent waiting
    /// on it hears it, and a retry within the hour finds the entry it made. A
    /// dismissal isn't kept, so the agent can ask for the form again. One that was
    /// on disk is owed until a call's reply with it went out ([`ForCall`]); when no
    /// call waits any more, its agent is told.
    pub fn answer(&self, id: &str, answer: Answer) -> bool {
        let _filing = self.filing.lock().unwrap_or_else(|p| p.into_inner());
        let Some(kept) = self.lists().pending.iter().find(|p| p.req.id == id).map(|p| p.kept) else {
            return false;
        };
        let ended = Ended::Answered(answer.clone());
        if kept {
            self.write_ended(id, &ended);
        }
        let to_tell = {
            let mut lists = self.lists();
            let Some(i) = lists.pending.iter().position(|p| p.req.id == id) else {
                return false;
            };
            let open = lists.pending.remove(i);
            let owed_to = open.uid.clone().filter(|_| kept);
            for (call, w) in open.waiters {
                if w.send(answer.clone()).is_ok() && owed_to.is_some() {
                    lists.with_call(id, call);
                }
            }
            lists.untold.extend(owed_to.clone().map(|uid| Untold { uid, req: open.req.clone(), ended }));
            if open.joinable && matches!(answer, Answer::Created(_)) {
                if lists.answered.len() >= MAX_ANSWERED {
                    lists.answered.remove(0);
                }
                lists.answered.push(Answered { req: open.req, uid: open.uid, answer, at_ms: now() });
            }
            owed_to.filter(|_| !lists.telling.contains_key(id))
        };
        if let Some(uid) = to_tell {
            self.owed_to(&uid);
        }
        true
    }

    /// The entry `id` was deleted: neither a retry nor a note may say it exists.
    pub fn forget_entry(&self, id: &str) {
        let made = Answer::Created(id.to_string());
        let gone: Vec<String> = {
            let mut lists = self.lists();
            lists.answered.retain(|a| a.answer != made);
            lists.untold.iter().filter(|u| u.ended == Ended::Answered(made.clone())).map(|u| u.req.id.clone()).collect()
        };
        gone.iter().for_each(|request| self.told(request));
    }

    pub fn get(&self, id: &str) -> Option<VaultRequest> {
        self.lists().pending.iter().find(|p| p.req.id == id).map(|p| p.req.clone())
    }

    /// The requests still open. One stays after its agent stops waiting: on disk until it is answered
    /// ([`KEPT_FOR_MS`] at most), and in memory for an hour (the agent finds the entry with `list`, or by asking again).
    /// It never writes to the disk: the lists are made on the way to every window.
    pub fn list(&self) -> Vec<VaultRequest> {
        let mut lists = self.lists();
        let now = now();
        lists.pending.retain(|p| p.kept || !p.is_over(now));
        lists.pending.iter().filter(|p| !p.is_over(now)).map(|p| p.req.clone()).collect()
    }
}

#[cfg(test)]
#[path = "requests_kept_tests.rs"]
mod kept_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn req(id: &str) -> VaultRequest {
        VaultRequest {
            vault: String::new(),
            id: id.into(),
            agent: "Agent1".into(),
            agent_uid: String::new(),
            kind: "api-key".into(),
            label: "Stripe".into(),
            why: "tests".into(),
            requested_ms: now(),
            block_id: "pane-1".into(),
            pane: "pane-1".into(),
            fields: None,
        }
    }

    fn given(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn a_request_starts_the_form_with_plain_details_that_are_checked_and_never_a_value() {
        let got = clean_fields("login", &given(&[("site", "HTTPS://Example.com:443/"), ("username", "  alex ")])).unwrap();
        assert_eq!(got, Some(given(&[("site", "https://example.com"), ("username", "alex")])), "a site is kept as an origin, a name trimmed");
        assert_eq!(clean_fields("login", &given(&[("username", " ")])).unwrap(), None, "an empty detail is nothing");
        assert_eq!(clean_fields("login", &BTreeMap::new()).unwrap(), None);
        assert!(clean_fields("login", &given(&[("site", "example.com")])).is_err(), "a site is an origin");
        assert!(clean_fields("login", &given(&[("site", "https://*.example.com")])).is_err());
        assert!(clean_fields("login", &given(&[("username", &"x".repeat(MAX_FIELD_CHARS + 1))])).is_err());
        let refused = clean_fields("login", &given(&[("password", "hunter2")])).unwrap_err();
        assert!(refused.contains("password") && refused.contains("site, username, realm, proxy"), "{refused}");
        assert!(!refused.contains("hunter2"), "the refusal never repeats what was given");
        assert!(clean_fields("api-key", &given(&[("site", "https://example.com")])).is_err(), "a kind with no such detail refuses it by name");
    }

    fn waiting(a: Asked<'_>) -> (String, bool, ForCall<'_>) {
        match a {
            Asked::Waiting { request_id, new, call, .. } => (request_id, new, call),
            other => panic!("expected a wait, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn an_answer_reaches_the_waiting_agent_once() {
        let r = Requests::default();
        let (id, new, mut call) = waiting(r.ask(req("q1"), true));
        assert!(new);
        assert_eq!(id, "q1");
        assert_eq!(r.list().len(), 1);
        assert!(r.answer("q1", Answer::Created("api-key-stripe".into())));
        assert!(!r.answer("q1", Answer::Declined), "answered already");
        assert_eq!(call.answer().await.unwrap(), Answer::Created("api-key-stripe".into()));
        assert!(r.list().is_empty());
    }

    #[test]
    fn a_request_outlives_its_wait_but_not_an_hour() {
        let r = Requests::default();
        drop(r.ask(req("q1"), true));
        assert_eq!(r.list().len(), 1, "the person can still answer it");
        assert!(r.answer("q1", Answer::Declined), "answering a request nobody waits on is fine");
        let mut old = req("q2");
        old.requested_ms -= MAX_AGE_MS + 1;
        drop(r.ask(old, true));
        assert!(r.list().is_empty());
    }

    // QTest, 2026-10-27: three asks for one key, each cut off when the session ended,
    // opened three forms. A retry now joins the one already open.
    #[tokio::test]
    async fn asking_again_for_the_same_entry_joins_the_open_request() {
        let r = Requests::default();
        let (first, _, mut one) = waiting(r.ask(req("q1"), true));
        let mut again = req("q2");
        again.label = "  stripe ".into();
        let (second, new, mut two) = waiting(r.ask(again, true));
        assert_eq!(second, first);
        assert!(!new);
        assert_eq!(r.list().len(), 1, "no second form");
        r.answer("q1", Answer::Created("api-key-stripe".into()));
        assert_eq!(one.answer().await.unwrap(), Answer::Created("api-key-stripe".into()));
        assert_eq!(two.answer().await.unwrap(), Answer::Created("api-key-stripe".into()));
    }

    #[test]
    fn asking_again_after_the_answer_gets_the_answer() {
        let r = Requests::default();
        drop(r.ask(req("q1"), true));
        r.answer("q1", Answer::Created("api-key-stripe".into()));
        match r.ask(req("q3"), true) {
            Asked::Answered { request_id, answer, .. } => {
                assert_eq!(request_id, "q1");
                assert_eq!(answer, Answer::Created("api-key-stripe".into()));
            }
            other => panic!("expected the earlier answer, got {other:?}"),
        }
        assert!(r.list().is_empty(), "nothing new is opened");
    }

    #[test]
    fn a_dismissed_form_can_be_asked_for_again() {
        let r = Requests::default();
        drop(r.ask(req("q1"), true));
        r.answer("q1", Answer::Declined);
        assert!(waiting(r.ask(req("q2"), true)).1, "a new form, not the old no");
    }

    #[test]
    fn a_deleted_entry_is_not_handed_to_a_retry() {
        let r = Requests::default();
        drop(r.ask(req("q1"), true));
        r.answer("q1", Answer::Created("api-key-stripe".into()));
        r.forget_entry("api-key-stripe");
        assert!(waiting(r.ask(req("q2"), true)).1, "the entry is gone: ask the person again");
    }

    #[test]
    fn another_entry_or_another_agent_is_a_new_request() {
        let r = Requests::default();
        drop(r.ask(req("q1"), true));
        let mut other_label = req("q2");
        other_label.label = "Stripe live".into();
        let mut other_agent = req("q3");
        other_agent.agent = "Agent2".into();
        let mut other_kind = req("q4");
        other_kind.kind = "login".into();
        for q in [other_label, other_agent, other_kind] {
            assert!(waiting(r.ask(q, true)).1, "a different entry gets its own request");
        }
        assert_eq!(r.list().len(), 4);
    }

    #[test]
    fn another_account_or_another_vault_is_its_own_request() {
        let r = Requests::default();
        let for_user = |id: &str, user: &str| VaultRequest { kind: "login".into(), fields: Some(given(&[("site", "https://example.com"), ("username", user)])), ..req(id) };
        drop(r.ask(for_user("q1", "alex"), true));
        let (second, new, _) = waiting(r.ask(for_user("q2", "sam"), true));
        assert!(new, "another user name");
        assert!(waiting(r.ask(VaultRequest { vault: "vault-work".into(), ..for_user("q3", "alex") }, true)).1, "another Vault");
        assert!(!waiting(r.ask(for_user("q4", "Alex"), true)).1, "a user name in any case is the same account");
        r.answer("q1", Answer::Created("login-alex".into()));
        let (still, new, _) = waiting(r.ask(for_user("q5", "sam"), true));
        assert!(!new && still == second, "the other account's answer is not this one's");
    }

    #[test]
    fn unverified_callers_never_join_or_reuse() {
        let r = Requests::default();
        drop(r.ask(req("q1"), false));
        assert!(waiting(r.ask(req("q2"), false)).1);
        assert!(waiting(r.ask(req("q3"), true)).1, "a verified agent doesn't join an unverified request");
        r.answer("q1", Answer::Created("x".into()));
        assert!(matches!(r.ask(req("q5"), false), Asked::Waiting { new: true, .. }), "an unverified answer isn't kept for reuse");
    }
}

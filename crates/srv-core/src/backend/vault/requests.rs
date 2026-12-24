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

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use tokio::sync::oneshot;

#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct VaultRequest {
    pub id: String,
    /// The agent that asked, as its verified identity names it.
    pub agent: String,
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
pub enum Asked {
    /// A new request (`new`), or the one already open from this agent for the same entry.
    Waiting { request_id: String, new: bool, answer: oneshot::Receiver<Answer> },
    Answered { request_id: String, answer: Answer },
}

struct Pending {
    req: VaultRequest,
    /// Whether a retry may join it: only a verified agent's request.
    joinable: bool,
    /// A request Move in opened for the person (an "add to Vault" item): shown like an agent's request, but it
    /// has no asking agent and no waiter, and it is not pruned on the agent request's hour.
    external: bool,
    waiters: Vec<oneshot::Sender<Answer>>,
}

struct Answered {
    req: VaultRequest,
    answer: Answer,
    at_ms: u64,
}

/// Both lists under one lock, so a retry never falls between a request leaving
/// `pending` and its answer reaching `answered`.
#[derive(Default)]
struct Lists {
    pending: Vec<Pending>,
    answered: Vec<Answered>,
}

#[derive(Default)]
pub struct Requests {
    lists: Mutex<Lists>,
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
/// Most answers kept for a retry to find.
const MAX_ANSWERED: usize = 64;

/// Whether two asks are for one entry: one agent, one kind, label and Vault, and the same plain details (a login for
/// another user name or site is another entry), letter case aside.
fn same(a: &VaultRequest, b: &VaultRequest) -> bool {
    let details = |r: &VaultRequest| r.fields.iter().flatten().map(|(k, v)| (k.clone(), v.to_lowercase())).collect::<Vec<_>>();
    a.agent == b.agent && a.kind == b.kind && a.vault == b.vault && a.label.trim().to_lowercase() == b.label.trim().to_lowercase() && details(a) == details(b)
}

fn now() -> u64 {
    agentmux_common::time::now_ms_u64()
}

impl Requests {
    /// Asks the person for `req`. `verified` says the agent's identity was proven:
    /// only then is an ask for the same entry taken as a retry, since
    /// every unverified caller shares one name.
    pub fn ask(&self, req: VaultRequest, verified: bool) -> Asked {
        let mut lists = self.lists.lock().unwrap_or_else(|p| p.into_inner());
        let now = now();
        lists.answered.retain(|a| now.saturating_sub(a.at_ms) < MAX_AGE_MS);
        if verified {
            if let Some(a) = lists.answered.iter().rev().find(|a| same(&a.req, &req)) {
                return Asked::Answered { request_id: a.req.id.clone(), answer: a.answer.clone() };
            }
        }
        let (tx, rx) = oneshot::channel();
        let pending = &mut lists.pending;
        pending.retain(|p| p.external || now.saturating_sub(p.req.requested_ms) < MAX_AGE_MS);
        if verified {
            if let Some(open) = pending.iter_mut().find(|p| p.joinable && same(&p.req, &req)) {
                open.waiters.push(tx);
                return Asked::Waiting { request_id: open.req.id.clone(), new: false, answer: rx };
            }
        }
        if pending.iter().filter(|p| !p.external).count() >= MAX_PENDING {
            if let Some(index) = pending.iter().position(|p| !p.external) {
                let oldest = pending.remove(index);
                for w in oldest.waiters {
                    let _ = w.send(Answer::Declined);
                }
            }
        }
        let request_id = req.id.clone();
        pending.push(Pending { req, joinable: verified, external: false, waiters: vec![tx] });
        Asked::Waiting { request_id, new: true, answer: rx }
    }

    /// Show a request that has no asking agent or waiter (a Move in "add to Vault" item). Registering the
    /// same id again is a no-op, so syncing from the plan is safe.
    pub fn register(&self, req: VaultRequest) {
        let mut lists = self.lists.lock().unwrap_or_else(|p| p.into_inner());
        let pending = &mut lists.pending;
        if pending.iter().any(|p| p.req.id == req.id) {
            return;
        }
        if pending.iter().filter(|p| p.external).count() >= MAX_EXTERNAL {
            return;
        }
        pending.push(Pending { req, joinable: false, external: true, waiters: Vec::new() });
    }

    /// Take a request out of the list without it being answered as an entry (a deferral or an undo).
    pub fn remove(&self, id: &str) {
        let mut lists = self.lists.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(index) = lists.pending.iter().position(|p| p.req.id == id) {
            let open = lists.pending.remove(index);
            for w in open.waiters {
                let _ = w.send(Answer::Declined);
            }
        }
    }

    /// The person's answer; false if nothing waits under `id`. Every agent waiting
    /// on it hears it, and a retry within the hour finds the entry it made. A
    /// dismissal isn't kept, so the agent can ask for the form again.
    pub fn answer(&self, id: &str, answer: Answer) -> bool {
        let mut lists = self.lists.lock().unwrap_or_else(|p| p.into_inner());
        let Some(i) = lists.pending.iter().position(|p| p.req.id == id) else {
            return false;
        };
        let open = lists.pending.remove(i);
        for w in open.waiters {
            let _ = w.send(answer.clone());
        }
        if open.joinable && matches!(answer, Answer::Created(_)) {
            if lists.answered.len() >= MAX_ANSWERED {
                lists.answered.remove(0);
            }
            lists.answered.push(Answered { req: open.req, answer, at_ms: now() });
        }
        true
    }

    /// The entry `id` was deleted: a retry must not be told it exists.
    pub fn forget_entry(&self, id: &str) {
        let mut lists = self.lists.lock().unwrap_or_else(|p| p.into_inner());
        lists.answered.retain(|a| a.answer != Answer::Created(id.to_string()));
    }

    pub fn get(&self, id: &str) -> Option<VaultRequest> {
        let lists = self.lists.lock().unwrap_or_else(|p| p.into_inner());
        lists.pending.iter().find(|p| p.req.id == id).map(|p| p.req.clone())
    }

    /// The requests still open. One stays after its agent stops waiting (the
    /// agent finds the entry with `list`, or by asking again), until it is an hour old.
    pub fn list(&self) -> Vec<VaultRequest> {
        let mut lists = self.lists.lock().unwrap_or_else(|p| p.into_inner());
        let now = now();
        lists.pending.retain(|p| p.external || now.saturating_sub(p.req.requested_ms) < MAX_AGE_MS);
        lists.pending.iter().map(|p| p.req.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(id: &str) -> VaultRequest {
        VaultRequest {
            vault: String::new(),
            id: id.into(),
            agent: "Agent1".into(),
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

    fn waiting(a: Asked) -> (String, bool, oneshot::Receiver<Answer>) {
        match a {
            Asked::Waiting { request_id, new, answer } => (request_id, new, answer),
            other => panic!("expected a wait, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn an_answer_reaches_the_waiting_agent_once() {
        let r = Requests::default();
        let (id, new, rx) = waiting(r.ask(req("q1"), true));
        assert!(new);
        assert_eq!(id, "q1");
        assert_eq!(r.list().len(), 1);
        assert!(r.answer("q1", Answer::Created("api-key-stripe".into())));
        assert!(!r.answer("q1", Answer::Declined), "answered already");
        assert_eq!(rx.await.unwrap(), Answer::Created("api-key-stripe".into()));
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
        let (first, _, rx1) = waiting(r.ask(req("q1"), true));
        let mut again = req("q2");
        again.label = "  stripe ".into();
        let (second, new, rx2) = waiting(r.ask(again, true));
        assert_eq!(second, first);
        assert!(!new);
        assert_eq!(r.list().len(), 1, "no second form");
        r.answer("q1", Answer::Created("api-key-stripe".into()));
        assert_eq!(rx1.await.unwrap(), Answer::Created("api-key-stripe".into()));
        assert_eq!(rx2.await.unwrap(), Answer::Created("api-key-stripe".into()));
    }

    #[test]
    fn asking_again_after_the_answer_gets_the_answer() {
        let r = Requests::default();
        drop(r.ask(req("q1"), true));
        r.answer("q1", Answer::Created("api-key-stripe".into()));
        match r.ask(req("q3"), true) {
            Asked::Answered { request_id, answer } => {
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

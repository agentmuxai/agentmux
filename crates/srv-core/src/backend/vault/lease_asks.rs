// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent's request for a lease on a real account, waiting for the person's card in the Vault pane
//! (docs/specs/SPEC_AGENT_SIGN_IN_AUTONOMY_2026_12_12.md §5 and §5.1). A request lives in memory only, for [`KEEP_MS`]:
//! it names an agent, a login, its sites and the agent's reason, never a value. One agent has at most one request per login:
//! asking again replaces it, so a loop of asks never piles cards up.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde::Serialize;

/// How long a request waits for the person before it lapses: the agent asks again.
pub const KEEP_MS: i64 = 15 * 60 * 1000;

/// A request, as the pane's card shows it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Asked {
    pub id: String,
    pub entry: String,
    pub label: String,
    pub agent: String,
    /// The agent's permanent uid: the lease is for this agent and no other of the same name.
    #[serde(skip)]
    pub uid: String,
    /// The sites asked for (exact origins among the login's own).
    pub sites: Vec<String>,
    /// The agent's own reason: shown as "<agent> says", never used to decide anything.
    pub reason: String,
    pub asked_at: i64,
    /// The login's `updated_at` when the agent asked: a login changed since is a different login to approve.
    #[serde(skip)]
    pub entry_updated_at: i64,
    /// The limits the card starts with: hours, and sign-ins a day.
    pub hours: i64,
    pub cap: i64,
}

fn pending() -> &'static Mutex<HashMap<String, Asked>> {
    static PENDING: OnceLock<Mutex<HashMap<String, Asked>>> = OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(HashMap::new()))
}

fn locked() -> std::sync::MutexGuard<'static, HashMap<String, Asked>> {
    pending().lock().unwrap_or_else(|e| e.into_inner())
}

/// Keeps `ask` for the person, replacing the same agent's earlier request for the same login; returns its id, and whether
/// it replaced one (an agent that asks again is not a new question for the person or the history).
pub fn add(mut ask: Asked) -> (String, bool) {
    let mut map = locked();
    let before = map.len();
    map.retain(|_, a| !(a.uid == ask.uid && a.entry == ask.entry));
    let replaced = map.len() < before;
    ask.id = format!("leasereq-{}", uuid::Uuid::new_v4());
    let id = ask.id.clone();
    map.insert(id.clone(), ask);
    (id, replaced)
}

/// The requests still waiting at `now`, oldest first.
pub fn waiting(now: i64) -> Vec<Asked> {
    let mut map = locked();
    map.retain(|_, a| now - a.asked_at < KEEP_MS);
    let mut out: Vec<Asked> = map.values().cloned().collect();
    out.sort_by_key(|a| a.asked_at);
    out
}

/// Takes request `id` away: the person has answered it. `None` when it lapsed or was answered already.
pub fn take(id: &str, now: i64) -> Option<Asked> {
    let mut map = locked();
    let ask = map.remove(id)?;
    (now - ask.asked_at < KEEP_MS).then_some(ask)
}

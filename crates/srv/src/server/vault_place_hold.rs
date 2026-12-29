// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A change an agent asks of a Vault entry that waits for review: a site of another domain on a login, a change of an
//! api-key's service to another domain or to none, or a model route's binding on an api-key (filed as `vault_route_bind`,
//! handled the same way). For a site: one of another registrable domain than any the login has
//! (docs/specs/SPEC_VAULT_AGENTS_USE_SECRETS_WITHOUT_APPROVAL_RECORDED_2026_12_14.md). A site of the same domain is added at
//! once by `Vault update` and recorded; this one is held: filed as the sensitive operation `vault_place_add`, which the super
//! agent reviews and the person can veto in its countdown. Nothing is made on the agent's word. When the countdown ends
//! unvetoed the change is made here, as the agent's, with its reason, and the entry's history says so.

use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex, MutexGuard};

use super::AppState;
use crate::backend::vault::inspect::{self, Held};

/// The history line written when a held site is filed.
const ASKED: &str = "asked to add a site";
/// The same, for a held route binding.
const ASKED_ROUTE: &str = "asked to bind it to a model route";
/// Requests that may wait at once: a new one is refused while the list is full of open ones.
const MAX_KEPT: usize = 32;
/// The longest an agent's reason is carried in the request's facts.
const REASON_MAX: usize = 300;

/// What a held change needs when its countdown ends: who asked, for which entry and what to set.
struct Waiting {
    request_id: String,
    uid: String,
    agent: String,
    entry_id: String,
    field: String,
    value: String,
    reason: String,
    own_profile: Option<String>,
}

static WAITING: LazyLock<Mutex<Vec<Waiting>>> = LazyLock::new(|| Mutex::new(Vec::new()));

fn waiting() -> MutexGuard<'static, Vec<Waiting>> {
    WAITING.lock().unwrap_or_else(|e| e.into_inner())
}

/// The banner's place for a removal: there is no new place to name.
const REMOVED: &str = "none (what is recorded is removed, so it may be used on any site)";

/// What the banner shows of a held change, from facts AgentMux has: never the agent's own words except its reason.
pub(crate) fn facts_for(agent: &str, label: &str, held: &Held, reason: &str) -> BTreeMap<String, String> {
    let reason: String = reason.chars().take(REASON_MAX).collect();
    BTreeMap::from([
        ("agent".to_string(), agent.to_string()),
        ("entry".to_string(), label.to_string()),
        ("field".to_string(), held.field.clone()),
        ("place".to_string(), if held.value.is_empty() { REMOVED.to_string() } else { held.value.clone() }),
        ("reason".to_string(), reason),
    ])
}

/// What the agent is told when its change was held.
pub(crate) const HELD_NOTE: &str = "a site of another domain than this entry has, or removing the site a key is saved for, is not done on your word: it was filed as a sensitive operation (the super agent reviews it and the person can veto its countdown) and is made then, as yours, with your reason. An [AgentMux] note brings the answer. A site of the same domain as one the login has is added at once";

/// What the agent is told when a route binding was held.
pub(crate) const HELD_ROUTE_NOTE: &str = "a tag or label that lets a model route use this key is not set on your word: it was filed as a sensitive operation (the super agent reviews it and the person can veto its countdown) and is made then, as yours, with your reason. An [AgentMux] note brings the answer";

/// Whether a held change is a model route's binding: a site is a field, a binding is a tag or the label.
fn is_route_binding(held: &Held) -> bool {
    matches!(held.field.as_str(), "tags" | "label")
}

/// Files each held change of `updated` as a sensitive request; says what became of them, for the agent's answer.
pub(crate) async fn file(state: &AppState, agent: &str, uid: &str, updated: &inspect::Updated, reason: &str, own_profile: Option<String>) -> String {
    if uid.is_empty() {
        return "this change needs the super agent's review, and this agent has no token to ask with: it was not made".to_string();
    }
    let mut problems = Vec::new();
    for held in &updated.held {
        if !has_room() {
            problems.push(format!("{}: too many site requests are waiting for review", held.field));
            continue;
        }
        let facts = facts_for(agent, &updated.label, held, reason);
        let (op, why, asked) = if is_route_binding(held) {
            ("vault_route_bind", format!("let a model route use the Vault key {} ({} {}) for {agent}", updated.label, held.field, held.value), ASKED_ROUTE)
        } else {
            let why = match held.value.as_str() {
                "" => format!("remove the recorded {} from the Vault entry {} for {agent}", held.field, updated.label),
                value => format!("add {value} to the Vault entry {} for {agent}", updated.label),
            };
            ("vault_place_add", why, ASKED)
        };
        match super::sensitive_handlers::file_request(state, uid, agent, op, &facts, &why).await {
            Ok(filed) => {
                let request_id = filed["id"].as_str().unwrap_or_default().to_string();
                remember(Waiting { request_id, uid: uid.into(), agent: agent.into(), entry_id: updated.id.clone(), field: held.field.clone(), value: held.value.clone(), reason: reason.into(), own_profile: own_profile.clone() });
                let target = format!("{}: {}", held.field, held.value);
                let line = crate::backend::vault::Line { entry_id: &updated.id, label: &updated.label, actor: agent, action: asked, target: &target, outcome: "filed: waiting for review", reason };
                crate::backend::vault::record_line(&state.identity_store, line);
            }
            Err(e) => problems.push(format!("{}: {e}", held.field)),
        }
    }
    if !problems.is_empty() {
        return format!("a held change could not be asked for ({}): it was not made", problems.join("; "));
    }
    let (routes, sites): (Vec<&Held>, Vec<&Held>) = updated.held.iter().partition(|h| is_route_binding(h));
    let notes = [(!sites.is_empty()).then_some(HELD_NOTE), (!routes.is_empty()).then_some(HELD_ROUTE_NOTE)];
    notes.into_iter().flatten().collect::<Vec<_>>().join(". ")
}

/// Whether another held change can wait: the ones whose request ended are dropped first, and one still open is never evicted.
fn has_room() -> bool {
    let mut all = waiting();
    all.retain(|x| crate::backend::sensitive_requests::registry().get(&x.request_id).is_some_and(|r| r.status.is_open()));
    all.len() < MAX_KEPT
}

fn remember(w: Waiting) {
    let mut all = waiting();
    all.retain(|x| !(x.request_id == w.request_id && x.field == w.field && x.value == w.value));
    all.push(w);
}

/// The countdown ended unvetoed: makes each change the request held, as the agent's, if the agent still asks for it.
pub(crate) async fn run_after_countdown(state: &AppState, request_id: &str) -> Result<(), String> {
    let mine: Vec<Waiting> = {
        let mut all = waiting();
        let (mine, rest): (Vec<Waiting>, Vec<Waiting>) = std::mem::take(&mut *all).into_iter().partition(|x| x.request_id == request_id);
        *all = rest;
        mine
    };
    if mine.is_empty() {
        return Err("the change this request was for is no longer known; ask again with Vault update".to_string());
    }
    let askers: Vec<String> = crate::backend::sensitive_requests::registry().get(request_id).map(|r| r.askers().into_iter().map(String::from).collect()).unwrap_or_default();
    let mut made = 0;
    let mut failed = Vec::new();
    for w in mine.into_iter().filter(|w| askers.contains(&w.uid)) {
        let (store, agent, own) = (state.identity_store.clone(), w.agent.clone(), w.own_profile.clone());
        let make = move || {
            let req = inspect::held_update(&store, &w.entry_id, &w.field, &w.value, &agent, &w.reason)?;
            inspect::update_details_approved(&store, &req, &agent, own.as_deref())
        };
        match tokio::task::spawn_blocking(make).await {
            Ok(Ok(_)) => made += 1,
            Ok(Err(e)) => failed.push(e),
            Err(e) => failed.push(e.to_string()),
        }
    }
    super::vault_handlers::publish(state);
    match (made, failed.is_empty()) {
        (0, true) => Err("everyone who asked has withdrawn".to_string()),
        (_, true) => Ok(()),
        (_, false) => Err(failed.join("; ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_facts_are_exactly_the_ones_the_operation_names_and_the_reason_is_cut() {
        let held = Held { field: "site".into(), value: "https://other.example.net".into() };
        let facts = facts_for("builder", "Dashboard", &held, &"r".repeat(900));
        let mut names: Vec<&str> = facts.keys().map(String::as_str).collect();
        names.sort_unstable();
        for op in ["vault_place_add", "vault_route_bind"] {
            let mut want = crate::backend::sensitive_ops::spec(op).unwrap().facts.to_vec();
            want.sort_unstable();
            assert_eq!(names, want, "{op}");
        }
        assert_eq!(facts["reason"].chars().count(), REASON_MAX);
        assert_eq!(facts["place"], "https://other.example.net");
        let removal = Held { field: "service".into(), value: String::new() };
        assert_eq!(facts_for("builder", "Keyed", &removal, "tidy")["place"], REMOVED);
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A site an agent asks to add to a Vault login that is of another registrable domain than any the login has, or a change
//! of an api-key's service to another domain or to none
//! (docs/specs/SPEC_VAULT_AGENTS_USE_SECRETS_WITHOUT_APPROVAL_RECORDED_2026_12_14.md). A site of the same domain is added at
//! once by `Vault update` and recorded; this one is held: filed as the sensitive operation `vault_place_add`, which the super
//! agent reviews and the person can veto in its countdown. Nothing is made on the agent's word. When the countdown ends
//! unvetoed the change is made here, as the agent's, with its reason, and the entry's history says so.

use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex, MutexGuard};

use super::AppState;
use crate::backend::vault::inspect::{self, Held, UpdateRequest};

/// The history line written when a held site is filed.
const ASKED: &str = "asked to add a site";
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

/// Files each held change of `updated` as a sensitive request; says what became of them, for the agent's answer.
pub(crate) async fn file(state: &AppState, agent: &str, uid: &str, updated: &inspect::Updated, reason: &str, own_profile: Option<String>) -> String {
    if uid.is_empty() {
        return "this change needs the super agent's review, and this agent has no token to ask with: nothing was changed".to_string();
    }
    let mut problems = Vec::new();
    for held in &updated.held {
        if !has_room() {
            problems.push(format!("{}: too many site requests are waiting for review", held.field));
            continue;
        }
        let facts = facts_for(agent, &updated.label, held, reason);
        let why = match held.value.as_str() {
            "" => format!("remove the recorded {} from the Vault entry {} for {agent}", held.field, updated.label),
            value => format!("add {value} to the Vault entry {} for {agent}", updated.label),
        };
        match super::sensitive_handlers::file_request(state, uid, agent, "vault_place_add", &facts, &why).await {
            Ok(filed) => {
                let request_id = filed["id"].as_str().unwrap_or_default().to_string();
                remember(Waiting { request_id, uid: uid.into(), agent: agent.into(), entry_id: updated.id.clone(), field: held.field.clone(), value: held.value.clone(), reason: reason.into(), own_profile: own_profile.clone() });
                let target = format!("{}: {}", held.field, held.value);
                let line = crate::backend::vault::Line { entry_id: &updated.id, label: &updated.label, actor: agent, action: ASKED, target: &target, outcome: "filed: waiting for review", reason };
                crate::backend::vault::record_line(&state.identity_store, line);
            }
            Err(e) => problems.push(format!("{}: {e}", held.field)),
        }
    }
    if problems.is_empty() {
        HELD_NOTE.to_string()
    } else {
        format!("a site of another domain could not be asked for ({}): nothing was added", problems.join("; "))
    }
}

/// Whether another held change can wait: the ones whose request ended are dropped first, and one still open is never evicted.
fn has_room() -> bool {
    let mut all = waiting();
    all.retain(|x| crate::backend::sensitive_requests::registry().get(&x.request_id).is_some_and(|r| r.status.is_open()));
    all.len() < MAX_KEPT
}

fn remember(w: Waiting) {
    let mut all = waiting();
    all.retain(|x| !(x.request_id == w.request_id && x.field == w.field));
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
        return Err("the site this request was for is no longer known; ask again with Vault update".to_string());
    }
    let askers: Vec<String> = crate::backend::sensitive_requests::registry().get(request_id).map(|r| r.askers().into_iter().map(String::from).collect()).unwrap_or_default();
    let mut made = 0;
    let mut failed = Vec::new();
    for w in mine.into_iter().filter(|w| askers.contains(&w.uid)) {
        let req = UpdateRequest { id: w.entry_id.clone(), label: None, fields: BTreeMap::from([(w.field.clone(), w.value.clone())]), tags: None, reason: Some(w.reason.clone()), pane: String::new() };
        let (store, agent, own) = (state.identity_store.clone(), w.agent.clone(), w.own_profile.clone());
        match tokio::task::spawn_blocking(move || inspect::update_details_approved(&store, &req, &agent, own.as_deref())).await {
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
        let spec = crate::backend::sensitive_ops::spec("vault_place_add").unwrap();
        let mut names: Vec<&str> = facts.keys().map(String::as_str).collect();
        names.sort_unstable();
        let mut want = spec.facts.to_vec();
        want.sort_unstable();
        assert_eq!(names, want);
        assert_eq!(facts["reason"].chars().count(), REASON_MAX);
        assert_eq!(facts["place"], "https://other.example.net");
        let removal = Held { field: "service".into(), value: String::new() };
        assert_eq!(facts_for("builder", "Keyed", &removal, "tidy")["place"], REMOVED);
    }
}

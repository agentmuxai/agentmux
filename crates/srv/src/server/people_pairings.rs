// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a person on the People page has through their paired computers: the pairings, and the agents they may message.
//! There is one list of those agents, the one the message gate reads (`lan_person_shares`); the page reads it here.
//! `ids` are the ids one entry stands for (`Store::people_ids_of`).

use std::collections::BTreeSet;

use crate::backend::storage::people::PersonRow;
use crate::backend::storage::wan_identity::pairings::{Pairing, Relation};
use crate::server::lan_gate::people::SHARE_AGENT;
use crate::server::{lan_pairing, AppState};

/// The pairings with another person's computers under any of `ids`.
fn pairings_of(state: &AppState, ids: &[String]) -> Vec<Pairing> {
    let Some(wan) = lan_pairing::wan(state) else { return Vec::new() };
    let all = wan.lan_pairings_list().unwrap_or_default();
    all.into_iter().filter(|p| p.relation == Relation::Other && ids.contains(&p.person_id)).collect()
}

/// The names of the agents `ids` may message.
pub(crate) fn shared_agents(state: &AppState, ids: &[String]) -> Vec<String> {
    let Some(wan) = lan_pairing::wan(state) else { return Vec::new() };
    let names: BTreeSet<String> = ids.iter().flat_map(|id| wan.lan_shares_get(id, SHARE_AGENT).unwrap_or_default()).collect();
    names.into_iter().collect()
}

/// A shared name as the page names an agent: its uid where one agent here answers to the name, else the name.
pub(crate) fn agent_ref(state: &AppState, name: &str) -> String {
    match state.mstore.agent_defs_for_target(name).as_deref() {
        Ok([only]) => only.id.clone(),
        _ => name.to_string(),
    }
}

/// Whether the shared `name` is the agent `target` (a uid, a slug or the name itself).
fn is_agent(state: &AppState, name: &str, target: &str) -> bool {
    name.eq_ignore_ascii_case(target)
        || state.mstore.agent_defs_for_target(name).is_ok_and(|defs| defs.iter().any(|d| d.id == target || d.slug.eq_ignore_ascii_case(target)))
}

/// Stop `ids` messaging the agent `target`, here at once, and tell their computers. `false` if they could not message it.
pub(crate) async fn stop_sharing_agent(state: &AppState, ids: &[String], target: &str) -> Result<bool, String> {
    let Some(wan) = lan_pairing::wan(state) else { return Ok(false) };
    let pairings = pairings_of(state, ids);
    let mut stopped = false;
    for id in ids {
        let names = wan.lan_shares_get(id, SHARE_AGENT).map_err(|e| e.to_string())?;
        let kept: Vec<String> = names.iter().filter(|n| !is_agent(state, n, target)).cloned().collect();
        if kept.len() == names.len() {
            continue;
        }
        stopped = true;
        wan.lan_shares_set(id, SHARE_AGENT, &kept, lan_pairing::now()).map_err(|e| e.to_string())?;
        let theirs: Vec<&Pairing> = pairings.iter().filter(|p| p.person_id == *id).collect();
        if theirs.is_empty() {
            continue;
        }
        // Their computers drop what they kept for the agent; the list above already refuses them.
        match lan_pairing::me(state).await {
            Ok(me) => {
                for p in theirs {
                    if let Err(why) = lan_pairing::ops::share(state, &me, &p.install_id, &kept).await {
                        tracing::warn!(reason = %why, "people: a paired computer was not told what is shared now");
                    }
                }
            }
            Err(why) => tracing::warn!(reason = %why, "people: paired computers were not told what is shared now"),
        }
    }
    Ok(stopped)
}

/// End every pairing under `ids` as Unpair does, and withdraw what is shared with them.
pub(crate) async fn end_all(state: &AppState, ids: &[String]) {
    let pairings = pairings_of(state, ids);
    if !pairings.is_empty() {
        match lan_pairing::me(state).await {
            // `unpair` ends the pairing here before it sends its notice, so polled together they all end at once
            // and a computer that is slow to answer holds up none of the others.
            Ok(me) => {
                let mut ends = Vec::new();
                for p in &pairings {
                    ends.push(lan_pairing::ops::unpair(state, &me, &p.install_id));
                }
                futures_util::future::join_all(ends).await;
            }
            Err(why) => {
                tracing::warn!(reason = %why, "people: the pairings end here, without a notice to the other computers");
                for p in &pairings {
                    let _ = lan_pairing::ops::end(state, &p.install_id, "me");
                }
            }
        }
    }
    if let Some(wan) = lan_pairing::wan(state) {
        for id in ids {
            let _ = wan.lan_shares_set(id, SHARE_AGENT, &[], lan_pairing::now());
        }
    }
}

/// Put anyone with a paired computer who is not in People yet into it.
pub(crate) fn list_paired(state: &AppState, now_ms: i64) {
    let Some(wan) = lan_pairing::wan(state) else { return };
    let store = &state.work_store;
    for p in wan.lan_pairings_list().unwrap_or_default() {
        if p.relation != Relation::Other {
            continue;
        }
        let entry = store.people_entry_of(&p.person_id).unwrap_or_else(|_| p.person_id.clone());
        if !matches!(store.people_person_get(&entry), Ok(None)) {
            continue;
        }
        let row = PersonRow { person_id: entry, name: p.person_name.clone(), sources: vec!["lan".to_string()], ..Default::default() };
        if let Err(e) = store.people_person_upsert(&row, now_ms) {
            tracing::warn!(error = %e, "people: a paired person could not be listed");
        }
    }
}

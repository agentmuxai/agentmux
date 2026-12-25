// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agents.details`: what a sandboxed widget granted `agents:details` reads about the user's agents
//! (docs/specs/SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §6.3, §6.4).
//!
//! The facts are the ones `Agents list` gives an agent, and every field is named here: a row is built, never passed on, so a
//! field added to that list later does not reach a widget by itself. Left out on purpose: message text, prompts and what a
//! model wrote about them (the generated titles, a peer's summary lines), the working folder, pane ids, addresses, account ids
//! and emails. An account is a number that only says which agents share one; its name needs `agents:accounts` as well.

use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::AppState;
use crate::backend::lan::discovery::{one_per_instance, LanInstance};
use crate::backend::notify::router::sanitize_summary;
use crate::backend::obj::Block;
use crate::backend::work_facts::live_phrase;

pub(super) const DETAILS: &str = "agents:details";
pub(super) const ACCOUNTS: &str = "agents:accounts";

/// The most agents of other computers one answer lists.
const MAX_REMOTE: usize = 500;

/// How long it stands whether another computer is the person's own, before it is asked again.
const JUDGED_FOR: Duration = Duration::from_secs(10);

/// Whether an install is the person's own, and when that was asked.
type Judged = HashMap<String, (Instant, bool)>;

/// One for all widgets, and locked while it asks: calls made at once share one round of questions.
static JUDGED: LazyLock<tokio::sync::Mutex<Judged>> = LazyLock::new(Default::default);

/// The account an agent's run launched on: what tells it from another, and the name the person gave it.
struct Account {
    key: String,
    label: String,
}

/// Every agent of this computer, the assistants the person connected, and the agents the person's other computers already
/// list here.
pub(super) async fn details(st: &AppState, show_accounts: bool) -> Result<Value, String> {
    let rows = super::http_health::host_agents(st).await;
    let worker = st.clone();
    let mut agents = tokio::task::spawn_blocking(move || agents_here(&worker, &rows, show_accounts)).await.map_err(|e| e.to_string())?;
    agents.extend(super::assistant::discovery_rows().iter().map(assistant_row));
    agents.extend(own_computers(st).await.iter().flat_map(peer_rows).take(MAX_REMOTE));
    Ok(json!({ "agents": agents }))
}

/// The computers on the network that are the person's own. Discovery also sees another person's paired machine and a
/// stranger's; neither is listed, nor is one that doesn't say which install it is.
async fn own_computers(st: &AppState) -> Vec<LanInstance> {
    let peers = one_per_instance(st.lan_discovery.get_all_instances());
    let installs = peers.iter().map(|p| p.install_id.clone()).filter(|id| !id.is_empty()).collect();
    let own = own_installs(&mut *JUDGED.lock().await, installs, Instant::now(), |id| async move {
        super::lan_gate::classify::classify(st, &id).await.state.is_own_fleet()
    })
    .await;
    peers.into_iter().filter(|p| own.contains(&p.install_id)).collect()
}

/// Which of `installs` are the person's own. Those with no answer in `judged` yet are asked side by side: a question can wait
/// seconds for the account's directory. The rest are not asked, so a widget that reads its list over and over doesn't ask each time.
async fn own_installs<F: Future<Output = bool>>(judged: &mut Judged, installs: BTreeSet<String>, now: Instant, is_own: impl Fn(String) -> F) -> BTreeSet<String> {
    judged.retain(|_, (at, _)| now.duration_since(*at) < JUDGED_FOR);
    let unknown: Vec<String> = installs.iter().filter(|id| !judged.contains_key(*id)).cloned().collect();
    let answers = futures_util::future::join_all(unknown.iter().cloned().map(is_own)).await;
    judged.extend(unknown.into_iter().zip(answers).map(|(id, own)| (id, (now, own))));
    installs.into_iter().filter(|id| judged.get(id).is_some_and(|(_, own)| *own)).collect()
}

/// Blocking: reads the store.
fn agents_here(st: &AppState, rows: &[Value], show_accounts: bool) -> Vec<Value> {
    let slugs: HashMap<String, String> = st.mstore.agent_def_list().unwrap_or_default().into_iter().map(|d| (d.id, d.slug)).collect();
    let held = held_tasks(st);
    let select = super::live_facts::Select { account: true, ..Default::default() };
    let ctx = super::live_facts::Ctx::new(st, agentmux_common::time::now_ms_u64(), &select, true);
    let read: Vec<(&Value, Option<Block>, Option<Account>)> = rows
        .iter()
        .map(|row| {
            let block_id = row["runtime"]["block_id"].as_str().or_else(|| row["block_id"].as_str());
            let block = block_id.and_then(|b| st.mstore.get::<Block>(b).ok().flatten());
            let account = block.as_ref().and_then(|b| super::live_facts::account_facts(&ctx, b)).map(|a| Account { key: a.stable_id.unwrap_or_else(|| a.label.clone()), label: a.label });
            (row, block, account)
        })
        .collect();
    // Numbered in a fixed order, so an account keeps its number from one answer to the next while the accounts are the same.
    let accounts: Vec<String> = read.iter().filter_map(|(_, _, a)| a.as_ref().map(|a| a.key.clone())).collect::<BTreeSet<_>>().into_iter().collect();
    read.iter()
        .map(|(row, block, account)| {
            let uid = row["id"].as_str().unwrap_or_default();
            let name = row["name"].as_str().unwrap_or_default();
            let tasks = held.get(uid).or_else(|| held.get(&by_name(name))).cloned().unwrap_or_default();
            let number = account.as_ref().and_then(|a| accounts.iter().position(|k| *k == a.key)).map(|i| i + 1);
            json!({
                "id": slugs.get(uid).map_or(name, String::as_str),
                "name": name,
                "kind": "agent",
                "computer": null,
                "state": state_word(row["runtime"]["state"].as_str()),
                "seat": seat(&row["seat"]),
                "line": block.as_ref().and_then(line),
                "tasks": tasks,
                "spend": spend(&row["spend"]),
                "plan": number.map(|n| plan(n, account.as_ref().filter(|_| show_accounts), &row["availability"]["usage"])),
            })
        })
        .collect()
}

fn by_name(name: &str) -> String {
    format!("name:{}", name.to_lowercase())
}

/// The Kanban tasks each agent holds, as `tasks.list` names them (`#12`, `work#12`), by the holder's uid, else its name.
fn held_tasks(st: &AppState) -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for t in st.work_store.work_claimed_list(agentmux_common::time::now_ms()).unwrap_or_default() {
        let key = if t.item.claimed_by_uid.is_empty() { by_name(&t.item.claimed_by) } else { t.item.claimed_by_uid.clone() };
        out.entry(key).or_default().push(t.card.name());
    }
    out
}

/// The states a widget is told, from the names srv uses for them here and on another computer.
fn state_word(state: Option<&str>) -> &'static str {
    match state {
        Some("working") => "working",
        Some("waiting_on_user" | "waiting") => "waiting",
        Some("idle") => "idle",
        Some("starting") => "starting",
        Some("limited") => "limited",
        Some("signed_out") => "signed_out",
        Some("error") => "error",
        _ => "stopped",
    }
}

/// `null` for an agent with no seat. No leads means it reports to the person.
fn seat(seat: &Value) -> Value {
    let Some(role) = seat["role"].as_str() else { return Value::Null };
    let also = seat["also_leads"].as_array().map(Vec::as_slice).unwrap_or_default();
    let leads: Vec<&str> = std::iter::once(&seat["lead"]).chain(also).filter_map(|l| l["name"].as_str().or_else(|| l["id"].as_str())).collect();
    json!({ "role": role, "qualifier": seat["qualifier"].as_str(), "area": seat["area"].as_str(), "leads": leads })
}

/// The line the agent set for itself, or the title of the task it claimed, never one a model wrote from its conversation.
fn line(block: &Block) -> Option<Value> {
    let said = live_phrase::declared_of(&block.meta)?;
    let text = sanitize_summary(&said.text)?;
    Some(json!({ "text": text, "state": said.state, "at": said.at_ms }))
}

/// What an agent paid by use has cost today. `null` for one whose spend AgentMux doesn't count: unknown, not zero.
fn spend(spend: &Value) -> Value {
    let Some(usd) = spend["spent_usd"].as_f64() else { return Value::Null };
    json!({ "todayUsd": usd, "capUsd": spend["cap_usd"].as_f64(), "stopped": spend["stopped"].as_bool().unwrap_or(false) })
}

fn plan(number: usize, named: Option<&Account>, usage: &Value) -> Value {
    let windows: Vec<Value> = usage
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, w)| {
            let used = w["used_percent"].as_f64()?;
            Some(json!({ "name": name, "usedPercent": used, "resetsAt": w["resets_at_ms"].as_u64(), "observedAt": w["observed_at_ms"].as_u64() }))
        })
        .collect();
    let mut out = json!({ "account": number, "windows": windows });
    if let Some(a) = named {
        out["accountName"] = json!(a.label);
    }
    out
}

/// An assistant the person connected. Its status line is an outside vendor's text, so it isn't passed on.
fn assistant_row(a: &Value) -> Value {
    json!({
        "id": a["agent_id"].as_str(), "name": a["name"].as_str(), "kind": "assistant", "computer": null,
        "state": if a["status"] == "paused" { "paused" } else { "connected" },
        "seat": seat(&a["seat"]), "line": null, "tasks": null, "spend": null, "plan": null,
    })
}

/// The agents another computer lists here: name, state and seat. What they hold, cost and say is not known on this one.
fn peer_rows(peer: &LanInstance) -> Vec<Value> {
    peer.agents
        .iter()
        .map(|name| {
            let key = name.to_lowercase();
            json!({
                "id": format!("{key}@{}", peer.hostname), "name": name, "kind": "agent", "computer": peer.hostname,
                "state": state_word(peer.agent_status.get(&key).map(|s| s.as_str())),
                "seat": seat(&json!(peer.agent_seats.get(&key))),
                "line": null, "tasks": null, "spend": null, "plan": null,
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "tests/widget_agent_details_tests.rs"]
mod tests;

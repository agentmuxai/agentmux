// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Turning an agent off (docs/specs/SPEC_VAULT_AGENTS_USE_SECRETS_WITHOUT_APPROVAL_RECORDED_2026_12_14.md §5.4). The
//! person's switch, one per agent for every entry and one per agent for one entry, stops that agent's next use of the
//! Vault: it is refused, not asked, and told why. It is a row of the Vault's record, written as the person's own action,
//! and it ends only when the person turns the agent back on. Only the host's person-facing calls change it; an agent
//! has no call that does. An "Always" given before it does not count again, and every use that would skip the card asks
//! here first ([`yes_stands`], [`may_skip_card`]).

use serde::Serialize;

use super::history::agent_of;
use super::uses::{UseRequest, DRONE_ACTOR};
use super::{no_card, record_line, Line, PERSON};
use crate::backend::storage::store::Store;

/// How far back the list of agents looks: a week.
pub const WINDOW_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// The record line's action when the person turns an agent off or back on.
pub const TURNED_OFF: &str = "turned an agent off";
pub const TURNED_ON: &str = "turned an agent on";

/// What the agent is told when its use is refused.
pub const REFUSAL: &str = "the person turned you off from using the Vault";

/// One entry an agent is switched off for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OffEntry {
    pub id: String,
    pub label: String,
}

/// An agent in the list: what it has done in the Vault lately, and whether it is switched off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentUse {
    pub agent: String,
    /// Lines the agent wrote in the last week, how many entries they are about, and when the latest was.
    pub lines: i64,
    pub entries: i64,
    pub last_at: i64,
    /// Off for every entry.
    pub off: bool,
    /// Off for these entries only.
    pub off_entries: Vec<OffEntry>,
}

/// The agent id as the switch keeps it, without the kind a record line writes it with.
fn key_of(agent: &str) -> &str {
    agent_of(agent.trim())
}

/// Whether `req` is a use by an agent the person switched off, for every entry or for the one it names. A drone is listed and
/// switched like an agent (its id keeps the `drone:` kind), so its uses are refused too.
pub fn refuses(store: &Store, req: &UseRequest) -> bool {
    !req.agent.is_empty() && store.vault_agent_is_off(key_of(&req.agent), &req.entry_id).unwrap_or(false)
}

/// Whether anything may let `agent` use entry `entry_id` with no question: not while the person has it turned off, never
/// for an entry they keep behind a card (`person-only` or `master`), and not for one that can't be read. A request with
/// no saved entry yet (a new account) names none.
pub fn may_skip_card(store: &Store, agent: &str, entry_id: &str) -> bool {
    !store.vault_agent_is_off(key_of(agent), entry_id).unwrap_or(true)
        && (entry_id.is_empty() || matches!(store.vault_get(entry_id), Ok(Some(row)) if !no_card::holds_back_row(&row)))
}

/// Whether the "Always" kept under `key` on entry `entry_id` still lets `agent` use it: [`may_skip_card`], and given
/// after the agent was last turned off.
pub fn yes_stands(store: &Store, agent: &str, entry_id: &str, key: &str) -> bool {
    may_skip_card(store, agent, entry_id) && store.vault_grant_given_since_off(entry_id, key, key_of(agent)).unwrap_or(false)
}

/// Removes the "Always" grants kept under any of `names` (an agent's name and uid, or `drone:<id>`), for `entry_id`
/// (empty: every entry), so the person's list shows none that no longer counts. [`yes_stands`] does not depend on it.
pub fn forget_yeses(store: &Store, names: &[String], entry_id: &str) -> Result<(), String> {
    let mut prefixes = Vec::new();
    for name in names.iter().map(|n| key_of(n)).filter(|n| !n.is_empty()) {
        prefixes.extend([format!("agent:{name}|"), format!("signin:{name}|"), format!("command:{name}:"), format!("rotate:{name}:")]);
        if name.starts_with(DRONE_ACTOR) {
            prefixes.push(format!("{name}:"));
        }
    }
    for (entry, key, _) in store.vault_grant_rows().map_err(|e| e.to_string())? {
        if (entry_id.is_empty() || entry == entry_id) && prefixes.iter().any(|p| key.starts_with(p.as_str())) {
            store.vault_grant_revoke(&entry, &key).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Turns `agent` off for `entry_id` (empty: for every entry), as the person's action.
pub fn turn_off(store: &Store, agent: &str, entry_id: &str, now: i64) -> Result<(), String> {
    let (agent, label) = (key_of(agent), entry_label(store, entry_id)?);
    if agent.is_empty() {
        return Err("say which agent".into());
    }
    if store.vault_agent_off_set(agent, entry_id, now).map_err(|e| e.to_string())? {
        record(store, TURNED_OFF, agent, entry_id, &label);
    }
    forget_yeses(store, &[agent.to_string()], entry_id)
}

/// Turns `agent` back on for `entry_id` (empty: the switch for every entry), as the person's action.
pub fn turn_on(store: &Store, agent: &str, entry_id: &str) -> Result<(), String> {
    let (agent, label) = (key_of(agent), entry_label(store, entry_id)?);
    if store.vault_agent_off_clear(agent, entry_id).map_err(|e| e.to_string())? {
        record(store, TURNED_ON, agent, entry_id, &label);
    }
    Ok(())
}

fn entry_label(store: &Store, entry_id: &str) -> Result<String, String> {
    if entry_id.is_empty() {
        return Ok(String::new());
    }
    store.vault_get_any(entry_id).map_err(|e| e.to_string())?.map(|r| r.label).ok_or_else(|| "no such entry".to_string())
}

fn record(store: &Store, action: &str, agent: &str, entry_id: &str, label: &str) {
    let target = if entry_id.is_empty() { format!("{agent}: every entry") } else { format!("{agent}: {label}") };
    record_line(store, Line { entry_id, label, actor: PERSON, action, target: &target, outcome: "done", reason: "" });
}

/// The agents that wrote lines in the Vault's record in the last week, newest first, and the agents switched off whether
/// or not they did.
pub fn list(store: &Store, now: i64) -> Vec<AgentUse> {
    let mut out: Vec<AgentUse> = store
        .vault_agent_lines(now - WINDOW_MS)
        .unwrap_or_default()
        .into_iter()
        .map(|l| AgentUse { agent: agent_of(&l.actor).to_string(), lines: l.lines, entries: l.entries, last_at: l.last_at, off: false, off_entries: Vec::new() })
        .collect();
    for (agent, entry_id, _) in store.vault_agent_off_rows().unwrap_or_default() {
        let at = match out.iter().position(|a| a.agent == agent) {
            Some(i) => i,
            None => {
                out.push(AgentUse { agent: agent.clone(), lines: 0, entries: 0, last_at: 0, off: false, off_entries: Vec::new() });
                out.len() - 1
            }
        };
        if entry_id.is_empty() {
            out[at].off = true;
        } else {
            let label = store.vault_get_any(&entry_id).ok().flatten().map(|r| r.label).unwrap_or_default();
            out[at].off_entries.push(OffEntry { id: entry_id, label });
        }
    }
    out
}

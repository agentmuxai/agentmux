// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Several Vaults on one computer: the person keeps some entries to one set of agents
//! and others to another, or to none
//! (docs/specs/SPEC_VAULT_SHARED_ACROSS_MACHINES_LAN_AND_CLOUD_2026_11_01.md §5).
//!
//! Every entry belongs to exactly one Vault. Entry ids stay global, so every route that
//! names an entry by id works as before; a Vault only narrows which agents may ask for
//! an entry, and an agent that may not is told the entry doesn't exist.

use serde::{Deserialize, Serialize};

use crate::backend::storage::store::Store;
use crate::backend::storage::vault::{VaultInfoRow, PERSONAL_VAULT};

use super::sharing_history::{self, ForkLine, HeldLine, HistoryLine, LetBackLine, RestoredLine, SyncLine};
use super::sharing_question::{self, AnsweredLine, QuestionLine};
use super::sharing_review::{self, OnlyHereLine};
use super::{record, PERSON};

const MAX_NAME: usize = 60;
const MAX_VAULTS: usize = 50;

/// Which agents may use a Vault's entries.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(tag = "mode", content = "agents", rename_all = "lowercase")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub enum VaultAgents {
    /// Every agent on this machine (Personal's setting, today's behaviour).
    #[default]
    All,
    /// None: the person uses the entries themselves (reveal, copy, a browser fill they approve).
    None,
    /// Only these agents, by id.
    Named(Vec<String>),
}

/// A Vault as the pane shows it.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct VaultInfo {
    pub id: String,
    pub name: String,
    pub agents: VaultAgents,
    pub entries: u32,
    // What the pane lists it as: the name, and which machine it is when another Vault of that name came from another machine.
    pub label: String,
    // Whether it is shared with the person's other machines, and where it came from; none for a Vault that stays on this machine.
    pub sharing: Option<VaultSharing>,
}

/// How a Vault is shared with the person's other machines on the network.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct VaultSharing {
    // The tier (the Vault spec's section 7): `lan`.
    pub tier: String,
    // Whether the Vault is also in AgentMux Cloud: stopping on the network then deletes nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cloud: Option<bool>,
    // `origin` for a Vault made here, `replica` for one that arrived from another machine.
    pub role: String,
    // The machine a replica came from, as the person knows it; empty for an origin.
    pub from: String,
    // This machine's writes to the Vault wait for records of its own that another machine still holds.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub held: Option<HeldLine>,
    // This machine looked restored from a backup, and a round took back the records of its own it had lost.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub restored: Option<RestoredLine>,
    // Machines whose records this machine refused: each was for a place its log already held another record for.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub forks: Option<Vec<ForkLine>>,
    // The computers disagree about which of them are in the Vault: what a person here is asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub question: Option<QuestionLine>,
    // A question was answered here: who has not answered yet, and who answered otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub answered: Option<AnsweredLine>,
    // Machines this machine removed that are in the Vault again, let in by another without this removal.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub let_back: Option<Vec<LetBackLine>>,
    // The machines that joined it and were removed from it, for the history of its machines.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub history: Option<Vec<HistoryLine>>,
    // The machines that asked to join it and wait for a person here to allow them.
    pub joins: Vec<JoinAsk>,
    // The machines that are in the Vault now (this one too), for the list the person removes one from.
    pub machines: Vec<MachineLine>,
    // This machine was in the Vault and has been removed from it: it keeps what it had and receives nothing after.
    pub removed: bool,
    // This machine was removed and has asked to join again: it waits for a person on a machine that is in the Vault to allow it.
    pub rejoining: bool,
    // How this machine stands with the others, from the last rounds; absent when there has been none lately.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub sync: Option<SyncLine>,
    // Entries only this machine still has after it was away longer than removals are kept for: its person keeps or deletes
    // each, and nothing is sent until all are answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub only_here: Option<Vec<OnlyHereLine>>,
}



/// A machine that asked to join a shared Vault and waits for a person on a machine that holds it.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct JoinAsk {
    // Its install id.
    pub machine: String,
    // What it calls itself (its own word, cleaned of control characters).
    pub name: String,
    // It was let in by a change that lost its place, so the person can also say no for good.
    pub left_out: bool,
}



/// A machine that is in a shared Vault.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct MachineLine {
    // Its install id.
    pub id: String,
    // What it calls itself.
    pub name: String,
    // It is this machine, which is stopped with Stop syncing and never removed.
    pub here: bool,
}

/// The joins waiting for a person, by the collection they ask to join.
fn join_asks(store: &Store) -> Vec<(String, JoinAsk)> {
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    let now = agentmux_common::time::now_ms();
    let waiting = crate::backend::user_sync::chain_store::load_pending(&conn).unwrap_or_default();
    let mut asks: Vec<(String, JoinAsk)> = waiting
        .into_iter()
        .filter(|p| now - p.asked_at < crate::backend::user_sync::ops::PENDING_TTL_MS)
        .map(|p| (p.collection, JoinAsk { machine: p.subject.id, name: super::sharing::clean_label(&p.subject.sealed_label), left_out: false }))
        .collect();
    // A machine let in by a change that lost its place asks the person again, until it is let in or removed.
    for (collection, chain) in crate::backend::user_sync::chain_store::load_all(&conn).unwrap_or_default() {
        for (machine, by_a_member) in chain.left_out(&collection) {
            if !by_a_member {
                continue;
            }
            match asks.iter_mut().find(|(c, a)| *c == collection && a.machine == machine.id) {
                Some((_, ask)) => ask.left_out = true,
                None => {
                    let name = super::sharing::clean_label(&machine.sealed_label);
                    asks.push((collection.clone(), JoinAsk { machine: machine.id, name, left_out: true }));
                }
            }
        }
    }
    asks
}

pub fn agents_of(row: &VaultInfoRow) -> VaultAgents {
    match row.agents.as_str() {
        "none" => VaultAgents::None,
        "named" => VaultAgents::Named(serde_json::from_str(&row.agent_ids).unwrap_or_default()),
        _ => VaultAgents::All,
    }
}

fn columns(agents: &VaultAgents) -> (&'static str, String) {
    match agents {
        VaultAgents::All => ("all", "[]".into()),
        VaultAgents::None => ("none", "[]".into()),
        VaultAgents::Named(ids) => ("named", serde_json::to_string(ids).unwrap_or_else(|_| "[]".into())),
    }
}

fn same(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// Whether `agent` may use the entries of the Vault `row`. An agent that isn't proven
/// (`None`) is let into a Vault open to all agents only.
pub fn may_use(row: &VaultInfoRow, agent: Option<&str>) -> bool {
    match agents_of(row) {
        VaultAgents::All => true,
        VaultAgents::None => false,
        VaultAgents::Named(ids) => agent.is_some_and(|a| ids.iter().any(|id| same(id, a))),
    }
}

/// Whether `agent` may use an entry in the Vault `vault_id`, `row` being that Vault when it is here. A Vault that is gone
/// is closed to every agent (an entry can arrive from another machine under one deleted here); Personal's id is open
/// when it has no row.
pub(super) fn open_to(row: Option<&VaultInfoRow>, vault_id: &str, agent: Option<&str>) -> bool {
    row.map_or(vault_id == PERSONAL_VAULT, |v| may_use(v, agent))
}

/// Whether `agent` may use the entry `entry_id`.
pub fn entry_usable(store: &Store, entry_id: &str, agent: Option<&str>) -> Result<bool, String> {
    let Some(row) = store.vault_get(entry_id).map_err(|e| e.to_string())? else { return Ok(false) };
    entry_row_usable(store, &row.vault_id, agent)
}

/// [`entry_usable`] for a Vault id.
pub fn entry_row_usable(store: &Store, vault_id: &str, agent: Option<&str>) -> Result<bool, String> {
    Ok(open_to(store.vault_info(vault_id).map_err(|e| e.to_string())?.as_ref(), vault_id, agent))
}

/// The Vault a new entry made by `agent` goes to when it names none: the first Vault, in
/// the person's order, the agent may use.
pub fn default_for(store: &Store, agent: Option<&str>) -> Result<String, String> {
    store
        .vaults()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|v| may_use(v, agent))
        .map(|v| v.id)
        .ok_or_else(|| "no Vault is open to this agent: the person decides which agents each Vault is for, in the Vault pane".to_string())
}

/// A Vault by name or id. `agent` limits it to the Vaults that agent may use; an agent
/// told "no such Vault" can't tell a Vault it may not use from one that isn't there.
pub fn resolve(store: &Store, which: &str, agent: Option<Option<&str>>) -> Result<VaultInfoRow, String> {
    let which = which.trim();
    let vaults = store.vaults().map_err(|e| e.to_string())?;
    let found = vaults
        .iter()
        .find(|v| v.id == which)
        .or_else(|| vaults.iter().find(|v| same(&v.name, which)))
        .filter(|v| agent.is_none_or(|a| may_use(v, a)))
        .cloned();
    found.ok_or_else(|| {
        let names: Vec<&str> = vaults.iter().filter(|v| agent.is_none_or(|a| may_use(v, a))).map(|v| v.name.as_str()).collect();
        format!("no Vault {which:?}; the Vaults are {}", if names.is_empty() { "none".to_string() } else { names.join(", ") })
    })
}

/// Every Vault, with how many entries it holds.
pub fn list(store: &Store) -> Result<Vec<VaultInfo>, String> {
    list_for(store, None)
}

/// [`list`], knowing which machine this is (its install id), so the machines of a shared Vault say which one is here and whether this
/// one was removed.
pub fn list_for(store: &Store, me: Option<&str>) -> Result<Vec<VaultInfo>, String> {
    let entries = store.vault_list().map_err(|e| e.to_string())?;
    let shared = super::sharing::list_if_any(store)?;
    let asks = if shared.is_empty() { Vec::new() } else { join_asks(store) };
    // A Vault whose collection is served to no machine is not shown as shared with the person's other machines.
    let unserved = if shared.is_empty() { Default::default() } else { unserved(store)? };
    let rows = store.vaults().map_err(|e| e.to_string())?;
    // A Vault whose name another machine's Vault of the same name came with ("Work (from maple-laptop)") says which it is.
    let came_from_elsewhere = |name: &str| rows.iter().any(|o| o.name.starts_with(&format!("{name} (from ")) && shared.iter().any(|s| s.vault_id == o.id && s.role == super::sharing::Role::Replica));
    Ok(rows
        .iter()
        .map(|v| {
            let sharing = shared.iter().find(|s| s.vault_id == v.id && !unserved.contains(&s.collection)).map(|s| {
                let mut line = sharing_line(store, s, me);
                line.joins = asks.iter().filter(|(c, _)| *c == s.collection).map(|(_, a)| a.clone()).collect();
                line
            });
            let label = if sharing.as_ref().is_none_or(|s| s.role == "origin") && came_from_elsewhere(&v.name) { format!("{} (this machine)", v.name) } else { v.name.clone() };
            VaultInfo { entries: entries.iter().filter(|e| e.vault_id == v.id).count() as u32, agents: agents_of(v), id: v.id.clone(), name: v.name.clone(), label, sharing }
        })
        .collect())
}

fn unserved(store: &Store) -> Result<std::collections::BTreeSet<String>, String> {
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    crate::backend::user_sync::log::init(&conn).and_then(|()| crate::backend::user_sync::served::unserved(&conn)).map_err(|e| e.to_string())
}

fn sharing_line(store: &Store, s: &super::sharing::Sharing, me: Option<&str>) -> VaultSharing {
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    let listed = super::sharing_remove::machines(&conn, &s.collection);
    let cloud = crate::backend::user_sync::served::is_cloud(&conn, &s.collection).ok().filter(|cloud| *cloud);
    let names: Vec<(String, String)> = listed.iter().map(|m| (m.id.clone(), m.name.clone())).collect();
    let machines = listed.into_iter().map(|m| MachineLine { here: me == Some(m.id.as_str()), id: m.id, name: m.name }).collect();
    let removed = me.is_some_and(|me| super::sharing_remove::was_removed(&conn, &s.collection, me));
    let history = Some(sharing_history::lines(&conn, &s.collection, me)).filter(|lines| !lines.is_empty());
    let held = me.and_then(|me| sharing_history::held_line(&conn, &s.collection, me, &names));
    let restored = sharing_history::restored_line(&s.collection, agentmux_common::time::now_ms(), &names);
    let forks = Some(sharing_history::fork_lines(&conn, &s.collection, &names)).filter(|lines| !lines.is_empty());
    let sync = sharing_history::sync_line(&conn, &s.collection, removed, agentmux_common::time::now_ms());
    let sync = match me {
        Some(me) if !removed => sharing_history::not_yet(&conn, &s.collection, me, sync, agentmux_common::time::now_ms()),
        _ => sync,
    };
    let let_back = me.map(|me| sharing_history::let_back_lines(&conn, &s.collection, me)).filter(|lines| !lines.is_empty());
    let only_here = Some(sharing_review::lines(&conn, &s.collection)).filter(|lines| !lines.is_empty());
    let question = me.filter(|_| !removed).and_then(|me| sharing_question::question(&conn, &s.collection, me));
    let answered = me.filter(|_| question.is_none()).and_then(|me| sharing_question::answered(&conn, &s.collection, me));
    let rejoining = removed && super::sharing_rejoin::is_asking(&conn, &s.collection);
    VaultSharing { tier: "lan".into(), cloud, role: s.role.text().into(), from: s.from_label.clone(), held, restored, forks, question, answered, let_back, history, joins: Vec::new(), machines, removed, rejoining, sync, only_here }
}

fn clean_name(store: &Store, name: &str, besides: Option<&str>) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("a Vault needs a name".into());
    }
    if name.chars().count() > MAX_NAME {
        return Err(format!("a Vault's name is at most {MAX_NAME} characters"));
    }
    if store.vaults().map_err(|e| e.to_string())?.iter().any(|v| Some(v.id.as_str()) != besides && same(&v.name, name)) {
        return Err(format!("there is already a Vault named {name:?}"));
    }
    Ok(name.to_string())
}

fn clean_agents(agents: VaultAgents) -> Result<VaultAgents, String> {
    let VaultAgents::Named(ids) = agents else { return Ok(agents) };
    let mut out: Vec<String> = Vec::new();
    for id in ids.iter().map(|i| i.trim()).filter(|i| !i.is_empty()) {
        if id.chars().count() > 64 {
            return Err("an agent id is at most 64 characters".into());
        }
        if !out.iter().any(|o| same(o, id)) {
            out.push(id.to_string());
        }
    }
    Ok(VaultAgents::Named(out))
}

/// Adds a Vault with a name and who may use it.
pub fn create(store: &Store, name: &str, agents: VaultAgents) -> Result<VaultInfo, String> {
    if store.vaults().map_err(|e| e.to_string())?.len() >= MAX_VAULTS {
        return Err(format!("at most {MAX_VAULTS} Vaults"));
    }
    let name = clean_name(store, name, None)?;
    let agents = clean_agents(agents)?;
    let (mode, ids) = columns(&agents);
    let id = format!("vault-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    let row = VaultInfoRow { id: id.clone(), name: name.clone(), agents: mode.into(), agent_ids: ids, position: 0, created_at: agentmux_common::time::now_ms() };
    store.vault_add(&row).map_err(|e| e.to_string())?;
    record(store, "", &name, PERSON, "created a Vault", &name, "done");
    Ok(VaultInfo { id, label: name.clone(), name, agents, entries: 0, sharing: None })
}

/// Renames a Vault and sets who may use it; with no `agents`, that stays as stored.
pub fn update(store: &Store, id: &str, name: &str, agents: impl Into<Option<VaultAgents>>) -> Result<(), String> {
    store.vault_info(id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no Vault {id}"))?;
    let name = clean_name(store, name, Some(id))?;
    match agents.into() {
        Some(agents) => {
            let (mode, ids) = columns(&clean_agents(agents)?);
            store.vault_set(id, &name, mode, &ids)
        }
        None => store.vault_rename(id, &name),
    }
    .map_err(|e| e.to_string())?;
    record(store, "", &name, PERSON, "changed a Vault", &name, "done");
    Ok(())
}

/// Removes an empty Vault. Personal stays.
pub fn remove(store: &Store, id: &str) -> Result<(), String> {
    if id == PERSONAL_VAULT {
        return Err("Personal is the Vault every entry started in, and stays".into());
    }
    let info = store.vault_info(id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no Vault {id}"))?;
    if !store.vault_remove(id).map_err(|e| e.to_string())? {
        return Err(format!("{} still holds entries: move them to another Vault, or delete them, first", info.name));
    }
    record(store, "", &info.name, PERSON, "deleted a Vault", &info.name, "done");
    Ok(())
}

/// The person's delete of a Vault: [`remove`], refused while the Vault is shared with other machines, which would go on
/// writing entries into it. One whose collection is served to no machine is deleted with what was kept of that.
pub fn remove_by_person(store: &Store, id: &str) -> Result<(), String> {
    let Some(shared) = super::sharing::list_if_any(store)?.into_iter().find(|s| s.vault_id == id) else { return remove(store, id) };
    if !unserved(store)?.contains(&shared.collection) {
        return Err("this Vault is shared with your other computers: stop syncing it on this computer first".into());
    }
    remove(store, id)?;
    super::sharing_stop::drop_unserved(store, id, &shared.collection, agentmux_common::time::now_ms()).map_err(|e| e.to_string())
}

/// Puts an entry in another Vault, keeping its id, versions and grants. Only the person
/// does this: a move can open a value to more agents.
pub fn move_entry(store: &Store, entry_id: &str, vault_id: &str) -> Result<(), String> {
    let row = store.vault_get(entry_id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no entry {entry_id}"))?;
    let to = store.vault_info(vault_id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no Vault {vault_id}"))?;
    if row.vault_id == to.id {
        return Ok(());
    }
    let from = store.vault_info(&row.vault_id).map_err(|e| e.to_string())?.map(|v| v.name).unwrap_or_else(|| row.vault_id.clone());
    store.vault_move_entry(entry_id, &to.id).map_err(|e| e.to_string())?;
    super::sync_capture::moved_to(store, entry_id, &to.id, true)?;
    record(store, entry_id, &row.label, PERSON, "moved to another Vault", &format!("{from} -> {}", to.name), "done");
    Ok(())
}

/// Each browser profile's sign-in Vault (`personal` or `profile:<id>`) other than Personal.
pub fn signin_vaults(store: &Store) -> Result<std::collections::BTreeMap<String, String>, String> {
    Ok(store.signin_vaults().map_err(|e| e.to_string())?.into_iter().collect())
}

/// Sets the Vault browser profile `profile` saves its sign-ins to and offers them from. The
/// sign-ins it already has stay in the Vault they are in: move them, or they are not offered.
pub fn set_signin_vault(store: &Store, profile: &str, vault_id: &str) -> Result<(), String> {
    if !super::signins::is_profile(profile) {
        return Err(format!("{profile:?} is not a browser profile (personal, or profile:<id>)"));
    }
    let to = store.vault_info(vault_id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no Vault {vault_id}"))?;
    store.signin_vault_set(profile, &to.id).map_err(|e| e.to_string())?;
    record(store, "", &to.name, PERSON, "chose a profile's sign-in Vault", profile, "done");
    Ok(())
}

#[cfg(test)]
mod tests;

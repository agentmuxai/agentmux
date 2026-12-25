// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! What the Vault pane says of a shared Vault's machines (docs/specs/SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md section 4, slice c2b): which
//! machines joined and were removed, whether this machine is in sync with the others, and whether it is waiting for records of its own that
//! another machine still holds. Nothing here is a value.

use std::collections::BTreeMap;

use rusqlite::Connection;
use serde::Serialize;

use super::sharing::{self, clean_label};
use super::sync_capture;
use crate::backend::user_sync::members::{Chain, Change, Kind};
use crate::backend::user_sync::status::{self, Block, Line};
use crate::backend::user_sync::{chain_store, log, reseal};

/// A machine that joined or was removed, or whose change was refused for its date, as the history of the Vault's machines reads.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HistoryLine {
    // `joined`, `removed`, or `clock` or `clockHere` for a change of another machine or this one refused for being dated ahead.
    pub kind: String,
    // What the machine calls itself; empty for `clockHere`.
    pub machine: String,
    // For a removal, the machine that signed it; empty for a join.
    pub by: String,
    // When this machine saw the join or the refused change, in milliseconds; 0 for a removal, which the membership chain does not date.
    #[ts(type = "number")]
    pub at: i64,
}

/// How this machine stands with the others in a shared Vault.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SyncLine {
    // `in_sync`, `behind`, `unreachable`, `waiting` (not all that came could be applied), `clock` or `refused` (not all was
    // taken, `clock` for a date ahead), `review` (entries only here wait to be kept or deleted), `peer_review` (another
    // machine holds entries back until something is settled there), `unshared` (changes made here wait for a machine to be
    // removed), `unsent` (changes made
    // here that another machine does not hold yet), `new_key` (they wait for a new key: the machine to be removed is no longer listed), or `no_agent` or `no_key`
    // when this machine cannot share at all. `unreadable` (entries here cannot be opened and are not shared), `stalled`
    // (this machine's passes keep failing) and `key_wait` (a change made here waits for this machine to have the new key).
    pub state: String,
    // For `behind`, how many changes the others hold that this machine has not taken yet; for `waiting`, how many could not be applied; for `unsent`, how many made here are not with another machine; for `review`, `unshared`, `new_key` and `unreadable`, how many entries wait.
    pub behind: u32,
    // When the round it comes from ended, in milliseconds.
    #[ts(type = "number")]
    pub at: i64,
    // For `peer_review`, the name of the machine that holds entries back; for `unshared` and `new_key`, of the machine to be removed.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub machine: Option<String>,
    // For `unshared`, a machine to be removed that nobody can sign the removal of again: the person removes it or keeps it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub stuck_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub stuck_name: Option<String>,
    // That machine is no member any more: the person can only remove it, there is nothing to keep.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub stuck_gone: bool,
}

/// This machine's writes to the Vault are held until records of its own that another machine still holds are back.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HeldLine {
    // How many of this machine's own records it is still missing.
    pub missing: u32,
    // The machine that shows it holds them, by name; empty when it is not known.
    pub by: String,
}

/// This machine looked restored from a backup, and a round took back the records of its own that it had lost.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RestoredLine {
    // How many of its own records it took back.
    pub count: u32,
    // The machine they came from, by name; empty when it is not known.
    pub by: String,
}

/// Records a machine sent that this machine refused: each was for a place its log already held another record for.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ForkLine {
    // The machine that sent them, by name; its id's first characters when it is not listed.
    pub machine: String,
    // How many records of it were refused.
    pub count: u32,
}

/// A machine this machine removed that is in the Vault again: another had removed it too and let it in without this removal.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct LetBackLine {
    // The install id of the machine that is back, which the person can remove again.
    pub id: String,
    // What it calls itself.
    pub machine: String,
    // The machine that let it in, by name.
    pub by: String,
}

/// The machines this machine (`me`) removed from the Vault `collection` that are listed again ([`Verdict::passed`]), for
/// as long as they are.
///
/// [`Verdict::passed`]: crate::backend::user_sync::resolve::Verdict::passed
pub fn let_back_lines(conn: &Connection, collection: &str, me: &str) -> Vec<LetBackLine> {
    let Ok(Some(chain)) = chain_store::load(conn, collection) else { return Vec::new() };
    let name = |id: &str| name_in(&chain, id);
    chain.verdict(collection, me).passed.iter().map(|(id, by)| LetBackLine { id: id.clone(), machine: name(id), by: name(by) }).collect()
}

/// What `chain` calls the machine `id`; its id's first characters when it says nothing of it.
fn name_in(chain: &Chain, id: &str) -> String {
    chain.subject_of(id).map(|m| clean_label(&m.sealed_label)).unwrap_or_else(|| id.chars().take(8).collect())
}

/// Notes each of [`let_back_lines`] for the history, which keeps it after the line is gone.
pub fn note_let_back(conn: &Connection, chain: &Chain, collection: &str, me: &str, now_ms: i64) -> rusqlite::Result<()> {
    for (machine, by) in chain.verdict(collection, me).passed {
        sharing::note_let_back(conn, collection, &machine, &by, now_ms)?;
    }
    Ok(())
}

/// The machines that sent records that were refused, named from `names` (the machines the Vault lists, by id).
pub fn fork_lines(conn: &Connection, collection: &str, names: &[(String, String)]) -> Vec<ForkLine> {
    name_forks(log::fork_counts(conn, collection).unwrap_or_default(), names)
}

pub(crate) fn name_forks(counts: Vec<(String, u32)>, names: &[(String, String)]) -> Vec<ForkLine> {
    counts
        .into_iter()
        .map(|(id, count)| ForkLine { machine: names.iter().find(|(n, _)| *n == id).map(|(_, name)| name.clone()).unwrap_or_else(|| id.chars().take(8).collect()), count })
        .collect()
}

/// The machines that joined the shared Vault `collection` after this machine first saw it (oldest first), then the ones removed from it, in the
/// order of the membership chain. A removal is named by who signed it and not dated: the chain carries no time.
pub fn lines(conn: &Connection, collection: &str, me: Option<&str>) -> Vec<HistoryLine> {
    let mut out: Vec<HistoryLine> = sharing::joined_lines(conn, collection)
        .unwrap_or_default()
        .into_iter()
        .map(|j| HistoryLine { kind: "joined".into(), machine: clean_label(&j.label), by: String::new(), at: j.seen_ms })
        .collect();
    let Ok(Some(chain)) = chain_store::load(conn, collection) else { return out };
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    // An answer names again a computer a removal already put out.
    let mut gone: std::collections::BTreeSet<String> = Default::default();
    for entry in &chain.entries {
        match &entry.change {
            Change::Found { member, .. } | Change::Add { member } if member.kind == Kind::Machine => {
                gone.remove(&member.id);
                names.insert(member.id.clone(), clean_label(&member.sealed_label));
            }
            other => {
                let name = |id: &str| names.get(id).cloned().unwrap_or_else(|| id.chars().take(8).collect());
                for id in other.puts_out() {
                    if !gone.insert(id.to_string()) {
                        continue;
                    }
                    out.push(HistoryLine { kind: "removed".into(), machine: name(id), by: name(&entry.signer), at: 0 });
                }
            }
        }
    }
    // A machine let in by one that is out now is not offered again (`vaults::list_for` offers the others), only said.
    for (machine, by_a_member) in chain.left_out(collection) {
        if !by_a_member {
            out.push(HistoryLine { kind: "leftOut".into(), machine: clean_label(&machine.sealed_label), by: String::new(), at: 0 });
        }
    }
    for (machine, at) in sharing::clock_lines(conn, collection).unwrap_or_default() {
        let here = me == Some(machine.as_str());
        let name = names.get(&machine).cloned().unwrap_or_else(|| machine.chars().take(8).collect());
        let (kind, name) = if here { ("clockHere", String::new()) } else { ("clock", name) };
        out.push(HistoryLine { kind: kind.into(), machine: name, by: String::new(), at });
    }
    for (machine, at) in sharing::kept_lines(conn, collection).unwrap_or_default() {
        let name = names.get(&machine).cloned().unwrap_or_else(|| machine.chars().take(8).collect());
        out.push(HistoryLine { kind: "kept".into(), machine: name, by: String::new(), at });
    }
    for (machine, by, at) in sharing::let_back_noted(conn, collection).unwrap_or_default() {
        out.push(HistoryLine { kind: "letBack".into(), machine: name_in(&chain, &machine), by: name_in(&chain, &by), at });
    }
    out
}

/// What the last rounds said of the Vault `collection`, if there has been one lately.
pub fn sync_line(conn: &Connection, collection: &str, removed: bool, now_ms: i64) -> Option<SyncLine> {
    // A machine that was removed and asked to join again is told when the answer could not be taken.
    if removed && super::sharing_rejoin::was_short(conn, collection) {
        return Some(SyncLine { state: "rejoin_short".into(), behind: 0, at: now_ms, machine: None, stuck_id: None, stuck_name: None, stuck_gone: false });
    }
    // Entries only this machine has wait for an answer, and until then nothing is sent (`away`): that is what to say. Counted
    // as the card lists them, so the line never asks for an answer the card has nothing for.
    let review = super::sharing_review::lines(conn, collection).len();
    if review > 0 {
        return Some(SyncLine { state: "review".into(), behind: u32::try_from(review).unwrap_or(u32::MAX), at: now_ms, machine: None, stuck_id: None, stuck_name: None, stuck_gone: false });
    }
    if let Some(block) = status::blocked() {
        let state = match block {
            Block::NoAgent => "no_agent",
            Block::NoKey => "no_key",
        };
        return Some(SyncLine { state: state.into(), behind: 0, at: now_ms, machine: None, stuck_id: None, stuck_name: None, stuck_gone: false });
    }
    // What waits on a removal that did not go through is said before what the rounds said: the person decides it.
    let held = reseal::held_back(conn, collection);
    let stuck = reseal::to_decide(conn, collection).into_iter().next();
    if held.is_some() || stuck.is_some() {
        let listed = super::sharing_remove::machines(conn, collection);
        // A machine that is no member can't be taken out again once the list is full: nothing here to press. One that is a
        // member can still be removed or kept, and is said first.
        if reseal::no_room(conn, collection) && !stuck.as_ref().is_some_and(|id| listed.iter().any(|m| m.id == *id)) {
            let ids = held.as_ref().map(|(_, ids)| ids.clone()).unwrap_or_default();
            let chain = chain_store::load(conn, collection).ok().flatten();
            let mut names: Vec<String> = ids.iter().chain(&stuck).filter(|id| !listed.iter().any(|m| m.id == **id)).filter_map(|id| chain.as_ref()?.subject_of(id)).map(|m| clean_label(&m.sealed_label)).collect();
            names.dedup();
            let behind = u32::try_from(held.map_or(0, |(records, _)| records)).unwrap_or(u32::MAX);
            let machine = (!names.is_empty()).then(|| names.join(", "));
            return Some(SyncLine { state: "full".into(), behind, at: now_ms, machine, stuck_id: None, stuck_name: None, stuck_gone: false });
        }
        let (records, ids) = held.unwrap_or_default();
        let names: Vec<String> = listed.iter().filter(|m| ids.contains(&m.id)).map(|m| m.name.clone()).collect();
        // Only machines that are no member are waited for: none can be removed again, so the wait is for a new key.
        if names.is_empty() && stuck.is_none() {
            let chain = chain_store::load(conn, collection).ok().flatten();
            let gone: Vec<String> = ids.iter().filter_map(|id| chain.as_ref()?.subject_of(id)).map(|m| clean_label(&m.sealed_label)).collect();
            let behind = u32::try_from(records).unwrap_or(u32::MAX);
            let machine = (!gone.is_empty()).then(|| gone.join(", "));
            return Some(SyncLine { state: "new_key".into(), behind, at: now_ms, machine, stuck_id: None, stuck_name: None, stuck_gone: false });
        }
        let machine = (!names.is_empty()).then(|| names.join(", "));
        let chain = chain_store::load(conn, collection).ok().flatten();
        let stuck_gone = stuck.as_ref().is_some_and(|id| !listed.iter().any(|m| m.id == *id));
        let stuck_name = stuck.as_ref().and_then(|id| chain.as_ref()?.subject_of(id)).map(|m| clean_label(&m.sealed_label));
        let behind = u32::try_from(records).unwrap_or(u32::MAX);
        return Some(SyncLine { state: "unshared".into(), behind, at: now_ms, machine, stuck_id: stuck, stuck_name, stuck_gone });
    }
    if let Some(line) = unfinished_here(conn, collection, now_ms) {
        return Some(line);
    }
    let listed = super::sharing_remove::machines(conn, collection);
    Some(match status::line_among(collection, now_ms, |peer| listed.iter().any(|m| m.id == peer))? {
        // Nothing is left to come, but not all that came is in the Vault: `behind` counts what waits.
        Line::InSync { at_ms } => match sync_capture::not_applied(conn, collection) {
            0 => SyncLine { state: "in_sync".into(), behind: 0, at: at_ms, machine: None, stuck_id: None, stuck_name: None, stuck_gone: false },
            waiting => SyncLine { state: "waiting".into(), behind: waiting, at: at_ms, machine: None, stuck_id: None, stuck_name: None, stuck_gone: false },
        },
        Line::Refused { clock, at_ms } => SyncLine { state: if clock { "clock" } else { "refused" }.into(), behind: 0, at: at_ms, machine: None, stuck_id: None, stuck_name: None, stuck_gone: false },
        Line::Behind { by, at_ms } => SyncLine { state: "behind".into(), behind: u32::try_from(by).unwrap_or(u32::MAX), at: at_ms, machine: None, stuck_id: None, stuck_name: None, stuck_gone: false },
        Line::NotListed { peer, at_ms } => {
            let name = listed.iter().find(|m| m.id == peer).map(|m| m.name.clone());
            SyncLine { state: "not_listed".into(), behind: 0, at: at_ms, machine: name, stuck_id: None, stuck_name: None, stuck_gone: false }
        }
        Line::PeerAsks { peer, at_ms } => {
            let name = listed.iter().find(|m| m.id == peer).map(|m| m.name.clone());
            SyncLine { state: "peer_review".into(), behind: 0, at: at_ms, machine: name, stuck_id: None, stuck_name: None, stuck_gone: false }
        }
        Line::Unsent { by, at_ms } => SyncLine { state: "unsent".into(), behind: u32::try_from(by).unwrap_or(u32::MAX), at: at_ms, machine: None, stuck_id: None, stuck_name: None, stuck_gone: false },
        Line::Unreachable { at_ms } => SyncLine { state: "unreachable".into(), behind: 0, at: at_ms, machine: None, stuck_id: None, stuck_name: None, stuck_gone: false },
    })
}

/// `line`, unless something here says that not everything is shared: the machines in the Vault disagreeing about which of
/// them are in it, which a person has to answer and is said before anything else; and, in place of "in sync" only, a change
/// to the machines still to be signed, writes held after a restore, a write a removal left to be made again, and a machine
/// that no round has reached lately.
pub fn not_yet(conn: &Connection, collection: &str, me: &str, line: Option<SyncLine>, now_ms: i64) -> Option<SyncLine> {
    let Ok(Some(chain)) = chain_store::load(conn, collection) else { return line };
    let verdict = chain.verdict(collection, me);
    let say = |state: &str, behind: u32, machine: Option<String>| Some(SyncLine { state: state.into(), behind, at: now_ms, machine, stuck_id: None, stuck_name: None, stuck_gone: false });
    if verdict.asks() {
        return say("paused", 0, None);
    }
    if !line.as_ref().is_some_and(|l| l.state == "in_sync") {
        return line;
    }
    if verdict.paused() {
        return say("paused", 0, None);
    }
    if log::is_held(conn, collection).unwrap_or(false) {
        return say("holding", 0, None);
    }
    let cut = log::cut_off(conn, collection, me).map_or(0, |records| records.len());
    if cut > 0 {
        return say("unsent", u32::try_from(cut).unwrap_or(u32::MAX), None);
    }
    let reached = status::reached(collection, now_ms);
    let missed: Vec<String> = super::sharing_remove::machines(conn, collection).into_iter().filter(|m| m.id != me && !reached.contains(&m.id)).map(|m| m.name).collect();
    if !missed.is_empty() {
        return say("not_reached", 0, Some(missed.join(", ")));
    }
    line
}

/// What this machine's own passes leave undone, which no round's word makes "in sync": a pass that keeps failing, or entries
/// left out because they cannot be opened.
fn unfinished_here(conn: &Connection, collection: &str, now_ms: i64) -> Option<SyncLine> {
    let line = |state: &str, behind: u32| SyncLine { state: state.into(), behind, at: now_ms, machine: None, stuck_id: None, stuck_name: None, stuck_gone: false };
    if sync_capture::passes_failing(conn) {
        return Some(line("stalled", 0));
    }
    // A change made here can't be sealed until this computer has the key the member list is at now.
    if sync_capture::waits_for_key(conn, collection) {
        return Some(line("key_wait", 0));
    }
    let unreadable = sync_capture::unreadable(conn, collection);
    (unreadable > 0).then(|| line("unreadable", unreadable))
}

/// The restore a round put right lately: how many of this machine's own records it took back, and from which machine, by name from `names`.
pub fn restored_line(collection: &str, now_ms: i64, names: &[(String, String)]) -> Option<RestoredLine> {
    let r = status::restored(collection, now_ms)?;
    let by = names.iter().find(|(id, _)| *id == r.by).map(|(_, name)| name.clone()).unwrap_or_default();
    Some(RestoredLine { count: u32::try_from(r.count).unwrap_or(u32::MAX), by })
}

/// Whether this machine (`me`) holds its writes to `collection` for records of its own it is still missing, and how many. `names` are the
/// machines the Vault lists now, to name the one that shows them.
pub fn held_line(conn: &Connection, collection: &str, me: &str, names: &[(String, String)]) -> Option<HeldLine> {
    let need = log::peer_need(conn, collection).ok().flatten().or_else(|| log::held_until(conn, collection).ok().flatten())?;
    let mine = log::vector(conn, collection).ok()?.get(me).copied().unwrap_or(0);
    let missing = need.saturating_sub(mine);
    if missing == 0 {
        return None;
    }
    let who = log::peer_who(conn, collection).unwrap_or_default();
    let by = names.iter().find(|(id, _)| *id == who).map(|(_, name)| name.clone()).unwrap_or_default();
    Some(HeldLine { missing: u32::try_from(missing).unwrap_or(u32::MAX), by })
}

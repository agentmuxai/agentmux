// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a pairing makes and what ends it (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` sections 4.1 step 6, 4.5, 6.2 and 8): the record, the person in
//! People, the signed notice, and the agents one person shares with another.

use std::collections::HashMap;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};

use super::{me, no, now, ok, peer_on_network, post, publish, registry, wan, Me};
use crate::backend::lan::pairing::record::{self, Mine};
use crate::backend::lan::pairing::session::Peer;
use crate::backend::lan::pairing::wire::{self, NoticeData, Opened, ShareData, SharedAgent, Signed};
use crate::backend::storage::people::PersonRow;
use crate::backend::storage::wan_identity::pairings::{Pairing, Relation};
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::server::lan_gate::people::{meant, Meant};
use crate::server::{people, AppState};
use axum::http::StatusCode;
use axum::response::Response;

/// How many agents one person may share with another (a longer list from a peer is cut).
pub(crate) const MAX_SHARED: usize = 200;

fn mine(me: &Me) -> Mine<'_> {
    Mine { install_id: &me.id, key: &me.key, seed: &me.seed, person_id: &me.person_id, name: &me.name }
}

/// The record this install signs once both people answered.
pub(crate) fn signed_record(me: &Me, peer: &Peer, relation: Relation) -> Option<Signed> {
    record::sign(&mine(me), peer, relation, now())
}

/// The pairing is made on this side: both people answered and the other machine's record held. Writes the record, adds the person to People
/// when they are another person's, ends the session and says so.
pub(crate) fn finish(state: &AppState, me: &Me, sid: &str, peer: &Peer, relation: Relation, theirs: &Signed) -> Result<(), String> {
    record::check(&mine(me), peer, relation, theirs).map_err(str::to_string)?;
    let wan = wan(state).ok_or("this machine has no identity store to keep a pairing in")?;
    let now = now();
    let person_id = if relation == Relation::Own {
        // Two machines of one person have one id: the smaller of the two, on both sides. A machine that is signed in keeps the id its account makes.
        let adopted = crate::backend::lan::pairing::person::adopted(&me.person_id, &peer.person_id);
        if me.person_id.starts_with("loc:") {
            if adopted != me.person_id {
                // Remembered before the switch, so that a stop between the two loses nothing.
                wan.lan_person_before_keep(&me.person_id).map_err(|e| format!("this computer's own person ID could not be kept: {e}"))?;
                wan.lan_person_taken_note(&adopted).map_err(|e| format!("whose the shared person ID is could not be kept: {e}"))?;
            }
            let _ = wan.lan_person_set(&adopted, &me.name);
        }
        adopted
    } else {
        id_of_their_computer(state, &wan, me, peer)?
    };
    let nickname = registry().nickname_of(sid);
    let pairing = record::pairing_of(peer, &person_id, relation, theirs, &nickname, now)?;
    wan.lan_pairing_put(&pairing).map_err(|e| format!("the pairing could not be kept: {e}"))?;
    // A record already here keeps the person it had: this pairing is the person's own word for who it is now.
    wan.lan_pairing_confirm_person(&peer.install_id, &person_id, &pairing.person_name).map_err(|e| format!("the pairing could not be kept: {e}"))?;
    if relation == Relation::Other {
        let row = PersonRow { person_id: person_id.clone(), name: peer.name.clone(), nickname: String::new(), sources: vec!["lan".to_string()], added_ms: 0 };
        if let Err(e) = state.work_store.people_person_upsert(&row, now * 1000) {
            tracing::warn!(error = %e, "lan pairing: the person could not be added to People");
        }
        people::changed(state, None);
    }
    registry().done(sid, now);
    publish(state, &peer.install_id, &person_id, "paired", if relation == Relation::Own { "paired as my own machine" } else { "paired as another person's machine" });
    Ok(())
}

/// What a pairing says when what is kept about a computer's person can't be read: nothing is paired then.
fn unread(e: impl std::fmt::Display) -> String {
    format!("what is kept here about that person could not be read: {e}")
}

/// Whether the computer `install_id` may be kept under `id` again: not an id this machine's person has had, and not another computer's.
fn may_keep(id: &str, install_id: &str, me: &Me, held: &[String], pairings: &[Pairing]) -> bool {
    id != me.person_id && !held.iter().any(|h| h == id) && !pairings.iter().any(|p| p.install_id != install_id && p.person_id == id)
}

/// The id another person's computer `install_id` was kept under when its pairing here last ended, if it may be kept under it again.
pub(super) fn id_before(wan: &WanIdentityStore, me: &Me, install_id: &str) -> Result<Option<String>, String> {
    let Some(before) = wan.lan_past_person(install_id).map_err(unread)? else { return Ok(None) };
    let held = wan.lan_person_held().map_err(unread)?;
    let pairings = wan.lan_pairings_list().map_err(unread)?;
    Ok(Some(before).filter(|id| may_keep(id, install_id, me, &held, &pairings)))
}

/// The id another person's computer is kept under. Chats, shares and blocks are kept by it. The same install keeps the id
/// it was kept under before, so what is kept under it, a block too, still holds. Another install gets an id under which
/// this machine keeps nothing of its own yet.
fn id_of_their_computer(state: &AppState, wan: &WanIdentityStore, me: &Me, peer: &Peer) -> Result<String, String> {
    let pairings = wan.lan_pairings_list().map_err(unread)?;
    let held = wan.lan_person_held().map_err(unread)?;
    let may = |id: &str| may_keep(id, &peer.install_id, me, &held, &pairings);
    if let Some(paired) = pairings.iter().find(|p| p.install_id == peer.install_id && p.relation == Relation::Other) {
        return Ok(if may(&paired.person_id) { paired.person_id.clone() } else { crate::backend::lan::pairing::person::new_local_person_id() });
    }
    if let Some(before) = id_before(wan, me, &peer.install_id)? {
        return Ok(before);
    }
    let id = peer.person_id.as_str();
    let kept = !may(id)
        || wan.lan_person_known(id).map_err(unread)?
        || state.mstore.chat_knows_person(&id.replacen(':', "_", 1)).map_err(unread)?
        || state.work_store.people_knows(id).map_err(unread)?;
    if !kept {
        return Ok(id.to_string());
    }
    tracing::info!(install_id = %peer.install_id, "lan pairing: kept as a person of its own");
    Ok(crate::backend::lan::pairing::person::new_local_person_id())
}

/// When the last computer of this person's own is unpaired, this one goes back to the id it had before it took a shared one. A computer
/// paired as another person's goes on being told the id it knows (`known_as`).
fn back_to_own_id(wan: &WanIdentityStore, ended: &Pairing) {
    if ended.relation != Relation::Own {
        return;
    }
    let Ok(Some((current, name))) = wan.lan_person_get() else { return };
    let held = wan.lan_person_held().unwrap_or_default();
    // Paired before this was remembered: that computer's record says what this one was then. Kept now, as the pairing is going and
    // another may be the last to end.
    if let Some(then) = crate::backend::lan_seal::known_to_peer_as(ended).filter(|then| then.starts_with("loc:") && *then > current && held.contains(then)) {
        if let Err(e) = wan.lan_person_before_keep(&then) {
            tracing::warn!(error = %e, "lan pairing: this computer's earlier person ID could not be kept");
        }
    }
    if wan.lan_pairings_list().map_or(true, |all| all.iter().any(|p| p.relation == Relation::Own)) {
        return;
    }
    let before = match wan.lan_person_before() {
        Ok(before) => before,
        Err(e) => {
            tracing::warn!(error = %e, "lan pairing: this computer's earlier person ID could not be read");
            return;
        }
    };
    if let Some(before) = before.filter(|b| b.starts_with("loc:") && *b != current && held.contains(b)) {
        // The one left behind was the other computer's.
        if let Err(e) = wan.lan_person_taken_note(&current).and_then(|()| wan.lan_person_set(&before, &name)) {
            tracing::warn!(error = %e, "lan pairing: this computer's earlier person ID could not be taken back");
            return;
        }
    }
    let _ = wan.lan_person_before_clear();
}

/// End a pairing here: the record goes (and the agents that install shared with this machine), a revoked entry stays, what this machine shared with
/// that person is withdrawn, and the person leaves People when no other pairing of theirs remains. `by` is `me` or `peer`. Returns the pairing that ended.
pub(crate) fn end(state: &AppState, install_id: &str, by: &str) -> Option<Pairing> {
    let wan = wan(state)?;
    let pairing = wan.lan_pairing_get(install_id).ok().flatten()?;
    let now = now();
    // The handle it went by, while the record still says.
    let handle = (pairing.relation == Relation::Other).then(|| crate::server::lan_gate::people::handle_for(state, &pairing, &wan.lan_pairings_list().unwrap_or_default()));
    // Before the record goes: the computer's devices are revoked and its views closed.
    let (who, why) = if by == "me" { ("operator", "unpaired here") } else { ("peer", "the other computer unpaired") };
    crate::server::lan_computers::end_list(state, install_id, who, why);
    wan.lan_pairing_end(install_id, now, by).ok()?;
    back_to_own_id(&wan, &pairing);
    if let Some(handle) = handle {
        crate::server::lan_gate::address::note_unpaired(state, &handle);
    }
    // This computer's own side of it, what it kept to watch that one. Keychain deletes may wait on the OS.
    if let (Some(panes), Ok(runtime)) = (crate::backend::remote_panes::pane::Panes::installed(), tokio::runtime::Handle::try_current()) {
        let install_id = install_id.to_string();
        runtime.spawn_blocking(move || crate::server::lan_viewer_offer::unpaired(panes, &install_id));
    }
    let others = wan.lan_pairings_list().unwrap_or_default();
    if !others.iter().any(|p| p.person_id == pairing.person_id) {
        let _ = wan.lan_shares_set(&pairing.person_id, crate::server::lan_gate::people::SHARE_AGENT, &[], now);
        if pairing.relation == Relation::Other {
            crate::server::leaving_pane::drop_queued_from(std::slice::from_ref(&pairing.person_id));
        }
    }
    // An entry that stands for two merged ids stays while a computer of either is paired.
    if pairing.relation == Relation::Other {
        let entry = state.work_store.people_entry_of(&pairing.person_id).unwrap_or_else(|_| pairing.person_id.clone());
        let ids = state.work_store.people_ids_of(&entry).unwrap_or_else(|_| vec![entry.clone()]);
        if !others.iter().any(|p| ids.contains(&p.person_id)) {
            let _ = state.work_store.people_remove(&entry);
        }
        people::changed(state, None);
    }
    publish(state, install_id, &pairing.person_id, if by == "me" { "unpaired" } else { "revoked" }, if by == "me" { "you unpaired it" } else { "the other machine unpaired it" });
    Some(pairing)
}

/// Unpair: end the pairing here, and tell the peer with a signed notice. A peer that is away is owed the notice (`lan_unpair_owed`) and is told,
/// with a fresh one, when it is next on the network (`owed_due`), however late; until then this side already refuses it.
pub(crate) async fn unpair(state: &AppState, me: &Me, install_id: &str) -> Response {
    let Some(pairing) = wan(state).and_then(|w| w.lan_pairing_get(install_id).ok().flatten()) else {
        return no(StatusCode::NOT_FOUND, "that machine is not paired with this one");
    };
    end(state, install_id, "me");
    tell_unpaired(state, me, install_id).await;
    ok(serde_json::json!({ "install_id": pairing.install_id }))
}

/// Whether a peer's refusal of an unpair notice says it has no pairing with this machine: it is told in effect, and nothing more is owed.
/// Any other refusal (a notice it cannot check, or a failure to reach it) is not: the unpair stays owed.
fn says_not_paired(why: &str) -> bool {
    why.contains("is not paired with this one")
}

/// The notice to send `install_id` now, or none: nothing is signed for an unpair that is no longer owed, or for a machine that is paired again or
/// being paired again, whose new pairing a later notice would end. Asked right before signing; the notice's time is taken first, so a pairing
/// made after this looks is later than the notice and refuses it.
pub(super) fn owed_notice(state: &AppState, me: &Me, install_id: &str) -> Option<Signed> {
    let head = me.head("", install_id);
    let pairing_again = {
        let mut sessions = registry();
        sessions.sweep(head.ts);
        sessions.open_with(install_id)
    };
    let wan = wan(state)?;
    let owed = wan.lan_unpair_owed().ok()?.iter().any(|(id, _)| id == install_id);
    if pairing_again || !owed || wan.lan_pairing_get(install_id).ok()?.is_some() {
        return None;
    }
    Some(wire::sign(&me.seed, wire::UNPAIR, &head, &NoticeData::default()))
}

/// Send `install_id` a fresh signed notice that this machine ended the pairing, if it is on the network now. Settled (no longer owed) when it
/// took it, or says it has no such pairing; otherwise it stays owed and is tried again (`owed_due`). The peer's answer is not signed; it only
/// settles what is owed to it, and this side refuses that install either way.
async fn tell_unpaired(state: &AppState, me: &Me, install_id: &str) {
    let Some(peer) = peer_on_network(state, install_id) else { return };
    // Which unpair this notice tells of: the answer settles that one, not one made while it was on its way.
    let owed = wan(state).and_then(|w| w.lan_unpair_owed().ok()).and_then(|all| all.into_iter().find(|(id, _)| id == install_id));
    let Some((_, unpaired_at)) = owed else { return };
    let Some(notice) = owed_notice(state, me, install_id) else { return };
    match post(state, &peer, "unpair", &notice).await {
        Ok(()) => settle(state, install_id, unpaired_at),
        Err(why) if says_not_paired(&why) => settle(state, install_id, unpaired_at),
        Err(why) => tracing::info!(reason = %why, "lan pairing: the unpair notice did not reach the peer; it is owed until it does"),
    }
}

fn settle(state: &AppState, install_id: &str, unpaired_at: i64) {
    if let Some(wan) = wan(state) {
        let _ = wan.lan_unpair_settled(install_id, unpaired_at);
    }
}

/// How long an unpair is owed to a machine that never comes back: a year.
const OWED_MAX_AGE_SECS: i64 = 365 * 24 * 3600;

/// The wait before an owed notice is tried again on an install that stays on the network without taking it: a minute, doubling, at most an hour.
const RETRY_FIRST_SECS: i64 = 60;
const RETRY_MAX_SECS: i64 = 3600;

/// When each owed notice may next be tried: install id to (not before, the wait that led there). Held by the watcher.
#[derive(Default)]
pub(crate) struct Retries(HashMap<String, (i64, i64)>);

impl Retries {
    /// Whether `install_id` is to be tried now; when it is, the next try is put off.
    fn take(&mut self, install_id: &str, now: i64) -> bool {
        let wait = match self.0.get(install_id) {
            Some(&(not_before, _)) if now < not_before => return false,
            Some(&(_, wait)) => (wait * 2).min(RETRY_MAX_SECS),
            None => RETRY_FIRST_SECS,
        };
        self.0.insert(install_id.to_string(), (now + wait, wait));
        true
    }
}

/// The installs to tell now that this machine unpaired them: owed, on the network, and not tried too recently. One that left the network is
/// tried as soon as it is seen again. Called as the paired installs are watched (`presence`).
pub(crate) fn owed_due(state: &AppState, retries: &mut Retries, now: i64) -> Vec<String> {
    let Some(wan) = wan(state) else { return Vec::new() };
    let owed = wan.lan_unpair_owed().unwrap_or_default();
    retries.0.retain(|id, _| owed.iter().any(|(install_id, _)| install_id == id));
    let mut due = Vec::new();
    for (install_id, since) in owed {
        if now - since > OWED_MAX_AGE_SECS {
            settle(state, &install_id, since);
        } else if peer_on_network(state, &install_id).is_none() {
            retries.0.remove(&install_id);
        } else if retries.take(&install_id, now) {
            due.push(install_id);
        }
    }
    due
}

/// Send each of `due` its notice. Run apart from the watcher, so a peer that is slow to answer holds up nothing else.
pub(crate) async fn send_owed_notices(state: &AppState, due: Vec<String>) {
    let Ok(me) = me(state).await else { return };
    for install_id in due {
        tell_unpaired(state, &me, &install_id).await;
    }
}

#[cfg(test)]
mod owed_tests {
    use super::{says_not_paired, Retries};

    #[test]
    fn a_machine_that_does_not_take_the_notice_is_tried_less_and_less_often() {
        let mut retries = Retries::default();
        assert!(retries.take("a", 1000), "tried as soon as it is seen");
        assert!(!retries.take("a", 1015), "not again at the next look");
        assert!(retries.take("a", 1060));
        assert!(!retries.take("a", 1179), "the wait doubled");
        assert!(retries.take("a", 1180));
        let mut at = 1180;
        for _ in 0..10 {
            at += 3600;
            assert!(retries.take("a", at), "never more than an hour apart");
        }
        assert!(retries.take("b", 1015), "each install has its own wait");
    }

    #[test]
    fn only_a_refusal_that_says_there_is_no_pairing_settles_an_owed_unpair() {
        assert!(says_not_paired("that machine is not paired with this one"));
        assert!(!says_not_paired("that notice is not from the machine this pairing was made with"), "a notice it cannot check does not end it");
        assert!(!says_not_paired("couldn't reach that machine: timed out"));
        assert!(!says_not_paired("that machine answered 403 Forbidden"), "a refusal that does not say there is no pairing settles nothing");
    }
}

/// A signed notice from a paired install that it ended the pairing.
pub(crate) fn on_notice(state: &AppState, me: &Me, notice: &Signed) -> Response {
    let opened: Opened<NoticeData> = match wire::open(notice, wire::UNPAIR, &me.id, now()) {
        Ok(o) => o,
        Err(e) => return no(StatusCode::FORBIDDEN, e.reason()),
    };
    let Some(pairing) = wan(state).and_then(|w| w.lan_pairing_get(&opened.head.from).ok().flatten()) else {
        return no(StatusCode::NOT_FOUND, "that machine is not paired with this one");
    };
    // Only the install the pairing was made with, and not a notice from before the pairing (a copy kept and sent again).
    if BASE64.encode(opened.key) != pairing.public_key || opened.head.ts < pairing.paired_at {
        return no(StatusCode::FORBIDDEN, "that notice is not from the machine this pairing was made with");
    }
    end(state, &opened.head.from, "peer");
    ok(serde_json::json!({}))
}

/// The agent of mine `asked` means (its id, the name it signs as, or its display name) and its key, under the name it signs
/// as. `None` when no one agent is meant, or its key cannot be read.
fn shared_agent(state: &AppState, asked: &str) -> Option<SharedAgent> {
    match meant(state, asked) {
        Meant::One(def) => {
            // An agent made in another channel has no row here until it first runs: it gets one now, as that run would.
            let _ = state.mstore.agent_row_ensure_local(&def.id);
            let def = state.mstore.agent_def_get(&def.id).ok().flatten().map(Box::new).unwrap_or(def);
            let slug = def.slug.trim();
            if slug.is_empty() || !crate::server::actor::uid_owns_name(&state.mstore, &def.id, slug) {
                return None;
            }
            // Made now for an agent that has not run here yet, as its first launch would.
            let key = state.mstore.agent_lan_key_ensure(slug).ok()?.public_key;
            Some(SharedAgent { name: slug.to_string(), key })
        }
        // An agent with no definition: a key kept under the name.
        Meant::NoDefinition => {
            let key = state.mstore.agent_lan_public_key_load(asked).ok().flatten()?;
            Some(SharedAgent { name: asked.to_string(), key })
        }
        Meant::Several => None,
    }
}

/// What a share did: the agents shared, by the name each signs as, and what was asked for and could not be.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Shares {
    pub shared: Vec<String>,
    pub not_shared: Vec<String>,
}

/// Share exactly `names` of my agents with the person behind the pairing `install_id`, and tell that install, which keeps their keys (the pins of
/// another person's agents).
pub(crate) async fn share(state: &AppState, me: &Me, install_id: &str, names: &[String]) -> Result<Shares, String> {
    let wan = wan(state).ok_or("this machine has no identity store")?;
    let pairing = wan.lan_pairing_get(install_id).ok().flatten().ok_or("that machine is not paired with this one")?;
    if pairing.relation != Relation::Other {
        return Err("my own machines are not shared with: they are mine".to_string());
    }
    let mut agents: Vec<SharedAgent> = Vec::new();
    let mut out = Shares::default();
    let before = wan.lan_shares_get(&pairing.person_id, crate::server::lan_gate::people::SHARE_AGENT).unwrap_or_default();
    for asked in names.iter().take(MAX_SHARED).map(|n| n.trim()).filter(|n| !n.is_empty()) {
        match shared_agent(state, asked) {
            Some(agent) if out.shared.iter().any(|n| n.eq_ignore_ascii_case(&agent.name)) => {}
            Some(agent) => {
                out.shared.push(agent.name.clone());
                agents.push(agent);
            }
            // Save replaces the whole list, so one shared already and not found now stays shared until it is unticked.
            None => match before.iter().find(|n| n.eq_ignore_ascii_case(asked)) {
                Some(name) => {
                    let key = state.mstore.agent_lan_public_key_load(name).ok().flatten();
                    agents.extend(key.map(|key| SharedAgent { name: name.clone(), key }));
                    out.shared.push(name.clone());
                }
                None => out.not_shared.push(asked.to_string()),
            },
        }
    }
    wan.lan_shares_set(&pairing.person_id, crate::server::lan_gate::people::SHARE_AGENT, &out.shared, now()).map_err(|e| e.to_string())?;
    announce_with(state, me, install_id, agents).await;
    publish(state, install_id, &pairing.person_id, "shared", "the agents shared changed");
    people::changed(state, None);
    Ok(out)
}

async fn announce_with(state: &AppState, me: &Me, install_id: &str, agents: Vec<SharedAgent>) {
    let Some(peer) = peer_on_network(state, install_id) else { return };
    let msg = wire::sign(&me.seed, wire::SHARE, &me.head("", install_id), &ShareData { agents });
    if let Err(why) = post(state, &peer, "share", &msg).await {
        tracing::info!(reason = %why, "lan pairing: the shared agents did not reach the peer");
    }
}

/// The list of agents a paired install shares with this machine: kept as the pins of that person's agents.
pub(crate) fn on_share(state: &AppState, me: &Me, msg: &Signed) -> Response {
    let opened: Opened<ShareData> = match wire::open(msg, wire::SHARE, &me.id, now()) {
        Ok(o) => o,
        Err(e) => return no(StatusCode::FORBIDDEN, e.reason()),
    };
    let Some(wan) = wan(state) else { return no(StatusCode::SERVICE_UNAVAILABLE, "no identity store") };
    let Some(pairing) = wan.lan_pairing_get(&opened.head.from).ok().flatten() else { return no(StatusCode::FORBIDDEN, "that machine is not paired with this one") };
    if BASE64.encode(opened.key) != pairing.public_key || pairing.relation != Relation::Other {
        return no(StatusCode::FORBIDDEN, "that list is not from the machine this pairing was made with");
    }
    let agents: Vec<(String, String)> = opened
        .data
        .agents
        .into_iter()
        .take(MAX_SHARED)
        .filter(|a| !a.name.trim().is_empty() && a.name.len() <= 96 && BASE64.decode(&a.key).is_ok_and(|k| k.len() == 32))
        .map(|a| (a.name, a.key))
        .collect();
    if let Err(e) = wan.lan_person_agents_set(&opened.head.from, &agents, now()) {
        return no(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string());
    }
    publish(state, &opened.head.from, &pairing.person_id, "shared", "the agents shared with you changed");
    ok(serde_json::json!({ "agents": agents.len() }))
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A lead on another computer, the srv half (`backend::lead_remote` holds the two closed messages).
//!
//! - **Reachable.** A seat lead `Name@machine` is one only while exactly one LAN peer of that computer lists it, and that peer
//!   is the approved install behind the key pinned for the name. Looked at every half minute.
//! - **Told.** The agent's computer sends a `Told` signed by its own sender key. The lead's computer takes it only from a
//!   proven, approved peer that lists the agent, writes the lead's note itself and remembers where it came from.
//! - **Asked.** `verify`, `dismiss` and `raise` go back as an `Ask` signed as the lead. The agent's computer takes it only when
//!   the signature verified against the pinned key, the install is approved, and name and computer are those of the seat lead.
//!
//! Neither is ever delivered as a jekt.

use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use super::quiet_remote::{approved_install, peer_for};
use super::AppState;
use crate::backend::agent_seat::{is_remote_lead, primary_lead_of};
use crate::backend::lan::discovery::{peer_base_url, LanInstance};
use crate::backend::lan::swarm_broadcast as lan;
use crate::backend::lead_remote::{self as note, Ask, Kept, Told, ASK_PREFIX};
use crate::backend::leader_waiting::{self, Act, Live, REMOTE_CONFIRM};
use crate::backend::quiet_remote::{lead_parts, Admit, Limiter};
use crate::backend::reactive::types::InjectionRequest;
use crate::backend::swarm_remote::PeerRoute;

const TICK: Duration = Duration::from_secs(5);
/// How many ticks between two looks at which remote leads can be reached: under the minute a LAN key lookup is kept.
const LOOK_EVERY: u64 = 6;

/// Starts the two things that happen on their own: the look at the remote leads, and the sending of what is queued for them.
pub(crate) fn install(state: AppState) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        for n in 0u64.. {
            tick.tick().await;
            if n % LOOK_EVERY == 0 {
                look(&state).await;
            }
            for (lead, told) in note::drain() {
                tell(&state, &lead, &told).await;
            }
        }
    });
}

/// The install behind `name`'s key, asked for afresh, when this machine trusts it.
async fn install_of(state: &AppState, name: &str) -> Option<String> {
    super::reactive::lan_signer::resolve(state, name).await;
    approved_install(state, name).await
}

/// The one peer that is the computer of the lead `lead` (`Name@machine`): it lists the name, and it is the approved install
/// that vouches for the name's key.
async fn peer_of_lead(state: &AppState, peers: &[LanInstance], lead: &str) -> Option<LanInstance> {
    let (name, machine) = lead_parts(lead)?;
    let peer = peer_for(peers, name, machine).ok()?;
    let install = install_of(state, name).await?;
    (peer.install_id == install).then(|| peer.clone())
}

async fn look(state: &AppState) {
    let defs = state.mstore.agent_def_list().unwrap_or_default();
    let mut leads: Vec<String> = defs.iter().filter_map(|d| primary_lead_of(&state.mstore, &d.id)).filter(|lead| is_remote_lead(lead)).collect();
    leads.sort_unstable();
    leads.dedup();
    let peers = state.lan_discovery.get_instances();
    let mut reachable = Vec::new();
    for lead in leads {
        if peer_of_lead(state, &peers, &lead).await.is_some() {
            reachable.push(lead);
        }
    }
    note::set_reachable(reachable);
}

/// Sends `text` to `target` on `peer`, signed as `sender`, and answers what the peer said when it took it.
async fn post(state: &AppState, peer: &LanInstance, sender: &str, target: &str, text: &str) -> Result<Value, String> {
    let pair = state.mstore.agent_lan_key_ensure(sender).map_err(|_| "this computer has no key to sign with".to_string())?;
    let msg_id = uuid::Uuid::new_v4().to_string();
    let req = lan::signed_request(sender, &pair.private_key, target, text, &msg_id, agentmux_common::time::now_secs()).ok_or_else(|| "the signing key is unusable".to_string())?;
    let route = PeerRoute { url: peer_base_url(&peer.address, peer.port), auth_key: peer.auth_key.clone() };
    let (status, body) = lan::post(&state.local_http_client, &route, &req).await?;
    if status.is_success() && body["success"] == true {
        Ok(body)
    } else {
        Err(body["error"].as_str().map_or_else(|| format!("that computer answered {status}"), str::to_string))
    }
}

/// Tells the lead's computer. A lead that cannot be reached now is not told: the message goes to the person in its time.
async fn tell(state: &AppState, lead: &str, told: &Told) {
    let peers = state.lan_discovery.get_instances();
    let (Some(peer), Some((name, _))) = (peer_of_lead(state, &peers, lead).await, lead_parts(lead)) else {
        tracing::info!(lead, "a waiting message's lead on another computer cannot be reached");
        return;
    };
    if let Err(error) = post(state, &peer, &lan::this_sender_id(&state.hostname), name, &told.wire()).await {
        tracing::info!(lead, error, "the lead's computer did not take the note of a waiting message");
    }
}

/// The lead here answers a message that waits on another computer. `Ok` is that computer's words.
pub(crate) async fn ask(state: &AppState, kept: &Kept, act: Act) -> Result<String, String> {
    if act == Act::Confirm {
        return Err(REMOTE_CONFIRM.to_string());
    }
    let peers = state.lan_discovery.get_instances();
    let of_that = |p: &&LanInstance| lan::instance_sender_id(p.hostname.trim(), &p.channel) == kept.sender_id.to_lowercase();
    let peer = peers.iter().find(of_that).ok_or_else(|| "the computer that message is on is not a LAN peer here now".to_string())?;
    if install_of(state, &kept.sender_id).await.is_none_or(|install| install != peer.install_id) {
        return Err("the computer that message is on is not approved here".to_string());
    }
    let words = Ask { act: act.word().to_string(), msg_id: kept.msg_id.clone() }.wire();
    let body = post(state, peer, &kept.lead_name, &kept.agent, &words).await?;
    Ok(body["text"].as_str().unwrap_or("done").to_string())
}

/// What the lead's computer takes of a `Told`: the message and the computer it is from. Pure, so each refusal has a test.
pub(crate) fn judge_told(text: &str, sender: &str, verified: Option<bool>, install_ok: bool, peers: &[LanInstance]) -> Result<(Told, String), &'static str> {
    if verified != Some(true) {
        return Err("the sender is not proven");
    }
    if !install_ok {
        return Err("the install that vouches for the sender is not approved here");
    }
    let told = Told::parse(text).ok_or("not a note of a waiting message")?;
    let hosts: Vec<&LanInstance> = peers.iter().filter(|p| lan::instance_sender_id(p.hostname.trim(), &p.channel) == sender.to_lowercase()).collect();
    let [peer] = hosts.as_slice() else { return Err("the sender is not one LAN peer here") };
    if !peer.agents.iter().any(|a| a.eq_ignore_ascii_case(&told.agent)) {
        return Err("the named agent is not on the sending computer");
    }
    Ok((told, peer.hostname.trim().to_string()))
}

/// What the agent's computer takes of an `Ask`: what is asked, about which message, and who asks, as the seat would name it.
/// `install` is the approved install behind the sender's key. Pure, so each refusal has a test.
pub(crate) fn judge_ask(text: &str, sender: &str, verified: Option<bool>, install: Option<&str>, peers: &[LanInstance]) -> Result<(Act, String, String), &'static str> {
    if verified != Some(true) {
        return Err("the sender is not proven");
    }
    let install = install.filter(|i| !i.is_empty()).ok_or("the install that vouches for the sender is not approved here")?;
    let ask = Ask::parse(text).ok_or("not a request about a waiting message")?;
    let act = Act::parse(&ask.act).ok_or("not a request about a waiting message")?;
    if act == Act::Confirm {
        return Err(REMOTE_CONFIRM);
    }
    let hosts: Vec<&LanInstance> = peers.iter().filter(|p| p.install_id == install && p.agents.iter().any(|a| a.eq_ignore_ascii_case(sender))).collect();
    let [peer] = hosts.as_slice() else { return Err("the sender is not on one LAN peer of that install") };
    Ok((act, ask.msg_id, format!("{sender}@{}", peer.hostname.trim()).to_lowercase()))
}

/// Decides an `Ask` by the same rule as a lead here, the caller being `name@computer`: only the seat lead finds the message.
async fn asked(state: &AppState, req: &InjectionRequest, sender: &str, install: Option<&str>, peers: &[LanInstance]) -> Result<String, String> {
    let (act, msg_id, caller) = judge_ask(&req.message, sender, req.lan_verified, install, peers).map_err(str::to_string)?;
    let store = state.mstore.clone();
    let now = agentmux_common::time::now_secs();
    tokio::task::spawn_blocking(move || leader_waiting::act(&store, &Live(&store), &caller, act, &msg_id, now)).await.map_err(|e| e.to_string())?
}

static LIMITER: LazyLock<Mutex<Limiter>> = LazyLock::new(Default::default);

/// Takes a `Told`: the lead named is told here, and where the message is kept.
fn told_here(state: &AppState, req: &InjectionRequest, sender: &str, install_ok: bool, peers: &[LanInstance]) -> Result<String, String> {
    let (told, machine) = judge_told(&req.message, sender, req.lan_verified, install_ok, peers).map_err(str::to_string)?;
    let lead = state.reactive_handler.get_delivery_target(&req.target_agent).ok_or_else(|| "the lead is not a running agent here".to_string())?;
    let block = state.mstore.get::<crate::backend::obj::Block>(&lead.block_id).ok().flatten();
    let lead_uid = block.map(|b| crate::backend::obj::meta_get_string(&b.meta, "agentId", "")).filter(|id| !id.is_empty()).ok_or_else(|| "the lead's pane names no agent".to_string())?;
    let admit = LIMITER.lock().unwrap_or_else(|e| e.into_inner()).admit(&lead.agent_id, &machine, agentmux_common::time::now_ms_u64());
    if admit != Admit::Show {
        return Err("too many waiting messages from that computer in this hour".to_string());
    }
    note::remember(Kept { lead_uid, lead_name: req.target_agent.clone(), agent: told.agent.clone(), msg_id: told.msg_id.clone(), sender_id: sender.to_string() });
    state.reactive_handler.deliver_system_note(&lead.agent_id, &told.note(&machine))?;
    Ok(String::new())
}

/// A jekt that claims to be one of the two: answered here (`Some`), never delivered. `None` for every other jekt.
pub(crate) async fn intercept(state: &AppState, req: &InjectionRequest, replay: &mut super::reactive::replay::Reservation) -> Option<Value> {
    if req.delivery_tier.as_deref() != Some("lan") || !note::is_lead_message(&req.message) {
        return None;
    }
    let sender = req.source_agent.clone().unwrap_or_default();
    let install = match req.lan_verified {
        Some(true) => approved_install(state, &sender).await,
        _ => None,
    };
    let peers = state.lan_discovery.get_instances();
    let done = if req.message.starts_with(ASK_PREFIX) {
        asked(state, req, &sender, install.as_deref(), &peers).await
    } else {
        told_here(state, req, &sender, install.is_some(), &peers)
    };
    let request_id = req.request_id.clone().unwrap_or_default();
    Some(match done {
        Ok(text) => {
            replay.delivered();
            json!({ "success": true, "request_id": request_id, "handled": "lead", "text": text })
        }
        Err(why) => {
            tracing::info!(sender, why, "a message between a lead's computer and its agent's was not taken");
            json!({ "success": false, "refused": true, "request_id": request_id, "error": why })
        }
    })
}

#[cfg(test)]
#[path = "lead_remote_tests.rs"]
mod tests;

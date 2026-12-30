// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A message is acted on (`act_on`) only while its sender is still trusted here. The record of the delivery says who it came from
//! (`backend::jekt_sender`); this looks that sender up as it stands now, and refuses one that has been revoked or removed, or whose
//! key or pairing has changed. A computer on the local network is asked about the way the LAN gate asks when it lets a message in.

use std::sync::Arc;

use super::auth::ReactiveAuthVia;
use super::lan_gate::classify::classify;
use super::AppState;
use crate::backend::jekt_delivered::{self, Delivered};
use crate::backend::jekt_sender::{self, SenderProof};
use crate::backend::jekt_v2::Terms;
use crate::backend::lan::gate::{verdict, PeerState, Surface, Verdict};
use crate::backend::reactive::types::{InjectionRequest, LanOrigin};
use crate::backend::storage::wan_identity::{self, WanIdentityStore};

/// Notes who `req` came from, and refuses a message that acts on one whose sender is no longer trusted. `Some` is the answer to
/// send back: nothing is sent then.
pub(super) async fn gate(state: &AppState, auth_via: ReactiveAuthVia, req: &mut InjectionRequest) -> Option<serde_json::Value> {
    note(state, req);
    if !super::jekt_terms::made_here(auth_via, req) {
        return None;
    }
    let source = req.source_agent.clone().filter(|s| !s.is_empty())?;
    let act_on = Terms::of(req).act_on?.to_string();
    let why = match jekt_delivered::find(&source, &act_on, agentmux_common::time::now_secs()) {
        Ok(delivered) => still_trusted(state, &delivered).await.err()?,
        Err(why) => why,
    };
    tracing::info!(source = %source, target = %req.target_agent, "reactive inject: not acting on a delivered message");
    Some(super::jekt_terms::refused_answer(req, &why))
}

fn wan_of(state: &AppState) -> Option<Arc<WanIdentityStore>> {
    state.mstore.wan_identity().or_else(wan_identity::global)
}

/// The proof of a sender on the computer `install`. `verified`: its signature held, so the key held for it now is the one it used.
/// A key that can't be read is kept as none, which a proven message is not acted on with.
pub(crate) fn lan_proof(state: &AppState, install: &str, person: Option<String>, agent: &str, verified: bool) -> SenderProof {
    let key = verified.then(|| held_key(state, install, person.is_some(), agent).ok().flatten()).flatten();
    SenderProof::Lan { install: install.to_string(), person, agent: agent.to_string(), key }
}

/// The key this machine holds for `agent` of `install`: another person's agents' are kept with the pairing, my own are pinned by name.
fn held_key(state: &AppState, install: &str, another_persons: bool, agent: &str) -> Result<Option<String>, String> {
    if another_persons {
        let wan = wan_of(state).ok_or("no identity store")?;
        return wan.lan_person_agent_key(install, agent).map_err(|e| e.to_string());
    }
    state.mstore.lan_peer_pubkey_pin_load(agent).map_err(|e| e.to_string())
}

/// The proof of a sender the LAN gate did not note: an agent of this computer, or one on the network whose message another AgentMux
/// here passed on.
fn note(state: &AppState, req: &mut InjectionRequest) {
    if req.sender_proof.is_some() {
        return;
    }
    let Some(claimed) = req.source_agent.clone().filter(|s| !s.is_empty()) else { return };
    let proof = match req.delivery_tier.as_deref() {
        Some("lan") if req.lan_verified == Some(true) => {
            let install = match &req.lan_origin {
                LanOrigin::Install(id) => Some(id.clone()),
                _ => super::lan_gate::origin::install_of_verified_agent(state, &claimed),
            };
            install.map(|id| lan_proof(state, &id, None, &claimed, true))
        }
        Some("host" | "channel") => here(state, req, &claimed),
        _ => None,
    };
    req.sender_proof = proof.map(Box::new);
}

/// The agent of this computer that sent `req`: the one its token names, else, for a sender proven by its signature, the one agent
/// of that name. `None` for a sender this computer has no agent for, whose deletion it could not see.
fn here(state: &AppState, req: &InjectionRequest, claimed: &str) -> Option<SenderProof> {
    let known = |id: &str| matches!(state.mstore.agent_def_get(id), Ok(Some(_)));
    let proven = req.sig_verified == Some(true) || req.channel_verified == Some(true);
    let by_token = Some(req.audit_source_uid.clone()).filter(|uid| !uid.is_empty() && known(uid));
    let uid = by_token.or_else(|| match state.mstore.agent_ids_for_slug_folded(claimed).ok()?.as_slice() {
        [id] if proven && known(id) => Some(id.clone()),
        _ => None,
    })?;
    Some(SenderProof::Here { uid })
}

/// Whether `install` has been revoked. A store that can't be read is an error, not a "no".
fn revoked(wan: Option<&WanIdentityStore>, install: &str) -> Result<bool, String> {
    let Some(wan) = wan else { return Ok(false) };
    let known = wan.known_instance_get(install).map_err(|e| unreadable(&e.to_string()))?;
    Ok(known.is_some_and(|k| k.revoked_at.is_some()))
}

fn unreadable(why: &str) -> String {
    format!("whether that message's sender is still trusted could not be read ({why})")
}

/// Whether the sender of `delivered`, and the computer that signed the person's words it carries, are still trusted here. `Err` is
/// the sentence to tell the agent.
pub(crate) async fn still_trusted(state: &AppState, delivered: &Delivered) -> Result<(), String> {
    let wan = wan_of(state);
    let wan = wan.as_deref();
    for signer in jekt_sender::quote_signers(delivered.quote.as_ref(), delivered.chain.as_ref()) {
        if revoked(wan, &signer)? {
            return Err("the computer that signed the person's words in that message has been revoked since".to_string());
        }
    }
    match &delivered.proof {
        // Proven across a network with nothing to look it up by: not something to vouch for now.
        None if matches!(delivered.trust.as_str(), "lan-verified" | "wan-verified" | "person-verified") => {
            Err("this machine has no record of which computer sent that message, so it can't tell that the sender is still trusted".to_string())
        }
        None => Ok(()),
        Some(SenderProof::Lan { install, person, agent, key }) => {
            let classified = classify(state, install).await;
            if matches!(verdict(classified.state, Surface::Jekt), Verdict::Refuse(_)) {
                let why = if classified.why.is_empty() { "it is not paired with this one, nor on your account".to_string() } else { classified.why };
                return Err(format!("the computer that sent that message is no longer trusted here: {why}"));
            }
            let persons_now = classified.pairing.filter(|_| classified.state == PeerState::PairedPerson).map(|p| p.person_id);
            if persons_now != *person {
                return Err("the computer that sent that message is paired differently now than when it arrived".to_string());
            }
            let Some(key) = key else {
                // Proven when it arrived, with no key on record to compare: not something to vouch for now.
                return match delivered.trust.as_str() {
                    "lan-verified" | "person-verified" => Err("this machine has no record of the key that message was signed with, so it can't tell that the sender is still trusted".to_string()),
                    _ => Ok(()),
                };
            };
            match held_key(state, install, person.is_some(), agent).map_err(|e| unreadable(&e))? {
                Some(now) if now == *key => Ok(()),
                _ => Err("the key that message was signed with is no longer the one this machine holds for its sender".to_string()),
            }
        }
        Some(SenderProof::Wan { install, agent, channel, key_fp, pinned }) => {
            if revoked(wan, install)? {
                return Err("the computer that sent that message has been revoked since".to_string());
            }
            let Some(wan) = wan else { return Err(unreadable("no identity store")) };
            if wan.revoked_key_exists(install, agent, channel, key_fp).map_err(|e| unreadable(&e.to_string()))? {
                return Err("the key that message was signed with has been revoked since".to_string());
            }
            match wan.agent_instance_pin_get(agent, channel).map_err(|e| unreadable(&e.to_string()))? {
                Some(pin) if pin.instance_id != *install => Err("that sender's name is pinned to another computer since".to_string()),
                None if *pinned => Err("the pin that message's sender was accepted under has been removed since".to_string()),
                _ => Ok(()),
            }
        }
        Some(SenderProof::Here { uid }) => match state.mstore.agent_def_get(uid).map_err(|e| unreadable(&e.to_string()))? {
            Some(_) => Ok(()),
            None => Err("the agent that sent that message has been deleted since".to_string()),
        },
    }
}

#[cfg(test)]
#[path = "jekt_standing_tests.rs"]
mod tests;

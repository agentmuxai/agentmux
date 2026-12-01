// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The destination's operations for a move of an agent to this computer (SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER section 6.2,
//! step D of the build): `agent.move.preflight`, `.offer`, `.chunk`, `.status` and `.abort`. Each is a write operation, so
//! the transport has already required a LAN-verified caller whose install this computer trusts.
//!
//! - **Preflight** answers with this install's box key and what the asker needs to know, signed by this install's key for
//!   this asker and this nonce: LAN answers carry no signature of their own, and the asker seals the move's key only to a
//!   key that verifies.
//! - **Offer** carries the source's signed summary. It is verified against the install key the caller's certificate names,
//!   the sealed content key is checked to open here, the uid and name are checked against the agents here and on the other
//!   computers, and the move is filed in the staging area **awaiting the person's decision**: no chunk is taken before it
//!   is allowed.
//! - **Chunk, status, abort** are accepted only from the source and requester that made the offer. Only `chunk` takes a
//!   large body.
//!
//! The person's decision is `move_consent`. Registering the agent from a staged archive arrives in the next step.

use base64::Engine;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{AppState, RemoteCaller, RemoteRefusal, RemoteResult};
use crate::backend::agent_move::seal::{ContentKey, MoveBinding};
use crate::backend::agent_move::signed::{OfferSummary, PreflightAnswer, SignedOffer};
use crate::backend::agent_move::staging::{Consent, Counterpart, Offer, StageError, Staging, Status};

/// The largest `agent.move.chunk` body: one 256 KiB sealed chunk as base64, with the envelope around it.
pub(super) const MAX_CHUNK_PARAMS: usize = 400 * 1024;
/// How old an offer may be when it arrives.
const OFFER_MAX_AGE_MS: i64 = 10 * 60 * 1000;
const STD: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

fn parse<T: serde::de::DeserializeOwned>(op: &str, params: Value) -> Result<T, RemoteRefusal> {
    serde_json::from_value(params).map_err(|e| RemoteRefusal::new("bad_params", format!("{op}: {e}")))
}

fn staging(state: &AppState) -> Result<&Staging, RemoteRefusal> {
    state.move_staging.as_deref().ok_or_else(|| RemoteRefusal::new("not_available", "this AgentMux has no staging area for incoming agents"))
}

/// The caller as the staging area knows it: the install its certificate names and the agent whose key signed the request.
fn counterpart(caller: &RemoteCaller) -> Result<Counterpart, RemoteRefusal> {
    if caller.instance_id.is_empty() || !caller.install_trusted {
        return Err(RemoteRefusal::new("needs_certificate", "an agent move is taken only from a trusted install that showed a certificate"));
    }
    Ok(Counterpart { source_install: caller.instance_id.clone(), requester: caller.slug.clone() })
}

fn refuse(e: StageError) -> RemoteRefusal {
    let code = match e {
        StageError::Busy(_) => "busy",
        StageError::NotYours | StageError::Unknown => "unknown_move",
        StageError::NotAllowed(_) => "not_allowed",
        StageError::WrongState(_) | StageError::WrongAttempt { .. } | StageError::Incomplete { .. } => "wrong_state",
        StageError::Expired => "expired",
        StageError::BadOffer(_) | StageError::BadChunk(_) | StageError::ChunkConflict(_) => "bad_params",
        StageError::Io(_) => "failed",
    };
    RemoteRefusal::new(code, e.to_string())
}

/// This install: its id, its keys.
fn me(state: &AppState) -> Result<crate::backend::storage::wan_identity::WanInstance, RemoteRefusal> {
    let wan = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global).ok_or_else(|| RemoteRefusal::failed("this install has no identity yet"))?;
    wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).map_err(|e| RemoteRefusal::failed(e.to_string()))
}

/// The public key of the install the caller's certificate names. The certificate must be one this computer holds for the
/// caller's agent, name the same install the request was admitted under, and verify down to its own key.
fn source_key(state: &AppState, caller: &RemoteCaller) -> Result<[u8; 32], RemoteRefusal> {
    let bad = || RemoteRefusal::new("needs_certificate", "the caller's install key could not be established");
    let cert = state.lan_discovery.cached_lan_cert(&caller.slug).ok_or_else(bad)?;
    if cert.instance_id != caller.instance_id || cert.check_chain().is_none() {
        return Err(bad());
    }
    agentmux_common::jekt_sign::decode_public_key_b64(&cert.instance_pubkey).ok_or_else(bad)
}

fn status_json(status: &Status) -> Value {
    json!({
        "state": status.state,
        "consent": status.consent,
        "attempt": status.attempt,
        "total_chunks": status.total_chunks,
        "received": status.received,
        "missing": status.missing,
    })
}

#[derive(Deserialize)]
struct PreflightReq {
    nonce: String,
}

pub(super) async fn preflight(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    let req: PreflightReq = parse("agent.move.preflight", params)?;
    let who = counterpart(caller)?;
    staging(state)?;
    let me = me(state)?;
    let box_key = crate::backend::jekt_seal::box_public(&me.private_key).ok_or_else(|| RemoteRefusal::failed("this install's box key could not be made"))?;
    // What the asker may know of this computer: its version, and that a person here decides (no standing setting yet).
    let facts = json!({ "version": state.version, "accepts_without_asking": false }).to_string();
    let answer = PreflightAnswer::sign(&me.private_key, &me.instance_id, &who.source_install, &req.nonce, &box_key, &facts).map_err(|e| RemoteRefusal::new("bad_params", e.to_string()))?;
    serde_json::to_value(answer).map_err(|e| RemoteRefusal::failed(e.to_string()))
}

#[derive(Deserialize)]
struct OfferReq {
    offer: SignedOffer,
}

/// Why an offer for this uid and name is refused here: an agent with this id lives here, the name is taken, or another
/// computer on the network hosts an agent of that name.
fn clash(state: &AppState, summary: &OfferSummary, source_install: &str) -> Option<String> {
    if state.mstore.agent_def_get(&summary.agent_uid).ok().flatten().is_some() {
        return Some(format!("an agent with this id already lives here; {} is not moved over it", summary.agent_name));
    }
    if !crate::server::agent_handlers::name_available(&state.mstore, &summary.agent_name) {
        return Some(format!("the name {} is already taken here", summary.agent_name));
    }
    let name = summary.agent_name.to_lowercase();
    let elsewhere = state.lan_discovery.get_instances().into_iter().any(|i| i.install_id != source_install && i.agents.iter().any(|a| a.to_lowercase() == name));
    elsewhere.then(|| format!("another computer on the network already hosts an agent named {}", summary.agent_name))
}

pub(super) async fn offer(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    let req: OfferReq = parse("agent.move.offer", params)?;
    let who = counterpart(caller)?;
    let staging = staging(state)?;
    let me = me(state)?;
    let now = agentmux_common::time::now_ms();
    let summary = req.offer.verify(&source_key(state, caller)?, &me.instance_id, now, OFFER_MAX_AGE_MS).map_err(|e| RemoteRefusal::new("bad_offer", e.to_string()))?;
    if summary.source_install != who.source_install {
        return Err(RemoteRefusal::new("bad_offer", "the offer is signed for another source than the one asking"));
    }
    // The move belongs to the agent that signs its operations. An offer an agent of the same install picked up cannot be
    // filed as that agent's own: the source named who sends it.
    if !summary.operator.eq_ignore_ascii_case(&who.requester) {
        return Err(RemoteRefusal::new("bad_offer", "the offer names another agent to send this move"));
    }
    // The content key must open here, for this move and attempt: an offer that cannot be received is refused now.
    let binding = MoveBinding::new(&summary.move_id, summary.attempt, &summary.manifest_hash, &summary.source_install, &summary.dest_install, summary.total_chunks)
        .map_err(|e| RemoteRefusal::new("bad_offer", e.to_string()))?;
    ContentKey::open_sealed(&summary.sealed_key, &binding, &me.public_key, &me.private_key).map_err(|_| RemoteRefusal::new("bad_offer", "the content key is not sealed to this computer"))?;
    if let Some(why) = clash(state, &summary, &who.source_install) {
        return Err(RemoteRefusal::new("name_clash", why));
    }
    let filed = Offer {
        move_id: summary.move_id.clone(),
        attempt: summary.attempt,
        counterpart: who.clone(),
        manifest_hash: summary.manifest_hash.clone(),
        total_chunks: summary.total_chunks,
        total_bytes: summary.total_bytes,
        summary: req.offer.summary.clone(),
    };
    staging.offer(&filed, now).map_err(refuse)?;
    // The person decides: nothing is taken until the countdown of this request ends unvetoed. An offer sent again for a
    // move that was already allowed is not asked about twice, and a failure to ask never touches such a move; a move
    // still waiting with no request to wait for is ended.
    if staging.status(&summary.move_id, &who).map_err(refuse)?.consent == Consent::Pending {
        if let Err(refusal) = super::move_consent::ask(state, caller, &who, &summary).await {
            let _ = staging.abort(&summary.move_id, &who);
            return Err(refusal);
        }
    }
    let st = staging.status(&summary.move_id, &who).map_err(refuse)?;
    Ok(json!({ "move_id": summary.move_id, "status": "pending", "move": status_json(&st) }))
}

#[derive(Deserialize)]
struct ChunkReq {
    move_id: String,
    attempt: u32,
    index: u64,
    bytes: String,
}

pub(super) async fn chunk(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    let req: ChunkReq = parse("agent.move.chunk", params)?;
    let who = counterpart(caller)?;
    let sealed = STD.decode(&req.bytes).map_err(|_| RemoteRefusal::new("bad_params", "the chunk is not base64"))?;
    let staging = staging(state)?;
    super::move_consent::reconcile(staging, &req.move_id, &who);
    let st = staging.put_chunk(&req.move_id, &who, req.attempt, req.index, &sealed, agentmux_common::time::now_ms()).map_err(refuse)?;
    Ok(status_json(&st))
}

#[derive(Deserialize)]
struct MoveReq {
    move_id: String,
}

pub(super) async fn status(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    let req: MoveReq = parse("agent.move.status", params)?;
    let who = counterpart(caller)?;
    let staging = staging(state)?;
    super::move_consent::reconcile(staging, &req.move_id, &who);
    let st = staging.status(&req.move_id, &who).map_err(refuse)?;
    Ok(status_json(&st))
}

pub(super) async fn abort(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    let req: MoveReq = parse("agent.move.abort", params)?;
    let who = counterpart(caller)?;
    staging(state)?.abort(&req.move_id, &who).map_err(refuse)?;
    Ok(json!({ "move_id": req.move_id, "aborted": true }))
}

#[cfg(test)]
#[path = "move_ops_tests.rs"]
mod tests;

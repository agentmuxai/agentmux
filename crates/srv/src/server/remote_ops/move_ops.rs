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
//! - **Commit** opens the staged chunks into the archive, checks it against what the source signed (`import::moved`), and
//!   registers the agent here, stopped, with its memory and history. It answers `registered`, and answers the same again
//!   when asked again, so a source that lost the answer can ask.
//!
//! The person's decision is `move_consent`.

use base64::Engine;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{AppState, RemoteCaller, RemoteRefusal, RemoteResult};
use crate::backend::agent_move::seal::{ContentKey, MoveBinding, Opener};
use crate::backend::agent_move::signed::{OfferSummary, PreflightAnswer, SignedOffer};
use crate::backend::agent_move::staging::{Consent, Counterpart, MoveState, Offer, StageError, Staging, Status};
use crate::server::app_api::agent_spawn::import::moved::{self, Expect, Why};
use crate::server::app_api::agent_spawn::import::runtime;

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
pub(super) fn source_key(state: &AppState, caller: &RemoteCaller) -> Result<[u8; 32], RemoteRefusal> {
    let bad = || RemoteRefusal::new("needs_certificate", "the caller's install key could not be established");
    let cert = state.lan_discovery.cached_lan_cert(&caller.slug).ok_or_else(bad)?;
    if cert.instance_id != caller.instance_id || cert.check_chain().is_none() {
        return Err(bad());
    }
    agentmux_common::jekt_sign::decode_public_key_b64(&cert.instance_pubkey).ok_or_else(bad)
}

/// Who a row of a move names: the agent that signs it, or, for a move that its computer signs for, the one who asked there, as the offer says.
fn by(caller: &RemoteCaller, summary: &OfferSummary) -> String {
    if !crate::backend::lan::swarm_broadcast::is_sender_id(&caller.slug) {
        return caller.slug.clone();
    }
    if summary.asker_kind == "person" { format!("a person at {}", caller.machine) } else { format!("{}@{}", summary.requester, caller.machine) }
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
    let facts = json!({ "version": state.version, "accepts_without_asking": false, "capacity": super::move_capacity::measure(state).facts() }).to_string();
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

/// An offer that is refused is a row too: who sent it and why it was not taken. A refusal after the offer verified is under the
/// move id and names the agent, so it reads next to the source rows; one before it has no move to name, so its id is its own.
pub(super) async fn offer(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    let mut verified = None;
    let answer = receive(state, caller, params, &mut verified).await;
    if let Err(refusal) = &answer {
        let (id, agent, who) = verified.unwrap_or_else(|| (uuid::Uuid::new_v4().to_string(), "(an agent on its way)".to_string(), caller.actor()));
        super::move_audit::row(state, "refused", &who, &agent, &id, Some(&refusal.message), &format!("an offer from {}", caller.machine));
    }
    answer
}

/// `verified` is set to the move id, the agent's name and who the row names once the offer has verified, for the row of a refusal after that.
async fn receive(state: &AppState, caller: &RemoteCaller, params: Value, verified: &mut Option<(String, String, String)>) -> RemoteResult {
    let req: OfferReq = parse("agent.move.offer", params)?;
    let who = counterpart(caller)?;
    let staging = staging(state)?;
    let me = me(state)?;
    let now = agentmux_common::time::now_ms();
    let summary = req.offer.verify(&source_key(state, caller)?, &me.instance_id, now, OFFER_MAX_AGE_MS).map_err(|e| RemoteRefusal::new("bad_offer", e.to_string()))?;
    if summary.source_install != who.source_install {
        return Err(RemoteRefusal::new("bad_offer", "the offer is signed for another source than the one asking"));
    }
    let shown = if crate::backend::lan::swarm_broadcast::is_sender_id(&caller.slug) { by(caller, &summary) } else { caller.actor() };
    *verified = Some((summary.move_id.clone(), summary.agent_name.clone(), shown));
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
    // What this computer has to hold it: refused now, with the numbers, before anything is sent.
    if let Some(why) = super::move_capacity::shortfall(&super::move_capacity::measure(state), summary.total_bytes) {
        return Err(RemoteRefusal::new("no_capacity", why));
    }
    // What a paid route the offer names comes to here, judged once: it is what the person is shown, and the commit keeps the route
    // only if it still comes to exactly this.
    // The agent's harness must be, or be installable, here: said to the person deciding, or the offer is refused before they are asked.
    // Where it would run here: a name that is not one of the two is not an offer this computer can read, and a container is asked of the
    // container runtime now, so the person is not asked about a move this computer cannot take.
    if !matches!(summary.runtime.as_str(), runtime::NATIVE | runtime::CONTAINER) {
        return Err(RemoteRefusal::new("bad_offer", format!("the offer says the agent runs {:?}: native or container", summary.runtime)));
    }
    let at = runtime::Where::decide(state, summary.runtime == runtime::CONTAINER).await;
    if let Some(why) = at.blockers(&summary.harness).into_iter().next() {
        return Err(RemoteRefusal::new("no_runtime", format!("{} cannot run here: {why}", summary.agent_name)));
    }
    // A container brings its own CLI in its image; the harness on this computer is only asked of a native agent.
    let harness = if at.container {
        super::move_harness::HarnessCall::Fine
    } else {
        match super::move_harness::harness_call(&summary.harness).await {
            super::move_harness::HarnessCall::Unavailable(why) => return Err(RemoteRefusal::new("no_harness", format!("{} cannot run here: {why}", summary.agent_name))),
            other => other,
        }
    };
    let route = moved::route_call(state, summary.route.as_ref());
    let filed = Offer {
        move_id: summary.move_id.clone(),
        attempt: summary.attempt,
        counterpart: who.clone(),
        manifest_hash: summary.manifest_hash.clone(),
        total_chunks: summary.total_chunks,
        total_bytes: summary.total_bytes,
        summary: req.offer.summary.clone(),
        route_shown: route.shown(),
    };
    let clearing = state.clone();
    tokio::task::spawn_blocking(move || end_stale_commits(&clearing, now)).await.map_err(|e| RemoteRefusal::failed(e.to_string()))?;
    staging.offer(&filed, now).map_err(refuse)?;
    // The person decides: nothing is taken until the countdown of this request ends unvetoed. An offer sent again for a
    // move that was already allowed is not asked about twice, and a failure to ask never touches such a move; a move
    // still waiting with no request to wait for is ended.
    if staging.status(&summary.move_id, &who).map_err(refuse)?.consent == Consent::Pending {
        if let Err(refusal) = super::move_consent::ask(state, caller, &who, &summary, &route, &harness).await {
            let _ = staging.abort(&summary.move_id, &who);
            return Err(refusal);
        }
    }
    let st = staging.status(&summary.move_id, &who).map_err(refuse)?;
    super::move_audit::row(state, "received", &by(caller, &summary), &summary.agent_name, &summary.move_id, None, &format!("from {}: {}, asked by {} ({}), waits for the person here", caller.machine, super::move_audit::size_text(summary.total_bytes), summary.requester, summary.asker_kind));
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
    // Not which are missing: there is an answer for every chunk, each is kept for a while, and the list is as long as the
    // archive. `agent.move.status` has it.
    Ok(json!({ "state": st.state, "attempt": st.attempt, "total_chunks": st.total_chunks, "received": st.received }))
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
    let staging = staging(state)?;
    staging.abort(&req.move_id, &who).map_err(refuse)?;
    // Which agent it was and who had asked for the move, from the offer on file.
    let offer = staging.summary_of(&req.move_id, &who).ok().and_then(|offer| serde_json::from_str::<OfferSummary>(&offer).ok());
    let (agent, asked) = offer.map_or_else(|| ("(an agent on its way)".to_string(), String::new()), |o| (o.agent_name, format!("; {} ({}) had asked for it", o.requester, o.asker_kind)));
    super::move_audit::row(state, "aborted", &caller.actor(), &agent, &req.move_id, None, &format!("the move was ended by {}{asked}", caller.machine));
    Ok(json!({ "move_id": req.move_id, "aborted": true }))
}

#[derive(Deserialize)]
struct CommitReq {
    move_id: String,
    attempt: u32,
    /// Who the row of the registration names ([`by`]); never read from the request.
    #[serde(skip)]
    by: String,
}

/// The agent's LAN key here (made when there is none): the key peers will see it sign with from now on, which the source
/// names in its statement that the name moved.
fn lan_key_of(state: &AppState, slug: &str) -> String {
    state.mstore.agent_lan_key_ensure(slug).map(|k| k.public_key).unwrap_or_default()
}

fn registered(state: &AppState, def: &crate::backend::storage::AgentDefinition, warnings: &[String]) -> Value {
    json!({ "status": "registered", "agent": { "uid": def.id, "name": def.name, "slug": def.slug }, "lan_key": lan_key_of(state, &def.slug), "warnings": warnings })
}

/// The chunks, opened and put together as one file at `path`: the archive the source wrote. Anything that does not open
/// under the move's key, or does not add up to the offered size, is not an archive of this move.
fn assemble(staging: &Staging, who: &Counterpart, summary: &OfferSummary, opener: &Opener, path: &std::path::Path) -> Result<(), Assembly> {
    use std::io::Write;
    let local = |e: &dyn std::fmt::Display| Assembly::Local(e.to_string());
    let mut out = std::io::BufWriter::new(std::fs::File::create(path).map_err(|e| local(&e))?);
    let mut total = 0u64;
    for index in 0..summary.total_chunks {
        let sealed = staging.read_chunk(&summary.move_id, who, index).map_err(|e| local(&e))?;
        let plain = opener.open(index, &sealed).map_err(|e| Assembly::NotThisMove(format!("chunk {index} does not open: {e}")))?;
        total += plain.len() as u64;
        out.write_all(&plain).map_err(|e| local(&e))?;
    }
    out.flush().map_err(|e| local(&e))?;
    if total != summary.total_bytes {
        return Err(Assembly::NotThisMove(format!("the chunks add up to {total} bytes, not the {} that were offered", summary.total_bytes)));
    }
    Ok(())
}

/// Why the chunks did not become the archive: they are not this move's (the move is over), or this computer could not
/// read or write a file (the move stays staged to be tried again).
enum Assembly {
    NotThisMove(String),
    Local(String),
}

/// The moves being committed here now: a second commit of a move that is being committed is refused, so two calls never
/// share the opened archive or place the agent twice.
fn committing() -> std::sync::MutexGuard<'static, std::collections::HashSet<String>> {
    static ACTIVE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
    ACTIVE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

struct CommitClaim(String);

impl CommitClaim {
    fn take(move_id: &str) -> Result<Self, RemoteRefusal> {
        if committing().insert(move_id.to_string()) {
            Ok(Self(move_id.to_string()))
        } else {
            Err(RemoteRefusal::new("busy", "this move is being committed already; ask again for its answer in a moment"))
        }
    }
}

impl Drop for CommitClaim {
    fn drop(&mut self) {
        committing().remove(&self.0);
    }
}

/// The opened archive never outlives the commit, whatever the outcome.
struct Scratch<'a>(&'a std::path::Path);

impl Drop for Scratch<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0);
    }
}

/// A commit that was cut short and is never asked for again (the source brought the agent back, or is gone) would hold
/// the source's place here for good: after the staging time, what it placed is taken back and the move is ended.
fn end_stale_commits(state: &AppState, now_ms: i64) {
    let Ok(staging) = staging(state) else { return };
    for (move_id, who, summary) in staging.stale_commits(now_ms) {
        // A commit running now is not cut short.
        let Ok(_claim) = CommitClaim::take(&move_id) else { continue };
        let ended = serde_json::from_str::<OfferSummary>(&summary).map_err(|e| e.to_string()).and_then(|summary| {
            // The agent was made: the commit finished and only its record was not written.
            if agent_here(state, &summary.agent_uid)?.is_some() {
                return staging.mark_committed(&move_id, &who).map_err(|e| e.to_string());
            }
            take_back(state, staging, &who, &summary)?;
            staging.abandon_commit(&move_id, &who).map_err(|e| e.to_string())
        });
        if let Err(error) = ended {
            tracing::warn!(move_id = %move_id, %error, "agent move: a commit cut short long ago could not be ended");
        }
    }
}

/// The agent of `uid` on this computer. A read that fails is an error, never "there is none": on "none", what a commit
/// placed is taken back, which would remove the conversations of an agent that is here.
fn agent_here(state: &AppState, uid: &str) -> Result<Option<crate::backend::storage::AgentDefinition>, String> {
    state.mstore.agent_def_get_strict(uid).map_err(|e| format!("whether the agent is here could not be read, so nothing was touched: {e}"))
}

/// Removes what an unfinished commit placed, which its archive names.
fn take_back(state: &AppState, staging: &Staging, who: &Counterpart, summary: &OfferSummary) -> Result<(), String> {
    let me = me(state).map_err(|e| e.message)?;
    let binding = MoveBinding::new(&summary.move_id, summary.attempt, &summary.manifest_hash, &summary.source_install, &summary.dest_install, summary.total_chunks)
        .map_err(|e| e.to_string())?;
    let key = ContentKey::open_sealed(&summary.sealed_key, &binding, &me.public_key, &me.private_key).map_err(|_| "the content key does not open here".to_string())?;
    let scratch = staging.scratch_file(&summary.move_id, who).map_err(|e| e.to_string())?;
    let _scratch = Scratch(&scratch);
    match assemble(staging, who, summary, &Opener::new(key, binding), &scratch) {
        Ok(()) => moved::undo_partial(state, &scratch),
        Err(Assembly::NotThisMove(why) | Assembly::Local(why)) => return Err(why),
    }
    Ok(())
}

/// The commit, on a blocking thread: it reads and writes files.
fn commit_blocking(state: &AppState, who: &Counterpart, req: &CommitReq, was: MoveState, summary: &OfferSummary, keys: ([u8; 32], [u8; 32], [u8; 32]), at: &runtime::Where) -> Result<Value, RemoteRefusal> {
    let (source_public, my_public, my_private) = keys;
    let staging = staging(state)?;
    let binding = MoveBinding::new(&summary.move_id, summary.attempt, &summary.manifest_hash, &summary.source_install, &summary.dest_install, summary.total_chunks)
        .map_err(|e| RemoteRefusal::new("bad_offer", e.to_string()))?;
    let key = ContentKey::open_sealed(&summary.sealed_key, &binding, &my_public, &my_private).map_err(|_| RemoteRefusal::new("bad_offer", "the content key does not open here"))?;
    let scratch = staging.scratch_file(&req.move_id, who).map_err(refuse)?;
    let _scratch = Scratch(&scratch);
    let over = |why: String| {
        let _ = staging.abort(&req.move_id, who);
        RemoteRefusal::new("bad_archive", format!("the archive is not the one that was offered, so the move is over: {why}"))
    };
    match assemble(staging, who, summary, &Opener::new(key, binding), &scratch) {
        Ok(()) => {}
        Err(Assembly::NotThisMove(why)) => return Err(over(why)),
        Err(Assembly::Local(why)) => return Err(RemoteRefusal::failed(format!("this computer could not open the archive: {why}"))),
    }
    if was == MoveState::Committing {
        // The commit was begun and not finished (a restart in between), and the agent is not here: what it placed is taken back.
        moved::undo_partial(state, &scratch);
    }
    let shown = staging.route_shown_of(&req.move_id, who).map_err(refuse)?;
    let expect = Expect { manifest_hash: &summary.manifest_hash, source_public, uid: &summary.agent_uid, name: &summary.agent_name, route: summary.route.as_ref(), route_shown: &shown };
    let verified = match moved::verify(state, &scratch, &expect, at) {
        Ok(v) => v,
        Err(Why::NotWhatWasOffered(why)) => return Err(over(why)),
        Err(Why::Blocked(why)) => {
            // A commit that was begun before a restart is not left reserved: the move is staged again, to be tried or ended.
            if was == MoveState::Committing {
                let _ = staging.end_commit_failed(&req.move_id, who);
            }
            return Err(RemoteRefusal::new("blocked", format!("the agent cannot be placed here now: {why}")));
        }
    };
    if was == MoveState::Receiving {
        staging.mark_staged(&req.move_id, who, req.attempt).map_err(refuse)?;
    }
    staging.begin_commit(&req.move_id, who, req.attempt).map_err(refuse)?;
    match moved::place(state, &scratch, verified) {
        Ok(placed) => {
            staging.mark_committed(&req.move_id, who).map_err(refuse)?;
            tracing::info!(uid = %placed.uid, "agent move: registered here");
            super::move_audit::row(state, "registered", &req.by, &placed.name, &req.move_id, None, &format!("from {}: {}, manifest {}", summary.source_install, super::move_audit::size_text(summary.total_bytes), super::move_audit::short(&summary.manifest_hash)));
            // A route whose key is not in this computer's Vault: the person gets the request for it, never a value from the source.
            if let Some(key) = &placed.needs_key {
                super::move_key_request::ask(&state.broker, &placed.uid, &placed.name, key);
            }
            Ok(json!({ "status": "registered", "agent": { "uid": placed.uid, "name": placed.name, "slug": placed.slug }, "lan_key": lan_key_of(state, &placed.slug), "warnings": placed.warnings }))
        }
        Err(why) => {
            let _ = staging.end_commit_failed(&req.move_id, who);
            Err(RemoteRefusal::failed(format!("the agent could not be registered: {why}")))
        }
    }
}

pub(super) async fn commit(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    let req: CommitReq = parse("agent.move.commit", params)?;
    let who = counterpart(caller)?;
    // One commit of a move at a time, from before the state is read.
    let claim = CommitClaim::take(&req.move_id)?;
    let staging = staging(state)?;
    let st = staging.status(&req.move_id, &who).map_err(refuse)?;
    let summary: OfferSummary = serde_json::from_str(&staging.summary_of(&req.move_id, &who).map_err(refuse)?).map_err(|_| RemoteRefusal::failed("the offer on file does not read"))?;
    if st.attempt != req.attempt {
        return Err(refuse(StageError::WrongAttempt { staged: st.attempt }));
    }
    // Asked again after the agent was registered (the answer was lost, or a restart came between): the same answer.
    let def_here = agent_here(state, &summary.agent_uid).map_err(RemoteRefusal::failed)?;
    match (st.state, def_here) {
        (MoveState::Committed, Some(def)) => return Ok(registered(state, &def, &[])),
        (MoveState::Committing, Some(def)) => {
            staging.mark_committed(&req.move_id, &who).map_err(refuse)?;
            return Ok(registered(state, &def, &[]));
        }
        _ => {}
    }
    // Only a move that is allowed, has every chunk and is not over is committed.
    if !matches!(st.state, MoveState::Receiving | MoveState::Staged | MoveState::Committing) {
        return Err(refuse(StageError::WrongState(st.state)));
    }
    if st.consent != Consent::Granted {
        return Err(refuse(StageError::NotAllowed(st.consent)));
    }
    if !st.missing.is_empty() {
        return Err(refuse(StageError::Incomplete { missing: st.missing.len() as u64 }));
    }
    let me = me(state)?;
    let source_public = source_key(state, caller)?;
    let (st2, who2, req2) = (state.clone(), who.clone(), CommitReq { move_id: req.move_id.clone(), attempt: req.attempt, by: by(caller, &summary) });
    let keys = (source_public, me.public_key, me.private_key);
    // The runtime the person decided on, asked again now: Docker may have stopped since.
    let at = runtime::Where::decide(state, summary.runtime == runtime::CONTAINER).await;
    // A quit waits for it, as for any import: a cut one leaves the agent registered and half placed.
    let quit = crate::server::quit_holds::QUIT_HOLDS.hold("agent import");
    let done = tokio::task::spawn_blocking(move || {
        let (_claim, _quit) = (claim, quit);
        commit_blocking(&st2, &who2, &req2, st.state, &summary, keys, &at)
    })
    .await.map_err(|e| RemoteRefusal::failed(e.to_string()))??;
    state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
    Ok(done)
}

#[cfg(test)]
#[path = "move_ops_tests.rs"]
mod tests;

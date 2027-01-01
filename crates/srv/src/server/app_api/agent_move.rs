// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents move` (`POST /api/v1/agent/move`): one agent moved to another computer on the LAN, in one step
//! (SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER sections 5 and 6, step D of the build). This is the source's side; the
//! destination's operations are `remote_ops::move_ops`.
//!
//! In order: **preflight** (the destination answers, signed by its install key for this asker and this nonce, with the box
//! key the move's content key is sealed to); **hand over** (the agent is stopped and marked, and its archive written, by
//! the same export `Agents export` makes); **offer** (signed by this install: the person at the destination decides, and
//! `dry_run` stops before any of this); **transfer** (256 KiB sealed chunks, the destination's bitmap says which are
//! missing); **commit** (the destination registers the agent last and answers `registered`). Only after that answer is the
//! agent marked `moved` here. A move that stops anywhere before it leaves the agent `handed_over`: `resume` continues it as a
//! new attempt, `bring_back` returns it. Who may ask is who may export with a hand-over: the agent's leader, never the agent
//! itself.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::agent_lifecycle::{acting, refuse, Actor, Refusal};
use crate::backend::agent_archive::manifest::CHUNK_BYTES;
use crate::backend::agent_move::seal::{self, ContentKey, MoveBinding, Sealer};
use crate::backend::agent_move::signed::{OfferSummary, PreflightAnswer, RouteRef, SignedOffer};
use crate::registry::Handover;
use crate::server::caller::Caller;
use crate::server::remote_ops::move_audit;
use crate::server::remote_ops::op::{OpStatus, RemoteOpResult};
use crate::server::remote_ops::send;
use crate::server::state::AppState;

#[path = "agent_move_given_up.rs"]
mod given_up;
#[path = "agent_move_pace.rs"]
mod pace;
#[path = "agent_move_progress.rs"]
mod progress;
#[path = "agent_move_signer.rs"]
pub(crate) mod signer;

use signer::{asker, MoveSigner, MoveStep, Signed};

const AUDIT_ACTION: &str = "agent.move";
/// How long the person at the destination has to decide (the countdown is 30 s, doubled with no super agent there).
const CONSENT_WAIT: Duration = Duration::from_secs(5 * 60);
const POLL: Duration = Duration::from_secs(2);
/// Tries for one chunk before the move stops (and can be resumed).
const CHUNK_TRIES: u32 = 3;
/// Questions in a row that may fail while waiting for the person's decision.
const POLL_TRIES: u32 = 3;
const STD: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct MoveRequest {
    /// The agent's id, slug or name (default: the caller's own, which is refused: an agent does not move itself).
    #[serde(default)]
    agent: Option<String>,
    /// The computer, as `Agents list` shows it (`name` or `name/channel`).
    host: String,
    /// Ask the destination and say what would be sent; stop there.
    #[serde(default)]
    dry_run: bool,
    /// Continue a move that stopped after the agent was handed over, as a new attempt.
    #[serde(default)]
    resume: bool,
    /// Where the agent runs on arrival: `native` or `container`. Absent: as it runs now. A change of runtime is never implied;
    /// the person at the destination is shown it.
    #[serde(default)]
    runtime: Option<String>,
}

/// What a move that stopped keeps, so `resume` continues it: the archive that was written and the move's name.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Journal {
    move_id: String,
    attempt: u32,
    host: String,
    file: PathBuf,
    manifest_hash: String,
    /// The install the move was offered to: a resume goes to that one, whatever else answers to the host's name now.
    #[serde(default)]
    dest_install: String,
    contents: Vec<String>,
    /// Where it runs on arrival (`native` or `container`), fixed by the first attempt: a resume offers the same.
    #[serde(default)]
    runtime: String,
    /// Who signed the offer: the other computer takes the next step from no other. None in a journal of an AgentMux before it was kept.
    #[serde(default)]
    signed: Option<Signed>,
}

/// The agents being moved from here now. One move of an agent at a time, from its hand-over to its answer: a second `move` or
/// `resume`, or a `bring_back`, of an agent in this set is refused, so the agent never has two lives and two attempts never race.
fn moving() -> std::sync::MutexGuard<'static, std::collections::HashSet<String>> {
    static ACTIVE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
    ACTIVE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether a move of `uid` is running here now.
pub(crate) fn move_in_flight(uid: &str) -> bool {
    moving().contains(uid)
}

/// Where the move of `uid` that is running here stands, or none when there is no such move.
pub(super) fn move_progress(uid: &str) -> Option<Value> {
    move_in_flight(uid).then(|| progress::told(uid, std::time::Instant::now()))
}

/// Whether any agent is being moved from here now.
pub(super) fn any_in_flight() -> bool {
    !moving().is_empty()
}

struct MoveClaim(String);

impl MoveClaim {
    fn take(uid: &str) -> Result<Self, Refusal> {
        if moving().insert(uid.to_string()) {
            Ok(Self(uid.to_string()))
        } else {
            Err(refuse(StatusCode::CONFLICT, "this agent is being moved right now: ask again when that has finished (Agents move_status says where it stands)"))
        }
    }
}

impl Drop for MoveClaim {
    fn drop(&mut self) {
        progress::forget(&self.0);
        moving().remove(&self.0);
    }
}

fn journals_dir() -> PathBuf {
    crate::backend::base::get_mux_data_dir().join("move-journals")
}

fn journal_path(uid: &str) -> PathBuf {
    journals_dir().join(format!("{uid}.json"))
}

fn read_journal(uid: &str) -> Option<Journal> {
    read_journal_at(&journal_path(uid), &super::agent_move_archive::dir())
}

/// The journal at `path`, its archive looked for in `archives` when it was written in another version's folder.
fn read_journal_at(path: &Path, archives: &Path) -> Option<Journal> {
    let mut journal: Journal = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    journal.file = super::agent_move_archive::rebased(&journal.file, archives);
    Some(journal)
}

/// At a start, removes the archives and journals that no move needs any more. A move needs its journal for as long as its agent
/// is still handed over by that move (the manifest the mark names is the journal's, or the mark cannot be read), whether or not
/// the archive file is still there: the journal is what makes `bring_back` ask the destination first. It needs its archive
/// while the file exists. A journal whose agent was brought back, moved on or deleted, and any archive no journal names, are
/// removed. Returns how many files were removed. Nothing is removed while a move runs, and a file written after the sweep
/// looked at the folder is not looked at. Nothing is removed either when the shared definitions are not attached (they did
/// not open at this start): the marks live there, so none can be read.
pub(crate) fn sweep_unneeded(mstore: &crate::backend::storage::store::Store) -> usize {
    sweep_in(mstore, &journals_dir(), &super::agent_move_archive::dir(), &|| !moving().is_empty())
}

/// [`sweep_unneeded`] over the named folders; `a_move_runs` says whether any move is running now.
fn sweep_in(mstore: &crate::backend::storage::store::Store, journals: &Path, archives: &Path, a_move_runs: &dyn Fn() -> bool) -> usize {
    if a_move_runs() || mstore.shared_def_registry().is_none() {
        return 0;
    }
    // The archives that are there now: a move that begins after this writes its archive after the list was made.
    let candidates = super::agent_move_archive::files_in(archives);
    let mut keep = std::collections::HashSet::new();
    let mut removed = 0;
    // A journal that can't be read may name any of the archives no other journal does.
    let mut unread = false;
    for entry in std::fs::read_dir(journals).into_iter().flatten().flatten() {
        let path = entry.path();
        let Some(uid) = path.file_stem().and_then(|s| s.to_str()).filter(|_| path.extension().is_some_and(|e| e == "json")) else { continue };
        let Some(journal) = read_journal_at(&path, archives) else {
            tracing::warn!(journal = %path.display(), "move sweep: a journal can't be read, so no unlisted archive is removed");
            unread = true;
            continue;
        };
        // A mark that cannot be read is not "no move needs it": the journal and the archive stay.
        let needed = match mstore.agent_handover_get(uid) {
            Ok(mark) => mark.is_some_and(|m| m.state == Handover::HANDED_OVER && m.manifest_hash == journal.manifest_hash),
            Err(_) => true,
        };
        if needed {
            keep.insert(journal.file);
        } else if move_in_flight(uid) {
            // A move that ends between this look and the last check of `a_move_runs` keeps its archive.
            keep.insert(journal.file);
        } else {
            removed += usize::from(std::fs::remove_file(&journal.file).is_ok()) + usize::from(std::fs::remove_file(&path).is_ok());
        }
    }
    if a_move_runs() || unread {
        return removed;
    }
    removed + super::agent_move_archive::remove_unlisted(&candidates, &keep)
}

fn write_journal(uid: &str, j: &Journal) -> Result<(), String> {
    let path = journal_path(uid);
    std::fs::create_dir_all(path.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
    std::fs::write(path, serde_json::to_vec(j).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

pub(crate) async fn handle_agent_move(State(state): State<AppState>, caller: Option<Extension<Caller>>, Json(req): Json<MoveRequest>) -> Response {
    let caller = caller.map(|Extension(c)| c);
    match to_completion(async move { run(&state, caller.as_ref(), req).await }).await {
        Ok(body) => Json(body).into_response(),
        Err(r) => (r.status, Json(json!({ "error": r.message }))).into_response(),
    }
}

/// `work` as a task of its own, only waited for here. A move outlasts the callers that ask for it (the Agents tool gives
/// up after 400 s), and a request dropped with its connection would drop the move halfway: the agent stopped and handed
/// over, arriving nowhere.
async fn to_completion<F>(work: F) -> Result<Value, Refusal>
where
    F: std::future::Future<Output = Result<Value, Refusal>> + Send + 'static,
{
    tokio::spawn(work).await.unwrap_or_else(|e| Err(internal(format!("the move's task failed: {e}"))))
}

fn audit(state: &AppState, actor: &Actor, target: &str, ok: bool, error: Option<&str>, note: &str) {
    let request_id = uuid::Uuid::new_v4().to_string();
    let block_id = state.reactive_handler.block_for_uid(actor.uid()).unwrap_or_default();
    let reason = actor.audit_note(note);
    state.reactive_handler.log_fleet_action_audit(Some(actor.audit_source()), target, &block_id, AUDIT_ACTION, ok, error, &request_id, Some(&reason));
}

async fn run(state: &AppState, caller: Option<&Caller>, req: MoveRequest) -> Result<Value, Refusal> {
    let actor = acting(state, caller, "move", req.agent.as_deref())?;
    let named = req.agent.clone().unwrap_or_else(|| actor.uid().to_string());
    match move_agent(state, &actor, &req).await {
        Ok(body) => {
            audit(state, &actor, &named, true, None, &format!("to {}: {}", req.host.trim(), body["status"].as_str().unwrap_or("")));
            Ok(body)
        }
        Err(r) => {
            audit(state, &actor, &named, false, Some(&r.message), "stopped");
            Err(r)
        }
    }
}

/// Before `bring_back` clears the mark of an agent whose move stopped: the destination is asked to end that move, because it may
/// have registered the agent with only its answer lost, and the agent would then live in both places. The agent comes back
/// only when the destination says the move is ended (it holds nothing of it any more) or when `force` says it is not there; a
/// destination that cannot be reached, or that already placed the agent, keeps it handed over. The kept archive is removed.
pub(super) async fn release_kept_move(state: &AppState, actor: &Actor, req: &super::agent_handover::HandoverRequest) -> Result<(), Refusal> {
    let target = super::agent_handover::target_for(state, actor, req.agent.as_deref(), "bring_back")?;
    if move_in_flight(&target.id) {
        return Err(refuse(StatusCode::CONFLICT, format!("{} is being handed over right now: try again when that has finished.", target.name)));
    }
    let mark = super::agent_handover::current_mark(state, &target)?;
    let handed_over = mark.as_ref().is_some_and(|m| m.state == Handover::HANDED_OVER);
    let Some(journal) = read_journal(&target.id) else {
        // A hand-over to a computer with no record of where the move stands (the record was lost, or an upgrade left it behind): the
        // agent may be running there, so it is not brought back without asking for that to be said on purpose.
        let to = mark.as_ref().filter(|m| handed_over && !req.force).map(|m| m.to.as_str()).filter(|to| !to.is_empty() && *to != "a file");
        if let Some(to) = to {
            return Err(refuse(
                StatusCode::CONFLICT,
                format!("{} was handed over to {to} and there is no record here of where the move stands, so it may be running there: bring_back with force: true only if it is not.", target.name),
            ));
        }
        return Ok(());
    };
    let signer = signer::signer_of_kept(state, actor, &target, &journal);
    if handed_over && req.force {
        // Given up: the other computer is told, now or before the next move there. It listens only to the one that offered the move, who
        // may not lead the agent any more.
        let offered_by = || journal.signed.as_ref().map(|signed| signer::MoveSigner::of_given_up(signed, &target.name));
        if let Some(signer) = signer.ok().or_else(offered_by) {
            given_up::give_up(state, &signer, &target.name, &journal).await;
        }
    } else if handed_over {
        let signer = signer.map_err(|why| refuse(StatusCode::CONFLICT, why.why_not_asked(&target.name, &journal.host)))?;
        let ended = signer.call(state, &journal.host, MoveStep::Abort, json!({ "move_id": journal.move_id }), "the move was stopped and the agent is brought back").await;
        if ended.status != OpStatus::Done {
            return Err(refuse(
                StatusCode::CONFLICT,
                format!(
                    "{} was being moved to {} and that computer did not confirm the move ended (it may have placed the agent already, or could not be reached): Agents move with resume asks again; bring_back with force: true only if it is not there.",
                    target.name, journal.host
                ),
            ));
        }
    }
    // The archive holds the agent's memory and history: it does not stay in the folder it was written to.
    let _ = std::fs::remove_file(&journal.file);
    let _ = std::fs::remove_file(journal_path(&target.id));
    Ok(())
}

fn internal(e: impl std::fmt::Display) -> Refusal {
    refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents move: {e}"))
}

fn unreachable(host: &str, what: &str, e: impl std::fmt::Display) -> Refusal {
    refuse(StatusCode::BAD_GATEWAY, format!("Agents move: {what} on {host} did not work: {e}"))
}

/// The answer of an operation that was done, or why it was not.
fn done(host: &str, what: &str, result: RemoteOpResult) -> Result<Value, Refusal> {
    match result.status {
        OpStatus::Done | OpStatus::Queued => Ok(result.result),
        OpStatus::PendingVeto => Ok(result.result),
        OpStatus::Refused | OpStatus::Failed => {
            let why = result
                .result
                .get("message")
                .or_else(|| result.result.get("error"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .or(result.refused_reason)
                .unwrap_or_else(|| "refused".to_string());
            Err(unreachable(host, what, why))
        }
    }
}

/// This install's keys.
fn my_install(state: &AppState) -> Result<crate::backend::storage::wan_identity::WanInstance, Refusal> {
    let wan = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global).ok_or_else(|| internal("this install has no identity yet"))?;
    wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).map_err(internal)
}

/// The destination install's public key, proved by a certificate one of its agents holds: the chain must verify and the
/// install id the certificate names must be the one the peer advertises (an id is derived from its key).
async fn destination_key(state: &AppState, peer: &crate::backend::lan::discovery::LanInstance) -> Result<[u8; 32], Refusal> {
    if peer.install_id.is_empty() {
        return Err(refuse(StatusCode::BAD_GATEWAY, "that computer does not say which install it is, so its key cannot be checked; it needs a newer AgentMux"));
    }
    for name in peer.agents.iter().take(8) {
        state.lan_discovery.find_agent_lan_pubkey_asking_again(name, &state.local_http_client).await;
        let Some(cert) = state.lan_discovery.cached_lan_cert(name) else { continue };
        if cert.instance_id == peer.install_id && cert.check_chain().is_some() {
            if let Some(key) = agentmux_common::jekt_sign::decode_public_key_b64(&cert.instance_pubkey) {
                return Ok(key);
            }
        }
    }
    Err(refuse(StatusCode::BAD_GATEWAY, "no agent on that computer showed a certificate that proves its install key, so nothing can be sealed to it"))
}

/// What the destination said about itself, checked.
struct Destination {
    install_id: String,
    public: [u8; 32],
    box_key: [u8; 32],
    facts: Value,
}

async fn preflight(state: &AppState, signer: &MoveSigner, host: &str, peer: &crate::backend::lan::discovery::LanInstance, me: &str) -> Result<Destination, Refusal> {
    let public = destination_key(state, peer).await?;
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let answer = done(host, "the preflight", signer.call(state, host, MoveStep::Preflight, json!({ "nonce": nonce }), "move an agent here").await)?;
    let answer: PreflightAnswer = serde_json::from_value(answer).map_err(|e| unreachable(host, "the preflight answer", e))?;
    if answer.dest_install != peer.install_id {
        return Err(unreachable(host, "the preflight", "it answered for another install than the one it advertises"));
    }
    let box_key = answer.verify(&public, me, &nonce).map_err(|e| unreachable(host, "the preflight answer", e))?;
    let facts = serde_json::from_str(&answer.facts).unwrap_or(Value::Null);
    Ok(Destination { install_id: answer.dest_install, public, box_key, facts })
}

fn chunk_count(bytes: u64) -> u64 {
    bytes.div_ceil(CHUNK_BYTES).max(1)
}

/// The consent the person at the destination gives, or why not. Polled: the destination answers at once and the
/// countdown runs there.
async fn await_consent(state: &AppState, tell: &Tell<'_>, host: &str, agent: &str, move_id: &str) -> Result<(), Wait> {
    let deadline = tokio::time::Instant::now() + CONSENT_WAIT;
    let mut failed_polls = 0;
    loop {
        match done(host, "the question where the move stands", tell.signer.call(state, host, MoveStep::Status, json!({ "move_id": move_id }), "move an agent here").await) {
            Ok(st) => {
                failed_polls = 0;
                match (st["consent"].as_str(), st["state"].as_str()) {
                    (Some("granted"), _) => {
                        move_audit::row(state, "accepted", tell.source, agent, move_id, None, &format!("the person at {host} allowed it"));
                        return Ok(());
                    }
                    (Some("refused"), _) | (_, Some("aborted")) => {
                        let why = format!("the person at {host} did not allow the move");
                        move_audit::row(state, "refused", tell.source, agent, move_id, Some(&why), host);
                        return Err(Wait::Declined(refuse(StatusCode::CONFLICT, why)));
                    }
                    _ => {}
                }
            }
            // One poll that did not get through is not an answer: the destination still holds the offer. Several in a row
            // stop the move, resumable.
            Err(e) => {
                failed_polls += 1;
                if failed_polls >= POLL_TRIES {
                    return Err(Wait::Failed(e));
                }
            }
        }
        if tokio::time::Instant::now() >= deadline {
            let ended = tell.signer.call(state, host, MoveStep::Abort, json!({ "move_id": move_id }), "the move was not decided in time").await;
            if ended.status != OpStatus::Done {
                given_up::note(tell.signer, agent, tell.dest_install, move_id);
            }
            let why = format!("nobody at {host} decided on the move in time; it was withdrawn");
            move_audit::row(state, "refused", tell.source, agent, move_id, Some(&why), host);
            return Err(Wait::Declined(refuse(StatusCode::REQUEST_TIMEOUT, why)));
        }
        tokio::time::sleep(POLL).await;
    }
}

/// Why the wait for the person's decision ended without it: they (or the clock) said no, so the agent is returned; or the
/// destination could not be reached, so the move is kept to be resumed.
enum Wait {
    Declined(Refusal),
    Failed(Refusal),
}

/// Sends every chunk the destination is missing, one at a time, each tried a few times.
async fn transfer(state: &AppState, tell: &Tell<'_>, host: &str, target: &crate::backend::storage::AgentDefinition, journal: &Journal, sealer: &mut Sealer, missing: Vec<u64>) -> Result<(), Refusal> {
    let mut file = std::fs::File::open(&journal.file).map_err(|e| internal(format!("the archive file cannot be read: {e}")))?;
    let total = chunk_count(file.metadata().map_err(internal)?.len());
    let mut buf = vec![0u8; CHUNK_BYTES as usize];
    // A long conversation is thousands of chunks: a set, not a list, says which are still to send.
    let missing: std::collections::HashSet<u64> = missing.into_iter().collect();
    let mut pace = pace::ChunkPace::default();
    let mut there = total.saturating_sub(missing.len() as u64);
    for index in 0..total {
        let filled = read_full(&mut file, &mut buf).map_err(|e| internal(format!("the archive file cannot be read: {e}")))?;
        if !missing.contains(&index) {
            continue;
        }
        let sealed = sealer.seal(index, &buf[..filled]).map_err(|e| internal(format!("a chunk could not be sealed: {e}")))?;
        let params = json!({ "move_id": journal.move_id, "attempt": journal.attempt, "index": index, "bytes": STD.encode(sealed) });
        let mut tried = 0;
        loop {
            tried += 1;
            let now = std::time::Instant::now();
            let wait = pace.wait(now);
            progress::note(&target.id, there, total, wait, now);
            tokio::time::sleep(wait).await;
            pace.sent(std::time::Instant::now());
            match done(host, "a chunk", tell.signer.call(state, host, MoveStep::Chunk, params.clone(), "move an agent here").await) {
                Ok(_) => break,
                Err(e) if tried >= CHUNK_TRIES => return Err(e),
                Err(_) => tokio::time::sleep(POLL).await,
            }
        }
        there += 1;
    }
    progress::note(&target.id, there, total, Duration::ZERO, std::time::Instant::now());
    // A count only: how many of the parts there were had to be sent this time (a resumed move sends what the destination lacks).
    move_audit::row(state, "transferred", tell.source, &target.name, &journal.move_id, None, &format!("to {host}: {} of {total} parts sent", missing.len()));
    Ok(())
}

fn read_full(file: &mut std::fs::File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut at = 0;
    while at < buf.len() {
        match file.read(&mut buf[at..])? {
            0 => break,
            n => at += n,
        }
    }
    Ok(at)
}

fn contents_of(body: &Value) -> Vec<String> {
    let files = body["memory_files"].as_u64().unwrap_or(0);
    let sessions = body["sessions"].as_u64().unwrap_or(0);
    let mut lines = vec![format!("memory: {files} files"), format!("history: {sessions} conversations, carried as it is")];
    // What the export cut or left out is said to the person who decides, and again in the move's answer (`warnings_of`).
    let notes: Vec<&str> = body["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    lines.extend(notes.iter().take(NOTES_NAMED).map(|w| format!("note: {w}")));
    if notes.len() > NOTES_NAMED {
        lines.push(format!("note: and {} more things were cut or left out", notes.len() - NOTES_NAMED));
    }
    lines
}

/// How many of an export's notes the offer and the answer name one by one.
const NOTES_NAMED: usize = 20;

/// The move's warnings: what the export here cut or left out, as the kept offer holds it, then what the destination said.
fn warnings_of(contents: &[String], registered: &Value) -> Vec<Value> {
    let here = contents.iter().filter_map(|line| line.strip_prefix("note: ")).map(|w| json!(w));
    here.chain(registered["warnings"].as_array().into_iter().flatten().cloned()).collect()
}

/// What the history store holds of the agent, said before anything is stopped: how many conversations, how large, and what
/// a move would leave behind (the file carries the newest part of a very long one) or that there is none to carry.
fn history_facts(state: &AppState, target: &crate::backend::storage::AgentDefinition) -> Value {
    history_facts_with_limits(state, target, crate::backend::agent_archive::Limits::default())
}

fn history_facts_with_limits(state: &AppState, target: &crate::backend::storage::AgentDefinition, limits: crate::backend::agent_archive::Limits) -> Value {
    let Some(store) = state.global_transcript_store.as_deref() else {
        return json!({ "conversations": 0, "note": "this computer has no history store, so no conversation would be carried" });
    };
    match crate::backend::bundle_conversation::conversations(store, &target.id) {
        Err(e) => json!({ "conversations": 0, "note": format!("the history store could not be read ({e}), so no conversation would be carried") }),
        Ok(found) if found.is_empty() => json!({ "conversations": 0, "note": "the history store holds no conversation of this agent, so none would be carried" }),
        Ok(found) => {
            let bytes: i64 = found.iter().map(|c| c.size).sum();
            // The builder counts the agent's memory files against the ceiling and keeps the history reserve free, so
            // compare against that same room: near the ceiling the export leaves the oldest part behind, and the
            // dry-run note must not promise that everything is carried.
            // Count the content the builder would write (the mirrored, capped and withheld text), not the original
            // on-disk file sizes, and treat an unreadable memory list as no memory rather than as the whole ceiling.
            let memory_bytes = state
                .id_store
                .agent_native_memory_list_meta(&target.id)
                .map(|rows| {
                    rows.iter()
                        .filter_map(|row| state.id_store.agent_native_memory_read(&target.id, &row.filename).ok().flatten())
                        .map(|content| crate::backend::transcript::withhold::text(&content).len() as u64)
                        .sum::<u64>()
                })
                .unwrap_or(0);
            let room = crate::backend::agent_archive::build::conversation_room(limits, memory_bytes);
            let cap = limits.max_total_bytes as i64;
            let note = if bytes > cap {
                format!(
                    "{} MiB of conversation, more than an archive holds ({} GiB); the newest of it would be carried and the rest left here",
                    bytes >> 20,
                    limits.max_total_bytes >> 30
                )
            } else if bytes > room {
                format!(
                    "{} MiB of conversation; after its {} MiB history reserve and the agent's memory files the archive has room for about {} MiB, so the newest part would be carried and the rest left here",
                    bytes >> 20,
                    crate::backend::agent_archive::build::HISTORY_RESERVE_BYTES >> 20,
                    room.max(0) >> 20
                )
            } else {
                format!("{} MiB of conversation; all of it would be carried, in parts", bytes >> 20)
            };
            json!({ "conversations": found.len(), "bytes": bytes, "note": note })
        }
    }
}

/// What starting a move comes to: the agent was already placed there and the move is finished, or the move goes on with this journal
/// (and whether it is a resumed one).
enum Begun {
    Finished(Value),
    Go(Journal, bool),
}

/// The agent is handed over (stopped, marked, written to a file) for a first move, or the kept move is taken up again for a resume.
async fn begin(state: &AppState, actor: &Actor, req: &MoveRequest, target: &crate::backend::storage::AgentDefinition, host: &str, tell: &Tell<'_>, runtime: &str) -> Result<Begun, Refusal> {
    // The agent is handed over: stopped, marked, and written to a file. A resume reuses the file that was written.
    if req.resume {
        let mark = super::agent_handover::current_mark(state, target)?;
        let mut j = read_journal(&target.id).ok_or_else(|| refuse(StatusCode::CONFLICT, "there is no move of this agent to resume (Agents move_status says where it stands)"))?;
        if !mark.as_ref().is_some_and(|m| m.state == Handover::HANDED_OVER && m.manifest_hash == j.manifest_hash) || !j.host.eq_ignore_ascii_case(host) || !j.file.is_file() {
            return Err(refuse(StatusCode::CONFLICT, "the move that was kept is not this agent's hand-over to that computer any more; bring it back, or move it again"));
        }
        // The runtime the first attempt offered: a resume offers the same, and one that asks for another is refused rather than
        // changed under a move the person at the destination may have decided on already.
        if !j.runtime.is_empty() && req.runtime.is_some() && j.runtime != runtime {
            return Err(refuse(StatusCode::CONFLICT, format!("the move that was kept offers the agent as {}, not {runtime}: resume it as it was offered, or bring it back and move it again", j.runtime)));
        }
        // The same computer, not whichever one answers to its name now: the first may hold the agent already.
        if j.dest_install != tell.dest_install {
            return Err(refuse(StatusCode::CONFLICT, format!("{host} is not the computer this move was offered to (another computer answers to that name now): nothing was changed. Resume once the first one is back, or bring_back asks it to end the move.")));
        }
        // The destination may have registered it already, with only the answer lost.
        let there = tell.signer.call(state, host, MoveStep::Status, json!({ "move_id": j.move_id }), "has the agent arrived").await;
        // Where the destination holds the move as committing or committed, a new attempt would be refused there and the agent may
        // be placed there already: the same attempt is asked to commit again, which recovers a commit that was cut short and
        // answers the same again for one that was done.
        // No answer is not "not there": the attempt stays as it was, so a later resume asks the destination again with it.
        if matches!(there.status, OpStatus::Failed | OpStatus::Queued | OpStatus::PendingVeto) {
            return Err(refuse(StatusCode::BAD_GATEWAY, format!("{host} did not answer where the move stands; nothing was changed: Agents move with resume asks again when it can be reached")));
        }
        let state_there = if there.status == OpStatus::Done { there.result["state"].as_str().map(str::to_string) } else { None };
        if matches!(state_there.as_deref(), Some("committed" | "committing")) {
            let again = done(host, "the commit", tell.signer.call(state, host, MoveStep::Commit, json!({ "move_id": j.move_id, "attempt": j.attempt }), "has the agent arrived").await).map_err(|e| {
                refuse(e.status, format!("{} The agent stays handed over and stopped here: Agents move with resume asks again, and bring_back is refused while it may be live there.", e.message))
            })?;
            if again["status"].as_str() != Some("registered") {
                return Err(refuse(StatusCode::BAD_GATEWAY, "the destination did not answer that the agent is registered; the agent stays handed over here: Agents move with resume asks again"));
            }
            return Ok(Begun::Finished(finish(state, target, host, &j, &again, tell).await?));
        }
        j.attempt += 1;
        Ok(Begun::Go(j, true))
    } else {
        // A first move starts from an agent that is not handed over. One that is (an earlier move stopped, or an export kept
        // it) may already be registered at the destination, so a new move would be refused there and clear the mark: it is
        // continued with `resume`, or returned with `bring_back`, never started again.
        if super::agent_handover::current_mark(state, target)?.is_some_and(|m| m.state == Handover::HANDED_OVER) {
            return Err(refuse(StatusCode::CONFLICT, "this agent is already handed over (an earlier move stopped, or it was exported with a hand-over): Agents move with resume continues that move, Agents bring_back returns the agent here"));
        }
        // A journal left behind by a move that was brought back: its archive holds the agent's memory and history and is removed
        // rather than orphaned by the new journal.
        if let Some(old) = read_journal(&target.id) {
            let _ = std::fs::remove_file(&old.file);
            let _ = std::fs::remove_file(journal_path(&target.id));
        }
        let exported = super::agent_export::run_as(state, actor, super::agent_export::ExportRequest::for_move(&target.id, host)).await?;
        let file = PathBuf::from(exported["path"].as_str().unwrap_or_default());
        let journal = Journal {
            move_id: uuid::Uuid::new_v4().simple().to_string(),
            attempt: 1,
            host: host.to_string(),
            file,
            manifest_hash: exported["manifest_hash"].as_str().unwrap_or_default().to_string(),
            dest_install: tell.dest_install.to_string(),
            contents: contents_of(&exported),
            runtime: runtime.to_string(),
            signed: Some(tell.signer.signed()),
        };
        Ok(Begun::Go(journal, false))
    }
}

/// The harness the agent runs on and the model route it has picked, as the offer tells the destination. An agent with no
/// provider of its own runs on its bundle's (the resolver the launch uses): sending the empty name would drop its route there.
fn offered_harness(state: &AppState, target: &crate::backend::storage::AgentDefinition, saved: Option<crate::backend::model_gateway::launch::Choice>) -> (String, Option<RouteRef>) {
    let own = state.id_store.resolve_effective_provider_id(target);
    let harness = crate::backend::providers::resolve_provider_alias(&own).to_string();
    let route = saved
        .map(|c| RouteRef { harness: harness.clone(), route: c.route, model: c.model });
    (harness, route)
}

async fn move_agent(state: &AppState, actor: &Actor, req: &MoveRequest) -> Result<Value, Refusal> {
    let target = super::agent_handover::target_for(state, actor, req.agent.as_deref(), "move")?;
    if !actor.is_person() && target.id == actor.uid() {
        return Err(refuse(StatusCode::CONFLICT, "an agent cannot move itself: it keeps running until it is stopped. Ask the agent that leads it, or the person in My Agents."));
    }
    // A first move and its dry run are refused here, before the other computer is looked for; a resume at its offer.
    if !req.resume {
        super::agent_export::route_to_copy(state, &target, "export or move it")?;
    }
    let host = req.host.trim().to_string();
    // A dry run stops and sends nothing; a move holds the agent from its hand-over to its answer.
    let _claim = if req.dry_run { None } else { Some(MoveClaim::take(&target.id)?) };
    // Where it runs on arrival: as it runs now unless asked, and a bad word is refused before anything is stopped.
    let container = super::agent_spawn::import::runtime::wants_container(&target.agent_type, req.runtime.as_deref()).map_err(|e| refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: {e}")))?;
    let runtime = super::agent_spawn::import::runtime::name(container);
    let peer = send::resolve_peer(&state.lan_discovery.get_instances(), &host).map_err(|e| refuse(StatusCode::BAD_REQUEST, e))?;
    let me = my_install(state)?;
    let signer = match req.resume.then(|| read_journal(&target.id)).flatten() {
        Some(kept) => signer::signer_of_kept(state, actor, &target, &kept).map_err(|why| refuse(StatusCode::CONFLICT, why.why_no_resume(&target.name)))?,
        None => signer::signer(state, actor, &target),
    };
    let dest = preflight(state, &signer, &host, &peer, &me.instance_id).await?;
    if req.dry_run {
        return Ok(json!({
            "dry_run": true, "agent": target.name, "to": host, "runs": runtime,
            "destination": dest.facts,
            "history": history_facts(state, &target),
            "note": "Nothing was stopped or sent. The agent's history is carried as it is: a secret someone pasted into a conversation is in it. The person at the destination decides before anything is taken.",
        }));
    }

    given_up::end_there(state, &host, &dest.install_id).await;

    let source = actor.audit_source().to_string();
    let tell = Tell { signer: &signer, source: &source, me: &me, dest_install: &dest.install_id };
    let (journal, resumed) = match begin(state, actor, req, &target, &host, &tell, runtime).await? {
        Begun::Finished(done) => return Ok(done),
        Begun::Go(journal, resumed) => (journal, resumed),
    };
    write_journal(&target.id, &journal).map_err(internal)?;

    let stopped = |r: Refusal| stopped_row(state, &source, &target.name, &journal.move_id, r);
    let size = std::fs::metadata(&journal.file).map_err(|e| internal(format!("the archive file cannot be read: {e}")))?.len();
    let binding = MoveBinding::new(&journal.move_id, journal.attempt, &journal.manifest_hash, &me.instance_id, &dest.install_id, chunk_count(size)).map_err(internal)?;
    let key = ContentKey::generate().map_err(internal)?;
    let sealed_key = key.seal_to(&binding, &seal::recipient(&dest.public, dest.box_key)).map_err(internal)?;
    let route = super::agent_export::route_to_copy(state, &target, "resume the move").map_err(stopped)?;
    let (harness, route) = offered_harness(state, &target, route);
    // Who asked, as the destination's person reads it: a person here, or the agent that asked. Never the one that signs.
    let (requester, asker_kind) = asker(actor);
    let summary = OfferSummary {
        move_id: journal.move_id.clone(),
        attempt: journal.attempt,
        manifest_hash: journal.manifest_hash.clone(),
        total_bytes: size,
        total_chunks: chunk_count(size),
        agent_uid: target.id.clone(),
        agent_name: target.name.clone(),
        // What the first attempt offered (an older journal has none: the agent's own).
        runtime: if journal.runtime.is_empty() { runtime.to_string() } else { journal.runtime.clone() },
        requester,
        asker_kind: asker_kind.to_string(),
        operator: signer.name(state),
        contents: journal.contents.clone(),
        source_install: me.instance_id.clone(),
        dest_install: dest.install_id.clone(),
        issued_at_ms: agentmux_common::time::now_ms(),
        sealed_key,
        route,
        harness,
    };
    let offer = SignedOffer::sign(&me.private_key, &summary).map_err(internal)?;
    // The destination refusing the offer (a name taken, busy) returns the agent; not reaching it keeps the move to resume.
    let offered = offer_to(state, &tell, &host, &target.name, &summary, &offer).await;
    // A first offer the destination refuses (a name taken, busy) returns the agent. A resumed move is kept: the destination may
    // hold the agent from an earlier attempt, so nothing is cleared here on a refusal.
    let refused = offered.status == OpStatus::Refused && !resumed;
    done(&host, "the offer", offered).map_err(|e| if refused { declined(state, &target, &journal, e) } else { stopped(e) })?;
    await_consent(state, &tell, &host, &target.name, &journal.move_id).await.map_err(|w| match w {
        Wait::Declined(e) => declined(state, &target, &journal, e),
        Wait::Failed(e) => stopped(e),
    })?;
    let status = done(&host, "the question where the move stands", signer.call(state, &host, MoveStep::Status, json!({ "move_id": journal.move_id }), "move an agent here").await).map_err(stopped)?;
    let missing: Vec<u64> = status["missing"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
    let mut sealer = Sealer::new(key, binding);
    transfer(state, &tell, &host, &target, &journal, &mut sealer, missing).await.map_err(stopped)?;
    let committed = done(&host, "the commit", signer.call(state, &host, MoveStep::Commit, json!({ "move_id": journal.move_id, "attempt": journal.attempt }), "move an agent here").await).map_err(stopped)?;
    if committed["status"].as_str() != Some("registered") {
        return Err(stopped(unreachable(&host, "the commit", "it did not answer that the agent is registered")));
    }
    let mut body = finish(state, &target, &host, &journal, &committed, &tell).await?;
    body["resumed"] = json!(resumed);
    Ok(body)
}

/// A step of the move stopped it (the destination could not be reached, or an answer was not the one a step needs): the move's trail
/// ends with a `stopped` row saying why, under the move id, and the agent stays handed over so the move can be resumed.
fn stopped_row(state: &AppState, source: &str, agent: &str, move_id: &str, r: Refusal) -> Refusal {
    move_audit::row(state, "stopped", source, agent, move_id, Some(&r.message), "the move can be resumed");
    refuse(r.status, format!("{} The agent is handed over and stays stopped here: Agents move with resume continues, Agents bring_back returns it.", r.message))
}

/// Sends the offer, after the source's row for it: who asked, what is offered, to which computer. A row says sizes and counts, never content.
/// An offer the destination refuses is a `refused` row too, with its reason, so the trail does not end at `offered`.
async fn offer_to(state: &AppState, tell: &Tell<'_>, host: &str, agent: &str, summary: &OfferSummary, offer: &SignedOffer) -> RemoteOpResult {
    let note = format!(
        "to {host}: {} in {} parts, asked by {}, manifest {}, attempt {}",
        move_audit::size_text(summary.total_bytes),
        summary.total_chunks,
        summary.requester,
        move_audit::short(&summary.manifest_hash),
        summary.attempt
    );
    move_audit::row(state, "offered", tell.source, agent, &summary.move_id, None, &note);
    let sent = tell.signer.call(state, host, MoveStep::Offer, json!({ "offer": offer }), "move an agent here").await;
    refused_row(state, tell.source, agent, &summary.move_id, host, &sent);
    sent
}

/// The `refused` row of an offer the destination did not take, with its reason; nothing for any other answer.
fn refused_row(state: &AppState, source: &str, agent: &str, move_id: &str, host: &str, sent: &RemoteOpResult) {
    if sent.status != OpStatus::Refused {
        return;
    }
    let why = sent.result.get("message").or_else(|| sent.result.get("error")).and_then(Value::as_str).or(sent.refused_reason.as_deref()).unwrap_or("refused");
    move_audit::row(state, "refused", source, agent, move_id, Some(why), &format!("{host} did not take the offer"));
}

/// The destination refused, or nobody decided: the agent that was handed over for it is returned.
fn declined(state: &AppState, target: &crate::backend::storage::AgentDefinition, journal: &Journal, e: Refusal) -> Refusal {
    let _ = state.mstore.agent_handover_set(&target.id, None);
    state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
    // The archive holds the agent's memory and history: it does not stay in the folder it was written to.
    let _ = std::fs::remove_file(&journal.file);
    let _ = std::fs::remove_file(journal_path(&target.id));
    refuse(e.status, format!("{} The agent was not moved and is back here: it starts when someone starts it.", e.message))
}

/// The destination registered the agent: it is marked moved here, and the file and the journal are removed.
async fn finish(state: &AppState, target: &crate::backend::storage::AgentDefinition, host: &str, journal: &Journal, registered: &Value, tell: &Tell<'_>) -> Result<Value, Refusal> {
    // The mark is written whatever it was: the agent is registered there, so it must not start here. If someone had cleared
    // the hand-over meanwhile it may be running here now, and that is said.
    let brought_back = !super::agent_handover::current_mark(state, target)?.is_some_and(|m| m.state == Handover::HANDED_OVER && m.manifest_hash == journal.manifest_hash);
    super::agent_handover::mark_moved(state, target, host, &journal.manifest_hash).map_err(|e| internal(format!("the agent is registered at {host}, but the mark could not be written here: {e}")))?;
    let _ = std::fs::remove_file(&journal.file);
    let _ = std::fs::remove_file(journal_path(&target.id));
    move_audit::row(state, "completed", tell.source, &target.name, &journal.move_id, None, &format!("registered at {host}, marked moved here, manifest {}", move_audit::short(&journal.manifest_hash)));
    // Only now, after the destination answered `registered` and the mark is written, are the other computers told.
    let told = tell_peers(state, target, journal, registered, tell).await;
    Ok(json!({
        "status": "moved",
        "peers_told": told,
        "agent": target.name,
        "agent_id": target.id,
        "to": host,
        "warnings": warnings_of(&journal.contents, registered),
        "note": if brought_back {
            "The agent is registered at the destination, but its hand-over was cleared here while the move ran, so it may be running here now: stop it here. It is marked moved and starts nowhere here from now on."
        } else {
            "The agent is registered at the destination, stopped, with its memory and history; start it there. It starts nowhere here. Its history was carried as it is."
        },
    }))
}

/// What telling the peers needs.
struct Tell<'a> {
    /// Whose key signs what is sent.
    signer: &'a MoveSigner,
    /// Who the move's Audit trail names: that agent, or the person who asked through it.
    source: &'a str,
    me: &'a crate::backend::storage::wan_identity::WanInstance,
    dest_install: &'a str,
}

/// The statement that the name moved, signed by this install and sent to every other computer on the LAN: the ones that
/// pinned the name under this install move their pin when the new key shows up, and the others refuse it as they do not hold
/// the name. Best effort: a computer not reached falls back to accepting the key by hand. How many accepted it.
async fn tell_peers(state: &AppState, target: &crate::backend::storage::AgentDefinition, journal: &Journal, registered: &Value, tell: &Tell<'_>) -> usize {
    let new_key = registered["lan_key"].as_str().unwrap_or_default();
    // The key is under the name the agent has there: a name that changed is a new name to peers, not a moved one.
    if new_key.is_empty() || !registered["agent"]["slug"].as_str().is_some_and(|s| s.eq_ignore_ascii_case(&target.slug)) {
        return 0;
    }
    let Ok(old) = state.mstore.agent_lan_key_ensure(&target.slug) else { return 0 };
    let old_fp = crate::server::reactive::lan_continuity::fingerprint(&old.public_key);
    let Ok(cert) = crate::backend::agent_move::handover::HandoverCertificate::sign(
        &tell.me.private_key,
        &target.slug,
        &target.id,
        &old_fp,
        new_key,
        (&tell.me.instance_id, tell.dest_install),
        &journal.move_id,
        agentmux_common::time::now_secs(),
    ) else {
        return 0;
    };
    let peers = crate::backend::lan::discovery::one_per_instance(state.lan_discovery.get_instances());
    let mut accepted = 0;
    for peer in peers.iter().filter(|p| p.install_id != tell.dest_install && p.install_id != tell.me.instance_id).take(16) {
        // Named so that exactly this install is found: two installs of one channel on a computer differ only by how they are installed.
        let host = send::host_for(peer, &peers);
        let answer = tell.signer.call(state, &host, MoveStep::Moved, json!({ "certificate": cert }), "an agent moved to another computer").await;
        if answer.status == OpStatus::Done {
            accepted += 1;
        }
    }
    accepted
}

#[cfg(test)]
#[path = "agent_move_tests.rs"]
mod tests;

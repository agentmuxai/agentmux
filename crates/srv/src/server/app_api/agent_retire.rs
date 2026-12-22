// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Retiring lost agents (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md §9, build step R1b):
//! `Agents retire`, `retire_keep`, `retire_now`, `retire_restore` and `retired` (`POST /api/v1/agent/retire`), and the loop that
//! proposes candidates by rule and carries out the countdowns that ran out.
//!
//! A proposal is a countdown of 24 hours that anyone can stop with Keep. When it runs out srv stops the agent if it is running,
//! writes its portable archive to the retired store, and hides it from the live lists with the same `instance_set_hidden` that
//! "Forget agent" uses, which is reversible: Restore shows it again. Nothing is deleted: the agent's definition, memory and
//! conversation stay where they are, and the archive is a second copy. A hidden agent is in no list and starts nowhere.
//! A container agent is never proposed (its volumes are not in the archive).
//!
//! The proposals by rule are off until the person turns on `agents:retire:auto`: the lists that show a countdown and its Keep
//! arrive with the next step, and a rule must not run unseen.
//!
//! Every request, and every refusal, is recorded in the audit log under the one who asked.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use super::agent_lifecycle::{acting, is_running, refuse, Actor, Refusal};
use crate::backend::agent_retire_rules::{self as rules, Facts, Thresholds};
use crate::backend::storage::agent_retirements::{self as record, NewProposal, Proposal, Retirement};
use crate::backend::storage::store::Store;
use crate::backend::storage::AgentDefinition;
use crate::server::agent_runtime;
use crate::server::caller::Caller;
use crate::server::state::AppState;

/// The audit entry's action.
pub(crate) const AUDIT_ACTION: &str = "agent.retire";
/// The setting that lets srv propose candidates by rule (default off).
pub(crate) const SETTING_AUTO: &str = "agents:retire:auto";
/// Who a rule's proposal is recorded as.
const RULES: &str = "AgentMux rules";
/// How often the rules look at the roster.
const SCAN_EVERY_MS: i64 = 6 * 60 * 60 * 1000;
/// How often the loop looks for a countdown that ran out.
const TICK: std::time::Duration = std::time::Duration::from_secs(60);
/// A retirement that could not be carried out waits this long before the next try.
const RETRY_AFTER_MS: i64 = 60 * 60 * 1000;
/// The most proposals one look at the roster makes, so a long-neglected roster is not retired in one night.
const MAX_NEW_PER_SCAN: usize = 20;
/// How long one AgentMux channel's claim on a countdown lasts: longer than an archive takes, so a channel that died frees it.
const CLAIM_LEASE_MS: i64 = 30 * 60 * 1000;
/// The folder of the retired store, under AgentMux's data folder.
const RETIRED_DIR: &str = "retired-agents";

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct RetireRequest {
    /// `retire` (propose), `retire_keep`, `retire_now`, `retire_restore` or `retired` (the list). Set by the route's caller.
    #[serde(default)]
    pub(crate) step: String,
    #[serde(default)]
    pub(crate) agent: Option<String>,
    /// Why, one line: what the countdown shows.
    #[serde(default)]
    pub(crate) reason: Option<String>,
}

pub(crate) async fn handle_agent_retire(State(state): State<AppState>, caller: Option<Extension<Caller>>, Json(req): Json<RetireRequest>) -> Response {
    let caller = caller.map(|Extension(c)| c);
    match run(&state, caller.as_ref(), req).await {
        Ok(body) => Json(body).into_response(),
        Err(r) => (r.status, Json(json!({ "error": r.message }))).into_response(),
    }
}

async fn run(state: &AppState, caller: Option<&Caller>, req: RetireRequest) -> Result<Value, Refusal> {
    let step = req.step.trim().to_string();
    if step == "retired" {
        return list(state);
    }
    let actor = acting(state, caller, &step, req.agent.as_deref())?;
    let named = req.agent.clone().unwrap_or_default();
    let s = state.clone();
    let a = actor.clone();
    let out = tokio::task::spawn_blocking(move || act(&s, &a, req)).await.map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents {step}: {e}")))?;
    let ok = out.is_ok();
    if ok {
        // The lists in My Agents and the Swarm read the roster again.
        state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
    }
    audit(state, &actor, &named, ok, out.as_ref().err().map(|r| r.message.as_str()), if ok { "done" } else { "refused" });
    out
}

fn audit(state: &AppState, actor: &Actor, target: &str, ok: bool, error: Option<&str>, note: &str) {
    let request_id = uuid::Uuid::new_v4().to_string();
    let reason = format!("{} (uid {}): {note}", actor.slug(), actor.uid());
    state.reactive_handler.log_fleet_action_audit(Some(actor.slug()), target, "", AUDIT_ACTION, ok, error, &request_id, Some(&reason));
}

fn internal(e: impl std::fmt::Display) -> Refusal {
    refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents retire: {e}"))
}

fn act(state: &AppState, actor: &Actor, req: RetireRequest) -> Result<Value, Refusal> {
    let now = agentmux_common::time::now_ms();
    let named = req.agent.as_deref().map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| refuse(StatusCode::BAD_REQUEST, "INVALID_ARG: agent is empty; name the agent (Agents list)"))?;
    let uid = crate::backend::agent_resolve::resolve_agent_named(&state.mstore, named).map_err(|e| refuse(StatusCode::NOT_FOUND, format!("no agent '{named}' on this machine: {e}")))?;
    let def = state.mstore.agent_def_get(&uid).map_err(internal)?.ok_or_else(|| refuse(StatusCode::NOT_FOUND, "no such agent on this machine"))?;
    let by = if actor.is_person() { format!("the person, through {}", actor.slug()) } else { actor.slug().to_string() };
    match req.step.as_str() {
        "retire" | "retire_now" => {
            let now_step = req.step == "retire_now";
            if !actor.is_person() && def.id == actor.uid() {
                return Err(refuse(StatusCode::CONFLICT, "an agent does not retire itself: it ends with Stop self, and its leader or the person retires it"));
            }
            if now_step && !may_retire_now(state, actor, &def) {
                return Err(refuse(StatusCode::FORBIDDEN, format!("Agents retire_now is for the agent's lead, a leader or the person; {} is none of them for {}", actor.slug(), def.name)));
            }
            let reason = req.reason.as_deref().map(str::trim).filter(|r| !r.is_empty()).ok_or_else(|| refuse(StatusCode::BAD_REQUEST, "INVALID_ARG: reason is empty; say in one line why it is lost"))?;
            let reason: String = reason.chars().take(200).collect();
            let facts = facts_of(state, std::slice::from_ref(&def), now).into_iter().next().map(|(_, f)| f).unwrap_or_default();
            if let Some(why_not) = blocker(&facts, now) {
                return Err(refuse(StatusCode::CONFLICT, format!("{} is not retired: {why_not}", def.name)));
            }
            let p = NewProposal { agent_id: &def.id, agent_name: &def.name, source: record::source::REQUEST, proposed_by: &by, reason: &reason, now_ms: now, retire_now: now_step };
            Ok(proposal_json(state.id_store.retirement_propose(&p).map_err(internal)?))
        }
        "retire_keep" => match state.id_store.retirement_keep(&def.id, &by, now).map_err(internal)? {
            Some(r) => Ok(json!({ "kept": true, "retirement": r, "note": "it stays, and is not proposed again for 90 days" })),
            None => Err(refuse(StatusCode::CONFLICT, format!("{} has no retirement counting down", def.name))),
        },
        "retire_restore" => restore(state, &def, &by, now),
        other => Err(refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: {other:?} is not a retire step"))),
    }
}

/// What is counting down and what is retired.
fn list(state: &AppState) -> Result<Value, Refusal> {
    Ok(json!({
        "retiring": state.id_store.retirements_in(record::state::PROPOSED).map_err(internal)?,
        "retired": state.id_store.retirements_in(record::state::RETIRED).map_err(internal)?,
    }))
}

fn proposal_json(p: Proposal) -> Value {
    match p {
        Proposal::Created(r) => json!({ "proposed": true, "retirement": r, "note": "a 24 hour countdown started; anyone can keep it with Agents retire_keep" }),
        Proposal::AlreadyOpen(r) => json!({ "proposed": false, "retirement": r, "note": "a countdown is already running" }),
        Proposal::KeptUntil { until_ms } => json!({ "proposed": false, "kept_until_ms": until_ms, "note": "someone kept it lately, so it is not proposed again yet" }),
        Proposal::AlreadyRetired(r) => json!({ "proposed": false, "retirement": r, "note": "it is retired already; Agents retire_restore brings it back" }),
    }
}

/// The agent's lead, a leader or the super agent, or a person at this computer.
fn may_retire_now(state: &AppState, actor: &Actor, target: &AgentDefinition) -> bool {
    if actor.is_person() {
        return true;
    }
    if crate::backend::agent_seat::lead_relation(&state.mstore, actor.uid(), &target.id).is_primary() {
        return true;
    }
    crate::backend::agent_seat::effective_seat_by_id(&state.mstore, actor.uid()).is_some_and(|s| s.role == "leader" || s.role == crate::backend::agent_seat::SUPER_ROLE)
}

/// What is true of each agent now, for the rules. Reads the roster, the seats, the tasks and the history; asks no model.
pub(crate) fn facts_of(state: &AppState, defs: &[AgentDefinition], now_ms: i64) -> Vec<(AgentDefinition, Facts)> {
    let running: HashSet<String> = agent_runtime::list(state, now_ms.max(0) as u64).iter().filter(|r| is_running(r)).map(|r| r.agent_id.clone()).collect();
    let last_active: HashMap<String, i64> = state
        .global_transcript_store
        .as_deref()
        .and_then(|fs| crate::backend::history_registry::agents(fs, |_| None).ok())
        .map(|rows| rows.into_iter().map(|a| (a.definition_id, a.last_active_ms as i64)).collect())
        .unwrap_or_default();
    let all = state.mstore.agent_def_list().unwrap_or_default();
    let seats: HashMap<String, crate::registry::AgentSeat> = all.iter().filter_map(|d| crate::backend::agent_seat::effective_seat_by_id(&state.mstore, &d.id).map(|s| (d.id.clone(), s))).collect();
    // Anyone's lead, primary or further, is kept from an idle retire.
    let leads: HashSet<String> = seats.values().flat_map(crate::backend::agent_seat::all_leads).map(str::to_string).collect();
    defs.iter()
        .map(|d| {
            let seat = seats.get(&d.id);
            // A question about its tasks that cannot be answered counts as "holds one": nothing is retired on a guess.
            let holds_task = state.work_store.work_queue_unfinished_for(&d.slug, &d.id).map(|n| n > 0).unwrap_or(true);
            let idle_since = last_active.get(&d.id).copied().unwrap_or(0).max(d.updated_at).max(d.created_at);
            let facts = Facts {
                running: running.contains(&d.id),
                holds_task,
                is_lead: leads.contains(&d.id),
                is_super: seat.is_some_and(|s| s.role == crate::backend::agent_seat::SUPER_ROLE),
                user_owned: d.is_seeded == 0 && d.user_hidden == 0 && !d.runtime().is_container(),
                delete_refused: false,
                has_seat: seat.is_some(),
                spawned_worker: crate::backend::agent_seat::worker_of(&state.mstore, &d.id).is_some(),
                // A worker's task is finished when it holds none; it stopped when it was last used.
                worker_task_finished: !holds_task,
                idle_since_ms: (idle_since > 0).then_some(idle_since),
                stopped_since_ms: (idle_since > 0).then_some(idle_since),
            };
            (d.clone(), facts)
        })
        .collect()
}

/// Why the agent may not be retired at all, whatever its idle time (`None` when nothing forbids it).
pub(crate) fn blocker(f: &Facts, now_ms: i64) -> Option<&'static str> {
    let any_age = Facts { idle_since_ms: Some(now_ms), stopped_since_ms: Some(now_ms), ..f.clone() };
    rules::candidate(&any_age, &Thresholds { no_seat_idle_days: 0, seat_idle_days: 0, finished_worker_stopped_days: 0 }, now_ms).err()
}

/// Proposes every agent the rules name, up to `MAX_NEW_PER_SCAN`. Returns how many countdowns it started.
pub(crate) fn scan(state: &AppState, now_ms: i64) -> usize {
    let defs: Vec<AgentDefinition> = state.mstore.agent_def_list().unwrap_or_default().into_iter().filter(|d| d.is_seeded == 0 && d.user_hidden == 0).collect();
    let mut started = 0;
    for (def, facts) in facts_of(state, &defs, now_ms) {
        if started >= MAX_NEW_PER_SCAN {
            break;
        }
        let Ok(why) = rules::candidate(&facts, &Thresholds::default(), now_ms) else { continue };
        let p = NewProposal { agent_id: &def.id, agent_name: &def.name, source: record::source::RULE, proposed_by: RULES, reason: &why.sentence(), now_ms, retire_now: false };
        match state.id_store.retirement_propose(&p) {
            Ok(Proposal::Created(_)) => started += 1,
            Ok(_) => {}
            Err(e) => tracing::warn!(agent = %def.id, error = %e, "retire: could not record a proposal"),
        }
    }
    started
}

/// Where the archives of retired agents are kept: the channel's state folder, beside the record that names them. A version's
/// own data folder goes when that version is cleaned up.
pub(crate) fn retired_dir() -> PathBuf {
    crate::registry::resolve_state_root().unwrap_or_else(crate::backend::base::get_mux_data_dir).join(RETIRED_DIR)
}

/// Where earlier versions kept them, in this version's own data folder. An upgrade may have carried the last version's files
/// here, with the record still naming the last version's folder.
fn own_retired_dir() -> PathBuf {
    crate::backend::base::get_mux_data_dir().join(RETIRED_DIR)
}

/// Brings every archive the record names into `dir` and points the record there: from the place it names, or from `own` when
/// that place is gone. Then a second copy in `own` goes; one in another version's folder goes with that folder. Returns how
/// many records were pointed at `dir`.
pub(crate) fn adopt_archives(store: &Store, dir: &Path, own: &Path) -> usize {
    let mut adopted = 0;
    for r in archived(store) {
        let Some(name) = Path::new(&r.archive_path).file_name() else { continue };
        let kept = dir.join(name);
        if Path::new(&r.archive_path) == kept && kept.is_file() {
            continue;
        }
        match adopt_one(store, &r, &kept, &own.join(name)) {
            Ok(true) => adopted += 1,
            Ok(false) => {}
            Err(why) => tracing::warn!(agent = %r.agent_id, "retire: an older archive could not be taken in, tried again at the next start: {why}"),
        }
    }
    if own != dir {
        drop_second_copies(&archived(store), dir, own);
    }
    adopted
}

/// The retirements that wrote an archive.
fn archived(store: &Store) -> Vec<Retirement> {
    let mut rows = Vec::new();
    for st in [record::state::RETIRED, record::state::RESTORED] {
        match store.retirements_in(st) {
            Ok(found) => rows.extend(found.into_iter().filter(|r| !r.archive_path.is_empty())),
            Err(e) => tracing::warn!(error = %e, "retire: could not read the record of the archives"),
        }
    }
    rows
}

/// `Ok(false)`: there is no file to take in.
fn adopt_one(store: &Store, r: &Retirement, kept: &Path, own: &Path) -> Result<bool, String> {
    if kept.exists() {
        // A copy an earlier start made and did not record.
        check_archive(kept, r)?;
    } else {
        let places = [Path::new(&r.archive_path), own];
        let mut why = None;
        let from = places.into_iter().filter(|p| p.is_file()).find(|p| check_archive(p, r).map_err(|e| why = Some(e)).is_ok());
        let Some(from) = from else { return why.map_or(Ok(false), Err) };
        copy_whole(from, kept)?;
    }
    store.retirement_archive_moved(&r.id, &kept.to_string_lossy().replace('\\', "/")).map_err(|e| e.to_string())?;
    Ok(true)
}

/// Whether the file at `path` is, whole, the archive that `r` recorded.
fn check_archive(path: &Path, r: &Retirement) -> Result<(), String> {
    use crate::backend::agent_archive::{ArchiveReader, Limits};
    let bad = |e: String| format!("{}: {e}", path.display());
    let file = std::fs::File::open(path).map_err(|e| bad(e.to_string()))?;
    let mut archive = ArchiveReader::open(std::io::BufReader::new(file), Limits::default()).map_err(|e| bad(e.to_string()))?;
    if crate::backend::memory::record::sha256_hex(&archive.manifest().signed_bytes()) != r.archive_hash {
        return Err(bad("it is not the archive the record names".to_string()));
    }
    archive.verify_all().map_err(|e| bad(e.to_string()))
}

fn copy_whole(from: &Path, to: &Path) -> Result<(), String> {
    let dir = to.parent().ok_or("it has no folder")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    let part = to.with_extension(format!("part-{}", std::process::id()));
    let copied = std::fs::copy(from, &part).and_then(|_| std::fs::OpenOptions::new().write(true).open(&part)?.sync_all()).and_then(|()| std::fs::rename(&part, to));
    copied.map_err(|e| {
        let _ = std::fs::remove_file(&part);
        format!("copy {}: {e}", from.display())
    })
}

/// Removes from `own` the archives the record names in `dir`, once the one in `dir` was read whole. A file any record names stays.
fn drop_second_copies(rows: &[Retirement], dir: &Path, own: &Path) {
    let named: HashSet<&Path> = rows.iter().map(|r| Path::new(&r.archive_path)).collect();
    for r in rows {
        let kept = Path::new(&r.archive_path);
        let Some(copy) = kept.file_name().map(|n| own.join(n)) else { continue };
        if kept.parent() != Some(dir) || named.contains(copy.as_path()) || !copy.is_file() {
            continue;
        }
        if let Err(why) = check_archive(kept, r).and_then(|()| check_archive(&copy, r)).and_then(|()| std::fs::remove_file(&copy).map_err(|e| e.to_string())) {
            tracing::warn!(agent = %r.agent_id, "retire: a second copy of an archive stays: {why}");
        }
    }
}

/// Carries out every countdown that ran out, writing archives under `dir`. Returns how many agents were retired.
pub(crate) async fn execute_due(state: &AppState, dir: &std::path::Path, now_ms: i64) -> usize {
    let due = match state.id_store.retirements_due(now_ms) {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!(error = %e, "retire: could not read the countdowns");
            return 0;
        }
    };
    let mut done = 0;
    let looked_at = !due.is_empty();
    for r in due {
        match execute_one(state, dir, &r, now_ms).await {
            Ok(true) => done += 1,
            Ok(false) => {}
            Err(why) => {
                tracing::warn!(agent = %r.agent_id, "retire: not carried out, tried again in an hour: {why}");
                let _ = state.id_store.retirement_postpone(&r.id, now_ms + RETRY_AFTER_MS);
            }
        }
    }
    // After the countdowns were dealt with, whichever way each ended (retired, kept, postponed): the lists read the roster again.
    if looked_at {
        state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
    }
    done
}

/// One countdown that ran out. `Ok(false)`: it ended without retiring (the agent is needed again, or is gone).
async fn execute_one(state: &AppState, dir: &std::path::Path, r: &Retirement, now_ms: i64) -> Result<bool, String> {
    let keep = |why: &str| {
        let _ = state.id_store.retirement_keep(&r.agent_id, why, now_ms);
        Ok(false)
    };
    let Some(def) = state.mstore.agent_def_get(&r.agent_id).map_err(|e| e.to_string())? else {
        return keep("AgentMux: the agent no longer exists");
    };
    let (s, d) = (state.clone(), def.clone());
    let facts = tokio::task::spawn_blocking(move || facts_of(&s, std::slice::from_ref(&d), now_ms).into_iter().next().map(|(_, f)| f)).await.map_err(|e| e.to_string())?.unwrap_or_default();
    // Looked at again now, not as it was when the countdown started: an agent that took a task, became a lead, or is in use
    // again is not retired. One that is running because a rule proposed it was revived; one a leader asked for is stopped.
    let by_rule = r.source == record::source::RULE;
    if facts.holds_task || facts.is_lead || facts.is_super || !facts.user_owned || (facts.running && by_rule) {
        return keep("AgentMux: it is needed again");
    }
    // Of two channels sharing the record, one carries a countdown out.
    if !state.id_store.retirement_claim(&r.id, now_ms, CLAIM_LEASE_MS).map_err(|e| e.to_string())? {
        return Ok(false);
    }
    // The fence goes up before anything is read for the archive and stays until the agent is hidden: a start mark on its shared
    // definition that every channel's admission gate honours, the stop of a running agent, and the host-wide check that no other
    // AgentMux on this computer is running it (the same steps a move by file takes). A start cannot slip in between the archive
    // and the hiding, and an agent running in another channel is not retired under its feet.
    let _one_at_a_time = super::agent_export::claim_hand_over(&def).map_err(|r| r.message)?;
    let actor = Actor::system("retirement");
    let prior = super::agent_export::raise_fence(state, &actor, &def).await.map_err(|r| r.message)?;
    match archive_and_hide(state, dir, r, &def, now_ms).await {
        Ok(Some(hash)) => {
            // Retired: the fence stays up as a retired mark, which the one admission gate every start passes through refuses on
            // (opening the agent by its id or name included), until Restore clears it.
            let mark = crate::registry::Handover { state: crate::registry::Handover::RETIRED.to_string(), to: "the retired store".to_string(), at_ms: now_ms, manifest_hash: hash };
            if let Err(e) = state.mstore.agent_handover_set(&def.id, Some(&mark)) {
                tracing::warn!(agent = %def.id, error = %e, "retire: the retired mark could not be saved; the agent is hidden but not barred from starting");
            }
            // Retired: stop its scheduled jobs from firing into an agent nobody can wake, leaving them paused so a
            // restore or a leader can hand one on or resume it.
            crate::server::cron_authority::pause_jobs_of(state, &def.id, &def.slug, "owner retired");
            Ok(true)
        }
        // Not retired (kept meanwhile, or it failed): the mark it had before goes back.
        other => {
            let _ = state.mstore.agent_handover_set(&def.id, prior.as_ref());
            other.map(|_| false)
        }
    }
}

/// With the fence up: the archive, then the hiding, then the record.
/// `Some(hash)` of the archive's manifest when the agent was retired; `None` when it was kept while the archive was written.
async fn archive_and_hide(state: &AppState, dir: &std::path::Path, r: &Retirement, def: &AgentDefinition, now_ms: i64) -> Result<Option<String>, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    let file = dir.join(format!("{}-{now_ms}.abf", def.slug));
    let (report, _bytes) = super::agent_export::write_archive_file(state, def, &file, (true, true, true)).await.map_err(|r| r.message)?;
    let hash = crate::backend::memory::record::sha256_hex(&report.manifest.signed_bytes());
    let by = if r.accelerated_by.is_empty() { r.proposed_by.clone() } else { r.accelerated_by.clone() };
    set_hidden(state, &def.id, true).map_err(|e| format!("the archive is written but the agent could not be hidden: {e}"))?;
    let place = file.to_string_lossy().replace('\\', "/");
    if !state.id_store.retirement_retired(&r.id, &by, &place, &hash, &[], now_ms).map_err(|e| e.to_string())? {
        // Not retired by this call. Shown again only when someone kept it meanwhile: a retirement another channel finished
        // stays finished.
        if state.id_store.retirement_get(&r.id).map_err(|e| e.to_string())?.is_some_and(|row| row.state == record::state::KEPT) {
            let _ = set_hidden(state, &def.id, false);
        }
        return Ok(None);
    }
    Ok(Some(hash))
}

/// Hides or shows the agent everywhere the lists read it: the channel's own row and its instance records (`instance_set_hidden`, the
/// "Forget agent" step) and the shared definition record, which the lists overlay on the row.
fn set_hidden(state: &AppState, id: &str, hidden: bool) -> Result<(), String> {
    state.mstore.instance_set_hidden(id, hidden).map_err(|e| e.to_string())?;
    state.mstore.agent_user_hidden_set(id, hidden).map_err(|e| e.to_string())?;
    Ok(())
}

fn restore(state: &AppState, def: &AgentDefinition, by: &str, now_ms: i64) -> Result<Value, Refusal> {
    let Some(latest) = state.id_store.retirement_latest(&def.id).map_err(internal)?.filter(|r| r.state == record::state::RETIRED) else {
        return Err(refuse(StatusCode::CONFLICT, format!("{} is not retired", def.name)));
    };
    set_hidden(state, &def.id, false).map_err(internal)?;
    // The retired mark, which kept the agent from starting however it was opened, goes; any other mark is not this step's to clear.
    if state.mstore.agent_handover_get(&def.id).ok().flatten().is_some_and(|m| m.state == crate::registry::Handover::RETIRED) {
        state.mstore.agent_handover_set(&def.id, None).map_err(internal)?;
    }
    let back = state.id_store.retirement_restored(&def.id, by, now_ms).map_err(internal)?;
    let paused = crate::server::cron_authority::paused_jobs_of(state, &def.id, &def.slug);
    let paused_json: Vec<Value> = paused.iter().map(|(id, name, reason)| json!({ "id": id, "name": name, "reason": reason })).collect();
    let paused_note = if paused.is_empty() {
        String::new()
    } else {
        let jobs: Vec<String> = paused.iter().map(|(id, name, reason)| format!("{name} [{id}]: {reason}")).collect();
        format!("; {} scheduled job(s) stay paused ({}); resume them with Schedule resume", paused.len(), jobs.join(", "))
    };
    Ok(json!({
        "restored": true,
        "retirement": back.unwrap_or(latest),
        "paused_jobs": paused_json,
        "note": format!("it is in My Agents again; its archive stays where it was written{paused_note}"),
    }))
}

/// Starts the loop once: every minute the countdowns that ran out are carried out, and every few hours the rules look at the roster
/// when `agents:retire:auto` is on.
pub(crate) fn start_loop(state: &AppState) {
    static STARTED: std::sync::Once = std::sync::Once::new();
    let state = state.clone();
    STARTED.call_once(move || {
        tokio::spawn(async move {
            // Before the first clean-up of old versions, which would take the archives with them.
            let store = state.id_store.clone();
            let _ = tokio::task::spawn_blocking(move || adopt_archives(&store, &retired_dir(), &own_retired_dir())).await;
            let mut last_scan = 0i64;
            loop {
                tokio::time::sleep(TICK).await;
                let now = agentmux_common::time::now_ms();
                execute_due(&state, &retired_dir(), now).await;
                let auto = state.config_watcher.get_settings().extra.get(SETTING_AUTO).and_then(Value::as_bool).unwrap_or(false);
                if auto && now - last_scan >= SCAN_EVERY_MS {
                    last_scan = now;
                    let s = state.clone();
                    // A countdown the rules started shows in My Agents at once.
                    if tokio::task::spawn_blocking(move || scan(&s, now)).await.is_ok_and(|started| started > 0) {
                        state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
                    }
                }
            }
        });
    });
}

#[cfg(test)]
#[path = "tests/agent_retire_tests.rs"]
mod tests;

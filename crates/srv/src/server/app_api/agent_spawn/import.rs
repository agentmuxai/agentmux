// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /api/v1/agent/import`, the `Agents` tool's `import`: an agent archive (`.abf`, kind `agent`, written by
//! `Agents export`) put in My Agents (SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER section 4 and 7, step B of the build).
//!
//! The archive is read without trust: every part is checked against the manifest before anything is made, the definition
//! comes through the allowlist (a field that widens what the agent may do is dropped and said), and an archive whose
//! signature does not verify is refused. The agent arrives **stopped**: nothing in the archive starts it. It asks the user as
//! `Agents create` does, unless the user's own turn asked for it. The agent is registered last, so a failure before that
//! leaves nothing behind.
//!
//! Imported lines are never the person's: their marks are stripped (`agent_archive::place`). The conversation is placed as
//! history, Personal Memory goes into the record, and a note the agent reads at its first start says where it came from.
//! `dry_run` reads and checks and answers what would be made, asking no one.

use std::path::PathBuf;

use crate::registry::RetiredMark;

use agentmux_common::api_types::ImportAgentRequest;

use super::*;
use crate::backend::agent_archive::definition::{arriving_cli_source, ParsedDefinition, PortableDefinition, MAX_DEFINITION_BYTES};
use crate::backend::agent_archive::manifest::Manifest;
use crate::backend::agent_archive::place::{self, NoteFacts};
use crate::backend::agent_archive::{ArchiveReader, Limits, SignatureState};
use crate::backend::storage::agent_cli_source::AgentCliSource;

pub(crate) mod moved;
mod origin;
mod restore;
pub(crate) mod runtime;

use origin::Origin;
use runtime::Where;

/// The audit entry's action.
const AUDIT_ACTION: &str = "agent.import";
/// The names of the notes the agent is given, in its Personal Memory.
const NOTE_FILE: &str = "arrival-note.md";

/// Whether the agent `uid` came here by an import: only an import writes the arrival note into a memory record.
pub(crate) fn was_imported(record: &crate::backend::storage::filestore::FileStore, uid: &str) -> bool {
    place::knows_memory_file(record, uid, NOTE_FILE)
}
const CONVERSATION_FILE: &str = "imported-conversation.md";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Move,
    Copy,
}

pub(crate) async fn handle_agent_import(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<ImportAgentRequest>,
) -> Response {
    match import(&state, caller.as_deref(), req).await {
        Ok(body) => Json(body).into_response(),
        Err(e) => (e.status, Json(json!({ "error": e.message }))).into_response(),
    }
}

/// What reading the archive found: no part is kept, only what a plan and an answer need.
struct Loaded {
    manifest: Manifest,
    signature: SignatureState,
    parsed: ParsedDefinition,
}

impl Plan {
    /// How many conversations the archive holds: a long one is several parts of one.
    fn conversations(&self) -> usize {
        self.sessions.iter().filter_map(|(part, _)| place::session_zone(&self.uid, part)).collect::<std::collections::HashSet<_>>().len()
    }
}

/// What an import would make here.
struct Plan {
    mode: Mode,
    uid: String,
    name: String,
    definition: PortableDefinition,
    blockers: Vec<String>,
    warnings: Vec<String>,
    memory: Vec<(String, u64)>,
    sessions: Vec<(String, u64)>,
    /// What the person's approval says about a paid model route the archive names, empty when it names none that works here.
    route_line: String,
    /// Whose archive it is by the pins here: only a pinned computer is worded as verified.
    origin: Origin,
    /// Whether it runs in a container here (step F): the archive's own runtime unless one was asked for.
    container: bool,
    /// Which copy of its harness's CLI the agent runs here: the computer's own only where this computer can honour it.
    cli_source: AgentCliSource,
    /// The agent comes back under its own id from the record its deletion kept ([`restore`]): that record is brought back first.
    restores: bool,
}

/// What the archive says of where it is from, in words: "verified" only when a pin here holds the key that signed it. What the
/// archive calls its computer is quoted, never stated.
fn origin_line(plan: &Plan, loaded: &Loaded) -> String {
    plan.origin.line(&one_line(&loaded.manifest.source.host_hint, 40))
}

async fn import(state: &AppState, caller: Option<&crate::server::caller::Caller>, req: ImportAgentRequest) -> Result<serde_json::Value, SpawnError> {
    let leader = leader_of(state, caller, &req.auth)?;
    let asked = match req.mode.as_deref().map(str::trim) {
        None | Some("") => None,
        Some("move") => Some(Mode::Move),
        Some("copy") => Some(Mode::Copy),
        Some(other) => return Err(refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: mode {other:?}: move (the same agent arrives, keeping its id) or copy (a new agent with a new id)"))),
    };
    let base = PathBuf::from(crate::backend::project_instructions::effective_working_dir(&leader.def.working_directory, &leader.def.name));
    let asked_file = super::super::agent_export::host_path_for(&leader.def, &base, &req.file);
    let file = super::super::agent_export::resolve_input(&base, &asked_file).map_err(|(status, message)| refuse(status, message))?;

    let path = file.clone();
    let loaded = tokio::task::spawn_blocking(move || load(&path))
        .await
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents import: {e}")))??;
    // Where it runs here: its own runtime unless one was asked for, and Docker asked once, outside the planning.
    let container = runtime::wants_container(&loaded.parsed.definition.agent_type, req.runtime.as_deref()).map_err(|e| refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: {e}")))?;
    let at = Where::decide(state, container).await;
    let st = state.clone();
    let (name, loaded) = (req.name.clone(), loaded);
    let by_uid = leader.def.id.clone();
    let (loaded, plan) = tokio::task::spawn_blocking(move || -> Result<(Loaded, Plan), SpawnError> {
        let (mut plan, how) = plan_import(&st, &loaded, asked, name.as_deref(), &at)?;
        plan.warnings.extend(how);
        drop_rank_not_theirs_to_give(&st, &mut plan, &by_uid);
        Ok((loaded, plan))
    })
    .await
    .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents import: {e}")))??;

    if req.dry_run {
        return Ok(report(&loaded, &plan, true, None));
    }
    if !plan.blockers.is_empty() {
        audit(state, &leader, &plan.name, false, Some(&plan.blockers.join("; ")), "refused");
        return Err(refuse(StatusCode::CONFLICT, format!("Agents import: {}", plan.blockers.join("; "))));
    }

    let headline = format!("{} is importing an agent, {}", one_line(&leader.def.name, 60), one_line(&plan.name, 60));
    let body = card_body(&plan, &loaded);
    // An archive that names a paid route is asked about every time: a waiver for the person's own turn does not cover who pays.
    // So is one that is not from a computer pinned here: the person sees that it is from an unknown computer, and Stop it is theirs.
    let asked_twice = !plan.route_line.is_empty() || !plan.origin.verified();
    announce_card(crate::sagas::agent_notice::Kind::Import, state, &leader, &req.user_instruction, asked_twice, headline, body, "").await?;

    let st = state.clone();
    let path = file;
    let name = plan.name.clone();
    let by = leader.def.slug.clone();
    // A quit waits for it: it makes the agent last, after its conversations and memory, so a cut one leaves half.
    let quit = crate::server::quit_holds::QUIT_HOLDS.hold("agent import");
    let outcome = tokio::task::spawn_blocking(move || {
        let _quit = quit;
        apply(&st, &path, &loaded, plan, &by)
    })
        .await
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents import: {e}")))?;
    match outcome {
        Ok((loaded, plan, extra)) => {
            state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
            audit(state, &leader, &plan.name, true, None, &format!("imported {} ({} memory files, {} conversations)", plan.uid, plan.memory.len(), plan.conversations()));
            Ok(report(&loaded, &plan, false, Some(extra)))
        }
        Err(e) => {
            audit(state, &leader, &name, false, Some(&e.message), "failed");
            Err(e)
        }
    }
}

fn audit(state: &AppState, leader: &Leader, target: &str, ok: bool, error: Option<&str>, note: &str) {
    let request_id = uuid::Uuid::new_v4().to_string();
    let reason = format!("{} (uid {}): {note}", leader.def.slug, leader.def.id);
    state.reactive_handler.log_fleet_action_audit(Some(&leader.def.slug), target, &leader.block_id, AUDIT_ACTION, ok, error, &request_id, Some(&reason));
}

/// Opens the archive, checks every part against its manifest and reads the definition through the allowlist.
fn load(path: &std::path::Path) -> Result<Loaded, SpawnError> {
    let bad = |e: String| refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: {e}"));
    let file = std::fs::File::open(path).map_err(|e| bad(format!("cannot open the file: {e}")))?;
    let mut reader = ArchiveReader::open(std::io::BufReader::new(file), Limits::default()).map_err(|e| bad(e.to_string()))?;
    // Every part before any is used: a changed archive is refused whole, not placed up to the part that was changed.
    reader.verify_all().map_err(|e| bad(e.to_string()))?;
    let json = reader.read_part_bytes("agent.json", MAX_DEFINITION_BYTES).map_err(|e| bad(e.to_string()))?;
    let parsed = PortableDefinition::parse(&json).map_err(|e| bad(e.to_string()))?;
    Ok(Loaded { manifest: reader.manifest().clone(), signature: reader.signature().clone(), parsed })
}

/// Said when a file that is not a hand-over is imported without a mode.
const COPY_BY_DEFAULT: &str = "the file does not say the agent was stopped where it was written, so the agent there may still be running: this is a new agent with an id of its own. If the original was stopped on purpose for a move (a hand-over written by an older build carries no mark), import the file again with mode move; mode move is also for when the original is gone or is meant to be replaced";
/// Said when a file that is not a hand-over is imported as the same agent because it was asked for.
const MOVE_OF_A_COPY: &str = "the file does not say the agent was stopped where it was written: if it still runs there, two computers now run one agent";
/// Said when this computer's own file brings its agent back under its id.
const RESTORED_HERE: &str = "this computer wrote the file, the agent is not here any more and this computer has no record of moving it away, so it comes back under its own id; mode copy makes a new agent of it instead";

/// The plan of an import and the lines that say how its mode was chosen. A mode that was asked for is used. With none, a file a
/// hand-over wrote is the same agent arriving; a file this computer wrote for an agent that is gone from it is the same agent
/// restored; any other file is a new agent, since the agent it holds may still be running where it was made.
fn plan_import(state: &AppState, loaded: &Loaded, asked: Option<Mode>, name: Option<&str>, at: &Where) -> Result<(Plan, Vec<String>), SpawnError> {
    let marked = loaded.manifest.was_handed_over();
    let restores = asked.is_none() && !marked && {
        let def = &loaded.parsed.definition;
        let id_free = state.mstore.agent_def_get(&def.uid).ok().flatten().is_none();
        restore::keeps_its_id(&origin::of(state, &loaded.signature), id_free, &restore::kept_record(state, &def.uid))
    };
    let mode = asked.unwrap_or(if marked || restores { Mode::Move } else { Mode::Copy });
    let mut plan = make_plan(state, loaded, mode, name, at)?;
    // A restore the plan refuses (the id's history is still held here) is a copy, with the way to ask for the move named.
    if restores && !plan.blockers.is_empty() {
        let copy = make_plan(state, loaded, Mode::Copy, name, at)?;
        return Ok((copy, vec![COPY_BY_DEFAULT.to_string()]));
    }
    plan.restores = restores;
    let how = match (asked, mode, marked, restores) {
        (None, Mode::Copy, _, _) => vec![COPY_BY_DEFAULT.to_string()],
        (None, Mode::Move, false, true) => vec![RESTORED_HERE.to_string()],
        (_, Mode::Move, false, false) => vec![MOVE_OF_A_COPY.to_string()],
        _ => Vec::new(),
    };
    Ok((plan, how))
}

fn make_plan(state: &AppState, loaded: &Loaded, mode: Mode, asked_name: Option<&str>, at: &Where) -> Result<Plan, SpawnError> {
    make_plan_on(state, loaded, mode, asked_name, at, crate::backend::omarchy::Roots::here().is_omarchy())
}

/// Why a move, which keeps the agent's ids, can't arrive under them: the uid is taken here, or the slug reads as the person
/// or as AgentMux.
fn kept_id_blockers(state: &AppState, uid: &str, slug: &str) -> Vec<String> {
    let taken = state.mstore.agent_def_get(uid).ok().flatten().is_some();
    let taken = taken.then(|| format!("{uid} is already an agent here, so this one cannot arrive under its id; import it as a copy (mode copy) to make a new agent of it"));
    let reserved = crate::backend::reserved_names::check_all(&[slug]).err().map(|e| format!("{e}; import it as a copy (mode copy) to give it a new id"));
    taken.into_iter().chain(reserved).collect()
}

/// [`make_plan`] for a computer that is, or is not, Omarchy.
fn make_plan_on(state: &AppState, loaded: &Loaded, mode: Mode, asked_name: Option<&str>, at: &Where, omarchy_here: bool) -> Result<Plan, SpawnError> {
    let definition = loaded.parsed.definition.clone();
    let mut blockers = Vec::new();
    let mut warnings = Vec::new();
    let mut route_line = String::new();

    let uid = match mode {
        Mode::Move => definition.uid.clone(),
        Mode::Copy => uuid::Uuid::new_v4().to_string(),
    };
    let name = match asked_name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => n.to_string(),
        None if mode == Mode::Copy => format!("{} copy", definition.name),
        None => definition.name.clone(),
    };
    if name.chars().count() > 64 || name.chars().any(char::is_control) {
        blockers.push("the name is longer than 64 characters or not on one line".to_string());
    } else if let Err(e) = crate::backend::reserved_names::check_all(&[name.as_str()]) {
        blockers.push(e.to_string());
    } else if !crate::server::agent_handlers::name_available(&state.mstore, &name) {
        blockers.push(format!("an agent here already goes by {name:?}; give the agent another name with name"));
    }
    if mode == Mode::Move {
        blockers.extend(kept_id_blockers(state, &uid, &definition.slug));
    }
    blockers.extend(at.blockers(&definition.harness));
    let was_container = crate::backend::runtime_adapter::RuntimeKind::of_agent_type(&definition.agent_type).is_container();
    if was_container != at.container {
        warnings.push(format!(
            "it ran {} and runs {} here, as was asked: the files of its working folder are not carried, and a container starts with this computer's image and default limits",
            runtime::name(was_container),
            at.name()
        ));
    } else if at.container {
        warnings.push("it runs in a container here, with this computer's agent image and default limits and a volume of its own: what its container held beyond its working folder is not carried".to_string());
    }
    let origin = origin::of(state, &loaded.signature);
    match &origin {
        Origin::Invalid => blockers.push("the archive's signature does not verify: it was changed after it was written, or not written by the computer it names".to_string()),
        Origin::Unsigned => warnings.push("the archive is not signed, so nothing says which computer wrote it".to_string()),
        Origin::Unpinned => warnings.push("the archive is from an unknown computer: its signature matches the key it carries, and no computer pinned here has that key, so nothing says whose it is".to_string()),
        Origin::Pinned { .. } => {}
    }
    if !loaded.parsed.dropped.is_empty() {
        warnings.push(format!("settings in the archive that were not taken (they arrive at this computer's defaults): {}", loaded.parsed.dropped.join(", ")));
    }
    if let Some(role) = &loaded.parsed.seat_role_dropped {
        warnings.push(format!("the seat role {role:?} is not carried: it is given here, by its own route"));
    }
    if let Some(r) = &definition.route {
        match crate::backend::model_gateway::catalog::validate(&definition.harness, &r.route, &r.model) {
            Ok((route, model)) => route_line = crate::backend::model_gateway::ask::consent_line(&crate::backend::model_gateway::ask::Picked { route, model, harness: definition.harness.clone() }),
            Err(e) => warnings.push(format!("its route {}/{} is not available here ({e}); it will use its harness's own sign-in until a route is chosen", r.route, r.model)),
        }
    }
    if state.global_transcript_store.is_none() {
        warnings.push("this computer has no history store, so the conversation is not placed".to_string());
    }
    if !gets_arrival_note(&definition.harness) {
        warnings.push(format!(
            "it runs on {}: only a Claude agent is given {NOTE_FILE} and {CONVERSATION_FILE} when it starts, so this agent will not read them itself; they are placed in its Personal Memory for a person or another agent to read, and its history is kept as it is",
            definition.harness
        ));
    }
    let (mut cli_source, cli_note) = arriving_cli_source(definition.cli_source.as_deref(), &definition.harness, omarchy_here);
    warnings.extend(cli_note);
    // The computer's own copy is on this computer's PATH, not in a container (the same rule as creating an agent from the picker).
    if at.container && cli_source == AgentCliSource::System {
        cli_source = AgentCliSource::Managed;
        warnings.push(format!(
            "on the computer it came from it ran the {} already installed there; it runs in a container here, which cannot use a copy on this computer, so it runs AgentMux's own copy",
            definition.harness
        ));
    }
    warnings.extend(left_behind(&definition));
    warnings.extend(brought_instructions(&definition).map(|what| format!("the file brings {what}")));
    for kind in &loaded.parsed.oversize_instructions {
        warnings.push(format!("its {kind} instructions are larger than 256 KiB and were not taken"));
    }

    let mut memory = Vec::new();
    let mut sessions = Vec::new();
    for part in &loaded.manifest.parts {
        if let Some(name) = part.path.strip_prefix("memory/") {
            memory.push((name.to_string(), part.size));
        } else if let Some(zone) = place::session_zone(&uid, &part.path) {
            // A conversation is never written into, over or between another: this computer keeps the history of an agent
            // that was deleted here, so the same id may already have one.
            let held = state.global_transcript_store.as_deref().and_then(|g| g.stat(&zone, crate::backend::agent_session::OUTPUT_FILE).ok().flatten()).is_some_and(|f| f.size > 0);
            if held {
                blockers.push(format!("this computer already holds a conversation for {uid} (the history of an agent that was deleted here is kept); import it as a copy (mode copy) to make a new agent of it"));
                break;
            }
            sessions.push((part.path.clone(), part.size));
        }
    }
    Ok(Plan { mode, uid, name, definition, blockers, warnings, memory, sessions, route_line, origin, container: at.container, cli_source, restores: false })
}

/// What `apply` made beyond the plan.
struct Extra {
    memory_placed: Vec<String>,
    memory_skipped: Vec<String>,
    sessions_placed: usize,
    route: Option<(String, String)>,
    seat: bool,
    slug: String,
    warnings: Vec<String>,
    /// The copy the agent runs, as stored: what the answer says, whatever the plan wanted.
    cli_source: AgentCliSource,
}

type Applied = (Loaded, Plan, Extra);

/// The plan was made before the consent wait: what it checked about the name and the id is checked again, now.
fn recheck_after_consent(state: &AppState, plan: &Plan) -> Result<(), SpawnError> {
    let fail = |m: String| refuse(StatusCode::CONFLICT, format!("Agents import: {m}"));
    if !crate::server::agent_handlers::name_available(&state.mstore, &plan.name) {
        return Err(fail(format!("an agent here took the name {:?} while this waited; nothing was made", plan.name)));
    }
    if state.mstore.agent_def_get(&plan.uid).ok().flatten().is_some() {
        return Err(fail(format!("{} became an agent here while this waited; nothing was made", plan.uid)));
    }
    recheck_restore(state, &plan.uid, plan.restores).map_err(fail)
}

/// A restore was allowed by the record its deletion kept; it is looked at again, since a mark may have been put on it since.
fn recheck_restore(state: &AppState, uid: &str, restores: bool) -> Result<(), String> {
    if restores && !restore::kept_record_allows(&restore::kept_record(state, uid)) {
        return Err(format!("the record kept for {uid} changed while this waited, and it no longer allows it to come back under its id; nothing was made. Import the file again"));
    }
    Ok(())
}

/// Makes the agent. One that keeps its id may have been deleted here: its shared record is still where the deletion put it, and
/// a write skips such an id, so it is brought back first, without the mark it may carry (the start gate refuses an agent that
/// has one). A restore, with no mode asked for, only ever clears a retire mark (`recheck_restore`); a move was asked for by
/// name, or is a hand-over the person accepted, and clears whichever there is. Both are put back if the agent could not be
/// made. `kept_id_by` is who imports an agent that keeps its id; `None` makes a copy under an id of its own.
fn insert_agent(state: &AppState, uid: &str, restores: bool, kept_id_by: Option<&str>, def: &mut AgentDefinition) -> Result<(), String> {
    if restores {
        // Looked at once more with the record that is brought back.
        recheck_restore(state, uid, true)?;
    }
    // A kept record that cannot be read stays where it is.
    let kept = match state.mstore.agent_retired_mark_get(uid) {
        Ok(kept) if kept_id_by.is_some() && kept != RetiredMark::Absent => Some(kept),
        _ => None,
    };
    if let Some(kept) = &kept {
        state.mstore.agent_retired_restore(uid).map_err(|e| format!("the agent's kept record could not be brought back: {e}"))?;
        if matches!(kept, RetiredMark::Marked(_)) {
            if let Err(e) = state.mstore.agent_handover_set(uid, None) {
                let _ = state.mstore.agent_retired_keep_again(uid);
                return Err(format!("the agent's retire mark could not be cleared: {e}"));
            }
        }
    }
    state.mstore.agent_def_insert(def).map_err(|e| {
        if let Some(kept) = &kept {
            if let RetiredMark::Marked(mark) = kept {
                let _ = state.mstore.agent_handover_set(uid, Some(mark));
            }
            let _ = state.mstore.agent_retired_keep_again(uid);
        }
        format!("the agent could not be made: {e}")
    })?;
    // A retirement has a row of its own too, which the lists and the scheduler read. It changes only a retired one.
    if let Some(by) = kept_id_by {
        if let Err(e) = state.id_store.retirement_restored(uid, by, agentmux_common::time::now_ms()) {
            tracing::warn!(agent = uid, error = %e, "import: the retirement could not be marked restored; Restore in My Agents does the same");
        }
    }
    Ok(())
}

/// Puts the archive's conversations into the store, a long one part by part in the order of the part names; `zones` is every
/// conversation made so far, for the caller to take back on an error.
fn place_conversations(gfs: &crate::backend::storage::filestore::FileStore, reader: &mut ArchiveReader<std::io::BufReader<std::fs::File>>, plan: &Plan, zones: &mut Vec<String>) -> Result<(), String> {
    let mut parts: Vec<&String> = plan.sessions.iter().map(|(part, _)| part).collect();
    parts.sort();
    for part in parts {
        let Some(zone) = place::session_zone(&plan.uid, part) else { continue };
        let mut bytes = Vec::new();
        reader.read_part(part, &mut bytes).map_err(|e| e.to_string())?;
        // The first part of a conversation makes it; the parts after it, which a long one has, are added at its end.
        let first = !zones.contains(&zone);
        let stripped = place::strip_foreign_marks(&bytes);
        let placed = if first { place::place_session(gfs, &zone, &stripped) } else { place::append_session(gfs, &zone, &stripped) };
        if first {
            zones.push(zone);
        }
        placed.map_err(|e| format!("{part}: {e}"))?;
    }
    Ok(())
}

/// Makes the agent: its conversation, its memory, then the definition, last. A failure takes back what was put.
fn apply(state: &AppState, path: &std::path::Path, loaded: &Loaded, plan: Plan, by: &str) -> Result<Applied, SpawnError> {
    let fail = |m: String| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents import: {m}"));
    let file = std::fs::File::open(path).map_err(|e| fail(format!("cannot open the file again: {e}")))?;
    let mut reader = ArchiveReader::open(std::io::BufReader::new(file), Limits::default()).map_err(|e| fail(e.to_string()))?;
    if reader.manifest() != &loaded.manifest {
        return Err(fail("the file changed while it was being imported; nothing was made".to_string()));
    }
    recheck_after_consent(state, &plan)?;
    let mut extra = Extra { memory_placed: Vec::new(), memory_skipped: Vec::new(), sessions_placed: 0, route: None, seat: false, slug: String::new(), warnings: Vec::new(), cli_source: AgentCliSource::Managed };

    let mut zones: Vec<String> = Vec::new();
    let undo = |zones: &[String], memory: &[String]| {
        if let Some(gfs) = state.global_transcript_store.as_deref() {
            zones.iter().for_each(|z| place::remove_session(gfs, z));
        }
        if let Some(gfs) = state.global_transcript_store.as_deref() {
            place::remove_memory(gfs, &plan.uid, memory);
        }
    };

    if let Some(gfs) = state.global_transcript_store.as_deref() {
        if let Err(e) = place_conversations(gfs, &mut reader, &plan, &mut zones) {
            undo(&zones, &[]);
            return Err(fail(e));
        }
        extra.sessions_placed = zones.len();
    }

    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for (name, size) in &plan.memory {
        match reader.read_part_bytes(&format!("memory/{name}"), place::MAX_MEMORY_FILE_BYTES as u64) {
            Ok(bytes) => files.push((name.clone(), bytes)),
            Err(e) => extra.memory_skipped.push(format!("{name} ({size} bytes): {e}")),
        }
    }
    let taken: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
    let conversation = reader.read_part_bytes("history/transcript.md", 64 << 20).ok().filter(|_| !taken.contains(&CONVERSATION_FILE));
    let facts = NoteFacts {
        name: plan.name.clone(),
        copy: plan.mode == Mode::Copy,
        host_hint: loaded.manifest.source.host_hint.clone(),
        os: loaded.manifest.source.os.clone(),
        app_version: loaded.manifest.source.app_version.clone(),
        signature: origin_line(&plan, loaded),
        dropped: loaded.parsed.dropped.clone(),
        left_out: loaded.parsed.definition.left_out.and_then(|left| left.words()),
        memory_files: plan.memory.len(),
        sessions: plan.conversations(),
        conversation_file: conversation.is_some(),
    };
    let mut notes: Vec<(String, Vec<u8>)> = Vec::new();
    if !taken.contains(&NOTE_FILE) {
        notes.push((NOTE_FILE.to_string(), place::arrival_note(&facts).into_bytes()));
    } else {
        extra.warnings.push(format!("{NOTE_FILE} is a memory file of the archive's own, so no arrival note was written"));
    }
    if let Some(md) = conversation {
        notes.push((CONVERSATION_FILE.to_string(), place::conversation_note(&String::from_utf8_lossy(&md)).into_bytes()));
    }
    files.extend(notes);
    if let Some(gfs) = state.global_transcript_store.as_deref() {
        let done = place::place_memory(gfs, &plan.uid, &files);
        extra.memory_skipped.extend(done.skipped);
        extra.memory_placed = done.placed;
    } else {
        extra.memory_skipped.extend(files.iter().map(|(n, _)| format!("{n}: the memory record is not available")));
    }

    // The agent is made last: it is only then in My Agents.
    let mut def = definition_of(&plan);
    if let Err(e) = insert_agent(state, &plan.uid, plan.restores, matches!(plan.mode, Mode::Move).then_some(by), &mut def) {
        undo(&zones, &extra.memory_placed);
        return Err(fail(e));
    }
    extra.slug = def.slug.clone();
    // My Agents lists instances, not bare definitions, so the agent gets the row a created one has.
    if let Err(e) = crate::server::app_api::agent_define::make_stub_idempotent(&state.mstore, &plan.uid, &def.name, def.created_at) {
        extra.warnings.push(format!("it is not listed in My Agents yet: {e}"));
    }
    // Always written, so an agent arriving on AgentMux's own copy clears what an earlier agent of this id left (a move keeps
    // the id, and a row is not removed with its agent). Not kept is said, and the answer says what is stored.
    match state.mstore.agent_cli_source_set(&plan.uid, plan.cli_source) {
        Ok(()) => extra.cli_source = plan.cli_source,
        Err(e) if plan.cli_source == AgentCliSource::System => {
            extra.warnings.push(format!("it could not be set to run the copy already on this computer, so it runs AgentMux's own copy: {e}"));
        }
        Err(e) => extra.warnings.push(format!("which copy it runs could not be checked, so check it in its settings: {e}")),
    }
    if let Some(r) = &plan.definition.route {
        match crate::backend::model_gateway::launch::set_choice(&state.mstore, &plan.uid, &plan.definition.harness, &r.route, &r.model) {
            Ok(c) => extra.route = Some((c.route, c.model)),
            Err(e) => extra.warnings.push(format!("its route {}/{} was not set: {e}", r.route, r.model)),
        }
    }
    keep_instructions(state, &plan, &mut extra.warnings);
    keep_look(state, &plan, &mut extra.warnings);
    extra.seat = set_seat(state, &plan, &mut extra.warnings);
    place_initiatives(state, &mut reader, &plan, &mut extra.warnings);
    Ok((Loaded { manifest: loaded.manifest.clone(), signature: loaded.signature.clone(), parsed: loaded.parsed.clone() }, plan, extra))
}

/// Whether an import takes the archive's initiatives. Each says who set it, the person among them, so they are taken only
/// with the agent they belong to (a move), from a file a computer known here signed.
fn takes_initiatives(mode: Mode, origin: &Origin) -> bool {
    mode == Mode::Move && origin.verified()
}

fn place_initiatives(state: &AppState, reader: &mut ArchiveReader<std::io::BufReader<std::fs::File>>, plan: &Plan, warnings: &mut Vec<String>) {
    use crate::backend::supervisor::initiative;
    if !reader.manifest().parts.iter().any(|p| p.path == initiative::ARCHIVE_PART) {
        return;
    }
    if !takes_initiatives(plan.mode, &plan.origin) {
        warnings.push("its initiatives were not taken: they are only from a move whose file this computer, or one it pins, signed, since each says who set it".to_string());
        return;
    }
    let placed = reader
        .read_part_bytes(initiative::ARCHIVE_PART, 64 << 10)
        .map_err(|e| e.to_string())
        .and_then(|bytes| initiative::arrive(&state.mstore, &plan.uid, &bytes, agentmux_common::time::now_ms_u64()));
    if let Err(e) = placed {
        warnings.push(format!("its initiatives were not all placed: {e}"));
    }
}

/// An archive's seat that ranks arrives only when the importing agent `by_uid` may give that role
/// ([`crate::backend::agent_seat::may_give_rank`]); otherwise the agent arrives with no seat, and the answer says so.
fn drop_rank_not_theirs_to_give(state: &AppState, plan: &mut Plan, by_uid: &str) {
    let Some(role) = plan.definition.seat.as_ref().map(|s| s.role.clone()) else { return };
    let defs = state.mstore.agent_def_list().unwrap_or_default();
    let current = state.mstore.agent_seat_get(&plan.uid).map(|s| s.role);
    if let Err(why) = crate::backend::agent_seat::may_give_rank(&state.mstore, &defs, Some(by_uid), current.as_deref(), &role) {
        plan.definition.seat = None;
        plan.warnings.push(format!("it arrives with no seat: {why}"));
    }
}

/// Keeps the color and backdrop the archive carried, checked as the file was read.
fn keep_look(state: &AppState, plan: &Plan, warnings: &mut Vec<String>) {
    let look = [("ui:color", &plan.definition.color), (crate::backend::agent_backdrop::CONTENT_TYPE, &plan.definition.backdrop)];
    for (content_type, value) in look {
        let Some(content) = value.clone() else { continue };
        let row = crate::backend::storage::store::AgentContent { agent_id: plan.uid.clone(), content_type: content_type.to_string(), content, updated_at: agentmux_common::time::now_ms() };
        if let Err(e) = state.mstore.agent_content_set(&row) {
            warnings.push(format!("its {content_type} could not be kept: {e}"));
        }
    }
}

/// Keeps the instructions the archive carried. One that could not be kept says why in `warnings`.
fn keep_instructions(state: &AppState, plan: &Plan, warnings: &mut Vec<String>) {
    for (content_type, text) in [("soul", &plan.definition.soul), ("agentmd", &plan.definition.agentmd)] {
        let Some(content) = text.clone() else { continue };
        let row = crate::backend::storage::store::AgentContent { agent_id: plan.uid.clone(), content_type: content_type.to_string(), content, updated_at: agentmux_common::time::now_ms() };
        if let Err(e) = state.mstore.agent_content_set(&row) {
            warnings.push(format!("its {content_type} instructions could not be kept: {e}"));
        }
    }
}

/// Gives the agent the seat the archive named, without its leads (a lead is another agent's uid, meaningless here) and
/// only when the role is one this computer has. Whether it was set; a seat that was not set says why in `warnings`.
fn set_seat(state: &AppState, plan: &Plan, warnings: &mut Vec<String>) -> bool {
    let Some(seat) = &plan.definition.seat else { return false };
    let mut seat = seat.clone();
    seat.lead = None;
    seat.also_leads.clear();
    if !crate::backend::agent_seat::is_role(&seat.role) {
        warnings.push(format!("its seat role {:?} is not a role here, so it has no seat", seat.role));
        return false;
    }
    // One foreman here: an arriving one does not push out this computer's own.
    if seat.role == crate::backend::agent_seat::FOREMAN_ROLE {
        let defs = state.mstore.agent_def_list().unwrap_or_default();
        if crate::backend::agent_seat::foreman_holder(&state.mstore, &defs).is_some_and(|holder| holder != plan.uid) {
            warnings.push("this computer already has a foreman, so it has no seat".to_string());
            return false;
        }
    }
    match state.mstore.agent_seat_set(&plan.uid, Some(&seat)) {
        Ok(()) => true,
        Err(e) => {
            warnings.push(format!("its seat was not set: {e}"));
            false
        }
    }
}

/// The definition this import makes: the archive's allowlisted fields, and nothing a computer decides (no accounts, shell, flags,
/// environment, container image or ambient login). The working folder is this computer's own default for the agent's name, named
/// outright: a blank one makes the memory record treat the folder as shared, so the agent's memory would never be written to it.
/// A container agent has none (its folder is in its container).
fn definition_of(plan: &Plan) -> AgentDefinition {
    let d = &plan.definition;
    let slug = match plan.mode {
        Mode::Move => d.slug.clone(),
        Mode::Copy => agentmux_common::slug::definition_slug(&plan.name),
    };
    let now = agentmux_common::time::now_ms();
    serde_json::from_value(json!({
        "id": plan.uid,
        "slug": slug,
        "name": plan.name,
        "icon": d.icon,
        "provider": d.harness,
        "description": d.description,
        "created_at": now,
        "updated_at": now,
        "auto_start": d.auto_start,
        "restart_on_crash": d.restart_on_crash,
        "idle_timeout_minutes": d.idle_timeout_minutes,
        // Where it runs here: its own runtime unless one was asked for (`runtime`), with this computer's image.
        "agent_type": runtime::agent_type(plan.container),
        "environment": runtime::environment(plan.container),
        "container_image": runtime::image(plan.container),
        "working_directory": if plan.container { String::new() } else { crate::backend::storage::agents::default_agent_working_dir(&plan.name) },
        "branch_label": d.branch_label,
        "conversation_visibility": d.conversation_visibility,
        "is_seeded": 0,
        "user_hidden": 0,
    }))
    .expect("a definition from allowlisted, checked fields")
}

/// Whether an agent of `harness` is given its arrival note and readable conversation when it starts: Personal Memory is read into
/// a Claude agent's start only (a placement rule for each other harness is later work, spec section 7).
fn gets_arrival_note(harness: &str) -> bool {
    harness.eq_ignore_ascii_case("claude")
}

fn report(loaded: &Loaded, plan: &Plan, dry_run: bool, extra: Option<Extra>) -> serde_json::Value {
    let sum = |v: &[(String, u64)]| v.iter().map(|(_, n)| n).sum::<u64>();
    let mut warnings = plan.warnings.clone();
    if let Some(e) = &extra {
        warnings.extend(e.warnings.clone());
        warnings.extend(e.memory_skipped.iter().map(|s| format!("memory file skipped: {s}")));
    }
    let cli_source = extra.as_ref().map_or(plan.cli_source, |e| e.cli_source);
    let mut out = json!({
        "dry_run": dry_run,
        "ok": plan.blockers.is_empty(),
        "mode": if plan.mode == Mode::Move { "move" } else { "copy" },
        "runs": runtime::name(plan.container),
        "agent_id": plan.uid,
        "name": plan.name,
        "source": {
            "computer": loaded.manifest.source.host_hint,
            "os": loaded.manifest.source.os,
            "app_version": loaded.manifest.source.app_version,
            "written_at": loaded.manifest.created_at,
            "signature": origin_line(plan, loaded),
            "verified": plan.origin.verified(),
        },
        "carries": { "memory_files": plan.memory.len(), "memory_bytes": sum(&plan.memory), "conversations": plan.conversations(), "conversation_bytes": sum(&plan.sessions) },
        "dropped_settings": loaded.parsed.dropped,
        "blockers": plan.blockers,
        "warnings": warnings,
        "cli_source": if cli_source == AgentCliSource::System { "system" } else { "managed" },
        "history_note": "The history is carried as it is: a secret that was pasted into a conversation and is not a value AgentMux holds is in it.",
    });
    if let Some(e) = extra {
        out["started"] = json!(false);
        out["slug"] = json!(e.slug);
        out["memory_placed"] = json!(e.memory_placed);
        out["conversations_placed"] = json!(e.sessions_placed);
        out["route"] = json!(e.route.map(|(r, m)| format!("{r}/{m}")));
        out["seat"] = json!(e.seat);
        let told = gets_arrival_note(&plan.definition.harness);
        out["arrival_note_read_at_start"] = json!(told);
        out["next"] = json!(if told {
            "It is in My Agents, stopped. Start it with Agents open. It starts with its Personal Memory, which has arrival-note.md saying where it came from. The note is not sent to it as a message, so ask it to read it."
        } else {
            "It is in My Agents, stopped. Start it with Agents open. Its harness is not given the arrival note or the conversation at its first start, so tell it where it came from yourself; both are in its Personal Memory."
        });
    }
    out
}

/// The text of the card the person decides an import on: what arrives, what the file does not hold, who would pay.
fn card_body(plan: &Plan, loaded: &Loaded) -> String {
    let size: u64 = plan.sessions.iter().chain(plan.memory.iter()).map(|(_, n)| n).sum();
    let left = loaded.parsed.definition.left_out.and_then(|left| left.words());
    let left = left.map_or_else(String::new, |what| format!(" It had {what}, which the file does not hold."));
    let brought = brought_instructions(&loaded.parsed.definition).map_or_else(String::new, |what| format!(" The file brings {what}."));
    format!(
        "From an archive ({}) {}. It adds {} and {} ({}) to My Agents as {}, stopped: nothing starts until someone starts it. The history is carried as it is.{brought}{left}",
        one_line(&loaded.manifest.source.os, 12),
        origin_line(plan, loaded),
        counted(plan.memory.len(), "memory file"),
        counted(plan.conversations(), "conversation"),
        size_words(size),
        one_line(&plan.name, 60),
    ) + &plan.route_line
}

/// The startup instructions the file brings. They were written wherever the file was, which may be a computer nobody
/// here knows, so whoever decides on the import is told they are there and how much there is.
fn brought_instructions(definition: &PortableDefinition) -> Option<String> {
    let size: usize = [&definition.soul, &definition.agentmd].into_iter().flatten().map(String::len).sum();
    (size > 0).then(|| format!("startup instructions of its own ({}), which the agent follows once started", size_words(size as u64)))
}

/// What the agent had that does not come with it, a sentence each.
fn left_behind(definition: &PortableDefinition) -> Vec<String> {
    let mut said = Vec::new();
    if !definition.parent_id.is_empty() {
        said.push("it was a fork or a worker of another agent; that link is not carried".to_string());
    }
    if definition.seat.as_ref().is_some_and(|s| s.lead.is_some() || !s.also_leads.is_empty()) {
        said.push("its seat's lead and further leads are not carried: a lead is another agent, who may not be here".to_string());
    }
    if let Some(what) = definition.left_out.and_then(|left| left.words()) {
        said.push(format!("it had {what}, which the file does not hold: add them again here"));
    }
    said
}

/// "1 memory file", "3 conversations".
fn counted(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// A size as a person reads it: in KiB below a MiB.
fn size_words(bytes: u64) -> String {
    if bytes < 1 << 20 {
        format!("{} KiB", (bytes >> 10).max(1))
    } else {
        format!("{} MiB", bytes >> 20)
    }
}

#[cfg(test)]
#[path = "import/cli_source_tests.rs"]
mod cli_source_tests;
#[cfg(test)]
#[path = "import/left_out_tests.rs"]
mod left_out_tests;
#[cfg(test)]
#[path = "import/listed_tests.rs"]
mod listed_tests;
#[cfg(test)]
#[path = "import/reserved_id_tests.rs"]
mod reserved_id_tests;

#[cfg(test)]
mod initiative_rule_tests {
    use super::origin::Pin;
    use super::*;

    #[test]
    fn initiatives_come_only_with_a_move_that_a_known_computer_signed() {
        let pinned = Origin::Pinned { computer: "desk".to_string(), how: Pin::Lan };
        assert!(takes_initiatives(Mode::Move, &pinned));
        assert!(!takes_initiatives(Mode::Copy, &pinned));
        for unproven in [Origin::Unpinned, Origin::Unsigned, Origin::Invalid] {
            assert!(!takes_initiatives(Mode::Move, &unproven));
        }
    }
}

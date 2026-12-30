// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Ongoing mode (§13, decision 9): "Keep importing from my old tools" for a transition period, 30 days by
//! default and extendable, off with one click, with a per-store toggle. Off unless the person turns it on.
//!
//! The state lives in `move-in/ongoing.json`. Each poll reuses the dry run's consent (stores, extra folders,
//! exclusions), reads the sources only, and imports only sessions the plan's checkpoint does not already
//! hold. Sources are never written, renamed, relinked or deleted.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

use crate::backend::storage::error::StoreError;
use crate::backend::storage::filestore::FileStore;

use super::ingest;
use super::inventory::{self, Inventory, Request, RowState};
use super::plan;
use super::stores::{Home, Tool};

/// The file under `move-in/` holding the ongoing state.
pub const ONGOING_JSON: &str = "ongoing.json";
/// The format version.
pub const ONGOING_VERSION: u32 = 1;
/// The default transition period.
pub const DEFAULT_DAYS: i64 = 30;
/// The longest one extension may add.
pub const MAX_DAYS: i64 = 365;
/// One day in milliseconds.
pub const DAY_MS: i64 = 86_400_000;
/// How often the watcher looks for new sessions.
pub const CHECK_EVERY_MS: i64 = 5 * 60 * 1000;

static STATE_LOCK: Mutex<()> = Mutex::new(());

/// Serialize the short read-modify-write sections of ongoing state, so a person's turn off, extend or store
/// toggle is never overwritten by a poll that read the state earlier.
pub fn lock_state() -> MutexGuard<'static, ()> {
    STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Where "turned off" is noted in the transcript store, which every installed version reads. The record above
/// is one version's own, so going back a version would otherwise find ongoing mode still on there.
const OFF_ZONE: &str = "move-in-ongoing";
const OFF_FILE: &str = "off";

/// Note for every installed version that the person turned ongoing mode off.
pub fn note_off(fs: &FileStore) -> Result<(), String> {
    match fs.make_file(OFF_ZONE, OFF_FILE, Default::default(), Default::default()) {
        Ok(()) | Err(StoreError::AlreadyExists) => Ok(()),
        Err(e) => Err(format!("turning ongoing mode off could not be noted: {e}")),
    }
}

/// Take the note back: the person turned ongoing mode on.
pub fn note_on(fs: &FileStore) -> Result<(), String> {
    match fs.delete_file(OFF_ZONE, OFF_FILE) {
        Ok(()) | Err(StoreError::NotFound) => Ok(()),
        Err(e) => Err(format!("turning ongoing mode on could not be noted: {e}")),
    }
}

/// Whether another version noted a turn off that this version's record doesn't have; the record takes it.
fn turned_off_elsewhere(fs: &FileStore, data_dir: &Path) -> Result<bool, String> {
    if fs.stat(OFF_ZONE, OFF_FILE).map_err(|e| format!("the ongoing mode note could not be read: {e}"))?.is_none() {
        return Ok(false);
    }
    let _state = lock_state();
    if let Some(mut current) = read(data_dir)? {
        stop_polling(&mut current);
        write(data_dir, &current)?;
    }
    Ok(true)
}

/// The ongoing-mode state kept across restarts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub version: u32,
    pub enabled: bool,
    pub plan_id: String,
    pub started_ms: i64,
    pub expires_ms: i64,
    /// The stores being watched, by id (`claude_code`, `codex`, ...).
    pub tools: Vec<String>,
    pub last_check_ms: Option<i64>,
    pub last_success_ms: Option<i64>,
    pub last_imported: usize,
    pub last_failed: usize,
    pub last_error: Option<String>,
    /// The source-file stamp of the last successful check, so an unchanged set of files is not re-parsed.
    #[serde(default)]
    pub last_stamp: Option<String>,
}

/// What the panel and status show about ongoing mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub version: u32,
    pub enabled: bool,
    pub active: bool,
    pub plan_id: String,
    pub started_ms: i64,
    pub expires_ms: i64,
    pub days_left: i64,
    pub tools: Vec<String>,
    pub last_check_ms: Option<i64>,
    pub last_success_ms: Option<i64>,
    pub last_imported: usize,
    pub last_failed: usize,
    pub last_error: Option<String>,
}

/// What one poll did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PollOutcome {
    /// False when the source stamp matched the last check and nothing was scanned.
    pub checked: bool,
    pub imported: usize,
    pub failed: usize,
}

/// The path of the ongoing state.
pub fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(plan::PLAN_ROOT).join(ONGOING_JSON)
}

/// The state, or `None` when the person never turned ongoing mode on.
pub fn read(data_dir: &Path) -> Result<Option<State>, String> {
    let path = path(data_dir);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("the ongoing mode record could not be read: {e}")),
    };
    let state: State = serde_json::from_str(&text).map_err(|e| format!("the ongoing mode record could not be read: {e}"))?;
    if state.version != ONGOING_VERSION {
        return Err(format!("the ongoing mode record was written by another version ({})", state.version));
    }
    Ok(Some(state))
}

/// Write the ongoing state through a temporary file and a rename.
pub fn write(data_dir: &Path, state: &State) -> Result<(), String> {
    let path = path(data_dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("the ongoing mode folder could not be made: {e}"))?;
    }
    let bytes = serde_json::to_vec_pretty(state).map_err(|e| format!("the ongoing mode record could not be written: {e}"))?;
    plan::write_atomic(&path, &bytes).map_err(|e| format!("the ongoing mode record could not be written: {e}"))
}

/// Whether the transition period is on now.
pub fn effective(state: &State, now_ms: i64) -> bool {
    state.enabled && now_ms < state.expires_ms
}

/// Whether a poll is due now.
pub fn due(state: &State, now_ms: i64, interval_ms: i64) -> bool {
    effective(state, now_ms)
        && state.last_check_ms.is_none_or(|last| now_ms.saturating_sub(last) >= interval_ms)
}

/// Turn ongoing mode on for `plan_id` with the plan's consented stores (empty means every store).
pub fn start(data_dir: &Path, plan_id: &str, now_ms: i64, tools: Vec<String>) -> Result<State, String> {
    let tools = checked_tools(tools)?;
    let state = State {
        version: ONGOING_VERSION,
        enabled: true,
        plan_id: plan_id.to_string(),
        started_ms: now_ms,
        expires_ms: now_ms.saturating_add(DEFAULT_DAYS * DAY_MS),
        tools,
        last_check_ms: None,
        last_success_ms: None,
        last_imported: 0,
        last_failed: 0,
        last_error: None,
        last_stamp: None,
    };
    write(data_dir, &state)?;
    Ok(state)
}

/// Extend the transition period by `days` (default 30), from the later of now and the current expiry.
pub fn extend(state: &mut State, now_ms: i64, days: Option<i64>) -> Result<(), String> {
    let days = days.unwrap_or(DEFAULT_DAYS);
    if !(1..=MAX_DAYS).contains(&days) {
        return Err(format!("days must be between 1 and {MAX_DAYS}"));
    }
    let base = state.expires_ms.max(now_ms);
    state.expires_ms = base.saturating_add(days * DAY_MS);
    state.enabled = true;
    Ok(())
}

/// Turn ongoing mode off in one click.
pub fn stop_polling(state: &mut State) {
    state.enabled = false;
}

/// Toggle one store watched by ongoing mode.
pub fn set_tool(state: &mut State, tool: &str, enabled: bool) -> Result<(), String> {
    if Tool::of_id(tool).is_none() {
        return Err(format!("no store called {tool}"));
    }
    if enabled {
        if !state.tools.iter().any(|t| t == tool) {
            state.tools.push(tool.to_string());
            state.tools.sort();
        }
    } else {
        state.tools.retain(|t| t != tool);
    }
    Ok(())
}

/// The status the panel and status route show for a state at `now_ms`.
pub fn status_of(state: &State, now_ms: i64) -> Status {
    let active = effective(state, now_ms);
    let left = state.expires_ms - now_ms;
    let days_left = if active && left > 0 { (left + DAY_MS - 1) / DAY_MS } else { 0 };
    Status {
        version: state.version,
        enabled: state.enabled,
        active,
        plan_id: state.plan_id.clone(),
        started_ms: state.started_ms,
        expires_ms: state.expires_ms,
        days_left,
        tools: state.tools.clone(),
        last_check_ms: state.last_check_ms,
        last_success_ms: state.last_success_ms,
        last_imported: state.last_imported,
        last_failed: state.last_failed,
        last_error: state.last_error.clone(),
    }
}

/// The default store list for a plan: its consented stores, or every importable store when it consented to
/// every store (an empty list means all).
pub fn tools_for_plan(inventory: &Inventory) -> Vec<String> {
    if inventory.consent.tools.is_empty() {
        return Tool::ALL.iter().filter(|t| t.capability().importable()).map(|t| t.id().to_string()).collect();
    }
    inventory.consent.tools.iter().filter(|id| Tool::of_id(id).is_some()).cloned().collect()
}

fn checked_tools(tools: Vec<String>) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for id in tools {
        if Tool::of_id(&id).is_none() {
            return Err(format!("no store called {id}"));
        }
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out.sort();
    Ok(out)
}

/// Write a poll's result back onto the state as it is now, keeping any stop, extend or store toggle made
/// while the poll was reading the sources. Skips if the ongoing plan changed in the meantime.
fn record_progress(
    data_dir: &Path,
    started: &State,
    now_ms: i64,
    imported: Option<(usize, usize, String)>,
) -> Result<(), String> {
    let _state = lock_state();
    let Some(mut current) = read(data_dir)? else { return Ok(()) };
    if current.plan_id != started.plan_id {
        return Ok(());
    }
    current.last_check_ms = Some(now_ms);
    match imported {
        Some((imported, failed, stamp)) => {
            current.last_success_ms = Some(now_ms);
            current.last_imported = imported;
            current.last_failed = failed;
            current.last_error = None;
            // A failed session was not imported: leave the stamp unset so the next poll retries it.
            current.last_stamp = if failed == 0 { Some(stamp) } else { None };
        }
        None => current.last_error = None,
    }
    write(data_dir, &current)
}

/// Run one poll from the plan's saved consent. Only sessions not already in the plan's checkpoint are handed
/// to the importer; the sources are read only.
pub fn poll(fs: &FileStore, data_dir: &Path, home: Home, now_ms: i64) -> Result<PollOutcome, String> {
    poll_after_scan(fs, data_dir, home, now_ms, || {})
}

/// [`poll`], with `scanned` run between reading the sources and importing from them: where a test turns it off.
fn poll_after_scan(
    fs: &FileStore,
    data_dir: &Path,
    home: Home,
    now_ms: i64,
    scanned: impl FnOnce(),
) -> Result<PollOutcome, String> {
    let state = read(data_dir)?.ok_or("ongoing mode is off")?;
    if !effective(&state, now_ms) {
        return Err(if state.enabled {
            "the transition period has ended; extend it to keep importing".to_string()
        } else {
            "ongoing mode is off".to_string()
        });
    }
    if turned_off_elsewhere(fs, data_dir)? {
        return Ok(PollOutcome::default());
    }
    if state.tools.is_empty() {
        record_progress(data_dir, &state, now_ms, None)?;
        return Ok(PollOutcome::default());
    }
    let inventory = plan::read(data_dir, &state.plan_id).ok_or("the plan for ongoing mode could not be read")?;
    let request = request_from(&inventory, &state, home, now_ms);
    let stamp = inventory::source_stamp(&request);
    if state.last_stamp.as_deref() == Some(stamp.as_str()) {
        record_progress(data_dir, &state, now_ms, None)?;
        return Ok(PollOutcome::default());
    }
    let mut found = inventory::scan(&request);
    let checkpoint = ingest::read_checkpoint(data_dir, &state.plan_id)?;
    found.sessions.retain(|row| {
        row.state == RowState::Parsed
            && !row
                .content_hash
                .as_deref()
                .is_some_and(|hash| checkpoint.entries.iter().any(|e| e.tool == row.tool && e.source_hash == hash))
    });
    // The scan makes its own plan id; what it imports belongs to the ongoing plan's folder, checkpoint and undo.
    found.plan_id = state.plan_id.clone();
    scanned();
    // Reading the sources takes a while: the person may have turned it, or a tool, off since.
    let Some(still) = read(data_dir)?.filter(|s| effective(s, now_ms)) else {
        return Ok(PollOutcome::default());
    };
    found.sessions.retain(|row| still.tools.contains(&row.tool));
    let report = ingest::run(fs, &found, data_dir)?;
    // What is new reaches the agent made for its folder, not only the store; with no domain map, it reaches nobody.
    let made = plan::read_ready(data_dir, &state.plan_id)?;
    if let (Some(mut ready), Some(map)) = (made, plan::read_domains(data_dir, &state.plan_id)?) {
        if super::create::take_new_sessions(&mut ready, &map, &found.sessions) > 0 {
            plan::write_ready(data_dir, &ready).map_err(|e| format!("the agents could not be given the new sessions: {e}"))?;
        }
    }
    let _ = super::manifest::refresh(data_dir, &state.plan_id, now_ms);
    let imported = report.imported + report.appended;
    let failed = report.failed.len();
    record_progress(data_dir, &state, now_ms, Some((imported, failed, stamp)))?;
    Ok(PollOutcome { checked: true, imported, failed })
}

fn request_from(inventory: &Inventory, state: &State, home: Home, now_ms: i64) -> Request {
    let tools = state.tools.iter().filter_map(|id| Tool::of_id(id)).collect::<Vec<_>>();
    Request {
        home,
        extra_folders: inventory.consent.extra_folders.iter().map(PathBuf::from).collect(),
        exclusions: inventory.consent.exclusions.clone(),
        tools,
        consent: plan::Consent { model: false, ..inventory.consent.clone() },
        now_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::move_in::plan::Consent;
    use crate::backend::move_in::domains::{self, DomainState};
    use crate::backend::move_in::stores::Os;
    use crate::backend::move_in::{inventory, Tool};
    use std::path::Path;

    fn data_dir(dir: &Path) -> PathBuf {
        dir.join("data")
    }

    const CLAUDE_ONE: &str = concat!(
        r#"{"type":"user","sessionId":"s1","cwd":"/work/site","timestamp":"2026-12-01T10:00:00.000Z","message":{"role":"user","content":"why is it slow?"}}"#,
        "\n"
    );

    fn scanned(dir: &Path) -> Inventory {
        let projects = dir.join(".claude").join("projects").join("-work-site");
        std::fs::create_dir_all(&projects).unwrap();
        std::fs::write(projects.join("s1.jsonl"), CLAUDE_ONE).unwrap();
        inventory::scan(&inventory::Request {
            home: Home::for_os(Os::Linux, dir),
            extra_folders: Vec::new(),
            exclusions: Vec::new(),
            tools: vec![Tool::ClaudeCode],
            consent: Consent { model: false, tools: vec!["claude_code".into()], extra_folders: Vec::new(), exclusions: Vec::new() },
            now_ms: 1_700_000_000_000,
        })
    }

    #[test]
    fn ongoing_mode_is_off_until_started_and_expires_after_thirty_days() {
        let dir = tempfile::tempdir().unwrap();
        let data = data_dir(dir.path());
        assert_eq!(read(&data).unwrap(), None);
        let mut state = start(&data, "p1", 1_000, vec!["claude_code".into()]).unwrap();
        assert!(effective(&state, 1_001));
        assert_eq!(state.expires_ms, 1_000 + 30 * DAY_MS);
        assert!(!effective(&state, state.expires_ms + 1));
        let base = state.expires_ms + 1;
        extend(&mut state, base, Some(10)).unwrap();
        assert_eq!(state.expires_ms, 1_000 + 30 * DAY_MS + 1 + 10 * DAY_MS);
        stop_polling(&mut state);
        assert!(!effective(&state, 1_001));
        assert!(extend(&mut state, 1_001, Some(0)).is_err());
        assert!(extend(&mut state, 1_001, Some(MAX_DAYS + 1)).is_err());
    }

    #[test]
    fn per_store_toggles_validate_and_keep_the_list_sorted() {
        let dir = tempfile::tempdir().unwrap();
        let data = data_dir(dir.path());
        let mut state = start(&data, "p1", 1_000, vec!["codex".into(), "claude_code".into()]).unwrap();
        assert_eq!(state.tools, vec!["claude_code", "codex"]);
        set_tool(&mut state, "claude_code", false).unwrap();
        assert_eq!(state.tools, vec!["codex"]);
        assert!(set_tool(&mut state, "nope", true).is_err());
        set_tool(&mut state, "codex", false).unwrap();
        assert!(state.tools.is_empty());
    }

    #[test]
    fn a_poll_imports_only_sessions_not_in_the_checkpoint_and_reads_sources_only() {
        let home = tempfile::tempdir().unwrap();
        let inv = scanned(home.path());
        let data = data_dir(home.path());
        let fs = FileStore::open_in_memory().unwrap();
        plan::write(&data, &inv).unwrap();
        let mut state = start(&data, &inv.plan_id, 1_000, vec!["claude_code".into()]).unwrap();
        state.last_check_ms = None;
        write(&data, &state).unwrap();
        let source = home.path().join(".claude/projects/-work-site/s1.jsonl");
        let before = std::fs::read(&source).unwrap();
        let out = poll(&fs, &data, Home::for_os(Os::Linux, home.path()), 2_000).unwrap();
        assert!(out.checked);
        assert_eq!((out.imported, out.failed), (1, 0));
        assert_eq!(std::fs::read(&source).unwrap(), before, "the source is untouched");
        let again = poll(&fs, &data, Home::for_os(Os::Linux, home.path()), 2_001).unwrap();
        assert!(!again.checked, "nothing changed, so the sources were not scanned again");
        // A new session file is picked up on the next check.
        let second = home.path().join(".claude/projects/-work-site/s2.jsonl");
        std::fs::write(
            &second,
            CLAUDE_ONE.replace("\"s1\"", "\"s2\"").replace("why is it slow?", "why is it slow now?"),
        )
        .unwrap();
        let fresh = poll(&fs, &data, Home::for_os(Os::Linux, home.path()), 2_002).unwrap();
        assert!(fresh.checked);
        assert_eq!(fresh.imported, 1);
        let book = ingest::read_checkpoint(&data, &inv.plan_id).unwrap();
        assert_eq!(book.entries.len(), 2);
    }

    #[test]
    fn a_poll_reads_again_only_the_sessions_that_changed() {
        let home = tempfile::tempdir().unwrap();
        let inv = scanned(home.path());
        let data = data_dir(home.path());
        let fs = FileStore::open_in_memory().unwrap();
        plan::write(&data, &inv).unwrap();
        start(&data, &inv.plan_id, 1_000, vec!["claude_code".into()]).unwrap();
        let second = home.path().join(".claude/projects/-work-site/s2.jsonl");
        let s2 = CLAUDE_ONE.replace("\"s1\"", "\"s2\"").replace("why is it slow?", "and this one?");
        std::fs::write(&second, &s2).unwrap();
        let home_of = || Home::for_os(Os::Linux, home.path());
        assert_eq!(poll(&fs, &data, home_of(), 2_000).unwrap().imported, 2);

        std::fs::write(&second, format!("{s2}{}", s2.replace("and this one?", "still there?"))).unwrap();
        let read_before = ingest::PARSED_SOURCES.with(|n| n.get());
        let out = poll(&fs, &data, home_of(), 3_000).unwrap();
        assert_eq!((out.imported, out.failed), (1, 0));
        assert_eq!(ingest::PARSED_SOURCES.with(|n| n.get()) - read_before, 1, "the unchanged session was not read again");
    }

    #[test]
    fn turning_it_off_while_a_check_reads_the_sources_imports_nothing() {
        let home = tempfile::tempdir().unwrap();
        let inv = scanned(home.path());
        let data = data_dir(home.path());
        let fs = FileStore::open_in_memory().unwrap();
        plan::write(&data, &inv).unwrap();
        let mut state = start(&data, &inv.plan_id, 1_000, vec!["claude_code".into()]).unwrap();
        state.last_check_ms = None;
        write(&data, &state).unwrap();

        let out = poll_after_scan(&fs, &data, Home::for_os(Os::Linux, home.path()), 2_000, || {
            let _held = lock_state();
            let mut off = read(&data).unwrap().unwrap();
            stop_polling(&mut off);
            write(&data, &off).unwrap();
        })
        .unwrap();

        assert!(!out.checked);
        assert!(ingest::read_checkpoint(&data, &inv.plan_id).unwrap().entries.is_empty());
    }

    /// What an agent made for `/work/site` holds after a second session appears there and one check runs, with
    /// the domain map changed by `edit` first.
    fn held_after_a_new_session(edit: impl FnOnce(&mut DomainState)) -> Vec<String> {
        let home = tempfile::tempdir().unwrap();
        let inv = scanned(home.path());
        let data = data_dir(home.path());
        let fs = FileStore::open_in_memory().unwrap();
        plan::write(&data, &inv).unwrap();
        start(&data, &inv.plan_id, 1_000, vec!["claude_code".into()]).unwrap();
        let mut map = domains::build(&inv, 1);
        let own = map.domains[0].id.clone();
        edit(&mut map);
        plan::write_domains(&data, &map).unwrap();
        let ready: super::super::create::ReadyState = serde_json::from_value(serde_json::json!({
            "version": 1, "planId": inv.plan_id, "createdMs": 1, "undoneMs": null,
            "agents": [{
                "proposedId": "a-1", "domainId": own, "domainName": "Site", "definitionId": "def-1", "slug": "webby",
                "name": "Webby", "provider": "claude", "workspace": "/work/site", "workspaceCreated": false,
                "instanceStubId": null, "createdMs": 1,
                "sessions": [{ "tool": "claude_code", "sessionId": "s1", "path": "/p", "cwd": "/work/site", "startedMs": 1, "endedMs": 2, "messages": 1 }],
            }],
        }))
        .unwrap();
        plan::write_ready(&data, &ready).unwrap();
        let second = home.path().join(".claude/projects/-work-site/s2.jsonl");
        std::fs::write(&second, CLAUDE_ONE.replace("\"s1\"", "\"s2\"").replace("why is it slow?", "and this one?")).unwrap();

        poll(&fs, &data, Home::for_os(Os::Linux, home.path()), 2_000).unwrap();

        let held = plan::read_ready(&data, &inv.plan_id).unwrap().unwrap().agents[0].sessions.clone();
        held.into_iter().map(|s| s.session_id).collect()
    }

    #[test]
    fn a_new_session_of_an_agents_project_is_given_to_that_agent() {
        assert_eq!(held_after_a_new_session(|_| {}), ["s1", "s2"]);
    }

    #[test]
    fn a_new_session_is_given_to_no_agent_unless_the_folder_is_wholly_its_own() {
        // Part of the folder's work was split off into another domain.
        let shared = |private: bool| {
            move |map: &mut DomainState| {
                let mut other = map.domains[0].clone();
                other.id = "d-other".into();
                other.private = private;
                other.sessions[0].session_id = "s0".into();
                map.domains.push(other);
            }
        };
        // A folder above that was marked: a private one covers this folder too, a skipped one does not.
        let above = |private: bool| {
            move |map: &mut DomainState| {
                let mut other = map.domains[0].clone();
                other.id = "d-above".into();
                other.private = private;
                other.skipped = !private;
                other.sessions[0].session_id = "s0".into();
                other.sessions[0].cwd = Some("/work".into());
                map.domains.push(other);
            }
        };
        assert_eq!(held_after_a_new_session(above(true)), ["s1"]);
        assert_eq!(held_after_a_new_session(above(false)), ["s1", "s2"]);
        assert_eq!(held_after_a_new_session(shared(true)), ["s1"]);
        assert_eq!(held_after_a_new_session(shared(false)), ["s1"]);
        assert_eq!(held_after_a_new_session(|map| map.domains[0].private = true), ["s1"]);
        assert_eq!(held_after_a_new_session(|map| map.domains[0].skipped = true), ["s1"]);
    }

    #[test]
    fn a_poll_result_keeps_a_stop_extend_or_toggle_made_while_it_ran() {
        let dir = tempfile::tempdir().unwrap();
        let data = data_dir(dir.path());
        let started = start(&data, "p1", 1_000, vec!["claude_code".into(), "codex".into()]).unwrap();
        let mut stopped = started.clone();
        stop_polling(&mut stopped);
        stopped.expires_ms = 999_999;
        stopped.tools = vec!["codex".into()];
        write(&data, &stopped).unwrap();
        record_progress(&data, &started, 2_000, Some((3, 1, "stamp".into()))).unwrap();
        let current = read(&data).unwrap().unwrap();
        assert!(!current.enabled, "the person's turn off is kept");
        assert_eq!(current.expires_ms, 999_999, "an extend is kept");
        assert_eq!(current.tools, vec!["codex".to_string()], "a store toggle is kept");
        assert_eq!((current.last_imported, current.last_failed), (3, 1));
        assert!(current.last_stamp.is_none(), "a failed session is retried on the next poll");
        record_progress(&data, &started, 2_100, Some((3, 0, "clean".into()))).unwrap();
        assert_eq!(read(&data).unwrap().unwrap().last_stamp.as_deref(), Some("clean"));
    }

    #[test]
    fn a_turn_off_noted_by_another_version_stops_this_one() {
        let home = tempfile::tempdir().unwrap();
        let inv = scanned(home.path());
        let data = data_dir(home.path());
        let fs = FileStore::open_in_memory().unwrap();
        plan::write(&data, &inv).unwrap();
        start(&data, &inv.plan_id, 1_000, vec!["claude_code".into()]).unwrap();
        note_off(&fs).unwrap();
        note_off(&fs).unwrap();
        let out = poll(&fs, &data, Home::for_os(Os::Linux, home.path()), 2_000).unwrap();
        assert!(!out.checked);
        assert!(!read(&data).unwrap().unwrap().enabled, "the panel shows it off");
        assert!(ingest::read_checkpoint(&data, &inv.plan_id).unwrap().entries.is_empty());

        note_on(&fs).unwrap();
        note_on(&fs).unwrap();
        start(&data, &inv.plan_id, 3_000, vec!["claude_code".into()]).unwrap();
        assert_eq!(poll(&fs, &data, Home::for_os(Os::Linux, home.path()), 4_000).unwrap().imported, 1);
    }

    #[test]
    fn a_stopped_or_expired_state_does_not_poll() {
        let home = tempfile::tempdir().unwrap();
        let inv = scanned(home.path());
        let data = data_dir(home.path());
        let fs = FileStore::open_in_memory().unwrap();
        plan::write(&data, &inv).unwrap();
        let mut state = start(&data, &inv.plan_id, 1_000, vec!["claude_code".into()]).unwrap();
        stop_polling(&mut state);
        write(&data, &state).unwrap();
        assert!(poll(&fs, &data, Home::for_os(Os::Linux, home.path()), 2_000).err().unwrap().contains("off"));
        let mut state = start(&data, &inv.plan_id, 1_000, vec!["claude_code".into()]).unwrap();
        state.expires_ms = 1_500;
        write(&data, &state).unwrap();
        assert!(poll(&fs, &data, Home::for_os(Os::Linux, home.path()), 2_000).err().unwrap().contains("ended"));
        assert!(due(&state, 1_499, CHECK_EVERY_MS));
        assert!(!due(&state, 2_000, CHECK_EVERY_MS));
    }
}

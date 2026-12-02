// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Queueing and running a personal-memory dream (docs/specs/SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27.md
//! §3, §5, §10 step 2): `queue_dream` adds one to the record, `run_next` takes the queued dream the schedule says may
//! run now and runs one pass over the agent's memory files, and `start_loop` calls it once a minute.
//!
//! Dreams are **off until the person turns them on** (`dreams:enabled` in settings, default off): while off every queued
//! dream waits and nothing is sent to a model. The model (`dreams:model`) and the most tokens one pass reads
//! (`dreams:maxtokens`) are settings too. The account is the dreamed agent's own (`dream_model`).
//!
//! Not here yet: the triggers that queue a dream by themselves (a compaction, idle, the nightly sweep), the session text
//! a pass reads (`sessions` is empty: a pass reads the memory files only), and Global Memory.

use std::future::Future;
use std::path::Path;
use std::time::UNIX_EPOCH;

use super::{AppState, SelfOwner};
use crate::backend::memory::dream_model::{self, Route, DEFAULT_MODEL};
use crate::backend::memory::dream_prompt::Caps;
use crate::backend::memory::dream_proposal::MemoryFile;
use crate::backend::memory::native_files::{agent_dream_account, DreamAccount};
use crate::backend::memory::dream_runner::{run, CallFailed, End, ModelAnswer, Pass};
use crate::backend::memory::dream_schedule::{pick, Candidate, Signals};
use crate::backend::storage::agent_native_memory_versions::content_hash;
use crate::backend::storage::dreams::{memory_kind, state as dstate, trigger, Dream};

pub(crate) const SETTING_ENABLED: &str = "dreams:enabled";
pub(crate) const SETTING_MODEL: &str = "dreams:model";
pub(crate) const SETTING_MAX_TOKENS: &str = "dreams:maxtokens";

/// What the person set for Dreams.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Settings {
    pub enabled: bool,
    pub model: String,
    /// The most tokens a pass reads, counted at the measured rate: the notes that do not fit are left out and the entry says so.
    pub max_tokens: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self { enabled: false, model: DEFAULT_MODEL.to_string(), max_tokens: Caps::default().max_input_tokens }
    }
}

pub(crate) fn settings_from_extra(extra: &std::collections::HashMap<String, serde_json::Value>) -> Settings {
    let d = Settings::default();
    Settings {
        enabled: extra.get(SETTING_ENABLED).and_then(|v| v.as_bool()).unwrap_or(d.enabled),
        model: extra.get(SETTING_MODEL).and_then(|v| v.as_str()).filter(|m| !m.trim().is_empty()).map(str::to_string).unwrap_or(d.model),
        max_tokens: extra.get(SETTING_MAX_TOKENS).and_then(|v| v.as_u64()).filter(|n| *n >= 1_000).unwrap_or(d.max_tokens),
    }
}

fn settings(state: &AppState) -> Settings {
    settings_from_extra(&state.config_watcher.get_settings().extra)
}

/// Queue a dream of an agent's personal memory. One at a time per agent: an agent that has a dream queued or running
/// gets none more.
pub(crate) fn queue_dream(state: &AppState, agent_id: &str, trigger_kind: &str, now_ms: i64) -> Result<String, String> {
    const L: &str = "dream.queue";
    let agent = state
        .mstore
        .agent_def_get(agent_id)
        .map_err(|e| format!("{L}: store: {e}"))?
        .ok_or_else(|| format!("{L}: no agent {agent_id}"))?;
    if agent.is_seeded != 0 {
        return Err(format!("{L}: {} is a template, not an agent with a memory", agent.name));
    }
    let open = state
        .id_store
        .dream_list(Some(memory_kind::PERSONAL), Some(&agent.id), None, 50)
        .map_err(|e| format!("{L}: store: {e}"))?;
    if let Some(d) = open.iter().find(|d| d.state == dstate::QUEUED || d.state == dstate::RUNNING) {
        return Err(format!("{L}: a dream of this memory is already {}", d.state));
    }
    let id = uuid::Uuid::new_v4().to_string();
    state
        .id_store
        .dream_insert(&Dream::queued(&id, memory_kind::PERSONAL, &agent.id, trigger_kind, now_ms))
        .map_err(|e| format!("{L}: store: {e}"))?;
    Ok(id)
}

/// The memory folder's notes, newest change first, each with its hash. Files that are not `.md` notes are not memory.
fn memory_files(dir: &Path) -> Result<Vec<MemoryFile>, String> {
    let mut rows: Vec<(std::time::SystemTime, MemoryFile)> = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("read_dir: {e}")),
    };
    for entry in entries {
        let entry = entry.map_err(|e| format!("read_dir: {e}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(meta) = entry.metadata() else { continue };
        if !name.ends_with(".md") || !meta.is_file() {
            continue;
        }
        let text = String::from_utf8_lossy(&std::fs::read(entry.path()).map_err(|e| format!("{name}: {e}"))?).into_owned();
        rows.push((meta.modified().unwrap_or(UNIX_EPOCH), MemoryFile { hash: content_hash(&text), name, text }));
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    Ok(rows.into_iter().map(|(_, f)| f).collect())
}

/// What `run_next` hands the model call: the model and the account's config folder (`None`: the default sign-in).
pub(crate) struct Call {
    pub model: String,
    pub config_dir: Option<String>,
}

/// Run the one queued dream the schedule allows now, if any: returns its id and how it ended. `account` says which account
/// an agent's pass runs on; `call` makes the model call for the pass. `call` is not called when a rule holds the pass back,
/// nor when the agent's account cannot be resolved: that pass is held with the reason, and no other account is tried.
pub(crate) async fn run_next<A, C, Fut>(state: &AppState, settings: &Settings, now_ms: i64, account: A, call: C) -> Result<Option<(String, End)>, String>
where
    A: FnOnce(&str) -> DreamAccount,
    C: FnOnce(Call, String) -> Fut,
    Fut: Future<Output = Result<ModelAnswer, CallFailed>>,
{
    const L: &str = "dream.run";
    let all = state.id_store.dream_list(Some(memory_kind::PERSONAL), None, None, 50).map_err(|e| format!("{L}: store: {e}"))?;
    let queued: Vec<&Dream> = all.iter().filter(|d| d.state == dstate::QUEUED).collect();
    if queued.is_empty() {
        return Ok(None);
    }
    let signals = Signals { paused: !settings.enabled, pass_running: all.iter().any(|d| d.state == dstate::RUNNING), ..Default::default() };
    // What each candidate's memory holds. A memory that cannot be read is left out of this round and logged.
    let mut facts: Vec<(&Dream, std::path::PathBuf, Vec<MemoryFile>)> = Vec::new();
    for d in queued {
        let read = SelfOwner::Uid(&d.agent_id).dir_for_write(&state.mstore).map_err(|e| e.to_string()).and_then(|dir| memory_files(&dir).map(|f| (dir, f)));
        match read {
            Ok((dir, files)) => facts.push((d, dir, files)),
            Err(e) => tracing::warn!(dream = %d.id, "{L}: the memory could not be read: {e}"),
        }
    }
    let candidates: Vec<Candidate> = facts
        .iter()
        .map(|(d, _, files)| Candidate {
            dream: d,
            agent_mid_turn: false,
            memory_changed: true,
            new_session_text: false,
            conflict_copies: files.iter().filter(|f| f.name.contains("__conflict_")).count(),
            memory_bytes: files.iter().map(|f| f.text.len() as u64).sum(),
            spent_today_micro_usd: 0,
        })
        .collect();
    let Some(i) = pick(&candidates, &signals) else { return Ok(None) };
    let (dream, _dir, files) = &facts[i];
    let (config_dir, unusable) = match account(&dream.agent_id) {
        DreamAccount::Dir(dir) => (Some(dir), None),
        DreamAccount::Default => (None, None),
        DreamAccount::Unresolved(why) => (None, Some(why)),
    };
    let pass = Pass {
        dream_id: &dream.id,
        memory_kind: &dream.memory_kind,
        files,
        sessions: &[],
        protected: &[],
        caps: Caps { max_input_tokens: settings.max_tokens, ..Caps::default() },
        max_file_bytes: crate::server::native_memory_handlers::MAX_MEMORY_FILE_BYTES as usize,
    };
    let route = Call { model: settings.model.clone(), config_dir };
    let end = run(&state.id_store, &pass, now_ms, move |prompt| async move {
        if let Some(reason) = unusable {
            return Err(CallFailed { reason, spent: None, skip: true });
        }
        call(route, prompt).await
    })
    .await?;
    Ok(Some((dream.id.clone(), end)))
}

/// How long a pass may be `running` before it is taken for dead: the gate and the call each have the call limit, and a
/// minute is left for reading the notes and writing the record.
const STALE_AFTER_MS: i64 = 2 * dream_model::CALL_TIMEOUT.as_millis() as i64 + 60_000;

/// End the dreams left `running` by a srv that quit, or by a loop that died, mid-pass: nothing else moves them, and a
/// `running` dream blocks every later pass and its agent's next dream. A dream running for `older_than_ms` or more is
/// moved to `failed`; `0` at startup takes them all, since no pass of this srv has begun. Returns how many it ended.
pub(crate) fn sweep_interrupted(state: &AppState, now_ms: i64, older_than_ms: i64) -> usize {
    let Ok(all) = state.id_store.dream_list(Some(memory_kind::PERSONAL), None, None, 200) else { return 0 };
    let mut ended = 0;
    for d in all.iter().filter(|d| d.state == dstate::RUNNING) {
        let since = d.started_at_ms.unwrap_or(d.created_at_ms);
        if now_ms.saturating_sub(since) < older_than_ms {
            continue;
        }
        match state.id_store.dream_move(&d.id, dstate::RUNNING, dstate::FAILED, "interrupted: the pass did not end (srv quit or the pass stopped)", "", now_ms) {
            Ok(true) => ended += 1,
            Ok(false) => {}
            Err(e) => tracing::warn!(dream = %d.id, "dream.sweep: {e}"),
        }
    }
    ended
}

/// The real call: the CLI of the provider, on the agent's account.
async fn call_cli(c: Call, prompt: String) -> Result<ModelAnswer, CallFailed> {
    let Some(cli_path) = crate::ambient::cli_locator::locate("claude").await else {
        return Err(CallFailed::from("the Claude CLI is not installed".to_string()));
    };
    dream_model::invoke(&Route { cli_path, model: c.model, config_dir: c.config_dir }, &prompt).await
}

/// One round of the loop: nothing happens while Dreams are off.
pub(crate) async fn tick(state: &AppState) {
    let settings = settings(state);
    if !settings.enabled {
        return;
    }
    let now = agentmux_common::time::now_ms();
    let ended = sweep_interrupted(state, now, STALE_AFTER_MS);
    if ended > 0 {
        tracing::warn!(ended, "dream pass: ended passes that ran past the limit");
    }
    match run_next(state, &settings, now, |id| agent_dream_account(&state.mstore, id), call_cli).await {
        Ok(Some((id, end))) => tracing::info!(dream = %id, ?end, "dream pass ended"),
        Ok(None) => {}
        Err(e) => tracing::warn!("dream pass: {e}"),
    }
}

/// Start the loop once per srv: a round a minute. Without a runtime (a test that registers every handler) it starts
/// nothing and a later call may still start it.
pub(crate) fn start_loop(state: &AppState) {
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
    if STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let state = state.clone();
    runtime.spawn(async move {
        // A pass left `running` by the srv that quit before this one is over: nothing of this srv has begun.
        let ended = sweep_interrupted(&state, agentmux_common::time::now_ms(), 0);
        if ended > 0 {
            tracing::warn!(ended, "dream pass: ended passes interrupted by the last srv");
        }
        let mut every = tokio::time::interval(std::time::Duration::from_secs(60));
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            every.tick().await;
            tick(&state).await;
        }
    });
}

/// A pass the person asked for: queued as a `person` dream, which the loop runs at its next round.
pub(crate) fn dream_now(state: &AppState, agent_id: &str, now_ms: i64) -> Result<String, String> {
    queue_dream(state, agent_id, trigger::PERSON, now_ms)
}

#[cfg(test)]
#[path = "tests/dream_run_tests.rs"]
mod tests;

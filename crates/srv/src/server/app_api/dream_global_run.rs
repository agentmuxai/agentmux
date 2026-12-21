// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The tidy pass of Global Memory (docs/specs/SPEC_DREAMS_V2_AUTONOMOUS_PASSES_AND_HISTORY_2026_12_09.md §2.5, step 5c): a dream of
//! the workspace instructions every agent reads. "Dream now" on Global Memory queues it (`dream_now` with the id `global`) and the
//! loop's round runs it when no agent's pass ran (`run_round`, in the same single-flight slot: it spawns no task of its own).
//!
//! It reads the entries a pass may touch (`memory::global_dream::eligible`), each as a file named after its id. What it proposes
//! meets the rules of `global_dream` (a rewrite keeps the entry's title and every quoted span; no add, no merge) and is checked
//! by the second model, and then it waits for a person: the loop gives a Global pass a second check that does not apply, because the
//! disclosure scan of step 5d is not built, so a Global pass is never applied on its own.
//!
//! A Global pass belongs to no agent. Its dream carries the id `global` (the id the review-first setting already uses for it), so its
//! spend counts to a key of its own and the daily cap and the fleet budget hold it like any pass.

use std::future::Future;

use super::dream_run::{run_core, Call, Second, Settings, Spend};
use super::AppState;
use crate::backend::memory::dream_budget;
use crate::backend::memory::dream_proposal::MemoryFile;
use crate::backend::memory::dream_runner::{CallFailed, End, ModelAnswer};
use crate::backend::memory::dream_schedule::{verdict, Candidate, Signals, Verdict};
use crate::backend::memory::global_dream;
use crate::backend::memory::native_files::DreamAccount;
use crate::backend::storage::agent_native_memory_versions::content_hash;
use crate::backend::storage::dreams::{memory_kind, state as dstate, Dream};

/// The id Global Memory has as a dreamed memory.
pub(crate) const GLOBAL_ID: &str = "global";

/// Why a pass over Global Memory has nothing to read.
const NO_ENTRY: &str = "Global Memory has no entry a pass may tidy";

/// The entries of Global Memory a pass may read, each as a file named after its id with its title and instructions as the text.
pub(super) fn global_files(state: &AppState) -> Result<Vec<MemoryFile>, String> {
    let entries = state.id_store.bundle_list_global().map_err(|e| format!("Global Memory could not be read: {e}"))?;
    let mut files: Vec<MemoryFile> = entries
        .iter()
        .filter(|b| global_dream::eligible(b))
        .filter_map(|b| {
            let name = global_dream::file_name(&b.id)?;
            let text = global_dream::render(&b.name, &b.instructions);
            Some(MemoryFile { hash: content_hash(&text), name, text })
        })
        .collect();
    files.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(files)
}

/// Queue a tidy pass of Global Memory. One at a time: a pass that is queued, running or checking stands in the way of another.
/// One that waits for a person does not: "Dream now" is theirs to ask again.
pub(crate) fn queue_global(state: &AppState, trigger_kind: &str, now_ms: i64) -> Result<String, String> {
    const L: &str = "dream.queue";
    if global_files(state)?.is_empty() {
        return Err(format!("{L}: {NO_ENTRY}"));
    }
    let open = state.id_store.dream_list(Some(memory_kind::GLOBAL), None, None, 50).map_err(|e| format!("{L}: store: {e}"))?;
    if let Some(d) = open.iter().find(|d| d.agent_id == GLOBAL_ID && matches!(d.state.as_str(), dstate::QUEUED | dstate::RUNNING | dstate::CHECKING)) {
        return Err(format!("{L}: a dream of Global Memory is already {}", d.state));
    }
    let id = uuid::Uuid::new_v4().to_string();
    let dream = Dream::queued(&id, memory_kind::GLOBAL, GLOBAL_ID, trigger_kind, now_ms);
    state.id_store.dream_insert(&dream).map_err(|e| format!("{L}: store: {e}"))?;
    Ok(id)
}

/// Run the oldest queued tidy pass of Global Memory, if the schedule allows it now: its id and how it ended. A pass that a rule
/// holds back (a pause, the daily cap, the fleet budget) stays queued for a later round; one with nothing to read is held.
pub(crate) async fn run_next_global<C, Fut, K, KFut>(
    state: &AppState,
    settings: &Settings,
    now_ms: i64,
    call: C,
    second: Option<Second<K>>,
) -> Result<Option<(String, End)>, String>
where
    C: FnOnce(Call, String) -> Fut,
    Fut: Future<Output = Result<ModelAnswer, CallFailed>>,
    K: FnOnce(String, String) -> KFut,
    KFut: Future<Output = Result<ModelAnswer, CallFailed>>,
{
    const L: &str = "dream.run";
    let all = state.id_store.dream_list(Some(memory_kind::GLOBAL), None, None, 50).map_err(|e| format!("{L}: store: {e}"))?;
    // The list is newest first: the oldest queued pass is the last.
    let Some(dream) = all.iter().rev().find(|d| d.agent_id == GLOBAL_ID && d.state == dstate::QUEUED) else { return Ok(None) };
    let files = match global_files(state) {
        Ok(files) => files,
        Err(e) => {
            tracing::warn!(dream = %dream.id, "{L}: {e}");
            return Ok(None);
        }
    };
    if files.is_empty() {
        let why = NO_ENTRY.to_string();
        let _ = state.id_store.dream_move(&dream.id, dstate::QUEUED, dstate::HELD, &why, "", now_ms);
        return Ok(Some((dream.id.clone(), End::Held(why))));
    }
    if !may_run(state, settings, now_ms, dream, &files)? {
        return Ok(None);
    }
    let end = run_core(state, settings, now_ms, dream, files, Vec::new(), |_| DreamAccount::Default, call, second).await?;
    Ok(Some((dream.id.clone(), end)))
}

/// Whether the schedule's rules let this pass run now: the same rules as an agent's pass, with this pass's own spend.
fn may_run(state: &AppState, settings: &Settings, now_ms: i64, dream: &Dream, files: &[MemoryFile]) -> Result<bool, String> {
    let spend = Spend::read(state, now_ms, std::iter::once(dream.agent_id.as_str())).map_err(|e| format!("dream.run: store: {e}"))?;
    let signals = Signals {
        paused: !settings.enabled,
        // An agent's pass (a Move in pass too) that still runs holds this one back, and this one holds theirs back the same way.
        pass_running: super::dream_run::any_pass_running(state),
        person_active: settings.live.person_active,
        host_under_load: settings.live.host_under_load,
        daily_cap_micro_usd: Some(dream_budget::AGENT_DAY_MICRO_USD),
        fleet_cap_micro_usd: Some(dream_budget::FLEET_DAY_MICRO_USD),
        fleet_spent_micro_usd: spend.fleet,
        ..Default::default()
    };
    let candidate = Candidate {
        dream,
        agent_mid_turn: false,
        memory_changed: true,
        new_session_text: false,
        conflict_copies: 0,
        memory_bytes: files.iter().map(|f| f.text.len() as u64).sum(),
        spent_today_micro_usd: spend.of(&dream.agent_id),
    };
    Ok(verdict(&candidate, &signals) == Verdict::Run)
}

#[cfg(test)]
#[path = "tests/dream_global_run_tests.rs"]
mod tests;

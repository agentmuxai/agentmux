// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `attachments.sent-files` and `attachments.clean-up-sent-files`: what the files sent to agents take, and the clean-up a
//! person asks for in Settings (`backend::attachments::cleanup`). The window's, not an agent API, and nothing else runs it.
//!
//! Measuring reads every conversation there is, so it takes a while and one runs at a time. A clean-up measures again and
//! removes only what the person was shown and what still qualifies.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::SystemTime;

use super::*;
use crate::backend::attachments::cleanup::{measure, sent_ids, Plan};
use crate::backend::attachments::mentions::{self, Places};
use crate::backend::attachments::{self, Service};

/// The last measurement: the only one a clean-up may name.
static SHOWN: tokio::sync::Mutex<Option<Plan>> = tokio::sync::Mutex::const_new(None);

/// Folders with conversations in files of their own: the archives, and the session files an agent can still go on with.
fn folders() -> Vec<PathBuf> {
    let shared = crate::backend::provider_sessions::Roots::from_env().shared;
    let homes = shared.iter().flat_map(|s| [s.join("providers"), s.join("identities")]);
    session_archive::default_archive_dir().into_iter().chain(homes).collect()
}

/// The ids of sent files that something still names, or why that is not known. A move under way carries a conversation
/// between two computers: no file is said to be gone meanwhile.
fn named_now(state: &AppState, svc: &Service, folders: Vec<PathBuf>) -> Result<HashSet<String>, &'static str> {
    let moving = || super::agent_move::any_in_flight() || state.move_staging.as_ref().is_some_and(|s| s.any_live());
    if moving() {
        return Err("move_running");
    }
    // A history or a store that did not open at start names nothing here, and what only it names is not gone. srv goes
    // on with the channel's own store in the identity store's place.
    let all_open = state.global_transcript_store.is_some() && state.shared_store.is_some() && !Arc::ptr_eq(&state.identity_store, &state.mstore);
    if !all_open {
        return Err("history_unreadable");
    }
    let stores = [Some(&state.mstore), Some(&state.id_store), Some(&state.identity_store), Some(&state.work_store), state.shared_store.as_ref(), state.cron_store.as_ref()];
    let mut databases: Vec<&Store> = Vec::new();
    for store in stores.into_iter().flatten() {
        if !databases.iter().any(|d| std::ptr::eq(*d, &**store)) {
            databases.push(store);
        }
    }
    let histories = [Some(&state.filestore), state.global_transcript_store.as_ref()].into_iter().flatten().map(|h| &**h).collect();
    let named = mentions::named(&sent_ids(svc.store()), &Places { histories, databases, folders }).ok_or("history_unreadable")?;
    // Reading takes minutes: one that began meanwhile counts as well.
    if moving() {
        return Err("move_running");
    }
    Ok(named)
}

fn measure_with(svc: &Service, named: &Result<HashSet<String>, &'static str>) -> Plan {
    let mut plan = measure(svc.store(), named.as_ref().ok(), SystemTime::now());
    plan.usage.problem = named.as_ref().err().map(|why| why.to_string());
    plan
}

/// Removes what `shown` listed and what still qualifies, and measures what is left.
fn clean_up(state: &AppState, svc: &Service, shown: &Plan, folders: Vec<PathBuf>) -> (SentFilesCleanUpResult, Plan) {
    let named = named_now(state, svc, folders);
    let removed = svc.remove_sent_files(&measure_with(svc, &named), shown);
    let after = measure_with(svc, &named);
    tracing::info!(files = removed.files, bytes = removed.bytes, left = removed.left, "sent files: cleaned up by the person");
    (SentFilesCleanUpResult { removed: SentFilesPart { files: removed.files, bytes: removed.bytes }, left: removed.left, usage: after.usage.clone() }, after)
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let svc = attachments::init(state.broker.clone(), state.config_watcher.clone());
    let (st, sv) = (state.clone(), svc.clone());
    engine.register_typed(COMMAND_ATTACHMENTS_SENT_FILES, move |_req: Option<NoArgsReq>, ctx| {
        let (state, svc) = (st.clone(), sv.clone());
        async move {
            ctx.operator_only("how much the sent files take is the AgentMux window's to ask, not an agent API")?;
            let mut shown = SHOWN.lock().await;
            let plan = tokio::task::spawn_blocking(move || measure_with(&svc, &named_now(&state, &svc, folders()))).await.map_err(|e| format!("attachments.sent-files: {e}"))?;
            let usage = plan.usage.clone();
            *shown = Some(plan);
            Ok(usage)
        }
    });
    let state = state.clone();
    engine.register_typed(COMMAND_ATTACHMENTS_CLEAN_UP_SENT_FILES, move |req: CommandSentFilesCleanUpData, ctx| {
        let (state, svc) = (state.clone(), svc.clone());
        async move {
            ctx.operator_only("removing sent files is a person's to ask for in Settings, not an agent API")?;
            let mut shown = SHOWN.lock().await;
            let Some(plan) = shown.take().filter(|p| p.usage.measured_at_ms == req.measured_at_ms) else {
                return Err("The files were measured again since. Look at the numbers and try again.".to_string());
            };
            let (result, after) = tokio::task::spawn_blocking(move || clean_up(&state, &svc, &plan, folders())).await.map_err(|e| format!("attachments.clean-up-sent-files: {e}"))?;
            *shown = Some(after);
            Ok(result)
        }
    });
}

#[cfg(test)]
#[path = "tests/sent_files_tests.rs"]
mod tests;

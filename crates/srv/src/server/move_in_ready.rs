// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The ready environment (§14.1): one tab per approved agent with a stopped pane, a seeded "Move in" board
//! whose cards cite unfinished session threads and Vault items, and the tabs/board recorded for undo (§16).

use std::path::Path;

use serde_json::json;

use crate::backend::move_in::create::{CreatedAgent, ReadyState};
use crate::backend::move_in::environment::{self, SeededBoard, SeededTask, BOARD_NAME};
use crate::backend::move_in::ingest;
use crate::backend::move_in::threads::{self, ThreadSource};
use crate::backend::move_in::vault_store::{self, VaultRequestRecord};
use crate::backend::service::WebCallType;
use crate::backend::storage::work_boards::BoardEdit;
use crate::backend::transcript::provider_end::{FsZone, Zone};
use crate::server::AppState;

/// The most thread cards one board seeding adds, so a huge history does not bury the board.
const MAX_THREAD_CARDS: usize = 24;

#[derive(Debug, Clone)]
struct PendingCard {
    title: String,
    payload: String,
    kind: &'static str,
    source: ThreadSource,
    proposed_id: Option<String>,
}

/// Build (or complete) a plan's ready environment. Tabs and board work is best effort: a failure is named in
/// the returned notes and never fails the agents that were already made.
pub(crate) async fn build(state: &AppState, data_dir: &Path, plan_id: &str, ready: &ReadyState, workspace_id: Option<&str>) -> (environment::Environment, Vec<String>) {
    let now = agentmux_common::time::now_ms();
    let mut notes = Vec::new();
    let mut env = match environment::read(data_dir, plan_id) {
        Ok(Some(env)) => env,
        Ok(None) => environment::new_environment(plan_id, now),
        Err(e) => {
            notes.push(e);
            environment::new_environment(plan_id, now)
        }
    };
    let workspace = match resolve_workspace(state, workspace_id) {
        Some(ws) => ws,
        None => {
            notes.push("no window is open, so the team tabs were not opened".to_string());
            String::new()
        }
    };
    if !workspace.is_empty() {
        open_tabs(state, data_dir, &workspace, ready, &mut env, &mut notes).await;
    }
    if env.board.is_none() {
        match seed_board(state, data_dir, plan_id, ready, now).await {
            Ok(board) => env.board = Some(board),
            Err(e) => notes.push(format!("the Move in board was not seeded: {e}")),
        }
    }
    if let Err(e) = environment::write(data_dir, &env) {
        notes.push(format!("the ready environment record could not be written: {e}"));
    }
    for note in &notes {
        tracing::warn!(note = %note, "move-in: the ready step could not do all of it");
    }
    (env, notes)
}

/// The workspace the person's tabs go in: the one they named, else the active window's, else any with tabs.
fn resolve_workspace(state: &AppState, asked: Option<&str>) -> Option<String> {
    if let Some(id) = asked.map(str::trim).filter(|s| !s.is_empty()) {
        if state.mstore.get::<crate::backend::obj::Workspace>(id).ok().flatten().is_some() {
            return Some(id.to_string());
        }
    }
    if let Some((_, id)) = crate::server::service::live_windows(&state.mstore).into_iter().next() {
        return Some(id);
    }
    let workspaces = state.mstore.get_all::<crate::backend::obj::Workspace>().unwrap_or_default();
    workspaces
        .iter()
        .find(|w| !w.tabids.is_empty())
        .or_else(|| workspaces.first())
        .map(|w| w.oid.clone())
}

async fn open_tabs(
    state: &AppState,
    data_dir: &Path,
    workspace: &str,
    ready: &ReadyState,
    env: &mut environment::Environment,
    notes: &mut Vec<String>,
) {
    let now = agentmux_common::time::now_ms();
    for agent in &ready.agents {
        if environment::has_tab(env, &agent.proposed_id) {
            continue;
        }
        match create_agent_tab(state, workspace, agent).await {
            Ok((tab_id, block_id)) => {
                environment::record_tab(
                    env,
                    environment::OpenedTab {
                        proposed_id: agent.proposed_id.clone(),
                        definition_id: agent.definition_id.clone(),
                        agent_name: agent.name.clone(),
                        workspace_id: workspace.to_string(),
                        tab_id,
                        block_id,
                        created_ms: now,
                    },
                );
                let _ = environment::write(data_dir, env);
            }
            Err(e) => notes.push(format!("{}'s tab could not be opened: {e}", agent.name)),
        }
    }
}

async fn create_agent_tab(state: &AppState, workspace: &str, agent: &CreatedAgent) -> Result<(String, String), String> {
    let call = WebCallType {
        service: "workspace".to_string(),
        method: "CreateTab".to_string(),
        uicontext: None,
        args: vec![json!(workspace), json!(agent.name.as_str()), json!(false)],
    };
    let made = crate::server::service::handle_create_tab(state, &call).await;
    let tab_id = match made.data.as_ref().and_then(|d| d.as_str()) {
        Some(id) if made.error.is_none() => id.to_string(),
        _ => return Err(made.error.unwrap_or_else(|| "the tab was not created".to_string())),
    };
    match crate::server::app_api::agent_open::create_held_agent_pane(state, &agent.definition_id, &tab_id).await {
        Ok(block_id) => Ok((tab_id, block_id)),
        Err(e) => {
            let _ = crate::sagas::delete_tab::run(state, workspace.to_string(), tab_id).await;
            Err(e)
        }
    }
}

async fn seed_board(state: &AppState, data_dir: &Path, plan_id: &str, ready: &ReadyState, now: i64) -> Result<SeededBoard, String> {
    let board = state
        .work_store
        .work_board_create(&BoardEdit { name: Some(BOARD_NAME.to_string()), slug: None, ..Default::default() }, "move-in", now)
        .map_err(|e| e.to_string())?;
    let cards = collect_cards(state, data_dir, plan_id, ready);
    let mut tasks = Vec::new();
    for card in cards {
        let target = card
            .proposed_id
            .as_deref()
            .and_then(|id| ready.agents.iter().find(|a| a.proposed_id == id))
            .map(|a| (a.slug.clone(), a.definition_id.clone()))
            .unwrap_or_default();
        match crate::server::work_queue::enqueue_seeded(
            state,
            &board,
            &card.title,
            &card.payload,
            card.kind,
            &target.0,
            &target.1,
            now,
        ) {
            Ok((work_id, number)) => tasks.push(SeededTask {
                work_id,
                number,
                title: card.title,
                kind: card.kind.to_string(),
                source: Some(card.source),
                proposed_id: card.proposed_id,
            }),
            Err(e) => tracing::warn!(board = %board.slug, error = %e, "move-in: a seeded card was not filed"),
        }
    }
    crate::server::work_queue::publish_changed(state);
    Ok(SeededBoard { board_id: board.id, slug: board.slug, name: board.name, created_ms: now, tasks })
}

fn collect_cards(state: &AppState, data_dir: &Path, plan_id: &str, ready: &ReadyState) -> Vec<PendingCard> {
    let fs = state.global_transcript_store.clone().unwrap_or_else(|| state.filestore.clone());
    let checkpoint = ingest::read_checkpoint(data_dir, plan_id).unwrap_or_default();
    let mut cards = Vec::new();
    let mut threads_found = 0usize;
    for agent in &ready.agents {
        let (stored, _) = crate::backend::move_in::dream::stored_sessions(&agent.sessions, &checkpoint);
        for session in stored {
            if threads_found >= MAX_THREAD_CARDS {
                break;
            }
            let store = FsZone { fs: fs.as_ref(), zone: session.zone.as_str() };
            let Ok(bytes) = store.read_all(&session.name) else { continue };
            let text = String::from_utf8_lossy(&bytes);
            if let Some(thread) = threads::extract(&session.tool, &session.session_id, text.as_ref()) {
                threads_found += 1;
                cards.push(thread_card(&thread, agent.proposed_id.clone()));
            }
        }
    }
    let requests = vault_store::read_requests(data_dir, plan_id).unwrap_or(vault_store::VaultRequestsFile {
        version: vault_store::REQUESTS_VERSION,
        plan_id: plan_id.to_string(),
        requests: Vec::new(),
    });
    for record in requests.requests.iter().filter(|r| r.status == vault_store::PENDING) {
        cards.push(vault_card(record));
    }
    cards
}

fn thread_card(thread: &threads::Thread, proposed_id: String) -> PendingCard {
    let source = thread.source.clone();
    let payload = format!(
        "Source: {} session {}, line {}\nQuote: {}\n\nSuggested first turn: {}\n",
        source.tool, source.session_id, source.line, source.quote, thread.suggested_turn
    );
    PendingCard { title: thread.title.clone(), payload, kind: "thread", source, proposed_id: Some(proposed_id) }
}

fn vault_card(record: &VaultRequestRecord) -> PendingCard {
    let quote = "Credential-shaped value withheld from the imported copy; add it to your Vault or dismiss it.".to_string();
    let title = format!("Vault: {}", truncate(&record.label, 80));
    let payload = format!(
        "Source: {} session {}, line {}\nVault request: {}\n{}\nThe value is never shown to agents.\n",
        record.tool, record.session_id, record.line, record.id, record.why
    );
    PendingCard {
        title,
        payload,
        kind: "vault",
        source: ThreadSource { tool: record.tool.clone(), session_id: record.session_id.clone(), line: record.line, quote },
        proposed_id: None,
    }
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{cut}…")
}

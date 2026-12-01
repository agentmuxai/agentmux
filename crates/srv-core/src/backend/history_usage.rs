// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How much conversation history is on this machine, and what it is made of.
//! The running total in the status bar and its details panel read this. The total is the
//! shared conversation-history store's pages in use; it is broken into kinds (messages,
//! jekts, thinking, tool calls, tool results, other) by `transcript::kinds`, each kind's
//! share of the history applied to that stored total.
//!
//! History is kept forever, so this only measures. It reads the store's page counts and the
//! per-zone counts the owner srv keeps, never the conversations themselves, and callers get a
//! cached result.

use std::path::{Path, PathBuf};

use crate::backend::rpc_types::{HistoryReclaim, HistoryUsage, HistoryUsageAgent, HistoryUsageKind, HistoryUsageProblem};
use crate::backend::storage::filestore::FileStore;

/// Where the store lives. Built from the machine's data roots, or from a temp folder in tests.
#[derive(Debug, Clone)]
pub struct Roots {
    /// The shared conversation-history database (`filestore.db`, with its WAL).
    pub transcripts_db: PathBuf,
}

impl Roots {
    /// The roots on this machine, or `None` when they can't be resolved.
    pub fn on_this_machine() -> Option<Roots> {
        Some(Roots { transcripts_db: crate::registry::resolve_shared_transcripts_dir()?.join("filestore.db") })
    }
}

fn file_size(path: &Path) -> u64 {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() => m.len(),
        _ => 0,
    }
}

/// Measure the history. `transcripts` is the shared conversation store; `name_of` turns a
/// definition id into its name.
pub fn compute(
    roots: &Roots,
    transcripts: Option<&FileStore>,
    name_of: impl Fn(&str) -> Option<String>,
    now_ms: u64,
) -> HistoryUsage {
    // The data the shared store holds, not the file around it: its free pages are space it
    // reuses and hands back by itself.
    let (total_bytes, unreadable) = stored_bytes(roots, transcripts);
    let mut problem = unreadable.or_else(|| waiting_problem(roots.transcripts_db.parent()));
    let kinds = match transcripts {
        Some(t) => kinds_of(t, total_bytes).unwrap_or_else(|e| {
            problem.get_or_insert_with(|| HistoryUsageProblem { key: "breakdown_unreadable".into(), detail: Some(e.to_string()) });
            Vec::new()
        }),
        None => Vec::new(),
    };
    HistoryUsage { total_bytes, kinds, problem, agents: largest_agents(transcripts, name_of), computed_at_ms: now_ms }
}

/// The shared store's stored bytes, and what went wrong if they could not be read. With the
/// store open that is its pages in use (compressed frames, parts not yet framed, indexes; the
/// WAL's pages are in the page count). Without it, the files' lengths.
fn stored_bytes(roots: &Roots, transcripts: Option<&FileStore>) -> (u64, Option<HistoryUsageProblem>) {
    let mut problem = None;
    let stats = transcripts.and_then(|t| match t.page_stats() {
        Ok(s) => Some(s),
        Err(e) => {
            tracing::warn!(error = %e, "history.usage: couldn't read the transcript store's page counts");
            problem = Some(HistoryUsageProblem { key: "store_unreadable".into(), detail: None });
            None
        }
    });
    if let Some((page_size, page_count, free_pages, _)) = stats {
        let (size, count, free) = (page_size.max(0) as u64, page_count.max(0) as u64, free_pages.max(0) as u64);
        return (count.saturating_sub(free) * size, None);
    }
    let mut bytes = file_size(&roots.transcripts_db);
    for ext in ["-wal", "-shm"] {
        let mut name = roots.transcripts_db.as_os_str().to_owned();
        name.push(ext);
        bytes += file_size(Path::new(&name));
    }
    (bytes, problem)
}

/// What `total` is made of: each kind's share of the history's logical bytes, applied to the stored
/// total. A kind's share is exact in logical bytes (`transcript::kinds`); stored, it is proportional
/// (kinds compress differently). What is not counted yet, the indexes and the rest of the store
/// are `other`, and the six add up to `total`.
fn kinds_of(store: &FileStore, total: u64) -> Result<Vec<HistoryUsageKind>, crate::backend::storage::error::StoreError> {
    use crate::backend::transcript::kinds::{self, Kind, KINDS};
    let counted = kinds::totals(store);
    let logical = store.logical_bytes()?.max(0) as u64;
    // Counts never exceed what the files hold; if they do (a file shrank since), the counts are the whole.
    let whole = logical.max(counted.sum()).max(1) as u128;
    let share = |k: Kind| (u128::from(total) * u128::from(counted.get(k)) / whole) as u64;
    let named: u64 = KINDS.iter().filter(|(k, _)| *k != Kind::Other).map(|(k, _)| share(*k)).sum();
    Ok(KINDS
        .iter()
        .map(|(k, key)| HistoryUsageKind {
            key: (*key).to_string(),
            bytes: if *k == Kind::Other { total.saturating_sub(named) } else { share(*k) },
        })
        .collect())
}

/// Compression held off by a running build that cannot read it: the one problem a person can act
/// on (close that build). Only the srv that owns the store runs the framer and any srv may answer
/// this, so it is checked here the way the framer checks it.
fn waiting_problem(store_dir: Option<&Path>) -> Option<HistoryUsageProblem> {
    use crate::backend::transcript::framer;
    if !framer::enabled() {
        return None;
    }
    store_dir
        .and_then(framer::who_blocks)
        .map(|who| HistoryUsageProblem { key: "compression_waiting".into(), detail: Some(who) })
}

/// [`waiting_problem`] for the shared store on this machine, for a cached answer: it can change
/// any minute and costs little to read.
pub fn waiting_now() -> Option<HistoryUsageProblem> {
    let roots = Roots::on_this_machine()?;
    waiting_problem(roots.transcripts_db.parent())
}

/// The reclaim's request and last result, from the files beside the store.
pub fn reclaim_of(db: &Path) -> HistoryReclaim {
    let (marker, last) = crate::backend::storage::filestore::reclaim::status(db);
    let last = last.unwrap_or_default();
    HistoryReclaim {
        pending: marker.is_some(),
        waiting_for: marker.as_ref().and_then(|m| m.waiting_for.clone()),
        last_error: marker.as_ref().and_then(|m| m.last_error.clone()).or(last.error.clone()),
        last_done_ms: if last.error.is_none() { last.at_ms } else { 0 },
        last_before_bytes: last.before_bytes,
        last_after_bytes: last.after_bytes,
    }
}

/// The agents with the most pane history, largest first.
fn largest_agents(transcripts: Option<&FileStore>, name_of: impl Fn(&str) -> Option<String>) -> Vec<HistoryUsageAgent> {
    const TOP: usize = 12;
    let Some(fs) = transcripts else { return Vec::new() };
    let Ok(zones) = fs.zone_ids_with_prefix("agent:") else { return Vec::new() };
    let mut agents: Vec<HistoryUsageAgent> = zones
        .iter()
        .filter_map(|zone| {
            let id = zone.strip_prefix("agent:")?.strip_suffix(":current")?;
            if crate::backend::transcript::damage::is_damaged(zone) {
                return None;
            }
            let file = match fs.stat(zone, crate::backend::agent_session::OUTPUT_FILE) {
                Ok(file) => file?,
                Err(e) => {
                    crate::backend::transcript::damage::note_if_shared(fs, zone, "history size", &e);
                    return None;
                }
            };
            let bytes = file.size.max(0) as u64;
            (bytes > 0).then(|| HistoryUsageAgent {
                definition_id: id.to_string(),
                name: name_of(id).unwrap_or_else(|| id.to_string()),
                bytes,
            })
        })
        .collect();
    agents.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    agents.truncate(TOP);
    agents
}

#[cfg(test)]
#[path = "history_usage_tests.rs"]
mod tests;

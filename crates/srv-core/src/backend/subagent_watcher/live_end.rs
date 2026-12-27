// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A helper's end as the parent's own stream reports it, so its row goes when the helper ends and not when
//! the parent's turn does (reconcile runs only at turn end and process exit, and a turn can last hours).
//!
//! Only what the CLI says outright counts: its task lines, and a tool result it marks `completed` or an
//! error. Anything else (the note that a helper was launched in the background, a form not known here) is
//! left to reconcile, so a running helper is never dropped early.

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;

use super::completion;
use super::events::SubagentSpawnedEvent;
use super::reconcile_steps::Reconciled;
use super::replay::settle;
use super::types::*;
use super::SubagentWatcher;

/// What one stream line says about one helper. `to` is `Active` for one that started again.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct HelperChange {
    pub(super) tool_use_id: Option<String>,
    /// The CLI's `task_id`, which for a helper is its agent id.
    pub(super) task_id: Option<String>,
    pub(super) to: SubAgentStatus,
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn ended_as(status: &str) -> Option<SubAgentStatus> {
    match status {
        "completed" | "failed" => Some(SubAgentStatus::Completed),
        "killed" | "stopped" => Some(SubAgentStatus::Abandoned),
        _ => None,
    }
}

/// The helpers one line of the parent's stream says have started or ended.
pub(super) fn changes_in(line: &Value) -> Vec<HelperChange> {
    match str_of(line, "type") {
        Some("system") => task_line(line).into_iter().collect(),
        Some("user") => returned_calls(line),
        _ => Vec::new(),
    }
}

/// `task_started`, `task_updated` and `task_notification`.
fn task_line(line: &Value) -> Option<HelperChange> {
    let to = match str_of(line, "subtype")? {
        "task_started" if str_of(line, "task_type") == Some("local_agent") => {
            SubAgentStatus::Active
        }
        "task_notification" => ended_as(str_of(line, "status")?)?,
        "task_updated" => ended_as(str_of(line.get("patch")?, "status")?)?,
        _ => return None,
    };
    Some(HelperChange {
        tool_use_id: str_of(line, "tool_use_id").map(str::to_string),
        task_id: str_of(line, "task_id").map(str::to_string),
        to,
    })
}

/// The calls of the agent's own that this line returns.
fn returned_calls(line: &Value) -> Vec<HelperChange> {
    if str_of(line, "parent_tool_use_id").is_some() {
        return Vec::new();
    }
    let completed = line
        .get("tool_use_result")
        .and_then(|r| str_of(r, "status"))
        == Some("completed");
    let Some(content) = line.pointer("/message/content").and_then(Value::as_array) else {
        return Vec::new();
    };
    content
        .iter()
        .filter(|block| str_of(block, "type") == Some("tool_result"))
        .filter(|block| completed || block.get("is_error").and_then(Value::as_bool) == Some(true))
        .filter_map(|block| str_of(block, "tool_use_id"))
        .map(|id| HelperChange {
            tool_use_id: Some(id.to_string()),
            task_id: None,
            to: SubAgentStatus::Completed,
        })
        .collect()
}

/// Whether a raw stream line could be one `changes_in` reads: a check on the text, for a reader that parses only
/// the lines it needs (a container's). Every line `changes_in` acts on passes it.
pub fn may_change_helpers(line: &str) -> bool {
    ["task_started", "task_updated", "task_notification"].iter().any(|kind| line.contains(kind))
        || line.contains("\"tool_result\"")
            && ["\"completed\"", "\"is_error\":true", "\"is_error\": true"].iter().any(|end| line.contains(end))
}

/// Read one parsed line of an agent's stdout for its helpers. Cheap for the lines that say nothing.
pub fn note_stream_line(parent_block_id: &str, line: &Value) {
    let Some(watcher) = super::global() else {
        return;
    };
    let changes = changes_in(line);
    if changes.is_empty() || watcher.movable(parent_block_id, &changes).is_empty() {
        return;
    }
    let block_id = parent_block_id.to_string();
    // Reads sidecar files.
    tokio::task::spawn_blocking(move || watcher.apply_helper_changes(&block_id, &changes));
}

/// A member a change could be about.
pub(super) struct Member {
    session_id: String,
    agent_id: String,
    jsonl_path: String,
}

impl SubagentWatcher {
    /// When this member was heard starting again, if it was.
    pub(super) fn restarted_at(&self, session_id: &str, agent_id: &str) -> Option<u64> {
        let sessions = self.sessions.lock().unwrap();
        sessions.get(session_id)?.subagents.get(agent_id)?.heard.restarted_at
    }

    /// The block's members some change could move: an end for a running one, a start for an ended one.
    /// A check in memory, before any file is read.
    fn movable(&self, parent_block_id: &str, changes: &[HelperChange]) -> Vec<Member> {
        let sessions = self.sessions.lock().unwrap();
        sessions
            .iter()
            .flat_map(|(session_id, session)| {
                session.subagents.values().map(move |s| (session_id, s))
            })
            .filter(|(_, s)| s.info.parent_block_id == parent_block_id)
            .filter(|(_, s)| {
                let running = s.info.status == SubAgentStatus::Active;
                changes
                    .iter()
                    .any(|c| (c.to == SubAgentStatus::Active) != running)
            })
            .map(|(session_id, s)| Member {
                session_id: session_id.clone(),
                agent_id: s.info.agent_id.clone(),
                jsonl_path: s.info.jsonl_path.clone(),
            })
            .collect()
    }

    /// Move the members `changes` name, and announce it.
    pub(super) fn apply_helper_changes(&self, parent_block_id: &str, changes: &[HelperChange]) {
        // Which change names which member: the sidecars are read with no lock held.
        let mut moves: HashMap<String, Vec<(String, SubAgentStatus)>> = HashMap::new();
        for member in self.movable(parent_block_id, changes) {
            let mut sidecar: Option<Option<String>> = None;
            for change in changes {
                let named = change.task_id.as_deref() == Some(member.agent_id.as_str())
                    || change.tool_use_id.is_some()
                        && change.tool_use_id
                            == *sidecar.get_or_insert_with(|| {
                                completion::tool_use_id_for(Path::new(&member.jsonl_path))
                            });
                if named {
                    moves
                        .entry(member.session_id.clone())
                        .or_default()
                        .push((member.agent_id.clone(), change.to.clone()));
                }
            }
        }
        for (session_id, moves) in moves {
            let (reconciled, restarted) = self.move_members(parent_block_id, &session_id, &moves);
            for event in &restarted {
                self.event_bus
                    .broadcast_typed::<crate::backend::mps_events::SubagentSpawned>(event);
            }
            self.announce_reconciled(parent_block_id, &session_id, &reconciled);
            self.abandon_finished_dispatches(
                parent_block_id,
                &session_id,
                &reconciled.statuses_by_dispatch,
            );
        }
    }

    fn move_members(
        &self,
        parent_block_id: &str,
        session_id: &str,
        moves: &[(String, SubAgentStatus)],
    ) -> (Reconciled, Vec<SubagentSpawnedEvent>) {
        let mut reconciled = Reconciled {
            abandoned_ids: Vec::new(),
            completed: Vec::new(),
            statuses_by_dispatch: HashMap::new(),
        };
        let mut restarted = Vec::new();
        let mut sessions = self.sessions.lock().unwrap();
        let Some(session) = sessions.get_mut(session_id) else {
            return (reconciled, restarted);
        };
        for (agent_id, to) in moves {
            let Some(state) = session.subagents.get_mut(agent_id) else {
                continue;
            };
            if *to == SubAgentStatus::Active {
                if state.info.status != SubAgentStatus::Active {
                    state.info.status = SubAgentStatus::Active;
                    state.heard = HeardLive { restarted_at: Some(agentmux_common::time::now_ms_u64()), stopped: false };
                    restarted.push(spawned_again(&state.info));
                }
                continue;
            }
            state.heard.stopped |= *to == SubAgentStatus::Abandoned;
            match settle(state, to.clone()) {
                Some(SubAgentStatus::Completed) => reconciled.completed.push((
                    agent_id.clone(),
                    state.info.dispatch_id.clone(),
                    state.info.event_count,
                )),
                Some(_) => reconciled.abandoned_ids.push(agent_id.clone()),
                None => continue,
            }
            state.release_events_if_finished();
            tracing::info!(
                agent_id = %agent_id,
                parent_block_id = %parent_block_id,
                status = ?state.info.status,
                "subagent ended, as the parent's stream reports it"
            );
        }
        for state in session.subagents.values() {
            if state.info.parent_block_id == parent_block_id {
                reconciled
                    .statuses_by_dispatch
                    .entry(state.info.dispatch_id.clone())
                    .or_default()
                    .push(state.info.status.clone());
            }
        }
        (reconciled, restarted)
    }
}

/// The event that has a viewer read a helper again.
fn spawned_again(info: &SubAgent) -> SubagentSpawnedEvent {
    SubagentSpawnedEvent {
        agent_id: info.agent_id.clone(),
        slug: info.slug.clone(),
        parent_agent: info.parent_agent.clone(),
        parent_block_id: info.parent_block_id.clone(),
        session_id: info.session_id.clone(),
        model: info.model.clone(),
        dispatch_id: info.dispatch_id.clone(),
    }
}

#[cfg(test)]
#[path = "live_end_tests.rs"]
mod tests;

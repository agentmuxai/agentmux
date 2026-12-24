// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A factory's gates as they hold a card: which gate, if any, keeps a card from leaving the stage it is in. Every way a
//! card moves on asks here (`Factory advance`, accept, complete, submit and a merge). A board with no factory record
//! holds nothing.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::backend::storage::store::Store;
use crate::backend::storage::work_board::BoardTask;
use crate::backend::storage::work_factory_gates::{effective, Effect, GateMark, GateResets, GateRule, GateWho, DEFAULT_QUOTE_WINDOW_SECS};
use crate::backend::storage::work_queue::work_state;
use crate::backend::storage::work_spend::stage_of;
use crate::backend::storage::StoreError;

/// The gate that holds a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateBlock {
    pub id: String,
    /// `waiting` or `failing`.
    pub how: &'static str,
    pub who: &'static str,
    /// The agents named for it; empty when the gate names none.
    pub by: Vec<String>,
}

impl GateBlock {
    /// Which gate is open and who can mark it.
    pub fn says(&self) -> String {
        let named = if self.by.is_empty() { String::new() } else { format!(" (named: {})", self.by.join(", ")) };
        format!("gate {} is {}; {} can pass it{named}", self.id, self.how, self.who)
    }
}

/// The gates a graph declares, with the rules each carries (§2.3). A gate that names none gets the rule its
/// `tracked` flag implies: a tracked gate is computed by the app, an untracked one is a rule an agent may mark.
pub fn rules_of(graph: &Value) -> Vec<GateRule> {
    let Some(gates) = graph.get("gates").and_then(Value::as_array) else { return Vec::new() };
    gates
        .iter()
        .filter_map(|g| {
            let id = g.get("id").and_then(Value::as_str)?.to_string();
            let after = g.get("after").and_then(Value::as_str).unwrap_or_default().to_string();
            let tracked = g.get("tracked").and_then(Value::as_bool).unwrap_or(false);
            let who = g
                .get("who")
                .and_then(Value::as_str)
                .and_then(GateWho::parse)
                .unwrap_or(if tracked { GateWho::Computed } else { GateWho::Agent });
            let resets_on = match g.get("resets_on").and_then(Value::as_str) {
                Some("new_head") => GateResets::NewHead,
                Some("new_evidence") => GateResets::NewEvidence,
                _ => GateResets::Never,
            };
            let needs_marks = match g.get("needs").and_then(Value::as_str) {
                Some("marks") => true,
                Some(_) => false,
                None => !tracked && who != GateWho::Computed,
            };
            let window_secs = g.get("window_hours").and_then(Value::as_i64).filter(|h| *h > 0).map_or(DEFAULT_QUOTE_WINDOW_SECS, |h| h * 3600);
            let by = g.get("by").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
            Some(GateRule { id, after, who, resets_on, needs_marks, window_secs, by })
        })
        .collect()
}

/// The heads of a task's pull requests, which a gate that resets on a new head compares: a change of any of them, or
/// a new pull request, is a new head. Each is the newest commit anything named (a report, the checks or a review notice),
/// as the card's own flow reads it. This is what a mark made now is on.
pub fn head_key(t: &BoardTask) -> String {
    head_key_since(t, None)
}

/// [`head_key`] as a mark made at `since` is compared with: a commit named after the mark counts too.
pub fn head_key_since(t: &BoardTask, since: Option<i64>) -> String {
    let heads: BTreeSet<String> = t.card.prs.iter().flat_map(|p| p.heads_since(since)).map(|h| h.chars().take(12).collect()).collect();
    heads.into_iter().collect::<Vec<_>>().join(",")
}

fn who_passes(who: GateWho) -> &'static str {
    match who {
        GateWho::Computed => "the app computes it",
        GateWho::Agent => "an agent that can see the board",
        GateWho::Person => "the person's own words",
    }
}

/// [`who_passes`], saying a drone when the gate names drones and no agent.
fn who_marks(rule: &GateRule) -> &'static str {
    if rule.who == GateWho::Agent && !rule.by.is_empty() && rule.by.iter().all(|name| name.starts_with("drone:")) {
        return "a run of the drone it names";
    }
    who_passes(rule.who)
}

fn open_waits(task: &BoardTask, waits: &str) -> bool {
    task.card.prs.iter().any(|p| p.state == "open" && p.waits_on == waits)
}

/// A computed gate blocks when this task is one the stage counts would count.
fn computed_blocks(task: &BoardTask, id: &str) -> bool {
    let research = matches!(task.item.kind.trim().to_ascii_lowercase().as_str(), "spec" | "research");
    match id {
        "spec-approval" => task.item.state == work_state::REVIEW && research,
        "checks" => open_waits(task, "ci"),
        "review" => open_waits(task, "reviewer"),
        "merge-queue" => open_waits(task, "queue"),
        _ => false,
    }
}

/// The first gate after the task's stage that has not passed.
pub fn blocking(task: &BoardTask, rules: &[GateRule], marks: &[GateMark]) -> Option<GateBlock> {
    let stage = stage_of(task);
    rules.iter().filter(|r| r.after == stage).find_map(|rule| one_gate(task, rule, marks))
}

/// Whether `task`, at the gate's `after` stage, waits at it: what the `gate_waiting_over` watch times.
pub fn waits_at(task: &BoardTask, rule: &GateRule, marks: &[GateMark]) -> bool {
    one_gate(task, rule, marks).is_some()
}

fn one_gate(task: &BoardTask, rule: &GateRule, marks: &[GateMark]) -> Option<GateBlock> {
    let blocked = |how| GateBlock { id: rule.id.clone(), how, who: who_marks(rule), by: rule.by.clone() };
    if !rule.needs_marks {
        return computed_blocks(task, &rule.id).then(|| blocked("waiting"));
    }
    let mark = marks.iter().find(|m| m.gate == rule.id && m.work_id == task.item.id);
    match mark.map(|m| effective(m, rule, &head_key_since(task, Some(m.at)))) {
        Some(Effect::Passed) => None,
        Some(Effect::Failed) => Some(blocked("failing")),
        _ => Some(blocked("waiting")),
    }
}

/// What keeps `task` from leaving its stage on a factory's board; nothing on any other board.
pub fn holding(store: &Store, task: &BoardTask) -> Result<Option<GateBlock>, StoreError> {
    let Some(graph) = super::graph_for_board(store, &task.card.board_id) else { return Ok(None) };
    let marks = store.factory_gate_marks(Some(task.card.board_id.as_str()), None)?;
    Ok(blocking(task, &rules_of(&graph), &marks))
}

/// [`holding`] for a task its holder is finishing, to Review (`to_review`) or to done. The holder is at the stage it
/// works in although the task waits on a question, its lease ran out, or its pull request merged meanwhile. A hand-in
/// that leaves the task in the review stage moves it past nothing.
pub fn holding_a_finish(store: &Store, task: &BoardTask, to_review: bool) -> Result<Option<GateBlock>, StoreError> {
    let mut worked = task.clone();
    worked.item.state = work_state::CLAIMED.to_string();
    if let Some(pr) = worked.card.pr.as_mut() {
        pr.merged_at = None;
    }
    if to_review && stage_of(&worked) == "review" {
        return Ok(None);
    }
    holding(store, &worked)
}

#[cfg(test)]
#[path = "hold_tests.rs"]
mod tests;

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `gate_waiting_over` watch (the Factory MuxAPI spec §1.4): once a minute, for each board an agent watches
//! for it, how long each task has waited at a gate, a note to the watcher when that passes the watch's `minutes` (at most
//! one per gate per hour), and one more when no task has waited that long any more.
//!
//! A task waits at a gate when it is at the gate's `after` stage and the gate does not pass it. As on the board's counts,
//! a gate that needs marks is counted only once an agent has marked one on the board: before that it is a rule only, and
//! every task at its stage would count.
//!
//! How long: from when this process first saw the task waiting there, and never from later than its last change before
//! then, so a restart does not start every wait over. Nothing is stored.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use agentmux_common::time::now_ms;

use super::factory_gates::{gate_label, rules_of, tell_one, AgentNotes, NoteSink, Telling, DEFAULT_WAITING_MINUTES};
use super::factory_operate::waits_at;
use super::AppState;
use crate::backend::kanban::FINISHED_WINDOW_MS;
use crate::backend::reactive::sanitize::quote_in_system_note;
use crate::backend::storage::store::Store;
use crate::backend::storage::work_board::BoardTask;
use crate::backend::storage::work_boards::Board;
use crate::backend::storage::work_factory_gates::{FactoryWatch, GateRule, GateWho};
use crate::backend::storage::work_queue::work_state;
use crate::backend::storage::work_spend::factory_stage_of;

const EVENT: &str = "gate_waiting_over";
const TICK: Duration = Duration::from_secs(60);
/// The most tasks of one board looked at in a pass.
const BOARD_LIMIT: usize = 500;

/// Since when each task has waited at each gate, by (board, gate, task).
#[derive(Default)]
pub(crate) struct Waits {
    since: HashMap<(String, String, String), i64>,
}

/// Run the check once a minute.
pub(crate) fn start(state: AppState) {
    tokio::spawn(async move {
        let mut waits = Waits::default();
        let mut every = tokio::time::interval(TICK);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            every.tick().await;
            let store = state.work_store.clone();
            waits = tokio::task::spawn_blocking(move || {
                check(&store, &AgentNotes, &mut waits, now_ms());
                waits
            })
            .await
            .unwrap_or_default();
        }
    });
}

/// One pass over the boards that have such a watch.
pub(crate) fn check(store: &Store, sink: &dyn NoteSink, waits: &mut Waits, now: i64) {
    let Ok(boards) = store.work_boards_list(false, now) else { return };
    let mut seen: HashSet<(String, String, String)> = HashSet::new();
    for board in &boards {
        let Ok(watches) = store.factory_watches(&board.id) else { continue };
        let watches: Vec<FactoryWatch> = watches.into_iter().filter(|w| w.on.iter().any(|o| o == EVENT)).collect();
        if watches.is_empty() {
            continue;
        }
        check_board(store, sink, board, &watches, waits, &mut seen, now);
    }
    // A task that stopped waiting, and a board no longer watched, start over next time.
    waits.since.retain(|key, _| seen.contains(key));
}

fn check_board(store: &Store, sink: &dyn NoteSink, board: &Board, watches: &[FactoryWatch], waits: &mut Waits, seen: &mut HashSet<(String, String, String)>, now: i64) {
    let graph = super::kanban_counts::graph_of(store, board);
    let (Ok(marks), Ok(tasks)) = (
        store.factory_gate_marks(Some(&board.id), None),
        store.work_board_list_in(Some(&board.id), now - FINISHED_WINDOW_MS, BOARD_LIMIT, now),
    ) else {
        return;
    };
    let tracked = |rule: &GateRule| !rule.needs_marks || rule.who == GateWho::Computed || marks.iter().any(|m| m.gate == rule.id);
    for rule in rules_of(&graph).iter().filter(|r| tracked(r)) {
        // The waiting tasks of this gate, each with how long it has waited.
        let mut waiting: Vec<(i64, &BoardTask)> = Vec::new();
        for task in tasks.iter().filter(|t| t.item.state != work_state::CANCELLED && factory_stage_of(t) == rule.after && waits_at(t, rule, &marks)) {
            let key = (board.id.clone(), rule.id.clone(), task.item.id.clone());
            let since = *waits.since.entry(key.clone()).or_insert_with(|| last_change(task).min(now));
            seen.insert(key);
            waiting.push((now - since, task));
        }
        waiting.sort_by(|a, b| b.0.cmp(&a.0));
        for watch in watches {
            tell(store, sink, board, &gate_label(&graph, &rule.id), rule, watch, &waiting, now);
        }
    }
}

/// The latest change anything recorded for the task: the queue's, the card's, or a pull request's merge.
fn last_change(t: &BoardTask) -> i64 {
    let merged = t.card.prs.iter().filter_map(|p| p.merged_at).chain(t.card.pr.as_ref().and_then(|p| p.merged_at)).max();
    t.item.updated_at.max(t.card.updated_at).max(merged.unwrap_or(0))
}

/// Tell one watcher about one gate: that tasks have waited over its minutes, or that none has any more.
#[allow(clippy::too_many_arguments)]
fn tell(store: &Store, sink: &dyn NoteSink, board: &Board, label: &str, rule: &GateRule, watch: &FactoryWatch, waiting: &[(i64, &BoardTask)], now: i64) {
    let minutes = watch.minutes.unwrap_or(DEFAULT_WAITING_MINUTES);
    let over = waiting.iter().filter(|(waited, _)| *waited > minutes * 60_000).count();
    let text = match waiting.first() {
        Some((longest, task)) if over > 0 => format!(
            "[AgentMux] {over} task(s) have waited over {minutes} minutes at Factory gate \"{}\" (board {}); the longest is {}, {} minutes.",
            quote_in_system_note(label),
            quote_in_system_note(&board.slug),
            quote_in_system_note(&task.card.task_ref),
            longest / 60_000,
        ),
        _ => format!(
            "[AgentMux] No task has waited over {minutes} minutes at Factory gate \"{}\" (board {}) any more.",
            quote_in_system_note(label),
            quote_in_system_note(&board.slug),
        ),
    };
    let key = format!("wait:{}", rule.id);
    let telling = Telling { board_id: &board.id, kind: EVENT, key: &key, problem: over > 0, text: &text, actor: "" };
    tell_one(store, sink, Some(board), watch, &telling, now);
}

#[cfg(test)]
#[path = "factory_waiting_tests.rs"]
mod tests;

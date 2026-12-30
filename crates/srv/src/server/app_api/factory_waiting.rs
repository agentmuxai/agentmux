// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The two watches that are checked once a minute (the Factory MuxAPI spec §1.4), for each board an agent watches.
//!
//! `task_failed`: a note naming the tasks that have failed, each once, whatever made them fail.
//!
//! `gate_waiting_over`: how long each task has waited at a gate, a note to the watcher when that passes the watch's
//! `minutes` (at most one per gate per hour), and one more when no task has waited that long any more.
//!
//! A task waits at a gate when it is at the gate's `after` stage and the gate does not pass it. As on the board's counts,
//! a gate that needs marks is counted only once an agent has marked one on the board: before that it is a rule only, and
//! every task at its stage would count. A gate its factory counts from the start is the exception: its note names the
//! tasks that wait, since finished work is in no other list an agent can read, and leaves out those already marked
//! failed, which wait on the person's answer and would otherwise be named again every hour.
//!
//! How long: from when this process first saw the task waiting there, and never from later than its last change before
//! then, so a restart does not start every wait over. Nothing is stored, so a restart names the failed tasks again.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use agentmux_common::time::now_ms;

use super::factory_gates::{gate_label, rules_of, tell_one, AgentNotes, NoteSink, Telling, DEFAULT_WAITING_MINUTES};
use super::factory_gates::still_at;
use super::factory_operate::waits_at;
use super::AppState;
use crate::backend::kanban::FINISHED_WINDOW_MS;
use crate::backend::reactive::sanitize::quote_in_system_note;
use crate::backend::storage::store::Store;
use crate::backend::storage::work_board::BoardTask;
use crate::backend::storage::work_boards::Board;
use crate::backend::storage::work_factory_gates::{FactoryWatch, GateRule, GateWho};
use crate::backend::storage::work_queue::work_state;
use crate::backend::storage::work_spend::{factory_stage_of, AFTER_RELEASE};

const EVENT: &str = "gate_waiting_over";
const FAILED: &str = "task_failed";
/// The most failed tasks one note names.
const NAMED: usize = 10;
/// The most waiting tasks a note names, for a gate counted from the start.
const MAX_NAMED_WAITING: usize = 20;
const TICK: Duration = Duration::from_secs(60);
/// The most tasks of one board looked at in a pass.
const BOARD_LIMIT: usize = 500;

/// Since when each task has waited at each gate, by (board, gate, task).
#[derive(Default)]
pub(crate) struct Waits {
    since: HashMap<(String, String, String), i64>,
    /// The failed tasks each watcher has been told of, by (board, watcher, task).
    told_failed: HashSet<(String, String, String)>,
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
    let mut failed: HashSet<(String, String, String)> = HashSet::new();
    for board in &boards {
        // A read that fails says nothing about the board, so what its watchers were told is kept.
        let Ok(watches) = store.factory_watches(&board.id) else {
            keep_told(waits, &board.id, &mut failed);
            continue;
        };
        let of = |event: &str| -> Vec<FactoryWatch> { watches.iter().filter(|w| w.on.iter().any(|o| o == event)).cloned().collect() };
        let waiting = of(EVENT);
        if !waiting.is_empty() {
            check_board(store, sink, board, &waiting, waits, &mut seen, now);
        }
        let failing = of(FAILED);
        if !failing.is_empty() {
            let tasks = store.work_board_list_in(Some(&board.id), now - FINISHED_WINDOW_MS, BOARD_LIMIT, now).ok();
            check_failed(store, sink, board, tasks, &failing, waits, &mut failed, now);
        }
    }
    // A task that stopped waiting or failing, and a board no longer watched, start over next time.
    waits.since.retain(|key, _| seen.contains(key));
    waits.told_failed.retain(|key| failed.contains(key));
}

/// Carry over what was told about `board`'s failed tasks, for a pass that could not read them.
fn keep_told(waits: &Waits, board: &str, failed: &mut HashSet<(String, String, String)>) {
    failed.extend(waits.told_failed.iter().filter(|(told, _, _)| told == board).cloned());
}

/// Name to each watcher the board's failed tasks it has not been told of, in one note. `tasks` is `None` when the
/// board's tasks could not be read.
#[allow(clippy::too_many_arguments)]
fn check_failed(store: &Store, sink: &dyn NoteSink, board: &Board, tasks: Option<Vec<BoardTask>>, watches: &[FactoryWatch], waits: &mut Waits, failed: &mut HashSet<(String, String, String)>, now: i64) {
    let Some(tasks) = tasks else { return keep_told(waits, &board.id, failed) };
    let broken: Vec<&BoardTask> = tasks.iter().filter(|t| t.item.state == work_state::FAILED).collect();
    for watch in watches {
        let mut new: Vec<&BoardTask> = Vec::new();
        for task in &broken {
            let key = (board.id.clone(), watch.agent.clone(), task.item.id.clone());
            failed.insert(key.clone());
            if waits.told_failed.insert(key) {
                new.push(task);
            }
        }
        let Some(first) = new.first() else { continue };
        let mut names = new.iter().take(NAMED).map(|t| quote_in_system_note(&t.card.task_ref)).collect::<Vec<_>>().join(", ");
        if new.len() > NAMED {
            names.push_str(&format!(" and {} more", new.len() - NAMED));
        }
        let text = format!(
            "[AgentMux] {} task(s) on board {} failed and wait for someone: {names}. Tasks get says why; Tasks retry offers one again.",
            new.len(),
            quote_in_system_note(&board.slug),
        );
        // A key per note, never used again: `told_failed` already says each failure once, and a task that is retried and
        // fails again within the hour is a new one, which the hourly hold on a repeated key would drop.
        let key = format!("failed:{}:{now}", first.item.id);
        let telling = Telling { board_id: &board.id, kind: FAILED, key: &key, problem: true, text: &text, actor: "" };
        tell_one(store, sink, Some(board), watch, &telling, now);
    }
}

fn check_board(store: &Store, sink: &dyn NoteSink, board: &Board, watches: &[FactoryWatch], waits: &mut Waits, seen: &mut HashSet<(String, String, String)>, now: i64) {
    let graph = super::kanban_counts::graph_of(store, board);
    let (Ok(marks), Ok(tasks)) = (
        store.factory_gate_marks(Some(&board.id), None),
        store.work_board_list_in(Some(&board.id), now - FINISHED_WINDOW_MS, BOARD_LIMIT, now),
    ) else {
        return;
    };
    let tracked = |rule: &GateRule| !rule.needs_marks || rule.who == GateWho::Computed || rule.from_start || marks.iter().any(|m| m.gate == rule.id);
    for rule in rules_of(&graph).iter().filter(|r| tracked(r)) {
        // The waiting tasks of this gate, each with how long it has waited.
        let mut waiting: Vec<(i64, &BoardTask)> = Vec::new();
        let answered = |t: &BoardTask| rule.from_start && marks.iter().any(|m| m.gate == rule.id && m.work_id == t.item.id && m.state == "failed");
        for task in tasks.iter().filter(|t| stands_at(t, rule) && waits_at(t, rule, &marks) && !answered(t)) {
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

/// Whether `t` stands at `rule`'s gate, as the board's counts place it: a released task that was reopened is in its
/// state's column, and a cancelled one has no next stage.
fn stands_at(t: &BoardTask, rule: &GateRule) -> bool {
    let stage = factory_stage_of(t);
    (stage != AFTER_RELEASE || t.item.state == work_state::DONE) && still_at(stage, rule)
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
    let names = if rule.from_start {
        let late = waiting.iter().filter(|(waited, _)| *waited > minutes * 60_000).take(MAX_NAMED_WAITING);
        let refs: Vec<String> = late.map(|(_, t)| quote_in_system_note(&t.card.task_ref)).collect();
        let more = match over.saturating_sub(MAX_NAMED_WAITING) {
            0 => String::new(),
            n => format!(" and {n} more"),
        };
        format!(" Waiting: {}{more}.", refs.join(", "))
    } else {
        String::new()
    };
    let text = match waiting.first() {
        Some((longest, task)) if over > 0 => format!(
            "[AgentMux] {over} task(s) have waited over {minutes} minutes at Factory gate \"{}\" (board {}); the longest is {}, {} minutes.{names}",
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

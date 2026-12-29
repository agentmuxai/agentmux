// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A pane left open: a helper's end on the parent's stream ends its record at once, mid-turn.

use std::sync::Arc;

use serde_json::{json, Value};

use super::super::types::*;
use super::super::SubagentWatcher;
use super::{changes_in, may_change_helpers};
use crate::backend::eventbus::EventBus;

const BLOCK: &str = "live-end-block";

struct Pane {
    watcher: SubagentWatcher,
    dir: tempfile::TempDir,
}

impl Pane {
    fn new() -> Self {
        let store = Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
        Self {
            watcher: SubagentWatcher::new(
                Arc::new(EventBus::new()),
                store.clone(),
                store.clone(),
                store,
            ),
            dir: tempfile::tempdir().unwrap(),
        }
    }

    /// A helper seen live: its transcript and sidecar, under `<session>/subagents/`.
    fn helper(&self, id: &str) {
        let dir = self.dir.path().join("projects/ws/sess-live/subagents");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("agent-{id}.jsonl"));
        std::fs::write(
            dir.join(format!("agent-{id}.meta.json")),
            format!("{{\"toolUseId\":\"toolu_{id}\"}}"),
        )
        .unwrap();
        std::fs::write(
            &path,
            "{\"type\":\"assistant\",\"timestamp\":\"2026-06-01T10:00:00Z\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"working\"}]}}\n",
        )
        .unwrap();
        self.watcher
            .process_jsonl_change("parent", BLOCK, &path, true);
    }

    fn hears(&self, line: Value) {
        self.watcher.apply_helper_changes(BLOCK, &changes_in(&line));
    }

    fn status(&self, id: &str) -> SubAgentStatus {
        self.watcher.get_info(id).unwrap().status
    }
}

fn notification(id: &str, status: &str) -> Value {
    json!({"type": "system", "subtype": "task_notification", "task_id": id, "tool_use_id": format!("toolu_{id}"), "status": status})
}

fn result(id: &str, tool_use_result: Value, is_error: bool) -> Value {
    json!({"type": "user", "parent_tool_use_id": null, "tool_use_result": tool_use_result,
        "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": format!("toolu_{id}"), "is_error": is_error, "content": "x"}]}})
}

#[test]
fn a_background_helper_that_ends_mid_turn_is_completed_at_once() {
    let pane = Pane::new();
    pane.helper("ends");
    pane.helper("runs-on");

    pane.hears(notification("ends", "completed"));

    assert_eq!(pane.status("ends"), SubAgentStatus::Completed);
    assert_eq!(pane.status("runs-on"), SubAgentStatus::Active);
}

#[test]
fn the_note_that_a_helper_was_launched_ends_nothing() {
    let pane = Pane::new();
    pane.helper("launched");

    pane.hears(result(
        "launched",
        json!({"status": "async_launched", "isAsync": true}),
        false,
    ));
    pane.hears(result(
        "launched",
        json!({"status": "teammate_spawned"}),
        false,
    ));

    assert_eq!(pane.status("launched"), SubAgentStatus::Active);
}

#[test]
fn a_foreground_helpers_own_result_ends_it() {
    let pane = Pane::new();
    pane.helper("fore");
    pane.helper("broke");

    pane.hears(result("fore", json!({"status": "completed"}), false));
    pane.hears(result("broke", json!("Error: interrupted"), true));

    assert_eq!(pane.status("fore"), SubAgentStatus::Completed);
    assert_eq!(pane.status("broke"), SubAgentStatus::Completed);
}

#[test]
fn a_task_update_names_only_the_task_and_a_stop_is_a_cut_off() {
    let pane = Pane::new();
    pane.helper("stopped");

    pane.hears(json!({"type": "system", "subtype": "task_updated", "task_id": "stopped", "patch": {"status": "killed"}}));

    assert_eq!(pane.status("stopped"), SubAgentStatus::Abandoned);
}

#[test]
fn a_helper_started_again_is_running_again() {
    let pane = Pane::new();
    pane.helper("again");
    pane.hears(notification("again", "completed"));

    pane.hears(json!({"type": "system", "subtype": "task_started", "task_id": "again", "task_type": "local_agent"}));

    assert_eq!(pane.status("again"), SubAgentStatus::Active);
}

/// A container's reader parses only the lines that pass the text check.
#[test]
fn every_line_that_changes_a_helper_passes_the_containers_text_check() {
    for line in [
        notification("a", "completed"),
        json!({"type": "system", "subtype": "task_started", "task_id": "a", "task_type": "local_agent"}),
        json!({"type": "system", "subtype": "task_updated", "task_id": "a", "patch": {"status": "killed"}}),
        result("a", json!({"status": "completed"}), false),
        result("a", json!("Error: interrupted"), true),
    ] {
        assert!(!changes_in(&line).is_empty(), "{line}");
        assert!(may_change_helpers(&line.to_string()), "{line}");
    }
    // An ordinary tool result is not parsed for it.
    assert!(!may_change_helpers(&result("a", json!("file contents"), false).to_string()));
}

#[test]
fn lines_that_name_no_helper_change_nothing() {
    for line in [
        json!({"type": "system", "subtype": "task_started", "task_id": "b1", "task_type": "local_bash"}),
        json!({"type": "system", "subtype": "task_updated", "task_id": "b1", "patch": {"is_backgrounded": true}}),
        json!({"type": "system", "subtype": "init"}),
        json!({"type": "assistant", "message": {"content": []}}),
        json!({"type": "user", "parent_tool_use_id": "toolu_outer", "tool_use_result": {"status": "completed"},
            "message": {"content": [{"type": "tool_result", "tool_use_id": "toolu_inner"}]}}),
        json!({"type": "user", "message": {"role": "user", "content": "plain words"}}),
    ] {
        assert!(changes_in(&line).is_empty(), "{line}");
    }
}

#[test]
fn a_stopped_helper_stays_stopped_when_its_last_line_is_read_late() {
    let pane = Pane::new();
    pane.helper("late");
    pane.hears(notification("late", "killed"));
    assert_eq!(pane.status("late"), SubAgentStatus::Abandoned);
    let path = pane.dir.path().join("projects/ws/sess-live/subagents/agent-late.jsonl");
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str("{\"type\":\"assistant\",\"timestamp\":\"2026-06-01T10:00:05Z\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"last\"}]}}\n");
    std::fs::write(&path, text).unwrap();
    pane.watcher.process_jsonl_change("parent", BLOCK, &path, true);
    assert_eq!(pane.status("late"), SubAgentStatus::Abandoned);
}

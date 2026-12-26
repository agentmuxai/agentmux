// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Opening a pane while its agent is mid-turn: the backfill replays every transcript on disk, and a helper is
//! shown running only when nothing says it ended.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::super::types::*;
use super::super::SubagentWatcher;
use crate::backend::blockcontroller::{BlockControllerRuntimeStatus, BlockInputUnion, Controller};
use crate::backend::eventbus::EventBus;

const SESSION: &str = "sess-replay";
/// When the parent's running process started, and a time before and after it.
const PROCESS_STARTED: &str = "2026-06-01T10:00:00Z";
const BEFORE: &str = "2026-06-01T09:00:00Z";
const AFTER: &str = "2026-06-01T10:30:00Z";

struct Parent {
    block_id: String,
    turn_active: bool,
}

impl Controller for Parent {
    fn start(
        &self,
        _: crate::backend::obj::MetaMapType,
        _: Option<serde_json::Value>,
        _: bool,
    ) -> Result<(), String> {
        Ok(())
    }
    fn stop(&self, _: bool, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn get_runtime_status(&self) -> BlockControllerRuntimeStatus {
        BlockControllerRuntimeStatus {
            blockid: self.block_id.clone(),
            turn_active: self.turn_active,
            shellprocstatus: crate::backend::blockcontroller::STATUS_RUNNING.to_string(),
            spawn_ts_ms: Some(millis(PROCESS_STARTED)),
            ..Default::default()
        }
    }
    fn send_input(&self, _: BlockInputUnion, _: Option<u64>) -> Result<(), String> {
        Ok(())
    }
    fn controller_type(&self) -> &str {
        "stub"
    }
    fn block_id(&self) -> &str {
        &self.block_id
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

fn millis(at: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(at)
        .unwrap()
        .timestamp_millis()
}

fn parent(name: &str, turn_active: bool) -> String {
    let block_id = format!("replay-{name}-{}", super::super::parse::now_millis());
    crate::backend::blockcontroller::register_controller(
        &block_id,
        Arc::new(Parent {
            block_id: block_id.clone(),
            turn_active,
        }),
    );
    block_id
}

fn watcher() -> SubagentWatcher {
    let store = Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
    SubagentWatcher::new(
        Arc::new(EventBus::new()),
        store.clone(),
        store.clone(),
        store,
    )
}

/// A session on disk as the CLI leaves it: the parent's transcript beside `<session>/subagents/`.
struct Session {
    config_dir: tempfile::TempDir,
    parent_lines: Vec<String>,
}

impl Session {
    fn new() -> Self {
        let config_dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(
            config_dir
                .path()
                .join("projects/ws")
                .join(SESSION)
                .join("subagents"),
        )
        .unwrap();
        Self {
            config_dir,
            parent_lines: Vec::new(),
        }
    }

    fn subagents_dir(&self) -> PathBuf {
        self.config_dir
            .path()
            .join("projects/ws")
            .join(SESSION)
            .join("subagents")
    }

    /// A helper whose last line is at `at`, in `dir`, with its sidecar.
    fn helper_in(&self, dir: &Path, id: &str, at: &str, finished: bool) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join(format!("agent-{id}.jsonl")),
            format!(
                "{{\"type\":\"assistant\",\"timestamp\":\"{at}\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"working\"}}]}}}}\n"
            ),
        )
        .unwrap();
        let finished = if finished { ",\"finished\":true" } else { "" };
        std::fs::write(
            dir.join(format!("agent-{id}.meta.json")),
            format!("{{\"toolUseId\":\"toolu_{id}\"{finished}}}"),
        )
        .unwrap();
    }

    fn helper(&self, id: &str, at: &str) {
        self.helper_in(&self.subagents_dir(), id, at, false);
    }

    fn parent_got_result(&mut self, id: &str) {
        self.parent_lines.push(format!(
            "{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"toolu_{id}\",\"content\":\"done\"}}]}}}}"
        ));
    }

    fn open_pane(&self, watcher: &SubagentWatcher, block_id: &str) {
        std::fs::write(
            self.config_dir
                .path()
                .join("projects/ws")
                .join(format!("{SESSION}.jsonl")),
            self.parent_lines.join("\n"),
        )
        .unwrap();
        watcher.scan_session_subagents("parent", block_id, self.config_dir.path(), SESSION);
    }
}

fn status(watcher: &SubagentWatcher, id: &str) -> SubAgentStatus {
    watcher
        .get_info(id)
        .unwrap_or_else(|| panic!("{id} not recorded"))
        .status
}

#[test]
fn a_pane_opened_mid_turn_shows_only_the_helper_still_running() {
    let block_id = parent("six", true);
    let mut session = Session::new();
    let finished: Vec<String> = (1..=6).map(|n| format!("six-done-{n}")).collect();
    for id in &finished {
        session.helper(id, AFTER);
        session.parent_got_result(id);
    }
    session.helper("six-running", AFTER);

    let watcher = watcher();
    session.open_pane(&watcher, &block_id);

    for id in &finished {
        assert_eq!(status(&watcher, id), SubAgentStatus::Completed, "{id}");
    }
    assert_eq!(status(&watcher, "six-running"), SubAgentStatus::Active);
}

#[test]
fn one_with_no_result_from_an_earlier_process_shows_as_stopped() {
    let block_id = parent("earlier", true);
    let session = Session::new();
    session.helper("earlier-cut-off", BEFORE);

    let watcher = watcher();
    session.open_pane(&watcher, &block_id);

    assert_eq!(
        status(&watcher, "earlier-cut-off"),
        SubAgentStatus::Abandoned
    );
}

#[test]
fn a_sidecar_that_says_finished_is_proof_enough() {
    let block_id = parent("flag", true);
    let session = Session::new();
    session.helper_in(&session.subagents_dir(), "flag-done", AFTER, true);

    let watcher = watcher();
    session.open_pane(&watcher, &block_id);

    assert_eq!(status(&watcher, "flag-done"), SubAgentStatus::Completed);
}

#[test]
fn an_idle_parent_shows_what_returned_as_completed() {
    let block_id = parent("idle", false);
    let mut session = Session::new();
    session.helper("idle-done", AFTER);
    session.parent_got_result("idle-done");
    session.helper("idle-cut-off", AFTER);

    let watcher = watcher();
    session.open_pane(&watcher, &block_id);

    assert_eq!(status(&watcher, "idle-done"), SubAgentStatus::Completed);
    assert_eq!(status(&watcher, "idle-cut-off"), SubAgentStatus::Abandoned);
}

#[test]
fn a_helper_already_tracked_as_running_is_settled_when_the_pane_opens_again() {
    let block_id = parent("again", true);
    let mut session = Session::new();
    session.helper("again-done", AFTER);
    let watcher = watcher();
    session.open_pane(&watcher, &block_id);
    assert_eq!(status(&watcher, "again-done"), SubAgentStatus::Active);

    session.parent_got_result("again-done");
    session.open_pane(&watcher, &block_id);

    assert_eq!(status(&watcher, "again-done"), SubAgentStatus::Completed);
}

#[test]
fn a_workflows_members_are_judged_the_same_way() {
    let block_id = parent("wf", true);
    let mut session = Session::new();
    let run = session.subagents_dir().join("workflows/wf_replay");
    session.helper_in(&run, "wf-done-1", AFTER, false);
    session.helper_in(&run, "wf-done-2", AFTER, true);
    session.helper_in(&run, "wf-cut-off", BEFORE, false);
    session.parent_got_result("wf-done-1");

    let watcher = watcher();
    session.open_pane(&watcher, &block_id);

    assert_eq!(status(&watcher, "wf-done-1"), SubAgentStatus::Completed);
    assert_eq!(status(&watcher, "wf-done-2"), SubAgentStatus::Completed);
    assert_eq!(status(&watcher, "wf-cut-off"), SubAgentStatus::Abandoned);
    let dispatch = watcher
        .list_dispatches()
        .into_iter()
        .find(|d| d.dispatch_id == "wf_replay")
        .unwrap();
    assert_eq!(
        dispatch.status,
        DispatchStatus::Abandoned,
        "every member ended, one of them cut off"
    );
}

#[test]
fn a_replayed_workflow_that_ended_long_ago_is_not_shown_running() {
    let block_id = parent("wf-old", true);
    let mut session = Session::new();
    let run = session.subagents_dir().join("workflows/wf_old");
    for id in ["wf-old-1", "wf-old-2"] {
        session.helper_in(&run, id, AFTER, false);
        session.parent_got_result(id);
    }

    let watcher = watcher();
    session.open_pane(&watcher, &block_id);

    let dispatch = watcher
        .list_dispatches()
        .into_iter()
        .find(|d| d.dispatch_id == "wf_old")
        .unwrap();
    assert_eq!(dispatch.status, DispatchStatus::Completed);
}

fn maop_restarted(name: &str, turn_active: bool) -> (SubagentWatcher, Session, String, String) {
    let block_id = parent(name, turn_active);
    let mut session = Session::new();
    let id = format!("{name}-again");
    session.helper(&id, AFTER);
    session.parent_got_result(&id);
    let watcher = watcher();
    session.open_pane(&watcher, &block_id);
    assert_eq!(status(&watcher, &id), SubAgentStatus::Completed);
    let line = serde_json::json!({"type": "system", "subtype": "task_started", "task_id": id, "task_type": "local_agent"});
    watcher.apply_helper_changes(&block_id, &super::super::live_end::changes_in(&line));
    assert_eq!(status(&watcher, &id), SubAgentStatus::Active, "running again");
    (watcher, session, block_id, id)
}

#[test]
fn maop_probe_a_helper_running_again_stays_running_when_the_pane_opens_again() {
    let (watcher, session, block_id, id) = maop_restarted("maop-open", true);
    session.open_pane(&watcher, &block_id);
    assert_eq!(status(&watcher, &id), SubAgentStatus::Active);
}

#[test]
fn maop_probe_a_helper_running_again_stays_running_when_the_parents_turn_ends() {
    let (watcher, _session, block_id, id) = maop_restarted("maop-turn", false);
    watcher.reconcile_stale_subagents(&block_id, SESSION);
    assert_eq!(status(&watcher, &id), SubAgentStatus::Active);
}

#[test]
fn a_finished_sidecar_answers_without_the_parents_transcript() {
    let session = Session::new();
    session.helper_in(&session.subagents_dir(), "sidecar-done", AFTER, true);
    let mut evidence = super::ReplayEvidence::of("no-such-block");

    let proof = evidence.proof_for(&session.subagents_dir().join("agent-sidecar-done.jsonl"), None);

    assert!(proof.returned);
    assert!(evidence.parents.is_empty(), "the parent was read");
}

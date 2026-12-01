// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::server::app_api::{memory_read_impl, memory_write_impl};
use crate::backend::storage::agent_native_memory_versions::content_hash;
use crate::backend::storage::dreams::{op, trigger, DreamOp};

const AGENT: &str = "agent-dream-1";
const NOW: i64 = 1_800_000_000_000;

fn state_with_agent(tmp: &std::path::Path) -> AppState {
    let state = crate::server::tests::test_state();
    let mut def = crate::backend::storage::AgentDefinition {
        working_directory: tmp.to_string_lossy().to_string(),
        ..crate::backend::storage::agents::test_agent_def(AGENT, "Test Agent", "claude", "host", 0, "")
    };
    state.mstore.agent_def_insert(&mut def).unwrap();
    state
        .mstore
        .agent_content_set(&crate::backend::storage::AgentContent {
            agent_id: AGENT.to_string(),
            content_type: "env".to_string(),
            content: format!("CLAUDE_CONFIG_DIR={}\n", tmp.display()),
            updated_at: 0,
        })
        .unwrap();
    state
}

fn seed(state: &AppState, files: &[(&str, &str)]) {
    for (f, t) in files {
        memory_write_impl(state, AGENT, f, t, None).unwrap();
    }
}

fn read(state: &AppState, f: &str) -> Option<String> {
    memory_read_impl(state, AGENT, f).ok().map(|r| r.content)
}

fn op_of(id: &str, kind: &str, file: &str) -> DreamOp {
    DreamOp {
        id: id.into(),
        dream_id: "d1".into(),
        seq: 0,
        op: kind.into(),
        filename: file.into(),
        merged_from: "[]".into(),
        base_hash: String::new(),
        base_text: String::new(),
        new_text: String::new(),
        reason: String::new(),
        evidence: "[]".into(),
        flags: "[]".into(),
        applied_version_id: String::new(),
        merged_bases: "[]".into(),
    }
}

fn rewrite(id: &str, f: &str, old: &str, new: &str) -> DreamOp {
    DreamOp { base_hash: content_hash(old), base_text: old.into(), new_text: new.into(), ..op_of(id, op::REWRITE, f) }
}

fn add(id: &str, f: &str, new: &str) -> DreamOp {
    DreamOp { new_text: new.into(), ..op_of(id, op::ADD, f) }
}

fn remove(id: &str, f: &str, old: &str) -> DreamOp {
    DreamOp { base_hash: content_hash(old), base_text: old.into(), ..op_of(id, op::REMOVE, f) }
}

fn merge(id: &str, f: &str, old: &str, from: &str, from_text: &str, new: &str) -> DreamOp {
    DreamOp {
        base_hash: content_hash(old),
        base_text: old.into(),
        new_text: new.into(),
        merged_from: format!("[{from:?}]"),
        merged_bases: json!([{"file": from, "hash": content_hash(from_text), "text": from_text}]).to_string(),
        ..op_of(id, op::MERGE, f)
    }
}

/// A dream of `AGENT`'s personal memory waiting for review, with these operations.
fn ready_dream(state: &AppState, ops: Vec<DreamOp>) {
    let d = Dream::queued("d1", memory_kind::PERSONAL, AGENT, trigger::NIGHTLY, NOW);
    state.id_store.dream_insert(&d).unwrap();
    for (from, to) in [(dstate::QUEUED, dstate::RUNNING), (dstate::RUNNING, dstate::READY)] {
        assert!(state.id_store.dream_move("d1", from, to, "", "", NOW).unwrap());
    }
    state.id_store.dream_ops_insert("d1", &ops).unwrap();
}

fn dream_state(state: &AppState) -> String {
    state.id_store.dream_get("d1").unwrap().unwrap().state
}

fn four_ops() -> Vec<DreamOp> {
    vec![
        rewrite("o1", "a.md", "A", "A2"),
        add("o2", "c.md", "C"),
        remove("o3", "b.md", "B"),
        merge("o4", "m.md", "M", "m__conflict_1.md", "M!", "MM"),
    ]
}

fn seeded() -> (tempfile::TempDir, AppState) {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agent(tmp.path());
    seed(&state, &[("a.md", "A"), ("b.md", "B"), ("m.md", "M"), ("m__conflict_1.md", "M!")]);
    ready_dream(&state, four_ops());
    (tmp, state)
}

#[tokio::test]
async fn an_applied_dream_changes_the_files_as_versions_labelled_dream() {
    let (_tmp, state) = seeded();
    assert_eq!(dream_apply_impl(&state, "d1", "person", NOW).unwrap(), Ran::Done { steps: 5 });
    assert_eq!(read(&state, "a.md").as_deref(), Some("A2"));
    assert_eq!(read(&state, "c.md").as_deref(), Some("C"));
    assert_eq!(read(&state, "m.md").as_deref(), Some("MM"));
    assert_eq!((read(&state, "b.md"), read(&state, "m__conflict_1.md")), (None, None));
    assert_eq!(dream_state(&state), dstate::APPLIED);

    let latest = state.id_store.agent_native_memory_version_latest(AGENT, "a.md").unwrap().unwrap();
    assert_eq!(latest.source, "dream");
    assert!(latest.source_detail.contains("\"dream_id\":\"d1\"") && latest.source_detail.contains("\"op_id\":\"o1\""));
    assert_eq!(latest.content_hash, content_hash("A2"), "the file matches its latest version, so drift detection records nothing");

    let ops = state.id_store.dream_ops("d1").unwrap();
    assert_eq!(ops[0].applied_version_id, latest.id);
    assert_eq!(ops[2].applied_version_id, REMOVED, "an operation that only removed a file wrote no version");
    assert!(ops.iter().all(|o| !o.applied_version_id.is_empty()));
}

#[tokio::test]
async fn a_file_edited_since_the_pass_read_it_stops_the_apply_before_anything_is_written() {
    let (_tmp, state) = seeded();
    memory_write_impl(&state, AGENT, "b.md", "B, edited meanwhile", None).unwrap();
    assert_eq!(dream_apply_impl(&state, "d1", "person", NOW).unwrap(), Ran::Stale(vec!["b.md".into()]));
    assert_eq!(read(&state, "a.md").as_deref(), Some("A"), "the other files are untouched too");
    assert_eq!(read(&state, "c.md"), None);
    assert_eq!(dream_state(&state), dstate::READY);
    assert!(state.id_store.dream_ops("d1").unwrap().iter().all(|o| o.applied_version_id.is_empty()));
}

#[tokio::test]
async fn a_revert_puts_every_file_back_as_new_versions_labelled_revert() {
    let (_tmp, state) = seeded();
    dream_apply_impl(&state, "d1", "person", NOW).unwrap();
    assert_eq!(dream_revert_impl(&state, "d1", "person", NOW + 1).unwrap(), Ran::Done { steps: 5 });
    assert_eq!(read(&state, "a.md").as_deref(), Some("A"));
    assert_eq!(read(&state, "b.md").as_deref(), Some("B"));
    assert_eq!(read(&state, "m.md").as_deref(), Some("M"));
    assert_eq!(read(&state, "m__conflict_1.md").as_deref(), Some("M!"));
    assert_eq!(read(&state, "c.md"), None);
    assert_eq!(dream_state(&state), dstate::REVERTED);
    let latest = state.id_store.agent_native_memory_version_latest(AGENT, "a.md").unwrap().unwrap();
    assert_eq!((latest.source.as_str(), latest.content_hash), ("revert", content_hash("A")));
}

#[tokio::test]
async fn a_revert_is_refused_for_a_file_the_agent_edited_after_the_dream() {
    let (_tmp, state) = seeded();
    dream_apply_impl(&state, "d1", "person", NOW).unwrap();
    memory_write_impl(&state, AGENT, "a.md", "A2 and then more", None).unwrap();
    assert_eq!(dream_revert_impl(&state, "d1", "person", NOW + 1).unwrap(), Ran::Stale(vec!["a.md".into()]));
    assert_eq!(read(&state, "a.md").as_deref(), Some("A2 and then more"));
    assert_eq!(dream_state(&state), dstate::APPLIED);
}

#[tokio::test]
async fn a_rejected_dream_writes_nothing_and_cannot_be_applied() {
    let (_tmp, state) = seeded();
    dream_reject_impl(&state, "d1", "person", NOW).unwrap();
    assert_eq!(dream_state(&state), dstate::REJECTED);
    assert_eq!(read(&state, "a.md").as_deref(), Some("A"));
    assert!(dream_apply_impl(&state, "d1", "person", NOW).unwrap_err().contains("rejected"));
}

#[tokio::test]
async fn an_apply_that_stopped_half_way_is_finished_by_applying_again_and_cannot_be_rejected() {
    let (_tmp, state) = seeded();
    // The first operation finished before the stop.
    memory_write_impl(&state, AGENT, "a.md", "A2", None).unwrap();
    let v = state.id_store.agent_native_memory_version_latest(AGENT, "a.md").unwrap().unwrap();
    assert!(state.id_store.dream_op_set_applied("o1", &v.id).unwrap());
    assert!(dream_reject_impl(&state, "d1", "person", NOW).unwrap_err().contains("partly applied"));
    assert_eq!(dream_apply_impl(&state, "d1", "person", NOW).unwrap(), Ran::Done { steps: 4 });
    assert_eq!(dream_state(&state), dstate::APPLIED);
    assert_eq!(read(&state, "c.md").as_deref(), Some("C"));
}

#[tokio::test]
async fn only_a_ready_dream_is_applied_and_only_an_applied_one_reverted() {
    let (_tmp, state) = seeded();
    assert!(dream_revert_impl(&state, "d1", "person", NOW).unwrap_err().contains("not applied"));
    dream_apply_impl(&state, "d1", "person", NOW).unwrap();
    assert!(dream_apply_impl(&state, "d1", "person", NOW).unwrap_err().contains("not ready"));
    assert!(dream_apply_impl(&state, "nope", "person", NOW).unwrap_err().contains("not found"));
}

#[tokio::test]
async fn a_global_memory_dream_is_not_run_from_here() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agent(tmp.path());
    let d = Dream::queued("g1", memory_kind::GLOBAL, "", trigger::NIGHTLY, NOW);
    state.id_store.dream_insert(&d).unwrap();
    assert!(dream_apply_impl(&state, "g1", "person", NOW).unwrap_err().contains("personal"));
}

#[tokio::test]
async fn an_apply_that_stopped_after_a_merge_wrote_its_file_is_finished_by_applying_again() {
    let (_tmp, state) = seeded();
    // The merge wrote its file and stopped before removing the merged one.
    memory_write_impl(&state, AGENT, "m.md", "MM", None).unwrap();
    assert_eq!(dream_apply_impl(&state, "d1", "person", NOW).unwrap(), Ran::Done { steps: 4 });
    assert_eq!(read(&state, "m__conflict_1.md"), None);
    assert_eq!(dream_state(&state), dstate::APPLIED);
    let ops = state.id_store.dream_ops("d1").unwrap();
    let m = state.id_store.agent_native_memory_version_latest(AGENT, "m.md").unwrap().unwrap();
    assert_eq!(ops[3].applied_version_id, m.id, "the merge notes the version that wrote its file");
}

#[tokio::test]
async fn a_revert_that_stopped_half_way_is_finished_by_reverting_again() {
    let (_tmp, state) = seeded();
    dream_apply_impl(&state, "d1", "person", NOW).unwrap();
    // Some files were put back before the stop.
    memory_write_impl(&state, AGENT, "a.md", "A", None).unwrap();
    std::fs::remove_file(memory_dir(&state).join("c.md")).unwrap();
    assert_eq!(dream_revert_impl(&state, "d1", "person", NOW + 1).unwrap(), Ran::Done { steps: 3 });
    assert_eq!(read(&state, "b.md").as_deref(), Some("B"));
    assert_eq!(read(&state, "m.md").as_deref(), Some("M"));
    assert_eq!(dream_state(&state), dstate::REVERTED);
}

#[tokio::test]
async fn an_add_creates_the_memory_folder_when_it_is_not_there_yet() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agent(tmp.path());
    ready_dream(&state, vec![add("o1", "first.md", "The first note.\n")]);
    assert_eq!(dream_apply_impl(&state, "d1", "person", NOW).unwrap(), Ran::Done { steps: 1 });
    assert_eq!(read(&state, "first.md").as_deref(), Some("The first note.\n"));
}

fn memory_dir(state: &AppState) -> std::path::PathBuf {
    SelfOwner::Uid(AGENT).dir_for_write(&state.mstore).unwrap()
}

/// Apply and reject of one dream at once (two windows): never files changed under a rejected dream.
#[tokio::test]
async fn an_apply_and_a_reject_at_once_leave_the_files_and_the_state_agreeing() {
    for _ in 0..12 {
        let (_tmp, state) = seeded();
        let (applied, rejected) = std::thread::scope(|s| {
            let a = s.spawn(|| dream_apply_impl(&state, "d1", "person", NOW));
            let r = s.spawn(|| dream_reject_impl(&state, "d1", "person", NOW));
            (a.join().unwrap(), r.join().unwrap())
        });
        match dream_state(&state).as_str() {
            "applied" => {
                assert!(applied.is_ok() && rejected.is_err(), "{applied:?} {rejected:?}");
                assert_eq!(read(&state, "a.md").as_deref(), Some("A2"));
            }
            "rejected" => {
                assert!(rejected.is_ok() && applied.is_err(), "{applied:?} {rejected:?}");
                assert_eq!(read(&state, "a.md").as_deref(), Some("A"), "a rejected dream changed nothing");
            }
            other => panic!("the dream is {other}"),
        }
    }
}

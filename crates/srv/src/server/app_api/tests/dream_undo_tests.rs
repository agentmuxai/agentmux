// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::agent_native_memory_versions::content_hash;
use crate::backend::storage::dreams::{op, trigger, verdict, Dream, OpCheck};
use crate::server::app_api::dream_exec::{dream_apply_checked_impl, dream_apply_impl, dream_revert_impl};
use crate::server::app_api::{memory_read_impl, memory_write_impl};

const AGENT: &str = "agent-dream-undo";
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

fn four_ops() -> Vec<DreamOp> {
    vec![
        DreamOp { base_hash: content_hash("A"), base_text: "A".into(), new_text: "A2".into(), ..op_of("o1", op::REWRITE, "a.md") },
        DreamOp { new_text: "C".into(), ..op_of("o2", op::ADD, "c.md") },
        DreamOp { base_hash: content_hash("B"), base_text: "B".into(), ..op_of("o3", op::REMOVE, "b.md") },
        DreamOp {
            base_hash: content_hash("M"),
            base_text: "M".into(),
            new_text: "MM".into(),
            merged_from: r#"["m__conflict_1.md"]"#.into(),
            merged_bases: serde_json::json!([{"file": "m__conflict_1.md", "hash": content_hash("M!"), "text": "M!"}]).to_string(),
            ..op_of("o4", op::MERGE, "m.md")
        },
    ]
}

fn dream_in(state: &AppState, to: &str) {
    let d = Dream::queued("d1", crate::backend::storage::dreams::memory_kind::PERSONAL, AGENT, trigger::NIGHTLY, NOW);
    state.id_store.dream_insert(&d).unwrap();
    let path: &[&str] = if to == dstate::CHECKING || to == dstate::REFUSED { &[dstate::RUNNING, dstate::CHECKING] } else { &[dstate::RUNNING, dstate::READY] };
    let mut from = dstate::QUEUED;
    for next in path {
        assert!(state.id_store.dream_move("d1", from, next, "", "", NOW).unwrap());
        from = next;
    }
    if to == dstate::REFUSED {
        assert!(state.id_store.dream_move("d1", dstate::CHECKING, dstate::REFUSED, "no operation passed the checks", "auto", NOW).unwrap());
    }
    state.id_store.dream_ops_insert("d1", &four_ops()).unwrap();
}

fn dream_state(state: &AppState) -> String {
    state.id_store.dream_get("d1").unwrap().unwrap().state
}

/// A dream applied by a person, with `a.md`, `b.md`, `m.md` and its conflict copy in the memory.
fn applied() -> (tempfile::TempDir, AppState) {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agent(tmp.path());
    for (f, t) in [("a.md", "A"), ("b.md", "B"), ("m.md", "M"), ("m__conflict_1.md", "M!")] {
        memory_write_impl(&state, AGENT, f, t, None).unwrap();
    }
    dream_in(&state, dstate::READY);
    dream_apply_impl(&state, "d1", "person", NOW).unwrap();
    (tmp, state)
}

#[tokio::test]
async fn a_finished_note_is_archived_when_removed_and_undo_takes_it_out_again() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agent(tmp.path());
    let text = "---\nstatus: done\n---\nShipped.\n";
    memory_write_impl(&state, AGENT, "done.md", text, None).unwrap();
    let d = Dream::queued("d1", crate::backend::storage::dreams::memory_kind::PERSONAL, AGENT, trigger::NIGHTLY, NOW);
    state.id_store.dream_insert(&d).unwrap();
    for (from, to) in [(dstate::QUEUED, dstate::RUNNING), (dstate::RUNNING, dstate::READY)] {
        assert!(state.id_store.dream_move("d1", from, to, "", "", NOW).unwrap());
    }
    let remove = DreamOp { base_hash: content_hash(text), base_text: text.into(), ..op_of("o1", op::REMOVE, "done.md") };
    state.id_store.dream_ops_insert("d1", &[remove]).unwrap();
    let memory = crate::server::app_api::SelfOwner::Uid(AGENT).dir_for_write(&state.mstore).unwrap();
    let kept = memory.with_file_name("memory-archive").join("d1-done.md");

    dream_apply_impl(&state, "d1", "person", NOW).unwrap();
    assert_eq!(read(&state, "done.md"), None);
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), text);

    dream_undo_op_impl(&state, "d1", "o1", false, "person", NOW + 1).unwrap();
    assert_eq!(read(&state, "done.md").as_deref(), Some(text));
    assert!(!kept.exists());
}

#[tokio::test]
async fn one_operation_is_undone_alone_and_the_dream_stays_applied() {
    let (_tmp, state) = applied();
    assert_eq!(dream_undo_op_impl(&state, "d1", "o1", false, "person", NOW + 1).unwrap(), Ran::Done { steps: 1 });
    assert_eq!(read(&state, "a.md").as_deref(), Some("A"));
    assert_eq!(read(&state, "c.md").as_deref(), Some("C"), "the other operations are untouched");
    assert_eq!(read(&state, "m.md").as_deref(), Some("MM"));
    assert_eq!(dream_state(&state), dstate::APPLIED);
    assert_eq!(state.id_store.dream_undone("d1").unwrap(), vec!["o1".to_string()]);
    let latest = state.id_store.agent_native_memory_version_latest(AGENT, "a.md").unwrap().unwrap();
    assert_eq!(latest.source, "revert", "an undo is an ordinary new version");
    let again = dream_undo_op_impl(&state, "d1", "o1", false, "person", NOW + 2).unwrap_err();
    assert!(again.contains("undone already"), "{again}");
}

#[tokio::test]
async fn undoing_every_operation_reverts_the_dream() {
    let (_tmp, state) = applied();
    for id in ["o1", "o2", "o3"] {
        dream_undo_op_impl(&state, "d1", id, false, "person", NOW + 1).unwrap();
        assert_eq!(dream_state(&state), dstate::APPLIED);
    }
    dream_undo_op_impl(&state, "d1", "o4", false, "person", NOW + 2).unwrap();
    assert_eq!(dream_state(&state), dstate::REVERTED);
    assert_eq!(read(&state, "b.md").as_deref(), Some("B"));
    assert_eq!(read(&state, "m__conflict_1.md").as_deref(), Some("M!"));
    assert_eq!(read(&state, "c.md"), None);
}

#[tokio::test]
async fn a_file_edited_since_blocks_an_undo_and_a_restore_writes_over_it() {
    let (_tmp, state) = applied();
    memory_write_impl(&state, AGENT, "a.md", "A2, edited meanwhile", None).unwrap();
    assert_eq!(dream_undo_op_impl(&state, "d1", "o1", false, "person", NOW + 1).unwrap(), Ran::Stale(vec!["a.md".into()]));
    assert_eq!(read(&state, "a.md").as_deref(), Some("A2, edited meanwhile"), "nothing changed");
    assert!(state.id_store.dream_undone("d1").unwrap().is_empty());

    assert_eq!(dream_undo_op_impl(&state, "d1", "o1", true, "person", NOW + 2).unwrap(), Ran::Done { steps: 1 });
    assert_eq!(read(&state, "a.md").as_deref(), Some("A"));
    let latest = state.id_store.agent_native_memory_version_latest(AGENT, "a.md").unwrap().unwrap();
    assert_eq!(latest.source, "restore", "the pass's earlier text is the newest version, and the edit is still in the history");
    assert_eq!(state.id_store.dream_undone("d1").unwrap(), vec!["o1".to_string()]);
    assert_eq!(read(&state, "c.md").as_deref(), Some("C"), "no other operation's file is touched");
}

#[tokio::test]
async fn a_whole_dream_revert_leaves_an_operation_undone_alone_as_it_was() {
    let (_tmp, state) = applied();
    dream_undo_op_impl(&state, "d1", "o2", false, "person", NOW + 1).unwrap();
    assert_eq!(read(&state, "c.md"), None);
    // c.md is gone: a revert that tried to delete it again would still be fine, but must not count a step for it.
    assert_eq!(dream_revert_impl(&state, "d1", "person", NOW + 2).unwrap(), Ran::Done { steps: 4 });
    assert_eq!(dream_state(&state), dstate::REVERTED);
    assert_eq!(read(&state, "a.md").as_deref(), Some("A"));
    assert_eq!(read(&state, "b.md").as_deref(), Some("B"));
    let mut undone = state.id_store.dream_undone("d1").unwrap();
    undone.sort();
    assert_eq!(undone, ["o1", "o2", "o3", "o4"]);
}

#[tokio::test]
async fn an_operation_that_was_never_applied_cannot_be_undone() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agent(tmp.path());
    dream_in(&state, dstate::READY);
    let e = dream_undo_op_impl(&state, "d1", "o1", false, "person", NOW).unwrap_err();
    assert!(e.contains("not applied"), "{e}");
}

#[tokio::test]
async fn a_refused_operation_is_applied_anyway_by_a_person_and_the_dream_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agent(tmp.path());
    for (f, t) in [("a.md", "A"), ("b.md", "B"), ("m.md", "M"), ("m__conflict_1.md", "M!")] {
        memory_write_impl(&state, AGENT, f, t, None).unwrap();
    }
    dream_in(&state, dstate::CHECKING);
    let checks: Vec<OpCheck> = ["o1", "o2", "o3", "o4"]
        .iter()
        .map(|id| if *id == "o3" { OpCheck::refused(id, verdict::BY_CHECKER, "the checker rejected it", "[]", "gpt-oss") } else { OpCheck::approved(id, "[]", "gpt-oss") })
        .collect();
    state.id_store.dream_checks_insert("d1", &checks).unwrap();
    dream_apply_checked_impl(&state, "d1", NOW).unwrap();
    assert_eq!(dream_state(&state), dstate::PARTLY);
    assert_eq!(read(&state, "b.md").as_deref(), Some("B"), "the refused removal did not run");

    assert_eq!(dream_apply_op_impl(&state, "d1", "o3", "person", NOW + 1).unwrap(), Ran::Done { steps: 1 });
    assert_eq!(read(&state, "b.md"), None);
    assert_eq!(dream_state(&state), dstate::PARTLY);
    let d = state.id_store.dream_get("d1").unwrap().unwrap();
    assert!(d.caps_hit.contains("b.md applied anyway by person"), "{}", d.caps_hit);
    let again = dream_apply_op_impl(&state, "d1", "o3", "person", NOW + 2).unwrap_err();
    assert!(again.contains("applied already"), "{again}");
    // And it can be undone like any other operation.
    dream_undo_op_impl(&state, "d1", "o3", false, "person", NOW + 3).unwrap();
    assert_eq!(read(&state, "b.md").as_deref(), Some("B"));
}

#[tokio::test]
async fn applying_one_operation_anyway_makes_a_refused_dream_partly_applied() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agent(tmp.path());
    dream_in(&state, dstate::REFUSED);
    let checks: Vec<OpCheck> = ["o1", "o2", "o3", "o4"].iter().map(|id| OpCheck::refused(id, verdict::BY_CHECKER, "rejected", "[]", "gpt-oss")).collect();
    state.id_store.dream_checks_insert("d1", &checks).unwrap();
    assert_eq!(dream_state(&state), dstate::REFUSED);
    assert_eq!(dream_apply_op_impl(&state, "d1", "o2", "person", NOW + 1).unwrap(), Ran::Done { steps: 1 });
    assert_eq!(read(&state, "c.md").as_deref(), Some("C"));
    assert_eq!(dream_state(&state), dstate::PARTLY);
}

#[tokio::test]
async fn applying_one_operation_anyway_on_a_ready_dream_makes_it_partly_applied_so_it_can_be_undone() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agent(tmp.path());
    dream_in(&state, dstate::READY);
    assert_eq!(dream_apply_op_impl(&state, "d1", "o2", "person", NOW + 1).unwrap(), Ran::Done { steps: 1 });
    assert_eq!(dream_state(&state), dstate::PARTLY);
    dream_undo_op_impl(&state, "d1", "o2", false, "person", NOW + 2).unwrap();
    assert_eq!(read(&state, "c.md"), None);
}

#[tokio::test]
async fn a_restore_keeps_an_edit_no_version_holds_yet() {
    let (_tmp, state) = applied();
    // An edit made outside AgentMux, which the drift detector has not recorded.
    let dir = crate::server::app_api::SelfOwner::Uid(AGENT).dir_for_write(&state.mstore).unwrap();
    std::fs::write(dir.join("a.md"), "A2, edited by hand").unwrap();
    assert_eq!(dream_undo_op_impl(&state, "d1", "o1", true, "person", NOW + 1).unwrap(), Ran::Done { steps: 1 });
    assert_eq!(read(&state, "a.md").as_deref(), Some("A"));
    let kept = state
        .id_store
        .agent_native_memory_versions_for_agent(AGENT)
        .unwrap()
        .into_iter()
        .any(|v| v.filename == "a.md" && v.content == "A2, edited by hand");
    assert!(kept, "the hand edit is a version in the history before the restore wrote over it");
}

/// The proposer on the agent's own harness sign-in, as a pass records it, and where its trust stands now.
fn answered_by_harness(state: &AppState) -> impl Fn() -> crate::backend::memory::dream_trust::State + '_ {
    use crate::backend::memory::dream_model::DEFAULT_MODEL;
    use crate::backend::memory::dream_runner::ModelAnswer;
    use crate::server::app_api::dream_run_record::{proposer, record};
    let answer = ModelAnswer { text: String::new(), model: DEFAULT_MODEL.into(), account_id: String::new(), input_tokens: 1, output_tokens: 1, cost_usd: None };
    let runner = proposer(&Default::default(), crate::server::app_api::dream_run::Via::Cli, DEFAULT_MODEL);
    record(&state.id_store, "d1", 1, &runner, 1, 2, &Ok(answer));
    move || crate::server::app_api::dream_trust_wire::trust_of(&state.id_store, &("harness", "claude".to_string(), DEFAULT_MODEL.to_string())).state
}

#[tokio::test]
async fn a_persons_undo_demotes_a_harness_proposer_and_a_restore_does_not() {
    use crate::backend::memory::dream_trust::State;
    let (_tmp, state) = applied();
    let trust = answered_by_harness(&state);
    dream_undo_op_impl(&state, "d1", "o1", true, "person", NOW + 1).unwrap();
    assert_eq!(trust(), State::Trusted, "a restore says nothing of the proposer");
    dream_undo_op_impl(&state, "d1", "o2", false, "person", NOW + 2).unwrap();
    assert_eq!(trust(), State::Demoted);
}

#[tokio::test]
async fn a_persons_undo_or_revert_stopped_by_a_changed_file_still_demotes() {
    use crate::backend::memory::dream_trust::State;
    for whole in [false, true] {
        let (_tmp, state) = applied();
        let trust = answered_by_harness(&state);
        memory_write_impl(&state, AGENT, "a.md", "A2 and more", None).unwrap();
        let ran = if whole { dream_revert_impl(&state, "d1", "person", NOW + 1) } else { dream_undo_op_impl(&state, "d1", "o1", false, "person", NOW + 1) };
        assert_eq!(ran.unwrap(), Ran::Stale(vec!["a.md".into()]));
        assert_eq!(trust(), State::Demoted, "whole revert: {whole}");
        assert_eq!(read(&state, "a.md").as_deref(), Some("A2 and more"), "nothing was changed");
    }
}

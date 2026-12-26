// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::server::app_api::{memory_read_impl, memory_write_impl, SelfOwner};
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
async fn only_a_dream_of_a_personal_memory_or_of_global_memory_is_run_from_here() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agent(tmp.path());
    let d = Dream::queued("g1", memory_kind::GLOBAL, "", trigger::NIGHTLY, NOW);
    state.id_store.dream_insert(&d).unwrap();
    // A Global dream is let through to the same rules as any dream: this one is only queued, so it is not ready.
    assert!(dream_apply_impl(&state, "g1", "person", NOW).unwrap_err().contains("not ready"));
    let other = Dream::queued("x1", "elsewhere", "", trigger::NIGHTLY, NOW);
    state.id_store.dream_insert(&other).unwrap();
    assert!(dream_apply_impl(&state, "x1", "person", NOW).unwrap_err().contains("personal memory or of Global Memory"));
}

#[tokio::test]
async fn an_apply_that_stopped_after_a_merge_wrote_its_file_is_finished_by_applying_again() {
    let (_tmp, state) = seeded();
    // The merge wrote its file and stopped before removing the merged one.
    state.id_store.dream_mark_applying("d1").unwrap();
    wrote_by_dream(&state, "o4", "m.md", "MM");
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

/// What an apply leaves behind when its step on `file` has run: the text, as a version this dream's operation wrote.
fn wrote_by_dream(state: &AppState, op_id: &str, file: &str, text: &str) {
    let d = state.id_store.dream_get("d1").unwrap().unwrap();
    let detail = json!({ "dream_id": "d1", "op_id": op_id }).to_string();
    crate::server::app_api::dream_target::target_of(state, &d, "test").unwrap().write(file, text, "dream", &detail).unwrap();
}

#[tokio::test]
async fn a_file_the_agent_made_with_the_proposed_text_is_not_taken_for_the_dreams_own() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agent(tmp.path());
    ready_dream(&state, vec![add("o1", "c.md", "C")]);
    seed(&state, &[("c.md", "C")]);
    assert_eq!(dream_apply_impl(&state, "d1", "person", NOW).unwrap(), Ran::Stale(vec!["c.md".into()]));
    assert_eq!(dream_state(&state), dstate::READY);
    assert!(state.id_store.dream_ops("d1").unwrap()[0].applied_version_id.is_empty());
}

#[tokio::test]
async fn reverting_a_stopped_apply_keeps_a_file_the_agent_made_with_the_proposed_text() {
    let (_tmp, state) = seeded();
    // The apply began and stopped before the add; the agent then made that file itself.
    state.id_store.dream_mark_applying("d1").unwrap();
    wrote_by_dream(&state, "o1", "a.md", "A2");
    seed(&state, &[("c.md", "C")]);
    assert_eq!(dream_revert_impl(&state, "d1", "person", NOW).unwrap(), Ran::Done { steps: 1 });
    assert_eq!(read(&state, "a.md").as_deref(), Some("A"));
    assert_eq!(read(&state, "c.md").as_deref(), Some("C"), "the agent's own file is not deleted");
}

#[tokio::test]
async fn a_dream_writes_over_or_removes_no_file_it_cannot_keep_whole() {
    let (_tmp, state) = seeded();
    let d = state.id_store.dream_get("d1").unwrap().unwrap();
    let target = crate::server::app_api::dream_target::target_of(&state, &d, "test").unwrap();
    let path = SelfOwner::Uid(AGENT).dir_for_write(&state.mstore).unwrap().join("a.md");
    let too_large = vec![b'a'; crate::server::native_memory_handlers::MAX_MEMORY_FILE_BYTES as usize + 1];
    for (what, bytes) in [("too large", too_large), ("not UTF-8", b"caf\xe9".to_vec())] {
        std::fs::write(&path, &bytes).unwrap();
        assert!(target.write("a.md", "new", "dream", "{}").is_err(), "{what}: write");
        assert!(target.remove("a.md").is_err(), "{what}: remove");
        assert!(std::fs::read(&path).unwrap() == bytes, "{what}: the file is as it was");
    }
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

// ---- passes that check themselves (SPEC_DREAMS_V2 §2) ----

use crate::backend::storage::dreams::OpCheck;

/// Record what the checks said of `four_ops`: the ids in `refused` were refused, the rest approved.
fn checked(state: &AppState, refused: &[&str]) {
    let checks: Vec<OpCheck> = ["o1", "o2", "o3", "o4"]
        .iter()
        .map(|id| if refused.contains(id) { OpCheck::refused(id, "checker", "the checker rejected it", "[]", "gpt-oss") } else { OpCheck::approved(id, "[]", "gpt-oss") })
        .collect();
    state.id_store.dream_checks_insert("d1", &checks).unwrap();
}

/// A `checking` dream: its operations recorded and its checks decided.
fn checking_dream(refused: &[&str]) -> (tempfile::TempDir, AppState) {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agent(tmp.path());
    seed(&state, &[("a.md", "A"), ("b.md", "B"), ("m.md", "M"), ("m__conflict_1.md", "M!")]);
    let d = Dream::queued("d1", memory_kind::PERSONAL, AGENT, trigger::NIGHTLY, NOW);
    state.id_store.dream_insert(&d).unwrap();
    for (from, to) in [(dstate::QUEUED, dstate::RUNNING), (dstate::RUNNING, dstate::CHECKING)] {
        assert!(state.id_store.dream_move("d1", from, to, "", "", NOW).unwrap());
    }
    state.id_store.dream_ops_insert("d1", &four_ops()).unwrap();
    checked(&state, refused);
    (tmp, state)
}

#[tokio::test]
async fn a_pass_that_passed_every_check_is_applied_on_its_own() {
    let (_tmp, state) = checking_dream(&[]);
    assert_eq!(dream_apply_checked_impl(&state, "d1", NOW).unwrap(), Ran::Done { steps: 5 });
    let d = state.id_store.dream_get("d1").unwrap().unwrap();
    assert_eq!((d.state.as_str(), d.decided_by.as_str()), (dstate::APPLIED, AUTO));
    assert_eq!(d.hold_reason, "", "the mark that the apply began is gone once it ended");
    assert_eq!(read(&state, "a.md").as_deref(), Some("A2"));
}

#[tokio::test]
async fn a_refused_operation_is_left_alone_and_the_dream_is_partly_applied() {
    let (_tmp, state) = checking_dream(&["o3"]);
    assert_eq!(dream_apply_checked_impl(&state, "d1", NOW).unwrap(), Ran::Done { steps: 4 });
    assert_eq!(dream_state(&state), dstate::PARTLY);
    assert_eq!(read(&state, "b.md").as_deref(), Some("B"), "the refused removal did not run");
    assert_eq!(read(&state, "a.md").as_deref(), Some("A2"));
    let ops = state.id_store.dream_ops("d1").unwrap();
    assert!(ops[2].applied_version_id.is_empty(), "a refused operation is never noted as applied");
    assert!(!ops[0].applied_version_id.is_empty());
}

#[tokio::test]
async fn a_partly_applied_dream_can_be_reverted() {
    let (_tmp, state) = checking_dream(&["o3"]);
    dream_apply_checked_impl(&state, "d1", NOW).unwrap();
    assert_eq!(dream_revert_impl(&state, "d1", "person", NOW + 1).unwrap(), Ran::Done { steps: 4 });
    assert_eq!(dream_state(&state), dstate::REVERTED);
    assert_eq!(read(&state, "a.md").as_deref(), Some("A"));
    assert_eq!(read(&state, "c.md"), None);
    assert_eq!(read(&state, "b.md").as_deref(), Some("B"));
    assert_eq!(read(&state, "m__conflict_1.md").as_deref(), Some("M!"));
}

#[tokio::test]
async fn a_file_that_changed_since_the_pass_read_it_refuses_an_autonomous_pass() {
    let (_tmp, state) = checking_dream(&[]);
    memory_write_impl(&state, AGENT, "a.md", "A, edited meanwhile", None).unwrap();
    assert_eq!(dream_apply_checked_impl(&state, "d1", NOW).unwrap(), Ran::Stale(vec!["a.md".into()]));
    let d = state.id_store.dream_get("d1").unwrap().unwrap();
    assert_eq!(d.state, dstate::REFUSED);
    assert!(d.error.contains("a.md"), "{}", d.error);
    assert_eq!(read(&state, "c.md"), None, "nothing was written");
}

#[tokio::test]
async fn a_person_applying_a_ready_dream_skips_the_refused_operations_too() {
    let (_tmp, state) = checking_dream(&["o1"]);
    assert!(state.id_store.dream_move("d1", dstate::CHECKING, dstate::READY, "", "", NOW).unwrap());
    assert_eq!(dream_apply_impl(&state, "d1", "person", NOW).unwrap(), Ran::Done { steps: 4 });
    assert_eq!(dream_state(&state), dstate::PARTLY);
    assert_eq!(read(&state, "a.md").as_deref(), Some("A"), "the refused rewrite did not run");
}

#[tokio::test]
async fn a_dream_whose_every_operation_was_refused_has_nothing_to_apply() {
    let (_tmp, state) = checking_dream(&["o1", "o2", "o3", "o4"]);
    assert!(state.id_store.dream_move("d1", dstate::CHECKING, dstate::READY, "", "", NOW).unwrap());
    assert!(dream_apply_impl(&state, "d1", "person", NOW).unwrap_err().contains("no operation"));
    assert_eq!(dream_state(&state), dstate::READY);
}

#[tokio::test]
async fn an_autonomous_apply_needs_a_checking_dream() {
    let (_tmp, state) = seeded();
    assert!(dream_apply_checked_impl(&state, "d1", NOW).unwrap_err().contains("not checking"));
}

#[tokio::test]
async fn an_automatic_apply_that_fails_before_writing_ends_the_dream_failed_not_checking() {
    let (_tmp, state) = checking_dream(&[]);
    // A record apply cannot plan from: an operation it does not know.
    let mut ops = four_ops();
    ops[0].op = "bogus".into();
    let d = Dream::queued("d2", memory_kind::PERSONAL, AGENT, trigger::NIGHTLY, NOW);
    state.id_store.dream_insert(&d).unwrap();
    for (from, to) in [(dstate::QUEUED, dstate::RUNNING), (dstate::RUNNING, dstate::CHECKING)] {
        assert!(state.id_store.dream_move("d2", from, to, "", "", NOW).unwrap());
    }
    for o in &mut ops {
        o.id = format!("x-{}", o.id);
    }
    state.id_store.dream_ops_insert("d2", &ops).unwrap();
    let checks: Vec<OpCheck> = ops.iter().map(|o| OpCheck::approved(&o.id, "[]", "gpt-oss")).collect();
    state.id_store.dream_checks_insert("d2", &checks).unwrap();
    assert!(dream_apply_checked_impl(&state, "d2", NOW).unwrap_err().contains("unknown operation"));
    let after = state.id_store.dream_get("d2").unwrap().unwrap();
    assert_eq!(after.state, dstate::FAILED);
    assert!(after.error.contains("unknown operation"), "{}", after.error);
    assert_eq!(read(&state, "c.md"), None, "nothing was written");
}

#[tokio::test]
async fn an_automatic_apply_with_nothing_it_may_apply_ends_the_dream_failed() {
    let (_tmp, state) = checking_dream(&["o1", "o2", "o3", "o4"]);
    assert!(dream_apply_checked_impl(&state, "d1", NOW).unwrap_err().contains("no operation"));
    assert_eq!(dream_state(&state), dstate::FAILED);
}

#[tokio::test]
async fn a_flagged_operation_left_unchecked_in_review_mode_is_applied_by_the_person() {
    // Review mode records a flagged operation as unchecked, not refused: the person who applies it decides.
    let (_tmp, state) = seeded();
    let unchecked: Vec<OpCheck> = ["o1", "o2", "o3", "o4"].iter().map(|id| OpCheck::unchecked(id, "flagged (risky:url): only a person applies it")).collect();
    state.id_store.dream_checks_insert("d1", &unchecked).unwrap();
    assert_eq!(dream_apply_impl(&state, "d1", "person", NOW).unwrap(), Ran::Done { steps: 5 });
    assert_eq!(dream_state(&state), dstate::APPLIED, "unchecked is not refused");
}

mod offers {
    use super::*;
    use crate::backend::storage::pollination_offers::{intent, kind, state as ostate, NewOffer, Placed};
    use crate::server::app_api::dream_undo::dream_undo_op_impl;

    /// An open offer to `AGENT`, tied to operation `o1` of dream `d1`.
    fn tied_offer(state: &AppState) -> String {
        let n = NewOffer {
            source_agent: "src",
            receiver_agent: AGENT,
            source_note: "cache.md",
            source_version: "v1",
            text: "Clean the cache weekly.\n",
            kind: kind::FACT,
            intent: intent::SHARE,
            reason: "fits",
            source_dream_id: "sp1",
            source_op_id: "",
            now_ms: NOW,
        };
        let id = match state.id_store.offer_place(&n).unwrap() {
            Placed::Placed(o) => o.id,
            Placed::Refused(why) => panic!("refused: {why}"),
        };
        assert!(state.id_store.offer_link(&id, "d1", "o1").unwrap());
        id
    }

    fn offer_state(state: &AppState, id: &str) -> String {
        state.id_store.offer_get(id).unwrap().unwrap().state
    }

    #[tokio::test]
    async fn applying_a_kept_offer_accepts_it_with_a_receipt_and_reverting_the_dream_undoes_it() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state_with_agent(tmp.path());
        seed(&state, &[("a.md", "A")]);
        ready_dream(&state, vec![add("o1", "kept.md", "KEPT")]);
        let id = tied_offer(&state);
        assert_eq!(offer_state(&state, &id), ostate::OFFERED);
        dream_apply_impl(&state, "d1", "person", NOW).unwrap();
        let got = state.id_store.offer_get(&id).unwrap().unwrap();
        assert_eq!(got.state, ostate::ACCEPTED);
        assert_eq!(got.receipt, format!("kept.md:{}", content_hash("KEPT")));
        dream_revert_impl(&state, "d1", "person", NOW).unwrap();
        assert_eq!(offer_state(&state, &id), ostate::UNDONE);
    }

    #[tokio::test]
    async fn a_merge_is_merged_and_one_operation_undone_alone_undoes_its_offer() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state_with_agent(tmp.path());
        seed(&state, &[("a.md", "A")]);
        ready_dream(&state, vec![rewrite("o1", "a.md", "A", "A and more")]);
        let id = tied_offer(&state);
        dream_apply_impl(&state, "d1", "person", NOW).unwrap();
        assert_eq!(offer_state(&state, &id), ostate::MERGED);
        dream_undo_op_impl(&state, "d1", "o1", false, "person", NOW).unwrap();
        assert_eq!(offer_state(&state, &id), ostate::UNDONE);
    }

    const SRC: &str = "agent-src";
    const FACT: &str = "---\nname: cache\ndescription: how the cache is cleaned\nmetadata:\n  type: project\n---\nClean the cache with the sweep script.\n";
    const POINTER: &str = "---\nname: cache\ndescription: how the cache is cleaned\nmetadata:\n  type: project\n---\nhow the cache is cleaned: now held by Test Agent, note kept.md.\n";

    /// A second agent, the source of a handed-over note, with its own memory folder.
    fn add_source(state: &AppState, tmp: &std::path::Path) {
        let mut def = crate::backend::storage::AgentDefinition {
            working_directory: tmp.to_string_lossy().to_string(),
            ..crate::backend::storage::agents::test_agent_def(SRC, "Source Agent", "claude", "host", 0, "")
        };
        state.mstore.agent_def_insert(&mut def).unwrap();
        state
            .mstore
            .agent_content_set(&crate::backend::storage::AgentContent {
                agent_id: SRC.to_string(),
                content_type: "env".to_string(),
                content: format!("CLAUDE_CONFIG_DIR={}\n", tmp.display()),
                updated_at: 0,
            })
            .unwrap();
    }

    fn src_read(state: &AppState) -> Option<String> {
        memory_read_impl(state, SRC, "cache.md").ok().map(|r| r.content)
    }

    /// The receiver kept the handed-over note in `kept.md` (dream `d1`), and the source's pass `d2` replaced its fact with a pointer.
    fn pointed(state: &AppState) -> String {
        memory_write_impl(state, SRC, "cache.md", FACT, None).unwrap();
        seed(state, &[("a.md", "A")]);
        ready_dream(state, vec![add("o1", "kept.md", "KEPT")]);
        let n = NewOffer {
            source_agent: SRC,
            receiver_agent: AGENT,
            source_note: "cache.md",
            source_version: &content_hash(FACT),
            text: FACT,
            kind: kind::FACT,
            intent: intent::HAND_OVER,
            reason: "their area",
            source_dream_id: "sp1",
            source_op_id: "",
            now_ms: NOW,
        };
        let Placed::Placed(offer) = state.id_store.offer_place(&n).unwrap() else { panic!("not placed") };
        assert!(state.id_store.offer_link(&offer.id, "d1", "o1").unwrap());
        dream_apply_impl(state, "d1", "person", NOW).unwrap();
        let d2 = Dream::queued("d2", memory_kind::PERSONAL, SRC, trigger::NIGHTLY, NOW);
        state.id_store.dream_insert(&d2).unwrap();
        for (from, to) in [(dstate::QUEUED, dstate::RUNNING), (dstate::RUNNING, dstate::READY)] {
            assert!(state.id_store.dream_move("d2", from, to, "", "", NOW).unwrap());
        }
        let pointer = DreamOp { dream_id: "d2".into(), ..rewrite("p1", "cache.md", FACT, POINTER) };
        state.id_store.dream_ops_insert("d2", &[pointer]).unwrap();
        assert!(state.id_store.offer_set_pointer(&offer.id, "d2", "p1").unwrap());
        dream_apply_impl(state, "d2", "person", NOW).unwrap();
        assert_eq!(src_read(state).as_deref(), Some(POINTER));
        offer.id
    }

    #[tokio::test]
    async fn undoing_the_receivers_note_first_puts_the_sources_fact_back() {
        let tmp = tempfile::tempdir().unwrap();
        let tmp_src = tempfile::tempdir().unwrap();
        let state = state_with_agent(tmp.path());
        add_source(&state, tmp_src.path());
        let id = pointed(&state);
        assert_eq!(read(&state, "kept.md").as_deref(), Some("KEPT"));
        let ran = dream_undo_op_impl(&state, "d1", "o1", false, "person", NOW + 1).unwrap();
        assert!(matches!(ran, Ran::Done { .. }), "{ran:?}");
        assert_eq!(read(&state, "kept.md"), None, "the receiver's copy is gone");
        assert_eq!(src_read(&state).as_deref(), Some(FACT), "and the source holds its fact again, not a pointer to nothing");
        assert_eq!(offer_state(&state, &id), ostate::UNDONE);
        assert_eq!(state.id_store.dream_get("d2").unwrap().unwrap().state, dstate::REVERTED);
    }

    #[tokio::test]
    async fn reverting_the_receivers_dream_does_the_same() {
        let tmp = tempfile::tempdir().unwrap();
        let tmp_src = tempfile::tempdir().unwrap();
        let state = state_with_agent(tmp.path());
        add_source(&state, tmp_src.path());
        pointed(&state);
        let ran = dream_revert_impl(&state, "d1", "person", NOW + 1).unwrap();
        assert!(matches!(ran, Ran::Done { .. }), "{ran:?}");
        assert_eq!(src_read(&state).as_deref(), Some(FACT));
    }

    #[tokio::test]
    async fn a_pointer_note_edited_since_holds_the_receivers_undo_back_and_changes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let tmp_src = tempfile::tempdir().unwrap();
        let state = state_with_agent(tmp.path());
        add_source(&state, tmp_src.path());
        let id = pointed(&state);
        memory_write_impl(&state, SRC, "cache.md", "edited by hand", None).unwrap();
        let ran = dream_undo_op_impl(&state, "d1", "o1", false, "person", NOW + 1).unwrap();
        assert!(matches!(ran, Ran::Stale(_)), "{ran:?}");
        assert_eq!(read(&state, "kept.md").as_deref(), Some("KEPT"));
        assert_eq!(src_read(&state).as_deref(), Some("edited by hand"));
        assert_eq!(offer_state(&state, &id), ostate::ACCEPTED);
    }

    #[tokio::test]
    async fn a_receiver_note_edited_since_stops_the_undo_before_the_sources_pointer_is_touched() {
        let tmp = tempfile::tempdir().unwrap();
        let tmp_src = tempfile::tempdir().unwrap();
        let state = state_with_agent(tmp.path());
        add_source(&state, tmp_src.path());
        let id = pointed(&state);
        memory_write_impl(&state, AGENT, "kept.md", "edited by hand", None).unwrap();
        let ran = dream_undo_op_impl(&state, "d1", "o1", false, "person", NOW + 1).unwrap();
        assert!(matches!(ran, Ran::Stale(_)), "{ran:?}");
        assert_eq!(src_read(&state).as_deref(), Some(POINTER), "the pointer still stands: the fact it points to is still there");
        assert_eq!(offer_state(&state, &id), ostate::ACCEPTED);
        let ran = dream_revert_impl(&state, "d1", "person", NOW + 2).unwrap();
        assert!(matches!(ran, Ran::Stale(_)), "{ran:?}");
        assert_eq!(src_read(&state).as_deref(), Some(POINTER));
    }

    #[tokio::test]
    async fn undoing_the_pointer_alone_leaves_the_receivers_copy_and_the_offer_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let tmp_src = tempfile::tempdir().unwrap();
        let state = state_with_agent(tmp.path());
        add_source(&state, tmp_src.path());
        let id = pointed(&state);
        dream_undo_op_impl(&state, "d2", "p1", false, "person", NOW + 1).unwrap();
        assert_eq!(src_read(&state).as_deref(), Some(FACT));
        assert_eq!(read(&state, "kept.md").as_deref(), Some("KEPT"), "a share");
        assert_eq!(offer_state(&state, &id), ostate::ACCEPTED);
    }

    #[tokio::test]
    async fn an_operation_a_check_refused_never_accepts_its_offer() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state_with_agent(tmp.path());
        seed(&state, &[("a.md", "A")]);
        ready_dream(&state, vec![add("o1", "kept.md", "KEPT"), add("o2", "other.md", "OTHER")]);
        let id = tied_offer(&state);
        let refused = crate::backend::storage::dreams::OpCheck::refused("o1", "checker", "no", "[]", "m");
        state.id_store.dream_checks_insert("d1", &[refused]).unwrap();
        dream_apply_impl(&state, "d1", "person", NOW).unwrap();
        assert_eq!(offer_state(&state, &id), ostate::OFFERED);
        assert_eq!(read(&state, "kept.md"), None);
    }
}

// ---- an apply that stopped part way is finished or taken back ----

#[tokio::test]
async fn a_stopped_apply_that_cannot_be_finished_is_reverted() {
    let (_tmp, state) = seeded();
    // The first operation finished, and another operation's file was edited before the apply reached it.
    memory_write_impl(&state, AGENT, "a.md", "A2", None).unwrap();
    let v = state.id_store.agent_native_memory_version_latest(AGENT, "a.md").unwrap().unwrap();
    assert!(state.id_store.dream_op_set_applied("o1", &v.id).unwrap());
    memory_write_impl(&state, AGENT, "b.md", "B, edited meanwhile", None).unwrap();
    assert_eq!(dream_apply_impl(&state, "d1", "person", NOW).unwrap(), Ran::Stale(vec!["b.md".into()]));

    assert_eq!(dream_revert_impl(&state, "d1", "person", NOW + 1).unwrap(), Ran::Done { steps: 1 });
    assert_eq!(read(&state, "a.md").as_deref(), Some("A"));
    assert_eq!(read(&state, "b.md").as_deref(), Some("B, edited meanwhile"), "a file the apply never reached is left alone");
    assert_eq!(dream_state(&state), dstate::REVERTED);
}

#[tokio::test]
async fn an_apply_that_stopped_before_noting_anything_is_not_rejected_and_is_reverted() {
    let (_tmp, state) = seeded();
    // The merge wrote its file and stopped before removing the merged one: only the mark says the apply began.
    assert!(state.id_store.dream_mark_applying("d1").unwrap());
    wrote_by_dream(&state, "o4", "m.md", "MM");

    assert!(dream_reject_impl(&state, "d1", "person", NOW).unwrap_err().contains("partly applied"));
    assert_eq!(dream_state(&state), dstate::READY);
    assert_eq!(dream_revert_impl(&state, "d1", "person", NOW + 1).unwrap(), Ran::Done { steps: 1 });
    assert_eq!(read(&state, "m.md").as_deref(), Some("M"));
    assert_eq!(read(&state, "m__conflict_1.md").as_deref(), Some("M!"));
    let d = state.id_store.dream_get("d1").unwrap().unwrap();
    assert_eq!((d.state.as_str(), d.hold_reason.as_str()), (dstate::REVERTED, ""));
}

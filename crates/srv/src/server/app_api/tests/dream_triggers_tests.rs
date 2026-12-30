// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::agent_native_memory_versions::content_hash;
use crate::backend::storage::dreams::{op, DreamOp};
use crate::server::app_api::dream_exec::{dream_apply_impl, dream_revert_impl, Ran};
use crate::server::app_api::dream_target::target_of;
use crate::server::app_api::dream_undo::dream_undo_op_impl;
use crate::server::app_api::{memory_revert_impl, memory_write_impl};

const NOW: i64 = 1_800_000_000_000;

fn add_agent(state: &AppState, id: &str, dir: &std::path::Path) {
    let mut def = crate::backend::storage::AgentDefinition {
        working_directory: dir.to_string_lossy().to_string(),
        ..crate::backend::storage::agents::test_agent_def(id, id, "claude", "host", 0, "")
    };
    state.mstore.agent_def_insert(&mut def).unwrap();
    state
        .mstore
        .agent_content_set(&crate::backend::storage::AgentContent {
            agent_id: id.to_string(),
            content_type: "env".to_string(),
            content: format!("CLAUDE_CONFIG_DIR={}\n", dir.display()),
            updated_at: 0,
        })
        .unwrap();
}

/// An agent with a memory of one note.
fn agent_with_memory(state: &AppState, id: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    add_agent(state, id, tmp.path());
    memory_write_impl(state, id, "tests.md", "Run cargo tests one at a time.", None).unwrap();
    tmp
}

/// A pass of `agent` that read its memory and was applied: it was queued at `created`, read the memory at `ended`.
fn passed(state: &AppState, id: &str, agent: &str, kind: &str, created: i64, ended: i64) {
    passed_between(state, id, agent, kind, created, ended, ended);
}

/// A pass that was queued at `created`, started (and read the memory) at `started` and ended at `ended`.
fn passed_between(state: &AppState, id: &str, agent: &str, kind: &str, created: i64, started: i64, ended: i64) {
    state.id_store.dream_insert(&Dream::queued(id, memory_kind::PERSONAL, agent, kind, created)).unwrap();
    assert!(state.id_store.dream_move(id, dstate::QUEUED, dstate::RUNNING, "", "", started).unwrap());
    assert!(state.id_store.dream_move(id, dstate::RUNNING, dstate::CHECKING, "", "", ended).unwrap());
    assert!(state.id_store.dream_move(id, dstate::CHECKING, dstate::APPLIED, "", "", ended).unwrap());
}

/// Record that the pass `id` read the note files `names`.
fn read_notes(state: &AppState, id: &str, names: &[&str]) {
    let rows: Vec<_> = names.iter().map(|n| serde_json::json!({ "kind": "memory", "name": n, "bytes": 1 })).collect();
    let result = crate::backend::storage::dreams::DreamResult {
        model: "m".into(),
        account_id: String::new(),
        read_set: serde_json::Value::Array(rows).to_string(),
        caps_hit: "[]".into(),
        input_tokens: 0,
        output_tokens: 0,
        cost: None,
    };
    assert!(state.id_store.dream_set_result(id, &result).unwrap());
}

/// The night of the day `NOW` falls on, in the zone the tests run in.
fn night() -> LocalTime {
    LocalTime { hour: 3, ..local_time(NOW) }
}

fn open_dreams(state: &AppState, agent: &str) -> usize {
    state.id_store.dream_list(Some(memory_kind::PERSONAL), Some(agent), None, 50).unwrap().len()
}

#[test]
fn a_local_time_is_one_day_number_and_an_hour() {
    let t = local_time(NOW);
    assert!(t.hour < 24);
    assert_eq!(local_time(NOW + 24 * 3_600_000).day, t.day + 1, "a day later is the next day number, whatever the zone");
}

#[tokio::test]
async fn a_memory_changed_since_the_last_pass_is_found_by_its_versions_and_not_by_a_passs_own_writes() {
    let state = crate::server::tests::test_state();
    let (_a, _b, _c) = (agent_with_memory(&state, "a-never"), agent_with_memory(&state, "a-old"), agent_with_memory(&state, "a-read"));
    assert!(memory_changed(&state, "a-never").unwrap(), "a memory no pass has read has changed");

    passed(&state, "p-old", "a-old", trigger::PERSON, 1, 2);
    assert!(memory_changed(&state, "a-old").unwrap(), "a note written after the last pass ended is a change");

    passed(&state, "p-read", "a-read", trigger::PERSON, 1, i64::MAX / 2);
    assert!(!memory_changed(&state, "a-read").unwrap(), "nothing was written after the last pass ended");

    // A pass's own write is no change.
    let tmp = tempfile::tempdir().unwrap();
    add_agent(&state, "a-own", tmp.path());
    let owner = SelfOwner::Uid("a-own").owner_id(&state.mstore).unwrap();
    state.id_store.agent_native_memory_version_insert(&owner, "x.md", "text", "dream", "{}", "").unwrap();
    assert!(!memory_changed(&state, "a-own").unwrap(), "only a pass has written to it");

    let tmp = tempfile::tempdir().unwrap();
    add_agent(&state, "a-empty", tmp.path());
    assert!(!memory_changed(&state, "a-empty").unwrap(), "no memory at all, nothing to read");
}

/// Give the pass `id` a change to decide: a waiting pass with none is settled, not waited for.
fn give_a_change(state: &AppState, id: &str, op_id: &str) {
    let rewrite = DreamOp {
        id: op_id.into(),
        dream_id: id.into(),
        seq: 0,
        op: op::REWRITE.into(),
        filename: "a.md".into(),
        merged_from: "[]".into(),
        base_hash: content_hash("A"),
        base_text: "A".into(),
        new_text: "A2".into(),
        reason: String::new(),
        evidence: "[]".into(),
        flags: "[]".into(),
        applied_version_id: String::new(),
        merged_bases: "[]".into(),
    };
    state.id_store.dream_ops_insert(id, &[rewrite]).unwrap();
}

/// A pass of `agent` that rewrote `a.md` from `A` to `A2` and was applied, at times long before any version's.
fn rewrote(state: &AppState, id: &str, agent: &str) -> String {
    let op_id = format!("{id}-o1");
    state.id_store.dream_insert(&Dream::queued(id, memory_kind::PERSONAL, agent, trigger::PERSON, 1)).unwrap();
    assert!(state.id_store.dream_move(id, dstate::QUEUED, dstate::RUNNING, "", "", 1).unwrap());
    assert!(state.id_store.dream_move(id, dstate::RUNNING, dstate::READY, "", "", 1).unwrap());
    give_a_change(state, id, &op_id);
    assert_eq!(dream_apply_impl(state, id, trigger::PERSON, 2).unwrap(), Ran::Done { steps: 1 });
    op_id
}

#[tokio::test]
async fn undoing_a_pass_is_no_change_but_a_person_putting_an_earlier_version_back_is() {
    let state = crate::server::tests::test_state();
    let tmp = tempfile::tempdir().unwrap();
    add_agent(&state, "a-undo", tmp.path());
    // Every version so far is a pass's own, so only what an undo writes can make the memory look changed.
    let as_a_pass = |text: &str| {
        let d = Dream::queued("d-any", memory_kind::PERSONAL, "a-undo", trigger::PERSON, 1);
        target_of(&state, &d, "test").unwrap().write("a.md", text, "dream", "{}").unwrap();
    };
    as_a_pass("A");
    let unchanged = |what: &str| assert!(!memory_changed(&state, "a-undo").unwrap(), "{what}");

    let one = rewrote(&state, "d-one", "a-undo");
    unchanged("the pass was applied");
    assert_eq!(dream_undo_op_impl(&state, "d-one", &one, false, trigger::PERSON, 3).unwrap(), Ran::Done { steps: 1 });
    unchanged("one operation was undone");

    rewrote(&state, "d-all", "a-undo");
    assert_eq!(dream_revert_impl(&state, "d-all", trigger::PERSON, 3).unwrap(), Ran::Done { steps: 1 });
    unchanged("the whole pass was reverted");

    let over = rewrote(&state, "d-over", "a-undo");
    as_a_pass("A3");
    assert_eq!(dream_undo_op_impl(&state, "d-over", &over, true, trigger::PERSON, 3).unwrap(), Ran::Done { steps: 1 });
    unchanged("the text before the pass was put back over a later one");

    let owner = SelfOwner::Uid("a-undo").owner_id(&state.mstore).unwrap();
    let latest = state.id_store.agent_native_memory_version_latest(&owner, "a.md").unwrap().unwrap();
    assert_eq!(latest.source, "restore");
    memory_revert_impl(&state, SelfOwner::Uid("a-undo"), "a.md", &latest.id).unwrap();
    assert!(memory_changed(&state, "a-undo").unwrap(), "a person put a version back by hand");
}

#[tokio::test]
async fn a_held_or_failed_pass_read_nothing_so_the_memory_is_still_changed() {
    let state = crate::server::tests::test_state();
    let _t = agent_with_memory(&state, "a-held");
    let held = Dream::queued("p-held", memory_kind::PERSONAL, "a-held", trigger::NIGHTLY, 1);
    state.id_store.dream_insert(&held).unwrap();
    assert!(state.id_store.dream_move("p-held", dstate::QUEUED, dstate::HELD, "x", "", i64::MAX / 2).unwrap());
    assert!(memory_changed(&state, "a-held").unwrap());
}

/// A pass that started and ended at `at` and was refused for `why`.
fn refused(state: &AppState, id: &str, kind: &str, agent: &str, why: &str, at: i64) {
    state.id_store.dream_insert(&Dream::queued(id, kind, agent, trigger::NIGHTLY, at)).unwrap();
    for (from, to, detail) in [(dstate::QUEUED, dstate::RUNNING, ""), (dstate::RUNNING, dstate::CHECKING, ""), (dstate::CHECKING, dstate::REFUSED, why)] {
        assert!(state.id_store.dream_move(id, from, to, detail, "auto", at).unwrap());
    }
}

#[tokio::test]
async fn a_pass_whose_checker_could_not_be_read_is_tried_again_and_one_the_checker_refused_is_not() {
    let state = crate::server::tests::test_state();
    let (_a, _b) = (agent_with_memory(&state, "a-timeout"), agent_with_memory(&state, "a-no"));
    let at = i64::MAX / 2;
    refused(&state, "p-timeout", memory_kind::PERSONAL, "a-timeout", "check failed: timeout", at);
    refused(&state, "p-no", memory_kind::PERSONAL, "a-no", "no operation passed the checks", at);
    assert!(memory_changed(&state, "a-timeout").unwrap(), "nobody judged what the pass proposed");
    assert!(!memory_changed(&state, "a-no").unwrap(), "the checker read it and said no");
    // The pass before it still counts: over the same notes there is nothing new.
    passed(&state, "p-before", "a-timeout", trigger::PERSON, 1, at - 10);
    assert!(!memory_changed(&state, "a-timeout").unwrap());
}

#[tokio::test]
async fn global_memory_is_tidied_again_after_a_pass_whose_checker_could_not_be_read() {
    let state = crate::server::tests::test_state();
    put_global(&state, "g1", "Rules", 10);
    refused(&state, "g-no", memory_kind::GLOBAL, GLOBAL_ID, "no operation passed the checks", 20);
    assert!(!global_changed(&state, &global_passes(&state)).unwrap());
    let state = crate::server::tests::test_state();
    put_global(&state, "g1", "Rules", 10);
    refused(&state, "g-timeout", memory_kind::GLOBAL, GLOBAL_ID, "check failed: timeout", 20);
    assert!(global_changed(&state, &global_passes(&state)).unwrap());
}

#[tokio::test]
async fn the_last_pass_that_read_the_memory_is_found_behind_newer_held_dreams() {
    let state = crate::server::tests::test_state();
    let _t = agent_with_memory(&state, "a-many");
    let read_at = i64::MAX / 2;
    passed(&state, "p-read", "a-many", trigger::PERSON, 1, read_at);
    for i in 0..60 {
        let id = format!("p-held-{i}");
        state.id_store.dream_insert(&Dream::queued(&id, memory_kind::PERSONAL, "a-many", trigger::NIGHTLY, read_at + 10 + i)).unwrap();
        assert!(state.id_store.dream_move(&id, dstate::QUEUED, dstate::HELD, "x", "", read_at + 10 + i).unwrap());
    }
    assert!(!memory_changed(&state, "a-many").unwrap(), "sixty newer held dreams do not hide the pass that read the memory");
}

#[tokio::test]
async fn a_note_written_while_the_pass_ran_is_a_change_the_pass_did_not_read() {
    let state = crate::server::tests::test_state();
    let _t = agent_with_memory(&state, "a-during");
    // The pass started long before the note was written and ended long after it: it read the memory as it began.
    passed_between(&state, "p-long", "a-during", trigger::PERSON, 1, 2, i64::MAX / 2);
    assert!(memory_changed(&state, "a-during").unwrap());
}

#[tokio::test]
async fn a_note_file_taken_away_since_the_last_pass_is_a_change_unless_a_pass_took_it() {
    let state = crate::server::tests::test_state();
    let (_a, _b) = (agent_with_memory(&state, "a-gone"), agent_with_memory(&state, "a-ours"));
    for (agent, pass) in [("a-gone", "p-gone"), ("a-ours", "p-ours")] {
        passed(&state, pass, agent, trigger::PERSON, 1, i64::MAX / 2);
        read_notes(&state, pass, &["tests.md"]);
    }
    assert!(!memory_changed(&state, "a-gone").unwrap(), "the note is still there");

    for agent in ["a-gone", "a-ours"] {
        let dir = SelfOwner::Uid(agent).dir_for_write(&state.mstore).unwrap();
        assert!(dir.join("tests.md").is_file(), "the memory write put the note on disk");
        std::fs::remove_file(dir.join("tests.md")).unwrap();
    }
    assert!(memory_changed(&state, "a-gone").unwrap(), "a note taken away out of band leaves no version but is a change");

    // The pass removed it itself, and the removal was applied: its own output is no change.
    let op = crate::backend::storage::dreams::DreamOp {
        id: "p-ours-op0".into(),
        dream_id: "p-ours".into(),
        seq: 0,
        op: crate::backend::storage::dreams::op::REMOVE.into(),
        filename: "tests.md".into(),
        merged_from: String::new(),
        base_hash: String::new(),
        base_text: String::new(),
        new_text: String::new(),
        reason: String::new(),
        evidence: "[]".into(),
        flags: "[]".into(),
        applied_version_id: "removed".into(),
        merged_bases: "[]".into(),
    };
    state.id_store.dream_ops_insert("p-ours", &[op]).unwrap();
    assert!(!memory_changed(&state, "a-ours").unwrap(), "a note a pass removed is not taken away by someone else");
}

#[tokio::test]
async fn a_note_a_pass_merged_into_that_is_taken_away_since_is_a_change() {
    let state = crate::server::tests::test_state();
    let _t = agent_with_memory(&state, "a-merged");
    passed(&state, "p-merge", "a-merged", trigger::PERSON, 1, i64::MAX / 2);
    read_notes(&state, "p-merge", &["tests.md", "tests__conflict_1.md"]);
    let op = crate::backend::storage::dreams::DreamOp {
        id: "p-merge-op0".into(),
        dream_id: "p-merge".into(),
        seq: 0,
        op: crate::backend::storage::dreams::op::MERGE.into(),
        filename: "tests.md".into(),
        merged_from: r#"["tests__conflict_1.md"]"#.into(),
        base_hash: String::new(),
        base_text: String::new(),
        new_text: String::new(),
        reason: String::new(),
        evidence: "[]".into(),
        flags: "[]".into(),
        applied_version_id: "v1".into(),
        merged_bases: r#"[{"file":"tests__conflict_1.md","hash":"h","text":"t"}]"#.into(),
    };
    state.id_store.dream_ops_insert("p-merge", &[op]).unwrap();
    assert!(!memory_changed(&state, "a-merged").unwrap(), "the file the merge took away is its own output");

    let dir = SelfOwner::Uid("a-merged").dir_for_write(&state.mstore).unwrap();
    std::fs::remove_file(dir.join("tests.md")).unwrap();
    assert!(memory_changed(&state, "a-merged").unwrap(), "the merge wrote this note, it did not remove it");
}

#[tokio::test]
async fn the_nightly_sweep_is_queued_once_a_local_day_in_the_night_for_a_changed_memory() {
    let state = crate::server::tests::test_state();
    let _t = agent_with_memory(&state, "a-night");

    let day = LocalTime { hour: 12, ..night() };
    assert_eq!(queue_nightly_at(&state, NOW, day), 0, "not in the night: nothing is queued");
    assert_eq!(open_dreams(&state, "a-night"), 0);

    assert_eq!(queue_nightly_at(&state, NOW, night()), 1);
    let queued = state.id_store.dream_list(Some(memory_kind::PERSONAL), Some("a-night"), None, 50).unwrap();
    assert_eq!((queued.len(), queued[0].trigger_kind.as_str(), queued[0].state.as_str()), (1, trigger::NIGHTLY, dstate::QUEUED));
    assert_eq!(queue_nightly_at(&state, NOW, night()), 0, "an agent with a dream open gets no second one");

    // The sweep ended without reading (held): it still counts as today's sweep, so a second is not queued today.
    assert!(state.id_store.dream_move(&queued[0].id, dstate::QUEUED, dstate::HELD, "x", "", NOW).unwrap());
    assert_eq!(queue_nightly_at(&state, NOW, night()), 0, "one sweep a local day");
    let next = LocalTime { day: night().day + 1, ..night() };
    assert_eq!(queue_nightly_at(&state, NOW + 24 * 3_600_000, next), 1, "the next local day it is due again");
}

#[tokio::test]
async fn the_nightly_sweep_skips_an_unchanged_memory_and_one_waiting_for_a_person() {
    let state = crate::server::tests::test_state();
    let (_a, _b) = (agent_with_memory(&state, "a-quiet"), agent_with_memory(&state, "a-waiting"));
    passed(&state, "p-quiet", "a-quiet", trigger::PERSON, 1, i64::MAX / 2);

    state.id_store.dream_insert(&Dream::queued("p-wait", memory_kind::PERSONAL, "a-waiting", trigger::PERSON, 1)).unwrap();
    assert!(state.id_store.dream_move("p-wait", dstate::QUEUED, dstate::RUNNING, "", "", 1).unwrap());
    assert!(state.id_store.dream_move("p-wait", dstate::RUNNING, dstate::READY, "", "", 2).unwrap());
    give_a_change(&state, "p-wait", "p-wait-o1");

    assert_eq!(queue_nightly_at(&state, NOW, night()), 0);
    assert_eq!(open_dreams(&state, "a-quiet"), 1, "only the pass that was already there");
    assert_eq!(open_dreams(&state, "a-waiting"), 1, "only the pass waiting for its person");
}

#[tokio::test]
async fn a_compaction_queues_nothing_while_dreams_are_off() {
    let state = crate::server::tests::test_state();
    let _t = agent_with_memory(&state, "a-compact");
    on_compaction(&state, "a-compact", NOW);
    assert_eq!(open_dreams(&state, "a-compact"), 0, "Dreams are off until the person turns them on");
}

#[tokio::test]
async fn a_compaction_queues_no_pass_while_one_waits_for_the_person() {
    let state = crate::server::tests::test_state();
    state.config_watcher.update_settings(serde_json::from_value(serde_json::json!({ "dreams:enabled": true })).unwrap());
    let _t = agent_with_memory(&state, "a-compact");
    // The pass ended long before the note was written, so the memory has changed since.
    state.id_store.dream_insert(&Dream::queued("d-ready", memory_kind::PERSONAL, "a-compact", trigger::NIGHTLY, 1)).unwrap();
    assert!(state.id_store.dream_move("d-ready", dstate::QUEUED, dstate::RUNNING, "", "", 1).unwrap());
    assert!(state.id_store.dream_move("d-ready", dstate::RUNNING, dstate::READY, "", "", 2).unwrap());
    give_a_change(&state, "d-ready", "d-ready-o1");
    assert!(memory_changed(&state, "a-compact").unwrap());
    on_compaction(&state, "a-compact", NOW);
    assert_eq!(open_dreams(&state, "a-compact"), 1, "the waiting pass is the person's to decide first");

    assert!(state.id_store.dream_move("d-ready", dstate::READY, dstate::REJECTED, "", trigger::PERSON, 3).unwrap());
    on_compaction(&state, "a-compact", NOW);
    assert_eq!(open_dreams(&state, "a-compact"), 2, "once it is decided a compaction queues the next");
}


fn put_global(state: &AppState, id: &str, name: &str, updated_at: i64) {
    let bundle: crate::backend::storage::bundles::Bundle =
        serde_json::from_value(serde_json::json!({ "id": id, "name": name, "instructions": "Ask first.", "is_global": true, "updated_at": updated_at })).unwrap();
    state.id_store.bundle_upsert_with_version(&bundle, "test", "", "test", "").unwrap();
    assert_eq!(state.id_store.bundle_get(id).unwrap().unwrap().updated_at, updated_at, "the store keeps the time the test gave");
}

fn global_passes(state: &AppState) -> Vec<Dream> {
    state.id_store.dream_list(Some(memory_kind::GLOBAL), None, None, 50).unwrap().into_iter().filter(|d| d.agent_id == GLOBAL_ID).collect()
}

#[tokio::test]
async fn the_nightly_sweep_queues_one_tidy_pass_of_global_memory_at_night_when_there_is_an_entry_and_not_again_that_day() {
    let state = crate::server::tests::test_state();
    assert_eq!(queue_nightly_at(&state, NOW, night()), 0, "no entry a pass may read, no pass");
    put_global(&state, "names-1", "Names", NOW - 1000);
    assert_eq!(queue_nightly_at(&state, NOW, LocalTime { hour: 12, ..night() }), 0, "not by day");
    assert_eq!(queue_nightly_at(&state, NOW, night()), 1);
    let passes = global_passes(&state);
    assert_eq!((passes.len(), passes[0].trigger_kind.as_str(), passes[0].state.as_str()), (1, "nightly", "queued"));
    assert_eq!(queue_nightly_at(&state, NOW + 60_000, night()), 0, "once a local day");
}

#[tokio::test]
async fn a_nightly_tidy_pass_waits_for_an_entry_to_change_and_for_a_person_to_decide_the_last_one() {
    let state = crate::server::tests::test_state();
    let day = 86_400_000;
    put_global(&state, "names-1", "Names", NOW - 90_000_000);
    state.id_store.dream_insert(&Dream::queued("g-old", memory_kind::GLOBAL, GLOBAL_ID, trigger::NIGHTLY, NOW - day)).unwrap();
    assert!(state.id_store.dream_move("g-old", dstate::QUEUED, dstate::RUNNING, "", "", NOW - day).unwrap());
    assert!(state.id_store.dream_move("g-old", dstate::RUNNING, dstate::READY, "", "", NOW - day + 60_000).unwrap());
    give_a_change(&state, "g-old", "g-old-o1");
    assert!(!queue_nightly_global(&state, NOW, night()), "a pass that waits for a person stands in the way of another");
    assert!(state.id_store.dream_move("g-old", dstate::READY, dstate::REJECTED, "", "person", NOW - day + 120_000).unwrap());
    assert!(!queue_nightly_global(&state, NOW, night()), "no entry was written since the last pass was decided");
    put_global(&state, "names-1", "Names", NOW - 1000);
    assert!(queue_nightly_global(&state, NOW, night()), "an entry was written since");
    assert_eq!(global_passes(&state).len(), 2);
}

#[tokio::test]
async fn a_passs_own_write_to_an_entry_is_no_change_but_a_later_write_by_anyone_else_is() {
    use crate::server::app_api::dream_target::{GlobalTarget, Target};
    let state = crate::server::tests::test_state();
    put_global(&state, "names-1", "Names", 500);
    // A Global pass that was read and decided at small times: the write it made below is stamped by the real clock, so it is
    // newer than the decision, as an applied pass's is (the apply stamps its decision with a time taken before it wrote).
    state.id_store.dream_insert(&Dream::queued("g-old", memory_kind::GLOBAL, GLOBAL_ID, trigger::NIGHTLY, 1000)).unwrap();
    assert!(state.id_store.dream_move("g-old", dstate::QUEUED, dstate::RUNNING, "", "", 1000).unwrap());
    assert!(state.id_store.dream_move("g-old", dstate::RUNNING, dstate::CHECKING, "", "", 1500).unwrap());
    assert!(state.id_store.dream_move("g-old", dstate::CHECKING, dstate::APPLIED, "", "", 2000).unwrap());
    GlobalTarget::new(&state).write("names-1.md", &global_dream::render("Names", "Ask first. Be brief."), "dream", "{}").unwrap();
    assert!(state.id_store.bundle_get("names-1").unwrap().unwrap().updated_at > 2000, "the write is newer than the decision");
    assert!(!queue_nightly_global(&state, NOW, night()), "a pass is never queued over its own output");
    put_global(&state, "names-1", "Names", NOW);
    assert!(queue_nightly_global(&state, NOW, night()), "a write by someone else is a change");
}

#[tokio::test]
async fn an_empty_pass_left_waiting_is_settled_and_holds_up_nothing() {
    let state = crate::server::tests::test_state();
    let _dir = agent_with_memory(&state, "a-empty");
    state.id_store.dream_insert(&Dream::queued("p-empty", memory_kind::PERSONAL, "a-empty", trigger::NIGHTLY, 1)).unwrap();
    for (from, to) in [(dstate::QUEUED, dstate::RUNNING), (dstate::RUNNING, dstate::CHECKING), (dstate::CHECKING, dstate::READY)] {
        assert!(state.id_store.dream_move("p-empty", from, to, "", "", 2).unwrap());
    }
    queue_nightly_at(&state, 3, LocalTime { day: 10, hour: 2 });
    let d = state.id_store.dream_get("p-empty").unwrap().unwrap();
    assert_eq!((d.state.as_str(), d.decided_by.as_str()), (dstate::APPLIED, "auto"));
}

#[tokio::test]
async fn a_checker_that_fails_every_time_is_not_asked_every_night_for_ever() {
    let state = crate::server::tests::test_state();
    let _dir = agent_with_memory(&state, "a-broken");
    let at = i64::MAX / 2;
    for (n, id) in [(0, "p-1"), (1, "p-2")] {
        refused(&state, id, memory_kind::PERSONAL, "a-broken", "check failed: timeout", at + n);
    }
    assert!(memory_changed(&state, "a-broken").unwrap(), "two failures are tried again");
    refused(&state, "p-3", memory_kind::PERSONAL, "a-broken", "check failed: timeout", at + 2);
    assert!(!memory_changed(&state, "a-broken").unwrap(), "after three, a note has to change first");
}

#[tokio::test]
async fn a_changed_note_gets_the_failed_check_tries_again() {
    let state = crate::server::tests::test_state();
    let _dir = agent_with_memory(&state, "a-broken");
    // Three failures before the note's last change (it was written just now), one after it.
    for (id, at) in [("p-1", 1), ("p-2", 2), ("p-3", 3), ("p-4", i64::MAX / 2)] {
        refused(&state, id, memory_kind::PERSONAL, "a-broken", "check failed: timeout", at);
    }
    assert!(memory_changed(&state, "a-broken").unwrap(), "the new text has had one try");
}

/// Write `count` different texts over an agent's one note: a version each.
fn rewrite_note(state: &AppState, agent: &str, count: usize) {
    for i in 0..count {
        memory_write_impl(state, agent, "tests.md", &format!("Run cargo tests one at a time. ({i})"), None).unwrap();
    }
}

fn queued_triggers(state: &AppState, agent: &str) -> Vec<String> {
    let dreams = state.id_store.dream_list(Some(memory_kind::PERSONAL), Some(agent), None, 50).unwrap();
    dreams.into_iter().filter(|d| d.state == dstate::QUEUED).map(|d| d.trigger_kind).collect()
}

#[tokio::test]
async fn an_agent_no_pass_has_read_gets_none_for_being_idle_or_built_up() {
    let state = crate::server::tests::test_state();
    let _t = agent_with_memory(&state, "a-new");
    rewrite_note(&state, "a-new", 6);
    assert_eq!(queue_by_activity_at(&state, NOW, |_| Some(0)), 0, "its first pass is the night's or a compaction's");
}

#[tokio::test]
async fn five_versions_since_the_last_pass_queue_one_and_not_again_over_the_same_memory() {
    let state = crate::server::tests::test_state();
    let _t = agent_with_memory(&state, "a-busy");
    passed(&state, "p-busy", "a-busy", trigger::NIGHTLY, 1, 2);
    rewrite_note(&state, "a-busy", 3);
    assert_eq!(queue_by_activity_at(&state, NOW, |_| None), 0, "four versions are not enough");

    rewrite_note(&state, "a-busy", 4);
    // The clock the versions are stamped with, so that the pass is queued after every one of them.
    let now = agentmux_common::time::now_ms();
    assert_eq!(queue_by_activity_at(&state, now, |_| None), 1);
    assert_eq!(queued_triggers(&state, "a-busy"), [trigger::BUILT_UP]);

    let dreams = state.id_store.dream_list(Some(memory_kind::PERSONAL), Some("a-busy"), None, 50).unwrap();
    let queued = dreams.iter().find(|d| d.state == dstate::QUEUED).expect("the pass just queued");
    assert!(state.id_store.dream_move(&queued.id, dstate::QUEUED, dstate::HELD, "held by the test", "", now).unwrap());
    assert_eq!(queue_by_activity_at(&state, now + 1, |_| Some(0)), 0, "nothing was written since that pass was queued");
}

#[tokio::test]
async fn a_changed_memory_queues_a_pass_once_its_agent_has_been_idle_for_half_an_hour() {
    let state = crate::server::tests::test_state();
    let _t = agent_with_memory(&state, "a-rest");
    passed(&state, "p-rest", "a-rest", trigger::NIGHTLY, 1, 2);
    let idle = crate::backend::memory::dream_schedule::IDLE_AFTER_MS;
    // Queued a minute before the note was written, so the note still counts as new and only the queued pass stops a second.
    let at = agentmux_common::time::now_ms() - 60_000;
    assert_eq!(queue_by_activity_at(&state, at, |_| Some(at - idle + 1)), 0);
    assert_eq!(queue_by_activity_at(&state, at, |_| Some(at - idle)), 1);
    assert_eq!(queued_triggers(&state, "a-rest"), [trigger::IDLE]);
    assert_eq!(queue_by_activity_at(&state, at + 1, |_| Some(0)), 0, "one is queued already");
}

#[tokio::test]
async fn a_note_taken_away_queues_one_idle_pass_and_not_another_when_that_one_is_held() {
    let state = crate::server::tests::test_state();
    let _t = agent_with_memory(&state, "a-less");
    passed(&state, "p-less", "a-less", trigger::NIGHTLY, 1, i64::MAX / 2);
    read_notes(&state, "p-less", &["tests.md"]);
    let dir = SelfOwner::Uid("a-less").dir_for_write(&state.mstore).unwrap();
    std::fs::remove_file(dir.join("tests.md")).unwrap();

    // The clock the versions are stamped with, so that the pass is queued after the note was written.
    let now = agentmux_common::time::now_ms();
    assert_eq!(queue_by_activity_at(&state, now, |_| Some(0)), 1);
    assert_eq!(queued_triggers(&state, "a-less"), [trigger::IDLE]);
    let dreams = state.id_store.dream_list(Some(memory_kind::PERSONAL), Some("a-less"), None, 50).unwrap();
    let queued = dreams.iter().find(|d| d.state == dstate::QUEUED).expect("the pass just queued");
    assert!(state.id_store.dream_move(&queued.id, dstate::QUEUED, dstate::HELD, "held by the test", "", now).unwrap());
    assert_eq!(queue_by_activity_at(&state, now + 1, |_| Some(0)), 0);
}

#[tokio::test]
async fn an_agents_last_turn_is_read_from_the_conversation_of_its_pane() {
    let state = crate::server::tests::test_state();
    let _t = agent_with_memory(&state, "a-pane");
    assert_eq!(last_turn_ms(&state, "a-pane"), None, "no pane here");

    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert("agentId".to_string(), serde_json::json!("a-pane"));
    meta.insert(crate::persist_subscriber::parked::PARKED_META_KEY.to_string(), serde_json::json!(true));
    let mut block = crate::backend::obj::Block { oid: "b-a-pane".to_string(), meta, ..Default::default() };
    state.mstore.insert(&mut block).unwrap();
    assert_eq!(last_turn_ms(&state, "a-pane"), None, "a pane whose agent has written nothing");

    let before = agentmux_common::time::now_ms();
    let file = crate::backend::agent_session::OUTPUT_FILE;
    state.filestore.make_file(&block.oid, file, Default::default(), Default::default()).unwrap();
    state.filestore.write_file(&block.oid, file, b"{}\n").unwrap();
    let at = last_turn_ms(&state, "a-pane").expect("its turn");
    assert!(at >= before - 1_000 && at <= agentmux_common::time::now_ms() + 1_000, "{at}");
}

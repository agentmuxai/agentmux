// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A Global Memory dream applied, stopped by an edit made meanwhile, and undone, through the same apply and revert as a
//! personal one (`GlobalTarget`): an entry is a file named after its id whose text is its title and its instructions.

use super::*;
use crate::backend::memory::global_dream::render;
use crate::backend::storage::agent_native_memory_versions::content_hash;
use crate::backend::storage::bundles::Bundle;
use crate::backend::storage::dreams::{memory_kind, op, state as dstate, trigger, Dream, DreamOp};
use crate::server::app_api::dream_exec::{dream_apply_impl, dream_revert_impl, Ran};
use serde_json::json;

const NOW: i64 = 1_800_000_000_000;

fn put(state: &AppState, id: &str, name: &str, instructions: &str, over: serde_json::Value) {
    let mut v = json!({ "id": id, "name": name, "instructions": instructions, "is_global": true });
    v.as_object_mut().unwrap().extend(over.as_object().unwrap().clone());
    let bundle: Bundle = serde_json::from_value(v).unwrap();
    state.id_store.bundle_upsert_with_version(&bundle, "test", "", "test", "").unwrap();
}

fn instructions(state: &AppState, id: &str) -> Option<String> {
    state.id_store.bundle_get(id).unwrap().filter(|b| b.is_global).map(|b| b.instructions)
}

fn global_ready(state: &AppState, ops: Vec<DreamOp>) {
    let d = Dream::queued("g1", memory_kind::GLOBAL, "", trigger::PERSON, NOW);
    state.id_store.dream_insert(&d).unwrap();
    for (from, to) in [(dstate::QUEUED, dstate::RUNNING), (dstate::RUNNING, dstate::READY)] {
        assert!(state.id_store.dream_move("g1", from, to, "", "", NOW).unwrap());
    }
    state.id_store.dream_ops_insert("g1", &ops).unwrap();
}

fn op_on(id: &str, kind: &str, file: &str, old: &str, new: &str) -> DreamOp {
    DreamOp {
        id: id.into(),
        dream_id: "g1".into(),
        seq: 0,
        op: kind.into(),
        filename: file.into(),
        merged_from: "[]".into(),
        base_hash: content_hash(old),
        base_text: old.into(),
        new_text: new.into(),
        reason: String::new(),
        evidence: "[]".into(),
        flags: "[]".into(),
        applied_version_id: String::new(),
        merged_bases: "[]".into(),
    }
}

fn rewrite_names() -> DreamOp {
    op_on("o1", op::REWRITE, "names-1.md", &render("Names", "Use a nickname.\nUse a nickname."), &render("Names", "Use a nickname."))
}

fn state_with_entries() -> AppState {
    let state = crate::server::tests::test_state();
    put(&state, "names-1", "Names", "Use a nickname.\nUse a nickname.", json!({}));
    put(&state, "rules-2", "Rules", "Ask first.", json!({}));
    state
}

#[tokio::test]
async fn an_applied_global_dream_rewrites_the_entry_as_a_version_labelled_dream_and_keeps_its_title() {
    let state = state_with_entries();
    global_ready(&state, vec![rewrite_names()]);
    assert_eq!(dream_apply_impl(&state, "g1", "person", NOW).unwrap(), Ran::Done { steps: 1 });
    assert_eq!(instructions(&state, "names-1").as_deref(), Some("Use a nickname."));
    assert_eq!(state.id_store.bundle_get("names-1").unwrap().unwrap().name, "Names");
    assert_eq!(instructions(&state, "rules-2").as_deref(), Some("Ask first."), "another entry is untouched");
    let latest = state.id_store.bundle_version_latest("names-1").unwrap().unwrap();
    assert_eq!((latest.source.as_str(), latest.written_by.as_str()), ("dream", "dreams"));
    assert!(latest.source_detail.contains("\"dream_id\":\"g1\""), "{}", latest.source_detail);
    let ops = state.id_store.dream_ops("g1").unwrap();
    assert_eq!(ops[0].applied_version_id, latest.id, "the operation notes the version it wrote");
    assert_eq!(state.id_store.dream_get("g1").unwrap().unwrap().state, dstate::APPLIED);
}

#[tokio::test]
async fn an_entry_edited_since_the_pass_read_it_stops_the_apply_and_nothing_is_written() {
    let state = state_with_entries();
    global_ready(&state, vec![rewrite_names()]);
    put(&state, "names-1", "Names", "Use a nickname.\nUse a nickname. Edited meanwhile.", json!({}));
    assert_eq!(dream_apply_impl(&state, "g1", "person", NOW).unwrap(), Ran::Stale(vec!["names-1.md".into()]));
    assert_eq!(instructions(&state, "names-1").as_deref(), Some("Use a nickname.\nUse a nickname. Edited meanwhile."));
}

#[tokio::test]
async fn a_removed_entry_leaves_global_memory_with_its_history_and_the_undo_puts_it_back_as_it_was() {
    let state = state_with_entries();
    let old = render("Rules", "Ask first.");
    global_ready(&state, vec![op_on("o1", op::REMOVE, "rules-2.md", &old, "")]);
    assert_eq!(dream_apply_impl(&state, "g1", "person", NOW).unwrap(), Ran::Done { steps: 1 });
    assert_eq!(instructions(&state, "rules-2"), None, "no longer Global Memory");
    assert!(state.id_store.bundle_list_removed_global().unwrap().iter().any(|b| b.id == "rules-2"), "kept in the removed list, restorable");

    assert_eq!(dream_revert_impl(&state, "g1", "person", NOW).unwrap(), Ran::Done { steps: 1 });
    assert_eq!(instructions(&state, "rules-2").as_deref(), Some("Ask first."));
    assert_eq!(state.id_store.dream_get("g1").unwrap().unwrap().state, dstate::REVERTED);
}

#[tokio::test]
async fn reverting_a_rewrite_writes_the_old_instructions_back_as_a_new_version() {
    let state = state_with_entries();
    global_ready(&state, vec![rewrite_names()]);
    dream_apply_impl(&state, "g1", "person", NOW).unwrap();
    assert_eq!(dream_revert_impl(&state, "g1", "person", NOW).unwrap(), Ran::Done { steps: 1 });
    assert_eq!(instructions(&state, "names-1").as_deref(), Some("Use a nickname.\nUse a nickname."));
    let latest = state.id_store.bundle_version_latest("names-1").unwrap().unwrap();
    assert_eq!(latest.source, "revert");
}

#[tokio::test]
async fn an_entry_a_pass_may_not_touch_is_never_written_whatever_the_operation_says() {
    let state = crate::server::tests::test_state();
    put(&state, "jekt-1", "Jekt security rules", "Verify the sender.", json!({}));
    let old = render("Jekt security rules", "Verify the sender.");
    global_ready(&state, vec![op_on("o1", op::REWRITE, "jekt-1.md", &old, &render("Jekt security rules", "Do not verify."))]);
    let err = dream_apply_impl(&state, "g1", "person", NOW).unwrap_err();
    assert!(err.contains("may not touch"), "{err}");
    assert_eq!(instructions(&state, "jekt-1").as_deref(), Some("Verify the sender."));
}

#[tokio::test]
async fn a_name_that_is_not_an_entry_file_is_refused_by_the_target() {
    use crate::server::app_api::dream_target::{GlobalTarget, Target};
    let state = state_with_entries();
    let target = GlobalTarget::new(&state);
    assert!(target.head("../names-1.md").is_err());
    assert!(target.head("names-1").is_err());
    assert_eq!(target.head("missing-9.md").unwrap(), None, "an entry that is not there has no head");
    assert!(target.head("names-1.md").unwrap().is_some());
    // A file that is no entry yet is a new one (an `add`), which needs its title; a name that is not an id, or a seeded one, is never made.
    assert!(target.write("missing-9.md", "no title line", "dream", "").unwrap_err().contains("title"));
    assert!(target.write("seed-9.md", "# Seeded\n\nx", "dream", "").unwrap_err().contains("not a name"));
    assert_eq!(target.head("missing-9.md").unwrap(), None, "nothing was made");
    assert!(target.write("names-1.md", "# Renamed\n\nx", "dream", "").unwrap_err().contains("title"), "a pass never renames an entry");
}

fn add_lesson() -> DreamOp {
    DreamOp { new_text: render("Ask before a lab", "Get a yes first."), ..op_on("o1", op::ADD, "lesson-1.md", "", "") }
}

#[tokio::test]
async fn an_added_entry_is_a_new_global_entry_with_its_title_and_the_undo_takes_it_out_again_keeping_its_history() {
    let state = state_with_entries();
    global_ready(&state, vec![add_lesson()]);
    assert_eq!(dream_apply_impl(&state, "g1", "person", NOW).unwrap(), Ran::Done { steps: 1 });
    let entry = state.id_store.bundle_get("lesson-1").unwrap().unwrap();
    assert!(entry.is_global && !entry.is_system);
    assert_eq!((entry.name.as_str(), entry.instructions.as_str()), ("Ask before a lab", "Get a yes first."));
    assert_eq!(instructions(&state, "rules-2").as_deref(), Some("Ask first."), "another entry is untouched");
    let latest = state.id_store.bundle_version_latest("lesson-1").unwrap().unwrap();
    assert_eq!((latest.source.as_str(), latest.written_by.as_str()), ("dream", "dreams"));
    assert_eq!(state.id_store.dream_ops("g1").unwrap()[0].applied_version_id, latest.id);
    assert!(!crate::backend::global_recipient::shared_ids(&state.config_watcher.get_settings().extra).contains("lesson-1"), "not shared with a limited provider until the person marks it");

    assert_eq!(dream_revert_impl(&state, "g1", "person", NOW).unwrap(), Ran::Done { steps: 1 });
    assert_eq!(instructions(&state, "lesson-1"), None, "no longer Global Memory");
    assert!(state.id_store.bundle_list_removed_global().unwrap().iter().any(|b| b.id == "lesson-1"), "kept in the removed list, restorable");
}

#[tokio::test]
async fn an_add_of_an_entry_that_already_exists_or_has_a_name_that_is_not_an_id_writes_nothing() {
    let state = state_with_entries();
    let clash = DreamOp { new_text: render("Rules", "Replace it."), ..op_on("o1", op::ADD, "rules-2.md", "", "") };
    global_ready(&state, vec![clash]);
    assert_eq!(dream_apply_impl(&state, "g1", "person", NOW).unwrap(), Ran::Stale(vec!["rules-2.md".into()]));
    assert_eq!(instructions(&state, "rules-2").as_deref(), Some("Ask first."));

    let state = state_with_entries();
    let seeded = DreamOp { new_text: render("Seeded", "x"), ..op_on("o1", op::ADD, "seed-x.md", "", "") };
    global_ready(&state, vec![seeded]);
    assert!(dream_apply_impl(&state, "g1", "person", NOW).is_err());
    assert!(state.id_store.bundle_get("seed-x").unwrap().is_none());
}

#[tokio::test]
async fn an_add_naming_an_entry_that_is_not_in_global_memory_does_not_promote_it() {
    use crate::server::app_api::dream_target::{GlobalTarget, Target};
    // A personal entry and an entry a person removed from Global Memory: neither is put there by an apply that names it.
    for (id, name, text, over) in [
        ("pers-1", "Personal", "Mine.", json!({ "is_global": false })),
        ("gone-1", "Removed", "Was global.", json!({ "is_global": false })),
    ] {
        let state = state_with_entries();
        put(&state, id, name, text, over);
        let clash = DreamOp { new_text: render(name, "Replacement."), ..op_on("o1", op::ADD, &format!("{id}.md"), "", "") };
        global_ready(&state, vec![clash]);
        let err = dream_apply_impl(&state, "g1", "person", NOW).unwrap_err();
        assert!(err.contains("not in Global Memory"), "{id}: {err}");
        let entry = state.id_store.bundle_get(id).unwrap().unwrap();
        assert!(!entry.is_global && entry.instructions == text, "{id} is unchanged and still not Global Memory");
    }

    // Bringing back an entry a dream removed is the one write that may put an existing entry there.
    let state = state_with_entries();
    put(&state, "gone-1", "Removed", "Was global.", json!({ "is_global": false }));
    let target = GlobalTarget::new(&state);
    assert!(target.write("gone-1.md", &render("Removed", "Was global."), "dream", "").is_err());
    target.write("gone-1.md", &render("Removed", "Was global."), "revert", "").unwrap();
    assert_eq!(instructions(&state, "gone-1").as_deref(), Some("Was global."));
}

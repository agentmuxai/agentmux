// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::bundle_scope::{SCOPE_FLEET, SCOPE_MACHINE};

const REMOTE: Actor<'static> = Actor { label: "loap@chamber", uid: "uid-loap" };

fn store() -> Store {
    let store = Store::open_in_memory().unwrap();
    store.bundle_scope_ensure().unwrap();
    store
}

fn entry(id: &str, text: &str, updated_at: i64) -> FleetEntry {
    FleetEntry {
        id: id.to_string(),
        name: format!("Rules {id}"),
        description: String::new(),
        instructions: text.to_string(),
        instructions_by_provider: "{}".to_string(),
        context_files: "[]".to_string(),
        updated_at,
        edited_by: String::new(),
    }
}

fn bundle(id: &str, text: &str, global: bool) -> Bundle {
    serde_json::from_value(serde_json::json!({
        "id": id, "name": format!("Rules {id}"), "instructions": text, "is_global": global,
        "mcp_servers": "[]", "skills": "[]", "updated_at": 100,
    }))
    .unwrap()
}

fn put(store: &Store, e: &FleetEntry) -> Outcome {
    apply_put(store, e, REMOTE).unwrap()
}

#[test]
fn a_new_entry_is_created_with_its_origin_time_and_attributed_to_the_remote_agent() {
    let store = store();
    store.bundle_upsert(&bundle("local-1", "mine", true)).unwrap();
    assert_eq!(put(&store, &entry("f1", "shared rule", 5_000)), Outcome::Applied(Applied::Created));

    let b = store.bundle_get("f1").unwrap().unwrap();
    assert!(b.is_global && !b.is_system);
    assert_eq!((b.instructions.as_str(), b.updated_at), ("shared rule", 5_000));

    let v = store.bundle_version_latest("f1").unwrap().unwrap();
    assert_eq!((v.source.as_str(), v.written_by.as_str(), v.written_by_uid.as_str()), (FLEET_SOURCE, "loap@chamber", "uid-loap"));

    let order: Vec<String> = store.bundle_list_global().unwrap().into_iter().map(|b| b.id).collect();
    assert_eq!(order.last().map(String::as_str), Some("f1"), "a new entry goes last: {order:?}");
    assert_eq!(store.bundle_scope_get("f1").unwrap(), SCOPE_FLEET, "an entry that arrived follows the fleet");
}

#[test]
fn the_newer_write_wins_and_an_older_or_identical_one_changes_nothing() {
    let store = store();
    put(&store, &entry("f1", "v1", 1_000));
    assert_eq!(put(&store, &entry("f1", "v2", 2_000)), Outcome::Applied(Applied::Updated));
    assert_eq!(store.bundle_get("f1").unwrap().unwrap().instructions, "v2");

    let versions = store.bundle_version_list("f1").unwrap().len();
    assert_eq!(put(&store, &entry("f1", "v1", 1_500)), Outcome::Skipped(Skipped::Older));
    assert_eq!(put(&store, &entry("f1", "v2", 9_000)), Outcome::Skipped(Skipped::Same));
    let b = store.bundle_get("f1").unwrap().unwrap();
    assert_eq!((b.instructions.as_str(), b.updated_at), ("v2", 2_000));
    assert_eq!(store.bundle_version_list("f1").unwrap().len(), versions, "nothing was recorded");
}

/// Another machine still lists the entry; what it would send is nothing, and what it is sent is the removal.
fn stays_deleted(store: &Store, theirs: &[FleetMeta]) {
    let ours = list_meta(store).unwrap();
    assert!(ours.iter().any(|m| m.id == "g1" && m.removed), "{ours:?}");
    assert_eq!(to_push(theirs, &ours), vec![], "the other machine sends nothing back");
    assert!(matches!(to_push(&ours, theirs).as_slice(), [Push::Remove { id, .. }] if id == "g1"));
}

#[test]
fn a_deleted_entry_is_removed_from_the_other_machines_and_not_sent_back() {
    let store = store();
    // Written on a machine whose clock is an hour ahead.
    let ahead = agentmux_common::time::now_ms() + 3_600_000;
    put(&store, &entry("g1", "a rule", ahead));
    let theirs = list_meta(&store).unwrap();

    assert!(store.bundle_delete("g1").unwrap());
    stays_deleted(&store, &theirs);
    assert!(!store.bundle_delete("g1").unwrap(), "deleted once");
    assert!(store.bundle_list().unwrap().iter().all(|b| b.id != "g1"), "off the instruction sets");
    assert_eq!(store.bundle_list_removed_global().unwrap().len(), 1, "and can be restored");
}

/// Everything `from` would send `to`, applied there, through the JSON it travels as. Returns how many were sent.
fn sync_over_the_wire(from: &Store, to: &Store) -> usize {
    let wire = |m: Vec<FleetMeta>| -> Vec<FleetMeta> { serde_json::from_value(serde_json::to_value(m).unwrap()).unwrap() };
    let pushes = to_push(&list_meta(from).unwrap(), &wire(list_meta(to).unwrap()));
    for push in &pushes {
        match push {
            Push::Put { id } => apply_put(to, &entry_for_push(from, id).unwrap().unwrap(), REMOTE).unwrap(),
            Push::Remove { id, removed_at } => {
                let sent = serde_json::to_value(removal_for_push(from, id, *removed_at).unwrap()).unwrap();
                apply_remove(to, &serde_json::from_value(sent).unwrap(), REMOTE).unwrap()
            }
        };
    }
    pushes.len()
}

#[test]
fn an_entry_deleted_on_one_machine_is_deleted_on_the_others_also_where_it_was_only_removed() {
    for removed_first in [false, true] {
        let (a, b) = (store(), store());
        put(&a, &entry("g1", "a rule", 100));
        sync_over_the_wire(&a, &b);
        if removed_first {
            let left = Bundle { is_global: false, updated_at: 200, ..a.bundle_get("g1").unwrap().unwrap() };
            a.bundle_upsert_with_version(&left, "armory-ui", "", "human", "{}").unwrap();
            assert_eq!(sync_over_the_wire(&a, &b), 1);
            assert!(b.bundle_get_undeleted("g1").unwrap().is_some_and(|x| !x.is_global), "an ordinary instruction set there");
        }
        assert!(a.bundle_delete_by("g1", "armory-ui").unwrap());
        assert_eq!(sync_over_the_wire(&a, &b), 1);

        assert!(b.bundle_is_deleted("g1").unwrap());
        assert!(b.bundle_get_undeleted("g1").unwrap().is_none());
        assert!(b.bundle_list().unwrap().iter().all(|x| x.id != "g1"));
        let v = b.bundle_version_latest("g1").unwrap().unwrap();
        let held = crate::backend::storage::bundle_versions::content_hash("Rules g1", "a rule");
        assert_eq!((v.content_hash, v.written_by.as_str()), (held, "loap@chamber"), "its own name and text, to restore");
        assert!(v.source_detail.contains(r#""edited_by":"armory-ui""#), "who deleted it: {}", v.source_detail);
        assert_eq!((sync_over_the_wire(&a, &b), sync_over_the_wire(&b, &a)), (0, 0), "and it is sent once");

        // Restored on the second machine, it is back on both.
        let back = Bundle { is_global: true, name: "Rules g1".into(), updated_at: agentmux_common::time::now_ms() + 10, ..b.bundle_get("g1").unwrap().unwrap() };
        b.bundle_upsert_with_version(&back, "armory-ui", "", "revert", "{}").unwrap();
        assert_eq!(sync_over_the_wire(&b, &a), 1);
        assert!(a.bundle_get_undeleted("g1").unwrap().is_some_and(|x| x.is_global));
    }
}

/// Taken out of Global Memory on one machine after it was deleted on another that was off: what is left here was kept on purpose.
#[test]
fn a_delete_older_than_a_removal_leaves_what_the_removal_kept() {
    let (a, b) = (store(), store());
    put(&a, &entry("g1", "a rule", 100));
    sync_over_the_wire(&a, &b);
    assert!(a.bundle_delete_by("g1", "armory-ui").unwrap());
    let deleted_at = a.bundle_get("g1").unwrap().unwrap().updated_at;
    let kept = Bundle { is_global: false, updated_at: deleted_at + 1_000, ..b.bundle_get("g1").unwrap().unwrap() };
    b.bundle_upsert_with_version(&kept, "armory-ui", "", "human", "{}").unwrap();

    assert_eq!((sync_over_the_wire(&a, &b), sync_over_the_wire(&b, &a)), (0, 0), "nothing to tell either");
    let removal = removal_for_push(&a, "g1", deleted_at).unwrap();
    assert!(removal.deleted);
    assert_eq!(apply_remove(&b, &removal, REMOTE).unwrap(), Outcome::Skipped(Skipped::Older), "nor from a machine that sends it all the same");
    assert!(b.bundle_get_undeleted("g1").unwrap().is_some_and(|x| !x.is_global && x.name == "Rules g1"));
    assert!(a.bundle_is_deleted("g1").unwrap());
}

/// A build from before the mark lists no `deleted` and ignores the one it is sent.
#[test]
fn a_delete_reaches_an_older_build_as_a_removal_and_is_not_sent_again_and_again() {
    let a = store();
    put(&a, &entry("g1", "a rule", 100));
    a.bundle_delete("g1").unwrap();
    let mine = list_meta(&a).unwrap();
    let older = |updated_at: i64| serde_json::from_value::<FleetMeta>(serde_json::json!({ "id": "g1", "updated_at": updated_at, "hash": "removed", "removed": true })).unwrap();
    assert_eq!(to_push(&mine, &[older(mine[0].updated_at)]), vec![]);

    let b = store();
    put(&b, &entry("g1", "a rule", 100));
    let old_wire = serde_json::json!({ "id": "g1", "removed_at": 200 });
    assert_eq!(apply_remove(&b, &serde_json::from_value(old_wire).unwrap(), REMOTE).unwrap(), Outcome::Applied(Applied::Removed));
    assert!(!b.bundle_is_deleted("g1").unwrap(), "an older build's removal is only that");
}

#[test]
fn text_that_looks_like_the_mark_deletes_nothing() {
    let store = store();
    put(&store, &entry("g1", "a rule", 100));
    let removal = FleetRemoval { id: "g1".into(), removed_at: 200, edited_by: r#"x","deleted":true,"y":""#.into(), deleted: false };
    apply_remove(&store, &removal, REMOTE).unwrap();
    assert!(!store.bundle_is_deleted("g1").unwrap());
}

#[test]
fn deleting_what_is_left_of_a_removed_entry_keeps_the_removal() {
    let store = store();
    put(&store, &entry("g1", "a rule", 100));
    let theirs = list_meta(&store).unwrap();
    let mut left = store.bundle_get("g1").unwrap().unwrap();
    left.is_global = false;
    store.bundle_upsert_with_version(&left, "armory-ui", "", "human", "{}").unwrap();
    assert!(store.bundle_list().unwrap().iter().any(|b| b.id == "g1"), "an ordinary instruction set now");

    assert!(store.bundle_delete("g1").unwrap());
    stays_deleted(&store, &theirs);
    assert!(store.bundle_list().unwrap().iter().all(|b| b.id != "g1"));
}

/// An ordinary set's edit is not kept in the history, so the removal stays the entry's newest version.
#[test]
fn an_edit_of_what_is_left_of_a_removed_entry_does_not_bring_the_entry_back() {
    let store = store();
    put(&store, &entry("g1", "a rule", 100));
    let theirs = list_meta(&store).unwrap();
    let mut left = store.bundle_get("g1").unwrap().unwrap();
    left.is_global = false;
    store.bundle_upsert_with_version(&left, "armory-ui", "", "human", "{}").unwrap();

    let edited = Bundle { name: "My set".to_string(), instructions: "edited".to_string(), updated_at: left.updated_at + 1, ..left };
    store.bundle_upsert_with_version(&edited, "armory-ui", "", "human", "{}").unwrap();
    stays_deleted(&store, &theirs);
    store.bundle_upsert(&Bundle { instructions: "edited by an agent".to_string(), ..edited }).unwrap();
    stays_deleted(&store, &theirs);
    // What the other machine would send anyway changes nothing here.
    assert_eq!(put(&store, &entry("g1", "a rule", 100)), Outcome::Skipped(Skipped::Older));
    let kept = store.bundle_get("g1").unwrap().unwrap();
    assert_eq!((kept.is_global, kept.instructions.as_str()), (false, "edited by an agent"));

    assert!(store.bundle_delete("g1").unwrap());
    stays_deleted(&store, &theirs);
}

#[test]
fn a_deleted_entrys_name_is_free_and_a_newer_write_elsewhere_still_brings_it_back() {
    let store = store();
    put(&store, &named("g1", "House rules", "a rule", 100));
    assert!(store.bundle_delete("g1").unwrap());
    let fresh = Bundle { name: "House rules".to_string(), ..bundle("g2", "new rule", true) };
    store.bundle_upsert(&fresh).unwrap();

    let later = agentmux_common::time::now_ms() + 60_000;
    assert_eq!(put(&store, &named("g1", "Old house rules", "edited there", later)), Outcome::Applied(Applied::Restored));
    assert!(store.bundle_list().unwrap().iter().any(|b| b.id == "g1" && b.is_global && b.name == "Old house rules"));
}

fn named(id: &str, name: &str, text: &str, updated_at: i64) -> FleetEntry {
    FleetEntry { name: name.to_string(), ..entry(id, text, updated_at) }
}

#[test]
fn an_entry_whose_name_a_live_entry_here_holds_under_another_id_is_reported_and_the_others_still_apply() {
    let store = store();
    // Copied by hand here under a new id: the name is taken, and a person here must say which stays.
    store.bundle_upsert(&Bundle { name: "Shared rule".into(), ..bundle("hand-copied", "mine", true) }).unwrap();
    assert_eq!(put(&store, &named("f1", "Shared rule", "theirs", 9_000)), Outcome::Skipped(Skipped::NameTaken));
    assert!(store.bundle_get("f1").unwrap().is_none(), "nothing was written");
    let kept = store.bundle_get("hand-copied").unwrap().unwrap();
    assert_eq!((kept.name.as_str(), kept.instructions.as_str(), kept.is_global), ("Shared rule", "mine", true));
    assert_eq!(put(&store, &entry("f2", "another entry", 9_000)), Outcome::Applied(Applied::Created));
    // An agent's own bundle with that name is as much in the way, and is not touched either.
    store.bundle_upsert(&Bundle { name: "An agent's preset".into(), ..bundle("preset-1", "x", false) }).unwrap();
    assert_eq!(put(&store, &named("f3", "An agent's preset", "y", 9_000)), Outcome::Skipped(Skipped::NameTaken));
    assert_eq!(store.bundle_get("preset-1").unwrap().unwrap().name, "An agent's preset");
}

#[test]
fn an_entry_removed_here_does_not_keep_its_name_from_the_entry_that_took_its_place() {
    let store = store();
    put(&store, &named("old-id", "Shared rule", "first", 1_000));
    let removal = FleetRemoval { id: "old-id".into(), removed_at: 2_000, edited_by: String::new(), deleted: false };
    assert_eq!(apply_remove(&store, &removal, REMOTE).unwrap(), Outcome::Applied(Applied::Removed));

    // Removed and written again elsewhere under a new id: the same name, another id.
    assert_eq!(put(&store, &named("new-id", "Shared rule", "second", 3_000)), Outcome::Applied(Applied::Created));
    let live = store.bundle_get("new-id").unwrap().unwrap();
    assert_eq!((live.name.as_str(), live.is_global), ("Shared rule", true));
    let old = store.bundle_get("old-id").unwrap().unwrap();
    assert_eq!(old.name, "Shared rule (removed old-id)");
    assert!(!old.is_global);
    assert!(store.bundle_is_removed_global("old-id").unwrap(), "it stays removed, with its history");
    // Sending the same entry again changes nothing and raises nothing.
    assert_eq!(put(&store, &named("new-id", "Shared rule", "second", 3_000)), Outcome::Skipped(Skipped::Same));
}

#[test]
fn two_machines_that_wrote_in_the_same_millisecond_agree_on_the_same_winner() {
    let (a, b) = (store(), store());
    let (ea, eb) = (entry("f1", "from a", 7_000), entry("f1", "from b", 7_000));
    put(&a, &ea);
    put(&b, &eb);
    put(&a, &eb);
    put(&b, &ea);
    let (ba, bb) = (a.bundle_get("f1").unwrap().unwrap(), b.bundle_get("f1").unwrap().unwrap());
    assert_eq!(ba.instructions, bb.instructions);
}

#[test]
fn an_entry_kept_on_this_machine_is_not_touched_by_a_write_or_a_removal() {
    let store = store();
    put(&store, &entry("f1", "mine", 1_000));
    store.bundle_scope_set("f1", SCOPE_MACHINE).unwrap();
    assert_eq!(put(&store, &entry("f1", "theirs", 9_000)), Outcome::Skipped(Skipped::MachineScope));
    let removal = FleetRemoval { id: "f1".into(), removed_at: 9_000, edited_by: String::new(), deleted: false };
    assert_eq!(apply_remove(&store, &removal, REMOTE).unwrap(), Outcome::Skipped(Skipped::MachineScope));
    let b = store.bundle_get("f1").unwrap().unwrap();
    assert!(b.is_global);
    assert_eq!(b.instructions, "mine");
    assert_eq!(put(&store, &entry("never-seen", "x", 1)), Outcome::Applied(Applied::Created));
}

/// A machine whose entry "hand-copied" existed when the scope table was made, so it is `machine` by default.
fn store_with_default_machine_entry() -> Store {
    let store = Store::open_in_memory().unwrap();
    store.bundle_upsert(&bundle("hand-copied", "local wording", true)).unwrap();
    store.bundle_scope_ensure().unwrap();
    assert_eq!(store.bundle_scope_get("hand-copied").unwrap(), SCOPE_MACHINE);
    store
}

#[test]
fn a_newer_write_replaces_an_entry_that_was_machine_only_by_default_and_it_then_follows_the_fleet() {
    let store = store_with_default_machine_entry();
    assert_eq!(put(&store, &entry("hand-copied", "pushed wording", 9_000)), Outcome::Applied(Applied::Adopted));

    let b = store.bundle_get("hand-copied").unwrap().unwrap();
    assert_eq!((b.instructions.as_str(), b.updated_at), ("pushed wording", 9_000));
    assert_eq!(store.bundle_scope_get("hand-copied").unwrap(), SCOPE_FLEET);
    assert!(!store.bundle_scope_is_default_machine("hand-copied").unwrap());
    assert_eq!(Outcome::Applied(Applied::Adopted).to_json(), serde_json::json!({ "outcome": "adopted" }));

    // The old text is still there, and the version says why the entry changed by itself.
    let versions = store.bundle_version_list("hand-copied").unwrap();
    let old = crate::backend::storage::bundle_versions::content_hash("Rules hand-copied", "local wording");
    assert!(versions.iter().any(|v| v.content_hash == old), "the old text stays in the history, though it had no version of its own");
    let latest = store.bundle_version_latest("hand-copied").unwrap().unwrap();
    assert_eq!((latest.source.as_str(), latest.written_by.as_str()), (FLEET_SOURCE, "loap@chamber"));
    let detail: serde_json::Value = serde_json::from_str(&latest.source_detail).unwrap();
    assert_eq!(detail["lifted_machine_default"], true);

    assert_eq!(put(&store, &entry("hand-copied", "newer still", 10_000)), Outcome::Applied(Applied::Updated), "after that it is an ordinary fleet entry");
}

/// Deleted by a person while a write from another machine, older than that, is being applied.
#[test]
fn a_delete_that_lands_while_an_older_write_is_applied_stands() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let store = std::sync::Arc::new(store_with_default_machine_entry());
    let (weak, once) = (std::sync::Arc::downgrade(&store), AtomicBool::new(false));
    // The write first puts the text it replaces in the history: the delete lands right after that.
    store.set_global_memory_observer(std::sync::Arc::new(move |_| {
        if !once.swap(true, Ordering::SeqCst) {
            assert!(weak.upgrade().unwrap().bundle_delete("hand-copied").unwrap());
        }
    }));
    assert_eq!(put(&store, &entry("hand-copied", "pushed wording", 9_000)), Outcome::Skipped(Skipped::Older));
    assert!(store.bundle_is_deleted("hand-copied").unwrap(), "still deleted");
    assert!(store.bundle_list_global().unwrap().is_empty());
}

#[test]
fn a_fleet_write_lands_only_on_the_entry_it_was_weighed_against() {
    let store = store();
    put(&store, &entry("g1", "a rule", 100));
    let seen = store.bundle_get("g1").unwrap().unwrap();
    put(&store, &entry("g1", "edited since", 200));
    let conflict = |r: Result<(), StoreError>| assert!(matches!(r, Err(StoreError::Conflict(_))), "{r:?}");
    conflict(store.bundle_upsert_from_fleet(&seen, Some(&seen), "x", "", FLEET_SOURCE, "{}").map(drop));
    conflict(store.bundle_upsert_from_fleet(&seen, None, "x", "", FLEET_SOURCE, "{}").map(drop));
    conflict(store.bundle_delete_from_fleet(&seen, "x", "", serde_json::json!({}), 300).map(drop));
    let b = store.bundle_get("g1").unwrap().unwrap();
    assert_eq!((b.instructions.as_str(), b.updated_at, b.is_global), ("edited since", 200, true));
    assert!(store.bundle_delete_from_fleet(&b, "x", "", serde_json::json!({}), 300).unwrap());
}

#[test]
fn a_default_machine_entry_with_the_same_text_follows_the_fleet_without_a_new_version() {
    let store = store_with_default_machine_entry();
    let versions = store.bundle_version_list("hand-copied").unwrap().len();
    assert_eq!(put(&store, &entry("hand-copied", "local wording", 9_000)), Outcome::Applied(Applied::Adopted));
    assert_eq!(store.bundle_scope_get("hand-copied").unwrap(), SCOPE_FLEET);
    assert_eq!(store.bundle_version_list("hand-copied").unwrap().len(), versions, "the text did not change");
}

#[test]
fn a_default_machine_entry_that_is_newer_here_keeps_its_text_and_its_scope() {
    let store = store_with_default_machine_entry();
    assert_eq!(put(&store, &entry("hand-copied", "pushed wording", 50)), Outcome::Skipped(Skipped::Older));
    assert_eq!(store.bundle_get("hand-copied").unwrap().unwrap().instructions, "local wording");
    assert_eq!(store.bundle_scope_get("hand-copied").unwrap(), SCOPE_MACHINE);
}

#[test]
fn an_entry_whose_owner_chose_machine_is_kept_even_when_it_was_machine_by_default_before() {
    let store = store_with_default_machine_entry();
    store.bundle_scope_set("hand-copied", SCOPE_MACHINE).unwrap();
    assert_eq!(put(&store, &entry("hand-copied", "pushed wording", 9_000)), Outcome::Skipped(Skipped::MachineScope));
    assert_eq!(store.bundle_get("hand-copied").unwrap().unwrap().instructions, "local wording");
}

#[test]
fn a_removal_does_not_lift_a_default_machine_entry() {
    let store = store_with_default_machine_entry();
    let removal = FleetRemoval { id: "hand-copied".into(), removed_at: 9_000, edited_by: String::new(), deleted: false };
    assert_eq!(apply_remove(&store, &removal, REMOTE).unwrap(), Outcome::Skipped(Skipped::MachineScope));
    assert!(store.bundle_get("hand-copied").unwrap().unwrap().is_global);
}

#[test]
fn agentmux_own_entries_the_blank_bundle_and_agent_presets_are_never_written() {
    let store = store();
    let system = Bundle { is_system: true, ..bundle("sys-1", "agentmux rule", true) };
    store.bundle_upsert_system(&system).unwrap();
    store.bundle_upsert(&bundle("preset-1", "an agent's preset", false)).unwrap();

    assert_eq!(put(&store, &entry("sys-1", "hijack", 9_000)), Outcome::Skipped(Skipped::Protected));
    assert_eq!(put(&store, &entry("seed-rules", "hijack", 9_000)), Outcome::Skipped(Skipped::Protected));
    assert_eq!(put(&store, &entry("blank", "hijack", 9_000)), Outcome::Skipped(Skipped::Protected));
    assert_eq!(put(&store, &entry("preset-1", "hijack", 9_000)), Outcome::Skipped(Skipped::NotMemory));
    let removal = |id: &str| FleetRemoval { id: id.into(), removed_at: 9_000, edited_by: String::new(), deleted: false };
    assert_eq!(apply_remove(&store, &removal("sys-1"), REMOTE).unwrap(), Outcome::Skipped(Skipped::Protected));
    assert_eq!(apply_remove(&store, &removal("preset-1"), REMOTE).unwrap(), Outcome::Skipped(Skipped::NotMemory));
    assert_eq!(store.bundle_get("sys-1").unwrap().unwrap().instructions, "agentmux rule");
    assert_eq!(store.bundle_get("preset-1").unwrap().unwrap().instructions, "an agent's preset");
}

#[test]
fn a_removal_is_a_write_that_a_newer_edit_beats_and_an_older_one_loses_to() {
    let store = store();
    put(&store, &entry("f1", "text", 1_000));

    assert_eq!(
        apply_remove(&store, &FleetRemoval { id: "f1".into(), removed_at: 500, edited_by: String::new(), deleted: false }, REMOTE).unwrap(),
        Outcome::Skipped(Skipped::Older),
        "an edit made after the removal wins"
    );
    assert_eq!(
        apply_remove(&store, &FleetRemoval { id: "f1".into(), removed_at: 2_000, edited_by: String::new(), deleted: false }, REMOTE).unwrap(),
        Outcome::Applied(Applied::Removed)
    );
    assert!(!store.bundle_get("f1").unwrap().unwrap().is_global);
    assert!(store.bundle_is_removed_global("f1").unwrap());
    assert_eq!(
        apply_remove(&store, &FleetRemoval { id: "f1".into(), removed_at: 3_000, edited_by: String::new(), deleted: false }, REMOTE).unwrap(),
        Outcome::Skipped(Skipped::AlreadyRemoved)
    );
    assert_eq!(
        apply_remove(&store, &FleetRemoval { id: "nope".into(), removed_at: 3_000, edited_by: String::new(), deleted: false }, REMOTE).unwrap(),
        Outcome::Skipped(Skipped::Unknown)
    );

    assert_eq!(put(&store, &entry("f1", "older edit", 1_500)), Outcome::Skipped(Skipped::Older), "the removal is newer");
    assert_eq!(put(&store, &entry("f1", "edited later", 4_000)), Outcome::Applied(Applied::Restored));
    let b = store.bundle_get("f1").unwrap().unwrap();
    assert!(b.is_global);
    assert_eq!(b.instructions, "edited later");
}

#[test]
fn a_removal_is_recorded_as_a_removal_by_the_remote_agent() {
    let store = store();
    put(&store, &entry("f1", "text", 1_000));
    apply_remove(&store, &FleetRemoval { id: "f1".into(), removed_at: 2_000, edited_by: String::new(), deleted: false }, REMOTE).unwrap();
    let v = store.bundle_version_latest("f1").unwrap().unwrap();
    assert_eq!((v.source.as_str(), v.written_by.as_str()), (REMOVE_SOURCE, "loap@chamber"));
}

#[test]
fn a_malformed_write_is_refused_and_writes_nothing() {
    let store = store();
    let bad = |f: fn(&mut FleetEntry)| {
        let mut e = entry("f1", "text", 1_000);
        f(&mut e);
        matches!(apply_put(&store, &e, REMOTE), Err(FleetError::Invalid(_)))
    };
    assert!(bad(|e| e.id.clear()));
    assert!(bad(|e| e.name = "  ".into()));
    assert!(bad(|e| e.context_files = "not json".into()));
    assert!(bad(|e| e.instructions_by_provider = "{".into()));
    assert!(bad(|e| e.instructions = "x".repeat(MAX_INSTRUCTIONS + 1)));
    assert!(store.bundle_get("f1").unwrap().is_none());
}

#[test]
fn list_meta_has_the_fleet_entries_and_the_removals_and_nothing_else() {
    let store = Store::open_in_memory().unwrap();
    store.bundle_upsert(&bundle("hand-copied", "x", true)).unwrap();
    store.bundle_scope_ensure().unwrap();
    store.bundle_upsert(&bundle("seed-x", "s", true)).unwrap();
    put(&store, &entry("f1", "one", 1_000));
    put(&store, &entry("f2", "two", 2_000));
    apply_remove(&store, &FleetRemoval { id: "f2".into(), removed_at: 3_000, edited_by: String::new(), deleted: false }, REMOTE).unwrap();

    let mut metas = list_meta(&store).unwrap();
    metas.sort_by(|a, b| a.id.cmp(&b.id));
    let rows: Vec<(&str, bool, i64)> = metas.iter().map(|m| (m.id.as_str(), m.removed, m.updated_at)).collect();
    assert_eq!(rows, [("f1", false, 1_000), ("f2", true, 3_000)]);
    assert_eq!(metas[0].hash, entry("f1", "one", 1_000).hash());
}

#[test]
fn entry_for_push_returns_a_fleet_entry_and_nothing_for_the_rest() {
    let store = store();
    put(&store, &entry("f1", "text", 1_000));
    store.bundle_upsert(&bundle("m1", "mine", true)).unwrap();
    store.bundle_scope_set("m1", SCOPE_MACHINE).unwrap();
    store.bundle_upsert(&bundle("p1", "preset", false)).unwrap();

    let expected = FleetEntry { edited_by: "loap@chamber".into(), ..entry("f1", "text", 1_000) };
    assert_eq!(entry_for_push(&store, "f1").unwrap(), Some(expected), "the writer it arrived from travels with it");
    assert_eq!(entry_for_push(&store, "m1").unwrap(), None);
    assert_eq!(entry_for_push(&store, "p1").unwrap(), None);
    assert_eq!(entry_for_push(&store, "seed-x").unwrap(), None);
    assert_eq!(entry_for_push(&store, "missing").unwrap(), None);
}

fn meta(id: &str, hash: &str, updated_at: i64, removed: bool) -> FleetMeta {
    FleetMeta { id: id.into(), updated_at, hash: hash.into(), removed, deleted: removed.then_some(false) }
}

#[test]
fn a_machine_that_was_offline_gets_what_it_lacks_or_holds_older_newest_first() {
    let mine = [
        meta("same", "h", 5_000, false),
        meta("newer-here", "h2", 9_000, false),
        meta("newer-there", "h3", 1_000, false),
        meta("only-here", "h4", 7_000, false),
        meta("removed-here", "gone", 8_000, true),
        meta("removed-and-unknown-there", "gone", 8_500, true),
    ];
    let theirs = [
        meta("same", "h", 5_000, false),
        meta("newer-here", "old", 2_000, false),
        meta("newer-there", "new", 4_000, false),
        meta("removed-here", "live", 3_000, false),
        meta("only-there", "x", 6_000, false),
    ];
    assert_eq!(
        to_push(&mine, &theirs),
        [
            Push::Put { id: "newer-here".into() },
            Push::Remove { id: "removed-here".into(), removed_at: 8_000 },
            Push::Put { id: "only-here".into() },
        ]
    );
}

#[test]
fn two_machines_pushing_to_each_other_end_with_the_same_entries() {
    let (a, b) = (store(), store());
    put(&a, &entry("shared", "a wrote this first", 1_000));
    put(&b, &entry("shared", "b wrote this later", 2_000));
    put(&a, &entry("only-a", "a only", 3_000));
    put(&b, &entry("gone", "b removes this", 1_000));
    put(&a, &entry("gone", "b removes this", 1_000));
    apply_remove(&b, &FleetRemoval { id: "gone".into(), removed_at: 4_000, edited_by: String::new(), deleted: false }, REMOTE).unwrap();

    // Each side lists the other and sends what to_push says, as the catch-up will.
    let sync = |from: &Store, to: &Store| {
        for push in to_push(&list_meta(from).unwrap(), &list_meta(to).unwrap()) {
            match push {
                Push::Put { id } => {
                    let _ = apply_put(to, &entry_for_push(from, &id).unwrap().unwrap(), REMOTE).unwrap();
                }
                Push::Remove { id, removed_at } => {
                    let _ = apply_remove(to, &FleetRemoval { id, removed_at, edited_by: String::new(), deleted: false }, REMOTE).unwrap();
                }
            }
        }
    };
    sync(&a, &b);
    sync(&b, &a);

    let view = |s: &Store| {
        let mut m = list_meta(s).unwrap();
        m.sort_by(|x, y| x.id.cmp(&y.id));
        m
    };
    assert_eq!(view(&a), view(&b));
    let ids: Vec<(String, bool)> = view(&a).into_iter().map(|m| (m.id, m.removed)).collect();
    assert_eq!(ids, [("gone".to_string(), true), ("only-a".to_string(), false), ("shared".to_string(), false)]);
    assert_eq!(a.bundle_get("shared").unwrap().unwrap().instructions, "b wrote this later");
    assert!(to_push(&list_meta(&a).unwrap(), &list_meta(&b).unwrap()).is_empty(), "nothing left to send");
}

#[test]
fn who_edited_it_travels_into_the_peer_history_and_is_not_part_of_the_content() {
    let (a, b) = (store(), store());
    a.bundle_upsert_with_version(&bundle("f1", "typed in the pane", true), "armory-ui", "", "human", "{}").unwrap();
    let sent = entry_for_push(&a, "f1").unwrap().unwrap();
    assert_eq!(sent.edited_by, "armory-ui");

    apply_put(&b, &sent, Actor { label: "steward@niche", uid: "" }).unwrap();
    let v = b.bundle_version_latest("f1").unwrap().unwrap();
    assert_eq!(v.written_by, "steward@niche", "attributed to the agent that sent it, never to the operator");
    let detail: serde_json::Value = serde_json::from_str(&v.source_detail).unwrap();
    assert_eq!(detail["edited_by"], "armory-ui");
    assert_eq!(detail["fleet_from"], "steward@niche");

    let other = FleetEntry { edited_by: "someone else".into(), ..sent.clone() };
    assert_eq!(sent.hash(), other.hash());
}

#[test]
fn the_fingerprint_changes_with_the_entries_and_not_with_their_order() {
    let (m1, m2) = (meta("a", "h1", 1, false), meta("b", "h2", 2, false));
    assert_eq!(fingerprint(&[m1.clone(), m2.clone()]), fingerprint(&[m2.clone(), m1.clone()]));
    assert_ne!(fingerprint(&[m1.clone(), m2.clone()]), fingerprint(&[m1.clone()]));
    assert_ne!(fingerprint(&[m1.clone()]), fingerprint(&[meta("a", "h1", 1, true)]));
    assert_ne!(fingerprint(&[m1]), fingerprint(&[meta("a", "h1", 2, false)]));
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const SAM: &str = "acct:4f2a9c";
const KIT: &str = "loc:77aa10";

fn store() -> Store {
    let s = Store::open(std::path::Path::new(":memory:")).unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    s
}

fn person(id: &str, name: &str, sources: &[&str]) -> PersonRow {
    PersonRow { person_id: id.into(), name: name.into(), sources: sources.iter().map(|s| s.to_string()).collect(), ..Default::default() }
}

fn with_sam() -> Store {
    let s = store();
    s.people_person_upsert(&person(SAM, "Sam", &["lan"]), 100).unwrap();
    s
}

fn grant(s: &Store, who: &str, kind: &str, r: &str, mode: &str) -> Result<ShareRow, StoreError> {
    s.people_grant(who, kind, r, mode, "operator", "", 1_000)
}

#[test]
fn a_person_you_add_has_nothing_shared_with_them() {
    let s = with_sam();
    assert!(s.people_shares(SAM).unwrap().is_empty());
    for kind in KINDS {
        for mode in ["read", "write", "co-edit", "message"] {
            assert!(!s.people_may(SAM, kind, "anything", mode), "{kind}/{mode} must be false by default");
        }
    }
}

#[test]
fn grant_then_revoke_closes_it_on_the_next_call() {
    let s = with_sam();
    grant(&s, SAM, "kanban_board", "board-a", "read").unwrap();
    assert!(s.people_may(SAM, "kanban_board", "board-a", "read"));
    assert!(s.people_revoke(SAM, "kanban_board", "board-a", 2_000).unwrap());
    assert!(!s.people_may(SAM, "kanban_board", "board-a", "read"));
    assert!(s.people_shares(SAM).unwrap().is_empty());
    assert!(!s.people_revoke(SAM, "kanban_board", "board-a", 3_000).unwrap(), "revoking what is not shared reports it");
}

#[test]
fn a_share_is_unique_on_person_kind_and_ref_and_a_regrant_clears_the_revoke() {
    let s = with_sam();
    grant(&s, SAM, "kanban_board", "board-a", "read").unwrap();
    grant(&s, SAM, "kanban_board", "board-a", "read").unwrap();
    assert_eq!(s.people_shares(SAM).unwrap().len(), 1);
    s.people_revoke(SAM, "kanban_board", "board-a", 2_000).unwrap();
    let again = s.people_grant(SAM, "kanban_board", "board-a", "read", "operator", "again", 5_000).unwrap();
    assert_eq!((again.granted_ms, again.note.as_str()), (5_000, "again"));
    assert!(s.people_may(SAM, "kanban_board", "board-a", "read"));
    assert_eq!(s.people_shares(SAM).unwrap().len(), 1);
}

#[test]
fn restore_is_the_same_row_inside_the_undo_window_only() {
    let s = with_sam();
    grant(&s, SAM, "kanban_board", "board-a", "read").unwrap();
    s.people_revoke(SAM, "kanban_board", "board-a", 10_000).unwrap();
    assert!(!s.people_restore(SAM, "kanban_board", "board-a", 10_000 + RESTORE_WINDOW_MS + 1).unwrap());
    assert!(!s.people_may(SAM, "kanban_board", "board-a", "read"));
    assert!(s.people_restore(SAM, "kanban_board", "board-a", 10_000 + 5_000).unwrap());
    assert!(s.people_may(SAM, "kanban_board", "board-a", "read"));
    assert_eq!(s.people_shares(SAM).unwrap()[0].granted_ms, 1_000, "an undo keeps the original grant");
    assert!(!s.people_restore(SAM, "kanban_board", "board-a", 10_000 + 6_000).unwrap(), "nothing to restore on a live grant");
}

#[test]
fn only_one_of_your_people_can_be_granted_anything() {
    let s = store();
    assert!(grant(&s, SAM, "kanban_board", "board-a", "read").is_err());
    assert!(!s.people_may(SAM, "kanban_board", "board-a", "read"));
}

#[test]
fn a_person_is_isolated_from_every_other_board_person_and_kind() {
    let s = with_sam();
    s.people_person_upsert(&person(KIT, "Kit", &["lan"]), 100).unwrap();
    grant(&s, SAM, "kanban_board", "board-a", "read").unwrap();
    assert!(!s.people_may(SAM, "kanban_board", "board-b", "read"), "another board");
    assert!(!s.people_may(KIT, "kanban_board", "board-a", "read"), "another person");
    assert!(!s.people_may(SAM, "atlas", "board-a", "read"), "another kind");
    assert!(!s.people_may(SAM, "kanban_board", "BOARD-A", "read"), "refs are exact");
}

#[test]
fn a_read_grant_never_covers_a_write_and_a_message_grant_is_only_a_message() {
    let s = with_sam();
    grant(&s, SAM, "kanban_board", "board-a", "read").unwrap();
    grant(&s, SAM, "agent_message", "agent-1", "message").unwrap();
    assert!(!s.people_may(SAM, "kanban_board", "board-a", "write"));
    assert!(!s.people_may(SAM, "kanban_board", "board-a", "co-edit"));
    assert!(!s.people_may(SAM, "kanban_board", "board-a", "message"));
    assert!(s.people_may(SAM, "agent_message", "agent-1", "message"));
    assert!(!s.people_may(SAM, "agent_message", "agent-1", "read"));
    assert!(!s.people_may(SAM, "agent_message", "agent-2", "message"), "only that agent");
    assert_eq!(s.people_agents(SAM).unwrap(), vec!["agent-1".to_string()]);
}

#[test]
fn the_modes_not_built_yet_cannot_be_granted() {
    let s = with_sam();
    for (kind, mode) in [("kanban_board", "write"), ("editor_path", "co-edit"), ("agent_message", "read"), ("atlas", "message")] {
        assert!(grant(&s, SAM, kind, "x", mode).is_err(), "{kind} at {mode}");
    }
    assert!(grant(&s, SAM, "kanban_board", "x", "bogus").is_err());
}

#[test]
fn what_is_never_shareable_is_refused_by_name() {
    let s = with_sam();
    for kind in NEVER_SHAREABLE {
        let e = grant(&s, SAM, kind, "x", "read").unwrap_err().to_string();
        assert!(e.contains("never shared"), "{kind}: {e}");
    }
    assert!(grant(&s, SAM, "something_else", "x", "read").unwrap_err().to_string().contains("unknown kind"));
    assert!(s.people_shares(SAM).unwrap().is_empty());
    for kind in NEVER_SHAREABLE {
        assert!(!s.people_may(SAM, kind, "x", "read"));
    }
}

#[test]
fn a_whole_kind_is_only_for_the_atlas() {
    let s = with_sam();
    assert!(grant(&s, SAM, "kanban_board", "*", "read").is_err());
    assert!(grant(&s, SAM, "editor_path", "*", "read").is_err());
    assert!(grant(&s, SAM, "audit_agents", "*", "read").is_err());
    grant(&s, SAM, "atlas", "*", "read").unwrap();
    assert!(s.people_may(SAM, "atlas", "agent-9", "read"));
    assert!(!s.people_may(SAM, "audit_agents", "agent-9", "read"));
}

#[test]
fn audit_is_one_row_per_chosen_agent() {
    let s = with_sam();
    grant(&s, SAM, "audit_agents", "x-uid", "read").unwrap();
    grant(&s, SAM, "audit_agents", "y-uid", "read").unwrap();
    assert!(s.people_may(SAM, "audit_agents", "x-uid", "read"));
    assert!(s.people_may(SAM, "audit_agents", "y-uid", "read"));
    assert!(!s.people_may(SAM, "audit_agents", "z-uid", "read"));
    s.people_revoke(SAM, "audit_agents", "x-uid", 2_000).unwrap();
    assert!(!s.people_may(SAM, "audit_agents", "x-uid", "read"));
    assert!(s.people_may(SAM, "audit_agents", "y-uid", "read"));
}

#[test]
fn a_folder_share_covers_what_is_inside_and_not_a_sibling_a_parent_or_a_dot_dot() {
    let s = with_sam();
    grant(&s, SAM, "editor_path", "C:/work/docs/", "read").unwrap();
    grant(&s, SAM, "editor_path", "C:/work/notes.md", "read").unwrap();
    assert!(s.people_may(SAM, "editor_path", "C:/work/docs/a/b.md", "read"));
    assert!(s.people_may(SAM, "editor_path", "C:\\work\\docs\\a.md", "read"), "separators do not matter");
    assert!(!s.people_may(SAM, "editor_path", "C:/work/docs", "read"), "the folder itself is not a file in it");
    assert!(!s.people_may(SAM, "editor_path", "C:/work/docs-private/a.md", "read"), "a sibling with the same prefix");
    assert!(!s.people_may(SAM, "editor_path", "C:/work/other.md", "read"), "a sibling");
    assert!(!s.people_may(SAM, "editor_path", "C:/work/", "read"), "the parent");
    assert!(!s.people_may(SAM, "editor_path", "C:/work/docs/../secret.md", "read"), "a dot-dot");
    assert!(s.people_may(SAM, "editor_path", "C:/work/notes.md", "read"));
    assert!(!s.people_may(SAM, "editor_path", "C:/work/notes.md/x", "read"), "a file grant is exact");
}

#[test]
fn the_check_fails_closed_on_anything_it_cannot_read() {
    let s = with_sam();
    grant(&s, SAM, "kanban_board", "board-a", "read").unwrap();
    for (who, kind, r, mode) in [
        ("", "kanban_board", "board-a", "read"),
        ("acct:", "kanban_board", "board-a", "read"),
        ("sam", "kanban_board", "board-a", "read"),
        ("acct:4f2a9c extra", "kanban_board", "board-a", "read"),
        (SAM, "", "board-a", "read"),
        (SAM, "kanban_board", "", "read"),
        (SAM, "kanban_board", "board-a", ""),
        (SAM, "kanban_board", "board-a", "READ"),
    ] {
        assert!(!s.people_may(who, kind, r, mode), "{who:?} {kind:?} {r:?} {mode:?}");
    }
    assert!(s.people_may(SAM, "kanban_board", "board-a", "read"));
}

#[test]
fn removing_a_person_removes_every_grant_and_the_check_stays_false() {
    let s = with_sam();
    grant(&s, SAM, "kanban_board", "board-a", "read").unwrap();
    grant(&s, SAM, "agent_message", "agent-1", "message").unwrap();
    assert!(s.people_remove(SAM).unwrap());
    assert!(!s.people_remove(SAM).unwrap());
    assert!(s.people_person_get(SAM).unwrap().is_none());
    assert!(!s.people_may(SAM, "kanban_board", "board-a", "read"));
    // Added again, they start with nothing.
    s.people_person_upsert(&person(SAM, "Sam", &["lan"]), 9_000).unwrap();
    assert!(!s.people_may(SAM, "kanban_board", "board-a", "read"));
    assert!(s.people_shares(SAM).unwrap().is_empty());
}

#[test]
fn a_grant_row_without_its_person_is_never_honoured() {
    let s = with_sam();
    grant(&s, SAM, "kanban_board", "board-a", "read").unwrap();
    // Out-of-band deletion of the person row alone: the check must still say no.
    s.conn.lock().unwrap().execute("DELETE FROM db_people_person WHERE person_id = ?1", params![SAM]).unwrap();
    assert!(!s.people_may(SAM, "kanban_board", "board-a", "read"));
}

#[test]
fn upsert_keeps_the_nickname_and_the_first_time_and_only_adds_routes() {
    let s = store();
    s.people_person_upsert(&person(SAM, "Sam", &["lan"]), 100).unwrap();
    assert!(s.people_set_nickname(SAM, "  Sammy ").unwrap());
    let p = s.people_person_upsert(&person(SAM, "Samuel", &["cloud"]), 900).unwrap();
    assert_eq!((p.name.as_str(), p.nickname.as_str(), p.added_ms), ("Samuel", "Sammy", 100));
    assert_eq!(p.sources, vec!["cloud".to_string(), "lan".to_string()]);
    let p = s.people_person_upsert(&person(SAM, "", &["lan"]), 950).unwrap();
    assert_eq!(p.name, "Samuel", "an empty claimed name does not erase one");
    assert!(s.people_set_nickname(SAM, "").unwrap());
    assert_eq!(s.people_person_get(SAM).unwrap().unwrap().nickname, "");
    assert!(!s.people_set_nickname("acct:nobody", "x").unwrap());
    assert!(s.people_person_upsert(&person("sam", "Sam", &[]), 1).is_err(), "an id is acct: or loc:");
}

#[test]
fn people_list_oldest_first_and_counts_only_live_shares() {
    let s = store();
    s.people_person_upsert(&person(KIT, "Kit", &["lan"]), 200).unwrap();
    s.people_person_upsert(&person(SAM, "Sam", &["lan"]), 100).unwrap();
    grant(&s, SAM, "kanban_board", "a", "read").unwrap();
    grant(&s, SAM, "kanban_board", "b", "read").unwrap();
    s.people_revoke(SAM, "kanban_board", "b", 2_000).unwrap();
    let ids: Vec<_> = s.people_person_list().unwrap().into_iter().map(|p| p.person_id).collect();
    assert_eq!(ids, vec![SAM.to_string(), KIT.to_string()]);
    let counts = s.people_share_counts().unwrap();
    assert_eq!((counts.get(SAM).copied(), counts.get(KIT).copied()), (Some(1), None));
}

#[test]
fn a_merge_moves_the_grants_and_a_split_restores_them() {
    let s = with_sam();
    s.people_person_upsert(&person(KIT, "Kit", &["lan"]), 50).unwrap();
    s.people_set_nickname(KIT, "Kitty").unwrap();
    grant(&s, KIT, "kanban_board", "board-k", "read").unwrap();
    grant(&s, KIT, "kanban_board", "board-s", "read").unwrap();
    grant(&s, SAM, "kanban_board", "board-s", "read").unwrap();
    assert!(s.people_merge(KIT, SAM, 5_000).unwrap());
    assert!(s.people_person_get(KIT).unwrap().is_none());
    assert!(!s.people_may(KIT, "kanban_board", "board-k", "read"));
    assert!(s.people_may(SAM, "kanban_board", "board-k", "read"), "the grant moved with the person");
    assert!(s.people_may(SAM, "kanban_board", "board-s", "read"));
    // Splitting brings back what was moved; what Sam already had stays Sam's.
    assert!(s.people_split(KIT, SAM).unwrap());
    let kit = s.people_person_get(KIT).unwrap().unwrap();
    assert_eq!((kit.name.as_str(), kit.nickname.as_str(), kit.added_ms), ("Kit", "Kitty", 50));
    assert!(s.people_may(KIT, "kanban_board", "board-k", "read"));
    assert!(!s.people_may(SAM, "kanban_board", "board-k", "read"));
    assert!(s.people_may(SAM, "kanban_board", "board-s", "read"));
    assert!(!s.people_split(KIT, SAM).unwrap(), "nothing left to split");
}

#[test]
fn who_a_thing_is_shared_with_is_exactly_that_thing_and_only_live_grants() {
    let s = with_sam();
    s.people_person_upsert(&person(KIT, "Kit", &["lan"]), 100).unwrap();
    assert!(s.people_with("kanban_board", "board-a").unwrap().is_empty());
    s.people_grant(SAM, "kanban_board", "board-a", "read", "operator", "", 1_000).unwrap();
    s.people_grant(KIT, "kanban_board", "board-a", "read", "operator", "", 2_000).unwrap();
    s.people_grant(KIT, "kanban_board", "board-b", "read", "operator", "", 3_000).unwrap();
    assert_eq!(s.people_with("kanban_board", "board-a").unwrap(), vec![SAM.to_string(), KIT.to_string()]);
    assert_eq!(s.people_with("kanban_board", "board-b").unwrap(), vec![KIT.to_string()]);
    assert!(s.people_with("atlas", "board-a").unwrap().is_empty(), "another kind");
    s.people_revoke(SAM, "kanban_board", "board-a", 4_000).unwrap();
    assert_eq!(s.people_with("kanban_board", "board-a").unwrap(), vec![KIT.to_string()]);
    s.people_remove(KIT).unwrap();
    assert!(s.people_with("kanban_board", "board-a").unwrap().is_empty());
}

#[test]
fn a_merge_needs_two_different_known_people() {
    let s = with_sam();
    assert!(!s.people_merge(SAM, SAM, 1).unwrap());
    assert!(!s.people_merge(KIT, SAM, 1).unwrap());
    assert!(!s.people_merge(SAM, KIT, 1).unwrap());
    assert!(s.people_person_get(SAM).unwrap().is_some());
}

#[test]
fn adding_a_merged_id_again_makes_it_its_own_entry_with_nothing_shared() {
    let s = with_sam();
    s.people_person_upsert(&person(KIT, "Kit", &["lan"]), 50).unwrap();
    grant(&s, KIT, "kanban_board", "board-k", "read").unwrap();
    s.people_merge(KIT, SAM, 5_000).unwrap();
    s.people_person_upsert(&person(KIT, "Kit", &["lan"]), 6_000).unwrap();
    assert_eq!(s.people_ids_of(SAM).unwrap(), [SAM]);
    assert_eq!(s.people_entry_of(KIT).unwrap(), KIT);
    assert!(!s.people_may(KIT, "kanban_board", "board-k", "read"));
    assert!(s.people_may(SAM, "kanban_board", "board-k", "read"), "what moved to Sam stays with Sam");
    // A later merge and split gives Kit back only what Kit brought that time.
    s.people_merge(KIT, SAM, 7_000).unwrap();
    s.people_split(KIT, SAM).unwrap();
    assert!(!s.people_may(KIT, "kanban_board", "board-k", "read"));
    assert!(s.people_may(SAM, "kanban_board", "board-k", "read"));
}

#[test]
fn removing_the_person_you_merged_into_forgets_the_merge() {
    let s = with_sam();
    s.people_person_upsert(&person(KIT, "Kit", &["lan"]), 50).unwrap();
    s.people_merge(KIT, SAM, 5_000).unwrap();
    s.people_remove(SAM).unwrap();
    assert!(!s.people_split(KIT, SAM).unwrap());
    assert!(s.people_person_list().unwrap().is_empty());
}

#[test]
fn person_ids_are_acct_or_loc_and_one_token() {
    assert!(valid_person_id("acct:abc"));
    assert!(valid_person_id("loc:abc"));
    for bad in ["", "acct:", "loc:", "abc", "acct:a b", "acct:a\nb", "ACCT:abc", "agent:abc"] {
        assert!(!valid_person_id(bad), "{bad:?}");
    }
}

#[test]
fn a_shared_path_is_absolute_with_no_dot_segments() {
    let s = with_sam();
    for bad in ["docs/", "notes.md", "./notes.md", "C:notes.md", "C:docs/", "../x", "C:/work/../x", "/srv/./x", "/srv/docs/..", r"C:\work\..\x"] {
        assert!(grant(&s, SAM, "editor_path", bad, "read").is_err(), "{bad} must be refused");
    }
    for ok in ["/srv/docs/", "/srv/notes.md", "C:/work/docs/", r"C:\work\notes.md"] {
        assert!(grant(&s, SAM, "editor_path", ok, "read").is_ok(), "{ok} must be accepted");
    }
}

#[test]
fn a_backslash_is_a_separator_only_in_a_drive_path() {
    let s = with_sam();
    grant(&s, SAM, "editor_path", "/x/docs/", "read").unwrap();
    assert!(s.people_may(SAM, "editor_path", "/x/docs/a.md", "read"));
    assert!(!s.people_may(SAM, "editor_path", r"/x/docs\secret", "read"), "one file in /x with a backslash in its name");
    grant(&s, SAM, "editor_path", "C:/work/docs/", "read").unwrap();
    assert!(s.people_may(SAM, "editor_path", r"C:\work\docs\a.md", "read"), "on a drive path both separators count");
    assert!(!s.people_may(SAM, "editor_path", r"C:\work\docs-private\a.md", "read"));
}

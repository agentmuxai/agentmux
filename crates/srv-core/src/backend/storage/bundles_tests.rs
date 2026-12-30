// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What each way of writing a bundle row puts in the row, the first time and the second: which
//! columns a second write replaces and which it leaves alone. Every method that writes a row is
//! here, so the two tiers' statements cannot drift apart from one method to the next.

use super::*;

fn bundle(id: &str) -> Bundle {
    Bundle {
        id: id.to_string(),
        name: "First".to_string(),
        description: "first description".to_string(),
        is_blank: false,
        is_global: true,
        provider: "claude".to_string(),
        model: "m1".to_string(),
        instructions: "first rules".to_string(),
        instructions_by_provider: "{}".to_string(),
        context_files: "[]".to_string(),
        mcp_servers: r#"[{"name":"first"}]"#.to_string(),
        skills: "[]".to_string(),
        sort_order: 7,
        created_at: 100,
        updated_at: 100,
        is_system: false,
    }
}

/// `first` with every field but the id changed, to see which of them a second write takes.
fn rewritten(first: &Bundle) -> Bundle {
    Bundle {
        id: first.id.clone(),
        name: "Second".to_string(),
        description: "second description".to_string(),
        is_blank: !first.is_blank,
        is_global: first.is_global,
        provider: "codex".to_string(),
        model: "m2".to_string(),
        instructions: "second rules".to_string(),
        instructions_by_provider: r#"{"codex":"second"}"#.to_string(),
        context_files: r#"[{"path":"a.md","content":"second"}]"#.to_string(),
        mcp_servers: r#"[{"name":"second"}]"#.to_string(),
        skills: r#"["skill-2"]"#.to_string(),
        sort_order: 99,
        created_at: 500,
        updated_at: 600,
        is_system: first.is_system,
    }
}

/// The `mcp_servers` column as stored: reading a bundle never returns it.
fn stored_mcp_servers(store: &Store, id: &str) -> String {
    store.conn.lock().unwrap().query_row("SELECT mcp_servers FROM db_bundles WHERE id = ?1", params![id], |row| row.get(0)).unwrap()
}

/// What a second write replaced: everything a person edits, and when.
fn assert_content_is_the_second(row: &Bundle, second: &Bundle, how: &str) {
    assert_eq!(row.name, second.name, "{how}");
    assert_eq!(row.description, second.description, "{how}");
    assert_eq!(row.provider, second.provider, "{how}");
    assert_eq!(row.model, second.model, "{how}");
    assert_eq!(row.instructions, second.instructions, "{how}");
    assert_eq!(row.instructions_by_provider, second.instructions_by_provider, "{how}");
    assert_eq!(row.context_files, second.context_files, "{how}");
    assert_eq!(row.skills, second.skills, "{how}");
    assert_eq!(row.updated_at, second.updated_at, "{how}");
}

type Write = fn(&Store, &Bundle);

#[test]
fn a_user_tier_write_keeps_the_place_the_tier_the_blank_flag_and_the_creation_time_of_the_row() {
    let writes: [(&str, Write); 2] = [
        ("bundle_upsert", |store, b| store.bundle_upsert(b).unwrap()),
        ("bundle_upsert_with_version", |store, b| {
            store.bundle_upsert_with_version(b, "tester", "", "test", "{}").unwrap();
        }),
    ];
    for (how, write) in writes {
        let store = Store::open_in_memory().unwrap();
        // The first write makes the row as given, but never a system row and never with MCP servers.
        let first = Bundle { is_system: true, ..bundle("u-1") };
        write(&store, &first);
        let row = store.bundle_get("u-1").unwrap().unwrap();
        assert_eq!((row.sort_order, row.created_at, row.updated_at, row.is_blank, row.is_global, row.is_system), (7, 100, 100, false, true, false), "{how}");
        assert_eq!(row.name, "First", "{how}");
        assert_eq!(stored_mcp_servers(&store, "u-1"), NO_INLINE_MCP_SERVERS, "{how}");

        // The second replaces the content and leaves the place, the creation time, the blank flag and the tier.
        let second = rewritten(&first);
        write(&store, &second);
        let row = store.bundle_get("u-1").unwrap().unwrap();
        assert_content_is_the_second(&row, &second, how);
        assert_eq!((row.sort_order, row.created_at, row.is_blank, row.is_system), (7, 100, false, false), "{how}");
        assert!(row.is_global, "{how}");
        assert_eq!(stored_mcp_servers(&store, "u-1"), NO_INLINE_MCP_SERVERS, "{how}");

        // Whether it is global follows the write.
        write(&store, &Bundle { is_global: false, ..second.clone() });
        assert!(!store.bundle_get("u-1").unwrap().unwrap().is_global, "{how}");
    }
}

#[test]
fn a_system_tier_write_forces_the_tier_and_keeps_the_place_and_the_creation_time_of_the_row() {
    let writes: [(&str, Write); 4] = [
        ("bundle_upsert_system", |store, b| store.bundle_upsert_system(b).unwrap()),
        ("bundle_upsert_system_with_version", |store, b| {
            store.bundle_upsert_system_with_version(b, "seeder", "seed", "{}").unwrap();
        }),
        ("bundle_upsert_system_if_changed", |store, b| {
            store.bundle_upsert_system_if_changed(b, "seeder", "seed", "{}").unwrap();
        }),
        ("bundle_reseed_system_if_owned", |store, b| {
            store.bundle_reseed_system_if_owned(b, "seeder", "seed", "{}").unwrap();
        }),
    ];
    for (how, write) in writes {
        let store = Store::open_in_memory().unwrap();
        // The first write makes a global system row that is not blank, whatever the bundle says, with no MCP servers.
        let first = Bundle { is_blank: true, is_global: false, is_system: false, ..bundle("s-1") };
        write(&store, &first);
        let row = store.bundle_get("s-1").unwrap().unwrap();
        assert_eq!((row.sort_order, row.created_at, row.updated_at, row.is_blank, row.is_global, row.is_system), (7, 100, 100, false, true, true), "{how}");
        assert_eq!(row.name, "First", "{how}");
        assert_eq!(stored_mcp_servers(&store, "s-1"), NO_INLINE_MCP_SERVERS, "{how}");

        // The second replaces the content and leaves the place and the creation time; the tier is forced again.
        let second = rewritten(&first);
        write(&store, &second);
        let row = store.bundle_get("s-1").unwrap().unwrap();
        assert_content_is_the_second(&row, &second, how);
        assert_eq!((row.sort_order, row.created_at, row.is_blank, row.is_global, row.is_system), (7, 100, false, true, true), "{how}");
        assert_eq!(stored_mcp_servers(&store, "s-1"), NO_INLINE_MCP_SERVERS, "{how}");
    }
}

// The check is in the save itself: one made before it lets a delete in between the two be undone by the save.
#[test]
fn an_edit_of_a_deleted_entry_is_refused_by_the_save_itself_and_only_a_restore_brings_it_back() {
    let store = Store::open_in_memory().unwrap();
    let first = bundle("g-1");
    store.bundle_upsert_with_version_based(&first, "armory-ui", "", "human", "{}", None).unwrap();
    assert!(store.bundle_delete_by("g-1", "armory-ui").unwrap());
    let versions = store.bundle_version_list("g-1").unwrap().len();
    let base = crate::backend::storage::bundle_versions::content_hash(&first.name, &first.instructions);
    let edit = Bundle { instructions: "edited meanwhile".to_string(), ..first.clone() };
    for base in [None, Some(base.as_str())] {
        let refused = store.bundle_upsert_with_version_based(&edit, "armory-ui", "", "human", "{}", base);
        assert!(matches!(refused, Err(StoreError::Deleted)), "{base:?}");
    }
    assert!(store.bundle_is_deleted("g-1").unwrap());
    assert_eq!(store.bundle_get("g-1").unwrap().unwrap().instructions, "first rules");
    assert_eq!(store.bundle_version_list("g-1").unwrap().len(), versions);

    store.bundle_upsert_with_version(&first, "armory-ui", "", "revert", "{}").unwrap();
    store.bundle_upsert_with_version_based(&edit, "armory-ui", "", "human", "{}", None).unwrap();
    assert_eq!(store.bundle_get("g-1").unwrap().unwrap().instructions, "edited meanwhile");
}

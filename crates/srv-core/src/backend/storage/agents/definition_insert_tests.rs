// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `db_agents` row each way of inserting a definition writes, column by column: the ways
//! write the same row, and differ only in what `updated_at` is.

use super::*;
use rusqlite::types::Value;

const COLUMNS: &str = "id, name, icon, description, is_template, parent_template_id, provider, provider_flags, shell, environment, \
                       agent_type, agent_bus_id, accounts, auto_start, restart_on_crash, idle_timeout_minutes, slug, branch_label, \
                       working_directory, created_at, updated_at, is_seeded, user_hidden, container_image, container_volumes, \
                       container_name, use_ambient_login, model_vendor_base_url, default_memory_id, conversation_visibility";

/// A definition with a different value in every field, so a column that takes the wrong one shows.
fn definition(is_seeded: i64) -> AgentDefinition {
    AgentDefinition {
        id: "def-1".to_string(),
        slug: "the-slug".to_string(),
        name: "The Name".to_string(),
        icon: "the-icon".to_string(),
        provider: "claude".to_string(),
        description: "the description".to_string(),
        working_directory: "/the/dir".to_string(),
        shell: "the-shell".to_string(),
        provider_flags: "--the-flag".to_string(),
        auto_start: 1,
        restart_on_crash: 1,
        idle_timeout_minutes: 17,
        created_at: 100,
        agent_type: "host".to_string(),
        environment: r#"{"THE":"env"}"#.to_string(),
        agent_bus_id: "the-bus-id".to_string(),
        is_seeded,
        accounts: r#"{"the":"account"}"#.to_string(),
        parent_id: "the-parent".to_string(),
        branch_label: "the-branch".to_string(),
        updated_at: 700,
        user_hidden: 1,
        container_image: "the-image".to_string(),
        container_volumes: r#"["the-volume"]"#.to_string(),
        container_name: "the-container".to_string(),
        use_ambient_login: 1,
        model_vendor_base_url: "https://the.vendor".to_string(),
        memory_id: "the-memory".to_string(),
        seat: None,
        steward: None,
        conversation_visibility: "shared".to_string(),
    }
}

/// The stored row, one `column=value` per column.
fn row(store: &Store) -> Vec<String> {
    let conn = store.conn.lock().unwrap();
    let names: Vec<&str> = COLUMNS.split(',').map(str::trim).collect();
    conn.query_row(&format!("SELECT {COLUMNS} FROM db_agents WHERE id = 'def-1'"), [], |r| {
        names.iter().enumerate().map(|(i, name)| Ok(format!("{name}={:?}", r.get::<_, Value>(i)?))).collect()
    })
    .unwrap()
}

/// What every insert writes for [`definition`], with `updated_at` as given.
fn expected(is_seeded: i64, updated_at: i64) -> Vec<String> {
    let text = |s: &str| format!("{:?}", Value::Text(s.to_string()));
    let int = |n: i64| format!("{:?}", Value::Integer(n));
    // A template has no parent; a person's agent keeps the one it was made from.
    let (is_template, parent) = if is_seeded == 1 { (1, "") } else { (0, "the-parent") };
    [
        ("id", text("def-1")),
        ("name", text("The Name")),
        ("icon", text("the-icon")),
        ("description", text("the description")),
        ("is_template", int(is_template)),
        ("parent_template_id", text(parent)),
        ("provider", text("claude")),
        ("provider_flags", text("--the-flag")),
        ("shell", text("the-shell")),
        ("environment", text(r#"{"THE":"env"}"#)),
        ("agent_type", text("host")),
        ("agent_bus_id", text("the-bus-id")),
        ("accounts", text(r#"{"the":"account"}"#)),
        ("auto_start", int(1)),
        ("restart_on_crash", int(1)),
        ("idle_timeout_minutes", int(17)),
        ("slug", text("the-slug")),
        ("branch_label", text("the-branch")),
        ("working_directory", text("/the/dir")),
        ("created_at", int(100)),
        ("updated_at", int(updated_at)),
        ("is_seeded", int(is_seeded)),
        ("user_hidden", int(1)),
        ("container_image", text("the-image")),
        ("container_volumes", text(r#"["the-volume"]"#)),
        ("container_name", text("the-container")),
        ("use_ambient_login", int(1)),
        ("model_vendor_base_url", text("https://the.vendor")),
        ("default_memory_id", text("the-memory")),
        ("conversation_visibility", text("shared")),
    ]
    .into_iter()
    .map(|(name, value)| format!("{name}={value}"))
    .collect()
}

#[test]
fn every_insert_writes_the_same_row_and_a_new_one_is_updated_when_it_was_created() {
    for is_seeded in [0, 1] {
        let store = Store::open_in_memory().unwrap();
        store.agent_def_insert(&mut definition(is_seeded)).unwrap();
        assert_eq!(row(&store), expected(is_seeded, 100), "agent_def_insert, is_seeded {is_seeded}");

        let store = Store::open_in_memory().unwrap();
        assert!(store.agent_def_find_or_insert(&mut definition(is_seeded)).unwrap().is_none());
        assert_eq!(row(&store), expected(is_seeded, 100), "agent_def_find_or_insert, is_seeded {is_seeded}");

        let store = Store::open_in_memory().unwrap();
        store.agent_def_insert_local_only(&mut definition(is_seeded), None).unwrap();
        assert_eq!(row(&store), expected(is_seeded, 100), "agent_def_insert_local_only, is_seeded {is_seeded}");
    }
}

/// A row copied from the registry keeps the time the registry's record was last changed.
#[test]
fn a_backfilled_row_keeps_the_updated_time_it_is_given() {
    for is_seeded in [0, 1] {
        let store = Store::open_in_memory().unwrap();
        store.agent_def_insert_local_only(&mut definition(is_seeded), Some(900)).unwrap();
        assert_eq!(row(&store), expected(is_seeded, 900), "is_seeded {is_seeded}");
    }
}

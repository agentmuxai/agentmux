// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::cell::RefCell;
use std::collections::BTreeMap;

use rusqlite::Connection;
use zeroize::Zeroizing;

use super::*;
use crate::backend::storage::migrations::{run_identity_store_schema, run_object_schema, run_shared_store_schema};
use crate::backend::vault::seal::{self, Key, Parts};

struct Side {
    store: Connection,
    identity: Connection,
    objects: Connection,
}

impl Side {
    fn new() -> Self {
        let (store, identity, objects) = (Connection::open_in_memory().unwrap(), Connection::open_in_memory().unwrap(), Connection::open_in_memory().unwrap());
        run_shared_store_schema(&store).unwrap();
        run_identity_store_schema(&identity).unwrap();
        run_object_schema(&objects).unwrap();
        Self { store, identity, objects }
    }

    fn stores(&self) -> Stores<'_> {
        Stores { store: Some(&self.store), identity: Some(&self.identity), objects: Some(&self.objects) }
    }
}

fn key(n: u8) -> Key {
    Zeroizing::new([n; 32])
}

struct Fake {
    source: BTreeMap<String, String>,
    put: RefCell<BTreeMap<String, String>>,
    delete_error: bool,
}

impl Fake {
    fn new(source: &[(&str, &str)]) -> Self {
        Self {
            source: source.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            put: RefCell::default(),
            delete_error: false,
        }
    }
}

impl Secrets for Fake {
    fn source_secret(&self, id: &str) -> Result<Option<Zeroizing<String>>, String> {
        Ok(self.source.get(id).map(|s| Zeroizing::new(s.clone())))
    }
    fn dest_put(&self, id: &str, secret: &str) -> Result<bool, String> {
        let mut put = self.put.borrow_mut();
        let new = !put.contains_key(id);
        put.insert(id.to_string(), secret.to_string());
        Ok(new)
    }
    fn dest_delete(&self, id: &str) -> Result<(), String> {
        if self.delete_error {
            return Err("delete failed".into());
        }
        self.put.borrow_mut().remove(id);
        Ok(())
    }
    fn source_vault_key(&self) -> Result<Key, String> {
        Ok(key(1))
    }
    fn dest_vault_key(&self) -> Result<Key, String> {
        Ok(key(2))
    }
}

#[test]
fn a_failed_savepoint_release_rolls_back_the_row() {
    let connection = Connection::open_in_memory().unwrap();
    connection.execute("CREATE TABLE copied (id TEXT PRIMARY KEY)", []).unwrap();
    connection.execute_batch("BEGIN").unwrap();
    let result = super::rows::atomically(&connection, || {
        connection.execute("INSERT INTO copied (id) VALUES ('a1')", []).unwrap();
        connection.execute_batch("RELEASE channel_import_row").unwrap();
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(count(&connection, "SELECT COUNT(*) FROM copied"), 0);
}

#[test]
fn copied_key_cleanup_only_removes_a_key_this_import_wrote() {
    let secrets = Fake::new(&[]);
    secrets.put.borrow_mut().insert("a1".into(), "secret".into());
    assert!(accounts::cleanup_written_key(&secrets, Some(("a1", Zeroizing::new("secret".into()))), false).is_none());
    assert_eq!(secrets.put.borrow().get("a1").map(String::as_str), Some("secret"));

    assert!(accounts::cleanup_written_key(&secrets, Some(("a1", Zeroizing::new("secret".into()))), true).is_none());
    assert!(secrets.put.borrow().get("a1").is_none());

    let failing = Fake { delete_error: true, ..Fake::new(&[]) };
    let error = accounts::cleanup_written_key(&failing, Some(("a1", Zeroizing::new("secret".into()))), true);
    assert_eq!(error.as_deref(), Some("delete failed"));
}

fn plan<'a>(src: &'a Side, dst: &'a Side) -> Plan<'a> {
    Plan { from: "stable", src: src.stores(), dst: dst.stores(), dst_identities_dir: None, now_ms: 1_000 }
}

fn add_account(side: &Side, id: &str, provider: &str, kind: &str, secret_ref: &str) {
    side.store
        .execute(
            "INSERT INTO db_accounts (id, name, provider, kind, secret_ref) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![id, format!("name-{id}"), provider, kind, secret_ref],
        )
        .unwrap();
}

fn add_entry(side: &Side, id: &str, tags: &str, secret: &str) {
    let mut parts = BTreeMap::new();
    parts.insert("value".to_string(), secret.to_string());
    let sealed = seal::seal(&key(1), id, &Parts(parts)).unwrap();
    side.identity
        .execute(
            "INSERT INTO db_vault_entries (id, kind, label, tags, sealed) VALUES (?1, 'login', ?2, ?3, ?4)",
            rusqlite::params![id, format!("label-{id}"), tags, sealed],
        )
        .unwrap();
}

fn count(c: &Connection, sql: &str) -> i64 {
    c.query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn a_vault_filter_names_a_tag_a_kind_an_entry_or_everything() {
    assert_eq!("all".parse(), Ok(VaultFilter::All));
    assert_eq!("tag:test-account".parse(), Ok(VaultFilter::Tag("test-account".into())));
    assert_eq!("kind:api-key".parse(), Ok(VaultFilter::Kind("api-key".into())));
    assert_eq!("id:abc".parse(), Ok(VaultFilter::Id("abc".into())));
    for bad in ["", "tag:", "tag", "name:x", "everything"] {
        assert!(bad.parse::<VaultFilter>().is_err(), "{bad:?}");
    }
}

#[test]
fn only_the_filtered_vault_entries_are_copied_and_they_open_with_the_destinations_key() {
    let (src, dst) = (Side::new(), Side::new());
    add_entry(&src, "e-test", r#"["test-account","google"]"#, "test-secret");
    add_entry(&src, "e-real", r#"["work"]"#, "real-secret");
    let opts = Options { vault: Some(VaultFilter::Tag("test-account".into())), ..Options::default() };
    let report = run(&plan(&src, &dst), &Fake::new(&[]), &opts);
    assert_eq!(report.vault_copied, vec!["label-e-test".to_string()]);
    assert_eq!(count(&dst.identity, "SELECT COUNT(*) FROM db_vault_entries"), 1);
    let sealed: Vec<u8> = dst.identity.query_row("SELECT sealed FROM db_vault_entries WHERE id = 'e-test'", [], |r| r.get(0)).unwrap();
    assert!(seal::open(&key(1), "e-test", &sealed).is_err(), "the copy must not open with the source's key");
    assert_eq!(seal::open(&key(2), "e-test", &sealed).unwrap().get("value"), Some("test-secret"));
    assert_eq!(count(&dst.identity, "SELECT COUNT(*) FROM db_channel_imports WHERE kind = 'vault-entry' AND from_channel = 'stable'"), 1);
}

#[test]
fn a_second_import_adds_what_is_missing_and_overwrites_nothing() {
    let (src, dst) = (Side::new(), Side::new());
    add_entry(&src, "e1", "[]", "first");
    let opts = Options { vault: Some(VaultFilter::All), ..Options::default() };
    run(&plan(&src, &dst), &Fake::new(&[]), &opts);
    dst.identity.execute("UPDATE db_vault_entries SET label = 'renamed here' WHERE id = 'e1'", []).unwrap();
    add_entry(&src, "e2", "[]", "second");
    let again = run(&plan(&src, &dst), &Fake::new(&[]), &opts);
    assert_eq!(again.vault_copied, vec!["label-e2".to_string()]);
    assert_eq!(again.vault_present, 1);
    let label: String = dst.identity.query_row("SELECT label FROM db_vault_entries WHERE id = 'e1'", [], |r| r.get(0)).unwrap();
    assert_eq!(label, "renamed here");
}

#[test]
fn an_api_key_account_copies_its_row_and_its_key() {
    let (src, dst) = (Side::new(), Side::new());
    add_account(&src, "a1", "anthropic", "api_key", r#"{"backend":"keychain","service":"agentmux","account":"acct:a1"}"#);
    let secrets = Fake::new(&[("a1", "sk-test")]);
    let report = run(&plan(&src, &dst), &secrets, &Options { accounts: true, ..Options::default() });
    assert_eq!(report.connections_copied, vec!["anthropic: name-a1".to_string()]);
    assert_eq!(secrets.put.borrow().get("a1").map(String::as_str), Some("sk-test"));
    assert_eq!(count(&dst.store, "SELECT COUNT(*) FROM db_accounts WHERE id = 'a1'"), 1);
}

#[test]
fn an_account_whose_key_cannot_be_read_is_named_and_not_copied() {
    let (src, dst) = (Side::new(), Side::new());
    add_account(&src, "a1", "anthropic", "api_key", r#"{"backend":"keychain","service":"agentmux","account":"acct:a1"}"#);
    let report = run(&plan(&src, &dst), &Fake::new(&[]), &Options { accounts: true, ..Options::default() });
    assert!(report.connections_copied.is_empty());
    assert_eq!(report.connections_unreadable.len(), 1);
    assert_eq!(count(&dst.store, "SELECT COUNT(*) FROM db_accounts"), 0);
}

#[test]
fn a_providers_own_sign_in_is_left_to_sign_in_again_unless_a_copy_is_asked_for() {
    let src_files = tempfile::tempdir().unwrap();
    let login = src_files.path().join("claude");
    std::fs::create_dir_all(&login).unwrap();
    std::fs::write(login.join("credentials.json"), "token-file").unwrap();
    let pointer = serde_json::json!({"backend": "oauth_config_dir", "dir": login}).to_string();
    let (src, dst) = (Side::new(), Side::new());
    add_account(&src, "a1", "claude", "oauth", &pointer);

    let by_default = run(&plan(&src, &dst), &Fake::new(&[]), &Options { accounts: true, ..Options::default() });
    assert_eq!(by_default.connections_sign_in_again, vec!["claude: name-a1".to_string()]);
    assert_eq!(count(&dst.store, "SELECT COUNT(*) FROM db_accounts"), 0);

    let dst_files = tempfile::tempdir().unwrap();
    let mut p = plan(&src, &dst);
    p.dst_identities_dir = Some(dst_files.path().to_path_buf());
    let asked = run(&p, &Fake::new(&[]), &Options { accounts: true, copy_oauth: true, ..Options::default() });
    assert_eq!(asked.connections_copied, vec!["claude: name-a1".to_string()]);
    let copied = dst_files.path().join("a1").join("claude").join("credentials.json");
    assert_eq!(std::fs::read_to_string(copied).unwrap(), "token-file");
    let stored: String = dst.store.query_row("SELECT secret_ref FROM db_accounts WHERE id = 'a1'", [], |r| r.get(0)).unwrap();
    let dir = serde_json::from_str::<serde_json::Value>(&stored).unwrap()["dir"].as_str().unwrap().to_string();
    assert!(std::path::Path::new(&dir).starts_with(dst_files.path()), "the copy points at its own folder: {stored}");
}

#[test]
fn every_provider_the_resolver_calls_oauth_is_a_sign_in_that_is_not_copied_by_default() {
    for p in ["claude", "codex", "gemini", "copilot", "grok", "muse"] {
        assert!(accounts::is_own_sign_in(p), "{p}");
    }
    for p in ["anthropic", "openai", "github", "openrouter"] {
        assert!(!accounts::is_own_sign_in(p), "{p}");
    }
}

#[test]
fn nothing_tied_to_the_cloud_rides_along() {
    let (src, dst) = (Side::new(), Side::new());
    for side in [&src] {
        side.store.execute("INSERT INTO db_muxbus_credentials (agent_id) VALUES ('x')", []).ok();
        side.identity.execute("INSERT INTO db_muxbus_credentials (agent_id) VALUES ('x')", []).ok();
    }
    let all = Options { accounts: true, agents: true, memory: true, vault: Some(VaultFilter::All), ..Options::default() };
    run(&plan(&src, &dst), &Fake::new(&[]), &all);
    for (c, table) in [(&dst.store, "db_muxbus_credentials"), (&dst.identity, "db_muxbus_credentials"), (&dst.store, "db_agent_credentials"), (&dst.identity, "db_agent_credentials")] {
        assert_eq!(count(c, &format!("SELECT COUNT(*) FROM {table}")), 0, "{table}");
    }
}

#[test]
fn an_agent_definition_is_copied_without_its_launch_state_and_its_own_built_ins_stay() {
    let (src, dst) = (Side::new(), Side::new());
    src.objects
        .execute_batch(
            "INSERT INTO db_agents (id, name, provider, session_id, status, agent_bus_id, started_at) VALUES ('ag1', 'Mine', 'claude', 's1', 'running', 'bus-1', 99);
             INSERT INTO db_agents (id, name, provider, is_seeded) VALUES ('seed1', 'Built in', 'claude', 1);",
        )
        .unwrap();
    let report = run(&plan(&src, &dst), &Fake::new(&[]), &Options { agents: true, ..Options::default() });
    assert_eq!(report.agents_copied, vec!["Mine".to_string()]);
    assert_eq!(count(&dst.objects, "SELECT COUNT(*) FROM db_agents WHERE id = 'seed1'"), 0);
    let (session, status, bus, started): (String, String, String, i64) = dst
        .objects
        .query_row("SELECT session_id, status, agent_bus_id, started_at FROM db_agents WHERE id = 'ag1'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap();
    assert_eq!((session.as_str(), status.as_str(), bus.as_str(), started), ("", "", "", 0));
}

/// An imported agent has the original's id, and so the name of the original's container and volumes: whatever removes them
/// must be able to tell the copy, and leave them alone.
#[test]
fn an_imported_agent_is_told_from_one_made_in_this_channel() {
    let (src, dst) = (Side::new(), Side::new());
    src.objects.execute_batch("INSERT INTO db_agents (id, name, provider) VALUES ('ag1', 'Theirs', 'claude');").unwrap();
    dst.objects.execute_batch("INSERT INTO db_agents (id, name, provider) VALUES ('own1', 'Own', 'claude');").unwrap();
    assert!(!agent_was_imported(&dst.objects, "own1"), "no import ever ran here");
    run(&plan(&src, &dst), &Fake::new(&[]), &Options { agents: true, ..Options::default() });
    assert!(agent_was_imported(&dst.objects, "ag1"));
    assert!(!agent_was_imported(&dst.objects, "own1"));
    assert!(!agent_was_imported(&src.objects, "ag1"), "the original is its own channel's");
}

#[test]
fn global_memory_copies_with_its_versions_and_a_system_entry_does_not() {
    let (src, dst) = (Side::new(), Side::new());
    src.store
        .execute_batch(
            "INSERT INTO db_bundles (id, name, is_global, is_system) VALUES ('m1', 'Rules', 1, 0), ('m2', 'Built in', 1, 1), ('m3', 'Per agent', 0, 0);",
        )
        .unwrap();
    let report = run(&plan(&src, &dst), &Fake::new(&[]), &Options { memory: true, ..Options::default() });
    assert_eq!(report.memory_copied, 1);
    assert_eq!(count(&dst.store, "SELECT COUNT(*) FROM db_bundles WHERE id = 'm1'"), 1);
    assert_eq!(count(&dst.store, "SELECT COUNT(*) FROM db_bundles WHERE id IN ('m2', 'm3')"), 0);
}

#[test]
fn a_dry_run_reports_what_it_would_copy_and_writes_nothing() {
    let (src, dst) = (Side::new(), Side::new());
    add_entry(&src, "e1", "[]", "s");
    add_account(&src, "a1", "anthropic", "api_key", r#"{"backend":"keychain","service":"agentmux","account":"acct:a1"}"#);
    let secrets = Fake::new(&[("a1", "sk")]);
    let opts = Options { accounts: true, vault: Some(VaultFilter::All), dry_run: true, ..Options::default() };
    let report = run(&plan(&src, &dst), &secrets, &opts);
    assert_eq!((report.connections_copied.len(), report.vault_copied.len()), (1, 1));
    assert!(secrets.put.borrow().is_empty());
    assert_eq!(count(&dst.store, "SELECT COUNT(*) FROM db_accounts"), 0);
    assert_eq!(count(&dst.identity, "SELECT COUNT(*) FROM db_vault_entries"), 0);
}

#[test]
fn a_source_is_found_in_the_shared_folder_for_stable_and_in_its_own_state_for_another_channel() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    std::fs::create_dir_all(h.join("shared")).unwrap();
    std::fs::write(h.join("shared").join("identity-store.db"), "").unwrap();
    let stable = locate::locate_source(h, "stable").unwrap();
    assert_eq!(stable.identity, Some(h.join("shared").join("identity-store.db")));

    let state = h.join("channels").join("local-x-1").join("state");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(state.join("store.db"), "").unwrap();
    let local = locate::locate_source(h, "local-x-1").unwrap();
    assert_eq!(local.store, Some(state.join("store.db")));
    assert_eq!(local.identity, None);

    let dev = h.join("dev").join("my-branch").join("c1").join("state");
    std::fs::create_dir_all(&dev).unwrap();
    std::fs::write(dev.join("store.db"), "").unwrap();
    assert_eq!(locate::locate_source(h, "dev-my-branch-c1").unwrap().store, Some(dev.join("store.db")));

    for bad in ["", "..", "a/b", "a\\b", "no-such-channel"] {
        assert!(locate::locate_source(h, bad).is_err(), "{bad:?}");
    }
}

#[test]
fn sign_in_files_made_for_an_account_that_did_not_go_in_are_removed() {
    let src_files = tempfile::tempdir().unwrap();
    let login = src_files.path().join("claude");
    std::fs::create_dir_all(&login).unwrap();
    std::fs::write(login.join("credentials.json"), "token-file").unwrap();
    let pointer = serde_json::json!({"backend": "oauth_config_dir", "dir": login}).to_string();
    let (src, dst) = (Side::new(), Side::new());
    add_account(&src, "a1", "claude", "oauth", &pointer);
    dst.store.execute_batch("CREATE TRIGGER refuse BEFORE INSERT ON db_accounts BEGIN SELECT RAISE(ABORT, 'refused'); END").unwrap();
    let dst_files = tempfile::tempdir().unwrap();
    let mut p = plan(&src, &dst);
    p.dst_identities_dir = Some(dst_files.path().to_path_buf());
    let report = run(&p, &Fake::new(&[]), &Options { accounts: true, copy_oauth: true, ..Options::default() });
    assert!(report.connections_copied.is_empty());
    assert_eq!(report.connections_unreadable.len(), 1);
    assert!(!dst_files.path().join("a1").join("claude").exists(), "the copied sign-in files must not stay behind");
}

#[test]
fn an_account_that_points_outside_the_channel_copies_as_its_row_alone() {
    let (src, dst) = (Side::new(), Side::new());
    add_account(&src, "a1", "aws", "env_ref", r#"{"backend":"env","env_var":"SOME_TOKEN"}"#);
    let secrets = Fake::new(&[]);
    let report = run(&plan(&src, &dst), &secrets, &Options { accounts: true, ..Options::default() });
    assert_eq!(report.connections_copied, vec!["aws: name-a1".to_string()]);
    assert!(secrets.put.borrow().is_empty());
}

#[test]
fn an_account_whose_vault_entry_is_in_neither_channel_is_named_and_not_copied() {
    let (src, dst) = (Side::new(), Side::new());
    add_account(&src, "a1", "anthropic", "api_key", r#"{"backend":"vault","entry":"missing-entry"}"#);
    let report = run(&plan(&src, &dst), &Fake::new(&[]), &Options { accounts: true, ..Options::default() });
    assert!(report.connections_copied.is_empty());
    assert_eq!(report.connections_unreadable.len(), 1);
    assert_eq!(count(&dst.store, "SELECT COUNT(*) FROM db_accounts"), 0);
}

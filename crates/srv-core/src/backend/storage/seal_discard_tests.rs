// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::path::Path;

use rusqlite::{params, Connection};
use zeroize::Zeroizing;

use super::*;

const PANE: &str = super::super::block_env_seal::PREFIX;
const ENVELOPE: &str = super::super::env_seal::ENVELOPE_PREFIX;

fn db(home: &Path, relative: &str, schema: &str) -> Connection {
    let file = home.join(relative);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let conn = Connection::open(file).unwrap();
    conn.execute_batch(schema).unwrap();
    conn
}

fn count(home: &Path, relative: &str, sql: &str) -> i64 {
    Connection::open(home.join(relative)).unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
}

const IDENTITY: &str = "shared/identity-store.db";
const OBJECTS: &str = "channels/stable/data/db/objects.db";
const WAN: &str = "channels/stable/wan-identity/wan.db";
const DEFINITION: &str = "shared/agents/definitions/a1.json";

/// A home with one of everything sealed, a Vault entry and an earlier value of it, and some plain rows.
pub(crate) fn sealed_home() -> (tempfile::TempDir, ProbePaths) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    db(
        home,
        IDENTITY,
        "CREATE TABLE db_vault_entries (id TEXT PRIMARY KEY, sealed BLOB NOT NULL);
         CREATE TABLE db_vault_versions (entry_id TEXT, sealed BLOB NOT NULL);
         CREATE TABLE db_connector_tokens (account_id TEXT PRIMARY KEY, sealed BLOB NOT NULL);
         CREATE TABLE db_host_lan_keys (kind TEXT, subject TEXT, sealed BLOB NOT NULL);
         CREATE TABLE db_sealed_signins (provider TEXT, account_id TEXT, role TEXT, sealed BLOB NOT NULL);
         INSERT INTO db_vault_entries VALUES ('e1', x'0102');
         INSERT INTO db_vault_versions VALUES ('e1', x'0103');
         INSERT INTO db_connector_tokens VALUES ('acct', x'0201');
         INSERT INTO db_host_lan_keys VALUES ('agent', 'a1', x'0301');
         INSERT INTO db_host_lan_keys VALUES ('agent', 'plain', x'');
         INSERT INTO db_sealed_signins VALUES ('p', 'acct', 'r', x'0401');",
    );
    let objects = db(
        home,
        OBJECTS,
        "CREATE TABLE db_agent_lan_keys (agent_id TEXT PRIMARY KEY, private_key TEXT, sealed BLOB NOT NULL);
         CREATE TABLE db_agent_tokens (agent_id TEXT PRIMARY KEY, token TEXT, sealed BLOB NOT NULL);
         CREATE TABLE db_agent_content (agent_id TEXT, content_type TEXT, content TEXT);
         CREATE TABLE db_block (oid TEXT PRIMARY KEY, data BLOB);
         INSERT INTO db_agent_lan_keys VALUES ('a1', '', x'0501');
         INSERT INTO db_agent_lan_keys VALUES ('plain', 'k', x'');
         INSERT INTO db_agent_tokens VALUES ('a1', '', x'0601');",
    );
    for (agent, content) in [("a1", format!("{ENVELOPE}abc")), ("plain", "A=1".to_string())] {
        objects
            .execute(
                "INSERT INTO db_agent_content VALUES (?1, ?2, ?3)",
                params![agent, agent_env::CONTENT_TYPE, content],
            )
            .unwrap();
    }
    let block = serde_json::json!({ "meta": { "cmd:env": { "SEALED": format!("{PANE}xyz"), "PLAIN": "1" }, "view": "term" } });
    objects
        .execute("INSERT INTO db_block VALUES ('b1', ?1)", params![serde_json::to_vec(&block).unwrap()])
        .unwrap();
    db(
        home,
        WAN,
        "CREATE TABLE wan_instance (singleton INTEGER PRIMARY KEY, private_key TEXT, sealed BLOB NOT NULL);
         INSERT INTO wan_instance VALUES (1, '', x'0701');",
    );
    let definition = home.join(DEFINITION);
    std::fs::create_dir_all(definition.parent().unwrap()).unwrap();
    let record = serde_json::json!({ "data": { "id": "a1", "name": "One", "content": [
        { "content_type": agent_env::CONTENT_TYPE, "content": format!("{ENVELOPE}def") },
        { "content_type": "other", "content": "stays" },
    ] } });
    std::fs::write(&definition, serde_json::to_vec(&record).unwrap()).unwrap();
    let paths = ProbePaths { home_dir: Some(home.to_path_buf()), shared_dir: None, extra: Vec::new() };
    (dir, paths)
}

fn found(paths: &ProbePaths) -> Vec<Item> {
    let home = paths.home_dir.clone().unwrap();
    let mut items = find(paths, None).unwrap();
    items.retain(|i| i.file.starts_with(&home));
    items
}

#[test]
fn everything_sealed_but_the_vaults_own_entries_is_listed() {
    let (_dir, paths) = sealed_home();
    let items = found(&paths);
    let counts = counts(&items);
    assert_eq!(counts.get(&What::Connector), Some(&1));
    assert_eq!(counts.get(&What::SigningKey), Some(&3), "host LAN, agent LAN and wan.db");
    assert_eq!(counts.get(&What::AgentToken), Some(&1));
    assert_eq!(counts.get(&What::AgentEnvironment), Some(&2), "the database's and the definition's");
    assert_eq!(counts.get(&What::PaneEnvironment), Some(&1));
    assert_eq!(counts.get(&What::SignIn), Some(&1));
    assert!(items.iter().all(|i| !i.sealed.is_empty()));
    assert!(!items.iter().any(|i| i.table == Some("db_vault_entries") || i.table == Some("db_vault_versions")));
}

#[test]
fn discarding_removes_the_sealed_rows_and_nothing_else() {
    let (dir, paths) = sealed_home();
    let home = dir.path();
    discard(&found(&paths)).unwrap();
    assert!(found(&paths).is_empty(), "nothing sealed is left to discard");

    assert_eq!(count(home, IDENTITY, "SELECT COUNT(*) FROM db_vault_entries"), 1);
    assert_eq!(count(home, IDENTITY, "SELECT COUNT(*) FROM db_vault_versions"), 1);
    assert_eq!(count(home, IDENTITY, "SELECT COUNT(*) FROM db_host_lan_keys"), 1, "the plain row stays");
    assert_eq!(count(home, OBJECTS, "SELECT COUNT(*) FROM db_agent_lan_keys"), 1);
    assert_eq!(count(home, OBJECTS, "SELECT COUNT(*) FROM db_agent_content"), 1);
    assert_eq!(count(home, OBJECTS, "SELECT COUNT(*) FROM db_agent_tokens"), 0);
    assert_eq!(count(home, WAN, "SELECT COUNT(*) FROM wan_instance"), 0);

    let data: Vec<u8> = Connection::open(home.join(OBJECTS))
        .unwrap()
        .query_row("SELECT data FROM db_block WHERE oid = 'b1'", [], |r| r.get(0))
        .unwrap();
    let block: Value = serde_json::from_slice(&data).unwrap();
    assert_eq!(block["meta"]["cmd:env"], serde_json::json!({ "PLAIN": "1" }));
    assert_eq!(block["meta"]["view"], "term");

    let record: Value = serde_json::from_slice(&std::fs::read(home.join(DEFINITION)).unwrap()).unwrap();
    assert_eq!(record["data"]["name"], "One");
    assert_eq!(record["data"]["content"], serde_json::json!([{ "content_type": "other", "content": "stays" }]));
}

/// With the tables as the app makes them.
#[test]
fn a_reset_takes_the_invitations_sealed_with_a_lost_key_and_the_check_passes_after_it() {
    use crate::backend::storage::contact_lobby::NewInvitation;
    use crate::backend::storage::seal_probe::probe_connection;
    use crate::backend::storage::store::Store;

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(IDENTITY);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let store = Store::open_identity_store(&file).unwrap();
    let (lost, new) = (Zeroizing::new([1u8; 32]), Zeroizing::new([2u8; 32]));
    let invitation = NewInvitation { label: "For a friend", scope: &["a1".to_string()], ceiling: "info", expires_at: i64::MAX };
    store.contact_invitation_create(&lost, &invitation).unwrap();
    let conn = Connection::open(&file).unwrap();
    assert!(!probe_connection(&conn, &new).unwrap().passed(), "sealed with the lost key");

    let paths = ProbePaths { home_dir: Some(dir.path().to_path_buf()), shared_dir: None, extra: Vec::new() };
    let items = found(&paths);
    assert_eq!(counts(&items).get(&What::Invitation), Some(&1));
    discard(&items).unwrap();
    assert!(probe_connection(&conn, &new).unwrap().passed(), "nothing sealed with the lost key is left");
}

#[test]
fn a_database_that_cannot_be_read_stops_the_listing() {
    let (dir, paths) = sealed_home();
    std::fs::write(dir.path().join(OBJECTS), b"not a database, and longer than a header would be").unwrap();
    assert!(find(&paths, None).is_err());
}

#[test]
fn a_definition_that_cannot_be_read_stops_the_listing() {
    let (dir, paths) = sealed_home();
    std::fs::write(dir.path().join(DEFINITION).with_file_name("a2.json"), b"{ half").unwrap();
    let refused = find(&paths, None).unwrap_err();
    assert!(refused.contains("a2.json"), "{refused}");
}

#[test]
fn only_the_secret_files_folder_passed_in_is_listed() {
    let (dir, paths) = sealed_home();
    let secrets = dir.path().join("secrets");
    std::fs::create_dir_all(&secrets).unwrap();
    let mut sealed = crate::identity::secret_sealing::VAULT_MARKER.to_vec();
    sealed.extend_from_slice(b"x");
    std::fs::write(secrets.join("a".repeat(64)), &sealed).unwrap();
    std::fs::write(secrets.join("b".repeat(64)), b"plain").unwrap();
    let items = find(&paths, Some(&secrets)).unwrap();
    assert_eq!(counts(&items).get(&What::StoredSecret), Some(&1));
    assert!(found(&paths).iter().all(|i| i.what != What::StoredSecret));
}

#[test]
fn a_reset_reaches_only_what_this_channels_key_sealed() {
    let (dir, paths) = sealed_home();
    let home = dir.path();
    let theirs = "CREATE TABLE db_connector_tokens (account_id TEXT PRIMARY KEY, sealed BLOB NOT NULL);
                  INSERT INTO db_connector_tokens VALUES ('theirs', x'0202');";
    db(home, "channels/nightly/state/identity-store.db", theirs);
    db(
        home,
        "channels/nightly/data/db/objects.db",
        "CREATE TABLE db_agent_tokens (agent_id TEXT PRIMARY KEY, token TEXT, sealed BLOB NOT NULL);
         INSERT INTO db_agent_tokens VALUES ('n1', '', x'0602');",
    );
    let nightly = home.join("channels/nightly");

    // `stable` has its own key: nothing of nightly's is reached.
    let scope = crate::backend::storage::seal_probe::of_channel(paths.clone(), "stable", Some(&home.join("channels/stable")));
    let items = find(&scope, None).unwrap();
    assert!(items.iter().all(|i| !i.file.starts_with(&nightly)), "{items:?}");
    assert_eq!(counts(&items).get(&What::Connector), Some(&1));
    assert_eq!(counts(&items).get(&What::AgentToken), Some(&1));
    assert_eq!(counts(&items).get(&What::SigningKey), Some(&3));
    assert_eq!(counts(&items).get(&What::AgentEnvironment), Some(&2));

    // Nightly reaches its own folder and nothing of `stable`'s, whether or not it was told where its state is.
    for state in [Some(nightly.join("state")), Some(home.join("shared"))] {
        let own_state = state == Some(nightly.join("state"));
        let paths = ProbePaths { shared_dir: state, ..paths.clone() };
        let scope = crate::backend::storage::seal_probe::of_channel(paths, "nightly", Some(&nightly));
        let items = find(&scope, None).unwrap();
        assert!(items.iter().all(|i| i.file.starts_with(&nightly)), "{items:?}");
        assert_eq!(items.len(), if own_state { 2 } else { 1 });
    }
}

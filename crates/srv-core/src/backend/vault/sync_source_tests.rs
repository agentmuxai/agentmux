// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Vault's adapter built over the layer's own connection (`VaultSource`): a rotation waiting in the store is seen
//! through the same connection a step of a round holds, and the answer is the adapter's own. Every value is invented.

use super::*;
use crate::backend::storage::store::Store;
use crate::backend::storage::vault::{VaultInfoRow, VaultRow};
use crate::backend::storage::vault_versions::VaultVersionRow;
use crate::backend::user_sync::adapter::AdapterSource;
use crate::backend::user_sync::log;
use crate::backend::vault::sync_seal::Version;

const NOW: i64 = 1_800_000_000_000;
const LINK: &str = "e-0123456789abcdef0123456789abcdef";

fn store() -> Store {
    let store = Store::open_in_memory().unwrap();
    store.apply_identity_schema_for_tests().unwrap();
    log::init(&store.conn().lock().unwrap()).unwrap();
    store.vault_add(&VaultInfoRow { id: "vault-1".into(), name: "Work".into(), agents: "all".into(), agent_ids: "[]".into(), position: 1, created_at: 1 }).ok();
    let row = VaultRow {
        id: "entry-1".into(),
        kind: "api-key".into(),
        label: "Invoice provider key".into(),
        fields: "{}".into(),
        tags: "[]".into(),
        sealed: vec![1, 2, 3],
        created_at: 1,
        updated_at: 1,
        last_used_at: 0,
        vault_id: "vault-1".into(),
    };
    store.vault_insert(&row).unwrap();
    store.vault_links_set("entry-1", Some(LINK), &[]).unwrap();
    store
}

fn waiting_rotation(store: &Store) {
    let v = VaultVersionRow { seq: 0, entry_id: "entry-1".into(), entry_created_at: 1, sealed: vec![9], replaced_at: NOW, replaced_by: "you".into(), how: "rotated".into(), state: PENDING.into() };
    store.vault_version_add(&v).unwrap();
}

fn header(record: &str, wall_ms: i64, base: Option<i64>) -> Header {
    let version = |wall_ms| Version { wall_ms, counter: 0, machine: "a".into() };
    Header { collection: "vault-1".into(), record: record.into(), version: version(wall_ms), base: base.map(version), origin: "a".into(), seq: 1, epoch: 0, tombstone: false, size: 0 }
}

#[test]
fn an_entry_is_rotating_only_while_a_version_of_it_waits_to_be_confirmed() {
    let store = store();
    assert!(!SqlRotations(&store.conn().lock().unwrap()).rotating(LINK), "nothing waits");
    waiting_rotation(&store);
    let conn = store.conn().lock().unwrap();
    assert!(SqlRotations(&conn).rotating(LINK), "a record is found by the link id its entry has");
    assert!(!SqlRotations(&conn).rotating("e-ffffffffffffffffffffffffffffffff"), "another entry is not rotating");
}

#[test]
fn a_read_that_fails_counts_as_rotating_so_nothing_is_written_over_an_unknown_state() {
    let bare = Connection::open_in_memory().unwrap();
    assert!(SqlRotations(&bare).rotating(LINK));
}

#[test]
fn the_source_builds_the_adapter_over_the_connection_it_is_given_and_sees_the_rotation_there() {
    let store = store();
    let source: &dyn AdapterSource = &VaultSource;
    let local = header(LINK, NOW, None);
    let follows_on = header(LINK, NOW + 10, Some(NOW));
    {
        let conn = store.conn().lock().unwrap();
        assert_eq!(source.using(&conn, |a| a.merge(Some(&local), &follows_on)), Merge::Applied, "an edit on top of what is here is taken");
    }
    waiting_rotation(&store);
    let conn = store.conn().lock().unwrap();
    assert_eq!(
        source.using(&conn, |a| a.merge(Some(&local), &follows_on)),
        Merge::Conflict { current: Side::Local },
        "while a rotation waits, the entry stays as it is and the other side is kept"
    );
}

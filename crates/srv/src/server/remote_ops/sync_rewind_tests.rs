// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A Vault that stays for AgentMux Cloud after syncing on the network was stopped, looked at as a new run looks at it.
//! Every value is invented.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use super::*;
use crate::backend::storage::vault::{VaultInfoRow, VaultRow};
use crate::backend::user_sync::members::{Change, Subject};
use crate::backend::user_sync::ops;
use crate::backend::user_sync::within::Identity;
use crate::backend::vault::seal::{self, Parts};
use crate::backend::vault::sharing;
use crate::backend::vault::sharing_stop;
use crate::backend::vault::sync_pass;
use crate::backend::vault::sync_record::Known;

const VAULT: &str = "vault-aaaaaaaaaaaa";

/// The marks as a store outside the data folder keeps them.
#[derive(Default)]
struct Kept(Mutex<BTreeMap<String, u64>>);

impl MarkStore for Kept {
    fn read(&self) -> Option<BTreeMap<String, u64>> {
        Some(self.0.lock().unwrap().clone())
    }

    fn write(&self, marks: &BTreeMap<String, u64>) -> bool {
        *self.0.lock().unwrap() = marks.clone();
        true
    }
}

fn add_entry(store: &Store, id: &str) {
    let parts = Parts(BTreeMap::from([("value".to_string(), "made-up-value".to_string())]));
    let row = VaultRow {
        id: id.into(),
        kind: "api-key".into(),
        label: id.into(),
        fields: "{}".into(),
        tags: "[]".into(),
        sealed: seal::seal(&seal::cached().unwrap(), id, &parts).unwrap(),
        created_at: 1,
        updated_at: 1,
        last_used_at: 0,
        vault_id: VAULT.into(),
    };
    store.vault_insert(&row).unwrap();
}

#[test]
fn an_unserved_vault_is_written_after_a_restart_once_its_cloud_copy_is_read() {
    seal::use_test_key();
    let key = seal::cached().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let wan = WanIdentityStore::open(&dir.path().join("wan.db")).unwrap();
    let me = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).unwrap();
    let id = Identity { instance_id: &me.instance_id, public_key: me.public_key, private_key: me.private_key };
    let store = Store::open_in_memory().unwrap();
    store.apply_identity_schema_for_tests().unwrap();
    store.vault_add(&VaultInfoRow { id: VAULT.into(), name: "Work".into(), agents: "all".into(), agent_ids: "[]".into(), position: 1, created_at: 1 }).unwrap();
    add_entry(&store, "entry-1");
    let now = agentmux_common::time::now_ms();

    let collection = sync_ops::with_ctx(&store, &wan, true, |ctx| sharing::turn_on_lan(ctx, VAULT, "a")).unwrap().unwrap();
    let other = Subject::machine(&[9u8; 32], &crate::backend::jekt_seal::box_public(&[9u8; 32]).unwrap(), "b").unwrap();
    sync_ops::with_ctx(&store, &wan, true, |ctx| ops::change(ctx, &collection, Change::Add { member: other })).unwrap().unwrap();
    sync_pass::run(&store, &id, &key, &Known(&[]), now, true, None).unwrap();
    let mine = || log::vector(&store.conn().lock().unwrap(), &collection).unwrap().get(&me.instance_id).copied().unwrap_or(0);
    let before = mine();
    assert!(before > 0, "the first entry is in the log");

    served::set_cloud(&store.conn().lock().unwrap(), &collection, true).unwrap();
    sharing_stop::stop(&store, &id, Some(&key), &Known(&[]), VAULT, now + 1, true).unwrap();
    add_entry(&store, "entry-2");

    // A new run: no round has finished, and the mark is what was kept before.
    let kept = Kept::default();
    kept.write(&BTreeMap::from([(collection.clone(), before)]));
    let mut marks = Marks::load(&kept);
    let none = BTreeSet::new();
    let read = BTreeSet::from([collection.clone()]);
    let clean = |marks: &mut Marks, read: &BTreeSet<String>| look_in(&store, &wan, marks, &none, &none, read).unwrap().into_iter().collect::<BTreeSet<String>>();
    assert!(!clean(&mut marks, &none).contains(&collection), "not before the cloud copy is read");
    let now_clean = clean(&mut marks, &read);
    assert!(now_clean.contains(&collection));
    sync_pass::run(&store, &id, &key, &Known(&[]), now + 2, true, Some(&now_clean)).unwrap();
    assert!(mine() > before, "the edit is in the log");

    // Served again, only a round with a machine counts.
    sync_ops::with_ctx(&store, &wan, true, |ctx| sharing::turn_on_lan(ctx, VAULT, "a")).unwrap().unwrap();
    assert!(!clean(&mut marks, &read).contains(&collection));
}

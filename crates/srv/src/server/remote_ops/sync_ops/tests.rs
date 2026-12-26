// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The sync ops as the transport serves them: nothing for a caller without a certificate, for a stranger or while
// another install holds the computer's lock; a member reads and writes its collections; and the ops are write ops
// with limits of their own.

use serde_json::json;

use super::super::{lookup, RemoteCaller, Verification};
use super::*;
use crate::backend::user_sync::hlc::{Clock, Version};
use crate::backend::user_sync::members::{Change, Policy, Subject, RULES};
use crate::backend::user_sync::record::{Header, Record};
use crate::backend::user_sync::keys::{self, SqlKeys, StoreKeys};
use crate::backend::user_sync::lock::{self, Lock, LEASE_MS};
use crate::backend::user_sync::{chain_store, log, served};
use crate::server::tests::test_state;

const C: &str = "board.t";

/// A state whose install has an identity of its own, as a running one does.
fn with_identity() -> AppState {
    let state = test_state();
    let dir = Box::leak(Box::new(tempfile::tempdir().unwrap()));
    let wan = std::sync::Arc::new(wan_identity::WanIdentityStore::open(&dir.path().join("wan.db")).unwrap());
    wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).unwrap();
    state.mstore.set_wan_identity(wan);
    // These tests are about the ops; Vault sync is on in them unless a test turns it off, and the Vault key has been read.
    set_vault_sync(&state, true);
    crate::backend::vault::seal::use_test_key();
    state
}

fn set_vault_sync(state: &AppState, on: bool) {
    let mut settings = state.config_watcher.get_settings();
    settings.network_vault_sync = on;
    state.config_watcher.update_settings(settings);
}

fn caller(instance: &str) -> RemoteCaller {
    RemoteCaller {
        agent_uid: "uid-claimed".into(),
        slug: "loap".into(),
        machine: "charlie".into(),
        instance_id: instance.into(),
        install_trusted: true,
        verification: Verification::Lan,
        reason: "sync".into(),
    }
}

struct Peer {
    private: [u8; 32],
    subject: Subject,
}

fn peer() -> Peer {
    let private = [9u8; 32];
    let subject = Subject::machine(&private, &crate::backend::jekt_seal::box_public(&private).unwrap(), "label").unwrap();
    Peer { private, subject }
}

fn me(state: &AppState) -> crate::backend::storage::wan_identity::WanInstance {
    let wan = state.mstore.wan_identity().or_else(wan_identity::global).unwrap();
    wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).unwrap()
}

/// This install founds a collection of `kind` and adds the peer to it, as the store would hold it.
fn collection_with_peer(state: &AppState, kind: &str, peer: &Peer) {
    collection_in(&state.id_store, state, kind, peer);
}

/// The same, in the store `store` (the Vault's collections live in the identity store, not the shared one).
fn collection_in(store: &Store, state: &AppState, kind: &str, peer: &Peer) {
    let inst = me(state);
    let conn = store.conn().lock().unwrap();
    log::init(&conn).unwrap();
    let mut chains = std::collections::BTreeMap::new();
    let mine = Subject::machine(&inst.private_key, &crate::backend::jekt_seal::box_public(&inst.private_key).unwrap(), "me").unwrap();
    let store = SqlKeys(&conn);
    let keys = StoreKeys { store: &store, wan_public: inst.public_key, wan_seed: inst.private_key };
    ops::found(&conn, &mut chains, &keys, C, kind, &mine, &inst.private_key, Policy::Approve, agentmux_common::time::now_ms()).unwrap();
    let chain = chains.get_mut(C).unwrap();
    let add = chain.next(&inst.private_key, C, &inst.instance_id, Change::Add { member: peer.subject.clone() }).unwrap();
    chain.take(C, &inst.instance_id, add).unwrap();
    chain_store::save(&conn, C, chain).unwrap();
}

fn write_here(state: &AppState, record: &str, body: &str) {
    let inst = me(state);
    let conn = state.id_store.conn().lock().unwrap();
    let mut clock = Clock::new(&inst.instance_id);
    let mut signer = log::Signer { machine: &inst.instance_id, private: &inst.private_key, clock: &mut clock };
    log::append_local(&conn, &mut signer, C, record, body.as_bytes().to_vec(), false, agentmux_common::time::now_ms()).unwrap();
}

fn from_peer(peer: &Peer, record: &str, seq: u64, body: &str) -> Record {
    let origin = peer.subject.id.clone();
    let header = Header {
        collection: C.into(),
        record: record.into(),
        version: Version { wall_ms: agentmux_common::time::now_ms(), counter: 0, machine: origin.clone() },
        base: None,
        origin,
        seq,
        epoch: 0,
        tombstone: false,
        size: body.len() as u64,
    };
    Record::sign(&peer.private, header, body.as_bytes().to_vec()).unwrap()
}

fn code(r: RemoteResult) -> &'static str {
    r.unwrap_err().code
}

#[tokio::test]
async fn a_caller_with_no_certificate_is_not_answered() {
    let state = with_identity();
    let ask = json!({ "collection": C, "vector": {}, "limit": 10 });
    assert_eq!(code(pull(&state, &caller(""), ask).await), "needs_certificate");
}

#[tokio::test]
async fn a_caller_that_is_not_a_member_is_refused_alike_for_a_collection_that_exists_and_one_that_does_not() {
    let state = with_identity();
    collection_with_peer(&state, "kanban", &peer());
    let ask = |c: &str| json!({ "collection": c, "vector": {}, "limit": 10 });
    assert_eq!(code(pull(&state, &caller("stranger"), ask(C)).await), "not_member");
    assert_eq!(code(pull(&state, &caller("stranger"), ask("board.none")).await), "not_member");
    let held = hello(&state, &caller("stranger"), json!({ "collections": [C], "rules": RULES })).await.unwrap();
    assert_eq!(held["held"], json!([]));
}

#[tokio::test]
async fn a_caller_that_settles_the_member_list_by_other_rules_is_told_nothing() {
    let state = with_identity();
    let p = peer();
    collection_with_peer(&state, "kanban", &p);
    let ask = json!({ "collections": [C] });
    assert_eq!(code(hello(&state, &caller(&p.subject.id), ask).await), "other_rules");
}

#[tokio::test]
async fn a_member_reads_what_this_install_holds_and_writes_its_own_records() {
    let state = with_identity();
    let p = peer();
    collection_with_peer(&state, "kanban", &p);
    write_here(&state, "card.1", "one");
    let who = caller(&p.subject.id);
    let held = hello(&state, &who, json!({ "collections": [C], "rules": RULES })).await.unwrap();
    assert_eq!(held["held"][0]["collection"], C);
    assert_eq!(held["held"][0]["n"], 2);
    let pulled = pull(&state, &who, json!({ "collection": C, "vector": {}, "limit": 10 })).await.unwrap();
    assert_eq!(pulled["records"].as_array().unwrap().len(), 1);
    assert_eq!(pulled["more"], false);

    let rec = from_peer(&p, "card.2", 1, "two");
    let pushed = push(&state, &who, json!({ "collection": C, "records": [rec] })).await.unwrap();
    assert_eq!(pushed["results"][0], json!({ "Ok": "Applied" }));
    let again = pull(&state, &who, json!({ "collection": C, "vector": { p.subject.id.clone(): 1 }, "limit": 10 })).await.unwrap();
    assert_eq!(again["records"].as_array().unwrap().len(), 1, "only this install's own record is lacking on the peer");
    let entries = members(&state, &who, json!({ "collection": C, "have_n": 0, "offered": [] })).await.unwrap();
    assert_eq!(entries["entries"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn nothing_is_answered_while_another_install_holds_the_computers_lock() {
    let state = with_identity();
    let p = peer();
    collection_with_peer(&state, "kanban", &p);
    {
        let conn = state.id_store.conn().lock().unwrap();
        let taken = lock::acquire(&conn, "another-install", agentmux_common::time::now_ms(), LEASE_MS).unwrap();
        assert!(matches!(taken, Lock::Held { .. }));
    }
    let ask = json!({ "collection": C, "vector": {}, "limit": 10 });
    assert_eq!(code(pull(&state, &caller(&p.subject.id), ask).await), "not_active");
}

#[tokio::test]
async fn a_push_for_a_kind_this_build_does_not_merge_is_refused() {
    let state = with_identity();
    let p = peer();
    collection_with_peer(&state, "notes", &p);
    let rec = from_peer(&p, "note.1", 1, "x");
    assert_eq!(code(push(&state, &caller(&p.subject.id), json!({ "collection": C, "records": [rec] })).await), "bad_request");
}

#[tokio::test]
async fn a_push_for_a_vault_is_merged_by_the_vaults_adapter_over_the_store_the_step_holds() {
    let state = with_identity();
    let p = peer();
    collection_with_peer(&state, "vault", &p);
    let who = caller(&p.subject.id);
    let rec = from_peer(&p, "e-0123456789abcdef0123456789abcdef", 1, "x");
    let pushed = push(&state, &who, json!({ "collection": C, "records": [rec] })).await.unwrap();
    assert_eq!(pushed["results"][0], json!({ "Ok": "Applied" }), "the Vault's adapter took a first version of an entry");
}

#[tokio::test]
async fn a_push_from_a_stranger_is_refused_alike_whatever_the_collections_kind() {
    let state = with_identity();
    let p = peer();
    collection_with_peer(&state, "vault", &p);
    let rec = from_peer(&p, "secret.1", 1, "x");
    // The kind is not looked at before membership: a stranger gets what it gets for a collection that does not exist.
    assert_eq!(code(push(&state, &caller("stranger"), json!({ "collection": C, "records": [rec] })).await), "not_member");
}

#[tokio::test]
async fn a_push_is_not_answered_while_another_install_holds_the_lock_whatever_the_collections_kind() {
    let state = with_identity();
    let p = peer();
    collection_with_peer(&state, "vault", &p);
    {
        let conn = state.id_store.conn().lock().unwrap();
        let taken = lock::acquire(&conn, "another-install", agentmux_common::time::now_ms(), LEASE_MS).unwrap();
        assert!(matches!(taken, Lock::Held { .. }));
    }
    let rec = from_peer(&p, "secret.1", 1, "x");
    assert_eq!(code(push(&state, &caller(&p.subject.id), json!({ "collection": C, "records": [rec] })).await), "not_active");
}

#[tokio::test]
async fn a_member_is_given_the_collections_keys_sealed_to_it_and_nobody_else_is() {
    let state = with_identity();
    let p = peer();
    collection_with_peer(&state, "kanban", &p);
    let public = ed25519_dalek::SigningKey::from_bytes(&p.private).verifying_key().to_bytes();
    let who = caller(&p.subject.id);
    let given = super::keys(&state, &who, json!({ "collection": C, "have": [] })).await.unwrap();
    let sealed = given["keys"][0][1].as_str().unwrap();
    assert_eq!(given["keys"][0][0], 0);
    assert!(keys::open_sealed(sealed, &public, &p.private, C, 0, "").is_some(), "the member opens it");
    assert!(keys::open_sealed(sealed, &public, &[3u8; 32], C, 0, "").is_none(), "another seed does not");
    assert_eq!(code(super::keys(&state, &caller("stranger"), json!({ "collection": C, "have": [] })).await), "not_member");
    let again = super::keys(&state, &who, json!({ "collection": C, "have": [0] })).await.unwrap();
    assert_eq!(again["keys"], json!([]), "only what the member lacks");
}

#[tokio::test]
async fn a_join_waits_for_a_person_and_is_still_waiting_in_the_next_call() {
    let state = with_identity();
    let p = peer();
    {
        let inst = me(&state);
        let conn = state.id_store.conn().lock().unwrap();
        log::init(&conn).unwrap();
        let mut chains = std::collections::BTreeMap::new();
        let mine = Subject::machine(&inst.private_key, &crate::backend::jekt_seal::box_public(&inst.private_key).unwrap(), "me").unwrap();
        let store = SqlKeys(&conn);
        let keys = StoreKeys { store: &store, wan_public: inst.public_key, wan_seed: inst.private_key };
        ops::found(&conn, &mut chains, &keys, C, "kanban", &mine, &inst.private_key, Policy::Approve, agentmux_common::time::now_ms()).unwrap();
    }
    let who = caller(&p.subject.id);
    let ask = json!({ "collection": C, "subject": p.subject });
    assert_eq!(join(&state, &who, ask.clone()).await.unwrap(), json!("Pending"));
    assert_eq!(join(&state, &who, ask).await.unwrap(), json!("Pending"));
    let conn = state.id_store.conn().lock().unwrap();
    assert_eq!(chain_store::load_pending(&conn).unwrap().len(), 1, "asked twice, waiting once, and kept between calls");
}

#[test]
fn only_an_account_or_a_pairing_proves_the_person_and_never_a_pin() {
    assert!(proves_the_person(&Ok(Path::AccountDirectory)));
    assert!(proves_the_person(&Ok(Path::Paired)));
    assert!(!proves_the_person(&Ok(Path::PinnedInstance)), "an install pinned before pairing, still within its grace, proves nothing");
    assert!(!proves_the_person(&Err("the install is not pinned here".to_string())));
}

/// A machine whose pin is old but which no account and no pairing vouches for gets no key and no place in a collection of
/// any kind, however the collection's policy reads: its join waits for a person, and what it asks for after is refused.
#[tokio::test]
async fn a_machine_pinned_only_by_age_gets_no_key_for_any_kind() {
    for kind in ["kanban", "vault"] {
        let state = with_identity();
        state.mstore.lan_peer_pubkey_pin_get_or_set_at("loap", "a-key", 0).unwrap();
        let p = peer();
        {
            let inst = me(&state);
            let conn = state.id_store.conn().lock().unwrap();
            log::init(&conn).unwrap();
            let mut chains = std::collections::BTreeMap::new();
            let mine = Subject::machine(&inst.private_key, &crate::backend::jekt_seal::box_public(&inst.private_key).unwrap(), "me").unwrap();
            let store = SqlKeys(&conn);
            let keys = StoreKeys { store: &store, wan_public: inst.public_key, wan_seed: inst.private_key };
            ops::found(&conn, &mut chains, &keys, C, kind, &mine, &inst.private_key, Policy::AutoProven, agentmux_common::time::now_ms()).unwrap();
        }
        let who = caller(&p.subject.id);
        let ask = json!({ "collection": C, "subject": p.subject });
        let joined = join(&state, &who, ask).await;
        if kind == "vault" {
            assert_eq!(code(joined), "not_member", "{kind}: an old pin is not a proof, and a Vault does not queue it for a person");
        } else {
            assert_eq!(joined.unwrap(), json!("Pending"), "{kind}: an old pin is not a proof");
        }
        assert_eq!(code(super::keys(&state, &who, json!({ "collection": C, "have": [] })).await), "not_member", "{kind}: no key is given");
    }
}

#[test]
fn the_sync_ops_are_write_ops_with_limits_of_their_own() {
    for name in ["sync.hello", "sync.offers", "sync.pull", "sync.push", "sync.members", "sync.join", "sync.keys"] {
        let op = lookup(name).unwrap_or_else(|| panic!("{name} is registered"));
        assert!(op.changes_state && op.needs_approved_install, "{name} needs a certificate from an approved install");
    }
    assert!(lookup("sync.push").unwrap().max_params >= ops::MAX_WIRE_BYTES);
    assert!(lookup("sync.pull").unwrap().max_params < 64 * 1024);
    assert!(lookup("sync.join").is_some() && lookup("sync.keys").is_some());
}

/// A state whose identity store is not the shared store, as on an install that runs on a shared store.
fn with_two_stores() -> AppState {
    let mut state = with_identity();
    let identity = Store::open_in_memory().unwrap();
    identity.apply_identity_schema_for_tests().unwrap();
    state.identity_store = std::sync::Arc::new(identity);
    assert!(!std::sync::Arc::ptr_eq(&state.id_store, &state.identity_store));
    state
}

#[tokio::test]
async fn a_collection_is_answered_from_the_store_that_holds_it() {
    let state = with_two_stores();
    let p = peer();
    collection_in(&state.identity_store, &state, "vault", &p);
    let who = caller(&p.subject.id);
    let held = hello(&state, &who, json!({ "collections": [C], "rules": RULES })).await.unwrap();
    assert_eq!(held["held"][0]["collection"], C, "hello looks in the identity store too");
    let rec = from_peer(&p, "e-0123456789abcdef0123456789abcdef", 1, "x");
    let pushed = push(&state, &who, json!({ "collection": C, "records": [rec] })).await.unwrap();
    assert_eq!(pushed["results"][0], json!({ "Ok": "Applied" }));
    let log_rows: i64 = state.identity_store.conn().lock().unwrap().query_row("SELECT COUNT(*) FROM db_sync_log WHERE collection = ?1", [C], |r| r.get(0)).unwrap();
    let shared_rows: i64 = state.id_store.conn().lock().unwrap().query_row("SELECT COUNT(*) FROM db_sync_log", [], |r| r.get(0)).unwrap();
    assert_eq!((log_rows, shared_rows), (1, 0), "nothing of the Vault is written to the shared store");
}

#[tokio::test]
async fn a_machine_that_holds_no_collection_in_the_identity_store_is_not_asked_for_one_there() {
    let state = with_two_stores();
    let p = peer();
    collection_with_peer(&state, "kanban", &p);
    let held = hello(&state, &caller(&p.subject.id), json!({ "collections": [C], "rules": RULES })).await.unwrap();
    assert_eq!(held["held"].as_array().unwrap().len(), 1, "one answer, from the shared store");
    assert!(!has_sync_tables(&state.identity_store), "asking created no table in the identity store");
}

#[tokio::test]
async fn a_caller_that_is_not_proven_is_offered_no_vault_and_is_not_told_one_exists() {
    let state = with_two_stores();
    let p = peer();
    collection_in(&state.identity_store, &state, "vault", &p);
    // Even a member of the collection: an offer is for a machine proven to be the person's own.
    let offered = offers(&state, &caller(&p.subject.id), json!({})).await.unwrap();
    assert_eq!(offered["offers"], json!([]));
    assert_eq!(code(offers(&state, &caller(""), json!({})).await), "needs_certificate");
}

#[test]
fn the_question_of_what_a_machine_offers_leaves_no_audit_row_and_the_ops_it_leads_to_do() {
    assert!(super::super::leaves_no_audit_row("sync.offers"));
    for op in ["sync.join", "sync.members", "sync.push", "sync.pull", "sync.keys", "sync.hello"] {
        assert!(!super::super::leaves_no_audit_row(op), "{op} is audited");
    }
}

#[tokio::test]
async fn vault_sync_is_off_unless_the_person_turns_it_on() {
    assert!(!vault_sync_on(&test_state()), "absent means off");
    let state = test_state();
    set_vault_sync(&state, true);
    assert!(vault_sync_on(&state));
}

#[tokio::test]
async fn while_vault_sync_is_off_nothing_of_a_vault_is_answered_and_the_kanban_still_is() {
    let state = with_identity();
    let p = peer();
    collection_with_peer(&state, "vault", &p);
    set_vault_sync(&state, false);
    let who = caller(&p.subject.id);
    let rec = from_peer(&p, "e-0123456789abcdef0123456789abcdef", 1, "x");
    assert_eq!(code(push(&state, &who, json!({ "collection": C, "records": [rec] })).await), "not_member");
    assert_eq!(code(pull(&state, &who, json!({ "collection": C, "vector": {}, "limit": 10 })).await), "not_member");
    assert_eq!(code(members(&state, &who, json!({ "collection": C, "have_n": 0, "offered": [] })).await), "not_member");
    assert_eq!(code(join(&state, &who, json!({ "collection": C, "subject": p.subject })).await), "not_member");
    assert_eq!(code(super::keys(&state, &who, json!({ "collection": C, "have": [] })).await), "not_member");
    let held = hello(&state, &who, json!({ "collections": [C], "rules": RULES })).await.unwrap();
    assert_eq!(held["held"], json!([]), "a Vault's collection is not named");
    // The same peer and collection id, but a Kanban: answered as before.
    let state = with_identity();
    collection_with_peer(&state, "kanban", &p);
    set_vault_sync(&state, false);
    let held = hello(&state, &caller(&p.subject.id), json!({ "collections": [C], "rules": RULES })).await.unwrap();
    assert_eq!(held["held"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn while_vault_sync_is_off_a_machine_is_offered_nothing_and_a_knock_is_not_taken() {
    let state = with_two_stores();
    let p = peer();
    collection_in(&state.identity_store, &state, "vault", &p);
    set_vault_sync(&state, false);
    let offered = offers(&state, &caller(&p.subject.id), json!({ "knock": true })).await.unwrap();
    assert_eq!(offered["offers"], json!([]));
}

/// Rows in a table of the sync layer in the identity store: none when the table was never made.
fn sync_rows(state: &AppState, table: &str) -> i64 {
    let conn = state.identity_store.conn().lock().unwrap();
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).unwrap_or(0)
}

/// Every way a Vault's collection or key could start on a computer while Vault sync is off: the person's switch, a Vault made or
/// changed here, and what a peer can send (an offer, a join, a record, a key request, a chain). None leaves a collection, a key,
/// a log row or a sharing row; the sync layer's tables are not even made.
#[tokio::test]
async fn while_vault_sync_is_off_no_path_makes_a_collection_a_key_or_a_log_row_for_a_vault() {
    let state = with_two_stores();
    set_vault_sync(&state, false);
    let who = caller(&peer().subject.id);
    let p = peer();
    // The person's switch.
    let refused = super::super::vault_share::turn_on_lan(&state, "vault-w").unwrap_err();
    assert!(refused.contains("not turned on"), "{refused}");
    // A Vault made here and changed here (a change wakes the loop, which does nothing while this is off).
    let made = crate::backend::vault::vaults::create(&state.identity_store, "Work", crate::backend::vault::vaults::VaultAgents::All).unwrap();
    assert!(crate::backend::vault::vaults::list(&state.identity_store).unwrap().iter().any(|v| v.id == made.id));
    super::super::sync_loop::wake();
    // What a peer can send for a collection it names, whether or not this machine holds one.
    assert_eq!(offers(&state, &who, json!({ "knock": true })).await.unwrap()["offers"], json!([]));
    assert_eq!(hello(&state, &who, json!({ "collections": ["vsync-x"], "rules": RULES })).await.unwrap()["held"], json!([]));
    let ask = json!({ "collection": "vsync-x", "subject": p.subject });
    assert!(join(&state, &who, ask).await.is_err());
    assert!(push(&state, &who, json!({ "collection": "vsync-x", "records": [] })).await.is_err());
    assert!(pull(&state, &who, json!({ "collection": "vsync-x", "vector": {}, "limit": 10 })).await.is_err());
    assert!(super::keys(&state, &who, json!({ "collection": "vsync-x", "have": [] })).await.is_err());
    assert!(members(&state, &who, json!({ "collection": "vsync-x", "have_n": 0, "offered": [] })).await.is_err());
    // Nothing of a Vault's sync exists: no collection, key, log row or sharing row, and the sync layer's tables were never made.
    assert!(!has_sync_tables(&state.identity_store));
    for table in ["db_sync_collections", "db_sync_keys", "db_sync_log", "db_vault_sharing"] {
        assert_eq!(sync_rows(&state, table), 0, "{table}");
    }
}

#[tokio::test]
async fn a_vault_collection_is_told_locked_not_not_member_before_the_vault_key_is_read() {
    let state = with_identity();
    let p = peer();
    collection_with_peer(&state, "vault", &p);
    let wan = state.mstore.wan_identity().unwrap();
    let ask = |on, unlocked| with_ctx(&state.id_store, &wan, false, |ctx| closed_to_vaults(ctx, VaultGate { on, unlocked }, C)).unwrap();
    assert_eq!(ask(true, false), Err(OpError::Locked), "the caller is asked to come back, and learns nothing about membership");
    assert_eq!(ask(true, true), Ok(()));
    assert_eq!(ask(false, true), Err(OpError::NotMember), "off is answered as a collection this machine does not hold");
    assert_eq!(ask(false, false), Err(OpError::NotMember));
    // Another kind of collection does not need the Vault key.
    let other = with_identity();
    collection_with_peer(&other, "kanban", &p);
    let wan = other.mstore.wan_identity().unwrap();
    assert_eq!(with_ctx(&other.id_store, &wan, false, |ctx| closed_to_vaults(ctx, VaultGate { on: true, unlocked: false }, C)).unwrap(), Ok(()));
}

#[test]
fn a_pairing_and_the_account_are_told_apart_and_a_pin_is_neither() {
    assert_eq!(trust_of(&Ok(Path::Paired)), Trust::Paired);
    assert_eq!(trust_of(&Ok(Path::AccountDirectory)), Trust::Account);
    assert_eq!(trust_of(&Ok(Path::PinnedInstance)), Trust::Unproven);
    assert_eq!(trust_of(&Err("the install is not pinned here".to_string())), Trust::Unproven);
}

/// What an answer says, so that two can be compared.
fn said(answer: RemoteResult) -> String {
    match answer {
        Ok(value) => format!("ok {value}"),
        Err(refusal) => format!("{} {}", refusal.code, refusal.message),
    }
}

/// Every op that names a collection, asked about `collection` by the member `who`.
async fn every_op(state: &AppState, who: &Peer, collection: &str) -> Vec<String> {
    let from = || caller(&who.subject.id);
    vec![
        said(hello(state, &from(), json!({ "collections": [collection], "rules": RULES })).await),
        said(pull(state, &from(), json!({ "collection": collection, "vector": {}, "limit": 10 })).await),
        said(push(state, &from(), json!({ "collection": collection, "records": [] })).await),
        said(members(state, &from(), json!({ "collection": collection, "have_n": 0, "offered": [] })).await),
        said(join(state, &from(), json!({ "collection": collection, "subject": who.subject })).await),
        said(super::keys(state, &from(), json!({ "collection": collection, "have": [] })).await),
    ]
}

#[tokio::test]
async fn every_op_answers_an_unserved_collection_as_one_that_is_not_here() {
    let state = with_identity();
    let p = peer();
    collection_with_peer(&state, "vault", &p);
    let served_answers = every_op(&state, &p, C).await;
    let unknown = every_op(&state, &p, "vsync-none").await;
    for (n, (served, unknown)) in served_answers.iter().zip(&unknown).enumerate() {
        assert_ne!(served, unknown, "served, op {n} answers its member");
    }
    served::set(&state.id_store.conn().lock().unwrap(), C, false).unwrap();
    assert_eq!(every_op(&state, &p, C).await, unknown);
    // With Vault sync off too: nothing says the collection is here.
    set_vault_sync(&state, false);
    assert_eq!(every_op(&state, &p, C).await, every_op(&state, &p, "vsync-none").await);
}

#[tokio::test]
async fn an_unserved_collection_is_offered_to_no_machine() {
    let state = with_identity();
    let inst = me(&state);
    {
        let conn = state.id_store.conn().lock().unwrap();
        log::init(&conn).unwrap();
        let mine = Subject::machine(&inst.private_key, &crate::backend::jekt_seal::box_public(&inst.private_key).unwrap(), "me").unwrap();
        let store = SqlKeys(&conn);
        let keys = StoreKeys { store: &store, wan_public: inst.public_key, wan_seed: inst.private_key };
        let mut chains = std::collections::BTreeMap::new();
        ops::found(&conn, &mut chains, &keys, C, "vault", &mine, &inst.private_key, Policy::AutoProven, agentmux_common::time::now_ms()).unwrap();
    }
    let wan = state.mstore.wan_identity().unwrap();
    let offered = || exec(&state.id_store, &wan, "another-of-mine", Trust::Paired, (), |ctx, who, ()| ops::offers(ctx, who)).unwrap();
    assert_eq!(offered().len(), 1, "served, it is offered to the person's own machine");
    served::set(&state.id_store.conn().lock().unwrap(), C, false).unwrap();
    assert!(offered().is_empty());
}

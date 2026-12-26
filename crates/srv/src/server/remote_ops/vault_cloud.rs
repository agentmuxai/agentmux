// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A Vault's copy in AgentMux Cloud, as the app drives it: the person's ops on the Vault pane's host route, never an
//! agent's, and the sync loop's step that makes the runs which are owed. Developer switch and staging only.
//!
//! An op only notes what was asked and wakes the loop. The loop makes the runs, because it is the one that knows which
//! collections may be written into now.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use serde_json::{json, Value};

use super::AppState;
use crate::backend::storage::store::Store;
use crate::backend::storage::wan_identity;
use crate::backend::user_sync::within::Identity;
use crate::backend::vault::cloud::run::{self, Outcome};
use crate::backend::vault::cloud::{asked, client, store as copies};
use crate::backend::vault::sync_record::Known;
use crate::backend::vault::{seal, sharing};

/// The collections whose cloud copy a run of this process has read, or found not to exist yet.
static READ: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
/// Set while runs are being made: one set of them at a time.
static RUNNING: AtomicBool = AtomicBool::new(false);

/// Cleared when the runs end, however they end.
struct Running;

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::Release);
    }
}

fn switch(state: &AppState) -> Option<Value> {
    state.config_watcher.get_settings().extra.get(client::SETTING_KEY).cloned()
}

fn switched_on(state: &AppState) -> bool {
    switch(state) == Some(Value::Bool(true))
}

fn locked<T>(store: &Store, f: impl FnOnce(&rusqlite::Connection) -> Result<T, String>) -> Result<T, String> {
    let conn = store.conn().lock().map_err(|_| "the store is busy".to_string())?;
    f(&conn)
}

fn status(state: &AppState) -> Result<Value, String> {
    let vaults: Vec<Value> = locked(&state.identity_store, asked::list)?
        .into_iter()
        .map(|a| json!({ "id": a.vault_id, "keep": a.keep, "owed": a.once, "outcome": a.outcome, "detail": a.detail, "left_out": a.left_out, "ran_at": a.ran_at, "saved_at": a.saved_at }))
        .collect();
    Ok(json!({ "available": switched_on(state), "vaults": vaults }))
}

/// Forgets here what opens the copy of `vault_id`: the Vault and the copy in the cloud stay.
fn forget(store: &Store, vault_id: &str) -> Result<(), String> {
    if RUNNING.load(Ordering::Acquire) {
        return Err("the cloud copy is being written: try again in a moment".to_string());
    }
    locked(store, |conn| {
        copies::forget(conn, &copies::Keychain, vault_id)?;
        asked::remove(conn, vault_id)
    })
}

/// The person's ops on a Vault's cloud copy. Answers the data and whether the pane has something new to show.
pub(crate) fn op(state: &AppState, op: &str, vault_id: &str) -> Result<(Value, bool), String> {
    let store: &Store = &state.identity_store;
    match op {
        "cloud_status" => Ok((status(state)?, false)),
        // One run (`cloud_once`), or a copy kept as the Vault changes (`cloud_keep`).
        "cloud_once" | "cloud_keep" => {
            if !switched_on(state) {
                return Err(format!("the cloud copy is not turned on here ({} in the settings)", client::SETTING_KEY));
            }
            if store.vault_info(vault_id).map_err(|e| e.to_string())?.is_none() {
                return Err("there is no such Vault".to_string());
            }
            locked(store, |conn| asked::ask(conn, vault_id, op == "cloud_keep"))?;
            super::sync_loop::wake();
            Ok((json!({}), true))
        }
        "cloud_stop" => {
            locked(store, |conn| asked::stop(conn, vault_id))?;
            Ok((json!({}), true))
        }
        "cloud_forget" => {
            forget(store, vault_id)?;
            Ok((json!({}), true))
        }
        _ => Err("there is no such op".to_string()),
    }
}

/// The person deleted `vault_id`: what was kept here of its cloud copy goes too.
pub(crate) fn vault_deleted(state: &AppState, vault_id: &str) {
    let store: &Store = &state.identity_store;
    let kept = locked(store, |conn| Ok(copies::known(conn, vault_id)? || asked::get(conn, vault_id)?.is_some()));
    if !matches!(kept, Ok(false)) {
        if let Err(e) = forget(store, vault_id) {
            tracing::warn!(error = %e, "vault: a deleted Vault's cloud copy was not forgotten here");
        }
    }
}

/// What stands for a round where a collection is served to no machine (`sync_rewind`).
pub(super) fn read_collections() -> BTreeSet<String> {
    READ.lock().map(|read| read.clone()).unwrap_or_default()
}

/// Starts the runs that are owed, and returns at once. `writable` names the collections the loop may write into now.
pub(super) fn run_due(state: &AppState, writable: &BTreeSet<String>) {
    if !switched_on(state) {
        return;
    }
    let now = agentmux_common::time::now_ms();
    let due: Vec<String> = locked(&state.identity_store, asked::list).unwrap_or_default().into_iter().filter(|a| a.due(now)).map(|a| a.vault_id).collect();
    if due.is_empty() || RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    let (state, writable) = (state.clone(), writable.clone());
    let handle = tokio::runtime::Handle::current();
    // On a thread of its own: a run holds what cannot move between threads, and its keychain reads block.
    tokio::task::spawn_blocking(move || {
        let _running = Running;
        handle.block_on(run_each(&state, &due, &writable));
        crate::server::vault_handlers::publish_event(&state.broker);
    });
}

fn not_run(store: &Store, vault_id: &str, why: &str) {
    if let Err(e) = locked(store, |conn| asked::not_run(conn, vault_id, why, agentmux_common::time::now_ms())) {
        tracing::warn!(error = %e, "vault: how a cloud run ended was not noted");
    }
}

/// Notes how a run ended, and whether it got as far as the copy.
fn note(store: &Store, vault_id: &str, outcome: &Outcome) {
    let noted = locked(store, |conn| {
        asked::ran(conn, vault_id, outcome, agentmux_common::time::now_ms())?;
        // Both endings come after the copy was read, or after it was found that there is none.
        if !matches!(outcome, Outcome::Saved { .. } | Outcome::Held) {
            return Ok(None);
        }
        sharing::get(conn, vault_id).map(|s| s.map(|s| s.collection)).map_err(|e| e.to_string())
    });
    match noted {
        Ok(Some(collection)) => {
            if let Ok(mut read) = READ.lock() {
                read.insert(collection);
            }
        }
        Ok(None) => {}
        Err(e) => tracing::warn!(error = %e, "vault: how a cloud run ended was not noted"),
    }
}

async fn run_each(state: &AppState, due: &[String], writable: &BTreeSet<String>) {
    let Some(wan) = state.mstore.wan_identity().or_else(wan_identity::global) else { return };
    let label = crate::backend::reactive::registry::local_host_label();
    let Ok(me) = wan.instance_ensure(&label) else { return };
    let id = Identity { instance_id: &me.instance_id, public_key: me.public_key, private_key: me.private_key };
    // With the Vault not open nothing can be sealed: what is owed stays owed.
    let Some(key) = seal::cached() else { return };
    let store = &state.identity_store;
    let Some(client) = client::Client::staging(switch(state).as_ref(), &me.private_key).await else {
        due.iter().for_each(|vault_id| not_run(store, vault_id, "unavailable"));
        return;
    };
    for vault_id in due {
        let Some(sign_in) = client.sign_in(&state.id_store).await else {
            not_run(store, vault_id, "signed_out");
            continue;
        };
        let profiles = super::vault_share::person_profiles();
        let run = run::Run {
            store,
            me: &id,
            host_label: &label,
            key: &key,
            marks: &copies::Keychain,
            profiles: &Known(&profiles),
            vault_id,
            now_ms: agentmux_common::time::now_ms(),
            writable,
        };
        match run::once(&run, &client, &sign_in).await {
            Ok(outcome) => note(store, vault_id, &outcome),
            Err(e) => {
                tracing::warn!(error = %e, "vault: a cloud run did not finish");
                not_run(store, vault_id, "failed");
            }
        }
    }
}

#[cfg(test)]
#[path = "vault_cloud_tests.rs"]
mod tests;

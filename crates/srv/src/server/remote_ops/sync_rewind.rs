// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The sync loop's look at whether each collection this machine takes part in is behind the mark it kept of its own records
//! (`user_sync::rewind`): the collections found clean may be written to without every member having been heard. The marks are kept in the
//! OS key store, which a copy of the data folder does not hold; where there is none (the file store, or one that cannot be read) no
//! collection is known to be clean and the loop waits for every member as before.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::sync_ops;
use crate::backend::storage::store::Store;
use crate::backend::storage::wan_identity::{self, WanIdentityStore};
use crate::backend::user_sync::members::Kind;
use crate::backend::user_sync::rewind::{self, Look, MarkStore, Marks};
use crate::backend::user_sync::{chain_store, log, served};
use crate::identity::secret_store;
use crate::server::AppState;

/// The one key store entry that holds the marks.
const ENTRY: &str = "user-sync-own-sequence";

/// Whether a write of the marks to the key store is still going: one at a time, and the loop never waits for it (a write to the key store has no
/// time limit, and a prompt that is not answered would stall every round).
static SAVING: AtomicBool = AtomicBool::new(false);

/// The marks in the OS key store.
struct KeyStoreMarks;

impl MarkStore for KeyStoreMarks {
    fn read(&self) -> Option<BTreeMap<String, u64>> {
        // The file store lives in the data folder: a copy of it brings the marks back too, so it is no store for them.
        if secret_store::backend_name() != "keychain" {
            return None;
        }
        match secret_store::get_optional(ENTRY) {
            Ok(None) => Some(BTreeMap::new()),
            Ok(Some(text)) => serde_json::from_str(&text).ok(),
            Err(_) => None,
        }
    }

    fn write(&self, marks: &BTreeMap<String, u64>) -> bool {
        serde_json::to_string(marks).is_ok_and(|text| secret_store::put(ENTRY, &text).is_ok())
    }
}

/// The collections of `store` that this machine is a member of, with what the look found.
fn look_in(store: &Store, wan: &WanIdentityStore, marks: &mut Marks, verified: &BTreeSet<String>, heard: &BTreeSet<String>, cloud_read: &BTreeSet<String>) -> Result<Vec<String>, String> {
    // A store that holds no collection is left alone, and never asked for the computer's sync lock.
    {
        let conn = store.conn().lock().map_err(|_| "the store is busy".to_string())?;
        log::init(&conn).map_err(|e| e.to_string())?;
        if chain_store::load_all(&conn).map_err(|e| format!("{e:?}"))?.is_empty() {
            return Ok(Vec::new());
        }
    }
    sync_ops::with_ctx(store, wan, false, |ctx| -> Result<Vec<String>, String> {
        if !ctx.active {
            return Ok(Vec::new());
        }
        let member_of: Vec<String> = ctx
            .chains
            .iter()
            .filter(|(c, chain)| chain.state(c).ok().is_some_and(|st| st.members.get(ctx.me.id).is_some_and(|m| m.kind == Kind::Machine)))
            .map(|(c, _)| c.clone())
            .collect();
        // A collection with another machine in it is written to only after a round with one of them has finished since this run began.
        let others: BTreeSet<String> = ctx
            .chains
            .iter()
            .filter(|(c, chain)| chain.state(c).ok().is_some_and(|st| st.members.values().any(|m| m.kind == Kind::Machine && m.id != ctx.me.id)))
            .map(|(c, _)| c.clone())
            .collect();
        // An unserved collection has no rounds: this run's read of its cloud copy stands for one. Where other machines
        // hold records of it too, that read says nothing of theirs, so it never lets go of a hold.
        let unserved = served::unserved(ctx.conn).map_err(|e| e.to_string())?;
        let read: BTreeSet<String> = cloud_read.intersection(&unserved).cloned().collect();
        let heard: BTreeSet<String> = heard.difference(&unserved).chain(&read).cloned().collect();
        let verified: BTreeSet<String> = verified.difference(&unserved).chain(read.difference(&others)).cloned().collect();
        let found = rewind::look(ctx.conn, ctx.me.id, &member_of, marks, &verified, ctx.now_ms).map_err(|e| e.to_string())?;
        let clean: BTreeSet<String> = found.into_iter().filter(|(_, l)| *l == Look::Clean).map(|(c, _)| c).collect();
        Ok(rewind::after_a_round(clean, &others, &heard).into_iter().collect())
    })
    .map_err(|e| e.message)?
}

/// The collections of `store` served to no machine; none where that cannot be told.
fn unserved_in(store: &Store) -> BTreeSet<String> {
    let Ok(conn) = store.conn().lock() else { return BTreeSet::new() };
    log::init(&conn).and_then(|()| served::unserved(&conn)).unwrap_or_default()
}

/// Looks at every collection of every store: the ones found clean, and the ones served to no machine. `marks` is kept
/// between looks (read from the key store the first time). `cloud_read` names the unserved collections whose cloud copy
/// this run has read, or that have none yet.
pub(super) async fn clean(state: &AppState, stores: &[Arc<Store>], verified: &BTreeSet<String>, heard: &BTreeSet<String>, cloud_read: &BTreeSet<String>, marks: &mut Option<Marks>) -> (BTreeSet<String>, BTreeSet<String>) {
    let Some(wan) = state.mstore.wan_identity().or_else(wan_identity::global) else { return Default::default() };
    let (stores, verified, heard, held) = (stores.to_vec(), verified.clone(), heard.clone(), marks.take());
    let cloud_read = cloud_read.clone();
    let done = tokio::task::spawn_blocking(move || {
        let mut marks = held.unwrap_or_else(|| Marks::load(&KeyStoreMarks));
        let mut clean = BTreeSet::new();
        for store in &stores {
            match look_in(store, &wan, &mut marks, &verified, &heard, &cloud_read) {
                Ok(found) => clean.extend(found),
                Err(e) => tracing::debug!(error = %e, "sync: could not look at what this machine holds of its own records"),
            }
        }
        let unserved: BTreeSet<String> = stores.iter().flat_map(|store| unserved_in(store)).collect();
        (marks, clean, unserved)
    })
    .await;
    match done {
        Ok((mut kept, clean, unserved)) => {
            if !SAVING.load(Ordering::Acquire) {
                if let Some(due) = kept.due() {
                    SAVING.store(true, Ordering::Release);
                    tokio::task::spawn_blocking(move || {
                        KeyStoreMarks.write(&due);
                        SAVING.store(false, Ordering::Release);
                    });
                }
            }
            *marks = Some(kept);
            (clean, unserved)
        }
        Err(_) => Default::default(),
    }
}

#[cfg(test)]
#[path = "sync_rewind_tests.rs"]
mod tests;

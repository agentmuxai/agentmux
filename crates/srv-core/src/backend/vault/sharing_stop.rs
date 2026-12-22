// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! **Stop syncing on this machine** (docs/specs/SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md 2.4): this machine stops taking part in
//! a shared Vault and does not take it again by itself. Nothing is sent: the other members hold what they hold, and a person who
//! wants this machine out of the Vault there removes it as any machine is removed.
//!
//! - A Vault that arrived from another machine (a replica) loses its copy here: its entries and the Vault go. An entry that no
//!   other machine is known to have (made or changed here and not yet received by any, or holding a value a conflict kept) stays,
//!   and the Vault stays with it, not shared.
//! - A Vault made here (the origin) stays as it is, with its entries, and is no longer offered.
//!
//! The sync state is dropped first, before anything of the Vault, so that deleting the copy is never written into the log as a change
//! made here (a Vault with no membership chain is not looked at by a pass). The record that the Vault is shared goes last, so a step
//! that fails part-way is done again by asking again.

use std::collections::BTreeSet;

use rusqlite::{params, Connection};

use super::seal::Key;
use super::sharing::{self, Role, ShareError};
use super::sharing_remove;
use super::sync_capture;
use super::sync_record::Profiles;
use super::versions::KEPT_PREFIX;
use crate::backend::storage::store::Store;
use crate::backend::user_sync::{away, declined};
use crate::backend::user_sync::forget::forget_collection;
use crate::backend::user_sync::{floor, log};
use crate::backend::user_sync::within::{within, Identity};

/// What stopping did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stopped {
    pub collection: String,
    pub role: Role,
    /// The copy here was deleted (a Vault that arrived), with this many entries.
    pub entries_deleted: Option<usize>,
    /// The entries of that copy that stayed, because no other machine is known to have them.
    pub entries_kept: usize,
}

/// The entries of `vault_id` here, the archived ones too.
fn entries_in(store: &Store, vault_id: &str) -> Result<Vec<String>, ShareError> {
    let mut ids: Vec<String> = store.vault_list().map_err(|e| ShareError::Layer(e.to_string()))?.into_iter().filter(|r| r.vault_id == vault_id).map(|r| r.id).collect();
    ids.extend(store.vault_archived_in(vault_id).map_err(|e| ShareError::Layer(e.to_string()))?);
    Ok(ids)
}

/// The ones of `ids` that are here as they were last written into the log or taken from it, with no value a conflict kept: each
/// with its record. What differs from that is only here.
fn as_recorded(store: &Store, key: &Key, profiles: &dyn Profiles, ids: &[String]) -> Result<Vec<(String, String)>, ShareError> {
    let mut out = Vec::new();
    for id in ids {
        let Some(row) = store.vault_get_any(id).map_err(|e| ShareError::Layer(e.to_string()))? else { continue };
        let record = sync_capture::record_of(store, id).map_err(ShareError::Layer)?;
        let Some(record) = record else { continue };
        let kept = store.vault_versions(id, row.created_at).map_err(|e| ShareError::Layer(e.to_string()))?.iter().any(|v| v.state.starts_with(KEPT_PREFIX) && !v.sealed.is_empty());
        if !kept && !sync_capture::changed_since_seen(store, &row, key, profiles).map_err(ShareError::Layer)? {
            out.push((id.clone(), record));
        }
    }
    Ok(out)
}

/// The ones of `recorded` whose record another machine now in the Vault is known to have: its newest version came from one, or one
/// has said it holds it. What a machine no longer in the Vault wrote or said counts for nothing.
fn held_elsewhere(conn: &Connection, collection: &str, me: &str, recorded: &[(String, String)], now_ms: i64) -> rusqlite::Result<BTreeSet<String>> {
    let others: Vec<String> = sharing_remove::machines(conn, collection).into_iter().map(|m| m.id).filter(|id| id != me).collect();
    let acks = floor::acks(conn, collection)?;
    let mut out = BTreeSet::new();
    // Back after being away, this machine does not know what the others still have: nothing of it is taken to be theirs.
    if away::is_away(conn, collection, now_ms)? {
        return Ok(out);
    }
    let only_here = away::pending(conn, collection)?;
    for (id, record) in recorded.iter().filter(|(_, record)| !only_here.contains(record)) {
        let held = log::current(conn, collection, record)?.is_some_and(|r| {
            let h = &r.header;
            others.iter().any(|m| *m == h.origin || acks.get(m).and_then(|v| v.get(&h.origin)).is_some_and(|seq| *seq >= h.seq))
        });
        if held {
            out.insert(id.clone());
        }
    }
    Ok(out)
}

fn db(e: rusqlite::Error) -> ShareError {
    ShareError::Layer(e.to_string())
}

/// What the Vault's capture and take keep of a collection, apart from the layer's own tables.
fn forget_vault_sync(conn: &Connection, collection: &str) -> rusqlite::Result<()> {
    for (table, column) in [
        ("db_sync_vault_seen", "vault"),
        ("db_sync_vault_retake", "vault"),
        ("db_sync_vault_retries", "vault"),
        ("db_vault_sync_clock", "collection"),
        ("db_sync_vault_ended", "vault"),
        ("db_sync_vault_arrived", "collection"),
        ("db_sync_vault_lines_sent", "vault"),
        ("db_sync_vault_grants_seen", "vault"),
        ("db_sync_vault_grants_waiting", "vault"),
        ("db_vault_sync_members", "collection"),
        ("db_vault_rejoin", "collection"),
        ("db_vault_sync_kept", "collection"),
    ] {
        conn.execute(&format!("DELETE FROM {table} WHERE {column} = ?1"), params![collection])?;
    }
    Ok(())
}

/// Stops this machine taking part in the shared Vault `vault_id`. Refused by an install that does not hold the computer's sync lock,
/// and for a Vault that is not shared. `key` is this machine's own Vault key and `profiles` names the person's browser profiles,
/// both to tell an entry changed here from one the others have.
pub fn stop(store: &Store, me: &Identity, key: &Key, profiles: &dyn Profiles, vault_id: &str, now_ms: i64) -> Result<Stopped, ShareError> {
    // Read before the layer's step: the log is the store's own connection.
    let ids = entries_in(store, vault_id)?;
    let recorded = as_recorded(store, key, profiles, &ids)?;
    let (shared, elsewhere) = within(store, me, false, now_ms, |ctx| {
        if !ctx.active {
            return Err(ShareError::NotActive);
        }
        let conn = ctx.conn;
        let Some(s) = sharing::get(conn, vault_id).map_err(db)? else { return Err(ShareError::NotShared) };
        // Asked before the log that answers it is dropped.
        let elsewhere = held_elsewhere(conn, &s.collection, ctx.me.id, &recorded, ctx.now_ms).map_err(db)?;
        forget_collection(conn, &s.collection).map_err(db)?;
        ctx.chains.remove(&s.collection);
        forget_vault_sync(conn, &s.collection).map_err(db)?;
        declined::decline(conn, &s.collection, now_ms).map_err(db)?;
        Ok((s, elsewhere))
    })
    .map_err(ShareError::Layer)??;
    let mut stopped = Stopped { collection: shared.collection, role: shared.role, entries_deleted: None, entries_kept: 0 };
    if shared.role == Role::Replica {
        for id in &elsewhere {
            super::delete(store, id).map_err(ShareError::Layer)?;
        }
        stopped.entries_kept = ids.len() - elsewhere.len();
        // The Vault is not removed while it holds any. One already gone (an earlier try got that far) is not removed again.
        if stopped.entries_kept == 0 && store.vault_info(vault_id).map_err(|e| ShareError::Layer(e.to_string()))?.is_some() {
            super::vaults::remove(store, vault_id).map_err(ShareError::Layer)?;
        }
        stopped.entries_deleted = Some(elsewhere.len());
    }
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    conn.execute("DELETE FROM db_vault_sharing WHERE vault_id = ?1", params![vault_id]).map_err(db)?;
    Ok(stopped)
}

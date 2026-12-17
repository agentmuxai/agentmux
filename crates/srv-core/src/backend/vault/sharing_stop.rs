// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! **Stop syncing on this machine** (docs/specs/SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md 2.4): this machine stops taking part in
//! a shared Vault and does not take it again by itself. Nothing is sent: the other members hold what they hold, and a person who
//! wants this machine out of the Vault there removes it as any machine is removed.
//!
//! - A Vault that arrived from another machine (a replica) loses its copy here: its entries and the Vault go.
//! - A Vault made here (the origin) stays as it is, with its entries, and is no longer offered.
//!
//! The sync state is dropped first, before anything of the Vault, so that deleting the copy is never written into the log as a change
//! made here (a Vault with no membership chain is not looked at by a pass). The record that the Vault is shared goes last, so a step
//! that fails part-way is done again by asking again.

use rusqlite::{params, Connection};

use super::sharing::{self, Role, ShareError};
use crate::backend::storage::store::Store;
use crate::backend::user_sync::declined;
use crate::backend::user_sync::forget::forget_collection;
use crate::backend::user_sync::within::{within, Identity};

/// What stopping did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stopped {
    pub collection: String,
    pub role: Role,
    /// The copy here was deleted (a Vault that arrived), with this many entries.
    pub entries_deleted: Option<usize>,
}

fn db(e: rusqlite::Error) -> ShareError {
    ShareError::Layer(e.to_string())
}

/// What the Vault's capture and take keep of a collection, apart from the layer's own tables.
fn forget_vault_sync(conn: &Connection, collection: &str) -> rusqlite::Result<()> {
    for (table, column) in [
        ("db_sync_vault_seen", "vault"),
        ("db_sync_vault_retake", "vault"),
        ("db_sync_vault_ended", "vault"),
        ("db_sync_vault_arrived", "collection"),
        ("db_sync_vault_lines_sent", "vault"),
        ("db_sync_vault_grants_seen", "vault"),
        ("db_sync_vault_grants_waiting", "vault"),
        ("db_vault_sync_members", "collection"),
        ("db_vault_rejoin", "collection"),
    ] {
        conn.execute(&format!("DELETE FROM {table} WHERE {column} = ?1"), params![collection])?;
    }
    Ok(())
}

/// Stops this machine taking part in the shared Vault `vault_id`. Refused by an install that does not hold the computer's sync lock,
/// and for a Vault that is not shared.
pub fn stop(store: &Store, me: &Identity, vault_id: &str, now_ms: i64) -> Result<Stopped, ShareError> {
    let shared = within(store, me, false, now_ms, |ctx| {
        if !ctx.active {
            return Err(ShareError::NotActive);
        }
        let conn = ctx.conn;
        let Some(s) = sharing::get(conn, vault_id).map_err(db)? else { return Err(ShareError::NotShared) };
        forget_collection(conn, &s.collection).map_err(db)?;
        ctx.chains.remove(&s.collection);
        forget_vault_sync(conn, &s.collection).map_err(db)?;
        declined::decline(conn, &s.collection, now_ms).map_err(db)?;
        Ok(s)
    })
    .map_err(ShareError::Layer)??;
    let mut stopped = Stopped { collection: shared.collection, role: shared.role, entries_deleted: None };
    if shared.role == Role::Replica {
        // Every entry, the archived ones too: the Vault is not removed while it holds any.
        let mut ids: Vec<String> = store.vault_list().map_err(|e| ShareError::Layer(e.to_string()))?.into_iter().filter(|r| r.vault_id == vault_id).map(|r| r.id).collect();
        ids.extend(store.vault_archived_in(vault_id).map_err(|e| ShareError::Layer(e.to_string()))?);
        for id in &ids {
            super::delete(store, id).map_err(ShareError::Layer)?;
        }
        // A Vault already gone (an earlier try got that far) is not removed again.
        if store.vault_info(vault_id).map_err(|e| ShareError::Layer(e.to_string()))?.is_some() {
            super::vaults::remove(store, vault_id).map_err(ShareError::Layer)?;
        }
        stopped.entries_deleted = Some(ids.len());
    }
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    conn.execute("DELETE FROM db_vault_sharing WHERE vault_id = ?1", params![vault_id]).map_err(db)?;
    Ok(stopped)
}

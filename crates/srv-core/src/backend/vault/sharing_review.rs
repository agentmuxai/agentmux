// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! **Only on this computer: keep or delete** (docs/specs/SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md section 5): what a machine
//! that was away longer than removals are kept for lists for its person ([`crate::backend::user_sync::away`]), and their answer.

use rusqlite::{params, Connection};
use serde::Serialize;

use super::seal::Key;
use super::sharing::{self, ShareError};
use crate::backend::storage::store::Store;
use crate::backend::user_sync::away;
use crate::backend::user_sync::log::Signer;
use crate::backend::user_sync::ops::{self, Ctx};
use crate::backend::user_sync::within::{within, within_keyed, Identity};

/// An entry of a shared Vault that only this machine still has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct OnlyHereLine {
    // The entry's id on this machine.
    pub id: String,
    pub label: String,
    pub kind: String,
}

/// Whether the record is an entry that is here now.
pub(super) fn is_entry_here(conn: &Connection, record: &str) -> bool {
    conn.query_row("SELECT EXISTS (SELECT 1 FROM db_sync_vault_seen s JOIN db_vault_entries e ON e.id = s.entry_id WHERE s.record = ?1)", params![record], |r| r.get(0)).unwrap_or(false)
}

/// The entry of `collection` written as `record`, with its label and kind.
fn entry_of(conn: &Connection, collection: &str, record: &str) -> Option<OnlyHereLine> {
    conn.query_row(
        "SELECT e.id, e.label, e.kind FROM db_sync_vault_seen s JOIN db_vault_entries e ON e.id = s.entry_id
         JOIN db_vault_sharing v ON v.collection = s.vault AND v.vault_id = e.vault_id WHERE s.vault = ?1 AND s.record = ?2",
        params![collection, record],
        |r| Ok(OnlyHereLine { id: r.get(0)?, label: r.get(1)?, kind: r.get(2)? }),
    )
    .ok()
}

/// The entries of `collection` waiting for an answer, by label: those still in this Vault. One moved out of it in the list is
/// not asked about here (the next capture ends its record).
pub fn lines(conn: &Connection, collection: &str) -> Vec<OnlyHereLine> {
    let mut out: Vec<OnlyHereLine> = away::pending(conn, collection).unwrap_or_default().iter().filter_map(|record| entry_of(conn, collection, record)).collect();
    out.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
    out
}

fn layer(e: impl std::fmt::Display) -> ShareError {
    ShareError::Layer(e.to_string())
}

/// The record the listed entry `entry_id` of `vault_id` is written as, and the collection.
fn listed(ctx: &Ctx, vault_id: &str, entry_id: &str) -> Result<(String, String), ShareError> {
    if !ctx.active {
        return Err(ShareError::NotActive);
    }
    sharing::init(ctx.conn).map_err(layer)?;
    let shared = sharing::get(ctx.conn, vault_id).map_err(layer)?.ok_or(ShareError::NotShared)?;
    let record = away::pending(ctx.conn, &shared.collection)
        .map_err(layer)?
        .into_iter()
        .find(|record| entry_of(ctx.conn, &shared.collection, record).is_some_and(|line| line.id == entry_id))
        .ok_or_else(|| layer("that entry is not waiting to be kept or deleted"))?;
    Ok((shared.collection, record))
}

/// The person keeps the entry: the others get it again. `key` is this machine's own Vault key, which opens the Vault's.
pub fn keep(store: &Store, me: &Identity, key: &Key, vault_id: &str, entry_id: &str, now_ms: i64) -> Result<(), ShareError> {
    within_keyed(store, me, false, now_ms, Some(key.clone()), |ctx| {
        let (collection, record) = listed(ctx, vault_id, entry_id)?;
        if !ops::may_seal(ctx, &collection) {
            return Err(layer("the Vault cannot be written yet: try again after it has synced"));
        }
        let ring = ctx.keys.ring(&collection);
        let mut signer = Signer { machine: ctx.me.id, private: ctx.me.private, clock: &mut *ctx.clock };
        away::keep(ctx.conn, &mut signer, &ring, &collection, &record, ctx.now_ms).map_err(|e| layer(format!("{e:?}")))
    })
    .map_err(ShareError::Layer)?
}

/// The person deletes the entry: it goes here, as any entry they delete does.
pub fn delete(store: &Store, me: &Identity, vault_id: &str, entry_id: &str, now_ms: i64) -> Result<(), ShareError> {
    let (collection, record) = within(store, me, false, now_ms, |ctx| listed(ctx, vault_id, entry_id)).map_err(ShareError::Layer)??;
    super::delete(store, entry_id).map_err(ShareError::Layer)?;
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    away::resolve(&conn, &collection, &record).map_err(layer)
}

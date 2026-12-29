// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A collection this machine stops holding: everything the sync layer keeps of it here (its records and what is made of them,
//! its membership chain, the waiting joins and its keys) goes, in one change. Nothing is sent: the other members hold what they
//! hold, and this machine is no longer asked. What a kind keeps beside the layer's own tables is that kind's to remove.

use rusqlite::{params, Connection};

/// The layer's tables and the column that names the collection in each.
const TABLES: [(&str, &str); 24] = [
    ("db_sync_log", "collection"),
    ("db_sync_state", "collection"),
    ("db_sync_epoch_cut", "collection"),
    ("db_sync_recheck", "collection"),
    ("db_sync_untaken", "collection"),
    ("db_sync_aside", "collection"),
    ("db_sync_waiting", "collection"),
    ("db_sync_waiting_for", "collection"),
    ("db_sync_lost_held", "collection"),
    ("db_sync_contact", "collection"),
    ("db_sync_only_here", "collection"),
    ("db_sync_mark", "collection"),
    ("db_sync_chain", "collection"),
    ("db_sync_chain_head", "collection"),
    ("db_sync_epochs", "collection"),
    ("db_sync_pending", "collection"),
    ("db_sync_keys", "collection"),
    ("db_sync_key_entries", "collection"),
    ("db_sync_hold", "collection"),
    ("db_sync_hold_peer", "collection"),
    ("db_sync_fork", "collection"),
    ("db_sync_floor", "collection"),
    ("db_sync_peer_ack", "collection"),
    ("db_sync_collections", "id"),
];

/// Removes everything of `collection` the layer holds on this machine. A table that was never made holds nothing.
pub fn forget_collection(conn: &Connection, collection: &str) -> rusqlite::Result<()> {
    // What is deleted is overwritten, so a key or a record does not stay on a free page.
    super::vault_keys::overwriting(conn, || {
        let tx = conn.unchecked_transaction()?;
        for (table, column) in TABLES {
            let made = tx.query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1", params![table], |_| Ok(())).is_ok();
            if made {
                tx.execute(&format!("DELETE FROM {table} WHERE {column} = ?1"), params![collection])?;
            }
        }
        tx.commit()
    })
}

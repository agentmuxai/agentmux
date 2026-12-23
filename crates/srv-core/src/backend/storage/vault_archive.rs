// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An archived Vault entry: still in `db_vault_entries` with its sealed value, its shares, its earlier values and its link
//! ids, but listed in `db_vault_archived`, which `vault_get` and `vault_list` leave out, so nothing that reads the Vault sees it
//! until it is restored. After 30 days `vault_purge_archived` deletes it for good
//! (docs/specs/SPEC_VAULT_AGENTS_FIND_CREDENTIALS_SAVE_WITHOUT_CARDS_TIDY_AND_IN_PANE_CARDS_2026_12_09.md §5).

use rusqlite::{params, OptionalExtension};

use super::error::StoreError;
use super::store::Store;
use super::vault::{row_of, VaultRow, COLUMNS};

/// The table that marks an entry archived. `by_actor` is the history line's actor (an agent, or the person).
pub(super) const ARCHIVE_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_vault_archived (
        entry_id    TEXT PRIMARY KEY,
        archived_at INTEGER NOT NULL,
        by_actor    TEXT NOT NULL DEFAULT '',
        reason      TEXT NOT NULL DEFAULT ''
    );
";

/// Who archived an entry, when, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct ArchivedInfo {
    pub entry_id: String,
    pub archived_at: i64,
    pub by_actor: String,
    pub reason: String,
}

fn info_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<ArchivedInfo> {
    Ok(ArchivedInfo { entry_id: r.get(0)?, archived_at: r.get(1)?, by_actor: r.get(2)?, reason: r.get(3)? })
}

impl Store {
    /// Archives an entry. False when there is no such entry or it is archived already.
    pub fn vault_archive(&self, id: &str, at_ms: i64, by_actor: &str, reason: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "INSERT OR IGNORE INTO db_vault_archived (entry_id, archived_at, by_actor, reason) SELECT id, ?2, ?3, ?4 FROM db_vault_entries WHERE id = ?1",
            params![id, at_ms, by_actor, reason],
        )?;
        Ok(n > 0)
    }

    /// Puts an archived entry back, returning who archived it. None when it was not archived.
    pub fn vault_unarchive(&self, id: &str) -> Result<Option<ArchivedInfo>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction()?;
        let info = tx.query_row("SELECT entry_id, archived_at, by_actor, reason FROM db_vault_archived WHERE entry_id = ?1", params![id], info_of).optional()?;
        if info.is_some() {
            tx.execute("DELETE FROM db_vault_archived WHERE entry_id = ?1", params![id])?;
        }
        tx.commit()?;
        Ok(info)
    }

    /// Whether and how an entry is archived.
    pub fn vault_archived_info(&self, id: &str) -> Result<Option<ArchivedInfo>, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.query_row("SELECT entry_id, archived_at, by_actor, reason FROM db_vault_archived WHERE entry_id = ?1", params![id], info_of).optional()?)
    }

    /// An entry, archived or not.
    pub fn vault_get_any(&self, id: &str) -> Result<Option<VaultRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.query_row(&format!("SELECT {COLUMNS} FROM db_vault_entries WHERE id = ?1"), params![id], row_of).optional()?)
    }

    fn archived_infos(&self) -> Result<Vec<ArchivedInfo>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT entry_id, archived_at, by_actor, reason FROM db_vault_archived ORDER BY archived_at DESC, entry_id")?;
        let rows = stmt.query_map([], info_of)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    fn archived_before(&self, before_ms: i64) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT entry_id FROM db_vault_archived WHERE archived_at < ?1 ORDER BY archived_at, entry_id")?;
        let rows = stmt.query_map(params![before_ms], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The ids of the archived entries that are in `vault_id`.
    pub fn vault_archived_in(&self, vault_id: &str) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT a.entry_id FROM db_vault_archived a JOIN db_vault_entries e ON e.id = a.entry_id WHERE e.vault_id = ?1")?;
        let rows = stmt.query_map(params![vault_id], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every archived entry with how it was archived, the latest first.
    pub fn vault_archived(&self) -> Result<Vec<(VaultRow, ArchivedInfo)>, StoreError> {
        let mut out = Vec::new();
        for info in self.archived_infos()? {
            if let Some(row) = self.vault_get_any(&info.entry_id)? {
                out.push((row, info));
            }
        }
        Ok(out)
    }

    /// Deletes for good, from this machine, every entry archived before `before_ms` but those `spare` names, returning their
    /// ids and labels.
    pub fn vault_purge_archived(&self, before_ms: i64, spare: impl Fn(&str) -> bool) -> Result<Vec<(String, String)>, StoreError> {
        let mut gone = Vec::new();
        for id in self.archived_before(before_ms)?.into_iter().filter(|id| !spare(id)) {
            let label = self.vault_get_any(&id)?.map(|r| r.label).unwrap_or_default();
            if self.vault_delete_cleaned_up(&id)? {
                gone.push((id, label));
            } else {
                // The entry was already gone: only the mark is left.
                let conn = self.conn.lock().unwrap();
                conn.execute("DELETE FROM db_vault_archived WHERE entry_id = ?1", params![id])?;
            }
        }
        Ok(gone)
    }
}

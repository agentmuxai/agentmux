// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A Vault entry's earlier values: `db_vault_versions` (schema in `vault.rs`).
//! Each row is a sealed blob as the entry held it, never a value.

use rusqlite::{params, OptionalExtension};

use super::error::StoreError;
use super::store::Store;

#[derive(Debug, Clone, PartialEq)]
pub struct VaultVersionRow {
    pub seq: i64,
    pub entry_id: String,
    pub entry_created_at: i64,
    pub sealed: Vec<u8>,
    pub replaced_at: i64,
    /// Who put in the value that replaced it: "you" or an agent.
    pub replaced_by: String,
    /// How it was replaced: "replaced", "captured", "restored", …
    pub how: String,
    pub state: String,
}

const COLUMNS: &str = "seq, entry_id, entry_created_at, sealed, replaced_at, replaced_by, how, state";

/// One write of a command's capture (`backend::vault::capture`), committed with
/// the others it made or not at all.
pub enum CaptureWrite {
    /// A new entry.
    Insert(super::vault::VaultRow),
    /// A new sealed value for an entry, only if it is still the incarnation
    /// (`row.created_at`), value (`was`) and plain fields (`was_fields`, which hold who a
    /// login is shared with) that were read; `kept` is the value it replaces, kept as a version.
    Replace { row: super::vault::VaultRow, was: Vec<u8>, was_fields: String, kept: Option<VaultVersionRow> },
}

fn row_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<VaultVersionRow> {
    Ok(VaultVersionRow {
        seq: r.get(0)?,
        entry_id: r.get(1)?,
        entry_created_at: r.get(2)?,
        sealed: r.get(3)?,
        replaced_at: r.get(4)?,
        replaced_by: r.get(5)?,
        how: r.get(6)?,
        state: r.get(7)?,
    })
}

impl Store {
    /// Keeps an earlier value; returns its number. Tests only: versions are kept
    /// in the transaction that replaces the value.
    #[cfg(test)]
    pub fn vault_version_add(&self, v: &VaultVersionRow) -> Result<i64, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO db_vault_versions (entry_id, entry_created_at, sealed, replaced_at, replaced_by, how, state) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![v.entry_id, v.entry_created_at, v.sealed, v.replaced_at, v.replaced_by, v.how, v.state],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// One incarnation's earlier values, newest first.
    pub fn vault_versions(&self, entry_id: &str, entry_created_at: i64) -> Result<Vec<VaultVersionRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM db_vault_versions WHERE entry_id = ?1 AND entry_created_at = ?2 ORDER BY seq DESC"
        ))?;
        let rows = stmt.query_map(params![entry_id, entry_created_at], row_of)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn vault_version_get(&self, seq: i64) -> Result<Option<VaultVersionRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.query_row(&format!("SELECT {COLUMNS} FROM db_vault_versions WHERE seq = ?1"), params![seq], row_of).optional()?)
    }

    /// Makes version `seq` the entry's value, and keeps the value it replaces as
    /// `previous`, in one transaction. Only if the entry still holds `previous`'s
    /// value (same incarnation, same sealed blob): a value written since is never
    /// overwritten unkept. False if anything changed, or `seq` isn't the entry's.
    /// `kept_since` is the retention cutoff: a version replaced before it is past
    /// its time and is never put back, whether or not it has been pruned yet.
    pub fn vault_version_swap(&self, entry_id: &str, seq: i64, previous: &VaultVersionRow, now_ms: i64, kept_since: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction()?;
        let chosen: Option<Vec<u8>> = tx
            .query_row(
                "SELECT sealed FROM db_vault_versions WHERE seq = ?1 AND entry_id = ?2 AND replaced_at >= ?3",
                params![seq, entry_id, kept_since],
                |r| r.get(0),
            )
            .optional()?;
        let Some(sealed) = chosen else { return Ok(false) };
        if tx.execute(
            "UPDATE db_vault_entries SET sealed = ?2, updated_at = ?3 WHERE id = ?1 AND created_at = ?4 AND sealed = ?5",
            params![entry_id, sealed, now_ms, previous.entry_created_at, previous.sealed],
        )? == 0
        {
            return Ok(false);
        }
        tx.execute("DELETE FROM db_vault_versions WHERE seq = ?1", params![seq])?;
        tx.execute(
            "INSERT INTO db_vault_versions (entry_id, entry_created_at, sealed, replaced_at, replaced_by, how, state) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                previous.entry_id,
                previous.entry_created_at,
                previous.sealed,
                previous.replaced_at,
                previous.replaced_by,
                previous.how,
                previous.state
            ],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Saves an edit of an entry: its label, fields, tags and sealed parts, only
    /// if it still holds the sealed value `was` and the fields `was_fields` that were
    /// read (a change to who a login is shared with is a change to its fields, which a
    /// write from an older read must not undo), and keeps `kept` (the value a new one
    /// replaces) in the same transaction. False, with nothing written, if the entry
    /// changed or is gone.
    pub fn vault_update_kept(&self, row: &super::vault::VaultRow, was: &[u8], was_fields: &str, kept: Option<&VaultVersionRow>) -> Result<bool, StoreError> {
        self.vault_update_kept_bound(row, was, was_fields, kept, None)
    }

    pub fn vault_update_kept_bound(&self, row: &super::vault::VaultRow, was: &[u8], was_fields: &str, kept: Option<&VaultVersionRow>, link_id: Option<&str>) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction()?;
        if let Some(link_id) = link_id {
            if !super::vault_account_key::matches_link(&tx, &row.id, link_id)? {
                return Ok(false);
            }
        }
        let n = tx.execute(
            "UPDATE db_vault_entries SET label = ?2, fields = ?3, tags = ?4, sealed = ?5, updated_at = ?6 WHERE id = ?1 AND created_at = ?7 AND sealed = ?8 AND fields = ?9",
            params![row.id, row.label, row.fields, row.tags, row.sealed, row.updated_at, row.created_at, was, was_fields],
        )?;
        if n == 0 {
            return Ok(false);
        }
        if let Some(v) = kept {
            tx.execute(
                "INSERT INTO db_vault_versions (entry_id, entry_created_at, sealed, replaced_at, replaced_by, how, state) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![v.entry_id, v.entry_created_at, v.sealed, v.replaced_at, v.replaced_by, v.how, v.state],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Changes only an entry's `fields`, and only if they are still `was_fields`
    /// and the entry is still the one read (`created_at`, `sealed`): its label,
    /// tags and sealed parts are left as they are. False, with nothing written, if
    /// any of them changed or the entry is gone. For a change that touches no
    /// sealed part (a share), where two overlapping changes must not each succeed
    /// on what the other has since undone.
    pub fn vault_set_fields_if(&self, id: &str, created_at: i64, sealed: &[u8], was_fields: &str, fields: &str, updated_at: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE db_vault_entries SET fields = ?5, updated_at = ?6 WHERE id = ?1 AND created_at = ?2 AND sealed = ?3 AND fields = ?4",
            params![id, created_at, sealed, was_fields, fields, updated_at],
        )?;
        Ok(n > 0)
    }

    /// Commits a capture's writes in one transaction. False, with nothing written,
    /// if an entry it replaces changed or was made again since it was read.
    pub fn vault_capture_commit(&self, writes: &[CaptureWrite]) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction()?;
        for w in writes {
            match w {
                CaptureWrite::Insert(row) => {
                    tx.execute(
                        "INSERT INTO db_vault_entries (id, kind, label, fields, tags, sealed, created_at, updated_at, last_used_at, vault_id) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                        params![row.id, row.kind, row.label, row.fields, row.tags, row.sealed, row.created_at, row.updated_at, row.last_used_at, row.vault_id],
                    )?;
                }
                CaptureWrite::Replace { row, was, was_fields, kept } => {
                    let n = tx.execute(
                        "UPDATE db_vault_entries SET sealed = ?2, updated_at = ?3, fields = ?6 WHERE id = ?1 AND created_at = ?4 AND sealed = ?5 AND fields = ?7",
                        params![row.id, row.sealed, row.updated_at, row.created_at, was, row.fields, was_fields],
                    )?;
                    if n == 0 {
                        // Dropping `tx` rolls back what this capture wrote so far.
                        return Ok(false);
                    }
                    if let Some(v) = kept {
                        tx.execute(
                            "INSERT INTO db_vault_versions (entry_id, entry_created_at, sealed, replaced_at, replaced_by, how, state)                              VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                            params![v.entry_id, v.entry_created_at, v.sealed, v.replaced_at, v.replaced_by, v.how, v.state],
                        )?;
                    }
                }
            }
        }
        tx.commit()?;
        Ok(true)
    }

    /// Keeps a rotation's new value, not yet the entry's (`state` "pending"), and
    /// returns its number; `None` when the entry already has one waiting since
    /// `stale_before` or later (one rotation at a time). An older one waiting is
    /// marked `interrupted`: its rotation never finished (srv stopped).
    pub fn vault_version_pending(&self, v: &VaultVersionRow, stale_before: i64, interrupted: &str) -> Result<Option<i64>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction()?;
        let waiting: i64 = tx.query_row(
            "SELECT COUNT(*) FROM db_vault_versions WHERE entry_id = ?1 AND entry_created_at = ?2 AND state = ?3 AND replaced_at >= ?4",
            params![v.entry_id, v.entry_created_at, v.state, stale_before],
            |r| r.get(0),
        )?;
        if waiting > 0 {
            return Ok(None);
        }
        tx.execute(
            "UPDATE db_vault_versions SET state = ?4 WHERE entry_id = ?1 AND entry_created_at = ?2 AND state = ?3",
            params![v.entry_id, v.entry_created_at, v.state, interrupted],
        )?;
        tx.execute(
            "INSERT INTO db_vault_versions (entry_id, entry_created_at, sealed, replaced_at, replaced_by, how, state) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![v.entry_id, v.entry_created_at, v.sealed, v.replaced_at, v.replaced_by, v.how, v.state],
        )?;
        let seq = tx.last_insert_rowid();
        tx.commit()?;
        Ok(Some(seq))
    }

    /// Marks every version in `from` replaced before `before_ms` as `to` (a
    /// rotation's pending value that never finished); returns how many.
    pub fn vault_versions_restate_before(&self, from: &str, before_ms: i64, to: &str) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute("UPDATE db_vault_versions SET state = ?3 WHERE state = ?1 AND replaced_at < ?2", params![from, before_ms, to])?)
    }

    /// Deletes version `seq` (a rotation's value no service ever saw).
    pub fn vault_version_delete(&self, seq: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM db_vault_versions WHERE seq = ?1", params![seq])?;
        Ok(())
    }

    /// Sets version `seq`'s state (a rotation that failed); false if it is gone.
    pub fn vault_version_mark(&self, seq: i64, state: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute("UPDATE db_vault_versions SET state = ?2 WHERE seq = ?1", params![seq, state])? > 0)
    }

    /// Deletes the versions replaced before `before_ms`; returns how many. A version a sync conflict kept (`state` starts
    /// with `kept_prefix`) is not pruned: the person settles it. Nor is one in state `waiting`, which may be the only value
    /// that works where it was sent.
    pub fn vault_versions_prune(&self, before_ms: i64, kept_prefix: &str, waiting: &str) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute("DELETE FROM db_vault_versions WHERE replaced_at < ?1 AND substr(state, 1, length(?2)) != ?2 AND state != ?3", params![before_ms, kept_prefix, waiting])?)
    }

    /// Sets version `seq`'s state and the time its 7 days count from.
    pub fn vault_version_restate(&self, seq: i64, state: &str, at_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute("UPDATE db_vault_versions SET state = ?2, replaced_at = ?3 WHERE seq = ?1", params![seq, state, at_ms])?;
        Ok(())
    }

    /// Moves every version of one incarnation in state `from` to `to`, its 7 days counting from `at_ms`.
    pub fn vault_versions_restate_of(&self, entry_id: &str, entry_created_at: i64, from: &str, to: &str, at_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE db_vault_versions SET state = ?4, replaced_at = ?5 WHERE entry_id = ?1 AND entry_created_at = ?2 AND state = ?3",
            params![entry_id, entry_created_at, from, to, at_ms],
        )?;
        Ok(())
    }

    /// How many of each entry's earlier values a sync conflict kept (`state` starts with `kept_prefix`), for the pane's list.
    pub fn vault_kept_counts(&self, kept_prefix: &str) -> Result<std::collections::HashMap<String, (i64, u32)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT entry_id, entry_created_at, COUNT(*) FROM db_vault_versions WHERE substr(state, 1, length(?1)) = ?1 GROUP BY entry_id, entry_created_at")?;
        let rows = stmt.query_map([kept_prefix], |r| Ok((r.get::<_, String>(0)?, (r.get::<_, i64>(1)?, r.get::<_, u32>(2)?))))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// How many earlier values each entry has, for the pane's list.
    pub fn vault_version_counts(&self) -> Result<std::collections::HashMap<String, (i64, u32)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT entry_id, entry_created_at, COUNT(*) FROM db_vault_versions GROUP BY entry_id, entry_created_at")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get::<_, i64>(1)?, r.get::<_, u32>(2)?))))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

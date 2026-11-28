// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Scrubbing the write-ahead log (SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md §6.2).
//!
//! A deleted row's old page versions stay in the WAL file after the delete: the
//! frames are copied back to the database, but the file keeps their bytes until the
//! log is overwritten or the file is cut. `PRAGMA wal_checkpoint(TRUNCATE)` cuts the
//! file, which releases its blocks without overwriting them, so for a removal that
//! has to be real the log is overwritten in place first.
//!
//! The overwrite is only safe when no other process can use the log meanwhile. SQLite lets a reader
//! hold a place in the log that a checkpoint of another process has already copied back, and neither
//! `BEGIN IMMEDIATE` nor an empty backlog keeps such a reader out: zeroing the file under it fails
//! its next read with "database disk image is malformed". So the scrub runs only when this srv is
//! the only one with the store open (`others`, as `reclaim` asks it); with another srv running it
//! does not run and says so. The readers and the checkpointer of this process are the ones the steps
//! below keep out: its checkpoints are held off by `hold_pass`, so a reader of this process cannot
//! have its frames copied back behind its back.
//!
//! The order matters, and each step is what makes the next one safe:
//!
//! 0. No other srv has the store open.
//! 1. `wal_checkpoint(RESTART)` copies every frame back to the database and waits for
//!    the readers still on the log, so nothing in the file is needed any more.
//! 2. `BEGIN IMMEDIATE` takes the one write lock, so no writer starts a new log
//!    while the file is overwritten.
//! 3. The WAL index must still say nothing is waiting (a writer may have slipped in
//!    between 1 and 2); if it does, the scrub stops and reports it did not run.
//! 4. The file is overwritten with zeros in place and synced. A zeroed header is an
//!    empty log to SQLite, and the next writer starts a log of its own at offset 0.
//! 5. The lock is released and the file is cut with `TRUNCATE`, so the disk space
//!    comes back (it now holds only zeros).

use super::checkpointer::{sidecar, wal_backlog, JOURNAL_SIZE_LIMIT, SECURE_DELETE};
use super::core::FileStore;
use crate::backend::storage::error::StoreError;
use rusqlite::Connection;
use std::io::Write;
use std::path::Path;

impl FileStore {
    /// Make the old page versions in this store's write-ahead log unrecoverable: call it
    /// after a deletion-class step (a session removal, a swap, a copy's deletion).
    ///
    /// `Ok(true)`: the log holds nothing a deleted value could be read from (it was
    /// overwritten and cut, or there was no log). `Ok(false)`: it did not run, because
    /// another srv has the store open (`others` names it: `framer::other_srv`), or
    /// readers or another writer were in the way within the busy timeout; nothing is
    /// harmed and the caller tries again later. An in-memory store has no log.
    ///
    /// It runs on a connection of its own, so this store's writer mutex is not held
    /// while it waits for other connections.
    pub fn scrub_wal(&self, others: impl Fn() -> Option<String>) -> Result<bool, StoreError> {
        let Some(db) = self.path().map(Path::to_path_buf) else { return Ok(true) };
        // 0. Another srv's checkpoint could copy back frames a reader of its own still needs.
        if let Some(who) = others() {
            tracing::debug!(%who, "history store: the log is not scrubbed while another srv is running");
            return Ok(false);
        }
        let wal = sidecar(&db, "-wal");
        let shm = sidecar(&db, "-shm");
        // The background checkpointer must not start a pass of its own meanwhile: SQLite
        // refuses a second checkpoint of a database at once, and ours would then copy nothing.
        let _pass = self.checkpointer.as_ref().map(|c| c.hold_pass());
        let conn = Connection::open(&db)?;
        conn.execute_batch(&format!("PRAGMA busy_timeout=5000; {JOURNAL_SIZE_LIMIT} {SECURE_DELETE}"))?;

        // 1. Everything copied back, readers off the log.
        let (busy, _, _): (i64, i64, i64) =
            conn.query_row("PRAGMA wal_checkpoint(RESTART)", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        if busy != 0 {
            return Ok(false);
        }
        // 2. The write lock, so no new log starts under the overwrite.
        match conn.execute_batch("BEGIN IMMEDIATE") {
            Ok(()) => {}
            Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == rusqlite::ErrorCode::DatabaseBusy => return Ok(false),
            Err(e) => return Err(e.into()),
        }
        // 3. Still nothing waiting in the log (and the index readable: if it is not, we cannot tell).
        let scrubbed = if wal_backlog(&shm) == Some(0) { zero_in_place(&wal) } else { Ok(false) };
        let _ = conn.execute_batch("ROLLBACK");
        let scrubbed = match scrubbed {
            Ok(done) => done,
            Err(e) => return Err(StoreError::Other(format!("overwriting the write-ahead log: {e}"))),
        };
        if scrubbed {
            // 5. Give the (zeroed) blocks back. Busy is fine: the next TRUNCATE finishes.
            let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get::<_, i64>(0));
        }
        Ok(scrubbed)
    }
}

/// Overwrite the whole file with zeros where it is, then sync. `Ok(true)` when it was
/// overwritten or is not there; the file is not created, resized or cut.
fn zero_in_place(path: &Path) -> std::io::Result<bool> {
    let len = match std::fs::metadata(path) {
        Ok(meta) => meta.len(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(true),
        Err(e) => return Err(e),
    };
    if len == 0 {
        return Ok(true);
    }
    let mut file = std::fs::OpenOptions::new().write(true).open(path)?;
    let zeros = vec![0u8; 1 << 20];
    let mut left = len;
    while left > 0 {
        let n = left.min(zeros.len() as u64) as usize;
        file.write_all(&zeros[..n])?;
        left -= n as u64;
    }
    file.sync_all()?;
    Ok(true)
}

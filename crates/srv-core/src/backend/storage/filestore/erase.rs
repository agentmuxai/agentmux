// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Removing a whole copy of the transcript store so its bytes are gone, not just unlinked.
//!
//! A deleted file keeps its bytes in the disk blocks it held until something reuses them. A copy
//! of the conversation store (the rewrite a reclaim or a repair builds, the original it replaces,
//! its write-ahead log) is a second copy of what people said, so it is **overwritten with zeros in
//! place, flushed to the disk, and only then unlinked** (`SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md`
//! §6.3). The same rule `transcript::provider_end` applies to a provider's session files.
//!
//! What it does not reach: a drive or file system that keeps old blocks (wear levelling,
//! copy-on-write, a snapshot by the operating system or a backup program). The spec's §6.5 says so.

use std::io::Write;
use std::path::Path;

use rusqlite::{Connection, OpenFlags};

use super::reclaim::sidecar;

/// Zeros written per call; the file is overwritten in place, never grown.
const CHUNK: usize = 1 << 20;

/// Overwrite `path` with zeros, flush it to the disk, then unlink it.
///
/// - A path that does not exist is done (`Ok`).
/// - A link is unlinked without being followed: the file it points at is not touched.
/// - Anything that is not a file (a folder) is refused.
/// - The file is opened once for writing with the sharing the standard library uses on Windows
///   (read, write and delete), so a database another connection still holds open can be
///   overwritten and unlinked; a refusal (permissions) is returned and the file stays, as it was.
pub fn erase_file(path: &Path) -> std::io::Result<()> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if meta.file_type().is_symlink() {
        return std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path));
    }
    if !meta.is_file() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "a copy to erase is not a file"));
    }
    let size = meta.len();
    {
        let mut f = std::fs::OpenOptions::new().write(true).open(path)?;
        let zeros = vec![0u8; CHUNK.min(size.max(1) as usize)];
        let mut left = size;
        while left > 0 {
            let n = left.min(zeros.len() as u64) as usize;
            f.write_all(&zeros[..n])?;
            left -= n as u64;
        }
        f.sync_all()?;
    }
    #[cfg(test)]
    seen::record(path, size);
    std::fs::remove_file(path)
}

/// Flush `path` to the disk, and where the platform allows it the folder holding it (so the file's
/// name is durable too). The caller does this to a replacement **before** it destroys what the
/// replacement replaces: a power loss must never find the original zeroed and the replacement not yet
/// on the disk. On Windows the folder cannot be opened for a flush; the file's own flush is what it gets.
pub fn sync_to_disk(path: &Path) -> std::io::Result<()> {
    std::fs::OpenOptions::new().write(true).open(path)?.sync_all()?;
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        std::fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}

/// Fold a store's log into its file and flush the file (and, where the platform allows, its folder)
/// to the disk. A rewrite or a rebuild is written without per-write flushes, so until this runs a power
/// loss could leave the swapped-in store short while the original, once erased, is already zeros. It
/// never creates a store: one that is not there is an error.
pub fn make_store_durable(db: &Path) -> std::io::Result<()> {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(|e| std::io::Error::other(e.to_string()))?;
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())).map_err(|e| std::io::Error::other(e.to_string()))?;
    drop(conn);
    sync_to_disk(db)
}

/// Erase `path` and its `-wal` and `-shm` files. It never fails the caller: a file that cannot be
/// overwritten is still unlinked, which is what these call sites did before (the bytes then stay in
/// free space until reused), and the refusal is logged.
pub fn erase_database(path: &Path) {
    for file in [path.to_path_buf(), sidecar(path, "-wal"), sidecar(path, "-shm")] {
        if let Err(e) = erase_file(&file) {
            tracing::warn!(file = %file.display(), error = %e, "history: a copy could not be overwritten before it was removed; removing it as it is");
            let _ = std::fs::remove_file(&file);
        }
    }
}

/// What the tests can see: each file erased on this thread, and whether it read back as only zeros
/// at the moment before it was unlinked.
#[cfg(test)]
pub mod seen {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    thread_local! {
        static LOG: RefCell<Vec<(PathBuf, u64, bool)>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn record(path: &Path, size: u64) {
        let zeroed = std::fs::read(path).map(|b| b.len() as u64 == size && b.iter().all(|x| *x == 0)).unwrap_or(false);
        LOG.with(|l| l.borrow_mut().push((path.to_path_buf(), size, zeroed)));
    }

    /// Take what this thread has erased since the last call.
    pub fn take() -> Vec<(PathBuf, u64, bool)> {
        LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
    }
}

#[cfg(test)]
#[path = "tests_erase.rs"]
mod tests;

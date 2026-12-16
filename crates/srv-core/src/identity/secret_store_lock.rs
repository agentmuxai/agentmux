// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The turn the headless file store takes before it writes (`secret_store::file`): an in-process lock and an OS lock on
//! a file in the secrets folder, so two srv processes sharing one folder cannot overwrite each other's entries.

use std::path::Path;

/// The name of the lock file in the secrets folder. It is not an entry (an entry's name is 64 hex digits) and not
/// a temp file, so no pass over the folder touches it, and it is never removed: deleting it while another writer
/// waits would give two writers two different locks.
pub(super) const LOCK_FILE: &str = ".lock";

/// How long a write waits for another writer's turn. A turn is one small file's read, seal and rename.
const LOCK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const LOCK_RETRY: std::time::Duration = std::time::Duration::from_millis(10);

/// Holds the store's write turn: this process's lock and the OS lock on the folder's lock file.
/// Both are released when it is dropped (the OS drops the file lock if its holder dies).
pub(super) struct Turn {
    _file: Option<std::fs::File>,
    _process: std::sync::MutexGuard<'static, ()>,
}

/// Serializes the store's writes (a put, a delete, a sealing pass), so two of them can never
/// overwrite one another: the sealing pass reads a file, seals it and renames it back. The
/// in-process lock keeps this process's writers apart; an exclusive OS lock on `dir`'s lock file
/// keeps them apart from another srv sharing the folder (an installed instance and a dev one),
/// which would otherwise let the older value win.
pub(super) fn writing(dir: &Path) -> Result<Turn, String> {
    writing_within(dir, LOCK_TIMEOUT)
}

pub(super) fn writing_within(dir: &Path, timeout: std::time::Duration) -> Result<Turn, String> {
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let process = WRITING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = match opts.open(dir.join(LOCK_FILE)) {
        Ok(file) => file,
        // No folder yet: nothing is stored to race over, and a write fails on its own.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Turn { _file: None, _process: process }),
        Err(e) => return Err(format!("secret store lock failed: {e}")),
    };
    let started = std::time::Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Turn { _file: Some(file), _process: process }),
            Err(std::fs::TryLockError::WouldBlock) if started.elapsed() < timeout => std::thread::sleep(LOCK_RETRY),
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err("secret store is locked by another AgentMux process".to_string())
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(format!("secret store lock failed: {e}")),
        }
    }
}

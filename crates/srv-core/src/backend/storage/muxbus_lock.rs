// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The bounded wait on this process's MuxBus credential lock.
//!
//! The lock is held across OS-keychain calls (see `muxbus.rs`), and a keychain
//! **write** has no cancellation: it is a blocking platform call, and a locked
//! Linux Secret Service can hold it for hours. A plain `lock()` therefore lets
//! one stuck write take every reader with it — the reconnect loop,
//! `muxbus.status`, the broker's freshness check and sign-out — and each of
//! those waiters occupies a `spawn_blocking` thread, so enough of them starve
//! the blocking pool and unrelated handlers that use it appear hung too.
//!
//! [`lock_keychain`] waits at most [`LOCAL_LOCK_WAIT`] and then answers
//! [`KEYRING_BUSY`]: a status the callers can carry to the person, naming the
//! fix (unlock the keyring), instead of waiting for ever. The stuck write is
//! left to finish on its own thread; nothing here tries to cancel it.

use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use super::error::StoreError;

/// How long a MuxBus read or clear waits for another thread of this process to
/// leave the keychain. Long enough that an operation that is merely slow (a
/// healthy keychain write is milliseconds) is never cut off; short enough that
/// a keychain call which cannot finish is not waited on for ever.
pub(super) const LOCAL_LOCK_WAIT: Duration = Duration::from_secs(2);

/// How long a **save** waits. Longer than a read or a clear on purpose: a save
/// carries credentials that exist only in memory (a finished sign-in), so
/// giving up on the lock would cost the person another browser sign-in, while
/// a read has nothing to lose by answering "busy". Long enough to wait out the
/// slowest keychain read `secret_store` allows (15 s) and a refresh beside it.
pub(super) const SAVE_LOCK_WAIT: Duration = Duration::from_secs(60);

/// What a read, save or clear says when the process lock is still held after
/// its wait. Almost always a keychain call that cannot finish — a locked Linux
/// Secret Service waiting on a prompt nobody answers — so the sentence names
/// the person's own fix. Shared so the reconnect loop can pass the same words
/// to the status bar (the "unlock your keyring" notice).
pub const KEYRING_BUSY: &str = "the MuxBus sign-in store is busy — a keychain operation is still waiting, most likely a locked keyring; unlock your keyring and try again";

/// Take `lock`, waiting at most `wait`.
///
/// Never a plain `lock()`: one keychain call that cannot finish must not take
/// every MuxBus reader with it. `wait` is the caller's own patience — a save
/// waits longer than a read, because it has credentials to keep.
pub(super) fn lock_keychain(lock: &Mutex<()>, wait: Duration) -> Result<MutexGuard<'_, ()>, StoreError> {
    let deadline = Instant::now() + wait;
    loop {
        match lock.try_lock() {
            Ok(guard) => return Ok(guard),
            // A panic elsewhere must not turn every later sign-in into an
            // error: the lock guards no value, so its contents are the unit.
            Err(TryLockError::Poisoned(poisoned)) => return Ok(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(TryLockError::WouldBlock) => {
                tracing::warn!(
                    waited_ms = wait.as_millis() as u64,
                    "muxbus: the credential lock is still held; answering that the store is busy"
                );
                return Err(StoreError::Other(KEYRING_BUSY.to_string()));
            }
        }
    }
}

/// Whether `err` is [`KEYRING_BUSY`]: the store answered "another keychain
/// operation is still inside", not "there is no sign-in".
pub(super) fn is_busy(err: &StoreError) -> bool {
    matches!(err, StoreError::Other(message) if message.as_str() == KEYRING_BUSY)
}

/// Run `op` again while it answers [`KEYRING_BUSY`], for at most `wait`.
///
/// For callers where a busy store must not read as "no credential" (a GitHub
/// connect, LAN pairing, the backfill's skip check), whatever a transient
/// busy answer might otherwise be mistaken for. Each attempt waits its own
/// [`LOCAL_LOCK_WAIT`] inside `op`, so this gives up shortly after `wait`.
pub(super) fn wait_out_busy<T>(mut op: impl FnMut() -> Result<T, StoreError>, wait: Duration) -> Result<T, StoreError> {
    let deadline = Instant::now() + wait;
    loop {
        match op() {
            Err(e) if is_busy(&e) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            other => return other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::store::Store;
    use std::sync::Arc;

    /// A keychain write that cannot finish (a locked Linux Secret Service has
    /// no cancellation) holds the process lock; a read must still come back,
    /// saying why, instead of queueing behind it.
    #[test]
    fn a_read_does_not_wait_for_ever_behind_a_stuck_keychain_write() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let held = store.muxbus_save_lock.lock().unwrap();
        let reader = store.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(reader.muxbus_load());
        });
        let started = std::time::Instant::now();
        let got = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("a read must not wait for ever");
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "took {:?}", started.elapsed());
        drop(held);
        let err = got.expect_err("a busy store is an error, not a sign-out").to_string();
        assert!(err.contains("unlock your keyring"), "{err}");
    }

    /// A busy store is retried, so "busy" is never mistaken for "no sign-in".
    #[test]
    fn a_busy_answer_is_retried_until_it_clears() {
        let mut calls = 0;
        let out = wait_out_busy(
            || {
                calls += 1;
                if calls < 3 {
                    Err(StoreError::Other(KEYRING_BUSY.to_string()))
                } else {
                    Ok(7)
                }
            },
            Duration::from_secs(5),
        );
        assert_eq!(out.unwrap(), 7);
        assert_eq!(calls, 3);
    }

    /// And a store that stays busy stops at the bound instead of waiting for ever.
    #[test]
    fn a_busy_answer_that_never_clears_stops_at_the_bound() {
        let started = Instant::now();
        let out = wait_out_busy(
            || Err::<(), _>(StoreError::Other(KEYRING_BUSY.to_string())),
            Duration::from_millis(150),
        );
        assert!(out.is_err());
        assert!(started.elapsed() >= Duration::from_millis(140), "gave up early: {:?}", started.elapsed());
    }
}

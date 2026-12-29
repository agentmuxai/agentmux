// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether the stored cloud sign-in can be read, and how long to wait before the next try once it could not.
//!
//! Many parts of srv load the sign-in, each when it has something to send. While the keyring is locked, silent or gone,
//! every one of those would be a try of its own. They share one instead: the first failure is kept, and whoever asks is
//! given it until the next try is due. The wait grows to a minute. An unlock ends it at once.
//!
//! The read of the stored sign-in itself is here too, so that every load goes through that.

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rusqlite::params;

use super::error::StoreError;
use super::muxbus::{current_row_id, MuxBusCredentials};
use super::store::Store;

/// The longest wait between two tries.
const LONGEST: Duration = Duration::from_secs(60);

/// The wait after the `tries`th failure in a row. None after the first: a single failure is often a passing one.
fn wait_after(tries: u32) -> Duration {
    match tries {
        0 | 1 => Duration::ZERO,
        n => Duration::from_secs(1u64 << (n - 2).min(6)).min(LONGEST),
    }
}

struct Unreadable {
    /// When it stopped being readable, in milliseconds since 1970.
    since_ms: i64,
    why: String,
    tries: u32,
    again_at: Instant,
    /// The keyring was locked at the last try, so an unlock is worth trying at once.
    for_the_lock: bool,
}

#[derive(Default)]
pub(crate) struct SignInReads(Mutex<Option<Unreadable>>);

impl SignInReads {
    fn state(&self) -> MutexGuard<'_, Option<Unreadable>> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The last failure, to be given instead of trying, while the next try is not yet due. `locked` is asked only
    /// when the last failure was the lock's: an unlock makes the try due.
    pub(crate) fn not_yet(&self, now: Instant, locked: impl FnOnce() -> bool) -> Option<String> {
        let (why, for_the_lock) = {
            let state = self.state();
            let held = state.as_ref().filter(|held| now < held.again_at)?;
            (held.why.clone(), held.for_the_lock)
        };
        if for_the_lock && !locked() {
            return None;
        }
        Some(why)
    }

    /// A try failed. Said once, when the sign-in stops being readable, not once a try.
    pub(crate) fn failed(&self, now: Instant, now_ms: i64, why: &str, for_the_lock: bool) {
        let mut state = self.state();
        let (since_ms, tries) = state.as_ref().map_or((now_ms, 0), |held| (held.since_ms, held.tries));
        if tries == 0 {
            tracing::warn!(error = %why, "muxbus: the stored sign-in can't be read; it is tried again after growing waits");
        }
        let tries = tries.saturating_add(1);
        *state = Some(Unreadable { since_ms, why: why.to_string(), tries, again_at: now + wait_after(tries), for_the_lock });
    }

    /// The sign-in was read or written, or there is none to read.
    pub(crate) fn readable(&self) {
        if self.state().take().is_some() {
            tracing::info!("muxbus: the stored sign-in can be read again");
        }
    }

    /// Since when the sign-in could not be read, and why. `None` while it can, and as soon as an unlock has taken
    /// the reason away, before the next read has said so.
    pub(crate) fn unreadable(&self, locked: impl FnOnce() -> bool) -> Option<(i64, String)> {
        let (since_ms, why, for_the_lock) = {
            let state = self.state();
            let held = state.as_ref()?;
            (held.since_ms, held.why.clone(), held.for_the_lock)
        };
        if for_the_lock && !locked() {
            return None;
        }
        Some((since_ms, why))
    }
}

impl Store {
    /// A row that says this store is signed in, its tokens left to the keychain.
    #[cfg(test)]
    pub(crate) fn muxbus_row_for_test(&self) {
        let sql = "INSERT OR REPLACE INTO db_muxbus_credentials (id, cognito_domain, client_id, user_sub) VALUES (?1, 'd', 'c', 'u')";
        self.conn.lock().unwrap().execute(sql, params![current_row_id()]).unwrap();
    }

    /// Since when the stored sign-in could not be read (milliseconds since 1970), and why. `None` while it can.
    pub fn muxbus_unreadable(&self) -> Option<(i64, String)> {
        self.sign_in_reads.unreadable(crate::identity::linux_keyring::is_locked)
    }

    /// [`Self::muxbus_read_locked`]. With `wait`, a read that failed is not tried again before its next try is due.
    pub(super) fn muxbus_read_stored(&self, allow_migration: bool, wait: bool) -> Result<Option<MuxBusCredentials>, StoreError> {
        let row_id = current_row_id();
        let row = {
            let conn = self.conn.lock().unwrap();
            let mut stmt = conn.prepare(
                "SELECT cognito_domain, client_id, access_token, refresh_token, id_token,
                        expires_at, user_email, user_sub
                 FROM db_muxbus_credentials WHERE id = ?1",
            )?;
            match stmt.query_row(params![row_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?, // legacy plaintext access_token (pre-keychain rows)
                    row.get::<_, String>(3)?, // legacy plaintext refresh_token
                    row.get::<_, String>(4)?, // legacy plaintext id_token
                    row.get::<_, i64>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                ))
            }) {
                Ok(r) => r,
                // Signed out or deleted: there is nothing that can't be read.
                Err(rusqlite::Error::QueryReturnedNoRows) => {
                    self.sign_in_reads.readable();
                    return Ok(None);
                }
                Err(e) => return Err(e.into()),
            }
        };
        let (cognito_domain, client_id, legacy_access, legacy_refresh, legacy_id, expires_at, user_email, user_sub) = row;
        if wait {
            if let Some(why) = self.sign_in_reads.not_yet(std::time::Instant::now(), crate::identity::linux_keyring::is_locked) {
                return Err(StoreError::Other(why));
            }
        }

        // Refused whatever the row's columns hold: the keyring is read before them, and moving them into it is a write,
        // which asks to unlock too. They aren't used instead: beside a newer entry they may be a replaced sign-in.
        let tokens = crate::identity::linux_keyring::refuse_while_locked()
            .map_err(|e| StoreError::Other(e.into()))
            .and_then(|()| self.muxbus_load_tokens(allow_migration, &legacy_access, &legacy_refresh, &legacy_id, &user_sub));
        let tokens = match tokens {
            Ok(tokens) => tokens,
            Err(e) => {
                let why = match &e {
                    StoreError::Other(words) => words.clone(),
                    other => other.to_string(),
                };
                let for_the_lock = crate::identity::linux_keyring::is_locked();
                self.sign_in_reads.failed(std::time::Instant::now(), agentmux_common::time::now_ms(), &why, for_the_lock);
                return Err(e);
            }
        };
        self.sign_in_reads.readable();
        crate::backend::transcript::withhold_sources::cloud_sign_in(&tokens.access_token, &tokens.refresh_token, &tokens.id_token, expires_at);

        Ok(Some(MuxBusCredentials {
            cognito_domain,
            client_id,
            access_token: tokens.access_token,
            refresh_token: tokens.refresh_token,
            id_token: tokens.id_token,
            expires_at,
            user_email,
            user_sub,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn the_wait_grows_and_stops_at_a_minute() {
        assert_eq!((1..=10).map(|n| wait_after(n).as_secs()).collect::<Vec<_>>(), [0, 1, 2, 4, 8, 16, 32, 60, 60, 60]);
        assert_eq!(wait_after(u32::MAX), LONGEST);
    }

    #[test]
    fn a_failure_is_given_again_until_the_next_try_is_due() {
        let reads = SignInReads::default();
        let start = Instant::now();
        assert_eq!(reads.not_yet(start, || false), None, "nothing has failed");
        reads.failed(start, 1_000, "no answer", false);
        assert_eq!(reads.not_yet(start, || false), None, "one failure is tried again at once");
        reads.failed(start, 2_000, "no answer", false);
        assert_eq!(reads.not_yet(start, || panic!("not the lock's failure")).as_deref(), Some("no answer"));
        assert_eq!(reads.not_yet(start + secs(1), || false), None, "the next try is due");
        assert_eq!(reads.unreadable(|| false), Some((1_000, "no answer".to_string())), "since the first failure");
        reads.readable();
        assert_eq!(reads.unreadable(|| false), None);
        assert_eq!(reads.not_yet(start, || false), None);
    }

    #[test]
    fn an_unlock_makes_the_next_try_due_at_once() {
        let reads = SignInReads::default();
        let start = Instant::now();
        for _ in 0..10 {
            reads.failed(start, 1_000, "locked", true);
        }
        assert_eq!(reads.not_yet(start + secs(59), || true).as_deref(), Some("locked"));
        assert_eq!(reads.not_yet(start, || false), None);
        assert_eq!(reads.unreadable(|| false), None, "no longer said once unlocked");
    }
}

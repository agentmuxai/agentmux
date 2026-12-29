// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether the stored cloud sign-in can be read, and how long to wait before the next try once it could not.
//!
//! Many parts of srv load the sign-in, each when it has something to send. While the keyring is locked, silent or gone,
//! every one of those would be a try of its own. They share one instead: the first failure is kept, and whoever asks is
//! given it until the next try is due. The wait grows to a minute. An unlock ends it at once.

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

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

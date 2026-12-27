// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Jobs that shutdown waits for by name, because cutting one would leave what it writes half made.
//!
//! The runtime does not wait long for blocking tasks at exit (`bootstrap/runtime_end.rs`). A job holds its name here
//! from its first change to its last, and `shut_down` waits for every held name beside the agents' teardown, so quit
//! takes no longer for it.

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

/// How often the wait looks again.
const LOOK_EVERY: Duration = Duration::from_millis(50);

pub(crate) struct Holds(Mutex<Vec<&'static str>>);

/// The holds shutdown waits for.
pub(crate) static QUIT_HOLDS: Holds = Holds::new();

/// Lasts as long as the job. Move it into the job's own blocking closure: whoever awaits the job may be dropped first.
#[must_use]
pub(crate) struct Hold<'a> {
    holds: &'a Holds,
    job: &'static str,
}

impl Holds {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    pub(crate) fn hold(&self, job: &'static str) -> Hold<'_> {
        self.held().push(job);
        Hold { holds: self, job }
    }

    /// Waits for every held job, at most `cap`. Returns the names still held when it ran out.
    pub(crate) async fn wait(&self, cap: Duration) -> Vec<&'static str> {
        let all_done = async {
            while !self.held().is_empty() {
                tokio::time::sleep(LOOK_EVERY).await;
            }
        };
        let _ = tokio::time::timeout(cap, all_done).await;
        self.held().clone()
    }

    fn held(&self) -> MutexGuard<'_, Vec<&'static str>> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        let mut held = self.holds.held();
        if let Some(at) = held.iter().position(|job| *job == self.job) {
            held.remove(at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn nothing_held_is_no_wait() {
        let holds = Holds::new();
        assert!(holds.wait(Duration::ZERO).await.is_empty());
    }

    #[tokio::test]
    async fn the_wait_lasts_until_the_last_hold_goes() {
        static HOLDS: Holds = Holds::new();
        let first = HOLDS.hold("an export");
        let second = HOLDS.hold("an export");
        let waiting = tokio::spawn(async { HOLDS.wait(Duration::from_secs(30)).await });
        drop(first);
        tokio::time::sleep(LOOK_EVERY * 3).await;
        assert!(!waiting.is_finished(), "one job of the same name is still running");
        drop(second);
        assert!(waiting.await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn at_the_cap_it_names_what_is_left() {
        let holds = Holds::new();
        let _held = holds.hold("an import");
        assert_eq!(holds.wait(LOOK_EVERY).await, ["an import"]);
    }
}

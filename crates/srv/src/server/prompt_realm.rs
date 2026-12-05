// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The wait between a first-use sign-in at a site's HTTP prompt and writing its realm onto the login.
//!
//! The browser gives no signal that a site accepted the sign-in it was handed. What it does show is a refusal: a site
//! that refuses asks again, at once, for the same prompt. So the realm is written only when nothing asked again for a
//! while after the answer. Any new question for the same site and realm, and a refusal the host reports, ends the wait
//! and writes nothing, so a repeated 401 never records a realm and never leaves a half-trusted login behind.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;
use std::time::Duration;

use parking_lot::Mutex;

use crate::backend::vault::signins::Space;

/// How long after the answer the realm is written if nothing asked again. Longer than the host's window for treating a
/// repeated prompt as a refusal (15 seconds), so a refusal always comes first.
const COMMIT_AFTER_MS: u64 = 20_000;

static AFTER_MS: AtomicU64 = AtomicU64::new(COMMIT_AFTER_MS);
static GENERATION: AtomicU64 = AtomicU64::new(1);
/// The answers waiting, by the site and realm they were for, with the generation that armed them.
static WAITING: LazyLock<Mutex<HashMap<String, u64>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn key(s: &Space) -> String {
    format!("{}\n{}\n{}\n{}", s.profile, s.origin, s.realm, s.proxy)
}

/// The wait the next answer gets.
pub(crate) fn commit_after() -> Duration {
    Duration::from_millis(AFTER_MS.load(Ordering::Relaxed))
}

/// Tests only: a short wait, so a test need not sit through the real one.
#[cfg(test)]
pub(crate) fn set_commit_after_for_tests(d: Duration) {
    AFTER_MS.store(d.as_millis() as u64, Ordering::Relaxed);
}

/// An answer was given for `s`: after `after`, `commit` runs unless the wait was ended first (by [`cancel`], or by
/// another answer for the same site and realm, which replaces this one).
pub(crate) fn arm(s: &Space, after: Duration, commit: impl FnOnce() + Send + 'static) {
    let (key, generation) = (key(s), GENERATION.fetch_add(1, Ordering::Relaxed));
    WAITING.lock().insert(key.clone(), generation);
    tokio::spawn(async move {
        tokio::time::sleep(after).await;
        let mine = {
            let mut waiting = WAITING.lock();
            let mine = waiting.get(&key) == Some(&generation);
            if mine {
                waiting.remove(&key);
            }
            mine
        };
        if mine {
            commit();
        }
    });
}

/// The site asked again for `s` (or refused what it was given): nothing is written. Returns whether one was waiting.
pub(crate) fn cancel(s: &Space) -> bool {
    WAITING.lock().remove(&key(s)).is_some()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;

    use super::*;

    fn space(realm: &str) -> Space {
        Space { profile: "personal".into(), origin: "https://intranet.example.com".into(), realm: realm.into(), proxy: false }
    }

    fn counter() -> (Arc<AtomicUsize>, impl FnOnce() + Send + 'static) {
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        (n, move || {
            n2.fetch_add(1, Ordering::SeqCst);
        })
    }

    #[tokio::test]
    async fn an_answer_nobody_asked_again_about_is_committed_once_after_the_wait() {
        let (n, commit) = counter();
        arm(&space("pr-commit"), Duration::from_millis(30), commit);
        assert_eq!(n.load(Ordering::SeqCst), 0, "not at once: the site has not been heard from");
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert_eq!(n.load(Ordering::SeqCst), 1);
        assert!(!cancel(&space("pr-commit")), "nothing is left waiting");
    }

    #[tokio::test]
    async fn a_refusal_or_a_new_question_ends_the_wait_and_writes_nothing() {
        let (n, commit) = counter();
        arm(&space("pr-cancel"), Duration::from_millis(80), commit);
        assert!(cancel(&space("pr-cancel")));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(n.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_second_answer_for_the_same_prompt_replaces_the_first_and_only_it_commits() {
        let (first, c1) = counter();
        let (second, c2) = counter();
        arm(&space("pr-replace"), Duration::from_millis(60), c1);
        arm(&space("pr-replace"), Duration::from_millis(120), c2);
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!((first.load(Ordering::SeqCst), second.load(Ordering::SeqCst)), (0, 1));
    }

    #[tokio::test]
    async fn another_site_or_realm_is_not_ended_by_it() {
        let (n, commit) = counter();
        arm(&space("pr-keep"), Duration::from_millis(60), commit);
        assert!(!cancel(&space("pr-other")));
        assert!(!cancel(&Space { origin: "https://other.example.com".into(), ..space("pr-keep") }));
        assert!(!cancel(&Space { profile: "profile:p-0123456789ab".into(), ..space("pr-keep") }));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(n.load(Ordering::SeqCst), 1);
    }
}

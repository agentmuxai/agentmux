// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The two memories a first-use sign-in at a site's HTTP prompt needs: what was offered (a `Fill` answers only a question
//! `Lookup` just asked), and the wait between the answer and writing its realm onto the login.
//!
//! The browser gives no signal that a site accepted the sign-in it was handed. What it does show is a refusal: a site
//! that refuses asks again, at once, for the same prompt. So the realm is written only when nothing asked again for a
//! while after the answer. Any new question for the same site and realm, and a refusal the host reports, ends the wait
//! and writes nothing, so a repeated 401 never records a realm and never leaves a half-trusted login behind.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use crate::backend::vault::signins::Space;

/// How long after the answer the realm is written if nothing asked again. Longer than the host's window for treating a
/// repeated prompt as a refusal (15 seconds), so a refusal always comes first.
const COMMIT_AFTER_MS: u64 = 20_000;

static AFTER_MS: AtomicU64 = AtomicU64::new(COMMIT_AFTER_MS);
static GENERATION: AtomicU64 = AtomicU64::new(1);
/// The answers waiting, by the site and realm they were for, with the generation that armed them.
static WAITING: LazyLock<Mutex<HashMap<String, u64>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The first-use logins just given to a site, by prompt, with when: a refusal that follows names the login to mark.
static FILLED: LazyLock<Mutex<HashMap<String, (String, Instant)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// How long after the answer a refusal still names it: the host's window for a repeated prompt (15 seconds) and some room.
const REFUSAL_WINDOW: Duration = Duration::from_secs(30);

/// The prompt as one key: the origin in its one canonical form, so `https://a.example`, `https://a.example:443/` and a page's
/// URL on it are the same prompt (the credential match compares origins the same way).
fn key(s: &Space) -> String {
    let origin = agentmux_common::allowed_origins::target_origin(s.origin.trim()).unwrap_or_else(|| s.origin.trim().to_string());
    format!("{}\n{}\n{}\n{}", s.profile, origin, s.realm, s.proxy)
}

/// How long a first-use login stays offered for its `Fill`: longer than the host keeps a question for the person.
const OFFER_TTL: Duration = Duration::from_secs(6 * 60);

/// The first-use logins `Lookup` offered, by prompt, with the entry and when the offer lapses.
static OFFERED: LazyLock<Mutex<HashMap<String, (String, Instant)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// `Lookup` offered login `id` for `s` as a first use: the one `Fill` that follows may take it.
pub(crate) fn offer(s: &Space, id: &str) {
    let mut offered = OFFERED.lock();
    let now = Instant::now();
    offered.retain(|_, (_, lapses)| *lapses > now);
    offered.insert(key(s), (id.to_string(), now + OFFER_TTL));
}

/// A `Fill` for `s` wants login `id` as a first use: true once, and only for what `Lookup` offered. Without a question
/// there is no answer, so a `Fill` that never followed a `Lookup` (or follows a second one) gives nothing.
pub(crate) fn take_offer(s: &Space, id: &str) -> bool {
    let mut offered = OFFERED.lock();
    match offered.remove(&key(s)) {
        Some((offered_id, lapses)) => offered_id == id && lapses > Instant::now(),
        None => false,
    }
}

/// Login `id` was just given to the site for `s` as a first use: a refusal that follows may mark it.
pub(crate) fn note_filled(s: &Space, id: &str) {
    FILLED.lock().insert(key(s), (id.to_string(), Instant::now()));
}

/// The site asked again for `s` right after it was answered with a first-use login: that login, once. `None` when no such
/// answer is recent (an ordinary login holds its own realm, and is found by it).
pub(crate) fn take_filled(s: &Space) -> Option<String> {
    let mut filled = FILLED.lock();
    let now = Instant::now();
    filled.retain(|_, (_, at)| now.duration_since(*at) < REFUSAL_WINDOW);
    filled.remove(&key(s)).map(|(id, _)| id)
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
    async fn the_same_origin_written_another_way_is_the_same_prompt() {
        let (n, commit) = counter();
        let long = |origin: &str| Space { origin: origin.into(), ..space("pr-canon") };
        arm(&long("https://intranet.example.com"), Duration::from_millis(80), commit);
        assert!(cancel(&long("https://INTRANET.example.com:443/some/page?x=1")), "a page's address on the origin ends it");
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(n.load(Ordering::SeqCst), 0);
        offer(&long("https://intranet.example.com:443/"), "login-a");
        assert!(take_offer(&long("https://intranet.example.com"), "login-a"));
    }

    #[test]
    fn a_fill_answers_only_a_question_asked_once_and_only_for_the_login_offered() {
        let s = space("pr-offer");
        assert!(!take_offer(&s, "login-a"), "no question was asked");
        offer(&s, "login-a");
        assert!(!take_offer(&s, "login-b"), "another login than the one offered");
        assert!(!take_offer(&s, "login-a"), "and the offer is used up even by a wrong ask");
        offer(&s, "login-a");
        assert!(take_offer(&s, "login-a"));
        assert!(!take_offer(&s, "login-a"), "once");
        offer(&s, "login-a");
        assert!(!take_offer(&Space { realm: "pr-other".into(), ..s.clone() }, "login-a"), "another prompt");
        assert!(!take_offer(&Space { proxy: true, ..s.clone() }, "login-a"));
        assert!(take_offer(&s, "login-a"));
    }

    #[test]
    fn a_refusal_names_the_first_use_login_just_given_once_and_only_for_that_prompt() {
        let s = space("pr-filled");
        assert_eq!(take_filled(&s), None, "nothing was given");
        note_filled(&s, "login-a");
        assert_eq!(take_filled(&Space { realm: "pr-other".into(), ..s.clone() }), None, "another prompt");
        assert_eq!(take_filled(&s).as_deref(), Some("login-a"));
        assert_eq!(take_filled(&s), None, "once");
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

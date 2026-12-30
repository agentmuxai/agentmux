// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The record of delivered messages can't be read, so messages wait (`replay::Patience`) and the computers that sent them keep them. When
//! it stays so for [`TELL_AFTER`], the person is told: one notice for as long as it lasts, however many messages wait.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use crate::backend::mps::Broker;
use crate::backend::reactive::types::InjectionRequest;
use crate::backend::storage::store::Store;

/// How long the record stays unreadable before the person is told.
const TELL_AFTER: Duration = Duration::from_secs(10 * 60);
/// How often it is read again meanwhile, whether or not a message comes.
const LOOK_EVERY: Duration = Duration::from_secs(30);

const BODY: &str = "AgentMux can't read its record of delivered messages, so messages from your other computers are waiting. Those computers keep them for a day. If this doesn't clear, restart AgentMux.";

static BROKER: OnceLock<Arc<Broker>> = OnceLock::new();
static WATCHING: AtomicBool = AtomicBool::new(false);

/// Where the person's notice goes.
pub(super) fn attach_broker(broker: &Arc<Broker>) {
    let _ = BROKER.set(Arc::clone(broker));
}

/// Ends the watch however its task ends, so a later outage is watched too.
struct Watch(&'static AtomicBool);

impl Drop for Watch {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// `req` waits because the record in `store` can't be read: watch it from now on, once for all that wait. Not for a message from this
/// computer: what the person would read is about the others.
pub(super) fn unreadable(store: Option<Arc<Store>>, req: &InjectionRequest) {
    watch_for(&WATCHING, store, req);
}

fn watch_for(on: &'static AtomicBool, store: Option<Arc<Store>>, req: &InjectionRequest) {
    if let Some(store) = store.filter(|_| req.delivery_tier.as_deref() == Some("lan")) {
        start(on, store);
    }
}

/// Watches `store`, unless `on` says one is watching already.
fn start(on: &'static AtomicBool, store: Arc<Store>) {
    if on.swap(true, Ordering::AcqRel) {
        return;
    }
    let watching = Watch(on);
    tokio::spawn(async move {
        let _watching = watching;
        if watch(|| readable(&store), tell_person).await {
            take_notice_down();
        }
    });
}

/// Whether what a message waits for can be read: the delivered messages, and how the ones that asked for a receipt ended.
fn readable(store: &Store) -> bool {
    let now = agentmux_common::time::now_secs();
    store.jekt_seen_contains("", "", "", now).is_ok() && store.jekt_dedup_count(now).is_ok()
}

/// Reads until it is `readable`, and calls `tell` once when that has not happened for [`TELL_AFTER`]. A `tell` that could not be heard
/// (`false`) is tried again. Whether the person was told.
async fn watch(mut readable: impl FnMut() -> bool, mut tell: impl FnMut() -> bool) -> bool {
    let (since, mut told) = (tokio::time::Instant::now(), false);
    loop {
        tokio::time::sleep(LOOK_EVERY).await;
        if readable() {
            return told;
        }
        if !told && since.elapsed() >= TELL_AFTER {
            told = tell();
        }
    }
}

/// One notice to the person. `false` while it would be dropped (notifications off, paused, or no window yet).
fn tell_person() -> bool {
    let Some(router) = BROKER.get().and_then(crate::backend::notify::router::get) else { return false };
    if router.holds_back_attention() || !router.notifications_on() {
        return false;
    }
    tracing::warn!("the record of delivered jekts stays unreadable; the person is told");
    router.messages_waiting(BODY.to_string());
    true
}

/// The record can be read again: what the person was told is no longer so.
fn take_notice_down() {
    if let Some(router) = BROKER.get().and_then(crate::backend::notify::router::get) {
        router.messages_wait_no_longer();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Watches a record that can be read again at `back`, and gives when the person was told and when it ended, in seconds.
    async fn watched(back: u64, heard_from: u64) -> (Vec<u64>, u64) {
        let start = tokio::time::Instant::now();
        let told = RefCell::new(Vec::new());
        let notice_is_up = watch(
            || start.elapsed().as_secs() >= back,
            || {
                let at = start.elapsed().as_secs();
                if at >= heard_from {
                    told.borrow_mut().push(at);
                }
                at >= heard_from
            },
        )
        .await;
        assert_eq!(notice_is_up, !told.borrow().is_empty(), "a notice that was given is taken down, and no other");
        (told.into_inner(), start.elapsed().as_secs())
    }

    #[tokio::test(start_paused = true)]
    async fn the_person_is_told_once_after_ten_minutes_however_long_it_lasts() {
        let (told, ended) = watched(5 * 60 * 60, 0).await;
        assert_eq!(told, [600]);
        assert_eq!(ended, 5 * 60 * 60);
    }

    #[tokio::test(start_paused = true)]
    async fn a_record_that_can_be_read_again_before_that_tells_nobody() {
        assert_eq!(watched(590, 0).await, (vec![], 600));
        assert_eq!(watched(1, 0).await, (vec![], 30));
    }

    #[tokio::test(start_paused = true)]
    async fn a_notice_that_would_be_dropped_is_given_later_and_once() {
        assert_eq!(watched(7_200, 3_600).await.0, [3_600]);
    }

    #[tokio::test(start_paused = true)]
    async fn many_waiting_messages_start_one_watch_and_a_later_outage_another() {
        static ON: AtomicBool = AtomicBool::new(false);
        let store = Arc::new(Store::open_in_memory().unwrap());
        store.vault_run_sql_for_tests("CREATE TABLE db_jekt_seen (unrelated TEXT);");
        assert!(!readable(&store));
        for _ in 0..50 {
            start(&ON, Arc::clone(&store));
        }
        assert_eq!(Arc::strong_count(&store), 2, "one watch holds it");
        store.vault_run_sql_for_tests("DROP TABLE db_jekt_seen;");
        assert!(readable(&store));
        tokio::time::sleep(LOOK_EVERY * 2).await;
        assert_eq!(Arc::strong_count(&store), 1, "it ends when the record can be read");
        start(&ON, Arc::clone(&store));
        assert_eq!(Arc::strong_count(&store), 2, "a later one is watched again");
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_message_from_another_computer_starts_the_watch() {
        static ON: AtomicBool = AtomicBool::new(false);
        let store = Arc::new(Store::open_in_memory().unwrap());
        let from = |tier: &str| InjectionRequest { delivery_tier: Some(tier.into()), ..Default::default() };
        watch_for(&ON, Some(Arc::clone(&store)), &from("host"));
        watch_for(&ON, Some(Arc::clone(&store)), &InjectionRequest::default());
        assert_eq!(Arc::strong_count(&store), 1, "its sender is told, and no other computer keeps it");
        watch_for(&ON, Some(Arc::clone(&store)), &from("lan"));
        assert_eq!(Arc::strong_count(&store), 2);
    }

    #[tokio::test]
    async fn with_no_store_there_is_nothing_to_watch() {
        unreadable(None, &InjectionRequest { delivery_tier: Some("lan".into()), ..Default::default() });
        assert!(!BODY.contains('/') && !BODY.contains('\\'), "no path in what the person reads");
    }
}

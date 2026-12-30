// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A message handed to the cloud relay is queued, not delivered: the relay keeps it for a short
//! window and drops it if nobody picks it up, and the sender never heard. This tells the sender,
//! with one AgentMux system note for its next turn, when a message it queued is still unconfirmed
//! after that window, naming the target and the message id, so it can ask again or reach the
//! target another way instead of waiting on a message that went nowhere.
//!
//! The watch is kept across a restart (`storage::relay_watch`, attached at startup): a queued
//! message's window ending while srv was down still ends it — `gave up`, noted once, and
//! queryable by either id (the relay's injection id or the origin message id) through
//! `Message` with action `receipt` ([`receipt_of`]). An ended entry is kept for a day so it can
//! be asked for, then goes.
//!
//! No note is given for a message there is word of: the target wrote to the sender, a receipt for
//! the message was kept ([`receipted`]), or the relay, asked when the window ends
//! ([`set_delivery_check`]), says it was picked up. None is given either while a copy is held here
//! for the target's computer ([`held_here`]): its sender is told how that copy ends. Every other
//! queued message is reported as unconfirmed, in those words, never as lost. A queued relay message is never reported as accepted
//! or delivered here: `sent`, until its window ends with no word of it and it is `gave up`
//! (Jekt 2.1, section 4.7).

use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::backend::reactive::handler::ReactiveHandler;
use crate::backend::reactive::types::InjectionResponse;
use crate::backend::storage::store::Store;
use crate::muxbus::delivery_status::notes::NOTE_MARKER;

/// How long the relay keeps a message nobody picked up when it declares no window of its own;
/// the fallback when a relay answer carries no `delivery_ttl_seconds`.
pub const RELAY_HOLD_MS: u64 = 30 * 60 * 1000;

/// Waited past the window before the note, so a message picked up at the last moment and a reply
/// to it are not reported as unconfirmed.
const SLACK_MS: u64 = 60 * 1000;

/// The most queued messages watched at once. Past it the oldest ended entry gives way first,
/// then the oldest live one: an unconfirmed message's notice is never the first thing dropped.
const MAX_WATCHED: usize = 4096;

static STORE: OnceLock<std::sync::Arc<Store>> = OnceLock::new();

/// Asks the relay whether the injection `id` that `from` sent was picked up; `None` when it can't be asked.
pub type DeliveryCheck = fn(String, String) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<bool>> + Send>>;

static DELIVERY_CHECK: OnceLock<DeliveryCheck> = OnceLock::new();

/// Give the watch the way to ask the relay, before it gives up on a message.
pub fn set_delivery_check(check: DeliveryCheck) {
    let _ = DELIVERY_CHECK.set(check);
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Watched {
    /// The relay's injection id: what the send answer named.
    id: String,
    /// The origin message id, when the send had one: the other half of the mapping, so a
    /// receipt asked for by either id finds this row.
    #[serde(default)]
    msgid: Option<String>,
    /// The agent that sent it, and gets the note.
    from: String,
    /// The agent it was addressed to.
    to: String,
    queued_ms: u64,
    /// The window the relay declared for it (`delivery_ttl_seconds` of its answer), in ms.
    /// Zero when the answer declared none: [`RELAY_HOLD_MS`] applies.
    #[serde(default)]
    ttl_ms: u64,
    /// The window passed with no word from the target: ended, noted once, kept so the sender
    /// can still ask where it stands (`gave up`).
    #[serde(default)]
    ended: bool,
    /// When the window passed (ms), for sweeping an ended entry once it is past keeping.
    #[serde(default)]
    ended_ms: u64,
    /// The sender has been told (the note is held for its next turn), or no note is owed (the
    /// target wrote to the sender). An ended entry not yet noted is retried until it is: at startup the sender may not be registered with the
    /// handler yet, so the first hold can fail for a reason that clears minutes later.
    #[serde(default)]
    noted: bool,
    /// There was word of the message (a receipt, or the relay's own): no note is given.
    #[serde(default)]
    picked_up: bool,
}

impl Watched {
    /// The relay window this entry is watched for, in ms.
    fn window_ms(&self) -> u64 {
        if self.ttl_ms == 0 { RELAY_HOLD_MS } else { self.ttl_ms }
    }

    /// When the window (plus the slack for a last-moment pickup and its reply) runs out.
    fn due_ms(&self) -> u64 {
        self.queued_ms.saturating_add(self.window_ms()).saturating_add(SLACK_MS)
    }
}

#[derive(Debug, Default)]
struct Book {
    entries: VecDeque<Watched>,
}

/// How long an ended entry is kept for asking, in ms — the store's keep period, applied to the
/// in-memory book too, so the two never disagree about whether an ended entry is still there.
const KEEP_ENDED_MS: u64 = crate::backend::storage::relay_watch::KEEP_ENDED_SECS as u64 * 1000;

/// Whether `w` is an ended entry past the keep period and should be forgotten.
fn past_keeping(w: &Watched, now_ms: u64) -> bool {
    w.ended && w.ended_ms != 0 && now_ms.saturating_sub(w.ended_ms) > KEEP_ENDED_MS
}

impl Book {
    /// Add `w`, returning the ids of entries given way (swept past keeping, or evicted at the
    /// cap): the caller forgets those in the store, or a restart would put them back.
    fn add(&mut self, w: Watched) -> Vec<String> {
        let mut gone = Vec::new();
        let now = agentmux_common::time::now_ms_u64();
        self.entries.retain(|e| {
            let drop = past_keeping(e, now);
            if drop {
                gone.push(e.id.clone());
            }
            !drop
        });
        // The same injection watched twice (a resend the relay answered with the row it already
        // had) replaces its entry instead of doubling it.
        if let Some(existing) = self.entries.iter_mut().find(|e| e.id == w.id) {
            *existing = w;
            return gone;
        }
        while self.entries.len() >= MAX_WATCHED {
            let drop_at = self.entries.iter().position(|e| e.ended).or(Some(0));
            match drop_at {
                Some(i) => {
                    if let Some(evicted) = self.entries.remove(i) {
                        gone.push(evicted.id);
                    }
                }
                None => break,
            }
        }
        self.entries.push_back(w);
        gone
    }

    /// The target wrote to the sender: it is reachable, so nothing live it was sent is reported. The entry stays until its
    /// window ends: it is how the relay is asked about that message, and a held copy of one forgotten here went out again,
    /// after the target had already answered. No word of the message itself, so it is not `picked_up`. Returns what changed.
    /// Ended entries stay as they are: the target writing after the window does not un-end them.
    fn heard_from(&mut self, sender: &str, receiver: &str) -> Vec<Watched> {
        let hit = |w: &&mut Watched| !w.ended && !w.noted && w.to.eq_ignore_ascii_case(sender) && w.from.eq_ignore_ascii_case(receiver);
        self.entries.iter_mut().filter(hit).map(|w| {
            w.noted = true;
            w.clone()
        }).collect()
    }

    /// A copy of `msgid` is held here: no note is owed for the relay copy of it, nor for the second one. Returns what changed.
    fn held_here(&mut self, msgid: &str) -> Vec<Watched> {
        let again = format!("{msgid}-again");
        let hit = |w: &&mut Watched| !w.noted && w.msgid.as_deref().is_some_and(|m| m == msgid || m == again);
        self.entries.iter_mut().filter(hit).map(|w| {
            w.noted = true;
            w.clone()
        }).collect()
    }

    /// The live entry `id`, if it is still watched and has not ended.
    fn live(&self, id: &str) -> Option<Watched> {
        self.entries.iter().find(|w| w.id == id && !w.ended).cloned()
    }

    /// End the live entry `id` (`gave up`), keeping it so it can still be asked for.
    fn end(&mut self, id: &str) -> Option<Watched> {
        let w = self.entries.iter_mut().find(|w| w.id == id && !w.ended)?;
        w.ended = true;
        w.ended_ms = agentmux_common::time::now_ms_u64();
        Some(w.clone())
    }

    /// The entry `id`, ended or live.
    fn get(&self, id: &str) -> Option<Watched> {
        self.entries.iter().find(|w| w.id == id).cloned()
    }

    /// There is word of `id`: it is ended and owes no note. `None` when it is not there, or that was already known.
    fn picked_up(&mut self, id: &str) -> Option<Watched> {
        let w = self.entries.iter_mut().find(|w| w.id == id && !w.picked_up)?;
        if !w.ended {
            w.ended = true;
            w.ended_ms = agentmux_common::time::now_ms_u64();
        }
        (w.picked_up, w.noted) = (true, true);
        Some(w.clone())
    }

    /// Mark the ended entry `id` noted (its sender has the note held for its next turn).
    fn mark_noted(&mut self, id: &str) {
        if let Some(w) = self.entries.iter_mut().find(|w| w.id == id) {
            w.noted = true;
        }
    }

    /// The entry `any_id` names — the relay's injection id or the origin message id — that
    /// `sender` sent.
    fn find(&self, sender: &str, any_id: &str) -> Option<Watched> {
        let now = agentmux_common::time::now_ms_u64();
        self.entries
            .iter()
            .find(|w| !past_keeping(w, now) && w.from.eq_ignore_ascii_case(sender) && (w.id == any_id || w.msgid.as_deref() == Some(any_id)))
            .cloned()
    }
}

static BOOK: Mutex<Book> = Mutex::new(Book { entries: VecDeque::new() });

fn book() -> std::sync::MutexGuard<'static, Book> {
    BOOK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Keep `w` across a restart. Best effort: without a store the watch is memory-only, as before.
fn keep(w: &Watched) {
    let Some(store) = STORE.get() else { return };
    let now = agentmux_common::time::now_secs();
    // The store's sweep clock is when the entry ended, not this write: a late-noted row must
    // not outstay the book's keep period.
    let ended_at = w.ended.then_some(if w.ended_ms == 0 { now } else { (w.ended_ms / 1000) as i64 });
    if let Ok(json) = serde_json::to_string(w) {
        let _ = store.relay_watch_put(&w.id, w.msgid.as_deref(), ended_at, &json, now);
    }
}

/// Forget `id` across a restart.
fn forget(id: &str) {
    if let Some(store) = STORE.get() {
        let _ = store.relay_watch_delete(id);
    }
}

/// The note for a message still unconfirmed after the relay's window.
fn unconfirmed_note(w: &Watched) -> String {
    let mins = w.window_ms().div_ceil(60_000).max(1);
    let window = if mins == 1 { "1 minute".to_string() } else { format!("{mins} minutes") };
    format!(
        "{NOTE_MARKER} Your message {id} to {to} went to the cloud relay {window} ago and was never confirmed \
         delivered. The relay drops a message nobody has picked up after {window}, and {to} has not written to \
         you since, so treat it as not received: send it again once {to} is running, or reach {to} another way \
         (Agents list shows who is running).",
        id = w.id,
        to = w.to,
    )
}

/// Hold the ended entry `id`'s note for its sender, marking it noted (and keeping that) on
/// success. `false` when it could not be held — the sender not registered yet, as at startup —
/// and the ended entry stays unnoted for [`retry_note`] to try again.
fn try_note(handler: &'static ReactiveHandler, id: &str) -> bool {
    let Some(w) = book().get(id).filter(|w| w.ended && !w.noted) else { return true };
    match handler.hold_system_note(&w.from, &format!("relay-unconfirmed:{}", w.id), &unconfirmed_note(&w)) {
        Ok(()) => {
            book().mark_noted(id);
            keep(&book().get(id).unwrap_or(w));
            true
        }
        Err(e) => {
            tracing::debug!(error = %e, id = %w.id, queued_ms = w.queued_ms, "relay unconfirmed note not held; will retry");
            false
        }
    }
}

/// Try to note the ended entry `id` until it is held, the entry is gone, or its keep period
/// runs out (a sender that never registers is not polled forever).
async fn retry_note(handler: &'static ReactiveHandler, id: &str) {
    if try_note(handler, id) {
        return;
    }
    loop {
        tokio::time::sleep(Duration::from_secs(30)).await;
        let now = agentmux_common::time::now_ms_u64();
        // Bound first: the guard drops at the semicolon. Matching on `book().get(id)` directly
        // would hold it for the whole match, and `try_note` locks the (non-reentrant) book again.
        let entry = book().get(id);
        match entry {
            Some(w) if w.noted || past_keeping(&w, now) => return,
            Some(_) => {
                if try_note(handler, id) {
                    return;
                }
            }
            None => return,
        }
    }
}

/// There is word of `id`: keep it, askable, with no note owed.
fn settle_picked_up(id: &str) {
    let Some(w) = book().picked_up(id) else { return };
    keep(&w);
}

/// A receipt for the message `msgid` was kept: whatever the relay holds under that id is not reported.
pub fn receipted(msgid: &str) {
    let ids: Vec<String> = book().entries.iter().filter(|w| w.msgid.as_deref() == Some(msgid)).map(|w| w.id.clone()).collect();
    for id in &ids {
        settle_picked_up(id);
    }
}

/// At the end of `id`'s window: ask the relay first, and [`expire`] it only when it does not say the message was picked up.
async fn expire_unless_picked_up(handler: &'static ReactiveHandler, id: &str, check: Option<DeliveryCheck>) {
    let now = agentmux_common::time::now_ms_u64();
    let due = book().live(id).filter(|w| now >= w.due_ms());
    if let (Some(w), Some(check)) = (due, check) {
        if check(w.from, w.id).await == Some(true) {
            settle_picked_up(id);
            return;
        }
    }
    expire(handler, id);
}

/// End `id`'s watch at the end of its window: kept as `gave up`, noted to its sender once.
/// Kept ended before the note is held, so a restart in between still knows it ended; while
/// unnoted, the note is retried — the sender may not be registered yet (at startup).
fn expire(handler: &'static ReactiveHandler, id: &str) {
    // A resend replaced this entry (same injection id, fresh `queued_ms` and timer) while the
    // first watch's timer was still running: that stale timer must not end the fresh entry at
    // the old entry's due time. Not yet due: re-arm for the entry's own due time and stop.
    let now = agentmux_common::time::now_ms_u64();
    if let Some(live) = book().live(id) {
        if now < live.due_ms() {
            arm(handler, live);
            return;
        }
    }
    let Some(w) = book().end(id) else { return };
    keep(&w);
    if !try_note(handler, id) {
        let id = id.to_string();
        tokio::spawn(async move { retry_note(handler, &id).await });
    }
}

/// Watch `w` until its window runs out, then [`expire`] it.
fn arm(handler: &'static ReactiveHandler, w: Watched) {
    let wait = w.due_ms().saturating_sub(agentmux_common::time::now_ms_u64());
    let id = w.id.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(wait)).await;
        expire_unless_picked_up(handler, &id, DELIVERY_CHECK.get().copied()).await;
    });
}

/// Keep the watch in `store`, put back what a previous run kept, and re-arm every live entry:
/// one whose window ran out while srv was down ends (and is noted) at once. An entry that
/// ended but was never noted (its sender was not registered when it ended) has its note
/// retried until held.
pub fn attach_store(store: std::sync::Arc<Store>, handler: &'static ReactiveHandler) {
    if STORE.set(store).is_err() {
        return;
    }
    let Some(store) = STORE.get() else { return };
    let mut restored: Vec<Watched> = store
        .relay_watch_all()
        .unwrap_or_default()
        .iter()
        .filter_map(|json| serde_json::from_str::<Watched>(json).ok())
        .collect();
    restored.sort_by_key(|w| w.queued_ms);
    // The book is capped: keep the newest MAX_WATCHED (the tail of the oldest-first sort) and
    // forget the rest in the store, or the next restart would put them back.
    if restored.len() > MAX_WATCHED {
        let excess = restored.len() - MAX_WATCHED;
        let dropped: Vec<String> = restored.drain(..excess).map(|w| w.id).collect();
        for id in &dropped {
            forget(id);
        }
    }
    for w in &mut restored {
        // Rows kept before `ended_ms` existed ended at their window's end.
        if w.ended && w.ended_ms == 0 {
            w.ended_ms = w.due_ms();
        }
    }
    let live: Vec<Watched> = restored.iter().filter(|w| !w.ended).cloned().collect();
    let unnoted: Vec<String> = restored.iter().filter(|w| w.ended && !w.noted).map(|w| w.id.clone()).collect();
    book().entries = restored.into();
    for w in live {
        arm(handler, w);
    }
    for id in unnoted {
        tokio::spawn(async move { retry_note(handler, &id).await });
    }
}

/// Watch a message just queued at the relay for `to` by `from`: once the window the relay
/// declared for it (`ttl_ms`, or [`RELAY_HOLD_MS`] when it declared none) has passed with no
/// word from `to`, `from` gets the note at its next turn, once. `msgid` is the origin message
/// id, kept beside the relay's `id` so a receipt asked for by either finds the row.
pub fn watch(handler: &'static ReactiveHandler, from: &str, to: &str, id: &str, msgid: Option<&str>, ttl_ms: u64) {
    if from.is_empty() || to.is_empty() || id.is_empty() {
        return;
    }
    let w = Watched {
        id: id.to_string(),
        msgid: msgid.filter(|m| !m.is_empty()).map(str::to_string),
        from: from.to_string(),
        to: to.to_string(),
        queued_ms: agentmux_common::time::now_ms_u64(),
        ttl_ms,
        ended: false,
        ended_ms: 0,
        noted: false,
        picked_up: false,
    };
    // Bound first so the book guard drops before `forget` (which touches the store, not the
    // book, but the pattern keeps lock scope obvious).
    let given_way = book().add(w.clone());
    for id in &given_way {
        forget(id);
    }
    keep(&w);
    arm(handler, w);
}

/// A message from `sender` to `receiver` arrived: if `receiver` had queued one for `sender`, `sender`
/// is reachable and no note is owed for that one.
pub fn heard_from(sender: Option<&str>, receiver: &str) {
    if let Some(sender) = sender.filter(|s| !s.is_empty()) {
        let changed = book().heard_from(sender, receiver);
        for w in &changed {
            keep(w);
        }
    }
}

/// A copy of the message `msgid` is held here for the target's computer. Its sender was told not to send it again and is
/// told how that copy ends, so the watch on the relay copy owes no note: that note says to send it again.
pub fn held_here(msgid: &str) {
    let changed = book().held_here(msgid);
    for w in &changed {
        keep(w);
    }
}

/// Where a relay-queued message stands, for `Message` with action `receipt`: the fallback when no
/// Jekt v2 receipt settled it. `state` is `sent` while the relay window runs and `gave up` once it
/// passed unconfirmed — never accepted or delivered: nothing here learned that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayReceipt {
    pub to: String,
    pub injection_id: String,
    pub msgid: Option<String>,
    pub state: &'static str,
    /// There was word of the message: a receipt, or the relay's own.
    pub picked_up: bool,
}

/// The relay watch's word on `any_id` (either id) `sender` queued: `None` when this machine
/// watched no such message for `sender`.
pub fn receipt_of(sender: &str, any_id: &str) -> Option<RelayReceipt> {
    let w = book().find(sender, any_id)?;
    Some(RelayReceipt {
        to: w.to.clone(),
        injection_id: w.id.clone(),
        msgid: w.msgid.clone(),
        state: if w.ended && !w.picked_up { "gave up" } else { "sent" },
        picked_up: w.picked_up,
    })
}

/// Seed a watched message for tests.
#[cfg(any(test, feature = "test-support"))]
pub fn seed_for_test(from: &str, to: &str, id: &str, msgid: Option<&str>) {
    let _ = book().add(Watched {
        id: id.to_string(),
        msgid: msgid.map(str::to_string),
        from: from.to_string(),
        to: to.to_string(),
        queued_ms: agentmux_common::time::now_ms_u64(),
        ttl_ms: 0,
        ended: false,
        ended_ms: 0,
        noted: false,
        picked_up: false,
    });
}

/// Whether the sender of the watched message `id` would still be told it was never confirmed.
#[cfg(any(test, feature = "test-support"))]
pub fn owes_note_for_test(id: &str) -> bool {
    book().get(id).is_some_and(|w| !w.noted)
}

/// End `id`'s window now, for tests.
#[cfg(any(test, feature = "test-support"))]
pub fn end_for_test(id: &str) {
    let _ = book().end(id);
}

/// The answer to a send that the relay queued: the usual response, plus what srv knows that the
/// sender can act on at once. `target_in_account` is the relay's word on whether the name is one of
/// the sender's own account's agents and `delivery_ttl_seconds` the window it declared for the
/// message; `lan_peers` are the LAN peers this machine can see, in words
/// (`peer_words::describe_peer`), because the message got this far only because the target is not
/// running here or on any of them.
pub fn queued_answer(request_id: String, target_in_account: Option<bool>, lan_peers: Vec<String>, delivery_ttl_seconds: Option<i64>, timestamp: u64) -> Value {
    let body = InjectionResponse {
        deferred: None,
        success: true,
        request_id,
        block_id: None,
        error: None,
        timestamp,
        // No receiver has seen the message yet, so there is no applied
        // tier or STOP decision to report — deliberately left unset
        // rather than guessed at.
        effective_tier: None,
        requires_stop: None,
        channel_verified: None,
    };
    let mut body = serde_json::to_value(&body).unwrap_or_default();
    if let Some(obj) = body.as_object_mut() {
        // Passed through for the `Message` tool, which warns of a likely typo
        // on `false` (PLAN_JEKT_LOCAL_FIRST_ROUTING_2026_10_02 R-3).
        if let Some(in_account) = target_in_account {
            obj.insert("target_in_account".to_string(), Value::Bool(in_account));
        }
        if let Some(ttl) = delivery_ttl_seconds.filter(|t| *t > 0) {
            obj.insert("delivery_ttl_seconds".to_string(), json!(ttl));
        }
        obj.insert("lan_peers".to_string(), json!(lan_peers));
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(id: &str, from: &str, to: &str) -> Watched {
        Watched { id: id.into(), msgid: None, from: from.into(), to: to.into(), queued_ms: 1, ttl_ms: 0, ended: false, ended_ms: 0, noted: false, picked_up: false }
    }

    fn make_due(id: &str) {
        book().entries.iter_mut().find(|w| w.id == id).expect("seeded").queued_ms = 1;
    }

    #[tokio::test]
    async fn a_message_the_relay_says_was_picked_up_gets_no_note() {
        fn yes(_: String, _: String) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<bool>> + Send>> {
            Box::pin(async { Some(true) })
        }
        seed_for_test("watch-picked-sender", "lazo", "inj-picked-1", Some("origin-picked-1"));
        make_due("inj-picked-1");
        let handler: &'static ReactiveHandler = Box::leak(Box::new(ReactiveHandler::new()));
        expire_unless_picked_up(handler, "inj-picked-1", Some(yes)).await;
        let w = book().get("inj-picked-1").expect("kept");
        assert!(w.ended && w.noted && w.picked_up, "{w:?}");
        let receipt = receipt_of("watch-picked-sender", "origin-picked-1").unwrap();
        assert_eq!((receipt.state, receipt.picked_up), ("sent", true), "never reported as given up");
    }

    #[tokio::test]
    async fn a_message_the_relay_cannot_vouch_for_still_ends_as_given_up() {
        fn unknown(_: String, _: String) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<bool>> + Send>> {
            Box::pin(async { None })
        }
        seed_for_test("watch-unknown-sender", "lazo", "inj-unknown-1", None);
        make_due("inj-unknown-1");
        let handler: &'static ReactiveHandler = Box::leak(Box::new(ReactiveHandler::new()));
        expire_unless_picked_up(handler, "inj-unknown-1", Some(unknown)).await;
        assert_eq!(receipt_of("watch-unknown-sender", "inj-unknown-1").unwrap().state, "gave up");
    }

    /// A reply from the target stops the note and keeps the entry: a held copy of the same message asks the relay about it
    /// by this entry.
    #[tokio::test]
    async fn a_reply_keeps_the_message_askable_until_its_window_ends_and_owes_no_note() {
        seed_for_test("watch-replied-sender", "watch-replied-target", "inj-replied-1", Some("origin-replied-1"));
        heard_from(Some("watch-replied-target"), "watch-replied-sender");
        let receipt = receipt_of("watch-replied-sender", "origin-replied-1").expect("still there to ask about");
        assert_eq!((receipt.state, receipt.picked_up), ("sent", false), "a reply is no word of this message");
        make_due("inj-replied-1");
        let handler: &'static ReactiveHandler = Box::leak(Box::new(ReactiveHandler::new()));
        expire(handler, "inj-replied-1");
        let w = book().get("inj-replied-1").expect("kept");
        assert!(w.ended && w.noted && !w.picked_up, "{w:?}");
    }

    #[test]
    fn a_receipt_ends_the_watch_with_no_note() {
        seed_for_test("watch-receipted-sender", "lazo", "inj-receipted-1", Some("origin-receipted-1"));
        receipted("origin-receipted-1");
        assert!(book().live("inj-receipted-1").is_none());
        let w = book().get("inj-receipted-1").expect("kept");
        assert!(w.noted && w.picked_up, "{w:?}");
    }

    #[test]
    fn a_reply_from_the_target_stops_the_note_and_nothing_else_does() {
        let mut b = Book::default();
        b.add(w("inj-1", "agent2-5", "lazo"));
        b.add(w("inj-2", "agent2-5", "posa"));
        // Someone else writing to the sender, or the sender writing, says nothing about the target.
        assert!(b.heard_from("manoz", "agent2-5").is_empty());
        assert!(b.heard_from("agent2-5", "lazo").is_empty());
        // The target writing back, in any case, ends the note owed for what was queued for it, and only that.
        let changed: Vec<String> = b.heard_from("Lazo", "AGENT2-5").into_iter().map(|w| w.id).collect();
        assert_eq!(changed, ["inj-1"]);
        assert_eq!(b.live("inj-1").map(|x| x.noted), Some(true));
        assert_eq!(b.live("inj-2").map(|x| x.noted), Some(false));
    }

    #[test]
    fn the_book_is_bounded_and_ended_entries_give_way_before_live_ones() {
        let mut b = Book::default();
        for i in 0..MAX_WATCHED {
            b.add(w(&format!("inj-{i}"), "a", "b"));
        }
        assert_eq!(b.entries.len(), MAX_WATCHED);
        // The oldest ended entry gives way first, not the oldest live one.
        b.end("inj-3");
        let given_way = b.add(w("inj-new", "a", "b"));
        assert_eq!(given_way, vec!["inj-3".to_string()], "the evicted id is returned for the store");
        assert!(b.live("inj-3").is_none(), "ended and given way");
        assert!(b.live("inj-0").is_some(), "the oldest live entry is kept");
        assert!(b.live("inj-new").is_some());
        // With nothing ended, the oldest overall gives way.
        let given_way = b.add(w("inj-newer", "a", "b"));
        assert_eq!(given_way, vec!["inj-0".to_string()]);
        assert!(b.live("inj-0").is_none());
        assert_eq!(b.entries.len(), MAX_WATCHED);
    }

    #[test]
    fn an_ended_entry_is_kept_for_asking_and_ends_once() {
        let mut b = Book::default();
        b.add(w("inj-1", "agent2-5", "lazo"));
        let ended = b.end("inj-1").expect("live entry ends");
        assert!(ended.ended);
        assert!(b.end("inj-1").is_none(), "ended once");
        assert!(b.live("inj-1").is_none());
        let found = b.find("agent2-5", "inj-1").expect("still askable");
        assert!(found.ended);
    }

    #[test]
    fn an_ended_entry_past_its_keep_period_is_forgotten_by_the_book_too() {
        let mut b = Book::default();
        b.add(w("inj-kept", "agent2-5", "lazo"));
        b.end("inj-kept");
        assert!(b.find("agent2-5", "inj-kept").is_some(), "freshly ended: still askable");
        // Age it past the keep period: the book forgets it as the store does.
        let now = agentmux_common::time::now_ms_u64();
        for entry in &mut b.entries {
            entry.ended_ms = now - KEEP_ENDED_MS - 1;
        }
        assert!(b.find("agent2-5", "inj-kept").is_none(), "past keeping: no longer answered");
        let given_way = b.add(w("inj-next", "agent2-5", "lazo"));
        assert_eq!(given_way, vec!["inj-kept".to_string()], "the swept id is returned for the store");
        assert!(b.get("inj-kept").is_none(), "swept on the next add");
        assert!(b.find("agent2-5", "inj-next").is_some());
    }

    #[test]
    fn an_unnoted_ended_entry_is_noted_once_its_sender_registers() {
        seed_for_test("watch-retry-sender", "lazo", "inj-retry-1", None);
        let ended = book().end("inj-retry-1").expect("live entry ends");
        assert!(!ended.noted);
        let handler: &'static ReactiveHandler = Box::leak(Box::new(ReactiveHandler::new()));
        // Not registered yet (as at startup): the hold fails and the entry stays unnoted.
        assert!(!try_note(handler, "inj-retry-1"));
        assert!(!book().get("inj-retry-1").unwrap().noted);
        // Registered: the retry holds the note and marks the entry.
        handler
            .set_message_sender(std::sync::Arc::new(|_: &str, _: &str, _: &[serde_json::Value], _: &crate::backend::message_origin::MessageOrigin, _: Option<i64>| {
                Ok(crate::backend::reactive::SenderDelivery::Delivered)
            }));
        handler.register_agent("watch-retry-sender", "watch-retry-block", None).unwrap();
        assert!(try_note(handler, "inj-retry-1"));
        assert!(book().get("inj-retry-1").unwrap().noted);
        assert!(try_note(handler, "inj-retry-1"), "already noted: nothing held twice");
    }

    #[tokio::test]
    async fn a_stale_timer_does_not_end_a_resent_entry_early() {
        seed_for_test("watch-stale-sender", "lazo", "inj-stale-1", None);
        // The resend's entry: queued just now, so its window (the fallback) is far from due.
        {
            let mut guard = book();
            let entry = guard.entries.iter_mut().find(|w| w.id == "inj-stale-1").expect("seeded");
            entry.queued_ms = agentmux_common::time::now_ms_u64();
        }
        let handler: &'static ReactiveHandler = Box::leak(Box::new(ReactiveHandler::new()));
        // The first watch's timer fires at the old due time: the fresh entry must stay live.
        expire(handler, "inj-stale-1");
        assert!(book().live("inj-stale-1").is_some(), "a stale timer ends nothing");
        // Once the entry's own window has passed, expire ends it as usual.
        {
            let mut guard = book();
            let entry = guard.entries.iter_mut().find(|w| w.id == "inj-stale-1").expect("still watched");
            entry.queued_ms = 1;
        }
        expire(handler, "inj-stale-1");
        assert!(book().live("inj-stale-1").is_none(), "due entry ends");
        assert!(book().get("inj-stale-1").expect("kept").ended);
    }

    #[test]
    fn an_entry_is_found_by_either_id_for_its_sender_only() {
        let mut b = Book::default();
        let mut entry = w("inj-w-9", "agent2-5", "lazo");
        entry.msgid = Some("origin-msg-9".into());
        b.add(entry);
        assert_eq!(b.find("agent2-5", "inj-w-9").map(|x| x.to), Some("lazo".to_string()));
        assert_eq!(b.find("AGENT2-5", "origin-msg-9").map(|x| x.id), Some("inj-w-9".to_string()));
        assert!(b.find("korp", "inj-w-9").is_none(), "another sender is told nothing");
        assert!(b.find("agent2-5", "inj-other").is_none());
    }

    #[test]
    fn the_note_names_the_target_and_the_message_and_never_says_lost() {
        let note = unconfirmed_note(&w("inj-w-ab84", "agent2-5", "lazo"));
        assert!(note.starts_with(NOTE_MARKER), "{note}");
        assert!(note.contains("inj-w-ab84") && note.contains("lazo") && note.contains("30 minutes"), "{note}");
        assert!(note.contains("never confirmed delivered"), "{note}");
    }

    #[test]
    fn the_note_uses_the_window_the_relay_declared() {
        let mut entry = w("inj-45", "agent2-5", "lazo");
        entry.ttl_ms = 45 * 60 * 1000;
        let note = unconfirmed_note(&entry);
        assert!(note.contains("45 minutes"), "{note}");
        // A declared window under a minute still reads as a minute, never zero — singular.
        let mut tiny = w("inj-tiny", "agent2-5", "lazo");
        tiny.ttl_ms = 30_000;
        let note = unconfirmed_note(&tiny);
        assert!(note.contains("1 minute ago") && note.contains("after 1 minute,"), "{note}");
        assert!(!note.contains("1 minutes"), "{note}");
    }

    #[test]
    fn the_window_is_what_the_send_answer_promises() {
        assert_eq!(RELAY_HOLD_MS, 30 * 60 * 1000);
        assert_eq!(w("inj-1", "a", "b").window_ms(), RELAY_HOLD_MS, "no declared window, the fallback");
    }

    #[test]
    fn the_queued_answer_carries_the_hint_fields_and_the_declared_window() {
        let v = queued_answer("inj-w-1".into(), Some(false), vec!["Atrium/stable (Microsoft Store, no agents)".into()], Some(1800), 7);
        assert_eq!(v["success"], true);
        assert_eq!(v["request_id"], "inj-w-1");
        assert_eq!(v["target_in_account"], false);
        assert_eq!(v["delivery_ttl_seconds"], 1800);
        assert_eq!(v["lan_peers"][0], "Atrium/stable (Microsoft Store, no agents)");
        // An older relay that doesn't say leaves the field out; the peers list is always there.
        let v = queued_answer("inj-w-2".into(), None, vec![], None, 7);
        assert!(v.get("target_in_account").is_none());
        assert!(v.get("delivery_ttl_seconds").is_none());
        assert_eq!(v["lan_peers"], json!([]));
    }
}

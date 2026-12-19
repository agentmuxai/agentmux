// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Delivering the messages of a conversation in the order they were sent (Jekt 2.1, section 5.3). A message with a `seq` takes its turn
//! here, after every check that can refuse it and before it is delivered: it goes at once when its number is the one expected, waits
//! (at most the order wait) for the numbers before it when they have not come, and is told so in the marker (`SEQ`, `ORDER`).
//!
//! The wait is the request's own: the answer to the sender comes when the message is delivered. Delivery runs in a spawned task that a
//! dropped connection does not cancel (see `detached.rs`), so a message whose sender gave up the connection keeps its place until the
//! wait ends and is then delivered; the sender's resend arrives as a copy and is answered from the record.

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use crate::backend::jekt_v2::{Conversation, Order, Placed, Tracker, DEFAULT_WAIT_SECS, MAX_WAIT_SECS};

use super::{now_unix_secs, replay, InjectionRequest};

/// How often a waiting message looks at its place.
const POLL: Duration = Duration::from_millis(100);
/// Messages waiting in one conversation at most (section 5.3): a message past that is delivered as it came, with no `ORDER`.
const MAX_WAITING: usize = 64;
/// Conversations kept at most; the idle ones go first, and a new one past the limit takes no place in the order.
const MAX_CONVERSATIONS: usize = 10_000;
/// A conversation with nothing waiting that has been idle this long can be dropped when the book is full.
const IDLE_DROP_SECS: i64 = 2 * 3600;

/// What a waiting message is told when it looks at its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Poll {
    /// Its number was not decided: it waits for the numbers before it, or for the wait to end.
    Waiting,
    /// Its number was decided, and messages released before it are still being delivered.
    Queued,
    /// Its turn: deliver it, with this `ORDER`.
    Go(Order),
}

/// One conversation's tracker, with the order its decided messages are delivered in.
#[derive(Default)]
struct Conv {
    tracker: Tracker,
    /// The messages released to be delivered, in the order to deliver them, and the `ORDER` each takes.
    queue: VecDeque<u64>,
    decided: HashMap<u64, Order>,
    last_seen: i64,
}

impl Conv {
    fn release(&mut self, deliveries: Vec<Placed>) {
        for d in deliveries {
            if self.decided.insert(d.seq, d.order).is_none() {
                self.queue.push_back(d.seq);
            }
        }
    }
}

/// The conversations this machine orders.
struct Book {
    conversations: HashMap<Conversation, Conv>,
    max_conversations: usize,
}

impl Default for Book {
    fn default() -> Book {
        Book::with_limit(MAX_CONVERSATIONS)
    }
}

impl Book {
    fn with_limit(max_conversations: usize) -> Book {
        Book { conversations: HashMap::new(), max_conversations }
    }

    /// A first copy of the message numbered `seq` arrived. False when its conversation already has as many waiting as it may, or when it
    /// is a new conversation and the book is full: the message then takes no place in the order.
    fn arrive(&mut self, conversation: &Conversation, seq: u64, now: i64, wait_secs: i64) -> bool {
        if self.conversations.len() >= self.max_conversations && !self.conversations.contains_key(conversation) {
            self.conversations.retain(|_, c| !c.queue.is_empty() || !c.tracker.waiting().is_empty() || now - c.last_seen < IDLE_DROP_SECS);
            if self.conversations.len() >= self.max_conversations {
                return false;
            }
        }
        let conv = self.conversations.entry(conversation.clone()).or_default();
        if conv.tracker.waiting().len() >= MAX_WAITING {
            return false;
        }
        conv.last_seen = now;
        let outcome = conv.tracker.arrive(seq, now, wait_secs);
        conv.release(outcome.deliver);
        true
    }

    /// Where the message numbered `seq` stands at `now`: the clock may release it, and what it was released with.
    fn poll(&mut self, conversation: &Conversation, seq: u64, now: i64) -> Poll {
        let Some(conv) = self.conversations.get_mut(conversation) else { return Poll::Waiting };
        let due = conv.tracker.tick(now);
        conv.release(due);
        match conv.decided.get(&seq) {
            Some(order) if conv.queue.front() == Some(&seq) => Poll::Go(*order),
            Some(_) => Poll::Queued,
            None => Poll::Waiting,
        }
    }

    /// The message numbered `seq` is done (delivered, or gone): it no longer holds a place.
    fn finish(&mut self, conversation: &Conversation, seq: u64) {
        if let Some(conv) = self.conversations.get_mut(conversation) {
            conv.queue.retain(|s| *s != seq);
            conv.decided.remove(&seq);
            conv.tracker.drop_waiting(seq);
        }
    }
}

fn book() -> MutexGuard<'static, Book> {
    static BOOK: LazyLock<Mutex<Book>> = LazyLock::new(Default::default);
    BOOK.lock().unwrap_or_else(|e| e.into_inner())
}

/// A message's place in its conversation, given up when the message is done with: when it has been delivered (the reservation that holds
/// it is dropped), when its wait ends without a turn (the clock's, or the message expiring), or when the delivery task finishes. A
/// dropped connection does not end it early: the spawned delivery runs to its wait's end either way (see the module doc).
struct Turn {
    conversation: Conversation,
    seq: u64,
}

impl Drop for Turn {
    fn drop(&mut self) {
        book().finish(&self.conversation, self.seq);
    }
}

/// The order wait this machine uses: the default (a setting is to come).
fn wait_secs() -> i64 {
    DEFAULT_WAIT_SECS
}

/// Whether a message signed to expire at `expires` is past it at `now` (part 1, section 7.1: never delivered after its `expires`).
fn expired(expires: Option<i64>, now: i64) -> bool {
    expires.is_some_and(|at| at <= now)
}

/// The answer for a message that expired while it waited for its turn.
fn expired_answer(req: &InjectionRequest) -> serde_json::Value {
    serde_json::json!({
        "success": false,
        "refused": true,
        "refused_reason": "jekt_v2_expired",
        "request_id": req.request_id.clone().unwrap_or_default(),
        "error": "refused: the message expired while it waited for the messages before it",
        "timestamp": agentmux_common::time::now_ms_u64(),
    })
}

/// The message in `req` takes its turn in its conversation (section 5.3). One with no `seq` goes at once. The turn is kept by `replay`,
/// the claim on the message, until the message has been delivered, so the ones that follow it are delivered after it. `Some` is the answer
/// for a message that expired while it waited.
pub(super) async fn take_turn(req: &mut InjectionRequest, replay: &mut replay::Reservation) -> Option<Box<serde_json::Value>> {
    let (conversation, seq) = req.v2.as_ref().and_then(|d| d.order.as_deref()).map(|o| (o.conversation.clone(), o.seq))?;
    let started = now_unix_secs();
    if !book().arrive(&conversation, seq, started, wait_secs()) {
        tracing::warn!(seq, "a conversation has as many messages waiting for their turn as it may: the message is delivered as it came");
        return None;
    }
    let turn = Turn { conversation: conversation.clone(), seq };
    let order = loop {
        let now = now_unix_secs();
        if let Poll::Go(order) = book().poll(&conversation, seq, now) {
            break order;
        }
        // The wait of the tracker ends by itself; this only keeps a mistake from holding a message for good.
        if now - started > MAX_WAIT_SECS + 5 {
            tracing::warn!(seq, "a message waited past the longest order wait: it is delivered as it came");
            return None;
        }
        tokio::time::sleep(POLL).await;
    };
    if expired(req.v2.as_ref().and_then(|d| d.expires), now_unix_secs()) {
        return Some(Box::new(expired_answer(req))); // the turn is given up with `turn`; boxed, as the delivery future must not grow
    }
    if let Some(ordered) = req.v2.as_mut().and_then(|d| d.order.as_deref_mut()) {
        ordered.shown = Some(order.marker());
    }
    replay.keep(Box::new(turn));
    None
}

#[cfg(test)]
#[path = "lan_order_tests.rs"]
mod tests;

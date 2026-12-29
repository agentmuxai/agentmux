// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A signature proves its sender for one delivery, in every order of what can happen to a message.
//!
//! One signed message arrives any number of times. Each copy that is let in is then taken or dropped, time passes, and
//! AgentMux restarts. Every order of up to [`EVENTS`] such events is played against [`Seen`] and a real store, for each way of
//! delivery whose signature it guards. The signature is made as far ahead of this clock as is accepted, so it stays fresh for
//! as long as one can.
//!
//! Every order is tried rather than sampled, and tried rather than proved: the memory is a hash map with a database behind it,
//! which a proof would have to replace by a model of both.

use super::*;
use agentmux_common::jekt_windows::{within, CHANNEL_SIG_MAX_AGE_SECS, JEKT_SIG_MAX_AGE_SECS, LAN_SIG_MAX_AGE_SECS};

const EVENTS: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Event {
    Arrives,
    OldestTaken,
    NewestTaken,
    OldestDropped,
    NewestDropped,
    /// A minute.
    Minute,
    /// The longest a signature is accepted for, from the first moment it is.
    WholeWindow,
    Restart,
}

/// Every order of [`EVENTS`] events that can happen: a copy is taken or dropped only while one is under way, and the newest is
/// named only when it is not also the oldest.
fn every_order() -> Vec<Vec<Event>> {
    fn extend(order: &mut Vec<Event>, under_way: usize, all: &mut Vec<Vec<Event>>) {
        if order.len() == EVENTS {
            all.push(order.clone());
            return;
        }
        use Event::*;
        for (event, needs, left) in [
            (Arrives, 0, under_way + 1),
            (OldestTaken, 1, under_way.saturating_sub(1)),
            (OldestDropped, 1, under_way.saturating_sub(1)),
            (NewestTaken, 2, under_way.saturating_sub(1)),
            (NewestDropped, 2, under_way.saturating_sub(1)),
            (Minute, 0, under_way),
            (WholeWindow, 0, under_way),
            (Restart, 0, 0),
        ] {
            if under_way >= needs {
                order.push(event);
                extend(order, left, all);
                order.pop();
            }
        }
    }
    let mut all = Vec::new();
    extend(&mut Vec::new(), 0, &mut all);
    all
}

/// The result of the check that belongs to the way the message came.
fn verdict(req: &mut InjectionRequest) -> &mut Option<bool> {
    match req.delivery_tier.as_deref() {
        Some("lan") => &mut req.lan_verified,
        Some("channel") => &mut req.channel_verified,
        _ => &mut req.sig_verified,
    }
}

/// A process that starts with an empty memory and the store of the one before it.
fn started(store: &Arc<Store>) -> Seen {
    Seen { store: Some(Arc::clone(store)), ..Default::default() }
}

/// Plays one order, from the time `start`. The two rules are checked at every arrival.
fn play(store: &Arc<Store>, tier: &str, window: i64, start: i64, order: &[Event]) {
    let mut seen = started(store);
    let (mut now, signed_at) = (start, start + window);
    // The copies under way, each with whether its sender is proven.
    let mut under_way: Vec<(Claim, bool)> = Vec::new();
    let (mut taken, mut taken_as_proven) = (false, false);
    for (at, event) in order.iter().enumerate() {
        match event {
            Event::Arrives => {
                let fresh = within(signed_at, now, window);
                let mut copy = InjectionRequest {
                    source_agent: Some("agentx".into()),
                    target_agent: "agenty".into(),
                    request_id: Some("m-1".into()),
                    message: "hello".into(),
                    delivery_tier: Some(tier.into()),
                    ..Default::default()
                };
                *verdict(&mut copy) = Some(fresh);
                let claim = seen.reserve(&mut copy, now);
                // Dropped as a copy, or left to be looked at again: either way it is not delivered now.
                let dropped = claim.as_ref().is_some_and(|c| c.redelivery || c.wait.is_some());
                let proven = *verdict(&mut copy) == Some(true) && !dropped;
                if tier == "lan" && fresh && (taken_as_proven || under_way.iter().any(|(_, proven)| *proven)) {
                    assert!(dropped, "{tier}: a proven message was let in a second time at step {at} of {order:?}");
                }
                if proven {
                    assert!(fresh, "{tier}: a signature that is not fresh proved its sender at step {at} of {order:?}");
                    assert!(
                        !taken_as_proven && !under_way.iter().any(|(_, proven)| *proven),
                        "{tier}: one signature proved its sender twice, at step {at} of {order:?}"
                    );
                }
                if fresh && !taken && under_way.is_empty() {
                    assert!(proven, "{tier}: a fresh message that is not here in any copy was not let in as proven, at step {at} of {order:?}");
                }
                if let Some(claim) = claim.filter(|_| !dropped) {
                    under_way.push((claim, proven));
                }
            }
            Event::OldestTaken | Event::NewestTaken => {
                let which = if *event == Event::OldestTaken { 0 } else { under_way.len().saturating_sub(1) };
                if which < under_way.len() {
                    let (claim, proven) = under_way.remove(which);
                    seen.taken_at(&claim, now);
                    taken = true;
                    taken_as_proven |= proven;
                }
            }
            Event::OldestDropped | Event::NewestDropped => {
                let which = if *event == Event::OldestDropped { 0 } else { under_way.len().saturating_sub(1) };
                if which < under_way.len() {
                    let (claim, _) = under_way.remove(which);
                    seen.release(&claim);
                }
            }
            Event::Minute => now += 60,
            Event::WholeWindow => now += 2 * window,
            Event::Restart => {
                under_way.clear();
                seen = started(store);
            }
        }
    }
}

#[test]
fn a_signature_proves_its_sender_for_one_delivery_in_every_order() {
    let orders = every_order();
    assert!(orders.len() > 5_000, "{} orders", orders.len());
    let store = Arc::new(Store::open_in_memory().unwrap());
    // Each order starts long after the records of the one before it have ended.
    let mut start = 1_000_000_000;
    for (tier, window) in [("host", JEKT_SIG_MAX_AGE_SECS), ("channel", CHANNEL_SIG_MAX_AGE_SECS), ("lan", LAN_SIG_MAX_AGE_SECS)] {
        for order in &orders {
            play(&store, tier, window, start, order);
            start += 10 * DELIVERED_MEMORY_SECS;
        }
    }
}

/// Plays one order for a message with no proof, over `tier`. It is let in when no copy of it is here, and only then: a copy is
/// delivered once, and one is always delivered while none has been.
fn play_unproven(store: &Arc<Store>, tier: &str, start: i64, order: &[Event]) {
    let mut seen = started(store);
    let (mut now, mut under_way, mut taken) = (start, Vec::<Claim>::new(), false);
    for (at, event) in order.iter().enumerate() {
        match event {
            Event::Arrives => {
                let mut copy = InjectionRequest {
                    source_agent: Some("robin@someone".into()),
                    target_agent: "agenty".into(),
                    request_id: Some("m-1".into()),
                    message: "hello".into(),
                    delivery_tier: Some(tier.into()),
                    ..Default::default()
                };
                let claim = seen.reserve(&mut copy, now).unwrap();
                let here = (taken, !under_way.is_empty());
                let said = (claim.redelivery, claim.wait == Some(Wait::Copy));
                assert_eq!(said, (here.0, here.1 && !here.0), "{tier}: (dropped, waits) at step {at} of {order:?}");
                if said == (false, false) {
                    assert!(claim.first, "{tier}: not let in at step {at} of {order:?}");
                    under_way.push(claim);
                }
            }
            Event::OldestTaken | Event::NewestTaken => {
                if let Some(claim) = under_way.pop() {
                    seen.taken_at(&claim, now);
                    taken = true;
                }
            }
            Event::OldestDropped | Event::NewestDropped => {
                if let Some(claim) = under_way.pop() {
                    seen.release(&claim);
                }
            }
            Event::Minute => now += 60,
            Event::WholeWindow => now += 2 * LAN_SIG_MAX_AGE_SECS,
            Event::Restart => {
                under_way.clear();
                seen = started(store);
            }
        }
        assert!(under_way.len() <= 1, "{tier}: two copies on their way at step {at} of {order:?}");
    }
}

#[test]
fn a_message_nobody_can_prove_is_delivered_once_in_every_order() {
    let orders = every_order();
    let store = Arc::new(Store::open_in_memory().unwrap());
    let mut start = 1_000_000_000;
    for tier in ["lan", "wan"] {
        for order in &orders {
            play_unproven(&store, tier, start, order);
            start += 10 * DELIVERED_MEMORY_SECS;
        }
    }
}

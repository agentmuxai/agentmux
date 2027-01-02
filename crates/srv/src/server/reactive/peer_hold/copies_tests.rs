// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A held message and its two relay copies, in every state they can reach together: what its sender is told is true when it is
//! told, and the message never goes without a word.

use super::*;
use crate::backend::jekt_receipts::State as Receipt;
use std::collections::HashSet;

/// Where one relay copy is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    Relay,
    /// A computer claimed it: it delivers it, keeps it for its agent, drops it, or gives it back.
    Claimed,
    /// That computer keeps it for its agent.
    Kept,
    Agent,
    /// That computer would not have it, or let it expire.
    Dropped,
    /// Nobody took it before its window ended.
    RanOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RelayCopy {
    at: At,
    /// The relay watch's word on it.
    watched: &'static str,
    receipt: Option<Receipt>,
}

impl RelayCopy {
    fn new() -> Self {
        Self { at: At::Relay, watched: "sent", receipt: None }
    }
    fn with_a_computer(&self) -> bool {
        matches!(self.at, At::Claimed | At::Kept | At::Agent)
    }
    /// The relay's answer: it says "delivered" from the claim on.
    fn claimed(&self) -> bool {
        !matches!(self.at, At::Relay | At::RanOut)
    }
    fn used(&self, relay_answers: bool) -> UsedKey {
        let picked_up = self.watched == "picked up";
        after_used_key(self.receipt, Some(self.watched), if picked_up { Some(true) } else { relay_answers.then(|| self.claimed()) })
    }
}

/// The held message: its relay copies, whether its time ran out, and what its sender was told when it went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Held {
    copies: [Option<RelayCopy>; 2],
    ran_out: bool,
    told: Option<&'static str>,
}

/// What can happen to one copy next, its sender's computer aside.
fn moves(c: RelayCopy) -> Vec<RelayCopy> {
    let mut next = Vec::new();
    let mut to = |at| next.push(RelayCopy { at, ..c });
    let open = c.watched == "sent";
    match c.at {
        At::Relay if open => to(At::Claimed),
        At::Claimed => {
            [At::Agent, At::Kept, At::Dropped].into_iter().for_each(&mut to);
            if open {
                to(At::Relay);
            }
        }
        At::Kept => [At::Agent, At::Dropped].into_iter().for_each(&mut to),
        _ => {}
    }
    // Its receipt arrives, late or never: a computer with an older version sends none.
    let receipt = match c.at {
        At::Kept => Some(Receipt::Accepted),
        At::Agent => Some(Receipt::Delivered),
        At::Dropped => Some(Receipt::Refused),
        _ => None,
    };
    if receipt.is_some() && receipt != c.receipt {
        next.push(RelayCopy { receipt, watched: "picked up", ..c });
    }
    // Its window ends: the watch asks the relay, which may not answer.
    if open {
        let at = if c.at == At::Relay { At::RanOut } else { c.at };
        next.push(RelayCopy { at, watched: if c.claimed() { "picked up" } else { "gave up" }, ..c });
        next.push(RelayCopy { at, watched: "gave up", ..c });
    }
    next
}

/// One pass over the held message, by the decisions `send_row` makes.
fn pass(held: Held, lan: bool, relay_answers: bool) -> Held {
    let [first, second] = held.copies.map(|c| c.map_or(UsedKey::SendAnew, |c| c.used(relay_answers)));
    let only_second = only_the_second_counts(held.copies[0].and_then(|c| c.receipt), held.copies[1].is_some());
    let used = if only_second || first == UsedKey::SendAnew { second } else { first };
    let of_any = |is: &dyn Fn(&RelayCopy) -> bool| held.copies.iter().flatten().any(is);
    let sent = if held.ran_out { at_the_end(used).or(Some(Sent::Expired)) } else { by_relay_copy(used, lan) };
    let told = match sent {
        Some(Sent::Delivered) => "delivered",
        Some(Sent::Gone) => "passed on",
        Some(Sent::Expired) => "expired",
        Some(_) => return held,
        None => {
            // It goes out: over the LAN, or as the second relay copy, the last there is.
            assert!(!relay_answers || !of_any(&RelayCopy::with_a_computer), "sent while a computer has it: {held:?}");
            if lan || held.copies[1].is_some() {
                return held;
            }
            return Held { copies: [held.copies[0], Some(RelayCopy::new())], ..held };
        }
    };
    match told {
        "delivered" => assert!(of_any(&|c| c.at == At::Agent), "told delivered, and its agent does not have it: {held:?}"),
        "passed on" => assert!(of_any(&RelayCopy::claimed), "told passed on, and no computer took it: {held:?}"),
        // With no answer from the relay, only a receipt says that a computer has it.
        _ => assert!(!of_any(&|c| c.with_a_computer() && (relay_answers || c.receipt.is_some())), "told expired, and a computer has it: {held:?}"),
    }
    Held { told: Some(told), ..held }
}

#[test]
fn what_the_sender_of_a_held_message_is_told_is_true_whatever_its_relay_copies_do() {
    let start = Held { copies: [Some(RelayCopy::new()), None], ran_out: false, told: None };
    let (mut seen, mut left) = (HashSet::from([format!("{start:?}")]), vec![start]);
    let mut told = HashSet::new();
    while let Some(held) = left.pop() {
        if let Some(word) = held.told {
            told.insert(word);
            continue;
        }
        let mut next = Vec::new();
        for i in 0..2 {
            for copy in held.copies[i].map(moves).unwrap_or_default() {
                let mut after = held;
                after.copies[i] = Some(copy);
                next.push(after);
            }
        }
        next.push(Held { ran_out: true, ..held });
        for (lan, relay_answers) in [(true, true), (true, false), (false, true), (false, false)] {
            let after = pass(held, lan, relay_answers);
            assert!(!held.ran_out || after.told.is_some(), "its time ran out and it went without a word: {held:?}");
            next.push(after);
        }
        left.extend(next.into_iter().filter(|n| seen.insert(format!("{n:?}"))));
    }
    assert_eq!(told, HashSet::from(["delivered", "passed on", "expired"]), "every ending was reached, in {} states", seen.len());
}

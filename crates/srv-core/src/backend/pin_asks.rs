// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent's ask to move or forget one pin, waiting for the person (`app_api::pin_ask`).
//!
//! A pin says which key or install may speak under an agent's name, so changing one is the person's: the pins
//! screen, or one click on a card in the asking agent's own pane. srv builds each ask from its own record of the pin,
//! never from words the agent wrote, and keeps it here; the window shows it as a card. The person's answer reaches
//! srv only through the window (`pins.ask.answer`), takes the ask whole by its id, and carries nothing else: what is
//! changed is what the card showed, and an agent can neither answer nor change an ask that is waiting.
//!
//! An ask nobody answers ends after [`OPEN_MS`] and counts as a no. A no is remembered for [`SETTLED_MS`], so the same
//! change is not asked again at once.

use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

/// One pin change an agent asked the person for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PinAsk {
    /// Names this ask only: an answer to another ask, or to one that was replaced, changes nothing.
    pub id: String,
    /// `move` (accept the key or install that was refused for the name) or `forget` (drop the pin).
    pub change: String,
    /// `lan` (a key pinned to a name on the local network) or `wan` (an install pinned through the cloud).
    pub kind: String,
    /// The agent name the pin is for.
    pub agent_id: String,
    /// The channel of a `wan` pin; empty for `lan`.
    pub channel: String,
    /// The key (a short fingerprint) or install (`host~id8`) pinned now.
    pub from: String,
    /// The install the pinned key is bound to, as `host~id8`; empty when it is bound to none.
    pub from_install: String,
    /// What the pin becomes: the refused key or install. Empty for `forget`.
    pub to: String,
    /// The install behind the refused key, as `host~id8`; empty when the key came with no certificate.
    pub to_install: String,
    /// The agent's reason, as it wrote it.
    pub reason: String,
    /// The agent that asked, by its name.
    pub agent: String,
    /// The agent that asked, by its id: the one the log names.
    pub asker_id: String,
    /// The asking agent's pane, where the card shows.
    pub block_id: String,
    #[ts(type = "number")]
    pub requested_ms: u64,
}

/// How an ask ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The person allowed it and the pin changed.
    Allowed,
    /// The person said no.
    Declined,
    /// Nobody answered in time: a no.
    Expired,
}

/// What an ask comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    /// The person is asked: the card is shown. `new` when this ask made it, not one already waiting.
    Waiting { ask: PinAsk, new: bool },
    /// This same change ended a short while ago.
    Settled { outcome: Outcome, retry_after_ms: u64 },
}

/// At most this many asks wait at once; the oldest goes first.
const MAX_OPEN: usize = 16;
/// An ask nobody answers ends after this long, as a no.
pub const OPEN_MS: u64 = 10 * 60 * 1000;
/// How long how an ask ended is remembered; a no also keeps the same change from being asked again for this long.
pub const SETTLED_MS: u64 = 10 * 60 * 1000;

struct Settled {
    identity: String,
    /// What the yes or no was for: the change, the pin, the agent that asked and the key or install it named.
    pin: String,
    outcome: Outcome,
    at_ms: u64,
}

#[derive(Default)]
struct State {
    open: Vec<PinAsk>,
    settled: Vec<Settled>,
}

#[derive(Default)]
pub struct Asks {
    state: Mutex<State>,
}

pub fn asks() -> &'static Asks {
    static ASKS: OnceLock<Asks> = OnceLock::new();
    ASKS.get_or_init(Asks::default)
}

/// The change an ask is for, by what the person is shown and who asks: the same agent asking the same change again is the
/// same ask, and another agent's ask for it is its own, in its own pane.
fn identity(ask: &PinAsk) -> String {
    [&ask.change, &ask.kind, &ask.agent_id, &ask.channel, &ask.from, &ask.to, &ask.asker_id].map(String::as_str).join("\u{1f}")
}

/// What a yes was for, as the agent that asked can say it again: the change, the pin, the asker, and the key or install it named
/// (the refused one for a move, the pinned one for a forget). Another agent, or the same one naming something else, does not match.
fn allowed_key(change: &str, kind: &str, agent_id: &str, channel: &str, asker_id: &str, named: &str) -> String {
    [change, kind, agent_id, channel, asker_id, named].join("\u{1f}")
}

/// What `ask` was shown as the thing named: where an agent says what it saw (`expect`).
fn named_by(ask: &PinAsk) -> &str {
    if ask.change == "move" {
        &ask.to
    } else {
        &ask.from
    }
}

/// One ask waits for a pin from one agent at a time: the same agent asking another change for it replaces its own ask.
fn same_pin_and_asker(a: &PinAsk, b: &PinAsk) -> bool {
    a.kind == b.kind && a.agent_id == b.agent_id && a.channel == b.channel && a.asker_id == b.asker_id
}

impl Asks {
    fn lock(&self, now_ms: u64) -> std::sync::MutexGuard<'_, State> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let (kept, ended): (Vec<_>, Vec<_>) = std::mem::take(&mut state.open).into_iter().partition(|ask| now_ms.saturating_sub(ask.requested_ms) < OPEN_MS);
        state.open = kept;
        for ask in ended {
            state.settled.push(Settled { identity: identity(&ask), pin: allowed_key(&ask.change, &ask.kind, &ask.agent_id, &ask.channel, &ask.asker_id, named_by(&ask)), outcome: Outcome::Expired, at_ms: ask.requested_ms.saturating_add(OPEN_MS) });
        }
        state.settled.retain(|s| now_ms.saturating_sub(s.at_ms) < SETTLED_MS);
        state
    }

    /// Asks the person. The same change that is already waiting is asked once, and the card stays as it is (what
    /// the person is shown never changes under them); another change for the same pin replaces it, with a new id.
    pub fn ask(&self, ask: PinAsk, now_ms: u64) -> Asked {
        let mut state = self.lock(now_ms);
        let id = identity(&ask);
        if let Some(pos) = state.settled.iter().position(|s| s.identity == id) {
            let s = &state.settled[pos];
            let (outcome, at_ms) = (s.outcome, s.at_ms);
            // An ask that timed out is told once; the next ask is a new one.
            if outcome == Outcome::Expired {
                state.settled.remove(pos);
            }
            return Asked::Settled { outcome, retry_after_ms: SETTLED_MS.saturating_sub(now_ms.saturating_sub(at_ms)) };
        }
        if let Some(kept) = state.open.iter().find(|k| identity(k) == id) {
            return Asked::Waiting { ask: kept.clone(), new: false };
        }
        state.open.retain(|k| !same_pin_and_asker(k, &ask));
        if state.open.len() >= MAX_OPEN {
            state.open.remove(0);
        }
        state.open.push(ask.clone());
        Asked::Waiting { ask, new: true }
    }

    /// The asks waiting for the person.
    pub fn list(&self, now_ms: u64) -> Vec<PinAsk> {
        self.lock(now_ms).open.clone()
    }

    /// Takes ask `id` out of the waiting ones, once: whoever gets it is the one answer to it.
    pub fn take(&self, id: &str, now_ms: u64) -> Option<PinAsk> {
        let mut state = self.lock(now_ms);
        let pos = state.open.iter().position(|ask| ask.id == id)?;
        Some(state.open.remove(pos))
    }

    /// Remembers how a taken ask ended.
    pub fn settle(&self, ask: &PinAsk, outcome: Outcome, now_ms: u64) {
        let mut state = self.lock(now_ms);
        let id = identity(ask);
        state.settled.retain(|s| s.identity != id);
        state.settled.push(Settled { identity: id, pin: allowed_key(&ask.change, &ask.kind, &ask.agent_id, &ask.channel, &ask.asker_id, named_by(ask)), outcome, at_ms: now_ms });
    }

    /// How long ago the person allowed this kind of change for this pin, when they did within [`SETTLED_MS`]: what an agent
    /// asking again is told once the pin has moved and there is nothing left to ask about.
    pub fn allowed_ago_ms(&self, change: &str, kind: &str, agent_id: &str, channel: &str, asker_id: &str, named: &str, now_ms: u64) -> Option<u64> {
        let pin = allowed_key(change, kind, agent_id, channel, asker_id, named);
        self.lock(now_ms).settled.iter().filter(|s| s.pin == pin && s.outcome == Outcome::Allowed).map(|s| now_ms.saturating_sub(s.at_ms)).min()
    }

    /// Ends every ask for the pin of `agent_id` that is waiting: the pin changed by another way.
    pub fn forget_pin(&self, kind: &str, agent_id: &str, channel: &str, now_ms: u64) {
        self.lock(now_ms).open.retain(|k| !(k.kind == kind && k.agent_id == agent_id && k.channel == channel));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(id: &str, change: &str, from: &str, to: &str, at: u64) -> PinAsk {
        PinAsk {
            id: id.into(),
            change: change.into(),
            kind: "lan".into(),
            agent_id: "opaz".into(),
            channel: String::new(),
            from: from.into(),
            from_install: "charlie~2vb2zq".into(),
            to: to.into(),
            to_install: "charlie~iavk4j".into(),
            reason: "charlie runs the stable install".into(),
            agent: "Fenn".into(),
            asker_id: "fenn".into(),
            block_id: "b1".into(),
            requested_ms: at,
        }
    }

    #[test]
    fn the_same_change_is_asked_once_and_the_card_is_not_rewritten() {
        let asks = Asks::default();
        assert!(matches!(asks.ask(ask("a", "move", "f1", "f2", 10), 10), Asked::Waiting { new: true, .. }));
        let Asked::Waiting { ask: kept, new } = asks.ask(ask("b", "move", "f1", "f2", 20), 20) else { panic!("waiting") };
        assert!(!new);
        assert_eq!((kept.id.as_str(), kept.requested_ms), ("a", 10));
        assert_eq!(asks.list(20).len(), 1);
    }

    #[test]
    fn another_change_for_the_same_pin_replaces_the_ask_and_the_old_id_answers_nothing() {
        let asks = Asks::default();
        asks.ask(ask("a", "move", "f1", "f2", 10), 10);
        asks.ask(ask("b", "forget", "f1", "", 20), 20);
        let waiting = asks.list(20);
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].id, "b");
        assert!(asks.take("a", 20).is_none(), "the id of the replaced ask is gone");
        assert_eq!(asks.take("b", 20).map(|a| a.change), Some("forget".to_string()));
        assert!(asks.take("b", 20).is_none(), "an ask is taken once");
    }

    #[test]
    fn a_no_is_remembered_and_the_same_change_is_not_asked_again_at_once() {
        let asks = Asks::default();
        asks.ask(ask("a", "move", "f1", "f2", 0), 0);
        let taken = asks.take("a", 100).unwrap();
        asks.settle(&taken, Outcome::Declined, 100);
        assert_eq!(asks.ask(ask("b", "move", "f1", "f2", 200), 200), Asked::Settled { outcome: Outcome::Declined, retry_after_ms: SETTLED_MS - 100 });
        assert!(asks.list(200).is_empty());
        assert!(matches!(asks.ask(ask("c", "move", "f1", "f2", 100 + SETTLED_MS), 100 + SETTLED_MS), Asked::Waiting { new: true, .. }));
    }

    #[test]
    fn a_yes_is_remembered_so_the_asking_agent_can_read_it() {
        let asks = Asks::default();
        asks.ask(ask("a", "move", "f1", "f2", 0), 0);
        let taken = asks.take("a", 5).unwrap();
        asks.settle(&taken, Outcome::Allowed, 5);
        assert!(matches!(asks.ask(ask("b", "move", "f1", "f2", 6), 6), Asked::Settled { outcome: Outcome::Allowed, .. }));
        assert!(matches!(asks.ask(ask("b", "move", "f1", "f2", 7), 7), Asked::Settled { outcome: Outcome::Allowed, .. }), "and it stays readable");
    }

    #[test]
    fn an_ask_nobody_answers_ends_as_a_no_is_told_once_and_cannot_be_answered_late() {
        let asks = Asks::default();
        asks.ask(ask("a", "move", "f1", "f2", 0), 0);
        assert!(asks.list(OPEN_MS).is_empty());
        assert!(asks.take("a", OPEN_MS).is_none(), "too late to allow it");
        assert!(matches!(asks.ask(ask("b", "move", "f1", "f2", OPEN_MS + 1), OPEN_MS + 1), Asked::Settled { outcome: Outcome::Expired, .. }));
        assert!(matches!(asks.ask(ask("c", "move", "f1", "f2", OPEN_MS + 2), OPEN_MS + 2), Asked::Waiting { new: true, .. }), "the next ask is a new one");
    }

    #[test]
    fn the_oldest_goes_when_too_many_wait() {
        let asks = Asks::default();
        for n in 0..=MAX_OPEN {
            let mut a = ask(&format!("a{n}"), "move", "f1", "f2", n as u64);
            a.agent_id = format!("name{n}");
            asks.ask(a, n as u64);
        }
        let waiting = asks.list(MAX_OPEN as u64);
        assert_eq!(waiting.len(), MAX_OPEN);
        assert!(waiting.iter().all(|a| a.id != "a0"));
    }

    #[test]
    fn an_agent_asking_again_after_a_yes_is_told_how_long_ago() {
        let asks = Asks::default();
        assert_eq!(asks.allowed_ago_ms("move", "lan", "opaz", "", "fenn", "f2", 0), None);
        asks.ask(ask("a", "move", "f1", "f2", 0), 0);
        let taken = asks.take("a", 5).unwrap();
        asks.settle(&taken, Outcome::Allowed, 5);
        assert_eq!(asks.allowed_ago_ms("move", "lan", "opaz", "", "fenn", "f2", 65), Some(60));
        assert_eq!(asks.allowed_ago_ms("forget", "lan", "opaz", "", "fenn", "f1", 65), None, "a yes to a move is not a yes to a forget");
        assert_eq!(asks.allowed_ago_ms("move", "lan", "opaz", "", "fenn", "f3", 65), None, "nor is it a yes to another key than the one allowed");
        assert_eq!(asks.allowed_ago_ms("move", "lan", "opaz", "", "someone-else", "f2", 65), None, "nor is it told to another agent");
        assert_eq!(asks.allowed_ago_ms("move", "lan", "opaz", "", "fenn", "f2", 5 + SETTLED_MS), None, "and it is forgotten after a while");
    }

    #[test]
    fn two_agents_asking_the_same_change_each_have_their_own_ask_in_their_own_pane() {
        let asks = Asks::default();
        asks.ask(ask("a", "move", "f1", "f2", 0), 0);
        let mut other = ask("b", "move", "f1", "f2", 1);
        other.asker_id = "korp".into();
        other.agent = "Korp".into();
        other.block_id = "b2".into();
        let Asked::Waiting { ask: second, new } = asks.ask(other.clone(), 1) else { panic!("waiting") };
        assert!(new, "it is not told it is the first agent's ask");
        assert_eq!((second.id.as_str(), second.block_id.as_str()), ("b", "b2"));
        assert_eq!(asks.list(1).len(), 2);
        // The first agent's no is not the second agent's.
        let first = asks.take("a", 2).unwrap();
        asks.settle(&first, Outcome::Declined, 2);
        assert!(matches!(asks.ask(other, 3), Asked::Waiting { new: false, .. }), "the second agent's ask still waits and is not declined");
        // One agent replacing its own ask leaves the other agents' alone.
        let mut forget = ask("c", "forget", "f1", "", 4);
        forget.asker_id = "korp".into();
        asks.ask(forget, 4);
        let waiting: Vec<_> = asks.list(4).into_iter().map(|a| a.id).collect();
        assert_eq!(waiting, vec!["c".to_string()]);
    }

    #[test]
    fn a_pin_changed_another_way_ends_its_ask() {
        let asks = Asks::default();
        asks.ask(ask("a", "move", "f1", "f2", 0), 0);
        asks.forget_pin("lan", "opaz", "", 1);
        assert!(asks.list(1).is_empty());
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent's proposal to add a service to this install's registry (`jekt_services`), waiting for the person
//! (`app_api::service_ask`).
//!
//! A service is accepted by what this machine's registry says, so adding one is the person's: one click on a card in the
//! proposing agent's own pane. The proposal is what the agent named (a service name, its public key, the kinds it may send,
//! the tier and the recipients) and its reason; srv keeps it here and the window shows it. The person's answer reaches srv
//! only through the window (`services.ask.answer`), takes the proposal whole by its id, and carries nothing else: what is
//! added is what the card showed. An agent can neither answer nor change a proposal that is waiting.
//!
//! A proposal nobody answers ends after [`OPEN_MS`] and counts as a no. A no is remembered for [`SETTLED_MS`], so the
//! same proposal is not made again at once.

use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

/// One service an agent proposed, as the person is shown it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ServiceAsk {
    /// Names this proposal only: an answer to another one, or to one that was replaced, changes nothing.
    pub id: String,
    /// The service name (`a-z 0-9 . _ -`).
    pub name: String,
    /// The service's public key, unpadded base64url, and its key id: what the registry would hold.
    pub key: String,
    pub key_id: String,
    /// The kinds the service may send, the tier its notices get (`info` or `coord`) and the agents it may send to (`*` for any).
    pub kinds: Vec<String>,
    pub max_tier: String,
    pub to: Vec<String>,
    /// The agent's reason, as it wrote it.
    pub reason: String,
    /// The agent that proposed it, by its name, and by its id: the one the registry records.
    pub agent: String,
    pub asker_id: String,
    /// The proposing agent's pane, where the card shows.
    pub block_id: String,
    #[ts(type = "number")]
    pub requested_ms: u64,
}

/// How a proposal ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The person allowed it and the service was added.
    Allowed,
    /// The person said no.
    Declined,
    /// Nobody answered in time: a no.
    Expired,
}

/// What a proposal comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    /// The person is asked: the card is shown. `new` when this call made it, not one already waiting.
    Waiting { ask: ServiceAsk, new: bool },
    /// This same proposal ended a short while ago.
    Settled { outcome: Outcome, retry_after_ms: u64 },
}

/// At most this many proposals wait at once; the oldest goes first.
const MAX_OPEN: usize = 16;
/// A proposal nobody answers ends after this long, as a no.
pub const OPEN_MS: u64 = 10 * 60 * 1000;
/// How long how a proposal ended is remembered; a no also keeps the same proposal from being made again for this long.
pub const SETTLED_MS: u64 = 10 * 60 * 1000;

struct Settled {
    identity: String,
    outcome: Outcome,
    at_ms: u64,
}

#[derive(Default)]
struct State {
    open: Vec<ServiceAsk>,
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

/// What a proposal is, by what the person is shown and who proposes: the same agent proposing the same thing again is the same
/// proposal, and another agent's is its own, in its own pane.
fn identity(ask: &ServiceAsk) -> String {
    let (kinds, to) = (ask.kinds.join(","), ask.to.join(","));
    [ask.name.as_str(), &ask.key, &kinds, &ask.max_tier, &to, &ask.asker_id].join("\u{1f}")
}

impl Asks {
    fn lock(&self, now_ms: u64) -> std::sync::MutexGuard<'_, State> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let (kept, ended): (Vec<_>, Vec<_>) = std::mem::take(&mut state.open).into_iter().partition(|ask| now_ms.saturating_sub(ask.requested_ms) < OPEN_MS);
        state.open = kept;
        for ask in ended {
            state.settled.push(Settled { identity: identity(&ask), outcome: Outcome::Expired, at_ms: ask.requested_ms.saturating_add(OPEN_MS) });
        }
        state.settled.retain(|s| now_ms.saturating_sub(s.at_ms) < SETTLED_MS);
        state
    }

    /// Asks the person. The same proposal that is already waiting is asked once, and the card stays as it is (what the person is
    /// shown never changes under them); another proposal from the same agent for the same name replaces it, with a new id.
    pub fn ask(&self, ask: ServiceAsk, now_ms: u64) -> Asked {
        let mut state = self.lock(now_ms);
        let id = identity(&ask);
        if let Some(pos) = state.settled.iter().position(|s| s.identity == id) {
            let (outcome, at_ms) = (state.settled[pos].outcome, state.settled[pos].at_ms);
            // A proposal that timed out is told once; the next one is new.
            if outcome == Outcome::Expired {
                state.settled.remove(pos);
            }
            return Asked::Settled { outcome, retry_after_ms: SETTLED_MS.saturating_sub(now_ms.saturating_sub(at_ms)) };
        }
        if let Some(kept) = state.open.iter().find(|k| identity(k) == id) {
            return Asked::Waiting { ask: kept.clone(), new: false };
        }
        state.open.retain(|k| !(k.name == ask.name && k.asker_id == ask.asker_id));
        if state.open.len() >= MAX_OPEN {
            state.open.remove(0);
        }
        state.open.push(ask.clone());
        Asked::Waiting { ask, new: true }
    }

    /// Whether the person allowed this very proposal (the same agent, name, key, kinds, tier and recipients) and it is still
    /// remembered: the agent that asks again for its answer is told so even though the service is by now in the registry.
    pub fn was_allowed(&self, ask: &ServiceAsk, now_ms: u64) -> bool {
        let id = identity(ask);
        self.lock(now_ms).settled.iter().any(|s| s.identity == id && s.outcome == Outcome::Allowed)
    }

    /// The proposals waiting for the person.
    pub fn list(&self, now_ms: u64) -> Vec<ServiceAsk> {
        self.lock(now_ms).open.clone()
    }

    /// Proposal `id` as it waits, left where it is: the card stays up while something that may fail is done for it.
    pub fn find(&self, id: &str, now_ms: u64) -> Option<ServiceAsk> {
        self.lock(now_ms).open.iter().find(|ask| ask.id == id).cloned()
    }

    /// Takes proposal `id` out of the waiting ones, once: whoever gets it is the one answer to it.
    pub fn take(&self, id: &str, now_ms: u64) -> Option<ServiceAsk> {
        let mut state = self.lock(now_ms);
        let pos = state.open.iter().position(|ask| ask.id == id)?;
        Some(state.open.remove(pos))
    }

    /// Remembers how a taken proposal ended.
    pub fn settle(&self, ask: &ServiceAsk, outcome: Outcome, now_ms: u64) {
        let mut state = self.lock(now_ms);
        let id = identity(ask);
        state.settled.retain(|s| s.identity != id);
        state.settled.push(Settled { identity: id, outcome, at_ms: now_ms });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(id: &str, name: &str, key: &str, at: u64) -> ServiceAsk {
        ServiceAsk {
            id: id.into(),
            name: name.into(),
            key: key.into(),
            key_id: "kid".into(),
            kinds: vec!["info".into(), "status".into()],
            max_tier: "info".into(),
            to: vec!["*".into()],
            reason: "the CI posts build results".into(),
            agent: "Fenn".into(),
            asker_id: "fenn".into(),
            block_id: "b1".into(),
            requested_ms: at,
        }
    }

    #[test]
    fn the_same_proposal_is_asked_once_and_the_card_is_not_rewritten() {
        let asks = Asks::default();
        assert!(matches!(asks.ask(ask("a", "ci", "k1", 10), 10), Asked::Waiting { new: true, .. }));
        let Asked::Waiting { ask: kept, new } = asks.ask(ask("b", "ci", "k1", 20), 20) else { panic!("waiting") };
        assert!(!new);
        assert_eq!((kept.id.as_str(), kept.requested_ms), ("a", 10));
        assert_eq!(asks.list(20).len(), 1);
    }

    #[test]
    fn another_key_for_the_same_name_from_the_same_agent_replaces_the_proposal_and_the_old_id_answers_nothing() {
        let asks = Asks::default();
        asks.ask(ask("a", "ci", "k1", 10), 10);
        asks.ask(ask("b", "ci", "k2", 20), 20);
        let waiting = asks.list(20);
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].id, "b");
        assert!(asks.take("a", 20).is_none(), "the id of the replaced proposal is gone");
        assert!(asks.take("b", 20).is_some());
        assert!(asks.take("b", 20).is_none(), "a proposal is taken once");
    }

    #[test]
    fn a_no_is_remembered_and_the_same_proposal_is_not_made_again_at_once() {
        let asks = Asks::default();
        asks.ask(ask("a", "ci", "k1", 0), 0);
        let taken = asks.take("a", 100).unwrap();
        asks.settle(&taken, Outcome::Declined, 100);
        assert_eq!(asks.ask(ask("b", "ci", "k1", 200), 200), Asked::Settled { outcome: Outcome::Declined, retry_after_ms: SETTLED_MS - 100 });
        assert!(asks.list(200).is_empty());
        assert!(matches!(asks.ask(ask("c", "ci", "k1", 100 + SETTLED_MS), 100 + SETTLED_MS), Asked::Waiting { new: true, .. }));
    }

    #[test]
    fn a_proposal_nobody_answers_ends_as_a_no_and_cannot_be_answered_late() {
        let asks = Asks::default();
        asks.ask(ask("a", "ci", "k1", 0), 0);
        assert!(asks.list(OPEN_MS).is_empty());
        assert!(asks.take("a", OPEN_MS).is_none(), "too late to allow it");
        assert!(matches!(asks.ask(ask("b", "ci", "k1", OPEN_MS + 1), OPEN_MS + 1), Asked::Settled { outcome: Outcome::Expired, .. }));
        assert!(matches!(asks.ask(ask("c", "ci", "k1", OPEN_MS + 2), OPEN_MS + 2), Asked::Waiting { new: true, .. }), "the next one is new");
    }

    #[test]
    fn two_agents_proposing_the_same_service_each_have_their_own_card_and_no() {
        let asks = Asks::default();
        asks.ask(ask("a", "ci", "k1", 0), 0);
        let mut other = ask("b", "ci", "k1", 1);
        other.asker_id = "korp".into();
        other.agent = "Korp".into();
        other.block_id = "b2".into();
        assert!(matches!(asks.ask(other.clone(), 1), Asked::Waiting { new: true, .. }));
        assert_eq!(asks.list(1).len(), 2);
        let first = asks.take("a", 2).unwrap();
        asks.settle(&first, Outcome::Declined, 2);
        assert!(matches!(asks.ask(other, 3), Asked::Waiting { new: false, .. }), "the second agent's proposal still waits");
    }

    #[test]
    fn the_oldest_goes_when_too_many_wait() {
        let asks = Asks::default();
        for n in 0..=MAX_OPEN {
            asks.ask(ask(&format!("a{n}"), &format!("svc{n}"), "k", n as u64), n as u64);
        }
        let waiting = asks.list(MAX_OPEN as u64);
        assert_eq!(waiting.len(), MAX_OPEN);
        assert!(waiting.iter().all(|a| a.id != "a0"));
    }
}

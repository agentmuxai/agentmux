// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether a paired machine is there (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` section 8, "Away"): a paired install not seen for sixty seconds is
//! *away* and is *back* when it is seen again. Each change is one `lan:pairing` event, so a window and Chat show "unreachable" and "reachable"
//! without polling. A pairing that is away is not unpaired, and nothing here ends one. A machine that was unpaired while it was away is told
//! when it is seen again (`ops::owed_due`).
//!
//! The decision is a plain function of what was seen last, so it is tested without a clock or a network.

use std::collections::HashMap;
use std::time::Duration;

use super::lists::AWAY_SECS;
use crate::server::AppState;

/// How often the watcher looks at the network.
const EVERY: Duration = Duration::from_secs(15);

/// A paired install as one look sees it.
pub(crate) struct Seen {
    pub install_id: String,
    pub person_id: String,
    /// The install announces itself on the network now.
    pub on_network: bool,
    /// When this machine last saw the install (seconds), 0 for never.
    pub last_seen_at: i64,
}

/// One change of whether a paired install is there.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Change {
    pub install_id: String,
    pub person_id: String,
    /// `away` or `back`.
    pub state: &'static str,
    pub reason: &'static str,
}

/// The installs this look sees, against whether each was there at the last look. `known` holds whether each install was there; it is updated.
/// The first look of an install only records where it stands: what a consumer first needs is the list, and an event is a change.
pub(crate) fn changes(known: &mut HashMap<String, bool>, seen: &[Seen], now: i64) -> Vec<Change> {
    let mut out = Vec::new();
    for s in seen {
        let there = s.on_network || (s.last_seen_at > 0 && now - s.last_seen_at < AWAY_SECS);
        match known.insert(s.install_id.clone(), there) {
            Some(was) if was && !there => out.push(Change { install_id: s.install_id.clone(), person_id: s.person_id.clone(), state: "away", reason: "this machine has not seen it for a minute" }),
            Some(was) if !was && there => out.push(Change { install_id: s.install_id.clone(), person_id: s.person_id.clone(), state: "back", reason: "this machine sees it again" }),
            _ => {}
        }
    }
    // An install that is no longer paired is forgotten, so pairing it again starts fresh.
    known.retain(|id, _| seen.iter().any(|s| &s.install_id == id));
    out
}

/// The installs on the network now: announced with an address, and not stopped answering.
pub(crate) fn on_network(state: &AppState) -> Vec<String> {
    let polled = agentmux_common::time::now_secs_u64();
    state.lan_discovery.get_all_instances().into_iter().filter(|p| !p.address.is_empty() && !p.stopped_answering(polled)).map(|p| p.install_id).collect()
}

/// One look: the paired installs, which are on the network, and what changed. Refreshes when each was last seen.
fn look(state: &AppState, known: &mut HashMap<String, bool>) -> Vec<Change> {
    let Some(wan) = super::wan(state) else { return Vec::new() };
    let now = super::now();
    let on_network = on_network(state);
    let pairings = wan.lan_pairings_list().unwrap_or_default();
    let mut seen = Vec::new();
    for p in &pairings {
        let here = !p.install_id.is_empty() && on_network.iter().any(|n| n == &p.install_id);
        let last_seen_at = if here {
            let _ = wan.lan_pairing_seen(&p.install_id, now);
            now
        } else {
            p.last_seen_at
        };
        seen.push(Seen { install_id: p.install_id.clone(), person_id: p.person_id.clone(), on_network: here, last_seen_at });
    }
    changes(known, &seen, now)
}

/// Watch the paired installs for as long as this process runs.
pub(crate) fn start(state: &AppState) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
    let state = state.clone();
    runtime.spawn(async move {
        let mut known = HashMap::new();
        let mut retries = super::ops::Retries::default();
        loop {
            tokio::time::sleep(EVERY).await;
            for change in look(&state, &mut known) {
                super::publish(&state, &change.install_id, &change.person_id, change.state, change.reason);
            }
            // A machine unpaired while it was away is told as soon as it is seen again, apart from this loop: a slow peer holds up no event.
            let due = super::ops::owed_due(&state, &mut retries, super::now());
            if !due.is_empty() {
                let state = state.clone();
                tokio::spawn(async move { super::ops::send_owed_notices(&state, due).await });
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(id: &str, on_network: bool, last_seen_at: i64) -> Seen {
        Seen { install_id: id.into(), person_id: "loc:pat".into(), on_network, last_seen_at }
    }

    #[test]
    fn the_first_look_only_records_where_each_install_stands() {
        let mut known = HashMap::new();
        assert!(changes(&mut known, &[seen("a", true, 100), seen("b", false, 0)], 1000).is_empty());
        assert_eq!(known.get("a"), Some(&true));
        assert_eq!(known.get("b"), Some(&false));
    }

    #[test]
    fn an_install_that_is_gone_for_a_minute_is_away_once_and_back_once() {
        let mut known = HashMap::new();
        changes(&mut known, &[seen("a", true, 1000)], 1000);
        // Gone, but seen within the minute: still there.
        assert!(changes(&mut known, &[seen("a", false, 1000)], 1000 + AWAY_SECS - 1).is_empty());
        // A minute on: away, and said once.
        let gone = changes(&mut known, &[seen("a", false, 1000)], 1000 + AWAY_SECS);
        assert_eq!(gone.len(), 1);
        assert_eq!((gone[0].state, gone[0].install_id.as_str(), gone[0].person_id.as_str()), ("away", "a", "loc:pat"));
        assert!(changes(&mut known, &[seen("a", false, 1000)], 1000 + AWAY_SECS + 15).is_empty(), "not said twice");
        // Seen again: back, once.
        let back = changes(&mut known, &[seen("a", true, 2000)], 2000);
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].state, "back");
        assert!(changes(&mut known, &[seen("a", true, 2015)], 2015).is_empty());
    }

    #[test]
    fn each_install_is_told_on_its_own_and_an_unpaired_one_is_forgotten() {
        let mut known = HashMap::new();
        changes(&mut known, &[seen("a", true, 1000), seen("b", true, 1000)], 1000);
        let out = changes(&mut known, &[seen("a", false, 1000), seen("b", true, 1100)], 1100);
        assert_eq!(out.iter().map(|c| (c.install_id.as_str(), c.state)).collect::<Vec<_>>(), vec![("a", "away")]);
        // `b` is unpaired and paired again later: its first look after that records, and does not say "back".
        changes(&mut known, &[seen("a", false, 1000)], 1200);
        assert!(!known.contains_key("b"));
        assert!(changes(&mut known, &[seen("a", false, 1000), seen("b", false, 0)], 1300).is_empty());
    }

    #[test]
    fn an_install_never_seen_is_not_there_and_says_nothing() {
        let mut known = HashMap::new();
        changes(&mut known, &[seen("a", false, 0)], 1000);
        assert!(changes(&mut known, &[seen("a", false, 0)], 5000).is_empty());
    }
}

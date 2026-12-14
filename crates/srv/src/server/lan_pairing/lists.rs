// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The two lists Chat's LAN tier reads (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` section 9, items 1 and 2): the people this machine is
//! paired with and the agents they share, and every machine on the network with the state the gate gives it. Both are the person's:
//! they are actions of the person route, so no agent of this machine reads them as itself.
//!
//! The builders are plain functions of what is stored and what the network shows, so each answer is tested without a server.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::backend::lan::discovery::LanInstance;
use crate::backend::storage::wan_identity::pairings::{Pairing, Relation};
use crate::server::lan_gate::classify::{self, Classified};
use crate::server::AppState;

/// How long a paired install may go unseen before it is "away" (section 8): its agents are listed as unreachable, and it is not unpaired.
pub(crate) const AWAY_SECS: i64 = 60;

/// What a paired install shows of itself on the network now, and what it shares.
pub(crate) struct InstallFacts {
    pub on_network: bool,
    /// The agents this install shares with this machine.
    pub shares_with_me: Vec<String>,
}

fn online(pairing: &Pairing, facts: &InstallFacts, now: i64) -> bool {
    facts.on_network || (pairing.last_seen_at > 0 && now - pairing.last_seen_at < AWAY_SECS)
}

/// What the person sees for a person's install in the picker.
fn state_word(online: bool) -> &'static str {
    if online { "online" } else { "away" }
}

/// The paired people: one entry per person id, with the installs paired and the agents shared in either direction.
/// `facts` answers per install id; `shared_by_me` is what this machine shares with a person, by person id.
pub(crate) fn people(pairings: &[Pairing], facts: &dyn Fn(&str) -> InstallFacts, shared_by_me: &dyn Fn(&str) -> Vec<String>, now: i64) -> Vec<Value> {
    let mut order: Vec<&str> = Vec::new();
    let mut by_person: BTreeMap<&str, Vec<&Pairing>> = BTreeMap::new();
    for p in pairings {
        if !by_person.contains_key(p.person_id.as_str()) {
            order.push(&p.person_id);
        }
        by_person.entry(&p.person_id).or_default().push(p);
    }
    order
        .into_iter()
        .map(|person_id| {
            let installs = &by_person[person_id];
            let first = installs[0];
            let own = installs.iter().any(|p| p.relation == Relation::Own);
            let mut any_online = false;
            let mut rows = Vec::new();
            // lower-cased name -> (name, shared with me, by which online state)
            let mut agents: BTreeMap<String, (String, bool, bool)> = BTreeMap::new();
            for p in installs {
                let f = facts(&p.install_id);
                let up = online(p, &f, now);
                any_online |= up;
                rows.push(json!({ "install_id": p.install_id, "host": p.host_hint, "state": state_word(up) }));
                for name in f.shares_with_me {
                    let entry = agents.entry(name.to_lowercase()).or_insert((name, true, false));
                    entry.1 = true;
                    entry.2 |= up;
                }
            }
            let mine = shared_by_me(person_id);
            for name in &mine {
                agents.entry(name.to_lowercase()).or_insert((name.clone(), false, any_online));
            }
            let agents: Vec<Value> = agents
                .into_iter()
                .map(|(id, (name, with_me, up))| {
                    let by_me = mine.iter().any(|m| m.to_lowercase() == id);
                    json!({ "name": name, "id": id, "status": state_word(up), "shared_with_me": with_me, "shared_by_me": by_me })
                })
                .collect();
            let name = if first.nickname.is_empty() { first.person_name.as_str() } else { first.nickname.as_str() };
            json!({ "person_id": person_id, "name": name, "relation": if own { "own" } else { "other" }, "installs": rows, "agents": agents })
        })
        .collect()
}

/// One machine on the network with the state the gate gives it. A host from before install ids has none to ask about: it is `old-host`.
pub(crate) fn peer_row(peer: &LanInstance, classified: Option<&Classified>) -> Value {
    let (state, why, person) = match classified {
        Some(c) => (
            c.state.label(),
            c.why.clone(),
            c.pairing.as_ref().map(|p| json!({ "person_id": p.person_id, "name": p.person_name })),
        ),
        None => ("old-host", "this machine's AgentMux is from before install ids existed, so it is not told apart from another".to_string(), None),
    };
    json!({
        "install_id": peer.install_id,
        "host": peer.hostname,
        "address": peer.address,
        "os": peer.os,
        "version": peer.version,
        "channel": peer.channel,
        "state": state,
        "why": why,
        "person": person,
    })
}

/// The people list of this machine now.
pub(crate) fn people_now(state: &AppState) -> Vec<Value> {
    let Some(wan) = super::wan(state) else { return Vec::new() };
    let pairings = wan.lan_pairings_list().unwrap_or_default();
    let on_network: Vec<String> = state.lan_discovery.get_all_instances().into_iter().map(|p| p.install_id).collect();
    let facts = |id: &str| InstallFacts {
        on_network: !id.is_empty() && on_network.iter().any(|n| n == id),
        shares_with_me: wan.lan_person_agents_list(id).unwrap_or_default().into_iter().map(|(name, _)| name).collect(),
    };
    let shared_by_me = |person_id: &str| wan.lan_shares_get(person_id, crate::server::lan_gate::people::SHARE_AGENT).unwrap_or_default();
    people(&pairings, &facts, &shared_by_me, super::now())
}

/// Every machine on the network now with its state. The directory is asked only for installs nobody here has a record of, and only
/// within `classify`'s own budget.
pub(crate) async fn peers_now(state: &AppState) -> Vec<Value> {
    let mut rows = Vec::new();
    for peer in state.lan_discovery.get_all_instances() {
        if peer.address.is_empty() {
            continue;
        }
        if peer.install_id.is_empty() {
            rows.push(peer_row(&peer, None));
            continue;
        }
        let classified = classify::classify(state, &peer.install_id).await;
        rows.push(peer_row(&peer, Some(&classified)));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::wan_identity::pairings::Made;

    fn pairing(install: &str, person: &str, name: &str, relation: Relation, last_seen: i64) -> Pairing {
        Pairing {
            install_id: install.into(),
            public_key: String::new(),
            host_hint: format!("host-{install}"),
            person_id: person.into(),
            person_name: name.into(),
            nickname: String::new(),
            relation,
            made: Made::Code,
            paired_at: 1,
            last_seen_at: last_seen,
            seal: String::new(),
        }
    }

    fn facts_of(on: &'static [&'static str], shares: &'static [(&'static str, &'static [&'static str])]) -> impl Fn(&str) -> InstallFacts {
        move |id| InstallFacts { on_network: on.contains(&id), shares_with_me: shares.iter().find(|(i, _)| *i == id).map(|(_, a)| a.iter().map(|s| s.to_string()).collect()).unwrap_or_default() }
    }

    #[test]
    fn a_person_with_two_installs_is_one_entry_online_if_either_is_seen() {
        let pairings = [pairing("a1", "loc:pat", "Pat", Relation::Other, 0), pairing("a2", "loc:pat", "Pat", Relation::Other, 0)];
        let out = people(&pairings, &facts_of(&["a2"], &[]), &|_| vec![], 1000);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["person_id"], "loc:pat");
        assert_eq!(out[0]["relation"], "other");
        let installs = out[0]["installs"].as_array().unwrap();
        assert_eq!(installs[0]["state"], "away");
        assert_eq!(installs[1]["state"], "online");
    }

    #[test]
    fn an_install_seen_within_a_minute_is_online_and_after_that_away() {
        let pairings = [pairing("a1", "loc:pat", "Pat", Relation::Other, 990)];
        let up = people(&pairings, &facts_of(&[], &[]), &|_| vec![], 1000);
        assert_eq!(up[0]["installs"][0]["state"], "online");
        let gone = people(&pairings, &facts_of(&[], &[]), &|_| vec![], 990 + AWAY_SECS);
        assert_eq!(gone[0]["installs"][0]["state"], "away");
    }

    #[test]
    fn agents_are_listed_once_with_both_directions_and_the_state_of_who_shares_them() {
        let pairings = [pairing("a1", "loc:pat", "Pat", Relation::Other, 0)];
        let out = people(&pairings, &facts_of(&["a1"], &[("a1", &["Scout", "Ink"])]), &|_| vec!["ink".into(), "Mine".into()], 1000);
        let agents = out[0]["agents"].as_array().unwrap();
        let by_id = |id: &str| agents.iter().find(|a| a["id"] == id).unwrap();
        assert_eq!(agents.len(), 3, "Ink is shared both ways and listed once");
        assert_eq!(by_id("scout")["shared_with_me"], true);
        assert_eq!(by_id("scout")["shared_by_me"], false);
        assert_eq!(by_id("scout")["status"], "online");
        assert_eq!(by_id("ink")["shared_with_me"], true);
        assert_eq!(by_id("ink")["shared_by_me"], true);
        assert_eq!(by_id("mine")["shared_with_me"], false);
        assert_eq!(by_id("mine")["shared_by_me"], true);
    }

    #[test]
    fn an_away_person_lists_its_agents_as_away() {
        let pairings = [pairing("a1", "loc:pat", "Pat", Relation::Other, 0)];
        let out = people(&pairings, &facts_of(&[], &[("a1", &["Scout"])]), &|_| vec!["Mine".into()], 1000);
        for a in out[0]["agents"].as_array().unwrap() {
            assert_eq!(a["status"], "away");
        }
    }

    #[test]
    fn one_own_install_makes_the_person_own_and_a_nickname_names_them() {
        let mut second = pairing("a2", "acct:me", "Sam", Relation::Own, 0);
        second.nickname = "Sam's laptop".into();
        let pairings = [pairing("a1", "acct:me", "Sam", Relation::Other, 0), second];
        let out = people(&pairings, &facts_of(&[], &[]), &|_| vec![], 1000);
        assert_eq!(out[0]["relation"], "own");
        assert_eq!(out[0]["name"], "Sam", "the first install names the person unless it has a nickname");
    }

    #[test]
    fn people_keep_the_order_they_were_paired_in() {
        let pairings = [pairing("a1", "loc:zed", "Zed", Relation::Other, 0), pairing("a2", "loc:amy", "Amy", Relation::Other, 0)];
        let out = people(&pairings, &facts_of(&[], &[]), &|_| vec![], 1000);
        assert_eq!(out[0]["person_id"], "loc:zed");
        assert_eq!(out[1]["person_id"], "loc:amy");
    }

    fn peer(install: &str) -> LanInstance {
        serde_json::from_value(json!({
            "instance_id": "i", "hostname": "example-pc", "version": "0.60.65", "channel": "stable", "os": "windows", "address": "192.0.2.9", "port": 1,
            "auth_key": "secret-lan-key", "agents": [], "first_seen": 0, "last_seen": 0, "other_ttl_secs": 4500, "install_id": install
        }))
        .unwrap()
    }

    #[test]
    fn a_host_with_no_install_id_is_old_host_and_never_leaks_a_key() {
        let row = peer_row(&peer(""), None);
        assert_eq!(row["state"], "old-host");
        assert!(row["why"].as_str().unwrap().contains("before install ids"));
        assert!(!row.to_string().contains("secret-lan-key"));
    }

    #[test]
    fn an_unpaired_peer_carries_the_reason_for_the_person() {
        let c = Classified { state: crate::backend::lan::gate::PeerState::Unpaired, why: "not paired with this machine".into(), pairing: None };
        let row = peer_row(&peer("amx-x"), Some(&c));
        assert_eq!(row["state"], "unpaired");
        assert_eq!(row["why"], "not paired with this machine");
        assert!(row["person"].is_null());
    }

    #[test]
    fn a_paired_peer_names_its_person() {
        let c = Classified { state: crate::backend::lan::gate::PeerState::PairedPerson, why: String::new(), pairing: Some(pairing("amx-x", "loc:pat", "Pat", Relation::Other, 0)) };
        let row = peer_row(&peer("amx-x"), Some(&c));
        assert_eq!(row["state"], "paired-person");
        assert_eq!(row["person"]["name"], "Pat");
    }
}

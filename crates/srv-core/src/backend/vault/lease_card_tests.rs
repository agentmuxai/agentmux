// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::vault::leases::{ask, use_one, Use, MASTER_TAG, TIER_LEASED};
use crate::backend::vault::{create, seal, NewEntry, Parts};
use agentmux_common::time::now_ms;

const SITE: &str = "https://bank.example.test";
const WHY: &str = "reading the statement the person asked for";

fn store() -> Store {
    seal::use_test_key();
    let s = Store::open_in_memory().unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    s
}

fn real_login(s: &Store, label: &str) -> String {
    real_login_with(s, label, &[("site", SITE), ("username", "me")])
}

fn real_login_with(s: &Store, label: &str, fields: &[(&str, &str)]) -> String {
    create(
        s,
        NewEntry {
            kind: "login".into(),
            label: label.into(),
            fields: fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            tags: vec![],
            parts: Parts([("password".to_string(), "correct horse battery".to_string())].into()),
        },
    )
    .unwrap()
}

/// The request the agent made, as the pane's card has it.
fn asked(s: &Store, id: &str, agent: &str, uid: &str) -> String {
    match ask(s, id, agent, uid, &[], Some(WHY)) {
        Err(Refusal::Pending(request)) => request,
        other => panic!("a real account waits for the person: {other:?}"),
    }
}

fn actions(s: &Store) -> Vec<(String, String)> {
    s.vault_activity_list(50).unwrap().into_iter().map(|a| (a.actor, a.action)).collect()
}

#[test]
fn a_real_accounts_request_waits_for_the_person_and_asking_again_makes_no_second_card() {
    let s = store();
    let id = real_login(&s, "Bank login");
    let first = asked(&s, &id, "Pulp", "card-u-1");
    let second = asked(&s, &id, "Pulp", "card-u-1");
    assert_ne!(first, second, "the new request replaces the old one");
    let mine: Vec<Asked> = waiting(now_ms()).into_iter().filter(|a| a.uid == "card-u-1").collect();
    assert_eq!(mine.len(), 1);
    let card = &mine[0];
    assert_eq!((card.id.as_str(), card.label.as_str(), card.agent.as_str(), card.reason.as_str()), (second.as_str(), "Bank login", "Pulp", WHY));
    assert_eq!((card.sites.clone(), card.hours, card.cap), (vec![SITE.to_string()], REAL_HOURS, REAL_CAP));
    assert!(s.vault_leases_live(now_ms()).unwrap().is_empty(), "nothing is leased on a request");
    let asks = actions(&s).into_iter().filter(|(_, a)| a == ASKED).count();
    assert_eq!(asks, 1, "the history has the question once");
    let json = serde_json::to_string(card).unwrap();
    assert!(!json.contains("correct horse") && !json.contains("card-u-1"), "no value and no uid in what the pane gets: {json}");
}

#[test]
fn the_persons_yes_makes_a_lease_with_their_limits_and_a_sign_in_goes_ahead_under_it() {
    let s = store();
    let id = real_login(&s, "Bank login");
    let request = asked(&s, &id, "Pulp", "card-u-2");
    let issued = allow(&s, &request, (2, 3), now_ms()).unwrap();
    let lease = issued.lease;
    assert_eq!((lease.tier.as_str(), lease.cap_per_day, lease.agent_uid.as_str()), (TIER_LEASED, 3, "card-u-2"));
    assert_eq!((lease.expires_at - lease.granted_at) / HOUR_MS, 2);
    assert!(matches!(use_one(&s, &id, "card-u-2", SITE, now_ms()), Use::Counted(_)));
    assert_eq!(use_one(&s, &id, "card-u-9", SITE, now_ms()), Use::None, "another agent has none");
    assert!(waiting(now_ms()).iter().all(|a| a.uid != "card-u-2"), "the card is gone");
    assert!(allow(&s, &request, (2, 3), now_ms()).is_err(), "a request is answered once");
    let again = ask(&s, &id, "Pulp", "card-u-2", &[], Some(WHY)).unwrap();
    assert!(again.already && again.lease.id == lease.id, "asking again returns the lease it holds");
    assert!(actions(&s).contains(&(PERSON.to_string(), ALLOWED.to_string())), "the history names the person's yes");
}

#[test]
fn the_persons_limits_are_kept_within_the_longest_and_the_most() {
    let s = store();
    let id = real_login(&s, "Bank login");
    let lease = allow(&s, &asked(&s, &id, "Pulp", "card-u-3"), (24 * 365, 100_000), now_ms()).unwrap().lease;
    assert_eq!(((lease.expires_at - lease.granted_at) / HOUR_MS, lease.cap_per_day), (MAX_DAYS * 24, MAX_CAP));
    let short = allow(&s, &asked(&s, &id, "Clamk", "card-u-4"), (0, 0), now_ms()).unwrap().lease;
    assert_eq!(((short.expires_at - short.granted_at) / HOUR_MS, short.cap_per_day), (1, 1), "never none");
}

#[test]
fn the_persons_no_gives_nothing_and_a_request_that_lapsed_is_gone() {
    let s = store();
    let id = real_login(&s, "Bank login");
    let request = asked(&s, &id, "Pulp", "card-u-5");
    assert_eq!(decline(&s, &request, now_ms()), Ok(true));
    assert_eq!(decline(&s, &request, now_ms()), Ok(false));
    assert!(s.vault_leases_live(now_ms()).unwrap().is_empty());
    assert!(actions(&s).contains(&(PERSON.to_string(), DECLINED.to_string())));
    let late = asked(&s, &id, "Pulp", "card-u-6");
    let lapsed = allow(&s, &late, (8, 10), now_ms() + lease_asks::KEEP_MS + 1);
    assert!(lapsed.unwrap_err().contains("lapsed"));
    assert!(s.vault_leases_live(now_ms()).unwrap().is_empty());
}

#[test]
fn a_login_changed_flagged_master_or_unseen_since_the_ask_is_not_leased_on_the_old_yes() {
    let s = store();
    let id = real_login(&s, "Bank login");
    // The login is edited after the agent asked: the card was about another login.
    let request = asked(&s, &id, "Pulp", "card-u-7");
    s.vault_run_sql_for_tests(&format!("UPDATE db_vault_entries SET updated_at = updated_at + 5 WHERE id = '{id}'"));
    assert!(allow(&s, &request, (8, 10), now_ms()).unwrap_err().contains("changed"));
    // Flagged master after the ask.
    let id2 = real_login(&s, "Other bank login");
    let request = asked(&s, &id2, "Pulp", "card-u-8");
    let tags = serde_json::to_string(&[MASTER_TAG]).unwrap();
    s.vault_run_sql_for_tests(&format!("UPDATE db_vault_entries SET tags = '{tags}' WHERE id = '{id2}'"));
    assert!(allow(&s, &request, (8, 10), now_ms()).unwrap_err().contains("master"));
    // An agent set its site and the person has not seen it.
    let id3 = real_login(&s, "Third bank login");
    let request = asked(&s, &id3, "Pulp", "card-u-9");
    agent_set::mark_site(&s, &id3, "Pulp");
    assert!(allow(&s, &request, (8, 10), now_ms()).unwrap_err().contains("not looked"));
    assert!(s.vault_leases_live(now_ms()).unwrap().is_empty());
}

#[test]
fn a_yes_for_more_sites_keeps_the_limits_the_person_chose_now_and_the_sites_it_had() {
    let s = store();
    let other = "https://other.example.test";
    let id = real_login_with(&s, "Two site login", &[("site", SITE), ("username", "me"), ("also_sites", other)]);
    let first = match ask(&s, &id, "Pulp", "card-u-10", &[SITE.to_string()], Some(WHY)) {
        Err(Refusal::Pending(request)) => request,
        other => panic!("{other:?}"),
    };
    let long = allow(&s, &first, (24 * 7, 200), now_ms()).unwrap().lease;
    assert_eq!(sites_of(&long), vec![SITE.to_string()]);
    let more = match ask(&s, &id, "Pulp", "card-u-10", &[other.to_string()], Some(WHY)) {
        Err(Refusal::Pending(request)) => request,
        other => panic!("a second site waits for the person: {other:?}"),
    };
    let narrow = allow(&s, &more, (1, 1), now_ms()).unwrap().lease;
    assert_ne!(narrow.id, long.id, "the older lease was replaced, not widened");
    assert_eq!(((narrow.expires_at - narrow.granted_at) / HOUR_MS, narrow.cap_per_day), (1, 1));
    let kept = sites_of(&narrow);
    assert!(kept.iter().any(|k| k.contains("bank.example")) && kept.iter().any(|k| k.contains("other.example")), "{kept:?}");
    assert_eq!(s.vault_leases_live(now_ms()).unwrap().len(), 1, "one live lease per agent and login");
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::vault::{create, seal, NewEntry, Parts};

const SITE: &str = "https://login.example.test";
const T0: i64 = 1_800_000_000_000;

fn store() -> Store {
    seal::use_test_key();
    let s = Store::open_in_memory().unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    s
}

fn login(s: &Store, label: &str, tags: &[&str], fields: &[(&str, &str)]) -> String {
    create(
        s,
        NewEntry {
            kind: "login".into(),
            label: label.into(),
            fields: fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            parts: Parts([("password".to_string(), "correct horse battery".to_string())].into()),
        },
    )
    .unwrap()
}

fn test_login(s: &Store) -> String {
    login(s, "Test account", &[TEST_TAG], &[("site", SITE), ("username", "tester")])
}

const WHY: &str = "signing in for a test run";

#[test]
fn a_test_account_gives_its_lease_at_once_with_the_defaults_and_its_own_site() {
    let s = store();
    let id = test_login(&s);
    let issued = ask(&s, &id, "Pulp", "u-1", &[], Some(WHY)).unwrap();
    assert!(!issued.already);
    let l = issued.lease;
    assert_eq!((l.tier.as_str(), l.agent_uid.as_str(), l.cap_per_day), (TIER_TEST, "u-1", TEST_CAP));
    assert_eq!(l.expires_at - l.granted_at, TEST_HOURS * 60 * 60 * 1000);
    assert_eq!(sites_of(&l), vec![SITE.to_string()]);
    let log = s.vault_activity_list(10).unwrap();
    assert!(log.iter().any(|a| a.action == STARTED), "the start is in the history");
}

#[test]
fn asking_again_returns_the_lease_it_holds() {
    let s = store();
    let id = test_login(&s);
    let first = ask(&s, &id, "Pulp", "u-1", &[], Some(WHY)).unwrap();
    let second = ask(&s, &id, "Pulp", "u-1", &[SITE.to_string()], Some(WHY)).unwrap();
    assert!(second.already);
    assert_eq!(second.lease.id, first.lease.id);
    assert_eq!(s.vault_leases_live(now_ms()).unwrap().len(), 1);
    let other = ask(&s, &id, "Clamk", "u-2", &[], Some(WHY)).unwrap();
    assert_ne!(other.lease.id, first.lease.id, "another agent has a lease of its own");
}

#[test]
fn a_real_account_waits_for_the_person_and_a_master_login_never_leases() {
    let s = store();
    let real = login(&s, "Work login", &[], &[("site", SITE), ("username", "me")]);
    assert!(matches!(ask(&s, &real, "Pulp", "u-1", &[], Some(WHY)).unwrap_err(), Refusal::Pending(_)));
    let master = login(&s, "Root login", &[MASTER_TAG, TEST_TAG], &[("site", SITE), ("username", "root")]);
    let refused = ask(&s, &master, "Pulp", "u-1", &[], Some(WHY)).unwrap_err();
    assert!(matches!(&refused, Refusal::No(why) if why.contains("master")), "{refused:?}: master wins over a test tag");
    assert!(s.vault_leases_live(now_ms()).unwrap().is_empty());
    let log = s.vault_activity_list(10).unwrap();
    assert_eq!(log.iter().filter(|a| a.action == REFUSED).count(), 1, "a refusal is a history line");
    assert_eq!(log.iter().filter(|a| a.action == ASKED).count(), 1, "and so is the question to the person");
}

#[test]
fn a_lease_covers_the_logins_own_sites_only_and_needs_a_site_a_reason_and_a_login() {
    let s = store();
    let id = login(&s, "Two sites", &[TEST_TAG], &[("site", SITE), ("username", "t"), ("also_sites", "https://other.example.test")]);
    let both = ask(&s, &id, "Pulp", "u-1", &[], Some(WHY)).unwrap().lease;
    assert_eq!(sites_of(&both), vec![SITE.to_string(), "https://other.example.test".to_string()]);
    let one = ask(&s, &id, "Clamk", "u-2", &["https://other.example.test/path".to_string()], Some(WHY)).unwrap().lease;
    assert_eq!(sites_of(&one), vec!["https://other.example.test".to_string()], "a path is cut to its origin");
    let off = ask(&s, &id, "Pulp", "u-3", &["https://evil.example.test".to_string()], Some(WHY)).unwrap_err();
    assert!(matches!(off, Refusal::No(_)));
    let nosite = login(&s, "No site", &[TEST_TAG], &[("username", "t")]);
    assert!(matches!(ask(&s, &nosite, "Pulp", "u-1", &[], Some(WHY)), Err(Refusal::No(_))));
    assert!(matches!(ask(&s, &id, "Pulp", "u-4", &[], None), Err(Refusal::No(_))), "a reason is required");
    assert!(matches!(ask(&s, &id, "Pulp", "", &[], Some(WHY)), Err(Refusal::No(_))), "an agent with no uid has none");
    let key = create(&s, NewEntry { kind: "api-key".into(), label: "A key".into(), fields: Default::default(), tags: vec![TEST_TAG.into()], parts: Parts([("value".to_string(), "sk-1234567890".to_string())].into()) }).unwrap();
    assert!(matches!(ask(&s, &key, "Pulp", "u-1", &[], Some(WHY)), Err(Refusal::No(_))), "only a login");
}

#[test]
fn a_sign_in_is_counted_against_the_lease_up_to_its_cap_and_the_count_starts_over_each_day() {
    let s = store();
    let id = test_login(&s);
    let row = s.vault_get(&id).unwrap().unwrap();
    let lease = issue(&s, &row, TIER_TEST, ("u-1", "Pulp"), vec![SITE.to_string()], WHY, (48, 2), T0).unwrap().lease;
    assert_eq!(use_one(&s, &id, "u-1", SITE, T0 + 1), Use::Counted(lease.id.clone()));
    assert_eq!(use_one(&s, &id, "u-1", "https://login.example.test/", T0 + 2), Use::Counted(lease.id.clone()), "the same origin, however it is written");
    assert_eq!(use_one(&s, &id, "u-1", SITE, T0 + 3), Use::Capped(lease.id.clone()), "the third is over the cap of two");
    assert_eq!(use_one(&s, &id, "u-1", SITE, T0 + DAY_MS), Use::Counted(lease.id.clone()), "the next day counts again");
}

#[test]
fn the_list_shows_who_may_sign_in_with_what_and_how_much_of_today_is_used_and_never_a_value() {
    let s = store();
    let id = test_login(&s);
    let row = s.vault_get(&id).unwrap().unwrap();
    let lease = issue(&s, &row, TIER_TEST, ("u-1", "Pulp"), vec![SITE.to_string()], WHY, (72, 5), T0).unwrap().lease;
    assert_eq!(use_one(&s, &id, "u-1", SITE, T0 + 1), Use::Counted(lease.id.clone()));
    let listed = listed(&s, T0 + 2);
    assert_eq!(listed.len(), 1);
    let l = &listed[0];
    assert_eq!((l.label.as_str(), l.agent.as_str(), l.used_today, l.cap_per_day, l.test), ("Test account", "Pulp", 1, 5, true));
    assert_eq!(l.sites, vec![SITE.to_string()]);
    let shown = serde_json::to_string(&listed).unwrap();
    assert!(!shown.contains("tester") && !shown.contains("correct horse"), "{shown}");
    assert_eq!(super::listed(&s, T0 + DAY_MS)[0].used_today, 0, "the next day starts at none");
    assert_eq!(l.used_until, (T0 / DAY_MS + 1) * DAY_MS, "and the pane knows when the count stops");
    s.vault_run_sql_for_tests(&format!("UPDATE db_vault_entries SET tags = '[]' WHERE id = '{id}'"));
    assert!(super::listed(&s, T0 + 2).is_empty(), "a test account's lease is not listed once the person takes the tag off");
    s.vault_run_sql_for_tests(&format!("UPDATE db_vault_entries SET tags = '[\"{TEST_TAG}\"]' WHERE id = '{id}'"));
    assert_eq!(super::listed(&s, T0 + 2).len(), 1);
    end(&s, &lease.id, "person").unwrap();
    assert!(super::listed(&s, T0 + 3).is_empty(), "a lease turned off is not listed");
}

#[test]
fn two_widenings_that_read_the_same_sites_both_keep_their_site() {
    let s = store();
    let id = login(&s, "Two sites", &[TEST_TAG], &[("site", SITE), ("username", "t")]);
    let row = s.vault_get(&id).unwrap().unwrap();
    let lease = issue(&s, &row, TIER_TEST, ("u-1", "Pulp"), vec![SITE.to_string()], WHY, (24, 5), T0).unwrap().lease;
    // Two asks read the lease as it is now; the first adds A, then the second, still holding the old read, adds B.
    let stale = lease.clone();
    widen(&s, &row, "Pulp", lease, &["https://a.example.test".to_string()], WHY).unwrap();
    let second = widen(&s, &row, "Pulp", stale, &["https://b.example.test".to_string()], WHY).unwrap();
    let kept = sites_of(&second.lease);
    assert!(kept.iter().any(|k| k.contains("a.example")) && kept.iter().any(|k| k.contains("b.example")), "{kept:?}");
    assert_eq!(sites_of(&s.vault_lease_get(&second.lease.id).unwrap().unwrap()), kept, "and so is the stored lease");
}

#[test]
fn giving_a_count_back_touches_only_the_day_it_was_counted_on() {
    let s = store();
    let id = test_login(&s);
    let row = s.vault_get(&id).unwrap().unwrap();
    let lease = issue(&s, &row, TIER_TEST, ("u-1", "Pulp"), vec![SITE.to_string()], WHY, (72, 2), T0).unwrap().lease;
    assert_eq!(use_one(&s, &id, "u-1", SITE, T0 + 1), Use::Counted(lease.id.clone()));
    assert_eq!(use_one(&s, &id, "u-1", SITE, T0 + DAY_MS), Use::Counted(lease.id.clone()));
    assert!(!s.vault_lease_release_use(&lease.id, T0 / DAY_MS).unwrap(), "yesterday's count is gone with yesterday");
    assert_eq!(use_one(&s, &id, "u-1", SITE, T0 + DAY_MS + 1), Use::Counted(lease.id.clone()));
    assert_eq!(use_one(&s, &id, "u-1", SITE, T0 + DAY_MS + 2), Use::Capped(lease.id.clone()), "today still holds both of its sign-ins");
    assert!(s.vault_lease_release_use(&lease.id, (T0 + DAY_MS) / DAY_MS).unwrap());
}

#[test]
fn only_the_agent_the_site_and_the_time_of_a_lease_use_it() {
    let s = store();
    let id = test_login(&s);
    let row = s.vault_get(&id).unwrap().unwrap();
    let lease = issue(&s, &row, TIER_TEST, ("u-1", "Pulp"), vec![SITE.to_string()], WHY, (1, 5), T0).unwrap().lease;
    assert_eq!(use_one(&s, &id, "u-2", SITE, T0 + 1), Use::None, "another agent");
    assert_eq!(use_one(&s, &id, "u-1", "https://evil.example.test", T0 + 1), Use::None, "another site");
    assert_eq!(use_one(&s, &id, "u-1", "http://login.example.test", T0 + 1), Use::None, "another scheme");
    assert_eq!(use_one(&s, "other-entry", "u-1", SITE, T0 + 1), Use::None, "another entry");
    assert_eq!(use_one(&s, &id, "", SITE, T0 + 1), Use::None, "no uid");
    assert_eq!(use_one(&s, &id, "u-1", SITE, T0 + 60 * 60 * 1000 + 1), Use::None, "after its hour");
    assert_eq!(use_one(&s, &id, "u-1", SITE, T0 + 1), Use::Counted(lease.id), "inside it, it holds");
}

#[test]
fn an_ended_lease_and_a_deleted_or_remade_login_hold_nothing() {
    let s = store();
    let id = test_login(&s);
    let lease = ask(&s, &id, "Pulp", "u-1", &[], Some(WHY)).unwrap().lease;
    assert!(matches!(use_one(&s, &id, "u-1", SITE, now_ms()), Use::Counted(_)));
    assert_eq!(end(&s, &lease.id, "you").unwrap().map(|l| l.id), Some(lease.id.clone()));
    assert_eq!(use_one(&s, &id, "u-1", SITE, now_ms()), Use::None, "turned off");
    assert_eq!(end(&s, &lease.id, "you").unwrap(), None, "ending it twice changes nothing");
    assert!(s.vault_leases_live(now_ms()).unwrap().is_empty());
    let again = ask(&s, &id, "Pulp", "u-1", &[], Some(WHY)).unwrap().lease;
    crate::backend::vault::delete(&s, &id).unwrap();
    assert_eq!(use_one(&s, &id, "u-1", SITE, now_ms()), Use::None, "the login is gone");
    assert!(s.vault_lease_get(&again.id).unwrap().is_none(), "and its leases with it");
}

#[test]
fn an_agent_that_is_gone_takes_its_leases() {
    let s = store();
    let id = test_login(&s);
    ask(&s, &id, "Pulp", "u-1", &[], Some(WHY)).unwrap();
    ask(&s, &id, "Clamk", "u-2", &[], Some(WHY)).unwrap();
    assert_eq!(s.vault_leases_end_agent("u-1", now_ms()).unwrap(), 1);
    assert_eq!(use_one(&s, &id, "u-1", SITE, now_ms()), Use::None);
    assert!(matches!(use_one(&s, &id, "u-2", SITE, now_ms()), Use::Counted(_)));
}

#[test]
fn a_lease_stops_when_the_person_takes_the_test_tag_off_or_flags_the_login_master() {
    let s = store();
    let id = test_login(&s);
    ask(&s, &id, "Pulp", "u-1", &[], Some(WHY)).unwrap();
    assert!(matches!(use_one(&s, &id, "u-1", SITE, now_ms()), Use::Counted(_)));
    // The person's edit of the tags, as the pane makes it.
    let set_tags = |tags: &[&str]| {
        let json = serde_json::to_string(tags).unwrap();
        s.vault_run_sql_for_tests(&format!("UPDATE db_vault_entries SET tags = '{json}' WHERE id = '{id}'"));
    };
    set_tags(&[]);
    assert_eq!(use_one(&s, &id, "u-1", SITE, now_ms()), Use::None, "the tag is gone");
    set_tags(&[TEST_TAG]);
    assert!(matches!(use_one(&s, &id, "u-1", SITE, now_ms()), Use::Counted(_)), "and back");
    set_tags(&[TEST_TAG, MASTER_TAG]);
    assert_eq!(use_one(&s, &id, "u-1", SITE, now_ms()), Use::None, "master wins");
}

#[test]
fn a_login_an_agent_set_and_the_person_has_not_seen_is_not_leased_and_stops_a_lease_it_has() {
    let s = store();
    let id = test_login(&s);
    ask(&s, &id, "Pulp", "u-1", &[], Some(WHY)).unwrap();
    assert!(matches!(use_one(&s, &id, "u-1", SITE, now_ms()), Use::Counted(_)));
    // An agent changes the login's site: the person has not seen that.
    agent_set::mark_site(&s, &id, "Pulp");
    assert_eq!(use_one(&s, &id, "u-1", SITE, now_ms()), Use::None, "no sign-in goes ahead on silence");
    let refused = ask(&s, &id, "Clamk", "u-2", &[], Some(WHY)).unwrap_err();
    assert!(matches!(&refused, Refusal::No(why) if why.contains("not looked at it")), "{refused:?}");
    assert!(agent_set::clear(&s, &id), "the person has now seen it");
    assert!(matches!(use_one(&s, &id, "u-1", SITE, now_ms()), Use::Counted(_)), "and the lease holds again");
}

#[test]
fn asking_for_more_sites_widens_the_one_lease_and_keeps_its_count_so_the_cap_cannot_be_started_over() {
    let s = store();
    let other = "https://other.example.test";
    let id = login(&s, "Two sites", &[TEST_TAG], &[("site", SITE), ("username", "t"), ("also_sites", other)]);
    let row = s.vault_get(&id).unwrap().unwrap();
    let first = issue(&s, &row, TIER_TEST, ("u-1", "Pulp"), vec![SITE.to_string()], WHY, (48, 2), T0).unwrap().lease;
    assert!(matches!(use_one(&s, &id, "u-1", SITE, T0 + 1), Use::Counted(_)));
    assert!(matches!(use_one(&s, &id, "u-1", SITE, T0 + 2), Use::Counted(_)));
    assert!(matches!(use_one(&s, &id, "u-1", SITE, T0 + 3), Use::Capped(_)), "the day's two are used");
    let wider = issue(&s, &row, TIER_TEST, ("u-1", "Pulp"), vec![SITE.to_string(), other.to_string()], WHY, (48, 2), T0 + 4).unwrap();
    assert!(!wider.already);
    assert_eq!(wider.lease.id, first.id, "the same lease, widened");
    assert_eq!(sites_of(&wider.lease), vec![SITE.to_string(), other.to_string()]);
    assert!(matches!(use_one(&s, &id, "u-1", SITE, T0 + 5), Use::Capped(_)), "no fresh count for the old site");
    assert!(matches!(use_one(&s, &id, "u-1", other, T0 + 6), Use::Capped(_)), "nor for the new one: the lease has one allowance");
    assert_eq!(s.vault_leases_live(T0 + 7).unwrap().len(), 1);
    let again = issue(&s, &row, TIER_TEST, ("u-1", "Pulp"), vec![other.to_string()], WHY, (48, 2), T0 + 8).unwrap();
    assert!(again.already, "a site it already covers changes nothing");
}

#[test]
fn an_agent_holds_one_live_lease_per_login_and_one_that_ran_out_is_replaced() {
    let s = store();
    let id = test_login(&s);
    let row = s.vault_get(&id).unwrap().unwrap();
    let old = issue(&s, &row, TIER_TEST, ("u-1", "Pulp"), vec![SITE.to_string()], WHY, (1, 5), T0).unwrap().lease;
    // The unique index refuses a second live lease made behind issue()'s back.
    let twin = LeaseRow { id: "lease-twin".into(), ..old.clone() };
    assert!(s.vault_lease_add(&twin).is_err(), "no second live lease for the agent and login");
    // An hour later the first has run out: a new lease takes its place.
    let new = issue(&s, &row, TIER_TEST, ("u-1", "Pulp"), vec![SITE.to_string()], WHY, (1, 5), T0 + 2 * 60 * 60 * 1000).unwrap();
    assert!(!new.already);
    assert_ne!(new.lease.id, old.id);
    assert_eq!(s.vault_lease_get(&old.id).unwrap().unwrap().ended_by, "expired");
}

#[test]
fn a_login_saved_as_its_login_page_is_leased_for_its_origin() {
    let s = store();
    let id = login(&s, "Login page", &[TEST_TAG], &[("site", "https://login.example.test/signin?next=/home"), ("username", "t")]);
    let lease = ask(&s, &id, "Pulp", "u-1", &[], Some(WHY)).unwrap().lease;
    assert_eq!(sites_of(&lease), vec![SITE.to_string()]);
    assert!(matches!(use_one(&s, &id, "u-1", SITE, now_ms()), Use::Counted(_)));
}

#[test]
fn holds_says_whether_a_lease_covers_the_login_on_the_site_and_counts_nothing() {
    let s = store();
    let id = test_login(&s);
    let row = s.vault_get(&id).unwrap().unwrap();
    let lease = issue(&s, &row, TIER_TEST, ("u-1", "Pulp"), vec![SITE.to_string()], WHY, (24, 1), T0).unwrap().lease;
    for _ in 0..3 {
        assert_eq!(holds(&s, &id, "u-1", SITE, T0 + 1), Some(lease.id.clone()), "a code is part of a sign-in already counted");
    }
    assert_eq!(use_one(&s, &id, "u-1", SITE, T0 + 2), Use::Counted(lease.id.clone()), "the one sign-in the cap allows is still there");
    assert_eq!(holds(&s, &id, "u-1", SITE, T0 + 3), Some(lease.id), "a day's cap used up does not end the lease");
    assert_eq!(holds(&s, &id, "u-2", SITE, T0 + 1), None, "another agent");
    assert_eq!(holds(&s, &id, "u-1", "https://evil.example.test", T0 + 1), None, "another site");
    assert_eq!(holds(&s, &id, "u-1", SITE, T0 + 25 * 60 * 60 * 1000), None, "after its time");
}

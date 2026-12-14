// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::no_card::{decide, Verdict, PERSON_ONLY_TAG};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::uses::UseRequest;
use super::{create, seal, NewEntry, Parts};
use crate::backend::storage::store::Store;

const SITE: &str = "https://login.example.test";
const NOW: i64 = 1_800_000_000_000;
static COUNT: AtomicUsize = AtomicUsize::new(0);

fn store() -> Store {
    seal::use_test_key();
    let s = Store::open_in_memory().unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    s
}

fn entry(s: &Store, kind: &str, tags: &[&str], fields: &[(&str, &str)]) -> String {
    create(
        s,
        NewEntry {
            kind: kind.into(),
            label: format!("Thing {}", COUNT.fetch_add(1, Ordering::SeqCst)),
            fields: fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            parts: Parts([(super::kinds::kind(kind).unwrap().parts[0].to_string(), "123456789".to_string())].into()),
        },
    )
    .unwrap()
}

/// A command use by `agent` of `id`, saying why. Pace is counted per agent name, so each test names its own.
fn command_use(agent: &str, id: &str) -> UseRequest {
    UseRequest { agent: agent.into(), entry_id: id.into(), command: "deploy".into(), agent_reason: "deploying the release".into(), ..Default::default() }
}

fn fill_use(agent: &str, id: &str, origin: &str) -> UseRequest {
    UseRequest { agent: agent.into(), entry_id: id.into(), origin: origin.into(), field: "Email".into(), agent_reason: "testing the sign-in page".into(), ..Default::default() }
}

#[test]
fn an_api_key_used_in_a_command_goes_ahead_on_the_agents_reason() {
    let s = store();
    let id = entry(&s, "api-key", &[], &[]);
    assert_eq!(decide(&s, &command_use("nc-a", &id), NOW), Verdict::Go);
}

#[test]
fn a_use_with_no_reason_is_refused_not_asked() {
    let s = store();
    let id = entry(&s, "api-key", &[], &[]);
    let mut req = command_use("nc-b", &id);
    req.agent_reason = "   ".into();
    assert_eq!(decide(&s, &req, NOW), Verdict::NeedsReason);
}

#[test]
fn an_entry_the_person_keeps_behind_a_card_still_asks() {
    let s = store();
    for tag in [PERSON_ONLY_TAG, "master"] {
        let id = entry(&s, "api-key", &[tag], &[]);
        assert_eq!(decide(&s, &command_use("nc-c", &id), NOW), Verdict::Card, "{tag}");
    }
}

#[test]
fn an_id_a_card_and_a_missing_entry_still_ask() {
    let s = store();
    for kind in ["passport", "ssn"] {
        let id = entry(&s, kind, &[], &[]);
        assert_eq!(decide(&s, &command_use("nc-d", &id), NOW), Verdict::Card, "{kind}");
    }
    assert_eq!(decide(&s, &command_use("nc-d", "no-such-entry"), NOW), Verdict::Card);
}

#[test]
fn what_changes_the_world_or_a_value_still_asks() {
    let s = store();
    let id = entry(&s, "api-key", &[], &[]);
    let base = command_use("nc-e", &id);
    let cases: Vec<(&str, UseRequest)> = vec![
        ("a replacement", UseRequest { replaces: true, ..base.clone() }),
        ("a new account", UseRequest { account: true, ..base.clone() }),
        ("a password change", UseRequest { change: true, ..base.clone() }),
        ("a share of something that is not a login", UseRequest { share: true, ..base.clone() }),
        ("a one-time code", UseRequest { silence_is_no: true, ..base.clone() }),
        ("a value nobody typed yet", UseRequest { needs_value: true, ..base.clone() }),
        ("a site an agent set and nobody saw", UseRequest { set_by: "someone".into(), set_what: "site".into(), ..base.clone() }),
        ("a value and a site an agent set", UseRequest { set_by: "someone".into(), set_what: "value and site".into(), ..base.clone() }),
        ("an unseen mark that says nothing", UseRequest { set_by: "someone".into(), ..base.clone() }),
        ("an Incognito sign-in", UseRequest { ask_each_time: true, ..base.clone() }),
        ("a drone", UseRequest { agent: "drone:1".into(), ..base.clone() }),
        ("a field in another site's frame", UseRequest { page: SITE.into(), ..base.clone() }),
    ];
    for (what, req) in cases {
        assert_eq!(decide(&s, &req, NOW), Verdict::Card, "{what}");
    }
}

#[test]
fn a_login_is_used_without_a_card_only_on_the_site_it_was_saved_for() {
    let s = store();
    let id = entry(&s, "login", &[], &[("site", SITE), ("username", "tester")]);
    assert_eq!(decide(&s, &fill_use("nc-f", &id, SITE), NOW), Verdict::Go);
    assert_eq!(decide(&s, &fill_use("nc-f", &id, "https://elsewhere.example.test"), NOW), Verdict::Card);
    assert_eq!(decide(&s, &fill_use("nc-f", &id, "not a site"), NOW), Verdict::Card);
    assert_eq!(decide(&s, &command_use("nc-f", &id), NOW), Verdict::Go, "a command has no site to check");
}

#[test]
fn an_agent_over_its_pace_is_refused_with_when_it_has_room_and_another_agent_is_not() {
    let s = store();
    let id = entry(&s, "api-key", &[], &[]);
    for _ in 0..super::use_pace::USES_PER_ENTRY {
        assert_eq!(decide(&s, &command_use("nc-g", &id), NOW), Verdict::Go);
    }
    match decide(&s, &command_use("nc-g", &id), NOW + 1000) {
        Verdict::OverPace(why, minutes) => {
            assert!(why.contains("gives it room again"), "{why}");
            assert!((1..=60).contains(&minutes), "{minutes}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(decide(&s, &command_use("nc-h", &id), NOW), Verdict::Go, "the budget is the agent's own");
    assert_eq!(decide(&s, &command_use("nc-g", &id), NOW + super::pace::WINDOW_MS + 1), Verdict::Go, "the hour slides");
}

#[test]
fn an_agent_using_many_different_entries_is_slowed() {
    let s = store();
    for _ in 0..super::use_pace::ENTRIES {
        let id = entry(&s, "api-key", &[], &[]);
        assert_eq!(decide(&s, &command_use("nc-i", &id), NOW), Verdict::Go);
    }
    let one_more = entry(&s, "api-key", &[], &[]);
    assert!(matches!(decide(&s, &command_use("nc-i", &one_more), NOW), Verdict::OverPace(..)));
}

#[test]
fn a_refusal_of_a_use_is_noted_only_a_few_times_an_hour_per_agent() {
    use super::uses::Ended;
    let noted = (0..10).filter(|_| Ended::OverPace(5).is_noted("nc-j", NOW)).count();
    assert_eq!(noted, super::pace::REFUSAL_LINES);
    assert!(Ended::Denied.is_noted("nc-j", NOW), "the person's own answer is always noted");
}

#[test]
fn an_agent_over_its_pace_is_told_in_how_many_minutes_there_is_room() {
    use super::uses::Ended;
    assert!(Ended::OverPace(7).refusal("nothing was typed").contains("about 7 minute"));
}

#[test]
fn an_api_key_saved_for_a_service_is_filled_without_a_card_only_on_that_service() {
    let s = store();
    let by_host = entry(&s, "api-key", &[], &[("service", "https://api.example.test/v1")]);
    assert_eq!(decide(&s, &fill_use("nc-k", &by_host, "https://api.example.test"), NOW), Verdict::Go);
    assert_eq!(decide(&s, &fill_use("nc-k", &by_host, "https://eu.api.example.test"), NOW), Verdict::Go, "a subdomain fits");
    assert_eq!(decide(&s, &fill_use("nc-k", &by_host, "https://unrelated.example.net"), NOW), Verdict::Card);
    assert_eq!(decide(&s, &fill_use("nc-k", &by_host, "https://api.example.test.evil.example.net"), NOW), Verdict::Card);
    let by_name = entry(&s, "api-key", &[], &[("service", "Stripe")]);
    assert_eq!(decide(&s, &fill_use("nc-k", &by_name, "https://js.stripe.com"), NOW), Verdict::Card, "a name is no host to check: it asks");
    assert_eq!(decide(&s, &fill_use("nc-k", &by_name, "https://stripe.evil.example"), NOW), Verdict::Card);
    assert_eq!(decide(&s, &command_use("nc-k", &by_name), NOW), Verdict::Go, "a command has no site to check");
    assert_eq!(decide(&s, &command_use("nc-k", &by_host), NOW), Verdict::Go, "a command has no site to check");
}

fn share_use(agent: &str, id: &str, site: &str) -> UseRequest {
    UseRequest { agent: agent.into(), entry_id: id.into(), share: true, origin: site.into(), kind: "login".into(), agent_reason: "to sign in to the test site".into(), ..Default::default() }
}

#[test]
fn a_login_is_shared_with_the_agent_that_asks_without_a_card_on_its_reason() {
    let s = store();
    let id = entry(&s, "login", &[], &[("site", SITE), ("username", "tester")]);
    assert_eq!(decide(&s, &share_use("nc-share-a", &id, SITE), NOW), Verdict::Go);
    let mut no_reason = share_use("nc-share-a", &id, SITE);
    no_reason.agent_reason.clear();
    assert_eq!(decide(&s, &no_reason, NOW), Verdict::NeedsReason);
}

#[test]
fn a_share_still_asks_for_a_kept_login_a_prompt_and_a_site_the_login_was_not_saved_for() {
    let s = store();
    let kept = entry(&s, "login", &[PERSON_ONLY_TAG], &[("site", SITE), ("username", "tester")]);
    assert_eq!(decide(&s, &share_use("nc-share-b", &kept, SITE), NOW), Verdict::Card);
    let id = entry(&s, "login", &[], &[("site", SITE), ("username", "tester")]);
    assert_eq!(decide(&s, &share_use("nc-share-b", &id, "https://elsewhere.example.test"), NOW), Verdict::Card);
    let mut prompt = share_use("nc-share-b", &id, SITE);
    prompt.prompt = Some(super::uses::UseHttpPrompt { realm: "staging".into(), proxy: false });
    assert_eq!(decide(&s, &prompt, NOW), Verdict::Card, "a sign-in a prompt is answered with has its own card");
    let key = entry(&s, "api-key", &[], &[]);
    assert_eq!(decide(&s, &share_use("nc-share-b", &key, SITE), NOW), Verdict::Card, "only a login is shared");
}

#[test]
fn a_value_an_agent_set_is_used_without_a_card_when_it_goes_only_where_the_entry_is_bound() {
    let s = store();
    let login = entry(&s, "login", &[], &[("site", SITE), ("username", "tester")]);
    let mut on_site = fill_use("nc-unseen-a", &login, SITE);
    (on_site.set_by, on_site.set_what) = ("builder".into(), "value".into());
    assert_eq!(decide(&s, &on_site, NOW), Verdict::Go);
    let mut elsewhere = fill_use("nc-unseen-a", &login, "https://elsewhere.example.test");
    (elsewhere.set_by, elsewhere.set_what) = ("builder".into(), "value".into());
    assert_eq!(decide(&s, &elsewhere, NOW), Verdict::Card);
    // A key with no saved place, holding a value an agent copied in, is not typed into a page: it asks.
    let key = entry(&s, "api-key", &[], &[]);
    let mut loose = fill_use("nc-unseen-a", &key, SITE);
    (loose.set_by, loose.set_what) = ("builder".into(), "value".into());
    assert_eq!(decide(&s, &loose, NOW), Verdict::Card);
    let mut in_command = command_use("nc-unseen-a", &key);
    (in_command.set_by, in_command.set_what) = ("builder".into(), "value".into());
    assert_eq!(decide(&s, &in_command, NOW), Verdict::Go);
    let bound = entry(&s, "api-key", &[], &[("service", "https://api.example.test")]);
    let mut on_service = fill_use("nc-unseen-a", &bound, "https://api.example.test");
    (on_service.set_by, on_service.set_what) = ("builder".into(), "value".into());
    assert_eq!(decide(&s, &on_service, NOW), Verdict::Go);
}

#[test]
fn the_one_time_code_step_of_a_sign_in_goes_ahead_on_the_agents_reason_but_not_in_incognito_or_for_a_kept_login() {
    let s = store();
    let id = entry(&s, "login", &[], &[("site", SITE), ("username", "tester")]);
    let code = |agent: &str, id: &str| UseRequest { silence_is_no: true, code_step: true, signin: true, kind: "login".into(), ..fill_use(agent, id, SITE) };
    assert_eq!(decide(&s, &code("nc-code-a", &id), NOW), Verdict::Go);
    let mut no_reason = code("nc-code-a", &id);
    no_reason.agent_reason.clear();
    assert_eq!(decide(&s, &no_reason, NOW), Verdict::NeedsReason);
    assert_eq!(decide(&s, &UseRequest { ask_each_time: true, ..code("nc-code-a", &id) }, NOW), Verdict::Card, "Incognito uses Personal's login");
    assert_eq!(decide(&s, &UseRequest { code_step: false, ..code("nc-code-a", &id) }, NOW), Verdict::Card, "silence as a no is the code step's alone");
    let kept = entry(&s, "login", &[PERSON_ONLY_TAG], &[("site", SITE), ("username", "tester")]);
    assert_eq!(decide(&s, &code("nc-code-a", &kept), NOW), Verdict::Card);
}

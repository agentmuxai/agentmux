// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The first-use fallback for an HTTP sign-in prompt: when it answers, when it never does (every refusal), what it
//! records and what it tells.

use std::collections::BTreeMap;

use super::*;
use crate::backend::browser_profiles_store::agent_profile_id;
use crate::backend::vault::vaults::VaultAgents;
use crate::backend::vault::{create_in, seal, NewEntry, Parts};

const SITE: &str = "https://staging.example.com";
const REALM: &str = "Staging realm";
const PULP: &str = "uid-pulp-0001";
const WORK: &str = "profile:p-0123456789ab";

fn store() -> Store {
    seal::use_test_key();
    let s = Store::open_in_memory().unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    s
}

fn login_at(s: &Store, vault: &str, site: &str, user: &str, extra: &[(&str, &str)]) -> String {
    let mut fields: BTreeMap<String, String> = [("username", user), ("site", site)].map(|(k, v)| (k.to_string(), v.to_string())).into();
    fields.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    let entry = NewEntry { kind: "login".into(), label: format!("{user} at {site}"), fields, tags: vec![], parts: Parts([("password".to_string(), "pw-secret-value".to_string())].into()) };
    create_in(s, entry, vault).unwrap()
}

/// A login for the site that names no realm, in Personal, as the person saved it.
fn bare(s: &Store) -> String {
    login_at(s, "personal", SITE, "alex", &[])
}

fn space(profile: &str, origin: &str, realm: &str) -> Space {
    Space { profile: profile.to_string(), origin: origin.to_string(), realm: realm.to_string(), proxy: false }
}

fn here(realm: &str) -> Space {
    space(signins::PERSONAL, SITE, realm)
}

fn own(uid: &str) -> String {
    format!("profile:{}", agent_profile_id(uid))
}

fn pulp() -> ProfileOwner {
    ProfileOwner { names: vec!["pulp".to_string(), PULP.to_string()], uid: PULP.to_string() }
}

fn answer(s: &Store, sp: &Space, owner: Option<&ProfileOwner>) -> Result<Match, Why> {
    resolve(s, sp, owner).unwrap()
}

fn why(s: &Store, sp: &Space, owner: Option<&ProfileOwner>) -> Why {
    answer(s, sp, owner).expect_err("nothing answers")
}

fn set_field(s: &Store, id: &str, key: &str, value: &str) {
    let row = s.vault_get(id).unwrap().unwrap();
    let mut f = signins::fields_of(&row);
    f.insert(key.to_string(), value.to_string());
    let changed = VaultRow { fields: serde_json::to_string(&f).unwrap(), ..row.clone() };
    assert!(s.vault_update_kept(&changed, &row.sealed, &row.fields, None).unwrap());
}

fn tag(s: &Store, id: &str, tag: &str) {
    let row = s.vault_get(id).unwrap().unwrap();
    let changed = VaultRow { tags: serde_json::to_string(&[tag]).unwrap(), ..row.clone() };
    assert!(s.vault_update_kept(&changed, &row.sealed, &row.fields, None).unwrap());
}

fn lines(s: &Store, id: &str) -> Vec<(String, String, String)> {
    let mut all = s.vault_activity_for_entry(id, &[SIGNED_IN_AT_PROMPT, REALM_RECORDED, "signed in"], 0, 100).unwrap();
    all.reverse();
    all.into_iter().map(|r| (r.action, r.actor, r.target)).collect()
}

// ── 1: the realm is captured on the login that answers ──────────────────────────────────────────────────────────

#[test]
fn a_login_for_the_origin_with_no_realm_answers_the_first_prompt_and_says_it_is_the_first_use() {
    let s = store();
    let id = bare(&s);
    let m = answer(&s, &here(REALM), None).unwrap();
    assert_eq!((m.row.id.as_str(), m.username.as_str(), m.shared, m.first), (id.as_str(), "alex", false, true));
}

#[test]
fn the_realm_is_written_onto_the_login_with_who_and_when_and_it_answers_by_realm_from_then_on() {
    let s = store();
    let id = bare(&s);
    assert!(record_realm(&s, &here(REALM), None, &id, "you").unwrap());
    let f = signins::fields_of(&s.vault_get(&id).unwrap().unwrap());
    assert_eq!(f.get("realm").map(String::as_str), Some(REALM));
    assert_eq!(f.get("site").map(String::as_str), Some(SITE), "nothing else changed");
    let line = s.vault_activity_for_entry(&id, &[REALM_RECORDED], 0, 10).unwrap().pop().expect("the history says so");
    assert_eq!((line.actor.as_str(), line.target.as_str(), line.outcome.as_str()), ("you", "https://staging.example.com (realm Staging realm)", "done"));
    assert!(line.at > 0);
    // From then on the login answers by its realm like any other, and the fallback is over.
    let again = answer(&s, &here(REALM), None).unwrap();
    assert_eq!((again.row.id.as_str(), again.first), (id.as_str(), false));
    assert_eq!(why(&s, &here("Another"), None), Why::RealmMismatch(vec![REALM.to_string()]), "never to another realm");
    assert!(!record_realm(&s, &here(REALM), None, &id, "you").unwrap(), "recording twice writes nothing more");
}

#[test]
fn a_realm_is_written_only_when_the_login_is_still_the_one_that_was_used() {
    let s = store();
    let id = bare(&s);
    // A second login for the site was saved while the site was answering: now it is a choice, not a first use.
    let other = login_at(&s, "personal", SITE, "sam", &[]);
    assert!(!record_realm(&s, &here(REALM), None, &id, "you").unwrap());
    assert!(!signins::fields_of(&s.vault_get(&id).unwrap().unwrap()).contains_key("realm"));
    assert!(!signins::fields_of(&s.vault_get(&other).unwrap().unwrap()).contains_key("realm"));
    // Another id than the one resolved is never written either.
    s.vault_delete(&other).unwrap();
    assert!(!record_realm(&s, &here(REALM), None, "login-not-this-one", "you").unwrap());
    // Nor a realm that is not a plain label.
    assert!(!record_realm(&s, &here("two\nlines"), None, &id, "you").unwrap());
    assert!(!record_realm(&s, &here(&"r".repeat(MAX_REALM + 1)), None, &id, "you").unwrap());
    // Format characters (direction overrides, zero-width, separators) are not a plain label either.
    for hostile in ["Admin\u{202E}gnp", "zero\u{200B}width", "iso\u{2066}late", "bom\u{FEFF}", "soft\u{00AD}hyphen", "line\u{2028}sep", "tag\u{E0041}"] {
        assert!(!record_realm(&s, &here(hostile), None, &id, "you").unwrap(), "{hostile:?}");
    }
    assert!(!record_realm(&s, &here(""), None, &id, "you").unwrap());
    assert!(!signins::fields_of(&s.vault_get(&id).unwrap().unwrap()).contains_key("realm"));
}

// ── 2: the fallback, and every refusal ─────────────────────────────────────────────────────────────────────────

#[test]
fn a_login_saved_for_the_prompts_own_realm_is_the_match_and_the_fallback_is_not_used() {
    let s = store();
    let _bare = bare(&s);
    let exact = login_at(&s, "personal", SITE, "pat", &[("realm", REALM)]);
    let m = answer(&s, &here(REALM), None).unwrap();
    assert_eq!((m.row.id.as_str(), m.first), (exact.as_str(), false));
}

#[test]
fn never_across_origins_ports_or_schemes() {
    let s = store();
    bare(&s);
    for other in ["https://other.example.com", "https://staging.example.com:8443", "http://staging.example.com", "https://staging.example.com.evil.test"] {
        assert_eq!(why(&s, &space(signins::PERSONAL, other, REALM), None), Why::NoLogin, "{other}");
    }
    // The same origin written another way is the same origin.
    assert!(answer(&s, &space(signins::PERSONAL, "HTTPS://Staging.Example.com:443/", REALM), None).is_ok());
}

#[test]
fn never_to_a_login_saved_for_another_realm_and_such_a_login_does_not_make_a_choice() {
    let s = store();
    let other = login_at(&s, "personal", SITE, "alex", &[("realm", "Admin area")]);
    assert_eq!(why(&s, &here(REALM), None), Why::RealmMismatch(vec!["Admin area".to_string()]), "named, so the reason can say");
    // With a realm-less login beside it, that one is the only candidate; the other realm's login is never touched.
    let bare_id = bare(&s);
    let m = answer(&s, &here(REALM), None).unwrap();
    assert_eq!((m.row.id.as_str(), m.first), (bare_id.as_str(), true));
    assert!(record_realm(&s, &here(REALM), None, &bare_id, "you").unwrap());
    assert_eq!(signins::fields_of(&s.vault_get(&other).unwrap().unwrap()).get("realm").map(String::as_str), Some("Admin area"));
}

#[test]
fn never_when_two_or_more_logins_for_the_site_name_no_realm() {
    let s = store();
    bare(&s);
    login_at(&s, "personal", SITE, "sam", &[]);
    assert_eq!(why(&s, &here(REALM), None), Why::Several(2));
    login_at(&s, "personal", SITE, "kim", &[]);
    assert_eq!(why(&s, &here(REALM), None), Why::Several(3));
}

#[test]
fn two_logins_are_a_choice_even_when_one_of_them_filled_a_form() {
    let s = store();
    let used = bare(&s);
    login_at(&s, "personal", SITE, "sam", &[]);
    record(&s, &used, "Intranet", "you", "filled a web form", SITE, "done");
    assert_eq!(why(&s, &here(REALM), None), Why::Several(2), "not 'the other one is the only candidate'");
}

#[test]
fn only_on_https_or_loopback_never_on_plain_http() {
    let s = store();
    login_at(&s, "personal", "http://intranet.example.com", "alex", &[]);
    assert_eq!(why(&s, &space(signins::PERSONAL, "http://intranet.example.com", REALM), None), Why::Insecure);
    login_at(&s, "personal", "http://127.0.0.1:8080", "alex", &[]);
    assert!(answer(&s, &space(signins::PERSONAL, "http://127.0.0.1:8080", REALM), None).is_ok(), "loopback, for development");
    assert!(secure_origin("https://a.example.com") && secure_origin("http://localhost:3000") && secure_origin("http://[::1]:3000"));
    assert!(!secure_origin("http://a.example.com") && !secure_origin("ftp://a.example.com") && !secure_origin("") && !secure_origin("http://localhost.evil.test"));
}

#[test]
fn never_a_login_that_has_filled_a_web_form_a_sign_up_or_a_password_change() {
    for action in ["filled a web form", "signed in", "filled on sign-up", "sent on sign-up", "filled on password change"] {
        let s = store();
        let id = bare(&s);
        assert!(answer(&s, &here(REALM), None).is_ok());
        record(&s, &id, "Intranet", "you", action, SITE, "done");
        assert_eq!(why(&s, &here(REALM), None), Why::FormUse, "{action}");
    }
    // A failed use is a use too.
    let s = store();
    let id = bare(&s);
    record(&s, &id, "Intranet", "you", "filled a web form", SITE, "refused");
    assert_eq!(why(&s, &here(REALM), None), Why::FormUse);
}

#[test]
fn a_use_at_a_prompt_is_not_a_form_use() {
    let s = store();
    let id = bare(&s);
    assert!(fill_first(&s, &here(REALM), None, &id, "pulp").unwrap().is_some());
    assert!(fill_first(&s, &here(REALM), None, &id, "pulp").unwrap().is_some(), "still the first use: the site has not accepted it yet");
    assert!(answer(&s, &here(REALM), None).unwrap().first);
}

#[test]
fn never_a_refused_or_unconfirmed_login() {
    let s = store();
    let id = bare(&s);
    tag(&s, &id, signins::REFUSED);
    assert_eq!(why(&s, &here(REALM), None), Why::Refused);
    // A login made on a sign-up form and never sent: the site may never have accepted it.
    tag(&s, &id, crate::backend::vault::signups::UNCONFIRMED);
    assert_eq!(why(&s, &here(REALM), None), Why::Refused);
    assert!(fill_first(&s, &here(REALM), None, &id, "pulp").unwrap().is_none());
    assert!(!record_realm(&s, &here(REALM), None, &id, "you").unwrap());
}

#[test]
fn a_proxy_prompt_and_a_prompt_with_no_realm_are_never_answered_by_guess() {
    let s = store();
    bare(&s);
    assert_eq!(why(&s, &Space { proxy: true, ..here(REALM) }, None), Why::NoRealm);
    // A prompt that names no realm is answered by a login that names none, as before: that is a match, not a guess.
    let m = answer(&s, &here(""), None).unwrap();
    assert!(!m.first);
    // For a login shared with an agent it is not: a shared login answers a prompt only by its realm.
    let id = bare(&s);
    shares::add(&s, &id, PULP).unwrap();
    assert_eq!(why(&s, &space(&own(PULP), SITE, ""), Some(&pulp())), Why::NoRealm);
    // A login that names a proxy is a proxy's, never this site's.
    let s = store();
    login_at(&s, "personal", SITE, "alex", &[("proxy", "yes")]);
    assert_eq!(why(&s, &here(REALM), None), Why::NoLogin);
}

#[test]
fn another_profile_never_gets_the_login_of_this_one() {
    let s = store();
    bare(&s);
    assert_eq!(why(&s, &space(WORK, SITE, REALM), None), Why::NoLogin);
    assert_eq!(why(&s, &space(&own(PULP), SITE, REALM), Some(&pulp())), Why::NotShared, "nor an agent's own profile that was not shared it: the agent is told to ask for a share");
}

// ── 2, shared logins ───────────────────────────────────────────────────────────────────────────────────────────

#[test]
fn a_login_shared_with_the_agent_answers_in_the_agents_own_profile_and_the_use_is_the_agents() {
    let s = store();
    let id = bare(&s);
    assert!(shares::add(&s, &id, PULP).unwrap());
    let m = answer(&s, &space(&own(PULP), SITE, REALM), Some(&pulp())).unwrap();
    assert_eq!((m.row.id.as_str(), m.shared, m.first), (id.as_str(), true, true));
    assert!(fill_first(&s, &space(&own(PULP), SITE, REALM), Some(&pulp()), &id, "pulp").unwrap().is_some());
    assert_eq!(lines(&s, &id), vec![(SIGNED_IN_AT_PROMPT.to_string(), "agent:pulp".to_string(), SITE.to_string())]);
    // Only in that agent's own profile.
    assert_eq!(why(&s, &space(WORK, SITE, REALM), Some(&pulp())), Why::NoLogin, "a named profile is not the agent's own");
    let other = ProfileOwner { names: vec!["other".into(), "uid-other-0002".into()], uid: "uid-other-0002".into() };
    assert_eq!(why(&s, &space(&own("uid-other-0002"), SITE, REALM), Some(&other)), Why::NotShared, "another agent was given nothing");
}

#[test]
fn a_login_not_shared_is_named_so_and_one_in_a_vault_closed_to_the_agent_is_not_even_that() {
    let s = store();
    let id = bare(&s);
    assert_eq!(why(&s, &space(&own(PULP), SITE, REALM), Some(&pulp())), Why::NotShared);
    shares::add(&s, &id, PULP).unwrap();
    assert!(answer(&s, &space(&own(PULP), SITE, REALM), Some(&pulp())).is_ok());
    let s = store();
    let closed = crate::backend::vault::vaults::create(&s, "Work", VaultAgents::Named(vec!["builder".into()])).unwrap();
    login_at(&s, &closed.id, SITE, "alex", &[]);
    assert_eq!(why(&s, &space(&own(PULP), SITE, REALM), Some(&pulp())), Why::NoLogin, "the agent is not told a login it may not see exists");
}

#[test]
fn one_login_that_is_both_the_profiles_own_and_shared_is_one_candidate() {
    let s = store();
    let id = login_at(&s, "personal", SITE, "alex", &[("profile", &own(PULP))]);
    shares::add(&s, &id, PULP).unwrap();
    let m = answer(&s, &space(&own(PULP), SITE, REALM), Some(&pulp())).unwrap();
    assert_eq!((m.row.id.as_str(), m.first), (id.as_str(), true));
}

// ── use and refusal at the moment of the fill ──────────────────────────────────────────────────────────────────

#[test]
fn the_fill_gives_the_password_once_logs_a_use_and_never_for_a_login_that_changed() {
    let s = store();
    let id = bare(&s);
    let filled = fill_first(&s, &here(REALM), None, &id, "pulp").unwrap().expect("filled");
    assert_eq!((filled.username.as_str(), filled.password.as_str(), filled.id.as_str(), filled.actor.as_str()), ("alex", "pw-secret-value", id.as_str(), "you"));
    assert_eq!(lines(&s, &id), vec![(SIGNED_IN_AT_PROMPT.to_string(), "you".to_string(), SITE.to_string())]);
    assert!(s.vault_get(&id).unwrap().unwrap().last_used_at > 0);
    assert!(!serde_json::to_string(&crate::backend::vault::activity(&s, 20).unwrap()).unwrap().contains("pw-secret-value"));
    // Not a login other than the one asked about, and not once a second one makes it a choice.
    assert!(fill_first(&s, &here(REALM), None, "login-not-this-one", "pulp").unwrap().is_none());
    login_at(&s, "personal", SITE, "sam", &[]);
    assert!(fill_first(&s, &here(REALM), None, &id, "pulp").unwrap().is_none());
    // Nor once it has been used in a form.
    let s = store();
    let id = bare(&s);
    record(&s, &id, "Intranet", "you", "filled a web form", SITE, "done");
    assert!(fill_first(&s, &here(REALM), None, &id, "pulp").unwrap().is_none());
    // Nor a login that already has a realm: that is an exact match, not a first use.
    let s = store();
    let id = login_at(&s, "personal", SITE, "alex", &[("realm", REALM)]);
    assert!(fill_first(&s, &here(REALM), None, &id, "pulp").unwrap().is_none());
}

#[test]
fn a_fallback_use_counts_as_a_use_of_the_logins_value_in_its_history() {
    let s = store();
    let id = bare(&s);
    fill_first(&s, &here(REALM), None, &id, "pulp").unwrap().unwrap();
    let rows = s.vault_activity_for_entry(&id, &[SIGNED_IN_AT_PROMPT], 0, 10).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].version > 0, "made under the entry's current value version: {rows:?}");
}

// ── the reasons ────────────────────────────────────────────────────────────────────────────────────────────────

#[test]
fn the_reason_says_what_is_wrong_and_never_a_value() {
    let all = [
        Why::NoLogin,
        Why::NotShared,
        Why::Refused,
        Why::NoRealm,
        Why::Insecure,
        Why::Several(2),
        Why::RealmMismatch(vec!["Admin area".into(), "Staff".into(), "Ops".into(), "Dev".into()]),
        Why::FormUse,
    ];
    let said: Vec<String> = all.iter().map(|w| words(w, SITE, REALM)).collect();
    for (w, text) in all.iter().zip(&said) {
        assert!(text.contains("staging.example.com"), "{w:?}: {text}");
        assert!(!text.contains("alex") && !text.contains("pw-secret-value"), "{text}");
        assert!(!text.contains("No saved sign-in of this pane's profile could be used"), "the old, empty answer is gone: {text}");
    }
    let unique: std::collections::BTreeSet<&String> = said.iter().collect();
    assert_eq!(unique.len(), all.len(), "each reason has its own words");
    assert!(said[5].contains("2 saved sign-ins"));
    assert!(said[6].contains("\"Admin area\"") && said[6].contains("\"Staff\"") && said[6].contains("\"Ops\"") && said[6].contains("1 more") && said[6].contains(REALM), "{}", said[6]);
    assert!(said[4].contains("https"));
}

#[test]
fn the_words_keep_a_hostile_realm_to_one_short_line() {
    let hostile = words(&Why::Several(2), SITE, "Ad\u{202E}min\u{200B}\u{2066}x");
    assert!(hostile.contains("\"Adminx\""), "{hostile}");
    let long = format!("a\nb{}", "x".repeat(500));
    let text = words(&Why::Several(2), SITE, &long);
    assert!(!text.contains('\n') && text.len() < 400, "{text}");
}

// ── 3: a login's other sites (`also_sites`) ────────────────────────────────────────────────────────────────────

const OTHER_SITE: &str = "https://sso.example.com";

fn listed(s: &Store, extra: &[(&str, &str)]) -> String {
    let mut fields = vec![(signins::ALSO, OTHER_SITE)];
    fields.extend_from_slice(extra);
    login_at(s, "personal", SITE, "alex", &fields)
}

fn there(realm: &str) -> Space {
    space(signins::PERSONAL, OTHER_SITE, realm)
}

#[test]
fn a_login_answers_a_prompt_at_one_of_its_other_sites_and_is_asked_each_time() {
    let s = store();
    let id = listed(&s, &[]);
    let m = answer(&s, &there(REALM), None).unwrap();
    assert_eq!((m.row.id.as_str(), m.shared, m.first), (id.as_str(), false, true));
    assert_eq!(m.saved_site().as_deref(), Some(SITE), "the question names the login's own site");
    let filled = fill_first(&s, &there(REALM), None, &id, "pulp").unwrap().expect("filled");
    assert_eq!(filled.password.as_str(), "pw-secret-value");

    // One that names a realm answers that realm there too, and no other.
    let s = store();
    let id = listed(&s, &[("realm", REALM)]);
    assert_eq!(answer(&s, &there(REALM), None).unwrap().row.id, id);
    assert_eq!(why(&s, &there("Another"), None), Why::RealmMismatch(vec![REALM.to_string()]));
    // Never a proxy's prompt.
    assert_eq!(why(&s, &Space { proxy: true, ..there(REALM) }, None), Why::NoLogin);
}

#[test]
fn a_login_saved_for_the_site_itself_is_used_before_one_that_lists_it() {
    let s = store();
    listed(&s, &[]);
    let own_site = login_at(&s, "personal", OTHER_SITE, "pat", &[]);
    let m = answer(&s, &there(REALM), None).unwrap();
    assert_eq!((m.row.id.as_str(), m.saved_site()), (own_site.as_str(), None));
}

#[test]
fn nothing_is_written_onto_a_login_used_at_one_of_its_other_sites() {
    let s = store();
    let id = listed(&s, &[]);
    assert!(!record_realm(&s, &there(REALM), None, &id, "you").unwrap(), "the realm belongs to another site");
    assert!(!signins::fields_of(&s.vault_get(&id).unwrap().unwrap()).contains_key("realm"));
    // Turned down there: only that site is marked, and it still works on its own.
    signins::refused_by_id(&s, &id, OTHER_SITE).unwrap();
    assert!(signins::offered(&s.vault_get(&id).unwrap().unwrap()));
    signins::refused_by_id(&s, &id, SITE).unwrap();
    assert!(!signins::offered(&s.vault_get(&id).unwrap().unwrap()), "turned down on its own site it is marked, as before");
}

#[test]
fn a_shared_login_answers_at_its_other_sites_in_the_agents_own_profile() {
    let s = store();
    let id = listed(&s, &[]);
    let sp = space(&own(PULP), OTHER_SITE, REALM);
    assert_eq!(why(&s, &sp, Some(&pulp())), Why::NotShared);
    shares::add(&s, &id, PULP).unwrap();
    let m = answer(&s, &sp, Some(&pulp())).unwrap();
    assert_eq!((m.row.id.as_str(), m.shared, m.first), (id.as_str(), true, true));
}

// ── a login that lists further origins (`also_sites`) ──────────────────────────────────────────────────────────

const HOST_B: &str = "https://b.staging.example.com";

fn at_b(profile: &str, realm: &str) -> Space {
    space(profile, HOST_B, realm)
}

#[test]
fn a_login_that_lists_the_origin_answers_its_prompt_by_realm_and_is_asked_each_time() {
    let s = store();
    let id = login_at(&s, "personal", SITE, "alex", &[("realm", REALM), ("also_sites", HOST_B)]);
    let m = answer(&s, &at_b(signins::PERSONAL, REALM), None).unwrap();
    assert_eq!((m.row.id.as_str(), m.shared, m.first), (id.as_str(), false, true));
    assert_eq!(m.saved_site().as_deref(), Some(SITE), "the question names the login's own site");
    assert!(shares::add(&s, &id, PULP).unwrap());
    let m = answer(&s, &at_b(&own(PULP), REALM), Some(&pulp())).unwrap();
    assert_eq!((m.row.id.as_str(), m.shared, m.first), (id.as_str(), true, true));
    assert_eq!(m.saved_site().as_deref(), Some(SITE));
    // Exact origins only: not a sibling, and not for another realm or a proxy.
    assert_eq!(why(&s, &space(signins::PERSONAL, "https://c.staging.example.com", REALM), None), Why::NoLogin);
    assert_eq!(why(&s, &at_b(signins::PERSONAL, "Another"), None), Why::RealmMismatch(vec![REALM.to_string()]));
    assert_eq!(why(&s, &Space { proxy: true, ..at_b(signins::PERSONAL, REALM) }, None), Why::NoLogin);
}

#[test]
fn a_login_saved_for_the_origin_comes_before_one_that_only_lists_it() {
    let s = store();
    let own_b = login_at(&s, "personal", HOST_B, "sam", &[("realm", REALM)]);
    // Saved afterwards, so newer: it still does not take the other host's prompt.
    login_at(&s, "personal", SITE, "alex", &[("realm", REALM), ("also_sites", HOST_B)]);
    assert_eq!(answer(&s, &at_b(signins::PERSONAL, REALM), None).unwrap().row.id, own_b);
    // The same for the first use: the host's own realm-less login is not one of "two".
    let s = store();
    let own_b = login_at(&s, "personal", HOST_B, "sam", &[]);
    login_at(&s, "personal", SITE, "alex", &[("also_sites", HOST_B)]);
    let m = answer(&s, &at_b(signins::PERSONAL, REALM), None).unwrap();
    assert_eq!((m.row.id, m.first), (own_b, true));
}

#[test]
fn a_first_use_at_a_listed_origin_never_writes_the_realm() {
    let s = store();
    let id = login_at(&s, "personal", SITE, "alex", &[("also_sites", HOST_B)]);
    let sp = at_b(signins::PERSONAL, REALM);
    let m = answer(&s, &sp, None).unwrap();
    assert_eq!((m.row.id.as_str(), m.first), (id.as_str(), true));
    assert!(fill_first(&s, &sp, None, &id, "pulp").unwrap().is_some());
    assert!(!record_realm(&s, &sp, None, &id, "you").unwrap());
    assert!(!signins::fields_of(&s.vault_get(&id).unwrap().unwrap()).contains_key("realm"));
    // The login's own site still does.
    assert!(record_realm(&s, &here(REALM), None, &id, "you").unwrap());
}

#[test]
fn a_remembered_yes_does_not_carry_to_a_listed_origin() {
    let s = store();
    let id = login_at(&s, "personal", SITE, "alex", &[("realm", REALM), ("also_sites", HOST_B)]);
    let row = || s.vault_get(&id).unwrap().unwrap();
    signins::approve_use(&s, &at_b(signins::PERSONAL, REALM)).unwrap();
    assert!(!signins::approved_use(&row()), "a yes at a listed origin is not remembered");
    signins::approve_use(&s, &here(REALM)).unwrap();
    assert!(signins::approved_for(&row(), &here(REALM)));
    assert!(!signins::approved_for(&row(), &at_b(signins::PERSONAL, REALM)), "asked again there");
}

#[test]
fn the_sites_own_login_comes_first_even_without_a_realm_and_two_that_list_it_are_not_chosen_between() {
    let s = store();
    let own_b = login_at(&s, "personal", HOST_B, "sam", &[]);
    login_at(&s, "personal", SITE, "alex", &[("realm", REALM), ("also_sites", HOST_B)]);
    let m = answer(&s, &at_b(signins::PERSONAL, REALM), None).unwrap();
    assert_eq!((m.row.id, m.first), (own_b, true));

    let s = store();
    login_at(&s, "personal", SITE, "alex", &[("realm", REALM), ("also_sites", HOST_B)]);
    login_at(&s, "personal", "https://other.example.com", "pat", &[("realm", REALM), ("also_sites", HOST_B)]);
    assert_eq!(why(&s, &at_b(signins::PERSONAL, REALM), None), Why::Several(2));
    assert!(signins::find(&s, &at_b(signins::PERSONAL, REALM)).unwrap().is_none(), "neither is picked");
}

#[test]
fn a_site_that_turns_a_login_down_is_marked_alone_until_the_password_changes() {
    let s = store();
    let both = format!("{OTHER_SITE} {HOST_B}");
    let id = login_at(&s, "personal", SITE, "alex", &[("realm", REALM), ("also_sites", &both)]);
    signins::refused_by_id(&s, &id, OTHER_SITE).unwrap();
    assert_eq!(why(&s, &there(REALM), None), Why::Refused);
    assert!(answer(&s, &at_b(signins::PERSONAL, REALM), None).is_ok(), "another listed site");
    assert!(answer(&s, &here(REALM), None).is_ok(), "its own site");
    signins::save(&s, &here(REALM), "alex", "pw-secret-value").unwrap();
    assert_eq!(why(&s, &there(REALM), None), Why::Refused, "the same password again");
    signins::save(&s, &here(REALM), "alex", "pw-newer-value").unwrap();
    assert!(answer(&s, &there(REALM), None).is_ok(), "another password is worth trying there");
}

#[test]
fn a_password_replaced_from_elsewhere_clears_the_mark_of_a_listed_site() {
    let s = store();
    let id = listed(&s, &[]);
    signins::refused_by_id(&s, &id, OTHER_SITE).unwrap();
    let was = s.vault_get(&id).unwrap().unwrap();
    let parts = Parts([("password".to_string(), "pw-newer-value".to_string())].into());
    let key = seal::key(false).unwrap();
    let changed = VaultRow { sealed: seal::seal(&key, &id, &parts).unwrap(), ..was.clone() };
    assert!(s.vault_update_kept(&changed, &was.sealed, &was.fields, None).unwrap());
    signins::offer_again(&s, &id, &was.sealed);
    assert!(answer(&s, &there(REALM), None).is_ok());
}

#[test]
fn a_password_saved_by_a_version_that_keeps_the_mark_is_tried_again() {
    let s = store();
    let id = listed(&s, &[]);
    signins::refused_by_id(&s, &id, OTHER_SITE).unwrap();
    assert_eq!(why(&s, &there(REALM), None), Why::Refused);
    // As 0.60.96 saves one: the value is replaced and the history says so, the mark stays.
    let was = s.vault_get(&id).unwrap().unwrap();
    let parts = Parts([("password".to_string(), "pw-newer-value".to_string())].into());
    let key = seal::key(false).unwrap();
    let changed = VaultRow { sealed: seal::seal(&key, &id, &parts).unwrap(), ..was.clone() };
    assert!(s.vault_update_kept(&changed, &was.sealed, &was.fields, None).unwrap());
    crate::backend::vault::record(&s, &id, &was.label, "you", "replaced", "password", "done");
    assert!(answer(&s, &there(REALM), None).is_ok());
    // Turned down again with that password: the newest line is the refusal.
    signins::refused_by_id(&s, &id, OTHER_SITE).unwrap();
    assert_eq!(why(&s, &there(REALM), None), Why::Refused);
}

#[test]
fn a_refusal_mark_that_came_without_its_history_line_is_kept() {
    // As Vault sync brings one: the tags travel with the entry, the other computer's history lines don't land here.
    let other = store();
    let from = listed(&other, &[]);
    signins::refused_by_id(&other, &from, OTHER_SITE).unwrap();
    let tags = other.vault_get(&from).unwrap().unwrap().tags;
    let s = store();
    let id = listed(&s, &[]);
    let was = s.vault_get(&id).unwrap().unwrap();
    let marked = VaultRow { tags, ..was.clone() };
    assert!(s.vault_update_kept(&marked, &was.sealed, &was.fields, None).unwrap());
    crate::backend::vault::record(&s, &id, &was.label, "you", "replaced", "password", "done");
    assert_eq!(why(&s, &there(REALM), None), Why::Refused);
}

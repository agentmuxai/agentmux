// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::vault::vaults::VaultAgents;
use crate::backend::vault::{create_in, linked, seal, source_link, NewEntry};

const VALUE: &str = "request-match-sentinel-7731";

fn store() -> Store {
    seal::use_test_key();
    let s = Store::open_in_memory().unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    s
}

fn login(s: &Store, label: &str, site: &str, user: &str, vault: &str) -> String {
    let fields: BTreeMap<String, String> = [("site", site), ("username", user)].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    create_in(s, NewEntry { kind: "login".into(), label: label.into(), fields, tags: vec![], parts: seal::Parts([("password".to_string(), VALUE.to_string())].into()) }, vault).unwrap()
}

fn key(s: &Store, label: &str, tags: &[&str], vault: &str) -> String {
    create_in(s, NewEntry { kind: "api-key".into(), label: label.into(), fields: Default::default(), tags: tags.iter().map(|t| t.to_string()).collect(), parts: seal::Parts([("value".to_string(), VALUE.to_string())].into()) }, vault).unwrap()
}

fn ask(site: &str, user: &str) -> Option<BTreeMap<String, String>> {
    let mut f = BTreeMap::new();
    f.insert("site".to_string(), site.to_string());
    if !user.is_empty() {
        f.insert("username".to_string(), user.to_string());
    }
    Some(f)
}

fn ids(m: &[Match]) -> Vec<&str> {
    m.iter().map(|m| m.id.as_str()).collect()
}

#[test]
fn a_login_for_the_site_answers_a_request_for_one_and_the_user_name_is_masked() {
    let s = store();
    let id = login(&s, "Staging admin", "https://staging.example.com", "alexander", "personal");
    let found = find(&s, Some("builder"), None, "", "login", "Staging", &ask("https://staging.example.com:443/login", "")).unwrap();
    assert_eq!(ids(&found), [id.as_str()]);
    assert_eq!(found[0].site.as_deref(), Some("https://staging.example.com"));
    assert!(found[0].username.as_deref().is_some_and(|u| u != "alexander" && u.contains('*')), "{:?}", found[0].username);
    assert!(!serde_json::to_string(&found).unwrap().contains(VALUE), "no value in an answer");
}

#[test]
fn another_site_or_another_user_name_is_a_new_account() {
    let s = store();
    login(&s, "Staging admin", "https://staging.example.com", "alexander", "personal");
    assert!(find(&s, Some("builder"), None, "", "login", "Other", &ask("https://other.example.com", "")).unwrap().is_empty());
    assert!(find(&s, Some("builder"), None, "", "login", "Staging", &ask("http://staging.example.com", "")).unwrap().is_empty(), "another scheme");
    assert!(find(&s, Some("builder"), None, "", "login", "Staging", &ask("https://staging.example.com", "someone-else")).unwrap().is_empty(), "the request names a user name this login does not have");
    assert_eq!(find(&s, Some("builder"), None, "", "login", "Staging", &ask("https://staging.example.com", "ALEXANDER")).unwrap().len(), 1, "a user name in any case");
}

#[test]
fn without_a_site_the_words_of_the_label_must_all_be_in_the_entry() {
    let s = store();
    let id = key(&s, "Stripe test key", &["payments"], "personal");
    key(&s, "Mail provider key", &[], "personal");
    assert_eq!(ids(&find(&s, None, None, "", "api-key", "Stripe key", &None).unwrap()), [id.as_str()]);
    assert_eq!(ids(&find(&s, None, None, "", "api-key", "payments", &None).unwrap()), [id.as_str()], "a tag counts");
    assert!(find(&s, None, None, "", "api-key", "Stripe live key", &None).unwrap().is_empty(), "a word the entry lacks");
    assert!(find(&s, None, None, "", "login", "Stripe key", &None).unwrap().is_empty(), "another kind");
    assert!(find(&s, None, None, "", "api-key", "the of", &None).unwrap().is_empty(), "filler words say nothing");
}

#[test]
fn a_single_letter_or_digit_in_a_label_tells_entries_apart() {
    let s = store();
    let found = |label: &str| ids(&find(&s, None, None, "", "api-key", label, &None).unwrap()).into_iter().map(str::to_string).collect::<Vec<_>>();
    key(&s, "AWS key", &[], "personal");
    assert!(found("AWS key 2").is_empty(), "the second key is not the first");
    assert!(found("AWS key B").is_empty() && found("AWS plan A").is_empty());
    let second = key(&s, "AWS key 2", &[], "personal");
    assert_eq!(found("AWS key 2"), [second]);
    assert_eq!(found("a key for AWS").len(), 2, "the article says nothing");
    assert_eq!(found("AWS's key").len(), 2, "nor does a possessive");
}

#[test]
fn only_what_the_agent_may_use_fits_and_a_refused_or_unsent_login_does_not() {
    let s = store();
    let closed = vaults::create(&s, "Closed", VaultAgents::None).unwrap();
    let fleet = vaults::create(&s, "Fleet", VaultAgents::Named(vec!["builder".into()])).unwrap();
    let hidden = login(&s, "Hidden", "https://staging.example.com", "a-user", &closed.id);
    let named = login(&s, "Fleet login", "https://staging.example.com", "b-user", &fleet.id);
    let ask_site = ask("https://staging.example.com", "");
    assert_eq!(ids(&find(&s, Some("builder"), None, "", "login", "Staging", &ask_site).unwrap()), [named.as_str()]);
    assert!(find(&s, Some("someone-else"), None, "", "login", "Staging", &ask_site).unwrap().is_empty(), "a Vault the agent is not let into is as if it were not there");
    assert!(find(&s, None, None, "", "login", "Staging", &ask_site).unwrap().is_empty(), "an agent that proves nothing sees only Vaults open to all");
    assert!(!ids(&find(&s, Some("builder"), None, "", "login", "Staging", &ask_site).unwrap()).contains(&hidden.as_str()));

    let site = |user: &str| -> BTreeMap<String, String> { [("site", "https://refused.example.com"), ("username", user)].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() };
    let marked = |tag: &str| NewEntry { kind: "login".into(), label: "Marked".into(), fields: site("c-user"), tags: vec![tag.to_string()], parts: seal::Parts([("password".to_string(), VALUE.to_string())].into()) };
    for tag in [crate::backend::vault::signins::REFUSED, crate::backend::vault::signups::UNCONFIRMED] {
        create_in(&s, marked(tag), "personal").unwrap();
    }
    assert!(find(&s, Some("builder"), None, "", "login", "Marked", &ask("https://refused.example.com", "")).unwrap().is_empty(), "refused by the site, or made on a sign-up and never sent: asking is asking for a new password");
}

#[test]
fn a_login_shared_with_the_agent_comes_first() {
    let s = store();
    let older = login(&s, "Staging older", "https://staging.example.com", "a-user", "personal");
    let shared = login(&s, "Staging shared", "https://staging.example.com", "b-user", "personal");
    assert!(crate::backend::vault::shares::add(&s, &shared, "uid-builder").unwrap());
    let found = find(&s, Some("builder"), Some("uid-builder"), "", "login", "Staging", &ask("https://staging.example.com", "")).unwrap();
    assert_eq!(ids(&found), [shared.as_str(), older.as_str()]);
    assert!(found[0].shared_with_you && !found[1].shared_with_you);
}

#[test]
fn an_http_prompts_login_is_not_the_answer_to_a_request_for_a_forms_and_the_other_way_round() {
    let s = store();
    let with = |label: &str, extra: &[(&str, &str)]| {
        let mut fields: BTreeMap<String, String> = [("site", "https://intranet.example.com"), ("username", "alexander")].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        fields.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        create_in(&s, NewEntry { kind: "login".into(), label: label.into(), fields, tags: vec![], parts: seal::Parts([("password".to_string(), VALUE.to_string())].into()) }, "personal").unwrap()
    };
    let asked = |extra: &[(&str, &str)]| {
        let mut f = ask("https://intranet.example.com", "").unwrap();
        f.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        Some(f)
    };
    let prompt = with("Intranet prompt", &[("realm", "Staff")]);
    let proxy = with("Intranet proxy", &[("proxy", "yes")]);
    let form = with("Intranet form", &[]);
    let found = |extra: &[(&str, &str)]| ids(&find(&s, Some("builder"), None, "", "login", "Intranet", &asked(extra)).unwrap()).into_iter().map(str::to_string).collect::<Vec<_>>();
    assert_eq!(found(&[]), [form], "no realm and no proxy means a form's login");
    assert_eq!(found(&[("realm", "Staff")]), [prompt.clone()], "a realm is the HTTP prompt of that realm");
    assert!(found(&[("realm", "Other")]).is_empty(), "another realm");
    assert_eq!(found(&[("proxy", "yes")]), [proxy.clone()], "a proxy's prompt");
}

#[test]
fn an_entry_that_only_links_to_a_key_kept_elsewhere_is_not_an_answer() {
    let s = store();
    let link: BTreeMap<String, String> = [(linked::LINK, linked::ONLY), (source_link::KIND, source_link::AWS_SECRET), (source_link::LOCATION, "prod/mailer"), (source_link::KEY, "api.token"), (source_link::REGION, "eu-west-1")].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    create_in(&s, NewEntry { kind: "api-key".into(), label: "Mail provider key".into(), fields: link, tags: vec![], parts: seal::Parts(Default::default()) }, "personal").unwrap();
    assert!(find(&s, None, None, "", "api-key", "Mail provider key", &None).unwrap().is_empty(), "it holds no value: the person is asked");
}

#[test]
fn a_request_for_a_named_vault_is_answered_only_from_that_vault() {
    let s = store();
    let fleet = vaults::create(&s, "Fleet", VaultAgents::All).unwrap();
    key(&s, "Deploy key", &[], "personal");
    let there = key(&s, "Deploy key", &[], &fleet.id);
    assert_eq!(find(&s, None, None, "", "api-key", "Deploy key", &None).unwrap().len(), 2, "no Vault named: any the agent may use");
    assert_eq!(ids(&find(&s, None, None, &fleet.id, "api-key", "Deploy key", &None).unwrap()), [there.as_str()]);
    let other = vaults::create(&s, "Other", VaultAgents::All).unwrap();
    assert!(find(&s, None, None, &other.id, "api-key", "Deploy key", &None).unwrap().is_empty(), "nothing fits in that Vault: a form opens there");
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the Vault lists for the person's review: read from the rows with no key, naming an entry by its id and label only.

use std::collections::BTreeMap;

use super::review::{review, NEVER_USED_AFTER_MS, UNUSED_MS};
use super::{create_in, proposals, seal, signins, NewEntry, Store};

const SECRET: &str = "review-sentinel-7731";

fn store() -> Store {
    seal::use_test_key();
    let s = Store::open_in_memory().unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    s
}

fn add(s: &Store, kind: &str, label: &str, fields: &[(&str, &str)], tags: &[&str]) -> String {
    let fields: BTreeMap<String, String> = fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let part = if kind == "login" { "password" } else { "value" };
    let entry = NewEntry { kind: kind.into(), label: label.into(), fields, tags: tags.iter().map(|t| t.to_string()).collect(), parts: seal::Parts([(part.to_string(), SECRET.to_string())].into()) };
    create_in(s, entry, "personal").unwrap()
}

fn login(s: &Store, label: &str, site: &str, user: &str) -> String {
    add(s, "login", label, &[("site", site), ("username", user), (signins::PROFILE, "personal")], &[])
}

fn today() -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(2026, 12, 17).unwrap()
}

fn now() -> i64 {
    agentmux_common::time::now_ms()
}

#[test]
fn a_vault_with_nothing_to_review_lists_nothing() {
    let s = store();
    let id = login(&s, "Fresh", "https://a.example.com", "pat");
    s.vault_touch(&id, now()).unwrap();
    assert_eq!(review(&s, today(), now()).unwrap(), Default::default());
}

#[test]
fn an_expired_entry_a_refused_login_and_a_login_with_no_site_are_listed_by_id_and_label() {
    let s = store();
    let old = add(&s, "api-key", "Old key", &[("expires", "2026-11-01")], &[]);
    let fine = add(&s, "api-key", "Good key", &[("expires", "2027-06-01")], &[]);
    let refused = add(&s, "login", "Turned down", &[("site", "https://b.example.com"), ("username", "pat")], &[signins::REFUSED]);
    let nosite = add(&s, "login", "Bare", &[("username", "pat")], &[]);
    for id in [&old, &fine, &refused, &nosite] {
        s.vault_touch(id, now()).unwrap();
    }
    let r = review(&s, today(), now()).unwrap();
    assert_eq!((r.expired.count, r.expired.entries[0].id.as_str(), r.expired.entries[0].label.as_str()), (1, old.as_str(), "Old key"));
    assert_eq!(r.refused.entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), vec![refused.as_str()]);
    assert_eq!(r.no_site.entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), vec![nosite.as_str()]);
    let shown = serde_json::to_string(&r).unwrap();
    assert!(!shown.contains(SECRET), "no value is in the review: {shown}");
}

#[test]
fn unused_for_90_days_and_never_used_are_separate_and_a_new_entry_is_neither() {
    let s = store();
    let used_long_ago = login(&s, "Long ago", "https://c.example.com", "pat");
    let recent = login(&s, "Recent", "https://d.example.com", "pat");
    let never = login(&s, "Never", "https://e.example.com", "pat");
    let brand_new = login(&s, "Brand new", "https://f.example.com", "pat");
    s.vault_touch(&used_long_ago, now() - UNUSED_MS - 1_000).unwrap();
    s.vault_touch(&recent, now() - UNUSED_MS + 60_000).unwrap();
    // `never` and `brand_new` were never opened; only the one made long enough ago counts, as the clock moves on.
    let later = now() + NEVER_USED_AFTER_MS + 1_000;
    s.vault_touch(&brand_new, later).unwrap();
    let r = review(&s, today(), later).unwrap();
    let ids = |g: &super::review::Group| g.entries.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
    assert!(ids(&r.unused).contains(&used_long_ago) && !ids(&r.unused).contains(&recent) && !ids(&r.unused).contains(&never));
    assert_eq!(ids(&r.never_used), vec![never.clone()]);
    assert!(!ids(&r.never_used).contains(&brand_new));
}

#[test]
fn duplicate_logins_are_grouped_by_account_and_other_profiles_or_users_are_not_duplicates() {
    let s = store();
    let a = login(&s, "Pulp one", "https://g.example.com", "Pat");
    let b = login(&s, "Pulp two", "https://g.example.com", "pat");
    let _other_user = login(&s, "Other user", "https://g.example.com", "sam");
    let _other_site = login(&s, "Other site", "https://h.example.com", "pat");
    let _other_profile = add(&s, "login", "Other profile", &[("site", "https://g.example.com"), ("username", "pat"), (signins::PROFILE, "work")], &[]);
    let r = review(&s, today(), now()).unwrap();
    assert_eq!(r.duplicates.count, 1);
    let mut ids: Vec<&str> = r.duplicates.groups[0].iter().map(|e| e.id.as_str()).collect();
    ids.sort();
    let mut want = vec![a.as_str(), b.as_str()];
    want.sort();
    assert_eq!(ids, want);
}

#[test]
fn a_waiting_proposal_is_listed_once_per_entry_and_is_not_an_agent_change_seq() {
    let s = store();
    let id = login(&s, "Proposed", "https://i.example.com", "pat");
    s.vault_touch(&id, now()).unwrap();
    proposals::propose(&s, &id, "site", "https://j.example.com", "builder", "pane-1", "the app moved").unwrap();
    proposals::propose(&s, &id, "also_sites", "https://k.example.com", "builder", "pane-1", "a second site").unwrap();
    let r = review(&s, today(), now()).unwrap();
    assert_eq!(r.proposals.entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), vec![id.as_str()]);
    assert!(r.agent_changes.seqs.len() == r.agent_changes.count);
}

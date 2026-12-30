// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::json;

use super::super::no_card::{decide, Verdict, PERSON_ONLY_TAG};
use super::super::uses::UseRequest;
use super::super::{create, record_line, seal, Line, NewEntry, Parts};
use super::*;

/// A made-up ES256 key (PKCS#8, made for these tests only).
const PKCS8: &str = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQg/QT0sJX5NPfZLq5080jwAupUw4Yp9ZiWgSa/ehiayAqhRANCAATt9JnOtJEorNcm8T3xzh7SZmJEnSWvRpaymbkKg/2IR04j9x7AkM1DlRYw5Pmr9PFkBzzIzlQDOdBtzpik/f9h";
const ORIGIN: &str = "https://login.example.test";
const NOW: i64 = 1_800_000_000_000;

fn store() -> Store {
    seal::use_test_key();
    let s = Store::open_in_memory().unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    s
}

fn registered() -> Registered {
    Registered::from_host(&json!({
        "credential_id": "Y3JlZC1pZA==", "rp_id": "Example.Test", "user_handle": "dXNlcg==", "private_key": PKCS8,
        "sign_count": 0, "resident": true, "backup_eligible": true, "backup_state": true,
        "user_name": "pat@example.test", "display_name": "Pat"
    }))
    .unwrap()
}

fn add(s: &Store, profile: &str, tags: &[&str]) -> String {
    let w = Where { origin: ORIGIN, profile, login_label: "Example sign-in", login_user: "pat" };
    let mut entry = new_entry(&w, &registered());
    entry.tags = tags.iter().map(|t| t.to_string()).collect();
    create(s, entry).unwrap()
}

#[test]
fn a_relying_party_id_fits_its_own_host_and_a_registrable_parent_and_nothing_else() {
    assert!(rp_id_fits("example.test", "example.test"));
    assert!(rp_id_fits("Example.Test", "login.example.test"));
    assert!(rp_id_fits("login.example.test", "login.example.test"));
    assert!(!rp_id_fits("login.example.test", "example.test"), "a child is not valid for its parent");
    assert!(!rp_id_fits("example.test", "evil-example.test"));
    assert!(!rp_id_fits("example.test.evil.io", "example.test"));
    assert!(!rp_id_fits("com", "shop.example.com"), "a public suffix is never a relying party");
    assert!(!rp_id_fits("", "example.test"));
    assert!(!rp_id_fits("exa mple.test", "exa mple.test"));
    assert!(rp_id_fits("localhost", "localhost"));
}

#[test]
fn the_host_of_an_origin_is_read_without_its_port_or_user_information() {
    assert_eq!(host_of("https://Login.Example.test:8443").as_deref(), Some("login.example.test"));
    assert_eq!(host_of("https://user@example.test/path?x").as_deref(), Some("example.test"));
    assert_eq!(host_of("example.test"), None);
}

#[test]
fn a_key_is_an_es256_key_only_when_it_is_pkcs8_on_the_p256_curve() {
    assert!(is_es256_key(PKCS8));
    assert!(!is_es256_key(""));
    assert!(!is_es256_key("not base64!"));
    // An RSA key's DER is far longer, and holds another algorithm.
    assert!(!is_es256_key(&base64::engine::general_purpose::STANDARD.encode(vec![0x30u8; 1217])));
}

#[test]
fn a_credential_the_host_reports_is_checked_before_it_is_kept() {
    let ok = json!({ "credential_id": "Y3JlZA==", "rp_id": "example.test", "user_handle": "dQ==", "private_key": PKCS8 });
    assert!(Registered::from_host(&ok).is_ok());
    for (key, bad) in [("credential_id", ""), ("credential_id", "no base64!"), ("user_handle", "no base64!"), ("private_key", "AAAA"), ("rp_id", "")] {
        let mut v = ok.clone();
        v[key] = json!(bad);
        let why = Registered::from_host(&v).err().unwrap_or_else(|| format!("{key} {bad:?} was taken"));
        assert!(why.contains("nothing was saved"), "{key}: {why}");
    }
}

#[test]
fn a_registered_credential_becomes_one_sealed_entry_whose_listing_holds_no_key() {
    let s = store();
    let id = add(&s, "personal", &[]);
    let row = s.vault_get(&id).unwrap().unwrap();
    assert_eq!(row.kind, KIND);
    assert!(!row.fields.contains(PKCS8) && !row.fields.contains(&PKCS8[..40]), "the key is not a plain field");
    let f = fields_of(&row);
    assert_eq!(f.get(RP_ID).map(String::as_str), Some("example.test"), "the id is kept in lower case");
    assert_eq!(f.get(SITE).map(String::as_str), Some(ORIGIN));
    assert_eq!(f.get(USERNAME).map(String::as_str), Some("pat@example.test"), "the name the page gave wins over the login's");
    assert_eq!(f.get(SIGN_COUNT).map(String::as_str), Some("0"));
    let opened = seal::open(&seal::key(false).unwrap(), &row.id, &row.sealed).unwrap();
    assert_eq!(opened.get(KEY), Some(PKCS8));
}

#[test]
fn an_agent_is_offered_the_passkeys_of_its_profile_for_this_page_and_none_of_another() {
    let s = store();
    let mine = add(&s, "profile:a1b2c3d4", &[]);
    let _other_profile = add(&s, "personal", &[]);
    let offers = offered_for_agent(&s, "profile:a1b2c3d4", ORIGIN, "agent-x").unwrap();
    assert_eq!(offers.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), vec![mine.as_str()]);
    assert_eq!(offers[0].rp_id, "example.test");
    assert!(!offers[0].username.contains("pat@example"), "the name is masked: {}", offers[0].username);
    assert_eq!(offered_for_agent(&s, "profile:a1b2c3d4", "https://www.example.test", "agent-x").unwrap().len(), 1, "a sibling host the relying party fits");
    assert!(offered_for_agent(&s, "profile:a1b2c3d4", "https://login.example.org", "agent-x").unwrap().is_empty(), "another site");
}

#[test]
fn which_passkey_is_meant_is_named_or_the_only_one() {
    let one = Offer { id: "passkey-a".into(), label: "A".into(), username: "pa***".into(), rp_id: "example.test".into(), site: ORIGIN.into() };
    let two = Offer { id: "passkey-b".into(), ..one.clone() };
    assert_eq!(choose(vec![one.clone()], None).unwrap().id, "passkey-a");
    assert_eq!(choose(vec![one.clone(), two.clone()], Some("passkey-b")).unwrap().id, "passkey-b");
    let many = choose(vec![one.clone(), two], None).unwrap_err();
    assert!(many.contains("2 passkeys fit this page") && many.contains("passkey-a") && many.contains("passkey-b"), "{many}");
    assert!(choose(vec![one], Some("passkey-z")).unwrap_err().contains("isn't saved for this page"));
    assert!(choose(vec![], None).unwrap_err().contains("register one"));
}

#[test]
fn a_step_is_handed_the_credential_in_the_form_the_browser_takes_and_the_agent_is_not() {
    let s = store();
    let id = add(&s, "personal", &[]);
    let loaded = load(&s, &id).unwrap();
    assert_eq!(loaded.body["rpId"], "example.test");
    assert_eq!(loaded.body["credentialId"], "Y3JlZC1pZA==");
    assert_eq!(loaded.body["privateKey"], PKCS8);
    assert_eq!(loaded.body["isResidentCredential"], true);
    assert_eq!(loaded.sign_count, 0);
    let shown = super::super::inspect::show(&s, &id, Some("agent-x"), &Ok(seal::test_key()), chrono::NaiveDate::from_ymd_opt(2026, 12, 16).unwrap());
    let text = format!("{shown:?}");
    for secret in [PKCS8, "Y3JlZC1pZA==", "dXNlcg=="] {
        assert!(!text.contains(secret), "an agent was shown {secret}");
    }
}

#[test]
fn a_sign_count_only_goes_up() {
    let s = store();
    let id = add(&s, "personal", &[]);
    assert!(record_use(&s, &id, 3).unwrap());
    assert!(!record_use(&s, &id, 3).unwrap(), "the same count changes nothing");
    assert!(!record_use(&s, &id, 1).unwrap(), "a lower count is ignored");
    assert_eq!(load(&s, &id).unwrap().sign_count, 3);
    assert!(!record_use(&s, "no-such-entry", 9).unwrap());
}

#[test]
fn a_passkey_goes_ahead_on_the_agents_reason_only_for_its_own_step() {
    let s = store();
    let id = add(&s, "personal", &[]);
    let step = |agent: &str| UseRequest { agent: agent.into(), entry_id: id.clone(), kind: "passkey".into(), origin: ORIGIN.into(), passkey: true, agent_reason: "signing in to the test site".into(), ..Default::default() };
    assert_eq!(decide(&s, &step("pk-a"), NOW), Verdict::Go);
    let mut no_reason = step("pk-b");
    no_reason.agent_reason = "  ".into();
    assert_eq!(decide(&s, &no_reason, NOW), Verdict::NeedsReason);
    let mut elsewhere = step("pk-c");
    elsewhere.origin = "https://login.example.org".into();
    assert_eq!(decide(&s, &elsewhere, NOW), Verdict::WrongPlace);
    // Any other use of a passkey asks, and so does a passkey step on an entry that is not one.
    let mut fill = step("pk-d");
    fill.passkey = false;
    assert_eq!(decide(&s, &fill, NOW), Verdict::Card);
    let note = create(&s, NewEntry { kind: "note".into(), label: "A note".into(), fields: Default::default(), tags: vec![], parts: Parts([("text".to_string(), "x".to_string())].into()) }).unwrap();
    let mut wrong = step("pk-e");
    wrong.entry_id = note;
    assert_eq!(decide(&s, &wrong, NOW), Verdict::Card);
}

#[test]
fn a_passkey_the_person_keeps_behind_a_card_always_asks() {
    let s = store();
    let id = add(&s, "personal", &[PERSON_ONLY_TAG]);
    let step = UseRequest { agent: "pk-f".into(), entry_id: id, kind: "passkey".into(), origin: ORIGIN.into(), passkey: true, agent_reason: "signing in".into(), ..Default::default() };
    assert_eq!(decide(&s, &step, NOW), Verdict::Card);
}

#[test]
fn a_passkeys_key_is_never_filled_run_in_a_command_exported_or_made_by_an_agent() {
    let s = store();
    let id = add(&s, "personal", &[]);
    let kind = super::super::kinds::kind(KIND).unwrap();
    assert!(super::super::slots::fillable_part(kind, None).unwrap_err().contains("never filled"));
    assert!(super::super::command_target(&s, &format!("{id}.{KEY}"), Some("agent-x")).err().unwrap_or_default().contains("never given to a command"));
    assert!(super::super::value_for_fill(&s, &id, s.vault_get(&id).unwrap().unwrap().created_at, KEY).is_err());
    assert!(!super::super::agent_grants::allowed_kind(KIND), "no standing grant");
    assert!(super::super::kinds::agent_kind(KIND).is_none(), "an agent can't ask the Vault to make one");
    let all = super::super::transfer::gather(&s, None).unwrap_err();
    assert!(all.contains("nothing to export"), "a Vault of one passkey exports nothing: {all}");
}

#[test]
fn an_agent_changes_only_a_passkeys_label_and_notes() {
    let s = store();
    let id = add(&s, "personal", &[]);
    let req = |fields: &[(&str, &str)]| super::super::inspect::UpdateRequest {
        id: id.clone(),
        label: Some("Renamed".into()),
        fields: fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        tags: None,
        reason: Some("tidying the passkey's name".into()),
        pane: String::new(),
    };
    let refused = super::super::inspect::update_details(&s, &req(&[("rp_id", "evil.test")]), "agent-x").unwrap_err();
    assert!(refused.contains("fixed when the browser makes it"), "{refused}");
    assert!(super::super::inspect::update_details(&s, &req(&[("notes", "for the test site")]), "agent-x").is_ok());
    assert_eq!(s.vault_get(&id).unwrap().unwrap().label, "Renamed");
}

#[test]
fn a_passkey_may_be_used_ten_times_an_hour_and_not_an_eleventh() {
    let p = UsePace::default();
    for i in 0..USES_PER_PASSKEY {
        p.admit("passkey-a", NOW + i as i64).unwrap();
    }
    let why = p.admit("passkey-a", NOW + 1000).unwrap_err();
    assert!(why.contains("at most 10") && why.contains("room again"), "{why}");
    p.admit("passkey-b", NOW + 1000).expect("another passkey has its own budget");
    p.admit("passkey-a", NOW + WINDOW_MS + 1).expect("the oldest uses have left the hour");
    let q = UsePace::default();
    for _ in 0..USES_PER_PASSKEY {
        q.admit("passkey-a", NOW).unwrap();
    }
    q.refund("passkey-a", NOW);
    q.admit("passkey-a", NOW).expect("a refunded use is room");
}

#[test]
fn a_use_is_recorded_without_the_key_or_the_ids() {
    let s = store();
    let id = add(&s, "personal", &[]);
    record_line(&s, Line { entry_id: &id, label: "Example sign-in passkey", actor: "agent-x", action: USED, target: ORIGIN, outcome: "done", reason: "signing in to the test site" });
    let lines = s.vault_activity_list(10).unwrap();
    let text = lines.iter().map(|l| format!("{} {} {} {}", l.action, l.target, l.outcome, l.reason)).collect::<Vec<_>>().join("\n");
    assert!(text.contains(USED) && text.contains(ORIGIN), "{text}");
    assert!(!text.contains(PKCS8) && !text.contains("Y3JlZC1pZA=="));
}

#[test]
fn no_agent_replaces_or_clears_a_passkeys_key_by_any_door() {
    let s = store();
    let id = add(&s, "personal", &[]);
    let row = s.vault_get(&id).unwrap().unwrap();
    let refused = super::super::linked::takes_no_value(&row, "capture into a new entry").expect("a passkey takes no value from an agent");
    assert!(refused.contains("fixed when the browser makes it"), "{refused}");
    let change = |parts: &[(&str, &str)], clear: &[&str]| super::super::EntryChange {
        id: id.clone(),
        label: row.label.clone(),
        fields: fields_of(&row),
        tags: vec![],
        parts: Parts(parts.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()),
        clear: clear.iter().map(|c| c.to_string()).collect(),
    };
    let set = super::super::update_as(&s, change(&[(KEY, "bm90IGEga2V5")], &[]), "agent-x", "replacing it", None).err().unwrap_or_default();
    assert!(set.contains("fixed when the browser makes it"), "{set}");
    let cleared = super::super::update_as(&s, change(&[], &[KEY]), "agent-x", "clearing it", None).err().unwrap_or_default();
    assert!(cleared.contains("fixed when the browser makes it"), "{cleared}");
    assert_eq!(load(&s, &id).unwrap().body["privateKey"], PKCS8, "the key is as it was");
}

#[test]
fn a_passkeys_key_is_shown_to_and_copied_by_no_one_not_even_the_person() {
    let s = store();
    let id = add(&s, "personal", &[]);
    for action in ["revealed", "copied"] {
        let why = super::super::reveal_confirmed(&s, &id, KEY, action).err().unwrap_or_default();
        assert!(why.contains("shown to no one"), "{action}: {why}");
    }
    assert!(super::super::record_copy(&s, &id, KEY, true).is_err(), "no copy is ever recorded for a key nobody can copy");
    assert_eq!(load(&s, &id).unwrap().body["privateKey"], PKCS8, "the key is as it was");
}

#[test]
fn a_passkey_is_used_wherever_its_relying_party_fits_and_nowhere_else() {
    let s = store();
    let id = add(&s, "personal", &[]);
    let at = |origin: &str| {
        let req = UseRequest { agent: "pk-place".into(), entry_id: id.clone(), origin: origin.into(), passkey: true, agent_reason: "signing in to read a report".into(), ..Default::default() };
        decide(&s, &req, NOW)
    };
    assert_eq!(at("https://www.example.test"), Verdict::Go);
    assert_eq!(at("https://example.org"), Verdict::WrongPlace);
}

#[test]
fn a_passkey_made_for_another_relying_party_than_the_page_is_not_kept() {
    let s = store();
    let w = Where { origin: "https://shop.example.org", profile: "personal", login_label: "Shop sign-in", login_user: "pat" };
    let why = save_registered(&s, "agent-x", "registering on the shop's test account", &w, &registered()).unwrap_err();
    assert!(why.contains("was not kept"), "{why}");
    assert!(s.vault_list().unwrap().is_empty());
}

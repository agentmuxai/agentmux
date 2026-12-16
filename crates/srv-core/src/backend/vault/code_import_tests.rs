// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::vault::{activity, create, NewEntry};
use base64::Engine;

/// The RFC 6238 seed, as an authenticator shows it.
const SEED32: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
const SEED: &[u8] = b"12345678901234567890";

fn store() -> Store {
    seal::use_test_key();
    let s = Store::open_in_memory().unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    s
}

fn login(s: &Store, label: &str, tags: &[&str], site: &str, user: &str) -> String {
    create(
        s,
        NewEntry {
            kind: "login".into(),
            label: label.into(),
            fields: [("site", site), ("username", user)].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            parts: Parts([("password".to_string(), "correct horse battery".to_string())].into()),
        },
    )
    .unwrap()
}

fn field(num: u64, wire: u64, body: &[u8]) -> Vec<u8> {
    let mut out = vec![((num << 3) | wire) as u8];
    if wire == 2 {
        out.push(body.len() as u8);
    }
    out.extend_from_slice(body);
    out
}

/// One account of a Google Authenticator export, as protobuf.
fn account(secret: &[u8], name: &str, issuer: &str, algorithm: u8, digits: u8, kind: u8) -> Vec<u8> {
    let mut p = field(1, 2, secret);
    p.extend(field(2, 2, name.as_bytes()));
    p.extend(field(3, 2, issuer.as_bytes()));
    p.extend(field(4, 0, &[algorithm]));
    p.extend(field(5, 0, &[digits]));
    p.extend(field(6, 0, &[kind]));
    field(1, 2, &p)
}

/// The link a QR code of the export holds.
fn export(accounts: &[Vec<u8>]) -> String {
    let payload: Vec<u8> = accounts.concat();
    let b64 = base64::engine::general_purpose::STANDARD.encode(payload);
    format!("otpauth-migration://offline?data={}", escape(&b64))
}

fn code_of(s: &Store, entry: &str) -> String {
    let row = s.vault_get(entry).unwrap().unwrap();
    let part = super::super::value_for_fill(s, entry, row.created_at, "totp").unwrap();
    totp::Totp::parse(&part).unwrap().code_at(59).unwrap().to_string()
}

#[test]
fn an_export_of_several_accounts_is_listed_without_a_key_and_the_picked_ones_are_attached() {
    let s = store();
    let github = login(&s, "GitHub", &[], "https://github.com", "alex@example.com");
    let other = login(&s, "Other", &[], "https://other.example.com", "someone");
    let link = export(&[
        account(SEED, "GitHub:alex@example.com", "GitHub", 1, 1, 2),
        account(b"abcdefghijklmnopqrst", "someone", "Elsewhere", 2, 2, 2),
        account(b"counter", "Counter:me", "Counter", 1, 1, 1),
        account(b"md5md5md5md5md5md5md5", "Old", "Old", 4, 1, 2),
    ]);
    let found = inspect(&s, &[link]).unwrap();
    assert_eq!(found.accounts.len(), 4);
    let a = &found.accounts[0];
    assert_eq!((a.issuer.as_str(), a.account.as_str(), a.suggested.as_str()), ("GitHub", "alex@example.com", github.as_str()), "the issuer is not repeated in the account");
    assert!(found.accounts[1].matches.iter().any(|m| m.entry == other), "the user name fits");
    assert_eq!(found.accounts[1].suggested, "", "a user name alone is not a clear fit when the issuer is named");
    assert!(found.accounts[2].skipped.contains("HOTP") && found.accounts[3].skipped.contains("MD5"));
    let shown = serde_json::to_string(&found).unwrap();
    assert!(!shown.contains(SEED32) && !shown.contains("secret"), "no key is shown: {shown}");

    let done = commit(&s, &found.token, &[Pick { id: "a0".into(), entry: github.clone() }, Pick { id: "a1".into(), entry: other.clone() }]).unwrap();
    assert_eq!((done.added.len(), done.refused.len()), (2, 0));
    assert_eq!(code_of(&s, &github), "287082", "the RFC's code for the seed at 59 seconds");
    assert!(code_of(&s, &other).len() == 8, "the second account asked for eight digits");
    let lines = activity(&s, 50).unwrap();
    assert!(lines.iter().any(|r| r.entry_id == github && r.actor == PERSON && r.action == ADDED), "{lines:?}");
    assert!(!serde_json::to_string(&lines).unwrap().contains(SEED32), "history keeps no key");
    assert!(commit(&s, &found.token, &[]).is_err(), "the token is spent once every account is added or left");
}

#[test]
fn a_link_a_bare_key_and_a_repeat_are_each_one_account() {
    let s = store();
    let link = format!("otpauth://totp/Example%3Aalex%40example.com?secret={SEED32}&issuer=Example");
    let spaced = "gezd gnbv gy3t qojq gezd gnbv gy3t qojq";
    let found = inspect(&s, &[link.clone(), link.clone(), spaced.to_string()]).unwrap();
    assert_eq!(found.accounts.len(), 2, "the same link twice is one");
    assert_eq!((found.accounts[0].issuer.as_str(), found.accounts[0].account.as_str()), ("Example", "alex@example.com"));
    assert_eq!((found.accounts[1].issuer.as_str(), found.accounts[1].account.as_str()), ("", ""), "a bare key has no name");
}

#[test]
fn text_that_holds_no_key_is_refused_without_echoing_it() {
    let s = store();
    for bad in ["", "   ", "not base32 !", "otpauth://hotp/x?secret=GEZDGNBV&counter=1", "otpauth-migration://offline?data=%%%", "otpauth-migration://offline?data=AAAA", "https://example.com"] {
        let err = inspect(&s, &[bad.to_string()]).unwrap_err();
        assert!(!err.is_empty() && (bad.trim().is_empty() || !err.contains(bad)), "{err}");
    }
}

#[test]
fn a_master_login_a_note_and_a_missing_login_take_no_key_and_the_rest_stay_for_another_try() {
    let s = store();
    let master = login(&s, "Master", &["Master"], "https://example.com", "me");
    let fine = login(&s, "Fine", &[], "https://example.com", "me2");
    let link = export(&[account(SEED, "me", "Example", 1, 1, 2), account(b"abcdefghijklmnopqrst", "me2", "Example", 1, 1, 2)]);
    let found = inspect(&s, &[link]).unwrap();
    assert!(found.accounts[0].matches.iter().any(|m| m.entry == master && m.master));
    let done = commit(&s, &found.token, &[Pick { id: "a0".into(), entry: master.clone() }, Pick { id: "a1".into(), entry: fine.clone() }, Pick { id: "a9".into(), entry: fine.clone() }]).unwrap();
    assert_eq!(done.added.len(), 1);
    assert_eq!(done.refused.len(), 2);
    assert_eq!(done.refused[0].why, MASTER_WHY);
    assert!(s.vault_get(&master).unwrap().is_some());
    assert!(super::super::value_for_fill(&s, &master, s.vault_get(&master).unwrap().unwrap().created_at, "totp").is_err(), "nothing was kept on the master login");
    let again = commit(&s, &found.token, &[Pick { id: "a0".into(), entry: "no-such-login".into() }]).unwrap();
    assert_eq!(again.refused.len(), 1, "the account not added is still waiting");
    cancel(&found.token);
    assert!(commit(&s, &found.token, &[]).is_err(), "a cancelled batch is forgotten");
}

#[test]
fn two_accounts_sent_to_one_login_keep_the_first_and_the_second_is_refused() {
    let s = store();
    let id = login(&s, "Example", &[], "https://example.com", "me");
    let link = export(&[account(SEED, "me", "Example", 1, 1, 2), account(b"abcdefghijklmnopqrst", "me", "Example", 1, 1, 2)]);
    let found = inspect(&s, &[link]).unwrap();
    let done = commit(&s, &found.token, &[Pick { id: "a0".into(), entry: id.clone() }, Pick { id: "a1".into(), entry: id.clone() }]).unwrap();
    assert_eq!((done.added.len(), done.refused.len()), (1, 1));
    assert!(done.refused[0].why.contains("same login"));
    assert_eq!(code_of(&s, &id), "287082", "the first key stays");
}

#[test]
fn a_login_that_held_a_key_says_it_was_replaced() {
    let s = store();
    let id = login(&s, "Example", &[], "https://example.com", "me");
    let first = inspect(&s, &[SEED32.to_string()]).unwrap();
    assert!(!commit(&s, &first.token, &[Pick { id: "a0".into(), entry: id.clone() }]).unwrap().added[0].replaced);
    let second = inspect(&s, &[SEED32.to_string()]).unwrap();
    assert!(second.accounts[0].matches.is_empty(), "a bare key names nothing to match");
    assert!(commit(&s, &second.token, &[Pick { id: "a0".into(), entry: id }]).unwrap().added[0].replaced);
}

#[test]
fn a_different_key_put_on_a_login_keeps_the_one_it_replaces_for_seven_days() {
    let s = store();
    let id = login(&s, "Example", &[], "https://example.com", "me");
    let first = inspect(&s, &[SEED32.to_string()]).unwrap();
    commit(&s, &first.token, &[Pick { id: "a0".into(), entry: id.clone() }]).unwrap();
    assert!(crate::backend::vault::versions::list(&s, &id).unwrap().is_empty(), "a first key replaces nothing");
    let before = code_of(&s, &id);

    let other = inspect(&s, &["JBSWY3DPEHPK3PXP".to_string()]).unwrap();
    assert!(commit(&s, &other.token, &[Pick { id: "a0".into(), entry: id.clone() }]).unwrap().added[0].replaced);
    assert_ne!(code_of(&s, &id), before, "the new key is the one in use");
    let kept = crate::backend::vault::versions::list(&s, &id).unwrap();
    assert_eq!(kept.len(), 1, "the earlier key is kept as a version");
    assert_eq!((kept[0].state.as_str(), kept[0].how.as_str()), (crate::backend::vault::versions::PREVIOUS, "replaced"));
}

#[test]
fn the_same_key_again_makes_no_version() {
    let s = store();
    let id = login(&s, "Example", &[], "https://example.com", "me");
    for _ in 0..2 {
        let found = inspect(&s, &[SEED32.to_string()]).unwrap();
        commit(&s, &found.token, &[Pick { id: "a0".into(), entry: id.clone() }]).unwrap();
    }
    assert!(crate::backend::vault::versions::list(&s, &id).unwrap().is_empty(), "nothing was replaced, so nothing is kept");
}

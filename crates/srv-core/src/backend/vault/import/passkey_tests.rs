// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! The passkeys other managers export: Bitwarden's `fido2Credentials`, KeePassXC's `KPEX_PASSKEY_*` attributes and its `.passkey`
//! file, how they are spelled, what is refused, and that an imported passkey is the entry a registered one is. Every key, id and
//! name here is made up, for these tests only.

use base64::Engine;
use keepass::config::{DatabaseConfig, KdfConfig};
use keepass::db::Value;
use keepass::{Database, DatabaseKey};
use serde_json::json;

use super::passkey::*;
use super::{read, ReadError, Source};
use crate::backend::vault::{passkeys, signins};

/// A made-up ES256 key (PKCS#8, standard base64).
const PKCS8: &str = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQg/QT0sJX5NPfZLq5080jwAupUw4Yp9ZiWgSa/ehiayAqhRANCAATt9JnOtJEorNcm8T3xzh7SZmJEnSWvRpaymbkKg/2IR04j9x7AkM1DlRYw5Pmr9PFkBzzIzlQDOdBtzpik/f9h";
/// The raw bytes `CRED_STD` spells.
const CRED_STD: &str = "Y3JlZC1pZC0wMDAx";

/// The same key as base64url without padding, the way Bitwarden writes it.
fn url_safe(std: &str) -> String {
    std.trim_end_matches('=').replace('+', "-").replace('/', "_")
}

fn pem(std: &str) -> String {
    let lines: Vec<&str> = std.as_bytes().chunks(64).map(|c| std::str::from_utf8(c).unwrap()).collect();
    format!("{PEM_PKCS8_BEGIN}\n{}\n{PEM_PKCS8_END}\n", lines.join("\n"))
}

fn foreign<'a>(key: &'a str) -> Foreign<'a> {
    Foreign {
        label: "Example",
        rp_id: "Example.Test",
        url: "",
        credential_id: CRED_STD,
        user_handle: "dXNlci0x",
        private_key: key,
        user_name: "pat@example.test",
        display_name: "Pat",
        counter: 3,
        discoverable: true,
    }
}

#[test]
fn a_passkey_comes_in_as_the_entry_a_registered_one_is_in_the_vaults_own_spelling() {
    let urlsafe_key = url_safe(PKCS8);
    let made = incoming(&Foreign { credential_id: "Y3JlZC1pZC0wMDAx", ..foreign(&urlsafe_key) }).unwrap();
    assert_eq!((made.kind.as_str(), made.label.as_str()), ("passkey", "Example passkey"));
    assert_eq!(made.parts.get(passkeys::KEY).map(String::as_str), Some(PKCS8), "the key is standard base64 of the same bytes");
    let f = &made.fields;
    assert_eq!(f[passkeys::RP_ID], "example.test");
    assert_eq!(f[signins::SITE], "https://example.test");
    assert_eq!(f[passkeys::CREDENTIAL_ID], CRED_STD);
    assert_eq!((f[signins::USERNAME].as_str(), f[passkeys::SIGN_COUNT].as_str(), f[passkeys::RESIDENT].as_str()), ("pat@example.test", "3", "1"));
    assert_eq!((f[passkeys::BACKUP_ELIGIBLE].as_str(), f[passkeys::BACKUP_STATE].as_str()), ("1", "1"), "a synced passkey is a backed-up one");
    assert!(passkeys::check_incoming(&made.fields, &crate::backend::vault::seal::Parts(made.parts.clone())).is_ok());
}

#[test]
fn a_credential_id_may_be_a_uuid_and_a_key_a_pem() {
    let id = "00112233-4455-6677-8899-aabbccddeeff";
    let key = pem(PKCS8);
    let made = incoming(&Foreign { credential_id: id, ..foreign(&key) }).unwrap();
    let want = base64::engine::general_purpose::STANDARD.encode([0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff]);
    assert_eq!(made.fields[passkeys::CREDENTIAL_ID], want);
    assert_eq!(made.parts[passkeys::KEY], PKCS8);
}

#[test]
fn a_key_that_is_not_es256_a_wrong_pem_or_a_missing_part_is_refused_with_the_reason() {
    let sec1 = format!("{PEM_SEC1_BEGIN}\nAAAA\n{PEM_SEC1_END}\n");
    assert!(incoming(&foreign(&sec1)).unwrap_err().contains("PKCS#8"));
    // An Ed25519 key, as PKCS#8: another curve.
    let ed25519 = base64::engine::general_purpose::STANDARD.encode([0x30u8; 48]);
    assert!(incoming(&foreign(&ed25519)).unwrap_err().contains("not ES256"));
    assert!(incoming(&foreign("not a key !")).unwrap_err().contains("could not be read"));
    assert!(incoming(&Foreign { rp_id: " ", ..foreign(PKCS8) }).unwrap_err().contains("relying party"));
    assert!(incoming(&Foreign { credential_id: "no base64!", ..foreign(PKCS8) }).unwrap_err().contains("credential id"));
    assert!(incoming(&Foreign { user_handle: "no base64!", ..foreign(PKCS8) }).unwrap_err().contains("user handle"));
}

#[test]
fn the_site_is_the_page_the_manager_kept_when_it_fits_the_relying_party_and_the_relying_partys_own_site_when_not() {
    let site = |url: &str| incoming(&Foreign { url, ..foreign(PKCS8) }).unwrap().fields[signins::SITE].clone();
    assert_eq!(site("https://accounts.example.test/login?x=1"), "https://accounts.example.test");
    assert_eq!(site("https://evil.example/"), "https://example.test", "another site's page is not where it is offered");
    assert_eq!(site("http://accounts.example.test/"), "https://example.test", "only an https page");
    assert_eq!(site(""), "https://example.test");
}

fn bitwarden(items: serde_json::Value) -> String {
    json!({ "encrypted": false, "folders": [{ "id": "f1", "name": "Work" }], "items": items }).to_string()
}

#[test]
fn a_bitwarden_login_that_is_only_a_passkey_comes_in_and_one_with_a_password_brings_both() {
    let key = url_safe(PKCS8);
    let credential = json!({
        "credentialId": "00112233-4455-6677-8899-aabbccddeeff", "keyType": "public-key", "keyAlgorithm": "ECDSA", "keyCurve": "P-256",
        "keyValue": key, "rpId": "example.test", "rpName": "Example", "userHandle": "dXNlci0x", "userName": "pat@example.test",
        "userDisplayName": "Pat", "counter": "7", "discoverable": "true", "creationDate": "2026-01-01T00:00:00.000Z"
    });
    let text = bitwarden(json!([
        { "type": 1, "name": "Only a passkey", "folderId": "f1", "login": { "username": "pat@example.test", "password": null, "uris": [{ "uri": "https://accounts.example.test/" }], "fido2Credentials": [credential.clone()] } },
        { "type": 1, "name": "Both", "login": { "username": "sam", "password": "made-up-pw", "fido2Credentials": [credential.clone()] } },
        { "type": 1, "name": "No password and no passkey", "login": { "username": "x", "password": null } },
    ]));
    let imported = match read(text.as_bytes(), "bitwarden.json", None) {
        Ok(i) => i,
        Err(ReadError::Other(why)) => panic!("{why}"),
        Err(_) => panic!("unexpected"),
    };
    assert_eq!(imported.source, Source::Bitwarden);
    let kinds: Vec<(&str, &str)> = imported.entries.iter().map(|e| (e.kind.as_str(), e.label.as_str())).collect();
    assert_eq!(kinds, [("passkey", "Only a passkey passkey"), ("passkey", "Both passkey"), ("login", "Both")]);
    let first = &imported.entries[0];
    assert_eq!(first.fields[signins::SITE], "https://accounts.example.test");
    assert_eq!(first.fields[passkeys::SIGN_COUNT], "7");
    assert_eq!(first.parts[passkeys::KEY], PKCS8);
    assert_eq!(first.tags, vec!["Work".to_string()]);
    assert_eq!(imported.skipped.len(), 1, "{:?}", imported.skipped);
    assert!(imported.skipped[0].1.contains("no password"), "{:?}", imported.skipped);
}

#[test]
fn a_bitwarden_passkey_of_another_key_type_is_listed_as_skipped_and_its_key_is_not_kept() {
    let text = bitwarden(json!([{ "type": 1, "name": "Old", "login": { "username": "a", "password": "pw",
        "fido2Credentials": [{ "credentialId": "AAAA", "keyAlgorithm": "RSA", "keyCurve": "", "keyValue": "AAAA", "rpId": "example.test" }] } }]));
    let imported = read(text.as_bytes(), "bitwarden.json", None).ok().unwrap();
    assert_eq!(imported.entries.iter().filter(|e| e.kind == "passkey").count(), 0);
    let skipped = imported.skipped.iter().find(|(l, _)| l == "Old (passkey)").expect("listed");
    assert!(skipped.1.contains("not ES256"), "{skipped:?}");
    assert!(imported.entries.iter().all(|e| !e.parts.values().any(|v| v.contains("AAAA"))), "no key goes into another entry");
}

fn passkey_file(key: &str) -> String {
    json!({
        "relyingParty": "example.test", "url": "https://example.test/login", "username": "pat@example.test",
        "credentialId": url_safe(CRED_STD), "userHandle": "dXNlci0x", "privateKey": key
    })
    .to_string()
}

#[test]
fn a_keepassxc_passkey_file_is_one_passkey_and_a_plaintext_file() {
    let text = passkey_file(&pem(PKCS8));
    assert!(looks_like_file(&text));
    let imported = read(text.as_bytes(), "example.passkey", None).ok().unwrap();
    assert_eq!(imported.source, Source::PasskeyFile);
    assert!(imported.plaintext, "the file holds the key unencrypted: the person is offered to delete it");
    assert_eq!(imported.entries.len(), 1);
    assert_eq!(imported.entries[0].parts[passkeys::KEY], PKCS8);
    assert_eq!(imported.entries[0].fields[passkeys::CREDENTIAL_ID], CRED_STD);
    let bad = passkey_file(&format!("{PEM_PKCS8_BEGIN}\nAAAA\n{PEM_PKCS8_END}\n"));
    let imported = read(bad.as_bytes(), "bad.passkey", None).ok().unwrap();
    assert!(imported.entries.is_empty());
    assert_eq!(imported.skipped.len(), 1);
    assert!(!looks_like_file(&json!({ "relyingParty": "x" }).to_string()));
}

fn database_with_a_passkey(key: &str) -> Vec<u8> {
    let mut config = DatabaseConfig::default();
    config.kdf_config = KdfConfig::Aes { rounds: 100 };
    let mut db = Database::with_config(config);
    {
        let mut root = db.root_mut();
        root.add_entry().edit(|e| {
            e.set_unprotected("Title", "Example account");
            e.set_unprotected("UserName", "pat@example.test");
            e.set_unprotected("URL", "https://example.test/login");
            e.set_protected("Password", "made-up-pw");
            e.set_unprotected("KPEX_PASSKEY_CREDENTIAL_ID", &url_safe(CRED_STD));
            e.set("KPEX_PASSKEY_PRIVATE_KEY_PEM", Value::protected(key));
            e.set_unprotected("KPEX_PASSKEY_RELYING_PARTY", "example.test");
            e.set_unprotected("KPEX_PASSKEY_USERNAME", "pat@example.test");
            e.set_unprotected("KPEX_PASSKEY_USER_HANDLE", "dXNlci0x");
        });
    }
    let mut out = Vec::new();
    db.save(&mut out, DatabaseKey::new().with_password("made-up-pass")).unwrap();
    out
}

#[test]
fn a_keepassxc_entry_with_a_passkey_gives_the_login_and_the_passkey_and_keeps_the_key_out_of_the_note() {
    let bytes = database_with_a_passkey(&pem(PKCS8));
    let imported = read_keepass(&bytes);
    let kinds: Vec<&str> = imported.entries.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, ["passkey", "login"], "{:?}", imported.skipped);
    assert_eq!(imported.entries[0].parts[passkeys::KEY], PKCS8);
    assert!(imported.entries.iter().all(|e| e.kind != "note"), "its attributes are not copied into a note");
}

#[test]
fn a_keepassxc_passkey_that_cannot_be_kept_is_skipped_and_its_attributes_still_stay_out_of_a_note() {
    let bytes = database_with_a_passkey(&format!("{PEM_PKCS8_BEGIN}\nAAAA\n{PEM_PKCS8_END}\n"));
    let imported = read_keepass(&bytes);
    assert_eq!(imported.entries.iter().filter(|e| e.kind == "passkey").count(), 0);
    assert!(imported.skipped.iter().any(|(l, _)| l == "Example account (passkey)"), "{:?}", imported.skipped);
    assert!(imported.entries.iter().flat_map(|e| e.parts.values()).all(|v| !v.contains("KPEX_PASSKEY") && !v.contains(PEM_PKCS8_BEGIN)), "no key in a note");
}

fn read_keepass(bytes: &[u8]) -> super::Imported {
    match super::read_with(bytes, "passwords.kdbx", None, Some("made-up-pass")) {
        Ok(i) => i,
        Err(ReadError::Other(why)) => panic!("{why}"),
        Err(_) => panic!("the database should open"),
    }
}

#[test]
fn only_a_passkeys_own_attributes_are_named_by_the_reader() {
    assert!(is_keepass_attribute("KPEX_PASSKEY_PRIVATE_KEY_PEM"));
    assert!(!is_keepass_attribute("PIN"));
}

fn store() -> crate::backend::storage::store::Store {
    crate::backend::vault::seal::use_test_key();
    let s = crate::backend::storage::store::Store::open_in_memory().unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    s
}

#[test]
fn an_imported_passkey_is_kept_for_the_chosen_browser_profile_offered_there_and_a_second_import_finds_it_again() {
    use crate::backend::vault::transfer::{self, Duplicates};
    let s = store();
    let key = url_safe(PKCS8);
    let text = bitwarden(json!([
        { "type": 1, "name": "Only a passkey", "login": { "username": "pat@example.test", "password": null, "uris": [{ "uri": "https://accounts.example.test/" }],
          "fido2Credentials": [{ "credentialId": "00112233-4455-6677-8899-aabbccddeeff", "keyAlgorithm": "ECDSA", "keyCurve": "P-256", "keyValue": key,
              "rpId": "example.test", "userHandle": "dXNlci0x", "userName": "pat@example.test", "counter": "4", "discoverable": "true" }] } },
    ]));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bitwarden.json");
    std::fs::write(&path, text).unwrap();
    let preview = transfer::inspect(&s, &path, None).unwrap();
    assert_eq!((preview.total, preview.passkeys, preview.browser_signins, preview.duplicates), (1, 1, 0, 0), "{:?}", preview.skipped);
    let done = transfer::commit_for(&s, &preview.token, Duplicates::Skip, "personal", Some("personal")).unwrap();
    assert_eq!((done.added, done.replaced), (1, 0));
    let row = s.vault_list().unwrap().into_iter().find(|r| r.kind == passkeys::KIND).expect("the passkey is kept");
    assert_eq!(signins::fields_of(&row).get(signins::PROFILE).map(String::as_str), Some("personal"));
    // The tab of that profile, on that site, is offered it: it is the entry a registered one would be.
    let offers = passkeys::offered_for_agent(&s, "personal", "https://accounts.example.test", "agent-x").unwrap();
    assert_eq!(offers.len(), 1);
    assert!(passkeys::offered_for_agent(&s, "profile:other", "https://accounts.example.test", "agent-x").unwrap().is_empty(), "no other profile is offered it");
    // The same file again is the same passkey.
    let again = transfer::inspect(&s, &path, None).unwrap();
    assert_eq!((again.total, again.duplicates), (1, 1));
    transfer::cancel(&again.token);
}

#[test]
fn a_passkey_entry_in_a_vault_file_is_checked_like_any_other_and_one_with_no_es256_key_is_skipped() {
    use crate::backend::vault::transfer;
    let s = store();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("own.json");
    let own = json!({ "format": transfer::FORMAT, "version": transfer::VERSION, "entries": [
        { "kind": "passkey", "label": "Bad passkey", "fields": { "site": "https://example.test", "rp_id": "example.test", "credential_id": "Y3JlZA==" }, "parts": { "private_key": "AAAA" } },
    ] });
    std::fs::write(&path, own.to_string()).unwrap();
    let preview = transfer::inspect(&s, &path, None).unwrap();
    assert_eq!(preview.total, 0);
    assert!(preview.skipped.iter().any(|k| k.label == "Bad passkey" && k.reason.contains("not ES256")), "{:?}", preview.skipped);
    transfer::cancel(&preview.token);
}

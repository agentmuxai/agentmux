// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const SEED: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
const OTHER: &str = "MFRGGZDFMZTWQ2LKNNWG23TPOA";

fn names(found: &[Parsed]) -> Vec<(String, String, String)> {
    found.iter().map(|p| (p.issuer.clone(), p.account.clone(), p.skipped.clone())).collect()
}

fn code_of(p: &Parsed) -> String {
    totp::Totp::parse(&p.link).unwrap().code_at(59).unwrap().to_string()
}

#[test]
fn an_aegis_backup_gives_its_time_based_accounts_with_their_settings_and_lists_the_rest_as_skipped() {
    let backup = format!(
        r#"{{"version":1,"header":{{"slots":null,"params":null}},"db":{{"version":2,"entries":[
            {{"type":"totp","name":"me@example.test","issuer":"Example","info":{{"secret":"{SEED}","algo":"SHA256","digits":8,"period":45}}}},
            {{"type":"totp","name":"you","issuer":"","info":{{"secret":"{OTHER}"}}}},
            {{"type":"hotp","name":"counter","issuer":"Old","info":{{"secret":"{SEED}","counter":3}}}},
            {{"type":"steam","name":"game","issuer":"Steam","info":{{"secret":"{SEED}"}}}},
            {{"type":"totp","name":"odd","issuer":"Odd","info":{{"secret":"{SEED}","digits":4}}}},
            {{"type":"totp","name":"broken","issuer":"Broken","info":{{"secret":"not base32 !"}}}}
        ]}}}}"#
    );
    let found = read(backup.as_bytes()).unwrap();
    let n = names(&found);
    assert_eq!(n[0], ("Example".into(), "me@example.test".into(), String::new()));
    assert_eq!(n[1], (String::new(), "you".into(), String::new()));
    assert!(n[2].2.contains("HOTP") && n[3].2.contains("Steam") && n[4].2.contains("digits") && n[5].2.contains("base32"), "{n:?}");
    let first = totp::Totp::parse(&found[0].link).unwrap();
    assert_eq!((first.period(), first.code_at(59).unwrap().len()), (45, 8), "the settings are kept");
    assert_eq!(code_of(&found[1]).len(), 6, "a missing algorithm, digits and period are the defaults");
    assert!(found[2..].iter().all(|p| p.link.is_empty()), "a skipped account holds no key");
}

#[test]
fn a_2fas_backup_gives_its_accounts_and_an_issuer_missing_from_the_otp_object_comes_from_the_service_name() {
    let backup = format!(
        r#"{{"services":[
            {{"name":"Example","secret":"{SEED}","otp":{{"account":"me","issuer":"Example Inc","digits":6,"period":30,"algorithm":"SHA1","tokenType":"TOTP"}}}},
            {{"name":"Named","secret":"{OTHER}","otp":{{"account":"you"}}}},
            {{"name":"Counted","secret":"{SEED}","otp":{{"account":"c","tokenType":"HOTP"}}}}
        ],"schemaVersion":4}}"#
    );
    let found = read(backup.as_bytes()).unwrap();
    let n = names(&found);
    assert_eq!(n[0], ("Example Inc".into(), "me".into(), String::new()));
    assert_eq!(n[1], ("Named".into(), "you".into(), String::new()));
    assert!(n[2].2.contains("HOTP"));
}

#[test]
fn a_password_protected_backup_is_the_persons_to_open_and_says_so_without_reading_it() {
    let aegis = r#"{"version":1,"header":{"slots":[{"type":1}],"params":{"nonce":"x"}},"db":"c2VjcmV0IGJsb2I="}"#;
    let twofas = r#"{"services":[],"servicesEncrypted":"c2VjcmV0IGJsb2I=","schemaVersion":4}"#;
    for file in [aegis, twofas] {
        assert_eq!(read(file.as_bytes()).unwrap_err(), PROTECTED);
    }
}

#[test]
fn text_files_give_links_separated_by_lines_or_commas_and_a_google_export_link_where_it_stands() {
    let lines = format!("otpauth://totp/Example:me?secret={SEED}&issuer=Example\notpauth://totp/Other:you?secret={OTHER}\n");
    assert_eq!(names(&read(lines.as_bytes()).unwrap()).len(), 2);
    let commas = format!("\u{feff}otpauth://totp/Example:me?secret={SEED}&issuer=Example,otpauth://totp/Other:you?secret={OTHER}");
    assert_eq!(names(&read(commas.as_bytes()).unwrap()).len(), 2);
    let twice = format!("otpauth://totp/a?secret={SEED}\notpauth://totp/a?secret={SEED}");
    assert_eq!(read(twice.as_bytes()).unwrap().len(), 1, "the same key twice is one account");
    let bare = read(SEED.as_bytes()).unwrap();
    assert_eq!(bare.len(), 1, "a bare key is one account");
}

#[test]
fn a_picture_with_qr_codes_gives_their_accounts() {
    let found = read(include_bytes!("qr_fixtures/qr_two.png")).unwrap();
    assert_eq!(names(&found), [("Example".into(), "me@example.test".into(), String::new()), ("Other".into(), "you@example.test".into(), String::new())]);
    assert_eq!(totp::Totp::parse(&found[0].link).unwrap().period(), 45);
}

#[test]
fn what_is_not_a_key_file_is_refused_and_no_refusal_carries_a_key() {
    let bad: [&[u8]; 6] = [b"", b"{}", b"{\"version\":1}", b"[1,2,3]", b"hello, world!", &[0xff, 0xfe, 0x00]];
    for file in bad {
        let err = read(file).unwrap_err();
        assert!(!err.contains(SEED), "{err}");
    }
    let broken = format!(r#"{{"db":{{"entries":[{{"type":"totp","name":"x","info":{{"secret":"{SEED}"}}"#);
    let err = read(broken.as_bytes()).unwrap_err();
    assert!(!err.contains(SEED), "{err}");
    let big = vec![b'a'; MOST_TEXT + 1];
    assert!(read(&big).unwrap_err().contains("KB"));
}

#[test]
fn a_file_of_more_than_the_most_accounts_is_refused() {
    let entries: Vec<String> = (0..=MOST_ACCOUNTS).map(|i| format!(r#"{{"type":"totp","name":"n{i}","issuer":"I","info":{{"secret":"{SEED}"}}}}"#)).collect();
    let backup = format!(r#"{{"db":{{"entries":[{}]}}}}"#, entries.join(","));
    assert!(read(backup.as_bytes()).unwrap_err().contains("at most"));
}

const PROTECTED_AEGIS: &str = include_str!("code_fixtures/aegis_encrypted.json");
const PROTECTED_2FAS: &str = include_str!("code_fixtures/twofas_encrypted.json");
const BACKUP_PASSWORD: &str = "correct horse test";

#[test]
fn a_protected_backup_is_refused_to_an_agent_and_opened_for_the_person_with_the_password_they_type() {
    for backup in [PROTECTED_AEGIS, PROTECTED_2FAS] {
        assert_eq!(read(backup.as_bytes()).unwrap_err(), PROTECTED, "a file an agent brings has no password");
        assert_eq!(read_texts(&[backup.to_string()], None).unwrap_err(), PROTECTED);
        assert_eq!(read_texts(&[backup.to_string()], Some("not the password")).unwrap_err(), code_backup::WRONG);
    }
    let aegis = read_texts(&[PROTECTED_AEGIS.to_string()], Some(BACKUP_PASSWORD)).unwrap();
    let n = names(&aegis);
    assert_eq!((n[0].0.as_str(), n[0].1.as_str(), n[0].2.as_str()), ("Example", "alex@example.com", ""));
    assert!(n[1].2.contains("HOTP"), "{n:?}");
    assert_eq!(code_of(&aegis[0]).len(), 6);
    let twofas = read_texts(&[PROTECTED_2FAS.to_string()], Some(BACKUP_PASSWORD)).unwrap();
    let n = names(&twofas);
    assert_eq!((n[0].0.as_str(), n[0].1.as_str(), n[0].2.as_str()), ("Other", "you@example.test", ""));
    assert!(n[1].2.contains("HOTP"), "{n:?}");
}

#[test]
fn what_the_pane_gives_is_read_together_backups_links_with_commas_and_a_pasted_key() {
    let links = format!("otpauth://totp/A:a?secret={SEED},otpauth://totp/B:b?secret={OTHER}");
    let found = read_texts(&[PROTECTED_2FAS.to_string(), links, SEED.to_string()], Some(BACKUP_PASSWORD)).unwrap();
    let live: Vec<_> = found.iter().filter(|p| p.skipped.is_empty()).collect();
    assert!(live.len() >= 3, "{}", live.len());
    assert!(read_texts(&["   ".to_string()], None).is_err());
    assert!(read_texts(&["{ not json".to_string()], None).unwrap_err().contains("JSON"));
    assert!(read_texts(&[format!("{{\"unrelated\": \"{SEED}\"}}")], None).unwrap_err().contains("not an Aegis or 2FAS"));
}

#[test]
fn a_picture_with_a_code_that_cannot_be_read_lists_it_as_skipped() {
    let found = read(include_bytes!("qr_fixtures/qr_one_unreadable.png")).unwrap();
    assert_eq!(names(&found), [("Example".into(), "me@example.test".into(), String::new()), (String::new(), String::new(), UNREAD_CODE.into())]);
}

#[test]
fn what_a_text_file_holds_besides_its_links_is_listed_and_not_dropped() {
    let mixed = format!("otpauth://totp/A:a?secret={SEED}\n{OTHER}\n");
    let found = read(mixed.as_bytes()).unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(found[1].skipped, OTHER_TEXT);
    assert!(found[1].link.is_empty() && !found[1].account.contains(OTHER), "the text itself is not repeated");
}

#[test]
fn several_bare_keys_in_one_file_are_refused_and_not_read_as_one() {
    for file in [format!("{SEED}\n{OTHER}\n"), format!("{SEED},{OTHER}")] {
        let err = read(file.as_bytes()).unwrap_err();
        assert!(err == SEVERAL_LINES && !err.contains(SEED), "{err}");
    }
    assert_eq!(read(format!("{SEED}\n\n").as_bytes()).unwrap().len(), 1, "one key and blank lines is one key");
}

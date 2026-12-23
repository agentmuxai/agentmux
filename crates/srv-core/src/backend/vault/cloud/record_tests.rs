// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! One record of a cloud copy, and how many a part holds. Every value is invented.

use std::collections::BTreeMap;

use super::*;
use crate::backend::vault::cloud::part::{self, TooLarge};
use crate::backend::vault::sync_record::EntryBody;

const VAULT: &str = "vault-a";
const ID: &str = "e_0000000000000001";

fn key() -> Key {
    Zeroizing::new([9u8; 32])
}

fn secret() -> IdSecret {
    IdSecret::derive(&[7u8; 32], VAULT)
}

fn sealed(id: &str, body: &[u8]) -> (Sealed, RecordHeader) {
    let (version, base) = (Version::new(1_800_000_000_000, 2, "machine-a"), Version::new(1_700_000_000_000, 0, "machine-b"));
    let content = if body.is_empty() { Content::Tombstone } else { Content::Body(body) };
    let sealed = seal(&key(), &secret(), VAULT, 1, &Plain { id, version: &version, base: Some(&base), content }).unwrap();
    let header = RecordHeader {
        record_id: sealed.record_id.clone(),
        version: version.text(),
        base: Some(base.text()),
        origin: "origin".into(),
        seq: 1,
        epoch: 1,
        tombstone: body.is_empty(),
        size: sealed.sealed.len() as u64,
        part: 0,
    };
    (sealed, header)
}

fn opens(collection: &str, header: &RecordHeader, bytes: &[u8]) -> bool {
    open(&key(), &secret(), collection, header, bytes).is_ok()
}

#[test]
fn a_record_opens_where_it_was_sealed_for() {
    for body in [b"{\"a\":1}".to_vec(), Vec::new()] {
        let (record, header) = sealed(ID, &body);
        assert_eq!(header.record_id, secret().outer(ID));
        let got = open(&key(), &secret(), VAULT, &header, &record.sealed).ok().expect("it opens");
        assert_eq!((got.id.as_str(), got.body.as_slice()), (ID, body.as_slice()));
    }
}

#[test]
fn an_empty_body_is_not_sealed_as_a_deletion() {
    let version = Version::new(1_800_000_000_000, 2, "machine-a");
    let empty = Plain { id: ID, version: &version, base: None, content: Content::Body(&[]) };
    assert!(seal(&key(), &secret(), VAULT, 1, &empty).is_err());
}

#[test]
fn a_record_does_not_open_anywhere_else() {
    let (record, header) = sealed(ID, b"body");
    assert!(opens(VAULT, &header, &record.sealed));
    assert!(!opens("vault-b", &header, &record.sealed));
    let changed: [&dyn Fn(&mut RecordHeader); 7] = [
        &|h: &mut RecordHeader| h.record_id = secret().outer("e_0000000000000002"),
        &|h: &mut RecordHeader| h.version = "1800000000001.2.machine-a".into(),
        &|h: &mut RecordHeader| h.version = "01800000000000.2.machine-a".into(),
        &|h: &mut RecordHeader| h.base = None,
        &|h: &mut RecordHeader| h.epoch = 2,
        &|h: &mut RecordHeader| h.tombstone = true,
        &|h: &mut RecordHeader| h.size += 1,
    ];
    for (n, change) in changed.iter().enumerate() {
        let mut other = header.clone();
        change(&mut other);
        assert!(!opens(VAULT, &other, &record.sealed), "change {n}");
    }
    assert!(open(&Zeroizing::new([8u8; 32]), &secret(), VAULT, &header, &record.sealed).is_err(), "another key");
}

#[test]
fn a_record_sealed_for_a_machine_s_log_does_not_open_as_a_cloud_one() {
    let (_, mut header) = sealed(ID, b"body");
    let version = version(&header.version).unwrap();
    let place = Place { vault: VAULT, record: &header.record_id, version: &version, base: None, epoch: 1 };
    let lan = sync_seal::seal_raw(&key(), &place, &ids::inside(ID, b"body")).unwrap();
    header.base = None;
    header.size = lan.len() as u64;
    assert!(!opens(VAULT, &header, &lan));
}

/// The body of an entry as sync writes it.
fn entry(kind: &str, label: &str, fields: &[(&str, &str)], part: (&str, &str)) -> Vec<u8> {
    let body = EntryBody {
        kind: kind.into(),
        label: label.into(),
        fields: fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        tags: vec!["prod".into()],
        parts: BTreeMap::from([(part.0.to_string(), part.1.to_string())]),
        created_at: 1_800_000_000_000,
        updated_at: 1_800_000_000_000,
        link_ids: vec![ID.into()],
    };
    serde_json::to_vec(&body).unwrap()
}

/// How many records with `body` one part takes.
fn holds(body: &[u8]) -> usize {
    let records: Vec<(String, Vec<u8>)> = (0..400).map(|n| sealed(&format!("e_{n:016}"), body).0).map(|s| (s.record_id, s.sealed)).collect();
    let fits = |n: usize| part::pack(&records[..n].iter().map(|(id, bytes)| (id.as_str(), bytes.as_slice())).collect::<Vec<_>>());
    let most = (1..=records.len()).take_while(|n| fits(*n).is_ok()).last().unwrap_or(0);
    assert_eq!(fits(most + 1), Err(TooLarge::Part));
    most
}

#[test]
fn how_many_one_part_holds() {
    let key_entry = entry("api-key", "Invoice provider key", &[("service", "payments")], ("value", "sk_test_invented_000000000000000000000000000001"));
    let login = entry("login", "Example billing sign-in", &[("site", "https://billing.example.com"), ("username", "person@example.com")], ("password", "invented-password-0001"));
    assert_eq!((holds(&key_entry), holds(&login)), (112, 112), "an entry of usual size takes two steps");
    assert_eq!(holds(&[]), 212, "a deletion takes one");
}

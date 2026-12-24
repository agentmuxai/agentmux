// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The push that founds a cloud copy, read back the way another machine would. Every value is invented.

use super::*;

const VAULT: &str = "0123456789abcdef0123456789abcdef";
const SEED: [u8; 32] = [3u8; 32];
const FIRST: &str = "e_0000000000000001";
const GONE: &str = "e_0000000000000002";
const BODY: &[u8] = b"{\"value\":\"made-up-value\"}";

fn built(items: &[Item<'_>]) -> Result<Founding, NotBuilt> {
    founding(&Founder { collection: VAULT, seed: &SEED }, items)
}

fn version() -> Version {
    Version::new(1_800_000_000_000, 0, "machine-a")
}

fn item<'a>(id: &'a str, version: &'a Version, content: Content<'a>) -> Item<'a> {
    Item { id, version, base: None, seq: 1, content }
}

#[test]
fn another_reading_of_the_push_finds_every_record() {
    let version = version();
    let got = built(&[item(FIRST, &version, Content::Body(BODY)), item(GONE, &version, Content::Tombstone)]).ok().expect("it is built");
    let (head, list) = (&got.push.head, got.push.member_list.as_ref().unwrap());
    assert_eq!(chain::founding(VAULT, head, list), Ok(got.mark.clone()));
    assert_eq!((got.push.base_generation, got.mark.generation, got.mark.epoch), (0, 1, 1));
    assert_eq!(chain::headers_of(head, &got.push.records), Ok(()));

    let part = &got.push.parts[0];
    let bytes = decoded(&part.data);
    assert_eq!(chain::part_of(head, 0, &bytes), Ok(()));
    assert_eq!(head.parts[0].version_id, wire::part_version_id(VAULT, 0, 0, &part.sha256));

    let (key, secret) = keys::open_mine(list.members[0].sealed.as_deref().unwrap(), VAULT, 1, &SEED).expect("the founder opens its copy");
    let mut found: Vec<(String, Vec<u8>)> = part::unpack(&bytes, &got.push.records, 0)
        .expect("frames agree with headers")
        .into_iter()
        .map(|(header, sealed)| record::open(&key, &secret, VAULT, header, sealed).ok().expect("it opens"))
        .map(|opened| (opened.id, opened.body.to_vec()))
        .collect();
    found.sort();
    assert_eq!(found, vec![(FIRST.to_string(), BODY.to_vec()), (GONE.to_string(), Vec::new())]);
}

fn decoded(data: &str) -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(data).unwrap()
}

#[test]
fn nothing_readable_is_sent() {
    let version = version();
    let got = built(&[item(FIRST, &version, Content::Body(BODY))]).ok().expect("it is built");
    let mut sent = serde_json::to_string(&got.push).unwrap();
    sent.push_str(&String::from_utf8_lossy(&decoded(&got.push.parts[0].data)));
    for hidden in [FIRST, "made-up-value"] {
        assert!(!sent.contains(hidden), "{hidden}");
    }
}

#[test]
fn another_machine_cannot_open_the_founder_s_copy() {
    let got = built(&[]).ok().expect("it is built");
    let sealed = got.push.member_list.unwrap().members[0].sealed.clone().unwrap();
    assert!(keys::open_mine(&sealed, VAULT, 1, &SEED).is_some());
    assert!(keys::open_mine(&sealed, VAULT, 1, &[4u8; 32]).is_none(), "another machine");
    assert!(keys::open_mine(&sealed, "f".repeat(32).as_str(), 1, &SEED).is_none(), "another collection");
    assert!(keys::open_mine(&sealed, VAULT, 2, &SEED).is_none(), "another epoch");
}

#[test]
fn an_empty_vault_founds_and_reads_back() {
    let got = built(&[]).ok().expect("it is built");
    let (head, list) = (&got.push.head, got.push.member_list.as_ref().unwrap());
    assert_eq!(chain::founding(VAULT, head, list), Ok(got.mark.clone()));
    assert_eq!(chain::headers_of(head, &got.push.records), Ok(()));
    assert!(got.push.parts.is_empty() && head.parts.is_empty());
    assert_eq!(head.rec_count, 0);
    let (key, secret) = keys::open_mine(list.members[0].sealed.as_deref().unwrap(), VAULT, 1, &SEED).expect("it opens");
    assert_eq!(*key, *got.key);
    assert_eq!(secret.bytes(), IdSecret::derive(&got.key, VAULT).bytes());
}

#[test]
fn every_founding_makes_a_key_of_its_own() {
    let (one, two) = (built(&[]).ok().expect("it is built"), built(&[]).ok().expect("it is built"));
    assert_ne!(*one.key, *two.key);
}

#[test]
fn an_item_named_twice_is_refused() {
    let version = version();
    let twice = [item(FIRST, &version, Content::Body(BODY)), item(FIRST, &version, Content::Body(BODY))];
    assert_eq!(built(&twice).err(), Some(NotBuilt::Failed));
}

fn ids(count: usize) -> Vec<String> {
    (0..count).map(|n| format!("e_{n:016x}")).collect()
}

#[test]
fn a_vault_of_several_parts_reads_back() {
    let (version, ids, body) = (version(), ids(5), vec![b'x'; 40_000]);
    let items: Vec<Item<'_>> = ids.iter().map(|id| item(id, &version, Content::Body(&body))).collect();
    let got = built(&items).ok().expect("it is built");
    let (head, list) = (&got.push.head, got.push.member_list.as_ref().unwrap());
    assert_eq!(chain::headers_of(head, &got.push.records), Ok(()));
    assert_eq!((head.parts.len(), got.push.parts.len()), (5, 5), "one to a part at this size");
    assert!(head.well_formed());

    let (key, secret) = keys::open_mine(list.members[0].sealed.as_deref().unwrap(), VAULT, 1, &SEED).expect("it opens");
    let mut found = Vec::new();
    for (named, sent) in head.parts.iter().zip(&got.push.parts) {
        let bytes = decoded(&sent.data);
        assert_eq!(chain::part_of(head, named.n, &bytes), Ok(()));
        assert_eq!(named.version_id, wire::part_version_id(VAULT, 0, named.n, &sent.sha256));
        for (header, sealed) in part::unpack(&bytes, &got.push.records, named.n).expect("frames agree with headers") {
            found.push(record::open(&key, &secret, VAULT, header, sealed).ok().expect("it opens").id);
        }
    }
    found.sort();
    assert_eq!(found, ids);
}

#[test]
fn as_many_records_as_a_vault_may_have_fit_in_one_push() {
    let (version, ids, body) = (version(), ids(MAX_RECORDS), vec![b'x'; 300]);
    let items: Vec<Item<'_>> = ids.iter().map(|id| item(id, &version, Content::Body(&body))).collect();
    let got = built(&items).ok().expect("it is built");
    assert!(got.push.parts.len() > 1 && got.push.parts.len() <= part::MAX_PARTS);
    assert!(serde_json::to_vec(&got.push.posted()).unwrap().len() < 1_000_000, "a request the service takes");
}

#[test]
fn a_vault_that_does_not_fit_is_not_built_in_part() {
    let version = version();
    let body = vec![b'x'; part::MAX_PART_BYTES];
    assert_eq!(built(&[item(FIRST, &version, Content::Body(&body))]).err(), Some(NotBuilt::TooLarge(TooLarge::Part)));
    let (ids, body) = (ids(part::MAX_PARTS + 1), vec![b'x'; 40_000]);
    let items: Vec<Item<'_>> = ids.iter().map(|id| item(id, &version, Content::Body(&body))).collect();
    assert_eq!(built(&items).err(), Some(NotBuilt::TooLarge(TooLarge::Parts)));
}

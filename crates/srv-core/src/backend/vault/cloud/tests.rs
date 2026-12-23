// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The published vectors of the cloud Vault's encoding, and what is refused.

use serde_json::json;

use super::part::{self, TooLarge};
use super::request::{self, Ask};
use super::wire::*;
use super::canon;

const SEED: [u8; 32] = [1; 32];
const COLLECTION: &str = "0123456789abcdef0123456789abcdef";
const SUB: &str = "11111111-2222-3333-4444-555555555555";
const KEY_ID: &str = "34750f98bd59fcfc946da45aaabe933be154a4b5094e1c4abf42866505f3c97e";

fn zeros() -> String {
    "0".repeat(64)
}

fn list() -> MemberList {
    let public = canon::public_of(&SEED);
    let member = Member { key_id: key_id(&public), pk: canon::b64u(&public), xpk: None, kind: MemberKind::Desktop, sealed: None };
    MemberList { v: 1, collection: COLLECTION.into(), seq: 1, prev: zeros(), members: vec![member], anchor: None, rv: None, signer: key_id(&public), sig: String::new() }
        .sign(&SEED)
        .unwrap()
}

fn header(id: &str, size: u64) -> RecordHeader {
    RecordHeader { record_id: id.into(), version: "1.a".into(), base: None, origin: KEY_ID.into(), seq: 1, epoch: 1, tombstone: false, size, part: 0 }
}

#[test]
fn the_key_and_the_member_list_match_the_vectors() {
    let public = canon::public_of(&SEED);
    assert_eq!(canon::b64u(&public), "iojj3XQJ8ZX9UtstPLpdcspnCb8dlBIb83SIAbQPb1w");
    assert_eq!(key_id(&public), KEY_ID);
    let list = list();
    assert_eq!(list.sig, "6wU5XRczLPENZTWYUKzvsWAQ0uI0x5ajT-8Q1v0hbcFR7EXk3n0IAoTQdL39OZ4YBQ2akH7XwZ-PNPmokKk5Bw");
    assert_eq!(list.hash().unwrap(), "939897e1853af0adcb2420326c28f8401f37188b7d284b4e32d8996b97a90c6f");
    assert!(list.well_formed() && list.signature_is(&public));
}

#[test]
fn the_part_name_the_record_digest_and_the_head_match_the_vectors() {
    let sealed = b"sealed:vector";
    let version_id = part_version_id(COLLECTION, 0, 0, &canon::sha256_hex(sealed));
    assert_eq!(version_id, "3dc2b33e-2ebe-7ebd-190c-a14ad2e62ceb");
    let digest = rec_digest(&[header("r1", 10)]).unwrap();
    assert_eq!(digest, "3ff783ccbe86f2b0cd2e23808c4863ee6daf0ac3c25dba27698bc10ec563c74f");
    let part = PartRef { n: 0, version_id, bytes: sealed.len() as u64, sha256: canon::sha256_hex(sealed) };
    let head = Head {
        v: 1,
        collection: COLLECTION.into(),
        generation: 1,
        kind: HeadKind::Members,
        prev: zeros(),
        epoch: 1,
        members_ref: list().hash().unwrap(),
        parts: vec![part],
        rec_count: 1,
        rec_digest: digest,
        recovery_ref: None,
        signer: KEY_ID.into(),
        sig: String::new(),
    }
    .sign(&SEED)
    .unwrap();
    assert_eq!(head.sig, "hyYbI5Tq6UVuefygwvOWinqfVoCI1eLhZ1xRkpnNxM4W2PSfkeoxmfi_el6HzMtFFiBWEqdIE-7zeS9LQbYgDQ");
    assert_eq!(head.hash().unwrap(), "e1532dd110228923eab766a23fd2686b1c55803835e6c7ad6a9e9e236cd8a0b9");
    assert!(head.signature_is(&canon::public_of(&SEED)));
}

#[test]
fn a_request_is_signed_as_the_vector_says() {
    let path = format!("/vault-sync/c/{COLLECTION}/head");
    let ask = Ask { sub: SUB, method: "GET", path: &path, query: "", body: b"" };
    let headers = request::headers(&SEED, &ask, 1_800_000_000, &[0; 16]).unwrap();
    assert_eq!(headers[0], ("x-av-key", KEY_ID.to_string()));
    assert_eq!(headers[2], ("x-av-nonce", "AAAAAAAAAAAAAAAAAAAAAA".to_string()));
    assert_eq!(headers[3].1, "2TpoGPnfvPFr5tMOuy-7UaoY4y9VxuA-AMgw0pXnJuTk87eAJ5jYZpplnSj8wyjeavngC0UMs2h-khLnk0GYCw");
}

#[test]
fn what_has_no_canonical_spelling_is_refused() {
    assert_eq!(canon::encode(&json!({"b": [1, -2, true, null], "a": "q\"\\"})).unwrap(), r#"{"a":"q\"\\","b":[1,-2,true,null]}"#);
    for bad in [json!(1.5), json!(1.0), json!(9_007_199_254_740_992_u64), json!("é"), json!("a\nb"), json!({"a b": 1}), json!({"": 1})] {
        assert_eq!(canon::encode(&bad), None, "{bad}");
    }
}

#[test]
fn a_changed_field_or_another_key_fails_the_signature() {
    let public = canon::public_of(&SEED);
    let mut changed = list();
    changed.seq = 2;
    assert!(!changed.signature_is(&public));
    assert!(!list().signature_is(&canon::public_of(&[2; 32])));
}

#[test]
fn a_member_list_no_vault_can_have_is_not_well_formed() {
    let good = list();
    let with = |members: Vec<Member>| MemberList { members, ..good.clone() }.well_formed();
    let one = good.members[0].clone();
    assert!(!with(vec![]));
    assert!(!with(vec![one.clone(), one.clone()]), "a machine twice");
    assert!(!with(vec![Member { key_id: "00".into(), ..one.clone() }]), "an id that is not the key's hash");
    assert!(!with(vec![Member { kind: MemberKind::Recovery, ..one }]), "no desktop");
}

#[test]
fn a_document_with_a_field_of_its_own_is_not_read() {
    let mut value = serde_json::to_value(list()).unwrap();
    value["extra"] = json!(1);
    assert!(serde_json::from_value::<MemberList>(value).is_err());
}

#[test]
fn a_document_that_leaves_a_field_out_is_not_read() {
    let mut value = serde_json::to_value(list()).unwrap();
    assert!(value.as_object_mut().unwrap().remove("rv").is_some());
    assert!(serde_json::from_value::<MemberList>(value).is_err());
    let mut member = serde_json::to_value(&list().members[0]).unwrap();
    assert!(member.as_object_mut().unwrap().remove("xpk").is_some());
    assert!(serde_json::from_value::<Member>(member).is_err());
    let mut record = serde_json::to_value(header("r1", 1)).unwrap();
    assert!(record.as_object_mut().unwrap().remove("base").is_some());
    assert!(serde_json::from_value::<RecordHeader>(record).is_err());
}

#[test]
fn a_weak_key_signs_nothing() {
    let mut identity = [0_u8; 32];
    identity[0] = 1;
    let mut signature = [0_u8; 64];
    signature[0] = 1;
    assert!(!canon::verify(&identity, LABEL_MEMBERS, &list(), &canon::b64u(&signature)));
}

#[test]
fn a_record_named_twice_has_no_digest() {
    assert_eq!(rec_digest(&[header("r1", 1), header("r1", 2)]), None);
}

#[test]
fn a_part_is_read_only_when_it_agrees_with_the_headers() {
    let part = part::pack(&[("r2", b"two".as_slice()), ("r1", b"first".as_slice())]).unwrap();
    let headers = [header("r2", 3), header("r1", 5)];
    let records = part::unpack(&part, &headers, 0).unwrap();
    assert_eq!(records.iter().map(|(h, sealed)| (h.record_id.as_str(), *sealed)).collect::<Vec<_>>(), [("r1", b"first".as_slice()), ("r2", b"two".as_slice())]);
    assert!(part::unpack(&part, &headers[..1], 0).is_none(), "a frame with no header");
    assert!(part::unpack(&part[..part.len() - 1], &headers, 0).is_none(), "cut short");
    assert!(part::unpack(&part, &[header("r2", 4), header("r1", 5)], 0).is_none(), "another length");
}

#[test]
fn a_vault_too_large_for_the_cloud_is_said_so() {
    let big = vec![0_u8; part::MAX_PART_BYTES];
    assert_eq!(part::pack(&[("r1", big.as_slice())]), Err(TooLarge::Part));
    let many = vec![("r", b"x".as_slice()); part::MAX_RECORDS + 1];
    assert_eq!(part::pack(&many), Err(TooLarge::Records));
}

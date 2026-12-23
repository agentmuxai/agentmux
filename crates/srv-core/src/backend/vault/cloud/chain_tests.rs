// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! What a machine refuses to believe.

use super::canon;
use super::chain::{founding, headers_of, part_of, Mark, Refused};
use super::wire::*;

const COLLECTION: &str = "0123456789abcdef0123456789abcdef";
const FIRST: [u8; 32] = [1; 32];
const SECOND: [u8; 32] = [2; 32];
const STRANGER: [u8; 32] = [3; 32];

fn id(seed: &[u8; 32]) -> String {
    key_id(&canon::public_of(seed))
}

fn member(seed: &[u8; 32]) -> Member {
    let public = canon::public_of(seed);
    Member { key_id: key_id(&public), pk: canon::b64u(&public), xpk: Some(canon::b64u(&[7; 32])), kind: MemberKind::Desktop, sealed: Some(canon::b64u(b"sealed key")) }
}

fn list(seq: u64, prev: String, seeds: &[&[u8; 32]], signer: &[u8; 32]) -> MemberList {
    let mut members: Vec<Member> = seeds.iter().map(|s| member(s)).collect();
    members.sort_by(|a, b| a.key_id.cmp(&b.key_id));
    MemberList { v: 1, collection: COLLECTION.into(), seq, prev, members, anchor: None, rv: None, signer: id(signer), sig: String::new() }
        .sign(signer)
        .unwrap()
}

fn records(epoch: u32) -> Vec<RecordHeader> {
    vec![RecordHeader { record_id: "r1".into(), version: "1.a".into(), base: None, origin: id(&FIRST), seq: 1, epoch, tombstone: false, size: 4, part: 0 }]
}

fn head(generation: u64, kind: HeadKind, prev: String, epoch: u32, list: &MemberList, signer: &[u8; 32]) -> Head {
    Head {
        v: 1,
        collection: COLLECTION.into(),
        generation,
        kind,
        prev,
        epoch,
        members_ref: list.hash().unwrap(),
        parts: vec![PartRef { n: 0, version_id: "v".into(), bytes: 4, sha256: canon::sha256_hex(b"part") }],
        rec_count: 1,
        rec_digest: rec_digest(&records(epoch)).unwrap(),
        recovery_ref: None,
        signer: id(signer),
        sig: String::new(),
    }
    .sign(signer)
    .unwrap()
}

fn founded() -> (Mark, MemberList) {
    let first = list(1, "0".repeat(64), &[&FIRST], &FIRST);
    let head = head(1, HeadKind::Members, "0".repeat(64), 1, &first, &FIRST);
    (founding(COLLECTION, &head, &first).unwrap(), first)
}

#[test]
fn a_vault_is_followed_through_a_write_a_join_and_a_removal() {
    let (one, first) = founded();
    let wrote = one.next(&head(2, HeadKind::Data, one.head_hash.clone(), 1, &first, &FIRST), None).unwrap();
    let two = list(2, first.hash().unwrap(), &[&FIRST, &SECOND], &FIRST);
    let joined = wrote.next(&head(3, HeadKind::Members, wrote.head_hash.clone(), 1, &two, &FIRST), Some(&two)).unwrap();
    let alone = list(3, two.hash().unwrap(), &[&SECOND], &SECOND);
    let removed = joined.next(&head(4, HeadKind::Epoch, joined.head_hash.clone(), 2, &alone, &SECOND), Some(&alone)).unwrap();
    assert_eq!((removed.generation, removed.epoch, removed.members.members.len()), (4, 2, 1));
    // The machine that was removed signs nothing that is believed.
    let late = head(5, HeadKind::Data, removed.head_hash.clone(), 2, &alone, &FIRST);
    assert_eq!(removed.next(&late, None), Err(Refused::Signer));
}

#[test]
fn an_older_head_a_second_head_and_a_gap_are_refused() {
    let (one, first) = founded();
    let data = head(2, HeadKind::Data, one.head_hash.clone(), 1, &first, &FIRST);
    let two = one.next(&data, None).unwrap();
    assert_eq!(two.same(&data), Ok(()));
    let founding_head = head(1, HeadKind::Members, "0".repeat(64), 1, &first, &FIRST);
    assert_eq!(two.next(&founding_head, None), Err(Refused::Older));
    let mut other = data.clone();
    other.rec_count = 0;
    let other = other.sign(&FIRST).unwrap();
    assert_eq!(two.next(&other, None), Err(Refused::Fork));
    assert_eq!(two.next(&head(4, HeadKind::Data, two.head_hash.clone(), 1, &first, &FIRST), None), Err(Refused::Gap));
    assert_eq!(two.next(&head(3, HeadKind::Data, one.head_hash.clone(), 1, &first, &FIRST), None), Err(Refused::Gap));
}

#[test]
fn a_machine_cannot_admit_itself_and_the_epoch_moves_only_with_a_new_key() {
    let (one, first) = founded();
    let with_stranger = list(2, first.hash().unwrap(), &[&FIRST, &STRANGER], &STRANGER);
    let head_of = |kind: HeadKind, epoch: u32, list: &MemberList, signer: &[u8; 32]| head(2, kind, one.head_hash.clone(), epoch, list, signer);
    assert_eq!(one.next(&head_of(HeadKind::Members, 1, &with_stranger, &STRANGER), Some(&with_stranger)), Err(Refused::Signer));
    assert_eq!(one.next(&head_of(HeadKind::Data, 2, &first, &FIRST), None), Err(Refused::Epoch));
    let two = list(2, first.hash().unwrap(), &[&FIRST, &SECOND], &FIRST);
    assert_eq!(one.next(&head_of(HeadKind::Epoch, 1, &two, &FIRST), Some(&two)), Err(Refused::Epoch));
    assert_eq!(one.next(&head_of(HeadKind::Members, 1, &two, &FIRST), None), Err(Refused::Members), "the list was not given");
    assert_eq!(one.next(&head_of(HeadKind::Members, 1, &two, &FIRST), Some(&first)), Err(Refused::Members), "another list");
    let unchained = list(2, "1".repeat(64), &[&FIRST, &SECOND], &FIRST);
    assert_eq!(one.next(&head_of(HeadKind::Members, 1, &unchained, &FIRST), Some(&unchained)), Err(Refused::Gap));
}

#[test]
fn a_member_without_its_sealed_key_and_a_head_out_of_shape_are_refused() {
    let (one, first) = founded();
    let mut two = list(2, first.hash().unwrap(), &[&FIRST, &SECOND], &FIRST);
    two.members[0].sealed = None;
    let two = two.sign(&FIRST).unwrap();
    assert_eq!(one.next(&head(2, HeadKind::Members, one.head_hash.clone(), 1, &two, &FIRST), Some(&two)), Err(Refused::Malformed));
    let mut big = head(2, HeadKind::Data, one.head_hash.clone(), 1, &first, &FIRST);
    big.rec_count = 2_001;
    assert_eq!(one.next(&big.sign(&FIRST).unwrap(), None), Err(Refused::Malformed));
}

#[test]
fn headers_and_parts_that_the_head_does_not_name_are_refused() {
    let first = list(1, "0".repeat(64), &[&FIRST], &FIRST);
    let head = head(1, HeadKind::Members, "0".repeat(64), 1, &first, &FIRST);
    assert_eq!(headers_of(&head, &records(1)), Ok(()));
    assert_eq!(headers_of(&head, &[]), Err(Refused::Contents));
    assert_eq!(headers_of(&head, &records(2)), Err(Refused::Contents));
    let mut relabelled = records(1);
    relabelled[0].seq = 9;
    assert_eq!(headers_of(&head, &relabelled), Err(Refused::Contents));
    let mut reattributed = records(1);
    reattributed[0].origin = id(&SECOND);
    assert_eq!(headers_of(&head, &reattributed), Err(Refused::Contents));
    assert_eq!(part_of(&head, 0, b"part"), Ok(()));
    assert_eq!(part_of(&head, 0, b"other"), Err(Refused::Contents));
    assert_eq!(part_of(&head, 1, b"part"), Err(Refused::Contents));
}

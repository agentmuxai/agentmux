// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The pushes after a founding, read back the way another machine would. Every value is invented.

use super::*;
use crate::backend::vault::cloud::push::{founding, Founder, Founding};
use crate::backend::vault::cloud::read::open;
use crate::backend::vault::sync_seal::Version;

const VAULT: &str = "0123456789abcdef0123456789abcdef";
const SEED: [u8; 32] = [3u8; 32];
const FIRST: &str = "e_0000000000000001";
const GONE: &str = "e_0000000000000002";
const ADDED: &str = "e_0000000000000003";

fn version(n: i64) -> Version {
    Version::new(1_800_000_000_000 + n, 0, "machine-a")
}

fn item<'a>(id: &'a str, version: &'a Version, content: Content<'a>) -> Item<'a> {
    Item { id, version, base: None, seq: 1, content }
}

/// `item` as changed on top of the version `base`.
fn on<'a>(base: &'a Version, item: Item<'a>) -> Item<'a> {
    Item { base: Some(base), ..item }
}

fn ids(count: usize) -> Vec<String> {
    (0..count).map(|n| format!("e_{n:016x}")).collect()
}

fn founded(items: &[Item<'_>]) -> Founding {
    founding(&Founder { collection: VAULT, seed: &SEED }, items).ok().expect("it is built")
}

/// A founding of one record to each of `ids`, all with `body`.
fn founded_with(ids: &[String], body: &[u8]) -> Founding {
    let version = version(1);
    let items: Vec<Item<'_>> = ids.iter().map(|id| item(id, &version, Content::Body(body))).collect();
    founded(&items)
}

fn decoded(data: &str) -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(data).unwrap()
}

fn copy_of(push: &Push) -> Snapshot {
    let parts = push.parts.iter().map(|p| (p.n, decoded(&p.data))).collect();
    Snapshot { head: push.head.clone(), headers: push.records.clone(), parts }
}

/// The copy `from` once the service has taken `push`.
fn after(from: Snapshot, push: &Push) -> Snapshot {
    let mut headers: BTreeMap<String, RecordHeader> = from.headers.into_iter().map(|h| (h.record_id.clone(), h)).collect();
    headers.extend(push.records.iter().map(|h| (h.record_id.clone(), h.clone())));
    let mut parts = from.parts;
    parts.extend(push.parts.iter().map(|p| (p.n, decoded(&p.data))));
    parts.retain(|n, _| push.head.parts.iter().any(|p| p.n == *n));
    Snapshot { head: push.head.clone(), headers: headers.into_values().collect(), parts }
}

/// The records of `copy`, each with the length of its body, by id.
fn opened(copy: &Snapshot, mark: &Mark) -> Vec<(String, Option<usize>)> {
    let mut got: Vec<(String, Option<usize>)> =
        open(&SEED, copy, mark).unwrap().into_iter().map(|r| (r.id, r.body.map(|b| b.len()))).collect();
    got.sort();
    got
}

#[test]
fn a_change_and_an_addition_are_written_and_read_back() {
    let (before, now) = (version(1), version(2));
    let got = founded(&[item(FIRST, &before, Content::Body(b"one")), item(GONE, &before, Content::Tombstone)]);
    let from = copy_of(&got.push);
    let changed = Item { seq: 2, ..on(&before, item(FIRST, &now, Content::Body(b"changed"))) };
    let written = changes(&SEED, &got.mark, &from, &[changed, item(ADDED, &now, Content::Body(b"added"))], &[]).ok().expect("it is built");

    let push = &written.push;
    assert_eq!((push.base_generation, push.head.generation, push.head.kind), (1, 2, HeadKind::Data));
    assert_eq!((push.member_list.is_none(), push.records.len(), push.parts.len(), push.head.rec_count), (true, 2, 1, 3));
    assert_eq!(push.head.parts[0].version_id, wire::part_version_id(VAULT, 1, 0, &push.parts[0].sha256));
    assert_eq!(got.mark.next(&push.head, None), Ok(written.mark.clone()));
    let copy = after(from, push);
    let want = vec![(FIRST.to_string(), Some(7)), (GONE.to_string(), None), (ADDED.to_string(), Some(5))];
    assert_eq!(opened(&copy, &written.mark), want);
}

#[test]
fn a_part_nothing_changed_in_is_not_sent_again() {
    let (ids, body, now) = (ids(3), vec![b'x'; 40_000], version(2));
    let got = founded_with(&ids, &body);
    let from = copy_of(&got.push);
    let before = version(1);
    let gone = [on(&before, item(&ids[1], &now, Content::Tombstone))];
    let written = changes(&SEED, &got.mark, &from, &gone, &[]).ok().expect("it is built");

    let push = &written.push;
    assert_eq!((push.parts.len(), push.records.len(), push.head.parts.len()), (1, 1, 3));
    let kept = push.head.parts.iter().zip(&got.push.head.parts).filter(|(new, old)| new == old).count();
    assert_eq!(kept, 2);
    let copy = after(from, push);
    assert_eq!(opened(&copy, &written.mark).len(), 3);
}

#[test]
fn a_record_that_outgrows_its_part_moves_to_another() {
    let (ids, body, now) = (ids(2), vec![b'x'; 20_000], version(2));
    let got = founded_with(&ids, &body);
    assert_eq!(got.push.head.parts.len(), 1);
    let from = copy_of(&got.push);
    let grown = vec![b'y'; 50_000];
    let before = version(1);
    let grew = [on(&before, item(&ids[0], &now, Content::Body(&grown)))];
    let written = changes(&SEED, &got.mark, &from, &grew, &[]).ok().expect("it is built");

    let push = &written.push;
    assert_eq!((push.head.parts.len(), push.parts.len(), push.records.len()), (2, 2, 1));
    let copy = after(from, push);
    assert_eq!(opened(&copy, &written.mark), vec![(ids[0].clone(), Some(50_000)), (ids[1].clone(), Some(20_000))]);
}

#[test]
fn what_the_copy_already_holds_writes_nothing() {
    let first = version(1);
    let got = founded(&[item(FIRST, &first, Content::Body(b"one"))]);
    let from = copy_of(&got.push);
    for same in [vec![], vec![item(FIRST, &first, Content::Body(b"one"))]] {
        assert_eq!(changes(&SEED, &got.mark, &from, &same, &[]).err(), Some(NotBuilt::Nothing));
    }
}

#[test]
fn a_copy_that_would_no_longer_fit_is_not_built() {
    let (ids, body, now) = (ids(MAX_PARTS + 1), vec![b'x'; 40_000], version(2));
    let got = founded_with(&ids[..MAX_PARTS], &body);
    let from = copy_of(&got.push);
    let one_more = [item(&ids[MAX_PARTS], &now, Content::Body(&body))];
    assert_eq!(changes(&SEED, &got.mark, &from, &one_more, &[]).err(), Some(NotBuilt::TooLarge(TooLarge::Parts)));

    let huge = vec![b'x'; MAX_PART_BYTES];
    let before = version(1);
    let too_big = [on(&before, item(&ids[0], &now, Content::Body(&huge)))];
    assert_eq!(changes(&SEED, &got.mark, &from, &too_big, &[]).err(), Some(NotBuilt::TooLarge(TooLarge::Part)));
}

#[test]
fn packing_anew_fills_the_fewest_parts() {
    let header = |id: &str, part: u32| RecordHeader {
        record_id: id.to_string(),
        version: "1.0.a".to_string(),
        base: None,
        origin: "made-up".to_string(),
        seq: 1,
        epoch: 1,
        tombstone: false,
        size: 100,
        part,
    };
    let mut records: Records =
        (0u32..3).map(|n| (format!("r{n}"), Held { header: header(&format!("r{n}"), n), sealed: vec![0; 100] })).collect();
    assert_eq!(repack(&mut records).ok(), Some(BTreeSet::from([0])));
    assert!(records.values().all(|held| held.header.part == 0));
}

#[test]
fn a_push_is_not_built_on_a_copy_the_mark_has_not_checked() {
    let (now, got) = (version(2), founded(&[]));
    let other = founded(&[]);
    let from = copy_of(&other.push);
    let add = [item(FIRST, &now, Content::Body(b"one"))];
    assert_eq!(changes(&SEED, &got.mark, &from, &add, &[]).err(), Some(NotBuilt::Failed));
}

#[test]
fn a_change_older_than_what_the_copy_holds_is_not_written_over_it() {
    let (older, held) = (version(1), version(2));
    let got = founded(&[item(FIRST, &held, Content::Body(b"newer"))]);
    let from = copy_of(&got.push);
    let stale = [item(FIRST, &older, Content::Body(b"older"))];
    assert_eq!(changes(&SEED, &got.mark, &from, &stale, &[]).err(), Some(NotBuilt::MergeFirst));
}

#[test]
fn a_later_change_made_without_what_the_copy_holds_is_not_written_over_it() {
    let (first, held, later) = (version(1), version(2), version(3));
    let got = founded(&[item(FIRST, &held, Content::Body(b"theirs"))]);
    let from = copy_of(&got.push);
    for base in [None, Some(&first)] {
        let apart = [Item { base, ..item(FIRST, &later, Content::Body(b"mine")) }];
        assert_eq!(changes(&SEED, &got.mark, &from, &apart, &[]).err(), Some(NotBuilt::MergeFirst), "{base:?}");
    }
}

#[test]
fn what_the_merge_keeps_current_is_written_over_the_version_it_names() {
    let (first, older, held) = (version(1), version(2), version(3));
    let got = founded(&[on(&first, item(FIRST, &held, Content::Tombstone))]);
    let from = copy_of(&got.push);
    // A value kept over a later delete that had not seen it.
    let kept = [on(&first, item(FIRST, &older, Content::Body(b"kept")))];
    let other = [Merged { id: FIRST, version: &first }, Merged { id: GONE, version: &held }];
    assert_eq!(changes(&SEED, &got.mark, &from, &kept, &other).err(), Some(NotBuilt::MergeFirst), "another version, another record");
    let written = changes(&SEED, &got.mark, &from, &kept, &[Merged { id: FIRST, version: &held }]).ok().expect("it is built");
    let copy = after(from, &written.push);
    assert_eq!(opened(&copy, &written.mark), vec![(FIRST.to_string(), Some(4))]);
}

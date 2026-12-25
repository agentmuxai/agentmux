// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Reading a cloud copy back, from made-up heads and against a local stand-in for the service. Every value is invented.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zeroize::Zeroizing;

use super::chain::Refused;
use super::client::{Client, SignIn};
use super::push::{self, Founder, Founding, Item};
use super::read::{self, at_generation, open, step, Fetched, NotRead, Row, Snapshot};
use super::record::{self, Content, Plain};
use super::wire::{self, key_id, Head, HeadKind, Member, MemberKind, MemberList, PartRef, RecordHeader};
use super::{canon, keys, part};
use crate::backend::vault::sync_seal::Version;

const VAULT: &str = "0123456789abcdef0123456789abcdef";
const SEED: [u8; 32] = [3u8; 32];
const ISSUER: &str = "https://issuer.example.test/pool";
const FIRST: &str = "e_0000000000000001";
const GONE: &str = "e_0000000000000002";
const ADDED: &str = "e_0000000000000003";
const BODY: &[u8] = b"{\"value\":\"made-up-value\"}";
const NEW_BODY: &[u8] = b"{\"value\":\"made-up-value-2\"}";

fn me() -> String {
    key_id(&canon::public_of(&SEED))
}

fn version(n: i64) -> Version {
    Version::new(1_800_000_000_000 + n, 0, "machine-a")
}

fn decoded(data: &str) -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(data).unwrap()
}

/// A copy with one entry and one deletion.
fn founded() -> Founding {
    let version = version(1);
    let items = [
        Item { id: FIRST, version: &version, base: None, seq: 1, content: Content::Body(BODY) },
        Item { id: GONE, version: &version, base: None, seq: 1, content: Content::Tombstone },
    ];
    push::founding(&Founder { collection: VAULT, seed: &SEED }, &items).ok().expect("it is built")
}

fn row(header: &RecordHeader, generation: u64) -> Row {
    Row {
        generation,
        record_id: header.record_id.clone(),
        version: header.version.clone(),
        base: header.base.clone(),
        origin: header.origin.clone(),
        seq: header.seq,
        epoch: header.epoch,
        tombstone: header.tombstone,
        size: header.size,
        part: header.part,
    }
}

/// The second generation: the entry changed and another added. With the head come the rows the service would list and
/// the one part's bytes.
fn written(founding: &Founding) -> (Head, Vec<Row>, Vec<u8>) {
    let list = founding.push.member_list.as_ref().unwrap();
    let (key, secret) = keys::open_mine(list.members[0].sealed.as_deref().unwrap(), VAULT, 1, &SEED).expect("it opens");
    let old = decoded(&founding.push.parts[0].data);
    let mut sealed: BTreeMap<String, Vec<u8>> =
        part::unpack(&old, &founding.push.records, 0).unwrap().into_iter().map(|(h, s)| (h.record_id.clone(), s.to_vec())).collect();
    let mut headers: BTreeMap<String, RecordHeader> = founding.push.records.iter().map(|h| (h.record_id.clone(), h.clone())).collect();
    let mut rows: Vec<Row> = founding.push.records.iter().map(|h| row(h, 1)).collect();
    let (before, after) = (version(1), version(2));
    for (id, base, body) in [(FIRST, Some(&before), NEW_BODY), (ADDED, None, BODY)] {
        let plain = Plain { id, version: &after, base, content: Content::Body(body) };
        let record = record::seal(&key, &secret, VAULT, 1, &plain).ok().expect("it is sealed");
        let header = RecordHeader {
            record_id: record.record_id.clone(),
            version: after.text(),
            base: base.map(Version::text),
            origin: me(),
            seq: 2,
            epoch: 1,
            tombstone: false,
            size: record.sealed.len() as u64,
            part: 0,
        };
        rows.push(row(&header, 2));
        headers.insert(record.record_id.clone(), header);
        sealed.insert(record.record_id, record.sealed);
    }
    let frames: Vec<(&str, &[u8])> = sealed.iter().map(|(id, bytes)| (id.as_str(), bytes.as_slice())).collect();
    let bytes = part::pack(&frames).unwrap();
    let headers: Vec<RecordHeader> = headers.into_values().collect();
    let sha256 = canon::sha256_hex(&bytes);
    let head = Head {
        v: 1,
        collection: VAULT.into(),
        generation: 2,
        kind: HeadKind::Data,
        prev: founding.mark.head_hash.clone(),
        epoch: 1,
        members_ref: list.hash().unwrap(),
        parts: vec![PartRef { n: 0, version_id: wire::part_version_id(VAULT, 1, 0, &sha256), bytes: bytes.len() as u64, sha256 }],
        rec_count: headers.len() as u64,
        rec_digest: wire::rec_digest(&headers).unwrap(),
        recovery_ref: None,
        signer: me(),
        sig: String::new(),
    }
    .sign(&SEED)
    .unwrap();
    (head, rows, bytes)
}

#[test]
fn a_later_write_is_followed_and_every_record_opens() {
    let founding = founded();
    let (head, rows, bytes) = written(&founding);
    let mark = step(&founding.mark, &head, &[]).unwrap();
    let copy = Snapshot { head, headers: at_generation(&rows, 2), parts: BTreeMap::from([(0, bytes)]) };
    let records = open(&SEED, &copy, &mark).unwrap();

    let mut got: Vec<(String, Option<Vec<u8>>, u64)> =
        records.iter().map(|r| (r.id.clone(), r.body.as_ref().map(|b| b.to_vec()), r.seq)).collect();
    got.sort();
    let want = vec![(FIRST.to_string(), Some(NEW_BODY.to_vec()), 2), (GONE.to_string(), None, 1), (ADDED.to_string(), Some(BODY.to_vec()), 2)];
    assert_eq!(got, want);
    let first = records.iter().find(|r| r.id == FIRST).unwrap();
    assert_eq!((&first.version, first.base.as_ref(), first.origin.clone()), (&version(2), Some(&version(1)), me()));
}

#[test]
fn of_each_record_the_last_row_up_to_the_generation_is_read() {
    let founding = founded();
    let (head, mut rows, _) = written(&founding);
    let later = Row { generation: 3, seq: 9, ..rows[0].clone() };
    rows.push(later);
    rows.reverse();
    assert_eq!(wire::rec_digest(&at_generation(&rows, 1)).unwrap(), founding.push.head.rec_digest);
    assert_eq!(wire::rec_digest(&at_generation(&rows, 2)).unwrap(), head.rec_digest);
}

#[test]
fn one_thing_that_does_not_check_refuses_the_whole_read() {
    let founding = founded();
    let (head, rows, bytes) = written(&founding);
    let mark = step(&founding.mark, &head, &[]).unwrap();
    let copy = || Snapshot { head: head.clone(), headers: at_generation(&rows, 2), parts: BTreeMap::from([(0, bytes.clone())]) };

    let mut altered = copy();
    altered.parts.get_mut(&0).unwrap()[10] ^= 1;
    assert_eq!(open(&SEED, &altered, &mark).err(), Some(Refused::Contents));
    let partless = Snapshot { parts: BTreeMap::new(), ..copy() };
    assert_eq!(open(&SEED, &partless, &mark).err(), Some(Refused::Contents));
    let mut short = copy();
    short.headers.pop();
    assert_eq!(open(&SEED, &short, &mark).err(), Some(Refused::Contents));
    assert_eq!(open(&SEED, &copy(), &founding.mark).err(), Some(Refused::Fork), "not the head the mark checked");
    assert_eq!(open(&[4u8; 32], &copy(), &mark).err(), Some(Refused::Members), "a machine that is not in the list");
}

#[test]
fn a_head_that_changes_the_members_needs_the_list_it_names() {
    let founding = founded();
    let first = founding.push.member_list.clone().unwrap();
    let public = canon::public_of(&[4u8; 32]);
    let joiner = Member {
        key_id: key_id(&public),
        pk: canon::b64u(&public),
        xpk: Some(canon::b64u(&[7; 32])),
        kind: MemberKind::Desktop,
        sealed: Some(canon::b64u(b"sealed key")),
    };
    let mut members = vec![first.members[0].clone(), joiner];
    members.sort_by(|a, b| a.key_id.cmp(&b.key_id));
    let second = MemberList { seq: 2, prev: first.hash().unwrap(), members, ..first.clone() }.sign(&SEED).unwrap();
    let head = Head {
        generation: 2,
        kind: HeadKind::Members,
        prev: founding.mark.head_hash.clone(),
        members_ref: second.hash().unwrap(),
        ..founding.push.head.clone()
    }
    .sign(&SEED)
    .unwrap();
    assert_eq!(step(&founding.mark, &head, &[]).err(), Some(Refused::Members));
    assert_eq!(step(&founding.mark, &head, &[first]).err(), Some(Refused::Members), "another list");
    assert_eq!(step(&founding.mark, &head, std::slice::from_ref(&second)).unwrap().members, second);
}

/// A route of the stand-in: what the request line holds, and the statuses and bodies given in turn, the last from then on.
type Route = (&'static str, Vec<(&'static str, String)>);

/// The request lines the stand-in was sent.
type Sent = Arc<Mutex<Vec<String>>>;

async fn service(routes: Vec<Route>) -> (String, Sent) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/vault-sync", listener.local_addr().unwrap());
    let sent: Sent = Sent::default();
    let record = sent.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut got = Vec::new();
            let mut buf = [0u8; 2048];
            // Every request here is a read, so it ends with its headers.
            while !got.windows(4).any(|end| end == b"\r\n\r\n") {
                match stream.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => got.extend_from_slice(&buf[..n]),
                }
            }
            let line = String::from_utf8_lossy(&got).lines().next().unwrap_or("").to_string();
            let answer = routes.iter().find(|(part, _)| line.contains(part)).map(|(part, answers)| {
                let before = record.lock().unwrap().iter().filter(|earlier| earlier.contains(part)).count();
                answers[before.min(answers.len() - 1)].clone()
            });
            record.lock().unwrap().push(line);
            let (status, body) = answer.unwrap_or(("404 Not Found", String::new()));
            let answer = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            let _ = stream.write_all(answer.as_bytes()).await;
        }
    });
    (base, sent)
}

fn sign_in() -> SignIn {
    let token = format!("e30.{}.sig", canon::b64u(json!({ "iss": ISSUER }).to_string().as_bytes()));
    SignIn { access_token: Zeroizing::new(token), sub: "11111111-2222-3333-4444-555555555555".into() }
}

fn ok(body: Value) -> Vec<(&'static str, String)> {
    vec![("200 OK", body.to_string())]
}

fn listed(rows: &[Row]) -> Vec<Value> {
    let listed = |r: &Row| {
        json!({ "gen": r.generation, "record_id": r.record_id, "version": r.version, "base": r.base, "origin": r.origin,
                "seq": r.seq, "epoch": r.epoch, "tombstone": r.tombstone, "size": r.size, "part": r.part })
    };
    rows.iter().map(listed).collect()
}

/// The routes of a service that holds the second generation.
fn holding(head: &Head, rows: &[Row], bytes: &[u8]) -> Vec<Route> {
    vec![
        ("/head HTTP", ok(json!({ "head": head, "head_hash": head.hash(), "members": null }))),
        ("/headlog?since=1 ", ok(json!({ "heads": [head], "more": false }))),
        ("/records?since_gen=0 ", ok(json!({ "generation": 2, "records": listed(rows) }))),
        ("/parts/0?v=", ok(json!({ "n": 0, "data": canon::b64u(bytes) }))),
    ]
}

fn lines(sent: &Sent) -> Vec<String> {
    sent.lock().unwrap().clone()
}

#[tokio::test]
async fn a_newer_copy_is_fetched_and_opened() {
    let founding = founded();
    let (head, rows, bytes) = written(&founding);
    let (base, sent) = service(holding(&head, &rows, &bytes)).await;
    let client = Client::stand_in(&base, &SEED, ISSUER);
    let Ok(Fetched::Newer { mark, records, .. }) = read::since(&client, &sign_in(), &founding.mark).await else { panic!("nothing was read") };
    assert_eq!((mark.generation, mark.head_hash.clone(), records.len()), (2, head.hash().unwrap(), 3));
    let asked = lines(&sent);
    assert_eq!(asked.len(), 4, "{asked:?}");
    assert!(asked.iter().all(|line| line.starts_with(&format!("GET /vault-sync/c/{VAULT}/"))), "{asked:?}");
    assert!(asked[3].contains(&format!("/parts/0?v={} ", head.parts[0].version_id)), "{asked:?}");
}

#[tokio::test]
async fn an_unchanged_head_asks_for_nothing_else_and_another_at_its_place_is_refused() {
    let founding = founded();
    let head = founding.push.head.clone();
    let (base, sent) = service(vec![("/head HTTP", ok(json!({ "head": head })))]).await;
    let client = Client::stand_in(&base, &SEED, ISSUER);
    assert!(matches!(read::since(&client, &sign_in(), &founding.mark).await, Ok(Fetched::Same)));
    assert_eq!(lines(&sent).len(), 1);

    let other = Head { rec_count: 0, ..head }.sign(&SEED).unwrap();
    let (base, _) = service(vec![("/head HTTP", ok(json!({ "head": other })))]).await;
    let client = Client::stand_in(&base, &SEED, ISSUER);
    let got = read::since(&client, &sign_in(), &founding.mark).await;
    assert_eq!(got.err(), Some(NotRead::Refused(Refused::Fork)));
}

#[tokio::test]
async fn a_part_written_over_while_being_read_is_read_again_from_the_head() {
    let founding = founded();
    let (head, rows, bytes) = written(&founding);
    let mut routes = holding(&head, &rows, &bytes);
    routes[3].1.insert(0, ("410 Gone", json!({ "error": "version-gone" }).to_string()));
    let (base, sent) = service(routes).await;
    let client = Client::stand_in(&base, &SEED, ISSUER);
    assert!(matches!(read::since(&client, &sign_in(), &founding.mark).await, Ok(Fetched::Newer { .. })));
    assert_eq!(lines(&sent).len(), 8, "the whole read, twice");
}

#[tokio::test]
async fn a_log_that_does_not_reach_the_head_is_refused_and_asked_for_once() {
    let founding = founded();
    let (head, _, _) = written(&founding);
    let routes = vec![("/head HTTP", ok(json!({ "head": head }))), ("/headlog?", ok(json!({ "heads": [], "more": true })))];
    let (base, sent) = service(routes).await;
    let client = Client::stand_in(&base, &SEED, ISSUER);
    let got = read::since(&client, &sign_in(), &founding.mark).await;
    assert_eq!(got.err(), Some(NotRead::Refused(Refused::Gap)));
    assert_eq!(lines(&sent).len(), 2);
}

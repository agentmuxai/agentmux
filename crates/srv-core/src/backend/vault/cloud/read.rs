// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Reading a cloud copy back. From the head this machine last checked, every later head is checked in turn
//! ([`super::chain`]) before the next is asked for; then come the record headers and the parts of the last one, and every
//! record is opened. One thing that does not check refuses the whole read. Nothing is kept here: the caller applies the
//! records and then moves its mark ([`super::store::taken`]).

use std::collections::BTreeMap;

use serde::Deserialize;
use zeroize::Zeroizing;

use super::chain::{self, Mark, Refused};
use super::client::{Client, Failed, SignIn};
use super::wire::{key_id, Head, HeadKind, MemberList, RecordHeader};
use super::{canon, keys, part, record};
use crate::backend::vault::sync_seal::Version;

/// A record header as the service lists it, with the generation of the push that wrote it.
#[derive(Debug, Clone, Deserialize)]
pub struct Row {
    #[serde(rename = "gen")]
    pub generation: u64,
    pub record_id: String,
    pub version: String,
    pub base: Option<String>,
    pub origin: String,
    pub seq: u64,
    pub epoch: u32,
    pub tombstone: bool,
    pub size: u64,
    pub part: u32,
}

impl Row {
    fn header(&self) -> RecordHeader {
        RecordHeader {
            record_id: self.record_id.clone(),
            version: self.version.clone(),
            base: self.base.clone(),
            origin: self.origin.clone(),
            seq: self.seq,
            epoch: self.epoch,
            tombstone: self.tombstone,
            size: self.size,
            part: self.part,
        }
    }
}

/// A record of the copy, opened.
pub struct Record {
    /// The id this machine knows it by.
    pub id: String,
    pub version: Version,
    pub base: Option<Version>,
    /// The key id of the machine that pushed this version.
    pub origin: String,
    pub seq: u64,
    /// Nothing for a deletion.
    pub body: Option<Zeroizing<Vec<u8>>>,
}

/// The copy of one generation as the service gives it: its head, every record header and every part.
pub struct Snapshot {
    pub head: Head,
    pub headers: Vec<RecordHeader>,
    pub parts: BTreeMap<u32, Vec<u8>>,
}

/// What a read found.
pub enum Fetched {
    /// The head is the one this machine has checked: nothing is new.
    Same,
    /// A later head, checked, with every record it names and the copy they were in.
    Newer { mark: Box<Mark>, records: Vec<Record>, copy: Box<Snapshot> },
}

/// Why nothing was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotRead {
    /// The service gave no answer to use.
    Call(Failed),
    /// What it gave does not check.
    Refused(Refused),
}

impl From<Failed> for NotRead {
    fn from(failed: Failed) -> NotRead {
        NotRead::Call(failed)
    }
}

impl From<Refused> for NotRead {
    fn from(refused: Refused) -> NotRead {
        NotRead::Refused(refused)
    }
}

/// `mark` moved on by `head`, the member list `head` names taken from `lists`.
pub fn step(mark: &Mark, head: &Head, lists: &[MemberList]) -> Result<Mark, Refused> {
    let list = match head.kind {
        HeadKind::Data => None,
        HeadKind::Members | HeadKind::Epoch => Some(named(lists, head).ok_or(Refused::Members)?),
    };
    mark.next(head, list)
}

fn named<'a>(lists: &'a [MemberList], head: &Head) -> Option<&'a MemberList> {
    lists.iter().find(|list| list.hash().as_deref() == Some(head.members_ref.as_str()))
}

/// The record headers of generation `generation`: of each record, the last one written up to it.
pub fn at_generation(rows: &[Row], generation: u64) -> Vec<RecordHeader> {
    let mut latest: BTreeMap<&str, &Row> = BTreeMap::new();
    for row in rows.iter().filter(|row| row.generation <= generation) {
        let held = latest.entry(row.record_id.as_str()).or_insert(row);
        if held.generation < row.generation {
            *held = row;
        }
    }
    latest.into_values().map(Row::header).collect()
}

/// Every record of `copy`, whose head `mark` has checked, opened with this machine's own sealed copy of the key.
pub fn open(seed: &[u8; 32], copy: &Snapshot, mark: &Mark) -> Result<Vec<Record>, Refused> {
    let Snapshot { head, headers, parts } = copy;
    if head.hash().as_deref() != Some(mark.head_hash.as_str()) {
        return Err(Refused::Fork);
    }
    chain::headers_of(head, headers)?;
    let me = key_id(&canon::public_of(seed));
    let sealed = mark.members.member(&me).and_then(|member| member.sealed.as_deref()).ok_or(Refused::Members)?;
    let (key, secret) = keys::open_mine(sealed, &head.collection, head.epoch, seed).ok_or(Refused::Contents)?;
    let mut records = Vec::with_capacity(headers.len());
    for wanted in &head.parts {
        let bytes = parts.get(&wanted.n).ok_or(Refused::Contents)?;
        chain::part_of(head, wanted.n, bytes)?;
        for (header, sealed) in part::unpack(bytes, headers, wanted.n).ok_or(Refused::Contents)? {
            let opened = record::open(&key, &secret, &head.collection, header, sealed)?;
            records.push(Record {
                id: opened.id,
                version: opened.version,
                base: opened.base,
                origin: header.origin.clone(),
                seq: header.seq,
                body: (!header.tombstone).then_some(opened.body),
            });
        }
    }
    Ok(records)
}

/// Reads the copy `mark` is of, from that mark on.
pub async fn since(client: &Client, sign_in: &SignIn, mark: &Mark) -> Result<Fetched, NotRead> {
    match once(client, sign_in, mark).await {
        // The copy was written to while it was being read.
        Err(NotRead::Call(Failed::Refused { status: 410, code })) if code == "version-gone" => once(client, sign_in, mark).await,
        read => read,
    }
}

/// The copy at `mark` and its records, when the service's head is still the one the mark checked: what a push is built
/// on when there is nothing newer to read.
pub async fn current(client: &Client, sign_in: &SignIn, mark: &Mark) -> Result<(Snapshot, Vec<Record>), NotRead> {
    let head = client.head(sign_in, &mark.members.collection).await?;
    mark.same(&head)?;
    let copy = fetch(client, sign_in, head).await?;
    let records = open(client.seed(), &copy, mark)?;
    Ok((copy, records))
}

/// The record headers and parts that `head` names.
async fn fetch(client: &Client, sign_in: &SignIn, head: Head) -> Result<Snapshot, Failed> {
    let headers = at_generation(&client.records(sign_in, &head.collection).await?, head.generation);
    let mut parts = BTreeMap::new();
    for wanted in &head.parts {
        parts.insert(wanted.n, client.part(sign_in, &head.collection, wanted.n, &wanted.version_id).await?);
    }
    Ok(Snapshot { head, headers, parts })
}

/// The mark after every head the service holds past `mark`, and the last of them.
async fn follow(client: &Client, sign_in: &SignIn, mark: &Mark) -> Result<(Mark, Option<Head>), NotRead> {
    let collection = mark.members.collection.as_str();
    let (mut at, mut last, mut lists) = (mark.clone(), None, Vec::new());
    loop {
        let before = at.generation;
        let (page, more) = client.heads_since(sign_in, collection, before).await?;
        for head in page {
            if head.kind != HeadKind::Data && named(&lists, &head).is_none() {
                lists = client.member_lists_since(sign_in, collection, at.members.seq).await?;
            }
            at = step(&at, &head, &lists)?;
            last = Some(head);
        }
        // Each page is checked before the next is asked for, and one that moves nothing ends it.
        if !more || at.generation == before {
            return Ok((at, last));
        }
    }
}

async fn once(client: &Client, sign_in: &SignIn, mark: &Mark) -> Result<Fetched, NotRead> {
    let collection = mark.members.collection.as_str();
    let current = client.head(sign_in, collection).await?;
    if current.generation <= mark.generation {
        mark.same(&current)?;
        return Ok(Fetched::Same);
    }
    let (at, last) = follow(client, sign_in, mark).await?;
    let head = last.filter(|head| head.generation >= current.generation).ok_or(Refused::Gap)?;
    let copy = fetch(client, sign_in, head).await?;
    let records = open(client.seed(), &copy, &at)?;
    Ok(Fetched::Newer { mark: Box::new(at), records, copy: Box::new(copy) })
}

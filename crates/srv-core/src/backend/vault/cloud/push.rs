// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The push that founds a cloud copy: this machine alone in the member list with its sealed copy of the keys, every record
//! sealed into as few parts as their order fills, and the head that names it all. A copy is founded with a key made for
//! it, never one the Vault already uses elsewhere. What is built passes the checks a reader applies before it is handed
//! back, and a copy that does not fit is not built in part.

use std::collections::HashMap;

use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::chain::{self, Mark};
use super::ids::IdSecret;
use super::part::{self, TooLarge, MAX_RECORDS};
use super::record::{self, Content, Plain};
use super::wire::{self, key_id, Head, HeadKind, Member, MemberKind, MemberList, PartRef, RecordHeader};
use super::{canon, keys};
use crate::backend::jekt_seal;
use crate::backend::vault::seal::Key;
use crate::backend::vault::sync_seal::Version;

/// The epoch a cloud copy is founded at.
const FIRST_EPOCH: u32 = 1;

/// A record to go up, as this machine holds it.
pub struct Item<'a> {
    pub id: &'a str,
    pub version: &'a Version,
    pub base: Option<&'a Version>,
    pub seq: u64,
    pub content: Content<'a>,
}

/// The machine that founds a copy.
pub struct Founder<'a> {
    pub collection: &'a str,
    /// This machine's instance key.
    pub seed: &'a [u8; 32],
}

/// What the records of one founding are sealed with.
struct Sealing<'a> {
    collection: &'a str,
    key: Key,
    secret: IdSecret,
}

impl<'a> Sealing<'a> {
    /// A new key for a new copy, and the record id secret that comes from it.
    fn new(collection: &'a str) -> Option<Sealing<'a>> {
        let mut key = Zeroizing::new([0u8; 32]);
        SystemRandom::new().fill(&mut key[..]).ok()?;
        let secret = IdSecret::derive(&key, collection);
        Some(Sealing { collection, key, secret })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartData {
    pub n: u32,
    pub data: String,
    pub sha256: String,
}

/// A push as it is built, and kept until it is answered. Its parts go up first, each on its own; what is then posted is
/// [`Push::posted`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Push {
    pub base_generation: u64,
    pub head: Head,
    pub member_list: Option<MemberList>,
    pub records: Vec<RecordHeader>,
    /// The parts that changed. The head names the others as they are.
    pub parts: Vec<PartData>,
}

/// A push without the bytes of its parts.
#[derive(Serialize)]
pub struct Posted<'a> {
    base_generation: u64,
    head: &'a Head,
    member_list: &'a Option<MemberList>,
    records: &'a [RecordHeader],
}

impl Push {
    pub fn posted(&self) -> Posted<'_> {
        Posted { base_generation: self.base_generation, head: &self.head, member_list: &self.member_list, records: &self.records }
    }
}

/// A founding push, the mark this machine holds once the service has taken it, and the copy's key to keep.
pub struct Founding {
    pub push: Push,
    pub mark: Mark,
    pub key: Key,
}

/// Why no push was built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotBuilt {
    /// The Vault does not fit the cloud.
    TooLarge(TooLarge),
    /// A record is named twice, or something could not be sealed or signed.
    Failed,
    /// Nothing given differs from what the copy holds.
    Nothing,
    /// The copy holds a version of a record that the one given was not built on: it is merged first.
    MergeFirst,
}

type Sealed = Vec<(String, Vec<u8>)>;

fn seal_all(sealing: &Sealing<'_>, origin: &str, items: &[Item<'_>]) -> Result<(Vec<RecordHeader>, Sealed), NotBuilt> {
    let mut headers = Vec::with_capacity(items.len());
    let mut sealed = Vec::with_capacity(items.len());
    for item in items {
        let tombstone = matches!(item.content, Content::Tombstone);
        let plain = Plain { id: item.id, version: item.version, base: item.base, content: item.content };
        let record = record::seal(&sealing.key, &sealing.secret, sealing.collection, FIRST_EPOCH, &plain).map_err(|_| NotBuilt::Failed)?;
        headers.push(RecordHeader {
            record_id: record.record_id.clone(),
            version: item.version.text(),
            base: item.base.map(Version::text),
            origin: origin.to_string(),
            seq: item.seq,
            epoch: FIRST_EPOCH,
            tombstone,
            size: record.sealed.len() as u64,
            part: 0,
        });
        sealed.push((record.record_id, record.sealed));
    }
    Ok((headers, sealed))
}

/// Packs the sealed records into the parts of a founding, writes in each header the part its record is in, and gives the
/// parts as the head names them and as they are sent; none for a copy with no records.
fn in_parts(collection: &str, records: &mut [RecordHeader], sealed: &Sealed) -> Result<(Vec<PartRef>, Vec<PartData>), TooLarge> {
    let frames: Vec<(&str, &[u8])> = sealed.iter().map(|(id, bytes)| (id.as_str(), bytes.as_slice())).collect();
    let (mut named, mut parts, mut part_of) = (Vec::new(), Vec::new(), HashMap::new());
    for (n, held) in (0u32..).zip(part::split(&frames)?) {
        part_of.extend(held.iter().map(|(id, _)| (*id, n)));
        let bytes = part::pack(&held)?;
        let sha256 = canon::sha256_hex(&bytes);
        let version_id = wire::part_version_id(collection, 0, n, &sha256);
        named.push(PartRef { n, version_id, bytes: bytes.len() as u64, sha256: sha256.clone() });
        parts.push(PartData { n, data: canon::b64u(&bytes), sha256 });
    }
    for record in records {
        if let Some(n) = part_of.get(record.record_id.as_str()) {
            record.part = *n;
        }
    }
    Ok((named, parts))
}

fn member_list(founder: &Founder<'_>, sealing: &Sealing<'_>, me: &str) -> Option<MemberList> {
    let public = canon::public_of(founder.seed);
    let box_key = jekt_seal::box_public(founder.seed)?;
    let sealed = keys::seal_for(&sealing.key, &sealing.secret, founder.collection, FIRST_EPOCH, &public, box_key)?;
    let member = Member { key_id: me.to_string(), pk: canon::b64u(&public), xpk: Some(canon::b64u(&box_key)), kind: MemberKind::Desktop, sealed: Some(sealed) };
    let list = MemberList {
        v: 1,
        collection: founder.collection.to_string(),
        seq: 1,
        prev: chain::zeros(),
        members: vec![member],
        anchor: None,
        rv: None,
        signer: me.to_string(),
        sig: String::new(),
    };
    list.sign(founder.seed)
}

/// The founding push of a cloud copy holding `items`.
pub fn founding(founder: &Founder<'_>, items: &[Item<'_>]) -> Result<Founding, NotBuilt> {
    if items.len() > MAX_RECORDS {
        return Err(NotBuilt::TooLarge(TooLarge::Records));
    }
    let me = key_id(&canon::public_of(founder.seed));
    let sealing = Sealing::new(founder.collection).ok_or(NotBuilt::Failed)?;
    let (mut records, sealed) = seal_all(&sealing, &me, items)?;
    let (named, parts) = in_parts(founder.collection, &mut records, &sealed).map_err(NotBuilt::TooLarge)?;
    let list = member_list(founder, &sealing, &me).ok_or(NotBuilt::Failed)?;
    let head = Head {
        v: 1,
        collection: founder.collection.to_string(),
        generation: 1,
        kind: HeadKind::Members,
        prev: chain::zeros(),
        epoch: FIRST_EPOCH,
        members_ref: list.hash().ok_or(NotBuilt::Failed)?,
        parts: named,
        rec_count: records.len() as u64,
        rec_digest: wire::rec_digest(&records).ok_or(NotBuilt::Failed)?,
        recovery_ref: None,
        signer: me,
        sig: String::new(),
    };
    let head = head.sign(founder.seed).ok_or(NotBuilt::Failed)?;
    let mark = chain::founding(founder.collection, &head, &list).map_err(|_| NotBuilt::Failed)?;
    chain::headers_of(&head, &records).map_err(|_| NotBuilt::Failed)?;
    let push = Push { base_generation: 0, head, member_list: Some(list), records, parts };
    Ok(Founding { push, mark, key: sealing.key })
}

#[cfg(test)]
#[path = "push_tests.rs"]
mod tests;

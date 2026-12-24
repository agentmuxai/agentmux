// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The signed documents of a cloud Vault: the list of its machines, and the head that names what the Vault holds at one
//! generation. A document is read with exactly its own fields: one with more, or fewer, is refused.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};

use super::canon;
use super::part::{MAX_PARTS, MAX_PART_BYTES, MAX_RECORDS};

pub const LABEL_HEAD: &str = "av-head-v1";
pub const LABEL_MEMBERS: &str = "av-members-v1";
const LABEL_RECORDS: &str = "av-recs-v1";
const LABEL_PART_TOKEN: &str = "av-part-token-v1";

/// The most machines a member list names.
pub const MAX_MEMBERS: usize = 20;

/// The most a member's sealed copy of the Vault's key may hold.
const MAX_SEALED_BYTES: usize = 4096;

/// A field that may be `null` but may not be left out: a document that omits one is not the document that was signed.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    Option::deserialize(d)
}

/// Whether `text` is a SHA-256 in lower-case hex.
fn is_digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// What a machine's signing key is known by.
pub fn key_id(public: &[u8; 32]) -> String {
    canon::sha256_hex(public)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemberKind {
    Desktop,
    Recovery,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub key_id: String,
    pub pk: String,
    /// The key the Vault's key is sealed to.
    #[serde(deserialize_with = "present")]
    pub xpk: Option<String>,
    pub kind: MemberKind,
    #[serde(deserialize_with = "present")]
    pub sealed: Option<String>,
}

impl Member {
    /// The member's signing key, when it is one and its id is its hash.
    pub fn public(&self) -> Option<[u8; 32]> {
        canon::from_b64u::<32>(&self.pk).filter(|public| key_id(public) == self.key_id)
    }

    /// Whether what is given of the sealing key and the sealed copy has the right shape.
    fn shaped(&self) -> bool {
        let xpk = self.xpk.as_deref().map_or(true, |k| canon::from_b64u::<32>(k).is_some());
        let sealed = self.sealed.as_deref().map_or(true, |s| canon::b64u_len(s).is_some_and(|n| (1..=MAX_SEALED_BYTES).contains(&n)));
        xpk && sealed
    }
}

/// Where a machine's reading of a Vault starts: the head the machine that let it in had checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    pub generation: u64,
    pub head_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemberList {
    pub v: u32,
    pub collection: String,
    pub seq: u64,
    /// The hash of the list before; zeros for the first.
    pub prev: String,
    /// In the order of their key ids.
    pub members: Vec<Member>,
    #[serde(deserialize_with = "present")]
    pub anchor: Option<Anchor>,
    #[serde(deserialize_with = "present")]
    pub rv: Option<String>,
    pub signer: String,
    pub sig: String,
}

impl MemberList {
    pub fn sign(mut self, seed: &[u8; 32]) -> Option<MemberList> {
        self.sig = canon::sign(seed, LABEL_MEMBERS, &self)?;
        Some(self)
    }

    pub fn hash(&self) -> Option<String> {
        canon::hash(LABEL_MEMBERS, self)
    }

    pub fn member(&self, key_id: &str) -> Option<&Member> {
        self.members.iter().find(|m| m.key_id == key_id)
    }

    pub fn signature_is(&self, public: &[u8; 32]) -> bool {
        canon::verify(public, LABEL_MEMBERS, self, &self.sig)
    }

    /// Whether the list is one a Vault can have: 1 to 20 machines in key order, none twice, each id the hash of its
    /// key, at least one desktop and at most one recovery key.
    pub fn well_formed(&self) -> bool {
        let count = |kind: MemberKind| self.members.iter().filter(|m| m.kind == kind).count();
        self.v == 1
            && self.seq >= 1
            && (1..=MAX_MEMBERS).contains(&self.members.len())
            && self.members.windows(2).all(|pair| pair[0].key_id < pair[1].key_id)
            && self.members.iter().all(|m| m.public().is_some() && m.shaped())
            && is_digest(&self.prev)
            && self.anchor.as_ref().map_or(true, |a| is_digest(&a.head_hash))
            && self.rv.as_deref().map_or(true, is_digest)
            && count(MemberKind::Desktop) >= 1
            && count(MemberKind::Recovery) <= 1
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HeadKind {
    /// Records changed.
    Data,
    /// The member list changed, under the same key.
    Members,
    /// The member list and the key changed, and every part was sealed again.
    Epoch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartRef {
    pub n: u32,
    #[serde(rename = "versionId")]
    pub version_id: String,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Head {
    pub v: u32,
    pub collection: String,
    pub generation: u64,
    pub kind: HeadKind,
    /// The hash of the head before; zeros for the first.
    pub prev: String,
    pub epoch: u32,
    /// The hash of the member list this head stands on.
    pub members_ref: String,
    pub parts: Vec<PartRef>,
    pub rec_count: u64,
    pub rec_digest: String,
    #[serde(deserialize_with = "present")]
    pub recovery_ref: Option<String>,
    pub signer: String,
    pub sig: String,
}

impl Head {
    pub fn sign(mut self, seed: &[u8; 32]) -> Option<Head> {
        self.sig = canon::sign(seed, LABEL_HEAD, &self)?;
        Some(self)
    }

    pub fn hash(&self) -> Option<String> {
        canon::hash(LABEL_HEAD, self)
    }

    pub fn signature_is(&self, public: &[u8; 32]) -> bool {
        canon::verify(public, LABEL_HEAD, self, &self.sig)
    }

    /// Whether the head is one a Vault can have: its digests are digests, its parts are numbered once each and in
    /// order and are within the limits on their number and size, and it counts no more records than a Vault may hold.
    pub fn well_formed(&self) -> bool {
        self.v == 1
            && self.generation >= 1
            && self.epoch >= 1
            && self.rec_count <= MAX_RECORDS as u64
            && self.parts.windows(2).all(|pair| pair[0].n < pair[1].n)
            && self.parts.iter().all(|p| (p.n as usize) < MAX_PARTS && (1..=MAX_PART_BYTES as u64).contains(&p.bytes) && is_digest(&p.sha256))
            && [&self.prev, &self.members_ref, &self.rec_digest].into_iter().all(|d| is_digest(d))
            && self.recovery_ref.as_deref().map_or(true, is_digest)
    }
}

/// A record's header as the cloud keeps it in the clear.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordHeader {
    pub record_id: String,
    pub version: String,
    #[serde(deserialize_with = "present")]
    pub base: Option<String>,
    pub origin: String,
    pub seq: u64,
    pub epoch: u32,
    pub tombstone: bool,
    /// The length of the sealed record in its part.
    pub size: u64,
    pub part: u32,
}

impl RecordHeader {
    fn row(&self) -> Value {
        json!([self.record_id, self.version, self.base, self.origin, self.seq, self.tombstone, self.size, self.part])
    }
}

/// The digest a head carries of every record header it stands for, in record order. Nothing when a record is named
/// twice or a header cannot be encoded.
pub fn rec_digest(headers: &[RecordHeader]) -> Option<String> {
    let mut sorted: Vec<&RecordHeader> = headers.iter().collect();
    sorted.sort_by(|a, b| a.record_id.cmp(&b.record_id));
    if sorted.windows(2).any(|pair| pair[0].record_id == pair[1].record_id) {
        return None;
    }
    canon::hash(LABEL_RECORDS, &Value::Array(sorted.into_iter().map(RecordHeader::row).collect()))
}

/// The name a new version of part `n` has, from the generation its push starts from and the sealed bytes.
pub fn part_version_id(collection: &str, base_generation: u64, n: u32, sealed_sha256: &str) -> String {
    let text = [LABEL_PART_TOKEN, collection, &base_generation.to_string(), &n.to_string(), sealed_sha256].join("\0");
    let t = canon::sha256_hex(text.as_bytes());
    format!("{}-{}-{}-{}-{}", &t[0..8], &t[8..12], &t[12..16], &t[16..20], &t[20..32])
}

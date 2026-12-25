// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! One record of a cloud copy, sealed and opened. It is the Vault's record seal (`vault::sync_seal`) under a prefix of its
//! own, bound to the collection, the id the record goes by ([`super::ids`]), its version, its base and the epoch. A record
//! is taken only if it opens at the place its header names, its inner id makes that id, and it is a tombstone exactly when
//! its header says so.
//!
//! The head's signature covers every header field, `origin`, `seq` and `part` among them: the headers are checked against
//! the head ([`super::chain::headers_of`]) before a record is opened.

use zeroize::Zeroizing;

use super::chain::Refused;
use super::ids::{self, IdSecret};
use super::wire::RecordHeader;
use crate::backend::vault::seal::Key;
use crate::backend::vault::sync_seal::{self, Place, Version};

/// The first part of what the seal binds: a record sealed for a machine's log does not open as a cloud one, nor the reverse.
pub const AAD_PREFIX: &str = "agentmux-vault-cloud-v1";

/// What a record carries. A deletion is said outright, never read from an empty body.
#[derive(Clone, Copy)]
pub enum Content<'a> {
    /// Never empty.
    Body(&'a [u8]),
    Tombstone,
}

/// A record to be sealed for a cloud copy.
pub struct Plain<'a> {
    /// The id this machine knows it by.
    pub id: &'a str,
    pub version: &'a Version,
    pub base: Option<&'a Version>,
    pub content: Content<'a>,
}

/// The id a sealed record goes by, and its bytes.
pub struct Sealed {
    pub record_id: String,
    pub sealed: Vec<u8>,
}

/// A record that was opened: the id this machine knows it by, the versions its seal is bound to, and its body (empty for
/// a tombstone).
pub struct Opened {
    pub id: String,
    pub version: Version,
    pub base: Option<Version>,
    pub body: Zeroizing<Vec<u8>>,
}

pub fn seal(key: &Key, secret: &IdSecret, collection: &str, epoch: u32, record: &Plain<'_>) -> Result<Sealed, String> {
    let body: &[u8] = match record.content {
        Content::Tombstone => &[],
        Content::Body([]) => return Err("a record with an empty body is not sealed".to_string()),
        Content::Body(body) => body,
    };
    let record_id = secret.outer(record.id);
    let place = Place { vault: collection, record: &record_id, version: record.version, base: record.base, epoch };
    let sealed = sync_seal::seal_raw_with(AAD_PREFIX, key, &place, &ids::inside(record.id, body))?;
    Ok(Sealed { record_id, sealed })
}

/// A version from the text a header carries (`Version::text`), and only from exactly that text.
pub(super) fn version(text: &str) -> Option<Version> {
    let mut parts = text.splitn(3, '.');
    let version = Version::new(parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?);
    (version.text() == text).then_some(version)
}

/// The record `header` names, from its sealed bytes.
pub fn open(key: &Key, secret: &IdSecret, collection: &str, header: &RecordHeader, sealed: &[u8]) -> Result<Opened, Refused> {
    if header.size != sealed.len() as u64 {
        return Err(Refused::Contents);
    }
    let own = version(&header.version).ok_or(Refused::Contents)?;
    let base = match &header.base {
        Some(text) => Some(version(text).ok_or(Refused::Contents)?),
        None => None,
    };
    let place = Place { vault: collection, record: &header.record_id, version: &own, base: base.as_ref(), epoch: header.epoch };
    let plain = sync_seal::open_raw_with(AAD_PREFIX, key, &place, sealed).map_err(|_| Refused::Contents)?;
    let (id, body) = ids::open_inside(secret, &header.record_id, &plain)?;
    if body.is_empty() != header.tombstone {
        return Err(Refused::Contents);
    }
    Ok(Opened { id: id.to_string(), version: own, base, body: Zeroizing::new(body.to_vec()) })
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;

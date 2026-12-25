// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The push that writes changes to a founded copy. The records that are new or changed are sealed and put in parts; every
//! other record and part stays as it is, and the head follows the one this machine has checked. A record the copy already
//! holds at that version is left out, and none is dropped: the service keeps every record it has been given. What is built
//! passes the checks a reader applies before it is handed back, and a copy that would no longer fit is not built in part.
//!
//! A version the copy holds is written over only by a later one made on top of it, or by one the caller says its merge
//! keeps current over it. The second is needed because the merge ([`crate::backend::vault::sync_merge`]) keeps one of two
//! changes made apart with that change's own base, and keeps a value over a later delete that had not seen it: neither
//! can be told from a change that was never merged.

use std::collections::{BTreeMap, BTreeSet};

use super::chain::{self, Mark};
use super::ids::IdSecret;
use super::part::{self, TooLarge, LENGTH_BYTES, MAX_PARTS, MAX_PART_BYTES, MAX_RECORDS};
use super::push::{Item, NotBuilt, PartData, Push};
use super::read::Snapshot;
use super::record::{self, Content, Plain};
use super::wire::{self, key_id, Head, HeadKind, PartRef, RecordHeader};
use super::{canon, keys};
use crate::backend::vault::seal::Key;
use crate::backend::vault::sync_seal::Version;

/// A push on a founded copy, and the mark this machine holds once the service has taken it.
pub struct Written {
    pub push: Push,
    pub mark: Mark,
}

/// A version the copy holds that the caller has merged: what it gives for that record is what the merge keeps current.
pub struct Merged<'a> {
    pub id: &'a str,
    pub version: &'a Version,
}

/// Whether `item` may take the place of the version `held`.
fn replaces(item: &Item<'_>, held: &Version, merged: &[Merged<'_>]) -> bool {
    let built_on_it = *item.version > *held && item.base.is_some_and(|base| base >= held);
    built_on_it || merged.iter().any(|m| m.id == item.id && m.version == held)
}

/// A record of the copy as it will be after the push.
struct Held {
    header: RecordHeader,
    sealed: Vec<u8>,
}

/// The records of a copy by the id they go by outside their seal.
type Records = BTreeMap<String, Held>;

/// What the changes are sealed with.
struct Sealing<'a> {
    collection: &'a str,
    epoch: u32,
    key: Key,
    secret: IdSecret,
    origin: String,
}

fn framed(sealed: &[u8]) -> usize {
    LENGTH_BYTES + sealed.len()
}

/// Every record of `from`, out of parts that are the ones its head names.
fn records_of(from: &Snapshot) -> Option<Records> {
    chain::headers_of(&from.head, &from.headers).ok()?;
    let mut records = Records::new();
    for named in &from.head.parts {
        let bytes = from.parts.get(&named.n)?;
        chain::part_of(&from.head, named.n, bytes).ok()?;
        for (header, sealed) in part::unpack(bytes, &from.headers, named.n)? {
            records.insert(header.record_id.clone(), Held { header: header.clone(), sealed: sealed.to_vec() });
        }
    }
    Some(records)
}

/// Seals `changes` over `records`. Gives the ids of the ones that differ from what was held, each with the part it was in.
fn seal_changes(
    records: &mut Records,
    sealing: &Sealing<'_>,
    changes: &[Item<'_>],
    merged: &[Merged<'_>],
) -> Result<BTreeMap<String, Option<u32>>, NotBuilt> {
    let (mut changed, mut named) = (BTreeMap::new(), BTreeSet::new());
    for item in changes {
        let plain = Plain { id: item.id, version: item.version, base: item.base, content: item.content };
        let record = record::seal(&sealing.key, &sealing.secret, sealing.collection, sealing.epoch, &plain).map_err(|_| NotBuilt::Failed)?;
        if !named.insert(record.record_id.clone()) {
            return Err(NotBuilt::Failed);
        }
        let version = item.version.text();
        if let Some(held) = records.get(&record.record_id) {
            if held.header.version == version {
                continue;
            }
            let theirs = record::version(&held.header.version).ok_or(NotBuilt::Failed)?;
            if !replaces(item, &theirs, merged) {
                return Err(NotBuilt::MergeFirst);
            }
        }
        if framed(&record.sealed) > MAX_PART_BYTES {
            return Err(NotBuilt::TooLarge(TooLarge::Part));
        }
        let header = RecordHeader {
            record_id: record.record_id.clone(),
            version,
            base: item.base.map(|base| base.text()),
            origin: sealing.origin.clone(),
            seq: item.seq,
            epoch: sealing.epoch,
            tombstone: matches!(item.content, Content::Tombstone),
            size: record.sealed.len() as u64,
            part: 0,
        };
        let was = records.insert(record.record_id.clone(), Held { header, sealed: record.sealed }).map(|held| held.header.part);
        changed.insert(record.record_id, was);
    }
    Ok(changed)
}

/// Gives every changed record a part: the one it was in if it still fits there, else the first with room, else a new one.
/// Gives the parts whose bytes change. Nothing when that needs more parts than a Vault may have.
fn place(records: &mut Records, changed: &BTreeMap<String, Option<u32>>, parts: usize) -> Option<BTreeSet<u32>> {
    let mut used = vec![0usize; parts];
    for (id, held) in records.iter() {
        if !changed.contains_key(id) {
            *used.get_mut(held.header.part as usize)? += framed(&held.sealed);
        }
    }
    let (mut dirty, mut moved) = (BTreeSet::new(), Vec::new());
    // Records that stay are placed first, so a part whose records all changed keeps at least one of them.
    for (id, was) in changed {
        let held = records.get_mut(id)?;
        let Some(n) = *was else {
            moved.push(id);
            continue;
        };
        dirty.insert(n);
        let room = used.get_mut(n as usize)?;
        if *room + framed(&held.sealed) <= MAX_PART_BYTES {
            *room += framed(&held.sealed);
            held.header.part = n;
        } else {
            moved.push(id);
        }
    }
    for id in moved {
        let held = records.get_mut(id)?;
        let size = framed(&held.sealed);
        let first_with_room = used.iter().position(|taken| taken + size <= MAX_PART_BYTES);
        let n = match first_with_room {
            Some(n) => n,
            None if used.len() < MAX_PARTS => {
                used.push(0);
                used.len() - 1
            }
            None => return None,
        };
        used[n] += size;
        held.header.part = n as u32;
        dirty.insert(n as u32);
    }
    Some(dirty)
}

/// Packs every record anew, for when the parts as they are leave no room. Every part changes.
fn repack(records: &mut Records) -> Result<BTreeSet<u32>, TooLarge> {
    let frames: Vec<(&str, &[u8])> = records.iter().map(|(id, held)| (id.as_str(), held.sealed.as_slice())).collect();
    let part_of: Vec<(String, u32)> =
        (0u32..).zip(part::split(&frames)?).flat_map(|(n, held)| held.into_iter().map(move |(id, _)| (id.to_string(), n))).collect();
    let mut dirty = BTreeSet::new();
    for (id, n) in part_of {
        if let Some(held) = records.get_mut(&id) {
            held.header.part = n;
            dirty.insert(n);
        }
    }
    Ok(dirty)
}

/// The parts of the next head as it names them, and the bytes of the ones that changed.
fn parts_of(from: &Snapshot, records: &Records, dirty: &BTreeSet<u32>) -> Option<(Vec<PartRef>, Vec<PartData>)> {
    let count = records.values().map(|held| held.header.part + 1).max().unwrap_or(0);
    let (mut named, mut sent) = (Vec::new(), Vec::new());
    for n in 0..count {
        if !dirty.contains(&n) {
            named.push(from.head.parts.iter().find(|p| p.n == n)?.clone());
            continue;
        }
        let held: Vec<(&str, &[u8])> =
            records.iter().filter(|(_, r)| r.header.part == n).map(|(id, r)| (id.as_str(), r.sealed.as_slice())).collect();
        if held.is_empty() {
            return None;
        }
        let bytes = part::pack(&held).ok()?;
        let sha256 = canon::sha256_hex(&bytes);
        let version_id = wire::part_version_id(&from.head.collection, from.head.generation, n, &sha256);
        named.push(PartRef { n, version_id, bytes: bytes.len() as u64, sha256: sha256.clone() });
        sent.push(PartData { n, data: canon::b64u(&bytes), sha256 });
    }
    Some((named, sent))
}

/// The push that writes `changes` to the copy `from`, which is the one `mark` has checked, signed by the machine `seed`
/// is the key of. `merged` names the versions of the copy the caller's merge went over.
pub fn changes(seed: &[u8; 32], mark: &Mark, from: &Snapshot, changes: &[Item<'_>], merged: &[Merged<'_>]) -> Result<Written, NotBuilt> {
    if from.head.hash().as_deref() != Some(mark.head_hash.as_str()) {
        return Err(NotBuilt::Failed);
    }
    let me = key_id(&canon::public_of(seed));
    let sealed = mark.members.member(&me).and_then(|member| member.sealed.as_deref()).ok_or(NotBuilt::Failed)?;
    let (key, secret) = keys::open_mine(sealed, &from.head.collection, mark.epoch, seed).ok_or(NotBuilt::Failed)?;
    let sealing = Sealing { collection: &from.head.collection, epoch: mark.epoch, key, secret, origin: me.clone() };
    let mut records = records_of(from).ok_or(NotBuilt::Failed)?;
    let changed = seal_changes(&mut records, &sealing, changes, merged)?;
    if changed.is_empty() {
        return Err(NotBuilt::Nothing);
    }
    if records.len() > MAX_RECORDS {
        return Err(NotBuilt::TooLarge(TooLarge::Records));
    }
    let dirty = match place(&mut records, &changed, from.head.parts.len()) {
        Some(dirty) => dirty,
        None => repack(&mut records).map_err(NotBuilt::TooLarge)?,
    };
    let (named, parts) = parts_of(from, &records, &dirty).ok_or(NotBuilt::Failed)?;

    // Only a header that differs from the copy's is sent; the head's digest still covers every one.
    let before: BTreeMap<&str, &RecordHeader> = from.headers.iter().map(|h| (h.record_id.as_str(), h)).collect();
    let headers: Vec<RecordHeader> = records.into_values().map(|held| held.header).collect();
    let sent: Vec<RecordHeader> = headers.iter().filter(|h| before.get(h.record_id.as_str()) != Some(h)).cloned().collect();
    let head = Head {
        v: 1,
        collection: from.head.collection.clone(),
        generation: mark.generation.checked_add(1).ok_or(NotBuilt::Failed)?,
        kind: HeadKind::Data,
        prev: mark.head_hash.clone(),
        epoch: mark.epoch,
        members_ref: from.head.members_ref.clone(),
        parts: named,
        rec_count: headers.len() as u64,
        rec_digest: wire::rec_digest(&headers).ok_or(NotBuilt::Failed)?,
        recovery_ref: from.head.recovery_ref.clone(),
        signer: me,
        sig: String::new(),
    };
    let head = head.sign(seed).ok_or(NotBuilt::Failed)?;
    let after = mark.next(&head, None).map_err(|_| NotBuilt::Failed)?;
    chain::headers_of(&head, &headers).map_err(|_| NotBuilt::Failed)?;
    let push = Push { base_generation: mark.generation, head, member_list: None, records: sent, parts };
    Ok(Written { push, mark: after })
}

#[cfg(test)]
#[path = "write_tests.rs"]
mod tests;

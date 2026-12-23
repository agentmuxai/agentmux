// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! What a machine checks before it believes a head. It holds a mark, the last head it checked with the member list
//! that head stands on, and moves it forward one generation at a time. Nothing the service says is taken on its word.
//! In a list that is believed every member, a desktop or a recovery key, has a 32-byte sealing key and its own sealed
//! copy of the Vault's key.

use super::canon;
use super::wire::{rec_digest, Head, HeadKind, Member, MemberKind, MemberList, RecordHeader};

/// Why a head, or what came with it, is not believed. Nothing of a refused read is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// Not a head or list of this Vault, or not one that can exist.
    Malformed,
    /// Older than what this machine has checked.
    Older,
    /// Another head at a generation this machine has checked.
    Fork,
    /// It does not follow on from the head or the list this machine holds.
    Gap,
    /// The key epoch moved when it may not, or did not when it must.
    Epoch,
    /// The list it stands on is not the one that was given or held.
    Members,
    /// Not signed by a machine that was in the Vault.
    Signer,
    /// The record headers or a part are not what the head names.
    Contents,
}

/// The last head this machine checked. It is the floor for everything read after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub generation: u64,
    pub head_hash: String,
    pub epoch: u32,
    pub members: MemberList,
}

/// The `prev` of a first head or list.
pub(super) fn zeros() -> String {
    "0".repeat(64)
}

/// The signing key of the desktop `key_id` in `list`.
fn signer_key(list: &MemberList, key_id: &str) -> Result<[u8; 32], Refused> {
    list.member(key_id).filter(|m| m.kind == MemberKind::Desktop).and_then(Member::public).ok_or(Refused::Signer)
}

/// Whether every member of `list` can be given the Vault's key and has been.
fn keyed(list: &MemberList) -> bool {
    list.members.iter().all(|m| m.xpk.is_some() && m.sealed.is_some())
}

/// The mark a new Vault starts with: its first head and list, both signed by the one machine in it.
pub fn founding(collection: &str, head: &Head, list: &MemberList) -> Result<Mark, Refused> {
    let first = head.well_formed()
        && head.collection == collection
        && list.collection == collection
        && head.generation == 1
        && head.kind == HeadKind::Members
        && head.epoch == 1
        && head.prev == zeros()
        && list.seq == 1
        && list.prev == zeros()
        && list.well_formed()
        && keyed(list)
        && list.members.len() == 1;
    if !first {
        return Err(Refused::Malformed);
    }
    if head.signer != list.signer {
        return Err(Refused::Signer);
    }
    let public = signer_key(list, &head.signer)?;
    if !list.signature_is(&public) || !head.signature_is(&public) {
        return Err(Refused::Signer);
    }
    if list.hash().as_deref() != Some(head.members_ref.as_str()) {
        return Err(Refused::Members);
    }
    mark_of(head, list.clone())
}

fn mark_of(head: &Head, members: MemberList) -> Result<Mark, Refused> {
    let head_hash = head.hash().ok_or(Refused::Malformed)?;
    Ok(Mark { generation: head.generation, head_hash, epoch: head.epoch, members })
}

impl Mark {
    /// Checks a head read at or below the mark: only the very head this machine holds is believed.
    pub fn same(&self, head: &Head) -> Result<(), Refused> {
        if head.generation < self.generation {
            return Err(Refused::Older);
        }
        if head.generation > self.generation {
            return Err(Refused::Gap);
        }
        match head.hash() {
            Some(hash) if hash == self.head_hash => Ok(()),
            _ => Err(Refused::Fork),
        }
    }

    /// The mark after `head`, the next generation. `list` is the new member list of a head that changes it, and is
    /// absent for a head that changes records only.
    pub fn next(&self, head: &Head, list: Option<&MemberList>) -> Result<Mark, Refused> {
        if head.generation <= self.generation {
            return self.same(head).map(|()| self.clone());
        }
        if !head.well_formed() || head.collection != self.members.collection {
            return Err(Refused::Malformed);
        }
        if Some(head.generation) != self.generation.checked_add(1) || head.prev != self.head_hash {
            return Err(Refused::Gap);
        }
        let epoch = match head.kind {
            HeadKind::Epoch => self.epoch.checked_add(1),
            HeadKind::Data | HeadKind::Members => Some(self.epoch),
        };
        if epoch != Some(head.epoch) {
            return Err(Refused::Epoch);
        }
        // The signer is judged by the list held before this head, so no machine admits itself.
        let public = signer_key(&self.members, &head.signer)?;
        if !head.signature_is(&public) {
            return Err(Refused::Signer);
        }
        let members = self.members_after(head, list, &public)?;
        mark_of(head, members)
    }

    fn members_after(&self, head: &Head, list: Option<&MemberList>, public: &[u8; 32]) -> Result<MemberList, Refused> {
        let held = self.members.hash().ok_or(Refused::Malformed)?;
        let Some(list) = list else {
            let unchanged = head.kind == HeadKind::Data && head.members_ref == held;
            return if unchanged { Ok(self.members.clone()) } else { Err(Refused::Members) };
        };
        if head.kind == HeadKind::Data || list.hash().as_deref() != Some(head.members_ref.as_str()) {
            return Err(Refused::Members);
        }
        if list.collection != self.members.collection || !list.well_formed() || !keyed(list) {
            return Err(Refused::Malformed);
        }
        if Some(list.seq) != self.members.seq.checked_add(1) || list.prev != held {
            return Err(Refused::Gap);
        }
        if list.signer != head.signer || !list.signature_is(public) {
            return Err(Refused::Signer);
        }
        // A machine's key and kind are its own for as long as its id is listed.
        let kept = list.members.iter().all(|m| self.members.member(&m.key_id).map_or(true, |was| was.pk == m.pk && was.kind == m.kind));
        if !kept {
            return Err(Refused::Members);
        }
        Ok(list.clone())
    }
}

/// Checks the record headers of a generation against its head: how many, their digest, their epoch, and that each is
/// in a part the head names.
pub fn headers_of(head: &Head, headers: &[RecordHeader]) -> Result<(), Refused> {
    let agree = headers.len() as u64 == head.rec_count
        && headers.iter().all(|h| h.epoch == head.epoch && head.parts.iter().any(|p| p.n == h.part))
        && rec_digest(headers).as_deref() == Some(head.rec_digest.as_str());
    if agree {
        Ok(())
    } else {
        Err(Refused::Contents)
    }
}

/// Checks a part's bytes against what the head names for part `n`.
pub fn part_of(head: &Head, n: u32, bytes: &[u8]) -> Result<(), Refused> {
    let named = head.parts.iter().find(|p| p.n == n).ok_or(Refused::Contents)?;
    if named.bytes == bytes.len() as u64 && named.sha256 == canon::sha256_hex(bytes) {
        Ok(())
    } else {
        Err(Refused::Contents)
    }
}

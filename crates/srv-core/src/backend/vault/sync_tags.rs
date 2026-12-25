// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The tags a merge may add to an entry, and the record that carries one to the other machines.
//!
//! Where two changes of an entry were made apart, the entry takes from the other side only the tags in [`MERGE_ADDS`]:
//! those that make the Vault ask the person more. Any other tag stays as the entry's current value has it, so a tag added
//! to the Vault later is not merged until it is listed there.
//!
//! A tag added this way goes to the other machines on its own, as the record named for the entry and the tag. It holds no
//! value and writes no entry, so it never brings back one that was deleted. When the person takes such a tag off, the
//! record is ended.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::login_tags::{has_tag, MASTER_TAG};
use super::no_card::PERSON_ONLY_TAG;
use super::sync_capture;
use super::sync_capture_kinds as kinds;
use super::sync_store::links_of;
use super::sync_take::{open_body, Effect, Taker};
use crate::backend::storage::vault_sync::TakeWrite;
use crate::backend::user_sync::record::Record;

/// The tags a merge may add.
const MERGE_ADDS: [&str; 2] = [MASTER_TAG, PERSON_ONLY_TAG];

pub(super) fn may_merge(tag: &str) -> bool {
    MERGE_ADDS.contains(&tag)
}

/// `current`, with the tags of `other` that a merge may add and that it lacks.
pub(super) fn merge_tags(current: &[String], other: &[String]) -> Vec<String> {
    let mut out = current.to_vec();
    for tag in MERGE_ADDS {
        if has_tag(other, tag) && !has_tag(&out, tag) {
            out.push(tag.to_string());
        }
    }
    out
}

/// A tag added by a merge, as a sync record carries it, sealed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagBody {
    /// A link id of the entry.
    pub entry_id: String,
    pub tag: String,
}

/// Whether `id` has the shape of a tag's record id: `t-` and 32 lowercase hex characters.
pub fn is_record_id(id: &str) -> bool {
    id.strip_prefix("t-").is_some_and(|h| h.len() == 32 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

/// A tag's record id: `t-` and 32 hex characters of a hash over the entry and the tag, the same on every machine.
pub fn record_id(entry_id: &str, tag: &str) -> String {
    let mut h = Sha256::new();
    for part in [entry_id, tag] {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part.as_bytes());
    }
    let digest = h.finalize();
    let hex: String = digest.iter().take(16).map(|b| format!("{b:02x}")).collect();
    format!("t-{hex}")
}

impl Taker<'_> {
    /// A tag record, or the end of one, that is now the record's current state.
    pub(super) fn tag(&self, rec: &Record) -> Result<Effect, String> {
        let h = &rec.header;
        if h.tombstone {
            // Taken off: it is no longer kept on by itself here. The entry's own record says what the entry has.
            self.forget_tag(&h.collection, &h.record)?;
            return Ok(Effect::None);
        }
        let body: TagBody = open_body(self.ring, rec)?;
        if record_id(&body.entry_id, &body.tag) != h.record || !may_merge(&body.tag) {
            return Ok(Effect::Skipped("not a tag a merge adds".to_string()));
        }
        let _writing = super::write_lock();
        let store = self.store;
        let local_vault = super::sharing::vault_of(store, &h.collection);
        let entry = store.vault_entry_of_link(&body.entry_id).map_err(|e| e.to_string())?;
        let row = match entry {
            Some(id) => store.vault_get_any(&id).map_err(|e| e.to_string())?,
            None => None,
        };
        let Some(row) = row.filter(|r| r.vault_id == local_vault) else {
            kinds::wait_grant(store, &h.collection, &h.record, &body.entry_id)?;
            return Ok(Effect::Skipped("a tag waits until its entry is here".to_string()));
        };
        let mut tags: Vec<String> = serde_json::from_str(&row.tags).unwrap_or_default();
        let added = !has_tag(&tags, &body.tag);
        if added {
            tags.push(body.tag.clone());
            let mut next = row.clone();
            next.tags = serde_json::to_string(&tags).map_err(|e| e.to_string())?;
            let links = links_of(store, &row.id)?;
            let write = TakeWrite { row: &next, was: Some(&row), primary: links.primary.as_deref(), aliases: &links.aliases, revive: None, kept: &[] };
            // Asked before the write: a change made here that is in no log yet stays unseen, so the next capture sends it.
            let unsent = sync_capture::changed_since_seen(store, &row, self.key, self.profiles)?;
            if !store.vault_take_write(&write).map_err(|e| e.to_string())? {
                return Err("the entry was changed here while its tag was taken, so nothing was overwritten".to_string());
            }
            // Only for an entry that has been written: one that has not is still to go.
            let written = sync_capture::identity_of(store, &row.id)?.filter(|(vault, _)| !vault.is_empty());
            if let (false, Some((_, mine))) = (unsent, written) {
                sync_capture::mark_seen(store, &next, &mine, self.key, self.profiles)?;
            }
        }
        kinds::note_merged_tag(&store.conn().lock().unwrap_or_else(|e| e.into_inner()), &h.collection, &row.id, &body.tag, true)?;
        Ok(if added { Effect::Wrote { entry: row.id } } else { Effect::None })
    }

    /// Ends what this machine keeps of the tag whose record is `record`.
    fn forget_tag(&self, vault: &str, record: &str) -> Result<(), String> {
        let noted = kinds::all_merged_tags(&self.store.conn().lock().unwrap_or_else(|e| e.into_inner()), vault)?;
        for (entry, tag, _) in noted {
            if links_of(self.store, &entry)?.ids().iter().any(|id| record_id(id, &tag) == record) {
                kinds::drop_merged_tag(&self.store.conn().lock().unwrap_or_else(|e| e.into_inner()), vault, &entry, &tag)?;
            }
        }
        kinds::forget_grant(self.store, vault, record)
    }
}

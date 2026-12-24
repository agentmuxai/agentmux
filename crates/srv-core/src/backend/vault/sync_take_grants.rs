// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A site grant from another machine, taken into the store: the half of [`super::sync_take`] for the records
//! [`super::sync_capture_kinds`] writes.
//!
//! A grant record names its entry by the record the entry is written under, so it finds the entry here by any of the entry's
//! link ids. It applies only to the entry it was made for (`GrantBody::applies_to`: the same `created_at`), so a re-made entry
//! of the same name does not take the site. A grant that arrives before its entry waits, and is applied when the entry is
//! taken. A revoke is a tombstone of the grant's record, which says neither entry nor site: the grants here that have that
//! record id, under any id of their entry, are the ones it ends.

use super::sync_adapter::Kind;
use super::sync_capture_kinds as kinds;
use super::sync_grant::{self, GrantBody};
use super::sync_seal::Version;
use super::sync_store::links_of;
use super::sync_take::{open_body, Effect, Taker};
use crate::backend::user_sync::log;
use crate::backend::user_sync::record::Record;

impl Taker<'_> {
    /// A grant record, or the revoke of one, that is now the record's current state.
    pub(super) fn grant(&self, rec: &Record) -> Result<Effect, String> {
        let h = &rec.header;
        if h.tombstone {
            return self.revoke(rec);
        }
        let body: GrantBody = open_body(self.ring, rec)?;
        if body.record_id() != h.record {
            return Ok(Effect::Skipped("a grant whose id is not its entry's and its site's".to_string()));
        }
        // Only a site is granted from another machine: a key that names an agent or a setting is this machine's own, and no
        // record makes one.
        if !kinds::is_site(&body.origin) {
            return Ok(Effect::Skipped("a grant for something that is not a site".to_string()));
        }
        self.apply_grant(&h.collection, &h.record, &body)
    }

    /// Makes the grant here if its entry is here and is the entry it was made for; waits for the entry if it is not here.
    fn apply_grant(&self, vault: &str, record: &str, body: &GrantBody) -> Result<Effect, String> {
        let store = self.store;
        let entry = store.vault_entry_of_link(&body.entry_id).map_err(|e| e.to_string())?;
        let row = match entry {
            Some(id) => store.vault_get_any(&id).map_err(|e| e.to_string())?,
            None => None,
        };
        // An entry that is not here, or is in another Vault here, may yet arrive (or move) here.
        let local_vault = super::sharing::vault_of(store, vault);
        let Some(row) = row.filter(|r| r.vault_id == local_vault) else {
            kinds::wait_grant(store, vault, record, &body.entry_id)?;
            return Ok(Effect::Skipped("a grant waits until its entry is here".to_string()));
        };
        if !body.applies_to(Some(row.created_at)) {
            kinds::forget_grant(store, vault, record)?;
            return Ok(Effect::Skipped("a grant made for another entry of that name".to_string()));
        }
        // Under any id of the entry: the older record of a grant withdrawn under a newer id does not make it again.
        let mut records: Vec<String> = links_of(store, &row.id)?.ids().iter().map(|id| sync_grant::record_id(id, &body.origin)).collect();
        records.push(record.to_string());
        let ended = kinds::withdrawn(&store.conn().lock().unwrap_or_else(|e| e.into_inner()), vault, &records)?;
        if ended.iter().any(|at| !body.after.contains(at)) {
            kinds::forget_grant(store, vault, record)?;
            // Unless the site is granted here now, the record is ended for the other machines too.
            if !store.vault_grant_check(&row.id, &body.origin).map_err(|e| e.to_string())? {
                super::sync_capture::end_record(store, vault, record)?;
            }
            return Ok(Effect::Skipped("a grant withdrawn since it was made".to_string()));
        }
        store.vault_grant_add(&row.id, &body.origin, body.granted_at, body.entry_created_at).map_err(|e| e.to_string())?;
        if !store.vault_grant_check(&row.id, &body.origin).map_err(|e| e.to_string())? {
            return Err("the entry changed while its grant was taken: it will be taken again when the record is next sent".to_string());
        }
        // What the log holds for this record is what the store holds: a capture does not write it back as a new version.
        kinds::mark_grant(store, vault, record, &row.id, &body.origin, &records, body.granted_at, body.entry_created_at)?;
        Ok(Effect::Granted { entry: row.id })
    }

    /// `rec`, a tombstone, ends every grant here that is that record.
    fn revoke(&self, rec: &Record) -> Result<Effect, String> {
        let h = &rec.header;
        let at = &h.version;
        kinds::note_withdrawn(&self.store.conn().lock().unwrap_or_else(|e| e.into_inner()), &h.collection, &h.record, at)?;
        let mut ended = None;
        let local_vault = super::sharing::vault_of(self.store, &h.collection);
        for (entry, origin, _) in self.store.vault_grant_rows().map_err(|e| e.to_string())? {
            // A grant that is not a site's is never written, so no record ends it.
            if !kinds::is_site(&origin) {
                continue;
            }
            let made = self.store.vault_get_any(&entry).map_err(|e| e.to_string())?.filter(|r| r.vault_id == local_vault).map(|r| r.created_at);
            let records: Vec<String> = links_of(self.store, &entry)?.ids().iter().map(|id| sync_grant::record_id(id, &origin)).collect();
            if let Some(created_at) = made.filter(|_| records.contains(&h.record)) {
                for record in &records {
                    kinds::note_withdrawn(&self.store.conn().lock().unwrap_or_else(|e| e.into_inner()), &h.collection, record, at)?;
                }
                // Granted again by a machine that had heard of this ending: its list says so, whichever of the two came first.
                if self.granted_knowing(&h.collection, &records, created_at, at)? {
                    continue;
                }
                self.store.vault_grant_revoke(&entry, &origin).map_err(|e| e.to_string())?;
                ended = Some(entry);
            }
        }
        kinds::forget_grant(self.store, &h.collection, &h.record)?;
        Ok(match ended {
            Some(entry) => Effect::Revoked { entry },
            None => Effect::None,
        })
    }

    /// Whether a grant now current under one of `records`, for the entry made at `created_at`, lists the ending at `at`.
    fn granted_knowing(&self, vault: &str, records: &[String], created_at: i64, at: &Version) -> Result<bool, String> {
        let conn = self.store.conn().lock().unwrap_or_else(|e| e.into_inner());
        for record in records {
            let current = log::current(&conn, vault, record).map_err(|e| e.to_string())?;
            let Some(rec) = current.filter(|r| !r.header.tombstone) else { continue };
            // One that does not open lists nothing.
            let Ok(body) = open_body::<GrantBody>(self.ring, &rec) else { continue };
            if body.record_id() == *record && body.applies_to(Some(created_at)) && body.after.contains(at) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The grants and merged tags that were waiting for `entry_id`, now that it is here.
    pub(super) fn apply_waiting(&self, entry_id: &str, vault: &str) -> Result<(), String> {
        let links = links_of(self.store, entry_id)?.ids();
        for record in kinds::waiting_for(self.store, vault, &links)? {
            let current = log::current(&self.store.conn().lock().unwrap_or_else(|e| e.into_inner()), vault, &record).map_err(|e| e.to_string())?;
            let Some(rec) = current.filter(|r| !r.header.tombstone) else {
                kinds::forget_grant(self.store, vault, &record)?;
                continue;
            };
            if Kind::of(&record) == Kind::Tag {
                // It notes itself as waiting again if the entry is still not here.
                kinds::forget_grant(self.store, vault, &record)?;
                self.tag(&rec)?;
                continue;
            }
            let body: GrantBody = open_body(self.ring, &rec)?;
            self.apply_grant(vault, &record, &body)?;
        }
        Ok(())
    }
}

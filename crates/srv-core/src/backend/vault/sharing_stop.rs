// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! **Stop syncing on this machine** (docs/specs/SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md 2.4): this machine stops taking part in
//! a shared Vault and does not take it again by itself. Nothing is sent: the other members hold what they hold, and a person who
//! wants this machine out of the Vault there removes it as any machine is removed.
//!
//! - A Vault that arrived from another machine (a replica) loses its copy here: its entries and the Vault go. An entry no other
//!   machine now in the Vault is known to have as it is here is not a copy: it is moved to Personal. Where Personal
//!   lets agents use entries that Vault did not, it is moved for the person only: a move never opens an entry to more. So is one
//!   with a later record in the log that has not reached the Vault here, and one added or changed while syncing stops.
//! - A Vault made here (the origin) stays as it is, with its entries, and is no longer offered.
//!
//! The sync state is dropped first, before anything of the Vault, so that deleting the copy is never written into the log as a change
//! made here (a Vault with no membership chain is not looked at by a pass). The record that the Vault is shared goes last, so a step
//! that fails part-way is done again by asking again.

use rusqlite::{params, Connection, OptionalExtension};

use super::login_tags::{has_tag, tags_of};
use super::no_card::PERSON_ONLY_TAG;
use super::seal::Key;
use super::sharing::{self, Role, ShareError};
use super::sharing_remove;
use super::sync_record::Profiles;
use super::vaults::{agents_of, VaultAgents};
use crate::backend::storage::store::Store;
use crate::backend::storage::vault::PERSONAL_VAULT;
use crate::backend::user_sync::forget::forget_collection;
use crate::backend::user_sync::{declined, floor, log};
use crate::backend::user_sync::within::{within, Identity};

/// What stopping did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stopped {
    pub collection: String,
    pub role: Role,
    /// The copy here was deleted (a Vault that arrived), with this many entries.
    pub entries_deleted: Option<usize>,
    /// Entries of that Vault no other machine is known to have, moved to Personal instead.
    pub entries_kept: usize,
}

fn db(e: rusqlite::Error) -> ShareError {
    ShareError::Layer(e.to_string())
}

/// What the Vault's capture and take keep of a collection, apart from the layer's own tables.
fn forget_vault_sync(conn: &Connection, collection: &str) -> rusqlite::Result<()> {
    for (table, column) in [
        ("db_sync_vault_seen", "vault"),
        ("db_sync_vault_retake", "vault"),
        ("db_sync_vault_ended", "vault"),
        ("db_sync_vault_arrived", "collection"),
        ("db_sync_vault_lines_sent", "vault"),
        ("db_sync_vault_grants_seen", "vault"),
        ("db_sync_vault_grants_waiting", "vault"),
        ("db_vault_sync_members", "collection"),
        ("db_vault_rejoin", "collection"),
    ] {
        conn.execute(&format!("DELETE FROM {table} WHERE {column} = ?1"), params![collection])?;
    }
    Ok(())
}

/// Which of `entries` (id, the hash of what it holds now) of `collection` none of the machines now in it, other than this
/// one (`me`), is known to have as they are here: changed since it was last written or taken, never written into the log,
/// or written by a machine that is none of them and not said to be held by any of them. What a removal that has not been
/// taken yet covers is not one, unless it was changed here since. Content is compared, never times: the machines' clocks
/// need not agree. Nor is one with a later record that the log holds and the Vault here does not yet: what is here may be
/// nowhere else.
fn only_here(conn: &Connection, me: &str, collection: &str, entries: &[(String, Option<String>)]) -> rusqlite::Result<Vec<String>> {
    super::sync_capture::init(conn)?;
    let others: Vec<String> = sharing_remove::machines(conn, collection).into_iter().map(|m| m.id).filter(|id| id != me).collect();
    let held = floor::held_by_peers(conn, collection, &others)?;
    let mut out = Vec::new();
    for (id, now) in entries {
        let seen: Option<(String, String)> = conn
            .query_row("SELECT record, hash FROM db_sync_vault_seen WHERE entry_id = ?1 AND vault = ?2", params![id, collection], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let has_it = match seen {
            Some((record, hash)) if now.as_deref() == Some(hash.as_str()) => match log::current(conn, collection, &record)? {
                Some(c) if c.header.tombstone => true,
                Some(c) => !not_taken(conn, collection, &record)? && (others.contains(&c.header.origin) || c.header.seq <= held.get(&c.header.origin).copied().unwrap_or(0)),
                None => false,
            },
            _ => false,
        };
        if !has_it {
            out.push(id.clone());
        }
    }
    Ok(out)
}

/// Whether the log holds something of `record` that the Vault here has not taken.
fn not_taken(conn: &Connection, collection: &str, record: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM db_sync_vault_arrived a JOIN db_sync_log l ON l.collection = a.collection AND l.origin = a.origin AND l.seq = a.seq
                       WHERE a.collection = ?1 AND l.record = ?2)
             OR EXISTS(SELECT 1 FROM db_sync_vault_retake WHERE vault = ?1 AND record = ?2)",
        params![collection, record],
        |r| r.get(0),
    )
}

/// The entries of `vault_id`, the archived ones too.
fn entries_of(store: &Store, vault_id: &str) -> Result<Vec<String>, ShareError> {
    let fail = |e: crate::backend::storage::error::StoreError| ShareError::Layer(e.to_string());
    let mut ids: Vec<String> = store.vault_list().map_err(fail)?.into_iter().filter(|r| r.vault_id == vault_id).map(|r| r.id).collect();
    ids.extend(store.vault_archived_in(vault_id).map_err(fail)?);
    Ok(ids)
}

/// Each of `ids` with the hash of what it holds now; none for one that cannot be opened, which is then kept.
pub(super) fn held_now(store: &Store, ids: Vec<String>, key: &Key, profiles: &dyn Profiles) -> Result<Vec<(String, Option<String>)>, ShareError> {
    let fail = |e: crate::backend::storage::error::StoreError| ShareError::Layer(e.to_string());
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let row = store.vault_get_any(&id).map_err(fail)?;
        let hash = row.and_then(|r| super::sync_capture::seen_hash(store, &r, key, profiles).ok());
        out.push((id, hash));
    }
    Ok(out)
}

/// Deletes the entries of `vault_id` that still hold what `judged` says they held when it was settled that other machines
/// have them. One that was not judged, or holds something else now, is moved to Personal. Returns how many went each way.
pub(super) fn delete_judged(store: &Store, vault_id: &str, judged: &[(String, Option<String>)], key: &Key, profiles: &dyn Profiles, hold: bool) -> Result<(usize, usize), ShareError> {
    let (mut deleted, mut kept) = (0, 0);
    for id in entries_of(store, vault_id)? {
        // Read just before the delete.
        let now = held_now(store, vec![id.clone()], key, profiles)?.pop().and_then(|(_, hash)| hash);
        if now.is_some() && judged.iter().any(|(j, hash)| *j == id && *hash == now) {
            super::delete(store, &id).map_err(ShareError::Layer)?;
            deleted += 1;
        } else {
            keep_in_personal(store, &id, hold)?;
            kept += 1;
        }
    }
    Ok((deleted, kept))
}

/// Whether an agent that may not use the entries of a Vault set to `from` may use those of one set to `to`.
fn opens_to_more(from: &VaultAgents, to: &VaultAgents) -> bool {
    match (from, to) {
        (VaultAgents::All, _) | (_, VaultAgents::None) => false,
        (_, VaultAgents::All) => true,
        (VaultAgents::None, VaultAgents::Named(to)) => !to.is_empty(),
        (VaultAgents::Named(from), VaultAgents::Named(to)) => to.iter().any(|t| !from.iter().any(|f| f.trim().eq_ignore_ascii_case(t.trim()))),
    }
}

/// Whether moving an entry of the Vault `vault_id` to Personal would open it to more agents.
fn personal_opens_more(store: &Store, vault_id: &str) -> Result<bool, ShareError> {
    let fail = |e: crate::backend::storage::error::StoreError| ShareError::Layer(e.to_string());
    let (from, to) = (store.vault_info(vault_id).map_err(fail)?, store.vault_info(PERSONAL_VAULT).map_err(fail)?);
    // A Vault or a Personal with no row lets every agent in.
    let agents = |v: Option<crate::backend::storage::vault::VaultInfoRow>| v.map_or(VaultAgents::All, |v| agents_of(&v));
    Ok(opens_to_more(&agents(from), &agents(to)))
}

/// How often the mark is tried on an entry that changes between its read and the write of the mark.
const MARK_TRIES: usize = 5;

/// Puts the entry `id` behind the person's own yes: marked person-only, and every "Always" given for it ends.
fn hold_for_person(store: &Store, id: &str) -> Result<(), ShareError> {
    let fail = |e: crate::backend::storage::error::StoreError| ShareError::Layer(e.to_string());
    if !mark_person_only(store, id)? {
        return Ok(());
    }
    for origin in store.vault_grants().map_err(fail)?.remove(id).unwrap_or_default() {
        store.vault_grant_revoke(id, &origin).map_err(fail)?;
    }
    Ok(())
}

/// Marks the entry `id` person-only, on the entry as it is when the mark is written: one changed since it was read is read
/// again. False when there is no such entry. An `Err` leaves it unmarked, and so where it is.
fn mark_person_only(store: &Store, id: &str) -> Result<bool, ShareError> {
    let fail = |e: crate::backend::storage::error::StoreError| ShareError::Layer(e.to_string());
    for _ in 0..MARK_TRIES {
        let Some(mut row) = store.vault_get_any(id).map_err(fail)? else { return Ok(false) };
        let mut tags = tags_of(&row);
        if has_tag(&tags, PERSON_ONLY_TAG) {
            return Ok(true);
        }
        tags.push(PERSON_ONLY_TAG.to_string());
        let (was, was_fields) = (row.sealed.clone(), row.fields.clone());
        row.tags = serde_json::to_string(&tags).map_err(|e| ShareError::Layer(e.to_string()))?;
        #[cfg(test)]
        before_mark::run(store);
        if store.vault_update_kept(&row, &was, &was_fields, None).map_err(fail)? {
            return Ok(true);
        }
    }
    Err(ShareError::Layer("an entry kept changing, so it was left where it is".into()))
}

/// What a test runs, once, between an entry's read and the write of its mark.
#[cfg(test)]
pub(super) mod before_mark {
    use crate::backend::storage::store::Store;

    thread_local!(static RUN: std::cell::Cell<Option<fn(&Store)>> = const { std::cell::Cell::new(None) });

    pub(crate) fn set(f: fn(&Store)) {
        RUN.set(Some(f));
    }

    pub(super) fn run(store: &Store) {
        if let Some(f) = RUN.take() {
            f(store);
        }
    }
}

/// Moves `id` out of a Vault that is about to go, into Personal, with a line saying why; for the person only when
/// `hold` is set, which is done before the move.
fn keep_in_personal(store: &Store, id: &str, hold: bool) -> Result<(), ShareError> {
    let fail = |e: crate::backend::storage::error::StoreError| ShareError::Layer(e.to_string());
    let label = store.vault_get_any(id).map_err(fail)?.map(|r| r.label).unwrap_or_default();
    if hold {
        hold_for_person(store, id)?;
    }
    store.vault_move_entry(id, PERSONAL_VAULT).map_err(fail)?;
    let why = if hold {
        "kept in Personal, person-only: no other computer had it, and its Vault let fewer agents use it"
    } else {
        "kept in Personal: no other computer had it"
    };
    super::record(store, id, &label, super::PERSON, "moved to another Vault", why, "done");
    Ok(())
}

/// Stops this machine taking part in the shared Vault `vault_id`. Refused by an install that does not hold the computer's sync lock,
/// for a Vault that is not shared, and for a Vault that arrived while the Vault `key` is not open here: what this machine
/// holds alone cannot be told then.
pub fn stop(store: &Store, me: &Identity, key: Option<&Key>, profiles: &dyn Profiles, vault_id: &str, now_ms: i64) -> Result<Stopped, ShareError> {
    // Read before the step, which holds the store.
    let entries = match key {
        Some(key) => Some(held_now(store, entries_of(store, vault_id)?, key, profiles)?),
        None => None,
    };
    let hold = personal_opens_more(store, vault_id)?;
    let (shared, unsent) = within(store, me, false, now_ms, |ctx| {
        if !ctx.active {
            return Err(ShareError::NotActive);
        }
        let conn = ctx.conn;
        let Some(s) = sharing::get(conn, vault_id).map_err(db)? else { return Err(ShareError::NotShared) };
        // Asked while the log and what each member said it holds are still here.
        let unsent = match s.role {
            Role::Replica => only_here(conn, ctx.me.id, &s.collection, entries.as_deref().ok_or(ShareError::Locked)?).map_err(db)?,
            Role::Origin => Vec::new(),
        };
        forget_collection(conn, &s.collection).map_err(db)?;
        ctx.chains.remove(&s.collection);
        forget_vault_sync(conn, &s.collection).map_err(db)?;
        declined::decline(conn, &s.collection, now_ms).map_err(db)?;
        Ok((s, unsent))
    })
    .map_err(ShareError::Layer)??;
    let mut stopped = Stopped { collection: shared.collection, role: shared.role, entries_deleted: None, entries_kept: unsent.len() };
    for id in &unsent {
        keep_in_personal(store, id, hold)?;
    }
    if shared.role == Role::Replica {
        // Every entry still there, the archived ones too: the Vault is not removed while it holds any.
        let (deleted, late) = delete_judged(store, vault_id, entries.as_deref().unwrap_or_default(), key.ok_or(ShareError::Locked)?, profiles, hold)?;
        stopped.entries_kept += late;
        // A Vault already gone (an earlier try got that far) is not removed again.
        if store.vault_info(vault_id).map_err(|e| ShareError::Layer(e.to_string()))?.is_some() {
            super::vaults::remove(store, vault_id).map_err(ShareError::Layer)?;
        }
        stopped.entries_deleted = Some(deleted);
    }
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    conn.execute("DELETE FROM db_vault_sharing WHERE vault_id = ?1", params![vault_id]).map_err(db)?;
    Ok(stopped)
}

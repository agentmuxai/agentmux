// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! **Stop syncing on this machine** (docs/specs/SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md 2.4): this machine stops taking part in
//! a shared Vault and does not take it again by itself. Nothing is sent: the other members hold what they hold, and a person who
//! wants this machine out of the Vault there removes it as any machine is removed.
//!
//! - A Vault that arrived from another machine (a replica) loses its copy here: its entries and the Vault go. An entry is a copy
//!   only when the machine that made the Vault, still in it, wrote it as it is here, a round with it ended lately with
//!   both holding the same, and it says, asked now, that it still shares the Vault: that machine's own stop keeps its entries.
//!   Any other stays, and so does one with a later record in the log that has not reached the Vault here, one with a value beside it that is only here (kept by a conflict, or waiting from a
//!   rotation or a password change), and one added or changed while syncing stops. The Vault then stays on this computer
//!   with what it kept, not shared and with the same agents as before. Nothing is moved, so nothing kept reaches another machine
//!   or more agents. A machine back after being away longer than removals are kept for does not know what the others still
//!   have: nothing of that Vault is taken to be theirs, and neither is an entry still waiting for the person's answer.
//! - A Vault made here (the origin) stays as it is, with its entries, and is no longer offered.
//! - A Vault that is also in AgentMux Cloud, of either kind, keeps its collection and its entries: this machine stops
//!   serving the collection to other machines, and nothing is dropped.
//!
//! The sync state is dropped first, before anything of the Vault, so that deleting the copy is never written into the log as a change
//! made here (a Vault with no membership chain is not looked at by a pass). What the other machines have is judged before that, and
//! the answer is written down until the stop has finished. The record that the Vault is shared goes last, so a step that fails
//! part-way is done again by asking again, and ends as a stop that never failed.

use rusqlite::{params, Connection, OptionalExtension};

use super::seal::Key;
use super::sharing::{self, Role, ShareError};
use super::sharing_remove;
use super::sync_record::Profiles;
use crate::backend::storage::store::Store;
use crate::backend::user_sync::forget::forget_collection;
use crate::backend::user_sync::ops::Ctx;
use crate::backend::user_sync::{away, declined, log, served, status};
use crate::backend::user_sync::within::{within, Identity};

/// What stopping did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stopped {
    pub collection: String,
    pub role: Role,
    /// The copy here was deleted (a Vault that arrived), with this many entries.
    pub entries_deleted: Option<usize>,
    /// Entries of that Vault no other machine is sure to keep, kept where they were.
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
        ("db_sync_vault_retries", "vault"),
        ("db_sync_vault_unreadable", "vault"),
        ("db_sync_vault_no_key", "vault"),
        ("db_vault_sync_clock", "collection"),
        ("db_sync_vault_ended", "vault"),
        ("db_sync_vault_arrived", "collection"),
        ("db_sync_vault_lines_sent", "vault"),
        ("db_sync_vault_gone", "vault"),
        ("db_sync_vault_grants_seen", "vault"),
        ("db_sync_vault_grants_waiting", "vault"),
        ("db_sync_vault_merged_tags", "vault"),
        ("db_sync_vault_withdrawn", "vault"),
        ("db_sync_vault_heard", "vault"),
        ("db_sync_vault_grant_ids", "vault"),
        ("db_vault_sync_members", "collection"),
        ("db_vault_rejoin", "collection"),
        ("db_vault_rejoin_short", "collection"),
        ("db_vault_sync_kept", "collection"),
        ("db_vault_sync_let_back", "collection"),
    ] {
        conn.execute(&format!("DELETE FROM {table} WHERE {column} = ?1"), params![collection])?;
    }
    Ok(())
}

/// Drops everything kept of the sharing of `vault_id`, whose collection is served to no machine and whose Vault the
/// person has just deleted. Nothing is signed or sent, and no entry is touched.
pub(super) fn drop_unserved(store: &Store, vault_id: &str, collection: &str, now_ms: i64) -> Result<(), ShareError> {
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    forget_collection(&conn, collection).map_err(db)?;
    forget_vault_sync(&conn, collection).map_err(db)?;
    declined::decline(&conn, collection, now_ms).map_err(db)?;
    conn.execute("DELETE FROM db_vault_sharing WHERE vault_id = ?1", params![vault_id]).map_err(db)?;
    Ok(())
}

/// What a stop that has not finished wrote down, and when.
#[derive(serde::Serialize, serde::Deserialize)]
struct Judged {
    at: i64,
    held: Vec<(String, String)>,
}

/// Each of `entries` that the other machines now in `collection` are known to have as it is here ([`only_here`] has the rest),
/// with the hash it was judged by. The answer is written down before the sync state goes: a try that follows one which ended
/// part-way finds nothing left to judge by, and reads it. It says what the others had then, so it counts only for
/// [`status::STALE_MS`]: taken up later, or with no time on it, every entry is kept.
fn held_elsewhere(conn: &Connection, me: &str, vault_id: &str, collection: &str, entries: &[(String, Option<String>)], now_ms: i64, maker_shares: bool) -> Result<Vec<(String, Option<String>)>, ShareError> {
    let forgotten = log::collection_epoch(conn, collection).map_err(db)?.is_none();
    let saved: Option<String> = conn
        .query_row("SELECT held FROM db_vault_stopping WHERE vault_id = ?1", params![vault_id], |r| r.get(0))
        .optional()
        .map_err(db)?;
    if let Some(saved) = saved.filter(|_| forgotten) {
        let fresh = serde_json::from_str::<Judged>(&saved).ok().filter(|j| (0..=status::STALE_MS).contains(&(now_ms - j.at)));
        return Ok(fresh.map_or_else(Vec::new, |j| j.held.into_iter().map(|(id, hash)| (id, Some(hash))).collect()));
    }
    let only = only_here(conn, me, collection, entries, now_ms, maker_shares).map_err(db)?;
    let held: Vec<(String, String)> = entries.iter().filter(|(id, _)| !only.contains(id)).filter_map(|(id, hash)| hash.as_ref().map(|h| (id.clone(), h.clone()))).collect();
    let judged = Judged { at: now_ms, held };
    let written = serde_json::to_string(&judged).map_err(|e| ShareError::Layer(e.to_string()))?;
    conn.execute("INSERT OR REPLACE INTO db_vault_stopping (vault_id, held) VALUES (?1, ?2)", params![vault_id, written]).map_err(db)?;
    Ok(judged.held.into_iter().map(|(id, hash)| (id, Some(hash))).collect())
}

/// Which of `entries` (id, the hash of what it holds now) of `collection` are not sure to be kept by a machine other than this
/// one (`me`): changed since it was last written or taken, never written into the log, or not written as it is here by the
/// machine that made the Vault, while that one is still in it: that machine's stop keeps its entries. Content is compared,
/// never times: the machines' clocks need not agree. With `maker_shares` false (it was asked just now and did not say
/// yes, see [`maker_to_ask`]) nothing is taken to be held by it. Nor is one that was deleted elsewhere and is still here, or one with a
/// later record that the log holds and the Vault here does not yet: what is here may be nowhere else.
fn only_here(conn: &Connection, me: &str, collection: &str, entries: &[(String, Option<String>)], now_ms: i64, maker_shares: bool) -> rusqlite::Result<Vec<String>> {
    super::sync_capture::init(conn)?;
    // Back after being away, this machine does not know what the others still have.
    if away::is_away(conn, collection, now_ms)? {
        return Ok(entries.iter().map(|(id, _)| id.clone()).collect());
    }
    let waiting = away::pending(conn, collection)?;
    // And only while a round with it ended lately with both holding the same: one that stopped, was wiped or can't be
    // reached may no longer have what it wrote.
    let maker = sharing_remove::maker(conn, collection)
        .filter(|maker| maker_shares && maker != me && status::same_lately(collection, maker, now_ms) && sharing_remove::machines(conn, collection).iter().any(|m| m.id == *maker));
    let mut out = Vec::new();
    for (id, now) in entries {
        let seen: Option<(String, String)> = conn
            .query_row("SELECT record, hash FROM db_sync_vault_seen WHERE entry_id = ?1 AND vault = ?2", params![id, collection], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let has_it = match seen {
            Some((record, hash)) if now.as_deref() == Some(hash.as_str()) && !waiting.contains(&record) => match log::current(conn, collection, &record)? {
                Some(c) => !c.header.tombstone && !super::sync_capture::not_taken(conn, collection, &record)? && maker.as_deref() == Some(c.header.origin.as_str()),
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

/// The entries of `vault_id`, the archived ones too.
fn entries_of(store: &Store, vault_id: &str) -> Result<Vec<String>, ShareError> {
    let fail = |e: crate::backend::storage::error::StoreError| ShareError::Layer(e.to_string());
    let mut ids: Vec<String> = store.vault_list().map_err(fail)?.into_iter().filter(|r| r.vault_id == vault_id).map(|r| r.id).collect();
    ids.extend(store.vault_archived_in(vault_id).map_err(fail)?);
    Ok(ids)
}

/// Each of `ids` with the hash of what it holds now. None for one that cannot be opened, and for one with a value beside it
/// that is only here (`versions::holds_value_only_here`), which the hash does not cover: both count as only here, and are kept.
pub(super) fn held_now(store: &Store, ids: Vec<String>, key: &Key, profiles: &dyn Profiles) -> Result<Vec<(String, Option<String>)>, ShareError> {
    let fail = |e: crate::backend::storage::error::StoreError| ShareError::Layer(e.to_string());
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let row = store.vault_get_any(&id).map_err(fail)?;
        let hash = match row {
            Some(r) if !super::versions::holds_value_only_here(store, &r).map_err(ShareError::Layer)? => super::sync_capture::seen_hash(store, &r, key, profiles).ok(),
            _ => None,
        };
        out.push((id, hash));
    }
    Ok(out)
}

/// Deletes the entries of `vault_id` that still hold what `judged` says they held when it was settled that other machines
/// have them. One that was not judged, or holds something else now, is kept where it is, with a line saying why. Returns how
/// many went each way.
pub(super) fn delete_judged(store: &Store, vault_id: &str, judged: &[(String, Option<String>)], key: &Key, profiles: &dyn Profiles) -> Result<(usize, usize), ShareError> {
    let fail = |e: crate::backend::storage::error::StoreError| ShareError::Layer(e.to_string());
    let (mut deleted, mut kept) = (0, 0);
    for id in entries_of(store, vault_id)? {
        // Read just before the delete.
        let now = held_now(store, vec![id.clone()], key, profiles)?.pop().and_then(|(_, hash)| hash);
        if now.is_some() && judged.iter().any(|(j, hash)| *j == id && *hash == now) {
            super::delete(store, &id).map_err(ShareError::Layer)?;
            deleted += 1;
        } else {
            let label = store.vault_get_any(&id).map_err(fail)?.map(|r| r.label).unwrap_or_default();
            super::record(store, &id, &label, super::PERSON, "kept on this computer", "no other computer is sure to keep all of it: its Vault stays here, not shared", "done");
            kept += 1;
        }
    }
    Ok((deleted, kept))
}

/// Who is asked, before a stop here may delete anything, whether it still shares the Vault with this machine: the machine
/// that made a Vault that arrived, with the collection's id. None for a Vault made here, one whose maker is not known, and
/// one that is also in AgentMux Cloud, where a stop deletes nothing.
pub fn maker_to_ask(store: &Store, me: &Identity, vault_id: &str, now_ms: i64) -> Option<(String, String)> {
    within(store, me, false, now_ms, |ctx| {
        let s = sharing::get(ctx.conn, vault_id).ok()??;
        if !matches!(s.role, Role::Replica) || served::is_cloud(ctx.conn, &s.collection).ok()? {
            return None;
        }
        let maker = sharing_remove::maker(ctx.conn, &s.collection).filter(|maker| maker.as_str() != ctx.me.id)?;
        Some((s.collection, maker))
    })
    .ok()
    .flatten()
}

/// What stopping would do to the Vault `vault_id` as things stand: how many entries it has, and how many of them would stay
/// here. Nothing is changed. A Vault made here keeps them all, and so does one that is also in AgentMux Cloud.
pub fn preview(store: &Store, me: &Identity, key: &Key, profiles: &dyn Profiles, vault_id: &str, now_ms: i64, maker_shares: bool) -> Result<(usize, usize), ShareError> {
    // Read before the step, which holds the store.
    let entries = held_now(store, entries_of(store, vault_id)?, key, profiles)?;
    within(store, me, false, now_ms, |ctx| {
        if !ctx.active {
            return Err(ShareError::NotActive);
        }
        let Some(s) = sharing::get(ctx.conn, vault_id).map_err(db)? else { return Err(ShareError::NotShared) };
        let cloud = served::is_cloud(ctx.conn, &s.collection).map_err(db)?;
        let stay = match s.role {
            Role::Replica if !cloud => only_here(ctx.conn, ctx.me.id, &s.collection, &entries, ctx.now_ms, maker_shares).map_err(db)?.len(),
            _ => entries.len(),
        };
        Ok((entries.len(), stay))
    })
    .map_err(ShareError::Layer)?
}

/// Stops serving a collection that stays for AgentMux Cloud: no machine is offered it, answered for it or asked
/// about it, and one waiting to join it is let go. Nothing is signed: the chain is the other machines' too, and what
/// this machine serves is its own affair.
fn unserve(ctx: &mut Ctx, s: &sharing::Sharing) -> Result<(), ShareError> {
    let conn = ctx.conn;
    if !served::is(conn, &s.collection).map_err(db)? {
        return Err(ShareError::NotShared);
    }
    served::set(conn, &s.collection, false).map_err(db)?;
    ctx.pending.retain(|p| p.collection != s.collection);
    Ok(())
}

/// Stops this machine taking part in the shared Vault `vault_id`. Refused by an install that does not hold the computer's sync lock,
/// for a Vault that is not shared, and for a Vault that arrived while the Vault `key` is not open here: what this machine
/// holds alone cannot be told then.
pub fn stop(store: &Store, me: &Identity, key: Option<&Key>, profiles: &dyn Profiles, vault_id: &str, now_ms: i64, maker_shares: bool) -> Result<Stopped, ShareError> {
    // Read before the step, which holds the store.
    let entries = match key {
        Some(key) => Some(held_now(store, entries_of(store, vault_id)?, key, profiles)?),
        None => None,
    };
    let (shared, held) = within(store, me, false, now_ms, |ctx| {
        if !ctx.active {
            return Err(ShareError::NotActive);
        }
        let conn = ctx.conn;
        let Some(s) = sharing::get(conn, vault_id).map_err(db)? else { return Err(ShareError::NotShared) };
        if served::is_cloud(conn, &s.collection).map_err(db)? {
            return unserve(ctx, &s).map(|()| (s, None));
        }
        // Asked while the log and what each member said it holds are still here.
        let held = match s.role {
            Role::Replica => held_elsewhere(conn, ctx.me.id, vault_id, &s.collection, entries.as_deref().ok_or(ShareError::Locked)?, ctx.now_ms, maker_shares)?,
            Role::Origin => Vec::new(),
        };
        forget_collection(conn, &s.collection).map_err(db)?;
        ctx.chains.remove(&s.collection);
        forget_vault_sync(conn, &s.collection).map_err(db)?;
        declined::decline(conn, &s.collection, now_ms).map_err(db)?;
        Ok((s, Some(held)))
    })
    .map_err(ShareError::Layer)??;
    let mut stopped = Stopped { collection: shared.collection, role: shared.role, entries_deleted: None, entries_kept: 0 };
    let Some(held) = held else { return Ok(stopped) };
    if shared.role == Role::Replica {
        // Every entry still there, the archived ones too: what the others have is deleted, the rest is kept.
        let (deleted, kept) = delete_judged(store, vault_id, &held, key.ok_or(ShareError::Locked)?, profiles)?;
        (stopped.entries_deleted, stopped.entries_kept) = (Some(deleted), kept);
        // The Vault goes unless what was kept stayed in it. One already gone (an earlier try got that far) is not removed again.
        if entries_of(store, vault_id)?.is_empty() && store.vault_info(vault_id).map_err(|e| ShareError::Layer(e.to_string()))?.is_some() {
            super::vaults::remove(store, vault_id).map_err(ShareError::Layer)?;
        }
    }
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    let tx = conn.unchecked_transaction().map_err(db)?;
    tx.execute("DELETE FROM db_vault_sharing WHERE vault_id = ?1", params![vault_id]).map_err(db)?;
    tx.execute("DELETE FROM db_vault_stopping WHERE vault_id = ?1", params![vault_id]).map_err(db)?;
    tx.commit().map_err(db)?;
    Ok(stopped)
}

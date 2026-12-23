// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! **Ask to join again** (docs/specs/SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md 2.4): a machine that was removed from a shared Vault is never
//! offered it again, and never takes it back by itself. Its person asks, from the Vault's own pane, and a person on a machine that is in the
//! Vault allows it, as for any machine that is not let in at once. This file is the asking side.
//!
//! - The ask is a row that says this machine wants to join the Vault's collection again. It takes off the mark that this machine stopped
//!   taking part (`declined`), and the loop then sends the join to the machines the chain lists, every few seconds, until one lets it in.
//! - Being let in is the join of any machine: the chain, now with the removal and the new member after it, and the key of the new epoch,
//!   signed for this machine. The chain is taken only if it begins with every entry held here, this machine's removal among them, and adds
//!   this machine after it; otherwise the pane says it was not taken. The Vault, its entries and this machine's log stay as they are.
//! - What this machine wrote after the removal and before it learned of it is not lost, and is not taken as it was written: the others
//!   keep it apart as a record that changes nothing, and this machine writes it again at the new epoch, as a new write of the same entry
//!   (`ops::reissue`), judged like any edit.

use rusqlite::{params, Connection};

use super::sharing::{self, ShareError};
use super::sharing_remove;
use crate::backend::storage::store::Store;
use crate::backend::user_sync::declined;
use crate::backend::user_sync::members::{Chain, Entry, Kind};
use crate::backend::user_sync::ops::{self, Ctx};
use crate::backend::user_sync::within::{within, Identity};

fn db(e: rusqlite::Error) -> ShareError {
    ShareError::Layer(e.to_string())
}

/// The person pressed **Ask to join again** for the Vault `vault_id`: this machine was removed from it, and now asks to be let in. Refused for a
/// Vault that is not shared, for a machine that is still in it, and by an install that does not hold the computer's sync lock.
pub fn ask(store: &Store, me: &Identity, vault_id: &str, now_ms: i64) -> Result<(), ShareError> {
    within(store, me, false, now_ms, |ctx| {
        if !ctx.active {
            return Err(ShareError::NotActive);
        }
        let conn = ctx.conn;
        sharing::init(conn).map_err(db)?;
        let shared = sharing::get(conn, vault_id).map_err(db)?.ok_or(ShareError::NotShared)?;
        if !sharing_remove::was_removed(conn, &shared.collection, ctx.me.id) {
            return Err(ShareError::NotRemoved);
        }
        declined::clear(conn, &shared.collection).map_err(db)?;
        forget_ask(conn, &shared.collection).map_err(db)?;
        conn.execute("INSERT OR REPLACE INTO db_vault_rejoin (collection, asked_at) VALUES (?1, ?2)", params![shared.collection, now_ms]).map_err(db)?;
        Ok(())
    })
    .map_err(ShareError::Layer)?
}

/// The collections this machine has asked to join again and is not let in to yet.
pub fn asking(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    sharing::init(conn)?;
    let mut stmt = conn.prepare("SELECT collection FROM db_vault_rejoin ORDER BY asked_at, collection")?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    rows.collect()
}

/// Whether this machine has asked to join `collection` again and is waiting.
pub fn is_asking(conn: &Connection, collection: &str) -> bool {
    sharing::init(conn).is_ok() && conn.query_row("SELECT EXISTS (SELECT 1 FROM db_vault_rejoin WHERE collection = ?1)", params![collection], |r| r.get(0)).unwrap_or(false)
}

/// The machines to ask: the ones the chain this machine holds lists as members (it holds the chain as far as its own removal).
pub fn to_ask(ctx: &Ctx, collection: &str) -> Vec<String> {
    let Some(state) = ctx.chains.get(collection).and_then(|c| c.state(collection).ok()) else { return Vec::new() };
    state.members.values().filter(|m| m.kind == Kind::Machine && m.id != ctx.me.id).map(|m| m.id.clone()).collect()
}

/// Whether the list held here has this machine in it. An ask to join again is over then, however it was let in.
fn in_again(ctx: &Ctx, collection: &str) -> bool {
    ctx.chains.get(collection).and_then(|c| c.state(collection).ok()).is_some_and(|s| s.members.contains_key(ctx.me.id))
}

/// The collections this machine still asks to join again. One whose list has it already (a member's round brought the
/// entry that let it in) is asked no more.
pub fn still_asking(ctx: &Ctx) -> Vec<String> {
    let mut out = Vec::new();
    for collection in asking(ctx.conn).unwrap_or_default() {
        if !in_again(ctx, &collection) {
            out.push(collection);
        } else if let Err(e) = forget_ask(ctx.conn, &collection) {
            tracing::warn!(collection = %collection, error = %e, "sync: an ask to join again that is over could not be cleared");
        }
    }
    out
}

/// Whether the last answer that let this machine in was not taken, because its list did not begin with all this one holds.
pub fn was_short(conn: &Connection, collection: &str) -> bool {
    sharing::init(conn).is_ok() && conn.query_row("SELECT EXISTS (SELECT 1 FROM db_vault_rejoin_short WHERE collection = ?1)", params![collection], |r| r.get(0)).unwrap_or(false)
}

/// This machine was let in again by `from`: takes the chain and the keys it handed over, as a machine does that joins, and keeps the Vault and
/// everything in it. Nothing is kept unless all of it is. A list that does not begin with every entry held here is not taken, and the pane says so.
pub fn rejoined(ctx: &mut Ctx, from: &str, collection: &str, entries: Vec<Entry>, keys: Vec<(u32, String)>, sigs: Vec<String>) -> Result<(), ShareError> {
    if !is_asking(ctx.conn, collection) {
        return Err(ShareError::NotWanted);
    }
    // A member's round may have brought the entry first: there is nothing left to take.
    if in_again(ctx, collection) {
        return forget_ask(ctx.conn, collection).map_err(db);
    }
    let chain = ops::take_join(collection, ctx.me.id, entries, &|m| m == from).map_err(|e| ShareError::Layer(format!("{e:?}")))?;
    if !ops::join_keys_signed(&chain, collection, from, ctx.me.id, &keys, &sigs) {
        return Err(ShareError::Unsigned);
    }
    let conn = ctx.conn;
    let tx = conn.unchecked_transaction().map_err(db)?;
    // The chain, the keys and the ask answered are one change: what is not all taken leaves the store as it was.
    let before = ctx.chains.get(collection).cloned();
    let done = take_in(ctx, collection, &chain, &keys).and_then(|taken| {
        if taken {
            forget_ask(conn, collection).map_err(db)?;
            tx.commit().map_err(db)?;
        }
        Ok(taken)
    });
    if !matches!(done, Ok(true)) {
        if let Some(before) = before {
            ctx.chains.insert(collection.to_string(), before);
        }
    }
    if done? {
        return Ok(());
    }
    conn.execute("INSERT OR IGNORE INTO db_vault_rejoin_short (collection) VALUES (?1)", params![collection]).map_err(db)?;
    Err(ShareError::Layer("its list of computers does not hold all this one holds".into()))
}

fn forget_ask(conn: &Connection, collection: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM db_vault_rejoin WHERE collection = ?1", params![collection])?;
    conn.execute("DELETE FROM db_vault_rejoin_short WHERE collection = ?1", params![collection])?;
    Ok(())
}

/// The chain sent goes over what is held here, then its keys. False if the chain is not taken.
fn take_in(ctx: &mut Ctx, collection: &str, chain: &Chain, keys: &[(u32, String)]) -> Result<bool, ShareError> {
    if !ops::take_again(ctx, collection, chain).map_err(|e| ShareError::Layer(format!("{e:?}")))? {
        return Ok(false);
    }
    if ctx.keys.take(collection, keys) == 0 {
        return Err(ShareError::NoKey);
    }
    Ok(true)
}

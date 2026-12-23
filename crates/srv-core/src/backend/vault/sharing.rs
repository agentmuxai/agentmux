// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A Vault shared with the person's other machines on the LAN (docs/specs/SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md, 2.2 to
//! 2.4). A Vault is on **This machine** until the person turns LAN on for it; then this machine founds a collection for it under
//! a random id of its own (so Personal, which every machine has, is a different collection on each) and a machine of theirs that is proven to be theirs is offered it and joins at once. What
//! arrives there is a replica: a Vault of its own, labelled with the machine it came from, that agents on this machine cannot
//! use until the person allows them (agent access **None**).
//!
//! A Vault and its collection are told apart: the Vault's id is what its entries name, the collection's id is what the log
//! and the other machines name, and this table says which is which.
//!
//! Every function here takes one step of the layer (`Ctx`), so it runs under the computer's sync lock and reads and writes
//! the Vault's own store, where the log also lives.

use std::collections::BTreeMap;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::sync_capture;
use crate::backend::storage::store::Store;
use crate::backend::user_sync::declined;
use crate::backend::user_sync::members::{Change, Entry, Policy, Subject};
use crate::backend::user_sync::ops::{self, Ctx, OpError};
use crate::backend::user_sync::served;

/// The longest name a Vault has (`vaults::create`).
const MAX_NAME: usize = 60;
/// The longest label of the machine a replica came from.
const MAX_LABEL: usize = 40;
/// A collection made for a Vault has an id of this shape: a prefix and 128 random bits.
pub(crate) const COLLECTION_PREFIX: &str = "vsync-";
/// A Vault that arrives gets an id of its own on this machine, of the shape `vaults::create` makes.
const VAULT_PREFIX: &str = "vault-";

/// The table, created before its first use.
pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_vault_sharing (
        vault_id     TEXT PRIMARY KEY,
        -- The id of the Vault's collection in the sync layer, the same on every machine that holds it.
        collection   TEXT NOT NULL UNIQUE,
        -- 'origin': the Vault was made here and shared; 'replica': it arrived from another machine.
        role         TEXT NOT NULL,
        from_machine TEXT NOT NULL,
        from_label   TEXT NOT NULL,
        changed_at   INTEGER NOT NULL
    );
    -- The machines this machine has seen in a shared Vault: the ones there when it first looked ('baseline'), and the ones that joined
    -- after, with when it saw them (the history shows 'machine X joined').
    CREATE TABLE IF NOT EXISTS db_vault_sync_members (
        collection TEXT NOT NULL,
        machine    TEXT NOT NULL,
        label      TEXT NOT NULL,
        seen_ms    INTEGER NOT NULL,
        baseline   INTEGER NOT NULL,
        PRIMARY KEY (collection, machine)
    );
    -- The records of a Vault the store still could not take when it tried again, and how many times it has tried (`sync_capture::stuck`).
    CREATE TABLE IF NOT EXISTS db_sync_vault_retries (
        vault  TEXT NOT NULL,
        record TEXT NOT NULL,
        tries  INTEGER NOT NULL,
        PRIMARY KEY (vault, record)
    );
    -- The machines whose changes to a shared Vault were refused for being dated ahead, and when last (the history shows it).
    CREATE TABLE IF NOT EXISTS db_vault_sync_clock (
        collection TEXT NOT NULL,
        machine    TEXT NOT NULL,
        seen_ms    INTEGER NOT NULL,
        PRIMARY KEY (collection, machine)
    );
    -- The machines the person kept in a shared Vault after removing them did not go through, and when (the history shows it).
    CREATE TABLE IF NOT EXISTS db_vault_sync_kept (
        collection TEXT NOT NULL,
        machine    TEXT NOT NULL,
        seen_ms    INTEGER NOT NULL,
        PRIMARY KEY (collection, machine)
    );
    -- When an entry that puts a machine out of a shared Vault was first heard here (a question about it says so).
    CREATE TABLE IF NOT EXISTS db_sync_vault_heard (
        vault    TEXT NOT NULL,
        hash     TEXT NOT NULL,
        heard_ms INTEGER NOT NULL,
        PRIMARY KEY (vault, hash)
    );
    -- The machines this machine removed from a shared Vault that were let in again without its removal, by whom, and when
    -- first seen (the history shows it).
    CREATE TABLE IF NOT EXISTS db_vault_sync_let_back (
        collection TEXT NOT NULL,
        machine    TEXT NOT NULL,
        by_machine TEXT NOT NULL,
        seen_ms    INTEGER NOT NULL,
        PRIMARY KEY (collection, machine, by_machine)
    );
    -- The shared Vaults this machine was removed from and has asked to join again, until it is let in.
    CREATE TABLE IF NOT EXISTS db_vault_rejoin (
        collection TEXT PRIMARY KEY,
        asked_at   INTEGER NOT NULL
    );
    -- An ask whose answer was not taken, its list not holding all this machine holds.
    CREATE TABLE IF NOT EXISTS db_vault_rejoin_short (
        collection TEXT PRIMARY KEY
    );
    -- A stop that has not finished: the entries of the Vault judged to be on the other machines, each with what it held then.
    CREATE TABLE IF NOT EXISTS db_vault_stopping (
        vault_id TEXT PRIMARY KEY,
        held     TEXT NOT NULL
    );";

/// Where a shared Vault came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Made on this machine, and offered to the person's other machines.
    Origin,
    /// Arrived from another machine of the person's.
    Replica,
}

impl Role {
    pub fn text(self) -> &'static str {
        match self {
            Role::Origin => "origin",
            Role::Replica => "replica",
        }
    }

    fn parse(text: &str) -> Role {
        if text == "origin" {
            Role::Origin
        } else {
            Role::Replica
        }
    }
}

/// A Vault whose tier is LAN: a Vault with no row here is on This machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sharing {
    pub vault_id: String,
    pub collection: String,
    pub role: Role,
    /// The machine a replica came from (its install id); empty for an origin.
    pub from_machine: String,
    /// What that machine is called; empty for an origin.
    pub from_label: String,
}

/// Why a Vault was not shared, or did not arrive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareError {
    NoSuchVault,
    AlreadyShared,
    /// Another install of this computer holds the sync lock.
    NotActive,
    /// The Vault key is not open on this machine.
    Locked,
    /// This machine could not make or open the collection's key.
    NoKey,
    /// The keys it was handed were not signed for it by the machine that offered the Vault.
    Unsigned,
    /// An offer this machine does not take: a Vault it declined, one it holds, or an id that is not a Vault's.
    NotWanted,
    /// A Vault that is not shared: there is nothing to stop.
    NotShared,
    /// A removal that names the machine it is made on: that is Stop syncing.
    ThisMachine,
    /// A removal of a machine that is not in the Vault.
    NoSuchMachine,
    /// A removal made by a machine that has itself been removed from the Vault.
    Removed,
    /// A removal that did not take: the machine is still listed, because of a removal made apart from this one.
    NotTaken,
    /// An answer to a question about the Vault's machines that is not open, or has changed since it was shown.
    NoQuestion,
    /// An ask to join again, made by a machine that was not removed from the Vault.
    NotRemoved,
    /// Not now: this machine is catching up with the others, or an earlier removal is still being settled.
    Busy,
    Layer(String),
}

impl std::fmt::Display for ShareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ShareError::NoSuchVault => f.write_str("there is no such Vault"),
            ShareError::AlreadyShared => f.write_str("this Vault is already shared; a computer that was removed from it can ask to join again from its own Vault pane"),
            ShareError::NotActive => f.write_str("another AgentMux on this computer is the one that syncs"),
            ShareError::NoKey => f.write_str("this machine could not make the Vault's key"),
            ShareError::Locked => f.write_str("the Vault is locked on this machine: open it first"),
            ShareError::Unsigned => f.write_str("the Vault's keys were not signed by the machine that offered it"),
            ShareError::NotWanted => f.write_str("this machine does not take that Vault"),
            ShareError::NotShared => f.write_str("this Vault is not shared"),
            ShareError::ThisMachine => f.write_str("this is the machine you are on: use Stop syncing here"),
            ShareError::NoSuchMachine => f.write_str("that machine is not in this Vault"),
            ShareError::Removed => f.write_str("this machine was removed from the Vault"),
            ShareError::NotTaken => f.write_str("that computer was not removed: your computers disagree about which of them was, and that has to be answered first"),
            ShareError::NoQuestion => f.write_str("that question has changed or is answered: look at the Vault again"),
            ShareError::NotRemoved => f.write_str("this machine was not removed from the Vault"),
            ShareError::Busy => f.write_str("this machine is catching up with the others: try again in a minute"),
            ShareError::Layer(why) => write!(f, "{why}"),
        }
    }
}

fn db(e: rusqlite::Error) -> ShareError {
    ShareError::Layer(e.to_string())
}

fn layer(e: OpError) -> ShareError {
    ShareError::Layer(format!("{e:?}"))
}

/// Creates the table.
pub fn init(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(SCHEMA)
}

fn record(conn: &Connection, vault_id: &str, collection: &str, role: Role, from_machine: &str, from_label: &str, now_ms: i64) -> Result<(), ShareError> {
    conn.execute(
        "INSERT INTO db_vault_sharing (vault_id, collection, role, from_machine, from_label, changed_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![vault_id, collection, role.text(), from_machine, from_label, now_ms],
    )
    .map_err(db)?;
    Ok(())
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Sharing> {
    Ok(Sharing { vault_id: r.get(0)?, collection: r.get(1)?, role: Role::parse(&r.get::<_, String>(2)?), from_machine: r.get(3)?, from_label: r.get(4)? })
}

/// The Vault's sharing, if it has any: none means it is on This machine.
pub fn get(conn: &Connection, vault_id: &str) -> rusqlite::Result<Option<Sharing>> {
    init(conn)?;
    conn.query_row("SELECT vault_id, collection, role, from_machine, from_label FROM db_vault_sharing WHERE vault_id = ?1", params![vault_id], row).optional()
}

/// The Vault's sharing, by its collection's id.
pub fn get_by_collection(conn: &Connection, collection: &str) -> rusqlite::Result<Option<Sharing>> {
    init(conn)?;
    conn.query_row("SELECT vault_id, collection, role, from_machine, from_label FROM db_vault_sharing WHERE collection = ?1", params![collection], row).optional()
}

/// The id of the collection of `vault_id` as the connection holds it: the id the log and the other machines name it by. A
/// Vault that is not shared has none, and is named by its own id (what the capture and the take do before it has a row).
pub fn collection_in(conn: &Connection, vault_id: &str) -> String {
    conn.query_row("SELECT collection FROM db_vault_sharing WHERE vault_id = ?1", params![vault_id], |r| r.get(0)).unwrap_or_else(|_| vault_id.to_string())
}

/// The Vault whose collection is `collection` as the connection holds it: what an entry names in this store.
pub fn vault_in(conn: &Connection, collection: &str) -> String {
    conn.query_row("SELECT vault_id FROM db_vault_sharing WHERE collection = ?1", params![collection], |r| r.get(0)).unwrap_or_else(|_| collection.to_string())
}

/// [`collection_in`] for a caller that does not hold the store's connection.
pub fn collection_of(store: &Store, vault_id: &str) -> String {
    store.conn().lock().map(|conn| collection_in(&conn, vault_id)).unwrap_or_else(|_| vault_id.to_string())
}

/// [`vault_in`] for a caller that does not hold the store's connection.
pub fn vault_of(store: &Store, collection: &str) -> String {
    store.conn().lock().map(|conn| vault_in(&conn, collection)).unwrap_or_else(|_| collection.to_string())
}

/// [`list`] over a store that may never have shared a Vault: it makes no table.
pub fn list_if_any(store: &Store) -> Result<Vec<Sharing>, String> {
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    let made = conn.query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'db_vault_sharing'", [], |_| Ok(())).is_ok();
    if !made {
        return Ok(Vec::new());
    }
    list(&conn).map_err(|e| e.to_string())
}

/// Every Vault that is shared, in the order they were.
pub fn list(conn: &Connection) -> rusqlite::Result<Vec<Sharing>> {
    init(conn)?;
    let mut stmt = conn.prepare("SELECT vault_id, collection, role, from_machine, from_label FROM db_vault_sharing ORDER BY changed_at, vault_id")?;
    let rows = stmt.query_map([], row)?;
    rows.collect()
}

fn vault_name(conn: &Connection, vault_id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT name FROM db_vaults WHERE id = ?1", params![vault_id], |r| r.get(0)).optional()
}

/// The name of the Vault whose collection is `collection`.
fn collection_name(conn: &Connection, collection: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT v.name FROM db_vault_sharing s JOIN db_vaults v ON v.id = s.vault_id WHERE s.collection = ?1", params![collection], |r| r.get(0)).optional()
}

/// The person turned LAN on for `vault_id`: this machine founds a collection for it, under an id made at random (Personal
/// has the same id on every machine, and each machine's Personal is its own collection), makes its key and offers it to
/// their other machines. A Vault that has a collection for AgentMux Cloud only is served and offered from now on.
/// Returns the collection's id. Entries are written into it by the capture (sync_capture), which the next change to the
/// Vault, or the first round, starts. Nothing is sent from here.
pub fn turn_on_lan(ctx: &mut Ctx, vault_id: &str, host_label: &str) -> Result<String, ShareError> {
    let Some(existing) = shareable(ctx, vault_id)? else { return found_collection(ctx, vault_id, host_label, false) };
    if served::is(ctx.conn, &existing.collection).map_err(db)? {
        return Err(ShareError::AlreadyShared);
    }
    serve(ctx, &existing.collection).map(|()| existing.collection)
}

/// The person turned AgentMux Cloud on for `vault_id`: a Vault with no collection gets one that no machine is offered or
/// answered about; one that has a collection is only marked. Returns the collection's id. A collection that is not served
/// has no rounds with other machines: after a restart its changes are written into its log only once this run has read
/// its cloud copy (`sync_rewind`).
pub fn turn_on_cloud(ctx: &mut Ctx, vault_id: &str, host_label: &str) -> Result<String, ShareError> {
    let Some(existing) = shareable(ctx, vault_id)? else { return found_collection(ctx, vault_id, host_label, true) };
    served::set_cloud(ctx.conn, &existing.collection, true).map_err(db)?;
    Ok(existing.collection)
}

/// The Vault's sharing, if it has one, after the checks either way of turning it on makes first.
fn shareable(ctx: &Ctx, vault_id: &str) -> Result<Option<Sharing>, ShareError> {
    if !ctx.active {
        return Err(ShareError::NotActive);
    }
    if vault_name(ctx.conn, vault_id).map_err(db)?.is_none() {
        return Err(ShareError::NoSuchVault);
    }
    get(ctx.conn, vault_id).map_err(db)
}

/// Whether `collection` was founded for the cloud alone and still lets no machine join by itself.
fn closed_since_founding(ctx: &Ctx, collection: &str) -> bool {
    let Some(chain) = ctx.chains.get(collection) else { return false };
    let founded = chain.entries.first().is_some_and(|e| matches!(e.change, Change::Found { policy: Policy::Approve, .. }));
    founded && chain.state(collection).is_ok_and(|state| state.policy != Policy::AutoProven)
}

/// Serves a collection that was not. One founded for the cloud alone now lets the person's own machines join by
/// themselves; any other keeps the policy it has.
fn serve(ctx: &mut Ctx, collection: &str) -> Result<(), ShareError> {
    let conn = ctx.conn;
    let tx = conn.unchecked_transaction().map_err(db)?;
    served::set(conn, collection, true).map_err(db)?;
    if closed_since_founding(ctx, collection) {
        ops::change(ctx, collection, Change::SetPolicy { policy: Policy::AutoProven }).map_err(layer)?;
    }
    tx.commit().map_err(db)
}

fn mark_cloud_only(conn: &Connection, collection: &str) -> Result<(), ShareError> {
    served::set(conn, collection, false).map_err(db)?;
    served::set_cloud(conn, collection, true).map_err(db)
}

/// Founds the collection of `vault_id` and records it as the Vault's. One made for the cloud only is served to none from
/// the moment it exists. Its policy is `Approve` so that an older build, which does not know it is unserved, still lets
/// no machine join it by itself.
fn found_collection(ctx: &mut Ctx, vault_id: &str, host_label: &str, cloud_only: bool) -> Result<String, ShareError> {
    let conn = ctx.conn;
    let policy = if cloud_only { Policy::Approve } else { Policy::AutoProven };
    let collection = format!("{COLLECTION_PREFIX}{}", uuid::Uuid::new_v4().simple());
    sync_capture::init(conn).map_err(db)?;
    let box_key = crate::backend::jekt_seal::box_public(ctx.me.private).ok_or(ShareError::NoKey)?;
    let me = Subject::machine(ctx.me.private, &box_key, host_label).ok_or(ShareError::NoKey)?;
    // The collection, its first key and the Vault's row are made together or not at all.
    let tx = conn.unchecked_transaction().map_err(db)?;
    let chains: &mut BTreeMap<_, _> = ctx.chains;
    let done = ops::found(conn, chains, ctx.keys, &collection, sync_capture::KIND, &me, ctx.me.private, policy, ctx.now_ms)
        .map_err(layer)
        .and_then(|()| record(conn, vault_id, &collection, Role::Origin, "", "", ctx.now_ms))
        .and_then(|()| if cloud_only { mark_cloud_only(conn, &collection) } else { Ok(()) });
    match done {
        Ok(()) => tx.commit().map(|()| collection.clone()).map_err(db),
        Err(e) => {
            ctx.chains.remove(&collection);
            Err(e)
        }
    }
}

/// A Vault this machine could join, as another machine of the person's offers it: its collection and its name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub collection: String,
    pub kind: String,
    pub name: String,
}

/// `sync.offers` for the Vault's kind: the shared Vaults this machine could take `caller` into, named. Empty unless the caller
/// is proven to be the person's own machine.
pub fn offers(ctx: &Ctx, caller: &str) -> Result<Vec<Offer>, OpError> {
    let mut out = Vec::new();
    for offered in ops::offers(ctx, caller)?.into_iter().filter(|o| o.kind == sync_capture::KIND) {
        let name = collection_name(ctx.conn, &offered.collection).ok().flatten().unwrap_or_default();
        out.push(Offer { collection: offered.collection, kind: offered.kind, name });
    }
    Ok(out)
}

/// Whether this machine takes `offer`: a Vault, whose collection has an id a Vault's collection is given, that this machine
/// is not a member of, did not decline and does not already have.
pub fn wants(ctx: &Ctx, offer: &Offer) -> bool {
    ctx.active
        && offer.kind == sync_capture::KIND
        && offer.collection.starts_with(COLLECTION_PREFIX)
        && offer.collection.len() <= 64
        && !ctx.chains.contains_key(&offer.collection)
        && matches!(declined::is_declined(ctx.conn, &offer.collection), Ok(false))
        && matches!(get_by_collection(ctx.conn, &offer.collection), Ok(None))
}

/// A machine that joined a shared Vault after this machine first saw it: its install id, what it calls itself, and when this machine saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinedLine {
    pub machine: String,
    pub label: String,
    pub seen_ms: i64,
}

/// Notes the machines (`others`: install id and name) that are members of the shared Vault `collection` besides this one. The first look
/// takes them as the ones that were there; one that is new at a later look is a machine that joined.
pub fn note_members(conn: &Connection, collection: &str, others: &[(String, String)], now_ms: i64) -> rusqlite::Result<()> {
    init(conn)?;
    let looked: i64 = conn.query_row("SELECT COUNT(*) FROM db_vault_sync_members WHERE collection = ?1", params![collection], |r| r.get(0))?;
    let baseline = i64::from(looked == 0);
    if looked == 0 {
        // The first look is marked even when no other machine is there, so a machine that comes after it is a join.
        conn.execute("INSERT OR IGNORE INTO db_vault_sync_members (collection, machine, label, seen_ms, baseline) VALUES (?1, '', '', ?2, 1)", params![collection, now_ms])?;
    }
    for (machine, label) in others {
        conn.execute(
            "INSERT OR IGNORE INTO db_vault_sync_members (collection, machine, label, seen_ms, baseline) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![collection, machine, label, now_ms, baseline],
        )?;
    }
    Ok(())
}

/// The machines that joined the shared Vault after this machine first saw it, oldest first: the lines "machine X joined" of its history.
pub fn joined_lines(conn: &Connection, collection: &str) -> rusqlite::Result<Vec<JoinedLine>> {
    init(conn)?;
    let mut stmt = conn.prepare("SELECT machine, label, seen_ms FROM db_vault_sync_members WHERE collection = ?1 AND baseline = 0 ORDER BY seen_ms, machine")?;
    let rows = stmt.query_map(params![collection], |r| Ok(JoinedLine { machine: r.get(0)?, label: r.get(1)?, seen_ms: r.get(2)? }))?;
    rows.collect()
}

/// Notes that a change of `machine` to the Vault `collection` was refused for being dated ahead: one line for each machine, at
/// the last time.
pub fn note_clock(conn: &Connection, collection: &str, machine: &str, now_ms: i64) -> rusqlite::Result<()> {
    init(conn)?;
    conn.execute(
        "INSERT INTO db_vault_sync_clock (collection, machine, seen_ms) VALUES (?1, ?2, ?3)
         ON CONFLICT (collection, machine) DO UPDATE SET seen_ms = MAX(seen_ms, excluded.seen_ms)",
        params![collection, machine, now_ms],
    )?;
    Ok(())
}

/// The machines noted by [`note_clock`] for `collection`, each with when, oldest first.
pub fn clock_lines(conn: &Connection, collection: &str) -> rusqlite::Result<Vec<(String, i64)>> {
    init(conn)?;
    let mut stmt = conn.prepare("SELECT machine, seen_ms FROM db_vault_sync_clock WHERE collection = ?1 ORDER BY seen_ms, machine")?;
    let rows = stmt.query_map(params![collection], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

/// Notes that the person kept `machine` in the Vault `collection`: one line for each machine, at the last time.
pub fn note_kept(conn: &Connection, collection: &str, machine: &str, now_ms: i64) -> rusqlite::Result<()> {
    init(conn)?;
    conn.execute(
        "INSERT INTO db_vault_sync_kept (collection, machine, seen_ms) VALUES (?1, ?2, ?3)
         ON CONFLICT (collection, machine) DO UPDATE SET seen_ms = MAX(seen_ms, excluded.seen_ms)",
        params![collection, machine, now_ms],
    )?;
    Ok(())
}

/// The machines noted by [`note_kept`] for `collection`, each with when, oldest first.
pub fn kept_lines(conn: &Connection, collection: &str) -> rusqlite::Result<Vec<(String, i64)>> {
    init(conn)?;
    let mut stmt = conn.prepare("SELECT machine, seen_ms FROM db_vault_sync_kept WHERE collection = ?1 ORDER BY seen_ms, machine")?;
    let rows = stmt.query_map(params![collection], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

/// Notes that `machine`, which this machine removed from the Vault `collection`, was let in again by `by`: one line for each
/// pair, at the first time it was seen.
pub fn note_let_back(conn: &Connection, collection: &str, machine: &str, by: &str, now_ms: i64) -> rusqlite::Result<()> {
    init(conn)?;
    conn.execute(
        "INSERT OR IGNORE INTO db_vault_sync_let_back (collection, machine, by_machine, seen_ms) VALUES (?1, ?2, ?3, ?4)",
        params![collection, machine, by, now_ms],
    )?;
    Ok(())
}

/// What [`note_let_back`] noted for `collection`: the machine, who let it in and when, oldest first.
pub fn let_back_noted(conn: &Connection, collection: &str) -> rusqlite::Result<Vec<(String, String, i64)>> {
    init(conn)?;
    let mut stmt = conn.prepare("SELECT machine, by_machine, seen_ms FROM db_vault_sync_let_back WHERE collection = ?1 ORDER BY seen_ms, machine")?;
    let rows = stmt.query_map(params![collection], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    rows.collect()
}

/// This machine as it asks to join (the request `sync.join` takes).
pub fn me(ctx: &Ctx, host_label: &str) -> Option<Subject> {
    let box_key = crate::backend::jekt_seal::box_public(ctx.me.private)?;
    Subject::machine(ctx.me.private, &box_key, host_label)
}

/// A Vault that arrived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrival {
    pub vault_id: String,
    pub collection: String,
    pub name: String,
}

/// Whether a character changes how the text around it is drawn, or is not drawn at all (a control character, a direction mark or
/// override, a zero-width or joining mark, a line or paragraph separator, a soft hyphen, a byte order mark, a tag character): a name another
/// machine sends never carries one.
fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}' | '\u{E0000}'..='\u{E007F}'
        )
}

/// A name another machine sent as it is shown here: without any such character, at most `max` characters, and no space at either end.
fn clean_text(text: &str, max: usize) -> String {
    text.chars().filter(|c| !unseen(*c)).take(max).collect::<String>().trim().to_string()
}

/// A machine's label as it is shown here, at most `MAX_LABEL` characters.
pub(crate) fn clean_label(label: &str) -> String {
    clean_text(label, MAX_LABEL)
}

/// A name no Vault here has (without regard to case): `base`, or `base 2`, `base 3`.
fn free_name(conn: &Connection, base: &str) -> rusqlite::Result<String> {
    let taken = |name: &str| -> rusqlite::Result<bool> { conn.query_row("SELECT EXISTS (SELECT 1 FROM db_vaults WHERE lower(name) = lower(?1))", params![name], |r| r.get(0)) };
    let base: String = base.chars().take(MAX_NAME - 4).collect();
    let mut name = base.clone();
    let mut n = 2;
    while taken(&name)? {
        name = format!("{base} {n}");
        n += 1;
    }
    Ok(name)
}

/// This machine was added to the collection `offer` names, by `from` (the machine that offered it, whose chain this machine
/// trusts because it proved to be the person's own): takes the chain and the keys, and makes the Vault here, named
/// "<name> (from <machine>)", with agent access **None**. Nothing is kept unless all of it is.
pub fn arrive(ctx: &mut Ctx, from: &str, from_label: &str, offer: &Offer, entries: Vec<Entry>, keys: Vec<(u32, String)>, sigs: Vec<String>) -> Result<Arrival, ShareError> {
    if !wants(ctx, offer) {
        return Err(ShareError::NotWanted);
    }
    let chain = ops::take_join(&offer.collection, ctx.me.id, entries, &|m| m == from).map_err(|e| ShareError::Layer(format!("{e:?}")))?;
    if !ops::join_keys_signed(&chain, &offer.collection, from, ctx.me.id, &keys, &sigs) {
        return Err(ShareError::Unsigned);
    }
    let conn = ctx.conn;
    sync_capture::init(conn).map_err(db)?;
    init(conn).map_err(db)?;
    let label = clean_label(from_label);
    let named = clean_text(&offer.name, MAX_NAME);
    let called = if named.is_empty() { "Vault".to_string() } else { named };
    let tx = conn.unchecked_transaction().map_err(db)?;
    let delivery = ctx.keys;
    let chains: &mut BTreeMap<_, _> = ctx.chains;
    let done = ops::adopt(conn, chains, &offer.collection, sync_capture::KIND, chain, ctx.now_ms).map_err(layer).and_then(|()| {
        // After the chain, since a key is kept as the entry's that starts its epoch; inside the change, so a join that
        // fails keeps none.
        if delivery.take(&offer.collection, &keys) == 0 {
            return Err(ShareError::NoKey);
        }
        let name = free_name(conn, &format!("{called} (from {label})")).map_err(db)?;
        let vault_id = format!("{VAULT_PREFIX}{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        // The same row `Store::vault_add` writes, with no agent allowed.
        conn.execute(
            "INSERT INTO db_vaults (id, name, agents, agent_ids, position, created_at) VALUES (?1, ?2, 'none', '[]', COALESCE((SELECT MAX(position) + 1 FROM db_vaults), 0), ?3)",
            params![vault_id, name, ctx.now_ms],
        )
        .map_err(db)?;
        record(conn, &vault_id, &offer.collection, Role::Replica, from, &label, ctx.now_ms)?;
        Ok(Arrival { vault_id, collection: offer.collection.clone(), name })
    });
    match done {
        Ok(arrival) => tx.commit().map(|()| arrival).map_err(db),
        Err(e) => {
            ctx.chains.remove(&offer.collection);
            Err(e)
        }
    }
}

#[cfg(test)]
#[path = "sharing_tests.rs"]
mod tests;

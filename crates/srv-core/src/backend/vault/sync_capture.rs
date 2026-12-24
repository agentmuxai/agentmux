// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Vault's entries as records in the sync layer's log (docs/specs/SPEC_VAULT_SHARED_ACROSS_MACHINES_LAN_AND_CLOUD_2026_11_01.md
//! section 6): what a machine writes into a Vault's collection when its entries change.
//!
//! [`capture`] reads one Vault's entries from the store and writes whatever changed since the last capture into the
//! Vault's collection, one record per entry, named by the entry's link id (the id that is the same on every machine). A
//! record's body is the entry's [`EntryBody`](super::sync_record::EntryBody) sealed with the Vault's key at the epoch the
//! record carries, so the log, a LAN peer, the relay and the cloud see only the clear header. An entry that is gone, or
//! moved to another Vault, ends its record with a tombstone. It sends nothing and changes no entry: taking a record from
//! another machine into the store is the next step.
//!
//! What this machine keeps to itself does not go: a sign-in that [`stays_here`], the agents an entry is shared with, and
//! when it was last used (`EntryBody` leaves those out).

use ring::hmac;
use rusqlite::{params, Connection, OptionalExtension};
use zeroize::Zeroizing;

use super::seal::{self, Key};
use super::sync_capture_kinds as kinds;
use super::sync_links;
use super::sync_record::{stays_here, EntryBody, Profiles};
use super::sync_store::links_of;
use super::tidy;
use crate::backend::storage::store::Store;
use crate::backend::storage::vault::VaultRow;
use super::sync_merge::{Decision, Side};
use crate::backend::user_sync::away;
use crate::backend::user_sync::hlc::Version;
use crate::backend::user_sync::log::{self, Signer};
use crate::backend::user_sync::record::Header;
use crate::backend::user_sync::seal::{self as user_seal, KeyRing};

/// The kind of a Vault's collection.
pub const KIND: &str = "vault";

/// What a capture remembers: per entry its Vault, the record it was written as and a digest of what was written, so an
/// unchanged entry costs one lookup and no new version (a sealed body is different every time, so the log cannot say).
const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_sync_vault_seen (
        entry_id TEXT PRIMARY KEY,
        vault    TEXT NOT NULL,
        record   TEXT NOT NULL,
        hash     TEXT NOT NULL
    );
    -- Records the log holds that the store could not take (an error, or a kind this version does not know yet): taken again
    -- from the log by `Taker::retake`, because a record the log holds is never sent again.
    CREATE TABLE IF NOT EXISTS db_sync_vault_retake (
        vault  TEXT NOT NULL,
        record TEXT NOT NULL,
        -- Why the other side of a conflict was kept, when the record won one: the retake keeps it the same way.
        kept   TEXT,
        PRIMARY KEY (vault, record)
    );
    -- Records a round brought into the log that the store has not taken yet, with what the layer decided about each: noted by the
    -- Vault's adapter as the layer applies the record, taken into the store by `Taker::take_arrived`.
    CREATE TABLE IF NOT EXISTS db_sync_vault_arrived (
        collection TEXT NOT NULL,
        origin     TEXT NOT NULL,
        seq        INTEGER NOT NULL,
        -- applied: the record follows on; won: a conflict this record won; lost: a conflict this record lost.
        how        TEXT NOT NULL,
        kept       TEXT,
        PRIMARY KEY (collection, origin, seq)
    );
    -- Entries that hold tags the record this machine wrote does not say (a conflict added the other side's): the next
    -- capture writes them again, so that every machine has them.
    CREATE TABLE IF NOT EXISTS db_sync_vault_resend (entry_id TEXT PRIMARY KEY);
    -- Records this machine no longer writes an entry under (it follows another machine's, see `sync_take`): ended with a
    -- tombstone by the next capture.
    CREATE TABLE IF NOT EXISTS db_sync_vault_ended (
        vault  TEXT NOT NULL,
        record TEXT NOT NULL,
        PRIMARY KEY (vault, record)
    );
    -- Entries the last capture of their Vault could not open, and so left as they are in the log.
    CREATE TABLE IF NOT EXISTS db_sync_vault_unreadable (
        entry_id TEXT PRIMARY KEY,
        vault    TEXT NOT NULL
    );
    -- Vaults with a change that waits for a key that has not come yet.
    CREATE TABLE IF NOT EXISTS db_sync_vault_no_key (
        vault TEXT PRIMARY KEY
    );
    -- How many passes in a row did not finish.
    CREATE TABLE IF NOT EXISTS db_sync_vault_pass (
        id     INTEGER PRIMARY KEY CHECK (id = 1),
        failed INTEGER NOT NULL
    );";

/// Creates the log's tables and this module's.
pub fn init(conn: &Connection) -> rusqlite::Result<()> {
    log::init(conn)?;
    conn.execute_batch(SCHEMA)?;
    conn.execute_batch(kinds::SCHEMA)?;
    conn.execute_batch(super::sharing::SCHEMA)
}

/// What a capture did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Captured {
    /// Records written: an entry's first version, or a changed one.
    pub written: usize,
    /// Records ended with a tombstone: an entry deleted, or moved to another Vault, or a grant revoked.
    pub tombstoned: usize,
    /// Activity lines written.
    pub lines: usize,
    /// Site grants written.
    pub grants: usize,
}

/// For `log::append_local_with`: seals `body` for the place the record will have, under the Vault's key at the epoch the
/// record carries. It is the layer's own seal, so the layer can open what a Vault wrote when it writes the record again at a
/// new epoch (`ops::reissue`) without knowing anything of the Vault.
pub use crate::backend::user_sync::seal::sealer;

/// What is kept of a body to tell later whether it changed: an HMAC under this machine's own key, never a bare hash. A
/// hash of the body would let anyone holding the database test guesses at a low-entropy secret (everything else in the body
/// is in the tables beside it) without either key.
fn digest(key: &Key, body: &[u8]) -> String {
    let mut ctx = hmac::Context::with_key(&hmac::Key::new(hmac::HMAC_SHA256, &key[..]));
    ctx.update(b"agentmux-vault-sync-seen-v1\0");
    ctx.update(body);
    ctx.sign().as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// The body a record carries for `row`: the entry as [`EntryBody`] writes it, with its link ids, as the bytes that are
/// sealed and compared. Wiped when dropped.
pub(super) fn body_of(store: &Store, row: &VaultRow, key: &Key, profiles: &dyn Profiles) -> Result<Zeroizing<Vec<u8>>, String> {
    body_with(store, row, &seal::open(key, &row.id, &row.sealed)?, profiles)
}

/// [`body_of`] for a row whose values are already open.
fn body_with(store: &Store, row: &VaultRow, parts: &seal::Parts, profiles: &dyn Profiles) -> Result<Zeroizing<Vec<u8>>, String> {
    let body = EntryBody::of_row(row, parts, profiles).with_link_ids(links_of(store, &row.id)?.ids());
    Ok(Zeroizing::new(serde_json::to_vec(&body).map_err(|e| e.to_string())?))
}

/// What [`mark_seen`] notes of `row` as it is stored now. Comparing it with what was noted tells whether an entry still
/// holds what the log does, which two machines' clocks cannot.
pub(super) fn seen_hash(store: &Store, row: &VaultRow, key: &Key, profiles: &dyn Profiles) -> Result<String, String> {
    Ok(digest(key, &body_of(store, row, key, profiles)?))
}

/// Notes that `row`, as it is stored now, is what the log holds for `record` in `vault_id`: a capture then finds nothing
/// changed. Taking a record into the store ends with this, or the next capture would write the taken entry back as a new
/// version made here.
pub(super) fn mark_seen(store: &Store, row: &VaultRow, record: &str, key: &Key, profiles: &dyn Profiles) -> Result<(), String> {
    let hash = seen_hash(store, row, key, profiles)?;
    // The table names the collection a record is in, which is not always the Vault's own id (`sharing`).
    let collection = super::sharing::collection_of(store, &row.vault_id);
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    conn.execute("INSERT OR REPLACE INTO db_sync_vault_seen (entry_id, vault, record, hash) VALUES (?1, ?2, ?3, ?4)", params![row.id, collection, record, hash]).map_err(|e| e.to_string())?;
    Ok(())
}

/// Whether `row` was changed here since what was last seen of it, so the change is in no log yet. An entry nothing was
/// ever seen of is not one.
pub(super) fn changed_since_seen(store: &Store, row: &VaultRow, key: &Key, profiles: &dyn Profiles) -> Result<bool, String> {
    let seen = {
        let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
        seen_of(&conn, &row.id).map_err(|e| e.to_string())?
    };
    let Some(seen) = seen else { return Ok(false) };
    Ok(digest(key, &body_of(store, row, key, profiles)?) != seen.hash)
}

/// Notes that the store did not take `record` of `vault`, which the log holds: `Taker::retake` takes it again.
/// `kept` is why the side of a conflict this machine held is kept, if the record won one.
pub(super) fn retake_mark(store: &Store, vault: &str, record: &str, kept: Option<&str>) -> Result<(), String> {
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    conn.execute("INSERT OR IGNORE INTO db_sync_vault_retake (vault, record, kept) VALUES (?1, ?2, ?3)", params![vault, record, kept]).map_err(|e| e.to_string())?;
    Ok(())
}

/// Notes what the layer decided about a record it has just applied, so the store takes it ([`Taker::take_arrived`]). Written over
/// the layer's own connection, as the layer applies the record; a record the layer kept the older side of is not noted. A note
/// that cannot be written is logged: the next full look at the log is what finds the record then.
pub(super) fn arrived_mark(conn: &Connection, h: &Header, decision: &Decision) {
    let (how, kept) = match decision {
        Decision::KeptLocal => return,
        Decision::Applied => ("applied", None),
        Decision::Conflict { current: Side::Incoming, kept, .. } => ("won", Some(kept.label())),
        Decision::Conflict { current: Side::Local, kept, .. } => ("lost", Some(kept.label())),
    };
    if let Err(e) = conn.execute(
        "INSERT OR REPLACE INTO db_sync_vault_arrived (collection, origin, seq, how, kept) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![h.collection, h.origin, h.seq as i64, how, kept],
    ) {
        tracing::warn!(collection = %h.collection, record = %h.record, error = %e, "vault sync: a record that arrived could not be noted for the store");
    }
}

/// What the layer decided about a record that arrived and the store has not taken.
pub(super) struct Arrived {
    pub origin: String,
    pub seq: u64,
    pub how: String,
    pub kept: Option<String>,
}

/// The records of `collection` that arrived and are not taken yet, in the order they were noted.
pub(super) fn arrived_pending(store: &Store, collection: &str) -> Result<Vec<Arrived>, String> {
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    let mut stmt = conn.prepare("SELECT origin, seq, how, kept FROM db_sync_vault_arrived WHERE collection = ?1 ORDER BY rowid").map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![collection], |r| Ok(Arrived { origin: r.get(0)?, seq: r.get::<_, i64>(1)? as u64, how: r.get(2)?, kept: r.get(3)? })).map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// Notes that `entry_id` is to be written by the next capture even if nothing was changed here since what was seen of it.
pub(super) fn owe_resend(store: &Store, entry_id: &str) -> Result<(), String> {
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    conn.execute("INSERT OR IGNORE INTO db_sync_vault_resend (entry_id) VALUES (?1)", params![entry_id]).map_err(|e| e.to_string())?;
    Ok(())
}

/// Whether [`owe_resend`] was noted of `entry_id` and no capture has written it since.
pub(super) fn resend_owed(conn: &Connection, entry_id: &str) -> Result<bool, String> {
    conn.query_row("SELECT EXISTS(SELECT 1 FROM db_sync_vault_resend WHERE entry_id = ?1)", params![entry_id], |r| r.get(0)).map_err(|e| e.to_string())
}

/// Notes that the record `h` names is the side of a conflict that lost and is still to be kept beside its entry: it waits
/// as an arrived record, which each pass takes up again, and is counted with the records waiting.
pub(super) fn keep_later(store: &Store, h: &Header, kept: &str) -> Result<(), String> {
    {
        let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT OR REPLACE INTO db_sync_vault_arrived (collection, origin, seq, how, kept) VALUES (?1, ?2, ?3, 'lost', ?4)",
            params![h.collection, h.origin, h.seq as i64, kept],
        )
        .map_err(|e| e.to_string())?;
    }
    retried(store, &h.collection, &h.record)
}

/// The side of a conflict of `record` is kept: it is counted no more, unless the record itself still waits to be taken.
pub(super) fn kept_now(store: &Store, vault: &str, record: &str) -> Result<(), String> {
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    conn.execute(
        "DELETE FROM db_sync_vault_retries WHERE vault = ?1 AND record = ?2 AND NOT EXISTS (SELECT 1 FROM db_sync_vault_retake WHERE vault = ?1 AND record = ?2)",
        params![vault, record],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// A record that arrived is taken, or is not going to be.
pub(super) fn arrived_clear(store: &Store, collection: &str, origin: &str, seq: u64) -> Result<(), String> {
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    conn.execute("DELETE FROM db_sync_vault_arrived WHERE collection = ?1 AND origin = ?2 AND seq = ?3", params![collection, origin, seq as i64]).map_err(|e| e.to_string())?;
    Ok(())
}

/// `record` of `vault` is in the store, or is no longer to be taken.
pub(super) fn retake_clear(store: &Store, vault: &str, record: &str) -> Result<(), String> {
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    conn.execute("DELETE FROM db_sync_vault_retake WHERE vault = ?1 AND record = ?2", params![vault, record]).map_err(|e| e.to_string())?;
    conn.execute("DELETE FROM db_sync_vault_retries WHERE vault = ?1 AND record = ?2", params![vault, record]).map_err(|e| e.to_string())?;
    Ok(())
}

/// How many times the store tries a waiting record again before the pane says it could not be applied.
pub(super) const STUCK_AFTER: u32 = 3;

/// Notes that `record` was tried again and still could not be taken.
pub(super) fn retried(store: &Store, vault: &str, record: &str) -> Result<(), String> {
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    conn.execute(
        "INSERT INTO db_sync_vault_retries (vault, record, tries) VALUES (?1, ?2, 1) ON CONFLICT (vault, record) DO UPDATE SET tries = tries + 1",
        params![vault, record],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// How many records of `vault` have still not been taken after [`STUCK_AFTER`] tries.
pub(super) fn stuck(conn: &Connection, vault: &str) -> u32 {
    conn.query_row("SELECT COUNT(*) FROM db_sync_vault_retries WHERE vault = ?1 AND tries >= ?2", params![vault, STUCK_AFTER], |r| r.get(0)).unwrap_or(0)
}

/// The records of `vault` to take again, in the order they were noted.
pub(super) fn retake_pending(store: &Store, vault: &str) -> Result<Vec<(String, Option<String>)>, String> {
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    let mut stmt = conn.prepare("SELECT record, kept FROM db_sync_vault_retake WHERE vault = ?1 ORDER BY rowid").map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![vault], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))).map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// Every entry that has been written: the record it is written under.
fn records_written(store: &Store) -> Result<std::collections::HashMap<String, String>, String> {
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    let mut stmt = conn.prepare("SELECT entry_id, record FROM db_sync_vault_seen").map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// The Vault and record `entry_id` is written under, if it has been written; otherwise the record it will be written
/// under, which is its own link id, with no Vault (nothing of it is in any log).
pub(super) fn identity_of(store: &Store, entry_id: &str) -> Result<Option<(String, String)>, String> {
    {
        let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = seen_of(&conn, entry_id).map_err(|e| e.to_string())? {
            return Ok(Some((s.vault, s.record)));
        }
    }
    Ok(store.vault_link_primary(entry_id).map_err(|e| e.to_string())?.map(|p| (String::new(), p)))
}

/// Notes that `record` in `vault` is no longer written: the next capture of that Vault ends it with a tombstone.
pub(super) fn end_record(store: &Store, vault: &str, record: &str) -> Result<(), String> {
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    conn.execute("INSERT OR IGNORE INTO db_sync_vault_ended (vault, record) VALUES (?1, ?2)", params![vault, record]).map_err(|e| e.to_string())?;
    Ok(())
}

/// `entry_id` was moved to the Vault `to`. A shared `to` writes it and ends the record it left. One that is not shared
/// has no capture, so the record would stay live for the other machines and a later delete here would end it then:
/// with `end`, the record is noted to be ended now (a move is a delete in one Vault and a create in the other); either
/// way what was written of the entry is forgotten, so nothing done to it later reaches the Vault it left.
pub(super) fn moved_to(store: &Store, entry_id: &str, to: &str, end: bool) -> Result<(), String> {
    if super::sharing::list_if_any(store)?.iter().any(|s| s.vault_id == to) {
        return Ok(());
    }
    let written = {
        let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
        let made = conn.query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'db_sync_vault_seen'", [], |_| Ok(())).is_ok();
        if !made {
            return Ok(());
        }
        seen_of(&conn, entry_id).map_err(|e| e.to_string())?
    };
    let Some(written) = written else { return Ok(()) };
    if end {
        end_record(store, &written.vault, &written.record)?;
    }
    forget(store, entry_id)
}

/// Forgets an entry that was deleted here because a record said so: its tombstone is already in the log.
pub(super) fn forget(store: &Store, entry_id: &str) -> Result<(), String> {
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    conn.execute("DELETE FROM db_sync_vault_seen WHERE entry_id = ?1", params![entry_id]).map_err(|e| e.to_string())?;
    Ok(())
}

/// The record `entry_id` was last written or taken as, if it has one.
pub(super) fn record_of(store: &Store, entry_id: &str) -> Result<Option<String>, String> {
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    Ok(seen_of(&conn, entry_id).map_err(|e| e.to_string())?.map(|s| s.record))
}

struct Seen {
    vault: String,
    record: String,
    hash: String,
}

fn seen_of(conn: &Connection, entry_id: &str) -> rusqlite::Result<Option<Seen>> {
    conn.query_row("SELECT vault, record, hash FROM db_sync_vault_seen WHERE entry_id = ?1", params![entry_id], |r| {
        Ok(Seen { vault: r.get(0)?, record: r.get(1)?, hash: r.get(2)? })
    })
    .optional()
}

/// Forgets what was written of the entries the cleanup of the archive removed here: it is this machine's, as the archive
/// was, so their records and grants are not ended. The cleanup forgets them as it removes them; this is for the ones
/// removed before it did, told by their history. An entry whose newest such line is a Delete is not one of them.
fn forget_cleaned_up(conn: &Connection) -> Result<(), String> {
    for table in ["db_sync_vault_seen", "db_sync_vault_grants_seen"] {
        let sql = format!(
            "DELETE FROM {table} WHERE NOT EXISTS (SELECT 1 FROM db_vault_entries e WHERE e.id = {table}.entry_id) AND \
             (SELECT a.action FROM db_vault_activity a WHERE a.entry_id = {table}.entry_id AND a.action IN (?1, ?2) ORDER BY a.seq DESC LIMIT 1) = ?1"
        );
        conn.execute(&sql, params![tidy::REMOVED, tidy::DELETED]).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Whether the log holds something of `record` that the Vault here has not taken.
pub(super) fn not_taken(conn: &Connection, collection: &str, record: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM db_sync_vault_arrived a JOIN db_sync_log l ON l.collection = a.collection AND l.origin = a.origin AND l.seq = a.seq
                       WHERE a.collection = ?1 AND l.record = ?2)
             OR EXISTS(SELECT 1 FROM db_sync_vault_retake WHERE vault = ?1 AND record = ?2)",
        params![collection, record],
        |r| r.get(0),
    )
}

/// Whether an edit of `record` from another machine waits to be taken here and can be: a delete here was made without seeing
/// it, so the record is not ended. One that will never open brings nothing back and the delete stands; one whose key has not
/// come yet may still open.
fn edit_waits(conn: &Connection, me: &str, ring: &KeyRing, collection: &str, record: &str) -> Result<bool, String> {
    if !not_taken(conn, collection, record).map_err(|e| e.to_string())? {
        return Ok(false);
    }
    let Some(edit) = log::current(conn, collection, record).map_err(|e| e.to_string())? else { return Ok(false) };
    if edit.header.tombstone || edit.header.origin == me {
        return Ok(false);
    }
    Ok(match user_seal::open(ring, &edit.header, &edit.body) {
        Ok(plain) => serde_json::from_slice::<EntryBody>(&plain).is_ok(),
        Err(e) => matches!(e, user_seal::OpenError::NoKey),
    })
}

/// Whether the entry written here as `record` of `vault` was deleted here and the record was not ended: what takes the record
/// now brings the entry back.
pub(super) fn deleted_here(store: &Store, vault: &str, record: &str) -> Result<bool, String> {
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM db_sync_vault_seen s WHERE s.vault = ?1 AND s.record = ?2 AND NOT EXISTS (SELECT 1 FROM db_vault_entries e WHERE e.id = s.entry_id))",
        params![vault, record],
        |r| r.get(0),
    )
    .map_err(|e| e.to_string())
}

/// Forgets what was written of the entries that had `record` of `vault` and are gone: the record is another entry's now.
pub(super) fn forget_gone(store: &Store, vault: &str, record: &str) -> Result<(), String> {
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    conn.execute(
        "DELETE FROM db_sync_vault_seen WHERE vault = ?1 AND record = ?2 AND NOT EXISTS (SELECT 1 FROM db_vault_entries e WHERE e.id = db_sync_vault_seen.entry_id)",
        params![vault, record],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Ends a record, if it is live.
pub(super) fn tombstone(conn: &Connection, signer: &mut Signer, collection: &str, record: &str, now_ms: i64) -> Result<bool, String> {
    match log::current(conn, collection, record).map_err(|e| e.to_string())? {
        Some(cur) if !cur.header.tombstone => {
            log::append_local(conn, signer, collection, record, Vec::new(), true, now_ms).map_err(|e| format!("{e:?}"))?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// An entry that is to be recorded: the entry, the record it goes as, and the body.
struct Pending {
    entry_id: String,
    record: String,
    /// The body in the clear, wiped when dropped, on an error return too.
    body: Zeroizing<Vec<u8>>,
    hash: String,
}

/// Writes what changed in `vault_id`'s entries into its collection. `key` is this machine's own key, which opens the
/// entries' values; `ring` holds the Vault's keys; `profiles` names the person's browser profiles here.
pub fn capture(store: &Store, signer: &mut Signer, vault_id: &str, ring: &KeyRing, key: &Key, profiles: &dyn Profiles, now_ms: i64) -> Result<Captured, String> {
    let prepared = prepare(store, vault_id, key, profiles)?;
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    write_prepared(&conn, signer, ring, &prepared, now_ms)
}

/// What a capture reads from the store before it writes the log: the log is the store's own connection, so a step that holds
/// the log (the sync layer's own) reads this first, outside it, and then writes it with [`write_prepared`].
pub struct Prepared {
    collection: String,
    more: kinds::Reads,
    rows: Vec<VaultRow>,
    here: std::collections::HashSet<String>,
    pending: Vec<Pending>,
    /// Entries that cannot be opened, each with the record it goes as.
    unreadable: Vec<(String, String)>,
}

impl Prepared {
    /// How many entries were left out because they cannot be opened.
    pub fn unreadable(&self) -> usize {
        self.unreadable.len()
    }
}

/// The reading half of [`capture`]: `vault_id`'s entries, with the bodies to be written, read now.
pub fn prepare(store: &Store, vault_id: &str, key: &Key, profiles: &dyn Profiles) -> Result<Prepared, String> {
    // Everything that reads the store comes first: the connection is the store's own, and is taken only after. The lines and
    // grants are read before the entries, so a line is never read for an entry that was made after the entries were.
    // The Vault's entries are read by its id; the log, and what is noted of the records in it, name its collection.
    let collection = super::sharing::collection_of(store, vault_id);
    let more = kinds::read(store, &collection)?;
    let all: Vec<_> = store.vault_list().map_err(|e| e.to_string())?.into_iter().filter(|r| r.vault_id == vault_id).collect();
    // An archived entry is not written or ended: archive is this machine's, so what it holds for other machines stays as it is.
    let archived = store.vault_archived_in(vault_id).map_err(|e| e.to_string())?;
    let here: std::collections::HashSet<String> = all.iter().map(|r| r.id.clone()).chain(archived.iter().cloned()).collect();
    let rows: Vec<_> = all.iter().filter(|r| !stays_here(r, profiles)).cloned().collect();
    let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    let link_of = super::link_ids(store, &ids)?;
    let written_as = records_written(store)?;
    let mut pending = Vec::new();
    // An entry that cannot be opened is left out and the rest goes on: nothing of it is written, and nothing ended.
    let mut unreadable = Vec::new();
    for row in &rows {
        // The record an entry is written under is the one it was first written (or taken) as, whatever link ids it has
        // learned since: one entry is one record (`identity_of`). Until then, its own link id.
        let Some(record) = written_as.get(&row.id).or_else(|| link_of.get(&row.id)) else { continue };
        if !sync_links::is_link_id(record) {
            continue;
        }
        let Ok(parts) = seal::open(key, &row.id, &row.sealed) else {
            unreadable.push((row.id.clone(), record.clone()));
            continue;
        };
        let body = body_with(store, row, &parts, profiles)?;
        let hash = digest(key, &body);
        pending.push(Pending { entry_id: row.id.clone(), record: record.clone(), body, hash });
    }
    Ok(Prepared { collection, more, rows, here, pending, unreadable })
}

/// The version a change made here replaces: the newest one of `record` that the store has held. A record that arrived and is
/// still to be taken is in the log but never was in the store, so it is passed over, and the two changes count as made apart.
fn replaced(conn: &Connection, collection: &str, record: &str) -> Result<Option<Version>, String> {
    let Some(current) = log::current(conn, collection, record).map_err(|e| e.to_string())? else { return Ok(None) };
    let mut untaken: Vec<(Version, Option<Version>)> = Vec::new();
    let mut stmt = conn.prepare("SELECT origin, seq FROM db_sync_vault_arrived WHERE collection = ?1 AND how <> 'lost'").map_err(|e| e.to_string())?;
    let arrived: Vec<(String, i64)> = stmt.query_map(params![collection], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|e| e.to_string())?.collect::<Result<_, _>>().map_err(|e| e.to_string())?;
    for (origin, seq) in arrived {
        if let Some(r) = log::get(conn, collection, &origin, seq as u64).map_err(|e| e.to_string())?.filter(|r| r.header.record == record) {
            untaken.push((r.header.version, r.header.base));
        }
    }
    let again = conn.query_row("SELECT 1 FROM db_sync_vault_retake WHERE vault = ?1 AND record = ?2", params![collection, record], |_| Ok(())).optional().map_err(|e| e.to_string())?.is_some();
    if again {
        untaken.push((current.header.version.clone(), current.header.base.clone()));
    }
    let mut base = Some(current.header.version);
    // Each step goes to an older version, and no more steps are taken than there are records waiting.
    for _ in 0..untaken.len() {
        let Some((_, before)) = untaken.iter().find(|(v, _)| Some(v) == base.as_ref()) else { break };
        base = before.clone();
    }
    Ok(base)
}

/// The writing half of [`capture`]: what [`prepare`] read, written into the log over `conn`, the log's own connection.
pub fn write_prepared(conn: &Connection, signer: &mut Signer, ring: &KeyRing, prepared: &Prepared, now_ms: i64) -> Result<Captured, String> {
    let Prepared { collection, more, rows, here, pending, unreadable } = prepared;
    let collection: &str = collection.as_str();
    let (more, rows, pending) = (more, rows.as_slice(), pending.as_slice());
    let here: std::collections::HashSet<&str> = here.iter().map(String::as_str).collect();
    let now_here: std::collections::HashSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    let mut out = Captured::default();
    log::ensure_collection(&conn, &collection, KIND, now_ms).map_err(|e| e.to_string())?;
    forget_cleaned_up(conn)?;
    note_unreadable(conn, collection, unreadable)?;
    // Records that an entry has left for another machine's: ended once.
    let mut ended = conn.prepare("SELECT record FROM db_sync_vault_ended WHERE vault = ?1").map_err(|e| e.to_string())?;
    let ended: Vec<String> = ended.query_map(params![collection], |r| r.get(0)).map_err(|e| e.to_string())?.collect::<Result<_, _>>().map_err(|e| e.to_string())?;
    for record in ended {
        if end_left(conn, signer, collection, &record, now_ms)? {
            out.tombstoned += 1;
        }
        conn.execute("DELETE FROM db_sync_vault_ended WHERE vault = ?1 AND record = ?2", params![collection, record]).map_err(|e| e.to_string())?;
    }
    for p in pending {
        let seen = seen_of(&conn, &p.entry_id).map_err(|e| e.to_string())?;
        if seen.as_ref().is_some_and(|s| s.vault == collection && s.record == p.record && s.hash == p.hash) && !resend_owed(conn, &p.entry_id)? {
            continue;
        }
        let base = replaced(conn, collection, &p.record)?;
        log::append_local_after(conn, signer, collection, &p.record, false, now_ms, base, sealer(ring, &p.body)).map_err(|e| format!("{e:?}"))?;
        conn.execute("DELETE FROM db_sync_vault_resend WHERE entry_id = ?1", params![p.entry_id]).map_err(|e| e.to_string())?;
        out.written += 1;
        // An entry that came from another Vault ends its record there.
        if let Some(old) = seen.filter(|s| s.vault != collection) {
            if end_left(conn, signer, &old.vault, &old.record, now_ms)? {
                out.tombstoned += 1;
            }
        }
        conn.execute(
            "INSERT OR REPLACE INTO db_sync_vault_seen (entry_id, vault, record, hash) VALUES (?1, ?2, ?3, ?4)",
            params![p.entry_id, collection, p.record, p.hash],
        )
        .map_err(|e| e.to_string())?;
    }
    // An entry left out keeps its record here, so its grants and lines are not taken for a deleted entry's.
    let records: std::collections::HashMap<String, String> = pending.iter().map(|p| (p.entry_id.clone(), p.record.clone())).chain(unreadable.iter().cloned()).collect();
    let wrote = kinds::write(&conn, signer, &collection, ring, more, rows, &records, &here, now_ms)?;
    out.lines = wrote.lines;
    out.grants = wrote.grants;
    out.tombstoned += wrote.tombstoned;
    // Entries this Vault had recorded that no longer exist: deleted. One moved to another Vault is left to that Vault's
    // capture, which ends this record when it writes the entry; one that is only no longer kept here (its profile is
    // gone) is not deleted for the other machines.
    let mut stmt = conn.prepare("SELECT entry_id, record FROM db_sync_vault_seen WHERE vault = ?1").map_err(|e| e.to_string())?;
    let was: Vec<(String, String)> = stmt.query_map(params![collection], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|e| e.to_string())?.collect::<Result<_, _>>().map_err(|e| e.to_string())?;
    drop(stmt);
    for (entry_id, record) in was.into_iter().filter(|(e, _)| !now_here.contains(e.as_str())) {
        let exists = conn.query_row("SELECT 1 FROM db_vault_entries WHERE id = ?1", params![entry_id], |_| Ok(())).optional().map_err(|e| e.to_string())?.is_some();
        if exists || edit_waits(conn, signer.machine, ring, collection, &record)? {
            continue;
        }
        if tombstone(&conn, signer, &collection, &record, now_ms)? {
            out.tombstoned += 1;
        }
        kinds::note_gone(conn, collection, &entry_id, &record, now_ms)?;
        conn.execute("DELETE FROM db_sync_vault_seen WHERE entry_id = ?1", params![entry_id]).map_err(|e| e.to_string())?;
    }
    // An entry that waits for keep or delete and has left this Vault in the list, not on its card (deleted, or moved out):
    // there is nothing left to ask, so its record ends here and nothing holds the Vault for it.
    let mut entries_of = conn.prepare("SELECT entry_id FROM db_sync_vault_seen WHERE vault = ?1 AND record = ?2").map_err(|e| e.to_string())?;
    for record in away::pending(conn, collection).map_err(|e| e.to_string())? {
        let ids: Vec<String> = entries_of.query_map(params![collection, record], |r| r.get(0)).map_err(|e| e.to_string())?.collect::<Result<_, _>>().map_err(|e| e.to_string())?;
        if ids.iter().any(|id| here.contains(id.as_str())) {
            continue;
        }
        if end_left(conn, signer, collection, &record, now_ms)? {
            out.tombstoned += 1;
        }
        away::resolve(conn, collection, &record).map_err(|e| e.to_string())?;
        // Moved back, it is written again.
        conn.execute("UPDATE db_sync_vault_seen SET hash = '' WHERE vault = ?1 AND record = ?2", params![collection, record]).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

fn note_unreadable(conn: &Connection, vault: &str, entries: &[(String, String)]) -> Result<(), String> {
    conn.execute("DELETE FROM db_sync_vault_unreadable WHERE vault = ?1", params![vault]).map_err(|e| e.to_string())?;
    for (entry_id, _) in entries {
        conn.execute("INSERT OR REPLACE INTO db_sync_vault_unreadable (entry_id, vault) VALUES (?1, ?2)", params![entry_id, vault]).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// How many entries of `vault` the last capture could not open.
pub(super) fn unreadable(conn: &Connection, vault: &str) -> u32 {
    conn.query_row("SELECT COUNT(*) FROM db_sync_vault_unreadable WHERE vault = ?1", params![vault], |r| r.get(0)).unwrap_or(0)
}

/// Notes whether a change of `vault` waits to be written for want of the key its member list is at.
pub(super) fn note_no_key(conn: &Connection, vault: &str, waits: bool) -> Result<(), String> {
    let sql = if waits { "INSERT OR IGNORE INTO db_sync_vault_no_key (vault) VALUES (?1)" } else { "DELETE FROM db_sync_vault_no_key WHERE vault = ?1" };
    conn.execute(sql, params![vault]).map(drop).map_err(|e| e.to_string())
}

/// Whether the last capture of `vault` could not write for want of a key.
pub(super) fn waits_for_key(conn: &Connection, vault: &str) -> bool {
    conn.query_row("SELECT EXISTS (SELECT 1 FROM db_sync_vault_no_key WHERE vault = ?1)", params![vault], |r| r.get(0)).unwrap_or(false)
}

/// Notes how a pass ended.
pub(super) fn note_pass(store: &Store, finished: bool) {
    let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
    if finished {
        // An install with no failed pass has nothing to reset, and may have no table for it.
        let _ = conn.execute("UPDATE db_sync_vault_pass SET failed = 0 WHERE failed <> 0", []);
        return;
    }
    let noted = conn.execute_batch(SCHEMA).and_then(|()| conn.execute("INSERT INTO db_sync_vault_pass (id, failed) VALUES (1, 1) ON CONFLICT (id) DO UPDATE SET failed = failed + 1", []).map(drop));
    if let Err(e) = noted {
        tracing::warn!(error = %e, "sync: a pass that did not finish could not be noted");
    }
}

/// Whether the last two passes, or more, did not finish. One alone may be a busy store.
pub(super) fn passes_failing(conn: &Connection) -> bool {
    conn.query_row("SELECT failed >= 2 FROM db_sync_vault_pass WHERE id = 1", [], |r| r.get(0)).unwrap_or(false)
}

/// [`tombstone`] for a record its entry has left (moved). It is made on what the store had held of the record ([`replaced`]), so a
/// change that has arrived and is not taken yet counts as made apart from it, and is not ended with it.
fn end_left(conn: &Connection, signer: &mut Signer, collection: &str, record: &str, now_ms: i64) -> Result<bool, String> {
    if !log::current(conn, collection, record).map_err(|e| e.to_string())?.is_some_and(|c| !c.header.tombstone) {
        return Ok(false);
    }
    let base = replaced(conn, collection, record)?;
    log::append_local_after(conn, signer, collection, record, true, now_ms, base, |_| Ok(Vec::new())).map_err(|e| format!("{e:?}"))?;
    Ok(true)
}

#[cfg(test)]
#[path = "sync_capture_tests.rs"]
mod tests;

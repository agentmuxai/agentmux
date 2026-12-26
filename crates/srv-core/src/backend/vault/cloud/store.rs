// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! What this machine keeps of a Vault's cloud copy. In the database: the copy's keys sealed under the Vault key, its
//! member list, and a push not yet answered. In the system keychain, which a restored data folder does not bring back:
//! the last head seen and the hash of that push. Together they say what may be done next, so that no second copy is
//! founded and an older copy served back is noticed.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::chain::Mark;
use super::ids::IdSecret;
use super::push::{Founding, Push};
use super::wire::MemberList;
use crate::backend::user_sync::vault_keys::overwriting;
use crate::backend::vault::seal::{self, Key};
use crate::identity::secret_store;

/// How long the bytes of an unanswered push are kept. After that the service is read before anything is built.
pub const PENDING_KEPT_MS: i64 = 7 * 24 * 3600 * 1000;

/// Each Vault has a keychain entry of its own: a store may limit an entry to a few thousand bytes, and one Vault's
/// writer never overwrites another's.
const ENTRY: &str = "vault-cloud-mark-";

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_vault_cloud (
        vault_id   TEXT PRIMARY KEY,
        collection TEXT NOT NULL,
        account    TEXT NOT NULL,
        epoch      INTEGER NOT NULL,
        key        BLOB NOT NULL,
        ids        BLOB NOT NULL,
        members    TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS db_vault_cloud_pending (
        vault_id  TEXT PRIMARY KEY,
        head_hash TEXT NOT NULL,
        body      BLOB NOT NULL,
        made_at   INTEGER NOT NULL
    );";

/// The last head this machine saw taken.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    pub generation: u64,
    pub head_hash: String,
    pub epoch: u32,
    pub members_hash: String,
}

/// What the keychain holds for one Vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    pub collection: String,
    /// The account the copy belongs to.
    pub account: String,
    pub seen: Option<Seen>,
    /// The head of a push not yet answered.
    pub pending: Option<String>,
}

/// The keychain could not be read, or there is no store that a restore of the data folder leaves alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unread;

/// Where [`Kept`] is held, outside the data folder.
pub trait KeptStore {
    fn read(&self, vault_id: &str) -> Result<Option<Kept>, Unread>;
    /// False when it could not be written.
    fn write(&self, vault_id: &str, kept: &Kept) -> bool;
    /// False when an entry may be left.
    fn remove(&self, vault_id: &str) -> bool;
}

/// The system keychain. A store kept in the data folder is not one.
pub struct Keychain;

fn entry(vault_id: &str) -> String {
    format!("{ENTRY}{vault_id}")
}

impl KeptStore for Keychain {
    fn read(&self, vault_id: &str) -> Result<Option<Kept>, Unread> {
        if secret_store::backend_name() != "keychain" {
            return Err(Unread);
        }
        let text = secret_store::get_optional(&entry(vault_id)).map_err(|_| Unread)?;
        text.map(|text| serde_json::from_str(&text).map_err(|_| Unread)).transpose()
    }

    fn write(&self, vault_id: &str, kept: &Kept) -> bool {
        let written = serde_json::to_string(kept).is_ok_and(|text| secret_store::put(&entry(vault_id), &text).is_ok());
        secret_store::backend_name() == "keychain" && written
    }

    fn remove(&self, vault_id: &str) -> bool {
        secret_store::delete(&entry(vault_id)).is_ok()
    }
}

/// What may be done next with a Vault's cloud copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    /// No copy is known: one may be founded, under `collection` when an earlier founding for it was not taken.
    Found { collection: Option<String> },
    /// A copy is there and nothing is on its way.
    Ready { collection: String },
    /// A push may or may not have been taken: these bytes are sent again as they are.
    Resend { collection: String, body: Vec<u8> },
    /// The bytes of a push, or the copy itself, are no longer in the database: the service is read for `head_hash`
    /// before anything is built.
    Look { collection: String, head_hash: String },
    /// The copy belongs to another account than the one signed in. Nothing is sent for this one.
    OtherAccount,
    /// Nothing outside the data folder says how far this machine has seen, so an older copy would not be noticed.
    Unmarked { collection: Option<String> },
}

/// What opens a copy this machine holds.
pub struct Held {
    pub collection: String,
    pub epoch: u32,
    pub key: Key,
    pub secret: IdSecret,
    pub members: MemberList,
}

struct Row {
    collection: String,
    account: String,
}

struct Pending {
    head_hash: String,
    body: Vec<u8>,
    made_at: i64,
}

fn db(e: rusqlite::Error) -> String {
    format!("the cloud copy's record: {e}")
}

fn key_context(collection: &str, epoch: u32) -> String {
    format!("cloud-key:{collection}:{epoch}")
}

fn ids_context(collection: &str) -> String {
    format!("cloud-ids:{collection}")
}

const KEYCHAIN_UNREAD: &str = "the system keychain could not be read";
const KEYCHAIN_UNWRITTEN: &str = "the system keychain could not be written";

fn kept_of(marks: &dyn KeptStore, vault_id: &str) -> Result<Kept, String> {
    marks.read(vault_id).map_err(|_| KEYCHAIN_UNREAD)?.ok_or_else(|| "no cloud copy is known for this Vault".to_string())
}

pub fn init(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(SCHEMA)
}

fn row(conn: &Connection, vault_id: &str) -> rusqlite::Result<Option<Row>> {
    conn.query_row("SELECT collection, account FROM db_vault_cloud WHERE vault_id = ?1", params![vault_id], |r| {
        Ok(Row { collection: r.get(0)?, account: r.get(1)? })
    })
    .optional()
}

fn pending(conn: &Connection, vault_id: &str) -> rusqlite::Result<Option<Pending>> {
    conn.query_row("SELECT head_hash, body, made_at FROM db_vault_cloud_pending WHERE vault_id = ?1", params![vault_id], |r| {
        Ok(Pending { head_hash: r.get(0)?, body: r.get(1)?, made_at: r.get(2)? })
    })
    .optional()
}

fn drop_pending(conn: &Connection, vault_id: &str) -> rusqlite::Result<usize> {
    conn.execute("DELETE FROM db_vault_cloud_pending WHERE vault_id = ?1", params![vault_id])
}

/// Removes the keys, the member list and any pending push, leaving no copy of them in the file's freed pages.
fn drop_rows(conn: &Connection, vault_id: &str) -> rusqlite::Result<()> {
    overwriting(conn, || {
        drop_pending(conn, vault_id)?;
        conn.execute("DELETE FROM db_vault_cloud WHERE vault_id = ?1", params![vault_id]).map(|_| ())
    })
}

/// What may be done next for `vault_id`, signed in as `account`. It also lets go of a pending push that the keychain
/// says was taken or that is older than what the keychain knows, of bytes kept too long, and of rows that were never
/// sent.
pub fn next(conn: &Connection, marks: &dyn KeptStore, vault_id: &str, account: &str, now_ms: i64) -> Result<Next, String> {
    init(conn).map_err(db)?;
    let mut copy = row(conn, vault_id).map_err(db)?;
    let Ok(kept) = marks.read(vault_id) else { return Ok(Next::Unmarked { collection: copy.map(|c| c.collection) }) };
    let kept = kept.as_ref();
    // Rows beside an entry that knows of no head: the service said no to them, or they were never handed back to be sent.
    if copy.is_some() && kept.is_some_and(|k| k.seen.is_none() && k.pending.is_none()) {
        drop_rows(conn, vault_id).map_err(db)?;
        copy = None;
    }
    let owner = kept.filter(|k| k.seen.is_some() || k.pending.is_some()).map(|k| &k.account).or(copy.as_ref().map(|c| &c.account));
    if owner.is_some_and(|owner| owner != account) {
        return Ok(Next::OtherAccount);
    }
    if let (Some(copy), Some(waiting)) = (&copy, pending(conn, vault_id).map_err(db)?) {
        let taken = kept.and_then(|k| k.seen.as_ref()).is_some_and(|s| s.head_hash == waiting.head_hash);
        let stale = kept.is_some_and(|k| k.pending.as_deref() != Some(waiting.head_hash.as_str()));
        if taken || stale {
            drop_pending(conn, vault_id).map_err(db)?;
        } else {
            return unanswered(conn, marks, kept.is_some(), vault_id, copy, waiting, now_ms);
        }
    }
    Ok(without_pending(copy, kept, account))
}

/// A pending push the keychain also knows of, or whose keychain entry is gone: sent or not, it is treated the same.
fn unanswered(conn: &Connection, marks: &dyn KeptStore, known: bool, vault_id: &str, copy: &Row, waiting: Pending, now_ms: i64) -> Result<Next, String> {
    let collection = copy.collection.clone();
    if !known {
        let kept = Kept { collection: collection.clone(), account: copy.account.clone(), seen: None, pending: Some(waiting.head_hash.clone()) };
        if !marks.write(vault_id, &kept) {
            return Ok(Next::Unmarked { collection: Some(collection) });
        }
    }
    if now_ms.saturating_sub(waiting.made_at) > PENDING_KEPT_MS {
        drop_pending(conn, vault_id).map_err(db)?;
        return Ok(Next::Look { collection, head_hash: waiting.head_hash });
    }
    Ok(Next::Resend { collection, body: waiting.body })
}

fn without_pending(copy: Option<Row>, kept: Option<&Kept>, account: &str) -> Next {
    if let Some(k) = kept {
        if let Some(head_hash) = k.pending.clone() {
            return Next::Look { collection: k.collection.clone(), head_hash };
        }
        if let Some(seen) = &k.seen {
            return match copy {
                Some(c) => Next::Ready { collection: c.collection },
                None => Next::Look { collection: k.collection.clone(), head_hash: seen.head_hash.clone() },
            };
        }
    }
    match copy {
        Some(c) => Next::Unmarked { collection: Some(c.collection) },
        None => Next::Found { collection: kept.filter(|k| k.account == account).map(|k| k.collection.clone()) },
    }
}

/// Keeps a founding before it is sent, and gives the bytes to send. On an error nothing is kept and nothing may be sent.
pub fn begin(conn: &Connection, marks: &dyn KeptStore, vault_key: &Key, vault_id: &str, account: &str, founding: &Founding, now_ms: i64) -> Result<Vec<u8>, String> {
    let collection = founding.push.head.collection.as_str();
    match next(conn, marks, vault_id, account, now_ms)? {
        Next::Found { collection: before } if before.as_deref().map_or(true, |before| before == collection) => {}
        _ => return Err("this Vault already has a cloud copy, or one on its way".to_string()),
    }
    let body = serde_json::to_vec(&founding.push).map_err(|e| e.to_string())?;
    let members = serde_json::to_string(&founding.mark.members).map_err(|e| e.to_string())?;
    let (epoch, head_hash) = (founding.mark.epoch, founding.mark.head_hash.as_str());
    let key = seal::seal_bytes(vault_key, &key_context(collection, epoch), founding.key.as_slice())?;
    let secret = IdSecret::derive(&founding.key, collection);
    let ids = seal::seal_bytes(vault_key, &ids_context(collection), secret.bytes())?;
    let tx = conn.unchecked_transaction().map_err(db)?;
    tx.execute(
        "INSERT INTO db_vault_cloud (vault_id, collection, account, epoch, key, ids, members) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![vault_id, collection, account, epoch, key, ids, members],
    )
    .map_err(db)?;
    tx.execute("INSERT INTO db_vault_cloud_pending (vault_id, head_hash, body, made_at) VALUES (?1, ?2, ?3, ?4)", params![vault_id, head_hash, body, now_ms])
        .map_err(db)?;
    tx.commit().map_err(db)?;
    let kept = Kept { collection: collection.to_string(), account: account.to_string(), seen: None, pending: Some(head_hash.to_string()) };
    if !marks.write(vault_id, &kept) {
        drop_rows(conn, vault_id).map_err(db)?;
        return Err(KEYCHAIN_UNWRITTEN.to_string());
    }
    Ok(body)
}

/// Keeps a push on a founded copy before it is sent, and gives the bytes to send. It must start from the head this
/// machine last saw taken, with no other push on its way. On an error nothing is kept and nothing may be sent.
pub fn begin_next(conn: &Connection, marks: &dyn KeptStore, vault_id: &str, account: &str, push: &Push, now_ms: i64) -> Result<Vec<u8>, String> {
    match next(conn, marks, vault_id, account, now_ms)? {
        Next::Ready { collection } if collection == push.head.collection => {}
        _ => return Err("this Vault's cloud copy is not ready for a push".to_string()),
    }
    let mut kept = kept_of(marks, vault_id)?;
    if kept.seen.as_ref().map(|seen| seen.head_hash.as_str()) != Some(push.head.prev.as_str()) {
        return Err("the push does not start from the head this computer last saw".to_string());
    }
    let head_hash = push.head.hash().ok_or("a head that cannot be hashed")?;
    let body = serde_json::to_vec(push).map_err(|e| e.to_string())?;
    conn.execute("INSERT INTO db_vault_cloud_pending (vault_id, head_hash, body, made_at) VALUES (?1, ?2, ?3, ?4)", params![vault_id, head_hash, body, now_ms])
        .map_err(db)?;
    kept.pending = Some(head_hash);
    if !marks.write(vault_id, &kept) {
        drop_pending(conn, vault_id).map_err(db)?;
        return Err(KEYCHAIN_UNWRITTEN.to_string());
    }
    Ok(body)
}

/// The service has the head `mark`. The keychain says so first, and only then is the pending push let go. A head below
/// the one already seen, or another at its generation, is refused: the mark never goes back.
pub fn taken(conn: &Connection, marks: &dyn KeptStore, vault_id: &str, mark: &Mark) -> Result<(), String> {
    let mut kept = kept_of(marks, vault_id)?;
    let back = |seen: &Seen| mark.generation < seen.generation || (mark.generation == seen.generation && mark.head_hash != seen.head_hash);
    if kept.seen.as_ref().is_some_and(back) {
        return Err("that head is behind what this computer has already seen".to_string());
    }
    let members_hash = mark.members.hash().ok_or("a member list that cannot be hashed")?;
    kept.seen = Some(Seen { generation: mark.generation, head_hash: mark.head_hash.clone(), epoch: mark.epoch, members_hash });
    kept.pending = None;
    if !marks.write(vault_id, &kept) {
        return Err(KEYCHAIN_UNWRITTEN.to_string());
    }
    let members = serde_json::to_string(&mark.members).map_err(|e| e.to_string())?;
    conn.execute("UPDATE db_vault_cloud SET members = ?2 WHERE vault_id = ?1", params![vault_id, members]).map_err(db)?;
    drop_pending(conn, vault_id).map(|_| ()).map_err(db)
}

/// The service does not have the pending push: it is dropped. A founding's collection id is kept for the next one, so
/// that a late arrival of the old push meets it rather than making a second copy.
pub fn not_taken(conn: &Connection, marks: &dyn KeptStore, vault_id: &str) -> Result<(), String> {
    let mut kept = kept_of(marks, vault_id)?;
    kept.pending = None;
    if !marks.write(vault_id, &kept) {
        return Err(KEYCHAIN_UNWRITTEN.to_string());
    }
    if kept.seen.is_none() {
        drop_rows(conn, vault_id).map_err(db)
    } else {
        drop_pending(conn, vault_id).map(|_| ()).map_err(db)
    }
}

/// Whether anything about a copy of `vault_id` is kept here.
pub fn known(conn: &Connection, vault_id: &str) -> Result<bool, String> {
    let made: bool = conn.query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'db_vault_cloud')", [], |r| r.get(0)).map_err(db)?;
    Ok(made && row(conn, vault_id).map_err(db)?.is_some())
}

/// "Forget it here": the keys, the member list, the pending push and the keychain entry go together. The Vault and what
/// is in it stay.
pub fn forget(conn: &Connection, marks: &dyn KeptStore, vault_id: &str) -> Result<(), String> {
    init(conn).map_err(db)?;
    drop_rows(conn, vault_id).map_err(db)?;
    if !marks.remove(vault_id) {
        return Err(KEYCHAIN_UNWRITTEN.to_string());
    }
    Ok(())
}

/// What opens the copy of `vault_id`, or nothing when there is none or the Vault key does not open it.
pub fn held(conn: &Connection, vault_key: &Key, vault_id: &str) -> Result<Option<Held>, String> {
    init(conn).map_err(db)?;
    let found: Option<(String, u32, Vec<u8>, Vec<u8>, String)> = conn
        .query_row("SELECT collection, epoch, key, ids, members FROM db_vault_cloud WHERE vault_id = ?1", params![vault_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .optional()
        .map_err(db)?;
    let Some((collection, epoch, key, ids, members)) = found else { return Ok(None) };
    let open = |context: &str, sealed: &[u8]| -> Option<Key> {
        let plain = seal::open_bytes(vault_key, context, sealed)?;
        let mut out = zeroize::Zeroizing::new([0u8; 32]);
        (plain.len() == out.len()).then(|| out.copy_from_slice(&plain))?;
        Some(out)
    };
    let (Some(key), Some(secret), Ok(members)) =
        (open(&key_context(&collection, epoch), &key), open(&ids_context(&collection), &ids), serde_json::from_str(&members))
    else {
        return Ok(None);
    };
    Ok(Some(Held { collection, epoch, key, secret: IdSecret::from_bytes(secret), members }))
}

/// The mark this machine holds for `vault_id`: what the keychain saw, with the member list it names. Nothing when
/// either is missing or they do not agree.
pub fn mark(conn: &Connection, marks: &dyn KeptStore, vault_id: &str) -> Result<Option<Mark>, String> {
    init(conn).map_err(db)?;
    let Some(seen) = marks.read(vault_id).ok().flatten().and_then(|k| k.seen) else { return Ok(None) };
    let members: Option<String> =
        conn.query_row("SELECT members FROM db_vault_cloud WHERE vault_id = ?1", params![vault_id], |r| r.get(0)).optional().map_err(db)?;
    let members = members.and_then(|text| serde_json::from_str::<MemberList>(&text).ok());
    let members = members.filter(|list| list.hash().as_deref() == Some(seen.members_hash.as_str()));
    Ok(members.map(|members| Mark { generation: seen.generation, head_hash: seen.head_hash, epoch: seen.epoch, members }))
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;

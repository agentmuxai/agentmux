// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Secure Lobby's store: contact requests from people the person of this install has not accepted (Jekt 2.3), the
//! invitations they made and the keys they blocked. In the identity store, in tables of its own.
//!
//! **Nothing here is for an agent.** A request is data for the person: no tool, marker or prompt is built from these
//! tables, and `backend::jekt_v2` refuses a contact request on every path that delivers a message.
//!
//! An invitation's key is sealed with the Vault key; its secret is shown once, when it is made, and not kept. The tables
//! are in no sync collection.

use jekt_core::contact;
use jekt_core::envelope::Envelope;
use jekt_core::{keys, Refusal};
use ring::rand::{SecureRandom, SystemRandom};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

use super::error::StoreError;
use super::seal_probe::{table_exists, SealedProbe};
use super::store::Store;
use crate::backend::vault::seal;

/// How long a request waits for the person.
pub const KEEP_SECS: i64 = 14 * 24 * 60 * 60;
/// Requests waiting, in total; past it the oldest that proved no invitation goes.
pub const MAX_WAITING: i64 = 200;
/// Requests waiting from one sender instance.
pub const MAX_PER_SENDER: i64 = 5;
/// Sender instances not heard from before that are taken in an hour, invited ones aside.
pub const MAX_NEW_SENDERS_PER_HOUR: i64 = 20;
/// Proofs of no live invitation looked at from one sender instance in an hour.
pub const MAX_FAILED_PROOFS_PER_HOUR: i64 = 5;
/// Failed proofs remembered at all: a sender can make keys, and the table must not grow with them.
const MAX_FAILED_KEPT: i64 = 1000;
/// How long a filed request's id is remembered, so that a copy of it is not filed again: the longest an envelope lives.
const TAKEN_KEEP_SECS: i64 = jekt_core::MAX_EXPIRY_SECS;
const HOUR: i64 = 60 * 60;

/// Additive, no schema-version bump: an older build keeps opening the identity store and never reads these tables.
pub(super) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_contact_request (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    instance_key TEXT NOT NULL,
    instance     TEXT NOT NULL,
    agent_key    TEXT NOT NULL,
    agent        TEXT NOT NULL,
    msg_id       TEXT NOT NULL,
    seal_key     TEXT,
    name         TEXT NOT NULL,
    intro        TEXT NOT NULL,
    invitation   TEXT,
    stamp_bits   INTEGER NOT NULL,
    received_at  INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS db_contact_taken (
    instance_key TEXT NOT NULL,
    msg_id       TEXT NOT NULL,
    at           INTEGER NOT NULL,
    PRIMARY KEY (instance_key, msg_id)
);
CREATE TABLE IF NOT EXISTS db_contact_new_sender (
    instance_key TEXT PRIMARY KEY,
    at           INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS db_contact_failed_proof (
    instance_key TEXT NOT NULL,
    at           INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS db_contact_block (
    instance_key TEXT PRIMARY KEY,
    at           INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS db_contact (
    instance_key TEXT PRIMARY KEY,
    instance     TEXT NOT NULL,
    name         TEXT NOT NULL,
    scope        TEXT NOT NULL,
    ceiling      TEXT NOT NULL,
    expires_at   INTEGER,
    accepted_at  INTEGER NOT NULL,
    request      TEXT NOT NULL,
    agent        TEXT NOT NULL,
    seal_key     TEXT
);
CREATE TABLE IF NOT EXISTS db_contact_invitation (
    id         TEXT PRIMARY KEY,
    label      TEXT NOT NULL,
    scope      TEXT NOT NULL,
    ceiling    TEXT NOT NULL,
    expires_at INTEGER NOT NULL,
    used_at    INTEGER,
    revoked_at INTEGER,
    sealed     BLOB NOT NULL
);";

fn invitation_context(id: &str) -> String {
    format!("contact-invitation-v1:{id}")
}

/// Opens every sealed invitation key with `key` (`storage::seal_probe`).
pub(crate) fn probe_sealed(conn: &Connection, key: &seal::Key) -> Result<SealedProbe, StoreError> {
    let mut probe = SealedProbe::default();
    if !table_exists(conn, "db_contact_invitation")? {
        return Ok(probe);
    }
    let mut stmt = conn.prepare("SELECT id, sealed FROM db_contact_invitation")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)))?;
    for row in rows {
        let (id, sealed) = row?;
        probe.note_checked(1);
        if seal::open_bytes(key, &invitation_context(&id), &sealed).is_none() {
            probe.note_failure("an invitation key sealed with the Vault key");
        }
    }
    Ok(probe)
}

/// A request as the person sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactRequest {
    pub id: i64,
    /// The sending instance's public key: what the person compares, and what accepting pins.
    pub instance_key: String,
    pub instance: String,
    pub agent_key: String,
    /// The sender's claim.
    pub name: String,
    pub intro: String,
    /// The invitation it proved.
    pub invitation: Option<String>,
    pub stamp_bits: u32,
    pub received_at: i64,
}

/// Someone the person accepted: an instance key, the name the person gave it, and what it may reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contact {
    pub instance_key: String,
    pub instance: String,
    pub name: String,
    pub scope: Vec<String>,
    /// `info` or `coord`.
    pub ceiling: String,
    pub expires_at: Option<i64>,
    pub accepted_at: i64,
    /// The id of the request that was accepted, which an answer names.
    pub request: String,
    /// The agent the request came from: the one of theirs that may be written to until they say otherwise.
    pub agent: String,
    /// The key to seal to them, when they gave one of their own.
    pub seal_key: Option<String>,
}

/// What the person chose on accepting a request.
#[derive(Debug, Clone)]
pub struct Acceptance<'a> {
    pub request_id: i64,
    pub name: &'a str,
    /// At least one agent.
    pub scope: &'a [String],
    pub ceiling: &'a str,
    pub expires_at: Option<i64>,
    /// The names of the agents here.
    pub agent_names: &'a [String],
}

/// What a name is compared as: two names that a person would read as the same one give the same key. Case, the spaces
/// around and between words, and characters that show nothing do not count. Letters of another script that only look
/// alike still differ; the key's fingerprint beside a name is what tells senders apart.
pub fn name_key(name: &str) -> String {
    let shown: String = name.chars().filter(|c| !shows_nothing(*c)).collect();
    shown.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn shows_nothing(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}' | '\u{180B}'..='\u{180F}'
        | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FE00}'..='\u{FE0F}'
        | '\u{FEFF}' | '\u{FFA0}' | '\u{E0000}'..='\u{E0FFF}')
}

/// An invitation the person makes.
#[derive(Debug, Clone)]
pub struct NewInvitation<'a> {
    /// For the person, never sent.
    pub label: &'a str,
    /// The agents the sender may reach once accepted.
    pub scope: &'a [String],
    /// `info` or `coord`.
    pub ceiling: &'a str,
    pub expires_at: i64,
}

/// What became of a request that passed the checks. The sender is told the same for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filing {
    Filed(i64),
    /// Filed before.
    Copy,
    Blocked,
    /// A limit of the lobby.
    Limit,
}

/// A request whose keys and signature have verified, and what it is checked with.
pub struct Received<'a> {
    pub vault: &'a seal::Key,
    /// This install's X25519 secret, which the introduction is sealed to.
    pub secret: &'a [u8; 32],
    pub envelope: &'a Envelope,
    /// The envelope as received: what a proof is made over.
    pub signed: &'a Value,
    /// This machine's instance id.
    pub instance: &'a str,
    /// The stamp asked of a request that proves no invitation; 0 for none.
    pub stamp_bits: u32,
    pub now: i64,
}

fn prune(conn: &Connection, now: i64) -> Result<(), StoreError> {
    conn.execute("DELETE FROM db_contact_request WHERE received_at <= ?1", params![now - KEEP_SECS])?;
    conn.execute("DELETE FROM db_contact_taken WHERE at <= ?1", params![now - TAKEN_KEEP_SECS])?;
    conn.execute("DELETE FROM db_contact_new_sender WHERE at <= ?1", params![now - HOUR])?;
    conn.execute("DELETE FROM db_contact_failed_proof WHERE at <= ?1", params![now - HOUR])?;
    Ok(())
}

fn count(conn: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<i64, StoreError> {
    Ok(conn.query_row(sql, args, |r| r.get(0))?)
}

/// The live invitation whose key proves this request, if there is one. A proof of none is counted against the sender,
/// and past the limit a sender's proofs are not looked at.
fn invitation_of(conn: &Connection, request: &Received<'_>, sender: &str) -> Result<Option<String>, StoreError> {
    let failed = count(conn, "SELECT COUNT(*) FROM db_contact_failed_proof WHERE instance_key = ?1", params![sender])?;
    if failed >= MAX_FAILED_PROOFS_PER_HOUR {
        return Ok(None);
    }
    let mut stmt = conn.prepare("SELECT id, sealed FROM db_contact_invitation WHERE used_at IS NULL AND revoked_at IS NULL AND expires_at > ?1")?;
    let rows = stmt.query_map(params![request.now], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)))?;
    for row in rows {
        let (id, sealed) = row?;
        let Some(key) = seal::open_bytes(request.vault, &invitation_context(&id), &sealed) else {
            tracing::warn!("contact requests: an invitation key can't be opened with the Vault key; the invitation is not used");
            continue;
        };
        if <[u8; 32]>::try_from(key.as_slice()).is_ok_and(|key| contact::proves(&key, request.signed)) {
            return Ok(Some(id));
        }
    }
    conn.execute("INSERT INTO db_contact_failed_proof (instance_key, at) VALUES (?1, ?2)", params![sender, request.now])?;
    conn.execute("DELETE FROM db_contact_failed_proof WHERE rowid <= (SELECT MAX(rowid) FROM db_contact_failed_proof) - ?1", params![MAX_FAILED_KEPT])?;
    Ok(None)
}

impl Store {
    /// Check a verified request as Jekt 2.3 section 6 says and file it. Finding its invitation, marking it used and filing
    /// are one transaction. `Ok(Err(_))` is a refusal the sender is told.
    pub fn contact_file(&self, request: &Received<'_>) -> Result<Result<Filing, Refusal>, StoreError> {
        let Some(shown) = &request.envelope.contact else {
            return Ok(Err(Refusal::Malformed));
        };
        let sender = shown.instance_key.as_str();
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction()?;
        prune(&tx, request.now)?;
        if count(&tx, "SELECT COUNT(*) FROM db_contact_taken WHERE instance_key = ?1 AND msg_id = ?2", params![sender, request.envelope.id])? > 0 {
            return Ok(Ok(Filing::Copy));
        }
        let waiting = count(&tx, "SELECT COUNT(*) FROM db_contact_request", [])?;
        // A lobby that is filling asks for more.
        let asked = if request.stamp_bits > 0 && waiting > MAX_WAITING / 2 { request.stamp_bits + 2 } else { request.stamp_bits };
        let mut found: Result<Option<String>, StoreError> = Ok(None);
        let checked = contact::check(request.envelope, request.instance, asked, request.secret, || {
            found = invitation_of(&tx, request, sender);
            matches!(found, Ok(Some(_)))
        });
        let invitation = found?;
        let filed = match checked {
            Ok(filed) => filed,
            Err(refusal) => {
                tx.commit()?;
                return Ok(Err(refusal));
            }
        };
        let blocked = count(&tx, "SELECT COUNT(*) FROM db_contact_block WHERE instance_key = ?1", params![sender])? > 0;
        let held = count(&tx, "SELECT COUNT(*) FROM db_contact_request WHERE instance_key = ?1", params![sender])?;
        let known = held > 0 || count(&tx, "SELECT COUNT(*) FROM db_contact_new_sender WHERE instance_key = ?1", params![sender])? > 0;
        let too_many_new = !filed.invited && !known && count(&tx, "SELECT COUNT(*) FROM db_contact_new_sender", [])? >= MAX_NEW_SENDERS_PER_HOUR;
        if blocked || held >= MAX_PER_SENDER || too_many_new {
            tx.commit()?;
            return Ok(Ok(if blocked { Filing::Blocked } else { Filing::Limit }));
        }
        if waiting >= MAX_WAITING {
            let dropped = tx.execute(
                "DELETE FROM db_contact_request WHERE id = (SELECT id FROM db_contact_request WHERE invitation IS NULL ORDER BY received_at, id LIMIT 1)",
                [],
            )?;
            if dropped == 0 && !filed.invited {
                tx.commit()?;
                return Ok(Ok(Filing::Limit));
            }
        }
        if !filed.invited && !known {
            tx.execute("INSERT INTO db_contact_new_sender (instance_key, at) VALUES (?1, ?2)", params![sender, request.now])?;
        }
        tx.execute(
            "INSERT INTO db_contact_request (instance_key, instance, agent_key, name, intro, invitation, stamp_bits, received_at, agent, msg_id, seal_key)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![sender, request.envelope.from.instance, request.envelope.from.key, filed.name, filed.intro, invitation, filed.stamp_bits, request.now, request.envelope.from.agent, request.envelope.id, filed.seal_key],
        )?;
        let id = tx.last_insert_rowid();
        if let Some(invitation) = &invitation {
            tx.execute("UPDATE db_contact_invitation SET used_at = ?2 WHERE id = ?1", params![invitation, request.now])?;
        }
        tx.execute("INSERT INTO db_contact_taken (instance_key, msg_id, at) VALUES (?1, ?2, ?3)", params![sender, request.envelope.id, request.now])?;
        tx.commit()?;
        Ok(Ok(Filing::Filed(id)))
    }

    /// Make an invitation: its id, and the secret to give the sender, which is not kept and can't be read again.
    pub fn contact_invitation_create(&self, vault: &seal::Key, invitation: &NewInvitation<'_>) -> Result<(String, String), StoreError> {
        if !matches!(invitation.ceiling, "info" | "coord") {
            return Err(StoreError::Other("an invitation's ceiling is info or coord".to_string()));
        }
        let mut secret = [0u8; contact::MIN_SECRET_BYTES];
        let mut id = [0u8; 12];
        let random = SystemRandom::new();
        random.fill(&mut secret).and_then(|()| random.fill(&mut id)).map_err(|_| StoreError::Other("the system's random source failed".to_string()))?;
        let id = keys::b64url(&id);
        let key = contact::invitation_key(&secret).ok_or_else(|| StoreError::Other("the invitation's secret is too short".to_string()))?;
        let sealed = seal::seal_bytes(vault, &invitation_context(&id), &key).map_err(StoreError::Other)?;
        let scope = serde_json::to_string(invitation.scope).map_err(|e| StoreError::Other(e.to_string()))?;
        let _writing = crate::backend::vault::write_lock();
        seal::note_sealed_data();
        self.conn.lock().unwrap().execute(
            "INSERT INTO db_contact_invitation (id, label, scope, ceiling, expires_at, sealed) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, invitation.label, scope, invitation.ceiling, invitation.expires_at, sealed],
        )?;
        Ok((id, keys::b64url(&secret)))
    }

    /// Revoke an invitation that has not been used.
    pub fn contact_invitation_revoke(&self, id: &str, now: i64) -> Result<bool, StoreError> {
        let changed = self.conn.lock().unwrap().execute("UPDATE db_contact_invitation SET revoked_at = ?2 WHERE id = ?1 AND used_at IS NULL AND revoked_at IS NULL", params![id, now])?;
        Ok(changed > 0)
    }

    /// The requests waiting for the person: those that proved an invitation first, then the newest.
    pub fn contact_requests(&self, now: i64) -> Result<Vec<ContactRequest>, StoreError> {
        let conn = self.conn.lock().unwrap();
        prune(&conn, now)?;
        let mut stmt = conn.prepare(
            "SELECT id, instance_key, instance, agent_key, name, intro, invitation, stamp_bits, received_at
               FROM db_contact_request ORDER BY invitation IS NULL, received_at DESC, id DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ContactRequest {
                id: r.get(0)?,
                instance_key: r.get(1)?,
                instance: r.get(2)?,
                agent_key: r.get(3)?,
                name: r.get(4)?,
                intro: r.get(5)?,
                invitation: r.get(6)?,
                stamp_bits: r.get(7)?,
                received_at: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The person sets one request aside. A copy of it is not filed again.
    pub fn contact_ignore(&self, id: i64) -> Result<bool, StoreError> {
        Ok(self.conn.lock().unwrap().execute("DELETE FROM db_contact_request WHERE id = ?1", params![id])? > 0)
    }

    /// Accept a waiting request: its instance key becomes a contact and everything waiting from it is taken off the list.
    /// A name an agent here or another contact already has gets this instance's short id after it, so a stranger is never
    /// saved under one of them ([`name_key`] says when two names are the same).
    /// `None` when the request is no longer waiting.
    pub fn contact_accept(&self, choice: &Acceptance<'_>, now: i64) -> Result<Option<Contact>, StoreError> {
        let name = choice.name.trim();
        if name.is_empty() || name.chars().count() > contact::MAX_NAME_CHARS || name.chars().any(char::is_control) {
            return Err(StoreError::Other("a contact's name is 1 to 64 characters".to_string()));
        }
        if choice.scope.is_empty() {
            return Err(StoreError::Other("choose at least one agent the contact may reach".to_string()));
        }
        if !matches!(choice.ceiling, "info" | "coord") {
            return Err(StoreError::Other("a contact's ceiling is info or coord".to_string()));
        }
        let scope = serde_json::to_string(choice.scope).map_err(|e| StoreError::Other(e.to_string()))?;
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction()?;
        prune(&tx, now)?;
        let request = tx
            .query_row("SELECT instance_key, instance, msg_id, agent, seal_key FROM db_contact_request WHERE id = ?1", params![choice.request_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?))
            })
            .optional()?;
        let Some((instance_key, instance, request, agent, seal_key)) = request else {
            return Ok(None);
        };
        let others: Vec<String> = tx
            .prepare("SELECT name FROM db_contact WHERE instance_key <> ?1")?
            .query_map(params![instance_key], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let wanted = name_key(name);
        let taken = choice.agent_names.iter().chain(&others).any(|other| name_key(other) == wanted);
        let name = if taken { format!("{name} ({})", instance.chars().take(6).collect::<String>()) } else { name.to_string() };
        tx.execute(
            "INSERT OR REPLACE INTO db_contact (instance_key, instance, name, scope, ceiling, expires_at, accepted_at, request, agent, seal_key)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![instance_key, instance, name, scope, choice.ceiling, choice.expires_at, now, request, agent, seal_key],
        )?;
        tx.execute("DELETE FROM db_contact_request WHERE instance_key = ?1", params![instance_key])?;
        tx.commit()?;
        Ok(Some(Contact { instance_key, instance, name, scope: choice.scope.to_vec(), ceiling: choice.ceiling.to_string(), expires_at: choice.expires_at, accepted_at: now, request, agent, seal_key }))
    }

    /// The contacts that have not expired, by name.
    pub fn contacts(&self, now: i64) -> Result<Vec<Contact>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM db_contact WHERE expires_at <= ?1", params![now])?;
        let mut stmt = conn.prepare("SELECT instance_key, instance, name, scope, ceiling, expires_at, accepted_at, request, agent, seal_key FROM db_contact ORDER BY lower(name), instance_key")?;
        let rows = stmt.query_map([], |r| {
            let scope: String = r.get(3)?;
            Ok(Contact {
                instance_key: r.get(0)?,
                instance: r.get(1)?,
                name: r.get(2)?,
                // A scope that does not read reaches nobody.
                scope: serde_json::from_str(&scope).unwrap_or_default(),
                ceiling: r.get(4)?,
                expires_at: r.get(5)?,
                accepted_at: r.get(6)?,
                request: r.get(7)?,
                agent: r.get(8)?,
                seal_key: r.get(9)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The person takes a contact back. A later request from the key is a new request.
    pub fn contact_revoke(&self, instance_key: &str) -> Result<bool, StoreError> {
        Ok(self.conn.lock().unwrap().execute("DELETE FROM db_contact WHERE instance_key = ?1", params![instance_key])? > 0)
    }

    /// The blocked instance keys and when each was blocked, newest first.
    pub fn contact_blocked(&self) -> Result<Vec<(String, i64)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT instance_key, at FROM db_contact_block ORDER BY at DESC, instance_key")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Drop everything from this sender instance from now on, and what of it is waiting.
    pub fn contact_block(&self, instance_key: &str, now: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction()?;
        tx.execute("INSERT OR IGNORE INTO db_contact_block (instance_key, at) VALUES (?1, ?2)", params![instance_key, now])?;
        tx.execute("DELETE FROM db_contact_request WHERE instance_key = ?1", params![instance_key])?;
        tx.execute("DELETE FROM db_contact WHERE instance_key = ?1", params![instance_key])?;
        tx.commit()?;
        Ok(())
    }

    /// Undo a block.
    pub fn contact_unblock(&self, instance_key: &str) -> Result<bool, StoreError> {
        Ok(self.conn.lock().unwrap().execute("DELETE FROM db_contact_block WHERE instance_key = ?1", params![instance_key])? > 0)
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The host's LAN signing keys: one per agent on this machine, whatever channel or build runs it.
//!
//! An agent's LAN key used to live only in the channel's own `objects.db`, so every channel store that
//! first ran the agent minted a key of its own. Moving an agent from `stable` to a local build, or the
//! other way, then changed the key LAN peers had pinned, and they refused its jekts (Pinned senders).
//! The key belongs to the agent on the host, so it is kept beside the sign-ins every channel shares:
//! in `~/.agentmux/shared/identity-store.db`, in a table the older builds do not know and need not
//! (no schema version bump, so none of them is locked out).
//!
//! A channel store still keeps its own rows (`db_agent_lan_keys`, `db_agent_lan_keys_by_uid`), which
//! everything else reads. They follow the host table:
//! - the host has a key for the agent: the channel adopts it, replacing any key of its own;
//! - the host has none: the channel's own key, if it has one, becomes the host's (first one wins, so
//!   the key the peers pin today survives on the channel that runs first), else a fresh key is minted
//!   and published;
//! - the host table cannot be reached: the channel's own key is used, as before.
//!
//! Only LAN keys are here. WAN, jekt and token keys are still the channel's.
//!
//! The private half is sealed with the Vault key (`signing_key_seal.rs`), AAD `host-lan:<kind>:<subject>`,
//! so a value moved to another row does not open. A sealed row that does not open is an error, never
//! "no key": a fresh key would be an identity every peer refuses.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension};

use super::agent_lan_keys::AgentLanKeypair;
use super::error::StoreError;
use super::seal_probe::{column_exists, table_exists, SealedProbe};
use super::signing_key_seal;

use crate::backend::vault::seal;

/// Opens every sealed host LAN key row with `key`; a plain row passes.
pub(crate) fn probe_sealed(conn: &Connection, key: &seal::Key) -> Result<SealedProbe, StoreError> {
    let mut probe = SealedProbe::default();
    if !table_exists(conn, "db_host_lan_keys")? || !column_exists(conn, "db_host_lan_keys", "sealed")? {
        return Ok(probe);
    }
    let mut stmt = conn.prepare("SELECT kind, subject, sealed FROM db_host_lan_keys WHERE length(sealed) > 0")?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Vec<u8>>(2)?))
    })?;
    for row in rows {
        let (kind, subject, sealed) = row?;
        let kind = HostKeyKind::from_str(&kind);
        probe.note_checked(1);
        if seal::open(key, &host_aad(kind, &subject), &sealed).is_err() {
            probe.note_failure("a host LAN signing key");
        }
    }
    Ok(probe)
}

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_host_lan_keys (
    kind        TEXT NOT NULL,
    subject     TEXT NOT NULL,
    public_key  TEXT NOT NULL,
    private_key TEXT NOT NULL,
    sealed      BLOB NOT NULL DEFAULT x'',
    created_at  INTEGER NOT NULL,
    PRIMARY KEY (kind, subject)
);
-- The same one-row marker as the channel store's pass (storage/signing_key_seal.rs): when the rewrite
-- that scrubs what SQLite held of a sealed private key last finished.
CREATE TABLE IF NOT EXISTS db_host_lan_key_seal (
    id           INTEGER PRIMARY KEY CHECK (id = 1),
    compacted_at INTEGER NOT NULL DEFAULT 0
);";

/// The table, as the generic sealing helpers name it.
const HOST_TABLE: &str = "db_host_lan_keys";

fn host_aad(kind: HostKeyKind, subject: &str) -> String {
    format!("host-lan-v1:{}:{subject}", kind.as_str())
}

/// Which key a host row is: the name-keyed one (`v1` signatures) or the UID-keyed one (`v2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKeyKind {
    Name,
    Uid,
}

impl HostKeyKind {
    fn as_str(self) -> &'static str {
        match self {
            HostKeyKind::Name => "name",
            HostKeyKind::Uid => "uid",
        }
    }

    fn from_str(kind: &str) -> HostKeyKind {
        if kind == "uid" {
            HostKeyKind::Uid
        } else {
            HostKeyKind::Name
        }
    }
}

/// A host row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostKey {
    pub pair: AgentLanKeypair,
    /// Seconds.
    pub created_at: i64,
}

/// A host row's columns before the private key is opened.
struct RawHostKey {
    public_key: String,
    private_key: String,
    sealed: Vec<u8>,
    created_at: i64,
}

fn read_raw(conn: &Connection, kind: HostKeyKind, subject: &str) -> rusqlite::Result<Option<RawHostKey>> {
    conn.query_row(
        "SELECT public_key, private_key, sealed, created_at FROM db_host_lan_keys WHERE kind = ?1 AND subject = ?2",
        params![kind.as_str(), subject],
        |r| {
            Ok(RawHostKey {
                public_key: r.get(0)?,
                private_key: r.get(1)?,
                sealed: r.get(2)?,
                created_at: r.get(3)?,
            })
        },
    )
    .optional()
}

fn open_raw(raw: RawHostKey, kind: HostKeyKind, subject: &str) -> Result<HostKey, StoreError> {
    let private_key = signing_key_seal::open_value(&host_aad(kind, subject), &raw.private_key, &raw.sealed)
        .map_err(StoreError::SealedKeyUnopenable)?;
    Ok(HostKey {
        pair: AgentLanKeypair { public_key: raw.public_key, private_key },
        created_at: raw.created_at,
    })
}

/// The host table, in the shared identity store. Opens its own connection, and again after a failure.
pub struct HostLanKeys {
    path: PathBuf,
    conn: Mutex<Option<Connection>>,
}

impl std::fmt::Debug for HostLanKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostLanKeys").field("path", &self.path).finish_non_exhaustive()
    }
}

fn connect(path: &Path) -> Result<Connection, StoreError> {
    let conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000; PRAGMA synchronous=NORMAL;")?;
    conn.execute_batch(SCHEMA)?;
    signing_key_seal::add_sealed_column(&conn, HOST_TABLE)?;
    Ok(conn)
}

impl HostLanKeys {
    /// The table in the database at `path` (made if missing).
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        Ok(Self { path: path.to_path_buf(), conn: Mutex::new(Some(connect(path)?)) })
    }

    fn with<R>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<R>) -> Result<R, StoreError> {
        self.with_store(|conn| Ok(f(conn)?))
    }

    fn with_store<R>(&self, f: impl FnOnce(&Connection) -> Result<R, StoreError>) -> Result<R, StoreError> {
        let mut slot = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_none() {
            *slot = Some(connect(&self.path)?);
        }
        let result = f(slot.as_ref().expect("opened above"));
        if result.is_err() {
            *slot = None; // the next call opens afresh
        }
        result
    }

    /// The host's key for `subject`. When it has none and `candidate` is given, that becomes the host's
    /// (the first writer wins; a racing channel gets the winner back).
    pub fn claim(
        &self,
        kind: HostKeyKind,
        subject: &str,
        candidate: Option<&HostKey>,
    ) -> Result<Option<HostKey>, StoreError> {
        let _writing = candidate.map(|_| crate::backend::vault::write_lock());
        let raw = self.with_store(|conn| {
            // Read first: the table is shared with the other stores' writes, and a read of a key that is
            // already there must not take its write lock.
            let found = read_raw(conn, kind, subject)?
                .filter(|r| !signing_key_seal::holds_no_key(&r.private_key, &r.sealed));
            let Some(c) = candidate.filter(|_| found.is_none()) else { return Ok(found) };
            let aad = host_aad(kind, subject);
            let (private_key, sealed) =
                signing_key_seal::mint_columns(&aad, &c.pair.private_key)?;
            conn.execute(
                "INSERT INTO db_host_lan_keys (kind, subject, public_key, private_key, sealed, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
                 ON CONFLICT (kind, subject) DO UPDATE SET public_key = ?3, private_key = ?4, sealed = ?5, created_at = ?6 \
                 WHERE private_key = '' AND length(sealed) = 0",
                params![kind.as_str(), subject, c.pair.public_key, private_key, sealed, c.created_at],
            )?;
            read_raw(conn, kind, subject).map_err(Into::into) // re-read: a channel that published at the same moment wins
        })?;
        raw.map(|raw| open_raw(raw, kind, subject)).transpose()
    }

    /// Make `key` the host's key for `subject`, replacing any: a rotation.
    pub fn replace(&self, kind: HostKeyKind, subject: &str, key: &HostKey) -> Result<(), StoreError> {
        let _writing = crate::backend::vault::write_lock();
        self.with_store(|conn| {
            let aad = host_aad(kind, subject);
            let (private_key, sealed) =
                signing_key_seal::mint_columns(&aad, &key.pair.private_key)?;
            conn.execute(
                "INSERT INTO db_host_lan_keys (kind, subject, public_key, private_key, sealed, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
                 ON CONFLICT (kind, subject) DO UPDATE SET public_key = ?3, private_key = ?4, sealed = ?5, created_at = ?6",
                params![kind.as_str(), subject, key.pair.public_key, private_key, sealed, key.created_at],
            )?;
            Ok(())
        })
    }

    /// Test helper: drop the connection and let the next call find the file gone.
    #[cfg(test)]
    pub(crate) fn disconnect(&self) {
        *self.conn.lock().unwrap() = None;
    }

    /// Replace (with `None`, drop) the host's key for `subject`, but only while it is still the key with
    /// public half `old_public`: a key exposed to a container is taken off the host, and a key another
    /// channel has since put there is left alone. `true` when the host's key was changed.
    pub fn supersede(
        &self,
        kind: HostKeyKind,
        subject: &str,
        old_public: &str,
        new: Option<&HostKey>,
    ) -> Result<bool, StoreError> {
        let _writing = crate::backend::vault::write_lock();
        self.with_store(|conn| {
            let changed = match new {
                Some(k) => {
                    let aad = host_aad(kind, subject);
                    let (private_key, sealed) =
                        signing_key_seal::mint_columns(&aad, &k.pair.private_key)?;
                    conn.execute(
                        "UPDATE db_host_lan_keys SET public_key = ?4, private_key = ?5, sealed = ?6, created_at = ?7 \
                         WHERE kind = ?1 AND subject = ?2 AND public_key = ?3",
                        params![
                            kind.as_str(),
                            subject,
                            old_public,
                            k.pair.public_key,
                            private_key,
                            sealed,
                            k.created_at
                        ],
                    )?
                }
                None => conn.execute(
                    "DELETE FROM db_host_lan_keys WHERE kind = ?1 AND subject = ?2 AND public_key = ?3",
                    params![kind.as_str(), subject, old_public],
                )?,
            };
            Ok(changed > 0)
        })
    }

    /// The private half of every key the host holds, for the transcript withhold registry: a sealed row
    /// that does not open is skipped (there is no plaintext to withhold, and the read that uses it errors).
    pub fn private_keys(&self) -> Result<Vec<String>, StoreError> {
        self.with_store(|conn| {
            let mut stmt = conn.prepare("SELECT kind, subject, private_key, sealed FROM db_host_lan_keys")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Vec<u8>>(3)?,
                ))
            })?;
            let mut keys = Vec::new();
            for row in rows {
                let (kind, subject, private_key, sealed) = row?;
                let kind = HostKeyKind::from_str(&kind);
                if let Ok(value) = signing_key_seal::open_value(&host_aad(kind, &subject), &private_key, &sealed) {
                    keys.push(value);
                }
            }
            Ok(keys)
        })
    }

    /// Drop the host's keys for `subjects`: an agent that was deleted. A channel that still has the agent
    /// publishes its own key again the next time it asks.
    pub fn forget(&self, kind: HostKeyKind, subjects: &[String]) -> Result<usize, StoreError> {
        self.with(|conn| {
            let mut removed = 0;
            for subject in subjects {
                removed += conn.execute(
                    "DELETE FROM db_host_lan_keys WHERE kind = ?1 AND subject = ?2",
                    params![kind.as_str(), subject],
                )?;
            }
            Ok(removed)
        })
    }

    /// How many rows hold a plaintext private key, and how many hold a sealed one.
    pub fn key_counts(&self) -> Result<(i64, i64), StoreError> {
        self.with_store(|conn| Ok(count_rows(conn)?))
    }

    /// How many rows hold a sealed private key.
    pub fn sealed_key_count(&self) -> Result<i64, StoreError> {
        Ok(self.key_counts()?.1)
    }

    /// Seals every plaintext private key in this table with the Vault key, verifies each against the value
    /// it replaces, and rewrites the file so the plaintext does not survive in a free page or a WAL frame.
    /// Returns how many rows it sealed.
    pub fn seal_signing_keys(&self, key: Option<&seal::Key>) -> Result<usize, StoreError> {
        let _writing = crate::backend::vault::write_lock();
        self.with_store(|conn| {
            let prior = signing_key_seal::begin_seal(conn)?;
            let outcome = (|| -> Result<usize, StoreError> {
                let mut sealed_now = 0usize;
                if let Some(key) = key {
                    let rows: Vec<(String, String, String)> = {
                        let mut stmt =
                            conn.prepare("SELECT kind, subject, private_key FROM db_host_lan_keys WHERE private_key <> ''")?;
                        let rows = stmt.query_map([], |r| {
                            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
                        })?;
                        rows.collect::<Result<_, _>>()?
                    };
                    let mut marker_cleared = false;
                    for (kind_text, subject, value) in rows {
                        if value.trim().is_empty() {
                            continue;
                        }
                        let kind = HostKeyKind::from_str(&kind_text);
                        let aad = host_aad(kind, &subject);
                        let sealed = match signing_key_seal::seal_value(key, &aad, &value) {
                            Ok(sealed) => sealed,
                            Err(e) => {
                                tracing::warn!(subject, error = %e, "signing keys: the host's private key could not be sealed; it stays plaintext");
                                continue;
                            }
                        };
                        match signing_key_seal::opens_with_key(key, &aad, &sealed, &value) {
                            true => {}
                            false => {
                                tracing::warn!(subject, "signing keys: a sealed host key did not open back; it stays plaintext");
                                continue;
                            }
                        }
                        // The plaintext is part of the WHERE, so a value that changed since this pass read it
                        // is never cleared without its replacement.
                        if !marker_cleared {
                            super::seal_boot::clear_compacted_in(conn, signing_key_seal::HOST_MARKER)?;
                            marker_cleared = true;
                        }
                        match conn.execute(
                            "UPDATE db_host_lan_keys SET sealed = ?4, private_key = '' \
                             WHERE kind = ?1 AND subject = ?2 AND private_key = ?3",
                            params![kind_text, subject, value, sealed],
                        ) {
                            Ok(n) => sealed_now += n,
                            Err(e) => tracing::warn!(subject, error = %e, "signing keys: a host key could not be stored sealed; it stays plaintext"),
                        }
                    }
                }
                let sealed_total = count_rows(conn)?.1;
                signing_key_seal::finish_rewrite(conn, signing_key_seal::HOST_MARKER, sealed_now, sealed_total)?;
                Ok(sealed_now)
            })();
            let restored = signing_key_seal::end_seal(conn, prior);
            match outcome {
                Ok(sealed_now) => {
                    restored?;
                    Ok(sealed_now)
                }
                Err(e) => {
                    let _ = restored;
                    Err(e)
                }
            }
        })
    }

    /// Opens every sealed row with `key` (a restore's verification).
    pub(crate) fn probe_sealed_with(&self, key: &seal::Key) -> Result<SealedProbe, StoreError> {
        self.with_store(|conn| probe_sealed(conn, key))
    }

    /// Opens every sealed row once; returns the first failure, in the person's terms.
    pub fn first_unopenable(&self) -> Result<Option<String>, StoreError> {
        self.with_store(|conn| {
            let mut stmt = conn.prepare("SELECT kind, subject, private_key, sealed FROM db_host_lan_keys WHERE length(sealed) > 0")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Vec<u8>>(3)?,
                ))
            })?;
            for row in rows {
                let (kind, subject, private_key, sealed) = row?;
                let kind = HostKeyKind::from_str(&kind);
                match signing_key_seal::open_value(&host_aad(kind, &subject), &private_key, &sealed) {
                    Ok(value) => crate::backend::transcript::withhold::register(&value),
                    Err(e) => return Ok(Some(e)),
                }
            }
            Ok(None)
        })
    }
}

fn count_rows(conn: &Connection) -> rusqlite::Result<(i64, i64)> {
    let plain = conn.query_row("SELECT COUNT(*) FROM db_host_lan_keys WHERE private_key <> ''", [], |r| r.get(0))?;
    let sealed = conn.query_row("SELECT COUNT(*) FROM db_host_lan_keys WHERE length(sealed) > 0", [], |r| r.get(0))?;
    Ok((plain, sealed))
}

/// The first 8 characters of a public key, as the Pinned senders screen shows it.
pub(super) fn short(public_key: &str) -> &str {
    public_key.get(..8).unwrap_or(public_key)
}

#[cfg(test)]
mod tests;

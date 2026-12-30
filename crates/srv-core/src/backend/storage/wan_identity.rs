// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The channel-wide WAN identity store, `<channel dir>/wan-identity/wan.db`
//! (`SPEC_WAN_JEKT_VERIFICATION_2026_09_24.md` §2.2, step D1).
//!
//! Everything WAN verification needs to survive an upgrade lives here rather
//! than in `objects.db`, which is per *version* for installed builds
//! (`channels/<ch>/versions/<v>/data/`): with the agent keys in `objects.db`,
//! every upgrade re-minted every agent's WAN key. This file holds:
//!  - the **instance keypair** — the install's long-lived identity. Its id
//!    (`jekt_sign::wan_instance_id`) is the `source_host` srv signs WAN jekts
//!    under, and its key certifies each agent key;
//!  - the **agent WAN keys**, imported once from the version's
//!    `db_agent_wan_keys` (or minted fresh) and kept here from then on;
//!  - (D1b/D2) published fingerprints, the peer cache, replay and
//!    known-instance tables.
//!
//! **Concurrency.** Two versions of one channel may run at once
//! (`data_paths.rs`), so this file is shared between processes: WAL, a 5 s
//! busy timeout, and every mint is `INSERT OR IGNORE` then re-read, so two
//! processes minting at once converge on one row.
//!
//! **Schema is additive only.** `wan_meta.schema_version` records the newest
//! schema any binary has written; an older binary opening a newer file uses
//! explicit column lists and ignores what it doesn't know. A binary that
//! cannot open the file gets no store at all — WAN signing and verification
//! are then off for that process (every message `None`), and nothing is ever
//! minted into a fallback location.
//!
//! **Lock order.** The spawn path reads an agent's old `objects.db` key
//! *before* calling in here, and the agent-delete purge calls in here while
//! holding the `objects.db` lock. So the order is always `objects.db` →
//! `wan.db`; nothing here ever takes the `objects.db` lock.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use rusqlite::{params, Connection, OptionalExtension};

use super::agent_lan_keys::random_seed_bytes;
use super::error::StoreError;
use super::signing_key_seal::{self, WAN_TABLES};

use crate::backend::vault::seal;

pub mod computers;
mod delivered;
mod heard;
pub mod pairings;
pub mod pins;
pub mod revocations;

/// Bumped only by additive changes (new tables, new nullable columns).
/// v2 (D2): the receiver tables — peer-record cache, known instances, and
/// seen signatures.
/// v3: `wan_agent_key_publications` — publication recorded per directory.
/// v4: `wan_agent_instance_pins` — which install speaks for an agent name.
/// v5: `wan_key_retirements` (keys this install replaced, owed to a directory)
/// and `wan_revoked_keys` (revocations learned, `revocations.rs`).
/// v6: `lan_pairings` and `lan_pairing_revoked` (the installs this machine paired with, `pairings.rs`).
/// v7: `sealed` on `wan_instance` and `wan_agent_keys` — their private keys are sealed with the Vault key
/// (`signing_key_seal.rs`, AAD `wan-instance:1` / `wan-agent:<agent_id>`), and the marker table of the pass.
/// v8: `lan_computer_grants`, `lan_computer_devices` and `lan_offer_counters` (what each of my computers may do here,
/// `computers.rs`).
/// v9: `person_heard` — what the person typed to each agent, sealed, so it can still be quoted after a restart (`heard.rs`).
/// v10: `agent_delivered` — the messages delivered to each agent, sealed, so it can still act on one after a restart
/// (`delivered.rs`).
const SCHEMA_VERSION: i64 = 10;

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS wan_meta (
        key   TEXT PRIMARY KEY,
        value INTEGER NOT NULL
    );
    -- One row, ever. `singleton` pins it so a concurrent first mint
    -- collides instead of creating a second instance.
    CREATE TABLE IF NOT EXISTS wan_instance (
        singleton   INTEGER PRIMARY KEY CHECK (singleton = 1),
        public_key  TEXT    NOT NULL,
        private_key TEXT    NOT NULL,
        -- The private key sealed with the Vault key (storage/signing_key_seal.rs); private_key is empty
        -- for a sealed row. Additive: an older binary reads private_key only.
        sealed      BLOB    NOT NULL DEFAULT x'',
        instance_id TEXT    NOT NULL,
        host_hint   TEXT    NOT NULL,
        created_at  INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS wan_agent_keys (
        agent_id     TEXT    PRIMARY KEY,
        public_key   TEXT    NOT NULL,
        private_key  TEXT    NOT NULL,
        -- The private key sealed with the Vault key (storage/signing_key_seal.rs), AAD `wan-agent:<agent_id>`.
        sealed       BLOB    NOT NULL DEFAULT x'',
        created_at   INTEGER NOT NULL,
        -- 1 when the key was carried over from objects.db's
        -- db_agent_wan_keys rather than minted here.
        imported     INTEGER NOT NULL DEFAULT 0,
        -- D1b: the fingerprint of the certificate confirmed published to the
        -- cloud directory, and when. Superseded by wan_agent_key_publications
        -- (v3), which records WHICH directory; no longer read or written here.
        published_fp TEXT,
        published_at INTEGER
    );
    -- v3: which key fingerprint each directory is confirmed to hold. A
    -- directory is a relay plus the account it was published under
    -- (`wan_publish::directory_id`). A sign-in to another relay or account
    -- simply has no row yet, so the key is pending there — no reset needed,
    -- whichever process or channel of this file did the publishing.
    CREATE TABLE IF NOT EXISTS wan_agent_key_publications (
        agent_id     TEXT    NOT NULL,
        directory    TEXT    NOT NULL,
        key_fp       TEXT    NOT NULL,
        published_at INTEGER NOT NULL,
        PRIMARY KEY (agent_id, directory)
    );
    -- v2 (D2, receiver side) --
    -- Directory records fetched for verification. Self-certifying and
    -- content-addressed by the key fingerprint, so a cached record never
    -- expires; re-checked against its chain on every use.
    CREATE TABLE IF NOT EXISTS wan_peer_records (
        instance_id TEXT    NOT NULL,
        agent_id    TEXT    NOT NULL,
        channel     TEXT    NOT NULL,
        key_fp      TEXT    NOT NULL,
        record      TEXT    NOT NULL,
        fetched_at  INTEGER NOT NULL,
        PRIMARY KEY (instance_id, agent_id, channel, key_fp)
    );
    -- Every verified instance, recorded on first sight (§2.6). approved_at is
    -- written only by the host-gated approval window, which ships disabled;
    -- revoked_at is sticky.
    CREATE TABLE IF NOT EXISTS wan_known_instances (
        instance_id           TEXT    PRIMARY KEY,
        host_hint             TEXT    NOT NULL,
        first_seen_at         INTEGER NOT NULL,
        approved_at           INTEGER,
        revoked_at            INTEGER,
        revocation_checked_at INTEGER
    );
    -- The install pinned to speak for an agent name on a channel: the first
    -- one the account's presence list shows, moved only by the operator's
    -- window. conflict_* remembers the last other install that was refused.
    CREATE TABLE IF NOT EXISTS wan_agent_instance_pins (
        agent_id             TEXT    NOT NULL,
        channel              TEXT    NOT NULL,
        instance_id          TEXT    NOT NULL,
        host_hint            TEXT    NOT NULL,
        pinned_at            INTEGER NOT NULL,
        conflict_instance_id TEXT,
        conflict_host_hint   TEXT,
        conflict_at          INTEGER,
        conflict_count       INTEGER,
        PRIMARY KEY (agent_id, channel)
    );
    -- v5: a key this install replaced or removed, and a directory that was
    -- confirmed to hold it. Written in the same transaction as the delete;
    -- removed once that directory has the signed revocation.
    CREATE TABLE IF NOT EXISTS wan_key_retirements (
        agent_id   TEXT    NOT NULL,
        key_fp     TEXT    NOT NULL,
        directory  TEXT    NOT NULL,
        retired_at INTEGER NOT NULL,
        PRIMARY KEY (agent_id, key_fp, directory)
    );
    -- v5: verified revocations of any install's agent key. Sticky, and kept
    -- across sign-outs: the notice is signed by the instance and names the
    -- key, so it holds under any account.
    CREATE TABLE IF NOT EXISTS wan_revoked_keys (
        instance_id TEXT    NOT NULL,
        agent_id    TEXT    NOT NULL,
        channel     TEXT    NOT NULL,
        key_fp      TEXT    NOT NULL,
        revoked_at  INTEGER NOT NULL,
        record      TEXT    NOT NULL,
        learned_at  INTEGER NOT NULL,
        PRIMARY KEY (instance_id, agent_id, channel, key_fp)
    );
    -- v6: the peer installs this machine has paired with (pairings.rs). A pairing ends by deleting its row and
    -- keeping a revoked entry (install id and time, no key). A binary that predates this ignores both tables.
    CREATE TABLE IF NOT EXISTS lan_pairings (
        install_id   TEXT    PRIMARY KEY,
        public_key   TEXT    NOT NULL DEFAULT '',
        host_hint    TEXT    NOT NULL DEFAULT '',
        person_id    TEXT    NOT NULL DEFAULT '',
        person_name  TEXT    NOT NULL DEFAULT '',
        nickname     TEXT    NOT NULL DEFAULT '',
        relation     TEXT    NOT NULL,
        made         TEXT    NOT NULL DEFAULT 'code',
        paired_at    INTEGER NOT NULL,
        last_seen_at INTEGER NOT NULL DEFAULT 0,
        seal         TEXT    NOT NULL DEFAULT ''
    );
    -- v6: what this person shares with another person, keyed by that person's id and the kind of thing (`agent` today; the
    -- People spec adds Kanban boards, Audit rows, Editor files and Atlas). A row is one item shared. Nothing is shared by default.
    CREATE TABLE IF NOT EXISTS lan_person_shares (
        person_id TEXT    NOT NULL,
        kind      TEXT    NOT NULL,
        item      TEXT    NOT NULL,
        shared_at INTEGER NOT NULL,
        PRIMARY KEY (person_id, kind, item)
    );
    -- The agents a paired person shares with this machine, and the key each signs with, as that install told it over the pairing channel
    -- (signed by its install key). These are the pins of another person's agents: kept apart from the pins of my own fleet, bound to one
    -- pairing and deleted with it. An agent's name here is only ever an agent of that install.
    CREATE TABLE IF NOT EXISTS lan_person_agents (
        install_id TEXT    NOT NULL,
        agent      TEXT    NOT NULL COLLATE NOCASE,
        public_key TEXT    NOT NULL,
        since      INTEGER NOT NULL,
        PRIMARY KEY (install_id, agent)
    );
    -- v8: what each of my other computers may do on this one, and which paired device is which of them
    -- (computers.rs). A binary that predates this ignores all three.
    CREATE TABLE IF NOT EXISTS lan_computer_grants (
        install_id TEXT    PRIMARY KEY,
        watch      INTEGER NOT NULL DEFAULT 0,
        drive      INTEGER NOT NULL DEFAULT 0,
        updated_at INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE IF NOT EXISTS lan_computer_devices (
        device_id  TEXT PRIMARY KEY,
        install_id TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS lan_computer_link_devices (
        device_id  TEXT PRIMARY KEY
    );
    CREATE TABLE IF NOT EXISTS lan_offer_counters (
        install_id TEXT    PRIMARY KEY,
        sent       INTEGER NOT NULL DEFAULT 0,
        seen       INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE IF NOT EXISTS lan_pairing_revoked (
        install_id TEXT    PRIMARY KEY,
        revoked_at INTEGER NOT NULL,
        revoked_by TEXT    NOT NULL DEFAULT ''
    );
    -- (instance, agent, msgid) already delivered (§2.5). Written after
    -- successful local delivery; pruned once the message could no longer
    -- pass freshness.
    CREATE TABLE IF NOT EXISTS wan_seen_sigs (
        instance_id TEXT    NOT NULL,
        agent_id    TEXT    NOT NULL,
        msg_id      TEXT    NOT NULL,
        expires_at  INTEGER NOT NULL,
        PRIMARY KEY (instance_id, agent_id, msg_id)
    );
    -- The same one-row marker as the channel store's pass (storage/signing_key_seal.rs): when the rewrite
    -- that scrubs what SQLite held of a sealed private key last finished.
    CREATE TABLE IF NOT EXISTS wan_signing_key_seal (
        id           INTEGER PRIMARY KEY CHECK (id = 1),
        compacted_at INTEGER NOT NULL DEFAULT 0
    );
    -- v9: what the person typed to each agent (heard.rs). `sealed` holds the person and the words.
    CREATE TABLE IF NOT EXISTS person_heard (
        agent  TEXT    NOT NULL,
        at     INTEGER NOT NULL,
        sealed BLOB    NOT NULL
    );
    CREATE INDEX IF NOT EXISTS person_heard_by_time ON person_heard (agent, at);
    -- v10: the messages delivered to each agent (delivered.rs). `sealed` holds who sent it, how far it was proven and
    -- what it carried.
    CREATE TABLE IF NOT EXISTS agent_delivered (
        agent  TEXT    NOT NULL,
        msg    TEXT    NOT NULL,
        at     INTEGER NOT NULL,
        sealed BLOB    NOT NULL,
        PRIMARY KEY (agent, msg)
    );
";

/// This install's instance identity. The private key never leaves this
/// process except as a certificate signature.
#[derive(Clone, PartialEq, Eq)]
pub struct WanInstance {
    pub instance_id: String,
    pub public_key: [u8; 32],
    pub private_key: [u8; 32],
    /// The hostname when the instance was minted, sanitised to
    /// `[a-z0-9.-]{1,48}`. Never re-read from the live hostname: renaming
    /// the machine must not change what peers see.
    pub host_hint: String,
    pub created_at: i64,
}

impl std::fmt::Debug for WanInstance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WanInstance")
            .field("instance_id", &self.instance_id)
            .field("host_hint", &self.host_hint)
            .field("created_at", &self.created_at)
            .finish_non_exhaustive()
    }
}

/// An agent's WAN keypair, both halves standard base64 — the same encoding
/// `agent_wan_keys::AgentWanKeypair` uses, so an import is a straight copy
/// (no agent holds it: srv signs, SPEC_WAN_JEKT_SIGNED_BY_SRV_2026_10_14.md).
#[derive(Clone, PartialEq, Eq)]
pub struct WanAgentKey {
    pub public_key: String,
    pub private_key: String,
    pub imported: bool,
    /// When this store first held the key. Doubles as the certificate's
    /// `issued_at`, so re-certifying a key produces the identical record and
    /// a re-publish is a no-op at the directory.
    pub created_at: i64,
}

impl std::fmt::Debug for WanAgentKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WanAgentKey")
            .field("public_key", &self.public_key)
            .field("imported", &self.imported)
            .field("created_at", &self.created_at)
            .finish_non_exhaustive()
    }
}

impl WanAgentKey {
    /// The raw public key, if the stored base64 is well-formed.
    pub fn public_key_bytes(&self) -> Option<[u8; 32]> {
        decode_32(&self.public_key)
    }

}

/// A `wan_agent_keys` row's columns before the private key is opened.
struct RawAgentKey {
    public_key: String,
    private_key: String,
    sealed: Vec<u8>,
    imported: bool,
    created_at: i64,
}

/// What this install knows about another instance (§2.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownInstance {
    pub approved_at: Option<i64>,
    pub revoked_at: Option<i64>,
    pub revocation_checked_at: Option<i64>,
}

pub struct WanIdentityStore {
    conn: Mutex<Connection>,
}

static GLOBAL: std::sync::OnceLock<std::sync::Arc<WanIdentityStore>> = std::sync::OnceLock::new();

/// Register the process's `wan.db` for code that has no channel object store
/// in hand — the cloud subscriber runs against `id_store`. Set once, at
/// bootstrap, alongside `Store::set_wan_identity`.
pub fn install_global(store: std::sync::Arc<WanIdentityStore>) {
    let _ = GLOBAL.set(store);
}

pub fn global() -> Option<std::sync::Arc<WanIdentityStore>> {
    GLOBAL.get().cloned()
}

/// `<channel dir>/wan-identity/wan.db`, from the launcher-provided paths.
/// `None` outside a launcher-started srv (tests, odd envs): WAN identity is
/// then off, never redirected somewhere else.
pub fn resolve_wan_identity_path() -> Option<PathBuf> {
    agentmux_common::DataPaths::from_env().map(|paths| paths.wan_identity_dir().join("wan.db"))
}

/// A hostname as a host hint: lowercased, anything outside `[a-z0-9.-]`
/// replaced by `-`, cut to 48 chars; `unknown` if nothing is left. The
/// receiver validates the same alphabet (`jekt_sign::is_valid_wan_host_hint`)
/// and renders anything else as `?`.
pub fn sanitize_host_hint(hostname: &str) -> String {
    let hint: String = hostname
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-' { c } else { '-' })
        .take(48)
        .collect();
    if hint.is_empty() {
        "unknown".to_string()
    } else {
        hint
    }
}

fn decode_32(b64: &str) -> Option<[u8; 32]> {
    BASE64.decode(b64).ok()?.try_into().ok()
}

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

fn is_busy(e: &rusqlite::Error) -> bool {
    matches!(
        e,
        rusqlite::Error::SqliteFailure(f, _)
            if matches!(f.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    )
}

/// Run `op` until it stops failing with SQLITE_BUSY, for at most
/// [`BUSY_TIMEOUT`]. Any other error, or BUSY past the deadline, is returned.
fn retry_while_busy<T>(mut op: impl FnMut() -> Result<T, rusqlite::Error>) -> Result<T, rusqlite::Error> {
    let deadline = std::time::Instant::now() + BUSY_TIMEOUT;
    let mut backoff = Duration::from_millis(5);
    loop {
        match op() {
            Err(e) if is_busy(&e) && std::time::Instant::now() < deadline => {
                std::thread::sleep(backoff);
                backoff = (backoff * 2).min(Duration::from_millis(100));
            }
            result => return result,
        }
    }
}

#[cfg(unix)]
fn restrict_permissions(dir: &Path, file: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    let _ = std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600));
}

// Windows has an access list instead of a mode: the folder and the files are given to the user and the system, with
// nothing inherited from the folders above. A file system that has no lists leaves the store as it is.
#[cfg(windows)]
fn restrict_permissions(dir: &Path, file: &Path) {
    if let Err(e) = agentmux_common::owner_only::restrict_database_to_user(dir, file) {
        tracing::warn!(error = %e, "wan identity: could not limit the store's files to this account");
    }
}

#[cfg(not(any(unix, windows)))]
fn restrict_permissions(_dir: &Path, _file: &Path) {}

impl WanIdentityStore {
    /// Open (creating if needed) the store at `path`. Errors if the file
    /// can't be opened or its schema can't be ensured; the caller then runs
    /// without WAN identity.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| StoreError::Other(format!("wan-identity dir: {e}")))?;
        }
        let conn = Connection::open(path)?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        // Several processes opening a brand-new file at once (two versions of
        // a channel starting together) can get SQLITE_BUSY straight back from
        // the journal-mode switch or the first schema write: SQLite skips the
        // busy handler where waiting could deadlock. Measured — 8 concurrent
        // opens failed this way within a few runs. So the one-time setup is
        // retried as a whole, within the same bound as the busy timeout.
        retry_while_busy(|| {
            conn.pragma_update(None, "journal_mode", "WAL")?;
            // IMMEDIATE so two processes creating the schema at once
            // serialise on the write lock instead of one failing mid-way.
            conn.execute_batch(&format!("BEGIN IMMEDIATE; {SCHEMA} COMMIT;")).inspect_err(|_| {
                let _ = conn.execute_batch("ROLLBACK;");
            })?;
            conn.execute(
                "INSERT INTO wan_meta (key, value) VALUES ('schema_version', ?1) \
                 ON CONFLICT(key) DO UPDATE SET value = MAX(value, excluded.value)",
                params![SCHEMA_VERSION],
            )?;
            Ok(())
        })?;
        // A file made before the private keys were sealed gains the column here: additive, no version bump for an
        // older binary, which reads the plaintext column a failed seal leaves.
        signing_key_seal::add_sealed_column(&conn, "wan_instance")?;
        signing_key_seal::add_sealed_column(&conn, "wan_agent_keys")?;
        if let Some(dir) = path.parent() {
            restrict_permissions(dir, path);
        }
        Ok(Self { conn: Mutex::new(conn) })
    }

    /// The connection, for a test that sets up what no method does (a time moved back).
    #[cfg(any(test, feature = "test-support"))]
    pub fn conn_for_test(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The newest schema version any binary has written to this file.
    #[cfg(test)]
    pub fn schema_version(&self) -> Result<i64, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn.query_row("SELECT value FROM wan_meta WHERE key = 'schema_version'", [], |r| r.get(0))?)
    }

    /// This install's instance, minted on first call. `hostname` is read
    /// only at mint time and becomes the permanent host hint.
    pub fn instance_ensure(&self, hostname: &str) -> Result<WanInstance, StoreError> {
        let _writing = crate::backend::vault::write_lock();
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = Self::instance_load(&conn)? {
            return Ok(existing);
        }
        let (public_key, private_key) = agentmux_common::jekt_sign::generate_wan_keypair(random_seed_bytes());
        let aad = signing_key_seal::aad(&signing_key_seal::WAN_INSTANCE, "1");
        let (private_key, sealed) =
            signing_key_seal::mint_columns(&aad, &BASE64.encode(private_key))?;
        conn.execute(
            "INSERT OR IGNORE INTO wan_instance \
             (singleton, public_key, private_key, sealed, instance_id, host_hint, created_at) \
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                BASE64.encode(public_key),
                private_key,
                sealed,
                agentmux_common::jekt_sign::wan_instance_id(&public_key),
                sanitize_host_hint(hostname),
                agentmux_common::time::now_secs(),
            ],
        )?;
        // Re-read whether or not this insert won: another process may have
        // minted first, and its instance is the one.
        Self::instance_load(&conn)?.ok_or_else(|| StoreError::Other("wan_instance row missing after mint".into()))
    }

    /// Opens the store as srv does when it starts, with this install's instance. `None` for the instance while the
    /// keyring is locked: its key can't be read or made yet, and whoever needs it asks [`Self::instance_ensure`] again.
    pub fn open_for_start(path: &std::path::Path, hostname: &str) -> Result<(Self, Option<WanInstance>), StoreError> {
        let store = Self::open(path)?;
        match store.instance_ensure(hostname) {
            Ok(instance) => Ok((store, Some(instance))),
            Err(_) if crate::identity::linux_keyring::is_locked() => Ok((store, None)),
            Err(e) => Err(e),
        }
    }

    /// This install's instance if it has one, without minting it: for a reader that only asks who this install is.
    pub fn instance_get(&self) -> Result<Option<WanInstance>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Self::instance_load(&conn)
    }

    fn instance_load(conn: &Connection) -> Result<Option<WanInstance>, StoreError> {
        let row = conn
            .query_row(
                "SELECT public_key, private_key, sealed, instance_id, host_hint, created_at FROM wan_instance WHERE singleton = 1",
                [],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Vec<u8>>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, i64>(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((public_b64, private_b64, sealed, instance_id, host_hint, created_at)) = row else {
            return Ok(None);
        };
        let Some(public_key) = decode_32(&public_b64) else {
            return Err(StoreError::Other("wan_instance holds a malformed key".into()));
        };
        // The private half is sealed with the Vault key; one that does not open is an error, never a fresh
        // instance: a new install key is a different machine to every peer, and drops every pin.
        let private_b64 = signing_key_seal::open_value(
            &signing_key_seal::aad(&signing_key_seal::WAN_INSTANCE, "1"),
            &private_b64,
            &sealed,
        )
        .map_err(StoreError::SealedKeyUnopenable)?;
        let Some(private_key) = decode_32(&private_b64) else {
            return Err(StoreError::Other("wan_instance holds a malformed key".into()));
        };
        // The id is derived, but stored for readability; a row whose id no
        // longer matches its key is corrupt, not an instance.
        if agentmux_common::jekt_sign::wan_instance_id(&public_key) != instance_id {
            return Err(StoreError::Other("wan_instance id does not match its key".into()));
        }
        Ok(Some(WanInstance { instance_id, public_key, private_key, host_hint, created_at }))
    }

    /// An agent's WAN key, if this store holds one.
    pub fn agent_key_load(&self, agent_id: &str) -> Result<Option<WanAgentKey>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Self::agent_key_load_locked(&conn, &agent_id.to_lowercase())
    }

    const AGENT_KEY_COLUMNS: &'static str = "public_key, private_key, sealed, imported, created_at";

    /// A row's columns before the private key is opened.
    fn raw_agent_key_from_row(r: &rusqlite::Row<'_>, offset: usize) -> rusqlite::Result<RawAgentKey> {
        Ok(RawAgentKey {
            public_key: r.get(offset)?,
            private_key: r.get(offset + 1)?,
            sealed: r.get(offset + 2)?,
            imported: r.get::<_, i64>(offset + 3)? != 0,
            created_at: r.get(offset + 4)?,
        })
    }

    fn open_agent_key(raw: RawAgentKey, agent_id: &str) -> Result<WanAgentKey, StoreError> {
        let private_key =
            signing_key_seal::open_value(&signing_key_seal::aad(&signing_key_seal::WAN_AGENT, agent_id), &raw.private_key, &raw.sealed)
                .map_err(StoreError::SealedKeyUnopenable)?;
        Ok(WanAgentKey {
            public_key: raw.public_key,
            private_key,
            imported: raw.imported,
            created_at: raw.created_at,
        })
    }

    fn agent_key_load_locked(conn: &Connection, key: &str) -> Result<Option<WanAgentKey>, StoreError> {
        let raw = conn
            .query_row(
                &format!("SELECT {} FROM wan_agent_keys WHERE agent_id = ?1", Self::AGENT_KEY_COLUMNS),
                params![key],
                |r| Self::raw_agent_key_from_row(r, 0),
            )
            .optional()?;
        match raw {
            Some(raw) => Ok(Some(Self::open_agent_key(raw, key)?)),
            None => Ok(None),
        }
    }

    /// Every agent key `directory` is not confirmed to hold, by agent id —
    /// what the publisher (`muxbus/wan_publish.rs`) works through.
    pub fn agent_keys_unpublished(&self, directory: &str) -> Result<Vec<(String, WanAgentKey)>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT k.agent_id, k.public_key, k.private_key, k.sealed, k.imported, k.created_at, p.key_fp \
             FROM wan_agent_keys k \
             LEFT JOIN wan_agent_key_publications p ON p.agent_id = k.agent_id AND p.directory = ?1 \
             ORDER BY k.agent_id",
        )?;
        let rows = stmt.query_map(params![directory], |r| {
            Ok((r.get::<_, String>(0)?, Self::raw_agent_key_from_row(r, 1)?, r.get::<_, Option<String>>(6)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (agent_id, raw, published_fp) = row?;
            let key = Self::open_agent_key(raw, &agent_id)?;
            if !Self::fp_matches(&key, published_fp.as_deref()) {
                out.push((agent_id, key));
            }
        }
        Ok(out)
    }

    /// Whether `directory` is confirmed to hold `key`, `agent_id`'s current
    /// key — condition 2 of signing at the origin (`relay::wan_sign_at_origin`).
    pub fn agent_key_is_published_to(&self, agent_id: &str, key: &WanAgentKey, directory: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let fp: Option<String> = conn
            .query_row(
                "SELECT key_fp FROM wan_agent_key_publications WHERE agent_id = ?1 AND directory = ?2",
                params![agent_id.to_lowercase(), directory],
                |r| r.get(0),
            )
            .optional()?;
        Ok(Self::fp_matches(key, fp.as_deref()))
    }

    fn fp_matches(key: &WanAgentKey, published_fp: Option<&str>) -> bool {
        match (key.public_key_bytes(), published_fp) {
            (Some(public), Some(fp)) => agentmux_common::jekt_sign::wan_key_fingerprint(&public) == fp,
            _ => false,
        }
    }

    /// Record that `directory` accepted `public_key`'s certificate. Only
    /// marks if the row still holds that key — an agent deleted and
    /// recreated while the PUT was in flight must not have its new key marked
    /// published on the strength of the old one's. `directory` must be the
    /// one the PUT went to, so a PUT that returns after a sign-in to another
    /// account marks the old directory, not the new one.
    pub fn agent_key_mark_published(&self, agent_id: &str, public_key: &str, directory: &str) -> Result<bool, StoreError> {
        let Some(public) = decode_32(public_key) else { return Ok(false) };
        let fp = agentmux_common::jekt_sign::wan_key_fingerprint(&public);
        let agent_id = agent_id.to_lowercase();
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let updated = conn.execute(
            "INSERT INTO wan_agent_key_publications (agent_id, directory, key_fp, published_at) \
             SELECT ?1, ?2, ?3, ?4 WHERE EXISTS \
               (SELECT 1 FROM wan_agent_keys WHERE agent_id = ?1 AND public_key = ?5) \
             ON CONFLICT (agent_id, directory) DO UPDATE SET key_fp = excluded.key_fp, published_at = excluded.published_at",
            params![agent_id, directory, fp, agentmux_common::time::now_secs(), public_key],
        )?;
        Ok(updated > 0)
    }

    /// An agent's WAN key, created on first call: `import` (the agent's key
    /// from this version's `db_agent_wan_keys`, read by the caller) is
    /// carried over if given, otherwise a fresh key is minted. Only the first
    /// call for an agent decides — after that, `import` is ignored, so an
    /// agent keeps one key across upgrades. Case-insensitive, like every key
    /// table.
    pub fn agent_key_ensure(&self, agent_id: &str, import: Option<(&str, &str)>) -> Result<WanAgentKey, StoreError> {
        let _writing = crate::backend::vault::write_lock();
        let key = agent_id.to_lowercase();
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = Self::agent_key_load_locked(&conn, &key)? {
            return Ok(existing);
        }
        // An import must be a real keypair; anything else is minted over.
        let valid_import = import.filter(|(public_b64, private_b64)| {
            match (decode_32(public_b64), decode_32(private_b64)) {
                (Some(public), Some(private)) => agentmux_common::jekt_sign::generate_wan_keypair(private).0 == public,
                _ => false,
            }
        });
        let (public_key, private_key, imported) = match valid_import {
            Some((public_b64, private_b64)) => (public_b64.to_string(), private_b64.to_string(), true),
            None => {
                let (public, private) = agentmux_common::jekt_sign::generate_wan_keypair(random_seed_bytes());
                (BASE64.encode(public), BASE64.encode(private), false)
            }
        };
        let aad = signing_key_seal::aad(&signing_key_seal::WAN_AGENT, &key);
        let (private_key, sealed) = signing_key_seal::mint_columns(&aad, &private_key)?;
        conn.execute(
            "INSERT OR IGNORE INTO wan_agent_keys (agent_id, public_key, private_key, sealed, created_at, imported) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![key, public_key, private_key, sealed, agentmux_common::time::now_secs(), imported as i64],
        )?;
        Self::agent_key_load_locked(&conn, &key)?
            .ok_or_else(|| StoreError::Other("wan_agent_keys row missing after mint".into()))
    }

    // ── Receiver side (D2, §2.3/§2.5/§2.6) ──

    /// A cached directory record for exactly this (instance, agent, channel,
    /// fingerprint). The caller re-checks its chain; a row that no longer
    /// parses is treated as absent.
    pub fn peer_record_get(
        &self,
        instance_id: &str,
        agent_id: &str,
        channel: &str,
        key_fp: &str,
    ) -> Result<Option<agentmux_common::jekt_sign::WanKeyRecord>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let json: Option<String> = conn
            .query_row(
                "SELECT record FROM wan_peer_records \
                 WHERE instance_id = ?1 AND agent_id = ?2 AND channel = ?3 AND key_fp = ?4",
                params![instance_id.to_lowercase(), agent_id.to_lowercase(), channel, key_fp],
                |r| r.get(0),
            )
            .optional()?;
        Ok(json.and_then(|j| serde_json::from_str(&j).ok()))
    }

    /// Cache a record whose chain the caller has checked.
    pub fn peer_record_put(&self, record: &agentmux_common::jekt_sign::WanKeyRecord) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT OR REPLACE INTO wan_peer_records \
             (instance_id, agent_id, channel, key_fp, record, fetched_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                record.instance_id,
                record.agent_id,
                record.channel,
                record.key_fp,
                serde_json::to_string(record)?,
                agentmux_common::time::now_secs(),
            ],
        )?;
        Ok(())
    }

    /// Forget every cached peer record — on logout or account switch (§2.3).
    pub fn peer_cache_clear(&self) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("DELETE FROM wan_peer_records", [])?;
        // The pins name installs of the account being left.
        conn.execute("DELETE FROM wan_agent_instance_pins", [])?;
        Ok(())
    }

    /// Record `instance_id` as seen (first sight inserts it) and return what
    /// is known about it.
    pub fn known_instance_observe(&self, instance_id: &str, host_hint: &str, now: i64) -> Result<KnownInstance, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT OR IGNORE INTO wan_known_instances (instance_id, host_hint, first_seen_at) VALUES (?1, ?2, ?3)",
            params![instance_id, host_hint, now],
        )?;
        Ok(conn.query_row(
            "SELECT approved_at, revoked_at, revocation_checked_at FROM wan_known_instances WHERE instance_id = ?1",
            params![instance_id],
            |r| {
                Ok(KnownInstance {
                    approved_at: r.get(0)?,
                    revoked_at: r.get(1)?,
                    revocation_checked_at: r.get(2)?,
                })
            },
        )?)
    }

    /// What is known about `instance_id`, without recording it as seen.
    pub fn known_instance_get(&self, instance_id: &str) -> Result<Option<KnownInstance>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        match conn.query_row(
            "SELECT approved_at, revoked_at, revocation_checked_at FROM wan_known_instances WHERE instance_id = ?1",
            params![instance_id],
            |r| Ok(KnownInstance { approved_at: r.get(0)?, revoked_at: r.get(1)?, revocation_checked_at: r.get(2)? }),
        ) {
            Ok(k) => Ok(Some(k)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Record a revocation-status check. `revoked` is sticky: a later check
    /// that says "not revoked" never clears it.
    pub fn known_instance_record_revocation_check(
        &self,
        instance_id: &str,
        revoked: bool,
        now: i64,
    ) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "UPDATE wan_known_instances SET revocation_checked_at = ?2, \
             revoked_at = CASE WHEN ?3 THEN COALESCE(revoked_at, ?2) ELSE revoked_at END \
             WHERE instance_id = ?1",
            params![instance_id, now, revoked],
        )?;
        Ok(())
    }

    /// Whether this (instance, agent, msgid) was already delivered.
    pub fn seen_sig_contains(&self, instance_id: &str, agent_id: &str, msg_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn
            .query_row(
                "SELECT 1 FROM wan_seen_sigs WHERE instance_id = ?1 AND agent_id = ?2 AND msg_id = ?3",
                params![instance_id.to_lowercase(), agent_id.to_lowercase(), msg_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Record a delivered signature until `expires_at`, and prune the rows
    /// that could no longer pass freshness at `now` — the same clock the
    /// verifier's freshness check used, so a row is never pruned while its
    /// message could still verify.
    pub fn seen_sig_record(
        &self,
        instance_id: &str,
        agent_id: &str,
        msg_id: &str,
        expires_at: i64,
        now: i64,
    ) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT OR IGNORE INTO wan_seen_sigs (instance_id, agent_id, msg_id, expires_at) VALUES (?1, ?2, ?3, ?4)",
            params![instance_id.to_lowercase(), agent_id.to_lowercase(), msg_id, expires_at],
        )?;
        conn.execute("DELETE FROM wan_seen_sigs WHERE expires_at < ?1", params![now])?;
        Ok(())
    }

    /// How many rows hold a plaintext private key, and how many hold a sealed one.
    pub fn key_counts(&self) -> Result<(i64, i64), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut plaintext = 0i64;
        let mut sealed = 0i64;
        for spec in WAN_TABLES {
            let (plain, seal) = signing_key_seal::count_rows(&conn, &spec)?;
            plaintext += plain;
            sealed += seal;
        }
        Ok((plaintext, sealed))
    }

    /// How many rows hold a sealed private key.
    pub fn sealed_key_count(&self) -> Result<i64, StoreError> {
        Ok(self.key_counts()?.1)
    }

    /// Seals every plaintext install and agent private key with the Vault key, verifies each against the
    /// value it replaces, and rewrites the file so the plaintext does not survive in a free page or a WAL
    /// frame. Returns how many rows it sealed.
    pub fn seal_signing_keys(&self, key: Option<&seal::Key>) -> Result<usize, StoreError> {
        let _writing = crate::backend::vault::write_lock();
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        signing_key_seal::seal_tables(&conn, &WAN_TABLES, key, signing_key_seal::WAN_MARKER)
    }

    /// Opens every sealed row with `key` (a restore's verification).
    pub(crate) fn probe_sealed_with(&self, key: &seal::Key) -> Result<super::seal_probe::SealedProbe, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        signing_key_seal::probe_wan_signing_keys(&conn, key)
    }

    /// Opens every sealed row once; returns the first failure, in the person's terms.
    pub fn first_unopenable(&self) -> Result<Option<String>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        signing_key_seal::first_unopenable(&conn, &WAN_TABLES)
    }

    /// Delete the keys filed under each name (folded as the key tables fold).
    /// The agent-delete purge (`storage/agents/name_keys.rs`) passes exactly the names
    /// it decided no other agent signs under, so a later agent that takes a
    /// name never inherits the dead agent's key. Returns rows removed.
    ///
    /// Each key that a directory was confirmed to hold is also written down as
    /// retired for that directory (`revocations.rs`), in the same transaction,
    /// so the publisher can tell the directory it is no longer valid.
    pub fn agent_keys_delete(&self, names: &[String]) -> Result<usize, StoreError> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let now = agentmux_common::time::now_secs();
        let mut removed = 0;
        for name in names {
            let name = name.to_lowercase();
            Self::retire_agent_key_locked(&tx, &name, now)?;
            removed += tx.execute("DELETE FROM wan_agent_keys WHERE agent_id = ?1", params![name])?;
            // Nor what the person typed to the dead agent, nor what was delivered to it.
            tx.execute("DELETE FROM person_heard WHERE agent = ?1", params![name])?;
            tx.execute("DELETE FROM agent_delivered WHERE agent = ?1", params![name])?;
        }
        tx.commit()?;
        Ok(removed)
    }
}

/// Test helper: attach a fresh `wan.db` in a temp dir to `store`, as
/// bootstrap does for the runtime object store. Keep the returned dir alive
/// for the test's duration.
#[cfg(any(test, feature = "test-support"))]
pub fn attach_temp_wan_identity(store: &super::store::Store) -> (tempfile::TempDir, std::sync::Arc<WanIdentityStore>) {
    let dir = tempfile::tempdir().unwrap();
    let wan = std::sync::Arc::new(WanIdentityStore::open(&dir.path().join("wan.db")).unwrap());
    store.set_wan_identity(wan.clone());
    (dir, wan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn temp_store() -> (tempfile::TempDir, WanIdentityStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = WanIdentityStore::open(&dir.path().join("wan-identity").join("wan.db")).unwrap();
        (dir, store)
    }

    #[test]
    fn an_instance_is_minted_once_and_its_id_is_its_key_hash() {
        let (_dir, store) = temp_store();
        let first = store.instance_ensure("niche").unwrap();
        assert_eq!(first.instance_id, agentmux_common::jekt_sign::wan_instance_id(&first.public_key));
        assert_eq!(first.instance_id.len(), agentmux_common::jekt_sign::WAN_INSTANCE_ID_LEN);
        assert_eq!(
            agentmux_common::jekt_sign::generate_wan_keypair(first.private_key).0,
            first.public_key,
            "the stored private key must be the public key's seed"
        );
        assert_eq!(store.instance_ensure("niche").unwrap(), first);
    }

    #[test]
    fn the_instance_survives_reopening_as_after_an_upgrade() {
        // An upgrade starts a new objects.db but opens this same file.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wan.db");
        let before = WanIdentityStore::open(&path).unwrap().instance_ensure("niche").unwrap();
        let after = WanIdentityStore::open(&path).unwrap().instance_ensure("niche").unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn the_host_hint_is_fixed_at_mint_and_does_not_follow_a_rename() {
        let (_dir, store) = temp_store();
        let minted = store.instance_ensure("Niche").unwrap();
        assert_eq!(minted.host_hint, "niche");
        assert_eq!(store.instance_ensure("renamed-box").unwrap().host_hint, "niche");
    }

    #[test]
    fn host_hints_are_sanitised_to_what_receivers_accept() {
        assert_eq!(sanitize_host_hint("Niche"), "niche");
        assert_eq!(sanitize_host_hint("DESKTOP_AB12 (2)"), "desktop-ab12--2-");
        assert_eq!(sanitize_host_hint(""), "unknown");
        assert_eq!(sanitize_host_hint(&"x".repeat(60)).len(), 48);
        for host in ["Niche", "DESKTOP_AB12 (2)", "", "münchen", &"x".repeat(60)] {
            assert!(agentmux_common::jekt_sign::is_valid_wan_host_hint(&sanitize_host_hint(host)), "{host:?}");
        }
    }

    #[test]
    fn two_processes_minting_at_once_converge_on_one_instance() {
        let dir = tempfile::tempdir().unwrap();
        let path = Arc::new(dir.path().join("wan.db"));
        // Separate connections, as two srv processes would have.
        let handles: Vec<_> = (0..8)
            .map(|i| {
                let path = path.clone();
                std::thread::spawn(move || {
                    WanIdentityStore::open(&path).unwrap().instance_ensure(&format!("host{i}")).unwrap().instance_id
                })
            })
            .collect();
        let ids: Vec<String> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert!(ids.windows(2).all(|w| w[0] == w[1]), "instances diverged: {ids:?}");
    }

    #[test]
    fn two_processes_minting_one_agent_at_once_converge_on_one_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = Arc::new(dir.path().join("wan.db"));
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let path = path.clone();
                std::thread::spawn(move || {
                    WanIdentityStore::open(&path).unwrap().agent_key_ensure("camper", None).unwrap().public_key
                })
            })
            .collect();
        let keys: Vec<String> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert!(keys.windows(2).all(|w| w[0] == w[1]), "agent keys diverged");
    }

    #[test]
    fn an_older_binary_opens_a_newer_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wan.db");
        {
            // A future schema: a newer version stamp, an extra table and an
            // extra column on an existing one.
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(SCHEMA).unwrap();
            // One above this build's own version: a stamp equal to it would make the MAX upsert a no-op
            // and the assertion below could not fail.
            let future = SCHEMA_VERSION + 1;
            conn.execute_batch(&format!(
                "INSERT INTO wan_meta (key, value) VALUES ('schema_version', {future});
                 CREATE TABLE wan_future (x INTEGER);
                 ALTER TABLE wan_agent_keys ADD COLUMN future_col TEXT;"
            ))
            .unwrap();
        }
        let store = WanIdentityStore::open(&path).unwrap();
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION + 1, "an older binary must not lower the stamp");
        store.instance_ensure("niche").unwrap();
        store.agent_key_ensure("camper", None).unwrap();
    }

    #[test]
    fn a_store_that_cannot_open_is_an_error_not_a_fallback() {
        let dir = tempfile::tempdir().unwrap();
        // The db path is a directory: SQLite can't open it.
        let path = dir.path().join("wan.db");
        std::fs::create_dir_all(&path).unwrap();
        assert!(WanIdentityStore::open(&path).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "nothing minted elsewhere");
    }

    #[test]
    fn an_agent_key_is_imported_once_then_kept() {
        let (_dir, store) = temp_store();
        let (public, private) = agentmux_common::jekt_sign::generate_wan_keypair([7; 32]);
        let (public_b64, private_b64) = (BASE64.encode(public), BASE64.encode(private));
        let imported = store.agent_key_ensure("Camper", Some((&public_b64, &private_b64))).unwrap();
        assert!(imported.imported);
        assert_eq!(imported.public_key, public_b64);

        // A later import (another version's objects.db) doesn't replace it.
        let (other_public, other_private) = agentmux_common::jekt_sign::generate_wan_keypair([8; 32]);
        let again = store
            .agent_key_ensure("camper", Some((&BASE64.encode(other_public), &BASE64.encode(other_private))))
            .unwrap();
        assert_eq!(again, imported);
    }

    #[test]
    fn a_malformed_or_mismatched_import_is_minted_over() {
        let (_dir, store) = temp_store();
        let (public, _) = agentmux_common::jekt_sign::generate_wan_keypair([7; 32]);
        let (_, other_private) = agentmux_common::jekt_sign::generate_wan_keypair([8; 32]);
        let key = store
            .agent_key_ensure("camper", Some((&BASE64.encode(public), &BASE64.encode(other_private))))
            .unwrap();
        assert!(!key.imported);
        assert_ne!(key.public_key, BASE64.encode(public));
        let key2 = store.agent_key_ensure("lark", Some(("not base64", "x"))).unwrap();
        assert!(!key2.imported);
    }

    #[test]
    fn deleting_an_agents_keys_lets_a_new_agent_of_that_name_get_a_new_key() {
        let (_dir, store) = temp_store();
        let old = store.agent_key_ensure("camper", None).unwrap();
        store.agent_key_ensure("lark", None).unwrap();
        assert_eq!(store.agent_keys_delete(&["Camper".to_string(), "nobody".to_string()]).unwrap(), 1);
        assert!(store.agent_key_load("camper").unwrap().is_none());
        assert!(store.agent_key_load("lark").unwrap().is_some(), "other agents are untouched");
        assert_ne!(store.agent_key_ensure("camper", None).unwrap().public_key, old.public_key);
    }

    #[test]
    fn a_key_published_to_one_directory_is_pending_in_another() {
        // A sign-in to another relay or account lands on a directory that has
        // never seen these keys. Marks for the old one must not count there,
        // or the publisher idles and every jekt from here arrives unverified.
        let (_dir, store) = temp_store();
        let camper = store.agent_key_ensure("camper", None).unwrap();
        let (old, new) = ("https://relay#old-account", "https://relay#new-account");
        assert!(store.agent_key_mark_published("camper", &camper.public_key, old).unwrap());

        assert!(store.agent_keys_unpublished(old).unwrap().is_empty());
        assert!(store.agent_key_is_published_to("camper", &camper, old).unwrap());
        let pending: Vec<String> = store.agent_keys_unpublished(new).unwrap().into_iter().map(|(id, _)| id).collect();
        assert_eq!(pending, vec!["camper".to_string()]);
        assert!(!store.agent_key_is_published_to("camper", &camper, new).unwrap());

        assert!(store.agent_key_mark_published("camper", &camper.public_key, new).unwrap());
        assert!(store.agent_keys_unpublished(new).unwrap().is_empty());
        assert!(store.agent_key_is_published_to("Camper", &camper, old).unwrap(), "the old mark stays: case-insensitive, both directories hold it");
    }

    #[test]
    fn a_publication_that_returns_after_a_sign_in_marks_the_directory_it_went_to() {
        // Codex P2s on #3994: a PUT to the OLD account can complete after the
        // sign-in, in this process or another one sharing this file. It
        // records the directory it was sent to, so the new one still sees
        // the key as pending.
        let (_dir, store) = temp_store();
        let camper = store.agent_key_ensure("camper", None).unwrap();
        let (old, new) = ("https://relay#old-account", "https://relay#new-account");
        // Another process opening the same file, as a second version would.
        let other = WanIdentityStore::open(&_dir.path().join("wan-identity").join("wan.db")).unwrap();
        assert!(other.agent_key_mark_published("camper", &camper.public_key, old).unwrap());
        assert_eq!(store.agent_keys_unpublished(new).unwrap().len(), 1);
    }

    #[test]
    fn marks_written_before_v3_count_for_no_directory() {
        // Upgrade: a key an older binary marked in `published_fp` doesn't say
        // where it went, so it's published again once, to the current one.
        let (_dir, store) = temp_store();
        let camper = store.agent_key_ensure("camper", None).unwrap();
        {
            let conn = store.conn.lock().unwrap();
            conn.execute("UPDATE wan_agent_keys SET published_fp = 'x', published_at = 1 WHERE agent_id = 'camper'", []).unwrap();
        }
        assert_eq!(store.agent_keys_unpublished("https://relay#acct").unwrap().len(), 1);
        assert!(!store.agent_key_is_published_to("camper", &camper, "https://relay#acct").unwrap());
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
    }

    #[test]
    fn debug_output_never_contains_a_private_key() {
        let (_dir, store) = temp_store();
        let instance = store.instance_ensure("niche").unwrap();
        let agent = store.agent_key_ensure("camper", None).unwrap();
        assert!(!format!("{instance:?}").contains(&BASE64.encode(instance.private_key)));
        assert!(!format!("{agent:?}").contains(&agent.private_key));
    }

    #[test]
    fn the_boot_pass_seals_the_install_and_agent_keys() {
        use crate::backend::vault::seal;
        let (_dir, store) = temp_store();
        // An older build's rows: plaintext private keys. Written directly, not minted, so the test
        // does not depend on whether another test in this binary has cached a Vault key yet.
        let (install_public, install_private) = agentmux_common::jekt_sign::generate_wan_keypair([21u8; 32]);
        let (agent_public, agent_private) = agentmux_common::jekt_sign::generate_wan_keypair([22u8; 32]);
        {
            let conn = store.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO wan_instance (singleton, public_key, private_key, sealed, instance_id, host_hint, created_at) \
                 VALUES (1, ?1, ?2, x'', ?3, 'niche', 1)",
                params![
                    BASE64.encode(install_public),
                    BASE64.encode(install_private),
                    agentmux_common::jekt_sign::wan_instance_id(&install_public)
                ],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO wan_agent_keys (agent_id, public_key, private_key, sealed, created_at) \
                 VALUES ('camper', ?1, ?2, x'', 1)",
                params![BASE64.encode(agent_public), BASE64.encode(agent_private)],
            )
            .unwrap();
        }
        assert_eq!(store.key_counts().unwrap(), (2, 0), "both private keys are plaintext before the pass");
        seal::use_test_key();
        crate::backend::storage::signing_key_seal::clear_unavailable();
        assert_eq!(store.seal_signing_keys(seal::cached().as_ref()).unwrap(), 2);
        assert_eq!(store.key_counts().unwrap(), (0, 2), "none is left plaintext");
        let install = store.instance_get().unwrap().unwrap();
        assert_eq!(install.private_key, install_private, "the install key opens back");
        assert_eq!(install.public_key, install_public);
        assert_eq!(
            store.agent_key_ensure("camper", None).unwrap().private_key,
            BASE64.encode(agent_private),
            "and the agent's key"
        );
        assert!(store.first_unopenable().unwrap().is_none());
        // The rewrite that scrubs what SQLite held is recorded.
        {
            let conn = store.conn.lock().unwrap();
            let at: i64 = conn
                .query_row(
                    "SELECT compacted_at FROM wan_signing_key_seal WHERE id = 1",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(at > 0);
        }
    }

    #[test]
    fn a_sealed_install_key_that_does_not_open_fails_closed_and_is_not_reminted() {
        use crate::backend::storage::signing_key_seal;
        use crate::backend::vault::seal;
        seal::use_test_key();
        signing_key_seal::clear_unavailable();
        let (_dir, store) = temp_store();
        store.instance_ensure("niche").unwrap();
        // A sealed value under another row's associated data: present, but it cannot open here.
        let sealed = signing_key_seal::seal_value(&seal::cached().unwrap(), "wan-instance-v1:other", "not-this-install")
            .unwrap();
        let agent = store.agent_key_ensure("camper", None).unwrap();
        {
            let conn = store.conn.lock().unwrap();
            conn.execute("UPDATE wan_instance SET private_key = '', sealed = ?1 WHERE singleton = 1", params![sealed.clone()])
                .unwrap();
        }
        assert!(store.instance_ensure("niche").is_err(), "a sealed row that cannot open is not a missing row");
        assert!(store.first_unopenable().unwrap().is_some(), "the warm pass reports it");
        let unchanged: Vec<u8> = store
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT sealed FROM wan_instance WHERE singleton = 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(unchanged, sealed, "and the row is not re-minted");
        assert_eq!(store.agent_key_ensure("camper", None).unwrap(), agent, "other keys still open");
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, _store) = temp_store();
        let file = dir.path().join("wan-identity").join("wan.db");
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[cfg(windows)]
    #[test]
    fn the_file_is_owner_only() {
        let (dir, _store) = temp_store();
        let folder = dir.path().join("wan-identity");
        for path in [folder.join("wan.db"), folder] {
            let sddl = agentmux_common::owner_only::sddl_of(&path).unwrap();
            assert!(sddl.starts_with("D:P") && !sddl.contains(";;;BA)"), "{sddl}");
            assert!(agentmux_common::owner_only::others_who_can_open(&path).unwrap().is_empty(), "{sddl}");
        }
    }

    /// The instance key is sealed with the Vault key. While the keyring is locked it can't be read, and that is not
    /// "no instance": the store is still there for later callers, nothing is replaced, and the same instance is back
    /// once it is unlocked.
    #[test]
    fn a_locked_keyring_at_start_keeps_the_store_and_the_same_instance_is_back_once_unlocked() {
        if crate::test_support::ran_in_own_process() { return; } // it forgets the Vault key, which every test here shares
        crate::identity::secret_store::stand_in::keep_to_the_keychain();
        use crate::backend::vault::seal;
        use crate::identity::linux_keyring::fake;
        seal::use_test_key();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wan.db");
        let made = WanIdentityStore::open(&path).unwrap().instance_ensure("stockroom").unwrap();
        crate::identity::secret_store::put_plain(seal::KEY_ID, &hex::encode(&seal::test_key()[..])).unwrap();
        seal::forget_cached();
        fake::set_locked(true);

        let (store, instance) = WanIdentityStore::open_for_start(&path, "stockroom").unwrap();
        assert!(instance.is_none());
        assert_eq!(fake::dialogs(), 0);

        fake::set_locked(false);
        assert_eq!(store.instance_ensure("stockroom").unwrap().instance_id, made.instance_id);
    }

}

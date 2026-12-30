// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Sealing of the signing private keys srv keeps for this machine, with the Vault key
//! (`SPEC_SIGNING_KEYS_SEALED_AT_REST_2026_12_14.md`).
//!
//! The keys are the agent LAN keypairs (`db_agent_lan_keys`, and the UID-keyed
//! `db_agent_lan_keys_by_uid`), the jekt HMAC keys (`db_agent_jekt_keys`), the legacy WAN
//! keypairs (`db_agent_wan_keys`, `db_agent_wan_keys_by_uid`), the host's LAN key table
//! (`db_host_lan_keys`, in the identity store) and the WAN identity store's install and agent
//! keys (`wan.db`). Each private half is sealed into a `sealed` column with the Vault key, and
//! the associated data binds it to its table and row, so a value moved to another row does not
//! open. The public halves stay plaintext: pins are public keys.
//!
//! These keys cannot be re-derived. If the Vault key is gone, the LAN and WAN identity it sealed
//! is gone too, and a new one is a person-initiated reset, never a silent re-mint: every peer
//! pins the old key, and a fresh one would look like a different machine. So an unopenable
//! sealed row is fail-closed ([`unavailable`] says why, in the person's terms), and a plaintext
//! row (only an older build leaves one) is sealed at the next start that has the key. A mint never
//! writes plaintext: it uses the Vault key already read, loads the stored one, or makes one under
//! the Vault's own rule (an empty Vault, no sealed data), and refuses otherwise.
//!
//! The one-time pass per database seals every plaintext row, opens it back and compares it
//! before clearing the plaintext, and then rewrites the file (`secure_delete`, `VACUUM`, a
//! truncating WAL checkpoint) so the plaintext does not survive in a free page or a WAL frame.
//! A marker row records the rewrite so one that could not run is retried at the next start.

use std::sync::{Arc, Mutex, OnceLock};

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;

use crate::backend::vault::seal;

/// What the person can do when the Vault key cannot be read here. Said wherever a sealed signing
/// key refuses to open: the private key is what is missing, not an approval.
pub(super) const RESTORE: &str = "restore the Vault key from the keychain (on a headless host, from the backup of \
     the same build); a new Vault key is not made over sealed keys, because it could not open them, and a new LAN \
     or WAN identity is only made by an explicit reset, never silently";

/// One table of private keys, and what a sealed value is bound to.
#[derive(Clone, Copy)]
pub(super) struct KeyTable {
    /// The table, a constant (never input).
    pub table: &'static str,
    /// The row's key column: `agent_id`, `uid`, or `singleton`.
    pub id_column: &'static str,
    /// The column that held the private value before sealing; empty for a sealed row.
    pub secret_column: &'static str,
    /// The name this table's keys go by in the associated data.
    pub aad_prefix: &'static str,
}

pub(super) const LAN: KeyTable = KeyTable {
    table: "db_agent_lan_keys",
    id_column: "agent_id",
    secret_column: "private_key",
    aad_prefix: "lan",
};
pub(super) const LAN_UID: KeyTable = KeyTable {
    table: "db_agent_lan_keys_by_uid",
    id_column: "uid",
    secret_column: "private_key",
    aad_prefix: "lan-uid",
};
pub(super) const JEKT: KeyTable = KeyTable {
    table: "db_agent_jekt_keys",
    id_column: "agent_id",
    secret_column: "hmac_key",
    aad_prefix: "jekt",
};
pub(super) const WAN_LEGACY: KeyTable = KeyTable {
    table: "db_agent_wan_keys",
    id_column: "agent_id",
    secret_column: "private_key",
    aad_prefix: "wan-legacy",
};
pub(super) const WAN_UID: KeyTable = KeyTable {
    table: "db_agent_wan_keys_by_uid",
    id_column: "uid",
    secret_column: "private_key",
    aad_prefix: "wan-uid",
};
pub(super) const WAN_AGENT: KeyTable = KeyTable {
    table: "wan_agent_keys",
    id_column: "agent_id",
    secret_column: "private_key",
    aad_prefix: "wan-agent",
};
pub(super) const WAN_INSTANCE: KeyTable = KeyTable {
    table: "wan_instance",
    id_column: "singleton",
    secret_column: "private_key",
    aad_prefix: "wan-instance",
};

/// The channel object store's key tables, sealed in one pass and one rewrite.
pub(super) const OBJECT_TABLES: [KeyTable; 5] = [LAN, LAN_UID, JEKT, WAN_LEGACY, WAN_UID];
/// The WAN identity store's key tables.
pub(super) const WAN_TABLES: [KeyTable; 2] = [WAN_AGENT, WAN_INSTANCE];

/// The marker table of the channel object store's pass (one row, id 1).
pub(super) const OBJECT_MARKER: &str = "db_signing_key_seal";
/// The marker table of the host's LAN key table (one row, id 1).
pub(super) const HOST_MARKER: &str = "db_host_lan_key_seal";
/// The marker table of the WAN identity store (one row, id 1).
pub(super) const WAN_MARKER: &str = "wan_signing_key_seal";

/// Every sealed signing key that could not be opened this process, and why, in the person's terms.
/// Set at boot when the Vault key is missing or a sealed row does not open; every signing-key read
/// then refuses with it instead of touching the keychain again.
static UNAVAILABLE: Mutex<Option<String>> = Mutex::new(None);

/// The shared identity store (the Vault), attached once at boot. A new signing key needs the Vault
/// key, and only the identity store can say whether the Vault is empty (the one case in which a
/// missing key may be made). `None` in a test that never attaches it: a mint then needs a key that
/// is already cached.
static VAULT_STORE: OnceLock<Arc<Store>> = OnceLock::new();

/// Attach the identity store the Vault lives in, before any signing key can be minted.
pub fn attach_vault_store(store: Arc<Store>) {
    let _ = VAULT_STORE.set(store);
}

/// Why this process cannot read the sealed signing keys, if it cannot.
pub fn unavailable() -> Option<String> {
    UNAVAILABLE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub(super) fn note_unavailable(reason: &str) {
    let mut slot = UNAVAILABLE.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = Some(reason.to_string());
    }
}

#[cfg(any(test, feature = "test-support"))]
pub(super) fn clear_unavailable() {
    *UNAVAILABLE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Clears the process's refusal after a restore installed a key that opens every sealed key; the
/// caller re-verifies with [`Store::verify_signing_keys`] once the restored key is cached.
pub(crate) fn clear_for_restore() {
    *UNAVAILABLE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Opens every sealed key in `specs` with `key` (a restore's verification); a plain row passes.
pub(crate) fn probe_tables(conn: &rusqlite::Connection, specs: &[KeyTable], key: &seal::Key) -> Result<super::seal_probe::SealedProbe, StoreError> {
    let mut probe = super::seal_probe::SealedProbe::default();
    for spec in specs {
        if !super::seal_probe::table_exists(conn, spec.table)? || !super::seal_probe::column_exists(conn, spec.table, "sealed")? {
            continue;
        }
        let mut stmt = conn.prepare(&format!(
            "SELECT CAST({} AS TEXT), sealed FROM {} WHERE length(sealed) > 0",
            spec.id_column, spec.table
        ))?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)))?;
        for row in rows {
            let (id, sealed) = row?;
            if sealed.is_empty() {
                continue;
            }
            probe.checked += 1;
            if seal::open(key, &aad(spec, &id), &sealed).is_err() {
                probe.first_failure.get_or_insert_with(|| format!("a signing key ({})", spec.table));
            }
        }
    }
    Ok(probe)
}

/// Opens every sealed signing key in a channel object store with `key`.
pub(crate) fn probe_object_signing_keys(conn: &rusqlite::Connection, key: &seal::Key) -> Result<super::seal_probe::SealedProbe, StoreError> {
    probe_tables(conn, &OBJECT_TABLES, key)
}

/// Opens every sealed signing key in `wan.db` with `key`.
pub(crate) fn probe_wan_signing_keys(conn: &rusqlite::Connection, key: &seal::Key) -> Result<super::seal_probe::SealedProbe, StoreError> {
    probe_tables(conn, &WAN_TABLES, key)
}

/// What a sealed value is bound to: the table, its row id, and the format.
pub(super) fn aad(spec: &KeyTable, id: &str) -> String {
    format!("{}-v1:{id}", spec.aad_prefix)
}

fn secret_parts(value: &str) -> seal::Parts {
    seal::Parts(std::collections::BTreeMap::from([("value".to_string(), value.to_string())]))
}

/// Seals `value` as `id`'s private key in `spec`'s table.
pub(super) fn seal_value(key: &seal::Key, aad: &str, value: &str) -> Result<Vec<u8>, String> {
    seal::seal(key, aad, &secret_parts(value))
}

/// Whether a row's two secret columns are both empty, so it holds no key. A build older than sealing leaves one:
/// it reads the empty plaintext column of a sealed key as the key, and writes that over its own. Such a row is
/// read as absent, and a key written over it replaces it.
pub(super) fn holds_no_key(plain: &str, sealed: &[u8]) -> bool {
    plain.is_empty() && sealed.is_empty()
}

/// Opens a stored secret: a non-empty plaintext column wins (only a later write, such as one from an older
/// build running beside this one, leaves one beside a sealed value), else the sealed column. A sealed value
/// that does not open is an error, never "no key": a caller must not mint over it.
pub(super) fn open_value(aad: &str, plain: &str, sealed: &[u8]) -> Result<String, String> {
    if !plain.is_empty() {
        return Ok(plain.to_string());
    }
    if sealed.is_empty() {
        return Err(format!("the stored signing key for {aad} is empty"));
    }
    // A sealed key exists: no new Vault key may be made from here on, whatever this process could count at
    // startup (a WAN store that failed to attach before the boot pass still holds sealed keys).
    seal::note_sealed_data();
    if let Some(reason) = unavailable() {
        return Err(reason);
    }
    let key = match seal::cached() {
        Some(key) => key,
        // A locked keyring needs unlocking, not the key restored.
        None => seal::key(false).map_err(|e| if crate::identity::linux_keyring::is_locked() { e } else { format!("{e}; {RESTORE}") })?,
    };
    let parts = seal::open(&key, aad, sealed)?;
    parts
        .get("value")
        .map(str::to_string)
        .ok_or_else(|| format!("the sealed signing key for {aad} holds no key"))
}

/// Whether `sealed` opens with `key` back to exactly `value`. Used by the write and sealing paths, which
/// must not consult [`unavailable`]: a process that cannot open one old row can still seal a new one.
pub(super) fn opens_with_key(key: &seal::Key, aad: &str, sealed: &[u8], value: &str) -> bool {
    match seal::open(key, aad, sealed) {
        Ok(parts) => parts.get("value") == Some(value),
        Err(_) => false,
    }
}

/// The Vault key for a newly minted secret: the key already read this process, else the stored key;
/// when no key is stored yet, one is made under the Vault's own rule (the Vault has no entries and
/// no sealed data exists). A newly minted secret is never written in plaintext: when the key can be
/// neither read nor made, this is an error.
pub(super) fn key_for_mint() -> Result<seal::Key, StoreError> {
    #[cfg(any(test, feature = "test-support"))]
    {
        // A test has no Vault keychain: mint under the in-memory test key, so no test reads or writes
        // the machine's real keychain and none depends on a key another test cached.
        if let Some(key) = seal::cached() {
            return Ok(key);
        }
        seal::use_test_key();
        return seal::cached().ok_or_else(|| StoreError::Other("the test key is unavailable".to_string()));
    }
    #[cfg(not(any(test, feature = "test-support")))]
    {
        if let Some(key) = seal::cached() {
            return Ok(key);
        }
        // A locked Secret Service collection would make the keyring store unlock it, which can show a
        // dialog: the first agent of a fresh install must never be what does that. Reading the Locked
        // property does not prompt; it is unlocked with Unlock in the Vault, or by another program.
        if let Some(why) = crate::identity::linux_keyring::locked_keyring_error(
            crate::identity::secret_store::backend_name(),
            crate::identity::linux_keyring::secret_service_locked(),
        ) {
            tracing::warn!("{why}");
            // A locked keyring needs unlocking, not the key restored.
            return Err(StoreError::Other(why.to_string()));
        }
        match seal::stored_key() {
            Ok(Some(key)) => return Ok(key),
            Ok(None) => {}
            Err(e) => return Err(StoreError::Other(format!("{e}; a new key is not stored in plaintext ({RESTORE})"))),
        }
        let Some(vault) = VAULT_STORE.get() else {
            return Err(StoreError::Other(format!(
                "the Vault key is not loaded and this process has no Vault store to check before making one; a new key is not stored in plaintext ({RESTORE})"
            )));
        };
        if !super::seal_boot::may_create_vault_key(vault) {
            return Err(StoreError::Other(format!(
                "the Vault key is missing while the Vault has entries or sealed data exists: a new key is not made, and a new signing key is not stored in plaintext ({RESTORE})"
            )));
        }
        match seal::key(true) {
            Ok(key) => Ok(key),
            Err(e) => Err(StoreError::Other(format!("{e}; a new key is not stored in plaintext ({RESTORE})"))),
        }
    }
}

/// Whether a new signing key can be sealed with a Vault key that is already stored: asked without making one and
/// without an unlock prompt. A migration asks: it runs before anything that may make the first Vault key.
pub(crate) fn stored_key_at_hand() -> bool {
    #[cfg(any(test, feature = "test-support"))]
    {
        true
    }
    #[cfg(not(any(test, feature = "test-support")))]
    {
        if seal::cached().is_some() {
            return true;
        }
        let locked = crate::identity::linux_keyring::locked_keyring_error(
            crate::identity::secret_store::backend_name(),
            crate::identity::linux_keyring::secret_service_locked(),
        );
        if let Some(why) = locked {
            tracing::warn!("{why}");
            return false;
        }
        match seal::stored_key() {
            Ok(key) => key.is_some(),
            Err(e) => {
                tracing::warn!(error = %e, "signing keys: the stored Vault key could not be read");
                false
            }
        }
    }
}

/// The two column values for a newly minted signing key: sealed under the Vault key and read back,
/// never plaintext.
pub(super) fn mint_columns(aad: &str, value: &str) -> Result<(String, Vec<u8>), StoreError> {
    let key = key_for_mint()?;
    let sealed = seal_value(&key, aad, value)
        .map_err(|e| StoreError::Other(format!("the new signing key could not be sealed: {e}")))?;
    if !opens_with_key(&key, aad, &sealed, value) {
        return Err(StoreError::Other(format!(
            "the new signing key did not open back after sealing; {RESTORE}"
        )));
    }
    Ok((String::new(), sealed))
}

/// A row's secret columns, unopened. Only tests read a row without opening it.
#[cfg(any(test, feature = "test-support"))]
pub(super) struct RawSecret {
    pub plain: String,
    pub sealed: Vec<u8>,
}

/// The raw secret columns of `id`'s row, or `None` when the row does not exist. Only tests read a row
/// without opening it: production reads go through [`read_opened`]'s callers.
#[cfg(any(test, feature = "test-support"))]
pub(super) fn read_raw(
    conn: &rusqlite::Connection,
    spec: &KeyTable,
    id: &str,
) -> Result<Option<RawSecret>, StoreError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {}, sealed FROM {} WHERE {} = ?1",
        spec.secret_column, spec.table, spec.id_column
    ))?;
    match stmt.query_row(params![id], |r| {
        Ok(RawSecret { plain: r.get(0)?, sealed: r.get(1)? })
    }) {
        Ok(row) => Ok(Some(row)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// `id`'s private key, opened. `Ok(None)` when the row does not exist; an error when it exists but
/// cannot be read (never "no key"). Only tests read a row this way.
#[cfg(any(test, feature = "test-support"))]
pub(super) fn read_opened(
    conn: &rusqlite::Connection,
    spec: &KeyTable,
    id: &str,
) -> Result<Option<String>, StoreError> {
    let Some(row) = read_raw(conn, spec, id)? else { return Ok(None) };
    open_value(&aad(spec, id), &row.plain, &row.sealed)
        .map(Some)
        .map_err(StoreError::Other)
}

/// How many rows hold a plaintext key, and how many hold a sealed one.
pub(super) fn count_rows(conn: &rusqlite::Connection, spec: &KeyTable) -> Result<(i64, i64), StoreError> {
    let plain = conn.query_row(
        &format!("SELECT COUNT(*) FROM {} WHERE {} <> ''", spec.table, spec.secret_column),
        [],
        |r| r.get(0),
    )?;
    let sealed = conn.query_row(
        &format!("SELECT COUNT(*) FROM {} WHERE length(sealed) > 0", spec.table),
        [],
        |r| r.get(0),
    )?;
    Ok((plain, sealed))
}

/// Adds a `sealed BLOB` column to `table` when it does not have one yet: additive, no schema version
/// bump, so an older build ignores it. The table name is one of this module's constants.
pub(super) fn add_sealed_column(conn: &rusqlite::Connection, table: &str) -> Result<(), StoreError> {
    let has: i64 = conn.query_row(
        &format!("SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = 'sealed'"),
        [],
        |r| r.get(0),
    )?;
    if has == 0 {
        if let Err(e) = conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN sealed BLOB NOT NULL DEFAULT x'';")) {
            // Two processes opening a store at once can both see the column missing; the loser's ALTER fails
            // with "duplicate column", which means the column is there now.
            let now: i64 = conn.query_row(
                &format!("SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = 'sealed'"),
                [],
                |r| r.get(0),
            )?;
            if now == 0 {
                return Err(e.into());
            }
        }
    }
    Ok(())
}

/// Turns `secure_delete` on for a pass that clears plaintext, returning the value to put back.
pub(super) fn begin_seal(conn: &rusqlite::Connection) -> Result<i64, StoreError> {
    let prior = super::seal_boot::secure_delete(conn)?;
    super::seal_boot::set_secure_delete(conn, 1)?;
    Ok(prior)
}

/// Seals every plaintext key in `specs`, verifies each against the value it replaces, and rewrites
/// the database so no copy of the plaintext survives in a free page or a WAL frame. A rewrite that
/// could not run is recorded by leaving the marker unset, so a later start retries it; one that
/// sealed new rows clears the earlier marker first.
///
/// Returns how many rows it sealed: 0 when there was nothing to do, or no key was available (every
/// row then stays as it was, and a later start seals it).
pub(super) fn seal_tables(
    conn: &rusqlite::Connection,
    specs: &[KeyTable],
    key: Option<&seal::Key>,
    marker: &str,
) -> Result<usize, StoreError> {
    let mut sealed_rows = 0usize;
    // Whether this pass has invalidated the rewrite marker. The marker is cleared **before** the
    // first plaintext is cleared: a crash between the UPDATEs and the rewrite then leaves a zero
    // marker, and the next start scrubs the file instead of trusting a marker an earlier pass left.
    let mut marker_cleared = false;
    // secure_delete is a persistent setting: only a pass that clears a value pays the overwrite
    // cost, and the old value is put back even when the pass fails part-way.
    let prior = begin_seal(conn)?;
    let outcome = (|| -> Result<usize, StoreError> {
        if let Some(key) = key {
            for spec in specs {
                let rows: Vec<(String, String)> = {
                    let mut stmt = conn.prepare(&format!(
                        // The id is read as text: `wan_instance.singleton` is an INTEGER PRIMARY KEY, and the
                        // associated data is built from the same string, so the cast is what keeps a seal and
                        // its open agreeing.
                        "SELECT CAST({} AS TEXT), {} FROM {} WHERE {} <> ''",
                        spec.id_column, spec.secret_column, spec.table, spec.secret_column
                    ))?;
                    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
                    rows.collect::<Result<_, _>>()?
                };
                for (id, value) in rows {
                    if value.trim().is_empty() {
                        continue;
                    }
                    let aad = aad(spec, &id);
                    let sealed = match seal_value(key, &aad, &value) {
                        Ok(sealed) => sealed,
                        Err(e) => {
                            tracing::warn!(table = spec.table, id, error = %e, "signing keys: a private key could not be sealed; it stays plaintext");
                            continue;
                        }
                    };
                    match opens_with_key(key, &aad, &sealed, &value) {
                        true => {}
                        false => {
                            tracing::warn!(table = spec.table, id, "signing keys: a sealed key did not open back; it stays plaintext");
                            continue;
                        }
                    }
                    // The plaintext value is part of the WHERE, so a value that changed since this pass
                    // read it is never cleared without its replacement.
                    if !marker_cleared {
                        super::seal_boot::clear_compacted_in(conn, marker)?;
                        marker_cleared = true;
                    }
                    match conn.execute(
                        &format!(
                            "UPDATE {} SET sealed = ?2, {} = '' WHERE {} = ?1 AND {} = ?3",
                            spec.table, spec.secret_column, spec.id_column, spec.secret_column
                        ),
                        params![id, sealed, value],
                    ) {
                        Ok(n) => sealed_rows += n,
                        Err(e) => {
                            tracing::warn!(table = spec.table, id, error = %e, "signing keys: a private key could not be stored sealed; it stays plaintext")
                        }
                    }
                }
            }
        }
        let mut sealed_total = 0i64;
        for spec in specs {
            sealed_total += count_rows(conn, spec)?.1;
        }
        finish_rewrite(conn, marker, sealed_rows, sealed_total)?;
        Ok(sealed_rows)
    })();
    let restored = end_seal(conn, prior);
    match outcome {
        Ok(sealed_rows) => {
            restored?;
            Ok(sealed_rows)
        }
        Err(e) => {
            let _ = restored;
            Err(e)
        }
    }
}

/// Puts `secure_delete` back the way [`begin_seal`] found it.
pub(super) fn end_seal(conn: &rusqlite::Connection, prior: i64) -> Result<(), StoreError> {
    super::seal_boot::set_secure_delete(conn, prior)
}

/// Scrub what SQLite still holds of the plaintext and record that it ran. A pass that sealed new
/// rows clears the earlier marker first, so a rewrite that does not run is retried at the next
/// start even though no plaintext is left; a store with sealed rows but no marker (a failed rewrite)
/// retries it too.
pub(super) fn finish_rewrite(
    conn: &rusqlite::Connection,
    marker: &str,
    sealed_now: usize,
    sealed_total: i64,
) -> Result<(), StoreError> {
    let recorded = super::seal_boot::compaction_marker_in(conn, marker)?;
    if sealed_now == 0 && !(recorded == 0 && sealed_total > 0) {
        return Ok(());
    }
    if sealed_now > 0 {
        super::seal_boot::clear_compacted_in(conn, marker)?;
    }
    match super::seal_boot::rewrite_database(conn) {
        Ok(()) => super::seal_boot::mark_compacted_in(conn, marker),
        Err(e) => {
            tracing::warn!(marker, error = %e, "signing keys: sealed, but the database could not be rewritten; the next start retries");
            Ok(())
        }
    }
}

/// Opens every sealed row in `specs`, for the boot warm: returns the first failure, in the person's
/// terms, so the process can refuse every signing-key read with it instead of touching the keychain
/// again. `None` when every sealed key opens (or none is sealed).
pub(super) fn first_unopenable(conn: &rusqlite::Connection, specs: &[KeyTable]) -> Result<Option<String>, StoreError> {
    for spec in specs {
        let mut stmt = conn.prepare(&format!(
            // As in `seal_tables`: the id is text, even where the column is an integer key.
            "SELECT CAST({} AS TEXT), {}, sealed FROM {} WHERE length(sealed) > 0",
            spec.id_column, spec.secret_column, spec.table
        ))?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Vec<u8>>(2)?))
        })?;
        for row in rows {
            let (id, plain, sealed) = row?;
            match open_value(&aad(spec, &id), &plain, &sealed) {
                Ok(value) => crate::backend::transcript::withhold::register(&value),
                Err(e) => return Ok(Some(e)),
            }
        }
    }
    Ok(None)
}

/// How many rows in `specs` hold a sealed key.
pub(super) fn sealed_count(conn: &rusqlite::Connection, specs: &[KeyTable]) -> Result<i64, StoreError> {
    let mut total = 0;
    for spec in specs {
        total += count_rows(conn, spec)?.1;
    }
    Ok(total)
}

/// The time of the last completed rewrite, or 0: only tests read it.
#[cfg(test)]
pub(super) fn marker_value(conn: &rusqlite::Connection, marker: &str) -> Result<i64, StoreError> {
    super::seal_boot::compaction_marker_in(conn, marker)
}

impl super::store::Store {
    /// Seals every plaintext signing key this machine holds, in the channel object store, the host's key table and
    /// the WAN identity store, and warms them by opening each sealed row once. Called once at boot, before any agent
    /// spawns or LAN, WAN or relay service starts. The Vault key is made only when there is a plaintext key to seal,
    /// only while the Vault has no entries, and only where that cannot wait on a person at startup
    /// ([`super::seal_boot::boot_key`]); otherwise the rows stay plaintext and the next start seals them.
    ///
    /// A sealed row that cannot be opened is never re-minted: [`unavailable`] is set with what the person can do, and
    /// every signing-key read refuses with it. Returns how many rows this pass sealed.
    pub fn seal_signing_keys(&self, vault: &super::store::Store) -> Result<usize, StoreError> {
        let _writing = crate::backend::vault::write_lock();
        let host = self.host_lan_keys();
        let wan = self.wan_identity();
        let mut plaintext = 0i64;
        let mut sealed = 0i64;
        {
            let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
            for spec in OBJECT_TABLES {
                let (plain, sealed_rows) = count_rows(&conn, &spec)?;
                plaintext += plain;
                sealed += sealed_rows;
            }
        }
        let (host_plain, host_sealed) = match host.as_ref() {
            Some(host) => host.key_counts()?,
            None => (0, 0),
        };
        let (wan_plain, wan_sealed) = match wan.as_ref() {
            Some(wan) => wan.key_counts()?,
            None => (0, 0),
        };
        plaintext += host_plain + wan_plain;
        sealed += host_sealed + wan_sealed;
        if plaintext == 0 && sealed == 0 {
            return Ok(0);
        }
        let key = super::seal_boot::boot_key(vault, plaintext, sealed, "this machine's signing keys");
        // A locked keyring is not a lost key: every later read asks again, so nothing is recorded against them.
        if key.is_none() && sealed > 0 && !crate::identity::linux_keyring::is_locked() {
            note_unavailable(&format!(
                "this machine's signing keys are sealed, and the Vault key that opens them can't be read here: {RESTORE}{}",
                crate::backend::vault::key_holder::where_it_is()
            ));
        }
        let mut sealed_now = 0usize;
        {
            let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
            // Even without a key: a pass that sealed rows but could not rewrite the file must retry it, so no
            // plaintext survives in a free page or a WAL frame.
            sealed_now += seal_tables(&conn, &OBJECT_TABLES, key.as_ref(), OBJECT_MARKER)?;
        }
        if let Some(host) = host.as_ref() {
            sealed_now += host.seal_signing_keys(key.as_ref())?;
        }
        if let Some(wan) = wan.as_ref() {
            sealed_now += wan.seal_signing_keys(key.as_ref())?;
        }
        if key.is_some() {
            self.verify_signing_keys()?;
        }
        Ok(sealed_now)
    }

    /// Opens every sealed signing key once and, if one does not open, records the refusal every later read makes.
    /// Called at the end of [`Self::seal_signing_keys`]; safe to call again.
    pub fn verify_signing_keys(&self) -> Result<(), StoreError> {
        if unavailable().is_some() {
            return Ok(());
        }
        let mut failure = None;
        {
            let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
            failure = first_unopenable(&conn, &OBJECT_TABLES)?;
        }
        if failure.is_none() {
            if let Some(host) = self.host_lan_keys() {
                failure = host.first_unopenable()?;
            }
        }
        if failure.is_none() {
            if let Some(wan) = self.wan_identity() {
                failure = wan.first_unopenable()?;
            }
        }
        if let Some(e) = failure {
            note_unavailable(&format!(
                "this machine's signing keys are sealed, but one cannot be opened with the Vault key this build can \
                 read: {e}; {RESTORE}"
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::store::Store;

    fn store() -> Store {
        let store = Store::open_in_memory().unwrap();
        store
            .conn
            .lock()
            .unwrap()
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS db_signing_key_seal (
                     id INTEGER PRIMARY KEY CHECK (id = 1),
                     compacted_at INTEGER NOT NULL DEFAULT 0
                 );",
            )
            .unwrap();
        store
    }

    fn insert(store: &Store, id: &str, value: &str) {
        store
            .conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO db_agent_lan_keys (agent_id, public_key, private_key, created_at) VALUES (?1, 'pub', ?2, 1)",
                params![id, value],
            )
            .unwrap();
    }

    fn columns(store: &Store, id: &str) -> (String, Vec<u8>) {
        store
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT private_key, sealed FROM db_agent_lan_keys WHERE agent_id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
    }

    #[test]
    fn the_pass_seals_opens_back_and_clears_the_plaintext() {
        seal::use_test_key();
        clear_unavailable();
        let store = store();
        insert(&store, "agentx", "a-private-key-value");
        let key = seal::cached().unwrap();
        {
            let conn = store.conn.lock().unwrap();
            assert_eq!(seal_tables(&conn, &[LAN], Some(&key), OBJECT_MARKER).unwrap(), 1);
        }
        let (plain, sealed) = columns(&store, "agentx");
        assert_eq!(plain, "", "the plaintext column is cleared");
        assert!(!sealed.is_empty());
        assert!(!sealed.windows(19).any(|w| w == b"a-private-key-value"), "the sealed bytes hold no plaintext");
        {
            let conn = store.conn.lock().unwrap();
            assert_eq!(read_opened(&conn, &LAN, "agentx").unwrap().as_deref(), Some("a-private-key-value"));
            assert!(marker_value(&conn, OBJECT_MARKER).unwrap() > 0, "the rewrite is recorded");
            assert_eq!(seal_tables(&conn, &[LAN], Some(&key), OBJECT_MARKER).unwrap(), 0, "nothing left to seal");
        }
    }

    #[test]
    fn a_sealed_value_moved_to_another_row_does_not_open() {
        seal::use_test_key();
        clear_unavailable();
        let store = store();
        insert(&store, "owner", "owned-key");
        let key = seal::cached().unwrap();
        {
            let conn = store.conn.lock().unwrap();
            seal_tables(&conn, &[LAN], Some(&key), OBJECT_MARKER).unwrap();
        }
        let (_, sealed) = columns(&store, "owner");
        store
            .conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO db_agent_lan_keys (agent_id, public_key, private_key, sealed, created_at) VALUES ('thief', 'pub', '', ?1, 1)",
                params![sealed],
            )
            .unwrap();
        let err = {
            let conn = store.conn.lock().unwrap();
            read_opened(&conn, &LAN, "thief").unwrap_err().to_string()
        };
        assert!(err.contains("can't be opened") || err.contains("not open"), "{err}");
    }

    #[test]
    fn no_key_leaves_every_row_alone() {
        clear_unavailable();
        let store = store();
        insert(&store, "agentx", "still-plain");
        {
            let conn = store.conn.lock().unwrap();
            assert_eq!(seal_tables(&conn, &[LAN], None, OBJECT_MARKER).unwrap(), 0);
            assert_eq!(marker_value(&conn, OBJECT_MARKER).unwrap(), 0, "nothing was sealed, so nothing is rewritten");
        }
        assert_eq!(columns(&store, "agentx").0, "still-plain");
    }

    #[test]
    fn an_unopenable_sealed_row_is_reported_and_refused() {
        seal::use_test_key();
        clear_unavailable();
        let store = store();
        let aad = aad(&LAN, "owner");
        let other: seal::Key = zeroize::Zeroizing::new([9u8; 32]);
        let sealed = seal_value(&other, &aad, "someone-else").unwrap();
        store
            .conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO db_agent_lan_keys (agent_id, public_key, private_key, sealed, created_at) VALUES ('owner', 'pub', '', ?1, 1)",
                params![sealed],
            )
            .unwrap();
        let conn = store.conn.lock().unwrap();
        let said = first_unopenable(&conn, &[LAN]).unwrap().expect("a failure");
        assert!(said.contains("can't be opened") || said.contains("not open"), "{said}");
    }

    #[test]
    fn a_mint_never_writes_plaintext() {
        seal::use_test_key();
        clear_unavailable();
        let aad = aad(&LAN, "minted");
        let (plain, sealed) = mint_columns(&aad, "a-minted-key").unwrap();
        assert_eq!(plain, "", "a minted signing key is sealed, never plaintext");
        assert!(!sealed.is_empty());
        assert_eq!(open_value(&aad, &plain, &sealed).unwrap(), "a-minted-key");
    }

    #[test]
    fn an_integer_singleton_id_seals_and_opens() {
        seal::use_test_key();
        clear_unavailable();
        let store = store();
        store
            .conn
            .lock()
            .unwrap()
            .execute_batch(
                "CREATE TABLE wan_instance (
                     singleton   INTEGER PRIMARY KEY CHECK (singleton = 1),
                     public_key  TEXT    NOT NULL,
                     private_key TEXT    NOT NULL,
                     sealed      BLOB    NOT NULL DEFAULT x''
                 );
                 INSERT INTO wan_instance (singleton, public_key, private_key) VALUES (1, 'pub', 'install-key');",
            )
            .unwrap();
        let key = seal::cached().unwrap();
        {
            let conn = store.conn.lock().unwrap();
            assert_eq!(seal_tables(&conn, &[WAN_INSTANCE], Some(&key), OBJECT_MARKER).unwrap(), 1);
            assert_eq!(first_unopenable(&conn, &[WAN_INSTANCE]).unwrap(), None, "the boot warm reads it back");
        }
        let (plain, sealed) = store
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT private_key, sealed FROM wan_instance WHERE singleton = 1", [], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
            })
            .unwrap();
        assert_eq!(plain, "", "an integer-keyed row is sealed like any other");
        assert!(!sealed.is_empty());
    }

    fn one_row_in_every_object_table(store: &Store) {
        let conn = store.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO db_agent_jekt_keys (agent_id, hmac_key, created_at) VALUES ('agentx', 'jekt-value', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO db_agent_lan_keys (agent_id, public_key, private_key, created_at) VALUES ('agentx', 'pub', 'lan-value', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO db_agent_wan_keys (agent_id, public_key, private_key, key_version, created_at) VALUES ('agentx', 'pub', 'wan-value', 1, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO db_agent_lan_keys_by_uid (uid, public_key, private_key, created_at, copied_from) VALUES ('uid-a', 'pub', 'uid-lan-value', 1, '')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO db_agent_wan_keys_by_uid (uid, public_key, private_key, created_at, copied_from) VALUES ('uid-a', 'pub', 'uid-wan-value', 1, '')",
            [],
        )
        .unwrap();
    }

    #[test]
    fn the_store_pass_seals_every_key_table_and_records_the_rewrite() {
        seal::use_test_key();
        clear_unavailable();
        let store = Store::open_in_memory().unwrap();
        one_row_in_every_object_table(&store);
        let vault = Store::open_in_memory().unwrap();
        assert_eq!(store.seal_signing_keys(&vault).unwrap(), 5);
        {
            let conn = store.conn.lock().unwrap();
            for spec in OBJECT_TABLES {
                let (plain, sealed) = count_rows(&conn, &spec).unwrap();
                assert_eq!(plain, 0, "{} holds no plaintext", spec.table);
                assert_eq!(sealed, 1, "{} holds the sealed value", spec.table);
            }
            assert!(marker_value(&conn, OBJECT_MARKER).unwrap() > 0, "the rewrite is recorded");
        }
        assert!(unavailable().is_none(), "every key opened back");
        assert_eq!(store.seal_signing_keys(&vault).unwrap(), 0, "nothing left to seal");
    }

    /// A boot pass that finds the keyring locked reads nothing and records nothing against the keys: they open once
    /// it is unlocked, with no restart.
    #[test]
    fn a_locked_keyring_at_start_does_not_leave_the_signing_keys_unavailable() {
        if crate::test_support::ran_in_own_process() { return; } // it forgets the Vault key, which every test here shares
        crate::identity::secret_store::stand_in::keep_to_the_keychain();
        use crate::identity::linux_keyring::fake;
        seal::use_test_key();
        clear_unavailable();
        let store = Store::open_in_memory().unwrap();
        one_row_in_every_object_table(&store);
        let vault = Store::open_in_memory().unwrap();
        store.seal_signing_keys(&vault).unwrap();
        // The next start: the key is stored, nothing is read yet, and the keyring is locked.
        crate::identity::secret_store::put_plain(seal::KEY_ID, &hex::encode(&seal::test_key()[..])).unwrap();
        seal::forget_cached();
        fake::set_locked(true);

        store.seal_signing_keys(&vault).unwrap();

        assert!(seal::cached().is_none(), "nothing was read");
        assert!(unavailable().is_none(), "{:?}", unavailable());
        assert_eq!(fake::dialogs(), 0);
        fake::set_locked(false);
        store.verify_signing_keys().unwrap();
        assert!(seal::key(false).is_ok() && unavailable().is_none());
    }

    #[test]
    fn sealed_signing_keys_count_as_sealed_agent_data() {
        seal::use_test_key();
        clear_unavailable();
        let store = Store::open_in_memory().unwrap();
        one_row_in_every_object_table(&store);
        let vault = Store::open_in_memory().unwrap();
        store.seal_signing_keys(&vault).unwrap();
        assert!(store.sealed_signing_key_count() >= 5);
        assert!(store.note_sealed_agent_data(), "a sealed signing key forbids making a new Vault key");
    }

    #[test]
    fn a_plaintext_column_wins_over_a_stale_sealed_value() {
        seal::use_test_key();
        clear_unavailable();
        let store = store();
        // A later write from an older build: plaintext filled in, the sealed column left as it was.
        let stale = seal_value(&seal::cached().unwrap(), &aad(&LAN, "agentx"), "older-key").unwrap();
        store
            .conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO db_agent_lan_keys (agent_id, public_key, private_key, sealed, created_at) VALUES ('agentx', 'pub', 'newer-key', ?1, 1)",
                params![stale],
            )
            .unwrap();
        {
            let conn = store.conn.lock().unwrap();
            assert_eq!(
                read_opened(&conn, &LAN, "agentx").unwrap().as_deref(),
                Some("newer-key"),
                "the later plaintext value is the one read"
            );
            let key = seal::cached().unwrap();
            assert_eq!(seal_tables(&conn, &[LAN], Some(&key), OBJECT_MARKER).unwrap(), 1);
            assert_eq!(read_opened(&conn, &LAN, "agentx").unwrap().as_deref(), Some("newer-key"), "re-sealed over the stale value");
        }
    }

    #[test]
    fn the_boot_warm_registers_every_sealed_key_with_the_transcript_withhold() {
        use crate::backend::transcript::withhold;
        seal::use_test_key();
        clear_unavailable();
        let store = store();
        insert(&store, "agentx", "registry-canary-key");
        let key = seal::cached().unwrap();
        {
            let conn = store.conn.lock().unwrap();
            seal_tables(&conn, &[LAN], Some(&key), OBJECT_MARKER).unwrap();
            assert_eq!(first_unopenable(&conn, &[LAN]).unwrap(), None);
        }
        assert_eq!(withhold::text("registry-canary-key"), withhold::MARK, "a warm-opened key is withheld");
    }
}

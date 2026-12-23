// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A backup of the Vault key, and restoring it
//! (`docs/specs/SPEC_VAULT_KEY_BACKUP_AND_RESTORE_2026_12_14.md`).
//!
//! The backup is a `.vaultkey` file: an age file encrypted to a passphrase, holding only the Vault key
//! and its public fingerprint. It is separate from the entry export so an entries file never carries
//! the machine key, and it is synced nowhere. A restore checks the key against every sealed row on this
//! machine before writing it (the Vault's write lock is held across the check and the write), and
//! never replaces a key that opens the sealed data. No reset is done or offered here: that is
//! [`super::key_reset`].

use std::io::{Read, Write};
use std::path::Path;

use age::secrecy::SecretString;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::seal::{self, Key};
use super::transfer::MIN_PASSPHRASE;
use crate::backend::storage::seal_probe::{self, SealedProbe};
use crate::identity::secret_store;

/// The backup's format name, in its encrypted JSON.
pub const FORMAT: &str = "agentmux-vault-key";
/// The backup's JSON format version.
pub const VERSION: u32 = 1;
/// The most a backup file may be; a key backup is about 300 bytes.
const MAX_BACKUP_BYTES: u64 = 64 * 1024;
const AGE_MAGIC: &[u8] = b"age-encryption.org/v1";

/// What a backup wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupInfo {
    pub file_name: String,
    pub created_ms: i64,
}

/// What a restore did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreOutcome {
    /// The backup key is the one already stored; nothing was written.
    AlreadyKey,
    /// The key was installed; `replaced` says a different stored key was replaced (it did not open
    /// the sealed data), and `checked` how many sealed rows were opened with the restored key.
    Restored { replaced: bool, checked: usize },
}

#[allow(dead_code)]
#[derive(Deserialize)]
struct KeyFile {
    format: String,
    version: u32,
    #[serde(default)]
    created_ms: i64,
    #[serde(default)]
    app_version: String,
    key_check: String,
    key: String,
}

impl Drop for KeyFile {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.key);
    }
}

#[derive(Serialize)]
struct KeyFileRef<'a> {
    format: &'a str,
    version: u32,
    created_ms: i64,
    app_version: &'a str,
    key_check: &'a str,
    key: &'a str,
}

/// What a backup file holds, once opened with its passphrase. The key is wiped when dropped.
#[allow(dead_code)]
struct OpenedBackup {
    key: Key,
    key_check: String,
    created_ms: i64,
    app_version: String,
}

impl std::fmt::Debug for OpenedBackup {
    /// Never prints the key: only what the format carries beside it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenedBackup")
            .field("created_ms", &self.created_ms)
            .field("app_version", &self.app_version)
            .finish_non_exhaustive()
    }
}

/// The public fingerprint of a Vault key, in a backup file and in the activity line's outcome.
pub(super) fn key_check(key: &Key) -> String {
    let mut h = Sha256::new();
    h.update(b"agentmux-vault-key-check-v1:");
    h.update(&key[..]);
    hex::encode(h.finalize())
}

fn file_name_of(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn passphrase_of(s: &str) -> SecretString {
    SecretString::from(s.to_string())
}

/// Backs up the Vault key the secret store holds now to `path`, encrypted to `passphrase`.
/// Never makes a key: with none stored, it fails and writes no file.
pub fn backup_key(path: &Path, passphrase: &str) -> Result<BackupInfo, String> {
    if passphrase.chars().count() < MIN_PASSPHRASE {
        return Err(format!("a passphrase is at least {MIN_PASSPHRASE} characters"));
    }
    let Some(key_hex) = seal::stored_key_hex()? else {
        return Err("there is no Vault key on this machine yet: nothing to back up".to_string());
    };
    let key = seal::key_from_hex(key_hex.as_str())?;
    backup_with_key(path, &key, passphrase)
}

/// [`backup_key`] with the key in hand (tests, and the backup of a key just read).
fn backup_with_key(path: &Path, key: &Key, passphrase: &str) -> Result<BackupInfo, String> {
    if passphrase.chars().count() < MIN_PASSPHRASE {
        return Err(format!("a passphrase is at least {MIN_PASSPHRASE} characters"));
    }
    let key_hex = Zeroizing::new(hex::encode(&key[..]));
    let check = key_check(key);
    let created_ms = agentmux_common::time::now_ms();
    let app_version = env!("CARGO_PKG_VERSION");
    let body = serde_json::to_vec(&KeyFileRef {
        format: FORMAT,
        version: VERSION,
        created_ms,
        app_version,
        key_check: &check,
        key: key_hex.as_str(),
    })
    .map_err(|e| format!("could not build the Vault key backup: {e}"))?;
    let body = Zeroizing::new(body);
    let mut encrypted = Vec::new();
    let encryptor = age::Encryptor::with_user_passphrase(passphrase_of(passphrase));
    let mut w = encryptor.wrap_output(&mut encrypted).map_err(|e| format!("couldn't start encrypting: {e}"))?;
    w.write_all(&body).map_err(|e| format!("couldn't encrypt: {e}"))?;
    w.finish().map_err(|e| format!("couldn't finish encrypting: {e}"))?;
    write_private(path, &encrypted)?;
    Ok(BackupInfo { file_name: file_name_of(path), created_ms })
}

/// Opens a `.vaultkey` backup: decrypts it with `passphrase` and checks its shape and fingerprint.
fn read_backup(path: &Path, passphrase: &str) -> Result<OpenedBackup, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("couldn't read that file: {e}"))?;
    if !meta.is_file() {
        return Err("that isn't a file".to_string());
    }
    if meta.len() > MAX_BACKUP_BYTES {
        return Err("that file is too large to be a Vault key backup".to_string());
    }
    if passphrase.is_empty() {
        return Err("the passphrase is needed to open this backup".to_string());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_BACKUP_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("couldn't read that file: {e}"))?;
    if bytes.len() as u64 > MAX_BACKUP_BYTES {
        return Err("that file is too large to be a Vault key backup".to_string());
    }
    if !bytes.starts_with(AGE_MAGIC) {
        return Err("this isn't an AgentMux Vault key backup: it isn't an encrypted backup file".to_string());
    }
    let decryptor = age::Decryptor::new(bytes.as_slice()).map_err(|e| format!("this isn't a readable backup file: {e}"))?;
    if !decryptor.is_scrypt() {
        return Err("this file isn't encrypted to a passphrase, so it isn't a Vault key backup".to_string());
    }
    let mut identity = age::scrypt::Identity::new(passphrase_of(passphrase));
    identity.set_max_work_factor(22);
    let mut reader = decryptor.decrypt(std::iter::once(&identity as &dyn age::Identity)).map_err(|e| match e {
        age::DecryptError::DecryptionFailed | age::DecryptError::NoMatchingKeys => "that passphrase didn't open the file".to_string(),
        age::DecryptError::ExcessiveWork { .. } => "this file's key-stretching is too heavy for AgentMux to open safely".to_string(),
        other => format!("couldn't decrypt the file: {other}"),
    })?;
    let mut plain = Zeroizing::new(Vec::new());
    reader
        .by_ref()
        .take(MAX_BACKUP_BYTES * 2)
        .read_to_end(&mut plain)
        .map_err(|_| "the file is damaged or was changed: it didn't decrypt cleanly".to_string())?;
    let file: KeyFile = serde_json::from_slice(&plain).map_err(|_| "this isn't an AgentMux Vault key backup".to_string())?;
    if file.format != FORMAT {
        return Err("this isn't an AgentMux Vault key backup".to_string());
    }
    if file.version > VERSION {
        return Err(format!(
            "this Vault key backup was made by a newer AgentMux (format version {}); update AgentMux to restore it",
            file.version
        ));
    }
    let key = seal::key_from_hex(&file.key).map_err(|_| "this Vault key backup is damaged: the key in it isn't a Vault key".to_string())?;
    let check = key_check(&key);
    if !file.key_check.eq_ignore_ascii_case(&check) {
        return Err("this Vault key backup is damaged: its key does not match its fingerprint".to_string());
    }
    Ok(OpenedBackup { key, key_check: check, created_ms: file.created_ms, app_version: file.app_version.clone() })
}

/// What restore decides before any write.
#[derive(Debug)]
enum Decision {
    AlreadyKey,
    Install { replaced: bool, checked: usize },
}

/// The decision step of [`restore_key`], pure (a probe is passed in), so it can be tested without a
/// secret store. Verification happens under the Vault write lock held by the caller.
fn decide_restore(
    stored: Option<&Key>,
    had_stored: bool,
    backup: OpenedBackup,
    probe: &dyn Fn(&Key) -> Result<SealedProbe, String>,
) -> Result<Decision, String> {
    let backup_probe = probe(&backup.key)?;
    if let Some(what) = &backup_probe.first_failure {
        return Err(format!(
            "this backup does not match the sealed data on this machine (could not open {what}): nothing was changed"
        ));
    }
    match stored {
        Some(stored) if stored[..] == backup.key[..] => Ok(Decision::AlreadyKey),
        Some(stored) => {
            if backup_probe.checked > 0 {
                // A different key that opens the data now is the working key; replacing it would lock
                // that data out. (If the backup opened every row, this fails on the same rows.) A stored key
                // that opens no sealed row at all has nothing to lock out.
                let stored_probe = probe(stored)?;
                if stored_probe.passed() && stored_probe.checked > 0 {
                    return Err(
                        "this machine already has a Vault key that opens its sealed data: restoring this backup would lock that data out; nothing was changed"
                            .to_string(),
                    );
                }
            }
            Ok(Decision::Install { replaced: true, checked: backup_probe.checked })
        }
        None => Ok(Decision::Install { replaced: had_stored, checked: backup_probe.checked }),
    }
}

/// Restores the Vault key from the backup at `path`. `probe` opens every sealed row on this machine
/// with a candidate key (the running server's stores, or the data files when it is stopped); it is
/// called before anything is written. On success the key is written to the one `secret_store` entry,
/// cached, the signing-key refusal cleared, and decrypted pending state dropped.
pub fn restore_key(
    path: &Path,
    passphrase: &str,
    probe: &dyn Fn(&Key) -> Result<SealedProbe, String>,
) -> Result<RestoreOutcome, String> {
    let backup = read_backup(path, passphrase)?;
    let key = backup.key.clone();
    // The Vault key lock is held exclusively from the check to the cached key, so no write that seals
    // with the Vault key can do so with the stored key after the check and land under the new one
    // (SPEC §3.4 step 5).
    let _writing = super::restore_lock();
    let (stored, had_stored) = seal::stored_key_fresh_or_damaged()?;
    let decision = decide_restore(stored.as_ref(), had_stored, backup, probe)?;
    match decision {
        Decision::AlreadyKey => Ok(RestoreOutcome::AlreadyKey),
        Decision::Install { replaced, checked } => {
            install_key(&key)?;
            Ok(RestoreOutcome::Restored { replaced, checked })
        }
    }
}

/// Writes the key to the one `secret_store` entry (never another home), caches it, and drops what was
/// opened under the old key or pending from before the restore.
pub(super) fn install_key(key: &Key) -> Result<(), String> {
    let hex_key = Zeroizing::new(hex::encode(&key[..]));
    secret_store::put_plain(seal::KEY_ID, hex_key.as_str())?;
    seal::install_key(key.clone());
    super::code_import::clear_pending();
    super::transfer::clear_staged();
    super::pass::clear();
    crate::identity::oauth_tokens::clear_pending();
    crate::backend::storage::signing_key_seal::clear_for_restore();
    Ok(())
}

/// Checks `key` against the sealed rows of the running server's stores (the identity store and the
/// channel object store, with the host key table, `wan.db`, shared definitions and file store) and
/// against **every channel and installed version's stores** under this machine's AgentMux home: the
/// Vault key is one secret shared by all of them, so restoring a key that opens only this channel's
/// rows would lock the others' sealed data out.
pub fn probe_live(
    identity: &crate::backend::storage::store::Store,
    mstore: &crate::backend::storage::store::Store,
    key: &Key,
) -> Result<SealedProbe, String> {
    let mut probe = identity.probe_sealed_rows(key).map_err(|e| e.to_string())?;
    probe.merge(mstore.probe_sealed_rows(key).map_err(|e| e.to_string())?);
    probe.merge(seal_probe::probe_paths(&live_scope(identity, mstore), key)?);
    Ok(probe)
}

/// Where the running server's sealed data can be: its stores' files and everything under this machine's
/// AgentMux home.
pub(super) fn live_scope(
    identity: &crate::backend::storage::store::Store,
    mstore: &crate::backend::storage::store::Store,
) -> seal_probe::ProbePaths {
    let extra: Vec<std::path::PathBuf> = [seal_probe::store_db_path(identity), seal_probe::store_db_path(mstore)]
        .into_iter()
        .flatten()
        .collect();
    let db_home = extra.first().and_then(|p| seal_probe::agentmux_home_from_db_path(p));
    let env_paths = agentmux_common::DataPaths::from_env();
    let home = db_home.or_else(|| env_paths.as_ref().map(|p| p.home_dir.clone()));
    let shared = env_paths.as_ref().map(|p| p.state_dir.clone()).or_else(|| home.as_ref().map(|h| h.join("shared")));
    seal_probe::ProbePaths { home_dir: home, shared_dir: shared, extra }
}

/// One activity line for a backup or restore attempt, never a value. `outcome` is `done`, `already the
/// key`, or `refused: ...` (the first line of the reason, capped).
pub fn record_activity(store: &crate::backend::storage::store::Store, action: &str, file_name: &str, outcome: &str) {
    super::record(store, "", "", super::PERSON, action, file_name, outcome);
}

/// The `outcome` for a refused attempt, kept short and without a value.
pub fn refused_outcome(err: &str) -> String {
    let line = err.lines().next().unwrap_or("failed");
    let short: String = line.chars().take(160).collect();
    format!("refused: {short}")
}

/// Writes `bytes` beside `path` (`0600` on Unix; owner-only ACL on Windows) and renames it into
/// place, so the backup appears whole or not at all.
pub(super) fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let tmp = dir.join(format!(".{}.vaultkey.tmp", uuid::Uuid::new_v4().simple()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let written = opts
        .open(&tmp)
        .and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_all()))
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("couldn't write the file: {e}")
        });
    if let Err(e) = written {
        return Err(e);
    }
    #[cfg(windows)]
    if let Err(e) = agentmux_common::owner_only::restrict_to_user(&tmp) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("couldn't protect the file: {e}"));
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("couldn't save the file there: {e}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: u8) -> Key {
        Zeroizing::new([n; 32])
    }

    fn none_sealed(_: &Key) -> Result<SealedProbe, String> {
        Ok(SealedProbe::default())
    }

    fn sealed_with(right: [u8; 32]) -> impl Fn(&Key) -> Result<SealedProbe, String> {
        move |k: &Key| {
            let mut p = SealedProbe::default();
            p.checked = 1;
            if k[..] != right {
                p.first_failure = Some("the Vault entry \"one\"".to_string());
            }
            Ok(p)
        }
    }

    fn backup(key: &Key, pass: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agentmux-vault-key.vaultkey");
        backup_with_key(&path, key, pass).unwrap();
        (dir, path)
    }

    #[test]
    fn a_backup_holds_no_plaintext_key_and_opens_to_the_same_key() {
        let k = key(7);
        let (dir, path) = backup(&k, "correct horse battery");
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.starts_with(AGE_MAGIC));
        assert!(!String::from_utf8_lossy(&bytes).contains(&hex::encode(&k[..])));
        let opened = read_backup(&path, "correct horse battery").unwrap();
        assert_eq!(opened.key[..], k[..]);
        assert_eq!(opened.key_check, key_check(&k));
        drop(dir);
    }

    #[test]
    fn a_wrong_passphrase_and_a_foreign_file_are_refused() {
        let k = key(7);
        let (_dir, path) = backup(&k, "correct horse battery");
        let err = read_backup(&path, "wrong passphrase").unwrap_err();
        assert!(err.contains("passphrase"), "{err}");
        let dir = tempfile::tempdir().unwrap();
        let foreign = dir.path().join("x.vaultkey");
        std::fs::write(&foreign, b"not a backup").unwrap();
        let err = read_backup(&foreign, "correct horse battery").unwrap_err();
        assert!(err.contains("isn't an AgentMux Vault key backup"), "{err}");
    }

    #[test]
    fn a_short_passphrase_is_refused_for_a_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.vaultkey");
        let err = backup_with_key(&path, &key(1), "short").unwrap_err();
        assert!(err.contains("at least"), "{err}");
        assert!(!path.exists());
    }

    #[test]
    fn restoring_onto_no_key_checks_then_installs() {
        let k = key(3);
        let (_dir, path) = backup(&k, "correct horse battery");
        let opened = read_backup(&path, "correct horse battery").unwrap();
        let probe = sealed_with([3u8; 32]);
        let d = decide_restore(None, false, opened, &probe).unwrap();
        assert!(matches!(d, Decision::Install { replaced: false, checked: 1 }));
    }

    #[test]
    fn the_same_stored_key_is_already_the_key() {
        let k = key(3);
        let opened = read_backup(&backup(&k, "correct horse battery").1, "correct horse battery").unwrap();
        let probe = sealed_with([3u8; 32]);
        let d = decide_restore(Some(&key(3)), true, opened, &probe).unwrap();
        assert!(matches!(d, Decision::AlreadyKey));
    }

    #[test]
    fn a_key_that_does_not_open_the_sealed_data_is_refused_and_nothing_changes() {
        let k = key(2);
        let opened = read_backup(&backup(&k, "correct horse battery").1, "correct horse battery").unwrap();
        let probe = sealed_with([3u8; 32]);
        let err = decide_restore(None, false, opened, &probe).unwrap_err();
        assert!(err.contains("does not match the sealed data"), "{err}");
        assert!(err.contains("nothing was changed"), "{err}");
        assert!(!err.contains("reset"), "{err}");
    }

    #[test]
    fn a_working_stored_key_is_never_replaced() {
        let backup_key_bytes = key(2);
        let opened = read_backup(&backup(&backup_key_bytes, "correct horse battery").1, "correct horse battery").unwrap();
        // If a probe ever said a different stored key opens the same data, it is refused rather than replaced.
        let probe = |_: &Key| Ok(SealedProbe { checked: 1, first_failure: None });
        let err = decide_restore(Some(&key(3)), true, opened, &probe).unwrap_err();
        assert!(err.contains("already has a Vault key") && err.contains("nothing was changed"), "{err}");
    }

    #[test]
    fn a_stored_key_that_opens_no_sealed_row_does_not_stand_in_the_way() {
        // After a key reset, before anything is sealed with the new key: the old key's backup still opens the
        // Vault entries left behind, and the new key has nothing to lose.
        let opened = read_backup(&backup(&key(2), "correct horse battery").1, "correct horse battery").unwrap();
        let probe = |k: &Key| Ok(SealedProbe { checked: usize::from(k[0] == 2), first_failure: None });
        let d = decide_restore(Some(&key(3)), true, opened, &probe).unwrap();
        assert!(matches!(d, Decision::Install { replaced: true, checked: 1 }));
    }

    #[test]
    fn a_wrong_stored_key_that_does_not_open_the_data_is_replaced() {
        let k = key(3);
        let opened = read_backup(&backup(&k, "correct horse battery").1, "correct horse battery").unwrap();
        // Sealed rows are sealed with key 3: the backup opens them, the stored key 2 does not.
        let probe = sealed_with([3u8; 32]);
        let d = decide_restore(Some(&key(2)), true, opened, &probe).unwrap();
        assert!(matches!(d, Decision::Install { replaced: true, checked: 1 }));
    }

    #[test]
    fn a_damaged_stored_key_is_replaced_by_a_backup_that_opens_the_data() {
        let k = key(3);
        let opened = read_backup(&backup(&k, "correct horse battery").1, "correct horse battery").unwrap();
        // A stored item that does not decode as a key is passed as `None` with `had_stored = true`.
        let probe = sealed_with([3u8; 32]);
        let d = decide_restore(None, true, opened, &probe).unwrap();
        assert!(matches!(d, Decision::Install { replaced: true, checked: 1 }));
    }

    #[test]
    fn with_nothing_sealed_a_different_stored_key_is_replaced_harmlessly() {
        let k = key(3);
        let opened = read_backup(&backup(&k, "correct horse battery").1, "correct horse battery").unwrap();
        let probe: fn(&Key) -> Result<SealedProbe, String> = none_sealed;
        let d = decide_restore(Some(&key(2)), true, opened, &probe).unwrap();
        assert!(matches!(d, Decision::Install { replaced: true, checked: 0 }));
    }

    #[test]
    fn a_refused_outcome_is_one_short_line() {
        let out = refused_outcome("this backup does not match the sealed data on this machine (could not open a Vault entry): nothing was changed\nsecond line");
        assert!(out.starts_with("refused: this backup does not match"));
        assert!(!out.contains('\n'));
    }
}

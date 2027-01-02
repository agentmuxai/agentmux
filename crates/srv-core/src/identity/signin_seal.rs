// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A harness sign-in sealed with the Vault key, materialized only for a run
//! (SPEC_HARNESS_SIGN_IN_ENCRYPTED_AT_REST_2026_12_13.md).
//!
//! The file the CLI writes is plaintext. This module seals it into
//! `db_sealed_signins` with the Vault key (`backend::vault::seal`, the same
//! ChaCha20-Poly1305 and AAD discipline, with an AAD of
//! `signin:<provider>:<account>:<role>` so a value can't be moved between
//! accounts), writes it to the account home only while an agent of that
//! account runs, re-seals every refresh write, and deletes it when the last
//! run ends. A marker next to the path (`auth.json.sealed`) tells the status
//! probe that a sealed sign-in exists while the file is not materialized; it
//! holds no secret.
//!
//! The journal (`db_signin_materialized`) is what the startup sweep and the
//! 15 s reconcile use to put a file left behind (a crash, a kill) back sealed.
//! Codex is the first harness; the paths table grows per harness.
//!
//! **A file is only deleted after its sealed put succeeded and opened back.**
//! A failed seal (the Vault key is unavailable, a write error) leaves the file
//! and its journal row for the next pass; losing a login to a seal bug would be
//! worse than leaving it plaintext for another cycle.

use std::collections::BTreeMap;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::backend::storage::store::Store;
use crate::backend::vault::seal::{self, Parts};

/// One file a provider keeps its sign-in in: role, path under the account home.
struct SignInFile {
    provider: &'static str,
    role: &'static str,
    file: &'static str,
}

const FILES: &[SignInFile] = &[SignInFile { provider: "codex", role: "codex-auth", file: "auth.json" }];

/// A journal row younger than this is not released: spawn materializes before the controller says
/// RUNNING, and a reconcile tick in that window must not delete the file under the starting CLI.
const RELEASE_GRACE_MS: i64 = 60_000;

fn file_of(provider: &str, role: &str) -> Option<&'static str> {
    FILES.iter().find(|f| f.provider == provider && f.role == role).map(|f| f.file)
}

/// The marker that says a sealed record exists while the file does not.
fn marker(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".sealed");
    PathBuf::from(name)
}

fn aad(provider: &str, account_id: &str, role: &str) -> String {
    format!("signin:{provider}:{account_id}:{role}")
}

/// The associated data of a sealed sign-in, for a restore checking its candidate key.
pub(crate) fn aad_of(provider: &str, account_id: &str, role: &str) -> String {
    aad(provider, account_id, role)
}

fn parts(text: &str) -> Parts {
    Parts(BTreeMap::from([("file".to_string(), text.to_string())]))
}

/// Seals `text` with the Vault key. A key is created only while the Vault has no entries, as every
/// other caller does: minting one over an existing Vault would make its entries unopenable.
fn seal_text(store: &Store, provider: &str, account_id: &str, role: &str, text: &str) -> Result<Vec<u8>, String> {
    // Create a key only while the Vault has no entries (as the Vault's other callers do); if the
    // count cannot be read, do not create one.
    let create = store.vault_count().map(|n| n == 0).unwrap_or(false);
    let key = seal::key(create)?;
    seal::seal(&key, &aad(provider, account_id, role), &parts(text))
}

fn open_text(provider: &str, account_id: &str, role: &str, sealed: &[u8]) -> Result<String, String> {
    let key = seal::key(false)?;
    let opened = seal::open(&key, &aad(provider, account_id, role), sealed)?;
    opened.get("file").map(str::to_string).ok_or_else(|| "the sealed sign-in holds no file".to_string())
}

fn write_secret(path: &Path, bytes: &[u8]) -> bool {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if std::fs::write(path, bytes).is_err() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).is_err() {
            return false;
        }
    }
    true
}

fn read_text(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok().filter(|s| !s.trim().is_empty())
}

/// What sealing the file at `path` came to.
enum Sealed {
    /// There is no file to seal.
    NoFile,
    /// The sealed value was stored and opened back to the same bytes.
    Stored,
    /// It was not stored (no key, a write error, or it did not open back): keep the file.
    Failed,
}

fn seal_path(store: &Store, provider: &str, account_id: &str, role: &str, path: &Path) -> Sealed {
    let _writing = crate::backend::vault::write_lock();
    // Only a file that is really not there is NoFile: a read error (a truncation, a sharing or permission
    // error) must keep the sealed record and the journal row for recovery, not delete the last copy.
    let text = match std::fs::read(path) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) if !text.trim().is_empty() => text,
            _ => {
                tracing::warn!(target: "identity", provider, account_id, role, "sign-in: the file is empty or not text; keeping the sealed record");
                return Sealed::Failed;
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Sealed::NoFile,
        Err(e) => {
            tracing::warn!(target: "identity", provider, account_id, role, error = %e, "sign-in: could not read the file; keeping the sealed record");
            return Sealed::Failed;
        }
    };
    let sealed = match seal_text(store, provider, account_id, role, &text) {
        Ok(sealed) => sealed,
        Err(e) => {
            tracing::warn!(target: "identity", provider, account_id, role, error = %e, "sign-in: could not seal the file; keeping it");
            return Sealed::Failed;
        }
    };
    match open_text(provider, account_id, role, &sealed) {
        Ok(back) if back == text => {}
        _ => {
            tracing::warn!(target: "identity", provider, account_id, role, "sign-in: the sealed value did not open back; keeping the file");
            return Sealed::Failed;
        }
    }
    match store.sealed_signin_put(provider, account_id, role, &sealed) {
        Ok(()) => {
            // The file goes away between runs; the account's id is made from the workspace it names.
            if let Some(dir) = path.parent().filter(|_| provider == "codex") {
                crate::identity::account_identity_files::keep_codex_workspace(dir, &text);
            }
            Sealed::Stored
        }
        Err(e) => {
            tracing::warn!(target: "identity", provider, account_id, role, error = %e, "sign-in: could not store the sealed value; keeping the file");
            Sealed::Failed
        }
    }
}

/// The Codex config setting that keeps the CLI on the file store (never the
/// keyring: that would ask the person, which the spec forbids). The setting is
/// a top-level TOML key, so it goes before the first `[table]` header; a
/// same-named key inside a table neither counts as present nor is replaced.
pub fn ensure_file_store(dir: &Path) {
    let path = dir.join("config.toml");
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let setting = "cli_auth_credentials_store = \"file\"";
    let lines: Vec<&str> = existing.lines().collect();
    let first_table = lines.iter().position(|l| l.trim_start().starts_with('['));
    let top = first_table.unwrap_or(lines.len());
    let mut out: Vec<String> = Vec::with_capacity(lines.len() + 1);
    let mut found = false;
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if i < top && trimmed.starts_with("cli_auth_credentials_store") && !trimmed.starts_with('#') {
            out.push(setting.to_string());
            found = true;
        } else {
            out.push((*line).to_string());
        }
    }
    if !found {
        let at = first_table.unwrap_or(out.len());
        out.insert(at, setting.to_string());
    }
    let mut text = out.join("\n");
    if !text.ends_with('\n') {
        text.push('\n');
    }
    if text != existing {
        if !write_secret(&path, text.as_bytes()) {
            tracing::warn!(target: "identity", dir = %dir.display(), "sign-in: could not write the Codex file-store setting");
        }
    }
}

/// Whether this provider's sign-in is sealed at rest, so its account home may hold no file.
pub fn seals(provider: &str) -> bool {
    FILES.iter().any(|f| f.provider == provider)
}

/// Whether `provider` has any sealed sign-in for `account_id`.
pub fn is_sealed(store: &Store, provider: &str, account_id: &str) -> bool {
    store.sealed_signin_any(provider, account_id).unwrap_or(false)
}

fn clear_record(store: &Store, provider: &str, account_id: &str, dir: &Path) {
    for f in FILES.iter().filter(|f| f.provider == provider) {
        let _ = store.sealed_signin_delete(provider, account_id, f.role);
        let _ = store.signin_materialized_delete(provider, account_id, f.role);
        // The file is not touched here: this is the CLI's own sign-out, and a file that is back
        // (remove-and-create, a rename-over) is checked by the caller before it gets here.
        let _ = std::fs::remove_file(marker(&dir.join(f.file)));
    }
}

/// Writes the marker that says a sealed record exists while the file does not. `false` when the
/// marker could not be written: the caller then keeps the file, since without the marker a later
/// removal would look like a sign-out.
fn mark_sealed(store: &Store, provider: &str, account_id: &str, role: &str, path: &Path) -> bool {
    if store.sealed_signin_get(provider, account_id, role).ok().flatten().is_some() {
        return write_secret(&marker(path), b"{\"sealed\":true}");
    }
    false
}

/// Unseals a sealed sign-in into the account home for a run. Also migrates a
/// plaintext file that has no record yet (seal, verify, then write it back).
/// A file no run has open is newer than the record (a sign-in made just before
/// this run): it is sealed first, so it is never written over with an older one.
/// `Ok(false)` when there is nothing sealed and nothing to migrate.
pub fn materialize(store: &Store, provider: &str, account_id: &str, dir: &Path) -> Result<bool, String> {
    let _writing = crate::backend::vault::write_lock();
    if !FILES.iter().any(|f| f.provider == provider) {
        return Ok(false);
    }
    for f in FILES.iter().filter(|f| f.provider == provider) {
        if store.sealed_signin_get(provider, account_id, f.role).map_err(|e| e.to_string())?.is_some() {
            continue;
        }
        let path = dir.join(f.file);
        if let Some(text) = read_text(&path) {
            let sealed = seal_text(store, provider, account_id, f.role, &text)?;
            if open_text(provider, account_id, f.role, &sealed)? != text {
                return Err("the migrated sign-in did not open back; kept the file".to_string());
            }
            store.sealed_signin_put(provider, account_id, f.role, &sealed).map_err(|e| e.to_string())?;
        }
    }
    // A file another agent of the account already has open is left as the CLI wrote it: rewriting it
    // would truncate a file the CLI may be reading, and could put an older value over a fresh refresh.
    let already_materialized: std::collections::HashSet<String> = store
        .signin_materialized_list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|(p, a, _, _, _)| p == provider && a == account_id)
        .map(|(_, _, role, _, _)| role)
        .collect();
    let mut any = false;
    for f in FILES.iter().filter(|f| f.provider == provider) {
        let path = dir.join(f.file);
        if !already_materialized.contains(f.role) && read_text(&path).is_some() && matches!(seal_path(store, provider, account_id, f.role, &path), Sealed::Failed) {
            return Err("a newer sign-in could not be sealed; kept the file".to_string());
        }
        let Some(sealed) = store.sealed_signin_get(provider, account_id, f.role).map_err(|e| e.to_string())? else { continue };
        if already_materialized.contains(f.role) && read_text(&path).is_some() {
            // Restart the release grace for this run: the row's timestamp is what keeps a reconcile tick from
            // deleting the file under a CLI that just started and is not yet reported RUNNING.
            store
                .signin_materialized_put(provider, account_id, f.role, &dir.to_string_lossy())
                .map_err(|e| e.to_string())?;
            any = true;
            continue;
        }
        let text = open_text(provider, account_id, f.role, &sealed)?;
        // The journal row goes in before the plaintext exists: a crash between the two would otherwise
        // leave a readable file no sweep knows about.
        store
            .signin_materialized_put(provider, account_id, f.role, &dir.to_string_lossy())
            .map_err(|e| e.to_string())?;
        if !write_secret(&path, text.as_bytes()) {
            return Err("the sign-in could not be written to its account home".to_string());
        }
        let _ = std::fs::remove_file(marker(&path));
        any = true;
    }
    if any && provider == "codex" {
        ensure_file_store(dir);
    }
    Ok(any)
}

/// Re-seals a file a CLI just rewrote, keeping it materialized for the run.
/// A file with no record and no journal row is a fresh login: seal it, then take
/// the plaintext away.
pub fn resync(store: &Store, provider: &str, account_id: &str, dir: &Path) -> Result<(), String> {
    let _writing = crate::backend::vault::write_lock();
    let materialized = store
        .signin_materialized_list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .any(|(p, a, _, _, _)| p == provider && a == account_id);
    for f in FILES.iter().filter(|f| f.provider == provider) {
        let path = dir.join(f.file);
        match seal_path(store, provider, account_id, f.role, &path) {
            Sealed::Stored => {
                if materialized {
                    store.signin_materialized_put(provider, account_id, f.role, &dir.to_string_lossy()).map_err(|e| e.to_string())?;
                    let _ = std::fs::remove_file(marker(&path));
                } else {
                    // The marker goes in before the file comes out (see `release`).
                    if !mark_sealed(store, provider, account_id, f.role, &path) {
                        return Err("the sealed sign-in marker could not be written; keeping the file".to_string());
                    }
                    let _ = std::fs::remove_file(&path);
                }
            }
            Sealed::Failed => return Err("a sign-in write could not be sealed; keeping the file".to_string()),
            Sealed::NoFile => {}
        }
    }
    Ok(())
}

/// Seals the current file (if any), deletes it and clears the journal row: the
/// last run of the account ended. A file that is gone with no marker is the
/// CLI's own sign-out, so the record goes too.
pub fn release(store: &Store, provider: &str, account_id: &str, dir: &Path) -> Result<(), String> {
    let _writing = crate::backend::vault::write_lock();
    for f in FILES.iter().filter(|f| f.provider == provider) {
        let path = dir.join(f.file);
        match seal_path(store, provider, account_id, f.role, &path) {
            Sealed::Stored => {
                // The marker goes in before the file comes out: without it, a later removal would
                // look like the CLI's sign-out and drop the record.
                if !mark_sealed(store, provider, account_id, f.role, &path) {
                    return Err("the sealed sign-in marker could not be written; the file and its journal row are kept".to_string());
                }
                let _ = std::fs::remove_file(&path);
                store.signin_materialized_delete(provider, account_id, f.role).map_err(|e| e.to_string())?;
            }
            Sealed::Failed => return Err("the sign-in could not be sealed; the file and its journal row are kept".to_string()),
            Sealed::NoFile => {
                // The CLI signed out, or a release wrote the marker and stopped before clearing this
                // row. With a marker the record is the only copy: keep it.
                if !marker(&path).is_file() {
                    let _ = store.sealed_signin_delete(provider, account_id, f.role);
                    let _ = std::fs::remove_file(marker(&path));
                }
                let _ = store.signin_materialized_delete(provider, account_id, f.role);
            }
        }
    }
    Ok(())
}

/// The startup sweep: every file the journal says was on disk (a crash, a
/// kill, a power loss) is sealed and deleted now. A row whose file cannot be
/// sealed is kept for the next start, and its file is left in place.
pub fn sweep_startup(store: &Store) -> usize {
    let rows = store.signin_materialized_list().unwrap_or_default();
    let mut done = 0;
    for (provider, account_id, role, dir, _at) in rows {
        let Some(file) = file_of(&provider, &role) else {
            let _ = store.signin_materialized_delete(&provider, &account_id, &role);
            continue;
        };
        let dir = PathBuf::from(dir);
        let path = dir.join(file);
        match seal_path(store, &provider, &account_id, &role, &path) {
            Sealed::Stored => {
                if !mark_sealed(store, &provider, &account_id, &role, &path) {
                    tracing::warn!(target: "identity", provider, account_id, "sign-in: startup sweep could not write the marker; keeping the file for the next start");
                    continue;
                }
                let _ = std::fs::remove_file(&path);
                let _ = store.signin_materialized_delete(&provider, &account_id, &role);
                done += 1;
            }
            Sealed::NoFile => {
                // A row with no file is a materialize that stopped before writing (the row goes in
                // first) or a sign-out the watcher did not see; the sealed record is the only copy
                // either way, so keep it and drop the row.
                let _ = store.signin_materialized_delete(&provider, &account_id, &role);
            }
            Sealed::Failed => {
                tracing::warn!(target: "identity", provider, account_id, "sign-in: startup sweep could not seal; keeping the file for the next start");
            }
        }
    }
    done
}

/// Releases every materialized file whose account has no run in `in_use`
/// (the account-home paths a running agent is bound to) and whose journal row is
/// older than the grace period. A row that cannot be sealed is kept and retried.
pub fn release_unused(store: &Store, in_use: &HashSet<String>) {
    release_unused_after(store, in_use, RELEASE_GRACE_MS);
}

fn release_unused_after(store: &Store, in_use: &HashSet<String>, grace_ms: i64) {
    let now = agentmux_common::time::now_ms();
    for (provider, account_id, role, dir, at) in store.signin_materialized_list().unwrap_or_default() {
        if in_use.contains(&dir) || now.saturating_sub(at) < grace_ms {
            continue;
        }
        let Some(file) = file_of(&provider, &role) else { continue };
        let path = Path::new(&dir).join(file);
        match seal_path(store, &provider, &account_id, &role, &path) {
            Sealed::Stored => {
                if !mark_sealed(store, &provider, &account_id, &role, &path) {
                    tracing::warn!(target: "identity", provider, account_id, "sign-in: could not write the marker for an idle file; keeping it for the next pass");
                    continue;
                }
                let _ = std::fs::remove_file(&path);
                let _ = store.signin_materialized_delete(&provider, &account_id, &role);
            }
            Sealed::NoFile => {
                // A row with no file is a materialize that stopped before writing (the row goes in
                // first) or a sign-out the watcher did not see; the sealed record is the only copy
                // either way, so keep it and drop the row.
                let _ = store.signin_materialized_delete(&provider, &account_id, &role);
            }
            Sealed::Failed => {
                tracing::warn!(target: "identity", provider, account_id, "sign-in: could not seal an idle file; keeping it for the next pass");
            }
        }
    }
}

/// The CLI deleted its file: a sign-out. Drop the sealed record and the journal
/// row so the next run starts signed out. A file that exists again (the CLI's
/// remove-and-create, or a rename-over) is not a sign-out: nothing is touched.
pub fn forget_if_signed_out(store: &Store, provider: &str, account_id: &str, dir: &Path) {
    if has_sealed_marker(dir) {
        return;
    }
    if dir.join("auth.json").exists() {
        return;
    }
    clear_record(store, provider, account_id, dir);
}

/// The marker check the status probe uses: a sealed sign-in exists while the
/// plaintext file does not. Reads no value.
pub fn has_sealed_marker(dir: &Path) -> bool {
    marker(&dir.join("auth.json")).is_file()
}

#[cfg(test)]
#[path = "signin_seal_tests.rs"]
mod tests;

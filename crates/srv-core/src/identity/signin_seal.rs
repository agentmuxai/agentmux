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

fn parts(text: &str) -> Parts {
    Parts(BTreeMap::from([("file".to_string(), text.to_string())]))
}

fn seal_text(provider: &str, account_id: &str, role: &str, text: &str) -> Result<Vec<u8>, String> {
    let key = seal::key(true)?;
    seal::seal(&key, &aad(provider, account_id, role), &parts(text))
}

fn open_text(provider: &str, account_id: &str, role: &str, sealed: &[u8]) -> Result<String, String> {
    let key = seal::key(false)?;
    let opened = seal::open(&key, &aad(provider, account_id, role), sealed)?;
    opened.get("file").map(str::to_string).ok_or_else(|| "the sealed sign-in holds no file".to_string())
}

fn write_secret(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(path, bytes).ok();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
}

fn read_text(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok().filter(|s| !s.trim().is_empty())
}

/// Seals one role of an account if its file exists and no record does; the
/// caller materializes it after. Idempotent.
fn migrate(store: &Store, provider: &str, account_id: &str, dir: &Path) -> Result<(), String> {
    for f in FILES.iter().filter(|f| f.provider == provider) {
        if store.sealed_signin_get(provider, account_id, f.role).map_err(|e| e.to_string())?.is_some() {
            continue;
        }
        let path = dir.join(f.file);
        let Some(text) = read_text(&path) else { continue };
        let sealed = seal_text(provider, account_id, f.role, &text)?;
        // Open it back before anything is dropped: a seal bug must not cost
        // the login.
        let back = open_text(provider, account_id, f.role, &sealed)?;
        if back != text {
            return Err("the sealed sign-in did not open back to the file; kept the file".to_string());
        }
        store.sealed_signin_put(provider, account_id, f.role, &sealed).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The Codex config setting that keeps the CLI on the file store (never the
/// keyring: that would ask the person, which the spec forbids). Merges into an
/// existing config rather than replacing it.
pub fn ensure_file_store(dir: &Path) {
    let path = dir.join("config.toml");
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let setting = "cli_auth_credentials_store = \"file\"";
    let mut out: String = existing
        .lines()
        .map(|line| {
            let trimmed = line.trim_start();
            if trimmed.starts_with("cli_auth_credentials_store") && !trimmed.starts_with('#') {
                setting.to_string()
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let has = out.lines().any(|l| l.trim_start().starts_with("cli_auth_credentials_store"));
    if !has {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(setting);
        out.push('\n');
    }
    if out != existing {
        write_secret(&path, out.as_bytes());
    }
}

/// Whether `provider` has any sealed sign-in for `account_id`.
pub fn is_sealed(store: &Store, provider: &str, account_id: &str) -> bool {
    store.sealed_signin_any(provider, account_id).unwrap_or(false)
}

/// Unseals a sealed sign-in into the account home for a run. Also migrates a
/// plaintext file that has no record yet (seal, verify, then write it back).
/// `Ok(false)` when there is nothing sealed and nothing to migrate.
pub fn materialize(store: &Store, provider: &str, account_id: &str, dir: &Path) -> Result<bool, String> {
    if !FILES.iter().any(|f| f.provider == provider) {
        return Ok(false);
    }
    migrate(store, provider, account_id, dir)?;
    let mut any = false;
    for f in FILES.iter().filter(|f| f.provider == provider) {
        let Some(sealed) = store.sealed_signin_get(provider, account_id, f.role).map_err(|e| e.to_string())? else { continue };
        let text = open_text(provider, account_id, f.role, &sealed)?;
        let path = dir.join(f.file);
        write_secret(&path, text.as_bytes());
        let _ = std::fs::remove_file(marker(&path));
        store
            .signin_materialized_put(provider, account_id, f.role, &dir.to_string_lossy())
            .map_err(|e| e.to_string())?;
        any = true;
    }
    if any && provider == "codex" {
        ensure_file_store(dir);
    }
    Ok(any)
}

/// Re-seals a file a CLI just rewrote, keeping it materialized for the run.
/// Called from the sign-in watcher after every write; a file with no record
/// and no journal row is left alone (it is not an account we manage yet).
pub fn resync(store: &Store, provider: &str, account_id: &str, dir: &Path) -> Result<(), String> {
    let materialized = store
        .signin_materialized_list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .any(|(p, a, _, _)| p == provider && a == account_id);
    let sealed_exists = FILES
        .iter()
        .filter(|f| f.provider == provider)
        .any(|f| store.sealed_signin_get(provider, account_id, f.role).ok().flatten().is_some());
    if !materialized && !sealed_exists {
        // A fresh login wrote the file for the first time: seal it and take the
        // plaintext away (no run is holding this account: the journal has no row).
        for f in FILES.iter().filter(|f| f.provider == provider) {
            let path = dir.join(f.file);
            let Some(text) = read_text(&path) else { continue };
            let sealed = seal_text(provider, account_id, f.role, &text)?;
            if open_text(provider, account_id, f.role, &sealed)? != text {
                return Err("a new sign-in could not be sealed: it did not open back".to_string());
            }
            store.sealed_signin_put(provider, account_id, f.role, &sealed).map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(&path);
            write_secret(&marker(&path), b"{\"sealed\":true}");
        }
        return Ok(());
    }
    for f in FILES.iter().filter(|f| f.provider == provider) {
        let path = dir.join(f.file);
        let Some(text) = read_text(&path) else { continue };
        let sealed = seal_text(provider, account_id, f.role, &text)?;
        let back = open_text(provider, account_id, f.role, &sealed)?;
        if back != text {
            return Err("a refresh could not be sealed: it did not open back".to_string());
        }
        store.sealed_signin_put(provider, account_id, f.role, &sealed).map_err(|e| e.to_string())?;
        store.signin_materialized_put(provider, account_id, f.role, &dir.to_string_lossy()).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(marker(&path));
    }
    Ok(())
}

/// Seals the current file (if any), deletes it and clears the journal row:
/// the last run of the account ended, or the account is being removed.
pub fn release(store: &Store, provider: &str, account_id: &str, dir: &Path) -> Result<(), String> {
    for f in FILES.iter().filter(|f| f.provider == provider) {
        let path = dir.join(f.file);
        if let Some(text) = read_text(&path) {
            let sealed = seal_text(provider, account_id, f.role, &text)?;
            let back = open_text(provider, account_id, f.role, &sealed)?;
            if back == text {
                store.sealed_signin_put(provider, account_id, f.role, &sealed).map_err(|e| e.to_string())?;
            }
        }
        let _ = std::fs::remove_file(&path);
        if store.sealed_signin_get(provider, account_id, f.role).ok().flatten().is_some() {
            write_secret(&marker(&path), b"{\"sealed\":true}");
        }
        store.signin_materialized_delete(provider, account_id, f.role).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The startup sweep: every file the journal says was on disk (a crash, a
/// kill, a power loss) is sealed and deleted now. Safe to call every start.
pub fn sweep_startup(store: &Store) -> usize {
    let rows = store.signin_materialized_list().unwrap_or_default();
    let mut done = 0;
    for (provider, account_id, role, dir) in rows {
        let Some(file) = file_of(&provider, &role) else {
            let _ = store.signin_materialized_delete(&provider, &account_id, &role);
            continue;
        };
        let dir = PathBuf::from(dir);
        let path = dir.join(file);
        if let Some(text) = read_text(&path) {
            if let Ok(sealed) = seal_text(&provider, &account_id, &role, &text) {
                if open_text(&provider, &account_id, &role, &sealed).ok().as_deref() == Some(text.as_str()) {
                    let _ = store.sealed_signin_put(&provider, &account_id, &role, &sealed);
                }
            }
            let _ = std::fs::remove_file(&path);
        }
        if store.sealed_signin_get(&provider, &account_id, &role).ok().flatten().is_some() {
            write_secret(&marker(&path), b"{\"sealed\":true}");
        }
        let _ = store.signin_materialized_delete(&provider, &account_id, &role);
        done += 1;
    }
    done
}

/// Releases every materialized file whose account has no run in `in_use`
/// (the set of account-home paths a running agent is bound to). Called from
/// the sign-in watcher's 15 s reconcile.
pub fn release_unused(store: &Store, in_use: &HashSet<String>) {
    for (provider, account_id, role, dir) in store.signin_materialized_list().unwrap_or_default() {
        if in_use.contains(&dir) {
            continue;
        }
        let Some(file) = file_of(&provider, &role) else { continue };
        let path = Path::new(&dir).join(file);
        if let Some(text) = read_text(&path) {
            if let Ok(sealed) = seal_text(&provider, &account_id, &role, &text) {
                if open_text(&provider, &account_id, &role, &sealed).ok().as_deref() == Some(text.as_str()) {
                    let _ = store.sealed_signin_put(&provider, &account_id, &role, &sealed);
                }
            }
            let _ = std::fs::remove_file(&path);
        }
        if store.sealed_signin_get(&provider, &account_id, &role).ok().flatten().is_some() {
            write_secret(&marker(&path), b"{\"sealed\":true}");
        }
        let _ = store.signin_materialized_delete(&provider, &account_id, &role);
    }
}

/// A sign-out (the CLI deleted its file) drops the sealed record, so the next
/// run starts signed out. A release writes the marker first, and a journal row
/// means a run is holding the account: neither is a sign-out.
pub fn forget_if_signed_out(store: &Store, provider: &str, account_id: &str, dir: &Path) {
    if has_sealed_marker(dir) {
        return;
    }
    let materialized = store
        .signin_materialized_list()
        .map_err(|_| ())
        .ok()
        .is_some_and(|rows| rows.iter().any(|(p, a, _, _)| p == provider && a == account_id));
    if materialized {
        return;
    }
    for f in FILES.iter().filter(|f| f.provider == provider) {
        let _ = store.sealed_signin_delete(provider, account_id, f.role);
    }
}

/// The marker check the status probe uses: a sealed sign-in exists while the
/// plaintext file does not. Reads no value.
pub fn has_sealed_marker(dir: &Path) -> bool {
    marker(&dir.join("auth.json")).is_file()
}

#[cfg(test)]
#[path = "signin_seal_tests.rs"]
mod tests;

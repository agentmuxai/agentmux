// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which secret store holds the Vault key: a small record beside the identity store with that store's name and the key's
//! public fingerprint, never the key. Two builds can share one home and keep their keys in different places, so a reset
//! ([`super::key_reset`]) is refused from a build other than the one the record names.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use agentmux_common::server_kind::{server_kind, ServerKind};
use serde::{Deserialize, Serialize};

use super::seal::{self, Key};
use crate::backend::storage::seal_probe;
use crate::backend::storage::store::Store;
use crate::backend::update::check::install_kind;
use crate::backend::update::install::{HeadlessManager, InstallKind};
use crate::identity::secret_store;

/// The record's file name, in the identity store's folder.
pub const FILE: &str = "vault-key-holder.json";

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Holder {
    held_in: String,
    fingerprint: String,
}

/// The identity store's folder, once the server has opened it.
static BESIDE: Mutex<Option<PathBuf>> = Mutex::new(None);
/// This process made or restored the key, so its store is the one to name.
static OURS: AtomicBool = AtomicBool::new(false);

fn beside() -> Option<PathBuf> {
    BESIDE.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Called once the identity store is open: from then on every key made, read or restored is noted beside it, and a key
/// this process already holds is noted now.
pub fn keep_beside(identity: &Store) {
    let Some(dir) = seal_probe::store_db_path(identity).and_then(|p| p.parent().map(Path::to_path_buf)) else { return };
    *BESIDE.lock().unwrap_or_else(|p| p.into_inner()) = Some(dir);
    if let Some(key) = seal::cached() {
        note(&key, OURS.load(Ordering::SeqCst));
    }
}

/// The Vault key was made, read or restored. One made or restored here (`ours`) replaces what the record names; one only
/// read does not replace another store's.
pub(super) fn note(key: &Key, ours: bool) {
    if ours {
        OURS.store(true, Ordering::SeqCst);
    }
    let Some(dir) = beside() else { return };
    let holder = Holder { held_in: secret_store::place_of(seal::KEY_ID), fingerprint: super::key_backup::key_check(key) };
    if let Err(e) = record(&dir, holder, ours) {
        tracing::warn!(error = %e, "vault: couldn't record where the Vault key is kept");
    }
}

/// What the record says; `Ok(None)` when there is none.
fn read(dir: &Path) -> Result<Option<Holder>, String> {
    match std::fs::read(dir.join(FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn record(dir: &Path, holder: Holder, ours: bool) -> Result<(), String> {
    match read(dir) {
        Ok(Some(had)) if had == holder || (!ours && had.held_in != holder.held_in) => return Ok(()),
        Err(_) if !ours => return Ok(()),
        _ => {}
    }
    let bytes = serde_json::to_vec_pretty(&holder).map_err(|e| e.to_string())?;
    super::key_backup::write_private(&dir.join(FILE), &bytes)
}

/// The end of a message that says the Vault key is missing: empty, unless the record names the other kind of store than
/// this process uses, and then where the key is and, for a Headless server, the command that puts it on that store.
pub(crate) fn where_it_is() -> String {
    beside()
        .and_then(|dir| elsewhere(&dir, &secret_store::place_of(seal::KEY_ID), server_kind(), &install_kind()))
        .unwrap_or_default()
}

fn elsewhere(dir: &Path, here: &str, kind: ServerKind, install: &InstallKind) -> Option<String> {
    let store = |place: &str| if place.starts_with("the system keychain") { "keychain" } else { "file" };
    let had = read(dir).ok()??;
    let flag = store(&had.held_in);
    (flag != store(here)).then(|| format!(". It is kept in {}{}", had.held_in, advice(kind, install, flag)))
}

/// What to run to start this server on the store `flag`; nothing where no command of ours does that.
fn advice(kind: ServerKind, install: &InstallKind, flag: &str) -> String {
    use HeadlessManager::{Direct, Launchd, Systemd, Task};
    if kind != ServerKind::Headless {
        return String::new();
    }
    match install {
        // A login service reads the saved settings, and `start` ignores flags while one is installed.
        InstallKind::HeadlessUser { manager: Systemd | Launchd | Task, .. } => {
            format!(": run `agentmux setup --secret-store {flag}`")
        }
        InstallKind::HeadlessUser { manager: Direct, .. } | InstallKind::HeadlessOther => {
            format!(": stop AgentMux Headless and start it with `agentmux start --secret-store {flag}`")
        }
        _ => String::new(),
    }
}

/// Why a reset from the secret store `here` is refused: the record names another one, or can't be read.
pub(super) fn refusal(dir: &Path, here: &str) -> Option<String> {
    match read(dir) {
        Ok(Some(had)) if had.held_in != here => Some(format!(
            "the Vault key for this data is kept in {}, and this AgentMux uses {here}: nothing was reset. Use the AgentMux that keeps it there to back the key up, or to reset it",
            had.held_in
        )),
        Ok(_) => None,
        Err(e) => Some(format!("the record of where the Vault key is kept ({FILE}) can't be read ({e}), so nothing was reset")),
    }
}

#[cfg(test)]
#[path = "key_holder_tests.rs"]
mod tests;

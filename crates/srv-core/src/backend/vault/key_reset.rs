// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The person-initiated reset of a lost Vault key (`SPEC_VAULT_KEY_RESET_2026_12_22.md`).
//!
//! Offered only when the Vault key can't be had from anywhere: this process holds none and the secret store has
//! none that decodes. A key that can't be **read** (a locked or refused store) is not a lost one. On the person's
//! yes, what is sealed with the lost key is discarded (its sealed text written to one file first) and a new key is
//! made. The Vault's entries are kept as they are: they can't be opened, and stay listed. Never automatic; the
//! only caller is the host's route, behind the person's own confirm.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::seal::{self, Key};
use crate::backend::storage::seal_discard::{self, What};
use crate::backend::storage::seal_probe::{self, ProbePaths};
use crate::backend::storage::store::Store;
use crate::identity::secret_store;

/// The name, before the time, of the file the discarded sealed text is written to.
pub const KEPT_PREFIX: &str = "vault-key-reset-";

/// What a reset would do, for the panel that asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Offer {
    /// How many rows of each kind are discarded.
    pub discards: BTreeMap<What, usize>,
    /// How many Vault entries stay, unopenable.
    pub vault_entries: i64,
}

/// What a reset did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Done {
    pub discarded: BTreeMap<What, usize>,
    pub vault_entries: i64,
    /// The file, beside the identity store, that holds the discarded sealed text; none when nothing was discarded.
    pub kept_file: Option<String>,
}

/// Why a reset is refused: only a key that can't be had from anywhere is reset.
fn refusal(held: bool, stored: Option<&Key>) -> Option<&'static str> {
    if held {
        Some("this AgentMux still holds the Vault key, so nothing was reset: back the key up now (Vault key, under Kept by AgentMux)")
    } else if stored.is_some() {
        Some("the Vault key can be read, so nothing was reset")
    } else {
        None
    }
}

/// Whether two channels keep one Vault key: the stable one, the headless service and one with no name share it, and any
/// other channel keeps its own.
fn share_a_key(a: &str, b: &str) -> bool {
    let name = |channel| agentmux_common::data_paths::keychain_name(seal::KEY_ID, channel);
    name(a) == name(b)
}

/// The servers, by label, that hold the key of the channel `mine`. `records` are the ones recorded as running (pid,
/// channel, label); `writers` are the ones using the shared folder (pid, channel if anything says it, label), of which
/// one that has a record is judged by the record, and one whose channel nothing says is counted.
fn holders(mine: &str, records: &[(u32, String, String)], writers: &[(u32, Option<String>, String)]) -> Vec<String> {
    let recorded = records.iter().filter(|(_, channel, _)| share_a_key(mine, channel)).map(|(_, _, label)| label);
    let unrecorded = writers
        .iter()
        .filter(|(pid, channel, _)| !records.iter().any(|(r, _, _)| r == pid) && channel.as_deref().is_none_or(|c| share_a_key(mine, c)))
        .map(|(_, _, label)| label);
    let mut found: Vec<String> = recorded.chain(unrecorded).cloned().collect();
    found.sort();
    found.dedup();
    found
}

/// The other AgentMux servers running that hold this channel's Vault key: each would go on sealing with the old one.
fn running_beside() -> Vec<String> {
    let mine = std::env::var("AGENTMUX_CHANNEL").unwrap_or_default();
    let mut records = Vec::new();
    if let Some(dir) = crate::registry::resolve_shared_instances_dir() {
        let me = std::process::id();
        let others = crate::backend::instance_registry::live_instances(&dir).into_iter().filter(|r| r.pid != me);
        records.extend(others.map(|r| (r.pid, r.channel.clone(), format!("AgentMux {} ({})", r.version, r.channel))));
    }
    holders(&mine, &records, &crate::registry::shared_guard::others_running_on())
}

fn beside_refusal(others: &[String]) -> Option<String> {
    (!others.is_empty()).then(|| {
        format!(
            "{} is running on the same AgentMux data and may still hold the Vault key, so nothing was reset: back the key up from there (Vault key, under Kept by AgentMux), or close it, then try again",
            others.join(" and ")
        )
    })
}

/// Where the data sealed with this channel's key is, and no other channel's: a reset discards from there only.
fn own_scope(identity: &Store, mstore: &Store) -> ProbePaths {
    // The channel as `secret_store` reads it to name the key.
    let channel = std::env::var("AGENTMUX_CHANNEL").unwrap_or_default();
    let instance_dir = std::env::var_os("AGENTMUX_INSTANCE_DIR").map(PathBuf::from);
    seal_probe::of_channel(super::key_backup::live_scope(identity, mstore), &channel, instance_dir.as_deref())
}

/// The reset to offer, or `None` when there is nothing to reset. The secret store is not read when this process
/// holds a key, or when nothing could be sealed with one.
pub fn offer(identity: &Store, mstore: &Store) -> Result<Option<Offer>, String> {
    if seal::cached().is_some() {
        return Ok(None);
    }
    let vault_entries = identity.vault_count().map_err(|e| e.to_string())?;
    if vault_entries == 0 && !seal::sealed_data_exists() {
        return Ok(None);
    }
    let (stored, _) = seal::stored_key_fresh_or_damaged()?;
    if stored.is_some() {
        return Ok(None);
    }
    let items = seal_discard::find(&own_scope(identity, mstore), secret_store::file_store_dir())?;
    if items.is_empty() && vault_entries == 0 {
        return Ok(None);
    }
    Ok(Some(Offer { discards: seal_discard::counts(&items), vault_entries }))
}

/// Writes the sealed text of `items` to one owner-only file in `dir`, before any of it is removed.
fn keep(dir: &Path, items: &[seal_discard::Item]) -> Result<Option<String>, String> {
    if items.is_empty() {
        return Ok(None);
    }
    let name = format!("{KEPT_PREFIX}{}.json", agentmux_common::time::now_ms());
    let body = serde_json::json!({
        "format": "agentmux-vault-key-reset",
        "version": 1,
        "about": "What a Vault key reset discarded, still sealed with the old key. AgentMux never reads this file.",
        "items": items,
    });
    let bytes = serde_json::to_vec_pretty(&body).map_err(|e| format!("couldn't write the file: {e}"))?;
    super::key_backup::write_private(&dir.join(&name), &bytes)?;
    Ok(Some(name))
}

/// The reset's steps once it is allowed, with where the key goes passed in: list, keep, discard, make the new key.
/// A step that fails stops the rest, and running again finishes what is left.
fn reset_in(
    scope: &ProbePaths,
    secrets: Option<&Path>,
    keep_dir: &Path,
    vault_entries: i64,
    install: &dyn Fn(&Key) -> Result<(), String>,
) -> Result<Done, String> {
    let items = seal_discard::find(scope, secrets)?;
    let kept_file = keep(keep_dir, &items)?;
    seal_discard::discard(&items)?;
    // Before the new key, so a backup of it never has to open what stays unopenable.
    seal_discard::leave_vault_behind(scope)?;
    let key = seal::random_key()?;
    install(&key)?;
    Ok(Done { discarded: seal_discard::counts(&items), vault_entries, kept_file })
}

/// Resets the lost Vault key. `confirmed` is the person's yes.
pub fn reset(identity: &Store, mstore: &Store, confirmed: bool) -> Result<Done, String> {
    if !confirmed {
        return Err("a Vault key reset needs the person's yes: nothing was reset".to_string());
    }
    // Held from the check to the cached key, so nothing seals in between.
    let _writing = super::restore_lock();
    // A key this process holds is refused without reading the secret store.
    if let Some(refused) = refusal(seal::cached().is_some(), None) {
        return Err(refused.to_string());
    }
    let (stored, _) = seal::stored_key_fresh_or_damaged().map_err(|e| format!("{e}: nothing was reset"))?;
    if let Some(refused) = refusal(false, stored.as_ref()) {
        return Err(refused.to_string());
    }
    let keep_dir: PathBuf = seal_probe::store_db_path(identity)
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .ok_or("the identity store has no folder to keep the discarded data in: nothing was reset")?;
    if let Some(refused) = super::key_holder::refusal(&keep_dir, &secret_store::place_of(seal::KEY_ID)) {
        return Err(refused);
    }
    if let Some(refused) = beside_refusal(&running_beside()) {
        return Err(refused);
    }
    let vault_entries = identity.vault_count().map_err(|e| e.to_string())?;
    let scope = own_scope(identity, mstore);
    let done = reset_in(&scope, secret_store::file_store_dir(), &keep_dir, vault_entries, &|key| {
        super::key_backup::install_key(key)
    })?;
    seal::forget_sealed_data();
    Ok(done)
}

#[cfg(test)]
#[path = "key_reset_tests.rs"]
mod tests;

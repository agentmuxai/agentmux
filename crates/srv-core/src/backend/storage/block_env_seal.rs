// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The environment a pane starts its process with (`cmd:env` in a block's meta) is sealed at rest.
//!
//! Opening an agent copies the definition's environment, which may hold a key typed into My Agents,
//! into the pane's `cmd:env`, and `db_block` keeps it for as long as the pane exists. So every string value
//! of `cmd:env` is sealed with the Vault key when a block is written and opened when it is read, in the
//! object store's one (de)serialisation path (`mux_obj_to_json`, `mux_obj_from_json`, and the raw reads and
//! writes next to them). Nothing that reads or writes a block changes: in memory, in an event and on the
//! wire the value is the plain text it always was.
//!
//! A value is stored as `agentmux-sealed-block-env:1:<hex>` (`vault::seal`, ChaCha20-Poly1305, a random nonce, AAD
//! `block-env:<block id>:<NAME>`, so a sealed value moved to another variable or pane does not open). Every
//! non-empty string value is sealed, whatever its name: a name or value heuristic would miss an oddly named secret.
//!
//! Like the agent environments (`env_seal.rs`) the key is the one this process already holds
//! ([`seal::cached`]): a write made before it is held stays plain and the boot pass
//! (`Store::seal_agent_envs`, which seals the pane environments too) seals it. A sealed value the key can't open is returned as stored (never as
//! a blank), so a block written back keeps it.

use rusqlite::params;
use serde_json::{Map, Value};

use super::error::StoreError;
use super::store::Store;

use crate::backend::obj::OTYPE_BLOCK;
use crate::backend::vault::seal::{self, Parts};

/// The start of a sealed value.
pub(crate) const PREFIX: &str = "agentmux-sealed-block-env:1:";
/// The meta key holding the pane's environment.
const ENV_KEY: &str = "cmd:env";

/// Whether `value` is a sealed environment value.
fn is_sealed(value: &str) -> bool {
    value.starts_with(PREFIX)
}

/// What [`seal::seal`] binds a value to: its pane and variable.
fn aad(oid: &str, name: &str) -> String {
    format!("block-env:{oid}:{name}")
}

fn seal_one(key: &seal::Key, oid: &str, name: &str, value: &str) -> Result<String, String> {
    let parts = Parts(std::collections::BTreeMap::from([("v".to_string(), value.to_string())]));
    let sealed = seal::seal(key, &aad(oid, name), &parts)?;
    let cell = format!("{PREFIX}{}", hex::encode(&sealed));
    match open_one(key, oid, name, &cell) {
        Ok(back) if back == value => Ok(cell),
        _ => Err("the sealed value did not open back to what was sealed".to_string()),
    }
}

fn open_one(key: &seal::Key, oid: &str, name: &str, cell: &str) -> Result<String, String> {
    let hexed = cell.strip_prefix(PREFIX).ok_or_else(|| "not a sealed value".to_string())?;
    let bytes = hex::decode(hexed).map_err(|_| format!("the sealed value of {name} is damaged"))?;
    let parts = seal::open(key, &aad(oid, name), &bytes)?;
    parts.get("v").map(str::to_string).ok_or_else(|| format!("the sealed value of {name} holds no text"))
}

/// The block's `meta.cmd:env` object, if it has one.
fn env_of(block: &mut Value) -> Option<&mut Map<String, Value>> {
    block.get_mut("meta")?.get_mut(ENV_KEY)?.as_object_mut()
}

/// Whether serialised block `data` may hold an environment (a cheap test before any parsing).
fn may_hold_env(data: &[u8]) -> bool {
    data.windows(ENV_KEY.len()).any(|w| w == ENV_KEY.as_bytes())
}

/// Whether serialised block `data` holds a sealed value.
pub(crate) fn holds_sealed(data: &[u8]) -> bool {
    data.windows(PREFIX.len()).any(|w| w == PREFIX.as_bytes())
}

/// Seals every plain non-empty value of a block's `cmd:env` in `value` (the block as JSON), in place, when this
/// process holds the Vault key; else leaves it as it is. Returns how many it sealed. Only blocks.
pub(crate) fn seal_value(otype: &str, value: &mut Value) -> usize {
    if otype != OTYPE_BLOCK {
        return 0;
    }
    let oid = value.get("oid").and_then(Value::as_str).unwrap_or("").to_string();
    if oid.is_empty() {
        return 0;
    }
    let Some(env) = env_of(value) else {
        return 0;
    };
    if !env.values().any(|v| v.as_str().is_some_and(|s| !s.is_empty() && !is_sealed(s))) {
        return 0;
    }
    let Some(key) = seal::cached() else {
        return 0;
    };
    let mut sealed = 0;
    for (name, v) in env.iter_mut() {
        let Value::String(text) = v else { continue };
        if text.is_empty() || is_sealed(text) {
            continue;
        }
        match seal_one(&key, &oid, name, text) {
            Ok(cell) => {
                *text = cell;
                sealed += 1;
            }
            Err(e) => tracing::warn!(oid, name = name.as_str(), error = %e, "identity: a pane environment value could not be sealed; it is stored as it is"),
        }
    }
    sealed
}

/// Opens every sealed value of a block's `cmd:env` in `value`, in place. A value the key can't open stays as it
/// was stored. Only blocks.
pub(crate) fn open_value(otype: &str, value: &mut Value) {
    if otype != OTYPE_BLOCK {
        return;
    }
    let oid = value.get("oid").and_then(Value::as_str).unwrap_or("").to_string();
    let Some(env) = env_of(value) else {
        return;
    };
    if !env.values().any(|v| v.as_str().is_some_and(is_sealed)) {
        return;
    }
    let key = seal::cached();
    for (name, v) in env.iter_mut() {
        let Value::String(text) = v else { continue };
        if !is_sealed(text) {
            continue;
        }
        let opened = match &key {
            Some(key) => open_one(key, &oid, name, text),
            None => Err("the Vault key is not available".to_string()),
        };
        match opened {
            Ok(plain) => *text = plain,
            Err(e) => tracing::warn!(oid, name = name.as_str(), error = %e, "identity: a sealed pane environment value can't be opened here; it is returned as stored"),
        }
    }
}

/// `data` (a block's stored JSON) with its sealed values opened, or `None` when it holds none.
pub(crate) fn opened_bytes(data: &[u8]) -> Option<Result<Value, serde_json::Error>> {
    if !holds_sealed(data) {
        return None;
    }
    Some(serde_json::from_slice::<Value>(data).map(|mut v| {
        open_value(OTYPE_BLOCK, &mut v);
        v
    }))
}

/// How many plain non-empty values the block JSON in `data` holds in `cmd:env`.
fn plain_values(data: &[u8]) -> usize {
    if !may_hold_env(data) {
        return 0;
    }
    let Ok(mut block) = serde_json::from_slice::<Value>(data) else {
        return 0;
    };
    env_of(&mut block).map(|env| env.values().filter(|v| v.as_str().is_some_and(|s| !s.is_empty() && !is_sealed(s))).count()).unwrap_or(0)
}

impl Store {
    /// Every block that has an environment: its oid and stored data.
    fn env_blocks(conn: &rusqlite::Connection) -> Result<Vec<(String, Vec<u8>)>, StoreError> {
        let mut stmt = conn.prepare("SELECT oid, data FROM db_block WHERE instr(CAST(data AS TEXT), ?1) > 0")?;
        let rows = stmt.query_map(params![ENV_KEY], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// How many blocks hold a plain environment value, and how many hold a sealed one.
    pub(super) fn block_env_counts(&self) -> (i64, i64) {
        let conn = self.conn.lock().unwrap();
        let blocks = Self::env_blocks(&conn).unwrap_or_default();
        let plain = blocks.iter().filter(|(_, d)| plain_values(d) > 0).count() as i64;
        let sealed = blocks.iter().filter(|(_, d)| holds_sealed(d)).count() as i64;
        (plain, sealed)
    }

    /// Seals every plain environment value of every block, on the locked connection `conn`, with `key`: each block is
    /// rewritten sealed only after the sealed copy is opened back and compared with the original, and only if its stored
    /// data is still what was read. No version bump: the block is the same. Returns how many blocks it changed.
    pub(super) fn seal_stored_block_envs(conn: &rusqlite::Connection, key: &seal::Key) -> usize {
        let blocks = Self::env_blocks(conn).unwrap_or_default();
        let mut changed = 0;
        for (oid, data) in blocks {
            if plain_values(&data) == 0 {
                continue;
            }
            let Ok(mut block) = serde_json::from_slice::<Value>(&data) else { continue };
            let original = block.clone();
            if seal_value_with(key, OTYPE_BLOCK, &oid, &mut block) == 0 {
                continue;
            }
            let mut check = block.clone();
            open_value_with(key, &oid, &mut check);
            if check != original {
                tracing::warn!(oid, "identity: a pane's sealed environment did not open back to the original; it stays as it was");
                continue;
            }
            let Ok(bytes) = serde_json::to_vec(&block) else { continue };
            match conn.execute("UPDATE db_block SET data = ?1 WHERE oid = ?2 AND data = ?3", params![bytes, oid, data]) {
                Ok(n) if n > 0 => changed += 1,
                Ok(_) => {}
                Err(e) => tracing::warn!(oid, error = %e, "identity: a pane's environment could not be stored sealed; it stays as it was"),
            }
        }
        changed
    }
}

/// [`seal_value`] with the key and the block's oid given, for the boot pass.
fn seal_value_with(key: &seal::Key, otype: &str, oid: &str, value: &mut Value) -> usize {
    if otype != OTYPE_BLOCK {
        return 0;
    }
    let Some(env) = env_of(value) else {
        return 0;
    };
    let mut sealed = 0;
    for (name, v) in env.iter_mut() {
        let Value::String(text) = v else { continue };
        if text.is_empty() || is_sealed(text) {
            continue;
        }
        if let Ok(cell) = seal_one(key, oid, name, text) {
            *text = cell;
            sealed += 1;
        }
    }
    sealed
}

/// [`open_value`] with the key given.
fn open_value_with(key: &seal::Key, oid: &str, value: &mut Value) {
    let Some(env) = env_of(value) else {
        return;
    };
    for (name, v) in env.iter_mut() {
        let Value::String(text) = v else { continue };
        if is_sealed(text) {
            if let Ok(plain) = open_one(key, oid, name, text) {
                *text = plain;
            }
        }
    }
}

#[cfg(test)]
#[path = "block_env_seal_tests.rs"]
mod tests;

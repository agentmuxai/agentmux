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
pub(super) const ENV_KEY: &str = "cmd:env";

/// Whether `value` is a sealed environment value.
pub(super) fn is_sealed(value: &str) -> bool {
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

/// Runs `f` on the block's `meta.cmd:env` as a map of values, if it has one. `cmd:env` is an object, or a JSON string
/// encoding one (`blockcontroller::meta_string_map` reads both): a string form is parsed, `f` runs on it, and it is
/// written back as a string, so the shape the writer chose is kept. Anything else is left alone.
fn with_env<R>(block: &mut Value, f: impl FnOnce(&mut Map<String, Value>) -> R) -> Option<R> {
    match block.get_mut("meta")?.get_mut(ENV_KEY)? {
        Value::Object(map) => Some(f(map)),
        Value::String(text) => {
            let Ok(Value::Object(mut map)) = serde_json::from_str::<Value>(text) else {
                return None;
            };
            let result = f(&mut map);
            *text = Value::Object(map).to_string();
            Some(result)
        }
        _ => None,
    }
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
///
/// `oid` is the id the block is stored under, never the `oid` the value says: a value written under another id, or
/// with none, is sealed (and opened) for the row it lands in.
pub(crate) fn seal_value(otype: &str, oid: &str, value: &mut Value) -> usize {
    if otype != OTYPE_BLOCK || oid.is_empty() {
        return 0;
    }
    if plain_in(value) == 0 {
        return 0;
    }
    let Some(key) = seal::cached() else {
        // Left plain until the boot pass; the plain text is in the row meanwhile, so say so.
        tracing::warn!(oid, "identity: a pane environment could not be sealed: the Vault key is not held yet; it is stored as it is until the next start");
        return 0;
    };
    seal_value_with(&key, otype, oid, value)
}

/// Opens every sealed value of a block's `cmd:env` in `value`, in place. A value the key can't open stays as it
/// was stored. Only blocks. `oid` as for [`seal_value`].
pub(crate) fn open_value(otype: &str, oid: &str, value: &mut Value) {
    if otype != OTYPE_BLOCK || !holds_sealed_value(value) {
        return;
    }
    match seal::cached() {
        Some(key) => open_value_with(&key, oid, value),
        None => tracing::warn!(oid, "identity: a sealed pane environment can't be opened here: the Vault key is not available; it is returned as stored"),
    }
}

/// `data` (a block's stored JSON) with its sealed values opened, or `None` when it holds none. The object being
/// read has no row id to hand, so its own `oid` is used: every write path seals with the id the row is stored under.
pub(crate) fn opened_bytes(data: &[u8]) -> Option<Result<Value, serde_json::Error>> {
    if !holds_sealed(data) {
        return None;
    }
    Some(serde_json::from_slice::<Value>(data).map(|mut v| {
        let oid = v.get("oid").and_then(Value::as_str).unwrap_or("").to_string();
        open_value(OTYPE_BLOCK, &oid, &mut v);
        v
    }))
}

/// How many plain non-empty values the block `value` holds in `cmd:env`.
fn plain_in(value: &mut Value) -> usize {
    with_env(value, |env| env.values().filter(|v| v.as_str().is_some_and(|s| !s.is_empty() && !is_sealed(s))).count()).unwrap_or(0)
}

/// Whether the block `value` holds a sealed value in `cmd:env`.
fn holds_sealed_value(value: &mut Value) -> bool {
    with_env(value, |env| env.values().any(|v| v.as_str().is_some_and(is_sealed))).unwrap_or(false)
}

/// Opens every sealed pane-environment value in `db_block` with `key` (a restore's verification).
pub(crate) fn probe_sealed(conn: &rusqlite::Connection, key: &seal::Key) -> Result<super::seal_probe::SealedProbe, StoreError> {
    let mut probe = super::seal_probe::SealedProbe::default();
    if !super::seal_probe::table_exists(conn, "db_block")? {
        return Ok(probe);
    }
    let mut stmt = conn.prepare("SELECT oid, data FROM db_block WHERE instr(CAST(data AS TEXT), ?1) > 0")?;
    let rows = stmt.query_map(params![PREFIX], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)))?;
    for row in rows {
        let (oid, data) = row?;
        let Ok(block) = serde_json::from_slice::<Value>(&data) else { continue };
        let Some(env) = block
            .get("meta")
            .and_then(|m| m.get(ENV_KEY))
            .and_then(|v| match v {
                Value::Object(map) => Some(map.clone()),
                Value::String(text) => match serde_json::from_str::<Value>(text) {
                    Ok(Value::Object(map)) => Some(map),
                    _ => None,
                },
                _ => None,
            })
        else {
            continue;
        };
        for (name, v) in env.iter() {
            let Value::String(text) = v else { continue };
            if !is_sealed(text) {
                continue;
            }
            probe.note_checked(1);
            if open_one(key, &oid, name, text).is_err() {
                probe.note_failure("a pane environment sealed with the Vault key");
            }
        }
    }
    Ok(probe)
}

/// The name of the first variable of `meta`'s `cmd:env` whose value is still sealed (so it could not be opened here), if any.
/// The pane's process must not be started with it: it would get the ciphertext in place of the value.
pub(crate) fn unopened_var(meta: &crate::backend::obj::MetaMapType) -> Option<String> {
    let env = meta.get(ENV_KEY)?;
    let mut block = serde_json::json!({ "meta": { ENV_KEY: env } });
    with_env(&mut block, |env| env.iter().filter(|(_, v)| v.as_str().is_some_and(is_sealed)).map(|(k, _)| k.clone()).min()).flatten()
}

/// For code that reads `db_block` rows itself (the slug migration): opens the sealed values of the block `value`,
/// stored under `oid`, with the key this process holds, and returns the name of the first one that stays sealed.
pub(crate) fn open_row(oid: &str, value: &mut Value) -> Option<String> {
    open_value(OTYPE_BLOCK, oid, value);
    with_env(value, |env| env.iter().filter(|(_, v)| v.as_str().is_some_and(is_sealed)).map(|(k, _)| k.clone()).min()).flatten()
}

/// The other half of [`open_row`]: seals the plain values of the block `value` again before it is written back.
pub(crate) fn seal_row(oid: &str, value: &mut Value) {
    seal_value(OTYPE_BLOCK, oid, value);
}

/// Whether `value` (a `cmd:env` value) is a sealed one that was not opened.
pub(crate) fn is_unopened(value: &str) -> bool {
    is_sealed(value)
}

/// How many plain non-empty values the block JSON in `data` holds in `cmd:env`.
fn plain_values(data: &[u8]) -> usize {
    if !may_hold_env(data) {
        return 0;
    }
    let Ok(mut block) = serde_json::from_slice::<Value>(data) else {
        return 0;
    };
    plain_in(&mut block)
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
            // What the block must open back to: a value sealed earlier opens too, so a block holding both is checked fairly.
            let mut original = block.clone();
            open_value_with(key, &oid, &mut original);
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

/// [`seal_value`] with the key given (the boot pass, which holds it).
fn seal_value_with(key: &seal::Key, otype: &str, oid: &str, value: &mut Value) -> usize {
    if otype != OTYPE_BLOCK {
        return 0;
    }
    with_env(value, |env| {
        let mut sealed = 0;
        for (name, v) in env.iter_mut() {
            let Value::String(text) = v else { continue };
            if text.is_empty() || is_sealed(text) {
                continue;
            }
            match seal_one(key, oid, name, text) {
                Ok(cell) => {
                    *text = cell;
                    sealed += 1;
                }
                Err(e) => tracing::warn!(oid, name = name.as_str(), error = %e, "identity: a pane environment value could not be sealed; it is stored as it is"),
            }
        }
        sealed
    })
    .unwrap_or(0)
}

/// [`open_value`] with the key given. A value that does not open stays as stored.
fn open_value_with(key: &seal::Key, oid: &str, value: &mut Value) {
    with_env(value, |env| {
        for (name, v) in env.iter_mut() {
            let Value::String(text) = v else { continue };
            if !is_sealed(text) {
                continue;
            }
            match open_one(key, oid, name, text) {
                Ok(plain) => *text = plain,
                Err(e) => tracing::warn!(oid, name = name.as_str(), error = %e, "identity: a sealed pane environment value can't be opened here; it is returned as stored"),
            }
        }
    });
}

#[cfg(test)]
#[path = "block_env_seal_tests.rs"]
mod tests;

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Text a pane keeps to be sent later as the person's: the messages typed while the model API was out
//! (`agent:held_input`) and the failed turn's latest retry (`agent:retried_turn`).
//!
//! Only the person's own window (through srv) and srv itself set these keys. Every ordinary write of a block
//! ([`Store::insert`], [`Store::update`], [`Store::update_raw`] and their transaction forms) leaves them as the
//! row has them, and a new block has none. What sets them calls [`Store::set_person_text`] or
//! [`StoreTx::update_person_text`], and each value stored that way is marked ([`PROVEN`]). A value without the
//! mark may have gone already: [`Store::quarantine_person_text`] makes it say so, and it is never sent by itself.

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use super::error::StoreError;
use super::private_meta::HeldMeta;
use super::store::Store;
use crate::backend::obj::{Block, OTYPE_BLOCK};

pub const HELD_INPUT: &str = "agent:held_input";
pub const RETRIED_TURN: &str = "agent:retried_turn";
pub const KEYS: [&str; 2] = [HELD_INPUT, RETRIED_TURN];
/// The mark on a value the person's window or srv stored.
pub const PROVEN: &str = "proven";
/// Recorded in `db_migrations` once the first pass over what was stored before has run.
const FIRST_PASS: &str = "person_text_first_pass";

pub fn is_key(key: &str) -> bool {
    KEYS.contains(&key)
}

pub fn is_proven(value: &Value) -> bool {
    value.get(PROVEN).and_then(Value::as_bool) == Some(true)
}

/// `value`, stored before it could be known whose it is, as it may be kept: every held message and the retry
/// say they may have gone, so neither is sent by itself. `None` for a value that isn't an object.
pub fn unsent(key: &str, value: &Value) -> Option<Value> {
    let mut value = value.clone();
    let object = value.as_object_mut()?;
    if key == HELD_INPUT {
        for message in object.get_mut("messages").and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(message) = message.as_object_mut() {
                message.insert("unconfirmed".into(), json!(true));
            }
        }
    } else if object.contains_key("state") {
        object.insert("state".into(), json!("unknown"));
    }
    Some(value)
}

fn mentions(data: &[u8]) -> bool {
    KEYS.iter().any(|key| data.windows(key.len()).any(|window| window == key.as_bytes()))
}

/// `data`, about to be written as the block row `oid`, with [`KEYS`] as the row has them now.
pub(super) fn keep(conn: &Connection, held: &HeldMeta, otype: &str, oid: &str, data: Vec<u8>) -> Result<Vec<u8>, StoreError> {
    if otype != OTYPE_BLOCK {
        return Ok(data);
    }
    let row: Option<Vec<u8>> = conn.query_row("SELECT data FROM db_block WHERE oid = ?1", params![oid], |r| r.get(0)).optional()?;
    if !mentions(&data) && !row.as_deref().is_some_and(mentions) {
        return Ok(data);
    }
    let old: Value = match row {
        Some(row) => serde_json::from_slice(&held.on_read(otype, oid, row)?)?,
        None => Value::Null,
    };
    let mut new: Value = serde_json::from_slice(&data)?;
    let Some(block) = new.as_object_mut() else { return Ok(data) };
    let Some(meta) = block.entry("meta").or_insert_with(|| Value::Object(Map::new())).as_object_mut() else { return Ok(data) };
    for key in KEYS {
        match old.get("meta").and_then(|meta| meta.get(key)) {
            Some(was) => meta.insert(key.to_string(), was.clone()),
            None => meta.remove(key),
        };
    }
    Ok(serde_json::to_vec(&new)?)
}

impl Store {
    /// Set (or, with `None`, remove) one of [`KEYS`] on a block, for the person's window and srv's own use.
    /// Whether the block is there.
    pub fn set_person_text(&self, block_id: &str, key: &str, value: Option<Value>) -> Result<bool, StoreError> {
        self.with_tx(|tx| {
            let Some(mut block) = tx.get::<Block>(block_id)? else { return Ok(false) };
            match value {
                Some(mut value) => {
                    if let Some(object) = value.as_object_mut() {
                        object.insert(PROVEN.to_string(), json!(true));
                    }
                    block.meta.insert(key.to_string(), value);
                }
                None => {
                    block.meta.remove(key);
                }
            }
            tx.update_person_text(&mut block)?;
            Ok(true)
        })
    }

    /// Make every stored value that can't be known to be the person's say it may have gone, and mark it: the first
    /// time on a store every value, whatever mark it carries, and after that the ones without the mark. A block
    /// that can't be read is logged and passed over; the rest are done. How many blocks had one.
    pub fn quarantine_person_text(&self) -> Result<usize, StoreError> {
        let first = !self.migration_is_applied(FIRST_PASS);
        let mut changed = 0;
        let mut unwritten = None;
        for oid in self.block_ids()? {
            // A block passed over here gets the later passes only, not another first one.
            let block = match self.get::<Block>(&oid) {
                Ok(Some(block)) => block,
                Ok(None) => continue,
                Err(e) => {
                    tracing::warn!(block = %oid, error = %e, "held input: a block that can't be read was passed over");
                    continue;
                }
            };
            let doubtful: Vec<(&str, Option<Value>)> = KEYS
                .iter()
                .filter_map(|key| block.meta.get(*key).filter(|v| !v.is_null() && (first || !is_proven(v))).map(|v| (*key, unsent(key, v))))
                .collect();
            changed += usize::from(!doubtful.is_empty());
            for (key, value) in doubtful {
                if let Err(e) = self.set_person_text(&oid, key, value) {
                    tracing::warn!(block = %oid, error = %e, "held input: couldn't mark what this block stored before");
                    unwritten = Some(e);
                }
            }
        }
        // One that couldn't be written is tried again at the next start, still as the first pass.
        if let Some(e) = unwritten {
            return Err(e);
        }
        if first {
            self.migration_mark_applied(FIRST_PASS, "channel", 0)?;
        }
        Ok(changed)
    }

    fn block_ids(&self) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT oid FROM db_block")?;
        let ids = stmt.query_map([], |row| row.get(0))?.collect::<Result<Vec<String>, _>>()?;
        Ok(ids)
    }
}

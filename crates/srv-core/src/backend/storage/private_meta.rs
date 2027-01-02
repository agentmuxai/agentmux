// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What may be written to disk of an Incognito pane. Its cookies are in memory only, and so is where it has been: of its
//! meta the store writes the keys in [`SAVED_KEYS`] and holds every other key in memory, giving it back on every read.
//! What copies pane meta elsewhere takes it through [`saved`], and the event log through [`Store::without_private`].

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use agentmux_common::ipc::Event;
use agentmux_common::log_address::{holds_address, trim_address, trim_addresses};
use rusqlite::params;
use serde_json::{Map, Value};

use super::error::StoreError;
use super::seal_boot::{clear_compacted_in, compaction_marker_in, mark_compacted_in, rewrite_database, secure_delete, set_secure_delete};
use super::store::Store;
use crate::backend::obj::{Block, MetaMapType, OTYPE_BLOCK};

/// The keys of an Incognito pane's meta that are written to disk. None says where the pane has been or what a page
/// wrote, and a new key is held back until it is listed here. The agent that drives it is not listed: the sites it is
/// limited to are never written, so it must not come back after a restart without them.
pub const SAVED_KEYS: [&str; 8] = [
    "view",
    "browser:identity",
    "browser:popup_of",
    "browser:show_controls",
    "browser:keepawake",
    "browser:loadms",
    "agent:coached_by",
    "pane:openedbyagent",
];

const IDENTITY_KEY: &str = "browser:identity";
/// What the JSON of anything holding an Incognito pane contains, so most writes are not parsed again.
const MARK: &str = "incognito:";

fn is_incognito(identity: Option<&Value>) -> bool {
    identity.and_then(Value::as_str).is_some_and(|i| i.starts_with(MARK))
}

fn mentions_incognito(data: &[u8]) -> bool {
    data.windows(MARK.len()).any(|w| w == MARK.as_bytes())
}

/// `meta` as a record may hold it.
pub fn saved(meta: &MetaMapType) -> MetaMapType {
    let private = is_incognito(meta.get(IDENTITY_KEY));
    meta.iter().filter(|(key, _)| !private || SAVED_KEYS.contains(&key.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// Takes out of `meta` the keys that may not be written, and returns them.
fn take_private(meta: &mut Map<String, Value>) -> Map<String, Value> {
    let keys: Vec<String> = meta.keys().filter(|k| !SAVED_KEYS.contains(&k.as_str())).cloned().collect();
    keys.into_iter().filter_map(|k| meta.remove(&k).map(|v| (k, v))).collect()
}

/// [`take_private`] on every Incognito pane meta anywhere in `value`. Whether anything went.
fn cut_all(value: &mut Value) -> bool {
    match value {
        Value::Object(map) if is_incognito(map.get(IDENTITY_KEY)) => !take_private(map).is_empty(),
        Value::Object(map) => map.values_mut().fold(false, |cut, v| cut_all(v) | cut),
        Value::Array(list) => list.iter_mut().fold(false, |cut, v| cut_all(v) | cut),
        _ => false,
    }
}

/// Cuts user info, query and fragment from every address anywhere in `value`.
fn trim_all(value: &mut Value) {
    match value {
        Value::Object(map) => map.iter_mut().for_each(|(key, v)| match v {
            // A pane's own address can be written without a scheme.
            Value::String(address) if key == "url" => *address = trim_address(address),
            other => trim_all(other),
        }),
        Value::Array(list) => list.iter_mut().for_each(trim_all),
        // Not every value: cutting one that holds no web address would take the icon out of a `data:` one.
        Value::String(text) if holds_address(text) => *text = trim_addresses(text),
        _ => {}
    }
}

/// What the store holds in memory of each Incognito pane, by block id. Gone when srv stops.
#[derive(Default)]
pub(super) struct HeldMeta(Mutex<HashMap<String, Map<String, Value>>>);

impl HeldMeta {
    fn table(&self) -> MutexGuard<'_, HashMap<String, Map<String, Value>>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The bytes to write for the row `oid`: for an Incognito pane's block, without what is held.
    pub(super) fn on_write(&self, otype: &str, oid: &str, data: Vec<u8>) -> Result<Vec<u8>, serde_json::Error> {
        if otype != OTYPE_BLOCK {
            return Ok(data);
        }
        if mentions_incognito(&data) {
            let mut block: Value = serde_json::from_slice(&data)?;
            let meta = block.get_mut("meta").and_then(Value::as_object_mut).filter(|m| is_incognito(m.get(IDENTITY_KEY)));
            if let Some(meta) = meta {
                let held = take_private(meta);
                self.table().insert(oid.to_string(), held);
                return serde_json::to_vec(&block);
            }
        }
        self.forget(oid);
        Ok(data)
    }

    /// Gives a block just read back what is held of it.
    pub(super) fn on_read_value(&self, otype: &str, oid: &str, block: &mut Value) {
        if otype != OTYPE_BLOCK {
            return;
        }
        let table = self.table();
        let Some(held) = table.get(oid) else { return };
        if let Some(meta) = block.get_mut("meta").and_then(Value::as_object_mut) {
            meta.extend(held.clone());
        }
    }

    /// [`HeldMeta::on_read_value`] for a row's bytes.
    pub(super) fn on_read(&self, otype: &str, oid: &str, data: Vec<u8>) -> Result<Vec<u8>, serde_json::Error> {
        if otype != OTYPE_BLOCK || !self.table().get(oid).is_some_and(|held| !held.is_empty()) {
            return Ok(data);
        }
        let mut block: Value = serde_json::from_slice(&data)?;
        self.on_read_value(otype, oid, &mut block);
        serde_json::to_vec(&block)
    }

    pub(super) fn forget(&self, oid: &str) {
        self.table().remove(oid);
    }

    /// [`HeldMeta::on_write`], then `write` with the bytes it gives. A write that fails leaves what was held as it was.
    pub(super) fn write_with<R, E: From<serde_json::Error>>(
        &self,
        otype: &str,
        oid: &str,
        data: Vec<u8>,
        write: impl FnOnce(Vec<u8>) -> Result<R, E>,
    ) -> Result<R, E> {
        let was = self.table().get(oid).cloned();
        let data = self.on_write(otype, oid, data)?;
        let done = write(data);
        if done.is_err() {
            match was {
                Some(held) => self.table().insert(oid.to_string(), held),
                None => self.table().remove(oid),
            };
        }
        done
    }

    /// What is held now, for [`HeldMeta::restore`] after a transaction that did not commit. Every write locks the database
    /// first, so nothing else changes it while a transaction runs.
    pub(super) fn snapshot(&self) -> HashMap<String, Map<String, Value>> {
        self.table().clone()
    }

    pub(super) fn restore(&self, held: HashMap<String, Map<String, Value>>) {
        *self.table() = held;
    }
}

/// The columns that can hold pane meta: table, id column, JSON column, and whether it is stored as text.
const COLUMNS: [(&str, &str, &str, bool); 5] = [
    ("db_block", "oid", "data", false),
    ("db_client", "oid", "data", false),
    ("db_workspaces", "id", "record", true),
    ("db_workspaces", "id", "previous", true),
    ("db_workspaces", "id", "pre_upgrade", true),
];

/// Rewrites the rows of [`COLUMNS`] that hold what may not be saved. Returns how many columns it rewrote.
fn scrub_rows(conn: &rusqlite::Connection, before_write: &mut dyn FnMut()) -> Result<usize, StoreError> {
    let mut rewritten = 0;
    for (table, id, column, text) in COLUMNS {
        let rows: Vec<(String, Vec<u8>)> = conn
            .prepare(&format!("SELECT {id}, CAST({column} AS BLOB) FROM {table} WHERE instr(CAST({column} AS BLOB), ?1) > 0"))?
            .query_map(params![MARK.as_bytes()], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        for (key, data) in rows {
            // A row that is not JSON is left as it is.
            let Ok(mut value) = serde_json::from_slice::<Value>(&data) else { continue };
            if !cut_all(&mut value) {
                continue;
            }
            before_write();
            let update = format!("UPDATE {table} SET {column} = ?1 WHERE {id} = ?2");
            if text {
                conn.execute(&update, params![value.to_string(), key])?;
            } else {
                conn.execute(&update, params![serde_json::to_vec(&value)?, key])?;
            }
            rewritten += 1;
            #[cfg(test)]
            super::private_meta_trial_tests::stop_here(rewritten);
        }
    }
    Ok(rewritten)
}

/// The marker table of [`Store::scrub_incognito_saves`] (one row, id 1): when the file was last rewritten whole.
const MARKER_TABLE: &str = "db_incognito_scrub";

/// [`scrub_rows`] in one transaction, then the file rewritten if that has not happened since a row last changed here.
fn scrub_file(conn: &rusqlite::Connection, before_slow_work: impl FnOnce()) -> Result<usize, StoreError> {
    conn.execute_batch(&format!("CREATE TABLE IF NOT EXISTS {MARKER_TABLE} (id INTEGER PRIMARY KEY, compacted_at INTEGER NOT NULL);"))?;
    let mut untold = Some(before_slow_work);
    let mut tell = || {
        if let Some(say) = untold.take() {
            say();
        }
    };
    if compaction_marker_in(conn, MARKER_TABLE)? == 0 {
        tell();
    }
    conn.execute_batch("BEGIN IMMEDIATE;")?;
    // The marker goes in the same transaction: a start that ends before the file is rewritten does it next time.
    let done = scrub_rows(conn, &mut tell).and_then(|rewritten| {
        if rewritten > 0 {
            clear_compacted_in(conn, MARKER_TABLE)?;
        }
        Ok(rewritten)
    });
    conn.execute_batch(if done.is_ok() { "COMMIT;" } else { "ROLLBACK;" })?;
    let rewritten = done?;
    // What an earlier build wrote over or removed is still in free space: only rewriting the file drops it.
    if compaction_marker_in(conn, MARKER_TABLE)? == 0 {
        rewrite_database(conn)?;
        mark_compacted_in(conn, MARKER_TABLE)?;
    }
    Ok(rewritten)
}

impl Store {
    /// Takes out of the database what an earlier build wrote of Incognito panes: their block rows, the session and
    /// closed-window records, the saved workspaces, and the copies left in the file's free space. Removes no row, and
    /// finds nothing the second time. Run at start. `before_slow_work` is called once, before the first write that can
    /// take long, and not at all when there is none: a caller with a deadline to meet says so then.
    pub fn scrub_incognito_saves(&self, before_slow_work: impl FnOnce()) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|p| p.into_inner());
        let was = secure_delete(&conn)?;
        // What an update frees is overwritten, so the old values do not stay in the file.
        set_secure_delete(&conn, 1)?;
        let done = scrub_file(&conn, before_slow_work);
        set_secure_delete(&conn, was)?;
        done
    }

    /// `event` as the event log may hold it: nothing of an Incognito pane that [`Store`] would not write, and of any
    /// pane's addresses no user info, query or fragment.
    pub fn without_private(&self, mut event: Event) -> Event {
        match &mut event {
            Event::BlockCreated { meta, .. } => {
                cut_all(meta);
                trim_all(meta);
            }
            // A patch doesn't say whose pane it is, and one the store can't find counts as Incognito.
            Event::BlockMetaUpdated { block_id, meta_patch, .. } => {
                let personal = matches!(self.get::<Block>(block_id), Ok(Some(b)) if !is_incognito(b.meta.get(IDENTITY_KEY)));
                if let Some(patch) = meta_patch.as_object_mut().filter(|_| !personal) {
                    take_private(patch);
                }
                trim_all(meta_patch);
            }
            _ => {}
        }
        event
    }

    /// Takes what may not be saved out of the event log at `current` and of the older file beside it, line by line.
    /// Removes no line. A change logged for a pane whose creation is in neither file and is no longer there is left.
    pub fn scrub_event_log(&self, current: &Path) -> std::io::Result<()> {
        let files = [current.with_extension("log.old"), current.to_path_buf()];
        let mut private: Vec<String> = self
            .get_all::<Block>()
            .map(|blocks| blocks.into_iter().filter(|b| is_incognito(b.meta.get(IDENTITY_KEY))).map(|b| b.oid).collect())
            .unwrap_or_default();
        for path in &files {
            let Ok(text) = std::fs::read_to_string(path) else { continue };
            let mut changed = false;
            let mut out = String::with_capacity(text.len());
            for line in text.lines() {
                match scrub_line(line, &mut private) {
                    Some(clean) => {
                        changed = true;
                        out.push_str(&clean);
                    }
                    None => out.push_str(line),
                }
                out.push('\n');
            }
            if changed {
                let beside = path.with_extension("scrub");
                std::fs::write(&beside, out)?;
                std::fs::rename(&beside, path)?;
            }
        }
        Ok(())
    }

    /// A copy of this database at `dst`, for a test to search.
    #[cfg(any(test, feature = "test-support"))]
    pub fn vacuum_into(&self, dst: &Path) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|p| p.into_inner());
        conn.execute("VACUUM INTO ?1", params![dst.to_string_lossy()])?;
        Ok(())
    }
}

/// The line to write instead of `line`, or `None` to keep it. `private` grows with each Incognito pane seen created.
fn scrub_line(line: &str, private: &mut Vec<String>) -> Option<String> {
    let mut event: Value = serde_json::from_str(line).ok()?;
    let block_id = event.get("block_id").and_then(Value::as_str).map(str::to_string);
    let kind = event.get("event").and_then(Value::as_str).unwrap_or_default().to_string();
    let mut changed = false;
    if kind == "block_created" && is_incognito(event.get("meta").and_then(|m| m.get(IDENTITY_KEY))) {
        private.extend(block_id.clone());
    }
    if kind == "block_meta_updated" && block_id.is_some_and(|id| private.contains(&id)) {
        if let Some(patch) = event.get_mut("meta_patch").and_then(Value::as_object_mut) {
            changed = !take_private(patch).is_empty();
        }
    }
    changed |= cut_all(&mut event);
    changed.then(|| event.to_string())
}

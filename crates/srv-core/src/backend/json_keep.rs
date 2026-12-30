// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Saving a JSON file this build reads without losing what it could not read.
//!
//! A file under the person's configuration is read into a typed value, changed, and written back whole. When the typed read
//! gives up on a piece (an entry a newer AgentMux wrote with a kind this build has never heard of, a topic it does not know) and
//! the caller then saves the rest, the piece is gone from disk: a downgrade, or one build that is a version behind, quietly
//! deletes what the newer one kept. These helpers keep that piece: an entry that does not read is written back exactly as it
//! was, and a file that does not read at all is copied aside before it is replaced, never simply overwritten.

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The name a file that could not be read is copied to before it is replaced.
fn aside_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".unreadable");
    path.with_file_name(name)
}

/// When `path` holds bytes that are not a `T`, copies them to `<path>.unreadable` so the next save of the file does not destroy
/// them. Nothing when the file is absent or reads fine. Best effort: a copy that fails is logged, not an error of the save.
pub fn set_aside_if_unreadable<T: DeserializeOwned>(path: &Path) {
    let Ok(bytes) = std::fs::read(path) else { return };
    if serde_json::from_slice::<T>(&bytes).is_ok() {
        return;
    }
    let aside = aside_path(path);
    match std::fs::write(&aside, &bytes) {
        Ok(()) => tracing::warn!(file = %path.display(), copy = %aside.display(), "config file could not be read; it was copied aside before it is replaced"),
        Err(e) => tracing::warn!(file = %path.display(), error = %e, "config file could not be read, and the copy aside failed"),
    }
}

/// A file that is a JSON object of records, each read on its own: the records that read, and none of the ones that do not. A
/// missing or unreadable file is empty.
pub fn read_entries<T: DeserializeOwned>(path: &Path) -> BTreeMap<String, T> {
    let Some(raw) = read_raw_object(path) else { return BTreeMap::new() };
    raw.into_iter().filter_map(|(k, v)| serde_json::from_value::<T>(v).ok().map(|t| (k, t))).collect()
}

/// Why the file at `path`, an object of records, can't be read now; `None` when it can, and when there is none.
pub fn unread_reason(path: &Path) -> Option<String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<serde_json::Map<String, Value>>(&bytes).err().map(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => Some(e.to_string()),
    }
}

/// Whether the file holds a record under `key`, readable by this build or not.
pub fn has_record(path: &Path, key: &str) -> bool {
    read_raw_object(path).is_some_and(|map| map.contains_key(key))
}

fn read_raw_object(path: &Path) -> Option<serde_json::Map<String, Value>> {
    match serde_json::from_slice::<Value>(&std::fs::read(path).ok()?).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

/// Writes `entries` as the file's records, plus every record already in the file that this build cannot read (they are not in
/// `entries` because they never loaded, so the caller did not choose to drop them), exactly as they are. A file that is not an
/// object of records is copied aside first. Written to a temp file and renamed.
pub fn write_entries<T: Serialize + DeserializeOwned>(path: &Path, entries: &BTreeMap<String, T>) -> Result<(), String> {
    write_entries_removing(path, entries, &[])
}

/// [`write_entries`] for a save that deletes records on purpose: each key of `removed` is dropped from the file even when this
/// build cannot read its record (an uninstall must revoke what it names, not leave it for a later build to find).
pub fn write_entries_removing<T: Serialize + DeserializeOwned>(path: &Path, entries: &BTreeMap<String, T>, removed: &[&str]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut out = serde_json::Map::new();
    match read_raw_object(path) {
        Some(on_disk) => {
            for (key, value) in on_disk {
                if !entries.contains_key(&key) && !removed.contains(&key.as_str()) && serde_json::from_value::<T>(value.clone()).is_err() {
                    out.insert(key, value);
                }
            }
        }
        None => set_aside_if_unreadable::<serde_json::Map<String, Value>>(path),
    }
    for (key, entry) in entries {
        out.insert(key.clone(), serde_json::to_value(entry).map_err(|e| e.to_string())?);
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&Value::Object(out)).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// The bytes of `path` as JSON, when it is JSON; the file as it was before this save, so the keys a typed value dropped can be
/// carried over from it.
pub fn read_old(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Copies into the object `new` every key of the object `old` that `new` lacks and that is not one of `known` (the keys this
/// build owns: one of them missing from `new` was removed on purpose). What is left is what a newer AgentMux wrote.
pub fn carry_unknown_keys(old: &Value, new: &mut Value, known: &[&str]) {
    let (Some(old), Some(new)) = (old.as_object(), new.as_object_mut()) else { return };
    for (key, value) in old {
        if !known.contains(&key.as_str()) && !new.contains_key(key) {
            new.insert(key.clone(), value.clone());
        }
    }
}

/// [`carry_unknown_keys`] for each object of the list `new`, from the object of the list `old` that has the same `id_key`.
pub fn carry_unknown_keys_in_list(old: &Value, new: &mut Value, id_key: &str, known: &[&str]) {
    let (Some(old), Some(new)) = (old.as_array(), new.as_array_mut()) else { return };
    for item in new {
        let Some(id) = item.get(id_key).cloned() else { continue };
        if let Some(before) = old.iter().find(|o| o.get(id_key) == Some(&id)) {
            carry_unknown_keys(before, item, known);
        }
    }
}

#[cfg(test)]
#[path = "json_keep_tests.rs"]
mod tests;

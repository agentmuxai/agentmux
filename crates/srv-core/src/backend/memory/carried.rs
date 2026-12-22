// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Personal Memory an export carries: what the agent has now.
//!
//! The mirror (`db_agent_native_memory`) alone is not that. It keeps every file it ever saw, so one deleted since would be
//! carried and be live again where it lands; and it has nothing of an agent that arrived here and was never started, whose
//! memory is only in the record.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::backend::memory::dir_claims::held_exclusively;
use crate::backend::memory::record::{self, Heads};
use crate::backend::storage::error::StoreError;
use crate::backend::storage::filestore::FileStore;
use crate::backend::storage::store::Store;

/// The agent's memory files with their text, by name. `dir` is its folder, which the mirror was just refreshed from; `fs` holds
/// the memory record. Also what could not be read, for the person.
///
/// A file in the folder is carried as it is there. Any other is carried as the record has it, and not at all when it was
/// deleted; one the record never had is carried from the mirror.
pub fn files(fs: Option<&FileStore>, id_store: &Store, uid: &str, dir: Option<&Path>) -> Result<(BTreeMap<String, String>, Vec<String>), StoreError> {
    let heads = fs.map_or_else(|| Ok(Heads::default()), |fs| record::heads(fs, uid))?;
    let mirrored: BTreeSet<String> = id_store.agent_native_memory_list_meta(uid)?.into_iter().map(|row| row.filename).collect();
    let mut out = BTreeMap::new();
    let mut problems = Vec::new();
    for name in mirrored.iter().chain(heads.files.keys()).collect::<BTreeSet<_>>() {
        let in_folder = dir.is_some_and(|d| d.join(name).is_file());
        let text = match (heads.files.get(name), fs) {
            (Some(head), Some(fs)) if !in_folder || !mirrored.contains(name) => match &head.sha256 {
                Some(sha) if !deleted_in_a_folder(fs, uid, &heads, name, &head.version) => recorded(fs, uid, sha),
                _ => Ok(None),
            },
            _ => id_store.agent_native_memory_read(uid, name),
        };
        match text {
            Ok(Some(text)) => {
                out.insert(name.clone(), text);
            }
            Ok(None) => {}
            Err(e) => problems.push(format!("memory file {name} could not be read and was left out: {e}")),
        }
    }
    Ok((out, problems))
}

fn recorded(fs: &FileStore, uid: &str, sha: &str) -> Result<Option<String>, StoreError> {
    let body = record::body(fs, uid, sha)?.ok_or_else(|| StoreError::Other(format!("memory record: body {sha} missing")))?;
    Ok(Some(String::from_utf8_lossy(&body).into_owned()))
}

/// Whether the agent deleted `version` of `name` in a folder of its own, and the record will say so at its next start
/// (`reconcile`). The same rule holds: a folder that is gone, or holds none of its files, says nothing about deletions.
fn deleted_in_a_folder(fs: &FileStore, uid: &str, heads: &Heads, name: &str, version: &str) -> bool {
    heads.projected.iter().filter(|(_, held)| held.get(name).is_some_and(|v| v == version)).any(|(folder, held)| {
        // A projection's key is the folder's own path.
        let folder = Path::new(folder);
        // A file that can't be looked at is neither there nor deleted.
        let there = |name: &str| folder.join(name).try_exists().ok();
        there(name) == Some(false) && held.keys().any(|n| there(n) == Some(true)) && held_exclusively(fs, uid, folder).unwrap_or(false)
    })
}

#[cfg(test)]
#[path = "carried_tests.rs"]
mod tests;

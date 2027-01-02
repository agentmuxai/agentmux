// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where a dream's files are, and how a step is run on them (SPEC_DREAMS_V2 §2.3, §9 step 2).
//!
//! `dream_exec` and `dream_undo` plan and decide (`memory::dream_apply` is the pure plan); a `Target` is the five things they
//! need from the place the files live: the head of a file, a versioned write, a removal, the version a write made, and
//! the signal that the files changed. The memory of an agent is the first target (`MemoryTarget`); another kind of pass, over
//! files of its own, writes its own and shares the runner, the checks, the states and the undo.
//!
//! Each file write of `MemoryTarget` is the ordinary versioned write, with the version recorded first and the label set by
//! the caller (a caller of an RPC can never name it: `source_for_caller`), so the drift detector finds the file matching its
//! latest version and records nothing. What is in a file when a write or a removal reaches it, and no version holds yet (an edit
//! made outside AgentMux, not yet recorded), is kept as a version first, so a restore never loses it. A removal deletes the file and its mirror row; the memory record notes it at the next
//! reconcile, as it does a file the agent removed.

use serde_json::json;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::{AppState, SelfOwner};
use crate::backend::memory::dream_guard::{archive_name, retires_finished, ARCHIVE_DIR};
use crate::backend::memory::global_dream;
use crate::backend::storage::agent_native_memory_versions::content_hash;
use crate::backend::storage::bundle_versions::content_hash as bundle_content_hash;
use crate::backend::storage::bundles::Bundle;
use crate::backend::storage::dreams::{memory_kind, Dream};

/// Whether a version's label says that operation `op_id` of dream `dream_id` wrote it.
fn by_op(source: &str, detail: &str, dream_id: &str, op_id: &str) -> bool {
    source == "dream"
        && serde_json::from_str::<serde_json::Value>(detail)
            .is_ok_and(|d| d["dream_id"].as_str() == Some(dream_id) && d["op_id"].as_str() == Some(op_id))
}

/// The place a dream's files are, as a step needs it.
pub(crate) trait Target {
    /// The content hash of a file as it is now, `None` when it does not exist. Never a mirror: the files are what a step changes.
    /// An error for a name the target does not allow.
    fn head(&self, file: &str) -> Result<Option<String>, String>;
    /// The text of a file as it is now, `None` when it does not exist: what a person is shown before it is written over.
    fn content(&self, file: &str) -> Result<Option<String>, String>;
    /// Write `content` as the file's next version and into the place. `source` and `detail` label the version.
    fn write(&self, file: &str, content: &str, source: &str, detail: &str) -> Result<(), String>;
    /// Remove a file. A file already gone is not an error.
    fn remove(&self, file: &str) -> Result<(), String>;
    /// The id of the latest version of `file` when it holds `content`: what an applied operation notes.
    fn version_of(&self, file: &str, content: &str) -> Option<String>;
    /// Whether the latest version of `file` holds `content` and was written by operation `op_id` of dream `dream_id`.
    fn wrote(&self, file: &str, content: &str, dream_id: &str, op_id: &str) -> bool;
    /// Tell whoever shows the files that they changed.
    fn publish(&self);
}

/// The memory folder of one agent.
pub(crate) struct MemoryTarget<'a> {
    state: &'a AppState,
    owner_id: String,
    dir: PathBuf,
    dream_id: String,
    /// The finished notes this dream retires: archived as they go, taken out of the archive when put back.
    retiring: HashSet<String>,
}

impl<'a> MemoryTarget<'a> {
    /// The memory of the agent a dream is about.
    pub(crate) fn of(state: &'a AppState, d: &Dream, label: &str) -> Result<Self, String> {
        if d.agent_id.is_empty() {
            return Err(format!("{label}: the dream names no agent"));
        }
        let owner = SelfOwner::Uid(&d.agent_id);
        let owner_id = owner.owner_id(&state.mstore).map_err(|e| format!("{label}: {e}"))?;
        let dir = owner.dir_for_write(&state.mstore).map_err(|e| format!("{label}: {e}"))?;
        let ops = state.id_store.dream_ops(&d.id).map_err(|e| format!("{label}: store: {e}"))?;
        let retiring = ops.iter().filter(|o| retires_finished(o)).map(|o| o.filename.clone()).collect();
        Ok(Self { state, owner_id, dir, dream_id: d.id.clone(), retiring })
    }
}

/// The text of a live memory file, `None` when it does not exist.
fn live_text(dir: &Path, file: &str) -> Result<Option<String>, String> {
    let path = dir.join(file);
    match std::fs::symlink_metadata(&path) {
        Ok(m) if m.file_type().is_file() => {
            use std::io::Read;
            let mut buf = Vec::new();
            std::fs::File::open(&path)
                .and_then(|f| f.take(crate::server::native_memory_handlers::MAX_MEMORY_FILE_BYTES).read_to_end(&mut buf))
                .map_err(|e| format!("{file}: {e}"))?;
            Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
        }
        Ok(_) => Err(format!("{file} is not a regular file")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{file}: {e}")),
    }
}

/// The hash of a live memory file, `None` when it does not exist.
fn live_hash(dir: &Path, file: &str) -> Result<Option<String>, String> {
    Ok(live_text(dir, file)?.map(|t| content_hash(&t)))
}

impl MemoryTarget<'_> {
    /// Where `file` is archived, when this dream retires it.
    fn archived(&self, file: &str) -> Option<PathBuf> {
        self.retiring.contains(file).then(|| self.dir.with_file_name(ARCHIVE_DIR).join(archive_name(&self.dream_id, file)))
    }

    /// Before a file is overwritten or removed: keep what is in it now, as a restore does.
    fn keep_live(&self, file: &str) -> Result<(), String> {
        crate::server::native_memory_handlers::keep_unrecorded_edit(&self.state.id_store, &self.owner_id, &self.dir, file, "dream", "dream")
    }
}

/// The entries of Global Memory, each one a file named after its id (`memory::global_dream`): its text is the entry's title and
/// its instructions. A write is the ordinary versioned Global write, checked against the entry as it was read just before, so an
/// edit made meanwhile stops it; a removal takes the entry out of Global Memory as the Memory pane's own remove does (it keeps
/// its history and can be put back, which is what an undo does). Only an entry a pass may touch is ever read or written here.
pub(crate) struct GlobalTarget<'a> {
    state: &'a AppState,
}

/// Who a Global write is recorded as.
pub(super) const GLOBAL_WRITER: &str = "dreams";

impl<'a> GlobalTarget<'a> {
    pub(crate) fn new(state: &'a AppState) -> Self {
        Self { state }
    }

    /// The entry a file stands for (`None`: there is none), or why it is not one a pass may touch.
    fn entry(&self, file: &str) -> Result<Option<Bundle>, String> {
        let id = global_dream::entry_id(file).ok_or_else(|| format!("{file} is not a Global Memory entry file"))?;
        let found = self.state.id_store.bundle_get(id).map_err(|e| format!("{file}: {e}"))?;
        match found {
            Some(b) if !global_dream::touchable(&b) => Err(format!("{file} is an entry a Global pass may not touch")),
            other => Ok(other),
        }
    }

    /// A new entry of Global Memory: the one thing a pass of its own never does (`global_dream::check_op` drops a model's `add`), so
    /// it is reached only by an operation srv itself built from a proposal (`global_dream::proposal_text`) that a person then
    /// approved. The entry is named after the file (its id), takes its title from the text's first line, and is shared with no
    /// limited provider: that mark lives in the `memory:share_with_limited` setting, which a new entry is not in. Nothing is
    /// recorded there, so the mark stays off until the person turns it on.
    fn create(&self, file: &str, content: &str, source: &str, detail: &str) -> Result<(), String> {
        let id = global_dream::entry_id(file).filter(|id| !id.starts_with("seed-")).ok_or_else(|| format!("{file} is not a name a new Global Memory entry may have"))?;
        let title = global_dream::title_of(content).filter(|t| !t.trim().is_empty()).ok_or_else(|| format!("{file}: a Global entry's text starts with its title"))?;
        let instructions = global_dream::instructions_of(content, title).map_err(|e| format!("{file}: {e}"))?;
        let mut entry: Bundle = serde_json::from_value(json!({ "id": id, "name": title, "instructions": instructions, "is_global": true }))
            .map_err(|e| format!("{file}: {e}"))?;
        entry.created_at = agentmux_common::time::now_ms();
        entry.updated_at = entry.created_at;
        self.save(&entry, source, detail, None, file)
    }

    fn save(&self, entry: &Bundle, source: &str, detail: &str, base: Option<&str>, file: &str) -> Result<(), String> {
        self.state
            .id_store
            .bundle_upsert_with_version_based(entry, GLOBAL_WRITER, "", source, detail, base)
            .map(|_| ())
            .map_err(|e| format!("{file}: {e}"))
    }
}

impl Target for GlobalTarget<'_> {
    fn head(&self, file: &str) -> Result<Option<String>, String> {
        Ok(self.entry(file)?.filter(|b| b.is_global).map(|b| content_hash(&global_dream::render(&b.name, &b.instructions))))
    }

    fn content(&self, file: &str) -> Result<Option<String>, String> {
        Ok(self.entry(file)?.filter(|b| b.is_global).map(|b| global_dream::render(&b.name, &b.instructions)))
    }

    fn write(&self, file: &str, content: &str, source: &str, detail: &str) -> Result<(), String> {
        let Some(mut entry) = self.entry(file)? else { return self.create(file, content, source, detail) };
        // An entry that exists but is not in Global Memory is never put there by an apply: an `add` whose title matches a
        // personal entry (or one a person removed) naming it would otherwise silently promote it. Only bringing back an
        // entry a dream itself removed writes one, and those writes carry the `revert`/`restore` source.
        if !entry.is_global && !matches!(source, "revert" | "restore") {
            return Err(format!("{file} is an entry that exists but is not in Global Memory; a dream does not put an existing entry there"));
        }
        // The store checks the write against the entry as it is read here: an edit made in between stops it. An entry the
        // pass removed comes back as it was written, and has nothing to be checked against.
        let base = entry.is_global.then(|| bundle_content_hash(&entry.name, &entry.instructions));
        entry.instructions = global_dream::instructions_of(content, &entry.name).map_err(|e| format!("{file}: {e}"))?;
        entry.updated_at = agentmux_common::time::now_ms();
        entry.is_global = true;
        self.save(&entry, source, detail, base.as_deref(), file)
    }

    fn remove(&self, file: &str) -> Result<(), String> {
        let Some(mut entry) = self.entry(file)? else { return Ok(()) };
        if !entry.is_global {
            return Ok(());
        }
        let base = bundle_content_hash(&entry.name, &entry.instructions);
        entry.is_global = false;
        entry.updated_at = agentmux_common::time::now_ms();
        self.save(&entry, "dream", "", Some(&base), file)
    }

    fn version_of(&self, file: &str, content: &str) -> Option<String> {
        let entry = self.entry(file).ok().flatten()?;
        let instructions = global_dream::instructions_of(content, &entry.name).ok()?;
        let latest = self.state.id_store.bundle_version_latest(&entry.id).ok().flatten()?;
        (latest.content_hash == bundle_content_hash(&entry.name, &instructions)).then_some(latest.id)
    }

    fn wrote(&self, file: &str, content: &str, dream_id: &str, op_id: &str) -> bool {
        let Some(version) = self.version_of(file, content) else { return false };
        let Ok(Some(entry)) = self.entry(file) else { return false };
        matches!(self.state.id_store.bundle_version_latest(&entry.id), Ok(Some(v)) if v.id == version && by_op(&v.source, &v.source_detail, dream_id, op_id))
    }

    fn publish(&self) {
        self.state.broker.publish_event::<crate::backend::mps_events::MemoriesChanged>(&(), vec![], 0);
    }
}

/// The place a dream's files are: the agent's memory folder, or Global Memory for a Global dream.
pub(crate) fn target_of<'a>(state: &'a AppState, d: &Dream, label: &str) -> Result<Box<dyn Target + 'a>, String> {
    if d.memory_kind == memory_kind::GLOBAL {
        return Ok(Box::new(GlobalTarget::new(state)));
    }
    Ok(Box::new(MemoryTarget::of(state, d, label)?))
}

impl Target for MemoryTarget<'_> {
    fn head(&self, file: &str) -> Result<Option<String>, String> {
        crate::server::native_memory_handlers::validate_memory_filename(file)?;
        live_hash(&self.dir, file)
    }

    fn content(&self, file: &str) -> Result<Option<String>, String> {
        crate::server::native_memory_handlers::validate_memory_filename(file)?;
        match std::fs::read(self.dir.join(file)) {
            Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{file}: read: {e}")),
        }
    }

    fn write(&self, file: &str, content: &str, source: &str, detail: &str) -> Result<(), String> {
        let (state, owner_id, dir) = (self.state, self.owner_id.as_str(), self.dir.as_path());
        std::fs::create_dir_all(dir).map_err(|e| format!("{file}: mkdir: {e}"))?;
        self.keep_live(file)?;
        // The version first, as the write path does: the drift detector then finds the file matching its latest version.
        state
            .id_store
            .agent_native_memory_version_insert(owner_id, file, content, source, detail, "")
            .map_err(|e| format!("{file}: version: {e}"))?;
        crate::backend::memory::reconcile::record_agentmux_write(owner_id, dir, file, content.as_bytes(), source, detail);
        let dest = dir.join(file);
        let tmp = dir.join(format!(".{}.{}.tmp", file, uuid::Uuid::new_v4()));
        if let Err(e) = std::fs::write(&tmp, content) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("{file}: write: {e}"));
        }
        if let Err(e) = std::fs::rename(&tmp, &dest) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("{file}: rename: {e}"));
        }
        let meta = std::fs::metadata(&dest).ok();
        let size = meta.as_ref().map(|m| m.len() as i64).unwrap_or(content.len() as i64);
        let mtime = meta
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let kind = crate::server::native_memory_handlers::parse_memory_frontmatter_type(content);
        if let Err(e) = state.id_store.agent_native_memory_upsert(owner_id, file, content, kind.as_deref(), &dest.to_string_lossy(), size, mtime) {
            tracing::warn!(file, error = %e, "dream: mirror upsert failed (non-fatal)");
        }
        // Back in the memory: its archive copy goes.
        if let Some(kept) = self.archived(file) {
            if let Err(e) = std::fs::remove_file(&kept) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!(file, error = %e, "dream: the archived copy was not removed");
                }
            }
        }
        Ok(())
    }

    fn remove(&self, file: &str) -> Result<(), String> {
        self.keep_live(file)?;
        // A finished note's text is archived before it goes; when that fails the note stays.
        if let Some(kept) = self.archived(file) {
            if let Some(text) = self.content(file)? {
                let folder = self.dir.with_file_name(ARCHIVE_DIR);
                std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&kept, text)).map_err(|e| format!("{file}: archive: {e}"))?;
            }
        }
        match std::fs::remove_file(self.dir.join(file)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{file}: remove: {e}")),
        }
        if let Err(e) = self.state.id_store.agent_native_memory_delete(&self.owner_id, file) {
            tracing::warn!(file, error = %e, "dream: mirror delete failed (non-fatal)");
        }
        Ok(())
    }

    fn version_of(&self, file: &str, content: &str) -> Option<String> {
        match self.state.id_store.agent_native_memory_version_latest(&self.owner_id, file) {
            Ok(Some(v)) if v.content_hash == content_hash(content) => Some(v.id),
            _ => None,
        }
    }

    fn wrote(&self, file: &str, content: &str, dream_id: &str, op_id: &str) -> bool {
        matches!(
            self.state.id_store.agent_native_memory_version_latest(&self.owner_id, file),
            Ok(Some(v)) if v.content_hash == content_hash(content) && by_op(&v.source, &v.source_detail, dream_id, op_id)
        )
    }

    fn publish(&self) {
        self.state.broker.publish_event_for::<crate::backend::mps_events::AgentMemoryChanged>(&self.owner_id, &(), vec![], 0);
    }
}

#[cfg(test)]
#[path = "tests/dream_global_tests.rs"]
mod global_tests;

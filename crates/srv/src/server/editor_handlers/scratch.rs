// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The scratch file service (`createscratchfile`, `movescratchfile`), moved out of `register_editor_handlers`
//! unchanged as named functions. Spec: docs/specs/SPEC_EDITOR_WIDGET_DEFAULT_UX_2026_06_14.md. Each takes the
//! user's home folder as a parameter, so a test can point it at a temp dir.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use super::{editor_may_change, in_a_distro_home, scratch_session_token};
use crate::backend::base::expand_home_dir_safe;
use crate::backend::rpc_types::{CreateScratchFileReq, CreateScratchFileResult, MoveScratchFileReq, MoveScratchFileResult};

const THIRTY_DAYS_MS: u64 = 30 * 24 * 60 * 60 * 1000;

/// A saved-nowhere scratch buffer that could be handed out again.
pub(super) struct Candidate {
    created_at: u64,
    pub(super) scratch_id: String,
    display_name: String,
}

/// Where scratch files are kept: under the data home an isolated instance was given (`AGENTMUX_HOME_OVERRIDE`,
/// a dev or test build's own), so it never reads or writes the person's Untitled notes; else `~/.agentmux`.
pub(super) fn scratch_dir_in(home: &Path, isolated: Option<std::ffi::OsString>) -> PathBuf {
    let root = isolated.filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(".agentmux"));
    root.join("cache").join("scratch")
}

/// Creates a scratch buffer file in `~/.agentmux/cache/scratch/`, or hands out the most recent unclaimed one.
pub(super) fn create_scratch_file(scratch_dir: &Path, cmd: CreateScratchFileReq) -> Result<CreateScratchFileResult, String> {
    std::fs::create_dir_all(scratch_dir).map_err(|e| format!("createscratchfile: create dir: {e}"))?;
    let now_ms = agentmux_common::time::now_ms_u64();
    let session_token = scratch_session_token();

    let candidates = scan_candidates(scratch_dir, cmd.exclude_scratch_ids.as_deref(), now_ms);
    if let Some((scratch_id, display_name)) = claim_most_recent(scratch_dir, candidates, session_token) {
        let file_path = scratch_dir.join(format!("{}.md", scratch_id));
        return Ok(CreateScratchFileResult { scratch_id, file_path: file_path.to_string_lossy().into_owned(), display_name });
    }
    mint_scratch(scratch_dir, cmd.display_name, now_ms, session_token)
}

/// Phase 1: scan the `.md.meta` files, collecting candidates (not saved, not expired, not in
/// `exclude_scratch_ids`) and pruning expired pairs.
pub(super) fn scan_candidates(scratch_dir: &Path, exclude: Option<&[String]>, now_ms: u64) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    let Ok(entries) = std::fs::read_dir(scratch_dir) else { return candidates };
    for entry in entries.flatten() {
        let meta_path = entry.path();
        let fname = meta_path.file_name().and_then(|f| f.to_str()).unwrap_or("").to_string();
        if !fname.ends_with(".md.meta") {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(&meta_path) else { continue };
        let Ok(meta_json) = serde_json::from_str::<serde_json::Value>(&content) else { continue };
        if meta_json.get("saved_to").map_or(false, |v| !v.is_null()) {
            continue;
        }
        let created_at = meta_json.get("created_at").and_then(|v| v.as_u64()).unwrap_or(0);
        let sid = meta_json.get("scratch_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if created_at == 0 || sid.is_empty() {
            continue;
        }
        if exclude.map_or(false, |ex| ex.iter().any(|e| e == &sid)) {
            continue;
        }
        // A note's age counts from its last write: one still in use is not old, however long ago it was made.
        let written_at = written_ms(&scratch_dir.join(format!("{}.md", sid)));
        if now_ms.saturating_sub(created_at.max(written_at)) > THIRTY_DAYS_MS {
            // Prune the expired note and its sidecars, unless a running AgentMux still holds it.
            let claim_path = scratch_dir.join(format!("{}.md.claim", sid));
            if lock_claim(&claim_path).is_some() {
                let _ = std::fs::remove_file(scratch_dir.join(format!("{}.md", sid)));
                let _ = std::fs::remove_file(&meta_path);
                remove_claim(&claim_path);
            }
            continue;
        }
        let display_name = meta_json.get("display_name").and_then(|v| v.as_str()).unwrap_or("Untitled").to_string();
        candidates.push(Candidate { created_at, scratch_id: sid, display_name });
    }
    candidates
}

/// When the file was last written, in ms since 1970; 0 when that can't be read.
fn written_ms(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

/// The locks of the notes this process holds. Each lasts until the process ends, or the note is saved elsewhere.
static HELD_CLAIMS: Mutex<Option<HashMap<PathBuf, File>>> = Mutex::new(None);

fn lock_path(claim_path: &Path) -> PathBuf {
    claim_path.with_extension("claim.lock")
}

/// The OS lock that goes with a claim file, or None while this or another running AgentMux holds it. The lock is on
/// a file of its own: on Windows a locked file can't be read, and the claim file's token is read by older versions.
fn lock_claim(claim_path: &Path) -> Option<File> {
    let file = OpenOptions::new().write(true).create(true).truncate(false).open(lock_path(claim_path)).ok()?;
    file.try_lock().ok()?;
    Some(file)
}

/// Claim a note for this process: its lock, and its token in the claim file. None when it is held already.
fn take_claim(claim_path: &Path, session_token: &str) -> Option<File> {
    let lock = lock_claim(claim_path)?;
    if std::fs::read_to_string(claim_path).is_ok_and(|token| token.trim() == session_token) {
        return None;
    }
    std::fs::write(claim_path, session_token).ok()?;
    Some(lock)
}

fn hold_claim(claim_path: PathBuf, lock: File) {
    let mut held = HELD_CLAIMS.lock().unwrap_or_else(PoisonError::into_inner);
    held.get_or_insert_with(HashMap::new).insert(claim_path, lock);
}

/// Drop a note's claim and its lock: the note is gone.
fn remove_claim(claim_path: &Path) {
    let mut held = HELD_CLAIMS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(held) = held.as_mut() {
        held.remove(claim_path);
    }
    let _ = std::fs::remove_file(claim_path);
    let _ = std::fs::remove_file(lock_path(claim_path));
}

/// Phase 2: claim the most recent candidate nobody holds. The claim stops two calls returning one backing file to
/// two panes, including calls in two AgentMux versions or channels that share this folder. A claim whose process
/// has ended is free again, so a note is recovered after a restart or a crash.
pub(super) fn claim_most_recent(scratch_dir: &Path, mut candidates: Vec<Candidate>, session_token: &str) -> Option<(String, String)> {
    candidates.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    for Candidate { scratch_id: sid, display_name: dname, .. } in &candidates {
        let claim_path = scratch_dir.join(format!("{}.md.claim", sid));
        let Some(lock) = take_claim(&claim_path, session_token) else { continue };
        if scratch_dir.join(format!("{}.md", sid)).exists() {
            hold_claim(claim_path, lock);
            return Some((sid.clone(), dname.clone()));
        }
        // The backing file is gone (deleted externally): release the claim.
        drop(lock);
        remove_claim(&claim_path);
    }
    None
}

/// No reusable candidate: a fresh UUID pair, claimed so subsequent calls don't immediately reuse it.
fn mint_scratch(
    scratch_dir: &Path,
    display_name: Option<String>,
    now_ms: u64,
    session_token: &str,
) -> Result<CreateScratchFileResult, String> {
    let scratch_id = uuid::Uuid::new_v4().to_string();
    let display_name = display_name.unwrap_or_else(|| "Untitled".to_string());
    let file_path = scratch_dir.join(format!("{}.md", scratch_id));
    std::fs::write(&file_path, "").map_err(|e| format!("createscratchfile: {e}"))?;
    let claim_path = scratch_dir.join(format!("{}.md.claim", scratch_id));
    if let Some(lock) = take_claim(&claim_path, session_token) {
        hold_claim(claim_path, lock);
    }
    let meta = serde_json::json!({
        "display_name": display_name,
        "scratch_id": scratch_id,
        "created_at": now_ms,
    });
    let meta_path = scratch_dir.join(format!("{}.md.meta", scratch_id));
    std::fs::write(&meta_path, meta.to_string()).map_err(|e| format!("createscratchfile: meta: {e}"))?;
    Ok(CreateScratchFileResult { scratch_id, file_path: file_path.to_string_lossy().into_owned(), display_name })
}

/// The refusal for a destination the Editor may not write: the same limit as its saves.
pub(super) const OUTSIDE_HOME: &str = "The Editor saves only inside your home folder.";

/// A failed save as a sentence for the person.
pub(super) fn save_error(err: &io::Error, name: &str) -> String {
    match err.kind() {
        io::ErrorKind::AlreadyExists => crate::backend::fs_ops::exists_message(name),
        io::ErrorKind::PermissionDenied => "You don't have permission to save there.".to_string(),
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => "There isn't enough space to save it there.".to_string(),
        _ => format!("Couldn't save it there: {err}"),
    }
}

/// Writes all of `from` to a new file at `dest`. The file is created exclusively, so one that appeared since
/// any earlier check is never replaced; a write that fails part-way leaves nothing behind.
pub(super) fn copy_to_new_file(from: &mut dyn io::Read, dest: &Path) -> io::Result<()> {
    let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(dest)?;
    let written = io::copy(from, &mut out).and_then(|_| out.sync_all());
    drop(out);
    if written.is_err() {
        let _ = std::fs::remove_file(dest);
    }
    written
}

/// Promotes a scratch buffer to a real user-chosen path (Save As, or a name typed into its tab). The errors
/// are sentences, shown to the person as they are.
pub(super) fn move_scratch_file(
    home: &Path,
    scratch_dir: &Path,
    cmd: &MoveScratchFileReq,
) -> Result<MoveScratchFileResult, String> {
    let canonical_home = home.canonicalize().map_err(|e| format!("movescratchfile: home: {e}"))?;
    // The scratch_id has no path components.
    if cmd.scratch_id.contains('/') || cmd.scratch_id.contains('\\') || cmd.scratch_id.contains("..") {
        return Err("movescratchfile: invalid scratch_id".to_string());
    }
    let scratch_path = scratch_dir.join(format!("{}.md", cmd.scratch_id));
    if !scratch_path.exists() {
        return Err("movescratchfile: scratch file not found".to_string());
    }
    let expanded_dest = expand_home_dir_safe(&cmd.destination_path);
    let dest_path = expanded_dest.as_path();

    // A coarse home-boundary check before any filesystem mutation, on the unexpanded path because the
    // destination may not exist yet (canonicalize fails on non-existent paths).
    if !dest_path.starts_with(home) && !in_a_distro_home(dest_path) {
        return Err(OUTSIDE_HOME.to_string());
    }
    // Reject ".." components before create_dir_all: the coarse starts_with check is purely lexical and passes
    // paths like ~/foo/../../../tmp/evil because the prefix matches, but create_dir_all would then materialize
    // directories outside the home boundary before the canonical check fires.
    if dest_path.components().any(|c| c == std::path::Component::ParentDir) {
        return Err("A path can't contain “..”.".to_string());
    }
    // The file's own name follows the rules a rename does (Windows' reserved names and characters, a
    // trailing dot or space), so the file saved is the file named.
    let name = dest_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    crate::backend::fs_ops::validate_new_name(&name)?;
    // An existing destination is refused before any folder is made. `symlink_metadata`, so a dangling link
    // counts as taken; the exclusive create below is what holds if something appears in between.
    if std::fs::symlink_metadata(dest_path).is_ok() {
        return Err(crate::backend::fs_ops::exists_message(&name));
    }
    if let Some(parent) = dest_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| save_error(&e, &name))?;
    }
    // Canonicalize the parent (now guaranteed to exist) and append the filename.
    let canonical_dest = dest_path
        .parent()
        .and_then(|p| p.canonicalize().ok())
        .map(|p| p.join(dest_path.file_name().unwrap_or_default()))
        .ok_or_else(|| "movescratchfile: invalid destination path".to_string())?;
    // The fine-grained home-boundary check, with canonical paths.
    if !editor_may_change(&canonical_dest, &canonical_home) {
        return Err(OUTSIDE_HOME.to_string());
    }
    // Copy, then remove the scratch source (a cross-device-safe move): the buffer's file goes only once the
    // real one is whole.
    let mut scratch = std::fs::File::open(&scratch_path).map_err(|e| save_error(&e, &name))?;
    copy_to_new_file(&mut scratch, &canonical_dest).map_err(|e| save_error(&e, &name))?;
    drop(scratch);
    std::fs::remove_file(&scratch_path).map_err(|e| format!("movescratchfile: remove scratch: {e}"))?;
    // Clean up the .meta sidecar and the claim.
    let _ = std::fs::remove_file(scratch_dir.join(format!("{}.md.meta", cmd.scratch_id)));
    remove_claim(&scratch_dir.join(format!("{}.md.claim", cmd.scratch_id)));
    Ok(MoveScratchFileResult { file_path: canonical_dest.to_string_lossy().into_owned() })
}

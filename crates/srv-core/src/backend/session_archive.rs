// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Session archival and cleanup (Phase 3.3 — ultra-long-sessions).
//!
//! Responsibilities:
//!   1. Periodic sweep: archive sessions inactive for `inactive_days` days by
//!      compressing their FileStore "output" file to `archive_dir/<block_id>.jsonl.gz`
//!      and freeing the FileStore entry.
//!
//! Archives are never deleted: AgentMux keeps agent history forever.
//!
//! The sweep archives through the same `archive_session_output` the RPC
//! handlers in `server/app_api/session.rs` call; those handlers also use
//! `restore_session_output` and `read_session_output` from this module.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;

use crate::backend::blockcontroller::session_stats::{
    META_SESSION_LAST_ACTIVITY_MS, META_SESSION_LINE_COUNT,
};
use crate::backend::obj::{Block, MetaMapType};
use crate::backend::storage::filestore::{FileStore, FileMeta, FileOpts};
use crate::backend::storage::store::Store;
use crate::backend::transcript::source::TranscriptSource;

// ---- Meta key constants for archival state ----

/// Unix ms when the session was last archived.
pub const META_SESSION_ARCHIVED_AT: &str = "session:archived_at";
/// Byte count before compression (original output size).
pub const META_SESSION_ARCHIVED_BYTES: &str = "session:archived_bytes";
/// Absolute path to the `.jsonl.gz` archive file.
pub const META_SESSION_ARCHIVE_PATH: &str = "session:archive_path";
/// Beside [`META_SESSION_ARCHIVED_AT`]: `true` when the sweep archived the session (it had only been left alone for a while, and
/// nobody ended the conversation), `false` for an archive somebody asked for (every "start fresh" is one). Absent for one from
/// before this key ([`archived_idle`] tells those apart).
pub const META_SESSION_ARCHIVED_IDLE: &str = "session:archived_idle";
/// The sweep archives a session with no activity for this many days.
pub const INACTIVE_DAYS: u64 = 7;

/// Whether the block's conversation was ended by an archive: its next session starts without it. One that the sweep archived
/// goes on where it was.
pub fn ended_by_archive(meta: &MetaMapType) -> bool {
    meta.get(META_SESSION_ARCHIVED_AT).and_then(|v| v.as_i64()).is_some_and(|v| v > 0) && !archived_idle(meta)
}

/// Whether the sweep archived the session. An archive from before [`META_SESSION_ARCHIVED_IDLE`] is the sweep's when the
/// session had been left alone for [`INACTIVE_DAYS`] by then: the sweep runs every hour, so hardly anybody was there before it.
pub fn archived_idle(meta: &MetaMapType) -> bool {
    let ms = |key: &str| meta.get(key).and_then(|v| v.as_i64()).unwrap_or(0);
    meta.get(META_SESSION_ARCHIVED_IDLE).and_then(|v| v.as_bool()).unwrap_or_else(|| {
        let (archived, active) = (ms(META_SESSION_ARCHIVED_AT), ms(META_SESSION_LAST_ACTIVITY_MS));
        archived > 0 && active > 0 && archived - active >= INACTIVE_DAYS as i64 * 86_400_000
    })
}

/// Write [`META_SESSION_ARCHIVED_IDLE`] on the block.
fn set_archived_idle(mstore: &Arc<Store>, block_id: &str, idle: bool) -> Result<(), String> {
    let mut meta = MetaMapType::new();
    meta.insert(META_SESSION_ARCHIVED_IDLE.to_string(), serde_json::Value::Bool(idle));
    crate::backend::wcore::object_meta::update_object_meta(mstore, &format!("block:{block_id}"), &meta).map_err(|e| format!("update_object_meta: {e}"))
}

/// FileStore filename for session output.
const OUTPUT_FILENAME: &str = "output";
/// Receive-time sidecar (see `agent_session::TSIDX_FILE`) — archived,
/// deleted, and restored in lockstep with `output` (codex P2 on PR #2508):
/// leaving it behind would mis-time a fresh session's lines (new output
/// restarts at offset 0 under stale entries), and dropping it from the
/// archive loses the timestamps the sidecar exists to preserve.
const TSIDX_FILENAME: &str = crate::backend::agent_session::session_io::TSIDX_FILE;

// ---------------------------------------------------------------------------
// Shared helpers — used by both the RPC handlers and the sweep
// ---------------------------------------------------------------------------

use agentmux_common::time::now_ms;

/// Compress `data` with gzip and write to `dest_path`.
fn write_gz(data: &[u8], dest_path: &Path) -> Result<(), String> {
    let file = std::fs::File::create(dest_path)
        .map_err(|e| format!("create archive file {}: {e}", dest_path.display()))?;
    let mut encoder = GzEncoder::new(file, Compression::default());
    encoder.write_all(data)
        .map_err(|e| format!("compress: {e}"))?;
    encoder.finish()
        .map_err(|e| format!("gz finish: {e}"))?;
    Ok(())
}

/// Decompress a `.gz` file and return raw bytes.
fn read_gz(src_path: &Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(src_path)
        .map_err(|e| format!("open archive {}: {e}", src_path.display()))?;
    let mut decoder = GzDecoder::new(file);
    let mut out = Vec::new();
    decoder.read_to_end(&mut out)
        .map_err(|e| format!("decompress: {e}"))?;
    Ok(out)
}

/// Ensure the archive directory exists.
fn ensure_archive_dir(archive_dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(archive_dir)
        .map_err(|e| format!("create archive dir {}: {e}", archive_dir.display()))
}

/// Refuses to archive from the agent's zone (`zone_bytes`) while the block's own copy, which archiving deletes, ends
/// with a line written after the zone's last one that the zone does not hold: a shared write failed and has not been
/// made up. A later pass archives the session once it has.
fn keep_unsent_lines(block_fs: &FileStore, block_id: &str, source: &TranscriptSource, zone_bytes: &[u8]) -> Result<(), String> {
    if !source.global {
        return Ok(());
    }
    let read = |e: crate::backend::storage::error::StoreError| format!("filestore read: {e}");
    let Some(own) = block_fs.stat(block_id, OUTPUT_FILENAME).map_err(read)? else { return Ok(()) };
    if source.stat().is_some_and(|(_, zone_at)| own.modts < zone_at) {
        return Ok(());
    }
    let own = block_fs.read_file(block_id, OUTPUT_FILENAME).map_err(read)?.unwrap_or_default();
    let last = own.split(|&b| b == b'\n').rfind(|line| !line.is_empty());
    match last {
        Some(last) if !zone_bytes.split(|&b| b == b'\n').any(|line| line == last) => {
            Err("the shared transcript still lacks lines of this session; not archived".to_string())
        }
        _ => Ok(()),
    }
}

// ---------------------------------------------------------------------------
// archive_session_output
// ---------------------------------------------------------------------------

/// Archive the FileStore "output" file for `block_id`:
///   1. Read bytes from FileStore.
///   2. Compress to `archive_dir/<block_id>.jsonl.gz`.
///   3. Delete the FileStore entry to reclaim SQLite space.
///   4. Write archive meta keys to the block.
///
/// Returns `(archived_bytes, archived_at_ms)`.
/// If the FileStore entry is missing or empty, returns `(0, now_ms)` — no-op, except that a session the sweep had archived
/// counts as ended from now on ([`ended_by_archive`]): somebody asked for this archive.
///
/// The bytes come from where the pane reads them ([`TranscriptSource`]): the agent's own zone in the global
/// transcript store when the block is a defined agent's and the zone has content, else the block's own copy.
/// Only the block's own files are deleted (the zone holds the agent's whole record and is not this block's to
/// delete); with no block copy that delete finds nothing.
pub fn archive_session_output(
    mstore: &Arc<Store>,
    filestore: &Arc<FileStore>,
    block_id: &str,
    archive_dir: &Path,
) -> Result<(u64, i64), String> {
    let global = crate::backend::agent_session::global_transcript_store().map(|g| g.as_ref());
    archive_session_output_with(mstore, filestore, global, block_id, archive_dir)
}

/// [`archive_session_output`] with the global transcript store given (tests install none).
pub fn archive_session_output_with(
    mstore: &Arc<Store>,
    filestore: &Arc<FileStore>,
    global: Option<&FileStore>,
    block_id: &str,
    archive_dir: &Path,
) -> Result<(u64, i64), String> {
    // A line whose shared write failed is only in the block's own copy, which is deleted below.
    if let Some(gfs) = global {
        crate::backend::transcript::live::send_unshared(block_id, gfs);
    }
    let source = TranscriptSource::resolve_with(filestore, global, mstore, block_id);
    // The transcript and its receive-time sidecar from ONE snapshot: the compact pass rewrites the
    // end of a transcript in place (SPEC_TRANSCRIPT_STORE_COMPACT_PASS_HOLD_2026_12_03.md §4), so a
    // sidecar read on its own could describe bytes this archive does not hold.
    let mut files = source
        .fs
        .read_files_consistent(&source.zone, &[OUTPUT_FILENAME, TSIDX_FILENAME])
        .map_err(|e| format!("filestore read: {e}"))?;
    let sidecar = files.pop().flatten().unwrap_or_default();
    let raw_bytes = match files.pop().flatten() {
        Some(b) if !b.is_empty() => b,
        _ => {
            // Nothing to archive
            if mstore.get::<Block>(block_id).ok().flatten().is_some_and(|b| archived_idle(&b.meta)) {
                set_archived_idle(mstore, block_id, false)?;
            }
            return Ok((0, now_ms()));
        }
    };

    keep_unsent_lines(filestore, block_id, &source, &raw_bytes)?;
    let archived_bytes = raw_bytes.len() as u64;

    ensure_archive_dir(archive_dir)?;

    let archive_path = archive_dir.join(format!("{}.jsonl.gz", block_id));
    write_gz(&raw_bytes, &archive_path)?;

    let archived_at = now_ms();

    // Write archive metadata BEFORE deleting the FileStore entry. If the meta
    // update fails, the session data is still retrievable from FileStore and
    // the orphaned .gz can be cleaned up by the next sweep. Deleting first
    // would orphan the session if the meta write then failed.
    let mut meta = MetaMapType::new();
    meta.insert(META_SESSION_ARCHIVED_AT.to_string(), serde_json::json!(archived_at));
    meta.insert(META_SESSION_ARCHIVED_BYTES.to_string(), serde_json::json!(archived_bytes));
    meta.insert(
        META_SESSION_ARCHIVE_PATH.to_string(),
        serde_json::json!(archive_path.to_string_lossy().as_ref()),
    );
    meta.insert(META_SESSION_ARCHIVED_IDLE.to_string(), serde_json::Value::Bool(false));

    let oref_str = format!("block:{}", block_id);
    if let Err(e) = crate::backend::wcore::object_meta::update_object_meta(mstore, &oref_str, &meta) {
        // Roll back the archive file so we don't leak disk on retry
        let _ = std::fs::remove_file(&archive_path);
        return Err(format!("update_object_meta: {e}"));
    }

    // The sidecar read in the same snapshot as the output: archive it next to the .jsonl.gz
    // (best-effort — auxiliary timing data) before it is deleted below.
    if !sidecar.is_empty() {
        let ts_path = archive_dir.join(format!("{}.tsidx.gz", block_id));
        if let Err(e) = write_gz(&sidecar, &ts_path) {
            tracing::warn!(block_id = %block_id, error = %e, "session_archive: tsidx archive write failed (output archive unaffected)");
        }
    }
    // Meta is now persisted; safe to reclaim the FileStore entry, with both
    // sidecars, in one transaction (5a-2b): a restarted session must not
    // inherit stale offset stamps, and a stale output.idx could pass
    // read_range's covered_size check by coincidence.
    if let Err(e) = filestore.delete_files(block_id, &[OUTPUT_FILENAME, TSIDX_FILENAME, "output.idx"]) {
        tracing::warn!(
            block_id = %block_id,
            error = %e,
            "session_archive: failed to delete filestore entry after archiving (meta already updated)"
        );
    }

    tracing::info!(
        block_id = %block_id,
        archived_bytes = archived_bytes,
        archive_path = %archive_path.display(),
        "session archived"
    );

    Ok((archived_bytes, archived_at))
}

// ---------------------------------------------------------------------------
// restore_session_output
// ---------------------------------------------------------------------------

/// How a Restore ended: a Restore never replaces a transcript that has newer output without saying so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreOutcome {
    /// The archive was written back as the pane's transcript.
    Restored { bytes: u64, lines: u64, archived_at_ms: i64 },
    /// The pane has output newer than the archive (or the archive cannot be read while the pane has output): nothing was
    /// replaced and the archive marker, which no longer describes the pane, was cleared. The archive file stays.
    KeptLive { live_lines: u64, live_bytes: u64, archive_lines: u64, archived_at_ms: i64 },
}

/// The pane's current transcript when it has one: bytes, lines and the time it last changed. It is where
/// [`TranscriptSource`] reads an unarchived pane (the agent's own zone, else the block's copy), looked at with the archive
/// marker ignored: a stale marker is what makes the pane read the block's copy instead.
fn live_transcript(block_fs: &FileStore, global: Option<&FileStore>, block: &Block, block_id: &str) -> Option<(u64, u64, i64)> {
    let mut candidates: Vec<(&FileStore, String)> = vec![(block_fs, block_id.to_string())];
    if let (Some(gfs), Some(zone)) = (global, crate::backend::agent_session::agent_zone_for_block_meta(&block.meta)) {
        let agent_id = crate::backend::obj::meta_get_string(&block.meta, "agentId", "");
        if crate::backend::providers::get_provider(&agent_id).is_none() {
            candidates.push((gfs, zone));
        }
    }
    let newest = candidates
        .into_iter()
        .filter_map(|(fs, zone)| match fs.stat(&zone, OUTPUT_FILENAME) {
            Ok(Some(file)) if file.size > 0 => Some((file.modts, fs, zone)),
            _ => None,
        })
        .max_by_key(|(modts, _, _)| *modts)?;
    let (modts, fs, zone) = newest;
    let bytes = fs.read_file(&zone, OUTPUT_FILENAME).ok().flatten()?;
    Some((bytes.len() as u64, bytecount_lines(&bytes), modts))
}

/// Restore an archived session back into FileStore:
///   1. Read `session:archive_path` from block meta.
///   2. Unless the pane has output newer than the archive: decompress and write the bytes back.
///   3. Clear archive meta keys (keep the .gz file as backup).
///
/// A pane that wrote output after it was archived is not archived any more, whatever its marker says: replacing its
/// transcript with the older archive would lose what it shows, so that is refused, the stale marker is cleared, and the
/// outcome says so ([`RestoreOutcome::KeptLive`]).
pub fn restore_session_output(
    mstore: &Arc<Store>,
    filestore: &Arc<FileStore>,
    block_id: &str,
) -> Result<RestoreOutcome, String> {
    let global = crate::backend::agent_session::global_transcript_store().map(|g| g.as_ref());
    restore_session_output_with(mstore, filestore, global, block_id)
}

/// [`restore_session_output`] with the global transcript store given (tests install none).
pub fn restore_session_output_with(
    mstore: &Arc<Store>,
    filestore: &Arc<FileStore>,
    global: Option<&FileStore>,
    block_id: &str,
) -> Result<RestoreOutcome, String> {
    // Read archive path from block meta
    let block: Block = mstore
        .get(block_id)
        .map_err(|e| format!("mstore.get: {e}"))?
        .ok_or_else(|| format!("BLOCK_NOT_FOUND: {}", block_id))?;
    let archived_at_ms = block.meta.get(META_SESSION_ARCHIVED_AT).and_then(|v| v.as_i64()).unwrap_or(0);
    let live = live_transcript(filestore, global, &block, block_id);
    let archive_path_str = block.meta.get(META_SESSION_ARCHIVE_PATH).and_then(|v| v.as_str()).map(str::to_string);
    let archive = match archive_path_str.as_deref() {
        Some(path) => read_gz(&PathBuf::from(path)),
        None => Err(format!("session:archive_path not set for block {}", block_id)),
    };
    if let Some((live_bytes, live_lines, live_modts)) = live {
        // The archive is older than what the pane holds, or cannot be read at all: the pane is not archived.
        if archive.is_err() || archived_at_ms <= 0 || live_modts > archived_at_ms {
            let archive_lines = archive.as_ref().map(|a| bytecount_lines(a)).unwrap_or(0);
            clear_archive_marker(mstore, block_id)?;
            tracing::info!(
                block_id = %block_id,
                live_lines = live_lines,
                archived_at_ms = archived_at_ms,
                "session restore refused: the pane has output newer than the archive; the stale archive marker is cleared"
            );
            return Ok(RestoreOutcome::KeptLive { live_lines, live_bytes, archive_lines, archived_at_ms });
        }
    }
    let archive_path = PathBuf::from(archive_path_str.ok_or_else(|| format!("session:archive_path not set for block {}", block_id))?);
    let raw_bytes = archive?;
    let restored_bytes = raw_bytes.len() as u64;
    let restored_lines = bytecount_lines(&raw_bytes);

    // Recreate the FileStore entry (may already be gone after archival) in
    // one transaction (5a-2b): the restored content with a new generation,
    // and no sidecar left describing whatever `output` held before. A reader
    // never sees the file missing or half-restored.
    filestore
        .replace_file(block_id, OUTPUT_FILENAME, &raw_bytes, &[TSIDX_FILENAME, "output.idx"])
        .map_err(|e| format!("replace_file: {e}"))?;

    // Restore the tsidx sidecar when its archive exists (best-effort —
    // pre-sidecar archives simply have none, and restored history without
    // stamps degrades to the carry-forward day rule, not an error).
    let ts_path = archive_path
        .parent()
        .map(|d| d.join(format!("{}.tsidx.gz", block_id)))
        .filter(|p| p.exists());
    if let Some(ts_path) = ts_path {
        match read_gz(&ts_path) {
            Ok(ts_bytes) if !ts_bytes.is_empty() => {
                let created = filestore
                    .make_file(block_id, TSIDX_FILENAME, FileMeta::default(), FileOpts::default());
                if created.is_ok() {
                    if let Err(e) = filestore.append_data(block_id, TSIDX_FILENAME, &ts_bytes) {
                        tracing::warn!(block_id = %block_id, error = %e, "session_archive: tsidx restore append failed");
                    }
                }
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(block_id = %block_id, error = %e, "session_archive: tsidx restore read failed");
            }
        }
    }

    // Clear archive meta keys (keep the .gz as backup — don't delete it)
    clear_archive_marker(mstore, block_id)?;

    tracing::info!(
        block_id = %block_id,
        restored_bytes = restored_bytes,
        archive_path = %archive_path.display(),
        "session restored"
    );

    Ok(RestoreOutcome::Restored { bytes: restored_bytes, lines: restored_lines, archived_at_ms })
}

/// Forget that the block's session was archived (`session:archived_at`, `archived_bytes`, `archive_path`); the archive
/// file stays. Called by a Restore, and by a session that writes output again: such a pane is not archived any more, and
/// a marker left behind makes it read the block's own (empty) copy instead of the agent's transcript and hides it behind
/// an ARCHIVED badge.
pub fn clear_archive_marker(mstore: &Arc<Store>, block_id: &str) -> Result<(), String> {
    let mut meta = MetaMapType::new();
    meta.insert(META_SESSION_ARCHIVED_AT.to_string(), serde_json::Value::Null);
    meta.insert(META_SESSION_ARCHIVED_BYTES.to_string(), serde_json::Value::Null);
    meta.insert(META_SESSION_ARCHIVE_PATH.to_string(), serde_json::Value::Null);
    meta.insert(META_SESSION_ARCHIVED_IDLE.to_string(), serde_json::Value::Null);
    let oref_str = format!("block:{}", block_id);
    crate::backend::wcore::object_meta::update_object_meta(mstore, &oref_str, &meta)
        .map_err(|e| format!("update_object_meta: {e}"))
}

// ---------------------------------------------------------------------------
// read_session_output — used by session:export
// ---------------------------------------------------------------------------

/// Read the raw session output bytes, whether from FileStore (live) or archive.
/// Returns `(bytes, line_count)`.
///
/// Live output is read from where the pane reads it ([`TranscriptSource`]): the agent's own zone in the global
/// transcript store when the block is a defined agent's and the zone has content, else the block's own copy.
pub fn read_session_output(
    mstore: &Arc<Store>,
    filestore: &Arc<FileStore>,
    block_id: &str,
) -> Result<(Vec<u8>, u64), String> {
    let global = crate::backend::agent_session::global_transcript_store().map(|g| g.as_ref());
    read_session_output_with(mstore, filestore, global, block_id)
}

/// [`read_session_output`] with the global transcript store given (tests install none).
pub fn read_session_output_with(
    mstore: &Arc<Store>,
    filestore: &Arc<FileStore>,
    global: Option<&FileStore>,
    block_id: &str,
) -> Result<(Vec<u8>, u64), String> {
    // Check if session is archived
    let block: Block = mstore
        .get(block_id)
        .map_err(|e| format!("mstore.get: {e}"))?
        .ok_or_else(|| format!("BLOCK_NOT_FOUND: {}", block_id))?;

    let is_archived = block
        .meta
        .get(META_SESSION_ARCHIVED_AT)
        .and_then(|v| v.as_i64())
        .map(|v| v > 0)
        .unwrap_or(false);

    let raw_bytes = if is_archived {
        let archive_path_str = block
            .meta
            .get(META_SESSION_ARCHIVE_PATH)
            .and_then(|v| v.as_str())
            .ok_or_else(|| "session:archive_path not set".to_string())?
            .to_string();
        read_gz(Path::new(&archive_path_str))?
    } else {
        let source = TranscriptSource::resolve_with(filestore, global, mstore, block_id);
        source
            .fs
            .read_file(&source.zone, OUTPUT_FILENAME)
            .map_err(|e| format!("filestore read: {e}"))?
            .unwrap_or_default()
    };

    let line_count = bytecount_lines(&raw_bytes);
    Ok((raw_bytes, line_count))
}

/// Count non-empty lines in a byte buffer.
fn bytecount_lines(data: &[u8]) -> u64 {
    let text = String::from_utf8_lossy(data);
    text.lines().filter(|l| !l.trim().is_empty()).count() as u64
}

// ---------------------------------------------------------------------------
// Default archive directory
// ---------------------------------------------------------------------------

/// Returns `~/.agentmux/archives/`, or `None` if the home directory cannot be determined.
pub fn default_archive_dir() -> Option<PathBuf> {
    // Stays fallible on purpose. bootstrap/background.rs treats None as
    // "disable the archiver", with an explicit comment saying a relative
    // fallback would otherwise write archives under the CWD. Routing this
    // through the infallible get_mux_data_dir() silently defeated that guard.
    crate::srv_info::agentmux_root().map(|root| root.join("archives"))
}

// ---------------------------------------------------------------------------
// SessionArchiver — periodic sweep
// ---------------------------------------------------------------------------

/// Periodic session archival.
pub struct SessionArchiver {
    mstore: Arc<Store>,
    filestore: Arc<FileStore>,
    /// Sessions with no activity for this many days get archived.
    pub inactive_days: u64,
    /// Directory where `.jsonl.gz` files are written.
    pub archive_dir: PathBuf,
}

/// Statistics from a single sweep run.
#[derive(Debug, Clone, Default)]
pub struct SessionArchiverStats {
    pub archived_count: u32,
    pub bytes_freed: u64,
}

impl SessionArchiver {
    pub fn new(
        mstore: Arc<Store>,
        filestore: Arc<FileStore>,
        inactive_days: u64,
        archive_dir: PathBuf,
    ) -> Self {
        Self { mstore, filestore, inactive_days, archive_dir }
    }

    /// Run one sweep:
    ///   1. Find all agent blocks inactive for `inactive_days`.
    ///   2. Archive each one (compress → delete FileStore).
    pub async fn sweep(&self) -> Result<SessionArchiverStats, String> {
        let mut stats = SessionArchiverStats::default();
        let now = now_ms();
        let cutoff_ms = self.inactive_days as i64 * 86_400_000;

        // Collect all blocks
        let all_blocks: Vec<Block> = self
            .mstore
            .get_all::<Block>()
            .map_err(|e| format!("get_all blocks: {e}"))?;

        for block in &all_blocks {
            // Only agent panes
            let view = block.meta.get("view").and_then(|v| v.as_str()).unwrap_or("");
            if view != "agent" {
                continue;
            }

            // Skip if already archived
            let archived_at = block
                .meta
                .get(META_SESSION_ARCHIVED_AT)
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            if archived_at > 0 {
                continue;
            }

            // Skip if session:last_activity_ms is missing (fresh session)
            let last_activity = match block
                .meta
                .get(META_SESSION_LAST_ACTIVITY_MS)
                .and_then(|v| v.as_i64())
            {
                Some(v) if v > 0 => v,
                _ => continue,
            };

            // Skip if session has no lines
            let line_count = block
                .meta
                .get(META_SESSION_LINE_COUNT)
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            if line_count == 0 {
                continue;
            }

            // Check inactivity threshold
            if now - last_activity < cutoff_ms {
                continue;
            }

            // Archive it
            match archive_session_output(
                &self.mstore,
                &self.filestore,
                &block.oid,
                &self.archive_dir,
            ) {
                Ok((bytes, _)) => {
                    // Without this mark the archive reads as one somebody asked for, and the agent's next session starts blank.
                    if bytes > 0 {
                        if let Err(e) = set_archived_idle(&self.mstore, &block.oid, true) {
                            tracing::warn!(block_id = %block.oid, error = %e, "session archiver: could not note that nobody ended this conversation");
                        }
                    }
                    stats.archived_count += 1;
                    stats.bytes_freed += bytes;
                    tracing::info!(
                        block_id = %block.oid,
                        bytes_freed = bytes,
                        "session archiver: auto-archived inactive session"
                    );
                }
                Err(e) => {
                    tracing::warn!(
                        block_id = %block.oid,
                        error = %e,
                        "session archiver: failed to archive session"
                    );
                }
            }
        }

        Ok(stats)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod restore_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use crate::backend::storage::filestore::FileStore;
    use crate::backend::storage::store::Store;

    /// Verify that a block with old last_activity gets archived by the sweeper.
    /// Uses in-memory stores — no disk I/O needed for this unit test.
    #[tokio::test]
    async fn test_sweep_archives_inactive_session() {
        // Build a temp dir for archives
        let tmp_dir = tempfile::tempdir().expect("tempdir");
        let archive_dir = tmp_dir.path().to_path_buf();

        // In-memory FileStore with output data
        let filestore = Arc::new(
            FileStore::open_in_memory().expect("filestore"),
        );
        // Write a fake "output" file for the block. The ID must be a
        // valid UUID — `archive_session_output` calls
        // `update_object_meta`, which parses the ORef
        // `format!("block:{}", block_id)` via `ORef::parse` and
        // rejects non-UUID oids. The earlier "blk-sweep-test" string
        // failed silently inside the sweep's logged-but-suppressed
        // error path.
        let block_id_owned = uuid::Uuid::new_v4().to_string();
        let block_id = block_id_owned.as_str();
        filestore
            .make_file(block_id, OUTPUT_FILENAME, FileMeta::default(), FileOpts::default())
            .expect("make_file");
        filestore
            .append_data(block_id, OUTPUT_FILENAME, b"line1\nline2\n")
            .expect("append_data");

        // In-memory Store
        let db_dir = tmp_dir.path().join("wdb");
        std::fs::create_dir_all(&db_dir).unwrap();
        let mstore = Arc::new(
            Store::open(&db_dir.join("objects.db")).expect("mstore"),
        );

        // Insert a fake Block object with required meta
        use crate::backend::obj::{Block, MetaMapType};
        let mut meta = MetaMapType::new();
        meta.insert("view".to_string(), serde_json::json!("agent"));
        // last_activity 10 days ago (well past the 7-day threshold)
        let ten_days_ago = now_ms() - 10 * 86_400_000;
        meta.insert(
            META_SESSION_LAST_ACTIVITY_MS.to_string(),
            serde_json::json!(ten_days_ago),
        );
        meta.insert(META_SESSION_LINE_COUNT.to_string(), serde_json::json!(2u64));

        let mut block = Block {
            oid: block_id.to_string(),
            parentoref: String::new(),
            version: 1,
            runtimeopts: None,
            stickers: None,
            meta,
            subblockids: None,
        };
        mstore.insert(&mut block).expect("mstore insert");

        // Run the archiver (1-day inactive threshold to keep test fast)
        let archiver = SessionArchiver::new(
            mstore.clone(),
            filestore.clone(),
            1, // 1 day inactive threshold
            archive_dir.clone(),
        );

        let stats = archiver.sweep().await.expect("sweep");
        assert_eq!(stats.archived_count, 1, "should archive 1 session");
        assert!(stats.bytes_freed > 0, "should free bytes");

        // Verify the FileStore entry was deleted
        let remaining = filestore.stat(block_id, OUTPUT_FILENAME).unwrap();
        assert!(remaining.is_none(), "filestore entry should be deleted after archive");

        // Verify the .gz file was created
        let gz_path = archive_dir.join(format!("{}.jsonl.gz", block_id));
        assert!(gz_path.exists(), ".gz file should exist");

        // Verify the block meta was updated
        let updated_block: Option<Block> = mstore.get(block_id).unwrap();
        let updated_block = updated_block.expect("block still in store");
        let archived_at = updated_block
            .meta
            .get(META_SESSION_ARCHIVED_AT)
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        assert!(archived_at > 0, "session:archived_at should be set");
        assert!(!ended_by_archive(&updated_block.meta), "nobody ended the conversation");

        // Somebody starts fresh on the pane the sweep had archived: nothing is left to archive, and the conversation is ended.
        assert_eq!(archive_session_output_with(&mstore, &filestore, None, block_id, &archive_dir).unwrap().0, 0);
        let ended = mstore.get::<Block>(block_id).unwrap().unwrap();
        assert!(ended_by_archive(&ended.meta));
    }

    #[test]
    fn an_archive_somebody_asked_for_ends_the_conversation_and_writing_again_takes_every_mark_away() {
        let r = rig();
        put(&r.block_fs, &r.block_id, OUTPUT_FILENAME, b"line\n");
        let archive_dir = tempfile::tempdir().unwrap();
        let meta = || r.mstore.get::<Block>(&r.block_id).unwrap().unwrap().meta;
        assert!(!ended_by_archive(&meta()), "not archived");
        set_archived_idle(&r.mstore, &r.block_id, true).unwrap();
        archive_session_output_with(&r.mstore, &r.block_fs, Some(&r.global), &r.block_id, archive_dir.path()).unwrap();
        assert!(ended_by_archive(&meta()), "an older mark of the sweep's does not outlive it");
        set_archived_idle(&r.mstore, &r.block_id, true).unwrap();
        clear_archive_marker(&r.mstore, &r.block_id).unwrap();
        assert!(!archived_idle(&meta()) && !ended_by_archive(&meta()));
    }

    /// Archives from before the mark said whose they were: the sweep's are told by how long the session had been left alone.
    #[test]
    fn an_archive_from_an_older_version_is_the_sweeps_when_the_session_had_been_left_alone_for_a_week() {
        const DAY: i64 = 86_400_000;
        let archived = 1_790_000_000_000i64;
        let meta = |idle_for: Option<i64>, mark: Option<bool>| {
            let mut meta = MetaMapType::new();
            meta.insert(META_SESSION_ARCHIVED_AT.to_string(), serde_json::json!(archived));
            if let Some(ms) = idle_for {
                meta.insert(META_SESSION_LAST_ACTIVITY_MS.to_string(), serde_json::json!(archived - ms));
            }
            if let Some(mark) = mark {
                meta.insert(META_SESSION_ARCHIVED_IDLE.to_string(), serde_json::json!(mark));
            }
            meta
        };
        assert!(!ended_by_archive(&meta(Some(7 * DAY), None)), "the sweep's: nobody ended the conversation");
        assert!(ended_by_archive(&meta(Some(7 * DAY - 1), None)), "too early for the sweep: somebody asked for it");
        assert!(ended_by_archive(&meta(None, None)), "nothing says how long it was left alone");
        assert!(ended_by_archive(&meta(Some(30 * DAY), Some(false))), "what the mark says counts first");
        assert!(!ended_by_archive(&meta(Some(DAY), Some(true))));
        assert!(!archived_idle(&MetaMapType::new()), "not archived at all");
    }

    #[test]
    fn test_bytecount_lines() {
        assert_eq!(bytecount_lines(b""), 0);
        assert_eq!(bytecount_lines(b"line1\n"), 1);
        assert_eq!(bytecount_lines(b"line1\nline2\n"), 2);
        assert_eq!(bytecount_lines(b"  \n\nline3\n"), 1); // blanks excluded
    }

    #[test]
    fn test_gz_roundtrip() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        let data = b"hello compressed world\nline2\n";
        write_gz(data, tmp.path()).unwrap();
        let out = read_gz(tmp.path()).unwrap();
        assert_eq!(out, data);
    }

    // ---- where a block's transcript is read from (single copy first, the block's own copy otherwise) ----

    const SINGLE_DEF: &str = "def-single-copy";

    struct Rig {
        _dir: tempfile::TempDir,
        mstore: Arc<Store>,
        block_fs: Arc<FileStore>,
        global: FileStore,
        block_id: String,
    }

    /// A defined agent's block (`agentId` = [`SINGLE_DEF`]), a block store and a global transcript store, all in memory.
    fn rig() -> Rig {
        use crate::backend::obj::{Block, MetaMapType};
        let dir = tempfile::tempdir().expect("tempdir");
        let mstore = Arc::new(Store::open(&dir.path().join("objects.db")).expect("mstore"));
        let block_id = uuid::Uuid::new_v4().to_string();
        let mut meta = MetaMapType::new();
        meta.insert("agentId".to_string(), serde_json::json!(SINGLE_DEF));
        let mut block = Block { oid: block_id.clone(), parentoref: String::new(), version: 1, runtimeopts: None, stickers: None, meta, subblockids: None };
        mstore.insert(&mut block).expect("insert block");
        Rig { _dir: dir, mstore, block_fs: Arc::new(FileStore::open_in_memory().unwrap()), global: FileStore::open_in_memory().unwrap(), block_id }
    }

    fn put(fs: &FileStore, zone: &str, name: &str, bytes: &[u8]) {
        fs.make_file(zone, name, FileMeta::default(), FileOpts::default()).unwrap();
        fs.append_data(zone, name, bytes).unwrap();
    }

    impl Rig {
        fn zone(&self) -> String {
            crate::backend::agent_session::agent_current_zone(SINGLE_DEF)
        }
        fn export(&self, with_global: bool) -> (Vec<u8>, u64) {
            read_session_output_with(&self.mstore, &self.block_fs, with_global.then_some(&self.global), &self.block_id).unwrap()
        }
    }

    #[test]
    fn an_export_of_a_defined_agents_block_reads_the_single_copy_when_the_block_has_none() {
        let r = rig();
        put(&r.global, &r.zone(), OUTPUT_FILENAME, b"only
in the zone
");
        assert_eq!(r.export(true), (b"only
in the zone
".to_vec(), 2));
    }

    #[test]
    fn an_export_reads_the_block_copy_when_there_is_no_single_copy() {
        let r = rig();
        put(&r.block_fs, &r.block_id, OUTPUT_FILENAME, b"block
copy
");
        assert_eq!(r.export(true), (b"block
copy
".to_vec(), 2), "an empty zone: the block's own copy");
        assert_eq!(r.export(false), (b"block
copy
".to_vec(), 2), "no global store: the block's own copy");
    }

    #[test]
    fn an_export_reads_the_single_copy_when_the_block_has_one_too() {
        let r = rig();
        put(&r.global, &r.zone(), OUTPUT_FILENAME, b"one
two
three
");
        put(&r.block_fs, &r.block_id, OUTPUT_FILENAME, b"one
two
");
        assert_eq!(r.export(true), (b"one
two
three
".to_vec(), 3), "the copy the pane reads");
        assert_eq!(r.export(false).0, b"one
two
".to_vec(), "without a global store the block's own copy is all there is");
    }

    #[test]
    fn a_block_that_is_not_a_defined_agents_reads_its_own_copy() {
        use crate::backend::obj::{Block, MetaMapType};
        let r = rig();
        put(&r.global, &r.zone(), OUTPUT_FILENAME, b"the agent's record
");
        let mut meta = MetaMapType::new();
        meta.insert("view".to_string(), serde_json::json!("term"));
        let other = uuid::Uuid::new_v4().to_string();
        let mut block = Block { oid: other.clone(), parentoref: String::new(), version: 1, runtimeopts: None, stickers: None, meta, subblockids: None };
        r.mstore.insert(&mut block).unwrap();
        put(&r.block_fs, &other, OUTPUT_FILENAME, b"its own
");
        let (bytes, _) = read_session_output_with(&r.mstore, &r.block_fs, Some(&r.global), &other).unwrap();
        assert_eq!(bytes, b"its own
".to_vec());
    }

    #[test]
    fn an_archive_takes_the_single_copy_and_leaves_the_agents_zone_alone() {
        let r = rig();
        let record = b"line one
line two
";
        put(&r.global, &r.zone(), OUTPUT_FILENAME, record);
        put(&r.global, &r.zone(), TSIDX_FILENAME, b"stamps");
        let archive_dir = tempfile::tempdir().unwrap();
        let (bytes, at) = archive_session_output_with(&r.mstore, &r.block_fs, Some(&r.global), &r.block_id, archive_dir.path()).unwrap();
        assert_eq!(bytes, record.len() as u64);
        assert!(at > 0);
        let gz = archive_dir.path().join(format!("{}.jsonl.gz", r.block_id));
        assert_eq!(read_gz(&gz).unwrap(), record.to_vec(), "the archive holds the single copy");
        let ts = archive_dir.path().join(format!("{}.tsidx.gz", r.block_id));
        assert_eq!(read_gz(&ts).unwrap(), b"stamps".to_vec(), "and its receive times");
        assert_eq!(r.global.read_file(&r.zone(), OUTPUT_FILENAME).unwrap().as_deref(), Some(&record[..]), "the agent's zone is not the block's to delete");
        // Archived: the export reads the archive, not the zone.
        assert_eq!(r.export(true), (record.to_vec(), 2));
    }

    #[test]
    fn an_archive_has_a_line_whose_shared_write_had_failed() {
        let r = rig();
        let global = Arc::new(FileStore::open_in_memory().unwrap());
        put(&global, &r.zone(), OUTPUT_FILENAME, b"line one\n");
        put(&r.block_fs, &r.block_id, OUTPUT_FILENAME, b"line two\n");
        crate::backend::transcript::live::put_unshared(&r.block_id, &global, &r.zone(), b"line two\n".to_vec());
        let archive_dir = tempfile::tempdir().unwrap();
        archive_session_output_with(&r.mstore, &r.block_fs, Some(&global), &r.block_id, archive_dir.path()).unwrap();
        let gz = archive_dir.path().join(format!("{}.jsonl.gz", r.block_id));
        assert_eq!(read_gz(&gz).unwrap(), b"line one\nline two\n".to_vec());
    }

    #[test]
    fn a_session_is_not_archived_while_the_shared_transcript_lacks_a_line() {
        let r = rig();
        put(&r.global, &r.zone(), OUTPUT_FILENAME, b"line one\n");
        std::thread::sleep(std::time::Duration::from_millis(5));
        put(&r.block_fs, &r.block_id, OUTPUT_FILENAME, b"line two\n");
        let archive_dir = tempfile::tempdir().unwrap();
        assert!(archive_session_output_with(&r.mstore, &r.block_fs, Some(&r.global), &r.block_id, archive_dir.path()).is_err());
        let kept = r.block_fs.read_file(&r.block_id, OUTPUT_FILENAME).unwrap();
        assert_eq!(kept.as_deref(), Some(&b"line two\n"[..]), "the only copy of the line is kept");
    }

    #[test]
    fn an_archive_of_the_block_copy_is_as_it_was() {
        let r = rig();
        put(&r.block_fs, &r.block_id, OUTPUT_FILENAME, b"block
copy
");
        let archive_dir = tempfile::tempdir().unwrap();
        let (bytes, _) = archive_session_output_with(&r.mstore, &r.block_fs, Some(&r.global), &r.block_id, archive_dir.path()).unwrap();
        assert_eq!(bytes, 11);
        assert!(r.block_fs.stat(&r.block_id, OUTPUT_FILENAME).unwrap().is_none(), "the block's copy is deleted");
        assert_eq!(archive_session_output_with(&r.mstore, &r.block_fs, Some(&r.global), &r.block_id, archive_dir.path()).unwrap().0, 0, "nothing left to archive");
    }
}

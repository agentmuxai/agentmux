// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The framer: compresses finished parts of the shared transcript store into
//! frames (SPEC_HISTORY_STORE_COMPRESSION_AND_COMPACTION_2026_10_21.md §5).
//!
//! On unless `agent:transcriptframes` is `false` (the operator's call,
//! 2026-10-25: on by default, the setting stays as the way out). Every srv whose
//! own setting is on runs it (settings are per channel, so no one srv's speaks for the
//! machine); each frame is one transaction that checks its parts first, so
//! two srvs framing at once never conflict. Before each pass it checks that **every** running `agentmux-srv` has said
//! it reads frames, in a file under `readers/` beside the store (written by
//! [`mark_reader`] when a srv opens the store). An older build, or another
//! agent's dev build from an older branch, can't read frames: while one runs,
//! nothing is framed. The store is stamped `user_version` 3 before the first
//! frame, so an older build started later refuses the store and runs from its
//! own copy (`filestore::core`, `GLOBAL_TRANSCRIPT_STORE_FRAMES_VERSION`).
//!
//! Only `output` of agent zones is framed, 16 parts (1 MiB) at a time, never
//! within 8 MiB of the end of the file or a line received in the last 24
//! hours. `frame_parts` writes each frame, reads it back, compares every byte
//! and only then removes the rows, in one transaction.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use crate::backend::storage::error::StoreError;
use crate::backend::transcript::damage;
use crate::backend::storage::filestore::{FileStore, FrameOutcome, CODEC_DELTAS, CODEC_DELTA_API, CODEC_ZSTD, FRAME_PARTS};

/// `agent:transcriptframes`: compress the shared transcript store. On unless `false`.
pub const SETTING_FRAMES: &str = "agent:transcriptframes";
/// `agent:transcriptdeltas`: with frames on, also store the streaming deltas as
/// uuid and length (codec 2). On unless `false`.
pub const SETTING_DELTAS: &str = "agent:transcriptdeltas";

const OUTPUT: &str = "output";
const TSIDX: &str = "output.tsidx";
/// Nothing within this many bytes of a transcript's end is framed.
const MARGIN_BYTES: i64 = 8 << 20;
/// Nothing received this recently is framed.
const MARGIN_MS: i64 = 24 * 60 * 60 * 1000;
/// Frames written per pass, so a pass stays short (about 64 MiB).
pub const PASS_FRAMES: usize = 64;
/// The wait after each frame, so another srv's writes get the lock between frames.
const FRAME_PAUSE: std::time::Duration = std::time::Duration::from_millis(40);
/// The frame codecs this build reads, written in its readers file. Codec 3 (deltas with an `api_message_id`) has been read
/// since the release before the one that writes it, so a build rolled back one release still opens the store.
const READS_CODECS: [i64; 3] = [CODEC_ZSTD, CODEC_DELTAS, CODEC_DELTA_API];
/// The frame codecs the framer writes: every running srv must read all of them before it frames.
const WRITES_CODECS: [i64; 3] = [CODEC_ZSTD, CODEC_DELTAS, CODEC_DELTA_API];

static CONFIG: OnceLock<Arc<crate::backend::wconfig::ConfigState>> = OnceLock::new();

/// Attach the live settings (bootstrap).
pub fn install_config(config: Arc<crate::backend::wconfig::ConfigState>) {
    let _ = CONFIG.set(config);
}

/// Whether the framer runs (`agent:transcriptframes`): unset means on, only an
/// explicit `false` turns it off.
pub fn enabled() -> bool {
    #[cfg(test)]
    if FRAMES_OFF_FOR_TEST.with(std::cell::Cell::get) {
        return false;
    }
    on_unless_false(CONFIG.get().and_then(|c| c.extra_bool(SETTING_FRAMES)))
}

#[cfg(test)]
thread_local! {
    static FRAMES_OFF_FOR_TEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A test's switch: with it on this thread's framer is off, so the store's own bytes can be scanned for a marker
/// (`history_guarantee_tests`, spec 13).
#[cfg(test)]
pub(crate) fn set_frames_off_for_test(off: bool) {
    FRAMES_OFF_FOR_TEST.with(|c| c.set(off));
}

fn on_unless_false(setting: Option<bool>) -> bool {
    setting.unwrap_or(true)
}

fn deltas_enabled() -> bool {
    CONFIG.get().and_then(|c| c.extra_bool(SETTING_DELTAS)).unwrap_or(true)
}

fn readers_dir(store_dir: &Path) -> PathBuf {
    store_dir.join("readers")
}

/// Process start time (seconds since the epoch) of `pid`, as sysinfo reports it.
pub(crate) fn start_time(sys: &sysinfo::System, pid: u32) -> Option<u64> {
    sys.process(sysinfo::Pid::from_u32(pid)).map(|p| p.start_time())
}

pub(crate) fn scan_processes() -> sysinfo::System {
    let mut sys = sysinfo::System::new();
    sys.refresh_processes_specifics(
        sysinfo::ProcessesToUpdate::All,
        true,
        sysinfo::ProcessRefreshKind::nothing()
            .without_tasks()
            .with_cmd(sysinfo::UpdateKind::Always)
            .with_exe(sysinfo::UpdateKind::Always),
    );
    sys
}

/// Say, in `readers/<pid>.json` beside the store, that this srv reads frames.
/// Called when a srv opens the shared store. A file left by a process that has
/// exited is pruned by the framer; the start time in it keeps a reused pid from
/// passing for this one.
pub fn mark_reader(store_dir: &Path) {
    let pid = std::process::id();
    let sys = scan_processes();
    let mark = serde_json::json!({
        "pid": pid,
        "started_s": start_time(&sys, pid).unwrap_or(0),
        "version": env!("CARGO_PKG_VERSION"),
        "codecs": READS_CODECS,
    });
    let dir = readers_dir(store_dir);
    let result = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join(format!("{pid}.json")), mark.to_string()));
    if let Err(e) = result {
        tracing::warn!(error = %e, dir = %dir.display(), "framer: couldn't write this srv's readers file; framing waits for it");
    }
}

pub(crate) fn is_srv(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with("agentmux-srv")
}

/// The last pass's frames, or -1 before the first; and whether it was done.
static LAST_PASS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(-1);

/// Record a pass, for [`steady`].
pub fn note_pass(frames: usize, done: bool) {
    let frames = if done { 0 } else { frames as i64 };
    LAST_PASS.store(frames, std::sync::atomic::Ordering::Relaxed);
}

/// Whether compression has caught up here: off, or its last pass was done or
/// framed at most 4 frames. Before then, giving space back would only have
/// to be done again (SPEC_HISTORY_STORE_RECLAIM_SPACE_2026_10_23 §6).
pub fn steady() -> bool {
    let last = LAST_PASS.load(std::sync::atomic::Ordering::Relaxed);
    !enabled() || (0..=4).contains(&last)
}

/// Another running srv, any build, as a sentence for the log and the Storage
/// view; `None` when this srv is the only one. A reclaim swaps the store's
/// file, so any open connection holds it off, not only an old build's
/// (`filestore::reclaim`).
pub fn other_srv() -> Option<String> {
    let sys = scan_processes();
    let me = std::process::id();
    sys.processes().iter().find_map(|(pid, process)| {
        let name = process.name().to_string_lossy().to_string();
        let monitor = process.cmd().iter().any(|a| a.to_string_lossy() == "--crash-monitor");
        (pid.as_u32() != me && is_srv(&name) && !monitor).then(|| format!("{name} (pid {}) is running", pid.as_u32()))
    })
}

/// The first running srv that hasn't said it reads every frame codec, as a
/// sentence for the log and the Storage view; `None` when all have. Prunes the
/// readers files of processes that have exited.
pub fn who_blocks(store_dir: &Path) -> Option<String> {
    let sys = scan_processes();
    let dir = readers_dir(store_dir);
    // Prune files whose process is gone, or whose pid now belongs to another process.
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let alive = path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.parse::<u32>().ok())
                .and_then(|pid| sys.process(sysinfo::Pid::from_u32(pid)))
                .is_some_and(|p| is_srv(&p.name().to_string_lossy()));
            if !alive {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    for (pid, process) in sys.processes() {
        let name = process.name().to_string_lossy().to_string();
        if !is_srv(&name) || process.cmd().iter().any(|a| a.to_string_lossy() == "--crash-monitor") {
            continue;
        }
        let file = dir.join(format!("{}.json", pid.as_u32()));
        let ok = std::fs::read(&file).ok().is_some_and(|b| reads_frames(&b, process.start_time()));
        if !ok && !keeps_its_own_store(pid.as_u32(), store_dir) {
            return Some(blocker_sentence(&name, pid.as_u32(), process.start_time(), process.exe()));
        }
    }
    None
}

/// Who blocks, for the person: the build, its pid, when it started and where it runs from. A dev or headless build left
/// running for days is the usual blocker, and the person can only end it if they can tell which one it is.
fn blocker_sentence(name: &str, pid: u32, started_s: u64, exe: Option<&Path>) -> String {
    let since = chrono::DateTime::from_timestamp(started_s as i64, 0).map(|t| t.format("%Y-%m-%d %H:%M UTC").to_string());
    let mut facts = vec![format!("pid {pid}")];
    if let Some(since) = since.filter(|_| started_s > 0) {
        facts.push(format!("running since {since}"));
    }
    if let Some(exe) = exe {
        facts.push(exe.display().to_string());
    }
    format!("{name} ({}) can't read compressed history; compression waits until it exits", facts.join(", "))
}

/// The shared transcripts folder a srv's own environment points at, or `None` when it points nowhere (no override set,
/// or its environment couldn't be read): such a srv is taken to use the machine's own store, as every srv did before.
/// A srv started with `AGENTMUX_HOME_OVERRIDE` or `AGENTMUX_SHARED_DIR` (every `task dev` instance and lab home) keeps its
/// shared data, this store's twin, in a folder of its own (`registry::paths::shared_root_ignoring_deferral`, same order).
fn store_dir_named_by(env: &[std::ffi::OsString]) -> Option<PathBuf> {
    let var = |key: &str| {
        env.iter().find_map(|kv| {
            let kv = kv.to_string_lossy();
            let (k, v) = kv.split_once('=')?;
            (k.eq_ignore_ascii_case(key) && !v.is_empty()).then(|| PathBuf::from(v))
        })
    };
    let shared = match var("AGENTMUX_HOME_OVERRIDE") {
        Some(home) => home.join("shared"),
        None => var("AGENTMUX_SHARED_DIR")?,
    };
    Some(shared.join("agents").join("transcripts"))
}

/// Whether two folder names are one folder: the same path, or the same after the system resolves links, ignoring case
/// and separators on the systems that do.
fn same_folder(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let s = p.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
        let s = s.trim_start_matches("//?/").trim_end_matches('/').to_string();
        if cfg!(any(windows, target_os = "macos")) { s.to_lowercase() } else { s }
    };
    norm(a) == norm(b)
}

/// Whether the srv `pid` keeps its shared data in another folder than `store_dir`: it never opens this store, so it cannot
/// be reading frames from it, and waiting for it would hold compression off for as long as it runs. A srv whose environment
/// can't be read, or that names no folder, still counts as a reader of this store.
fn keeps_its_own_store(pid: u32, store_dir: &Path) -> bool {
    let id = sysinfo::Pid::from_u32(pid);
    let mut sys = sysinfo::System::new();
    sys.refresh_processes_specifics(
        sysinfo::ProcessesToUpdate::Some(&[id]),
        true,
        sysinfo::ProcessRefreshKind::nothing().with_environ(sysinfo::UpdateKind::Always),
    );
    let Some(theirs) = sys.process(id).and_then(|p| store_dir_named_by(p.environ())) else { return false };
    !same_folder(&theirs, store_dir)
}

/// Whether a readers file says its process (started at `started_s`) reads
/// every frame codec this build writes.
fn reads_frames(file: &[u8], started_s: u64) -> bool {
    serde_json::from_slice::<serde_json::Value>(file).ok().is_some_and(|v| {
        let started = v.get("started_s").and_then(|s| s.as_u64()).unwrap_or(0);
        let codecs: Vec<i64> = v.get("codecs").and_then(|c| c.as_array()).map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default();
        started.abs_diff(started_s) <= 1 && WRITES_CODECS.iter().all(|c| codecs.contains(c))
    })
}

/// What one pass did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PassReport {
    pub frames: usize,
    pub codec2: usize,
    pub raw_bytes: u64,
    pub stored_bytes: u64,
    pub skipped: usize,
    /// Set when nothing was framed because a srv that can't read frames runs.
    pub waiting: Option<String>,
    /// Every eligible part is framed (no more work until transcripts grow).
    pub done: bool,
    /// The pass stopped early because another srv held the store's write lock
    /// past the busy timeout; the next pass picks up where this one left off.
    pub busy: bool,
}

/// The receive time of the line holding byte `offset` of a transcript, from
/// its sidecar; `None` when the sidecar doesn't say.
fn received_ms(store: &FileStore, zone: &str, offset: i64) -> Option<i64> {
    let size = store.stat(zone, TSIDX).ok()??.size;
    let read = |off: i64, len: i64| store.read_snapshot(|r| r.bytes(zone, TSIDX, off, len));
    let stamps = crate::backend::blockcontroller::shell::stamps::stamps_for(&read, size, &[offset as u64]).ok()??;
    stamps.first().copied().filter(|&ms| ms > 0)
}

/// One pass over the agent transcripts in `store` (at `store_dir`), framing at
/// most `budget` frames. `skip` carries the frames found ineligible (a lost or
/// short part) across passes, so they aren't read again and again.
pub fn pass(store: &FileStore, store_dir: &Path, budget: usize, skip: &mut HashSet<(String, i32)>, now_ms: i64) -> Result<PassReport, StoreError> {
    pass_with(store, &|| who_blocks(store_dir), budget, skip, now_ms)
}

/// [`pass`] with the running-process check given (tests can't depend on
/// which AgentMux builds this machine runs).
fn pass_with(
    store: &FileStore,
    blocks: &dyn Fn() -> Option<String>,
    budget: usize,
    skip: &mut HashSet<(String, i32)>,
    now_ms: i64,
) -> Result<PassReport, StoreError> {
    let mut report = PassReport::default();
    match pass_into(store, blocks, budget, skip, now_ms, &mut report) {
        Ok(()) => Ok(report),
        // Another srv held the store's write lock past the busy timeout (a loaded
        // machine, or a long run of frames from the other srv). Nothing is lost:
        // what this pass framed stays framed, and the next pass carries on.
        Err(e) if is_busy(&e) => {
            tracing::debug!(error = %e, frames = report.frames, "framer: the store is busy; the next pass carries on");
            report.busy = true;
            report.done = false;
            Ok(report)
        }
        Err(e) => Err(e),
    }
}

/// A pass that failed. A corrupt store is the person's to hear about, once, and asks for the rebuild
/// ([`damage::note_corrupt`]): a pass walks every part, so it finds damage that no append or read of
/// one agent's zone reaches, and a pass that only logged left the store damaged for days.
pub fn note_pass_failed(e: &StoreError) {
    note_pass_failed_in(damage::FRAMES_ZONE, e);
}

fn note_pass_failed_in(zone: &str, e: &StoreError) {
    if !damage::note_corrupt(zone, "framer", e) {
        tracing::warn!(error = %e, "framer: pass failed");
    }
}

/// A store error that means "another connection holds the lock", not "something broke".
fn is_busy(e: &StoreError) -> bool {
    matches!(
        e,
        StoreError::Sqlite(rusqlite::Error::SqliteFailure(f, _))
            if matches!(f.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    )
}

/// The body of [`pass_with`], filling `report` as it goes so a pass that fails
/// part-way still reports the frames it wrote.
fn pass_into(
    store: &FileStore,
    blocks: &dyn Fn() -> Option<String>,
    budget: usize,
    skip: &mut HashSet<(String, i32)>,
    now_ms: i64,
    report: &mut PassReport,
) -> Result<(), StoreError> {
    if let Some(who) = blocks() {
        report.waiting = Some(who);
        return Ok(());
    }
    // Stamp first, then look again: a build that opened the store before the
    // stamp is a running process now, and one that starts after it refuses
    // the store. With the deltas on the framer may write codec 3, which a build
    // that reads only codecs 1 and 2 would take for damage, so the store is
    // stamped `GLOBAL_TRANSCRIPT_STORE_API_DELTAS_VERSION` (4) and such a build
    // refuses it; with them off only codec 1 is written and 3 is enough.
    let deltas = deltas_enabled();
    store.stamp_frames_version(if deltas {
        crate::backend::storage::filestore::GLOBAL_TRANSCRIPT_STORE_API_DELTAS_VERSION
    } else {
        crate::backend::storage::filestore::GLOBAL_TRANSCRIPT_STORE_FRAMES_VERSION
    })?;
    if let Some(who) = blocks() {
        report.waiting = Some(who);
        return Ok(());
    }
    // Asking for codec 3 is codec 2 that also takes the lines that carry an `api_message_id`: a frame with none of them
    // is still codec 2, and a frame with no delta line at all is codec 1.
    let codec = if deltas { CODEC_DELTA_API } else { CODEC_ZSTD };
    let pds = 65536i64;
    let step = FRAME_PARTS;
    for zone in store.zone_ids_with_prefix("agent:")? {
        let Some(file) = store.stat(&zone, OUTPUT)? else { continue };
        let limit = file.size - MARGIN_BYTES;
        if limit <= 0 {
            continue;
        }
        let parts_before_limit = (limit / pds) as i32;
        let framed = store.frame_starts(&zone, OUTPUT)?;
        let mut first = 0i32;
        while first + step <= parts_before_limit {
            let key = (zone.clone(), first);
            if framed.contains(&first) || skip.contains(&key) {
                first += step;
                continue;
            }
            let end_byte = (first + step) as i64 * pds - 1;
            if received_ms(store, &zone, end_byte).is_some_and(|ms| now_ms - ms < MARGIN_MS) {
                break; // later parts are newer still
            }
            match store.frame_parts(&zone, OUTPUT, first, step, codec)? {
                FrameOutcome::Framed { raw, stored, codec } => {
                    report.frames += 1;
                    report.raw_bytes += raw as u64;
                    report.stored_bytes += stored as u64;
                    report.codec2 += usize::from(codec == CODEC_DELTAS || codec == CODEC_DELTA_API);
                }
                FrameOutcome::Skipped(why) => {
                    tracing::debug!(zone = %zone, first, why, "framer: skipped");
                    report.skipped += 1;
                    skip.insert(key);
                }
            }
            if report.frames >= budget {
                return Ok(());
            }
            // Between frames, with no lock held: SQLite's busy wait is a sleep and
            // retry, not a queue, so a writer that frames back to back keeps the
            // lock from another srv's writes (and its framer) for as long as it
            // runs, past their busy timeout.
            std::thread::sleep(FRAME_PAUSE);
            first += step;
        }
    }
    report.done = true;
    Ok(())
}

#[cfg(test)]
#[path = "framer_tests.rs"]
mod tests;

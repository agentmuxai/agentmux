// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Background WAL checkpoints for a file-backed [`FileStore`] (Phase 5a-3,
//! SPEC_AGENT_PANE_BOUNDED_LIVE_WINDOW_MIGRATION_2026_09_23.md §6.3.7 item 5).
//!
//! With SQLite's automatic checkpoint, whichever write crosses the WAL
//! threshold (1000 pages) runs the checkpoint itself — and every transcript
//! append rewrites a whole 64 KB part, so that happens about every 60 lines,
//! holding that line's event (which since 5a-3 waits for its write) for the
//! checkpoint's duration: the p99 tail. Store connections therefore run with
//! `wal_autocheckpoint=0`, and this thread checkpoints instead, on its own
//! connection: in WAL mode a PASSIVE checkpoint runs alongside writers and
//! readers, taking no lock they wait on.
//!
//! PASSIVE copies what it can and never blocks; pages a reader still needs
//! stay in the WAL until a later pass.
//!
//! **The log's length is bounded here too.** PASSIVE never restarts the log, and
//! SQLite restarts it by itself only when a write starts while no reader is on
//! it, a moment that reads which overlap never leave. So once the log holds
//! [`RESTART_FRAMES`], this thread restarts it by force. A forced restart holds
//! writes back while it copies what is left and while it waits, so the ordinary
//! pass runs first and the restart is tried only when little is left to copy. It
//! then waits, for at most [`RESTART_WAIT`], for the reads already running to end
//! (later ones go to the database, so they are not in the way). Each refusal
//! doubles the time to the next try, up to [`RESTART_RETRY_LONGEST`]. A log it
//! can't restart is said, with its size.
//!
//! **When it runs** is decided by the frames the WAL holds that have not been
//! copied back yet (`mxFrame - nBackfill`, read from the WAL index), not by the
//! WAL *file's* size: a WAL file never shrinks once it has grown, so a size test
//! stays true for good and every process on the machine would checkpoint four
//! times a second for ever, which is the "second checkpoint shortly after the
//! first" pattern of SQLite's WAL-reset bug (fixed in 3.51.3). An idle store
//! runs no checkpoint. Where the WAL index can't be read, a pass runs only if the
//! WAL file was written since the last look.
//!
//! The file itself is cut back by `journal_size_limit` ([`JOURNAL_SIZE_LIMIT`],
//! set on every connection to the store) when a writer restarts the log, and by
//! the periodic TRUNCATE (`bootstrap::spawn_global_transcripts_truncate_loop`).

#[cfg(not(unix))]
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

/// Copy the WAL back once this many frames (4 KB pages) are waiting: SQLite's
/// own automatic-checkpoint default.
pub(super) const FRAMES_THRESHOLD: u32 = 1000;
/// How often the WAL index is looked at while the WAL is changing.
const POLL: Duration = Duration::from_millis(250);
/// While nothing in the WAL has changed between looks, the wait doubles up to this many times `POLL`.
/// An idle srv then looks every two seconds instead of four times a second, and each look on
/// Windows opens, reads and closes two files.
const IDLE_BACKOFF: u32 = 8;
/// A log this long, in frames (256 MB of 4 KB pages), is restarted by force.
pub(super) const RESTART_FRAMES: u32 = 65_536;
/// How long to the next forced restart after one that worked, or after the first refusal.
const RESTART_RETRY: Duration = Duration::from_secs(5);
/// The longest time between tries of a restart that keeps being refused.
const RESTART_RETRY_LONGEST: Duration = Duration::from_secs(5 * 60);
/// How long a forced restart waits for the reads on the log and for the write lock. Writes wait behind it, so it
/// is well under their own 5 s busy timeout. It does not bound the copy, so a restart is tried only with little left.
const RESTART_WAIT: Duration = Duration::from_secs(1);
/// How often a log that still can't be restarted is said again.
const SAY_EVERY: Duration = Duration::from_secs(10 * 60);
/// The checkpoint connection's busy timeout otherwise.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// Cap the WAL file at 64 MB when a writer restarts the log after a complete
/// checkpoint. It is per connection, so every connection to the store sets it.
pub(super) const JOURNAL_SIZE_LIMIT: &str = "PRAGMA journal_size_limit=67108864;";
/// A page a delete frees is zeroed in place, so removed content does not sit in the
/// database file's free space (SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md §6.1). The
/// setting belongs to a connection, so every connection that can write to the store
/// sets it.
pub(super) const SECURE_DELETE: &str = "PRAGMA secure_delete=ON;";
/// How often the store's structure is checked again after the check at start
/// (spec §7.4: "on the existing 30-minute checkpoint").
pub(super) const QUICK_CHECK_EVERY: Duration = Duration::from_secs(30 * 60);

/// The last structural check of a store (`PRAGMA quick_check`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Integrity {
    /// When it finished, milliseconds since the Unix epoch.
    pub at_ms: i64,
    /// `None`: the store is sound. Otherwise the first problem SQLite reported: a
    /// description of the structure (a page, an index), never a stored value.
    pub problem: Option<String>,
    /// Checks made so far, this one included.
    pub checks: u64,
}

/// `PRAGMA quick_check`: `None` when the store is sound, else its first problem. It
/// reads every page, so a large store takes a while, and it holds a read transaction
/// for that time (a checkpoint that must wait for readers, the owner's TRUNCATE, then
/// reports busy and finishes on its next pass).
pub(super) fn quick_check(conn: &rusqlite::Connection) -> rusqlite::Result<Option<String>> {
    let first: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
    Ok(if first == "ok" { None } else { Some(first) })
}

/// Does this error say the store itself is damaged (a corrupt file, or one that is not a database), rather than that it
/// was busy, locked or interrupted? A badly damaged store makes `quick_check` fail with an error instead of returning a
/// problem row, so that error is the finding.
fn says_damaged(e: &rusqlite::Error) -> bool {
    matches!(e, rusqlite::Error::SqliteFailure(f, _) if matches!(f.code, rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase))
}

/// Record what one structural check found.
fn record_check(record: &Mutex<Option<Integrity>>, problem: Option<String>) {
    let mut last = record.lock().unwrap_or_else(|e| e.into_inner());
    let checks = last.as_ref().map_or(0, |i| i.checks) + 1;
    let at_ms = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    match &problem {
        Some(problem) => tracing::error!(problem = %problem, "history store: quick_check found damage"),
        None => tracing::debug!("history store: quick_check ok"),
    }
    *last = Some(Integrity { at_ms, problem, checks });
}

pub(super) fn run_quick_check(conn: &rusqlite::Connection, record: &Mutex<Option<Integrity>>) {
    match quick_check(conn) {
        Ok(problem) => record_check(record, problem),
        // The store cannot even be read as a database: that is the damage the check exists to find.
        Err(e) if says_damaged(&e) => record_check(record, Some(format!("the store cannot be read: {e}"))),
        // A busy, locked or interrupted store says nothing about its health: the next time asks again.
        Err(e) => tracing::debug!(error = %e, "history store: quick_check could not run; asking again next time"),
    }
}

/// Copy the whole log back and cut it to nothing, waiting [`RESTART_WAIT`] for what is in the way. `false`: a
/// read or a write stayed, or another checkpoint was running.
fn restart_log(conn: &rusqlite::Connection) -> rusqlite::Result<bool> {
    conn.busy_timeout(RESTART_WAIT)?;
    let busy = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE);", [], |r| r.get::<_, i64>(0));
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(busy? == 0)
}

/// Forced restarts of a long log that did not happen. Only the tests read them.
#[derive(Default)]
struct Restarts {
    /// Looks that did not try: too much of the log was still to be copied back.
    held: AtomicU64,
    /// Tries that a read, a write or another checkpoint kept from ending.
    refused: AtomicU64,
}

/// When to restart a long log by force, and what was last said about one that wouldn't.
struct Bound {
    over: u32,
    retry: Duration,
    /// How long to the next try if the next one is refused.
    wait: Duration,
    next: std::time::Instant,
    said: Option<std::time::Instant>,
    counts: Arc<Restarts>,
}

impl Bound {
    fn new(over: u32, retry: Duration, counts: Arc<Restarts>) -> Self {
        Self { over, retry, wait: retry, next: std::time::Instant::now(), said: None, counts }
    }

    /// One look at a log of `frames`, `left` of them not yet copied back: restart it if it is too long, it is time to
    /// try, and fewer than `little` are left, so that writes are not held back for a long copy.
    fn look(&mut self, conn: &rusqlite::Connection, frames: u32, left: u32, little: u32, pass: &Mutex<()>) {
        if frames < self.over {
            self.start_over();
            return;
        }
        if std::time::Instant::now() < self.next {
            return;
        }
        if left >= little {
            self.counts.held.fetch_add(1, Ordering::Relaxed);
            self.say(frames, left, String::new());
            return;
        }
        let running = pass.lock().unwrap_or_else(|e| e.into_inner());
        let restarted = restart_log(conn);
        drop(running);
        let done = matches!(restarted, Ok(true));
        self.schedule(done);
        if done {
            tracing::info!(frames, "filestore: the write-ahead log was too long and has been restarted");
            self.said = None;
        } else {
            self.counts.refused.fetch_add(1, Ordering::Relaxed);
            self.say(frames, left, restarted.err().map(|e| e.to_string()).unwrap_or_default());
        }
    }

    /// The log is short, whoever restarted it: what refusals built up is over. After a restart of ours `wait` is
    /// already `retry`, and the time to the next one stands.
    fn start_over(&mut self) {
        if self.wait > self.retry {
            self.wait = self.retry;
            self.next = std::time::Instant::now();
        }
        self.said = None;
    }

    /// Set the time of the next try after one that did or did not restart the log.
    fn schedule(&mut self, restarted: bool) {
        if restarted {
            self.wait = self.retry;
        }
        self.next = std::time::Instant::now() + self.wait;
        if !restarted {
            self.wait = (self.wait * 2).min(RESTART_RETRY_LONGEST);
        }
    }

    /// Warn of a long log that stays, at most every [`SAY_EVERY`].
    fn say(&mut self, frames: u32, left: u32, error: String) {
        if self.said.is_none_or(|at| at.elapsed() >= SAY_EVERY) {
            self.said = Some(std::time::Instant::now());
            let mb = u64::from(frames) * 4096 / (1024 * 1024);
            tracing::warn!(frames, left, mb, error = %error, "filestore: the write-ahead log is too long and could not be restarted; a read or a write is in the way");
        }
    }
}

/// One background pass: copy back what can be copied without holding anyone up.
fn copy_back(conn: &rusqlite::Connection, pass: &Mutex<()>) {
    let running = pass.lock().unwrap_or_else(|e| e.into_inner());
    // (busy, frames in the WAL, frames copied back)
    let made = conn.query_row("PRAGMA wal_checkpoint(PASSIVE);", [], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
    });
    drop(running);
    match made {
        Ok((busy, log, done)) => tracing::trace!(busy, log, done, "filestore: background checkpoint"),
        Err(e) => tracing::debug!(error = %e, "filestore: background checkpoint failed; retrying next poll"),
    }
}

/// Told the problem each time a check has found one.
pub(super) type OnDamage = Arc<dyn Fn(&str) + Send + Sync>;

/// Tell `told`, if anyone asked, of the problem the last check found, if it found one.
fn tell_damage(record: &Mutex<Option<Integrity>>, told: &Mutex<Option<OnDamage>>) {
    let Some(problem) = record.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|i| i.problem.clone()) else { return };
    // Called with neither lock held.
    let tell = told.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(tell) = tell {
        tell(&problem);
    }
}

pub(super) struct Checkpointer {
    stop: Arc<AtomicBool>,
    /// The last `quick_check` (at start, then every [`QUICK_CHECK_EVERY`]).
    integrity: Arc<Mutex<Option<Integrity>>>,
    /// Who is told when a check finds a problem.
    on_damage: Arc<Mutex<Option<OnDamage>>>,
    /// Ends a scan in progress when the store is dropped, so a close does not wait for the whole store to be read.
    interrupt: rusqlite::InterruptHandle,
    /// Checkpoints this thread has run. Only the tests read it.
    #[cfg_attr(not(any(test, feature = "test-support")), allow(dead_code))]
    runs: Arc<AtomicU64>,
    /// Forced restarts of a long log that did not happen. Only the tests read it.
    #[cfg_attr(not(any(test, feature = "test-support")), allow(dead_code))]
    restarts: Arc<Restarts>,
    /// Held while this thread's pass runs, and by the store's writer for a pass
    /// of its own ([`Checkpointer::hold_pass`]).
    pass: Arc<Mutex<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Checkpointer {
    /// Start checkpointing `db`. `None` if the thread's connection can't be
    /// opened — the caller then keeps SQLite's automatic checkpoints.
    pub(super) fn start(db: &Path) -> Option<Self> {
        Self::start_with(db, POLL, FRAMES_THRESHOLD)
    }

    pub(super) fn start_with(db: &Path, poll: Duration, threshold: u32) -> Option<Self> {
        Self::start_checking(db, poll, threshold, QUICK_CHECK_EVERY)
    }

    /// [`Self::start_with`] with the time between structural checks given.
    pub(super) fn start_checking(db: &Path, poll: Duration, threshold: u32, check_every: Duration) -> Option<Self> {
        Self::start_bounded(db, poll, threshold, check_every, (RESTART_FRAMES, RESTART_RETRY))
    }

    /// [`Self::start_checking`] with the length that forces a restart, and the time between tries, given.
    pub(super) fn start_bounded(db: &Path, poll: Duration, threshold: u32, check_every: Duration, (over, retry): (u32, Duration)) -> Option<Self> {
        let conn = rusqlite::Connection::open(db).ok()?;
        conn.execute_batch(&format!("PRAGMA busy_timeout=5000; {JOURNAL_SIZE_LIMIT} {SECURE_DELETE}")).ok()?;
        let wal = sidecar(db, "-wal");
        let shm = sidecar(db, "-shm");
        let stop = Arc::new(AtomicBool::new(false));
        let runs = Arc::new(AtomicU64::new(0));
        let pass = Arc::new(Mutex::new(()));
        let integrity = Arc::new(Mutex::new(None));
        let interrupt = conn.get_interrupt_handle();
        let (thread_stop, thread_runs, thread_pass) = (Arc::clone(&stop), Arc::clone(&runs), Arc::clone(&pass));
        let restarts = Arc::new(Restarts::default());
        let mut bound = Bound::new(over, retry, Arc::clone(&restarts));
        let thread_integrity = Arc::clone(&integrity);
        let on_damage: Arc<Mutex<Option<OnDamage>>> = Arc::default();
        let thread_on_damage = Arc::clone(&on_damage);
        let slowest = poll * IDLE_BACKOFF;
        let thread = std::thread::Builder::new()
            .name("filestore-checkpoint".into())
            .spawn(move || {
                let mut last_written: Option<SystemTime> = None;
                let (mut wait, mut last_look) = (poll, None);
                // At start, on this thread so the open does not wait for a scan of the whole store. A store
                // that is already being dropped is not scanned.
                if !thread_stop.load(Ordering::Relaxed) {
                    run_quick_check(&conn, &thread_integrity);
                    tell_damage(&thread_integrity, &thread_on_damage);
                }
                let mut next_check = std::time::Instant::now() + check_every;
                while !thread_stop.load(Ordering::Relaxed) {
                    std::thread::park_timeout(wait);
                    if thread_stop.load(Ordering::Relaxed) {
                        break;
                    }
                    if std::time::Instant::now() >= next_check {
                        run_quick_check(&conn, &thread_integrity);
                        tell_damage(&thread_integrity, &thread_on_damage);
                        next_check = std::time::Instant::now() + check_every;
                    }
                    let written = std::fs::metadata(&wal).and_then(|m| m.modified()).ok();
                    let index = wal_index(&shm);
                    let backlog = index.map(|(frames, copied)| frames.saturating_sub(copied));
                    wait = next_wait(wait, poll, slowest, last_look != Some((backlog, written)));
                    last_look = Some((backlog, written));
                    if due(backlog, threshold, written, &mut last_written) {
                        thread_runs.fetch_add(1, Ordering::Relaxed);
                        copy_back(&conn, &thread_pass);
                    }
                    // After the pass, so that a forced restart has little left to copy: a long log is read again. A look
                    // with no pass comes here too, as a log that is all copied back can still be too long. A short log
                    // ends the back-off.
                    let after = index.and_then(|before| if before.0 >= bound.over { wal_index(&shm) } else { Some(before) });
                    if let Some((frames, copied)) = after {
                        bound.look(&conn, frames, frames.saturating_sub(copied), threshold, &thread_pass);
                    }
                }
            })
            .ok()?;
        Some(Self { stop, integrity, on_damage, interrupt, runs, restarts, pass, thread: Some(thread) })
    }

    /// The last structural check, or `None` before the first one has finished.
    pub(super) fn integrity(&self) -> Option<Integrity> {
        self.integrity.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Have `tell` told of a problem the checks find, one already found among them. It may be told of the same one again.
    pub(super) fn on_damage(&self, tell: OnDamage) {
        *self.on_damage.lock().unwrap_or_else(|e| e.into_inner()) = Some(tell);
        // A check that ended before this line told nobody.
        tell_damage(&self.integrity, &self.on_damage);
    }

    /// Wait for this thread's pass to end, if one is running, and keep the next
    /// one from starting until the guard is dropped. SQLite runs one checkpoint
    /// of a database at a time and refuses a second at once, without waiting
    /// (the busy handler is not called for it), so a pass the writer makes while
    /// this thread's is running copies nothing back.
    pub(super) fn hold_pass(&self) -> MutexGuard<'_, ()> {
        match self.pass.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::WouldBlock) => super::off_worker::off_worker(|| self.pass.lock().unwrap_or_else(|e| e.into_inner())),
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        }
    }

    /// Checkpoints run so far.
    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn runs(&self) -> u64 {
        self.runs.load(Ordering::Relaxed)
    }

    /// Forced restarts not tried for what was left to copy, and ones tried and refused, so far.
    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn restarts(&self) -> (u64, u64) {
        (self.restarts.held.load(Ordering::Relaxed), self.restarts.refused.load(Ordering::Relaxed))
    }
}

impl Drop for Checkpointer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            // SQLite drops an interrupt that arrives while no statement runs, so one that lands just before a scan
            // starts would be lost: ask again until the thread has ended.
            while !thread.is_finished() {
                self.interrupt.interrupt();
                thread.thread().unpark();
                std::thread::sleep(Duration::from_millis(1));
            }
            let _ = thread.join();
        }
    }
}

/// The wait before the next look: `fast` once the WAL changed since the last one, else twice the
/// current wait, up to `slowest`.
fn next_wait(current: Duration, fast: Duration, slowest: Duration, changed: bool) -> Duration {
    if changed {
        fast
    } else {
        (current * 2).min(slowest)
    }
}

/// Whether to checkpoint now. `backlog` is the frames not yet copied back, when
/// the WAL index could be read; without it, `written` (the WAL file's last write)
/// must differ from the one seen at the last look, which is then remembered.
fn due(backlog: Option<u32>, threshold: u32, written: Option<SystemTime>, last_written: &mut Option<SystemTime>) -> bool {
    match backlog {
        Some(frames) => frames >= threshold,
        None => {
            let changed = written.is_some() && written != *last_written;
            *last_written = written;
            changed
        }
    }
}

/// Frames in the WAL that have not been copied back to the database, read from
/// the start of the WAL index (`-shm`): the header (`mxFrame`, the last valid
/// frame) and, after its two copies, the checkpoint info (`nBackfill`, how far
/// the database has caught up). Format: https://www.sqlite.org/walformat.html.
/// A plain read takes no lock; `None` when the file is missing, short, or being
/// rewritten (the two header copies differ), so a pass can fall back.
///
/// **On Unix this never closes a handle on the file.** POSIX advisory locks belong to the
/// process, not to the descriptor: `close()` of *any* descriptor on a file releases *all* of
/// the process's locks on it, including the WAL-index locks SQLite holds for this process's
/// own connections. Opening the `-shm` every poll and dropping the handle took the write
/// lock away from a transaction in progress on this process's writer, so another srv
/// could write at the same time and the store's pages were cross-linked
/// (`framer_tests::stress_parent` reproduces it in seconds; a long framer transaction is
/// the likeliest to be hit). One read-only handle per file is kept for the life of the
/// process instead (https://www.sqlite.org/howtocorrupt.html §2.2).
pub(super) fn wal_backlog(shm: &Path) -> Option<u32> {
    wal_index(shm).map(|(frames, copied)| frames.saturating_sub(copied))
}

/// The same read, as (frames in the log, frames copied back).
pub(super) fn wal_index(shm: &Path) -> Option<(u32, u32)> {
    let mut head = [0u8; 100];
    read_index_head(shm, &mut head)?;
    from_index(&head)
}

#[cfg(unix)]
fn read_index_head(shm: &Path, head: &mut [u8; 100]) -> Option<()> {
    use std::collections::HashMap;
    use std::os::unix::fs::{FileExt, MetadataExt};
    use std::sync::{Mutex, OnceLock};

    /// The handle kept for each `-shm` path, and the file (device, inode) it was opened on.
    static HANDLES: OnceLock<Mutex<HashMap<PathBuf, (std::fs::File, (u64, u64))>>> = OnceLock::new();
    // `metadata` stats the path; it opens nothing, so it is safe to call here.
    let meta = std::fs::metadata(shm).ok()?;
    let id = (meta.dev(), meta.ino());
    let mut handles = HANDLES.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if handles.get(shm).is_none_or(|(_, kept)| *kept != id) {
        // First look, or the file was replaced (every connection closed and a new one made it).
        let file = std::fs::File::open(shm).ok()?;
        if let Some((old, _)) = handles.insert(shm.to_path_buf(), (file, id)) {
            // Never closed: even a handle on a replaced file is left open, for the reason above.
            std::mem::forget(old);
        }
    }
    let (file, _) = handles.get(shm)?;
    file.read_exact_at(head, 0).ok()
}

/// Windows locks belong to the handle, so opening and closing the file here costs the
/// store nothing; and a handle kept open would stop SQLite deleting the file.
#[cfg(not(unix))]
fn read_index_head(shm: &Path, head: &mut [u8; 100]) -> Option<()> {
    std::fs::File::open(shm).ok()?.read_exact(head).ok()
}

fn from_index(head: &[u8; 100]) -> Option<(u32, u32)> {
    // WAL index version 3007000, initialised; the two header copies agree.
    let word = |at: usize| u32::from_ne_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    if word(0) != 3_007_000 || head[12] != 1 || head[..48] != head[48..96] {
        return None;
    }
    Some((word(16), word(96)))
}

pub(super) fn sidecar(db: &Path, suffix: &str) -> PathBuf {
    let mut name = db.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(version: u32, init: u8, mx_frame: u32, backfill: u32) -> [u8; 100] {
        let mut head = [0u8; 100];
        head[0..4].copy_from_slice(&version.to_ne_bytes());
        head[12] = init;
        head[16..20].copy_from_slice(&mx_frame.to_ne_bytes());
        let (first, second) = head.split_at_mut(48);
        second[..48].copy_from_slice(first);
        head[96..100].copy_from_slice(&backfill.to_ne_bytes());
        head
    }

    #[test]
    fn the_backlog_is_the_frames_after_the_last_one_copied_back() {
        let backlog = |head| from_index(&head).map(|(frames, copied)| frames.saturating_sub(copied));
        assert_eq!(from_index(&index(3_007_000, 1, 5000, 4200)), Some((5000, 4200)));
        assert_eq!(backlog(index(3_007_000, 1, 5000, 4200)), Some(800));
        assert_eq!(backlog(index(3_007_000, 1, 0, 0)), Some(0));
        // The log restarted (mxFrame 0) before the checkpoint info was reset.
        assert_eq!(backlog(index(3_007_000, 1, 0, 9)), Some(0));
    }

    #[test]
    fn an_index_that_is_not_valid_or_is_being_rewritten_gives_no_backlog() {
        assert_eq!(from_index(&index(3_006_000, 1, 5000, 0)), None, "another version");
        assert_eq!(from_index(&index(3_007_000, 0, 5000, 0)), None, "not initialised");
        let mut torn = index(3_007_000, 1, 5000, 0);
        torn[50] ^= 0xff;
        assert_eq!(from_index(&torn), None, "the two copies differ");
    }

    #[test]
    fn the_wait_doubles_while_nothing_changes_and_drops_back_when_something_does() {
        let (fast, slowest) = (Duration::from_millis(250), Duration::from_millis(2000));
        let mut wait = fast;
        let mut seen = Vec::new();
        for _ in 0..5 {
            wait = next_wait(wait, fast, slowest, false);
            seen.push(wait.as_millis());
        }
        assert_eq!(seen, [500, 1000, 2000, 2000, 2000], "doubles, then stays at the slowest");
        assert_eq!(next_wait(slowest, fast, slowest, true), fast, "a change brings the fast poll straight back");
    }

    #[test]
    fn each_refused_restart_waits_twice_as_long_up_to_a_limit_and_one_that_works_starts_over() {
        let mut bound = Bound::new(RESTART_FRAMES, RESTART_RETRY, Arc::default());
        let waits: Vec<u64> = [false, false, false, false, false, false, false, false, true, false, false]
            .into_iter()
            .map(|restarted| {
                let from = std::time::Instant::now();
                bound.schedule(restarted);
                bound.next.duration_since(from).as_secs()
            })
            .collect();
        assert_eq!(waits, [5, 10, 20, 40, 80, 160, 300, 300, 5, 5, 10]);
    }

    #[test]
    fn a_log_that_got_short_some_other_way_ends_the_back_off() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let pass = Mutex::new(());
        let mut bound = Bound::new(RESTART_FRAMES, RESTART_RETRY, Arc::default());
        for _ in 0..3 {
            bound.schedule(false);
        }
        bound.look(&conn, RESTART_FRAMES - 1, 0, 1, &pass);
        assert_eq!(bound.wait, RESTART_RETRY);
        assert!(bound.next <= std::time::Instant::now(), "the next long log is tried at once");

        // After a restart of its own the time to the next one stands.
        bound.schedule(true);
        let next = bound.next;
        bound.look(&conn, 0, 0, 1, &pass);
        assert_eq!(bound.next, next);
    }

    #[test]
    fn a_pass_needs_waiting_frames_or_a_write_since_the_last_look() {
        let mut seen = None;
        assert!(!due(Some(999), 1000, None, &mut seen));
        assert!(due(Some(1000), 1000, None, &mut seen));
        // No index: only a changed write time counts, and an idle file is left alone.
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(10);
        let t1 = t0 + Duration::from_secs(1);
        assert!(due(None, 1000, Some(t0), &mut seen), "first sight of a written WAL");
        assert!(!due(None, 1000, Some(t0), &mut seen), "nothing written since");
        assert!(due(None, 1000, Some(t1), &mut seen), "written again");
        assert!(!due(None, 1000, None, &mut seen), "no WAL file");
    }
}

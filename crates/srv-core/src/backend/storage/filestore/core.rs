// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! FileStore struct and CRUD operations.


use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};

use super::cache::CacheEntry;
use super::counter::{new_gen, AppendMode, AppendPos, DROP_EPOCH_SQL};
use super::lines::count_all;
use super::types::{FileMeta, FileOpts, MuxFile};
use crate::backend::storage::error::StoreError;
use crate::backend::storage::migrations::{
    check_schema_compat, run_filestore_migrations, stamp_version, FILESTORE_SCHEMA_VERSION,
};

/// Default part size: 64KB (matches Go's DefaultPartDataSize).
pub(super) const PART_DATA_SIZE: usize = 64 * 1024;

/// Default flush interval in seconds.
#[allow(dead_code)]
pub const DEFAULT_FLUSH_SECS: u64 = 5;

/// Clean cache entries idle longer than this are evicted during flush.
#[allow(dead_code)]
pub const CACHE_TTL_SECS: u64 = 60;

/// Hard cap on the total byte size held in the metadata cache (128 MB).
/// When this is exceeded, LRU eviction removes the oldest entries first.
pub const MAX_CACHE_BYTES: usize = 128 * 1024 * 1024;

/// Waiting this long for the connection, or holding it this long, is logged
/// with the call site (`FileStore::lock_conn`).
const SLOW_CONN: std::time::Duration = std::time::Duration::from_millis(500);

/// The `srv memory` site for a store write.
///
/// [`FileStore::write_txn`] is `#[track_caller]`, and a `#[track_caller]` function *propagates* its
/// caller's location into an `enter()` called inside it: calling `enter()` there directly names
/// each caller of `write_txn` (one site per call site, hundreds of them) instead of this file's
/// line, which fills the census's 32-slot table and leaves every later site untagged
/// (`mem_census/sites.rs`). A function that is *not* `#[track_caller]` stops the propagation at its
/// own line, so the store's write is one site.
fn enter_write_site() -> crate::backend::mem_census::sites::Scope {
    crate::backend::mem_census::sites::enter()
}

/// The `srv memory` site for a store read: see [`enter_write_site`] (`read_conn` is
/// `#[track_caller]` too).
fn enter_read_site() -> crate::backend::mem_census::sites::Scope {
    crate::backend::mem_census::sites::enter()
}

/// The store's connection, held: logs on drop when it was held for
/// `SLOW_CONN` or longer, naming where it was taken. Every store operation in
/// the process waits for this one lock — on the global transcript store, every
/// agent's appends and every pane's history reads — so a long hold stalls
/// them all (REPORT_AGENT_OPEN_STALL_RCA_2026_10_05.md).
pub struct TimedConn<'a> {
    guard: std::sync::MutexGuard<'a, Connection>,
    site: &'static std::panic::Location<'static>,
    got: std::time::Instant,
}

impl std::ops::Deref for TimedConn<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.guard
    }
}

impl std::ops::DerefMut for TimedConn<'_> {
    fn deref_mut(&mut self) -> &mut Connection {
        &mut self.guard
    }
}

impl Drop for TimedConn<'_> {
    fn drop(&mut self) {
        let held = self.got.elapsed();
        if held >= SLOW_CONN {
            tracing::warn!(
                site = %self.site,
                held_ms = held.as_millis() as u64,
                "filestore: connection held a long time"
            );
        }
    }
}

/// Which part of a slow write took longest: `begin` waits for the write lock (another srv
/// instance holds it: the global store is one file for every instance), `body` is the work
/// inside the transaction, `commit` waits for the disk.
pub(super) fn slowest_phase(begin: std::time::Duration, body: std::time::Duration, commit: std::time::Duration) -> &'static str {
    if begin >= body && begin >= commit {
        "begin"
    } else if commit >= body {
        "commit"
    } else {
        "body"
    }
}

/// `user_version` value stamped into the GLOBAL transcript store
/// (`shared/agents/transcripts/filestore.db`) by builds that bundle SQLite 3.51.3
/// or later. The schema is the same as [`FILESTORE_SCHEMA_VERSION`]'s; the number
/// is a lock: a build older than this one refuses a `user_version` above its own
/// (`check_schema_compat`), so it cannot open the shared store with its old
/// SQLite (3.45.0), whose WAL-reset bug can corrupt a database several processes
/// write. Such a build runs on without the global store, as it does when that
/// store can't be opened (`bootstrap/stores.rs`).
/// RCA_UPGRADE_0_59_30_TO_0_59_34_ISSUES_2026_10_19 section 6.
pub const GLOBAL_TRANSCRIPT_STORE_VERSION: i64 = 2;

/// `user_version` of a GLOBAL transcript store that may hold compressed frames
/// (frames.rs, SPEC_HISTORY_STORE_COMPRESSION_AND_COMPACTION_2026_10_21.md §3
/// rule 4). This build reads every frame codec such a store may hold, so it
/// accepts it; an ordinary open still stamps only
/// [`GLOBAL_TRANSCRIPT_STORE_VERSION`], so starting this build doesn't lock
/// older builds out. The framer stamps this when it writes the first frame.
pub const GLOBAL_TRANSCRIPT_STORE_FRAMES_VERSION: i64 = 3;

/// `user_version` of a GLOBAL transcript store that may hold codec 3 frames (the
/// delta lines that carry an `api_message_id`, deltas.rs). A build that reads
/// only codecs 1 and 2 accepts up to [`GLOBAL_TRANSCRIPT_STORE_FRAMES_VERSION`]
/// and would read such a frame as damaged, so it must refuse this one. This
/// build accepts it; the framer stamps it before its first frame, never an
/// ordinary open.
pub const GLOBAL_TRANSCRIPT_STORE_API_DELTAS_VERSION: i64 = 4;

/// Connections that only read, for a file-backed store. In WAL mode a reader
/// sees every committed write and never waits for a writer, so reads taken
/// through these don't queue behind the writer's mutex — which, on the global
/// transcript store, every agent's appends share, and which a write holds while
/// it waits up to `busy_timeout` for another srv instance's write lock
/// (REPORT_AGENT_OPEN_STALL_RCA_2026_10_05.md). Opened on demand and kept for
/// reuse, at most `READERS_KEPT` idle.
pub(super) struct ReaderPool {
    path: std::path::PathBuf,
    idle: Mutex<Vec<Connection>>,
}

/// Idle reader connections kept for reuse; more may be open at a busy moment.
const READERS_KEPT: usize = 4;

impl ReaderPool {
    fn new(path: &Path) -> Self {
        Self { path: path.to_path_buf(), idle: Mutex::new(Vec::new()) }
    }

    fn take(&self) -> Result<Connection, StoreError> {
        if let Some(conn) = self.idle.lock().unwrap().pop() {
            return Ok(conn);
        }
        // Not SQLITE_OPEN_READ_ONLY: a read-only connection can't create the
        // WAL index if it's missing. `query_only` refuses writes instead.
        let conn = Connection::open_with_flags(
            &self.path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.execute_batch(&format!("PRAGMA busy_timeout=5000; PRAGMA query_only=1; {}", super::checkpointer::JOURNAL_SIZE_LIMIT))?;
        Ok(conn)
    }

    fn give_back(&self, conn: Connection) {
        let mut idle = self.idle.lock().unwrap();
        if idle.len() < READERS_KEPT {
            idle.push(conn);
        }
    }
}

/// SQLite-backed file storage with write-through cache.
pub struct FileStore {
    pub(super) conn: Mutex<Connection>,
    /// When this store last wrote a record to each receive-time sidecar `(zone, file)` (counter.rs).
    pub(super) last_stamp: Mutex<HashMap<(String, String), i64>>,
    pub(super) cache: Mutex<HashMap<(String, String), CacheEntry>>,
    /// Total bytes currently accounted for across all cache entries.
    pub(super) cache_total_bytes: Mutex<usize>,
    /// Maximum bytes the cache may hold before LRU eviction kicks in.
    pub(super) cache_max_bytes: usize,
    /// Background WAL checkpoints for a file-backed store (checkpointer.rs);
    /// `None` in memory, or if it couldn't start (SQLite's automatic
    /// checkpoints stay on then).
    pub(super) checkpointer: Option<super::checkpointer::Checkpointer>,
    /// Read-only connections for a file-backed store (`ReaderPool`); `None` in
    /// memory, where every connection is its own database.
    pub(super) readers: Option<ReaderPool>,
    /// Callers waiting for `conn` now (`waiters`).
    waiting: std::sync::atomic::AtomicUsize,
}

/// How many times a write waits out `busy_timeout` for the write lock before it gives up.
const BEGIN_ATTEMPTS: u32 = 3;

impl FileStore {
    /// Open a FileStore backed by a file on disk.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        Self::open_at(path, FILESTORE_SCHEMA_VERSION, FILESTORE_SCHEMA_VERSION, false, false)
    }

    /// Open the machine-wide transcript store (`shared/agents/transcripts/filestore.db`),
    /// which every srv shares. It is stamped [`GLOBAL_TRANSCRIPT_STORE_VERSION`], so
    /// builds that predate it (and bundle the SQLite with the WAL-reset bug) refuse it.
    pub fn open_global_transcripts(path: &Path) -> Result<Self, StoreError> {
        if super::reclaim::is_aside(path) {
            return Err(StoreError::Other("the history was moved aside by a repair and is not back yet".to_string()));
        }
        Self::open_at(path, GLOBAL_TRANSCRIPT_STORE_API_DELTAS_VERSION, GLOBAL_TRANSCRIPT_STORE_VERSION, true, true)
    }

    /// Accept a `user_version` up to `accept`; stamp at least `stamp`, never
    /// lowering a higher stamp already there. With `incremental_if_new`, a file
    /// that holds nothing yet is made `auto_vacuum=INCREMENTAL` before its first
    /// page is written (it can't be changed afterwards without a rewrite), so the
    /// pages compression frees go back to the disk by themselves
    /// (`reclaim_free_pages`) and the one-time reclaim is never needed.
    ///
    /// With `durable` (the transcript store) a commit waits for its fsync
    /// (`synchronous=FULL`): a line the store acknowledged survives a crash of
    /// the machine. Every file-backed connection also deletes for real
    /// (`secure_delete=ON`), see [`super::checkpointer::SECURE_DELETE`].
    fn open_at(path: &Path, accept: i64, stamp: i64, incremental_if_new: bool, durable: bool) -> Result<Self, StoreError> {
        let conn = Connection::open(path)?;
        if incremental_if_new {
            // Other srvs open this store at the same moment: wait for a lock instead
            // of failing, and treat a check that still fails as "not new" (the store
            // then just isn't incremental; the open goes on).
            conn.execute_batch("PRAGMA busy_timeout=5000;")?;
            if matches!(conn.query_row("PRAGMA page_count", [], |r| r.get::<_, i64>(0)), Ok(0)) {
                if let Err(e) = conn.execute_batch("PRAGMA auto_vacuum=INCREMENTAL;") {
                    tracing::warn!(error = %e, "a new shared transcript store couldn't be made incremental");
                }
            }
        }
        let mut store = Self::configure_and_migrate(conn, accept, stamp, durable)?;
        // Checkpoints off the write path: a thread with its own connection
        // runs them, and this connection stops running them inside whichever
        // write crosses the threshold (checkpointer.rs). Only if the thread
        // started — otherwise SQLite's automatic checkpoints stay.
        if let Some(checkpointer) = super::checkpointer::Checkpointer::start(path) {
            store.conn.lock().unwrap().execute_batch("PRAGMA wal_autocheckpoint=0;")?;
            store.checkpointer = Some(checkpointer);
        }
        store.readers = Some(ReaderPool::new(path));
        Ok(store)
    }

    /// Open an existing filestore **read-only** — the `Store::open_read_only`
    /// twin: `SQLITE_OPEN_READ_ONLY`, no pragma that writes, no migrations, no
    /// version stamp. For doctor checks that need `stat`/`read_file` against
    /// a filestore they must not touch (codex P2 on #3070). Fails if the file
    /// does not exist.
    pub fn open_read_only(path: &Path) -> Result<Self, StoreError> {
        let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.execute_batch(&format!("PRAGMA busy_timeout=5000; {}", super::checkpointer::JOURNAL_SIZE_LIMIT))?;
        Ok(Self {
            conn: Mutex::new(conn),
            last_stamp: Mutex::new(HashMap::new()),
            cache: Mutex::new(HashMap::new()),
            cache_total_bytes: Mutex::new(0),
            cache_max_bytes: MAX_CACHE_BYTES,
            checkpointer: None,
            readers: None,
            waiting: Default::default(),
        })
    }

    /// Open an in-memory FileStore for testing.
    #[allow(dead_code)]
    pub fn open_in_memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory()?;
        Self::configure_and_migrate(conn, FILESTORE_SCHEMA_VERSION, FILESTORE_SCHEMA_VERSION, false)
    }

    /// Open an in-memory FileStore with a custom LRU byte cap.  Used in tests.
    #[allow(dead_code)]
    pub fn open_in_memory_with_cap(max_bytes: usize) -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory()?;
        let mut store = Self::configure_and_migrate(conn, FILESTORE_SCHEMA_VERSION, FILESTORE_SCHEMA_VERSION, false)?;
        store.cache_max_bytes = max_bytes;
        Ok(store)
    }

    /// The connection, logging a wait or a hold of `SLOW_CONN` or more with
    /// the caller's location. `#[track_caller]` on the store methods that take
    /// it carries the site out to the code that called the store.
    #[track_caller]
    pub fn lock_conn(&self) -> TimedConn<'_> {
        self.lock_conn_at(std::panic::Location::caller())
    }

    /// [`Self::lock_conn`] with the site given, for a caller that takes the
    /// connection inside a closure (where `#[track_caller]` no longer reaches).
    pub(super) fn lock_conn_at(&self, site: &'static std::panic::Location<'static>) -> TimedConn<'_> {
        let asked = std::time::Instant::now();
        // The wait is where the stall piles callers up: do it off the worker,
        // but only when there is one (a free connection costs no handoff).
        let guard = match self.conn.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::WouldBlock) => {
                self.waiting.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let guard = super::off_worker::off_worker(|| self.conn.lock().unwrap());
                self.waiting.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                guard
            }
            Err(std::sync::TryLockError::Poisoned(e)) => panic!("filestore connection poisoned: {e}"),
        };
        let waited = asked.elapsed();
        if waited >= SLOW_CONN {
            tracing::warn!(site = %site, waited_ms = waited.as_millis() as u64, "filestore: slow to get the connection");
        }
        TimedConn { guard, site, got: std::time::Instant::now() }
    }

    /// How many callers in this process are waiting for the connection now. Background work reads it between its steps
    /// and stands back while it is not zero.
    pub fn waiters(&self) -> usize {
        self.waiting.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Whether any conversation's `output` (or its live part) was written in the last `ms`: an agent is in a turn, under
    /// this srv or another one on the same store.
    pub fn output_written_within(&self, ms: i64) -> Result<bool, StoreError> {
        let since = agentmux_common::time::now_ms() - ms;
        self.read_conn(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM db_wave_file WHERE name IN ('output', 'output.live') AND modts >= ?1)",
                params![since],
                |row| row.get(0),
            )?)
        })
    }

    /// Raw connection access for tests that need to force a specific
    /// failure mode (e.g. dropping a table) — mirrors `Store::conn()`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn conn(&self) -> &Mutex<Connection> {
        &self.conn
    }

    /// Forgets every cached file, so the next read goes to the database: a test that
    /// damages the database file under a store that has just written to it.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn drop_cache_for_test(&self) {
        self.cache.lock().unwrap().clear();
        *self.cache_total_bytes.lock().unwrap() = 0;
    }

    /// Run `PRAGMA wal_checkpoint(TRUNCATE)` on the filestore connection.
    /// Same semantics as `Store::checkpoint` — 5s busy_timeout, partial
    /// truncate on contention is safe.
    #[track_caller]
    pub fn checkpoint(&self) -> Result<(), StoreError> {
        self.lock_conn().execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    /// The database file, for a file-backed store.
    pub fn path(&self) -> Option<&Path> {
        self.readers.as_ref().map(|r| r.path.as_path())
    }

    /// `PRAGMA wal_checkpoint(TRUNCATE)` on a connection of its own, so this
    /// store's writer mutex is not held while the checkpoint waits for other
    /// connections' readers and writers (up to `busy_timeout`). Cuts the WAL
    /// file back to nothing when it can; returns whether it ran to the end (a
    /// busy store lets it stop early, and the next call finishes). An in-memory
    /// store has no file: it uses its own connection.
    ///
    /// It waits for the background checkpoint's pass to end and keeps the next one
    /// from starting: SQLite runs one checkpoint of a database at a time and refuses
    /// a second at once, without waiting, so a truncate made during that pass
    /// would copy nothing back and report busy.
    pub fn checkpoint_truncate_apart(&self) -> Result<bool, StoreError> {
        let Some(readers) = self.readers.as_ref() else {
            self.checkpoint()?;
            return Ok(true);
        };
        let _turn = self.checkpointer.as_ref().map(|c| c.hold_pass());
        let conn = Connection::open(&readers.path)?;
        conn.execute_batch(&format!(
            "PRAGMA busy_timeout=5000; {} {}",
            super::checkpointer::JOURNAL_SIZE_LIMIT,
            super::checkpointer::SECURE_DELETE
        ))?;
        let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE);", [], |r| r.get(0))?;
        Ok(busy == 0)
    }

    /// The last structural check (`PRAGMA quick_check`) of a file-backed store: made at
    /// start, then every 30 minutes, on the checkpointer's thread. `None` for an
    /// in-memory store and before the first check has finished.
    pub fn integrity(&self) -> Option<super::checkpointer::Integrity> {
        self.checkpointer.as_ref().and_then(|c| c.integrity())
    }

    /// Have `tell` told of a problem that check finds, one already found among them. It may be told of the same one again,
    /// and is called on the thread that checks, or on this one.
    pub fn on_damage(&self, tell: impl Fn(&str) + Send + Sync + 'static) {
        if let Some(checkpointer) = &self.checkpointer {
            checkpointer.on_damage(std::sync::Arc::new(tell));
        }
    }

    fn configure_and_migrate(mut conn: Connection, accept: i64, stamp: i64, durable: bool) -> Result<Self, StoreError> {
        // The global transcript store is opened by every srv instance on the
        // machine, possibly at the same moment. busy_timeout comes first so
        // every lock below waits instead of failing.
        conn.execute_batch(&format!(
            "PRAGMA busy_timeout=5000; {} {}",
            super::checkpointer::JOURNAL_SIZE_LIMIT,
            super::checkpointer::SECURE_DELETE
        ))?;
        // Switching a rollback-journal database (new, or created by an old
        // build) to WAL upgrades a read lock to an exclusive one. Two
        // connections doing that at once deadlock, and SQLite fails one at
        // once with SQLITE_BUSY rather than calling the busy handler, so
        // retry. It can't run inside a transaction.
        const WAL_ATTEMPTS: u32 = 100;
        for attempt in 1..=WAL_ATTEMPTS {
            match conn.execute_batch("PRAGMA journal_mode=WAL;") {
                Ok(()) => break,
                Err(rusqlite::Error::SqliteFailure(e, _))
                    if e.code == rusqlite::ErrorCode::DatabaseBusy && attempt < WAL_ATTEMPTS =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Err(e) => return Err(e.into()),
            }
        }
        // WAL + NORMAL, as the object store and saga log already are: a commit
        // no longer waits for an fsync (the WAL is synced at checkpoints), so a
        // write isn't held ~2.5 ms per commit on Windows. It cannot corrupt the
        // database; an OS crash or power cut (not an app crash) can lose the
        // last commits. (Measured in
        // SPEC_AGENT_PANE_BOUNDED_LIVE_WINDOW_MIGRATION_2026_09_23.md §6.3.7.)
        //
        // The transcript store is the one copy of a conversation now
        // (SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md §7.4), so it runs
        // FULL: a line it acknowledged survives a crash of the machine.
        conn.execute_batch(if durable { "PRAGMA synchronous=FULL;" } else { "PRAGMA synchronous=NORMAL;" })?;
        // Safety lock BEFORE migrations — same discipline as mstore /
        // sagas: refuse to touch a newer-schema DB on disk before any
        // mutating step runs. See `check_schema_compat` doc. All three in
        // one IMMEDIATE transaction: it takes the write lock up front (with
        // the busy handler), so a concurrent opener's migration can't
        // deadlock with this one on a lock upgrade.
        {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            check_schema_compat(&tx, accept, "filestore.db")?;
            run_filestore_migrations(&tx)?;
            super::frames::ensure_schema(&tx)?;
            let found: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            stamp_version(&tx, found.max(stamp))?;
            tx.commit()?;
        }
        Ok(Self {
            conn: Mutex::new(conn),
            last_stamp: Mutex::new(HashMap::new()),
            cache: Mutex::new(HashMap::new()),
            cache_total_bytes: Mutex::new(0),
            cache_max_bytes: MAX_CACHE_BYTES,
            checkpointer: None,
            readers: None,
            waiting: Default::default(),
        })
    }

    /// Run `f` as one `BEGIN IMMEDIATE` transaction: committed if it returns
    /// `Ok`, rolled back otherwise. Every mutation goes through here.
    ///
    /// The in-process mutex only serializes this process. The global
    /// transcript store is one database file opened by every srv instance on
    /// the machine, so a multi-statement write (read the size, write the parts,
    /// update the size) outside a transaction can interleave with another
    /// process's and overwrite its bytes, and a failure part-way leaves a torn
    /// file. `IMMEDIATE` takes the write lock up front, so reads inside `f` see
    /// the state `f` writes on top of; `busy_timeout` makes another process
    /// wait rather than fail. Callers update the in-process cache only after
    /// this returns `Ok`.
    #[track_caller]
    pub(super) fn write_txn<T>(
        &self,
        f: impl FnOnce(&Transaction<'_>) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        // Taking the connection, writing and committing all block (a commit
        // waits for the disk): none of it on a runtime worker.
        let site = std::panic::Location::caller();
        super::off_worker::off_worker(|| {
            // Inside the closure: `off_worker` may run it on another thread, and the allocator's
            // site is per thread. Names this write's large buffers in the `srv memory` line; the
            // helper keeps it this file's line rather than each caller's (see it for why).
            let _site = enter_write_site();
            let mut conn = self.lock_conn_at(site);
            // Each phase is timed whether or not it succeeds: a write that gives up after
            // `busy_timeout` waiting for another srv's lock is the stall this exists to show.
            let mut took = [std::time::Duration::ZERO; 3];
            let result = (|| {
                let began = std::time::Instant::now();
                // `busy_timeout` polls, so another srv writing back to back can keep the lock from this one past it.
                // Nothing has happened yet when the lock isn't had, so wait again rather than lose the write.
                let mut attempt = 1;
                let tx = loop {
                    match conn.transaction_with_behavior(TransactionBehavior::Immediate) {
                        Err(rusqlite::Error::SqliteFailure(e, _))
                            if e.code == rusqlite::ErrorCode::DatabaseBusy && attempt < BEGIN_ATTEMPTS =>
                        {
                            attempt += 1;
                        }
                        other => break other,
                    }
                };
                took[0] = began.elapsed();
                let tx = tx?;
                let ran = std::time::Instant::now();
                let out = f(&tx);
                took[1] = ran.elapsed();
                let out = out?;
                let committing = std::time::Instant::now();
                let committed = tx.commit();
                took[2] = committing.elapsed();
                committed?;
                Ok::<T, StoreError>(out)
            })();
            let [begun, ran, committed] = took;
            if begun + ran + committed >= SLOW_CONN {
                tracing::warn!(
                    site = %site,
                    begin_ms = begun.as_millis() as u64,
                    body_ms = ran.as_millis() as u64,
                    commit_ms = committed.as_millis() as u64,
                    slowest = slowest_phase(begun, ran, committed),
                    ok = result.is_ok(),
                    "filestore: write transaction was slow"
                );
            }
            result
        })
    }

    /// Run `f` as one read transaction: in WAL mode every read inside it sees
    /// one consistent snapshot of the database, however other connections
    /// write meanwhile. For a decision that combines several reads (a size, a
    /// header, a label) that must describe the same moment.
    #[track_caller]
    pub(super) fn read_txn<T>(
        &self,
        f: impl FnOnce(&Transaction<'_>) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        if let Some(pool) = &self.readers {
            let mut conn = pool.take()?;
            let out = {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Deferred)?;
                let out = f(&tx)?;
                tx.commit()?;
                out
            };
            pool.give_back(conn);
            return Ok(out);
        }
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Deferred)?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    /// Run a read on its own connection: a pooled reader for a file-backed
    /// store (`ReaderPool`), the store's connection otherwise. For a single
    /// read that needs no snapshot across statements; several reads that must
    /// agree go through [`Self::read_txn`].
    #[track_caller]
    pub(super) fn read_conn<T>(&self, f: impl FnOnce(&Connection) -> Result<T, StoreError>) -> Result<T, StoreError> {
        // A read is where a whole file's bytes or one part's come back; name its large buffers.
        let _site = enter_read_site();
        if let Some(pool) = &self.readers {
            let conn = pool.take()?;
            let out = f(&conn)?;
            pool.give_back(conn);
            return Ok(out);
        }
        let conn = self.lock_conn();
        f(&conn)
    }

    /// Evict the least-recently-used cache entries until `cache_total_bytes <= cache_max_bytes`.
    /// Must be called with *neither* `cache` nor `cache_total_bytes` lock held.
    pub(super) fn evict_to_cap(&self) {
        // Fast path: check total without evicting.
        let total = *self.cache_total_bytes.lock().unwrap();
        if total <= self.cache_max_bytes {
            return;
        }

        // Collect (last_access_ms, key, size) for all entries, sort oldest-first.
        let candidates: Vec<(i64, (String, String), usize)> = {
            let cache = self.cache.lock().unwrap();
            cache
                .iter()
                .map(|(k, e)| (e.last_access_ms, k.clone(), e.cached_size_bytes))
                .collect()
        };

        // Sort by last_access_ms ascending (oldest first).
        let mut candidates = candidates;
        candidates.sort_by_key(|(ts, _, _)| *ts);

        let mut evicted_count = 0usize;
        let mut evicted_bytes = 0usize;

        for (_, key, size) in candidates {
            {
                let total = *self.cache_total_bytes.lock().unwrap();
                if total <= self.cache_max_bytes {
                    break;
                }
            }
            {
                let mut cache = self.cache.lock().unwrap();
                if cache.remove(&key).is_some() {
                    let mut total = self.cache_total_bytes.lock().unwrap();
                    *total = total.saturating_sub(size);
                    evicted_count += 1;
                    evicted_bytes += size;
                }
            }
        }

        if evicted_count > 0 {
            tracing::debug!(
                "filestore lru: evicted {} entries, freed {} bytes (cap={})",
                evicted_count,
                evicted_bytes,
                self.cache_max_bytes,
            );
        }
    }

    /// Create a new file. Fails if file already exists.
    #[allow(dead_code)]
    #[track_caller]
    pub fn make_file(
        &self,
        zone_id: &str,
        name: &str,
        meta: FileMeta,
        opts: FileOpts,
    ) -> Result<(), StoreError> {
        let now = agentmux_common::time::now_ms();
        let file = MuxFile {
            zoneid: zone_id.to_string(),
            name: name.to_string(),
            size: 0,
            createdts: now,
            modts: now,
            opts,
            meta,
        };

        let opts_json = serde_json::to_string(&file.opts)?;
        let meta_json = serde_json::to_string(&file.meta)?;
        // Check and insert in one transaction: two processes creating the same
        // file must see one success and one AlreadyExists, not a raw
        // primary-key error (which callers treat as fatal and skip the write).
        self.write_txn(|tx| {
            let exists = tx
                .query_row(
                    "SELECT 1 FROM db_wave_file WHERE zoneid = ?1 AND name = ?2",
                    params![zone_id, name],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if exists {
                return Err(StoreError::AlreadyExists);
            }
            // A new, empty file starts a counted epoch (counter.rs).
            tx.execute(
                "INSERT INTO db_wave_file (zoneid, name, size, createdts, modts, opts, meta,
                     gen, lines, lines_size, lines_tail, lines_modts, lines_rev)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, 0, 0, ?5, 0)",
                params![file.zoneid, file.name, file.size, file.createdts, file.modts, opts_json, meta_json, new_gen()],
            )?;
            Ok(())
        })?;

        // Add to cache
        let key = (zone_id.to_string(), name.to_string());
        let entry = CacheEntry {
            file: Some(file),
            data_entries: HashMap::new(),
            dirty: false,
            last_access_ms: now,
            cached_size_bytes: 64, // new file is size=0; charge minimum overhead
        };
        {
            let mut cache = self.cache.lock().unwrap();
            cache.insert(key, entry);
            *self.cache_total_bytes.lock().unwrap() += 64;
        }
        self.evict_to_cap();

        Ok(())
    }

    /// Delete a file and all its data parts.
    #[allow(dead_code)]
    #[track_caller]
    pub fn delete_file(&self, zone_id: &str, name: &str) -> Result<(), StoreError> {
        self.write_txn(|tx| {
            tx.execute(
                "DELETE FROM db_wave_file WHERE zoneid = ?1 AND name = ?2",
                params![zone_id, name],
            )?;
            tx.execute(
                "DELETE FROM db_file_data WHERE zoneid = ?1 AND name = ?2",
                params![zone_id, name],
            )?;
            super::frames::delete_frames(tx, zone_id, Some(name))?;
            Ok(())
        })?;

        // Remove from cache
        let key = (zone_id.to_string(), name.to_string());
        let mut cache = self.cache.lock().unwrap();
        if let Some(removed) = cache.remove(&key) {
            let mut total = self.cache_total_bytes.lock().unwrap();
            *total = total.saturating_sub(removed.cached_size_bytes);
        }

        Ok(())
    }

    /// Delete all files in a zone.
    #[allow(dead_code)]
    #[track_caller]
    pub fn delete_zone(&self, zone_id: &str) -> Result<(), StoreError> {
        // The names (for cache cleanup) and both deletes in one transaction,
        // so a file another process creates meanwhile is either deleted and
        // listed, or neither.
        let names: Vec<String> = self.write_txn(|tx| {
            let names = {
                let mut stmt = tx.prepare("SELECT name FROM db_wave_file WHERE zoneid = ?1")?;
                let rows = stmt.query_map(params![zone_id], |row| row.get(0))?;
                rows.collect::<Result<Vec<String>, _>>()?
            };
            tx.execute(
                "DELETE FROM db_wave_file WHERE zoneid = ?1",
                params![zone_id],
            )?;
            tx.execute(
                "DELETE FROM db_file_data WHERE zoneid = ?1",
                params![zone_id],
            )?;
            super::frames::delete_frames(tx, zone_id, None)?;
            Ok(names)
        })?;

        let mut cache = self.cache.lock().unwrap();
        let mut freed = 0usize;
        for name in names {
            if let Some(removed) = cache.remove(&(zone_id.to_string(), name)) {
                freed += removed.cached_size_bytes;
            }
        }
        if freed > 0 {
            let mut total = self.cache_total_bytes.lock().unwrap();
            *total = total.saturating_sub(freed);
        }

        Ok(())
    }

    /// Get file metadata. Returns None if file doesn't exist.
    #[track_caller]
    pub fn stat(&self, zone_id: &str, name: &str) -> Result<Option<MuxFile>, StoreError> {
        // Check cache first
        let key = (zone_id.to_string(), name.to_string());
        {
            let mut cache = self.cache.lock().unwrap();
            if let Some(entry) = cache.get_mut(&key) {
                entry.last_access_ms = agentmux_common::time::now_ms();
                return Ok(entry.file.clone());
            }
        }

        // Load from DB. A metadata read is a read: it takes a pooled read-only connection, so a long
        // write (the history compact pass's swap) does not queue it behind the writer's mutex. It is
        // the pane-history path's first call (`global_output_source`), so it was the most frequent
        // waiter on that mutex (#49143).
        let result = self.read_conn(|conn| {
            conn.query_row(
                "SELECT zoneid, name, size, createdts, modts, opts, meta FROM db_wave_file WHERE zoneid = ?1 AND name = ?2",
                params![zone_id, name],
                |row| {
                    let opts_str: String = row.get(5)?;
                    let meta_str: String = row.get(6)?;
                    Ok(MuxFile {
                        zoneid: row.get(0)?,
                        name: row.get(1)?,
                        size: row.get(2)?,
                        createdts: row.get(3)?,
                        modts: row.get(4)?,
                        opts: serde_json::from_str(&opts_str).unwrap_or_default(),
                        meta: serde_json::from_str(&meta_str).unwrap_or_default(),
                    })
                },
            )
            .optional()
            .map_err(StoreError::Sqlite)
        });
        result
    }

    /// Replace an existing row's content with `data` inside `tx`. Replaced
    /// content starts a new counted epoch with a fresh `gen` (counter.rs).
    pub(super) fn replace_content_in(
        tx: &Transaction<'_>,
        zone_id: &str,
        name: &str,
        data: &[u8],
        now: i64,
    ) -> Result<(), StoreError> {
        tx.execute(
            "DELETE FROM db_file_data WHERE zoneid = ?1 AND name = ?2",
            params![zone_id, name],
        )?;
        super::frames::delete_frames(tx, zone_id, Some(name))?;
        for (idx, part_data) in Self::split_into_parts(data).iter().enumerate() {
            tx.execute(
                "INSERT INTO db_file_data (zoneid, name, partidx, data) VALUES (?1, ?2, ?3, ?4)",
                params![zone_id, name, idx as i32, part_data],
            )?;
        }
        // The new content has its own start: a watermark left by a trim
        // (trim.rs) described the old content, and would hide the new.
        let meta_json: Option<String> = tx
            .query_row("SELECT meta FROM db_wave_file WHERE zoneid = ?1 AND name = ?2", params![zone_id, name], |r| r.get(0))
            .optional()?;
        if let Some(mut meta) = meta_json.and_then(|m| serde_json::from_str::<FileMeta>(&m).ok()) {
            if meta.remove(super::types::RETAINED_FROM_KEY).is_some() {
                tx.execute(
                    "UPDATE db_wave_file SET meta = ?1 WHERE zoneid = ?2 AND name = ?3",
                    params![serde_json::to_string(&meta)?, zone_id, name],
                )?;
            }
        }
        // The new epoch is recorded at the `rev` the part writes above left
        // (the delete trigger bumps it).
        let count = count_all(data);
        tx.execute(
            "UPDATE db_wave_file SET size = ?1, modts = ?2,
                 gen = ?3, lines = ?4, lines_size = ?1, lines_tail = ?5, lines_modts = ?2,
                 lines_rev = COALESCE(rev, 0)
             WHERE zoneid = ?6 AND name = ?7",
            params![data.len() as i64, now, new_gen(), count.lines as i64, count.tail_start as i64, zone_id, name],
        )?;
        Ok(())
    }

    /// Drop this process's cached rows for `names` (after a write that the
    /// cache can't be patched to follow).
    pub(super) fn forget_cached(&self, zone_id: &str, names: &[&str]) {
        let mut cache = self.cache.lock().unwrap();
        let mut freed = 0usize;
        for name in names {
            if let Some(removed) = cache.remove(&(zone_id.to_string(), name.to_string())) {
                freed += removed.cached_size_bytes;
            }
        }
        if freed > 0 {
            let mut total = self.cache_total_bytes.lock().unwrap();
            *total = total.saturating_sub(freed);
        }
    }

    /// Write (replace) entire file contents.
    #[track_caller]
    pub fn write_file(
        &self,
        zone_id: &str,
        name: &str,
        data: &[u8],
    ) -> Result<(), StoreError> {
        let key = (zone_id.to_string(), name.to_string());
        let now = agentmux_common::time::now_ms();

        // Write directly to DB (write-through for full writes, matching Go's
        // WriteFile), in one transaction: a failure part-way keeps the old
        // content instead of a new size over half-written parts.
        self.write_txn(|tx| {
            let exists = tx
                .query_row(
                    "SELECT 1 FROM db_wave_file WHERE zoneid = ?1 AND name = ?2",
                    params![zone_id, name],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if !exists {
                return Err(StoreError::NotFound);
            }
            Self::replace_content_in(tx, zone_id, name, data, now)
        })?;

        // Update cache (metadata only — data parts are already in DB, read_file loads from DB)
        {
            let new_size = data.len().max(64);
            let mut cache = self.cache.lock().unwrap();
            if let Some(entry) = cache.get_mut(&key) {
                let old_size = entry.cached_size_bytes;
                if let Some(ref mut file) = entry.file {
                    file.size = data.len() as i64;
                    file.modts = now;
                    file.meta.remove(super::types::RETAINED_FROM_KEY);
                }
                entry.last_access_ms = now;
                entry.cached_size_bytes = new_size;
                let delta = new_size as i64 - old_size as i64;
                let mut total = self.cache_total_bytes.lock().unwrap();
                if delta >= 0 {
                    *total += delta as usize;
                } else {
                    *total = total.saturating_sub((-delta) as usize);
                }
            }
        }
        self.evict_to_cap();

        Ok(())
    }

    /// Read entire file contents.
    #[track_caller]
    pub fn read_file(&self, zone_id: &str, name: &str) -> Result<Option<Vec<u8>>, StoreError> {
        // Get file metadata
        let file = match self.stat(zone_id, name)? {
            Some(f) => f,
            None => return Ok(None),
        };

        if file.size == 0 {
            return Ok(Some(Vec::new()));
        }

        let data_len = file.data_length();
        let start_idx = file.data_start_idx();
        let num_parts = ((start_idx + data_len - 1) / PART_DATA_SIZE as i64 + 1) as i32;
        let start_part = (start_idx / PART_DATA_SIZE as i64) as i32;

        // Load parts from DB, past a damaged one (parts.rs). On a pooled reader: a whole-file read is
        // a read.
        let parts_map = self.read_conn(|conn| {
            super::parts::load_parts(conn, zone_id, name, start_part, start_part + num_parts - 1, file.size)
        })?;

        // Assemble data
        let mut result = Vec::with_capacity(data_len as usize);
        for part_idx in start_part..start_part + num_parts {
            if let Some(part_data) = parts_map.get(&part_idx) {
                let part_start = part_idx as i64 * PART_DATA_SIZE as i64;
                let skip = if part_start < start_idx {
                    (start_idx - part_start) as usize
                } else {
                    0
                };
                let remaining = data_len as usize - result.len();
                // Not past the file's size: a tail row's slack (parts.rs `tail_capacity`) is not content, and
                // with a part lost before it, `remaining` would otherwise reach into it.
                let content = part_data.len().min((file.size - part_start).max(0) as usize);
                let take = remaining.min(content.saturating_sub(skip));
                result.extend_from_slice(&part_data[skip..skip + take]);
            }
        }

        let _ = (num_parts, start_part); // used in loop above
        Ok(Some(result))
    }

    /// Append data to the end of a file.
    #[track_caller]
    pub fn append_data(
        &self,
        zone_id: &str,
        name: &str,
        data: &[u8],
    ) -> Result<(), StoreError> {
        if data.is_empty() {
            return Ok(());
        }
        self.append_data_at(zone_id, name, data).map(|_| ())
    }

    /// Append data to the end of a file and return the byte offset the
    /// batch actually landed at. Unlike a caller-side stat-then-append,
    /// the size read and the part writes happen in ONE transaction, so the
    /// returned offset is exact even when concurrent appenders interleave —
    /// codex P2 on PR #2508: the `output.tsidx` sidecar keys batch
    /// receive-times by offset, and a racy pre-append stat could stamp a
    /// batch with another batch's position.
    #[track_caller]
    pub fn append_data_at(
        &self,
        zone_id: &str,
        name: &str,
        data: &[u8],
    ) -> Result<i64, StoreError> {
        self.append_data_pos(zone_id, name, data).map(|pos| pos.offset)
    }

    /// [`Self::append_data_at`], also reporting the line counter's position
    /// (`filestore/counter.rs`).
    #[track_caller]
    pub fn append_data_pos(
        &self,
        zone_id: &str,
        name: &str,
        data: &[u8],
    ) -> Result<AppendPos, StoreError> {
        let now = agentmux_common::time::now_ms();
        let (pos, new_size) = self.append_inner(zone_id, name, data, AppendMode::Raw, now)?;
        // Nothing written, nothing for the cache to follow (its modts must
        // keep matching the database's).
        if new_size > pos.offset {
            self.note_appended(zone_id, name, new_size, now);
        }
        Ok(pos)
    }

    /// Bring this process's cached row up to an append that just committed
    /// at `now` (the modts the append wrote, so the cache matches it).
    pub(super) fn note_appended(&self, zone_id: &str, name: &str, new_size: i64, now: i64) {
        let key = (zone_id.to_string(), name.to_string());
        {
            let new_size_bytes = (new_size as usize).max(64);
            let mut cache = self.cache.lock().unwrap();
            if let Some(entry) = cache.get_mut(&key) {
                let old_size = entry.cached_size_bytes;
                if let Some(ref mut f) = entry.file {
                    f.size = new_size;
                    f.modts = now;
                }
                entry.last_access_ms = now;
                entry.cached_size_bytes = new_size_bytes;
                let delta = new_size_bytes as i64 - old_size as i64;
                let mut total = self.cache_total_bytes.lock().unwrap();
                if delta >= 0 {
                    *total += delta as usize;
                } else {
                    *total = total.saturating_sub((-delta) as usize);
                }
            }
        }
        self.evict_to_cap();
    }

    /// Write metadata. If `merge` is true, only specified keys are updated;
    /// otherwise the entire metadata map is replaced.
    #[track_caller]
    pub fn write_meta(
        &self,
        zone_id: &str,
        name: &str,
        meta: FileMeta,
        merge: bool,
    ) -> Result<(), StoreError> {
        let key = (zone_id.to_string(), name.to_string());
        let now = agentmux_common::time::now_ms();

        // Merge base read from the database in the same transaction as the
        // update, not from `stat` — this process's cached row can predate
        // another process's write, and merging onto it would drop that write.
        let new_meta = self.write_txn(|tx| {
            let current: String = tx
                .query_row(
                    "SELECT meta FROM db_wave_file WHERE zoneid = ?1 AND name = ?2",
                    params![zone_id, name],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or(StoreError::NotFound)?;
            let new_meta = if merge {
                let mut merged: FileMeta = serde_json::from_str(&current).unwrap_or_default();
                for (k, v) in meta {
                    if v.is_null() {
                        merged.remove(&k);
                    } else {
                        merged.insert(k, v);
                    }
                }
                merged
            } else {
                meta
            };
            let meta_json = serde_json::to_string(&new_meta)?;
            // A metadata write doesn't change content: a valid epoch follows
            // the new modts (the right-hand sides see the old row).
            tx.execute(
                "UPDATE db_wave_file SET meta = ?1, modts = ?2,
                     lines_modts = CASE WHEN lines_modts = modts AND lines_size = size THEN ?2 ELSE lines_modts END
                 WHERE zoneid = ?3 AND name = ?4",
                params![meta_json, now, zone_id, name],
            )?;
            Ok(new_meta)
        })?;

        // Update cache (metadata write doesn't change file.size, so cached_size_bytes unchanged)
        let mut cache = self.cache.lock().unwrap();
        if let Some(entry) = cache.get_mut(&key) {
            if let Some(ref mut f) = entry.file {
                f.meta = new_meta;
                f.modts = now;
            }
            entry.last_access_ms = now;
        }

        Ok(())
    }

    /// List all files in a zone.
    #[allow(dead_code)]
    #[track_caller]
    pub fn list_files(&self, zone_id: &str) -> Result<Vec<MuxFile>, StoreError> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT zoneid, name, size, createdts, modts, opts, meta FROM db_wave_file WHERE zoneid = ?1",
        )?;
        let rows = stmt.query_map(params![zone_id], |row| {
            let opts_str: String = row.get(5)?;
            let meta_str: String = row.get(6)?;
            Ok(MuxFile {
                zoneid: row.get(0)?,
                name: row.get(1)?,
                size: row.get(2)?,
                createdts: row.get(3)?,
                modts: row.get(4)?,
                opts: serde_json::from_str(&opts_str).unwrap_or_default(),
                meta: serde_json::from_str(&meta_str).unwrap_or_default(),
            })
        })?;

        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StoreError::Sqlite)
    }

    /// The names of a zone's files that start with `prefix`: a range scan on the primary key.
    #[track_caller]
    pub fn names_with_prefix(&self, zone_id: &str, prefix: &str) -> Result<Vec<String>, StoreError> {
        let upper = format!("{prefix}\u{10FFFF}");
        self.read_conn(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT name FROM db_wave_file WHERE zoneid = ?1 AND name >= ?2 AND name < ?3",
            )?;
            let rows = stmt.query_map(params![zone_id, prefix, upper], |row| row.get(0))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    /// Zone IDs that start with `prefix`, in no particular order. A range scan
    /// on the primary key, so it costs the number of matches, not the size of
    /// the store (`get_all_zone_ids` walks every file row).
    #[track_caller]
    pub fn zone_ids_with_prefix(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        // U+10FFFF sorts after every character a zone name can contain.
        let upper = format!("{prefix}\u{10FFFF}");
        self.read_conn(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT DISTINCT zoneid FROM db_wave_file \
                 WHERE zoneid >= ?1 AND zoneid < ?2",
            )?;
            let rows = stmt.query_map(params![prefix, upper], |row| row.get(0))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    /// Get all zone IDs that have files.
    #[allow(dead_code)]
    #[track_caller]
    pub fn get_all_zone_ids(&self) -> Result<Vec<String>, StoreError> {
        self.read_conn(|conn| {
            let mut stmt = conn.prepare("SELECT DISTINCT zoneid FROM db_wave_file")?;
            let rows = stmt.query_map([], |row| row.get(0))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    /// Flush dirty cache entries to the database and evict stale clean entries.
    /// Returns (files_flushed, parts_flushed).
    #[allow(dead_code)]
    #[track_caller]
    pub fn flush_cache(&self) -> Result<(usize, usize), StoreError> {
        let ttl_ms = (CACHE_TTL_SECS * 1000) as i64;
        let now = agentmux_common::time::now_ms();
        let cutoff_ms = now - ttl_ms;

        let (dirty_keys, stale_keys): (Vec<_>, Vec<_>) = {
            let cache = self.cache.lock().unwrap();
            let dirty = cache
                .iter()
                .filter(|(_, e)| e.dirty)
                .map(|(k, _)| k.clone())
                .collect();
            let stale = cache
                .iter()
                .filter(|(_, e)| !e.dirty && e.last_access_ms < cutoff_ms)
                .map(|(k, _)| k.clone())
                .collect();
            (dirty, stale)
        };

        // Evict stale clean entries — they're already persisted in DB.
        if !stale_keys.is_empty() {
            let mut freed = 0usize;
            let mut cache = self.cache.lock().unwrap();
            for key in &stale_keys {
                if let Some(removed) = cache.remove(key) {
                    freed += removed.cached_size_bytes;
                }
            }
            if freed > 0 {
                let mut total = self.cache_total_bytes.lock().unwrap();
                *total = total.saturating_sub(freed);
            }
            tracing::debug!("filestore cache: evicted {} stale entries ({} bytes)", stale_keys.len(), freed);
        }

        let mut files_flushed = 0;
        let mut parts_flushed = 0;

        for key in dirty_keys {
            let entry = {
                let mut cache = self.cache.lock().unwrap();
                let entry = cache.remove(&key);
                if let Some(ref e) = entry {
                    let mut total = self.cache_total_bytes.lock().unwrap();
                    *total = total.saturating_sub(e.cached_size_bytes);
                }
                entry
            };

            if let Some(entry) = entry {
                if let Some(ref file) = entry.file {
                    let meta_json = serde_json::to_string(&file.meta)?;
                    self.write_txn(|tx| {
                        // Rewrites content from the cache: the counter can't
                        // vouch for it, so the epoch is dropped (counter.rs).
                        tx.execute(
                            &format!(
                                "UPDATE db_wave_file SET size = ?1, modts = ?2, meta = ?3, {DROP_EPOCH_SQL}
                                 WHERE zoneid = ?4 AND name = ?5"
                            ),
                            params![file.size, file.modts, meta_json, file.zoneid, file.name],
                        )?;
                        for data_entry in entry.data_entries.values() {
                            super::parts::put_part(tx, &file.zoneid, &file.name, data_entry.part_idx, &data_entry.data)?;
                        }
                        Ok(())
                    })?;
                    parts_flushed += entry.data_entries.len();
                    files_flushed += 1;
                }
            }
        }

        Ok((files_flushed, parts_flushed))
    }

    /// Split data into PART_DATA_SIZE chunks.
    fn split_into_parts(data: &[u8]) -> Vec<Vec<u8>> {
        if data.is_empty() {
            return Vec::new();
        }
        data.chunks(PART_DATA_SIZE)
            .map(|chunk| chunk.to_vec())
            .collect()
    }

    /// Start background flusher (call from async context).
    #[allow(dead_code)]
    pub fn start_flusher(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let store = Arc::clone(self);
        tokio::spawn(async move {
            let mut interval =
                tokio::time::interval(std::time::Duration::from_secs(DEFAULT_FLUSH_SECS));
            loop {
                interval.tick().await;
                match store.flush_cache() {
                    Ok((files, parts)) => {
                        if files > 0 {
                            tracing::debug!(
                                "filestore flush: {} files, {} parts",
                                files,
                                parts
                            );
                        }
                    }
                    Err(e) => {
                        tracing::error!("filestore flush error: {}", e);
                    }
                }
            }
        })
    }
}

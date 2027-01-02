// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Store: generic OID-based CRUD for StoreObj types.
//! Port of Go's pkg/mstore/mstore_dbops.go + mstore_dbsetup.go.
//!
//! Uses `Mutex<Connection>` matching Go's `MaxOpenConns(1)`.
//! SQLite WAL mode + 5s busy timeout (same as Go).


use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rusqlite::{params, Connection};

use crate::backend::obj::{mux_obj_from_json, mux_obj_to_json, StoreObj};
use crate::registry::{DefinitionStore, Registry};

use super::error::StoreError;
use super::filestore::off_worker::off_worker;
use super::migrations::{
    check_schema_compat, run_identity_store_schema, run_object_schema, run_shared_store_schema,
    stamp_version, IDENTITY_STORE_SCHEMA_VERSION, OBJECT_SCHEMA_VERSION,
    SHARED_STORE_SCHEMA_VERSION,
};

/// SQLite-backed object store for StoreObj types.
pub struct Store {
    /// `pub(super)` so sibling subsystem modules (e.g. `bundles`)
    /// can take the lock. Each per-subsystem file adds methods to `Store`
    /// via `impl Store {}` and needs the connection.
    pub(super) conn: super::timed_mutex::TimedMutex<Connection>,
    /// Cross-version named-agent registry. `None` for in-memory test
    /// stores; `Some` for production srv. Mutations to
    /// `db_agent_instances` parallel-write to this registry when set.
    /// See `docs/specs/SPEC_SHARED_AGENT_REGISTRY_2026_05_12.md`.
    registry: Mutex<Option<Arc<Registry>>>,
    /// GLOBAL (cross-channel) agent-definition store. `None` for in-memory
    /// test stores and when the shared dir can't be resolved; `Some` for
    /// production srv. Definition mutations mirror to it so an agent created
    /// in one channel is visible in every channel (cross-channel agent
    /// persistence, `docs/specs/SPEC_CROSS_CHANNEL_AGENT_PERSISTENCE_2026-06-13.md`).
    def_registry: Mutex<Option<Arc<DefinitionStore>>>,
    /// The AgentMux root whose every `objects.db` and live registration a
    /// new agent's slug is also checked against
    /// (`slug_migration::HostSlugs`). `None` except on the channel's object
    /// store at runtime, and in tests that ask for it.
    slug_home: Mutex<Option<Arc<crate::backend::slug_migration::Home>>>,
    /// Every former slug this channel can see, cached so a sender or target
    /// that isn't one costs no store read (`agents/former_slugs.rs`).
    pub(super) former_slugs: super::agents::FormerSlugSet,
    /// token → UID for attributing requests (identity M4a). `None` except on
    /// the channel's object store at runtime; see `attach_token_index`.
    pub(super) token_index: Mutex<Option<Arc<super::agent_tokens::TokenIndex>>>,
    /// The channel-wide WAN identity store (`wan-identity/wan.db`). `None`
    /// except on the channel's object store at runtime, and when the file
    /// couldn't be opened — WAN signing is then off. See `wan_identity.rs`.
    wan_identity: Mutex<Option<Arc<super::wan_identity::WanIdentityStore>>>,
    /// Base directory that named-instance `working_directory` values are
    /// expressed **relative to** in the instance registry (write side:
    /// `registry_mirror`; read side: the `listnamedagents` handler).
    ///
    /// This is the **current channel's** agents dir (`channels/<ch>/agents`,
    /// i.e. `AGENTMUX_AGENTS_DIR`). It must be tracked separately from the
    /// registry's own file location because P0.3 re-roots the registry to the
    /// global `~/.agentmux/shared/agents/registry/` — once the registry no
    /// longer sits under `channels/<ch>/agents/`, its parent (`agents_root()`)
    /// stops coinciding with the channel agents dir, and using it to strip /
    /// re-join `working_directory` would drop every live instance.
    ///
    /// In production it is wired from `AGENTMUX_AGENTS_DIR` in `main.rs`
    /// (P0.3b), atomically with the re-root to the global shared registry —
    /// which is why the wiring waited for the re-root: setting it earlier would
    /// diverge in dev mode, where `AGENTMUX_AGENTS_DIR` ≠ the (then
    /// channel-local) registry parent. `None` only for in-memory test stores
    /// and odd envs where the var is unset; the accessor then falls back to the
    /// registry's parent (which equals the channel agents dir in the pre-re-root
    /// layout), so existing mirror tests are unchanged. When set, it is passed
    /// in explicitly — never read from ambient env inside the Store — so tests
    /// running inside an AgentMux pane don't pick up the host's
    /// `AGENTMUX_AGENTS_DIR`. See
    /// `docs/specs/SPEC_CROSS_CHANNEL_AGENT_PERSISTENCE_2026-06-13.md` (P0.3).
    registry_agents_base: Mutex<Option<PathBuf>>,
    /// The host's LAN signing keys (`host_lan_keys.rs`): the key an agent signs with on this machine
    /// whatever channel runs it. `None` for in-memory test stores, and when the shared identity store
    /// did not open, which leaves each channel on its own keys.
    host_lan_keys: Mutex<Option<Arc<super::host_lan_keys::HostLanKeys>>>,
    /// Serializes `muxbus_save` end-to-end (keychain read, keychain write,
    /// SQL write, and any rollback) — reagent P1 on #2260: two concurrent
    /// `muxbus_save` calls (the `muxbus.login` RPC handler and the broker's
    /// registered refresh closure can each call it independently) would
    /// otherwise race on the keychain's "previous state" snapshot; if the
    /// second call's SQL write then failed, its rollback could restore a
    /// stale pre-first-call blob, silently reverting a credential the first
    /// call already committed. `self.conn`'s own lock only covers the SQL
    /// portion, not the keychain read/write either side of it, so a
    /// dedicated lock is needed rather than reusing that one. `pub(super)`
    /// like `conn` — `muxbus.rs` is a sibling module under `backend::storage`.
    /// Take it only through `muxbus_lock::lock_keychain`, which waits a bounded
    /// time: a keychain write has no cancellation, and a locked Linux Secret
    /// Service can hold this lock for hours, which must not stop every MuxBus
    /// reader.
    pub(super) muxbus_save_lock: Mutex<()>,
    /// How many times the person has signed out of MuxBus since start: a sign-in saved across one is not kept.
    pub(super) muxbus_sign_outs: std::sync::atomic::AtomicU64,
    /// Whether the stored sign-in can be read, and the wait before the next try once it could not.
    pub(super) sign_in_reads: super::sign_in_reads::SignInReads,
    /// Told about every change to a Global Memory entry or its order, after
    /// it commits — the Global Memory record's write-through
    /// (`backend::memory::global_record`,
    /// SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md §2.1.6). `None` except on
    /// the channel's Global Memory store at runtime.
    global_memory_observer: Mutex<Option<GlobalMemoryObserver>>,
    /// Told after a dream is recorded or changes state (`dreams.rs`), so the status bar's count is event-driven.
    /// `None` except at runtime in srv.
    dream_observer: Mutex<Option<DreamObserver>>,
    /// Writes to the objects a user workspace is saved from, counted so the
    /// workspace saver knows when something changed (`user_workspaces.rs`).
    pub(super) layout_writes: super::user_workspaces::LayoutWrites,
    /// What an Incognito pane's block holds that is not written to disk (`private_meta`).
    held: super::private_meta::HeldMeta,
    /// Whether this is the shared store (`store.db`) that holds the accounts whose sign-in folders are under the shared identities
    /// folder. `false` for a channel's own store, the identity store and an in-memory one: they hold none of those accounts, so
    /// what they do not list is not an orphan (`identity::cleanup::sweep_orphaned_account_dirs`).
    shared_accounts: bool,
}

/// A change to Global Memory, for [`Store::set_global_memory_observer`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum GlobalMemoryChange {
    /// The bundle with this id was written or deleted (it may or may not be
    /// global, before or after).
    Entry(String),
    /// Global Memory was reordered.
    Order,
}

/// Must not block or call back into the store: it runs where the change was
/// made. The record's observer only queues the change for a worker.
pub type GlobalMemoryObserver = Arc<dyn Fn(GlobalMemoryChange) + Send + Sync>;

/// Must not block or call back into the store: it runs where the dream was written, after its lock is released.
pub type DreamObserver = Arc<dyn Fn() + Send + Sync>;

impl Store {
    /// Open a Store backed by a file on disk.
    /// Configures WAL mode and 5s busy timeout (matching Go).
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let conn = Connection::open(path)?;
        Self::configure_and_migrate(conn)
    }

    /// Open an existing store **read-only**: `SQLITE_OPEN_READ_ONLY`, no
    /// WAL/journal pragma, no schema setup, no version stamp — nothing that
    /// could write. For doctor checks (`migrate --verify`, `muxspect
    /// migrations`) that need the typed read API against a store they must
    /// not touch, including one on a read-only backup (codex P2 on #3070).
    /// Any read of a table the store predates simply errors. Fails if the
    /// file does not exist — a doctor must never conjure a store.
    pub fn open_read_only(path: &Path) -> Result<Self, StoreError> {
        let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.execute_batch("PRAGMA busy_timeout=5000;")?;
        Ok(Self {
            conn: super::timed_mutex::TimedMutex::new(conn, "objects"),
            registry: Mutex::new(None),
            def_registry: Mutex::new(None),
            slug_home: Mutex::new(None),
            former_slugs: Default::default(),
            token_index: Mutex::new(None),
            wan_identity: Mutex::new(None),
            registry_agents_base: Mutex::new(None),
            host_lan_keys: Mutex::new(None),
            muxbus_save_lock: Mutex::new(()),
            muxbus_sign_outs: Default::default(),
            sign_in_reads: Default::default(),
            global_memory_observer: Mutex::new(None),
            dream_observer: Mutex::new(None),
            layout_writes: Default::default(),
            held: Default::default(),
            shared_accounts: false,
        })
    }

    /// Whether this is the shared store that holds the accounts of the shared identities folder ([`open_shared`](Self::open_shared)).
    pub fn holds_shared_accounts(&self) -> bool {
        self.shared_accounts
    }

    /// Open an in-memory Store for testing.
    #[allow(dead_code)]
    pub fn open_in_memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory()?;
        Self::configure_and_migrate(conn)
    }

    /// Which store this is, stable for its lifetime: the database file, or —
    /// for an in-memory store — its address. Lets a record written into a
    /// machine-wide zone say which channel's store wrote it.
    pub fn origin_id(&self) -> String {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        match conn.path() {
            Some(p) if !p.is_empty() => p.to_string(),
            _ => format!("memory:{:p}", self),
        }
    }

    /// TEST-ONLY: the connection's lock, held for as long as the guard lives: a store another thread has busy.
    #[cfg(any(test, feature = "test-support"))]
    pub fn hold_for_tests(&self) -> super::timed_mutex::TimedGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// TEST-ONLY: additionally install the **identity-store** schema on this
    /// store, on top of whatever schema it already carries.
    ///
    /// `server::tests::test_state` deliberately aliases `mstore`, `id_store`
    /// and `identity_store` to ONE in-memory store so a test can seed data
    /// through any of them — a lot of existing setup code depends on that.
    /// The cost is that the single store carried only the object schema, so a
    /// handler touching a table that exists ONLY in the global identity store
    /// (`db_work_queue`) failed with a bare "no such table" 500 in tests while
    /// being correct in production — the harness silently answered a different
    /// question than the one under test.
    ///
    /// Every statement in that schema is `CREATE TABLE/INDEX IF NOT EXISTS`,
    /// so tables already present from the object schema are left untouched;
    /// this only fills in the ones that are missing.
    #[cfg(any(test, feature = "test-support"))]
    pub fn apply_identity_schema_for_tests(&self) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        run_identity_store_schema(&conn)?;
        conn.execute_batch(super::work_claims::SCHEMA)?;
        conn.execute_batch(super::coord_posts::SCHEMA)?;
        conn.execute_batch(super::bulletins::SCHEMA)?;
        super::work_schema::apply(&conn)?;
        conn.execute_batch(super::work_done::SCHEMA)?;
        conn.execute_batch(super::work_epics::SCHEMA)?;
        super::work_boards::seed_main(&conn)?;
        super::job_runs::apply_schema(&conn)?;
        super::dreams::apply_schema(&conn)?;
        conn.execute_batch(super::people::SCHEMA)?;
        Ok(conn.execute_batch(super::google_grants::SCHEMA)?)
    }

    /// Open the GLOBAL shared store at `path` (`~/.agentmux/shared/store.db`).
    ///
    /// Uses the same WAL + busy-timeout config as `open()` but runs
    /// `run_shared_store_schema` instead of `run_object_schema` so only
    /// the durable-user-content tables are created (identity, memory, drone
    /// definitions, muxbus creds). Per-channel session tables are intentionally
    /// absent — calling per-channel CRUD methods on this store will error.
    pub fn open_shared(path: &Path) -> Result<Self, StoreError> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA busy_timeout=5000;
             PRAGMA foreign_keys=ON;
             PRAGMA synchronous=NORMAL;
             PRAGMA cache_size=-8000;
             PRAGMA mmap_size=268435456;
             PRAGMA temp_store=MEMORY;",
        )?;
        check_schema_compat(&conn, SHARED_STORE_SCHEMA_VERSION, "store.db")?;
        run_shared_store_schema(&conn)?;
        // The record of memory passes is read through `id_store`, which is this store (or the channel's own).
        super::dreams::apply_schema(&conn)?;
        stamp_version(&conn, SHARED_STORE_SCHEMA_VERSION)?;
        Ok(Self {
            conn: super::timed_mutex::TimedMutex::new(conn, "objects"),
            registry: Mutex::new(None),
            def_registry: Mutex::new(None),
            slug_home: Mutex::new(None),
            former_slugs: Default::default(),
            token_index: Mutex::new(None),
            wan_identity: Mutex::new(None),
            registry_agents_base: Mutex::new(None),
            host_lan_keys: Mutex::new(None),
            muxbus_save_lock: Mutex::new(()),
            muxbus_sign_outs: Default::default(),
            sign_in_reads: Default::default(),
            global_memory_observer: Mutex::new(None),
            dream_observer: Mutex::new(None),
            layout_writes: Default::default(),
            held: Default::default(),
            shared_accounts: true,
        })
    }

    /// Open the permanently-global identity store at `path`
    /// (`~/.agentmux/shared/identity-store.db`) — see
    /// `docs/specs/SPEC_IDENTITY_STORE_SPLIT_2026_08_17.md`.
    ///
    /// Same WAL + busy-timeout config as [`open_shared`](Self::open_shared),
    /// but runs [`run_identity_store_schema`] — a strict subset of
    /// [`open_shared`](Self::open_shared)'s tables (everything except
    /// `db_accounts`) — instead of `run_shared_store_schema`. Crucially,
    /// this store's PATH comes from its resolver,
    /// `registry::resolve_identity_store_path`, which follows the channel's state folder.
    pub fn open_identity_store(path: &Path) -> Result<Self, StoreError> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA busy_timeout=5000;
             PRAGMA foreign_keys=ON;
             PRAGMA synchronous=NORMAL;
             PRAGMA cache_size=-8000;
             PRAGMA mmap_size=268435456;
             PRAGMA temp_store=MEMORY;",
        )?;
        check_schema_compat(&conn, IDENTITY_STORE_SCHEMA_VERSION, "identity-store.db")?;
        // The Kanban's tables have their own version in the same file: refuse a newer shape before
        // anything here writes (see work_schema's module doc for why it is not this store's number).
        super::work_schema::check_before_open(&conn)?;
        run_identity_store_schema(&conn)?;
        conn.execute_batch(super::work_claims::SCHEMA)?;
        conn.execute_batch(super::coord_posts::SCHEMA)?;
        conn.execute_batch(super::bulletins::SCHEMA)?;
        super::work_schema::apply(&conn)?;
        conn.execute_batch(super::work_done::SCHEMA)?;
        conn.execute_batch(super::work_epics::SCHEMA)?;
        super::work_boards::seed_main(&conn)?;
        super::job_runs::apply_schema(&conn)?;
        super::dreams::apply_schema(&conn)?;
        conn.execute_batch(super::google_grants::SCHEMA)?;
        conn.execute_batch(super::people::SCHEMA)?;
        stamp_version(&conn, IDENTITY_STORE_SCHEMA_VERSION)?;
        Ok(Self {
            conn: super::timed_mutex::TimedMutex::new(conn, "objects"),
            registry: Mutex::new(None),
            def_registry: Mutex::new(None),
            slug_home: Mutex::new(None),
            former_slugs: Default::default(),
            token_index: Mutex::new(None),
            wan_identity: Mutex::new(None),
            registry_agents_base: Mutex::new(None),
            host_lan_keys: Mutex::new(None),
            muxbus_save_lock: Mutex::new(()),
            muxbus_sign_outs: Default::default(),
            sign_in_reads: Default::default(),
            global_memory_observer: Mutex::new(None),
            dream_observer: Mutex::new(None),
            layout_writes: Default::default(),
            held: Default::default(),
            shared_accounts: false,
        })
    }

    /// Open a sibling `objects.db` file for read-only backfill access.
    ///
    /// Does NOT run schema migrations or stamp a version — the source DB is
    /// never modified (spec §3.1). WAL mode is not set either: the file is
    /// opened with `SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_NO_MUTEX` so concurrent
    /// writers on the same DB are unaffected. Tables absent in older schemas
    /// (e.g. `db_drone_definitions`) return empty results via the normal
    /// `StoreError` path; callers use `.unwrap_or_default()`.
    pub fn open_source_readonly(path: &Path) -> Result<Self, StoreError> {
        use rusqlite::OpenFlags;
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(std::time::Duration::from_millis(500))?;
        Ok(Self {
            conn: super::timed_mutex::TimedMutex::new(conn, "objects"),
            registry: Mutex::new(None),
            def_registry: Mutex::new(None),
            slug_home: Mutex::new(None),
            former_slugs: Default::default(),
            token_index: Mutex::new(None),
            wan_identity: Mutex::new(None),
            registry_agents_base: Mutex::new(None),
            host_lan_keys: Mutex::new(None),
            muxbus_save_lock: Mutex::new(()),
            muxbus_sign_outs: Default::default(),
            sign_in_reads: Default::default(),
            global_memory_observer: Mutex::new(None),
            dream_observer: Mutex::new(None),
            layout_writes: Default::default(),
            held: Default::default(),
            shared_accounts: false,
        })
    }

    /// Crate-internal accessor for sibling modules that maintain their
    /// own per-table CRUD via the `DroneStore` extension trait
    /// pattern (see `crates/srv-core/src/backend/storage/drone_store.rs`). Outside
    /// callers must use the typed methods on this impl.
    pub fn conn(&self) -> &super::timed_mutex::TimedMutex<Connection> {
        &self.conn
    }

    /// Run the `db_agents` consolidation backfill under the mstore's
    /// exclusive connection lock. Idempotent — gated by a marker file in
    /// `data_dir` (skip with `None` for tests).
    pub fn run_agents_consolidate(
        &self,
        data_dir: Option<&Path>,
    ) -> Result<super::agents_consolidate::ConsolidateStats, StoreError> {
        let mut conn = self.conn.lock().unwrap();
        super::agents_consolidate::run_consolidate_migration(&mut conn, data_dir)
    }

    /// Run `PRAGMA wal_checkpoint(TRUNCATE)` to fold the WAL back into the
    /// main DB file. Called periodically and on clean shutdown. The 5s
    /// `busy_timeout` set at open handles transient reader contention — if it
    /// can't fully truncate it returns partial progress (safe; picked up on
    /// the next pass).
    pub fn checkpoint(&self) -> Result<(), StoreError> {
        self.conn()
            .lock()
            .unwrap()
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    fn configure_and_migrate(conn: Connection) -> Result<Self, StoreError> {
        conn.execute_batch(
            // `foreign_keys=ON` is per-connection and defaults to OFF in
            // SQLite. The v6 schema (`db_agent_identity_links`,
            // `db_agent_instances`) relies on `ON DELETE CASCADE` to clean
            // up junction rows and instances when a parent agent or
            // identity is removed. Without this pragma on the production
            // connection, cascades silently no-op; migration tests set it
            // explicitly, which would have masked the gap.
            "PRAGMA journal_mode=WAL;
             PRAGMA busy_timeout=5000;
             PRAGMA foreign_keys=ON;
             PRAGMA synchronous=NORMAL;
             PRAGMA cache_size=-8000;
             PRAGMA mmap_size=268435456;
             PRAGMA temp_store=MEMORY;",
        )?;
        // Safety lock BEFORE any migration side effects — the legacy-
        // table rename + seed-insert steps in `run_object_schema` are
        // mutating, so we must refuse to open a newer-schema DB before
        // we touch it. (codex P1 on #1029 — fixes the original PR's
        // check-after-migrate order that let a downgraded binary
        // partially mutate a newer DB before the error fired.)
        check_schema_compat(&conn, OBJECT_SCHEMA_VERSION, "objects.db")?;
        run_object_schema(&conn)?;
        conn.execute_batch(super::user_workspaces::SCHEMA)?;
        conn.execute_batch(super::approvals::SCHEMA)?;
        // `id_store` is this store when there is no shared one, and the record of memory passes is read through it.
        super::dreams::apply_schema(&conn)?;
        stamp_version(&conn, OBJECT_SCHEMA_VERSION)?;
        Ok(Self {
            conn: super::timed_mutex::TimedMutex::new(conn, "objects"),
            registry: Mutex::new(None),
            def_registry: Mutex::new(None),
            slug_home: Mutex::new(None),
            former_slugs: Default::default(),
            token_index: Mutex::new(None),
            wan_identity: Mutex::new(None),
            registry_agents_base: Mutex::new(None),
            host_lan_keys: Mutex::new(None),
            muxbus_save_lock: Mutex::new(()),
            muxbus_sign_outs: Default::default(),
            sign_in_reads: Default::default(),
            global_memory_observer: Mutex::new(None),
            dream_observer: Mutex::new(None),
            layout_writes: Default::default(),
            held: Default::default(),
            shared_accounts: false,
        })
    }

    /// Attach a shared cross-version agent registry. Called once on
    /// srv startup after `Store::open` and before the store is
    /// wrapped in `Arc`. Mutations to `db_agent_instances` will then
    /// parallel-write to the registry; the SQLite table remains the
    /// authoritative read path for PR A.
    pub fn set_registry(&self, registry: Arc<Registry>) {
        *self.registry.lock().unwrap_or_else(|e| e.into_inner()) = Some(registry);
    }

    /// Attach the Global Memory record's observer (see the field).
    pub fn set_global_memory_observer(&self, observer: GlobalMemoryObserver) {
        *self.global_memory_observer.lock().unwrap_or_else(|e| e.into_inner()) = Some(observer);
    }

    /// Attach the observer told when a dream is recorded or changes state (see the field).
    pub fn set_dream_observer(&self, observer: DreamObserver) {
        *self.dream_observer.lock().unwrap_or_else(|e| e.into_inner()) = Some(observer);
    }

    pub(super) fn notify_dream_changed(&self) {
        let observer = self.dream_observer.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(o) = observer {
            o();
        }
    }

    /// Tell the observer, if any, about a committed change. Callers invoke it
    /// once their connection lock is released.
    pub(super) fn notify_global_memory(&self, change: GlobalMemoryChange) {
        let observer = self.global_memory_observer.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(o) = observer {
            o(change);
        }
    }

    pub(super) fn registry(&self) -> Option<Arc<Registry>> {
        self.registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Attach the host's LAN key table: from then on this store's LAN keys follow it.
    pub fn set_host_lan_keys(&self, keys: Arc<super::host_lan_keys::HostLanKeys>) {
        *self.host_lan_keys.lock().unwrap_or_else(|e| e.into_inner()) = Some(keys);
    }

    pub(super) fn host_lan_keys(&self) -> Option<Arc<super::host_lan_keys::HostLanKeys>> {
        self.host_lan_keys.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Set the channel agents dir that instance `working_directory` values
    /// are stored relative to (see the `registry_agents_base` field). Wired
    /// from `AGENTMUX_AGENTS_DIR` in `main.rs` in P0.3b (atomically with the
    /// registry re-root); until then it is exercised only by tests.
    pub fn set_registry_agents_base(&self, base: PathBuf) {
        *self
            .registry_agents_base
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(base);
    }

    /// The base dir for instance `working_directory` relative paths.
    ///
    /// Returns the explicitly-set channel agents dir
    /// ([`set_registry_agents_base`]) when present; otherwise falls back to
    /// the registry's parent (`agents_root()`), which equals the channel
    /// agents dir in the pre-re-root layout. Used symmetrically by the write
    /// mirror and the read handler so the two never disagree on the anchor.
    pub fn registry_agents_base(&self) -> Option<PathBuf> {
        if let Some(base) = self
            .registry_agents_base
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            return Some(base);
        }
        self.registry()
            .and_then(|r| r.agents_root().map(|p| p.to_path_buf()))
    }

    /// Public accessor for the cross-version named-agent registry.
    /// Returns `None` when the registry couldn't be resolved at
    /// startup (CI / unusual envs); callers must handle the absent
    /// case by falling back to SQLite.
    pub fn shared_agent_registry(&self) -> Option<Arc<Registry>> {
        self.registry()
    }

    /// Attach the GLOBAL (cross-channel) agent-definition store. Called
    /// once on srv startup after `Store::open`, before the store is
    /// wrapped in `Arc`. Definition mutations then mirror to it.
    pub fn set_wan_identity(&self, wan_identity: Arc<super::wan_identity::WanIdentityStore>) {
        *self.wan_identity.lock().unwrap_or_else(|e| e.into_inner()) = Some(wan_identity);
    }

    /// The channel-wide WAN identity store, if attached. `None` means WAN
    /// signing is off for this process — never fall back to another store.
    pub fn wan_identity(&self) -> Option<Arc<super::wan_identity::WanIdentityStore>> {
        self.wan_identity.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_def_registry(&self, def_registry: Arc<DefinitionStore>) {
        *self.def_registry.lock().unwrap_or_else(|e| e.into_inner()) = Some(def_registry);
        self.former_slugs.invalidate();
    }

    /// Check new slugs against every `objects.db` and live registration
    /// under `home` too, not only this channel's rows and the shared
    /// definitions.
    pub fn set_slug_home(&self, home: crate::backend::slug_migration::Home) {
        *self.slug_home.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(home));
    }

    pub(super) fn slug_home(&self) -> Option<Arc<crate::backend::slug_migration::Home>> {
        self.slug_home.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Public accessor for the global agent-definition store. `None` when
    /// it couldn't be resolved at startup (CI / unusual envs / in-memory
    /// tests); callers fall back to SQLite.
    pub fn shared_def_registry(&self) -> Option<Arc<DefinitionStore>> {
        self.def_registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Table name for a StoreObj type: `db_<otype>`.
    fn table_name<T: StoreObj>() -> String {
        format!("db_{}", T::get_otype())
    }

    /// Get a single object by OID. Returns `None` if not found.
    pub fn get<T: StoreObj>(&self, oid: &str) -> Result<Option<T>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let table = Self::table_name::<T>();
        let mut stmt =
            conn.prepare(&format!("SELECT version, data FROM {table} WHERE oid = ?1"))?;

        let result = stmt.query_row(params![oid], |row| {
            let version: i64 = row.get(0)?;
            let data: Vec<u8> = row.get(1)?;
            Ok((version, data))
        });

        match result {
            Ok((version, data)) => {
                let mut obj: T = mux_obj_from_json(&self.held.on_read(T::get_otype(), oid, data)?)?;
                obj.set_version(version);
                Ok(Some(obj))
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(StoreError::Sqlite(e)),
        }
    }

    /// Get a single object, returning `StoreError::NotFound` if missing.
    pub fn must_get<T: StoreObj>(&self, oid: &str) -> Result<T, StoreError> {
        self.get::<T>(oid)?.ok_or(StoreError::NotFound)
    }

    /// Get a single object as raw JSON Value by otype and OID.
    /// Used by GetObject/GetObjects to return data without strict struct deserialization.
    pub fn get_raw(&self, otype: &str, oid: &str) -> Result<Option<serde_json::Value>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let table = format!("db_{}", otype);
        let mut stmt =
            conn.prepare(&format!("SELECT version, data FROM {table} WHERE oid = ?1"))?;

        let result = stmt.query_row(params![oid], |row| {
            let version: i64 = row.get(0)?;
            let data: Vec<u8> = row.get(1)?;
            Ok((version, data))
        });

        match result {
            Ok((version, data)) => {
                let mut val: serde_json::Value = serde_json::from_slice(&data)
                    .map_err(|e| StoreError::Json(e))?;
                super::block_env_seal::open_value(otype, oid, &mut val);
                self.held.on_read_value(otype, oid, &mut val);
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("version".to_string(), serde_json::json!(version));
                    obj.insert("otype".to_string(), serde_json::json!(otype));
                }
                Ok(Some(val))
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(StoreError::Sqlite(e)),
        }
    }

    /// Insert a new object. Sets version to 1.
    pub fn insert<T: StoreObj>(&self, obj: &mut T) -> Result<(), StoreError> {
        let _writing = (T::get_otype() == crate::backend::obj::OTYPE_BLOCK).then(crate::backend::vault::write_lock);
        let oid = obj.get_oid().to_string();
        if oid.is_empty() {
            return Err(StoreError::EmptyOID);
        }

        obj.set_version(1);
        let data = mux_obj_to_json(obj)?;

        let conn = self.conn.lock().unwrap();
        let table = Self::table_name::<T>();
        let data = super::person_text::keep(&conn, &self.held, T::get_otype(), &oid, data)?;
        self.held.write_with(T::get_otype(), &oid, data, |data| {
            conn.execute(
                &format!("INSERT INTO {table} (oid, version, data) VALUES (?1, 1, ?2)"),
                params![oid, data],
            )?;
            Ok::<_, StoreError>(())
        })?;
        self.layout_writes.wrote(T::get_otype());

        Ok(())
    }

    /// Update an existing object. Increments version atomically.
    /// Returns the new version number.
    pub fn update<T: StoreObj>(&self, obj: &mut T) -> Result<i64, StoreError> {
        let _writing = (T::get_otype() == crate::backend::obj::OTYPE_BLOCK).then(crate::backend::vault::write_lock);
        let oid = obj.get_oid().to_string();
        if oid.is_empty() {
            return Err(StoreError::EmptyOID);
        }

        let data = mux_obj_to_json(obj)?;

        let conn = self.conn.lock().unwrap();
        let table = Self::table_name::<T>();

        let data = super::person_text::keep(&conn, &self.held, T::get_otype(), &oid, data)?;
        // Optimistic locking: increment version and return new value.
        // Matches Go: `UPDATE ... SET version = version+1 ... RETURNING version`
        let new_version: i64 = self.held.write_with(T::get_otype(), &oid, data, |data| {
            let sql = format!("UPDATE {table} SET data = ?1, version = version + 1 WHERE oid = ?2 RETURNING version");
            Ok::<_, StoreError>(conn.query_row(&sql, params![data, oid], |row| row.get(0))?)
        })?;
        self.layout_writes.wrote(T::get_otype());

        obj.set_version(new_version);
        Ok(new_version)
    }

    /// Update an object using raw JSON (bypasses struct deserialization).
    /// Used by UpdateObject where the frontend sends the full replacement object.
    /// This matches Go's generic map-based UpdateObject behavior.
    pub fn update_raw(&self, otype: &str, oid: &str, value: &serde_json::Value) -> Result<i64, StoreError> {
        let _writing = (otype == crate::backend::obj::OTYPE_BLOCK).then(crate::backend::vault::write_lock);
        if oid.is_empty() {
            return Err(StoreError::EmptyOID);
        }
        // A pane's environment is stored sealed (`block_env_seal`).
        let mut sealed_copy;
        let value = if otype == crate::backend::obj::OTYPE_BLOCK {
            sealed_copy = value.clone();
            // The row is `oid`, whatever the value says: its sealed values are bound to that id, and a typed read opens them with the id in the value.
            if let Some(map) = sealed_copy.as_object_mut() {
                map.insert("oid".to_string(), serde_json::Value::String(oid.to_string()));
            }
            super::block_env_seal::seal_value(otype, oid, &mut sealed_copy);
            &sealed_copy
        } else {
            value
        };
        let data = serde_json::to_vec(value)?;
        let conn = self.conn.lock().unwrap();
        let table = format!("db_{}", otype);
        let data = super::person_text::keep(&conn, &self.held, otype, oid, data)?;
        let new_version: i64 = self.held.write_with(otype, oid, data, |data| {
            let sql = format!("UPDATE {table} SET data = ?1, version = version + 1 WHERE oid = ?2 RETURNING version");
            Ok::<_, StoreError>(conn.query_row(&sql, params![data, oid], |row| row.get(0))?)
        })?;
        self.layout_writes.wrote(otype);
        Ok(new_version)
    }

    /// Delete an object by OID.
    #[allow(dead_code)]
    pub fn delete<T: StoreObj>(&self, oid: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        let table = Self::table_name::<T>();
        conn.execute(
            &format!("DELETE FROM {table} WHERE oid = ?1"),
            params![oid],
        )?;
        self.held.forget(oid);
        self.layout_writes.wrote(T::get_otype());
        Ok(())
    }

    /// Get all objects of a given type.
    pub fn get_all<T: StoreObj>(&self) -> Result<Vec<T>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let table = Self::table_name::<T>();
        let mut stmt = conn.prepare(&format!("SELECT oid, version, data FROM {table}"))?;
        let rows = stmt.query_map([], |row| {
            let oid: String = row.get(0)?;
            let version: i64 = row.get(1)?;
            let data: Vec<u8> = row.get(2)?;
            Ok((oid, version, data))
        })?;

        let mut result = Vec::new();
        for row in rows {
            let (oid, version, data) = row?;
            let mut obj: T = mux_obj_from_json(&self.held.on_read(T::get_otype(), &oid, data)?)?;
            obj.set_version(version);
            result.push(obj);
        }
        Ok(result)
    }

    /// Count objects of a given type.
    #[allow(dead_code)]
    pub fn count<T: StoreObj>(&self) -> Result<i64, StoreError> {
        let conn = self.conn.lock().unwrap();
        let table = Self::table_name::<T>();
        let count: i64 =
            conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                row.get(0)
            })?;
        Ok(count)
    }

    /// Execute multiple operations in a single SQLite transaction.
    /// Acquires the Mutex once, wraps all operations in BEGIN/COMMIT.
    /// On error, rolls back and returns the error.
    ///
    /// This is the key performance primitive — reduces N lock acquisitions
    /// and N fsyncs to 1 each.
    ///
    /// The commit waits for the disk, so on a runtime worker the worker's other
    /// tasks are moved off it first. It is still committed when this returns:
    /// what the caller publishes afterwards is already stored.
    pub fn with_tx<F, R>(&self, f: F) -> Result<R, StoreError>
    where
        F: FnOnce(&StoreTx) -> Result<R, StoreError>,
    {
        off_worker(|| {
            let _writing = crate::backend::vault::write_lock();
            let conn = self.conn.lock().unwrap();
            conn.execute_batch("BEGIN")?;
            let held = self.held.snapshot();
            let tx = StoreTx { conn: &conn, layout_writes: &self.layout_writes, held: &self.held };
            let done = f(&tx).and_then(|result| {
                conn.execute_batch("COMMIT")?;
                Ok(result)
            });
            if done.is_err() {
                // What is held stays with the rows, which are as they were.
                let _ = conn.execute_batch("ROLLBACK");
                self.held.restore(held);
            }
            done
        })
    }

    // ── Migration state (db_migrations — shared store only) ──────────────

    pub fn migration_is_applied(&self, id: &str) -> bool {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT 1 FROM db_migrations WHERE id = ?1",
            [id],
            |_| Ok(true),
        )
        .unwrap_or(false)
    }

    pub fn migration_mark_applied(
        &self,
        id: &str,
        scope: &str,
        duration_ms: u64,
    ) -> Result<(), StoreError> {
        let now = chrono::Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO db_migrations (id, applied_at, duration_ms, scope)
             VALUES (?1, ?2, ?3, ?4)",
            params![id, now, duration_ms as i64, scope],
        )?;
        Ok(())
    }

    pub fn migrations_list_applied(&self) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt =
            conn.prepare("SELECT id FROM db_migrations ORDER BY id")?;
        let ids = stmt
            .query_map([], |row| row.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(ids)
    }
}

/// A borrowed connection handle for use inside [`Store::with_tx`].
/// Provides the same CRUD methods as `Store` but operates on the
/// already-locked connection without additional Mutex acquisition.
pub struct StoreTx<'a> {
    conn: &'a Connection,
    layout_writes: &'a super::user_workspaces::LayoutWrites,
    held: &'a super::private_meta::HeldMeta,
}

impl<'a> StoreTx<'a> {
    fn table_name<T: StoreObj>() -> String {
        format!("db_{}", T::get_otype())
    }

    /// The locked connection, for sibling modules' own tables
    /// (`user_workspaces`), written in the same transaction.
    pub(super) fn raw_conn(&self) -> &Connection {
        self.conn
    }

    pub fn get<T: StoreObj>(&self, oid: &str) -> Result<Option<T>, StoreError> {
        let table = Self::table_name::<T>();
        let mut stmt =
            self.conn.prepare(&format!("SELECT version, data FROM {table} WHERE oid = ?1"))?;

        let result = stmt.query_row(params![oid], |row| {
            let version: i64 = row.get(0)?;
            let data: Vec<u8> = row.get(1)?;
            Ok((version, data))
        });

        match result {
            Ok((version, data)) => {
                let mut obj: T = mux_obj_from_json(&self.held.on_read(T::get_otype(), oid, data)?)?;
                obj.set_version(version);
                Ok(Some(obj))
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(StoreError::Sqlite(e)),
        }
    }

    pub fn must_get<T: StoreObj>(&self, oid: &str) -> Result<T, StoreError> {
        self.get::<T>(oid)?.ok_or(StoreError::NotFound)
    }

    pub fn insert<T: StoreObj>(&self, obj: &mut T) -> Result<(), StoreError> {
        let oid = obj.get_oid().to_string();
        if oid.is_empty() {
            return Err(StoreError::EmptyOID);
        }

        obj.set_version(1);
        let table = Self::table_name::<T>();
        let data = super::person_text::keep(self.conn, self.held, T::get_otype(), &oid, mux_obj_to_json(obj)?)?;
        self.held.write_with(T::get_otype(), &oid, data, |data| {
            self.conn.execute(
                &format!("INSERT INTO {table} (oid, version, data) VALUES (?1, 1, ?2)"),
                params![oid, data],
            )?;
            Ok::<_, StoreError>(())
        })?;
        self.layout_writes.wrote(T::get_otype());

        Ok(())
    }

    pub fn update<T: StoreObj>(&self, obj: &mut T) -> Result<i64, StoreError> {
        let oid = obj.get_oid().to_string();
        if oid.is_empty() {
            return Err(StoreError::EmptyOID);
        }
        let data = super::person_text::keep(self.conn, self.held, T::get_otype(), &oid, mux_obj_to_json(obj)?)?;
        self.write_update(obj, &oid, data)
    }

    /// [`Self::update`] for the person's window's and srv's own writes of `person_text::KEYS`: the block is
    /// stored as given.
    pub fn update_person_text(&self, block: &mut crate::backend::obj::Block) -> Result<i64, StoreError> {
        let oid = block.oid.clone();
        if oid.is_empty() {
            return Err(StoreError::EmptyOID);
        }
        let data = mux_obj_to_json(block)?;
        self.write_update(block, &oid, data)
    }

    fn write_update<T: StoreObj>(&self, obj: &mut T, oid: &str, data: Vec<u8>) -> Result<i64, StoreError> {
        let table = Self::table_name::<T>();
        let new_version: i64 = self.held.write_with(T::get_otype(), oid, data, |data| {
            let sql = format!("UPDATE {table} SET data = ?1, version = version + 1 WHERE oid = ?2 RETURNING version");
            Ok::<_, StoreError>(self.conn.query_row(&sql, params![data, oid], |row| row.get(0))?)
        })?;
        self.layout_writes.wrote(T::get_otype());

        obj.set_version(new_version);
        Ok(new_version)
    }

    pub fn get_all<T: StoreObj>(&self) -> Result<Vec<T>, StoreError> {
        let table = Self::table_name::<T>();
        let mut stmt = self.conn.prepare(&format!("SELECT oid, version, data FROM {table}"))?;
        let rows = stmt.query_map([], |row| {
            let oid: String = row.get(0)?;
            let version: i64 = row.get(1)?;
            let data: Vec<u8> = row.get(2)?;
            Ok((oid, version, data))
        })?;

        let mut result = Vec::new();
        for row in rows {
            let (oid, version, data) = row?;
            let mut obj: T = mux_obj_from_json(&self.held.on_read(T::get_otype(), &oid, data)?)?;
            obj.set_version(version);
            result.push(obj);
        }
        Ok(result)
    }

    #[allow(dead_code)]
    pub fn delete<T: StoreObj>(&self, oid: &str) -> Result<(), StoreError> {
        let table = Self::table_name::<T>();
        self.conn.execute(
            &format!("DELETE FROM {table} WHERE oid = ?1"),
            params![oid],
        )?;
        self.held.forget(oid);
        self.layout_writes.wrote(T::get_otype());
        Ok(())
    }
}

// Re-exports so existing `storage::store::*` imports keep working.
pub use super::agents::{derive_slug, AgentDefinition, AgentInstance, InstanceStatus};
pub use super::bundles::Bundle;
pub use super::content::AgentContent;
pub use super::skills::AgentSkill;

// Identity system types.
pub use super::identities::{AgentIdentityLink, IdentityAccount, SecretRef};




// ====================================================================
// Tests
// ====================================================================

#[cfg(test)]
mod tests;

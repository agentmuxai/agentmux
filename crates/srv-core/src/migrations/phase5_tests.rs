// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! SPEC_MIGRATION_SYSTEM_HARDENING_2026_08_03.md Phase 5 — the framework-level
//! regression tests the spec lists, run against the REAL registry (not fakes)
//! in a throwaway `~/.agentmux`:
//!
//! 1. the incident itself — a stale consolidate marker beside an empty target
//!    table — as a permanent regression test at the runner level (Phase 0a's
//!    acceptance, promoted);
//! 2. a crash between a migration's effect and its `db_migrations` mark, and
//!    the next boot resuming without duplicating anything — the claim
//!    `agents_consolidate.rs` makes in a comment, turned into a test;
//! 3. an upgrade that skips many versions — only the first six recorded —
//!    applying every later migration once, in registry order.
//!
//! (The concurrent-boot item shipped with Phase 3 in `runner::lock_tests`.)
//!
//! Every test here sets `AGENTMUX_HOME_OVERRIDE` so the env-resolved paths
//! the migrations use (`resolve_shared_registry_dir` and friends) land inside
//! the temp home, and so takes the crate-wide `ISOLATED_AUTH_ENV_LOCK` — the
//! same discipline `registry::paths`' and `runner`'s own env tests follow.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;
use std::time::Duration;

use rusqlite::{params, Connection};

use crate::backend::storage::store::Store;
use crate::test_support::ISOLATED_AUTH_ENV_LOCK as ENV_LOCK;

use super::runner::{
    apply_pending, read_applied_ids, run_migrate_command, verify_applied, AppliedIds, ApplyProgress, MigrationLock, HOLDS_THE_LOCKS,
    MIGRATION_LOCK_FILE,
};
use super::{Migration, MigrationContext, MigrationScope, VerifyOutcome, REGISTRY};

const CONSOLIDATE_ID: &str = "0007_agents_consolidate";
const CONSOLIDATE_FLAG: &str = "migration_agents_consolidate_v1.flag";

/// A throwaway `~/.agentmux`. Holds the env lock for its lifetime, so tests
/// in this module (and every other env-mutating test in the crate) serialise.
struct TempHome {
    dir: tempfile::TempDir,
    _guard: MutexGuard<'static, ()>,
}

fn clear_env() {
    for var in [
        "AGENTMUX_HOME_OVERRIDE",
        "AGENTMUX_DATA_DIR",
        "AGENTMUX_SHARED_DIR",
        "AGENTMUX_INSTANCE_DIR",
        "AGENTMUX_CHANNEL",
    ] {
        std::env::remove_var(var);
    }
}

impl TempHome {
    fn new() -> Self {
        let guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_env();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", dir.path());
        std::fs::create_dir_all(dir.path().join("shared")).unwrap();
        std::fs::create_dir_all(dir.path().join("data").join("db")).unwrap();
        Self { dir, _guard: guard }
    }

    fn home(&self) -> &Path {
        self.dir.path()
    }
    fn shared_store(&self) -> PathBuf {
        self.home().join("shared").join("store.db")
    }
    fn data_dir(&self) -> PathBuf {
        self.home().join("data")
    }
    fn channel_store(&self) -> PathBuf {
        self.data_dir().join("db").join("objects.db")
    }
    fn ctx(&self) -> MigrationContext {
        MigrationContext {
            home: self.home().to_path_buf(),
            data_dir: self.data_dir(),
            shared_store_path: self.shared_store(),
            channel_store_path: self.channel_store(),
        }
    }

    /// Marks this home as a real prior-usage install (`<home>/agents/` exists).
    fn mark_as_existing_install(&self) {
        std::fs::create_dir_all(self.home().join("agents")).unwrap();
    }

    fn apply_all(&self, progress: Option<&ApplyProgress<'_>>) -> super::runner::ApplyOutcome {
        apply_pending(REGISTRY, self.home(), &self.shared_store(), &self.data_dir(), progress)
            .expect("apply_pending against the real registry")
    }

    fn applied(&self, scope: MigrationScope) -> Vec<String> {
        let path = match scope {
            MigrationScope::Global => self.shared_store(),
            MigrationScope::Channel => self.channel_store(),
        };
        let mut ids: Vec<String> = read_applied_ids(&path).expect("readable tracking state").into_iter().collect();
        ids.sort();
        ids
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        clear_env();
    }
}

impl TempHome {
    /// The `CLAUDE_CONFIG_DIR` every fixture agent runs under — inside the
    /// temp home, so `m0024_native_memory_backfill_from_fs` (which reads
    /// each agent's memory directory off disk during the full-registry
    /// tests) resolves to `<temp>/shared/providers/claude/...` and never to
    /// the developer's real `~/.agentmux/shared/providers/claude`. That
    /// resolver (`memory_dir_for_cwd`) falls back to the REAL home when an
    /// agent has no `CLAUDE_CONFIG_DIR` and to `~/.agentmux/agents/<name>`
    /// when its working directory is blank, so both are set explicitly
    /// (codex P2 on #3066).
    fn claude_config_dir(&self) -> PathBuf {
        self.home().join("shared").join("providers").join("claude")
    }

    /// A fixture agent's working directory — also inside the temp home.
    fn agent_working_dir(&self, id: &str) -> PathBuf {
        self.home().join("agents").join(id)
    }

    /// Where Claude Code keeps the memory files for `agent_working_dir(id)`
    /// under `claude_config_dir()` — the same sanitisation
    /// `memory_dir_for_cwd` applies (every non-alphanumeric byte → `-`).
    fn agent_memory_dir(&self, id: &str) -> PathBuf {
        let folder: String = self
            .agent_working_dir(id)
            .to_string_lossy()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        self.claude_config_dir().join("projects").join(folder).join("memory")
    }

    /// A legacy `db_agent_definitions` row — the pre-consolidation shape
    /// `0007` exists to fold into `db_agents` — plus the `env` content row
    /// that pins its `CLAUDE_CONFIG_DIR` inside this temp home. Same
    /// definition columns the consolidate module's own tests insert.
    fn insert_legacy_definition(&self, id: &str, name: &str) {
        // `Store::open` lays down the schema (including the legacy tables it
        // still adopts); the rows go in through SQL because no live API
        // writes that table any more.
        let channel_store = self.channel_store();
        drop(Store::open(&channel_store).expect("create channel store"));
        let conn = Connection::open(&channel_store).unwrap();
        // `db_agent_definitions` is gone from the base schema entirely as of
        // v32 (`OBJECT_SCHEMA_VERSION`'s v32 doc comment) — this fixture is
        // deliberately pre-0007/pre-consolidation, so it stands the legacy
        // table up by hand rather than relying on `Store::open` for it.
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS db_agent_definitions (
                id TEXT PRIMARY KEY, slug TEXT NOT NULL DEFAULT '', name TEXT NOT NULL DEFAULT '',
                icon TEXT NOT NULL DEFAULT '', provider TEXT NOT NULL DEFAULT '', description TEXT NOT NULL DEFAULT '',
                working_directory TEXT NOT NULL DEFAULT '', shell TEXT NOT NULL DEFAULT '',
                provider_flags TEXT NOT NULL DEFAULT '', auto_start INTEGER NOT NULL DEFAULT 0,
                restart_on_crash INTEGER NOT NULL DEFAULT 0, idle_timeout_minutes INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL DEFAULT 0, agent_type TEXT NOT NULL DEFAULT '',
                environment TEXT NOT NULL DEFAULT '', agent_bus_id TEXT NOT NULL DEFAULT '',
                is_seeded INTEGER NOT NULL DEFAULT 0, accounts TEXT NOT NULL DEFAULT '',
                parent_id TEXT NOT NULL DEFAULT '', branch_label TEXT NOT NULL DEFAULT '',
                updated_at INTEGER NOT NULL DEFAULT 0, user_hidden INTEGER NOT NULL DEFAULT 0
             );",
        )
        .unwrap();
        let working_directory = self.agent_working_dir(id).to_string_lossy().into_owned();
        conn.execute(
            "INSERT INTO db_agent_definitions
                (id, slug, name, icon, provider, description, working_directory, shell,
                 provider_flags, auto_start, restart_on_crash, idle_timeout_minutes,
                 created_at, agent_type, environment, agent_bus_id, is_seeded, accounts,
                 parent_id, branch_label, updated_at)
             VALUES (?1, ?1, ?2, '✦', 'claude', 'desc', ?3, 'bash',
                     '', 0, 0, 0,
                     1000, 'standalone', '', '', 1, '',
                     '', '', 1000)",
            params![id, name, working_directory],
        )
        .unwrap();
        // `db_agent_content`'s agent_id FK targets db_agents as of Phase 3c —
        // but this fixture is deliberately pre-0007 in every respect,
        // `db_agents` is meant to start genuinely empty for several of these
        // tests, and 0007 (not this helper) is what's supposed to create the
        // mirror. FK checks off for just this insert, matching the same
        // pre-existing-inconsistency workaround
        // `m0028_agent_child_tables_repoint_fk`'s own tests use.
        conn.execute_batch("PRAGMA foreign_keys=OFF;").unwrap();
        conn.execute(
            "INSERT INTO db_agent_content (agent_id, content_type, content, updated_at) VALUES (?1, 'env', ?2, 1000)",
            params![id, format!("CLAUDE_CONFIG_DIR={}\n", self.claude_config_dir().display())],
        )
        .unwrap();
        conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
    }
}

fn count(channel_store: &Path, table: &str) -> i64 {
    let conn = Connection::open(channel_store).unwrap();
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).unwrap()
}

fn registry_ids() -> Vec<&'static str> {
    REGISTRY.iter().map(|m| m.id()).collect()
}

fn scope_of(id: &str) -> MigrationScope {
    REGISTRY.iter().find(|m| m.id() == id).map(|m| m.scope()).expect("registered id")
}

// ── 1. The incident: stale marker, empty target ───────────────────────────────

#[test]
fn a_stale_consolidate_marker_beside_an_empty_target_does_not_stop_the_boot_backfilling() {
    // The shape behind the whole hardening spec (§1, F1/F2): a rebuilt or
    // restored objects.db sitting next to a flag file that says "done". The
    // flag alone must never count as proof: the backfill runs, because the
    // target is empty.
    let home = TempHome::new();
    home.mark_as_existing_install();
    home.insert_legacy_definition("tpl-1", "Coder");
    home.insert_legacy_definition("tpl-2", "Reviewer");
    std::fs::write(home.data_dir().join(CONSOLIDATE_FLAG), b"phase3a").unwrap();
    assert_eq!(count(&home.channel_store(), "db_agents"), 0, "the target must start empty");
    assert!(
        !home.applied(MigrationScope::Channel).contains(&CONSOLIDATE_ID.to_string()),
        "a stale marker is not a recorded migration"
    );

    // The real boot: the runner sees 0007 pending and does the work.
    let outcome = home.apply_all(None);
    assert!(outcome.applied > 0);
    assert_eq!(count(&home.channel_store(), "db_agents"), 2, "the backfill actually ran");
    assert!(home.applied(MigrationScope::Channel).contains(&CONSOLIDATE_ID.to_string()));

    // And the doctor agrees: recorded applied AND the effect is there.
    let applied = AppliedIds {
        global: read_applied_ids(&home.shared_store()),
        channel: read_applied_ids(&home.channel_store()),
    };
    let record = verify_applied(REGISTRY, &home.ctx(), &applied)
        .into_iter()
        .find(|r| r.id == CONSOLIDATE_ID)
        .expect("0007 is verified once applied");
    match record.outcome {
        VerifyOutcome::Ok(detail) => assert!(detail.contains("db_agents=2"), "{detail}"),
        other => panic!("expected Ok, got {other:?}"),
    }
}

#[test]
fn a_stale_zones_flag_beside_unmigrated_block_snapshots_does_not_stop_the_boot_migrating() {
    // Hardening Phase 2: the same incident shape as 0007's, for 0002. A
    // data dir whose `migration_agent_zones_v1.flag` says done while an
    // agent block still holds a snapshot its agent's `:current` zone never
    // received. The boot must migrate.
    use crate::backend::agent_session::{agent_current_zone, MIGRATION_MARKER_V1};
    use crate::backend::obj::{Block, MetaMapType};
    use crate::backend::storage::filestore::{FileMeta, FileOpts, FileStore};

    let home = TempHome::new();
    home.mark_as_existing_install();
    let mstore = Store::open(&home.channel_store()).unwrap();
    let filestore_path = home.data_dir().join("db").join("filestore.db");
    let filestore = FileStore::open(&filestore_path).unwrap();
    let mut meta = MetaMapType::new();
    meta.insert("view".to_string(), serde_json::json!("agent"));
    meta.insert("agentId".to_string(), serde_json::json!("def-stale"));
    let mut block = Block {
        oid: "block-stale".to_string(),
        parentoref: String::new(),
        version: 1,
        runtimeopts: None,
        stickers: None,
        meta,
        subblockids: None,
    };
    mstore.insert(&mut block).unwrap();
    filestore.make_file("block-stale", "output.state.json", FileMeta::default(), FileOpts::default()).unwrap();
    filestore.write_file("block-stale", "output.state.json", br#"{"nodes":[{"type":"user_message","message":"orphaned"}]}"#).unwrap();
    drop((mstore, filestore));
    std::fs::write(home.data_dir().join(MIGRATION_MARKER_V1), b"v1\n").unwrap();

    assert!(
        !home.applied(MigrationScope::Channel).contains(&"0002_block_zones_v1".to_string()),
        "a stale zones flag is not a recorded migration"
    );

    home.apply_all(None);
    assert!(home.applied(MigrationScope::Channel).contains(&"0002_block_zones_v1".to_string()));
    let filestore = FileStore::open(&filestore_path).unwrap();
    let current = filestore.read_file(&agent_current_zone("def-stale"), "output.state.json").unwrap();
    assert!(current.is_some_and(|b| String::from_utf8_lossy(&b).contains("orphaned")), "the boot migrated the orphaned snapshot");
}

// ── 2. Crash between effect and mark ──────────────────────────────────────────

#[test]
fn a_crash_between_a_migrations_effect_and_its_mark_resumes_without_duplicating_rows() {
    // agents_consolidate.rs claims (in a comment) that losing the
    // `db_migrations` row after the backfill committed is safe: the next
    // boot re-runs 0007, its content-checked marker short-circuits, and
    // nothing is written twice. This is that claim as a test.
    let home = TempHome::new();
    home.mark_as_existing_install();
    home.insert_legacy_definition("tpl-1", "Coder");
    home.insert_legacy_definition("tpl-2", "Reviewer");

    // A memory file where the fixture's CLAUDE_CONFIG_DIR says it should be.
    // Migrations no longer import it: m0024's filesystem backfill runs at
    // startup, after the identity stores attach
    // (SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md phase M1), so the boot
    // below must leave it unversioned.
    let memory_dir = home.agent_memory_dir("tpl-1");
    std::fs::create_dir_all(&memory_dir).unwrap();
    std::fs::write(memory_dir.join("note.md"), "# remembered\n").unwrap();

    let first = home.apply_all(None);
    assert_eq!(first.skipped, 0);
    assert_eq!(count(&home.channel_store(), "db_agents"), 2);
    assert!(home.data_dir().join(CONSOLIDATE_FLAG).exists(), "0007 wrote its own marker");
    let imported = Store::open_shared(&home.shared_store())
        .unwrap()
        .agent_native_memory_version_latest("tpl-1", "note.md")
        .unwrap();
    assert!(imported.is_none(), "migrations no longer read memory files from disk");

    // Simulate the crash in the window the spec names — AFTER the backfill
    // transaction committed, BEFORE the marker was written (and so before
    // the runner could record the row either). The data is there; nothing
    // says so. `agents_consolidate.rs` documents this as "next start retries
    // from scratch" — which is only safe if a from-scratch retry over
    // already-consolidated rows writes nothing twice (codex P2 on #3066:
    // deleting only the tracking row would have left the marker to
    // short-circuit the re-run and proved nothing about that).
    //
    // This simulation runs later than the crash it's modeling actually
    // could: `first` above already ran the REAL, full registry to
    // completion, including `m0029_drop_legacy_agent_tables` — which is
    // registered after `0007` and physically drops
    // `db_agent_definitions`/`db_agent_instances` once nothing needs them
    // any more (agent-concept consolidation Phase 3e,
    // `SPEC_AGENT_ARCHITECTURE_2026_05_27.md`). A REAL crash between 0007's
    // commit and its marker write happens mid-pass, before the pass ever
    // reaches 0029 — so on the real next boot, 0007 retries while its
    // source tables still exist, same as the assertions below used to
    // assume unconditionally. Forcing the retry here, AFTER 0029 has
    // already run, tests the harder edge of the same claim: even with the
    // source gone, the retry must still not duplicate `db_agents` rows —
    // it just can't rewrite a marker for a backfill that no longer has
    // anything left to read.
    std::fs::remove_file(home.data_dir().join(CONSOLIDATE_FLAG)).unwrap();
    Connection::open(home.channel_store())
        .unwrap()
        .execute("DELETE FROM db_migrations WHERE id = ?1", [CONSOLIDATE_ID])
        .unwrap();
    assert!(!home.applied(MigrationScope::Channel).contains(&CONSOLIDATE_ID.to_string()));

    let second = home.apply_all(None);
    assert_eq!(second.applied, 1, "exactly the unmarked migration re-runs");
    assert_eq!(second.skipped, REGISTRY.len() - 1);
    assert_eq!(count(&home.channel_store(), "db_agents"), 2, "a from-scratch retry must not duplicate rows");
    // NOT re-written: db_agent_definitions is gone (dropped by 0029 during
    // `first`), so `run_consolidate_migration` correctly finds nothing to
    // consolidate and returns before ever reaching the marker-write step —
    // the same "no source table" tolerance that lets 0007 run harmlessly
    // on a channel that never had the legacy tables at all (see
    // `agents_consolidate::consolidate_looks_incomplete`'s doc comment).
    assert!(!home.data_dir().join(CONSOLIDATE_FLAG).exists(), "nothing left to consolidate — the marker stays absent, not stale");
    assert!(home.applied(MigrationScope::Channel).contains(&CONSOLIDATE_ID.to_string()), "0007 is still marked applied — up() returning Ok(()) with nothing to do is success, same as every other migration's exists()-guard no-op");

    // Third boot: nothing to do.
    assert_eq!(home.apply_all(None).applied, 0);
}

#[test]
fn losing_only_the_tracking_row_after_the_marker_is_written_short_circuits_on_the_next_boot() {
    // The narrower window: marker on disk, tracking row lost (a crash between
    // the marker write and `migration_mark_applied`). The content-checked
    // marker short-circuits the re-run (`already_done`), so this is the cheap
    // path — kept as its own test so a regression in either window is named.
    let home = TempHome::new();
    home.mark_as_existing_install();
    home.insert_legacy_definition("tpl-1", "Coder");
    home.apply_all(None);
    assert_eq!(count(&home.channel_store(), "db_agents"), 1);

    Connection::open(home.channel_store())
        .unwrap()
        .execute("DELETE FROM db_migrations WHERE id = ?1", [CONSOLIDATE_ID])
        .unwrap();

    let second = home.apply_all(None);
    assert_eq!(second.applied, 1);
    assert_eq!(count(&home.channel_store(), "db_agents"), 1);
    assert!(home.applied(MigrationScope::Channel).contains(&CONSOLIDATE_ID.to_string()));
}

// ── 3. Upgrade skipping many versions ─────────────────────────────────────────

#[test]
fn an_upgrade_that_skips_many_versions_applies_every_later_migration_once_in_registry_order() {
    // A `db_migrations` that stops after the sixth registered migration — an
    // install last run on a build from before the seventh existed — must get
    // the seventh through the end of the registry, each exactly once, in order.
    let home = TempHome::new();
    home.mark_as_existing_install();
    let shared = Store::open_shared(&home.shared_store()).unwrap();
    let channel = Store::open(&home.channel_store()).unwrap();
    let ids = registry_ids();
    let (already, expected): (Vec<&str>, Vec<&str>) = (ids[..6].to_vec(), ids[6..].to_vec());
    for id in &already {
        match scope_of(id) {
            MigrationScope::Global => shared.migration_mark_applied(id, "global", 0).unwrap(),
            MigrationScope::Channel => channel.migration_mark_applied(id, "channel", 0).unwrap(),
        };
    }
    drop((shared, channel));

    let order = RefCell::new(Vec::<String>::new());
    let progress = ApplyProgress {
        on_start: &|_, _| {},
        on_done: &|id, _| order.borrow_mut().push(id.to_string()),
    };
    let outcome = home.apply_all(Some(&progress));

    assert_eq!(outcome.applied, expected.len());
    assert_eq!(outcome.skipped, already.len());
    assert_eq!(order.borrow().iter().map(String::as_str).collect::<Vec<_>>(), expected, "registry order, no gaps");

    // Every id is now recorded in its own scope's store, and a further boot
    // is a no-op.
    for id in &ids {
        assert!(home.applied(scope_of(id)).contains(&id.to_string()), "{id} recorded");
    }
    assert_eq!(home.apply_all(None).applied, 0);
}

/// `migrate --prepare` end to end: a new version with no data of its own
/// starts from the newest older version's databases, has every migration
/// applied, and its backup holds the shared store but not `objects.db`
/// (the older version's folder already is that copy).
#[test]
fn prepare_copies_the_previous_version_forward_migrates_and_backs_up_once() {
    let home = TempHome::new();
    home.mark_as_existing_install();
    let versions = home.home().join("channels").join("stable").join("versions");
    let old_db = versions.join("0.1.0").join("data").join("db");
    std::fs::create_dir_all(&old_db).unwrap();
    drop(Store::open(&old_db.join("objects.db")).unwrap());
    Connection::open(old_db.join("objects.db"))
        .unwrap()
        .execute_batch("CREATE TABLE prepare_marker (v TEXT); INSERT INTO prepare_marker VALUES ('from 0.1.0');")
        .unwrap();
    let data_dir = versions.join("0.2.0").join("data");
    // An existing install's shared store, which the backup must cover (it is
    // taken before anything opens, so a store that doesn't exist yet has no copy).
    drop(Store::open_shared(&home.shared_store()).unwrap());

    let code = super::prepare::run_for_version(&data_dir, home.home(), &home.shared_store(), "0.2.0");
    assert_eq!(code, 0);

    let new_objects = data_dir.join("db").join("objects.db");
    let marker: String = Connection::open(&new_objects)
        .unwrap()
        .query_row("SELECT v FROM prepare_marker", [], |r| r.get(0))
        .unwrap();
    assert_eq!(marker, "from 0.1.0", "the previous version's data was carried forward");

    let channel = read_applied_ids(&new_objects).unwrap();
    let shared = read_applied_ids(&home.shared_store()).unwrap();
    for m in REGISTRY.iter() {
        let applied = match m.scope() {
            MigrationScope::Global => &shared,
            MigrationScope::Channel => &channel,
        };
        assert!(applied.contains(&m.id().to_string()), "{} applied by prepare", m.id());
    }

    let backups = home.home().join("shared").join("backups");
    let backup = std::fs::read_dir(&backups).unwrap().next().unwrap().unwrap().path();
    assert!(backup.join("store.db").exists());
    assert!(!backup.join("objects.db").exists(), "no second copy of the carried-forward objects.db");
}

/// The update works and the new version runs, but the person goes back at once and works in the older one before taking the
/// same update again.
#[test]
fn a_desktop_update_undone_at_once_and_taken_again_starts_from_the_work_done_since() {
    let home = TempHome::new();
    home.mark_as_existing_install();
    let channel = home.home().join("channels").join("stable");
    let data_dir = channel.join("versions").join("0.2.0").join("data");
    // What a start does with the record and the marks (`upgrade_notice::init`).
    let started = |version: &str, at_ms: i64| {
        crate::backend::upgrade_notice::observe_start(&channel, version, at_ms);
        super::carry_started::mark_started(&channel.join("versions").join(version).join("data"));
    };
    let old_db = channel.join("versions").join("0.1.0").join("data").join("db");
    std::fs::create_dir_all(&old_db).unwrap();
    drop(Store::open(&old_db.join("objects.db")).unwrap());
    let old = Connection::open(old_db.join("objects.db")).unwrap();
    old.execute_batch("CREATE TABLE work (v TEXT); INSERT INTO work VALUES ('before the update');").unwrap();
    drop(Store::open_shared(&home.shared_store()).unwrap());
    let update = || super::prepare::run_for_version(&data_dir, home.home(), &home.shared_store(), "0.2.0");

    started("0.1.0", 0);
    assert_eq!(update(), 0);
    let now = agentmux_common::time::now_ms();
    started("0.2.0", now);

    started("0.1.0", now + 60_000);
    old.execute("UPDATE work SET v = 'a week of work since'", []).unwrap();
    assert_eq!(update(), 0);

    let work: String = Connection::open(data_dir.join("db").join("objects.db")).unwrap().query_row("SELECT v FROM work", [], |r| r.get(0)).unwrap();
    assert_eq!(work, "a week of work since", "0.2.0 opened what it held on the day of the first update");
}

/// A previous version whose data can't be copied is a failure, not a fresh
/// start: the new version must not come up without the user's data.
#[test]
fn prepare_fails_when_the_previous_versions_data_cannot_be_copied() {
    let home = TempHome::new();
    home.mark_as_existing_install();
    let versions = home.home().join("channels").join("stable").join("versions");
    let old_db = versions.join("0.1.0").join("data").join("db");
    std::fs::create_dir_all(&old_db).unwrap();
    std::fs::write(old_db.join("objects.db"), b"not a database").unwrap();
    let data_dir = versions.join("0.2.0").join("data");

    let code = super::prepare::run_for_version(&data_dir, home.home(), &home.shared_store(), "0.2.0");
    assert_eq!(code, 1);
    assert!(!data_dir.join("db").join("objects.db").exists(), "no fresh objects.db in place of the user's data");
}

/// Both migration locks of a home, held as another runner would, while this thread must not ask for one.
struct HeldLocks {
    paths: [PathBuf; 2],
    _held: [MigrationLock; 2],
}

impl HeldLocks {
    fn of(h: &TempHome) -> Self {
        let paths = [h.shared_store(), h.channel_store()].map(|store| store.with_file_name(MIGRATION_LOCK_FILE));
        let held = paths.each_ref().map(|p| MigrationLock::acquire(p, Duration::ZERO).expect("nobody else holds it"));
        HOLDS_THE_LOCKS.set(true);
        Self { paths, _held: held }
    }
}

impl Drop for HeldLocks {
    fn drop(&mut self) {
        HOLDS_THE_LOCKS.set(false);
    }
}

/// `--list` and `--dry-run` are for looking while another process migrates, so the whole command must end while that process
/// still holds both locks. No clock: how long opening the stores takes says nothing about the locks.
#[test]
fn the_previews_end_while_another_runner_holds_both_migration_locks() {
    let h = TempHome::new();
    let locks = HeldLocks::of(&h);
    for (dry_run, list) in [(false, true), (true, false)] {
        assert_eq!(run_migrate_command(&h.data_dir(), dry_run, list, false, false), 0, "dry_run {dry_run}, list {list}");
    }
    assert!(h.shared_store().exists() && h.channel_store().exists(), "it looked at this home's stores");
    assert!(h.applied(MigrationScope::Global).is_empty() && h.applied(MigrationScope::Channel).is_empty(), "and applied nothing");
    HOLDS_THE_LOCKS.set(false);
    for path in &locks.paths {
        assert!(MigrationLock::acquire(path, Duration::ZERO).is_err(), "{} was held to the end", path.display());
    }
}

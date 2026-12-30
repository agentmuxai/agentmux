// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Split out of the single-file bootstrap module unchanged (SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md §4.3).

use super::*;
use super::store_attach::*;
use super::store_boot::*;

/// `AGENTMUX_CONFIG_HOME` for a process that has only the launcher's `AGENTMUX_CONFIG_DIR`; `None` when it is set already,
/// or there is nothing to set it from.
fn config_home_to_export(home: Option<std::ffi::OsString>, dir: Option<std::ffi::OsString>) -> Option<std::ffi::OsString> {
    let set = |v: Option<std::ffi::OsString>| v.filter(|s| !s.is_empty());
    if set(home).is_some() { None } else { set(dir) }
}

/// Step 2: Parse CLI args and build config. Dispatches the `migrate`
/// subcommand (and exits) before touching AUTH_KEY-gated config.
pub fn load_config() -> config::Config {
    let args = CliArgs::parse();

    // Dispatch migrate subcommand before loading config (no AUTH_KEY needed).
    if let Some(config::SrvCommand::Migrate { dry_run, list, verify, prepare }) = &args.command {
        // Same precedence as `Config::from_env_and_args`: the CLI flag, then
        // the canonical `AGENTMUX_DATA_DIR` the launcher exports. Without
        // that fallback a launcher-spawned `migrate --verify` opened a
        // different objects.db than the daemon's and could "verify" the
        // wrong channel and exit 0 (codex P1 on #3058). The retired
        // `AGENTMUX_DATA_HOME` and the bare default stay last for the
        // standalone / pre-unification shapes.
        let data_dir: std::path::PathBuf = args.wavedata
            .clone()
            .or_else(|| std::env::var_os("AGENTMUX_DATA_DIR").filter(|s| !s.is_empty()).map(std::path::PathBuf::from))
            .or_else(|| std::env::var_os("AGENTMUX_DATA_HOME").map(std::path::PathBuf::from))
            .unwrap_or_else(|| std::path::PathBuf::from(base::get_mux_data_dir()));
        let data_dir = migrate_data_dir(data_dir);
        // The migrations look for settings.json by the name the daemon exports later (`prepare_data_dir`).
        if let Some(dir) = config_home_to_export(std::env::var_os("AGENTMUX_CONFIG_HOME"), std::env::var_os("AGENTMUX_CONFIG_DIR")) {
            std::env::set_var("AGENTMUX_CONFIG_HOME", dir);
        }
        let code = migrations::run_migrate_command(&data_dir, *dry_run, *list, *verify, *prepare);
        std::process::exit(code);
    }

    if let Some(config::SrvCommand::MigrateForkSlugs { plan: _, apply, rollback, restore }) = &args.command {
        use crate::backend::rpc_types::ForkSlugMigrationMode as Mode;
        let (mode, journal) = match (apply, rollback, restore) {
            (true, _, _) => (Mode::Apply, None),
            (_, Some(j), _) => (Mode::Rollback, Some(j.as_str())),
            (_, _, Some(j)) => (Mode::Restore, Some(j.as_str())),
            _ => (Mode::Plan, None),
        };
        std::process::exit(crate::backend::slug_migration::run_cli(mode, journal));
    }

    let config = config::Config::from_env_and_args(&args).unwrap_or_else(|e| {
        tracing::error!("Failed to load config: {}", e);
        std::process::exit(1);
    });

    // Make the per-launch auth_key available to the cross-instance agent
    // registry writer. Peers performing an HTTP forward of a missed inject
    // use this to authenticate against the writing instance's sidecar.
    // Must happen after Config::from_env_and_args (which removes
    // AGENTMUX_AUTH_KEY from the process env) but before anything calls
    // `agent_registry::write`.
    crate::backend::reactive::registry::init_local_auth_key(&config.auth_key);

    config
}

/// The data folder `migrate` works on: the one the daemon opens given the same
/// environment. The daemon turns its data folder into `AGENTMUX_DATA_HOME` and
/// opens `base::get_mux_db_dir()`, which resolves through `agentmux_root()`,
/// where `AGENTMUX_HOME_OVERRIDE` comes first, except for a data folder inside
/// it (an isolated instance's version folder, task #3569). Without the same
/// resolution, the launcher's `migrate --prepare` under a home override
/// migrated the version's folder while srv's boot check read `<override>/db`,
/// and srv never started (Korp@niche, after #5252).
fn migrate_data_dir(requested: std::path::PathBuf) -> std::path::PathBuf {
    if !requested.as_os_str().is_empty() {
        std::env::set_var("AGENTMUX_DATA_HOME", &requested);
    }
    base::get_mux_data_dir()
}

/// Output of [`open_stores_and_migrate`] — every store/log handle the rest
/// of bootstrap and `AppState` need.
pub struct Stores {
    pub mstore: Arc<Store>,
    pub filestore: Arc<FileStore>,
    pub global_transcript_store: Option<Arc<FileStore>>,
    pub shared_store: Option<Arc<Store>>,
    pub id_store: Arc<Store>,
    /// Permanently-global identity store (agent→account links, memory
    /// bundles, drone definitions, muxbus/agent M2M credentials, native
    /// memory, cron jobs) — see
    /// `docs/specs/SPEC_IDENTITY_STORE_SPLIT_2026_08_17.md`. Distinct from
    /// `id_store`: lives in the channel's state folder. Falls
    /// back to `mstore` (never `None`) on the same best-effort terms as
    /// `id_store`'s own fallback, so a resolution/open failure degrades to
    /// today's per-channel behavior instead of panicking.
    pub identity_store: Arc<Store>,
    /// Where the Kanban queue, Presence claims, coordination posts and the
    /// Jobs run ledger live: `identity_store`, unless this is a `task dev` build
    /// (or `AGENTMUX_ISOLATED_WORK=1`), which has a `work-store.db` of its own
    /// (`crate::registry::work_store`).
    pub work_store: Arc<Store>,
    /// Where scheduled jobs live: `shared_store` (`None` when it can't be
    /// resolved), or `work_store` in a build that has its own.
    pub cron_store: Option<Arc<Store>>,
    /// `cron_store` is the machine's queue, which every channel reads, not this channel's own jobs.
    pub jobs_are_the_hosts: bool,
    pub saga_log: Arc<crate::sagas::log::SagaLog>,
    pub saga_id_seed: u64,
}

/// Step 4: Initialize backend (matching Go cmd/server/main-server.go:374-590).
/// Sets up the data directory, runs in-process migrations, opens every
/// SQLite-backed store, attaches the shared/global registries, and performs
/// the various one-time startup seed/repair passes.
pub fn open_stores_and_migrate(config: &config::Config, version: &str, build_time: &str) -> Stores {
    base::set_version(version);
    base::set_build_time(build_time);

    prepare_data_dir(config, version);
    let mux_data_dir = base::get_mux_data_dir();
    let db_dir = base::get_mux_db_dir();
    gate_or_prepare_data(&mux_data_dir, &db_dir);

    let mstore_raw = open_objects_db(&db_dir);
    attach_agent_registry(&mstore_raw);
    let backfill_def_ids = attach_definition_store(&mstore_raw);
    reconcile_registries(&mstore_raw);
    let mstore = Arc::new(mstore_raw);
    // Identity M4a: lets spawn sites tell a row-backed block from a row-less
    // one when the environment carries no UID.
    backend::identity_spawn::attach_row_store(mstore.clone());
    let filestore = open_filestore(&db_dir);
    let global_transcript_store = open_global_transcripts();
    let shared_store = open_shared_store();
    let id_store = pick_id_store(&shared_store, &mstore);
    let identity_store = open_identity_store(&mstore);
    // Where the Vault key is kept is noted beside this store from here on (a reset from another secret store is refused).
    crate::backend::vault::key_holder::keep_beside(&identity_store);
    // The Vault lives in the identity store. Attach it before the WAN identity is opened: its instance
    // key is minted on first boot, and a mint with no Vault store attached yet would refuse (leaving WAN
    // signing off until a restart) and make no Vault key on a fresh install.
    crate::backend::storage::signing_key_seal::attach_vault_store(identity_store.clone());
    // Before anything in boot can mint a key: sealed agent data (tokens, environments, signing rows)
    // means no new Vault key is made over it, and the WAN instance mint below consults this flag. A sealed
    // connector secret is sealed data too.
    mstore.note_sealed_agent_data();
    if identity_store.sealed_connector_secret_count() > 0 {
        crate::backend::vault::seal::note_sealed_data();
    }
    attach_wan_identity(&mstore);
    // Identity M1/M4a: the agent tokens are sealed with the Vault key before the index that reads
    // them is built, so no row is left plaintext behind an attached index.
    seal_and_attach_token_index(&mstore, &identity_store);
    // Every key stored for an agent is withheld from transcripts from the start, whether or not its agent launches.
    let withheld_keys = crate::boot_timing::time("withhold_stored_keys", || mstore.withhold_stored_keys());
    tracing::info!(withheld_keys, "withhold: the stored agent keys are registered");
    let (work_store, cron_store, jobs_are_the_hosts) = open_work_store(&identity_store, shared_store.clone(), &db_dir);
    backend::work_store_handle::attach(work_store.clone());
    // Uses of learned skills are counted beside the skills themselves.
    backend::learned_skills::usage::attach_stores(&mstore, &identity_store, &id_store);
    // Which folders a container agent can write is read from the panes here: named before anything asks.
    backend::fs_ops::container_folders::install(&mstore);
    // #3603: memory resolution finds the account an agent is linked to (the
    // directory its spawn runs Claude in) through these, read-only.
    crate::server::native_memory_handlers::attach_identity_stores(
        id_store.clone(),
        identity_store.clone(),
    );
    // Which agents get GitHub tokens from AgentMux Cloud's broker is decided by the accounts here.
    crate::identity::github_tokens::attach_store(id_store.clone());
    // Connector OAuth tokens are sealed in the identity store; move an older account's blob out of the
    // secret store now, before a connector can read one. The fallback store (the per-channel mstore,
    // when the identity store could not be opened) has no connector table: attaching it would fail every
    // connector read with "no such table", so the OS path stays in use there.
    if !Arc::ptr_eq(&identity_store, &mstore) {
        crate::identity::oauth_tokens::attach_store(identity_store.clone());
        let moved = crate::boot_timing::time("migrate_connector_tokens", || {
            crate::identity::oauth_tokens::migrate_legacy_connector_tokens(&id_store, &identity_store)
        });
        if moved > 0 {
            tracing::info!(moved, "identity: connector tokens moved into the sealed store");
        }
    }
    let global_memory_recorder =
        attach_global_memory(&id_store, &global_transcript_store, &backfill_def_ids);
    // A fork made before its mark said where the copied history came from gets that fact, signed (idempotent).
    if let Some(fs) = &global_transcript_store {
        let sealed = crate::boot_timing::time("fork_marks_seal", || backend::agent_session::fork_history::seal_existing_forks(fs, &mstore));
        if sealed > 0 {
            tracing::info!(sealed, "forks: the mark of each now says which runtime its copied history came from");
        }
    }
    redo_after_unlock(&mstore, &identity_store, &global_transcript_store);
    let (saga_log, saga_id_seed) = open_saga_log(&db_dir);
    ensure_initial_data(&mstore);
    recover_and_seed(&mstore, &id_store, &identity_store, &global_memory_recorder);
    install_key_resolvers(&mstore);
    guard_missing_shared_stores(&mstore, &shared_store, &identity_store);
    super::import_test_account::run_if_requested(&identity_store);

    Stores {
        mstore,
        filestore,
        global_transcript_store,
        shared_store,
        id_store,
        identity_store,
        work_store,
        cron_store,
        jobs_are_the_hosts,
        saga_log,
        saga_id_seed,
    }
}

/// What a locked keyring made this start leave undone is done once an unlock has brought the Vault key: the sealing
/// passes, the token index, the keys withheld from transcripts and the forks' marks.
fn redo_after_unlock(mstore: &Arc<Store>, identity_store: &Arc<Store>, transcripts: &Option<Arc<FileStore>>) {
    let (mstore, identity_store, transcripts) = (mstore.clone(), identity_store.clone(), transcripts.clone());
    crate::muxbus::delivery_status::on_vault_key_back(move || {
        seal_and_attach_token_index(&mstore, &identity_store);
        mstore.withhold_stored_keys();
        if let Some(transcripts) = &transcripts {
            backend::agent_session::fork_history::seal_existing_forks(transcripts, &mstore);
        }
    });
}

/// After seeding, before anything can sign in: a shared database that is there and did not open, or a shared folder this srv
/// has given up, whose databases have no path here.
fn guard_missing_shared_stores(mstore: &Arc<Store>, shared_store: &Option<Arc<Store>>, identity_store: &Arc<Store>) {
    guard_stand_in(
        mstore,
        shared_store.is_none() && registry::resolve_shared_store_path().is_some(),
        Arc::ptr_eq(identity_store, mstore) && registry::resolve_identity_store_path().is_some(),
    );
}

/// After a repair of the shared store (`filestore::repair`): put back, from the per-channel copies of
/// it, the conversation of each agent whose zone lost rows. Runs inside the repair, before the store
/// is opened for use.
pub(super) fn restore_repaired_history(fs: &FileStore, zones: &[String]) {
    let Some(home) = registry::resolve_agentmux_home() else { return };
    let stats = crate::backend::transcript_backfill::restore_damaged(&home, fs, zones);
    tracing::info!(?stats, "history repair: conversations put back from the per-channel copies");
}

/// The stores the work queue and scheduled jobs use. Installed and `task
/// package` builds share the host's (the identity store and the shared store,
/// as before); a `task dev` build gets a `work-store.db` of its own, so it never
/// reads or changes the operator's real queue or jobs. If that store can't be
/// opened srv exits, as it does for `objects.db`: falling back to the host's
/// files would be the leak this exists to close.
fn open_work_store(
    identity_store: &Arc<Store>,
    shared_store: Option<Arc<Store>>,
    db_dir: &std::path::Path,
) -> (Arc<Store>, Option<Arc<Store>>, bool) {
    let Some(path) = registry::resolve_isolated_work_store_path(db_dir) else {
        return open_host_work_stores(identity_store, shared_store);
    };
    let opened = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .map_err(|e| e.to_string())
        .and_then(|()| Store::open_identity_store(&path).map_err(|e| e.to_string()));
    let store = Arc::new(opened.unwrap_or_else(|e| {
        tracing::error!(path = %path.display(), "Failed to open the channel's work store: {}", e);
        std::process::exit(1);
    }));
    let reason = if crate::registry::work_store::isolated_work_enabled() {
        crate::registry::work_store::isolated_work_reason().as_str()
    } else {
        "a gateway other than production"
    };
    tracing::info!(path = %path.display(), reason, "work store: attached (channel-scoped)");
    (store.clone(), Some(store), false)
}

/// The work store of a channel that keeps its own user state: the host's queue (the identity store and the shared store
/// under the machine's shared folder), so every channel on the machine works from one board. Opened as a second handle
/// beside the channel's own stores. A channel that owns the shared folder already has them open, and a folder this srv
/// has given up leaves the channel on its own stores. The last value is `Stores::jobs_are_the_hosts`.
fn open_host_work_stores(identity_store: &Arc<Store>, shared_store: Option<Arc<Store>>) -> (Arc<Store>, Option<Arc<Store>>, bool) {
    if !agentmux_common::channel_state_is_own() {
        return (identity_store.clone(), shared_store, true);
    }
    let Some(host) = registry::resolve_host_root() else {
        return (identity_store.clone(), shared_store, false);
    };
    let work = Store::open_identity_store(&host.join("identity-store.db"));
    let jobs = Store::open_shared(&host.join("store.db"));
    match (work, jobs) {
        (Ok(work), Ok(jobs)) => {
            tracing::info!(path = %host.display(), "work store: attached (the host's queue, beside this channel's own state)");
            (Arc::new(work), Some(Arc::new(jobs)), true)
        }
        (work, jobs) => {
            let why = work.err().or(jobs.err()).map(|e| e.to_string()).unwrap_or_default();
            tracing::warn!(path = %host.display(), error = %why, "work store: the host's queue did not open; this channel keeps its own");
            (identity_store.clone(), shared_store, false)
        }
    }
}

/// The copy-forward of the previous version's data before this version's first start: `Ok(true)` when it was copied, `Ok(false)`
/// when there was nothing to copy (a first start, or this version already has data: a fresh start on purpose), and `Err` with the
/// message to stop with when an older version has data and copying it failed.
fn carry_forward_or_stop(db_dir: &std::path::Path, code_version: &str) -> Result<bool, String> {
    match super::carry_forward::try_from_previous_version(db_dir, code_version) {
        Ok(from) => Ok(from.is_some()),
        Err(e) => Err(super::carry_forward::stop_message(&e)),
    }
}

/// [`carry_forward_or_stop`] for the start path: a copy that failed while an older version has data is NOT a fresh start. With no
/// launcher to show a dialog (this path is the headless and hosted one), the person would see an empty workspace while the previous
/// version's folder still holds their data. srv stops, says why, and leaves that folder as it was.
fn carry_forward_or_exit(db_dir: &std::path::Path, code_version: &str) -> bool {
    match carry_forward_or_stop(db_dir, code_version) {
        Ok(carried) => carried,
        Err(message) => {
            tracing::error!("startup: refusing to start: {}", message);
            eprintln!("{}", agentmux_common::srv_stderr::migration_failed_line(&message));
            std::process::exit(1);
        }
    }
}

/// What an unsupervised srv does before opening its stores: copy a previous
/// version's data forward, snapshot, and run pending migrations (the same
/// work `agentmux-srv migrate --prepare` does for the launcher).
pub(super) fn prepare_in_process(mux_data_dir: &std::path::Path, db_dir: &std::path::Path, code_version: &str) {
    // Before the pending-migration count below, which opens the shared store and so runs its schema setup.
    if let Err(e) = migrations::refuse_if_real_home_would_move() {
        tracing::error!("startup: refusing to start: {}", e);
        eprintln!("{}", agentmux_common::srv_stderr::migration_failed_line(&e));
        std::process::exit(1);
    }
    // Pre-migration snapshot (Increment B.2 lean cut from
    // SPEC_DATA_CHANNELS §3.4). Run BEFORE Store::open AND before
    // count_pending_migrations/run_pending_migrations — both open
    // objects.db via Store::open which runs DDL/schema setup, mutating
    // the file. The snapshot must capture the pre-DDL state so it is a
    // valid rollback aid for a buggy forward migration.
    //
    // Failures are logged and ignored — refusing to boot when the
    // snapshot can't be written would be worse than booting without a
    // backup (the safety lock still prevents downgrade corruption).
    let channel = std::env::var("AGENTMUX_CHANNEL").unwrap_or_else(|_| "stable".to_string());
    // Snapshots live in this version's own data directory, `<data>/snapshots/`:
    // `get_mux_data_dir()` answers with the data directory once
    // AGENTMUX_DATA_HOME is set above (#3372). They sit beside the databases
    // they copy, and pruning keeps 5 there. AGENTMUX_HOME_OVERRIDE wins in
    // tests. (Before #3372 they went to `~/.agentmux/snapshots/`; older
    // snapshots stay there.)
    let snapshots_dir = std::env::var_os("AGENTMUX_HOME_OVERRIDE")
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(base::get_mux_data_dir)
        .join("snapshots");
    // A new version's first start begins from the previous version's data,
    // then migrates it like any upgrade (carry_forward.rs). No snapshot after
    // a copy-forward: the previous version's folder is that data, untouched.
    let carried = carry_forward_or_exit(&db_dir, &code_version);
    let snapshot = if carried {
        Ok(None)
    } else {
        maybe_snapshot_pre_migration(&db_dir, &snapshots_dir, &channel, &code_version, OBJECT_SCHEMA_VERSION)
    };
    match snapshot {
        Ok(Some(path)) => tracing::info!(snapshot = %path.display(), "pre-migration snapshot written"),
        Ok(None) => {}
        Err(e) => tracing::warn!("pre-migration snapshot failed (continuing without backup): {}", e),
    }

    // Run in-process migrations AFTER snapshot so the rollback aid captures
    // the pre-DDL state. count_pending_migrations emits AGENTMUXSRV-MIGRATING
    // first so the launcher/sidecar extend their ESTART deadline before the
    // (potentially slow) migration work begins.
    // Strict check, lenient reaction: this runs only when no supervisor
    // prepares data (headless srv, `task dev:standalone`), where the line
    // only sizes the ESTART deadline and the migration batch runs right below
    // anyway, so an unreadable store costs nothing here beyond a less precise
    // hint — `readable_pending()` reproduces exactly the number this call site
    // used before. Under the launcher the same question is the fail-closed
    // boot gate instead (`migrations/gate.rs`, invariant S1b of
    // `SPEC_FAST_STARTUP_UPGRADE_OWNS_MIGRATIONS_AND_UPDATES_2026_09_15.md`).
    let pre_migration_count = match migrations::try_count_pending_migrations(&mux_data_dir) {
        Ok(n) => n,
        Err(e) => {
            let fallback = e.readable_pending();
            // Distinguished because they mean different things to whoever
            // reads the log: one store was readable and the count is
            // partial, versus nothing was readable and the count is a
            // placeholder.
            match &e {
                migrations::PendingCountError::ChannelStoreUnreadable { .. } => tracing::warn!(
                    "startup: channel-scoped migrations could not be counted: {} — sizing the ESTART deadline with {} global",
                    e,
                    fallback
                ),
                _ => tracing::warn!(
                    "startup: no pending-migration count available: {} — sizing the ESTART deadline as if none were pending",
                    e
                ),
            }
            fallback
        }
    };
    if pre_migration_count > 0 {
        eprintln!("{}", agentmux_common::srv_stderr::migrating_line("migrations", pre_migration_count));
    }
    match migrations::run_pending_migrations(&mux_data_dir) {
        Ok(0) => {}
        Ok(n) => tracing::info!(applied = n, "startup: applied pending migrations"),
        Err(e) => {
            // SPEC_MIGRATION_SYSTEM_HARDENING_2026_08_03 Phase 1 (F4): a failed
            // migration is fatal. This used to be a `warn!` and the server
            // booted anyway against a store in an unknown state, which turned
            // any migration bug into a silent one. Note the asymmetry it left:
            // failing to OPEN the store (just below) always exited 1; failing
            // to MIGRATE it did not.
            //
            // The tagged stderr line lets the launcher / CEF host fail fast
            // with the real reason instead of timing out on ESTART 30s later
            // (crates/common/src/srv_stderr.rs). Exit code 1 is what
            // docs/exe-return-codes.md already documented for this case.
            tracing::error!("startup: migration failed — refusing to start: {}", e);
            eprintln!("{}", agentmux_common::srv_stderr::migration_failed_line(&e));
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_upgrades_own_process_gets_the_config_folder_the_daemon_exports() {
        let os = |s: &str| Some(std::ffi::OsString::from(s));
        assert_eq!(config_home_to_export(None, os("/channels/stable/config")), os("/channels/stable/config"));
        assert_eq!(config_home_to_export(os(""), os("/channels/stable/config")), os("/channels/stable/config"));
        assert_eq!(config_home_to_export(os("/mine"), os("/channels/stable/config")), None, "one that is set is kept");
        assert_eq!(config_home_to_export(None, None), None);
        assert_eq!(config_home_to_export(None, os("")), None);
    }

    /// Sets env vars for one test and puts them back after.
    struct EnvRestore(Vec<(&'static str, Option<std::ffi::OsString>)>);
    impl EnvRestore {
        fn set(vars: &[(&'static str, Option<&std::path::Path>)]) -> Self {
            let saved = vars.iter().map(|(k, _)| (*k, std::env::var_os(k))).collect();
            for (k, v) in vars {
                match v {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
            EnvRestore(saved)
        }
    }
    impl Drop for EnvRestore {
        fn drop(&mut self) {
            for (k, v) in &self.0 {
                match v {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
        }
    }

    /// A channel with state of its own says its jobs are the machine's only when it opened the machine's queue: one
    /// that could not is on its own stores, two files like the queue's.
    #[test]
    fn a_channel_that_cannot_open_the_hosts_queue_keeps_its_own_jobs() {
        let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = tempfile::tempdir().unwrap();
        let (state, shared) = (root.path().join("state"), root.path().join("channel-shared"));
        let _env = EnvRestore::set(&[
            ("AGENTMUX_HOME_OVERRIDE", Some(root.path())),
            ("AGENTMUX_STATE_DIR", Some(state.as_path())),
            ("AGENTMUX_SHARED_DIR", Some(shared.as_path())),
        ]);
        let own = Arc::new(Store::open_in_memory().unwrap());
        let own_jobs = Arc::new(Store::open_in_memory().unwrap());

        // A file where the machine's shared folder should be: nothing under it opens.
        std::fs::write(root.path().join("shared"), b"").unwrap();
        let (work, _, hosts) = open_host_work_stores(&own, Some(own_jobs.clone()));
        assert!(!hosts && Arc::ptr_eq(&work, &own), "the channel is on its own stores");

        std::fs::remove_file(root.path().join("shared")).unwrap();
        std::fs::create_dir_all(root.path().join("shared")).unwrap();
        let (work, _, hosts) = open_host_work_stores(&own, Some(own_jobs));
        assert!(hosts && !Arc::ptr_eq(&work, &own), "the machine's queue");
    }

    /// A second AgentMux of another version runs without the shared folder until it is restarted alone. A sign-in saved in its
    /// channel's own store is not in the database the next start opens, so it is refused with the reason, not taken.
    #[test]
    fn an_account_is_not_taken_by_a_srv_that_gave_the_shared_folder_up() {
        let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = tempfile::tempdir().unwrap();
        let _env = EnvRestore::set(&[("AGENTMUX_HOME_OVERRIDE", Some(root.path()))]);
        let refusal = |deferred: bool| {
            let channel = Arc::new(Store::open_in_memory().unwrap());
            registry::shared_guard::FORCE_DEFERRED.with(|f| f.set(deferred));
            // What a start has when neither shared database was opened.
            guard_missing_shared_stores(&channel, &None, &channel);
            registry::shared_guard::FORCE_DEFERRED.with(|f| f.set(false));
            let saved = channel.agent_credential_save("agent", "client", "secret", "https://example.com/token");
            saved.expect_err("the sign-in would be gone at the next start").to_string()
        };
        assert!(refusal(false).contains("could not open your accounts database"), "databases that did not open");
        assert!(refusal(true).contains("another version is using your accounts"), "a folder given up");
    }

    /// `migrate` works on the folder whose `db/` the daemon opens, so the
    /// launcher's `migrate --prepare` prepares what srv's boot check reads.
    #[test]
    fn migrate_works_on_the_daemons_data_folder_with_and_without_a_home_override() {
        let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = tempfile::tempdir().unwrap();
        let version_dir = root.path().join("channels").join("x").join("versions").join("1.0.0").join("data");

        // No override: the folder asked for, as before.
        let _env = EnvRestore::set(&[("AGENTMUX_HOME_OVERRIDE", None), ("AGENTMUX_DATA_HOME", None)]);
        assert_eq!(migrate_data_dir(version_dir.clone()), version_dir);
        assert_eq!(base::get_mux_db_dir(), version_dir.join("db"), "the daemon's db folder");

        // A home override and a version folder inside it (an isolated
        // instance): the versioned layout, as without an override.
        let _env = EnvRestore::set(&[("AGENTMUX_HOME_OVERRIDE", Some(root.path())), ("AGENTMUX_DATA_HOME", None)]);
        assert_eq!(migrate_data_dir(version_dir.clone()), version_dir);
        assert_eq!(base::get_mux_db_dir(), version_dir.join("db"));

        // A folder outside the override isn't the instance's: the override's own, as before.
        let elsewhere = tempfile::tempdir().unwrap();
        let _env = EnvRestore::set(&[("AGENTMUX_HOME_OVERRIDE", Some(root.path())), ("AGENTMUX_DATA_HOME", None)]);
        assert_eq!(migrate_data_dir(elsewhere.path().to_path_buf()), root.path());
        assert_eq!(migrate_data_dir(elsewhere.path().to_path_buf()).join("db"), base::get_mux_db_dir());
    }

    /// Task #3569: under a root override each version gets its own folder and
    /// the next one starts from the previous one's data, so an upgrade's data
    /// can be tested in isolation.
    #[test]
    fn an_isolated_instance_carries_its_data_forward_between_versions() {
        let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = tempfile::tempdir().unwrap();
        let versions = root.path().join("channels").join("x").join("versions");
        let (old, new) = (versions.join("1.0.0").join("data"), versions.join("1.1.0").join("data"));
        std::fs::create_dir_all(old.join("db")).unwrap();
        let conn = rusqlite::Connection::open(old.join("db").join("objects.db")).unwrap();
        conn.execute_batch("CREATE TABLE t(v TEXT); INSERT INTO t VALUES ('from 1.0.0');").unwrap();
        drop(conn);

        let _env = EnvRestore::set(&[("AGENTMUX_HOME_OVERRIDE", Some(root.path())), ("AGENTMUX_DATA_HOME", None)]);
        std::env::set_var("AGENTMUX_DATA_HOME", &new); // what open_stores_and_migrate does with the launcher's folder
        let db_dir = base::get_mux_db_dir();
        assert_eq!(db_dir, new.join("db"), "not <override>/db, which every version would share");
        std::fs::create_dir_all(&db_dir).unwrap();
        let from = super::carry_forward::from_previous_version(&db_dir, "1.1.0").expect("carried from 1.0.0");
        assert!(from.starts_with(&versions.join("1.0.0")), "carried from {from:?}");
        let conn = rusqlite::Connection::open(db_dir.join("objects.db")).unwrap();
        let v: String = conn.query_row("SELECT v FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(v, "from 1.0.0");
    }

    /// A start whose carry-forward fails while an older version has data stops with a message; a first start does not.
    #[test]
    fn a_failed_carry_forward_stops_instead_of_starting_empty() {
        let root = tempfile::tempdir().unwrap();
        let versions = root.path().join("channels").join("x").join("versions");
        let old = versions.join("1.0.0").join("data").join("db");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("objects.db"), b"not a database").unwrap();
        let new = versions.join("1.1.0").join("data").join("db");
        let message = super::carry_forward_or_stop(&new, "1.1.0").expect_err("an older version has data that could not be copied");
        assert!(message.contains("could not be read") && message.contains("untouched"), "{message}");
        assert_eq!(std::fs::read(old.join("objects.db")).unwrap(), b"not a database");
        assert!(!new.join("objects.db").exists(), "no empty database was started in its place");

        let first = root.path().join("channels").join("y").join("versions").join("1.0.0").join("data").join("db");
        assert_eq!(super::carry_forward_or_stop(&first, "1.0.0"), Ok(false), "a first start with no older version starts fresh");
    }
}

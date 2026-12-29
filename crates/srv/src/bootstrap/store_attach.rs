// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The steps of [`open_stores_and_migrate`](super::open_stores_and_migrate) that attach the
//! registries and open each store, one function each, in the order they ran. Moved out of that
//! function without a change in behaviour.

use super::stores::restore_repaired_history;
use super::*;
use crate::backend::memory::global_record::Recorder;
use crate::backend::storage::error::StoreError;

/// How many times a shared database is tried before this start goes on without it.
const OPEN_ATTEMPTS: u32 = 3;
const OPEN_PAUSE: std::time::Duration = std::time::Duration::from_millis(500);
/// How often, and how many times, a start that went on without the identity store tries it again.
const LATER_PAUSE: std::time::Duration = std::time::Duration::from_secs(60);
const LATER_ATTEMPTS: u32 = 10;

/// Tries a shared database again when it does not open: a file another process holds for a moment (a
/// scanner, a sync client, an AgentMux that is closing) must not cost the person their accounts for the
/// whole run. One a newer AgentMux changed will not open however often it is tried.
fn open_retrying<T>(
    db: &str,
    pause: std::time::Duration,
    mut open: impl FnMut() -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    let mut attempt = 1;
    loop {
        let began = std::time::Instant::now();
        match open() {
            Err(e) if attempt < OPEN_ATTEMPTS && !matches!(e, StoreError::SchemaTooNew { .. }) => {
                // It waited for a program that holds the file. The tries of the three shared databases together take
                // longer than a supervisor waits for ESTART.
                if attempt == 1 && began.elapsed() >= std::time::Duration::from_secs(1) {
                    eprintln!("{}", agentmux_common::srv_stderr::migrating_line("waiting-for-a-shared-database", db));
                }
                tracing::warn!(db, attempt, error = %e, "shared database did not open — trying again");
                std::thread::sleep(pause);
                attempt += 1;
            }
            last => return last,
        }
    }
}

/// Attaches the cross-version named-agent registry, and the catch-up pass over its records.
pub(super) fn attach_agent_registry(mstore_raw: &Store) {
    // Attach the cross-version named-agent registry. Falls back to a
    // disabled registry when the shared home can't be resolved (CI,
    // unusual envs); mutations still hit SQLite, just don't mirror.
    // See docs/specs/SPEC_SHARED_AGENT_REGISTRY_2026_05_12.md.
    if let Some(root) = registry::resolve_shared_registry_dir() {
        match crate::boot_timing::time("open_agent_registry", || {
            registry::Registry::open(root.clone())
        }) {
            Ok(reg) => {
                tracing::info!(root = %root.display(), "registry: shared agent registry attached");
                // Best-effort catch-up pass, run every startup: fills
                // session_id for any agent record that still lacks one, e.g.
                // one named after the one-shot migration that once did this
                // ran. Idempotent — skips records that already carry
                // a non-empty session_id. Without this, an agent created
                // after the migration ran would never get a resumable
                // session_id in the registry, so a cross-tab/cross-restart
                // open would silently orphan its conversation (the still-open
                // half of docs/retro/retro-cross-channel-conversation-continuity-regression-2026-06-16.md).
                if let Some(shared_dir) = root.parent().and_then(|p| p.parent()) {
                    let filled = crate::boot_timing::time("registry_session_backfill", || {
                        backend::session_backfill::backfill_session_ids(&reg, shared_dir)
                    });
                    if filled > 0 {
                        tracing::info!(filled, "registry: backfilled session_id for cross-channel resume (startup pass)");
                    }
                }
                mstore_raw.set_registry(Arc::new(reg));
                if let Some(base) = std::env::var_os("AGENTMUX_AGENTS_DIR") {
                    if !base.is_empty() {
                        mstore_raw.set_registry_agents_base(std::path::PathBuf::from(base));
                    }
                }
            }
            Err(e) => tracing::warn!(
                root = %root.display(),
                error = %e,
                "registry: failed to open shared agent registry — SQLite remains authoritative"
            ),
        }
    } else {
        tracing::warn!("registry: could not resolve shared registry dir — mirror disabled");
    }
}

/// Attaches the global agent-definition store and returns the ids of the active user agents, for the
/// transcript backfill.
pub(super) fn attach_definition_store(mstore_raw: &Store) -> Vec<String> {
    // Attach the GLOBAL (cross-channel) agent-definition store. Sibling of the
    // instance registry above — since P0.3b both live under ~/.agentmux/shared/
    // (definitions/ and registry/), so user agents created in one channel are
    // visible in every channel. Best-effort: disabled when the shared dir can't
    // be resolved. See SPEC_CROSS_CHANNEL_AGENT_PERSISTENCE_2026-06-13.md (P0.2/P0.3).
    // Captured for the transcript backfill below (after the global transcript
    // store opens): the user-agent definition ids to seed conversations for.
    let mut backfill_def_ids: Vec<String> = Vec::new();
    if let Some(def_dir) = registry::resolve_shared_definitions_dir() {
        match crate::boot_timing::time("open_definition_store", || {
            registry::DefinitionStore::open(def_dir.clone())
        }) {
            Ok(def_store) => {
                // Capture user-agent ids for the transcript backfill (below).
                backfill_def_ids = crate::boot_timing::time("def_store_list_active", || {
                    def_store
                        .list_active()
                        .map(|v| v.into_iter().map(|r| r.data.id).collect())
                        .unwrap_or_default()
                });
                mstore_raw.set_def_registry(Arc::new(def_store));
                tracing::info!(dir = %def_dir.display(), "def registry: global definition store attached");
                // New slugs are checked against every channel's and version's
                // objects.db too, the root the fork slug migration reads.
                match backend::slug_migration::Home::from_env() {
                    Ok(home) => mstore_raw.set_slug_home(home),
                    Err(e) => {
                        tracing::warn!(error = %e, "agent slugs: other channels' agents can't be checked; only the shared definitions are")
                    }
                }
                // This channel's copy of every agent's former slugs, in step
                // with the shared records (SPEC_FORK_SLUG_MIGRATION_2026_10_22.md Phase 1).
                if let Err(e) = mstore_raw.agent_former_slugs_sync_from_shared() {
                    tracing::warn!(error = %e, "former slugs: not copied from the shared definitions");
                }
            }
            Err(e) => tracing::warn!(
                dir = %def_dir.display(),
                error = %e,
                "def registry: failed to open global definition store — definitions stay channel-local"
            ),
        }
    } else {
        tracing::warn!(
            "def registry: could not resolve shared definitions dir — global definitions disabled"
        );
    }
    backfill_def_ids
}

/// Reconciles the two host-global registries against each other.
pub(super) fn reconcile_registries(mstore_raw: &Store) {
    // Both host-global trees are attached now, so they can be reconciled
    // against each other. Best-effort catch-up pass run every startup, same
    // shape as the session_id backfill above: drops instance records whose
    // definition is tombstoned, which the picker would otherwise keep
    // rendering as an iconless "(missing definition)" row — a deleted agent
    // whose card never went away. New deletes sweep the registry themselves
    // (`Store::agent_def_delete`); this is for the orphans already on disk.
    if let (Some(reg), Some(defs)) = (
        mstore_raw.shared_agent_registry(),
        mstore_raw.shared_def_registry(),
    ) {
        let pruned = backend::registry_reconcile::prune_tombstoned_instance_records(&reg, &defs);
        if pruned > 0 {
            tracing::info!(
                pruned,
                "registry: dropped instance records for deleted agents (startup pass)"
            );
        }
    }
}

/// Seals the agent identity tokens and agent environments still held in plaintext, then attaches the token index
/// the tokens are read through. Runs after the identity store is open: the first seals with the Vault key, which
/// may be made only while that store's Vault has no entries.
pub(super) fn seal_and_attach_token_index(mstore_raw: &Store, identity_store: &std::sync::Arc<Store>) {
    // A minted signing key or agent token needs the Vault key and, when none exists yet, the empty Vault it
    // may be made for: the identity store is how a mint sees whether the Vault has entries.
    crate::backend::storage::signing_key_seal::attach_vault_store(identity_store.clone());
    // First, before anything can make a Vault key: sealed agent data exists, so no new key is made over it.
    if mstore_raw.note_sealed_agent_data() {
        tracing::info!("identity: agent data sealed with the Vault key exists; no new Vault key is made while it does");
    }
    // A sealed connector secret is sealed data too, and it lives in this store: no new Vault key may be made over it.
    if identity_store.sealed_connector_secret_count() > 0 {
        crate::backend::vault::seal::note_sealed_data();
    }
    // The signing private keys (LAN, jekt, WAN and the host's): sealed and warmed before any agent spawns or any LAN,
    // WAN or relay service starts. An unopenable one is fail-closed: no new Vault key and no new identity is made over
    // it, and the status names the fix the person can do.
    match crate::boot_timing::time("seal_signing_keys", || mstore_raw.seal_signing_keys(identity_store)) {
        Ok(0) => {}
        Ok(sealed) => tracing::info!(sealed, "signing keys: sealed with the Vault key"),
        Err(e) => tracing::warn!(error = %e, "signing keys could not be sealed; they stay as they are"),
    }
    if let Some(reason) = crate::backend::storage::signing_key_seal::unavailable() {
        tracing::warn!("signing keys: {reason}");
    }
    // The environments agents launch with: a key typed into My Agents is sealed, and the shared definition record is
    // rewritten with the sealed form, before anything reads an environment. Before the tokens, whose pass rewrites the
    // database once for both.
    match crate::boot_timing::time("seal_agent_envs", || mstore_raw.seal_agent_envs(identity_store)) {
        Ok(0) => {}
        Ok(sealed) => tracing::info!(sealed, "identity: agent environments sealed with the Vault key"),
        Err(e) => tracing::warn!(error = %e, "identity: the agent environments could not be sealed; they stay as they are"),
    }
    match crate::boot_timing::time("seal_agent_tokens", || mstore_raw.seal_agent_tokens(identity_store)) {
        Ok(0) => {}
        Ok(sealed) => tracing::info!(sealed, "identity: agent tokens sealed with the Vault key"),
        Err(e) => tracing::warn!(error = %e, "identity: the agent tokens could not be sealed; they stay as they are"),
    }
    // Identity M4a: token → UID for request attribution, on this channel's
    // object store only (spec §6.5.3).
    match crate::boot_timing::time("attach_token_index", || mstore_raw.attach_token_index()) {
        Ok(_) => tracing::info!("identity: agent token index attached"),
        Err(e) => {
            tracing::warn!(error = %e, "identity: agent token index unavailable — requests stay unattributed")
        }
    }
}

/// Attaches the channel-wide WAN identity store.
pub(super) fn attach_wan_identity(mstore_raw: &Store) {
    // W3-S (SPEC_WAN_JEKT_VERIFICATION_2026_09_24.md §2.2): the channel-wide
    // WAN identity store. Opened and its instance minted here, once, so srv
    // signs every WAN jekt as the same instance. Best-effort and never
    // redirected: if the file can't be opened or the instance can't be
    // minted, WAN signing is simply off for this process, and its WAN jekts
    // go unsigned (`TRUST=network-claimed` at the receiver).
    match backend::storage::wan_identity::resolve_wan_identity_path() {
        Some(path) => match crate::boot_timing::time("open_wan_db", || {
            backend::storage::wan_identity::WanIdentityStore::open_for_start(
                &path,
                &crate::backend::reactive::registry::local_host_label(),
            )
        }) {
            Ok((store, instance)) => {
                match &instance {
                    Some(instance) => tracing::info!(
                        path = %path.display(),
                        instance = %instance.instance_id,
                        host_hint = %instance.host_hint,
                        "wan identity: store attached"
                    ),
                    None => tracing::info!(
                        path = %path.display(),
                        "wan identity: store attached; its key waits for the keyring to be unlocked"
                    ),
                }
                let store = Arc::new(store);
                backend::storage::wan_identity::install_global(store.clone());
                mstore_raw.set_wan_identity(store);
            }
            Err(e) => tracing::warn!(
                path = %path.display(),
                error = %e,
                "wan identity: store unavailable — WAN jekt signing is off for this process"
            ),
        },
        None => tracing::warn!(
            "wan identity: channel dir unresolved — WAN jekt signing is off for this process"
        ),
    }
}

/// Opens this channel's file store.
pub(super) fn open_filestore(db_dir: &std::path::Path) -> Arc<FileStore> {
    Arc::new(
        crate::boot_timing::time("open_filestore_db", || {
            FileStore::open(&db_dir.join("filestore.db"))
        })
        .unwrap_or_else(|e| {
            tracing::error!("Failed to open file store: {}", e);
            std::process::exit(1);
        }),
    )
}

/// Opens the global transcript store; `None` falls back to the per-channel store.
pub(super) fn open_global_transcripts() -> Option<Arc<FileStore>> {
    // GLOBAL transcript store — backs the `agent:<defId>:current` zone so a
    // conversation loads when the agent is opened from any build/channel
    // (finishes the cross-channel arc #1387–#1396). A second FileStore over an
    // independent SQLite/WAL file is safe alongside the per-channel one. This is
    // best-effort: if the shared root can't be resolved, or the store can't be
    // opened, we log and fall back to the per-channel `filestore` (global
    // transcripts disabled) — never fatal, unlike the per-channel store above.
    // See `ANALYSIS_CROSS_CHANNEL_CONVERSATION_HISTORY_2026_06_14`.
    match registry::resolve_shared_transcripts_dir() {
        Some(dir) => {
            if let Err(e) = std::fs::create_dir_all(&dir) {
                tracing::warn!(dir = %dir.display(), error = %e, "global transcripts: failed to create dir — disabled, falling back to per-channel store");
                None
            } else {
                let path = dir.join("filestore.db");
                // The one copy of a conversation: only its owner may open the folder and what is in it, as it was
                // left by an earlier version too (SPEC_HISTORY_COMPACT_FORM_ONLY §7). Again after the open below,
                // for the log files the database makes.
                crate::backend::storage::filestore::at_rest::secure_at_start(&dir);
                // Give freed space back, if the Storage view asked and no other srv
                // runs (SPEC_HISTORY_STORE_RECLAIM_SPACE_2026_10_23 §4), then hold the
                // gate shared while opening, so an srv starting meanwhile waits. The
                // rewrite takes longer than a supervisor's ESTART wait (about 40 s for
                // 3.6 GB), so it says so first, as a migration does, and the splash
                // shows it as a step.
                {
                    use crate::backend::storage::filestore::{reclaim, repair};
                    reclaim::recover_if_alone(&reclaim::Paths::for_db(&path));
                    // A store the last run found damaged is rebuilt first, from what reads, if no
                    // other srv runs; the damaged file is kept beside it.
                    let ran = repair::needs_start(&path).then(|| {
                        eprintln!(
                            "{}",
                            agentmux_common::srv_stderr::migrating_line("repairing-history", 1)
                        );
                        crate::boot_timing::step(
                            "repair-history",
                            "Repairing the history database",
                            || {
                                repair::run_at_start(
                                    &path,
                                    crate::backend::transcript::framer::other_srv,
                                    restore_repaired_history,
                                    agentmux_common::time::now_ms_u64(),
                                )
                            },
                        )
                    });
                    // The notices of the damage a repair has settled are closed, and one says what came of it.
                    crate::backend::transcript::repaired::settle_at_start(&path, ran.as_ref(), agentmux_common::time::now_ms_u64());
                    if reclaim::requested(&path) {
                        eprintln!(
                            "{}",
                            agentmux_common::srv_stderr::migrating_line("reclaiming-history", 1)
                        );
                        crate::boot_timing::step(
                            "reclaim-history",
                            "Giving back history disk space",
                            || {
                                reclaim::run_at_start(
                                    &path,
                                    crate::backend::transcript::framer::other_srv,
                                    agentmux_common::time::now_ms_u64(),
                                )
                            },
                        );
                    }
                }
                let gate = crate::backend::storage::filestore::reclaim::gate_shared(&path);
                let opened = crate::boot_timing::time("open_transcripts_db", || {
                    open_retrying("transcripts.db", OPEN_PAUSE, || FileStore::open_global_transcripts(&path))
                        .inspect_err(|e| super::shared_guard::note_gave_up("transcripts.db", e))
                });
                drop(gate);
                match opened {
                    Ok(fs) => {
                        crate::backend::storage::filestore::at_rest::secure_at_start(&dir);
                        tracing::info!(dir = %dir.display(), "global transcripts: store attached");
                        fs.on_damage(crate::backend::transcript::damage::note_check);
                        // This srv reads compressed frames (transcript::framer).
                        crate::backend::transcript::framer::mark_reader(&dir);
                        ask_for_the_rewrite_if_wanted(&path, &fs);
                        Some(Arc::new(fs))
                    }
                    Err(e) => {
                        tracing::warn!(dir = %dir.display(), error = %e, "global transcripts: failed to open store — disabled, falling back to per-channel store");
                        None
                    }
                }
            }
        }
        None => {
            tracing::warn!("global transcripts: could not resolve shared transcripts dir — disabled, falling back to per-channel store");
            None
        }
    }
}

/// Opens the global shared store; `None` when it cannot be resolved or opened.
pub(super) fn open_shared_store() -> Option<Arc<Store>> {
    // GLOBAL shared store — accounts, bundles, drone
    // definitions, MuxBus credentials. Best-effort: disabled when the shared
    // root can't be resolved. Falls back to mstore so behavior is unchanged
    // from today. See SPEC_GLOBAL_IDENTITY_MEMORY_DRONE_2026_06_24.md.
    match registry::resolve_shared_store_path() {
        Some(path) => {
            // Ensure the parent dir (shared/) exists before opening.
            let parent = path.parent().unwrap_or(path.as_path());
            if let Err(e) = std::fs::create_dir_all(parent) {
                tracing::warn!(path = %path.display(), error = %e, "shared store: failed to create dir — disabled");
                super::shared_guard::note_unavailable("store.db", &e.to_string());
                None
            } else {
                match crate::boot_timing::time("open_shared_store", || {
                    open_retrying("store.db", OPEN_PAUSE, || Store::open_shared(&path))
                        .inspect_err(|e| super::shared_guard::note_gave_up("store.db", e))
                }) {
                    Ok(s) => {
                        super::store_boot::owner_only_database(&path);
                        tracing::info!(path = %path.display(), "shared store: attached");
                        Some(Arc::new(s))
                    }
                    Err(e) => {
                        tracing::warn!(path = %path.display(), error = %e, "shared store: failed to open — identity/memory/drone/muxbus stay per-channel");
                        None
                    }
                }
            }
        }
        None => {
            tracing::warn!("shared store: could not resolve shared store path — disabled");
            None
        }
    }
}

/// Chooses where identity, memory, drone and muxbus operations go.
pub(super) fn pick_id_store(shared_store: &Option<Arc<Store>>, mstore: &Arc<Store>) -> Arc<Store> {
    // id_store: routes identity/memory/drone/muxbus ops to the shared store when
    // available AND the shared-store backfill migration has been applied.
    // Checking the specific migration (not a coarse migration_ok flag) avoids
    // a split-brain when 0011 succeeded but a later migration failed: the shared
    // store is already backfilled, so using per-channel would strand writes made
    // this session once the later migration succeeds on next boot.
    match shared_store.as_ref() {
        Some(ss) if ss.migration_is_applied("0011_shared_store_backfill") => ss.clone(),
        Some(_) => {
            tracing::warn!(
                "id_store: 0011_shared_store_backfill not yet applied — using per-channel store"
            );
            mstore.clone()
        }
        None => mstore.clone(),
    }
}

/// Opens the permanently-global identity store; falls back to the per-channel store.
pub(super) fn open_identity_store(mstore: &Arc<Store>) -> Arc<Store> {
    // Permanently-global identity store (agent→account links, memory
    // bundles, drone definitions, muxbus/agent M2M credentials, native
    // memory, cron jobs) — see
    // docs/specs/SPEC_IDENTITY_STORE_SPLIT_2026_08_17.md. Deliberately NOT
    // gated by a channel switch at all, unlike shared_store above:
    // none of this store's tables have a legitimate per-channel-isolation
    // use case. Best-effort, same fallback-to-mstore terms as id_store —
    // a resolution/open failure degrades to today's per-channel behavior
    // rather than being fatal.
    match registry::resolve_identity_store_path() {
        Some(path) => {
            let parent = path.parent().unwrap_or(path.as_path());
            if let Err(e) = std::fs::create_dir_all(parent) {
                tracing::warn!(path = %path.display(), error = %e, "identity store: failed to create dir — falling back to per-channel store");
                super::shared_guard::note_unavailable("identity-store.db", &e.to_string());
                mstore.clone()
            } else {
                match crate::boot_timing::time("open_identity_store", || {
                    open_identity_store_at(&path, OPEN_PAUSE)
                }) {
                    Ok(s) => {
                        tracing::info!(path = %path.display(), "identity store: attached (always global)");
                        // An agent's LAN signing key is the host's, not this channel's: a channel switch
                        // must not change the key LAN peers have pinned.
                        match backend::storage::host_lan_keys::HostLanKeys::open(&path) {
                            Ok(keys) => mstore.set_host_lan_keys(Arc::new(keys)),
                            Err(e) => {
                                tracing::warn!(error = %e, "LAN keys: the host key table did not open, this channel keeps its own keys")
                            }
                        }
                        super::store_boot::owner_only_database(&path);
                        Arc::new(s)
                    }
                    Err(e) => {
                        tracing::warn!(path = %path.display(), error = %e, "identity store: failed to open — falling back to per-channel store");
                        if !matches!(e, StoreError::SchemaTooNew { .. }) {
                            open_later(path, LATER_PAUSE, LATER_ATTEMPTS);
                        }
                        mstore.clone()
                    }
                }
            }
        }
        None => {
            tracing::warn!(
                "identity store: could not resolve path — falling back to per-channel store"
            );
            mstore.clone()
        }
    }
}

/// The identity store at `path`, tried again when it does not open, and the person told when it never does.
fn open_identity_store_at(path: &std::path::Path, pause: std::time::Duration) -> Result<Store, StoreError> {
    open_retrying("identity-store.db", pause, || Store::open_identity_store(path))
        .inspect_err(|e| super::shared_guard::note_gave_up("identity-store.db", e))
}

/// Opens the identity store again, later in a run that started without it, and drops it. The run stays on its stand-in;
/// what this does is prepare the file, so the Kanban's stamp is lowered (`KANBAN_LOCK_VERSION`) and a person who goes
/// back a version because of the failed start is not refused there too. Answers whether it opened.
fn open_later(path: std::path::PathBuf, pause: std::time::Duration, attempts: u32) -> std::thread::JoinHandle<bool> {
    std::thread::spawn(move || {
        for _ in 0..attempts {
            std::thread::sleep(pause);
            match Store::open_identity_store(&path) {
                Ok(_) => {
                    tracing::info!(path = %path.display(), "identity store: opened on a later try and prepared; this run stays without it");
                    return true;
                }
                Err(StoreError::SchemaTooNew { .. }) => break,
                Err(e) => tracing::debug!(error = %e, "identity store: still does not open"),
            }
        }
        false
    })
}

/// Refuses account saves on the per-channel store when it stands in for a shared database that is
/// there but did not open (`backend::storage::stand_in`), or for the ones in a folder this srv has given up. A build with no shared folder stands in
/// for nothing.
pub(super) fn guard_stand_in(mstore: &Arc<Store>, shared_missing: bool, identity_missing: bool) {
    use backend::storage::stand_in::{GIVEN_UP_REFUSAL, STAND_IN_REFUSAL};
    let given_up = registry::shared_guard::deferred();
    if !(shared_missing || identity_missing || given_up) {
        return;
    }
    match mstore.refuse_account_saves(if given_up { GIVEN_UP_REFUSAL } else { STAND_IN_REFUSAL }) {
        Ok(()) => tracing::warn!(shared_missing, identity_missing, given_up, "per-channel store stands in: account saves are refused"),
        Err(e) => tracing::error!(error = %e, "per-channel store stands in, and account saves could not be refused"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_database_that_will_not_open_is_tried_again_then_given_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("identity-store.db");
        std::fs::write(&path, b"garbage ".repeat(1024)).unwrap();

        let mut tries = 0;
        let opened = open_retrying("identity-store.db", std::time::Duration::ZERO, || {
            tries += 1;
            Store::open_identity_store(&path)
        });
        assert!(opened.is_err());
        assert_eq!(tries, OPEN_ATTEMPTS);
        assert!(open_identity_store_at(&path, std::time::Duration::ZERO).is_err());
    }

    #[test]
    fn one_that_opens_on_a_later_try_is_used_and_a_newer_one_is_not_retried() {
        let mut tries = 0;
        let second = open_retrying("store.db", std::time::Duration::ZERO, || {
            tries += 1;
            if tries < 2 { Err(StoreError::NotFound) } else { Ok(tries) }
        });
        assert_eq!(second.unwrap(), 2);

        let mut tries = 0;
        let newer = open_retrying("store.db", std::time::Duration::ZERO, || -> Result<(), StoreError> {
            tries += 1;
            Err(StoreError::SchemaTooNew { db: "store.db".into(), found: 9, expected: 8 })
        });
        assert!(newer.is_err());
        assert_eq!(tries, 1);
    }

    #[test]
    fn a_store_the_start_could_not_open_is_tried_again_later() {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("identity-store.db");
        assert!(open_later(good.clone(), std::time::Duration::ZERO, 1).join().unwrap());
        assert!(good.exists());

        let bad = dir.path().join("broken.db");
        std::fs::write(&bad, b"garbage ".repeat(1024)).unwrap();
        assert!(!open_later(bad, std::time::Duration::ZERO, 2).join().unwrap());
    }

    #[test]
    fn only_a_stand_in_refuses_account_saves() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let save = |name: &str| store.agent_credential_save(name, "client", "secret", "https://example.com/token");

        guard_stand_in(&store, false, false);
        save("one").unwrap();
        guard_stand_in(&store, false, true);
        assert!(save("two").is_err());
    }
}

/// Attaches Global Memory's record and heals the global transcript snapshots; returns the recorder.
pub(super) fn attach_global_memory(
    id_store: &Arc<Store>,
    global_transcript_store: &Option<Arc<FileStore>>,
    backfill_def_ids: &[String],
) -> Option<Recorder> {
    // Install the process-global handle so the block-controller stdout-reader
    // hot path can mirror agent `output` into the global zone without threading
    // the store through `resync_controller` and every controller constructor.
    // Which Global Memory entries follow the fleet (task #12439, section 4.6): the
    // entries that exist now stay on this machine, so create the table before anything new is written.
    if let Err(e) = id_store.bundle_scope_ensure() {
        tracing::warn!(error = %e, "Global Memory scope table: could not create it");
    }
    // Global Memory's own record (SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md
    // §2.1.6): write-through from id_store, attached before this start's
    // seeding so seeded entries keep their seeder's attribution.
    let global_memory_recorder = global_transcript_store
        .as_ref()
        .map(|fs| crate::backend::memory::global_record::attach(fs.clone(), id_store.clone()));
    if let Some(ref fs) = global_transcript_store {
        crate::backend::agent_session::set_global_transcript_store(fs.clone());
        // Heal global snapshots poisoned before the normalize-on-mirror fix: a
        // channel-local `sourceBlockId` mirrored into the global zone makes a
        // cross-channel open render empty (the read fallback can't anchor a block
        // that doesn't exist in the opening channel). Idempotent + cheap. See
        // docs/retro/retro-legacy-agent-history-cross-channel-2026-06-16.md.
        let healed = crate::boot_timing::time("transcript_snapshot_heal", || {
            backend::agent_session::heal_global_snapshot_source_block_ids(fs, backfill_def_ids)
        });
        if healed > 0 {
            tracing::info!(
                healed,
                "global transcripts: healed poisoned snapshot sourceBlockIds"
            );
        }
    }
    global_memory_recorder
}

/// Opens the saga log and reads the saga id to seed the allocator from.
pub(super) fn open_saga_log(db_dir: &std::path::Path) -> (Arc<crate::sagas::log::SagaLog>, u64) {
    // Saga durability — see SPEC_SAGA_DURABILITY_2026-05-01.md.
    // Backed by its own SQLite file (`sagas.db`) so saga writes
    // commit independently of the mstore connection. Failure here
    // is fatal: without the log, a srv crash mid-saga leaves
    // unrecoverable state divergence.
    let saga_log = Arc::new(
        crate::boot_timing::time("open_sagas_db", || {
            crate::sagas::log::SagaLog::open(&db_dir.join("sagas.db"))
        })
        .unwrap_or_else(|e| {
            tracing::error!("Failed to open saga log: {}", e);
            std::process::exit(1);
        }),
    );
    // Seed `saga_id_alloc` from the highest persisted saga_id so
    // restarts don't reuse IDs from prior runs (reagent P1 + codex
    // P1 PR #631). With this seed + the plain INSERT (no OR REPLACE)
    // in `start_saga`, ID collisions become impossible by
    // construction.
    let saga_id_seed = crate::boot_timing::time("saga_id_seed_scan", || saga_log.max_saga_id()).unwrap_or_else(|e| {
        tracing::warn!(
            "[saga] failed to read MAX(saga_id) for allocator seed: {} — defaulting to 0; ID collisions on restart possible until next successful query",
            e
        );
        0
    });
    if saga_id_seed > 0 {
        tracing::info!(
            "[saga] seeded saga_id_alloc from durable log: next saga_id = {}",
            saga_id_seed + 1
        );
    }
    (saga_log, saga_id_seed)
}

/// A store that is not incremental keeps the pages compression frees: ask for the one-time rewrite, which runs at the next
/// start with no other srv running (reclaim spec §4).
fn ask_for_the_rewrite_if_wanted(path: &std::path::Path, fs: &FileStore) {
    let Ok(stats) = fs.page_stats() else { return };
    if crate::backend::storage::filestore::reclaim::request_if_wanted(path, stats, agentmux_common::time::now_ms_u64()) {
        tracing::info!("history store: the one-time rewrite that gives free space back is asked for at the next start");
    }
}

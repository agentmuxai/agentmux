// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A channel with state of its own keeps migrations that read other channels from running.

use super::own_state::identity_store_beside;
use super::runner::{apply_pending, ApplyOutcome};
use super::{MigrationContext, MigrationScope};
use std::path::{Path, PathBuf};
use crate::migrations::{Migration, MigrationError};
use crate::test_support::ISOLATED_AUTH_ENV_LOCK as ENV_LOCK;
use std::sync::atomic::{AtomicUsize, Ordering};

static RUNS: AtomicUsize = AtomicUsize::new(0);
struct ReadsOthers;
impl Migration for ReadsOthers {
    fn id(&self) -> &'static str { "9910_reads_other_channels" }
    fn scope(&self) -> MigrationScope { MigrationScope::Global }
    fn description(&self) -> &'static str { "reads every sibling channel" }
    fn reads_other_channels(&self) -> bool { true }
    fn up(&self, _ctx: &MigrationContext) -> Result<(), MigrationError> {
        RUNS.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}
static READS_OTHERS: ReadsOthers = ReadsOthers;

fn run(home: &Path, store: &Path) -> ApplyOutcome {
    let regs: Vec<&(dyn Migration + Sync)> = vec![&READS_OTHERS];
    apply_pending(&regs, home, store, &home.join("data"), None).expect("apply")
}

#[test]
fn a_channel_with_its_own_state_records_a_migration_that_reads_other_channels_without_running_it() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_path_buf();
    std::env::set_var("AGENTMUX_SHARED_DIR", home.join("shared"));
    std::env::set_var("AGENTMUX_STATE_DIR", home.join("channels/staging/state"));
    let store = home.join("channels/staging/state/store.db");
    let before = RUNS.load(Ordering::SeqCst);
    let out = run(&home, &store);
    std::env::remove_var("AGENTMUX_SHARED_DIR");
    std::env::remove_var("AGENTMUX_STATE_DIR");
    assert_eq!(out.applied, 1, "recorded as applied");
    assert_eq!(RUNS.load(Ordering::SeqCst), before, "but never run");
    assert!(!home.join("shared").exists(), "nothing was created in the machine-wide folder");
}

#[test]
fn a_channel_that_owns_the_shared_folder_still_runs_it() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_path_buf();
    std::env::remove_var("AGENTMUX_SHARED_DIR");
    std::env::remove_var("AGENTMUX_STATE_DIR");
    let before = RUNS.load(Ordering::SeqCst);
    let out = run(&home, &home.join("shared/store.db"));
    assert_eq!(out.applied, 1);
    assert_eq!(RUNS.load(Ordering::SeqCst), before + 1);
}

#[test]
fn the_identity_store_sits_beside_the_state_folders_shared_store() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = Path::new("/h");
    std::env::remove_var("AGENTMUX_SHARED_DIR");
    std::env::remove_var("AGENTMUX_STATE_DIR");
    assert_eq!(identity_store_beside(home, Path::new("/h/shared/store.db")), PathBuf::from("/h/shared/identity-store.db"));
    std::env::set_var("AGENTMUX_SHARED_DIR", "/h/shared");
    std::env::set_var("AGENTMUX_STATE_DIR", "/h/channels/x/state");
    assert_eq!(
        identity_store_beside(home, Path::new("/h/channels/x/state/store.db")),
        PathBuf::from("/h/channels/x/state/identity-store.db")
    );
    std::env::remove_var("AGENTMUX_SHARED_DIR");
    std::env::remove_var("AGENTMUX_STATE_DIR");
}


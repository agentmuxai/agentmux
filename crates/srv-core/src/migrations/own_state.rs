// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Steps of the migration batch that depend on whether the channel keeps state of its own
//! (`agentmux_common::channel_state_is_own`): where its identity store is, and which migrations it skips.

use std::path::{Path, PathBuf};

use super::Migration;
use crate::backend::storage::store::Store;

/// The identity store that goes with the shared store at `shared_store_path`: beside it in a channel's own state folder,
/// else the machine's `<home>/shared/identity-store.db` (which `AGENTMUX_ISOLATED_AUTH` leaves where it is).
pub(super) fn identity_store_beside(home: &Path, shared_store_path: &Path) -> PathBuf {
    match shared_store_path.parent() {
        Some(state) if agentmux_common::channel_state_is_own() => state.join("identity-store.db"),
        _ => home.join("shared").join("identity-store.db"),
    }
}

/// When `m` reads other channels' state and this channel keeps state of its own, record it as applied without running
/// it: the channel starts empty and carries nothing in from another channel. Returns whether it was skipped.
pub(super) fn skip_if_reads_other_channels(m: &(dyn Migration + Sync), shared: &Store, channel: Option<&Store>) -> Result<bool, String> {
    if !(agentmux_common::channel_state_is_own() && m.reads_other_channels()) {
        return Ok(false);
    }
    let tracking = super::runner::tracking_store(m.scope(), shared, channel)
        .ok_or_else(|| format!("run_pending_migrations: no tracking store for {} (channel store missing)", m.id()))?;
    tracking
        .migration_mark_applied(m.id(), m.scope().as_str(), 0)
        .map_err(|e| format!("run_pending_migrations: failed to record {} as applied: {}", m.id(), e))?;
    tracing::info!(id = m.id(), "run_pending_migrations: skipped, this channel keeps its own state and reads no other channel's");
    Ok(true)
}

/// Back up the stores BEFORE they are opened (opening runs schema setup, which changes the files), when the boot gate's
/// read-only check finds something pending.
pub(super) fn back_up_if_pending(
    regs: &[&(dyn Migration + Sync)],
    home: &Path,
    shared_store_path: &Path,
    data_dir: &Path,
) -> Result<(), String> {
    let channel_store_path = data_dir.join("db").join("objects.db");
    let identity_store_path = identity_store_beside(home, shared_store_path);
    if super::gate::pending_reason(regs, shared_store_path, &channel_store_path, &identity_store_path).is_some() {
        super::backup::backup_stores(home, shared_store_path, data_dir)
            .map_err(|e| format!("run_pending_migrations: backup failed: {}", e))?;
    }
    Ok(())
}

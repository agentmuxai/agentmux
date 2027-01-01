// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Runs the old-version cleanup (`old_versions.rs`) once a day.
//!
//! Every srv looks at its own channel's version folders and logs what it found. It removes them by
//! default; a host whose settings say `oldversions:clean: false` only gets the plan as the report
//! (the log line, and `GET /agentmux/old-versions`). Like the build-cache cleanup it runs only in
//! an srv started by its launcher on the real home, never in a dev, headless or test instance.
//! A pass removes nothing unless this version has a record of where its data came from, so a start
//! that lost its data keeps every older folder; and a folder's databases go only when that record,
//! followed back, shows they are in this version. A hosted workspace's srv runs it two minutes after
//! start rather than twenty; the same rules apply.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use crate::backend::agent_folders;
use crate::backend::old_versions::{self as ov, Policy};
use crate::backend::storage::store::Store;
use crate::backend::wconfig::ConfigState;

/// The first pass waits this long after start, so it never competes with startup.
const FIRST_AFTER: Duration = Duration::from_secs(20 * 60);
/// A hosted workspace runs for minutes, not days: its first pass comes sooner, once the start is long done.
const HOSTED_FIRST_AFTER: Duration = Duration::from_secs(2 * 60);
const EVERY: Duration = Duration::from_secs(24 * 3600);

/// The policy the settings ask for. `hosted`: this srv serves a hosted workspace (the one host that vouches for the
/// person's window is registered at boot), which removes by default.
pub fn policy(config: &ConfigState, hosted: bool) -> Policy {
    Policy::from_extra_for(&config.get_settings().extra, hosted)
}

/// How long after start the attachments of older versions are brought forward: after the boot work, before the first purge.
const ADOPT_AFTER: std::time::Duration = std::time::Duration::from_secs(20);

/// Set from boot until the older versions' attachments have been brought forward.
static ATTACHMENTS_PENDING: AtomicBool = AtomicBool::new(false);

/// Says that pass is still to come: called at boot by what sends held files, before it starts. [`install`] runs the pass.
pub fn expect_attachments() {
    ATTACHMENTS_PENDING.store(true, Ordering::Release);
}

/// Whether a file of a held message may still be only in an older version's store.
pub fn attachments_pending() -> bool {
    ATTACHMENTS_PENDING.load(Ordering::Acquire)
}

fn adopt_pass() {
    let Some(layout) = ov::layout_from_env() else { return };
    let adopted = ov::adopt_attachments(&layout);
    if adopted.folders > 0 {
        tracing::info!(folders = adopted.folders, bytes = adopted.bytes, "old versions: attachments of older versions are in this version's store");
    }
    for (version, why) in &adopted.failed {
        tracing::warn!(version = %version, why = %why, "old versions: attachments of an older version were not all carried; that folder is kept");
    }
}

fn pass(config: &ConfigState, store: &Store, hosted: bool) {
    let Some(layout) = ov::layout_from_env() else {
        tracing::debug!("old versions: this srv has no per-version folders");
        return;
    };
    let policy = policy(config, hosted);
    if policy.clean && ov::carried_chain(&layout).is_none() {
        tracing::info!(
            versions = %layout.versions_root.display(),
            "old versions: this version has no record of which older version its data came from, so none is removed; remove one by hand only if nothing in it is wanted"
        );
        return;
    }
    let folders = || agent_folders::all_for_removal(store);
    let run = ov::run(&layout, &policy, !policy.clean, None, SystemTime::now(), &folders);
    if !run.scan_ok {
        tracing::warn!("old versions: the running processes could not be read; nothing is removed");
        return;
    }
    let plan = &run.plan;
    for (dir, why) in &plan.kept {
        if *why == ov::Keep::HoldsUndoneWork {
            tracing::info!(dir = %dir.display(), "old versions: kept, because it holds work from an update that was undone (data/db.undone), or its data folder cannot be read");
        }
        if *why == ov::Keep::HoldsAgentFolder {
            tracing::info!(dir = %dir.display(), "old versions: kept, because an agent's folder is in it, or the agents could not be read");
        }
        if *why == ov::Keep::NotCarried {
            tracing::info!(dir = %dir.display(), "old versions: kept, because its data is not shown to be in this version; remove it by hand only if nothing in it is wanted");
        }
    }
    match &run.report {
        Some(report) => {
            for (dir, bytes) in &report.removed {
                tracing::info!(dir = %dir.display(), freed = %crate::backend::build_cache::human(*bytes), "old versions: removed");
            }
            for (dir, why) in &report.skipped {
                tracing::info!(dir = %dir.display(), why = %why, "old versions: left alone");
            }
        }
        None if !plan.removable.is_empty() => {
            for c in &plan.removable {
                tracing::info!(dir = %c.dir.display(), kind = ?c.kind, size = %crate::backend::build_cache::human(c.bytes), "old versions: could be removed");
            }
            tracing::info!(
                folders = plan.removable.len(),
                reclaimable = %crate::backend::build_cache::human(plan.reclaimable_bytes()),
                "old versions: a dry run (set oldversions:clean to remove them)"
            );
        }
        None => {}
    }
}

/// Starts the schedule. Safe to call once at boot.
pub fn install(config: Arc<ConfigState>, store: Arc<Store>, hosted: bool) {
    // Every srv with per-version folders brings the older versions' attachments forward, whether or not it cleans.
    tokio::spawn(async move {
        tokio::time::sleep(ADOPT_AFTER).await;
        let _ = tokio::task::spawn_blocking(adopt_pass).await;
        ATTACHMENTS_PENDING.store(false, Ordering::Release);
    });
    // A hosted srv is headless, which `this_srv_may_clean` refuses: it has its own home, the person's volume.
    if !hosted && !crate::backend::build_cache_service::this_srv_may_clean() {
        tracing::debug!("old versions: not an srv that cleans");
        return;
    }
    tokio::spawn(async move {
        tokio::time::sleep(if hosted { HOSTED_FIRST_AFTER } else { FIRST_AFTER }).await;
        let mut tick = tokio::time::interval(EVERY);
        loop {
            tick.tick().await;
            let (cfg, store) = (config.clone(), store.clone());
            let _ = tokio::task::spawn_blocking(move || pass(&cfg, &store, hosted)).await;
        }
    });
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What this computer has to take an agent in, for the preflight and the offer
//! (docs/specs/SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER_2026_11_24.md section 7, row m). The preflight reports the numbers; an
//! offer for an archive this computer cannot hold is refused with them and what to free, and there is no override.
//! A figure that cannot be read is not a refusal: it is reported as unknown.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::server::state::AppState;

/// Kept free after the archive is stored and placed: the archive is written twice (staged, then placed).
const DISK_RESERVE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Memory that must be free for the agent's harness to start on top of what runs here already.
const MEMORY_FLOOR_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// What this computer has now. `None` is a figure that could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Capacity {
    pub free_disk_bytes: Option<u64>,
    pub free_memory_bytes: Option<u64>,
    pub agents_running: u64,
}

impl Capacity {
    /// What the preflight tells the asker.
    pub(super) fn facts(&self) -> Value {
        json!({
            "free_disk_bytes": self.free_disk_bytes,
            "free_memory_bytes": self.free_memory_bytes,
            "agents_running": self.agents_running,
        })
    }
}

/// The free space of the volume that holds `path`: the disk whose mount point is the longest prefix of it.
pub(super) fn free_on(path: &Path, volumes: &[(PathBuf, u64)]) -> Option<u64> {
    volumes.iter().filter(|(mount, _)| path.starts_with(mount)).max_by_key(|(mount, _)| mount.components().count()).map(|(_, free)| *free)
}

/// `path` as the filesystem resolves it, so it can be matched against the volumes' mount points: a link in it (the data directory, or
/// a parent of it, pointing to another volume) is followed, and Windows' verbatim prefix is dropped, as the mount points have none.
/// The folder may not exist yet: the nearest one that does is resolved and the rest put back after it.
pub(super) fn resolved(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut at = path;
    loop {
        if let Ok(real) = at.canonicalize() {
            let mut out = without_verbatim_prefix(real);
            out.extend(rest.iter().rev());
            return out;
        }
        match (at.parent(), at.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                at = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// `\\?\C:\x` as `C:\x` and `\\?\UNC\host\share` as `\\host\share`; anything else as it is.
pub(super) fn without_verbatim_prefix(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy().into_owned();
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{unc}"));
    }
    match text.strip_prefix(r"\\?\") {
        Some(plain) => PathBuf::from(plain),
        None => path,
    }
}

#[cfg(test)]
thread_local! {
    /// What a test says this computer has; without it a test machine has plenty, whatever it really has.
    pub(super) static PRETEND: std::cell::RefCell<Option<Capacity>> = const { std::cell::RefCell::new(None) };
}

/// This computer's figures: free disk where incoming agents are staged, free memory, and the agents running now.
pub(super) fn measure(state: &AppState) -> Capacity {
    #[cfg(test)]
    {
        let plenty = Capacity { free_disk_bytes: Some(u64::MAX / 4), free_memory_bytes: Some(u64::MAX / 4), agents_running: 0 };
        return PRETEND.with(|p| p.borrow().clone()).unwrap_or(plenty);
    }
    #[cfg(not(test))]
    measure_here(state)
}

#[cfg(not(test))]
fn measure_here(state: &AppState) -> Capacity {
    let staging = resolved(&crate::backend::base::get_mux_data_dir().join("move-staging"));
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let volumes: Vec<(PathBuf, u64)> = disks.list().iter().map(|d| (d.mount_point().to_path_buf(), d.available_space())).collect();
    let mut sys = sysinfo::System::new();
    sys.refresh_memory();
    let memory = sys.available_memory();
    let running = crate::server::agent_runtime::list(state, agentmux_common::time::now_ms_u64())
        .into_iter()
        .filter(|r| r.state != crate::server::agent_runtime::AgentRuntimeState::Stopped)
        .count() as u64;
    Capacity { free_disk_bytes: free_on(&staging, &volumes), free_memory_bytes: (memory > 0).then_some(memory), agents_running: running }
}

fn gib(bytes: u64) -> String {
    format!("{:.1} GiB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
}

/// Why this computer cannot take an archive of `archive_bytes`, in numbers and what to free; none when it can (or when a
/// figure is unknown: that is not a reason to refuse).
pub(super) fn shortfall(c: &Capacity, archive_bytes: u64) -> Option<String> {
    let needs_disk = archive_bytes.saturating_mul(2).saturating_add(DISK_RESERVE_BYTES);
    if let Some(free) = c.free_disk_bytes.filter(|free| *free < needs_disk) {
        return Some(format!(
            "this computer has {} free where an incoming agent is kept and needs {} for an archive of {}: free disk space here, then ask again",
            gib(free),
            gib(needs_disk),
            gib(archive_bytes)
        ));
    }
    if let Some(free) = c.free_memory_bytes.filter(|free| *free < MEMORY_FLOOR_BYTES) {
        return Some(format!(
            "this computer has {} of memory free and needs at least {} for the agent to start; it already runs {} agent(s): stop something here, then ask again",
            gib(free),
            gib(MEMORY_FLOOR_BYTES),
            c.agents_running
        ));
    }
    None
}

#[cfg(test)]
#[path = "move_capacity_tests.rs"]
mod tests;

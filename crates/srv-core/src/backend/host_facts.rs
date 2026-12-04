// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `host.facts`: what the status bar's network and version panels need from srv and a page cannot read
//! (the Headless page gets no host facts from the desktop): what this computer is on the LAN, when this
//! version was installed, and who else uses the shared folder. Each is a plain fact read from where srv
//! already keeps it; nothing here changes anything.

use std::path::Path;

use serde::Serialize;

use crate::backend::lan::discovery::facts::LanFacts;
use crate::backend::lan::discovery::LanDiscoveryController;
use crate::registry::shared_guard::{self, SharedFolderFacts};

/// The facts, as `host.facts` returns them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HostPanelFacts {
    pub lan: LanFacts,
    /// When this version was installed (Unix ms): the creation time of the running srv program. `null` where
    /// the file system does not keep one.
    #[ts(type = "number | null")]
    pub installed_ms: Option<u64>,
    /// Who uses the account-wide shared folder; `null` when this srv has none (a bare run).
    pub shared_folder: Option<SharedFolderFacts>,
}

/// Collect the facts now.
pub fn collect(lan: &LanDiscoveryController, lan_setting: bool) -> HostPanelFacts {
    HostPanelFacts {
        lan: lan.facts(lan_setting),
        installed_ms: std::env::current_exe().ok().and_then(|p| created_ms(&p)),
        shared_folder: shared_guard::facts(),
    }
}

/// When the file at `path` was created (Unix ms).
fn created_ms(path: &Path) -> Option<u64> {
    let created = std::fs::metadata(path).ok()?.created().ok()?;
    // Its age against the clock now; a creation time in the future (a skewed clock) is not an install time.
    let age = u64::try_from(created.elapsed().ok()?.as_millis()).ok()?;
    agentmux_common::time::now_ms_u64().checked_sub(age)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_creation_time_is_read_where_the_file_system_keeps_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agentmux-srv");
        std::fs::write(&path, b"x").unwrap();
        let kept = std::fs::metadata(&path).unwrap().created().is_ok();
        match created_ms(&path) {
            Some(ms) => {
                assert!(kept);
                let now = agentmux_common::time::now_ms_u64();
                assert!(ms <= now + 1000 && now - ms < 60_000, "{ms} vs {now}");
            }
            None => assert!(!kept),
        }
        assert_eq!(created_ms(&dir.path().join("missing")), None);
    }
}

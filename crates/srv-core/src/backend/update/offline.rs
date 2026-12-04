// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What `agentmux update` uses when no server runs (docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md section 5, "Server
//! not running"): the server's own check, download, signature check and unpack, run in the command's process, and the plan the
//! helper carries out. Nothing here is a second implementation of any of it.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use agentmux_common::headless_upgrade::{write_plan, Plan, RESULT_FILE, UPGRADE_DIR};

use super::check;
use super::install::InstallKind;

/// How long staging may take, all told: the download and the unpack each have their own limit for a stall.
const STAGING_LIMIT: Duration = Duration::from_secs(30 * 60);

/// Get the check and the download ready in this process, which has no server around it. Only a Headless install runs this, and
/// the install is told from what the process says it is, so that is said first.
pub fn prepare() {
    agentmux_common::server_kind::set(agentmux_common::server_kind::ServerKind::Headless);
    check::init(std::sync::Arc::new(crate::backend::eventbus::EventBus::new()));
}

/// Download, verify and unpack the release the last check found into the install's folder, and wait for it. `progress` is told
/// the state (`downloading`, `unpacking`) and how many bytes have arrived of how many. The version that is staged.
pub async fn stage(progress: &mut dyn FnMut(&str, u64, u64)) -> Result<String, String> {
    let started = if is_service() { super::download::start_for_service() } else { super::download::start() };
    let version = started?.latest.ok_or_else(|| "no newer release is known yet".to_string())?;
    let began = Instant::now();
    loop {
        if let Some(d) = check::current_status().download.filter(|d| d.version == version) {
            progress(&d.state, d.received, d.total);
            match d.state.as_str() {
                "ready" => return Ok(version),
                "failed" => return Err(d.error.unwrap_or_else(|| format!("downloading {version} failed"))),
                _ => {}
            }
        }
        if began.elapsed() > STAGING_LIMIT {
            return Err(format!("staging {version} did not finish in {} minutes", STAGING_LIMIT.as_secs() / 60));
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Whether this install is a Windows service, which is not switched by the helper: its next version is staged in the person's own
/// folder and `agentmux service update` (an administrator step) installs it.
pub fn is_service() -> bool {
    matches!(check::install_kind(), InstallKind::HeadlessService { .. })
}

/// Say which folder `version` was staged in, for the command that ran this to find it: one line in the staging folder.
pub fn leave_staged_for_service(version: &str) -> Result<(), String> {
    let dir = super::download::service_staging_dir();
    let folder = dir.join(version);
    if !super::download::is_staged_service_release(&folder, version) {
        return Err(format!("{} is not a staged AgentMux Headless {version} release", folder.display()));
    }
    std::fs::write(dir.join(agentmux_common::headless_upgrade::SERVICE_STAGED_FILE), folder.display().to_string()).map_err(|e| format!("can't record where {version} was staged: {e}"))
}

/// The plan for the helper to carry out `kind`'s switch from `from` to `to`, or why it cannot. With `rollback` it goes back to the
/// recorded previous version.
pub(crate) fn plan_of(kind: &InstallKind, from: &str, to: &str, web_port: u16, channel: &str, home: Option<PathBuf>, rollback: bool) -> Result<Plan, String> {
    // No server runs, so the plan names no process to wait for.
    let mut plan = super::handover::plan_for(kind, from, to, web_port, channel, home, 0, agentmux_common::time::now_secs_u64())?;
    plan.rollback = rollback;
    Ok(plan)
}

/// Write the plan for switching this install to `to` (`rollback`: back to it) and leave it for the helper to carry out. An answer
/// an earlier upgrade left is taken away, so it is not taken for this one's. Another AgentMux of another version using the shared
/// folder refuses it, as it does for a server: the new version would not start beside it.
pub fn write_plan_for(to: &str, web_port: u16, home: Option<PathBuf>, rollback: bool) -> Result<(), String> {
    if let Some(why) = crate::registry::shared_guard::beside_refusal(to) {
        return Err(why);
    }
    let from = check::current_status().current;
    let channel = std::env::var("AGENTMUX_CHANNEL").unwrap_or_default();
    let plan = plan_of(&check::install_kind(), &from, to, web_port, &channel, home, rollback)?;
    let _ = std::fs::remove_file(plan.base.join(UPGRADE_DIR).join(RESULT_FILE));
    write_plan(&plan).map(|_| ()).map_err(|e| format!("can't write the plan: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::update::install::HeadlessManager;

    #[test]
    fn a_plan_without_a_server_names_no_process_and_says_if_it_goes_back() {
        let base = tempfile::tempdir().unwrap();
        let (cli, srv) = super::super::download::headless_programs();
        for version in ["0.60.55", "0.60.56"] {
            let dir = base.path().join(version);
            std::fs::create_dir_all(dir.join("bin")).unwrap();
            std::fs::create_dir_all(dir.join("web")).unwrap();
            for file in [dir.join("bin").join(cli), dir.join("bin").join(srv), dir.join("web").join("index.html")] {
                std::fs::write(file, "x").unwrap();
            }
            std::fs::write(dir.join("VERSION"), version).unwrap();
        }
        let kind = InstallKind::HeadlessUser { base: base.path().to_path_buf(), manager: HeadlessManager::Direct };
        let up = plan_of(&kind, "0.60.55", "0.60.56", 7380, "headless", None, false).unwrap();
        assert_eq!((up.server_pid, up.rollback, up.to.as_str()), (0, false, "0.60.56"));
        let back = plan_of(&kind, "0.60.56", "0.60.55", 7380, "headless", None, true).unwrap();
        assert!(back.rollback);
        assert!(plan_of(&InstallKind::Container, "0.60.55", "0.60.56", 7380, "headless", None, false).is_err(), "an install that does not upgrade itself has no plan");
        assert!(plan_of(&kind, "0.60.55", "0.60.57", 7380, "headless", None, false).is_err(), "a version that was not staged has no plan");
    }
}

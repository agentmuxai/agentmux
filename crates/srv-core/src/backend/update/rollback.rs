// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux update --rollback` on a Headless install (docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md section 5):
//! go back to the version folder that was current before the last switch, through the same helper as an upgrade. It waits for
//! agents to finish their turns as an upgrade does, and Cancel stops it while it waits.
//!
//! The status's download follows the latest release only, so a rollback keeps its own small record, which the command reads.

use std::path::PathBuf;
use std::sync::Mutex;

use agentmux_common::headless_upgrade::{PREVIOUS_FILE, UPGRADE_DIR};
use agentmux_common::update_manifest::version_core;
use serde::{Deserialize, Serialize};

use super::check::{self, WaitingOn};
use super::install::InstallKind;
use super::{handover, restart};

/// Where a rollback stands, as the command follows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rollback {
    /// The version going back to.
    pub version: String,
    /// `waiting` (for agents), `restarting` (handed over) or `failed`.
    pub state: String,
    #[serde(default)]
    pub waiting_for: u32,
    /// Why it did not happen, when `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

static PROGRESS: Mutex<Option<Rollback>> = Mutex::new(None);

fn set(next: Option<Rollback>) {
    *PROGRESS.lock().unwrap_or_else(|e| e.into_inner()) = next;
}

/// The rollback under way, or the last one that failed.
pub fn progress() -> Option<Rollback> {
    PROGRESS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn record(version: &str, state: &str, waiting_for: u32, error: Option<String>) {
    set(Some(Rollback { version: version.to_string(), state: state.to_string(), waiting_for, error }));
}

/// Why an upgrade or another rollback cannot start now: a rollback is waiting for agents or has handed over.
pub fn busy() -> Option<String> {
    progress().filter(|p| matches!(p.state.as_str(), "waiting" | "restarting")).map(|p| format!("AgentMux is already going back to {}", p.version))
}

/// Stop a rollback that is still waiting for agents. Called with the restart's run lock held, which is what supersedes the wait.
pub(super) fn cancel_waiting() -> bool {
    let waiting = progress().is_some_and(|p| p.state == "waiting");
    if waiting {
        set(None);
    }
    waiting
}

/// Where `kind` would go back to: the install's folder and the version of the folder that was current before the last switch.
/// `floor` is the oldest version known to upgrade in place: a folder below it is not gone back to.
pub fn target(kind: &InstallKind, current: &str, floor: Option<&str>) -> Result<(PathBuf, String), String> {
    let base = match kind {
        InstallKind::HeadlessUser { base, .. } => base,
        InstallKind::HeadlessService { .. } => {
            return Err("the Windows service is changed with `agentmux service update`, from an administrator's terminal".to_string())
        }
        _ => return Err("this isn't a Headless install that can go back to an earlier version".to_string()),
    };
    let recorded = std::fs::read_to_string(base.join(UPGRADE_DIR).join(PREVIOUS_FILE)).unwrap_or_default();
    let version = recorded.trim().to_string();
    if version.is_empty() {
        return Err("there is no earlier version to go back to: this install has not been upgraded".to_string());
    }
    if version == current {
        return Err(format!("{version} is the version running now"));
    }
    if let Some(floor) = floor {
        if version_core(&version) < version_core(floor) {
            return Err(format!("{version} is older than {floor}, the oldest version this one can go back to"));
        }
    }
    if !crate::backend::update::download::is_staged_headless(&base.join(&version), &version) {
        return Err(format!("{} is gone, so there is nothing to go back to", base.join(&version).display()));
    }
    Ok((base.clone(), version))
}

/// What a rollback would go back to now, or why it cannot.
pub fn available() -> Result<String, String> {
    target(&check::install_kind(), &check::current_status().current, check::build_floor()).map(|(_, v)| v)
}

/// Start going back: wait for agents to finish their turns (not with `now`), then hand over to the helper. An upgrade that is
/// under way, or a rollback, comes first.
pub fn start(now: bool) -> Result<Rollback, String> {
    let status = check::current_status();
    let (_, version) = target(&check::install_kind(), &status.current, check::build_floor())?;
    if let Some(why) = crate::registry::shared_guard::beside_refusal(&version) {
        return Err(why);
    }
    if let Some(d) = status.download.as_ref().filter(|d| matches!(d.state.as_str(), "waiting" | "restarting")) {
        return Err(format!("AgentMux is already upgrading to {}", d.version));
    }
    let mut run = restart::run_lock();
    if let Some(why) = busy() {
        return Err(why);
    }
    *run += 1;
    let run_id = *run;
    record(&version, "waiting", 0, None);
    drop(run);
    tokio::spawn(go(run_id, version.clone(), now));
    Ok(Rollback { version, state: "waiting".into(), waiting_for: 0, error: None })
}

async fn go(run_id: u64, version: String, now: bool) {
    let told = |on: Vec<WaitingOn>, _stopping: Vec<String>| record(&version, "waiting", on.len() as u32, None);
    // The page of a Headless server stays open and keeps its unsaved text over the restart.
    let skip = restart::Skip { agents: now, unsaved: true, terminals: true, keyring: true };
    if !restart::wait_for_agents(run_id, skip, &version, told).await {
        return;
    }
    let failed = |why: String| {
        tracing::warn!(version = %version, %why, "rollback: did not start");
        restart::if_current(run_id, || record(&version, "failed", 0, Some(format!("The rollback to {version} did not start: {why}."))));
    };
    let kind = check::install_kind();
    let current = check::current_status().current;
    let mut plan = match handover::plan_here(&kind, &current, &version) {
        Ok(plan) => plan,
        Err(why) => return failed(why),
    };
    plan.rollback = true;
    if !restart::if_current(run_id, || record(&version, "restarting", 0, None)) {
        return;
    }
    tracing::info!(from = %plan.from, to = %plan.to, "rollback: handing over to the helper");
    let started = plan.clone();
    match tokio::task::spawn_blocking(move || handover::hand_over(&started)).await {
        Ok(Ok(())) => {}
        Ok(Err(why)) => return failed(why),
        Err(e) => return failed(format!("the hand-over stopped unexpectedly: {e}")),
    }
    // This server is stopping. If it is still here when the helper has given up on it, say what the helper said.
    let grace_ends = tokio::time::Instant::now() + restart::HEADLESS_GRACE;
    while tokio::time::Instant::now() < grace_ends {
        tokio::time::sleep(restart::POLL).await;
        if let Some(report) = handover::report_for(&plan) {
            failed(report.failure_line().unwrap_or_else(|| format!("the helper finished: {:?}", report.outcome)));
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::update::install::HeadlessManager;

    /// The record is one per process, shared by the tests that change it.
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn install(base: &std::path::Path) -> InstallKind {
        InstallKind::HeadlessUser { base: base.to_path_buf(), manager: HeadlessManager::Direct }
    }

    fn previous(base: &std::path::Path, version: &str) {
        std::fs::create_dir_all(base.join(UPGRADE_DIR)).unwrap();
        std::fs::write(base.join(UPGRADE_DIR).join(PREVIOUS_FILE), format!("{version}\n")).unwrap();
    }

    /// A version folder as the package lays it out.
    fn staged(base: &std::path::Path, version: &str) {
        let (cli, srv) = crate::backend::update::download::headless_programs();
        let dir = base.join(version);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::create_dir_all(dir.join("web")).unwrap();
        std::fs::write(dir.join("bin").join(cli), "x").unwrap();
        std::fs::write(dir.join("bin").join(srv), "x").unwrap();
        std::fs::write(dir.join("web").join("index.html"), "x").unwrap();
        std::fs::write(dir.join("VERSION"), version).unwrap();
    }

    #[test]
    fn it_goes_back_to_the_recorded_previous_version_and_says_why_it_cannot_otherwise() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let kind = install(base);
        let err = |floor| target(&kind, "0.60.55", floor).unwrap_err();
        assert!(err(None).contains("has not been upgraded"), "no record");
        previous(base, "0.60.54");
        assert!(err(None).contains("is gone"), "no folder");
        staged(base, "0.60.54");
        assert_eq!(target(&kind, "0.60.55", None).unwrap(), (base.to_path_buf(), "0.60.54".to_string()));
        assert!(target(&kind, "0.60.54", None).unwrap_err().contains("running now"));
        assert!(target(&kind, "0.60.55", Some("0.60.50")).is_ok());
        assert!(target(&kind, "0.60.55", Some("0.60.54")).is_ok(), "the floor itself is allowed");
        assert!(target(&kind, "0.60.55", Some("0.60.55")).unwrap_err().contains("oldest version"));
    }

    #[test]
    fn only_an_install_that_upgrades_itself_goes_back() {
        assert!(target(&InstallKind::Container, "0.60.55", None).unwrap_err().contains("isn't a Headless install"));
        let service = InstallKind::HeadlessService { base: PathBuf::from("C:/Program Files/AgentMux/Headless") };
        assert!(target(&service, "0.60.55", None).unwrap_err().contains("agentmux service update"));
    }

    #[test]
    fn a_rollback_that_waits_or_has_handed_over_holds_off_an_upgrade_and_another_rollback() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        record("0.60.54", "waiting", 1, None);
        assert_eq!(busy().as_deref(), Some("AgentMux is already going back to 0.60.54"));
        record("0.60.54", "restarting", 0, None);
        assert!(busy().is_some());
        record("0.60.54", "failed", 0, Some("no".into()));
        assert_eq!(busy(), None, "a rollback that failed holds nothing off");
        set(None);
        assert_eq!(busy(), None);
    }

    #[test]
    fn a_cancel_stops_only_a_rollback_that_is_waiting() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        record("0.60.54", "restarting", 0, None);
        assert!(!cancel_waiting());
        assert_eq!(progress().map(|p| p.state), Some("restarting".to_string()));
        record("0.60.54", "waiting", 2, None);
        assert!(cancel_waiting());
        assert_eq!(progress(), None);
    }
}

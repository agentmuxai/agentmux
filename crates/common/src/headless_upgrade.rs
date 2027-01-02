// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the server and the `agentmux upgrade-apply` helper share when an AgentMux Headless install upgrades itself
//! (`docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md` §6.2): the plan the server writes before it stops, the report
//! the helper writes when it is done, and the files they are kept in under `<base>/upgrade/`.
//!
//! The server writes the plan and starts the helper (`srv-core`, `update::handover`); the helper (`agentmux upgrade-apply`,
//! in the `agentmux` program) reads the plan, checks it, does the switch and writes the report. Neither side takes anything
//! from the network: the release was verified when it was staged.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The folder in `<base>` that holds a plan, its result and the helper's log.
pub const UPGRADE_DIR: &str = "upgrade";
pub const PLAN_FILE: &str = "plan.json";
pub const RESULT_FILE: &str = "result.json";
/// The name of the version folder that was current before the last switch: what `--rollback` goes back to.
pub const PREVIOUS_FILE: &str = "previous";
pub const HELPER_LOG: &str = "helper.log";
/// The exit code of `agentmux-srv update --offline` when the release is staged and the plan is written: the command that ran it carries the plan out.
pub const OFFLINE_STAGED_EXIT: i32 = 10;
/// The exit code of `agentmux-srv update --offline` for a Windows service install: the release is staged in the person's own
/// folder (not in the service's program folder, which only administrators write), and [`SERVICE_STAGED_FILE`] names it. The command
/// that ran it hands the last step to the installed program's `service update --from <folder>`, which checks a copy of it.
pub const OFFLINE_STAGED_SERVICE_EXIT: i32 = 11;
/// Under the person's `updates` folder: where a Windows service's next version is staged.
pub const SERVICE_STAGING_DIR: &str = "headless-service";
/// In [`SERVICE_STAGING_DIR`]: the path of the version folder last staged, one line.
pub const SERVICE_STAGED_FILE: &str = "staged-folder";

/// How the install starts its server, which is how the helper starts the new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Starter {
    Systemd,
    Launchd,
    /// The Windows logon task.
    Task,
    /// Started by hand: the helper runs the new program's `run`.
    Direct,
}

/// What the server writes before it hands over, and the only input of the helper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    /// The version running now: the folder name under `base`.
    pub from: String,
    /// The version to switch to: the folder name under `base`, already staged.
    pub to: String,
    /// The install's folder: `<base>/<version>/bin/agentmux` with a `current` link in it.
    pub base: PathBuf,
    pub starter: Starter,
    pub channel: String,
    /// The data root of the instance (`--home`), when it is not the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<PathBuf>,
    pub web_port: u16,
    /// The secret store the server runs on (`file` or `keychain`), for a server started by hand: its `--secret-store` is
    /// in no saved setting, so the new version is started with it. A service reads its saved settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_store: Option<String>,
    /// The `--public-origin` the server runs with, for the same reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_origin: Option<String>,
    /// The server that is about to stop.
    pub server_pid: u32,
    pub at_unix: u64,
    /// `to` is the recorded previous version (a rollback), so it may be older than `from`.
    #[serde(default)]
    pub rollback: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The new version answered.
    Ok,
    /// It did not, and the old version runs again.
    RolledBack,
    /// Nothing was switched (a refused plan, a server that did not stop), or the old version could not be started again.
    Failed,
}

/// What `result.json` says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub outcome: Outcome,
    pub from: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub finished_unix: u64,
}

impl Report {
    /// What the version panel says about an upgrade that did not finish; `None` for one that did.
    pub fn failure_line(&self) -> Option<String> {
        let why = self.reason.as_deref().unwrap_or("no reason was recorded");
        match self.outcome {
            Outcome::Ok => None,
            Outcome::RolledBack => Some(format!("The upgrade to {} did not finish: {why}. {} is running again.", self.to, self.from)),
            Outcome::Failed => Some(format!("The upgrade to {} did not finish: {why}", self.to)),
        }
    }
}

/// The program's file name inside a version's `bin` folder.
pub fn program_name() -> &'static str {
    if cfg!(windows) {
        "agentmux.exe"
    } else {
        "agentmux"
    }
}

/// The label of the one-shot launchd job that runs the helper for `plan` (macOS).
pub fn helper_label(plan: &Plan) -> String {
    format!("ai.agentmux.upgrade.{}", plan.at_unix)
}

#[cfg(unix)]
pub fn current_uid() -> u32 {
    // SAFETY: getuid has no preconditions.
    unsafe { libc::getuid() }
}

#[cfg(not(unix))]
pub fn current_uid() -> u32 {
    0
}

pub(crate) fn write_text(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// Write `text` to `<base>/upgrade/previous`, which names the version folder that was current before the last switch.
pub fn write_previous(base: &Path, text: &str) -> std::io::Result<()> {
    write_text(&base.join(UPGRADE_DIR).join(PREVIOUS_FILE), text)
}

pub fn write_plan(plan: &Plan) -> std::io::Result<PathBuf> {
    let dir = plan.base.join(UPGRADE_DIR);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(PLAN_FILE);
    write_text(&path, &serde_json::to_string_pretty(plan).map_err(std::io::Error::other)?)?;
    Ok(path)
}

pub fn read_plan(path: &Path) -> Result<Plan, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{} is not a plan: {e}", path.display()))
}

pub fn write_report(base: &Path, report: &Report) -> std::io::Result<()> {
    let dir = base.join(UPGRADE_DIR);
    std::fs::create_dir_all(&dir)?;
    write_text(&dir.join(RESULT_FILE), &serde_json::to_string_pretty(report).map_err(std::io::Error::other)?)
}

pub fn read_report(base: &Path) -> Option<Report> {
    serde_json::from_str(&std::fs::read_to_string(base.join(UPGRADE_DIR).join(RESULT_FILE)).ok()?).ok()
}

/// The plan of `base`, if there is one that can be read.
pub fn read_pending_plan(base: &Path) -> Option<Plan> {
    read_plan(&base.join(UPGRADE_DIR).join(PLAN_FILE)).ok()
}

/// Take the plan away, once its upgrade has an answer.
pub fn remove_plan(base: &Path) {
    let _ = std::fs::remove_file(base.join(UPGRADE_DIR).join(PLAN_FILE));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(base: &Path) -> Plan {
        Plan {
            from: "0.60.54".into(),
            to: "0.60.55".into(),
            base: base.to_path_buf(),
            starter: Starter::Systemd,
            channel: "headless".into(),
            home: Some(PathBuf::from("/data/am")),
            web_port: 7380,
            secret_store: None,
            public_origin: None,
            server_pid: 4242,
            at_unix: 1_000,
            rollback: false,
        }
    }

    #[test]
    fn the_plan_and_the_result_round_trip_and_the_wire_names_are_fixed() {
        let dir = tempfile::tempdir().unwrap();
        let p = plan(dir.path());
        let path = write_plan(&p).unwrap();
        assert_eq!(path, dir.path().join(UPGRADE_DIR).join(PLAN_FILE));
        assert_eq!(read_plan(&path).unwrap(), p);
        assert_eq!(read_pending_plan(dir.path()), Some(p.clone()));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"starter\": \"systemd\""), "{text}");
        let report = Report { outcome: Outcome::RolledBack, from: "0.60.54".into(), to: "0.60.55".into(), reason: Some("x".into()), finished_unix: 5 };
        write_report(dir.path(), &report).unwrap();
        assert_eq!(read_report(dir.path()), Some(report));
        assert!(std::fs::read_to_string(dir.path().join(UPGRADE_DIR).join(RESULT_FILE)).unwrap().contains("\"rolled_back\""));
        assert!(read_plan(&dir.path().join("nothing.json")).is_err());
        remove_plan(dir.path());
        assert_eq!(read_pending_plan(dir.path()), None);
    }

    #[test]
    fn a_plan_from_a_newer_program_with_extra_fields_still_reads() {
        let dir = tempfile::tempdir().unwrap();
        let mut value = serde_json::to_value(plan(dir.path())).unwrap();
        value["something_new"] = serde_json::json!(true);
        value.as_object_mut().unwrap().remove("rollback");
        std::fs::create_dir_all(dir.path().join(UPGRADE_DIR)).unwrap();
        let path = dir.path().join(UPGRADE_DIR).join(PLAN_FILE);
        std::fs::write(&path, value.to_string()).unwrap();
        assert!(!read_plan(&path).unwrap().rollback);
    }

    #[test]
    fn only_an_upgrade_that_did_not_finish_has_a_failure_line() {
        let report = |outcome, reason: Option<&str>| Report { outcome, from: "0.60.54".into(), to: "0.60.55".into(), reason: reason.map(String::from), finished_unix: 1 };
        assert_eq!(report(Outcome::Ok, None).failure_line(), None);
        assert_eq!(
            report(Outcome::RolledBack, Some("0.60.55 did not answer within 300 seconds")).failure_line().as_deref(),
            Some("The upgrade to 0.60.55 did not finish: 0.60.55 did not answer within 300 seconds. 0.60.54 is running again.")
        );
        assert_eq!(report(Outcome::Failed, None).failure_line().as_deref(), Some("The upgrade to 0.60.55 did not finish: no reason was recorded"));
    }
}

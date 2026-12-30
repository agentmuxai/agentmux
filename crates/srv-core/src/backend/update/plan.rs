// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What `agentmux update` shows before it asks (docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md section 5): the version,
//! the install found, its folder, what the upgrade stops, and the one thing that would refuse it. The server states it from
//! its own status, so the command prints what the server will do rather than a guess of its own.

use serde::{Deserialize, Serialize};

use super::check::AppUpdateStatus;
use super::install::{HeadlessManager, InstallKind};

/// Where the release's download stands, as the command follows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanDownload {
    pub version: String,
    /// `downloading`, `unpacking`, `ready`, `failed`, `waiting` or `restarting` (`check::DownloadStatus`).
    pub state: String,
    /// While `waiting`: how many agents are still in a turn.
    #[serde(default)]
    pub waiting_for: u32,
    /// While `waiting`: how many Editor files must be saved first, 0 when that couldn't be read; absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsaved_files: Option<u32>,
    /// While `waiting`: whether a command still running in a terminal is waited for.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub terminal_command: bool,
    /// While `waiting`: whether a locked keyring is waited for.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keyring_locked: bool,
    /// Why it failed, or why an upgrade that was handed over did not finish.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The plan, and the progress that follows it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct UpdatePlan {
    /// `available`, `up-to-date`, `local-build` or `unknown` (`check::AppUpdateStatus::state`).
    pub state: String,
    /// The version this server runs.
    pub current: String,
    /// The latest release, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest: Option<String>,
    /// The install's kind (`InstallKind::label`).
    pub install: String,
    /// The install's folder, when the kind has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// How the install starts, which is how the upgrade restarts it (`systemd`, `launchd`, `task` or `direct`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manager: Option<String>,
    /// Why this install cannot upgrade itself, with what to do instead; absent when it can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<String>,
    /// The version to install first when this one is older than the release upgrades from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_first: Option<String>,
    /// What agents left running that the restart stops, a line each.
    #[serde(default)]
    pub stopping: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download: Option<PlanDownload>,
    /// Other instances of this install still on an older version, as `<channel> runs <version>`: they move when restarted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub behind: Vec<String>,
    /// The version `--rollback` would go back to, when it can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollback_to: Option<String>,
    /// Why it cannot go back, when it cannot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollback_blocked: Option<String>,
    /// What the last upgrade or rollback that did not finish said, when this server started after one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
    /// A rollback under way, or the last one that failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollback: Option<super::rollback::Rollback>,
}

fn manager_word(manager: HeadlessManager) -> &'static str {
    match manager {
        HeadlessManager::Systemd => "systemd",
        HeadlessManager::Launchd => "launchd",
        HeadlessManager::Task => "task",
        HeadlessManager::Direct => "direct",
    }
}

fn unsaved(d: &super::check::DownloadStatus) -> Option<&super::check::WaitingOn> {
    d.waiting_on.iter().find(|w| w.why == super::unsaved_files::WHY)
}

fn download_of(d: &super::check::DownloadStatus) -> PlanDownload {
    let unsaved = unsaved(d);
    let terminal_command = d.waiting_on.iter().any(|w| w.why == super::terminal_work::WHY);
    let keyring_locked = d.waiting_on.iter().any(|w| w.why == super::restart::KEYRING_WHY);
    PlanDownload {
        version: d.version.clone(),
        state: d.state.clone(),
        // The list waited for also names the files, a locked keyring and a terminal's command, which are not agents.
        waiting_for: d.waiting_for.saturating_sub(u32::from(unsaved.is_some()) + u32::from(terminal_command) + u32::from(keyring_locked)),
        unsaved_files: unsaved.map(|w| w.files.unwrap_or(0)),
        terminal_command,
        keyring_locked,
        error: d.error.clone(),
    }
}

/// The plan for `status` on an install of `kind`; `stopping` is what the restart would stop now.
pub fn plan_of(status: &AppUpdateStatus, kind: &InstallKind, stopping: Vec<String>) -> UpdatePlan {
    let (folder, manager) = match kind {
        InstallKind::HeadlessUser { base, manager } => (Some(base.display().to_string()), Some(manager_word(*manager).to_string())),
        InstallKind::HeadlessService { base } => (Some(base.display().to_string()), None),
        _ => (None, None),
    };
    // The kinds that cannot upgrade themselves say why in the status; a status that can download has no reason.
    let blocked = status.download_blocked.clone().or_else(|| {
        (status.state == "available" && !status.can_download && status.install_first.is_none())
            .then(|| "this install cannot upgrade itself".to_string())
    });
    UpdatePlan {
        state: status.state.clone(),
        current: status.current.clone(),
        latest: status.latest.clone(),
        install: status.install.clone(),
        folder,
        manager,
        blocked,
        install_first: status.install_first.clone(),
        stopping,
        download: status.download.as_ref().map(download_of),
        ..UpdatePlan::default()
    }
}

/// The plan now. With `ask`, GitHub is asked first (at most every 30 seconds; a check that cannot reach it answers what the server
/// knew), as `App version` does; without, it is the status as it stands, which is what following an upgrade needs.
pub async fn plan(ask: bool) -> UpdatePlan {
    use super::check;
    let status = if ask { check::check_now().await.unwrap_or_else(|_| check::current_status()) } else { check::current_status() };
    let stopping = super::restart::stopping_now().await;
    let mut plan = plan_of(&status, &check::install_kind(), stopping);
    match super::rollback::available() {
        Ok(version) => plan.rollback_to = Some(version),
        Err(why) => plan.rollback_blocked = Some(why),
    }
    // What would keep the new version from starting, said before anything stops: the same words the click is refused with.
    if plan.blocked.is_none() && plan.state == "available" && plan.install_first.is_none() && status.can_download {
        plan.blocked = status.latest.as_deref().and_then(crate::registry::shared_guard::beside_refusal_recent);
    }
    if let Some(version) = plan.rollback_to.clone() {
        if let Some(why) = crate::registry::shared_guard::beside_refusal_recent(&version) {
            plan.rollback_to = None;
            plan.rollback_blocked = Some(why);
        }
    }
    if let InstallKind::HeadlessUser { base, .. } = check::install_kind() {
        plan.behind = super::behind::behind_now(&base);
    }
    plan.rollback = super::rollback::progress();
    plan.failure = super::handover::last_failure();
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn status(state: &str, can_download: bool) -> AppUpdateStatus {
        AppUpdateStatus {
            state: state.into(),
            current: "0.60.54".into(),
            latest: Some("0.60.55".into()),
            url: None,
            notes: None,
            published_at: None,
            checked_ms: 0,
            install: "headless-user".into(),
            asset: None,
            can_download,
            download_blocked: None,
            download: None,
            install_first: None,
            behind: Vec::new(),
            upgrade_notice: None,
            rev: 0,
        }
    }

    #[test]
    fn a_user_install_names_its_folder_and_how_it_restarts() {
        let kind = InstallKind::HeadlessUser { base: PathBuf::from("/home/p/.agentmux/headless"), manager: HeadlessManager::Systemd };
        let plan = plan_of(&status("available", true), &kind, vec!["Agent-1: a build".into()]);
        assert_eq!(plan.folder.as_deref(), Some("/home/p/.agentmux/headless"));
        assert_eq!(plan.manager.as_deref(), Some("systemd"));
        assert_eq!(plan.blocked, None);
        assert_eq!(plan.stopping, vec!["Agent-1: a build".to_string()]);
    }

    #[test]
    fn an_install_that_cannot_upgrade_itself_says_why() {
        let mut s = status("available", false);
        s.download_blocked = Some("This install can't upgrade itself where it is: in a container.".into());
        assert_eq!(plan_of(&s, &InstallKind::Container, Vec::new()).blocked.as_deref(), Some("This install can't upgrade itself where it is: in a container."));
        // A blocked install with no reason from the status still says it cannot.
        assert!(plan_of(&status("available", false), &InstallKind::Container, Vec::new()).blocked.is_some());
        // Nothing to block when there is nothing to upgrade to, or the release is below the floor (the floor says it).
        assert_eq!(plan_of(&status("up-to-date", false), &InstallKind::Container, Vec::new()).blocked, None);
        let mut s = status("available", false);
        s.install_first = Some("0.60.50".into());
        let plan = plan_of(&s, &InstallKind::Container, Vec::new());
        assert_eq!((plan.blocked, plan.install_first.as_deref()), (None, Some("0.60.50")));
    }

    #[test]
    fn the_download_is_carried_for_following_the_upgrade() {
        let mut s = status("available", true);
        s.download = Some(super::super::check::DownloadStatus {
            version: "0.60.55".into(),
            state: "waiting".into(),
            received: 0,
            total: 0,
            error: None,
            folder: None,
            installer: None,
            waiting_for: 2,
            waiting_on: Vec::new(),
            stopping: Vec::new(),
            not_confirmed_at: None,
            not_confirmed: None,
            ready_at: None,
        });
        let plan = plan_of(&s, &InstallKind::HeadlessOther, Vec::new());
        let expected = PlanDownload { version: "0.60.55".into(), state: "waiting".into(), waiting_for: 2, unsaved_files: None, terminal_command: false, keyring_locked: false, error: None };
        assert_eq!(plan.download, Some(expected.clone()));

        // A command in a terminal is waited for beside the agents, and is not one of them.
        let waited = |why: &str| super::super::check::WaitingOn { agent: String::new(), why: why.into(), cancel_in_s: None, files: None };
        let d = s.download.as_mut().unwrap();
        d.waiting_for = 3;
        d.waiting_on = vec![waited(super::super::terminal_work::WHY), waited("turn"), waited("turn")];
        let plan = plan_of(&s, &InstallKind::HeadlessOther, Vec::new());
        assert_eq!(plan.download, Some(PlanDownload { terminal_command: true, ..expected.clone() }));

        // So is a locked keyring.
        s.download.as_mut().unwrap().waiting_on = vec![waited(super::super::restart::KEYRING_WHY), waited("turn"), waited("turn")];
        let plan = plan_of(&s, &InstallKind::HeadlessOther, Vec::new());
        assert_eq!(plan.download, Some(PlanDownload { keyring_locked: true, ..expected }));
    }
}

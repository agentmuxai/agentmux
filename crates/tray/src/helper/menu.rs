// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Headless tray menu as data (`SPEC_HEADLESS_TRAY_2026_12_19.md` §2, §3).
//!
//! Deliberately short: the version heading, the status line, the update line (when a release is
//! known or staged), **Open in browser** (with the pending sign-in's confirm and cancel rows
//! directly below it), and **Stop AgentMux Headless**.

use crate::{MenuEntry, Tooltip};

use super::auth::UpdateStatus;

pub const OPEN_BROWSER: &str = "headless_open";
pub const CONFIRM_SIGNIN: &str = "headless_signin_confirm";
pub const CANCEL_SIGNIN: &str = "headless_signin_cancel";
pub const RESTART_UPDATE: &str = "headless_update_restart";
pub const STOP_HEADLESS: &str = "headless_stop";

/// The default channel name: only another channel is named in the heading.
pub const DEFAULT_CHANNEL: &str = "headless";

/// What the status line tells the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Starting,
    Running { working: u64, degraded: bool },
    NotAnswering,
}

impl Status {
    pub fn label(&self) -> String {
        match self {
            Status::Starting => "Starting…".to_string(),
            Status::NotAnswering => "Not answering".to_string(),
            Status::Running { working, degraded } => {
                let base = match working {
                    0 => "Running — idle".to_string(),
                    1 => "Running — 1 agent working".to_string(),
                    n => format!("Running — {n} agents working"),
                };
                if *degraded {
                    format!("{base} (degraded)")
                } else {
                    base
                }
            }
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(self, Status::Running { .. })
    }
}

/// The heading: `AgentMux Headless vX`, with the channel when it is not the default.
pub fn heading(version: &str, channel: &str) -> String {
    if channel.is_empty() || channel == DEFAULT_CHANNEL {
        format!("AgentMux Headless v{version}")
    } else {
        format!("AgentMux Headless ({channel}) v{version}")
    }
}

/// The update line of the menu (`SPEC_HEADLESS_TRAY_2026_12_19.md` §2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateLine {
    /// Up to date, unknown, or no update answer yet: no line.
    None,
    /// A newer release is known but not staged.
    Available { version: String },
    /// A newer release exists, but this install cannot apply its own update here.
    RunUpdate { version: String },
    /// The release is downloaded, verified and staged: **Restart to update to v*y*** is clickable.
    Ready { version: String },
    /// The restart is waiting (for agents, or for files to be saved) or under way.
    Updating { version: String },
}

impl UpdateLine {
    pub fn from_status(status: &UpdateStatus) -> UpdateLine {
        if status.state != "available" {
            return UpdateLine::None;
        }
        let Some(version) = status.latest.clone().filter(|v| !v.is_empty()) else {
            return UpdateLine::None;
        };
        if let Some(version) = status.updating_version() {
            return UpdateLine::Updating { version: version.to_string() };
        }
        if !status.can_download || status.download_blocked.is_some() {
            return UpdateLine::RunUpdate { version };
        }
        if status.download.as_ref().is_some_and(|d| d.state == "ready" && d.version == version) {
            return UpdateLine::Ready { version };
        }
        UpdateLine::Available { version }
    }

    pub fn label(&self) -> Option<String> {
        match self {
            UpdateLine::None => None,
            UpdateLine::Available { version } => Some(format!("Update available: v{version}")),
            UpdateLine::RunUpdate { version } => Some(format!("Update available: v{version} — run `agentmux update`")),
            UpdateLine::Ready { version } => Some(format!("Restart to update to v{version}")),
            UpdateLine::Updating { version } => Some(format!("Updating to v{version} — waiting to restart")),
        }
    }

    pub fn is_updating(&self) -> bool {
        matches!(self, UpdateLine::Updating { .. })
    }
}

/// Everything the menu shows for one moment.
pub struct MenuView<'a> {
    pub version: &'a str,
    pub channel: &'a str,
    pub status: &'a Status,
    pub update: &'a UpdateLine,
    /// The pending browser sign-in's check phrase, while it waits for the person's answer.
    pub pending_phrase: Option<&'a str>,
    /// Whether an **Open in browser** attempt is under way (its code minted, its browser yet to enter it).
    pub signin_in_progress: bool,
    /// A short line about the last refused/failed action (for example no browser could be opened).
    pub notice: Option<&'a str>,
}

pub fn menu(view: &MenuView<'_>) -> Vec<MenuEntry> {
    let running = view.status.is_running();
    let updating = view.update.is_updating();
    let mut out = vec![
        MenuEntry::heading(heading(view.version, view.channel)),
        MenuEntry::heading(view.status.label()),
    ];
    match view.update {
        UpdateLine::None => {}
        UpdateLine::Ready { version } => out.push(MenuEntry::Item {
            id: RESTART_UPDATE.to_string(),
            label: format!("Restart to update to v{version}"),
            enabled: running && !updating,
            checked: None,
        }),
        line => {
            if let Some(label) = line.label() {
                out.push(MenuEntry::heading(label));
            }
        }
    }
    if let Some(notice) = view.notice {
        out.push(MenuEntry::heading(notice));
    }
    out.push(MenuEntry::Separator);
    out.push(MenuEntry::Item {
        id: OPEN_BROWSER.to_string(),
        label: "Open in browser".to_string(),
        enabled: running && view.pending_phrase.is_none() && !view.signin_in_progress,
        checked: None,
    });
    if let Some(phrase) = view.pending_phrase {
        out.push(MenuEntry::item(CONFIRM_SIGNIN, format!("Confirm browser sign-in: {phrase}")));
        out.push(MenuEntry::item(CANCEL_SIGNIN, "Cancel"));
    }
    out.push(MenuEntry::Separator);
    out.push(MenuEntry::Item {
        id: STOP_HEADLESS.to_string(),
        label: "Stop AgentMux Headless".to_string(),
        enabled: running && !updating,
        checked: None,
    });
    out
}

/// The tooltip / accessible title: just the heading.
pub fn tooltip(version: &str, channel: &str) -> Tooltip {
    Tooltip { title: heading(version, channel), description: String::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_heading_names_the_version_and_only_a_non_default_channel() {
        assert_eq!(heading("0.60.88", "headless"), "AgentMux Headless v0.60.88");
        assert_eq!(heading("0.60.88", "dev"), "AgentMux Headless (dev) v0.60.88");
        assert_eq!(heading("0.60.88", ""), "AgentMux Headless v0.60.88");
        assert_eq!(tooltip("0.60.88", "headless").title, "AgentMux Headless v0.60.88");
        assert_eq!(tooltip("0.60.88", "dev").title, "AgentMux Headless (dev) v0.60.88");
    }

    #[test]
    fn the_status_line_counts_none_one_and_many_working_agents() {
        assert_eq!(Status::Starting.label(), "Starting…");
        assert_eq!(Status::NotAnswering.label(), "Not answering");
        assert_eq!(Status::Running { working: 0, degraded: false }.label(), "Running — idle");
        assert_eq!(Status::Running { working: 1, degraded: false }.label(), "Running — 1 agent working");
        assert_eq!(Status::Running { working: 2, degraded: false }.label(), "Running — 2 agents working");
        assert_eq!(Status::Running { working: 2, degraded: true }.label(), "Running — 2 agents working (degraded)");
        assert_eq!(Status::Running { working: 0, degraded: true }.label(), "Running — idle (degraded)");
    }

    fn labels(entries: &[MenuEntry]) -> Vec<String> {
        entries
            .iter()
            .map(|e| match e {
                MenuEntry::Item { label, .. } => label.clone(),
                MenuEntry::Submenu { label, .. } => label.clone(),
                MenuEntry::Separator => "---".to_string(),
            })
            .collect()
    }

    fn item(entries: &[MenuEntry], id: &str) -> (String, bool) {
        entries
            .iter()
            .find_map(|e| match e {
                MenuEntry::Item { id: i, label, enabled, .. } if i == id => Some((label.clone(), *enabled)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no item {id}"))
    }

    fn status() -> Status {
        Status::Running { working: 0, degraded: false }
    }

    #[test]
    fn the_menu_is_heading_status_separator_open_separator_stop() {
        let none = UpdateLine::None;
        let m = menu(&MenuView {
            version: "0.60.88",
            channel: "headless",
            status: &status(),
            update: &none,
            pending_phrase: None,
            signin_in_progress: false,
            notice: None,
        });
        assert_eq!(
            labels(&m),
            vec![
                "AgentMux Headless v0.60.88",
                "Running — idle",
                "---",
                "Open in browser",
                "---",
                "Stop AgentMux Headless",
            ]
        );
        assert_eq!(item(&m, OPEN_BROWSER), ("Open in browser".into(), true));
        assert_eq!(item(&m, STOP_HEADLESS), ("Stop AgentMux Headless".into(), true));
    }

    #[test]
    fn open_and_stop_are_disabled_while_starting_or_not_answering() {
        let none = UpdateLine::None;
        for status in [Status::Starting, Status::NotAnswering] {
            let m = menu(&MenuView { version: "1", channel: "headless", status: &status, update: &none, pending_phrase: None, signin_in_progress: false, notice: None });
            assert!(!item(&m, OPEN_BROWSER).1);
            assert!(!item(&m, STOP_HEADLESS).1);
        }
    }

    #[test]
    fn a_pending_sign_in_adds_the_confirm_phrase_and_cancel_below_open_in_browser() {
        let none = UpdateLine::None;
        let m = menu(&MenuView {
            version: "1",
            channel: "headless",
            status: &status(),
            update: &none,
            pending_phrase: Some("kela-mivo"),
            signin_in_progress: false,
            notice: None,
        });
        assert_eq!(
            labels(&m),
            vec![
                "AgentMux Headless v1",
                "Running — idle",
                "---",
                "Open in browser",
                "Confirm browser sign-in: kela-mivo",
                "Cancel",
                "---",
                "Stop AgentMux Headless",
            ]
        );
        assert!(!item(&m, OPEN_BROWSER).1, "one sign-in at a time");
        assert!(item(&m, CONFIRM_SIGNIN).1);
        assert!(item(&m, CANCEL_SIGNIN).1);
    }

    #[test]
    fn a_notice_is_shown_as_a_short_line_below_the_status() {
        let none = UpdateLine::None;
        let m = menu(&MenuView {
            version: "1",
            channel: "headless",
            status: &status(),
            update: &none,
            pending_phrase: None,
            signin_in_progress: false,
            notice: Some("Could not open a browser. Run `agentmux open --print` in a terminal."),
        });
        let labels = labels(&m);
        assert_eq!(labels[2], "Could not open a browser. Run `agentmux open --print` in a terminal.");
        assert!(item(&m, OPEN_BROWSER).1);
    }

    fn update_status(state: &str, latest: Option<&str>, can_download: bool, download: Option<(&str, &str)>) -> UpdateStatus {
        UpdateStatus {
            state: state.into(),
            latest: latest.map(str::to_string),
            can_download,
            download_blocked: None,
            download: download.map(|(version, state)| crate::helper::auth::UpdateDownload {
                version: version.into(),
                state: state.into(),
                error: None,
            }),
        }
    }

    #[test]
    fn the_update_line_moves_from_unknown_to_available_to_ready_to_updating() {
        assert_eq!(UpdateLine::from_status(&update_status("unknown", Some("0.60.89"), true, None)), UpdateLine::None);
        assert_eq!(UpdateLine::from_status(&update_status("up-to-date", Some("0.60.88"), true, None)), UpdateLine::None);
        assert_eq!(
            UpdateLine::from_status(&update_status("available", Some("0.60.89"), true, None)),
            UpdateLine::Available { version: "0.60.89".into() }
        );
        // Downloading is still not staged.
        assert_eq!(
            UpdateLine::from_status(&update_status("available", Some("0.60.89"), true, Some(("0.60.89", "downloading")))),
            UpdateLine::Available { version: "0.60.89".into() }
        );
        let ready = UpdateLine::from_status(&update_status("available", Some("0.60.89"), true, Some(("0.60.89", "ready"))));
        assert_eq!(ready, UpdateLine::Ready { version: "0.60.89".into() });
        assert_eq!(ready.label().as_deref(), Some("Restart to update to v0.60.89"));
        let waiting = UpdateLine::from_status(&update_status("available", Some("0.60.89"), true, Some(("0.60.89", "waiting"))));
        assert_eq!(waiting, UpdateLine::Updating { version: "0.60.89".into() });
        assert_eq!(waiting.label().as_deref(), Some("Updating to v0.60.89 — waiting to restart"));
        assert!(waiting.is_updating());
    }

    #[test]
    fn a_blocked_install_keeps_an_informational_line_naming_agentmux_update() {
        let mut blocked = update_status("available", Some("0.60.89"), false, None);
        blocked.download_blocked = Some("it runs as a Windows service".into());
        let line = UpdateLine::from_status(&blocked);
        assert_eq!(line, UpdateLine::RunUpdate { version: "0.60.89".into() });
        assert_eq!(line.label().as_deref(), Some("Update available: v0.60.89 — run `agentmux update`"));
    }

    #[test]
    fn a_ready_update_adds_a_clickable_restart_line_and_updating_disables_stop() {
        let ready = UpdateLine::Ready { version: "0.60.89".into() };
        let m = menu(&MenuView {
            version: "0.60.88",
            channel: "headless",
            status: &status(),
            update: &ready,
            pending_phrase: None,
            signin_in_progress: false,
            notice: None,
        });
        assert_eq!(
            labels(&m),
            vec![
                "AgentMux Headless v0.60.88",
                "Running — idle",
                "Restart to update to v0.60.89",
                "---",
                "Open in browser",
                "---",
                "Stop AgentMux Headless",
            ]
        );
        assert_eq!(item(&m, RESTART_UPDATE), ("Restart to update to v0.60.89".into(), true));
        assert!(item(&m, STOP_HEADLESS).1);

        let updating = UpdateLine::Updating { version: "0.60.89".into() };
        let m = menu(&MenuView {
            version: "0.60.88",
            channel: "headless",
            status: &status(),
            update: &updating,
            pending_phrase: None,
            signin_in_progress: false,
            notice: None,
        });
        assert_eq!(
            labels(&m),
            vec![
                "AgentMux Headless v0.60.88",
                "Running — idle",
                "Updating to v0.60.89 — waiting to restart",
                "---",
                "Open in browser",
                "---",
                "Stop AgentMux Headless",
            ]
        );
        assert!(!item(&m, STOP_HEADLESS).1, "no stopping the server while the restart waits");
        assert!(!m.iter().any(|e| matches!(e, MenuEntry::Item { id, .. } if id == RESTART_UPDATE)), "a second update cannot start");
    }
}

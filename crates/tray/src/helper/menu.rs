// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Headless tray menu as data (`SPEC_HEADLESS_TRAY_2026_12_19.md` §2, §3).
//!
//! Deliberately short: the version heading, the status line, **Open in browser** (with the pending
//! sign-in's confirm and cancel rows directly below it), and **Stop AgentMux Headless**. The update
//! line and its restart action are added by the update slice.

use crate::{MenuEntry, Tooltip};

pub const OPEN_BROWSER: &str = "headless_open";
pub const CONFIRM_SIGNIN: &str = "headless_signin_confirm";
pub const CANCEL_SIGNIN: &str = "headless_signin_cancel";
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

/// Everything the menu shows for one moment.
pub struct MenuView<'a> {
    pub version: &'a str,
    pub channel: &'a str,
    pub status: &'a Status,
    /// The pending browser sign-in's check phrase, while it waits for the person's answer.
    pub pending_phrase: Option<&'a str>,
    /// Whether an **Open in browser** attempt is under way (its code minted, its browser yet to enter it).
    pub signin_in_progress: bool,
    /// A short line about the last refused/failed action (for example no browser could be opened).
    pub notice: Option<&'a str>,
}

pub fn menu(view: &MenuView<'_>) -> Vec<MenuEntry> {
    let running = view.status.is_running();
    let mut out = vec![
        MenuEntry::heading(heading(view.version, view.channel)),
        MenuEntry::heading(view.status.label()),
    ];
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
        enabled: running,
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

    #[test]
    fn the_menu_is_heading_status_separator_open_separator_stop() {
        let m = menu(&MenuView {
            version: "0.60.88",
            channel: "headless",
            status: &Status::Running { working: 0, degraded: false },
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
        for status in [Status::Starting, Status::NotAnswering] {
            let m = menu(&MenuView { version: "1", channel: "headless", status: &status, pending_phrase: None, signin_in_progress: false, notice: None });
            assert!(!item(&m, OPEN_BROWSER).1);
            assert!(!item(&m, STOP_HEADLESS).1);
        }
    }

    #[test]
    fn a_pending_sign_in_adds_the_confirm_phrase_and_cancel_below_open_in_browser() {
        let m = menu(&MenuView {
            version: "1",
            channel: "headless",
            status: &Status::Running { working: 0, degraded: false },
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
        let m = menu(&MenuView {
            version: "1",
            channel: "headless",
            status: &Status::Running { working: 0, degraded: false },
            pending_phrase: None,
            signin_in_progress: false,
            notice: Some("Could not open a browser. Run `agentmux open --print` in a terminal."),
        });
        let labels = labels(&m);
        assert_eq!(labels[2], "Could not open a browser. Run `agentmux open --print` in a terminal.");
        assert!(item(&m, OPEN_BROWSER).1);
    }
}

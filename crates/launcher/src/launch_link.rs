// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A deep link the operating system started the launcher with: a person clicked `agentmux://…` in a web page, a mail
//! or a chat (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md R18, G4e; build 4). It is taken out of the
//! arguments the host gets, and handed over once:
//! - AgentMux is running: the launcher that lost the single-instance race sends it to the running host (`open_link`,
//!   `second_instance::forward_launch`) instead of asking for a new window.
//! - The link started AgentMux: the first host gets it in its environment (`AGENTMUX_OPEN_LINK`), and a host the
//!   launcher restarts later does not open it again.
//!
//! The host passes it to srv, whose guard decides what a link from another program may show.
//!
//! The operating system's registrations put the link after `--` (`agentmux.exe -- "%1"` on Windows, `-- %u` in the
//! Linux desktop entry): nothing after it is ever read as the launcher's own flag or passed on, so a link that carries
//! a quote (Windows quotes `%1` but doesn't escape one inside it) can't add a flag such as `--verify-update`.
//!
//! macOS hands a link to the running launcher by an Apple Event instead (`splash_mac`, `application:openURLs:`), the
//! one that started it too: [`from_os`] keeps it for the first host when none has started yet, like an argument.

use std::sync::{Mutex, MutexGuard};

/// The host reads it (`crates/cef/src/commands/deeplink_open.rs`).
pub(crate) const OPEN_LINK_ENV: &str = "AGENTMUX_OPEN_LINK";

/// Longer than any link the registry makes; srv's parser refuses what isn't a link.
const MAX_LINK: usize = 4096;

/// This launch's link, and whether a host was started yet: one lock, so a link that arrives while the first host
/// starts is either in its environment or handed back to forward, never neither.
#[derive(Debug, Default, PartialEq)]
struct Launch {
    link: Option<String>,
    host_started: bool,
}

impl Launch {
    /// The link the launcher was started with; one the operating system handed over first stays.
    fn started_with(&mut self, link: Option<String>) {
        self.link = self.link.take().or(link);
    }

    /// The link for the first host's environment; nothing for a later one.
    fn for_host(&mut self) -> Option<String> {
        let first = !std::mem::replace(&mut self.host_started, true);
        self.link.clone().filter(|_| first)
    }

    /// A link the operating system handed over: kept for the first host when none has started (and none is kept), else
    /// given back to forward to the running host.
    fn handed_over(&mut self, link: String) -> Option<String> {
        if self.host_started || self.link.is_some() {
            return Some(link);
        }
        self.link = Some(link);
        None
    }
}

static LAUNCH: Mutex<Launch> = Mutex::new(Launch { link: None, host_started: false });

fn launch() -> MutexGuard<'static, Launch> {
    LAUNCH.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether `arg` is a deep link: `agentmux://`, at most [`MAX_LINK`] bytes, no control characters.
pub(crate) fn is_link(arg: &str) -> bool {
    arg.get(..11).is_some_and(|s| s.eq_ignore_ascii_case("agentmux://")) && arg.len() <= MAX_LINK && !arg.chars().any(char::is_control)
}

/// Ends the launcher's own arguments; what follows is a link the operating system passes, and only that.
const SEPARATOR: &str = "--";

/// This process's arguments up to `--` (the program's name first): the only ones its own flags are read from.
pub(crate) fn own_args() -> Vec<String> {
    before_separator(std::env::args().collect())
}

fn before_separator(args: Vec<String>) -> Vec<String> {
    args.into_iter().take_while(|a| a != SEPARATOR).collect()
}

/// `args` without the deep link and without anything after `--`, and the link (the first one, before or after `--`;
/// the operating system passes one).
pub(crate) fn split(args: Vec<String>) -> (Vec<String>, Option<String>) {
    let link = args.iter().find(|a| is_link(a)).cloned();
    (before_separator(args).into_iter().filter(|a| !is_link(a)).collect(), link)
}

/// `args` without the deep link, which is kept for [`link`]: it is handed over on its own, never passed on as an
/// argument. Called once, by `main`.
pub(crate) fn take(args: Vec<String>) -> Vec<String> {
    let (rest, link) = split(args);
    launch().started_with(link);
    rest
}

/// This launch's link.
pub(crate) fn link() -> Option<String> {
    launch().link.clone()
}

/// The link for a host's environment: for the first host only.
pub(crate) fn for_host() -> Option<String> {
    launch().for_host()
}

/// A link the operating system handed this running launcher (macOS): None when it is kept for the first host, else
/// the link, to forward to the running host (`open_link`). Not a link: None.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn from_os(link: &str) -> Option<String> {
    let link = link.trim();
    if !is_link(link) {
        return None;
    }
    launch().handed_over(link.to_string())
}

/// Puts this launch's link in a host's environment, or makes sure an inherited one isn't there.
pub(crate) fn set_host_env(cmd: &mut tokio::process::Command) {
    match for_host() {
        Some(link) => cmd.env(OPEN_LINK_ENV, link),
        None => cmd.env_remove(OPEN_LINK_ENV),
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_link_is_taken_out_of_the_hosts_arguments() {
        let (rest, link) = split(args(&["--background", "agentmux://settings/recording", "--x"]));
        assert_eq!(rest, args(&["--background", "--x"]));
        assert_eq!(link.as_deref(), Some("agentmux://settings/recording"));
        let (rest, link) = split(args(&["--x"]));
        assert_eq!((rest, link), (args(&["--x"]), None));
    }

    #[test]
    fn nothing_after_the_separator_is_an_argument_but_the_link() {
        // `agentmux.exe -- "%1"` with a link that closes the quote: Windows splits the rest into arguments.
        let (rest, link) = split(args(&["--background", "--", "agentmux://help", "--verify-update", "1.0.0", "C:/x", "f"]));
        assert_eq!(rest, args(&["--background"]));
        assert_eq!(link.as_deref(), Some("agentmux://help"));
        let (rest, link) = split(args(&["--", "--verify-update", "1.0.0"]));
        assert_eq!((rest, link), (vec![], None));
        assert_eq!(before_separator(args(&["agentmux", "--", "agentmux://x", "--background"])), args(&["agentmux"]));
    }

    #[test]
    fn a_link_the_os_hands_over_goes_to_the_first_host_or_is_forwarded() {
        // Before any host: kept for the first host, which gets it once.
        let mut l = Launch::default();
        assert_eq!(l.handed_over("agentmux://help".into()), None);
        l.started_with(None);
        assert_eq!(l.for_host().as_deref(), Some("agentmux://help"));
        assert_eq!(l.for_host(), None, "a host the launcher restarts doesn't open it again");
        // A host is running: forwarded.
        assert_eq!(l.handed_over("agentmux://kanban".into()).as_deref(), Some("agentmux://kanban"));
        // A second link before any host: forwarded, the first stays.
        let mut l = Launch::default();
        l.started_with(Some("agentmux://help".into()));
        assert_eq!(l.handed_over("agentmux://kanban".into()).as_deref(), Some("agentmux://kanban"));
        assert_eq!(l.for_host().as_deref(), Some("agentmux://help"));
        // The OS's link came first: an argument doesn't replace it.
        let mut l = Launch::default();
        l.handed_over("agentmux://help".into());
        l.started_with(Some("agentmux://kanban".into()));
        assert_eq!(l.link.as_deref(), Some("agentmux://help"));
    }

    #[test]
    fn only_an_agentmux_link_is_one() {
        assert!(is_link("agentmux://help"));
        assert!(is_link("AGENTMUX://help"));
        for a in ["https://example.com", "agentmux:/help", "agentmux", "", "agentmux://a\nb"] {
            assert!(!is_link(a), "{a:?}");
        }
        assert!(!is_link(&format!("agentmux://help#{}", "a".repeat(MAX_LINK))));
    }
}

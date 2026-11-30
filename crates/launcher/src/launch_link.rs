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

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// The host reads it (`crates/cef/src/commands/deeplink_open.rs`).
pub(crate) const OPEN_LINK_ENV: &str = "AGENTMUX_OPEN_LINK";

/// Longer than any link the registry makes; srv's parser refuses what isn't a link.
const MAX_LINK: usize = 4096;

static LINK: OnceLock<Option<String>> = OnceLock::new();
static HANDED_TO_HOST: AtomicBool = AtomicBool::new(false);

/// Whether `arg` is a deep link: `agentmux://`, at most [`MAX_LINK`] bytes, no control characters.
pub(crate) fn is_link(arg: &str) -> bool {
    arg.get(..11).is_some_and(|s| s.eq_ignore_ascii_case("agentmux://")) && arg.len() <= MAX_LINK && !arg.chars().any(char::is_control)
}

/// `args` without the deep link, and the link (the first one; the operating system passes one).
pub(crate) fn split(args: Vec<String>) -> (Vec<String>, Option<String>) {
    let link = args.iter().find(|a| is_link(a)).cloned();
    (args.into_iter().filter(|a| !is_link(a)).collect(), link)
}

/// `args` without the deep link, which is kept for [`link`]: it is handed over on its own, never passed on as an
/// argument. Called once, by `main`.
pub(crate) fn take(args: Vec<String>) -> Vec<String> {
    let (rest, link) = split(args);
    let _ = LINK.set(link);
    rest
}

/// This launch's link.
pub(crate) fn link() -> Option<&'static str> {
    LINK.get().and_then(|l| l.as_deref())
}

/// The link for a host's environment: for the first host only.
pub(crate) fn for_host() -> Option<&'static str> {
    link().filter(|_| !HANDED_TO_HOST.swap(true, Ordering::SeqCst))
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
    fn only_an_agentmux_link_is_one() {
        assert!(is_link("agentmux://help"));
        assert!(is_link("AGENTMUX://help"));
        for a in ["https://example.com", "agentmux:/help", "agentmux", "", "agentmux://a\nb"] {
            assert!(!is_link(a), "{a:?}");
        }
        assert!(!is_link(&format!("agentmux://help#{}", "a".repeat(MAX_LINK))));
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether a process was started by the person at this Mac, by what its parents show. It is taken for theirs only on
//! something that shows it, never because nothing speaks against it: the process is on a terminal, no AgentMux server is
//! above it, and one of its parents is
//!
//! - Apple's Terminal, at its place on the system volume and signed by Apple, or
//! - the system's ssh server, run by root.
//!
//! tmux, screen, an editor's terminal and any other terminal app leave it unshown: the caller knows this server's own
//! terminal panes.
//!
//! The decision is [`shows_person`], over what [`read`] gathered, so its tests need no Mac.

use std::path::{Path, PathBuf};

use crate::server::local_session::Proof;

/// Where Apple's Terminal is, on the system volume.
const TERMINAL: &str = "/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal";
/// The system's ssh server, which lets a person in over the network.
const SSH_SERVERS: [&str; 2] = ["/usr/sbin/sshd", "/usr/libexec/sshd-session"];

/// What is read about one process of a chain.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Seen {
    pid: u32,
    name: String,
    /// It has a controlling terminal. Read for the first process of the chain only.
    tty: bool,
    /// Run by root.
    root: bool,
    /// Its program's path, empty when the system won't say.
    program: PathBuf,
    /// It is Apple's Terminal: at its place, and signed by Apple as that.
    apple_terminal: bool,
}

/// What in `chain` (a process and its parents, nearest first) shows that the person started its first process. A chain that
/// can't be read shows nothing.
#[cfg(target_os = "macos")]
pub(super) fn shown(chain: &[u32]) -> Option<Proof> {
    shows_person(&read(chain)?, std::process::id())
}

/// The decision for one chain, by the server whose pid is `srv`.
fn shows_person(chain: &[Seen], srv: u32) -> Option<Proof> {
    let (sender, parents) = chain.split_first()?;
    let below_a_server = chain.iter().any(|p| p.pid == srv) || parents.iter().any(|p| p.name.starts_with("agentmux-srv"));
    if !sender.tty || below_a_server {
        return None;
    }
    if parents.iter().any(|p| p.apple_terminal) {
        return Some(Proof::Terminal);
    }
    parents.iter().any(|p| p.root && SSH_SERVERS.iter().any(|s| p.program == Path::new(s))).then_some(Proof::Ssh)
}

/// What is read about each process of `chain`, or `None` when one of them can't be read.
#[cfg(target_os = "macos")]
fn read(chain: &[u32]) -> Option<Vec<Seen>> {
    const APPLE_TERMINAL: &str = "anchor apple and identifier \"com.apple.Terminal\"";
    let all = agentmux_procstats::snapshot().ok()?;
    let one = |(at, pid): (usize, &u32)| {
        let name = all.iter().find(|p| p.pid == *pid)?.name.clone();
        let program = agentmux_procstats::program_path(*pid).unwrap_or_default();
        Some(Seen {
            pid: *pid,
            name,
            tty: at == 0 && agentmux_procstats::has_terminal(*pid)?,
            root: agentmux_procstats::is_root(*pid)?,
            apple_terminal: program == Path::new(TERMINAL) && agentmux_srv_core::backend::macos_signature::runs_signed_as(*pid, APPLE_TERMINAL),
            program,
        })
    };
    chain.iter().enumerate().map(one).collect()
}

#[cfg(test)]
#[path = "tests/person_run_macos_tests.rs"]
mod tests;

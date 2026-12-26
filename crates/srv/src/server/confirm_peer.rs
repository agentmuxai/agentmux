// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where the process that sends a headless sign-in's confirm, or asks for an upgrade, stands. Both are the person's own act, so
//! they are taken only from a process that is found and is shown to be the person's:
//!
//! - one in an agent's process tree is the agent's, and so is one in a terminal that is an agent's: its pane's shell drawer, or
//!   a terminal pane it opened;
//! - one in the person's own terminal pane, and the tray helper this server started, are the person's;
//! - on Linux any other is the person's when its parents or its control group show it (`person_run`: a terminal, the
//!   desktop, ssh), then an agent's when it carries an agent's environment, then the person's when a client of theirs is
//!   attached to the tmux it runs in (or to the one that client runs in, and so on), and unknown otherwise;
//! - on macOS any other is the person's when its parents show it (`person_run_macos`: Apple's Terminal, ssh), then an
//!   agent's when it is in an agent's process tree, and unknown otherwise;
//! - on Linux and macOS an ssh session is not taken while this computer has an ssh connection to itself open
//!   (`ssh_from_here`);
//! - on Windows any other is the person's when it is in no agent's process tree.
//!
//! One whose process cannot be found (the lookup failed, or the peer is not on IPv4 loopback) and one that came through a proxy
//! or a tunnel (it carries forwarding headers) are unknown. What is not the person's is refused, and the refusal says what
//! works. Every confirm is recorded by [`super::local_session`].

#[cfg(target_os = "linux")]
#[path = "person_run.rs"]
mod person_run;

#[cfg(target_os = "linux")]
#[path = "own_run.rs"]
pub(crate) mod own_run;

#[cfg(any(target_os = "macos", test))]
#[path = "person_run_macos.rs"]
mod person_run_macos;

use super::local_session::{ConfirmHow, Proof};
use super::AppState;
use crate::backend::process_tracker::registry::AgentProcessRegistry;

pub(crate) use agentmux_srv_core::backend::conn_info::{with_plain_peer, Conn};

/// What an agent that sent a confirm is told.
pub(crate) const REFUSED_TEXT: &str = "this confirm is the person's own answer to their sign-in: ask the person to answer it in their terminal";

/// Where the person's own command is taken for theirs, for the sentences about one that was not.
#[cfg(target_os = "linux")]
macro_rules! persons_terminal {
    () => {
        "a terminal they logged in to (a plain ssh login or tmux, not mosh, GNU screen or zellij)"
    };
}
#[cfg(not(target_os = "linux"))]
macro_rules! persons_terminal {
    () => {
        "their own terminal"
    };
}
pub(crate) use persons_terminal;

/// What each refusal adds on macOS: where a run is shown to be the person's.
#[cfg(target_os = "macos")]
macro_rules! on_this_mac {
    () => {
        ". On a Mac that is Terminal, an ssh session or an AgentMux terminal pane, not tmux, screen or an editor's terminal"
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! on_this_mac {
    () => {
        ""
    };
}
pub(super) use on_this_mac;

/// What is told when the confirm's sender could not be found, or came through a proxy: it was not taken, and the person's own
/// terminal on this machine, or their own browser on the printed address and code, still works.
pub(crate) const UNKNOWN_TEXT: &str = concat!(
    "this confirm could not be tied to the person's own terminal on this machine, so it was not taken: the person runs `agentmux-srv open` here in ",
    persons_terminal!(),
    ", or opens the printed address and code in their own browser",
    on_this_mac!()
);

/// What is told when an ssh session was not taken because of an ssh connection from this computer to itself.
macro_rules! ssh_from_here {
    () => {
        "an ssh connection from this computer to itself is open, or that could not be checked, so this ssh session was not taken as the person's: "
    };
}
pub(crate) const SSH_FROM_HERE_TEXT: &str = concat!(ssh_from_here!(), "close that connection, or use an AgentMux terminal pane");
/// For a sign-in's confirm, which the browser answers too: before the first sign-in there may be no pane to use.
pub(crate) const SSH_FROM_HERE_CONFIRM_TEXT: &str = concat!(ssh_from_here!(), "the person closes that connection, uses an AgentMux terminal pane, or opens the printed address and code in their own browser");

/// The text of a confirm that was not taken.
pub(crate) fn refusal_text(how: &ConfirmHow) -> &'static str {
    match how {
        ConfirmHow::Refused(_) => REFUSED_TEXT,
        ConfirmHow::SshFromHere => SSH_FROM_HERE_CONFIRM_TEXT,
        _ => UNKNOWN_TEXT,
    }
}

/// Whether the request came through a proxy or a tunnel, by the headers one adds. The real client sends none of them.
pub(crate) fn is_forwarded(headers: &axum::http::HeaderMap) -> bool {
    ["forwarded", "x-forwarded-for", "x-forwarded-host", "x-forwarded-proto", "x-real-ip", "via"].iter().any(|h| headers.contains_key(*h))
}

/// How the confirm that arrived on `conn` was sent. It reads the process table, so it runs off the async threads.
pub(crate) async fn classify(state: &AppState, conn: Conn, forwarded: bool) -> ConfirmHow {
    if forwarded {
        return ConfirmHow::Forwarded;
    }
    let state = state.clone();
    tokio::task::spawn_blocking(move || classify_now(&state, conn)).await.unwrap_or(ConfirmHow::Unknown)
}

fn classify_now(state: &AppState, conn: Conn) -> ConfirmHow {
    #[cfg(test)]
    if let Some(how) = hook::take() {
        return how;
    }
    let Some(server) = conn.local else { return ConfirmHow::Unknown };
    let Some(pid) = super::peer_process::owner_of(conn.peer, server) else { return ConfirmHow::Unknown };
    let Some(registry) = crate::backend::process_tracker::registry::global() else { return ConfirmHow::Unknown };
    classify_pid(state, &registry, pid)
}

/// How a confirm sent by process `pid` was sent.
fn classify_pid(state: &AppState, registry: &AgentProcessRegistry, pid: u32) -> ConfirmHow {
    let Some(chain) = ancestors_of(pid) else { return ConfirmHow::Unknown };
    if let Some(how) = whose(state, registry, &chain) {
        return how;
    }
    // A tmux server has left its parents: what it runs is the person's when a client of theirs is attached to it.
    #[cfg(target_os = "linux")]
    {
        let here = person_run::Here::of_this_server();
        let from_here = std::cell::Cell::new(false);
        let client_of = |client: &[u32]| {
            let how = whose(state, registry, client);
            from_here.set(from_here.get() || how == Some(ConfirmHow::SshFromHere));
            how
        };
        if attached_by_the_person(chain, |chain| person_run::tmux_server(chain, &here), person_run::clients_of, client_of) {
            return ConfirmHow::Outside(Proof::Tmux);
        }
        if from_here.get() {
            return ConfirmHow::SshFromHere;
        }
    }
    if cfg!(any(target_os = "linux", target_os = "macos")) {
        return ConfirmHow::Unknown;
    }
    ConfirmHow::Outside(Proof::NoAgentsTree)
}

/// How many tmux servers are asked about for one confirm.
#[cfg(target_os = "linux")]
const TMUX_SERVERS: usize = 16;

/// Whether a client that is the person's is attached to the tmux `chain` runs in. A client that runs in a tmux itself, and is
/// not told otherwise by `whose`, is as much the person's as that tmux is, however deep they are nested; an agent's client
/// shows nothing. Each server is asked about once, so servers attached to each other come to an end, and past
/// [`TMUX_SERVERS`] of them the answer is no.
#[cfg(target_os = "linux")]
fn attached_by_the_person(
    chain: Vec<u32>,
    server_of: impl Fn(&[u32]) -> Option<u32>,
    clients_of: impl Fn(u32, &[u32]) -> Vec<Vec<u32>>,
    whose: impl Fn(&[u32]) -> Option<ConfirmHow>,
) -> bool {
    let mut asked = Vec::new();
    let mut open = std::collections::VecDeque::from([chain]);
    while let Some(chain) = open.pop_front() {
        let Some(server) = server_of(&chain).filter(|server| !asked.contains(server)) else { continue };
        if asked.len() == TMUX_SERVERS {
            return false;
        }
        asked.push(server);
        for client in clients_of(server, &chain) {
            match whose(&client) {
                Some(how) if how.is_taken() => return true,
                Some(_) => {}
                None => open.push_back(client),
            }
        }
    }
    false
}

/// Whose process the first of `chain` is, by the chain itself: what [`shown`] says, then an agent's when it is in the agent's
/// tree or carries its environment.
fn whose(state: &AppState, registry: &AgentProcessRegistry, chain: &[u32]) -> Option<ConfirmHow> {
    // What an ssh connection from here takes away is still an agent's when the chain says so.
    let by_parents = shown(state, registry, chain);
    if by_parents.as_ref().is_some_and(|how| *how != ConfirmHow::SshFromHere) {
        return by_parents;
    }
    if let Some(block) = registry.agent_block_holding(chain) {
        return Some(refused(state, block));
    }
    #[cfg(target_os = "linux")]
    if let Some(block) = registry.agent_block_in_environment(chain) {
        return Some(refused(state, block));
    }
    by_parents
}

/// Whose process the first of `chain` is, where something shows it.
fn shown(state: &AppState, registry: &AgentProcessRegistry, chain: &[u32]) -> Option<ConfirmHow> {
    // By how the process was started: a copy of an agent's environment does not put it in the agent's tree.
    if let Some(block) = registry.agent_block_by_origin(chain) {
        return Some(refused(state, block));
    }
    if let Some(block) = registry.terminal_block_of(chain) {
        return Some(match agent_with_terminal(state, &block) {
            Some(agent) => ConfirmHow::Refused(format!("agent:{agent}")),
            None => ConfirmHow::Outside(Proof::OwnPane),
        });
    }
    if chain.first().is_some_and(|pid| crate::tray_helper::is_helper(*pid)) {
        return Some(ConfirmHow::Outside(Proof::Tray));
    }
    #[cfg(target_os = "linux")]
    if let Some(proof) = person_run::shown(chain, &person_run::Here::of_this_server()) {
        let through_ssh = person_run::through_ssh(chain);
        return Some(unless_from_here(proof, through_ssh, agentmux_srv_core::backend::ssh_from_here::open));
    }
    #[cfg(target_os = "macos")]
    if let Some(proof) = person_run_macos::shown(chain) {
        return Some(unless_from_here(proof, false, agentmux_srv_core::backend::ssh_from_here::open));
    }
    None
}

/// What `proof` comes to. One of an ssh session, or for a run below an ssh server, is not taken while `from_here` says that
/// this computer has an ssh connection to itself.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn unless_from_here(proof: Proof, through_ssh: bool, from_here: impl FnOnce() -> bool) -> ConfirmHow {
    if (proof == Proof::Ssh || through_ssh) && from_here() {
        return ConfirmHow::SshFromHere;
    }
    ConfirmHow::Outside(proof)
}

fn refused(state: &AppState, block: String) -> ConfirmHow {
    let agent = crate::identity::resolver::block_agent_id(&state.mstore, &block).unwrap_or(block);
    ConfirmHow::Refused(format!("agent:{agent}"))
}

/// The agent a terminal is for: the one whose pane it is the shell drawer of, or the one that opened it.
fn agent_with_terminal(state: &AppState, block: &str) -> Option<String> {
    let get = |id: &str| state.mstore.get::<crate::backend::obj::Block>(id).ok().flatten();
    let drawer_of = get(block).and_then(|b| b.parentoref.strip_prefix("block:").map(str::to_string)).filter(|pane| {
        crate::identity::resolver::block_agent_id(&state.mstore, pane).is_some()
            || get(pane).is_some_and(|b| b.meta.get("view").and_then(|v| v.as_str()) == Some("agent"))
    });
    match drawer_of {
        Some(pane) => Some(crate::identity::resolver::block_agent_id(&state.mstore, &pane).unwrap_or(pane)),
        None => super::pane_openers::opener_of(block),
    }
}

/// `pid` and its parents, nearest first, as the process table records them (a parent that started after its child is a
/// reused id and ends the chain).
pub(crate) fn with_ancestors(pid: u32) -> Vec<u32> {
    ancestors_of(pid).unwrap_or_else(|| vec![pid])
}

/// [`with_ancestors`], or `None` when the process table could not be read (the chain is then not known, not just short).
pub(crate) fn ancestors_of(pid: u32) -> Option<Vec<u32>> {
    let mut chain = vec![pid];
    let all = agentmux_procstats::snapshot().ok()?;
    let mut current = all.iter().find(|p| p.pid == pid);
    while let Some(p) = current {
        let Some(parent) = p.ppid.and_then(|pp| all.iter().find(|q| q.pid == pp)) else { break };
        if !p.is_child_of(parent) || chain.contains(&parent.pid) || chain.len() >= 64 {
            break;
        }
        chain.push(parent.pid);
        current = Some(parent);
    }
    Some(chain)
}

/// What a test makes the next confirm's classification: no process lookup, no tracker.
#[cfg(test)]
pub(crate) mod hook {
    use super::ConfirmHow;
    use std::sync::Mutex;

    static NEXT: Mutex<Option<ConfirmHow>> = Mutex::new(None);

    pub(crate) fn set(how: ConfirmHow) {
        *NEXT.lock().unwrap_or_else(|e| e.into_inner()) = Some(how);
    }

    pub(super) fn take() -> Option<ConfirmHow> {
        NEXT.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "tests/tmux_stand.rs"]
mod tmux_stand;

#[cfg(all(test, unix))]
#[path = "tests/confirm_peer_tests.rs"]
mod tests;

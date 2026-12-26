// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether the person started this very command, asked by the command itself: `agentmux update` while no server runs, on
//! Linux. The rule is the one a server goes by ([`super::person_run`]), and one more place counts here and only here: the
//! shell a container was started with ([`in_the_first_shell`]), while no AgentMux server runs on the machine.

use super::super::local_session::{ConfirmHow, Proof};
use super::person_run::{self, Here};
use super::{ancestors_of, attached_by_the_person, unless_from_here};

/// Why this run is not taken for the person's, and what works; none when it is theirs.
pub(crate) fn refusal() -> Option<String> {
    refusal_of(&own_run(), &user())
}

fn refusal_of(how: &ConfirmHow, user: &str) -> Option<String> {
    let why = match how {
        how if how.is_taken() => return None,
        ConfirmHow::SshFromHere => {
            return Some("an ssh connection from this computer to itself is open, or that could not be checked, so this ssh session was not taken as the person's and nothing was changed: close that connection and run it again".to_string())
        }
        ConfirmHow::Refused(_) => "this ran in an agent's environment",
        _ => "this could not be tied to the person's own terminal on this machine",
    };
    Some(format!(
        "{why}, so nothing was changed: the person runs `agentmux update` in {}. In a shell that no login \
         opened (AWS Session Manager, say), `sudo login -f {user}` opens one. In a container, use `docker exec`; in WSL, a user that \
         is not root. `agentmux update --check` works anywhere",
        super::persons_terminal!()
    ))
}

fn user() -> String {
    // SAFETY: getpwuid's entry is read before anything else can ask for one; this command has one thread that does.
    let name = unsafe {
        let entry = libc::getpwuid(libc::geteuid());
        (!entry.is_null()).then(|| std::ffi::CStr::from_ptr((*entry).pw_name).to_string_lossy().into_owned())
    };
    name.unwrap_or_else(|| "<user>".to_string())
}

fn own_run() -> ConfirmHow {
    let Some(chain) = ancestors_of(std::process::id()) else { return ConfirmHow::Unknown };
    let here = Here::with_no_server();
    if let Some(how) = whose(&chain, &here) {
        return how;
    }
    let from_here = std::cell::Cell::new(false);
    let client_of = |client: &[u32]| {
        let how = whose(client, &here);
        from_here.set(from_here.get() || how == Some(ConfirmHow::SshFromHere));
        how
    };
    // Of a tmux the run is in, every client is looked at: one with an agent's environment decides for all.
    let agents_too = std::cell::Cell::new(false);
    let clients_of = |server: u32, chain: &[u32]| {
        let clients = person_run::clients_of(server, chain);
        agents_too.set(agents_too.get() || clients.iter().any(|client| client.iter().any(|pid| of_an_agent(*pid))));
        clients
    };
    let attached = attached_by_the_person(chain.clone(), |chain| person_run::tmux_server(chain, &here), clients_of, client_of);
    if agents_too.get() {
        return ConfirmHow::Refused("agent".to_string());
    }
    if attached {
        return ConfirmHow::Outside(Proof::Tmux);
    }
    if from_here.get() {
        return ConfirmHow::SshFromHere;
    }
    let first_shell = || standing(std::process::id()).zip(standing(1)).is_some_and(|(run, first)| in_the_first_shell(&run, &first));
    if !person_run::below_any_server(&chain, &here) && !a_server_runs() && first_shell() {
        return ConfirmHow::Outside(Proof::Terminal);
    }
    ConfirmHow::Unknown
}

/// Whose the first of `chain` is: an agent's when any of `chain` carries an agent's environment, else by its parents.
fn whose(chain: &[u32], here: &Here) -> Option<ConfirmHow> {
    an_agents_or(chain, of_an_agent, || {
        let proof = person_run::shown(chain, here)?;
        Some(unless_from_here(proof, person_run::through_ssh(chain), agentmux_srv_core::backend::ssh_from_here::open))
    })
}

/// Whether process `pid` was started with an agent's environment.
fn of_an_agent(pid: u32) -> bool {
    std::fs::read(format!("/proc/{pid}/environ")).is_ok_and(|environ| names_an_agent(&environ))
}

fn an_agents_or(chain: &[u32], of_an_agent: impl Fn(u32) -> bool, by_its_parents: impl FnOnce() -> Option<ConfirmHow>) -> Option<ConfirmHow> {
    if chain.iter().any(|pid| of_an_agent(*pid)) {
        return Some(ConfirmHow::Refused("agent".to_string()));
    }
    by_its_parents()
}

/// Whether an AgentMux server runs on this machine, of any channel. Yes when the processes can't be listed.
fn a_server_runs() -> bool {
    let Ok(all) = agentmux_procstats::snapshot() else { return true };
    all.iter().any(|p| p.pid != std::process::id() && is_a_running_server(&p.name, || standing(p.pid).is_some_and(|s| s.ended)))
}

/// `ended`: the process is over and only waits to be collected.
fn is_a_running_server(name: &str, ended: impl FnOnce() -> bool) -> bool {
    name.starts_with("agentmux-srv") && !ended()
}

/// Whether a process's environment is one an agent was given.
fn names_an_agent(environ: &[u8]) -> bool {
    environ.split(|b| *b == 0).any(|entry| entry.strip_prefix(b"AGENTMUX_AGENT_ID=").is_some_and(|id| !id.is_empty()))
}

/// Where a process stands on its terminal, from `/proc/<pid>/stat`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Standing {
    name: String,
    /// It is over and only waits to be collected.
    ended: bool,
    group: i32,
    session: i32,
    /// The controlling terminal; 0 for none.
    tty: i64,
    /// The process group in that terminal's foreground.
    foreground: i32,
}

fn standing(pid: u32) -> Option<Standing> {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).ok().and_then(|stat| Standing::parse(&stat))
}

impl Standing {
    /// The name may hold any character, so the fields are counted from its last parenthesis: state, ppid, pgrp, session,
    /// tty_nr, tpgid.
    fn parse(stat: &str) -> Option<Self> {
        let (open, close) = (stat.find('(')?, stat.rfind(')')?);
        let rest: Vec<&str> = stat.get(close + 1..)?.split_whitespace().collect();
        Some(Standing {
            name: stat.get(open + 1..close)?.to_string(),
            ended: *rest.first()? == "Z",
            group: rest.get(2)?.parse().ok()?,
            session: rest.get(3)?.parse().ok()?,
            tty: rest.get(4)?.parse().ok()?,
            foreground: rest.get(5)?.parse().ok()?,
        })
    }
}

/// Whether `run` was typed in the shell its container was started with (`docker run -it`): it is in the foreground of pid 1's
/// terminal and in pid 1's session, and pid 1 is a shell, or the bare init that a container's runtime puts above one.
fn in_the_first_shell(run: &Standing, first: &Standing) -> bool {
    starts_a_shell(&first.name) && run.tty != 0 && run.tty == first.tty && run.session == first.session && run.group == run.foreground
}

fn starts_a_shell(pid_1: &str) -> bool {
    const SHELLS: [&str; 7] = ["bash", "sh", "dash", "ash", "zsh", "fish", "busybox"];
    const BARE_INITS: [&str; 4] = ["docker-init", "podman-init", "tini", "catatonit"];
    SHELLS.contains(&pid_1) || BARE_INITS.contains(&pid_1)
}

#[cfg(test)]
#[path = "tests/own_run_tests.rs"]
mod tests;

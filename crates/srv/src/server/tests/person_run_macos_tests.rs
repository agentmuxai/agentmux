// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What shows that a run on a Mac is the person's, on made-up chains, and on a real chain where the tests run on a Mac.

use super::*;

/// The pid of the server that judges, in no chain below unless a test puts it there.
const SRV: u32 = 9000;

fn process(pid: u32, name: &str, program: &str) -> Seen {
    Seen { pid, name: name.into(), program: program.into(), ..Seen::default() }
}

fn sender() -> Seen {
    Seen { tty: true, ..process(50, "agentmux-srv", "/Applications/AgentMux.app/Contents/MacOS/agentmux-srv") }
}

fn shell() -> Seen {
    process(40, "zsh", "/bin/zsh")
}

fn login() -> Seen {
    Seen { root: true, ..process(30, "login", "/usr/bin/login") }
}

fn terminal() -> Seen {
    Seen { apple_terminal: true, ..process(20, "Terminal", TERMINAL) }
}

fn launchd() -> Seen {
    Seen { root: true, ..process(1, "launchd", "/sbin/launchd") }
}

fn ssh_server(pid: u32, program: &str, root: bool) -> Seen {
    Seen { root, ..process(pid, "sshd-session", program) }
}

#[test]
fn a_run_below_apples_terminal_is_the_persons() {
    let chain = [sender(), shell(), login(), terminal(), launchd()];
    assert_eq!(shows_person(&chain, SRV), Some(Proof::Terminal));
}

#[test]
fn a_run_below_the_ssh_server_root_runs_is_the_persons() {
    for program in SSH_SERVERS {
        let chain = [sender(), shell(), ssh_server(21, program, false), ssh_server(20, program, true), launchd()];
        assert_eq!(shows_person(&chain, SRV), Some(Proof::Ssh), "{program}");
    }
}

#[test]
fn an_ssh_server_root_does_not_run_shows_nothing_and_neither_does_one_elsewhere() {
    let own = [sender(), shell(), ssh_server(20, SSH_SERVERS[0], false), launchd()];
    assert_eq!(shows_person(&own, SRV), None);
    let elsewhere = [sender(), shell(), ssh_server(20, "/Users/x/bin/sshd", true), launchd()];
    assert_eq!(shows_person(&elsewhere, SRV), None);
}

#[test]
fn a_login_run_by_root_shows_nothing_by_itself() {
    assert_eq!(shows_person(&[sender(), shell(), login(), launchd()], SRV), None);
}

#[test]
fn a_program_that_only_calls_itself_terminal_shows_nothing() {
    let named = process(20, "Terminal", "/tmp/Terminal.app/Contents/MacOS/Terminal");
    assert_eq!(shows_person(&[sender(), shell(), named, launchd()], SRV), None);
}

#[test]
fn an_editor_and_a_tmux_show_nothing() {
    let editor = process(20, "Code Helper", "/Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper.app/Contents/MacOS/Code Helper");
    assert_eq!(shows_person(&[sender(), shell(), editor, launchd()], SRV), None);
    let tmux = process(20, "tmux", "/opt/homebrew/bin/tmux");
    assert_eq!(shows_person(&[sender(), shell(), tmux, launchd()], SRV), None);
}

#[test]
fn a_run_whose_parents_are_gone_shows_nothing() {
    assert_eq!(shows_person(&[sender(), launchd()], SRV), None);
    assert_eq!(shows_person(&[sender()], SRV), None);
}

#[test]
fn a_run_on_no_terminal_shows_nothing() {
    let sender = Seen { tty: false, ..sender() };
    assert_eq!(shows_person(&[sender, shell(), login(), terminal(), launchd()], SRV), None);
}

#[test]
fn a_run_below_an_agentmux_server_shows_nothing_whatever_is_above_the_server() {
    let this_one = process(SRV, "agentmux-srv", "/x/agentmux-srv");
    let another = process(25, "agentmux-srv", "/x/agentmux-srv");
    for server in [this_one, another] {
        let chain = [sender(), shell(), server, shell(), login(), terminal(), launchd()];
        assert_eq!(shows_person(&chain, SRV), None, "{chain:?}");
    }
}

#[test]
fn a_chain_with_nothing_read_shows_nothing() {
    assert_eq!(shows_person(&[], SRV), None);
}

#[cfg(target_os = "macos")]
#[test]
fn the_parents_of_this_process_can_be_read_up_to_the_systems_own() {
    let chain = crate::server::confirm_peer::with_ancestors(std::process::id());
    let seen = read(&chain).expect("every process of the chain");
    assert!(seen.len() > 1 && seen.iter().skip(1).all(|p| !p.name.is_empty()), "{seen:?}");
    let top = seen.last().expect("a top");
    assert!(top.pid == 1 && top.root, "{seen:?}");
    assert_eq!(read(&[u32::MAX - 1]), None, "a process that is not running can't be read");
}

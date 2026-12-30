// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who a process is taken for, with real processes and a real tracker: an agent's own shell drawer and a terminal an agent
//! opened are the agent's, the person's terminal pane is the person's, and a process with nothing to say for it is neither.

use std::process::{Child, Command, Stdio};

use super::*;
use crate::backend::obj::{Block, MetaMapType};
use crate::server::tests::test_state;

/// A process that is ended with the test.
struct Running(Child);

impl Running {
    fn start(env: &[(&str, &str)]) -> Running {
        let mut cmd = Command::new("sleep");
        cmd.arg("60").envs(env.iter().copied()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        Running(cmd.spawn().expect("start sleep"))
    }

    fn pid(&self) -> u32 {
        self.0.id()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A process whose parent has exited, so nothing in its chain says who started it.
struct Detached(u32);

/// Run by `Detached::start` as a process of its own that only waits.
#[test]
#[ignore]
fn waiting_child() {
    if std::env::var_os("CONFIRM_PEER_TEST_WAIT").is_some() {
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}

impl Detached {
    fn start(env: &[(&str, &str)]) -> Detached {
        let out = Command::new("sh")
            .args(["-c", "\"$0\" --ignored --exact server::confirm_peer::tests::waiting_child >/dev/null 2>&1 </dev/null & echo $!"])
            .arg(std::env::current_exe().expect("this test's program"))
            .env("CONFIRM_PEER_TEST_WAIT", "1")
            .envs(env.iter().copied())
            .output()
            .expect("start sh");
        let left = Detached(String::from_utf8_lossy(&out.stdout).trim().parse().expect("a pid"));
        // Until it runs this test's program it is still the shell that forked it, and a read in between can come back without its environment.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !agentmux_procstats::snapshot().expect("the process table").iter().any(|p| p.pid == left.0 && p.name.starts_with("agentmux")) {
            assert!(std::time::Instant::now() < until, "the process did not start");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        left
    }
}

impl Drop for Detached {
    fn drop(&mut self) {
        // SAFETY: kill(2) on the process this test started.
        unsafe { libc::kill(self.0 as libc::pid_t, libc::SIGKILL) };
    }
}

fn add_block(state: &AppState, id: &str, parent: &str, agent: Option<&str>) {
    let mut meta = MetaMapType::new();
    meta.insert("view".into(), serde_json::json!(if agent.is_some() { "agent" } else { "term" }));
    if let Some(agent) = agent {
        meta.insert("agentId".into(), serde_json::json!(agent));
    }
    let mut block = Block { oid: id.into(), parentoref: parent.into(), version: 1, runtimeopts: None, stickers: None, meta, subblockids: None };
    state.mstore.insert(&mut block).expect("insert the block");
}

fn refused(agent: &str) -> ConfirmHow {
    ConfirmHow::Refused(format!("agent:{agent}"))
}

#[tokio::test]
async fn an_agents_own_shell_drawer_is_the_agents() {
    let (state, registry) = (test_state(), AgentProcessRegistry::new(None));
    add_block(&state, "cp-pane-1", "tab:t", Some("lazo"));
    add_block(&state, "cp-drawer-1", "block:cp-pane-1", None);
    let shell = Running::start(&[]);
    registry.assign_kind("cp-drawer-1", shell.pid(), false).unwrap();
    assert_eq!(classify_pid(&state, &registry, shell.pid()), refused("lazo"));
}

#[tokio::test]
async fn a_terminal_an_agent_opened_is_the_agents() {
    let (state, registry) = (test_state(), AgentProcessRegistry::new(None));
    add_block(&state, "cp-term-2", "tab:t", None);
    crate::server::pane_openers::record("cp-term-2", "lazo", false);
    let shell = Running::start(&[]);
    registry.assign_kind("cp-term-2", shell.pid(), false).unwrap();
    let how = classify_pid(&state, &registry, shell.pid());
    crate::server::pane_openers::forget("cp-term-2");
    assert_eq!(how, refused("lazo"));
}

#[tokio::test]
async fn the_persons_own_terminal_pane_is_the_persons() {
    let (state, registry) = (test_state(), AgentProcessRegistry::new(None));
    add_block(&state, "cp-term-3", "tab:t", None);
    let shell = Running::start(&[]);
    registry.assign_kind("cp-term-3", shell.pid(), false).unwrap();
    assert_eq!(classify_pid(&state, &registry, shell.pid()), ConfirmHow::Outside(Proof::OwnPane));
}

#[tokio::test]
async fn an_agents_process_is_the_agents_also_once_its_parent_has_exited() {
    let (state, registry) = (test_state(), AgentProcessRegistry::new(None));
    add_block(&state, "cp-pane-4", "tab:t", Some("lazo"));
    let cli = Running::start(&[]);
    registry.assign_kind("cp-pane-4", cli.pid(), true).unwrap();
    assert_eq!(classify_pid(&state, &registry, cli.pid()), refused("lazo"));
    // After the tracker has read the process table, and at once: what it keeps from that read does not have this one.
    let left = Detached::start(&[("AGENTMUX_BLOCKID", "cp-pane-4")]);
    assert_eq!(classify_pid(&state, &registry, left.0), refused("lazo"));
}

/// On a terminal of its own, with its parents gone, it is still the agent's.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn an_agents_process_on_a_terminal_it_made_itself_is_the_agents() {
    let (state, registry) = (test_state(), AgentProcessRegistry::new(None));
    add_block(&state, "cp-pane-6", "tab:t", Some("lazo"));
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pid");
    let line = format!("echo $$ > {f}.new; mv {f}.new {f}; exec sleep 60", f = file.display());
    let made = Command::new("setsid").args(["-f", "script", "-qc", &line, "/dev/null"]).env("AGENTMUX_BLOCKID", "cp-pane-6").stdin(Stdio::null()).stdout(Stdio::null()).status();
    assert!(made.expect("start setsid").success());
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !file.exists() {
        assert!(std::time::Instant::now() < until, "the process did not start");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let left = Detached(std::fs::read_to_string(&file).unwrap().trim().parse().unwrap());
    let cli = Running::start(&[]);
    registry.assign_kind("cp-pane-6", cli.pid(), true).unwrap();
    assert_eq!(classify_pid(&state, &registry, left.0), refused("lazo"));
}

/// Nothing shows who started it: it is not taken for the person, and there is no agent to name.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[tokio::test]
async fn a_process_with_nothing_that_shows_who_started_it_is_unknown() {
    let (state, registry) = (test_state(), AgentProcessRegistry::new(None));
    let left = Detached::start(&[]);
    assert_eq!(classify_pid(&state, &registry, left.0), ConfirmHow::Unknown);
}

/// The server holds an agent's tree in a control group where the system has them: a process outside it that carries the
/// agent's environment is still the agent's.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn an_agents_environment_is_told_where_its_tree_is_a_control_group() {
    // It moves the whole program into a control group of its own.
    if crate::test_support::ran_in_own_process() {
        return;
    }
    crate::backend::process_tracker::cgroup_linux::init().await;
    let (state, registry) = (test_state(), AgentProcessRegistry::new(None));
    add_block(&state, "cp-pane-8", "tab:t", Some("lazo"));
    let cli = Running::start(&[]);
    registry.assign_kind("cp-pane-8", cli.pid(), true).unwrap();
    let left = Detached::start(&[("AGENTMUX_BLOCKID", "cp-pane-8")]);
    assert_eq!(classify_pid(&state, &registry, left.0), refused("lazo"));
    let another = Detached::start(&[("AGENTMUX_BLOCKID", "cp-pane-80")]);
    assert_eq!(classify_pid(&state, &registry, another.0), ConfirmHow::Unknown, "no agent of this server");
}

/// A client of the person's is attached to the tmux it runs in, and it is an agent's all the same.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn an_agents_process_in_a_tmux_the_person_is_attached_to_is_the_agents() {
    let (state, registry) = (test_state(), AgentProcessRegistry::new(None));
    add_block(&state, "cp-pane-7", "tab:t", Some("lazo"));
    add_block(&state, "cp-term-7", "tab:t", None);
    add_block(&state, "cp-term-8", "tab:t", None);
    let dir = tempfile::tempdir().unwrap();
    let (Some(agents), Some(persons)) = (tmux_stand::Tmux::start(dir.path().join("a"), &[("AGENTMUX_BLOCKID", "cp-pane-7")]), tmux_stand::Tmux::start(dir.path().join("p"), &[])) else {
        eprintln!("confirm_peer tests: tmux is not installed, skipping");
        return;
    };
    let (on_agents, on_persons) = (agents.attach(), persons.attach());
    let cli = Running::start(&[]);
    registry.assign_kind("cp-pane-7", cli.pid(), true).unwrap();
    registry.assign_kind("cp-term-7", on_agents.terminal(), false).unwrap();
    registry.assign_kind("cp-term-8", on_persons.terminal(), false).unwrap();
    assert_eq!(classify_pid(&state, &registry, persons.pane()), ConfirmHow::Outside(Proof::Tmux), "the client is the person's");
    assert_eq!(classify_pid(&state, &registry, agents.pane()), refused("lazo"));
}

/// Two tmux servers of a test's own, the second for the tmux the first is attached from. `None` where tmux is not installed.
#[cfg(target_os = "linux")]
fn inner_and_outer(dir: &std::path::Path, outer_env: &[(&str, &str)]) -> Option<(tmux_stand::Tmux, tmux_stand::Tmux)> {
    let both = tmux_stand::Tmux::start(dir.join("inner"), &[]).zip(tmux_stand::Tmux::start(dir.join("outer"), outer_env));
    if both.is_none() {
        eprintln!("confirm_peer tests: tmux is not installed, skipping");
    }
    both
}

/// The client of the inner tmux runs in the outer one: it is the person's once a client of theirs is attached to that.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_tmux_inside_another_is_the_persons_when_the_outer_ones_client_is() {
    let (state, registry) = (test_state(), AgentProcessRegistry::new(None));
    add_block(&state, "cp-term-9", "tab:t", None);
    let dir = tempfile::tempdir().unwrap();
    let Some((inner, outer)) = inner_and_outer(dir.path(), &[]) else { return };
    inner.attach_from(&outer);
    assert_eq!(classify_pid(&state, &registry, inner.pane()), ConfirmHow::Unknown, "nobody is attached to the outer one");
    let on_outer = outer.attach();
    assert_eq!(classify_pid(&state, &registry, inner.pane()), ConfirmHow::Unknown, "nothing shows whose the outer one's client is");
    registry.assign_kind("cp-term-9", on_outer.terminal(), false).unwrap();
    assert_eq!(classify_pid(&state, &registry, inner.pane()), ConfirmHow::Outside(Proof::Tmux));
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn an_agents_client_shows_nothing_at_either_level_of_a_tmux_inside_another() {
    let (state, registry) = (test_state(), AgentProcessRegistry::new(None));
    add_block(&state, "cp-pane-10", "tab:t", Some("lazo"));
    add_block(&state, "cp-term-10", "tab:t", None);
    let cli = Running::start(&[]);
    registry.assign_kind("cp-pane-10", cli.pid(), true).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let Some((inner, agents)) = inner_and_outer(dir.path(), &[("AGENTMUX_BLOCKID", "cp-pane-10")]) else { return };
    inner.attach_from(&agents);
    let persons = agents.attach();
    registry.assign_kind("cp-term-10", persons.terminal(), false).unwrap();
    assert_eq!(classify_pid(&state, &registry, inner.pane()), ConfirmHow::Unknown, "the inner one's client is the agent's");

    let dir = tempfile::tempdir().unwrap();
    let Some((inner, outer)) = inner_and_outer(dir.path(), &[]) else { return };
    inner.attach_from(&outer);
    let agents = outer.attach();
    registry.assign_kind("cp-pane-10", agents.terminal(), true).unwrap();
    assert_eq!(classify_pid(&state, &registry, inner.pane()), ConfirmHow::Unknown, "the outer one's client is the agent's");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn two_tmux_servers_attached_to_each_other_show_nothing() {
    let (state, registry) = (test_state(), AgentProcessRegistry::new(None));
    let dir = tempfile::tempdir().unwrap();
    let Some((one, other)) = inner_and_outer(dir.path(), &[]) else { return };
    one.attach_from(&other);
    other.attach_from(&one);
    assert_eq!(classify_pid(&state, &registry, one.pane()), ConfirmHow::Unknown);
}

/// Servers 1, 2, 3 ... each attached from the next one, with the person attached to number `last`. Client `n` is `[100 + n]`.
#[cfg(target_os = "linux")]
fn persons_at_the_end_of(last: u32) -> bool {
    let server_of = |chain: &[u32]| Some(chain[0] - 100 + 1);
    attached_by_the_person(vec![100], server_of, |server, _| vec![vec![100 + server]], |client| {
        (client[0] == 100 + last).then_some(ConfirmHow::Outside(Proof::Terminal))
    })
}

#[cfg(target_os = "linux")]
#[test]
fn a_tmux_nested_deep_is_followed_and_a_very_long_chain_shows_nothing() {
    let most = TMUX_SERVERS as u32;
    assert!((1..=most).all(persons_at_the_end_of));
    assert!(!persons_at_the_end_of(most + 1));
}

/// 1 is attached from 2 and 2 from 1: each is asked about once, and a client of the person's on either still counts.
#[cfg(target_os = "linux")]
#[test]
fn a_loop_of_tmux_servers_ends() {
    let ask = |persons: Option<u32>| {
        let asked = std::cell::RefCell::new(Vec::new());
        let clients_of = |server: u32, _: &[u32]| {
            asked.borrow_mut().push(server);
            std::iter::once(vec![100 + server]).chain((persons == Some(server)).then(|| vec![200])).collect()
        };
        let whose = |client: &[u32]| (client[0] == 200).then_some(ConfirmHow::Outside(Proof::Terminal));
        let taken = attached_by_the_person(vec![102], |chain| Some(if chain[0] == 101 { 2 } else { 1 }), clients_of, whose);
        (taken, asked.into_inner())
    };
    assert_eq!(ask(None), (false, vec![1, 2]));
    assert_eq!(ask(Some(2)), (true, vec![1, 2]));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn an_ssh_session_is_unknown_while_an_ssh_connection_from_this_computer_is_open() {
    use agentmux_srv_core::backend::ssh_from_here::{open_on, Connection, Machine};
    let machine = |remote: &str| Machine {
        connections: vec![Connection { local_port: 22, remote: remote.parse().ok(), remote_port: 50000 }],
        ssh_ports: [22].into(),
        ..Machine::default()
    };
    let proved = |read: Option<&Machine>| unless_from_here(Proof::Ssh, false, || open_on(read));
    // Both ends here.
    assert_eq!(proved(Some(&machine("127.0.0.1"))), ConfirmHow::SshFromHere);
    // A client on another computer.
    assert_eq!(proved(Some(&machine("203.0.113.7"))), ConfirmHow::Outside(Proof::Ssh));
    // The table could not be read.
    assert_eq!(proved(None), ConfirmHow::SshFromHere);
    // A login below an ssh server is as much an ssh session; one that is not below one is not asked about.
    assert_eq!(unless_from_here(Proof::Login, true, || true), ConfirmHow::SshFromHere);
    assert_eq!(unless_from_here(Proof::Login, false, || true), ConfirmHow::Outside(Proof::Login));
    assert!(!ConfirmHow::SshFromHere.is_taken());
    // A sign-in's confirm can also be answered in the browser.
    assert_eq!(refusal_text(&ConfirmHow::SshFromHere), SSH_FROM_HERE_CONFIRM_TEXT);
    assert!(SSH_FROM_HERE_CONFIRM_TEXT.contains("printed address") && !SSH_FROM_HERE_TEXT.contains("printed address"));
}

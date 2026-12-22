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

impl Detached {
    fn start(env: &[(&str, &str)]) -> Detached {
        let out = Command::new("sh")
            .args(["-c", "sleep 60 >/dev/null 2>&1 </dev/null & echo $!"])
            .envs(env.iter().copied())
            .output()
            .expect("start sh");
        Detached(String::from_utf8_lossy(&out.stdout).trim().parse().expect("a pid"))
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
    // Before the agent's own process: the tracker reads the process table when it takes that one, and keeps it a moment.
    let left = Detached::start(&[("AGENTMUX_BLOCKID", "cp-pane-4")]);
    let cli = Running::start(&[]);
    registry.assign_kind("cp-pane-4", cli.pid(), true).unwrap();
    assert_eq!(classify_pid(&state, &registry, cli.pid()), refused("lazo"));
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
#[cfg(target_os = "linux")]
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

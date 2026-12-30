// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

/// A process of a made-up table: none runs under that pid, so its name stands for its command line.
fn p(pid: u32, ppid: u32, name: &str) -> ProcInfo {
    ProcInfo {
        pid: 4_000_000_000 + pid,
        ppid: Some(4_000_000_000 + ppid),
        start_key: 1,
        started_at_ms: Some(1_000 + u64::from(pid)),
        name: name.into(),
        cpu_ns: None,
        mem_private: None,
        mem_resident: None,
        mem_commit: None,
    }
}

fn terminal(title: &str, pid: u32, program: &str, own_command: bool) -> Terminal {
    let mut meta = MetaMapType::new();
    meta.insert("frame:title".into(), title.into());
    Terminal { label: label(&meta), pid: 4_000_000_000 + pid, program: image_of(program), own_command }
}

#[test]
fn what_a_shell_started_is_named_and_what_belongs_to_the_shell_is_not() {
    let table = [
        p(1, 0, "zsh"),
        p(2, 1, "gitstatusd-linux"),
        p(3, 1, "bash"),
        p(4, 1, "sudo"),
        p(5, 4, "bash"),
        p(6, 5, "make"),
        p(7, 6, "cc1"),
        p(8, 0, "somebody else's"),
        p(9, 0, "bash"),
        p(10, 0, "npm"),
    ];
    let terminals = [terminal("Build", 1, "/bin/zsh", false), terminal("", 9, "bash", false), terminal("Dev", 10, "npm", true)];
    let lines = lines_of(&terminals, Some(&table), 0);
    assert_eq!(lines, ["Terminal \"Build\": `make`", "Terminal \"Dev\": `npm`"]);
}

#[test]
fn what_cannot_be_seen_is_said() {
    let table = [p(1, 0, "ssh"), p(2, 0, "ssh")];
    let there = [terminal("web", 1, "/usr/bin/ssh", false), terminal("copy", 2, "ssh", true)];
    let lines = lines_of(&there, Some(&table), 0);
    assert_eq!(lines, ["Terminal \"web\": connected through `ssh`. AgentMux can't see what runs there.", "Terminal \"copy\": `ssh`"]);
    assert_eq!(lines_of(&there, None, 0).len(), 1, "one line for all of them");
    assert!(lines_of(&there, None, 0)[0].contains("can't see whether a command runs"));
}

#[test]
fn only_a_command_that_runs_counts_not_an_idle_shell_or_what_belongs_to_it() {
    let quiet = [terminal("Quiet", 1, "zsh", false)];
    let idle = [p(1, 0, "zsh"), p(2, 1, "gitstatusd-linux"), p(3, 1, "bash"), p(4, 3, "conhost")];
    assert!(!runs_in(&quiet, Some(&idle)));
    assert!(runs_in(&quiet, Some(&[p(1, 0, "zsh"), p(7, 1, "sleep")])));
    // A pane that runs a command of its own is that command.
    assert!(runs_in(&[terminal("Dev", 10, "npm", true)], Some(&[p(10, 0, "npm")])));
}

#[test]
fn what_cannot_be_read_or_seen_holds_no_restart() {
    // It is still said beside the restart (`lines_of`).
    assert!(!runs_in(&[terminal("web", 1, "ssh", false)], Some(&[p(1, 0, "ssh")])));
    assert!(!runs_in(&[terminal("Quiet", 1, "zsh", false)], None));
}

#[test]
fn a_shell_started_with_options_alone_is_no_work() {
    let waits = |exe: &str, command: &str| is_no_work(&TrackedProcess { exe: exe.into(), command: command.into(), ..tracked_process(&p(1, 0, exe)) });
    for (exe, command) in [
        ("bash", "-bash"),
        ("zsh", "/usr/bin/zsh -i"),
        ("cmd.exe", r"C:\Windows\System32\cmd.exe /q"),
        ("bash.exe", r#""C:\Program Files\Git\bin\bash.exe" --login -i"#),
        ("sudo", "sudo -i"),
        ("su", "su - somebody"),
        ("agentmux", "agentmux update"),
    ] {
        assert!(waits(exe, command), "{command}");
    }
    for (exe, command) in [("bash", "bash build.sh"), ("sh", "sh -c make"), ("cmd.exe", "cmd /c npm run dev"), ("make", "make"), ("sudo", "sudo make"), ("agentmux", "agentmux")] {
        assert!(!waits(exe, command), "{command}");
    }
}

#[test]
fn a_shell_that_starts_itself_once_more_is_one_idle_shell() {
    let run = |pid: u32, parent: u32, exe: &str, command: &str| TrackedProcess { pid, parent_pid: Some(parent), exe: exe.into(), command: command.into(), ..tracked_process(&p(1, 0, exe)) };
    // Git's bash on Windows: the program the pane starts runs the real one with the arguments it was given.
    let pane = [
        run(1, 0, "bash.exe", r#""C:\Program Files\Git\bin\bash.exe" --rcfile C:/am/bash/.bashrc"#),
        run(2, 1, "bash.exe", r#""C:\Program Files\Git\usr\bin\bash.exe" --rcfile C:/am/bash/.bashrc"#),
    ];
    assert!(work_in(pane.to_vec(), 1, false).is_empty());
    // What is typed in it is still work, a script run by the same shell included.
    let mut busy = pane.to_vec();
    busy.push(run(3, 2, "bash.exe", "bash build.sh"));
    assert_eq!(work_in(busy, 1, false).iter().map(|p| p.pid).collect::<Vec<_>>(), [3]);
}

/// The whole way: a pane's controller, its shell in the process table, and what the panel and an agent are told.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_command_typed_in_a_terminal_is_told_to_the_person_and_not_to_an_agent() {
    use crate::backend::blockcontroller::{delete_controller, register_controller, BlockControllerRuntimeStatus, BlockInputUnion, Controller};
    use crate::backend::update::restart::{run_lock, stopping_now, stopping_of_agents_now, wait_for_agents, Skip};
    use std::io::Write;

    struct Pane(u32);
    impl Controller for Pane {
        fn start(&self, _: MetaMapType, _: Option<serde_json::Value>, _: bool) -> Result<(), String> {
            Ok(())
        }
        fn stop(&self, _: bool, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn get_runtime_status(&self) -> BlockControllerRuntimeStatus {
            BlockControllerRuntimeStatus {
                shellprocstatus: STATUS_RUNNING.into(),
                shellprocpid: Some(self.0),
                shellprocname: "sh".into(),
                ..Default::default()
            }
        }
        fn send_input(&self, _: BlockInputUnion, _: Option<u64>) -> Result<(), String> {
            Ok(())
        }
        fn controller_type(&self) -> &str {
            "shell"
        }
        fn block_id(&self) -> &str {
            "terminal-work"
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    let mut shell = std::process::Command::new("sh").stdin(std::process::Stdio::piped()).spawn().unwrap();
    register_controller("terminal-work", std::sync::Arc::new(Pane(shell.id())));
    let idle = stopping_now().await;
    let mut typed = shell.stdin.take().unwrap();
    writeln!(typed, "sleep 47.25").unwrap();
    let mut busy = Vec::new();
    for _ in 0..100 {
        busy = stopping_now().await;
        if busy.iter().any(|l| l.contains("sleep")) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let told = stopping_of_agents_now().await;
    // The restart waits while the command runs, and goes on by itself once it has ended.
    let mut asked: Vec<Vec<String>> = Vec::new();
    let end_the_command = |pid: u32| {
        let table = agentmux_procstats::snapshot().unwrap();
        for child in table.iter().filter(|c| c.ppid == Some(pid)) {
            // SAFETY: ends the command this test started.
            unsafe { libc::kill(child.pid as i32, libc::SIGKILL) };
        }
    };
    let run = *run_lock();
    let skip = Skip { agents: true, unsaved: true, terminals: false, keyring: false };
    let wait = wait_for_agents(run, skip, "0.59.27", |on, _| {
        asked.push(on.into_iter().map(|w| w.why).collect());
        end_the_command(shell.id());
    });
    let went_on = tokio::time::timeout(std::time::Duration::from_secs(30), wait).await == Ok(true);
    end_the_command(shell.id());
    drop(typed);
    let _ = shell.wait();
    delete_controller("terminal-work");

    assert!(idle.is_empty(), "an idle shell is no work: {idle:?}");
    assert_eq!(busy, ["Terminal: `sleep 47.25`, running a moment"]);
    assert!(told.is_empty(), "{told:?}");
    assert!(went_on);
    assert_eq!(asked, [["terminal_work"]]);
}

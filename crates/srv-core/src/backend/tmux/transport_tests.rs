// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The transport plan (§3.2): an argument vector locally and in WSL, one quoted shell command for
//! SSH, and never a shell string built from data.

use std::path::PathBuf;

use crate::backend::remote::conn::SshDest;
use crate::backend::remote::{ssh, ConnTarget};

use super::probe::FIND_SCRIPT;
use super::socket::Socket;
use super::transport::{Transport, LOGIN_SHELL_WRAPPER};

fn ssh_dest() -> SshDest {
    SshDest {
        destination: "amx-test.invalid".to_string(),
        port: None,
    }
}

#[test]
fn a_connection_is_one_of_the_three_transports() {
    assert_eq!(Transport::of(&ConnTarget::Local), Transport::Local);
    assert_eq!(
        Transport::of(&ConnTarget::parse("wsl://Ubuntu").unwrap()),
        Transport::Wsl("Ubuntu".to_string())
    );
    assert!(matches!(
        Transport::of(&ConnTarget::parse("me@host:2222").unwrap()),
        Transport::Ssh(_)
    ));
}

#[test]
fn locally_the_words_are_an_argument_vector() {
    let socket = Socket::agentmux();
    let launch = Transport::Local
        .tmux(
            "/opt/tmux",
            Some(&socket),
            &["rename-window", "-t", "@1", "--", "x;"],
        )
        .unwrap();
    assert_eq!(launch.program, PathBuf::from("/opt/tmux"));
    assert_eq!(
        launch.args,
        ["-L", "agentmux", "rename-window", "-t", "@1", "--", "x\\;"]
    );

    // No socket: `tmux -V`, as the probe runs it.
    let launch = Transport::Local.tmux("/opt/tmux", None, &["-V"]).unwrap();
    assert_eq!(launch.args, ["-V"]);
}

#[test]
fn wsl_runs_the_vector_with_exec_not_through_a_login_shell() {
    let socket = Socket::agentmux();
    let launch = Transport::Wsl("Ubuntu".to_string())
        .tmux(
            "/usr/bin/tmux",
            Some(&socket),
            &["list-sessions", "-F", "s;"],
        )
        .unwrap();
    assert_eq!(launch.program, PathBuf::from("wsl.exe"));
    assert_eq!(
        launch.args,
        [
            "-d",
            "Ubuntu",
            "--cd",
            "~",
            "--exec",
            "/usr/bin/tmux",
            "-L",
            "agentmux",
            "list-sessions",
            "-F",
            "s\\;"
        ]
    );
}

#[test]
fn ssh_gets_one_quote_per_word_and_no_terminal() {
    if ssh::binary().is_none() {
        eprintln!("skipped: no ssh on this machine");
        return;
    }
    let socket = Socket::agentmux();
    let launch = Transport::Ssh(ssh_dest())
        .tmux(
            "/opt/my tmux",
            Some(&socket),
            &["rename-window", "-t", "@1", "--", "a'b;"],
        )
        .unwrap();
    assert_eq!(launch.args.first().map(String::as_str), Some("-T"));
    assert!(
        launch.args.iter().any(|arg| arg == "-oBatchMode=yes"),
        "never wait at a prompt: {:?}",
        launch.args
    );
    assert!(
        launch.env.is_empty(),
        "no pane, so no askpass: {:?}",
        launch.env
    );
    let remote = launch.args.last().expect("a remote command");
    assert!(remote.contains("'/opt/my tmux'"), "{remote}");
    assert!(remote.contains(r#"'a'\''b\;'"#), "{remote}");
}

#[test]
fn the_probe_runs_its_script_through_the_connections_login_shell() {
    let launch = Transport::Local.shell(FIND_SCRIPT).unwrap();
    assert_eq!(launch.program, PathBuf::from("sh"));
    assert_eq!(
        launch.args,
        ["-c", LOGIN_SHELL_WRAPPER, "tmux-probe", FIND_SCRIPT]
    );
    // What the wrapper does: the connection's own login shell (`$SHELL`, else passwd), `-lc` with
    // the script as an argument, and `sh -lc` when that shell cannot run it. A script that ran
    // (exit 0, or 90 for "no tmux") is the answer and is not asked a second time.
    for needle in [
        "${SHELL:-}",
        "getent passwd",
        "/etc/passwd",
        "-lc \"$1\"",
        "0|90) exit",
        "exec sh -lc \"$1\"",
    ] {
        assert!(
            LOGIN_SHELL_WRAPPER.contains(needle),
            "{needle}: {LOGIN_SHELL_WRAPPER}"
        );
    }

    let launch = Transport::Wsl("Ubuntu".to_string())
        .shell(FIND_SCRIPT)
        .unwrap();
    assert_eq!(launch.program, PathBuf::from("wsl.exe"));
    let words: Vec<&str> = launch.args.iter().map(String::as_str).collect();
    assert_eq!(&words[..5], ["-d", "Ubuntu", "--cd", "~", "--exec"]);
    assert_eq!(
        &words[5..],
        ["sh", "-c", LOGIN_SHELL_WRAPPER, "tmux-probe", FIND_SCRIPT]
    );
}

#[test]
fn ssh_gets_the_same_search_as_one_quoted_command() {
    if ssh::binary().is_none() {
        eprintln!("skipped: no ssh on this machine");
        return;
    }
    let launch = Transport::Ssh(ssh_dest()).shell(FIND_SCRIPT).unwrap();
    assert!(
        launch.args.iter().any(|arg| arg == "-oBatchMode=yes"),
        "a probe with nowhere to ask stays in BatchMode: {:?}",
        launch.args
    );
    assert!(launch.env.is_empty());
    let remote = launch.args.last().expect("a remote command");
    assert!(remote.starts_with("sh -c 's=${SHELL:-}"), "{remote}");
    // The wrapper and the script are quoted whole, so the remote login shell hands them to `sh`
    // unchanged: one word each, and no newline ever ends the command early.
    let script = format!("'{}'", FIND_SCRIPT.replace('\'', r"'\''"));
    assert!(
        remote.ends_with(&format!("tmux-probe {script}")),
        "{remote}"
    );
}

#[test]
fn a_panes_askpass_environment_is_what_the_probe_ssh_runs_with() {
    if ssh::binary().is_none() {
        eprintln!("skipped: no ssh on this machine");
        return;
    }
    let askpass = [
        (
            "SSH_ASKPASS".to_string(),
            "/opt/agentmux-bashwrap".to_string(),
        ),
        ("SSH_ASKPASS_REQUIRE".to_string(), "force".to_string()),
    ];
    let launch = Transport::Ssh(ssh_dest())
        .shell_with(FIND_SCRIPT, &askpass)
        .unwrap();
    assert!(
        !launch.args.iter().any(|arg| arg == "-oBatchMode=yes"),
        "the pane can be asked, so BatchMode stays off: {:?}",
        launch.args
    );
    assert_eq!(launch.env, askpass);
    assert_eq!(launch.args.first().map(String::as_str), Some("-T"));
    let version = Transport::Ssh(ssh_dest())
        .tmux_with("/opt/tmux", None, &["-V"], &askpass)
        .unwrap();
    assert!(!version.args.iter().any(|arg| arg == "-oBatchMode=yes"));
    assert_eq!(version.env, askpass);
}

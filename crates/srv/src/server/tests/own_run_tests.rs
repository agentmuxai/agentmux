// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

/// A command typed in the shell of `docker run -it`: its group is in the foreground of the terminal pid 1 has.
fn typed() -> Standing {
    Standing { name: "agentmux-srv".into(), ended: false, group: 40, session: 1, tty: 34816, foreground: 40 }
}

fn first(name: &str) -> Standing {
    Standing { name: name.into(), ended: false, group: 1, session: 1, tty: 34816, foreground: 40 }
}

#[test]
fn a_command_typed_in_the_shell_a_container_was_started_with_is_the_persons() {
    for name in ["bash", "sh", "docker-init", "tini", "catatonit"] {
        assert!(in_the_first_shell(&typed(), &first(name)), "{name}");
    }
}

#[test]
fn each_condition_of_the_first_shell_is_needed() {
    for name in ["systemd", "init", "agentmux", "agentmux-srv", "node", "supervisord", ""] {
        assert!(!in_the_first_shell(&typed(), &first(name)), "pid 1 is {name:?}");
    }
    let bash = first("bash");
    assert!(!in_the_first_shell(&Standing { tty: 34817, ..typed() }, &bash), "a terminal of its own");
    assert!(!in_the_first_shell(&Standing { session: 30, ..typed() }, &bash), "a session of its own");
    assert!(!in_the_first_shell(&Standing { foreground: 1, ..typed() }, &bash), "left in the background");
    let none = Standing { tty: 0, foreground: -1, ..typed() };
    assert!(!in_the_first_shell(&Standing { group: -1, ..none.clone() }, &Standing { tty: 0, foreground: -1, ..bash }), "no terminal at all");
    assert!(!in_the_first_shell(&none, &first("bash")), "no terminal");
}

#[test]
fn a_process_stands_where_the_kernel_says() {
    let read = Standing::parse("41 (a) b (c) S 40 41 1 34816 41 4194304 0 0").unwrap();
    assert_eq!(read, Standing { name: "a) b (c".into(), ended: false, group: 41, session: 1, tty: 34816, foreground: 41 });
    assert!(Standing::parse("41 (sh) Z 40 41 1 0 -1").unwrap().ended);
    assert_eq!(Standing::parse("41 (sh) S 40 41"), None);
    assert_eq!(Standing::parse(""), None);
}

#[test]
fn a_server_of_any_channel_counts_until_it_has_ended() {
    for name in ["agentmux-srv", "agentmux-srv-0."] {
        assert!(is_a_running_server(name, || false) && !is_a_running_server(name, || true), "{name}");
    }
    assert!(!is_a_running_server("agentmux", || false) && !is_a_running_server("bash", || false));
}

#[test]
fn an_agents_environment_is_told_by_its_name_for_the_agent() {
    assert!(names_an_agent(b"PATH=/bin\0AGENTMUX_AGENT_ID=opal\0"));
    assert!(!names_an_agent(b"PATH=/bin\0AGENTMUX_AGENT_ID=\0") && !names_an_agent(b"X=AGENTMUX_AGENT_ID=opal\0") && !names_an_agent(b""));
}

#[test]
fn an_agents_environment_anywhere_in_the_chain_decides_first() {
    let login = || Some(ConfirmHow::Outside(Proof::Ssh));
    for agents in [30, 20, 10] {
        assert_eq!(an_agents_or(&[30, 20, 10], |pid| pid == agents, login), Some(ConfirmHow::Refused("agent".into())), "{agents}");
    }
    assert_eq!(an_agents_or(&[30, 20, 10], |_| false, login), login());
    assert_eq!(an_agents_or(&[30, 20, 10], |_| false, || None), None);
}

#[test]
fn a_refusal_says_what_works() {
    assert_eq!(refusal_of(&ConfirmHow::Outside(Proof::Ssh), "joe"), None);
    for how in [ConfirmHow::Unknown, ConfirmHow::Refused("agent".into())] {
        let why = refusal_of(&how, "joe").unwrap();
        for works in ["a plain ssh login", "`sudo login -f joe`", "`docker exec`", "not root", "--check"] {
            assert!(why.contains(works), "{works}: {why}");
        }
    }
    let ssh = refusal_of(&ConfirmHow::SshFromHere, "joe").unwrap();
    assert!(ssh.contains("close that connection") && !ssh.contains("login -f"), "{ssh}");
}

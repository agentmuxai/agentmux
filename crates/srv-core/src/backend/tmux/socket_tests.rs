// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Socket`: the one AgentMux owns, and what it accepts from a person or from tmux's directory.

use super::socket::{Socket, AGENTMUX_SOCKET};

#[test]
fn agentmuxs_own_server_has_one_name() {
    let socket = Socket::agentmux();
    assert_eq!(socket, Socket::Name("agentmux".to_string()));
    assert_eq!(socket.options(), ["-L", AGENTMUX_SOCKET]);
    assert!(socket.is_agentmux_owned());
    assert!(!Socket::named("personal").unwrap().is_agentmux_owned());
}

#[test]
fn a_socket_name_is_one_word() {
    let longest = "n".repeat(64);
    let too_long = "n".repeat(65);
    for name in ["agentmux", "work", "a.b_c-d", "0", longest.as_str()] {
        assert_eq!(
            Socket::named(name),
            Ok(Socket::Name(name.to_string())),
            "{name:?}"
        );
    }
    for bad in [
        "",
        ".",
        "..",
        "a/b",
        "a b",
        "a;b",
        "a\nb",
        "$(id)",
        too_long.as_str(),
    ] {
        assert_eq!(
            Socket::named(bad),
            Err(super::socket::SocketError),
            "{bad:?}"
        );
    }
}

#[test]
fn a_socket_path_is_absolute_and_one_line() {
    assert_eq!(
        Socket::at_path("/tmp/tmux-1000/agentmux"),
        Ok(Socket::Path("/tmp/tmux-1000/agentmux".to_string()))
    );
    for bad in [
        "",
        "/",
        "tmp/agentmux",
        "/tmp/a\nb",
        "/tmp/a\rb",
        "/tmp/a\0b",
    ] {
        assert_eq!(
            Socket::at_path(bad),
            Err(super::socket::SocketError),
            "{bad:?}"
        );
    }
}

#[test]
fn the_argv_form_quotes_a_remote_path_that_ends_in_a_semicolon() {
    // A path from a host's socket directory is untrusted text: a trailing `;` would otherwise end
    // the tmux command (§3.4).
    let socket = Socket::at_path("/tmp/tmux-1000/x;").unwrap();
    assert_eq!(socket.options(), ["-S", "/tmp/tmux-1000/x\\;"]);
}

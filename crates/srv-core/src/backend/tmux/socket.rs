// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The socket a tmux command names (§3.5).
//!
//! A tmux server is reached by a socket name (`tmux -L <name>`, a file in tmux's socket
//! directory) or a path (`tmux -S <path>`). AgentMux's own server on a host (part 2) is the name
//! [`AGENTMUX_SOCKET`], so it never shares a server with the person's own tmux and a person can
//! reach it by hand with `tmux -L agentmux attach -t amx-…`. Part 3 lets a person pick a session
//! on any server, so both kinds are accepted, and a name or path read from tmux's socket
//! directory is untrusted text until it is validated here.

use std::fmt;

/// The socket name of AgentMux's own tmux server on a host (§3.5).
pub const AGENTMUX_SOCKET: &str = "agentmux";

/// Longest socket name accepted. tmux makes a file called the name inside its socket directory;
/// a name is not a path, and this keeps it far under the Unix socket path limit.
const MAX_NAME_LEN: usize = 64;

/// A tmux socket: a name (`-L`) or a path (`-S`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Socket {
    /// `tmux -L <name>`: in tmux's socket directory (`$TMUX_TMPDIR` or `/tmp`).
    Name(String),
    /// `tmux -S <path>`: an absolute path on the host that runs tmux.
    Path(String),
}

/// A name or path that is not a tmux socket AgentMux will name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SocketError;

impl fmt::Display for SocketError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a tmux socket name or path")
    }
}

impl std::error::Error for SocketError {}

impl Socket {
    /// The socket of AgentMux's own server on a host.
    pub fn agentmux() -> Socket {
        Socket::Name(AGENTMUX_SOCKET.to_string())
    }

    /// A named socket, validated as one word: letters, digits, `.`, `_` and `-`, not `.`/`..`,
    /// at most 64 characters. Anything else is not a socket name (`/` would make it a path
    /// inside the directory, and a control character has no place in a command).
    pub fn named(name: &str) -> Result<Socket, SocketError> {
        let ok_len = !name.is_empty() && name.len() <= MAX_NAME_LEN;
        let ok_chars = name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        let ok_dots = name != "." && name != "..";
        if ok_len && ok_chars && ok_dots {
            Ok(Socket::Name(name.to_string()))
        } else {
            Err(SocketError)
        }
    }

    /// A socket by absolute path on the host, validated: one line, no NUL, and it starts with
    /// `/` (tmux runs on Linux and macOS, where a socket path is absolute).
    pub fn at_path(path: &str) -> Result<Socket, SocketError> {
        let ok = path.starts_with('/')
            && path.len() > 1
            && !path.contains(['\0', '\n', '\r'])
            && !path.chars().any(char::is_control);
        if ok {
            Ok(Socket::Path(path.to_string()))
        } else {
            Err(SocketError)
        }
    }

    /// The two arguments that name this socket to tmux, ready to go in an argument vector:
    /// `-L <name>` or `-S <path>`. The value is passed unchanged: tmux reads `-L` and `-S` with
    /// its option parser before it ever parses a command, so a backslash added here would stay in
    /// the socket's name, and a `;` in an option value cannot start a second command.
    pub fn options(&self) -> Vec<String> {
        match self {
            Socket::Name(name) => vec!["-L".to_string(), name.clone()],
            Socket::Path(path) => vec!["-S".to_string(), path.clone()],
        }
    }

    /// Whether this is AgentMux's own server, which it may set options on and whose lifetime it
    /// owns (§3.5, §4.2).
    pub fn is_agentmux_owned(&self) -> bool {
        matches!(self, Socket::Name(name) if name == AGENTMUX_SOCKET)
    }
}

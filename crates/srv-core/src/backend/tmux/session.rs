// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The tmux session a durable pane lives in (§4.2, §4.3): its name, the command that creates or
//! attaches it on AgentMux's own server, and the command that ends it.
//!
//! The session is named with the pane's `remote:session_id` (§4.3), so one pane's identity is the
//! same whether the helper or tmux holds the session. The command is `tmux -u -L agentmux -f
//! /dev/null new-session -A -D -s <name>` followed by the options AgentMux sets on its own server
//! and this session, joined by tmux's `;` command separator (one argv word, `;`, and every word is
//! quoted by [`super::quote_argv`] before it reaches tmux).
//!
//! `-u` is not cosmetic: tmux decides whether its client is UTF-8 from `LC_ALL`/`LC_CTYPE`/`LANG`
//! on the machine running the client, and with none set it draws every non-ASCII character as `_`.
//! `-f /dev/null` keeps the person's `.tmux.conf`, plugins and bindings out of a server that is
//! meant to look like a plain shell.
//!
//! The options are the ones the spec names (§4.2). Server options (`-s`) apply to AgentMux's
//! whole server, which exists only for these panes; session options carry `-t <name>` so they are
//! never set on someone else's session. `prefix`/`prefix2` are `None` so every key reaches the
//! program, which also leaves the usual prefix free for a person who starts their own tmux
//! inside ours.

use super::version::Version;

/// The `TERM` a pane's pty is given, which is also the tmux server's `default-terminal` (the
/// spec asks for "the same `TERM` the helper path uses"; this is the value every AgentMux pane
/// pty is built with, `shell::spawn_command`).
pub const PANE_TERM: &str = "xterm-256color";

/// Longest session name accepted: the same bound as the helper's session id, whose grammar this
/// name reuses.
pub const SESSION_NAME_MAX: usize = 64;

/// The oldest tmux that knows `prefix2` (it arrived with tmux 3.1). Older servers get the other
/// options and keep their default second prefix; setting an option the server does not know would
/// make that command fail and could take the client down with it.
pub const PREFIX2_MIN: (u32, u32) = (3, 1);

/// A session name tmux will be given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionName(String);

/// A name that is not a session AgentMux will create: it goes into a tmux command, so only the
/// helper id's own grammar is accepted (letters, digits, `-` and `_`, 1 to 64 characters).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionNameError;

impl std::fmt::Display for SessionNameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("not a tmux session name AgentMux will use")
    }
}

impl std::error::Error for SessionNameError {}

impl SessionName {
    /// The name made from a pane's `remote:session_id` (§4.3).
    pub fn from_id(id: &str) -> Result<SessionName, SessionNameError> {
        let ok = !id.is_empty()
            && id.len() <= SESSION_NAME_MAX
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if ok {
            Ok(SessionName(id.to_string()))
        } else {
            Err(SessionNameError)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The words after the tmux program that create the session if it is missing and attach to it,
/// then set AgentMux's options (§4.2, §4.3). The caller puts the socket (`-L agentmux`) in front
/// (`Socket::options`) and the program path in front of that.
///
/// `-A` attaches to an existing session (a reconnect after a dropped link), `-D` detaches any
/// other client so one client is attached at a time, as with the helper.
pub fn attach_argv(name: &SessionName, term: &str, version: Version) -> Vec<String> {
    let mut args = words(&["-u", "-f", "/dev/null", "new-session", "-A", "-D", "-s"]);
    args.push(name.as_str().to_string());
    // Session options: the status bar, every key to the program, no mouse, a long history.
    for option in [
        ("status", "off"),
        ("prefix", "None"),
        ("mouse", "off"),
        ("history-limit", "50000"),
    ] {
        args.push(";".to_string());
        args.extend(words(&["set-option", "-t", name.as_str()]));
        args.extend(words(&[option.0, option.1]));
    }
    if version.at_least(PREFIX2_MIN.0, PREFIX2_MIN.1) {
        args.push(";".to_string());
        args.extend(words(&["set-option", "-t", name.as_str()]));
        args.extend(words(&["prefix2", "None"]));
    }
    // Server options: only AgentMux's own server, so `-s` is safe here and nowhere else.
    for option in [
        ("escape-time", "0"),
        ("default-terminal", term),
        ("set-titles", "on"),
        ("focus-events", "on"),
    ] {
        args.push(";".to_string());
        args.push("set-option".to_string());
        args.push("-s".to_string());
        args.extend(words(&[option.0, option.1]));
    }
    args
}

/// The words that end a pane's session (`kill-session`), run over a short ssh command when the
/// pane closes (§4.4). A session already gone is not an error worth acting on.
pub fn kill_session_argv(name: &SessionName) -> Vec<String> {
    let mut args = words(&["kill-session", "-t"]);
    args.push(name.as_str().to_string());
    args
}

/// The words with each one passed through [`super::quote_argv`]: tmux's argument vector has one
/// special word, a trailing `;`, and this is the function that neutralises it.
fn words(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| super::quote_argv(v)).collect()
}

/// Whether a `TERM` is one a pty and tmux may be given: a terminal name, not a command.
pub fn valid_term(term: &str) -> bool {
    !term.is_empty()
        && term.len() <= 64
        && term
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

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

use agentmux_remote::locale::UTF8_CTYPE_SH;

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

/// What Windows' console answers when tmux asks what the terminal is (`ESC [ c`). Windows' ssh can
/// hand the console tmux's opening output twice, so one question gets this answer twice. tmux takes
/// the first; from 3.3 on it types a second one into the pane's program. Naming the sequence a user
/// key, with nothing bound to it, makes tmux drop it instead.
pub const CONSOLE_DA_ANSWER: &str = "\x1b[?1;0c";

/// The oldest tmux given that user key. `user-keys` is older, but a server that cannot set it would
/// fail the whole attach command, so older servers are left as they were.
pub const USER_KEYS_MIN: (u32, u32) = (3, 0);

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
/// with AgentMux's options in place (§4.2, §4.3). The caller puts the socket (`-L agentmux`) in
/// front (`Socket::options`, or [`attach_words`]) and the program path in front of that.
///
/// Order matters: the server options and the global history limit come **before** `new-session`,
/// because tmux applies `default-terminal` and `history-limit` only to windows created afterwards
/// — the first window is the session's shell. `-A` attaches to an existing session (a reconnect
/// after a dropped link), `-D` detaches any other client so one client is attached at a time, as
/// with the helper.
pub fn attach_argv(name: &SessionName, term: &str, version: Version) -> Vec<String> {
    let mut commands: Vec<Vec<String>> = Vec::new();
    // Server options: only AgentMux's own server, so `-s` is safe here and nowhere else. They
    // must be in place before the first window exists (`default-terminal` is copied to each
    // window as it is created).
    for option in [
        ("escape-time", "0"),
        ("default-terminal", term),
        ("focus-events", "on"),
    ] {
        commands.push(vec![
            "set-option".to_string(),
            "-s".to_string(),
            option.0.to_string(),
            option.1.to_string(),
        ]);
    }
    if version.at_least(USER_KEYS_MIN.0, USER_KEYS_MIN.1) {
        commands.push(
            ["set-option", "-s", "user-keys[0]", CONSOLE_DA_ANSWER]
                .iter()
                .map(|w| w.to_string())
                .collect(),
        );
    }
    // The history limit is a session option tmux copies to each window as it is created, so it is
    // set as the global default before the first one exists.
    commands.push(
        ["set-option", "-g", "history-limit", "50000"]
            .iter()
            .map(|w| w.to_string())
            .collect(),
    );
    commands.push(
        ["new-session", "-A", "-D", "-s", name.as_str()]
            .iter()
            .map(|w| w.to_string())
            .collect(),
    );
    // Session options on the session itself: the status bar, every key to the program, no mouse,
    // and the terminal title from the program's OSC sequences (`set-titles` is a session option,
    // so it is set here on the session rather than on the server before it exists).
    for option in [
        ("status", "off"),
        ("prefix", "None"),
        ("mouse", "off"),
        ("set-titles", "on"),
    ] {
        commands.push(vec![
            "set-option".to_string(),
            "-t".to_string(),
            name.as_str().to_string(),
            option.0.to_string(),
            option.1.to_string(),
        ]);
    }
    if version.at_least(PREFIX2_MIN.0, PREFIX2_MIN.1) {
        commands.push(vec![
            "set-option".to_string(),
            "-t".to_string(),
            name.as_str().to_string(),
            "prefix2".to_string(),
            "None".to_string(),
        ]);
    }
    let mut args = words(&["-u", "-f", "/dev/null"]);
    for (index, command) in commands.iter().enumerate() {
        if index > 0 {
            args.push(";".to_string());
        }
        args.extend(command.iter().map(|word| super::quote_argv(word)));
    }
    args
}

/// The whole client command for AgentMux's own server: the socket words and [`attach_argv`],
/// ready for `ssh`'s remote command or a local pty. Every caller of the attach command goes
/// through this, so a client can never land on the person's default tmux server (§4.2).
pub fn attach_words(name: &SessionName, term: &str, version: Version) -> Vec<String> {
    let mut words = super::socket::Socket::agentmux().options();
    words.extend(attach_argv(name, term, version));
    words
}

/// [`attach_words`] behind a POSIX shell that gives a far machine with no locale a UTF-8 character set
/// ([`UTF8_CTYPE_SH`]) before it becomes the tmux `program`: the server this starts hands it to the session's shell.
/// Returns the command and its arguments, as `ssh::launch` takes them.
pub fn with_utf8_ctype(program: &str, words: Vec<String>) -> (&'static str, Vec<String>) {
    let script = format!("{UTF8_CTYPE_SH}; exec \"$0\" \"$@\"");
    let mut args = vec!["-c".to_string(), script, program.to_string()];
    args.extend(words);
    ("sh", args)
}

/// The words that end a pane's session (`kill-session`), run over a short ssh command when the
/// pane closes (§4.4). A session already gone is not an error worth acting on.
pub fn kill_session_argv(name: &SessionName) -> Vec<String> {
    let mut args = words(&["kill-session", "-t"]);
    args.push(name.as_str().to_string());
    args
}

/// What [`end_detached_argv`] prints when it left the session alone.
pub const STILL_ATTACHED: &str = "attached";

/// Ends the session unless a client is attached to it, in one step on the server; then it prints [`STILL_ATTACHED`]. The name
/// is letters, digits, `-` and `_` only ([`SessionName`]), so it is safe inside tmux's own command strings.
pub fn end_detached_argv(name: &SessionName) -> Vec<String> {
    let name = name.as_str();
    // `has-session` first: for a session that is gone, tmux works the format out on another one.
    let keep = format!("has-session -t {name} ; display-message -p {STILL_ATTACHED}");
    let mut args = words(&["if-shell", "-F", "-t"]);
    args.extend(words(&[&format!("{name}:"), "#{session_attached}", &keep, &format!("kill-session -t {name}")]));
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

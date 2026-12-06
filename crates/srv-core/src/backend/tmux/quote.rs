// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The one function every value that becomes a tmux command word goes through (§3.4).
//!
//! tmux has two command syntaxes, and a value reaches them differently:
//!
//! * A **control-mode command line** (`tmux_control::commands`) is one string tmux parses, so
//!   text is quoted for that parser by `tmux_control::quote_arg` (which escapes `\`, `"`, `$`
//!   and control bytes) and `escape_format` where a command expands `#{}`.
//! * A **command run as an argument vector** — what [`super::run`] does locally and in WSL, and
//!   what [`super::probe`] does for `tmux -V` — is already split into words before tmux sees it.
//!   tmux's `cmd_parse_from_arguments` takes each word as it is, with one exception: a word that
//!   **ends in `;`** ends the command there, and a `;` preceded by a backslash is that literal
//!   `;` with the backslash removed. A bare `;` is an empty command separator.
//!
//! So one word is one command word unless it ends in `;`; inserting a backslash before that last
//! `;` makes it literal, and tmux's own unescaping removes exactly that backslash, whatever
//! backslashes come before it (`a\;` and `\;` both round trip). Every other byte of a value —
//! quotes, backslashes, newlines, `$()`, backticks, a leading `-` — is passed through untouched
//! at this layer; a leading `-` is handled by the command builders putting `--` before free text,
//! and `$`/backticks are shell syntax only, quoted by `remote::ssh::quote` for the SSH transport.
//!
//! The fuzz tests in `quote_tests.rs` and `real_tests.rs` prove this against real tmux: a value
//! containing any of those never runs a second command and comes back unchanged.

/// One tmux command word from a value. The only byte that can end the command is a trailing `;`,
/// so that is the only one escaped here.
pub fn quote_argv(value: &str) -> String {
    match value.strip_suffix(';') {
        Some(rest) => format!("{rest}\\;"),
        None => value.to_string(),
    }
}

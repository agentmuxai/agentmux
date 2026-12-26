// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The tmux reach layer (B0 of `docs/specs/SPEC_TMUX_SUPPORT_2026_12_05.md` §3): finding tmux on
//! a connection, checking its version, running one tmux command on a named socket, the socket
//! names AgentMux owns, and quoting a value so it can never become a second command.
//!
//! It is what every other part of the tmux work uses to talk to tmux on a connection:
//!
//! * [`probe`] (`§3.1`): run `command -v tmux` in the connection's login shell, then `tmux -V`,
//!   and report the path and version, or the reason there is none. A local Windows connection is
//!   told tmux runs in WSL or on another computer. The result is cached per connection for the
//!   life of the connection ([`probe_cached`]); [`forget_connection`] drops it on a reconnect.
//! * [`Probe::run`] (`§3.2`, or the free [`run`]): one tmux command on a socket, with a timeout,
//!   an output cap, and arguments passed as an argument vector locally and WSL-side, and as one
//!   shell command whose every word is quoted for SSH.
//! * [`Socket`] (`§3.5`): a name (`tmux -L`) or a path (`tmux -S`); AgentMux's own server on a
//!   host is [`AGENTMUX_SOCKET`].
//! * [`quote_argv`] (`§3.4`): the one function every value that reaches a tmux command word goes
//!   through, so no value can end the command or begin another; it is fuzzed against real tmux.
//! * [`path_override`]: the `tmux:path` setting (global and per connection) that says where tmux
//!   is when the login shell does not find it.
//!
//! Consent (which agent may use a host) is the caller's, the rules of
//! `backend::remote::agent_access`. An SSH command with no askpass environment runs with
//! `BatchMode=yes`, so a login that would ask a question fails with ssh's reason instead of
//! waiting. A person's pane passes its askpass environment into the probe ([`probe_cached_with`]),
//! and that probe's ssh asks in the pane. An agent's shell is not a durable pane, so it never
//! takes this path.
//!
//! The control-mode parser, the command builders and the client are `backend::tmux_control`;
//! this module is the transport beside them, not a second copy.

mod probe;
mod quote;
mod run;
mod session;
mod settings;
mod socket;
mod transport;
mod version;

#[cfg(test)]
mod probe_tests;
#[cfg(test)]
mod quote_tests;
#[cfg(test)]
mod run_tests;
#[cfg(test)]
mod session_tests;
#[cfg(test)]
mod settings_tests;
#[cfg(test)]
mod socket_tests;
#[cfg(test)]
mod transport_tests;
#[cfg(test)]
mod version_tests;

#[cfg(all(test, unix))]
mod login_shell_tests;
#[cfg(all(test, unix))]
mod real_tests;

pub use probe::{
    cached as cached_probe, forget_all, forget_connection, known_missing, note_missing, probe,
    probe_cached, probe_cached_with, Probe, ProbeError,
};
pub(crate) use probe::refused_login;
#[cfg(test)]
pub(crate) use probe::{clear_scripted_probe, script_probe_failure};
pub use quote::quote_argv;
pub use run::{run, Output, RunError, DEFAULT_TIMEOUT, MAX_OUTPUT, PROBE_TIMEOUT};
pub use session::{
    attach_argv, attach_words, end_detached_argv, kill_session_argv, valid_term, with_utf8_ctype, SessionName,
    SessionNameError, PANE_TERM, STILL_ATTACHED,
};
pub use settings::{control_enabled, path_override};
pub use socket::{Socket, SocketError, AGENTMUX_SOCKET};
pub use version::{Version, CONTROL_MIN, FALLBACK_MIN};

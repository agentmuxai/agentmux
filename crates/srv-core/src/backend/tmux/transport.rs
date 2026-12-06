// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How a tmux command reaches a connection (§3.2): as an argument vector on this machine and in
//! WSL, and as one shell command whose every word is quoted for SSH.
//!
//! The remote command for SSH is built by `remote::ssh::launch` from the program and its
//! arguments, which quotes each with `remote::ssh::quote` (single-quoted, so `$`, backticks,
//! quotes, newlines and `;` are literal); the argument vector already carries
//! [`super::quote_argv`]'s escaping for tmux's own parser. WSL uses `wsl.exe --exec`, which runs
//! the argument vector as given, so no shell parses it there either (the note on `--exec` vs
//! `--` in `remote::wsl` says why).

use std::path::PathBuf;

use crate::backend::remote::{conn::SshDest, ssh, wsl, ConnTarget};

use super::run::RunError;
use super::socket::Socket;

/// One process to start for a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Launch {
    pub program: PathBuf,
    pub args: Vec<String>,
}

/// Where a connection's commands run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Transport {
    /// This machine.
    Local,
    /// A WSL distribution on this Windows machine.
    Wsl(String),
    /// An SSH destination, resolved by the system `ssh`.
    Ssh(SshDest),
}

/// The arguments after the tmux program: the socket words, then each command word quoted by
/// [`super::quote_argv`]. Shared with the SSH tests, which put the same words through a shell.
pub(crate) fn words(socket: Option<&Socket>, args: &[&str]) -> Vec<String> {
    let mut words: Vec<String> = socket.map(Socket::options).unwrap_or_default();
    words.extend(args.iter().map(|arg| super::quote_argv(arg)));
    words
}

impl Transport {
    /// The transport for a parsed connection.
    pub(crate) fn of(connection: &ConnTarget) -> Transport {
        match connection {
            ConnTarget::Local => Transport::Local,
            ConnTarget::Wsl(distro) => Transport::Wsl(distro.clone()),
            ConnTarget::Ssh(dest) => Transport::Ssh(dest.clone()),
        }
    }

    /// Whether a failure exit of 255 means the link failed rather than the command.
    pub(crate) fn is_ssh(&self) -> bool {
        matches!(self, Transport::Ssh(_))
    }

    /// One tmux command: `<tmux path>` [`socket`] `args`, with every word quoted for tmux's
    /// parser. `socket` is `None` for `tmux -V`, which names no server.
    pub(crate) fn tmux(
        &self,
        tmux_path: &str,
        socket: Option<&Socket>,
        args: &[&str],
    ) -> Result<Launch, RunError> {
        let words = words(socket, args);
        self.command(PathBuf::from(tmux_path), &words)
    }

    /// A POSIX shell command line on the connection: `sh -lc <script>`. The script is a constant
    /// of ours (the probe's), never text from outside.
    pub(crate) fn shell(&self, script: &str) -> Result<Launch, RunError> {
        self.command(
            PathBuf::from("sh"),
            &["-lc".to_string(), script.to_string()],
        )
    }

    fn command(&self, program: PathBuf, words: &[String]) -> Result<Launch, RunError> {
        match self {
            Transport::Local => Ok(Launch {
                program,
                args: words.to_vec(),
            }),
            Transport::Wsl(distro) => {
                let launch = wsl::launch(distro, &program.to_string_lossy(), words, "");
                Ok(Launch {
                    program: PathBuf::from("wsl.exe"),
                    args: launch.args,
                })
            }
            Transport::Ssh(dest) => {
                let ssh_path = ssh::binary().ok_or(RunError::MissingProgram("ssh"))?;
                let mut args = ssh::launch(
                    dest,
                    &program.to_string_lossy(),
                    words,
                    "",
                    ssh::shared_control_dir().as_deref(),
                );
                // `launch` asks for a terminal (`-tt`) for a pane; a command read here wants none,
                // and no login that would ask a question: a caller with a person's pane supplies
                // its askpass environment (module docs).
                if let Some(first) = args.first_mut() {
                    *first = "-T".to_string();
                }
                args.insert(1, "-oBatchMode=yes".to_string());
                Ok(Launch {
                    program: ssh_path,
                    args,
                })
            }
        }
    }
}

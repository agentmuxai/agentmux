// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How a tmux command reaches a connection (§3.2): as an argument vector on this machine and in
//! WSL, and as one shell command whose every word is quoted for SSH.
//!
//! A fixed script of ours (the probe's search, §3.1) runs through the connection's own login shell
//! when that shell can run it, and through `sh` otherwise ([`LOGIN_SHELL_WRAPPER`]); the script is
//! always an argument, never text built into a command.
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
    /// Askpass variables for this ssh, applied after the usual sanitizing. Empty means the
    /// command has nowhere to ask, so it runs with `BatchMode` and does not wait at a prompt.
    pub env: Vec<(String, String)>,
}

/// The wrapper a fixed script of ours runs under: `sh -c <wrapper> tmux-probe <script>`.
///
/// It resolves the connection's login shell — `$SHELL`, else the account's passwd entry (`getent`,
/// then `/etc/passwd` where there is no getent) — and runs the script through it with `-lc`. That is
/// how a directory only a login profile adds (`~/.bash_profile` for bash) is on the path: `sh` as
/// bash mimics historical sh startup and never reads it. A login shell that is not there, or that
/// cannot run the script (fish and csh do not parse POSIX sh), ends in `sh -lc`, as before. The
/// script reaches the shell as an argument, so no shell string is ever built from data.
///
/// Exit 0 (found) and 90 (the script ran and tmux is not there) are final: running `sh -lc` as well
/// would load a second login profile only to ask the same question, inside the probe's one timeout.
pub(crate) const LOGIN_SHELL_WRAPPER: &str = "\
s=${SHELL:-}
if [ -z \"$s\" ] || [ ! -x \"$s\" ]; then
  s=$(getent passwd \"$(id -u)\" 2>/dev/null | cut -d: -f7)
fi
if [ -z \"$s\" ] || [ ! -x \"$s\" ]; then
  s=$(awk -F: -v u=\"$(id -u)\" '$3 == u { print $7; exit }' /etc/passwd 2>/dev/null)
fi
case \"$s\" in
  /*)
    \"$s\" -lc \"$1\"; rc=$?
    case \"$rc\" in 0|90) exit \"$rc\" ;; esac
    ;;
esac
exec sh -lc \"$1\"
";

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
        self.tmux_with(tmux_path, socket, args, &[])
    }

    /// [`tmux`] for a person's pane: `askpass` is that pane's askpass environment, and an SSH
    /// command then asks there instead of refusing the login. Empty `askpass` is [`tmux`].
    pub(crate) fn tmux_with(
        &self,
        tmux_path: &str,
        socket: Option<&Socket>,
        args: &[&str],
        askpass: &[(String, String)],
    ) -> Result<Launch, RunError> {
        let words = words(socket, args);
        self.command(PathBuf::from(tmux_path), &words, askpass)
    }

    /// A fixed POSIX script on the connection, run through the connection's login shell when it
    /// can run it and through `sh` otherwise ([`LOGIN_SHELL_WRAPPER`]). The script is a constant
    /// of ours (the probe's search), never text from outside, and it reaches the shell as an
    /// argument rather than inside a command line.
    pub(crate) fn shell(&self, script: &str) -> Result<Launch, RunError> {
        self.shell_with(script, &[])
    }

    /// [`shell`] for a person's pane. See [`Transport::tmux_with`].
    pub(crate) fn shell_with(
        &self,
        script: &str,
        askpass: &[(String, String)],
    ) -> Result<Launch, RunError> {
        self.command(
            PathBuf::from("sh"),
            &[
                "-c".to_string(),
                LOGIN_SHELL_WRAPPER.to_string(),
                "tmux-probe".to_string(),
                script.to_string(),
            ],
            askpass,
        )
    }

    fn command(
        &self,
        program: PathBuf,
        words: &[String],
        askpass: &[(String, String)],
    ) -> Result<Launch, RunError> {
        match self {
            Transport::Local => Ok(Launch {
                program,
                args: words.to_vec(),
                env: Vec::new(),
            }),
            Transport::Wsl(distro) => {
                let launch = wsl::launch(distro, &program.to_string_lossy(), words, "");
                Ok(Launch {
                    program: PathBuf::from("wsl.exe"),
                    args: launch.args,
                    env: Vec::new(),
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
                // `launch` asks for a terminal (`-tt`) for a pane; a command read here wants none.
                // With nowhere to ask, never prompt. A person's pane passes its askpass environment,
                // and then ssh asks in that pane (as `HostSsh::command`).
                if let Some(first) = args.first_mut() {
                    *first = "-T".to_string();
                }
                if askpass.is_empty() {
                    args.insert(1, "-oBatchMode=yes".to_string());
                }
                Ok(Launch {
                    program: ssh_path,
                    args,
                    env: askpass.to_vec(),
                })
            }
        }
    }
}

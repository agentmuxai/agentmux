// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Running one tmux command and reading what it left behind (§3.2): a timeout (10 s by default),
//! a cap on each output stream (1 MiB), and never a shell string built from data.
//!
//! The command is killed when the timeout ends, so a host that stops answering never holds the
//! caller. A stream that reaches the cap is closed, which ends a command still writing to it; the
//! result says it was truncated rather than pretending the output was complete.

use std::fmt;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};

use super::socket::Socket;
use super::transport::Launch;

/// How long a tmux command may take unless the caller says otherwise.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// How long the probe may take: finding tmux on a host opens the connection first, which on SSH
/// is slower than the command itself.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(15);

/// How long a probe may wait when its ssh can ask for a password or a passphrase. The ordinary
/// probe limit kills ssh while the person is still answering, and the next probe asks again.
pub const PROBE_ASKPASS_TIMEOUT: Duration = Duration::from_secs(120);

/// Most bytes kept from each output stream.
pub const MAX_OUTPUT: usize = 1024 * 1024;

/// What a command left behind. `stdout` and `stderr` are bytes: tmux names and pane contents are
/// not necessarily UTF-8, and a caller that needs text decides how to read them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    /// The exit code, or `None` when a signal ended the command.
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// A stream reached [`MAX_OUTPUT`] and the rest was dropped.
    pub truncated: bool,
}

impl Output {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }

    /// `stdout` as text, with invalid bytes replaced (a display convenience; the bytes are the
    /// value).
    pub fn stdout_lossy(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    /// `stderr` as text, with invalid bytes replaced.
    pub fn stderr_lossy(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
}

/// Why a command did not run, or did not finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    /// The connection name is not one this module can reach.
    BadConnection(String),
    /// A program the transport needs is not on this machine (`ssh`).
    MissingProgram(&'static str),
    /// An argument held a NUL, which no operating system passes in an argument.
    InvalidArgument,
    /// The process could not be started.
    Spawn { program: String, detail: String },
    /// Reading its output failed.
    Io { detail: String },
    /// It was still running when the timeout ended, and was killed.
    Timeout { after: Duration },
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunError::BadConnection(detail) => write!(f, "{detail}"),
            RunError::MissingProgram(program) => {
                write!(f, "the `{program}` command was not found")
            }
            RunError::InvalidArgument => f.write_str("a tmux command cannot carry a NUL byte"),
            RunError::Spawn { program, detail } => {
                write!(f, "`{program}` could not be run: {detail}")
            }
            RunError::Io { detail } => {
                write!(f, "reading the tmux command's output failed: {detail}")
            }
            RunError::Timeout { after } => write!(
                f,
                "the tmux command did not finish within {} s",
                after.as_secs()
            ),
        }
    }
}

impl std::error::Error for RunError {}

/// Run one tmux command on `connection` and `socket`, using the cached probe for the connection.
/// A caller with the `tmux:path` setting resolved calls [`super::probe_cached`] itself and then
/// [`super::Probe::run`].
pub async fn run(connection: &str, socket: &Socket, args: &[&str]) -> Result<Output, RunError> {
    let probe = super::probe_cached(connection, None)
        .await
        .map_err(|error| RunError::BadConnection(error.to_string()))?;
    probe.run(socket, args).await
}

/// The process for `launch`, with the usual sanitizing and no window. Its streams are the caller's.
fn command_for(launch: &Launch) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(&launch.program);
    command.args(&launch.args).kill_on_drop(true);
    #[cfg(windows)]
    {
        use agentmux_common::win32::NoWindow;
        command.no_window();
    }
    crate::backend::pane_env::sanitize_process_command(&mut command);
    // After the sanitizing, as `HostSsh` does: askpass needs srv's address and its own key.
    for (key, value) in &launch.env {
        command.env(key, value);
    }
    command
}

/// A process that stays running, with its input and output piped: the control-mode client.
pub(crate) struct Piped {
    pub stdin: tokio::process::ChildStdin,
    pub stdout: tokio::process::ChildStdout,
    /// Held so that dropping it, with the pipes, ends the process.
    pub child: tokio::process::Child,
}

/// Starts `launch` with its input and output piped and its error output dropped.
pub(crate) fn spawn_piped(launch: &Launch) -> Result<Piped, RunError> {
    let mut command = command_for(launch);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command.spawn().map_err(|error| RunError::Spawn {
        program: launch.program.display().to_string(),
        detail: error.to_string(),
    })?;
    match (child.stdin.take(), child.stdout.take()) {
        (Some(stdin), Some(stdout)) => Ok(Piped { stdin, stdout, child }),
        _ => Err(RunError::Io {
            detail: "its input and output were not piped".to_string(),
        }),
    }
}

/// Start `launch` and read its output, killing it at `timeout`.
pub(crate) async fn execute(launch: Launch, timeout: Duration) -> Result<Output, RunError> {
    let mut command = command_for(&launch);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|error| RunError::Spawn {
        program: launch.program.display().to_string(),
        detail: error.to_string(),
    })?;
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(RunError::Io {
            detail: "its output was not piped".to_string(),
        });
    };

    let waited = tokio::time::timeout(timeout, async {
        let (out, err, status) = tokio::join!(
            read_stream(stdout, MAX_OUTPUT),
            read_stream(stderr, MAX_OUTPUT),
            child.wait()
        );
        let (out, out_cut) = out?;
        let (err, err_cut) = err?;
        Ok::<_, std::io::Error>((out, err, out_cut || err_cut, status?))
    })
    .await;

    match waited {
        Ok(Ok((stdout, stderr, truncated, status))) => Ok(Output {
            code: status.code(),
            stdout,
            stderr,
            truncated,
        }),
        Ok(Err(error)) => Err(RunError::Io {
            detail: error.to_string(),
        }),
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err(RunError::Timeout { after: timeout })
        }
    }
}

/// Read at most `limit` bytes, saying whether more arrived. The reader is taken by value so it is
/// dropped when this returns, which closes a capped stream: a command still writing to it sees
/// the pipe close and ends instead of blocking until the timeout.
async fn read_stream<R: AsyncRead + Unpin>(
    reader: R,
    limit: usize,
) -> std::io::Result<(Vec<u8>, bool)> {
    let mut bytes = Vec::new();
    reader
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .await?;
    let truncated = bytes.len() > limit;
    bytes.truncate(limit);
    Ok((bytes, truncated))
}

/// Whether `args` are words an operating system will pass: no NUL.
pub(crate) fn arguments_are_passed(args: &[&str]) -> bool {
    args.iter().all(|arg| !arg.contains('\0'))
}

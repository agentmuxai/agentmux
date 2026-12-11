// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The container channel of an ACP agent: the agent's process is one long-lived `docker exec` in the agent's container, its
//! stdin open, its output split into stdout and stderr. `AcpController` talks to it through the same three pipes and the same
//! exit and kill calls it uses for a process on the host (`blockcontroller/acp_spawn.rs`), so lifecycle, restart with
//! `session/load`, stop and crash reporting are one piece of code for every ACP harness.
//! `docs/specs/SPEC_ACP_AGENTS_IN_CONTAINERS_2026_12_09.md` section 3.
//!
//! What this file guarantees (G1 to G6 of the spec):
//! - the process runs as the `agent` user, from a fixed argument vector, in its own process group; nothing the agent writes
//!   reaches a new exec, and the stop exec signals only the group it checked is this session's;
//! - a line of output over [`MAX_LINE_BYTES`] ends the session;
//! - the end of the session carries a reason (out of memory, the container stopped, a failed connection) when the exit code
//!   alone would not say why.
//!
//! Docker is reached through [`ExecApi`] so the channel is tested against a fake exec, with no daemon.

use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bollard::container::LogOutput;
use futures_util::future::BoxFuture;
use futures_util::StreamExt;
use tokio::io::{AsyncWrite, AsyncWriteExt, DuplexStream};
use tokio::sync::watch;

use super::{ContainerError, ContainerManager};

/// A line of the agent's output longer than this ends the session (the host path has no cap; the container path does, behind
/// the same seam).
pub const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;
/// How much output waits between the exec's stream and the controller's reader before the stream is not read any more.
const PIPE_BYTES: usize = 256 * 1024;
/// After `TERM`, how long the group has to end before `KILL`; and how long `KILL` has.
const TERM_GRACE: Duration = Duration::from_secs(3);
const KILL_GRACE: Duration = Duration::from_secs(3);
/// How long to wait for Docker to report the exit code after the output ended.
const EXIT_WAIT: Duration = Duration::from_secs(5);
/// A short exec (a stop, a check) that has not ended by then is given up on.
const SHORT_LIMIT: Duration = Duration::from_secs(10);
/// The user the session process and its stop run as, whatever the image's own default is.
pub const AGENT_USER: &str = "agent";
/// Where a session's process records its pid (`<dir>/<session id>.pid`); a folder only `agent` can read.
pub const PID_DIR: &str = "/tmp/agentmux-acp";
/// The environment variable that marks a session's process: the stop exec signals a group only if its leader has it.
pub const SESSION_ENV: &str = "AGENTMUX_ACP_ID";

/// Runs the session's process: records its pid, then becomes the harness. `$1` is the pid file, the rest the argument vector.
/// The `umask` is only for the pid file and its folder (a subshell), so the harness keeps the mask it would have had.
const LAUNCH_SCRIPT: &str = r#"(umask 077; mkdir -p "${1%/*}" && echo $$ > "$1") && shift && exec "$@""#;

/// Signals a session's process group, after checking that the pid file still names this session's process. The pid file is in
/// a folder the agent can write, so it is not trusted: the pid must be above 1, be the leader of its own process group and
/// session, and carry this session's marker in its environment. `$1` pid file, `$2` session id, `$3` signal name.
/// The last line is the shell's own `kill`, not `exec kill`: the image's external `kill` (procps) refuses `-s NAME -- -PGID`
/// with its usage text, found by the first Linux run, and left the harness running.
const STOP_SCRIPT: &str = r#"pid=$(cat "$1" 2>/dev/null) || exit 0
case "$pid" in ''|*[!0-9]*) exit 0 ;; esac
[ "$pid" -gt 1 ] || exit 0
ids=$(ps -o pgid= -o sid= -p "$pid" 2>/dev/null) || exit 0
set -- $ids "$pid" "$2" "$3"
[ "$1" = "$3" ] && [ "$2" = "$3" ] || exit 0
tr '\0' '\n' < "/proc/$3/environ" 2>/dev/null | grep -qx "AGENTMUX_ACP_ID=$4" || exit 0
kill -s "$5" -- "-$3""#;

/// One exec to start in the agent's container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecRequest {
    pub argv: Vec<String>,
    /// `KEY=value` pairs, passed through the Docker socket and never on an argument vector.
    pub env: Vec<(String, String)>,
    pub working_dir: Option<String>,
    pub user: String,
    pub attach_stdin: bool,
}

/// What a short exec printed, and how it ended (`None`: Docker did not say).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortRun {
    pub exit: Option<i64>,
    pub output: String,
}

/// What the channel needs of Docker.
pub trait ExecApi: Send + Sync + 'static {
    /// Starts an exec and attaches to it.
    fn start(&self, req: ExecRequest) -> BoxFuture<'_, Result<super::ExecSession, ContainerError>>;
    /// The exit code of an exec that has ended (`None` while Docker reports none).
    fn exit_code<'a>(&'a self, exec_id: &'a str) -> BoxFuture<'a, Result<Option<i64>, ContainerError>>;
    /// Runs a short exec to its end and collects its output (bounded in size and time).
    fn run_short(&self, req: ExecRequest) -> BoxFuture<'_, Result<ShortRun, ContainerError>>;
    /// How many processes the kernel has killed in the container for memory since it started.
    fn oom_kill_count(&self) -> BoxFuture<'_, Option<u64>>;
    /// Whether the container is running now (a fresh answer, `false` when Docker can't say).
    fn is_running(&self) -> BoxFuture<'_, bool>;
}

/// [`ExecApi`] over the real daemon, for one container.
pub struct DockerExec {
    manager: ContainerManager,
    container: String,
}

impl DockerExec {
    pub fn new(manager: ContainerManager, container: impl Into<String>) -> Self {
        Self { manager, container: container.into() }
    }
}

impl ExecApi for DockerExec {
    fn start(&self, req: ExecRequest) -> BoxFuture<'_, Result<super::ExecSession, ContainerError>> {
        Box::pin(async move {
            self.manager
                .exec_as(&self.container, &req.argv, req.working_dir.as_deref(), &req.env, req.attach_stdin, Some(&req.user))
                .await
        })
    }

    fn exit_code<'a>(&'a self, exec_id: &'a str) -> BoxFuture<'a, Result<Option<i64>, ContainerError>> {
        Box::pin(async move { self.manager.inspect_exec(exec_id).await })
    }

    fn run_short(&self, req: ExecRequest) -> BoxFuture<'_, Result<ShortRun, ContainerError>> {
        Box::pin(async move {
            let session = self
                .manager
                .exec_as(&self.container, &req.argv, req.working_dir.as_deref(), &req.env, false, Some(&req.user))
                .await?;
            let exec_id = session.exec_id.clone();
            let mut stream = session.output;
            let mut output = String::new();
            let drain = async {
                while let Some(Ok(frame)) = stream.next().await {
                    output.push_str(&String::from_utf8_lossy(&frame.into_bytes()));
                    if output.len() > 16 * 1024 {
                        break;
                    }
                }
            };
            let _ = tokio::time::timeout(SHORT_LIMIT, drain).await;
            let exit = self.manager.inspect_exec(&exec_id).await.ok().flatten();
            Ok(ShortRun { exit, output })
        })
    }

    fn oom_kill_count(&self) -> BoxFuture<'_, Option<u64>> {
        Box::pin(async move { self.manager.oom_kill_count(&self.container).await })
    }

    fn is_running(&self) -> BoxFuture<'_, bool> {
        Box::pin(async move {
            match self.manager.inner.docker.inspect_container(&self.container, None).await {
                Ok(details) => details.state.and_then(|s| s.running).unwrap_or(false),
                Err(_) => false,
            }
        })
    }
}

/// What to run: the harness's argument vector (the CLI first), its environment and its folder, both as the container sees them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpExecSpec {
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    pub working_dir: String,
}

/// Why the output of the session stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PumpEnd {
    /// Docker closed the stream: the process ended, or the container did.
    StreamEnded,
    /// A line over [`MAX_LINE_BYTES`].
    LineTooLarge,
    /// The reader of stdout went away.
    ReaderGone,
    /// The connection to Docker failed.
    Error(String),
}

/// How the session's process ended: the code (`-1` when none was reported) and, when the code alone does not say why, a reason
/// the pane can show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelExit {
    pub code: i32,
    pub reason: Option<String>,
}

/// The session's process, as the controller's waiter holds it.
pub struct ContainerAcpProcess {
    api: Arc<dyn ExecApi>,
    exec_id: String,
    session_id: String,
    pid_file: String,
    ended: watch::Receiver<Option<PumpEnd>>,
    oom_before: Option<u64>,
}

/// A started session: the pipes the controller uses and the handle that waits for the end and stops it.
pub struct LaunchedExec {
    pub stdin: Pin<Box<dyn AsyncWrite + Send>>,
    pub stdout: DuplexStream,
    pub stderr: DuplexStream,
    pub process: ContainerAcpProcess,
}

/// The argument vector of the session's exec: a fresh process group that records its pid and becomes the harness.
fn launch_argv(pid_file: &str, argv: &[String]) -> Vec<String> {
    let mut full: Vec<String> = ["setsid", "-w", "sh", "-c", LAUNCH_SCRIPT, "agentmux-acp", pid_file].iter().map(|s| s.to_string()).collect();
    full.extend(argv.iter().cloned());
    full
}

/// The argument vector of the stop exec for `signal` (`TERM` or `KILL`).
fn stop_argv(pid_file: &str, session_id: &str, signal: &str) -> Vec<String> {
    ["sh", "-c", STOP_SCRIPT, "agentmux-acp-stop", pid_file, session_id, signal].iter().map(|s| s.to_string()).collect()
}

fn pid_file_of(session_id: &str) -> String {
    format!("{PID_DIR}/{session_id}.pid")
}

/// Starts the session's process in the container.
pub async fn launch(api: Arc<dyn ExecApi>, spec: AcpExecSpec) -> Result<LaunchedExec, ContainerError> {
    let session_id = uuid::Uuid::new_v4().simple().to_string();
    let pid_file = pid_file_of(&session_id);
    let mut env = spec.env;
    env.push((SESSION_ENV.to_string(), session_id.clone()));
    let oom_before = api.oom_kill_count().await;
    let session = api
        .start(ExecRequest {
            argv: launch_argv(&pid_file, &spec.argv),
            env,
            working_dir: Some(spec.working_dir),
            user: AGENT_USER.to_string(),
            attach_stdin: true,
        })
        .await?;
    let (out_w, out_r) = tokio::io::duplex(PIPE_BYTES);
    let (err_w, err_r) = tokio::io::duplex(PIPE_BYTES);
    let (end_tx, end_rx) = watch::channel(None);
    tokio::spawn(pump(session.output, out_w, err_w, end_tx));
    Ok(LaunchedExec {
        stdin: session.input,
        stdout: out_r,
        stderr: err_r,
        process: ContainerAcpProcess { api, exec_id: session.exec_id, session_id, pid_file, ended: end_rx, oom_before },
    })
}

/// Adds a frame to the length of the line in progress (`line`); true when that line is over [`MAX_LINE_BYTES`].
fn line_too_large(line: &mut usize, frame: &[u8]) -> bool {
    for piece in frame.split_inclusive(|b| *b == b'\n') {
        if piece.ends_with(b"\n") {
            *line = 0;
        } else {
            *line += piece.len();
            if *line > MAX_LINE_BYTES {
                return true;
            }
        }
    }
    false
}

/// Copies the exec's output frames to the two pipes and says how it ended. Reading stops when the controller's reader is slow
/// (the pipe is full), so a flood waits in Docker's stream and not in memory.
async fn pump(
    mut output: Pin<Box<dyn futures_util::Stream<Item = Result<LogOutput, bollard::errors::Error>> + Send>>,
    mut out: DuplexStream,
    mut err: DuplexStream,
    end: watch::Sender<Option<PumpEnd>>,
) {
    let mut out_line = 0usize;
    let mut err_line = 0usize;
    let result = loop {
        match output.next().await {
            None => break PumpEnd::StreamEnded,
            Some(Err(e)) => break PumpEnd::Error(e.to_string()),
            Some(Ok(LogOutput::StdOut { message })) => {
                if line_too_large(&mut out_line, &message) {
                    break PumpEnd::LineTooLarge;
                }
                if out.write_all(&message).await.is_err() {
                    break PumpEnd::ReaderGone;
                }
            }
            Some(Ok(LogOutput::StdErr { message })) => {
                // The controller's stderr drain buffers a whole line, so a line without an end is capped like stdout's.
                if line_too_large(&mut err_line, &message) {
                    break PumpEnd::LineTooLarge;
                }
                // Nobody reading stderr is not an error: the harness logs there.
                let _ = err.write_all(&message).await;
            }
            Some(Ok(_)) => {}
        }
    };
    // Dropping the writers ends both pipes, which the controller's readers see as end of file.
    drop(out);
    drop(err);
    let _ = end.send(Some(result));
}

impl ContainerAcpProcess {
    /// Waits for the session to end and says how. A line too large ends the exec first.
    pub async fn wait(&mut self) -> ChannelExit {
        let end = match self.ended.wait_for(|v| v.is_some()).await {
            Ok(v) => v.clone().unwrap_or(PumpEnd::StreamEnded),
            Err(_) => PumpEnd::Error("the container channel stopped".to_string()),
        };
        if matches!(end, PumpEnd::LineTooLarge | PumpEnd::ReaderGone) {
            self.signal("KILL").await;
        }
        let code = self.exit_code().await;
        let mut reason = match &end {
            PumpEnd::LineTooLarge => Some("the agent's output was too large".to_string()),
            PumpEnd::Error(e) => Some(format!("the connection to the container failed: {e}")),
            _ => None,
        };
        if reason.is_none() && code != Some(0) {
            reason = self.why_it_ended().await;
        }
        ChannelExit { code: code.and_then(|c| i32::try_from(c).ok()).unwrap_or(-1), reason }
    }

    /// Ends the process group: `TERM`, then `KILL` if it is still there after a few seconds. Returns when the output ended or
    /// the time is up.
    pub async fn kill(&mut self) {
        if self.ended.borrow().is_some() {
            return;
        }
        self.signal("TERM").await;
        if tokio::time::timeout(TERM_GRACE, self.ended.wait_for(|v| v.is_some())).await.is_ok() {
            return;
        }
        self.signal("KILL").await;
        let _ = tokio::time::timeout(KILL_GRACE, self.ended.wait_for(|v| v.is_some())).await;
    }

    /// The stop exec, as `agent`, for one signal. A failure is not an error: the group may already be gone.
    async fn signal(&self, signal: &str) {
        let req = ExecRequest {
            argv: stop_argv(&self.pid_file, &self.session_id, signal),
            env: Vec::new(),
            working_dir: None,
            user: AGENT_USER.to_string(),
            attach_stdin: false,
        };
        if let Err(e) = self.api.run_short(req).await {
            tracing::warn!(exec = %self.exec_id, error = %e, "ACP in a container: the stop exec failed");
        }
    }

    /// Docker reports the code a moment after the stream ends; ask for a few seconds.
    async fn exit_code(&self) -> Option<i64> {
        let ask = async {
            loop {
                if let Ok(Some(code)) = self.api.exit_code(&self.exec_id).await {
                    return code;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        tokio::time::timeout(EXIT_WAIT, ask).await.ok()
    }

    /// Why a session that did not end cleanly ended: out of memory, or the container itself stopped.
    async fn why_it_ended(&self) -> Option<String> {
        if let (Some(before), Some(now)) = (self.oom_before, self.api.oom_kill_count().await) {
            if now > before {
                return Some("the agent ran out of memory".to_string());
            }
        }
        if !self.api.is_running().await {
            return Some("the container stopped".to_string());
        }
        None
    }
}

#[cfg(test)]
#[path = "acp_channel_tests.rs"]
mod tests;

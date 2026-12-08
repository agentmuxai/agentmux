//! How a control channel starts on a real connection: [`connector`] gives the session manager its
//! [`Connect`], which finds tmux on the connection, checks the session is there and starts
//! `tmux -C attach-session` with its input and output piped.
//!
//! What cannot get better by trying again ends the session at once ([`ConnectError::Fatal`]): tmux
//! missing or too old for control mode, the session gone, a connection that is not one. What can (a
//! link that is down, a host that does not answer) is [`ConnectError::Retry`], and the manager tries
//! again with its backoff. Asking whether the session exists first is what keeps a session killed
//! while the link was down from being retried for ever: tmux itself would only print an error and
//! exit, which looks like a dropped link.

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use tokio::io::AsyncWrite;
use tokio::process::{Child, ChildStdin};

use super::manager::{Connect, ConnectError, Stream};
use crate::backend::tmux::{probe_cached, Probe, ProbeError, RunError, Socket};

/// The writer of a control client's input. It owns the process too: dropping the writer closes the
/// pipe, which tells tmux to detach this client, and ends the process if that does not.
struct Input {
    stdin: ChildStdin,
    _child: Child,
}

impl AsyncWrite for Input {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.stdin).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stdin).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stdin).poll_shutdown(cx)
    }
}

/// What a probe's failure means for a session that wants to attach.
fn probe_failure(error: ProbeError) -> ConnectError {
    match error {
        // The link, not tmux: later it may answer.
        ProbeError::Connection { .. } | ProbeError::Timeout { .. } => {
            ConnectError::Retry(error.to_string())
        }
        other => ConnectError::Fatal(other.to_string()),
    }
}

fn run_failure(error: RunError) -> ConnectError {
    match error {
        RunError::Io { .. } | RunError::Timeout { .. } => ConnectError::Retry(error.to_string()),
        other => ConnectError::Fatal(other.to_string()),
    }
}

/// Finds tmux, checks `session`, and starts the control client.
async fn start(
    connection: &str,
    socket: Option<&Socket>,
    session: &str,
    path_override: Option<&str>,
) -> Result<Stream, ConnectError> {
    let probe: Probe = probe_cached(connection, path_override)
        .await
        .map_err(probe_failure)?;
    if !probe.supports_control_mode() {
        return Err(ConnectError::Fatal(format!(
            "tmux {} is too old to mirror: 3.2 or newer is needed",
            probe.version()
        )));
    }
    let target = format!("={session}");
    let has = probe
        .run_on(socket, &["has-session", "-t", target.as_str()])
        .await
        .map_err(run_failure)?;
    match has.code {
        Some(0) => {}
        // ssh could not reach the host: not tmux's answer.
        Some(255) if probe.is_ssh() => {
            return Err(ConnectError::Retry("the connection failed".to_string()));
        }
        None => {
            return Err(ConnectError::Retry(
                "tmux was ended by a signal".to_string(),
            ))
        }
        Some(_) => {
            return Err(ConnectError::Fatal(format!(
                "the tmux session {session} does not exist"
            )));
        }
    }
    let piped = probe.spawn_control(socket, session).map_err(run_failure)?;
    Ok(Stream::new(
        piped.stdout,
        Input {
            stdin: piped.stdin,
            _child: piped.child,
        },
    ))
}

/// The [`Connect`] of a session on `connection` (`local`, `wsl://<distro>`, an ssh destination),
/// on `socket` (`None`: tmux's default). `path_override` is the `tmux:path` setting's value.
pub fn connector(
    connection: String,
    socket: Option<Socket>,
    session: String,
    path_override: Option<String>,
) -> Connect {
    Arc::new(move || {
        let (connection, socket, session, path) = (
            connection.clone(),
            socket.clone(),
            session.clone(),
            path_override.clone(),
        );
        Box::pin(
            async move { start(&connection, socket.as_ref(), &session, path.as_deref()).await },
        )
    })
}

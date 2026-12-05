//! The control channel: one live control-mode session, run as a task over any byte stream.
//!
//! [`Client`] has no I/O. This module gives it some. [`start`] takes the two halves of a
//! stream (a child's stdout and stdin, a pty, an ssh channel, a test's in-memory pipe) and
//! returns a [`Channel`] to send commands with and a receiver of what the server says.
//! How tmux is started on a connection is the caller's business; the channel never builds a
//! command line.
//!
//! - **Commands.** [`Channel::request`] waits for the reply; [`Channel::send`] does not
//!   (key input, where a reply carries nothing). Both are written in order and answered in
//!   order. At most [`MAX_IN_FLIGHT`] commands wait for a reply: past that, the call waits its
//!   turn instead of piling up on the server.
//! - **A server that stops answering.** A reply later than the timeout (10 s by default)
//!   means the session is wedged, so the channel closes with [`CloseReason::ReplyTimeout`]
//!   and the owner reconnects. Replies are matched by order, so one that never comes would
//!   shift every later answer onto the wrong command.
//! - **Output is never held back here.** The receiver is unbounded: a slow pane must not stop
//!   the replies behind it, so the pane's own bounded buffer decides when to ask tmux to
//!   pause it (`refresh-client -A %N:pause`). The channel reads as fast as the stream gives.
//! - **Closing.** `%exit`, the end of the stream, a read or write error, a timeout and
//!   [`Channel::close`] all end in one [`ChannelEvent::Closed`] with the reason; every command
//!   still waiting gets [`ChannelError::Closed`]. The task then stops and drops the stream,
//!   which for a child's stdin is what detaches a `-C` client.

use std::collections::VecDeque;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

use super::client::{Client, ClientEvent, CommandId, SendError};
use super::commands::Command;
use super::event::{Notification, Reply};

/// Most commands waiting for a reply at once.
pub const MAX_IN_FLIGHT: usize = 64;

/// How long a command may wait for its reply.
pub const REPLY_TIMEOUT: Duration = Duration::from_secs(10);

/// Bytes asked of the stream per read.
const READ_CHUNK: usize = 64 * 1024;

/// Requests queued between a [`Channel`] and its task.
const REQUEST_QUEUE: usize = 256;

/// The limits of a channel. The defaults are the spec's; tests shrink them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelConfig {
    pub max_in_flight: usize,
    pub reply_timeout: Duration,
}

impl Default for ChannelConfig {
    fn default() -> Self {
        Self {
            max_in_flight: MAX_IN_FLIGHT,
            reply_timeout: REPLY_TIMEOUT,
        }
    }
}

/// Why a channel ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseReason {
    /// The server said `%exit`, with its reason when it gave one (the server was killed, the
    /// session ended, another client detached this one).
    Exit(Option<String>),
    /// The stream ended without `%exit`.
    EndOfStream,
    /// A command was not answered in time.
    ReplyTimeout,
    /// Reading or writing the stream failed.
    Io(String),
    /// [`Channel::close`] or the drop of every [`Channel`] handle.
    Requested,
}

/// What the server said, besides the replies to commands that were asked with
/// [`Channel::request`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChannelEvent {
    Notification(Notification),
    /// A reply nobody asked for: the one tmux gives to the attach itself.
    Reply(Reply),
    /// A line that was neither a notification nor part of a reply.
    Stray(Vec<u8>),
    /// The last event of a channel.
    Closed(CloseReason),
}

/// A command did not get its reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelError {
    /// The channel is closed (or closed while the command waited).
    Closed,
}

impl std::fmt::Display for ChannelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the tmux control channel is closed")
    }
}

impl std::error::Error for ChannelError {}

enum Request {
    Command {
        command: Command,
        reply: Option<oneshot::Sender<Result<Reply, ChannelError>>>,
    },
    Close,
}

/// The handle to a running channel. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Channel {
    requests: mpsc::Sender<Request>,
}

impl Channel {
    /// Sends `command` and waits for its reply, which may be an error reply
    /// (`ReplyStatus::Error`): that is tmux's answer, not a failure of the channel.
    pub async fn request(&self, command: Command) -> Result<Reply, ChannelError> {
        let (tx, rx) = oneshot::channel();
        self.requests
            .send(Request::Command {
                command,
                reply: Some(tx),
            })
            .await
            .map_err(|_| ChannelError::Closed)?;
        rx.await.map_err(|_| ChannelError::Closed)?
    }

    /// Sends `command` and does not wait for the reply. It is still counted against
    /// [`MAX_IN_FLIGHT`] until tmux answers.
    pub async fn send(&self, command: Command) -> Result<(), ChannelError> {
        self.requests
            .send(Request::Command {
                command,
                reply: None,
            })
            .await
            .map_err(|_| ChannelError::Closed)
    }

    /// Ends the channel: the stream is dropped, which detaches this client and leaves the
    /// session running.
    pub async fn close(&self) {
        let _ = self.requests.send(Request::Close).await;
    }

    /// The task has ended.
    pub fn is_closed(&self) -> bool {
        self.requests.is_closed()
    }
}

/// Runs a channel over `reader` and `writer` and returns its handle and the events the server
/// sends. The task ends with a [`ChannelEvent::Closed`]; after it the receiver yields `None`.
pub fn start<R, W>(
    reader: R,
    writer: W,
    config: ChannelConfig,
) -> (Channel, mpsc::UnboundedReceiver<ChannelEvent>)
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (requests, request_rx) = mpsc::channel(REQUEST_QUEUE);
    let (events_tx, events_rx) = mpsc::unbounded_channel();
    tokio::spawn(run(reader, writer, config, request_rx, events_tx));
    (Channel { requests }, events_rx)
}

/// A command waiting for its reply.
struct Waiter {
    id: CommandId,
    sent: Instant,
    reply: Option<oneshot::Sender<Result<Reply, ChannelError>>>,
}

async fn run<R, W>(
    mut reader: R,
    mut writer: W,
    config: ChannelConfig,
    mut requests: mpsc::Receiver<Request>,
    events: mpsc::UnboundedSender<ChannelEvent>,
) where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let max_in_flight = config.max_in_flight.max(1);
    let mut client = Client::new();
    let mut waiting: VecDeque<Waiter> = VecDeque::new();
    let mut out: Vec<u8> = Vec::new();
    let mut buf = vec![0u8; READ_CHUNK];

    let reason = loop {
        let can_take = waiting.len() < max_in_flight;
        let deadline = waiting.front().map(|w| w.sent + config.reply_timeout);
        let timeout = async {
            match deadline {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };

        // Biased: what the server said is taken before anything else, so the end of the stream
        // is reported as the end of the stream and not as the write error it causes.
        tokio::select! {
            biased;
            read = reader.read(&mut buf) => match read {
                Ok(0) => {
                    forward(&events, &mut waiting, client.finish());
                    break CloseReason::EndOfStream;
                }
                Ok(n) => {
                    let produced = client.feed(&buf[..n]);
                    if let Some(reason) = forward(&events, &mut waiting, produced) {
                        break reason;
                    }
                }
                Err(e) => {
                    forward(&events, &mut waiting, client.finish());
                    break CloseReason::Io(e.to_string());
                }
            },
            written = writer.write(&out), if !out.is_empty() => match written {
                Ok(n) => {
                    out.drain(..n);
                }
                Err(e) => {
                    forward(&events, &mut waiting, client.finish());
                    break CloseReason::Io(e.to_string());
                }
            },
            request = requests.recv(), if can_take => match request {
                Some(Request::Command { command, reply }) => match client.send(command) {
                    Ok((id, wire)) => {
                        out.extend_from_slice(&wire);
                        waiting.push_back(Waiter { id, sent: Instant::now(), reply });
                    }
                    Err(SendError::Closed | SendError::TooManyPending) => {
                        if let Some(tx) = reply {
                            let _ = tx.send(Err(ChannelError::Closed));
                        }
                    }
                },
                Some(Request::Close) | None => {
                    forward(&events, &mut waiting, client.finish());
                    break CloseReason::Requested;
                }
            },
            _ = timeout => {
                forward(&events, &mut waiting, client.finish());
                break CloseReason::ReplyTimeout;
            }
        }
    };

    for waiter in waiting.drain(..) {
        if let Some(tx) = waiter.reply {
            let _ = tx.send(Err(ChannelError::Closed));
        }
    }
    let _ = events.send(ChannelEvent::Closed(reason));
    // The stream is dropped here. Flushing first would hold a wedged server's channel open.
    drop(writer);
}

/// Hands what the client produced to the waiters and the event receiver. Returns the reason
/// when one of the events is the server's `%exit`.
fn forward(
    events: &mpsc::UnboundedSender<ChannelEvent>,
    waiting: &mut VecDeque<Waiter>,
    produced: Vec<ClientEvent>,
) -> Option<CloseReason> {
    let mut closed = None;
    for event in produced {
        match event {
            ClientEvent::Notification(n) => {
                if let Notification::Exit { reason } = &n {
                    closed = Some(CloseReason::Exit(reason.clone()));
                }
                let _ = events.send(ChannelEvent::Notification(n));
            }
            ClientEvent::Reply {
                id: Some(id),
                reply,
                ..
            } => match waiting.iter().position(|w| w.id == id) {
                Some(at) => {
                    let waiter = waiting.remove(at).expect("position is in range");
                    if let Some(tx) = waiter.reply {
                        let _ = tx.send(Ok(reply));
                    }
                }
                None => {
                    let _ = events.send(ChannelEvent::Reply(reply));
                }
            },
            ClientEvent::Reply {
                id: None, reply, ..
            } => {
                let _ = events.send(ChannelEvent::Reply(reply));
            }
            ClientEvent::Stray(line) => {
                let _ = events.send(ChannelEvent::Stray(line));
            }
            ClientEvent::Lost { id, .. } => {
                if let Some(at) = waiting.iter().position(|w| w.id == id) {
                    let waiter = waiting.remove(at).expect("position is in range");
                    if let Some(tx) = waiter.reply {
                        let _ = tx.send(Err(ChannelError::Closed));
                    }
                }
            }
        }
    }
    closed
}

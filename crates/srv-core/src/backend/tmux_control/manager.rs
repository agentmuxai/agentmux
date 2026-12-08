//! The session manager: one control channel per (connection, session), kept alive for as long as
//! the mirror wants it.
//!
//! [`Manager::attach`] takes a [`Connect`] (how to start `tmux -C` on that connection and give
//! back its stream; how that is done per platform is the caller's) and runs a task that
//!
//! - connects, starts a [`Channel`](super::channel::Channel) over the stream and sets
//!   `refresh-client -f pause-after=2` (tmux 3.2 or newer; an older tmux answers with an error and
//!   the session runs without flow control);
//! - hands the caller what happens as [`SessionEvent`]s: the channel is up, output of the panes
//!   (`%output` and `%extended-output` are one [`SessionEvent::Output`]), every other notification;
//! - watches output with [`Flow`](super::flow::Flow): the caller reports what it has taken with
//!   [`SessionHandle::taken`], and a pane the caller cannot keep up with is paused and continued;
//! - reconnects when the link drops, with the durable backoff (1, 2, 5, 10, then every 30
//!   seconds, never giving up), and says so: [`SessionEvent::Down`], then [`SessionEvent::Up`]
//!   again, after which the caller rebuilds the session's state;
//! - ends when the server says `%exit`, when the caller detaches, when the connection reports it
//!   can never work ([`ConnectError::Fatal`]: tmux missing or too old, the session gone, the login
//!   refused) or when the caller drops its receiver: one [`SessionEvent::Ended`], then nothing.
//!
//! The channel's own commands are reached through [`SessionHandle::request`] while the session is
//! up; while it is down they fail with [`RequestError::NotConnected`].

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use super::channel::{self, Channel, ChannelConfig, ChannelEvent, CloseReason};
use super::commands::{continue_pane, pause_pane, set_pause_after, Command};
use super::event::{Notification, Reply, ReplyStatus};
use super::flow::{Flow, FlowAction, HIGH_MARK, LOW_MARK};
use super::ids::PaneId;
use crate::backend::blockcontroller::durable_ssh::backoff;

/// What tmux is asked for at attach: a pane whose output we have not taken for this many seconds is
/// paused by tmux itself.
pub const PAUSE_AFTER_SECS: u32 = 2;

/// A connection that stays up this long is a good one: the backoff starts over after it drops.
pub const STABLE_AFTER: Duration = Duration::from_secs(10);

/// One control stream: the two halves of what `tmux -C` is run on.
pub struct Stream {
    pub reader: Box<dyn AsyncRead + Unpin + Send>,
    pub writer: Box<dyn AsyncWrite + Unpin + Send>,
}

impl Stream {
    pub fn new<R, W>(reader: R, writer: W) -> Self
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        Self {
            reader: Box::new(reader),
            writer: Box::new(writer),
        }
    }
}

/// Why a connection could not be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectError {
    /// A try later may work (the link is down, the host is not answering).
    Retry(String),
    /// No later try will (tmux is missing or too old, the session is gone, the login was refused).
    Fatal(String),
}

/// Starts a control-mode client on the connection and gives back its stream. Called again on every
/// reconnect.
pub type Connect = Arc<
    dyn Fn() -> Pin<Box<dyn Future<Output = Result<Stream, ConnectError>> + Send>> + Send + Sync,
>;

/// The key of a session: a window or pane id is scoped by it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SessionKey {
    /// `local`, `wsl://<distro>` or an SSH destination, as the rest of AgentMux names a connection.
    pub connection: String,
    pub session: String,
}

impl SessionKey {
    pub fn new(connection: impl Into<String>, session: impl Into<String>) -> Self {
        Self {
            connection: connection.into(),
            session: session.into(),
        }
    }
}

/// The limits of a session. The defaults are the spec's; tests shrink them.
#[derive(Clone)]
pub struct SessionConfig {
    pub channel: ChannelConfig,
    pub high_mark: usize,
    pub low_mark: usize,
    pub pause_after_secs: u32,
    /// The wait before reconnect attempt `n` (0-based).
    pub backoff: fn(u32) -> Duration,
    pub stable_after: Duration,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            channel: ChannelConfig::default(),
            high_mark: HIGH_MARK,
            low_mark: LOW_MARK,
            pause_after_secs: PAUSE_AFTER_SECS,
            backoff,
            stable_after: STABLE_AFTER,
        }
    }
}

/// Why a session ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndReason {
    /// The server said `%exit`, with its reason when it gave one (the server was killed, the session
    /// ended, another client detached this one).
    Exit(Option<String>),
    /// [`SessionHandle::detach`], or the manager's.
    Detached,
    /// The connection can never work.
    Failed(String),
    /// The receiver of the events was dropped.
    Abandoned,
}

/// What happens to a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    /// The channel is up and ready for commands. `reconnected` is false the first time. The caller
    /// builds (or, after a reconnect, rebuilds) its state of the session now. `flow_control` is
    /// false when this tmux cannot pause panes.
    Up {
        reconnected: bool,
        flow_control: bool,
    },
    /// The link dropped; another try comes after `retry_in`. Every command in flight failed.
    Down { reason: String, retry_in: Duration },
    /// What a pane printed. Report it with [`SessionHandle::taken`] once it is dealt with.
    Output { pane: PaneId, data: Vec<u8> },
    /// Every other notification (`%pause` and `%continue` are the flow control's own, `%exit` is
    /// [`SessionEvent::Ended`]).
    Notification(Notification),
    /// The last event.
    Ended(EndReason),
}

/// A command could not be sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestError {
    /// The session is down (reconnecting, or ended) or the command was cut off by the link
    /// dropping.
    NotConnected,
}

impl std::fmt::Display for RequestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the tmux session is not connected")
    }
}

impl std::error::Error for RequestError {}

/// What the handle tells the task.
enum Control {
    Taken(PaneId, usize),
    Detach,
}

/// The answer to a `pause` or `continue` we sent.
struct Ack {
    pane: PaneId,
    reply: Reply,
}

/// The handle to a session. Cheap to clone.
#[derive(Clone)]
pub struct SessionHandle {
    key: SessionKey,
    channel: watch::Receiver<Option<Channel>>,
    control: mpsc::UnboundedSender<Control>,
}

impl SessionHandle {
    pub fn key(&self) -> &SessionKey {
        &self.key
    }

    /// The session is up.
    pub fn is_up(&self) -> bool {
        self.channel.borrow().is_some()
    }

    /// Sends `command` and waits for its reply.
    pub async fn request(&self, command: Command) -> Result<Reply, RequestError> {
        let channel = self.current()?;
        channel
            .request(command)
            .await
            .map_err(|_| RequestError::NotConnected)
    }

    /// Sends `command` and does not wait for its reply (typed keys).
    pub async fn send(&self, command: Command) -> Result<(), RequestError> {
        let channel = self.current()?;
        channel
            .send(command)
            .await
            .map_err(|_| RequestError::NotConnected)
    }

    fn current(&self) -> Result<Channel, RequestError> {
        self.channel
            .borrow()
            .clone()
            .ok_or(RequestError::NotConnected)
    }

    /// `len` bytes of a pane's output were dealt with (written to its term file, handed to the
    /// frontend). This is what lets a paused pane flow again.
    pub fn taken(&self, pane: PaneId, len: usize) {
        let _ = self.control.send(Control::Taken(pane, len));
    }

    /// Ends the session: the stream is dropped, which detaches this client and leaves the tmux
    /// session running.
    pub fn detach(&self) {
        let _ = self.control.send(Control::Detach);
    }
}

/// A session is already attached under that key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlreadyAttached(pub SessionKey);

impl std::fmt::Display for AlreadyAttached {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "tmux session {} on {} is already attached",
            self.0.session, self.0.connection
        )
    }
}

impl std::error::Error for AlreadyAttached {}

struct Entry {
    id: u64,
    handle: SessionHandle,
}

type Sessions = Arc<Mutex<HashMap<SessionKey, Entry>>>;

/// Every attached session of this process, by (connection, session).
#[derive(Clone, Default)]
pub struct Manager {
    sessions: Sessions,
    next_id: Arc<AtomicU64>,
}

impl Manager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Attaches `key` and starts keeping it alive. One channel per (connection, session): attaching
    /// a key that is attached is refused.
    pub fn attach(
        &self,
        key: SessionKey,
        connect: Connect,
        config: SessionConfig,
    ) -> Result<(SessionHandle, mpsc::UnboundedReceiver<SessionEvent>), AlreadyAttached> {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if sessions.contains_key(&key) {
            return Err(AlreadyAttached(key));
        }
        let (channel_tx, channel_rx) = watch::channel(None);
        let (control_tx, control_rx) = mpsc::unbounded_channel();
        let (events_tx, events_rx) = mpsc::unbounded_channel();
        let handle = SessionHandle {
            key: key.clone(),
            channel: channel_rx,
            control: control_tx,
        };
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        sessions.insert(
            key.clone(),
            Entry {
                id,
                handle: handle.clone(),
            },
        );
        let registry = self.sessions.clone();
        let task_key = key;
        // Run before the session says it ended, so a caller that attaches again on seeing `Ended`
        // finds the key free.
        let release: Box<dyn FnOnce() + Send> = Box::new(move || {
            let mut sessions = registry.lock().unwrap_or_else(|e| e.into_inner());
            if sessions.get(&task_key).is_some_and(|e| e.id == id) {
                sessions.remove(&task_key);
            }
        });
        let task = Task {
            connect,
            config,
            channel: channel_tx,
            control: control_rx,
            events: events_tx,
            flow: Flow::default(),
            was_up: false,
            release: Some(release),
        };
        tokio::spawn(task.run());
        Ok((handle, events_rx))
    }

    /// The attached session under `key`.
    pub fn get(&self, key: &SessionKey) -> Option<SessionHandle> {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .map(|e| e.handle.clone())
    }

    /// Detaches `key`. The session is gone from the manager once its task has ended; its receiver
    /// gets [`EndReason::Detached`].
    pub fn detach(&self, key: &SessionKey) {
        if let Some(handle) = self.get(key) {
            handle.detach();
        }
    }

    /// Every attached key.
    pub fn keys(&self) -> Vec<SessionKey> {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .cloned()
            .collect()
    }
}

/// The manager of this process's sessions: the one the app attaches to and a mirrored pane's
/// controller looks its session up in.
pub fn global_manager() -> &'static Manager {
    static GLOBAL: std::sync::OnceLock<Manager> = std::sync::OnceLock::new();
    GLOBAL.get_or_init(Manager::new)
}

/// How one connection ended.
enum Outcome {
    /// The link dropped; try again.
    Dropped { reason: String, lived: Duration },
    /// The session is over.
    Over(EndReason),
}

struct Task {
    connect: Connect,
    config: SessionConfig,
    channel: watch::Sender<Option<Channel>>,
    control: mpsc::UnboundedReceiver<Control>,
    events: mpsc::UnboundedSender<SessionEvent>,
    flow: Flow,
    /// A channel has been up before.
    was_up: bool,
    /// Takes the session out of the manager's registry.
    release: Option<Box<dyn FnOnce() + Send>>,
}

impl Drop for Task {
    /// A session whose task is cut off (a panic, the runtime stopping) must not keep its key.
    fn drop(&mut self) {
        if let Some(release) = self.release.take() {
            release();
        }
    }
}

/// What a running connection needs to act on the flow.
struct Link<'a> {
    channel: &'a Channel,
    acks: &'a mpsc::UnboundedSender<Ack>,
    flow_control: bool,
}

impl Task {
    async fn run(mut self) {
        let mut attempt: u32 = 0;
        let end = loop {
            let connecting = self.connecting().await;
            let outcome = match connecting {
                Err(end) => Outcome::Over(end),
                Ok(Ok(stream)) => self.session(stream).await,
                Ok(Err(ConnectError::Fatal(why))) => Outcome::Over(EndReason::Failed(why)),
                Ok(Err(ConnectError::Retry(why))) => Outcome::Dropped {
                    reason: why,
                    lived: Duration::ZERO,
                },
            };
            match outcome {
                Outcome::Over(reason) => break reason,
                Outcome::Dropped { reason, lived } => {
                    if lived >= self.config.stable_after {
                        attempt = 0;
                    }
                    let retry_in = (self.config.backoff)(attempt);
                    attempt = attempt.saturating_add(1);
                    if self.emit(SessionEvent::Down { reason, retry_in }).is_err() {
                        break EndReason::Abandoned;
                    }
                    if let Some(end) = self.wait(retry_in).await {
                        break end;
                    }
                }
            }
        };
        self.channel.send_replace(None);
        if let Some(release) = self.release.take() {
            release();
        }
        let _ = self.events.send(SessionEvent::Ended(end));
    }

    fn emit(&self, event: SessionEvent) -> Result<(), ()> {
        self.events.send(event).map_err(|_| ())
    }

    /// Resolves when the session is detached or abandoned, whatever else it is doing.
    async fn interrupted(&mut self) -> EndReason {
        loop {
            tokio::select! {
                control = self.control.recv() => match control {
                    Some(Control::Detach) => return EndReason::Detached,
                    Some(Control::Taken(..)) => {}
                    None => return EndReason::Abandoned,
                },
                _ = self.events.closed() => return EndReason::Abandoned,
            }
        }
    }

    /// Makes the connection, unless the session is ended meanwhile (a login can wait a long time).
    async fn connecting(&mut self) -> Result<Result<Stream, ConnectError>, EndReason> {
        let connect = (self.connect)();
        tokio::select! {
            made = connect => Ok(made),
            end = self.interrupted() => Err(end),
        }
    }

    /// Waits out a backoff. Ends early, with the reason, when the session is detached or abandoned.
    async fn wait(&mut self, retry_in: Duration) -> Option<EndReason> {
        tokio::select! {
            _ = tokio::time::sleep(retry_in) => None,
            end = self.interrupted() => Some(end),
        }
    }

    /// One connection, from the stream to its end.
    async fn session(&mut self, stream: Stream) -> Outcome {
        let started = Instant::now();
        let (channel, mut events) =
            channel::start(stream.reader, stream.writer, self.config.channel);
        let flow_control = match self.handshake(&channel).await {
            Ok(Handshake::Answered(flow_control)) => flow_control,
            Ok(Handshake::Closed) => {
                // Never up: no `Up`, and a later `Up` is still the first. The channel says why it ended.
                let reason = closed_reason(&channel, &mut events).await;
                return finish(reason, started);
            }
            Err(end) => {
                channel.close().await;
                return Outcome::Over(end);
            }
        };
        self.flow = Flow::new(self.config.high_mark, self.config.low_mark);
        let (acks_tx, mut acks) = mpsc::unbounded_channel();
        self.channel.send_replace(Some(channel.clone()));
        let up = SessionEvent::Up {
            reconnected: self.was_up,
            flow_control,
        };
        self.was_up = true;
        if self.emit(up).is_err() {
            channel.close().await;
            return Outcome::Over(EndReason::Abandoned);
        }
        let link = Link {
            channel: &channel,
            acks: &acks_tx,
            flow_control,
        };
        let pumped = self.pump(&link, &mut events, &mut acks).await;
        self.channel.send_replace(None);
        match pumped {
            Pumped::Closed(reason) => finish(reason, started),
            Pumped::Over(end) => {
                channel.close().await;
                Outcome::Over(end)
            }
        }
    }

    /// Sets the pause-after. [`Handshake::Answered`] says whether tmux took it (flow control is on)
    /// or refused it (before 3.2); [`Handshake::Closed`] that the channel closed, or tmux said
    /// nothing in time, before it answered, so the connection was never usable; `Err` that the
    /// session was ended while it waited.
    async fn handshake(&mut self, channel: &Channel) -> Result<Handshake, EndReason> {
        let wait = self.config.channel.reply_timeout + Duration::from_secs(1);
        let asked = channel.request(set_pause_after(self.config.pause_after_secs));
        tokio::select! {
            answer = tokio::time::timeout(wait, asked) => Ok(match answer {
                Ok(Ok(reply)) => Handshake::Answered(reply.status == ReplyStatus::Ok),
                _ => Handshake::Closed,
            }),
            end = self.interrupted() => Err(end),
        }
    }

    async fn pump(
        &mut self,
        link: &Link<'_>,
        events: &mut mpsc::UnboundedReceiver<ChannelEvent>,
        acks: &mut mpsc::UnboundedReceiver<Ack>,
    ) -> Pumped {
        loop {
            tokio::select! {
                event = events.recv() => match event {
                    Some(ChannelEvent::Closed(reason)) => return Pumped::Closed(reason),
                    None => return Pumped::Closed(CloseReason::EndOfStream),
                    Some(event) => {
                        if self.channel_event(event, link).await.is_err() {
                            return Pumped::Over(EndReason::Abandoned);
                        }
                    }
                },
                control = self.control.recv() => match control {
                    Some(Control::Taken(pane, len)) => {
                        if link.flow_control {
                            let action = self.flow.taken(pane, len);
                            act(action, link).await;
                        }
                    }
                    Some(Control::Detach) => return Pumped::Over(EndReason::Detached),
                    None => return Pumped::Over(EndReason::Abandoned),
                },
                Some(ack) = acks.recv() => self.acked(&ack),
                _ = self.events.closed() => return Pumped::Over(EndReason::Abandoned),
            }
        }
    }

    /// Hands a channel event on. `Err` when the receiver is gone.
    async fn channel_event(&mut self, event: ChannelEvent, link: &Link<'_>) -> Result<(), ()> {
        let ChannelEvent::Notification(n) = event else {
            // The attach's own reply, and lines that are not tmux's: nothing to do with them.
            return Ok(());
        };
        match n {
            Notification::Output { pane, data }
            | Notification::ExtendedOutput { pane, data, .. } => {
                if link.flow_control {
                    let action = self.flow.delivered(pane, data.len());
                    act(action, link).await;
                }
                self.emit(SessionEvent::Output { pane, data })
            }
            Notification::Pause { pane } => {
                if link.flow_control {
                    let action = self.flow.held_by_tmux(pane);
                    act(action, link).await;
                }
                Ok(())
            }
            Notification::Continue { pane } => {
                self.flow.released_by_tmux(pane);
                Ok(())
            }
            // The end of the channel says it again, as the reason the session ended.
            Notification::Exit { .. } => Ok(()),
            n => self.emit(SessionEvent::Notification(n)),
        }
    }

    /// The reply to a pause or continue we sent. The `%pause` and `%continue` line is in the body of
    /// that reply (tmux 3.5a), not a notification, so the reply is the acknowledgement; an error
    /// means tmux does not know the pane.
    fn acked(&mut self, ack: &Ack) {
        if ack.reply.status == ReplyStatus::Error {
            self.flow.forget(ack.pane);
        }
    }
}

/// Tells tmux what the flow says, in order with every other command; the answer is read in the
/// background.
async fn act(action: Option<FlowAction>, link: &Link<'_>) {
    let Some(action) = action else { return };
    let (pane, command) = match action {
        FlowAction::Pause(pane) => (pane, pause_pane(pane)),
        FlowAction::Continue(pane) => (pane, continue_pane(pane)),
    };
    let Ok(pending) = link.channel.request_queued(command).await else {
        return;
    };
    let acks = link.acks.clone();
    tokio::spawn(async move {
        if let Ok(reply) = pending.wait().await {
            let _ = acks.send(Ack { pane, reply });
        }
    });
}

/// How the handshake went.
enum Handshake {
    /// tmux answered: it took the pause-after (true) or refused it (false).
    Answered(bool),
    /// No answer: the channel closed first, or tmux was silent too long.
    Closed,
}

/// Why a channel that never came up ended. One that is still open (tmux was only silent) is closed
/// and reported as a reply timeout.
async fn closed_reason(
    channel: &Channel,
    events: &mut mpsc::UnboundedReceiver<ChannelEvent>,
) -> CloseReason {
    let wait = async {
        loop {
            match events.recv().await {
                Some(ChannelEvent::Closed(reason)) => return reason,
                None => return CloseReason::EndOfStream,
                Some(_) => {}
            }
        }
    };
    // A closed channel says so at once; one that does not has not closed.
    match tokio::time::timeout(Duration::from_millis(200), wait).await {
        Ok(reason) => reason,
        Err(_) => {
            channel.close().await;
            CloseReason::ReplyTimeout
        }
    }
}

/// How a connection's pump ended.
enum Pumped {
    Closed(CloseReason),
    Over(EndReason),
}

fn finish(reason: CloseReason, started: Instant) -> Outcome {
    let lived = started.elapsed();
    match reason {
        CloseReason::Exit(why) => Outcome::Over(EndReason::Exit(why)),
        CloseReason::Requested => Outcome::Over(EndReason::Detached),
        CloseReason::EndOfStream => Outcome::Dropped {
            reason: "the connection ended".to_string(),
            lived,
        },
        CloseReason::ReplyTimeout => Outcome::Dropped {
            reason: "tmux stopped answering".to_string(),
            lived,
        },
        CloseReason::Io(why) => Outcome::Dropped { reason: why, lived },
    }
}

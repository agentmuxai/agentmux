//! The client side of a control-mode session, without any I/O: it makes the bytes to write and
//! reads the bytes that came back. The caller owns the transport (a pty, a pipe, an ssh
//! channel) and runs `tmux -C` or `tmux -CC` on it.
//!
//! Commands are answered in the order they were sent, one reply block each, so the client keeps
//! the commands it is waiting on in a queue and gives each reply the command it answers.

use std::collections::VecDeque;
use std::fmt;

use super::commands::Command;
use super::event::{Event, Notification, Reply};
use super::parser::Parser;

/// Most commands waiting for a reply. A session that never answers cannot grow the queue
/// without bound.
pub const MAX_PENDING: usize = 4096;

/// Names one command sent through a [`Client`], until its reply (or its loss) is reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CommandId(pub u64);

/// What the client reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientEvent {
    Notification(Notification),
    /// A reply. `id` and `command` say which command it answers; they are `None` for the
    /// replies tmux gives to commands it ran itself (the one that follows attaching).
    Reply {
        id: Option<CommandId>,
        command: Option<Command>,
        reply: Reply,
    },
    /// A line that was neither a notification nor part of a reply.
    Stray(Vec<u8>),
    /// A command that will never be answered: the server said `%exit`, or the stream ended.
    Lost {
        id: CommandId,
        command: Command,
    },
}

/// A command was not sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendError {
    /// The server has said `%exit` or the stream has ended.
    Closed,
    /// [`MAX_PENDING`] commands are still waiting for their replies.
    TooManyPending,
}

impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => f.write_str("the tmux session is closed"),
            Self::TooManyPending => f.write_str("too many tmux commands are waiting for replies"),
        }
    }
}

impl std::error::Error for SendError {}

/// The state of one control-mode session.
#[derive(Debug)]
pub struct Client {
    parser: Parser,
    pending: VecDeque<(CommandId, Command)>,
    next_id: u64,
    closed: bool,
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

impl Client {
    pub fn new() -> Self {
        Self::with_parser(Parser::new())
    }

    /// A client whose parser has other limits than the default.
    pub fn with_parser(parser: Parser) -> Self {
        Self {
            parser,
            pending: VecDeque::new(),
            next_id: 1,
            closed: false,
        }
    }

    /// Queues `command` and returns its id and the bytes to write to the server.
    pub fn send(&mut self, command: Command) -> Result<(CommandId, Vec<u8>), SendError> {
        if self.closed {
            return Err(SendError::Closed);
        }
        if self.pending.len() >= MAX_PENDING {
            return Err(SendError::TooManyPending);
        }
        let id = CommandId(self.next_id);
        self.next_id += 1;
        let wire = command.to_wire();
        self.pending.push_back((id, command));
        Ok((id, wire))
    }

    /// Commands waiting for their replies.
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// The server said `%exit` or the stream ended.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Feeds bytes from the server and returns what they complete.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<ClientEvent> {
        let mut events = Vec::new();
        self.parser.feed(bytes, &mut events);
        self.route(events)
    }

    /// The stream ended. Whatever was half read is reported, and every command still waiting
    /// is reported lost.
    pub fn finish(&mut self) -> Vec<ClientEvent> {
        let mut events = Vec::new();
        self.parser.finish(&mut events);
        let mut out = self.route(events);
        self.closed = true;
        out.extend(self.drain_lost());
        out
    }

    fn route(&mut self, events: Vec<Event>) -> Vec<ClientEvent> {
        let mut out = Vec::with_capacity(events.len());
        for event in events {
            match event {
                Event::Reply(reply) => out.push(self.answer(reply)),
                Event::Stray(line) => out.push(ClientEvent::Stray(line)),
                Event::Notification(n) => {
                    let exit = matches!(n, Notification::Exit { .. });
                    out.push(ClientEvent::Notification(n));
                    if exit {
                        self.closed = true;
                        out.extend(self.drain_lost());
                    }
                }
            }
        }
        out
    }

    fn answer(&mut self, reply: Reply) -> ClientEvent {
        let waiting = if reply.is_client_command() {
            self.pending.pop_front()
        } else {
            None
        };
        let (id, command) = match waiting {
            Some((id, command)) => (Some(id), Some(command)),
            None => (None, None),
        };
        ClientEvent::Reply { id, command, reply }
    }

    fn drain_lost(&mut self) -> Vec<ClientEvent> {
        self.pending
            .drain(..)
            .map(|(id, command)| ClientEvent::Lost { id, command })
            .collect()
    }
}

/// The bytes that detach a `tmux -CC` client: an empty line.
pub const DETACH_LINE: &[u8] = b"\n";

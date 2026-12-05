//! What the parser hands out: one [`Event`] per notification line, per command reply and per
//! stray line.

use super::ids::{PaneId, SessionId, WindowId};

/// One thing read from the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// An asynchronous `%name ...` line.
    Notification(Notification),
    /// The answer to a command: a `%begin` ... `%end` or `%error` block.
    Reply(Reply),
    /// A line outside a reply that does not start with `%`: the echo of what was typed before
    /// tmux switched the terminal to raw mode, or text from something else on the same stream.
    Stray(Vec<u8>),
}

/// How a reply ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplyStatus {
    /// `%end`.
    Ok,
    /// `%error`: the body is the error message.
    Error,
    /// The stream ended before the closing guard.
    Incomplete,
}

/// The answer to one command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// Unix time the command started, from the guard.
    pub time: u64,
    /// The server's command number: it counts every command of every client, so it is not
    /// ours to match on, only to quote.
    pub number: u64,
    /// Guard flags. Bit 0 is set when the command came from a control client (us), clear for
    /// the commands tmux ran itself (the first block after attaching has `0`).
    pub flags: u32,
    pub status: ReplyStatus,
    /// The lines between the guards, joined with `\n`, no trailing newline. Bytes, because a
    /// pane's text need not be UTF-8.
    pub body: Vec<u8>,
    /// The body was cut at the parser's size limits.
    pub truncated: bool,
}

impl Reply {
    /// The command came from a control client, so it answers one of ours.
    pub fn is_client_command(&self) -> bool {
        self.flags & 1 != 0
    }

    /// The body as text, with invalid UTF-8 replaced.
    pub fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// The body's lines (none for an empty body).
    pub fn lines(&self) -> Vec<&[u8]> {
        if self.body.is_empty() {
            Vec::new()
        } else {
            self.body.split(|&b| b == b'\n').collect()
        }
    }
}

/// An asynchronous notification. Names and values are tmux's, in tmux 3.x spelling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notification {
    /// `%output %pane data`: bytes a pane printed, already unescaped.
    Output { pane: PaneId, data: Vec<u8> },
    /// `%extended-output %pane age ... : data`, sent instead of `%output` once
    /// `refresh-client -f pause-after=N` is set. `age_ms` is how long tmux held the data.
    ExtendedOutput {
        pane: PaneId,
        age_ms: u64,
        data: Vec<u8>,
    },
    /// `%pause %pane`: output of the pane is held until `refresh-client -A %pane:continue`.
    Pause { pane: PaneId },
    /// `%continue %pane`
    Continue { pane: PaneId },
    /// `%layout-change @window layout visible-layout flags`. tmux 2.x sends no flags and
    /// no visible layout.
    LayoutChange {
        window: WindowId,
        layout: String,
        visible_layout: Option<String>,
        /// `*` current, `-` last, `Z` zoomed, and so on, as tmux prints window flags.
        flags: Option<String>,
    },
    /// `%window-add @window`
    WindowAdd { window: WindowId },
    /// `%window-close @window`
    WindowClose { window: WindowId },
    /// `%window-renamed @window name`
    WindowRenamed { window: WindowId, name: String },
    /// `%window-pane-changed @window %pane`: the window's active pane.
    WindowPaneChanged { window: WindowId, pane: PaneId },
    /// `%unlinked-window-add @window`: a window of another session appeared.
    UnlinkedWindowAdd { window: WindowId },
    /// `%unlinked-window-close @window`
    UnlinkedWindowClose { window: WindowId },
    /// `%unlinked-window-renamed @window name`
    UnlinkedWindowRenamed { window: WindowId, name: String },
    /// `%session-changed $session name`: this client is now attached to the session.
    SessionChanged { session: SessionId, name: String },
    /// `%session-renamed $session name`. tmux 2.x sends the name alone, so `session` is
    /// `None` there.
    SessionRenamed {
        session: Option<SessionId>,
        name: String,
    },
    /// `%sessions-changed`: a session was created or destroyed.
    SessionsChanged,
    /// `%session-window-changed $session @window`: the session's current window.
    SessionWindowChanged {
        session: SessionId,
        window: WindowId,
    },
    /// `%client-session-changed client $session name`: another client switched sessions.
    ClientSessionChanged {
        client: String,
        session: SessionId,
        name: String,
    },
    /// `%client-detached client`
    ClientDetached { client: String },
    /// `%pane-mode-changed %pane`: copy mode and the like was entered or left.
    PaneModeChanged { pane: PaneId },
    /// `%subscription-changed name session window window-index pane : value`, the update of
    /// a `refresh-client -B` subscription. A target that does not apply is `None` (tmux
    /// prints `-`).
    SubscriptionChanged {
        name: String,
        session: Option<SessionId>,
        window: Option<WindowId>,
        window_index: Option<u32>,
        pane: Option<PaneId>,
        value: String,
    },
    /// `%paste-buffer-changed name`
    PasteBufferChanged { name: String },
    /// `%paste-buffer-deleted name`
    PasteBufferDeleted { name: String },
    /// `%message text`: a `display-message` shown to the client.
    Message { text: String },
    /// `%config-error text`: an error from a configuration file.
    ConfigError { text: String },
    /// `%exit [reason]`: the server is done with this client. No line follows.
    Exit { reason: Option<String> },
    /// A `%name` line this version does not know, kept whole (without the `%name`).
    Unknown { name: String, rest: Vec<u8> },
    /// A line of a known kind that could not be read, kept whole.
    Malformed { line: Vec<u8>, reason: &'static str },
    /// A line over the parser's limit, cut: `len` is its full length, `start` its first bytes.
    LineTooLong { len: usize, start: Vec<u8> },
}

//! tmux control mode (`tmux -C`, and `tmux -CC` as iTerm2 runs it): a parser for what the server
//! writes, the commands a client sends, and a small client that matches replies to commands.
//!
//! The parser, the commands and [`Client`] are a building block with no I/O and no UI: the
//! caller runs tmux on a pty, a pipe or an ssh channel, writes the bytes [`Client::send`] hands
//! back, and gives what it reads to [`Client::feed`]. [`start_channel`] (`channel.rs`) is that
//! caller for any async byte stream: a task that does the reading and writing, matches replies
//! to commands and ends with a reason. [`Manager`] (`manager.rs`) runs one such channel per
//! (connection, session) for as long as the mirror wants it: it reconnects with the durable backoff
//! and holds back a pane's output (`flow.rs`) when its consumer falls behind. The tests read sessions recorded from a real tmux 3.3a
//! (`fixtures/`, made by the `record-*.sh` scripts beside them).
//!
//! What the protocol looks like on the wire, as recorded:
//!
//! ```text
//! %begin 1796491962 265 1            a command's reply, closed by %end or %error with the same numbers
//! 0: bash* (1 panes) [80x24] ...
//! %end 1796491962 265 1
//! %output %0 echo hi\015\012         pane output; bytes below 0x20 and `\` are \ooo octal, the rest raw
//! %layout-change @1 020a,80x24,0,0{40x24,0,0,1,39x24,41,0,2} 020a,... *
//! %window-add @1                     and the other notifications of event.rs
//! %exit
//! ```

mod channel;
mod client;
mod commands;
mod connect;
mod escape;
mod event;
mod flow;
mod ids;
mod layout;
mod manager;
mod mirror;
mod mirror_layout;
mod notify;
mod parser;
mod snapshot;

#[cfg(test)]
mod channel_tests;
#[cfg(test)]
mod client_tests;
#[cfg(test)]
mod commands_tests;
#[cfg(all(test, unix))]
mod connect_tests;
#[cfg(test)]
mod damage_tests;
#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod manager_tests;
#[cfg(test)]
mod mirror_layout_tests;
#[cfg(test)]
mod mirror_tests;
#[cfg(test)]
mod parser_tests;
#[cfg(test)]
mod snapshot_tests;
#[cfg(test)]
mod v3_5a_tests;

pub use channel::{
    start as start_channel, Channel, ChannelConfig, ChannelError, ChannelEvent, CloseReason,
    PendingReply, MAX_IN_FLIGHT, REPLY_TIMEOUT,
};
pub use flow::{Flow, FlowAction, HIGH_MARK, LOW_MARK};
pub use manager::{
    global_manager, AlreadyAttached, Connect, ConnectError, EndReason, Manager, RequestError,
    SessionConfig,
    SessionEvent, SessionHandle, SessionKey, Stream, PAUSE_AFTER_SECS, STABLE_AFTER,
};
pub use client::{Client, ClientEvent, CommandId, SendError, DETACH_LINE, MAX_PENDING};
pub use commands::{
    capture_pane, continue_pane, detach, display_message, kill_pane, kill_window, list_panes,
    list_session_panes, list_sessions, list_windows, new_window, pause_pane, refresh_client_size,
    refresh_client_window_size, rename_window, resize_pane, select_pane, select_window,
    send_keys_hex, send_keys_literal, send_keys_named, set_pause_after, split_pane, subscribe,
    switch_session, unsubscribe, zoom_pane, BadSubscription, CaptureOptions, Command, NotOneLine,
    SubscribeTo, HEX_CHUNK,
};
pub use connect::connector;
pub use escape::{escape_format, quote_arg, unescape_output};
pub use event::{Event, Notification, Reply, ReplyStatus};
pub use ids::{IdError, PaneId, SessionId, WindowId};
pub use layout::{
    checksum as layout_checksum, CellContent, Layout, LayoutCell, LayoutError, MAX_CELLS, MAX_DEPTH,
};
pub use mirror::meta as mirror_meta;
pub use mirror::{
    pane_sizes, spawn as spawn_mirror, HostError, HostFuture, Meta, MirrorCommand, MirrorHandle,
    MirrorHost,
};
pub use mirror_layout::{to_layout_node, ConvertError};
pub use parser::{Parser, DEFAULT_MAX_BODY, DEFAULT_MAX_LINE};
pub use snapshot::{
    assemble, parse_panes, parse_windows, restore_bytes, PaneInfo, Snapshot, SnapshotError,
    WindowInfo, WindowState, PANE_FORMAT, WINDOW_FORMAT,
};

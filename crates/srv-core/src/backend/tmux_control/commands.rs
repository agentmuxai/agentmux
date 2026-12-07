//! The commands a control client sends. Each builder returns one [`Command`], one line of tmux
//! command syntax without its line break, with every argument quoted so text from outside can
//! never end the command or start another.
//!
//! The syntax is tmux 3.x's; the builders that need a newer version say so.

use std::fmt;

use super::escape::{escape_format, quote_arg};
use super::ids::{PaneId, SessionId, WindowId};

/// Most bytes `send-keys -H` is given per command.
pub const HEX_CHUNK: usize = 256;

/// One command line. It holds no line break.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command(String);

/// A command line that is not one line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotOneLine;

impl fmt::Display for NotOneLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a tmux command is one line")
    }
}

impl std::error::Error for NotOneLine {}

impl Command {
    /// A command written by hand. Refused when it has a line break, which would be two
    /// commands, and the second not accounted for.
    pub fn raw(line: impl Into<String>) -> Result<Command, NotOneLine> {
        let line = line.into();
        if line.contains(['\n', '\r']) {
            return Err(NotOneLine);
        }
        Ok(Command(line))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The bytes to write: the line and its `\n`.
    pub fn to_wire(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.0.len() + 1);
        out.extend_from_slice(self.0.as_bytes());
        out.push(b'\n');
        out
    }
}

impl fmt::Display for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A command built from words that are all safe by construction.
fn built(line: String) -> Command {
    debug_assert!(!line.contains(['\n', '\r']));
    Command(line)
}

/// `send-keys -t %N -l -- "text"`: the text typed as it is, no key names read.
///
/// Every builder that ends in free text (or key names) puts `--` before it. tmux reads the
/// arguments after its own parsing, which has dropped the quotes, so a quoted `"-t%9"` would
/// still be taken for a flag and could aim the command at another pane.
pub fn send_keys_literal(pane: PaneId, text: &str) -> Command {
    built(format!("send-keys -t {pane} -l -- {}", quote_arg(text)))
}

/// `send-keys -t %N -H 68 65 ...`: raw bytes, in commands of at most [`HEX_CHUNK`] bytes
/// each. The way to send what is not text, such as the bytes of a terminal's key report.
pub fn send_keys_hex(pane: PaneId, bytes: &[u8]) -> Vec<Command> {
    bytes
        .chunks(HEX_CHUNK)
        .map(|chunk| {
            let hex: Vec<String> = chunk.iter().map(|b| format!("{b:02x}")).collect();
            built(format!("send-keys -t {pane} -H {}", hex.join(" ")))
        })
        .collect()
}

/// `send-keys -t %N "Enter" "C-c"`: tmux key names. Each is quoted, so a name cannot carry
/// another argument; tmux types a name it does not know as text.
pub fn send_keys_named(pane: PaneId, keys: &[&str]) -> Command {
    let keys: Vec<String> = keys.iter().map(|k| quote_arg(k)).collect();
    built(format!("send-keys -t {pane} -- {}", keys.join(" ")))
}

/// `resize-pane -t %N -x W -y H`, whichever are given.
pub fn resize_pane(pane: PaneId, cols: Option<u32>, rows: Option<u32>) -> Command {
    let mut line = format!("resize-pane -t {pane}");
    if let Some(cols) = cols {
        line.push_str(&format!(" -x {cols}"));
    }
    if let Some(rows) = rows {
        line.push_str(&format!(" -y {rows}"));
    }
    built(line)
}

/// `resize-pane -t %N -Z`: toggles zoom.
pub fn zoom_pane(pane: PaneId) -> Command {
    built(format!("resize-pane -t {pane} -Z"))
}

/// `refresh-client -C WxH`: the size of this client, which sizes the windows.
pub fn refresh_client_size(cols: u32, rows: u32) -> Command {
    built(format!("refresh-client -C {cols}x{rows}"))
}

/// `refresh-client -C @N:WxH`: the size this client gives one window (tmux 3.2 and later).
pub fn refresh_client_window_size(window: WindowId, cols: u32, rows: u32) -> Command {
    built(format!("refresh-client -C {window}:{cols}x{rows}"))
}

/// `refresh-client -f pause-after=N`: after `N` seconds of output a pane has not been read,
/// tmux sends `%pause` and holds it (tmux 3.2 and later).
pub fn set_pause_after(seconds: u32) -> Command {
    built(format!("refresh-client -f pause-after={seconds}"))
}

/// `refresh-client -A "%N:continue"`: lets a paused pane's output flow again.
pub fn continue_pane(pane: PaneId) -> Command {
    built(format!(
        "refresh-client -A {}",
        quote_arg(&format!("{pane}:continue"))
    ))
}

/// `refresh-client -A "%N:pause"`: holds a pane's output (tmux 3.2 and later).
pub fn pause_pane(pane: PaneId) -> Command {
    built(format!(
        "refresh-client -A {}",
        quote_arg(&format!("{pane}:pause"))
    ))
}

/// What a subscription watches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubscribeTo {
    /// The attached session.
    Session,
    /// Every pane of the attached session.
    AllPanes,
    /// Every window of the attached session.
    AllWindows,
    Pane(PaneId),
    Window(WindowId),
}

/// A subscription name or format that tmux's `name:what:format` syntax cannot carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadSubscription;

impl fmt::Display for BadSubscription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a subscription name is a non-empty word without `:`")
    }
}

impl std::error::Error for BadSubscription {}

/// `refresh-client -B "name:what:format"`: tmux sends `%subscription-changed` whenever the
/// format's value changes (tmux 3.2 and later).
pub fn subscribe(name: &str, to: SubscribeTo, format: &str) -> Result<Command, BadSubscription> {
    if name.is_empty() || name.contains([':', ' ', '\n', '\r']) {
        return Err(BadSubscription);
    }
    let what = match to {
        SubscribeTo::Session => String::new(),
        SubscribeTo::AllPanes => "%*".to_string(),
        SubscribeTo::AllWindows => "@*".to_string(),
        SubscribeTo::Pane(p) => p.to_string(),
        SubscribeTo::Window(w) => w.to_string(),
    };
    Ok(built(format!(
        "refresh-client -B {}",
        quote_arg(&format!("{name}:{what}:{format}"))
    )))
}

/// `refresh-client -B "name"`: drops a subscription.
pub fn unsubscribe(name: &str) -> Result<Command, BadSubscription> {
    if name.is_empty() || name.contains([':', ' ', '\n', '\r']) {
        return Err(BadSubscription);
    }
    Ok(built(format!("refresh-client -B {}", quote_arg(name))))
}

/// `list-windows [-a] [-F "format"]`: the reply has one line per window.
pub fn list_windows(all_sessions: bool, format: Option<&str>) -> Command {
    list("list-windows", all_sessions, format)
}

/// `list-panes [-a] [-F "format"]`
pub fn list_panes(all_sessions: bool, format: Option<&str>) -> Command {
    list("list-panes", all_sessions, format)
}

/// `list-panes -s [-F "format"]`: every pane of the attached session, not only its current window's.
pub fn list_session_panes(format: Option<&str>) -> Command {
    let mut line = String::from("list-panes -s");
    if let Some(format) = format {
        line.push_str(&format!(" -F {}", quote_arg(format)));
    }
    built(line)
}

/// `list-sessions [-F "format"]`
pub fn list_sessions(format: Option<&str>) -> Command {
    list("list-sessions", false, format)
}

fn list(name: &str, all: bool, format: Option<&str>) -> Command {
    let mut line = name.to_string();
    if all {
        line.push_str(" -a");
    }
    if let Some(format) = format {
        line.push_str(&format!(" -F {}", quote_arg(format)));
    }
    built(line)
}

/// What `capture-pane` is asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CaptureOptions {
    /// `-e`: keep the escape sequences of colours and attributes.
    pub escapes: bool,
    /// `-J`: join wrapped lines and keep trailing spaces.
    pub join_wrapped: bool,
    /// `-a`: the alternate screen.
    pub alternate: bool,
    /// `-S`: the first line, negative for history (`-` in tmux means the start of history).
    pub start: Option<i32>,
    /// `-E`: the last line.
    pub end: Option<i32>,
}

/// `capture-pane -p -t %N ...`: the pane's text comes back as the reply's body.
pub fn capture_pane(pane: PaneId, options: CaptureOptions) -> Command {
    let mut line = format!("capture-pane -p -t {pane}");
    if options.escapes {
        line.push_str(" -e");
    }
    if options.join_wrapped {
        line.push_str(" -J");
    }
    if options.alternate {
        line.push_str(" -a");
    }
    if let Some(start) = options.start {
        line.push_str(&format!(" -S {start}"));
    }
    if let Some(end) = options.end {
        line.push_str(&format!(" -E {end}"));
    }
    built(line)
}

/// `display-message -p [-t target] -- "format"`: the expanded format comes back as the body.
pub fn display_message(pane: Option<PaneId>, format: &str) -> Command {
    let target = pane.map(|p| format!(" -t {p}")).unwrap_or_default();
    built(format!(
        "display-message -p{target} -- {}",
        quote_arg(format)
    ))
}

pub fn select_pane(pane: PaneId) -> Command {
    built(format!("select-pane -t {pane}"))
}

pub fn select_window(window: WindowId) -> Command {
    built(format!("select-window -t {window}"))
}

/// `new-window [-n "name"] [-c "dir"]`
pub fn new_window(name: Option<&str>, cwd: Option<&str>) -> Command {
    let mut line = "new-window".to_string();
    if let Some(name) = name {
        line.push_str(&format!(" -n {}", quote_arg(&escape_format(name))));
    }
    if let Some(cwd) = cwd {
        line.push_str(&format!(" -c {}", quote_arg(cwd)));
    }
    built(line)
}

/// `split-window -t %N -h|-v [-c "dir"]`: `-h` puts the new pane to the right, `-v` below.
pub fn split_pane(pane: PaneId, side_by_side: bool, cwd: Option<&str>) -> Command {
    let mut line = format!(
        "split-window -t {pane} {}",
        if side_by_side { "-h" } else { "-v" }
    );
    if let Some(cwd) = cwd {
        line.push_str(&format!(" -c {}", quote_arg(cwd)));
    }
    built(line)
}

pub fn kill_pane(pane: PaneId) -> Command {
    built(format!("kill-pane -t {pane}"))
}

pub fn kill_window(window: WindowId) -> Command {
    built(format!("kill-window -t {window}"))
}

/// `rename-window -t @N -- "name"`; `#` in the name is kept as typed.
pub fn rename_window(window: WindowId, name: &str) -> Command {
    built(format!(
        "rename-window -t {window} -- {}",
        quote_arg(&escape_format(name))
    ))
}

/// `switch-client -t $N`
pub fn switch_session(session: SessionId) -> Command {
    built(format!("switch-client -t {session}"))
}

/// `detach-client`: ends the session on our side; tmux answers `%exit`.
pub fn detach() -> Command {
    built("detach-client".to_string())
}

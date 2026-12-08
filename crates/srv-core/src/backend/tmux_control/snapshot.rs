//! The structure of an attached session, read from what tmux says at attach (§5.4 of the tmux
//! spec): the windows (`list-windows`), the panes (`list-panes -s`) and a pane's screen
//! (`capture-pane`).
//!
//! Pure: this reads the bodies of three replies and joins them. The mirror sends the commands and
//! feeds the bodies in.
//!
//! One field per space; the last field of each format is the only one that can hold a space (a window
//! name, the command a pane runs), so it is read as the rest of the line.

use std::collections::HashMap;

use super::ids::{PaneId, WindowId};
use super::layout::{Layout, LayoutError};

/// The `-F` format of `list-windows`.
pub const WINDOW_FORMAT: &str = "#{window_id} #{window_active} #{window_layout} #{window_name}";

/// The `-F` format of `list-panes -s`.
pub const PANE_FORMAT: &str = "#{pane_id} #{window_id} #{pane_width} #{pane_height} #{pane_active} #{pane_in_mode} #{alternate_on} #{cursor_x} #{cursor_y} #{pane_pid} #{pane_current_command}";

/// A window of the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    pub id: WindowId,
    /// The session's current window.
    pub active: bool,
    pub layout: Layout,
    pub name: String,
}

/// A pane of the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneInfo {
    pub id: PaneId,
    pub window: WindowId,
    /// Size in cells: what the pane's terminal is made at.
    pub width: u32,
    pub height: u32,
    /// The window's active pane.
    pub active: bool,
    /// A copy or view mode is on in this pane (another client's, here).
    pub in_mode: bool,
    /// The pane shows its alternate screen (a full-screen program).
    pub alternate_on: bool,
    /// Cursor column and row on the visible screen, from 0.
    pub cursor_x: u32,
    pub cursor_y: u32,
    pub pid: u32,
    /// The program in the foreground (`vim`, `bash`).
    pub command: String,
}

/// A window and its panes, in the order the layout shows them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowState {
    pub info: WindowInfo,
    pub panes: Vec<PaneInfo>,
}

/// The windows of a session.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Snapshot {
    pub windows: Vec<WindowState>,
}

/// Why a reply could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotError {
    /// Line `line` (from 1) is not in the format asked for.
    BadLine { line: usize, why: &'static str },
    /// The layout of a window is not a layout string.
    BadLayout {
        window: WindowId,
        error: LayoutError,
    },
    /// A window's layout has a pane `list-panes` did not list.
    MissingPane { window: WindowId, pane: PaneId },
    /// The same window id twice.
    DuplicateWindow(WindowId),
}

impl std::fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadLine { line, why } => write!(f, "line {line} of tmux's answer: {why}"),
            Self::BadLayout { window, error } => write!(f, "layout of window {window}: {error}"),
            Self::MissingPane { window, pane } => {
                write!(
                    f,
                    "window {window} shows pane {pane}, which tmux did not list"
                )
            }
            Self::DuplicateWindow(window) => write!(f, "window {window} is listed twice"),
        }
    }
}

impl std::error::Error for SnapshotError {}

fn lines(body: &[u8]) -> impl Iterator<Item = (usize, String)> + '_ {
    body.split(|&b| b == b'\n')
        .enumerate()
        .map(|(i, l)| {
            (
                i + 1,
                String::from_utf8_lossy(l)
                    .trim_end_matches('\r')
                    .to_string(),
            )
        })
        .filter(|(_, l)| !l.is_empty())
}

fn flag(s: &str) -> Option<bool> {
    match s {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

/// The windows of a `list-windows -F WINDOW_FORMAT` reply body.
pub fn parse_windows(body: &[u8]) -> Result<Vec<WindowInfo>, SnapshotError> {
    let mut out: Vec<WindowInfo> = Vec::new();
    for (line, text) in lines(body) {
        let bad = |why| SnapshotError::BadLine { line, why };
        let mut fields = text.splitn(4, ' ');
        let id = fields
            .next()
            .and_then(|s| s.parse::<WindowId>().ok())
            .ok_or_else(|| bad("window id"))?;
        let active = fields
            .next()
            .and_then(flag)
            .ok_or_else(|| bad("active flag"))?;
        let layout = fields.next().ok_or_else(|| bad("layout"))?;
        let name = fields.next().ok_or_else(|| bad("window name"))?;
        let layout = Layout::parse(layout)
            .map_err(|error| SnapshotError::BadLayout { window: id, error })?;
        if out.iter().any(|w| w.id == id) {
            return Err(SnapshotError::DuplicateWindow(id));
        }
        out.push(WindowInfo {
            id,
            active,
            layout,
            name: name.to_string(),
        });
    }
    Ok(out)
}

/// The panes of a `list-panes -s -F PANE_FORMAT` reply body.
pub fn parse_panes(body: &[u8]) -> Result<Vec<PaneInfo>, SnapshotError> {
    let mut out = Vec::new();
    for (line, text) in lines(body) {
        let bad = |why| SnapshotError::BadLine { line, why };
        let mut fields = text.splitn(11, ' ');
        let mut next = |why| fields.next().ok_or_else(|| bad(why));
        let number = |s: &str, why| s.parse::<u32>().map_err(|_| bad(why));
        let id = next("pane id")?
            .parse::<PaneId>()
            .map_err(|_| bad("pane id"))?;
        let window = next("window id")?
            .parse::<WindowId>()
            .map_err(|_| bad("window id"))?;
        let width = number(next("width")?, "width")?;
        let height = number(next("height")?, "height")?;
        let active = flag(next("active flag")?).ok_or_else(|| bad("active flag"))?;
        let in_mode = flag(next("mode flag")?).ok_or_else(|| bad("mode flag"))?;
        let alternate_on = flag(next("alternate flag")?).ok_or_else(|| bad("alternate flag"))?;
        let cursor_x = number(next("cursor column")?, "cursor column")?;
        let cursor_y = number(next("cursor row")?, "cursor row")?;
        let pid = number(next("pid")?, "pid")?;
        let command = next("command")?.to_string();
        out.push(PaneInfo {
            id,
            window,
            width,
            height,
            active,
            in_mode,
            alternate_on,
            cursor_x,
            cursor_y,
            pid,
            command,
        });
    }
    Ok(out)
}

/// Joins the two lists: each window with its panes, in the order its layout shows them. A pane the
/// layout does not show is left out; a pane the layout shows and `panes` lacks is an error, since
/// the layout and the list were read at different moments and the caller should read them again.
pub fn assemble(windows: Vec<WindowInfo>, panes: Vec<PaneInfo>) -> Result<Snapshot, SnapshotError> {
    let mut by_id: HashMap<PaneId, PaneInfo> = panes.into_iter().map(|p| (p.id, p)).collect();
    let mut out = Vec::with_capacity(windows.len());
    for info in windows {
        let mut shown = Vec::new();
        for pane in info.layout.pane_ids() {
            let found = by_id.remove(&pane).ok_or(SnapshotError::MissingPane {
                window: info.id,
                pane,
            })?;
            shown.push(found);
        }
        out.push(WindowState { info, panes: shown });
    }
    Ok(Snapshot { windows: out })
}

/// What to write into a fresh terminal of the pane's size to show the screen `capture` (the body of
/// `capture-pane -p -e`, with the alternate screen asked for when `pane.alternate_on`) holds: its
/// lines, then the cursor where tmux has it. Best effort: the application's own terminal modes (mouse,
/// bracketed paste) are not part of a capture.
pub fn restore_bytes(pane: &PaneInfo, capture: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(capture.len() + 32);
    if pane.alternate_on {
        out.extend_from_slice(b"\x1b[?1049h");
    }
    // The last line's own line break is not a blank line after it: written, it would scroll a screen
    // that is full.
    let capture = capture.strip_suffix(b"\n").unwrap_or(capture);
    let mut first = true;
    for line in capture.split(|&b| b == b'\n') {
        if !first {
            out.extend_from_slice(b"\r\n");
        }
        first = false;
        out.extend_from_slice(line.strip_suffix(b"\r").unwrap_or(line));
    }
    // Absolute: the terminal is the pane's size, and the cursor row is on its visible screen.
    out.extend_from_slice(format!("\x1b[{};{}H", pane.cursor_y + 1, pane.cursor_x + 1).as_bytes());
    out
}

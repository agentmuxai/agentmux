//! The mirror of one attached tmux session: a tab for each tmux window, a terminal block for each
//! pane, kept in step with what tmux says.
//!
//! tmux owns the structure and the character grid; the mirror only follows. It reads a
//! [`SessionEvent`] stream (see `manager.rs`) and tells a [`MirrorHost`] what to create, change and
//! remove. The host is the app: it makes the tabs and blocks through the reducer, so the mirror has
//! no state of the app's in it and is tested against a fake.
//!
//! - **Attach** (and every reconnect): `list-windows` and `list-panes -s` give the structure, the
//!   mirror creates what it does not have, removes what is gone (a window closed while the link was
//!   down), and repaints each pane from `capture-pane`. After a reconnect the visible screen is
//!   cleared first; output that scrolled during the gap is in tmux's history, not in the block's.
//! - **While attached**: `%output` is appended to the pane's block as it comes, and reported taken
//!   so the flow control can let the pane go on; `%layout-change` changes the tab's layout, creating
//!   and removing blocks when the panes differ; `%window-add`, `%window-close` and
//!   `%window-renamed` add, remove and rename tabs.
//! - **The person's actions** arrive as [`MirrorCommand`]s: hide a window (its tab goes, the window
//!   runs on), show it again, kill a window, size a window. A change of structure is never made
//!   here first: the command goes to tmux and the tab changes when tmux says so.
//!
//! One thing this does not promise: output tmux printed while a pane was being captured can be
//! written twice (once in the capture, once as output), as in other control-mode clients.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use agentmux_common::layout_types::LayoutNode;
use serde_json::{json, Map, Value};
use tokio::sync::mpsc;

use super::commands::{
    capture_pane, kill_window, list_session_panes, list_windows, refresh_client_window_size,
    CaptureOptions, Command,
};
use super::event::{Notification, ReplyStatus};
use super::ids::{PaneId, WindowId};
use super::layout::{CellContent, Layout, LayoutCell};
use super::manager::{EndReason, SessionEvent, SessionHandle, SessionKey};
use super::mirror_layout::{to_layout_node, ConvertError};
use super::snapshot::{
    assemble, parse_panes, parse_windows, restore_bytes, PaneInfo, SnapshotError, WindowState,
    PANE_FORMAT, WINDOW_FORMAT,
};

/// Lines of history asked of `capture-pane` for a pane's first paint.
pub const CAPTURE_HISTORY: i32 = 2000;

/// Meta keys the mirror puts on its tabs and blocks.
pub mod meta {
    pub const CONN: &str = "tmux:conn";
    pub const SESSION: &str = "tmux:session";
    pub const WINDOW: &str = "tmux:window";
    pub const PANE: &str = "tmux:pane";
    /// `up` or `down`: whether the link to tmux is alive.
    pub const LINK: &str = "tmux:link";
    /// The pane's size in cells, which its terminal is made at.
    pub const COLS: &str = "tmux:cols";
    pub const ROWS: &str = "tmux:rows";
    /// The controller type of a mirrored pane's block.
    pub const CONTROLLER: &str = "tmux";
}

pub type Meta = Map<String, Value>;

/// The app could not do what the mirror asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostError(pub String);

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for HostError {}

pub type HostFuture<T> = Pin<Box<dyn Future<Output = Result<T, HostError>> + Send>>;

/// What the mirror needs of the app. Ids are the app's strings; every call is one change.
pub trait MirrorHost: Send + Sync + 'static {
    /// A new tab, named `name`, carrying `meta`. Returns its id.
    fn create_tab(&self, name: String, meta: Meta) -> HostFuture<String>;
    /// A terminal block in the tab, with `meta` (controller, connection, pane). It is not placed in
    /// the layout until [`MirrorHost::set_layout`].
    fn create_block(&self, tab_id: String, meta: Meta) -> HostFuture<String>;
    /// Replaces the tab's whole layout.
    fn set_layout(&self, tab_id: String, tree: LayoutNode) -> HostFuture<()>;
    fn rename_tab(&self, tab_id: String, name: String) -> HostFuture<()>;
    /// Merges `patch` into the tab's meta.
    fn update_tab_meta(&self, tab_id: String, patch: Meta) -> HostFuture<()>;
    /// Merges `patch` into the block's meta.
    fn update_block_meta(&self, block_id: String, patch: Meta) -> HostFuture<()>;
    /// Appends bytes to the block's terminal output.
    fn append_output(&self, block_id: String, data: Vec<u8>) -> HostFuture<()>;
    /// Removes the block from the tab (and the layout).
    fn delete_block(&self, tab_id: String, block_id: String) -> HostFuture<()>;
    /// Removes the tab and its blocks.
    fn delete_tab(&self, tab_id: String) -> HostFuture<()>;
    /// A fresh id for a layout node.
    fn new_node_id(&self) -> String;
}

/// What the person did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MirrorCommand {
    /// Remove the window's tab and leave the window running.
    HideWindow(WindowId),
    /// Bring a hidden window's tab back.
    ShowWindow(WindowId),
    /// End the window in tmux; its tab goes when tmux says it is closed.
    KillWindow(WindowId),
    /// The window's size in cells, as the tab's area gives it.
    ResizeWindow {
        window: WindowId,
        cols: u32,
        rows: u32,
    },
}

/// The handle to a running mirror. Cheap to clone.
#[derive(Clone)]
pub struct MirrorHandle {
    commands: mpsc::UnboundedSender<MirrorCommand>,
}

impl MirrorHandle {
    pub fn send(&self, command: MirrorCommand) {
        let _ = self.commands.send(command);
    }
}

#[derive(Debug)]
enum MirrorError {
    /// The link to tmux dropped while a command waited.
    Link,
    /// tmux refused a command.
    Tmux(String),
    Snapshot(SnapshotError),
    Layout(ConvertError),
    Host(HostError),
}

impl std::fmt::Display for MirrorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Link => f.write_str("the link to tmux dropped"),
            Self::Tmux(why) => write!(f, "tmux: {why}"),
            Self::Snapshot(e) => write!(f, "{e}"),
            Self::Layout(e) => write!(f, "{e}"),
            Self::Host(e) => write!(f, "{e}"),
        }
    }
}

impl From<SnapshotError> for MirrorError {
    fn from(e: SnapshotError) -> Self {
        Self::Snapshot(e)
    }
}

impl From<ConvertError> for MirrorError {
    fn from(e: ConvertError) -> Self {
        Self::Layout(e)
    }
}

impl From<HostError> for MirrorError {
    fn from(e: HostError) -> Self {
        Self::Host(e)
    }
}

struct Win {
    tab_id: String,
    name: String,
    /// The layout string the tab was last set from.
    layout: String,
    panes: Vec<PaneId>,
}

struct Pane {
    block_id: String,
    window: WindowId,
    cols: u32,
    rows: u32,
}

/// The mirror of one session.
pub struct Mirror {
    host: Arc<dyn MirrorHost>,
    key: SessionKey,
    handle: SessionHandle,
    windows: HashMap<WindowId, Win>,
    panes: HashMap<PaneId, Pane>,
    /// Panes whose block exists but whose first paint has not happened: a sync that stops after
    /// making a block (the app refused the next one, or the layout) leaves them here for the next.
    unpainted: HashSet<PaneId>,
    hidden: HashSet<WindowId>,
}

/// Starts the mirror of `handle`'s session, fed by `events`. It ends when the session does, and
/// gives the reason; the tabs are removed first.
pub fn spawn(
    host: Arc<dyn MirrorHost>,
    key: SessionKey,
    handle: SessionHandle,
    events: mpsc::UnboundedReceiver<SessionEvent>,
) -> (MirrorHandle, tokio::task::JoinHandle<EndReason>) {
    let (commands, command_rx) = mpsc::unbounded_channel();
    let mirror = Mirror {
        host,
        key,
        handle,
        windows: HashMap::new(),
        panes: HashMap::new(),
        unpainted: HashSet::new(),
        hidden: HashSet::new(),
    };
    let task = tokio::spawn(mirror.run(events, command_rx));
    (MirrorHandle { commands }, task)
}

fn put(meta: &mut Meta, key: &str, value: impl Into<Value>) {
    meta.insert(key.to_string(), value.into());
}

/// Each pane of the layout with its size in cells.
pub fn pane_sizes(layout: &Layout) -> Vec<(PaneId, u32, u32)> {
    fn walk(cell: &LayoutCell, out: &mut Vec<(PaneId, u32, u32)>) {
        match &cell.content {
            CellContent::Pane(pane) => out.push((*pane, cell.width, cell.height)),
            CellContent::LeftRight(children) | CellContent::TopBottom(children) => {
                children.iter().for_each(|c| walk(c, out));
            }
        }
    }
    let mut out = Vec::new();
    walk(&layout.root, &mut out);
    out
}

impl Mirror {
    async fn run(
        mut self,
        mut events: mpsc::UnboundedReceiver<SessionEvent>,
        commands: mpsc::UnboundedReceiver<MirrorCommand>,
    ) -> EndReason {
        let mut commands = Some(commands);
        loop {
            tokio::select! {
                event = events.recv() => match event {
                    Some(SessionEvent::Ended(reason)) => {
                        self.close_all().await;
                        return reason;
                    }
                    None => {
                        self.close_all().await;
                        return EndReason::Abandoned;
                    }
                    Some(event) => self.on_event(event).await,
                },
                command = recv(&mut commands) => match command {
                    Some(command) => self.on_command(command).await,
                    // Nobody can command it any more; it goes on following tmux.
                    None => commands = None,
                },
            }
        }
    }

    async fn on_event(&mut self, event: SessionEvent) {
        match event {
            SessionEvent::Up { reconnected, .. } => {
                self.reconcile(reconnected).await;
                self.set_link("up").await;
            }
            SessionEvent::Down { .. } => self.set_link("down").await,
            SessionEvent::Output { pane, data } => self.output(pane, data).await,
            SessionEvent::Notification(n) => self.notification(n).await,
            SessionEvent::Ended(_) => {}
        }
    }

    async fn on_command(&mut self, command: MirrorCommand) {
        match command {
            MirrorCommand::HideWindow(window) => {
                self.hidden.insert(window);
                self.remove_window(window).await;
            }
            MirrorCommand::ShowWindow(window) => {
                self.hidden.remove(&window);
                self.reconcile(false).await;
            }
            MirrorCommand::KillWindow(window) => {
                self.tell(kill_window(window)).await;
            }
            MirrorCommand::ResizeWindow { window, cols, rows } => {
                self.tell(refresh_client_window_size(window, cols, rows))
                    .await;
            }
        }
    }

    /// Sends a command and logs a failure; the answer is not needed.
    async fn tell(&self, command: Command) {
        if let Err(e) = self.ask(command).await {
            tracing::warn!(session = %self.key.session, error = %e, "tmux mirror: command failed");
        }
    }

    async fn ask(&self, command: Command) -> Result<Vec<u8>, MirrorError> {
        let reply = self
            .handle
            .request(command)
            .await
            .map_err(|_| MirrorError::Link)?;
        if reply.status != ReplyStatus::Ok {
            return Err(MirrorError::Tmux(reply.body_text()));
        }
        Ok(reply.body)
    }

    fn log(&self, what: &str, result: Result<(), MirrorError>) {
        if let Err(e) = result {
            tracing::warn!(session = %self.key.session, error = %e, "tmux mirror: {what} failed");
        }
    }

    async fn notification(&mut self, n: Notification) {
        match n {
            Notification::LayoutChange { window, layout, .. } => {
                let result = self.layout_changed(window, &layout).await;
                self.log("layout change", result);
            }
            Notification::WindowAdd { .. } => self.reconcile(false).await,
            Notification::WindowClose { window } => self.remove_window(window).await,
            Notification::WindowRenamed { window, name } => {
                let known = self.windows.get_mut(&window);
                if let Some(win) = known.filter(|w| w.name != name) {
                    win.name = name.clone();
                    let tab = win.tab_id.clone();
                    let done = self.host.rename_tab(tab, name).await;
                    self.log("rename", done.map_err(Into::into));
                }
            }
            _ => {}
        }
    }

    // ── structure ───────────────────────────────────────────────────────────────

    async fn snapshot(&self) -> Result<super::snapshot::Snapshot, MirrorError> {
        let mut attempt = 0;
        loop {
            let windows =
                parse_windows(&self.ask(list_windows(false, Some(WINDOW_FORMAT))).await?)?;
            let panes = parse_panes(&self.ask(list_session_panes(Some(PANE_FORMAT))).await?)?;
            match assemble(windows, panes) {
                Ok(snapshot) => return Ok(snapshot),
                // Read at two moments, and the layout changed between: read again, once.
                Err(SnapshotError::MissingPane { .. }) if attempt == 0 => attempt += 1,
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Makes the tabs and blocks match tmux. `repaint`: clear and repaint every pane (after a
    /// reconnect); otherwise only the panes not painted yet are.
    async fn reconcile(&mut self, repaint: bool) {
        let result = self.reconcile_inner(repaint).await;
        self.log("attach", result);
    }

    async fn reconcile_inner(&mut self, repaint: bool) -> Result<(), MirrorError> {
        let snapshot = self.snapshot().await?;
        let listed: HashSet<WindowId> = snapshot.windows.iter().map(|w| w.info.id).collect();
        for window in &snapshot.windows {
            if !self.hidden.contains(&window.info.id) {
                self.sync_window(window, repaint).await?;
            }
        }
        let gone: Vec<WindowId> = self
            .windows
            .keys()
            .filter(|id| !listed.contains(id))
            .copied()
            .collect();
        for id in gone {
            self.remove_window(id).await;
        }
        Ok(())
    }

    fn tab_meta(&self, window: WindowId) -> Meta {
        let mut m = Meta::new();
        put(&mut m, meta::CONN, self.key.connection.clone());
        put(&mut m, meta::SESSION, self.key.session.clone());
        put(&mut m, meta::WINDOW, window.to_string());
        put(&mut m, meta::LINK, "up");
        m
    }

    fn block_meta(&self, pane: &PaneInfo) -> Meta {
        let mut m = Meta::new();
        put(&mut m, "view", "term");
        put(&mut m, "controller", meta::CONTROLLER);
        put(&mut m, meta::CONN, self.key.connection.clone());
        put(&mut m, meta::SESSION, self.key.session.clone());
        put(&mut m, meta::WINDOW, pane.window.to_string());
        put(&mut m, meta::PANE, pane.id.to_string());
        put(&mut m, meta::COLS, pane.width);
        put(&mut m, meta::ROWS, pane.height);
        m
    }

    async fn sync_window(&mut self, ws: &WindowState, repaint: bool) -> Result<(), MirrorError> {
        let id = ws.info.id;
        let tab_id = self.ensure_tab(id, &ws.info.name).await?;
        for pane in &ws.panes {
            match self.panes.get(&pane.id).map(|p| p.window) {
                Some(window) if window == id => {
                    self.resize_pane(pane.id, pane.width, pane.height).await;
                    continue;
                }
                // Moved here from another window (join-pane, move-pane): a block belongs to one
                // tab, so it is made again in this one.
                Some(old) => self.drop_pane(pane.id, old).await,
                None => {}
            }
            let block = self
                .host
                .create_block(tab_id.clone(), self.block_meta(pane))
                .await?;
            self.panes.insert(
                pane.id,
                Pane {
                    block_id: block,
                    window: id,
                    cols: pane.width,
                    rows: pane.height,
                },
            );
            self.unpainted.insert(pane.id);
        }
        let now: Vec<PaneId> = ws.panes.iter().map(|p| p.id).collect();
        let before = self.windows[&id].panes.clone();
        let mut removed = false;
        for gone in before.iter().filter(|p| !now.contains(p)) {
            removed = true;
            // Not one that was made again in another window meanwhile.
            if self.panes.get(gone).is_some_and(|p| p.window == id) {
                self.drop_pane(*gone, id).await;
            }
        }
        let text = ws.info.layout.to_string();
        let unlaid = ws.panes.iter().any(|p| self.unpainted.contains(&p.id));
        let changed = self.windows[&id].layout != text || removed || unlaid;
        if let Some(win) = self.windows.get_mut(&id) {
            win.panes = now;
        }
        if changed {
            self.apply_layout(id, &ws.info.layout).await?;
        }
        for pane in &ws.panes {
            if (repaint || self.unpainted.contains(&pane.id))
                && self.paint(pane, repaint).await
            {
                self.unpainted.remove(&pane.id);
            }
        }
        Ok(())
    }

    /// Removes the block of `pane`, which belonged to `window`'s tab, and forgets the pane there.
    async fn drop_pane(&mut self, pane: PaneId, window: WindowId) {
        let Some(known) = self.panes.remove(&pane) else {
            return;
        };
        self.unpainted.remove(&pane);
        let Some(win) = self.windows.get_mut(&window) else {
            return;
        };
        win.panes.retain(|p| *p != pane);
        // Its layout still shows the pane: set it again at the next sync.
        win.layout.clear();
        let tab = win.tab_id.clone();
        let done = self.host.delete_block(tab, known.block_id).await;
        self.log("delete block", done.map_err(Into::into));
    }

    /// The tab of `window`, made if it has none, named if its name changed.
    async fn ensure_tab(&mut self, window: WindowId, name: &str) -> Result<String, MirrorError> {
        if let Some(win) = self.windows.get_mut(&window) {
            let tab = win.tab_id.clone();
            if win.name != name {
                win.name = name.to_string();
                let done = self.host.rename_tab(tab.clone(), name.to_string()).await;
                self.log("rename", done.map_err(Into::into));
            }
            return Ok(tab);
        }
        let tab = self
            .host
            .create_tab(name.to_string(), self.tab_meta(window))
            .await?;
        self.windows.insert(
            window,
            Win {
                tab_id: tab.clone(),
                name: name.to_string(),
                layout: String::new(),
                panes: Vec::new(),
            },
        );
        Ok(tab)
    }

    async fn apply_layout(&mut self, window: WindowId, layout: &Layout) -> Result<(), MirrorError> {
        let blocks: HashMap<PaneId, String> = self
            .panes
            .iter()
            .map(|(id, p)| (*id, p.block_id.clone()))
            .collect();
        let host = self.host.clone();
        let tree = to_layout_node(layout, &blocks, &mut || host.new_node_id())?;
        let tab = self.windows[&window].tab_id.clone();
        self.host.set_layout(tab, tree).await?;
        if let Some(win) = self.windows.get_mut(&window) {
            win.layout = layout.to_string();
        }
        Ok(())
    }

    /// A pane's size changed: tell its block, whose terminal is made at tmux's size.
    async fn resize_pane(&mut self, pane: PaneId, cols: u32, rows: u32) {
        let Some(known) = self.panes.get_mut(&pane) else {
            return;
        };
        if (known.cols, known.rows) == (cols, rows) {
            return;
        }
        known.cols = cols;
        known.rows = rows;
        let block = known.block_id.clone();
        let mut patch = Meta::new();
        put(&mut patch, meta::COLS, cols);
        put(&mut patch, meta::ROWS, rows);
        let done = self.host.update_block_meta(block, patch).await;
        self.log("resize", done.map_err(Into::into));
    }

    async fn layout_changed(&mut self, window: WindowId, text: &str) -> Result<(), MirrorError> {
        if self.hidden.contains(&window) {
            return Ok(());
        }
        let layout = match Layout::parse(text) {
            Ok(layout) => layout,
            Err(_) => return Ok(self.reconcile(false).await),
        };
        let shown = layout.pane_ids();
        let same = self.windows.get(&window).is_some_and(|w| {
            w.panes.len() == shown.len() && shown.iter().all(|p| w.panes.contains(p))
        });
        let unpainted = shown.iter().any(|p| self.unpainted.contains(p));
        if !same || unpainted {
            // Panes came or went, or one still waits for its first paint: the list says what they are.
            return Ok(self.reconcile(false).await);
        }
        for (pane, cols, rows) in pane_sizes(&layout) {
            self.resize_pane(pane, cols, rows).await;
        }
        if self.windows[&window].layout != layout.to_string() {
            self.apply_layout(window, &layout).await?;
        }
        Ok(())
    }

    async fn remove_window(&mut self, window: WindowId) {
        let Some(win) = self.windows.remove(&window) else {
            return;
        };
        self.panes.retain(|_, p| p.window != window);
        let panes = &self.panes;
        self.unpainted.retain(|id| panes.contains_key(id));
        let done = self.host.delete_tab(win.tab_id).await;
        self.log("delete tab", done.map_err(Into::into));
    }

    async fn close_all(&mut self) {
        let windows: Vec<WindowId> = self.windows.keys().copied().collect();
        for window in windows {
            self.remove_window(window).await;
        }
    }

    async fn set_link(&mut self, state: &str) {
        let tabs: Vec<String> = self.windows.values().map(|w| w.tab_id.clone()).collect();
        for tab in tabs {
            let mut patch = Meta::new();
            put(&mut patch, meta::LINK, json!(state));
            let done = self.host.update_tab_meta(tab, patch).await;
            self.log("link state", done.map_err(Into::into));
        }
    }

    // ── what the panes print ────────────────────────────────────────────────────

    async fn output(&mut self, pane: PaneId, data: Vec<u8>) {
        let len = data.len();
        // Output of a pane not made yet is in the capture that makes it.
        if let Some(known) = self.panes.get(&pane) {
            let done = self.host.append_output(known.block_id.clone(), data).await;
            self.log("append output", done.map_err(Into::into));
        }
        self.handle.taken(pane, len);
    }

    /// Writes the pane's screen into its block. `clear`: wipe the visible screen first. Whether it
    /// was written.
    async fn paint(&self, pane: &PaneInfo, clear: bool) -> bool {
        let Some(known) = self.panes.get(&pane.id) else {
            return false;
        };
        let options = CaptureOptions {
            escapes: true,
            alternate: pane.alternate_on,
            start: Some(-CAPTURE_HISTORY),
            ..Default::default()
        };
        let body = match self.ask(capture_pane(pane.id, options)).await {
            Ok(body) => body,
            Err(e) => {
                tracing::warn!(pane = %pane.id, error = %e, "tmux mirror: capture failed");
                return false;
            }
        };
        let mut bytes = Vec::new();
        if clear {
            bytes.extend_from_slice(b"\x1b[2J\x1b[H");
        }
        bytes.extend(restore_bytes(pane, &body));
        let done = self.host.append_output(known.block_id.clone(), bytes).await;
        let written = done.is_ok();
        self.log("paint", done.map_err(Into::into));
        written
    }
}

async fn recv(
    commands: &mut Option<mpsc::UnboundedReceiver<MirrorCommand>>,
) -> Option<MirrorCommand> {
    match commands {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

//! The mirror against a fake app and a scripted tmux: what it creates, changes and removes as tmux
//! says things happen.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentmux_common::layout_types::LayoutNode;
use tokio::io::{
    duplex, split, AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf,
};
use tokio::sync::mpsc;

use super::channel::ChannelConfig;
use super::ids::WindowId;
use super::layout::checksum;
use super::manager::{
    Connect, EndReason, Manager, SessionConfig, SessionHandle, SessionKey, Stream,
};
use super::mirror::{
    meta, spawn, HostError, HostFuture, Meta, MirrorCommand, MirrorHandle, MirrorHost,
};

fn layout(cells: &str) -> String {
    format!("{:04x},{cells}", checksum(cells))
}

// ── the fake app ────────────────────────────────────────────────────────────────

#[derive(Default)]
struct App {
    next: u32,
    /// One line per call, in order.
    log: Vec<String>,
    tabs: HashMap<String, (String, Meta)>,
    blocks: HashMap<String, (String, Meta)>,
    layouts: HashMap<String, LayoutNode>,
    output: HashMap<String, Vec<u8>>,
    fail_create_block: u32,
    /// Blocks the app makes before it starts refusing (`fail_create_block` of them).
    blocks_before_refusal: u32,
    fail_set_layout: u32,
}

#[derive(Clone, Default)]
struct FakeHost(Arc<Mutex<App>>);

impl FakeHost {
    fn app(&self) -> std::sync::MutexGuard<'_, App> {
        self.0.lock().unwrap()
    }

    fn log(&self) -> Vec<String> {
        self.app().log.clone()
    }

    fn tab_named(&self, name: &str) -> Option<String> {
        self.app()
            .tabs
            .iter()
            .find(|(_, (n, _))| n == name)
            .map(|(id, _)| id.clone())
    }

    /// The block of the pane, by its tmux id.
    fn block_of(&self, pane: &str) -> Option<String> {
        self.app()
            .blocks
            .iter()
            .find(|(_, (_, m))| m.get(meta::PANE).and_then(|v| v.as_str()) == Some(pane))
            .map(|(id, _)| id.clone())
    }

    fn written(&self, block: &str) -> String {
        let app = self.app();
        String::from_utf8_lossy(app.output.get(block).map_or(&[][..], |v| v)).into_owned()
    }

    fn count(&self, prefix: &str) -> usize {
        self.log().iter().filter(|l| l.starts_with(prefix)).count()
    }
}

fn done<T: Send + 'static>(value: T) -> HostFuture<T> {
    Box::pin(async move { Ok(value) })
}

impl MirrorHost for FakeHost {
    fn create_tab(&self, name: String, meta: Meta) -> HostFuture<String> {
        let mut app = self.app();
        app.next += 1;
        let id = format!("tab{}", app.next);
        app.log.push(format!("create_tab {name}"));
        app.tabs.insert(id.clone(), (name, meta));
        done(id)
    }

    fn create_block(&self, tab_id: String, meta: Meta) -> HostFuture<String> {
        let mut app = self.app();
        if app.fail_create_block > 0 && app.blocks_before_refusal > 0 {
            app.blocks_before_refusal -= 1;
        } else if app.fail_create_block > 0 {
            app.fail_create_block -= 1;
            return Box::pin(async { Err(HostError("no room".into())) });
        }
        app.next += 1;
        let id = format!("blk{}", app.next);
        app.log.push(format!("create_block {tab_id}"));
        app.blocks.insert(id.clone(), (tab_id, meta));
        done(id)
    }

    fn set_layout(&self, tab_id: String, tree: LayoutNode) -> HostFuture<()> {
        let mut app = self.app();
        if app.fail_set_layout > 0 {
            app.fail_set_layout -= 1;
            return Box::pin(async { Err(HostError("layout refused".into())) });
        }
        app.log.push(format!("set_layout {tab_id}"));
        app.layouts.insert(tab_id, tree);
        done(())
    }

    fn rename_tab(&self, tab_id: String, name: String) -> HostFuture<()> {
        let mut app = self.app();
        app.log.push(format!("rename_tab {tab_id} {name}"));
        if let Some(tab) = app.tabs.get_mut(&tab_id) {
            tab.0 = name;
        }
        done(())
    }

    fn update_tab_meta(&self, tab_id: String, patch: Meta) -> HostFuture<()> {
        let mut app = self.app();
        app.log.push(format!("update_tab_meta {tab_id}"));
        if let Some(tab) = app.tabs.get_mut(&tab_id) {
            tab.1.extend(patch);
        }
        done(())
    }

    fn update_block_meta(&self, block_id: String, patch: Meta) -> HostFuture<()> {
        let mut app = self.app();
        app.log.push(format!("update_block_meta {block_id}"));
        if let Some(block) = app.blocks.get_mut(&block_id) {
            block.1.extend(patch);
        }
        done(())
    }

    fn append_output(&self, block_id: String, data: Vec<u8>) -> HostFuture<()> {
        let mut app = self.app();
        app.output.entry(block_id).or_default().extend(data);
        done(())
    }

    fn delete_block(&self, tab_id: String, block_id: String) -> HostFuture<()> {
        let mut app = self.app();
        app.log.push(format!("delete_block {tab_id} {block_id}"));
        app.blocks.remove(&block_id);
        done(())
    }

    fn delete_tab(&self, tab_id: String) -> HostFuture<()> {
        let mut app = self.app();
        app.log.push(format!("delete_tab {tab_id}"));
        app.tabs.remove(&tab_id);
        app.blocks.retain(|_, (tab, _)| *tab != tab_id);
        app.layouts.remove(&tab_id);
        done(())
    }

    fn new_node_id(&self) -> String {
        let mut app = self.app();
        app.next += 1;
        format!("node{}", app.next)
    }
}

// ── the scripted tmux ───────────────────────────────────────────────────────────

/// What the scripted tmux answers. Changed by the test between steps.
#[derive(Default)]
struct Script {
    windows: Vec<String>,
    panes: Vec<String>,
    captures: HashMap<String, String>,
    /// Every command received.
    seen: Vec<String>,
}

type Shared = Arc<Mutex<Script>>;

struct ServerEnd {
    lines: tokio::io::Lines<BufReader<ReadHalf<DuplexStream>>>,
    out: WriteHalf<DuplexStream>,
    count: u64,
}

impl ServerEnd {
    async fn answer(&mut self, body: &str) {
        self.count += 1;
        let n = self.count;
        let block = if body.is_empty() {
            format!("%begin 1 {n} 1\n%end 1 {n} 1\n")
        } else {
            format!("%begin 1 {n} 1\n{body}\n%end 1 {n} 1\n")
        };
        self.out.write_all(block.as_bytes()).await.unwrap();
    }
}

/// Says something to the session, as tmux would.
type Say = mpsc::UnboundedSender<String>;

/// Runs the scripted tmux on one connection until its `say` sender is dropped, which ends the
/// connection from the server side.
fn serve(script: Shared, mut end: ServerEnd, mut say: mpsc::UnboundedReceiver<String>) {
    tokio::spawn(async move {
        loop {
            tokio::select! {
                line = end.lines.next_line() => {
                    let Ok(Some(line)) = line else { return };
                    let body = {
                        let mut s = script.lock().unwrap();
                        s.seen.push(line.clone());
                        if line.starts_with("list-windows") {
                            s.windows.join("\n")
                        } else if line.starts_with("list-panes") {
                            s.panes.join("\n")
                        } else if let Some(rest) = line.strip_prefix("capture-pane -p -t ") {
                            let pane = rest.split(' ').next().unwrap_or("").to_string();
                            s.captures.get(&pane).cloned().unwrap_or_default()
                        } else {
                            String::new()
                        }
                    };
                    end.answer(&body).await;
                }
                said = say.recv() => match said {
                    Some(text) => end.out.write_all(text.as_bytes()).await.unwrap(),
                    None => return,
                },
            }
        }
    });
}

struct Rig {
    host: FakeHost,
    script: Shared,
    /// The way to the current connection's server end.
    current: Arc<Mutex<Option<Say>>>,
    handle: SessionHandle,
    mirror: MirrorHandle,
    task: tokio::task::JoinHandle<EndReason>,
}

impl Rig {
    /// tmux says `text` on the current connection.
    fn say(&self, text: &str) {
        let current = self.current.lock().unwrap();
        current
            .as_ref()
            .expect("connected")
            .send(text.to_string())
            .unwrap();
    }

    /// The server ends the current connection; the session reconnects.
    fn drop_link(&self) {
        self.current.lock().unwrap().take();
    }
}

fn quick(_: u32) -> Duration {
    Duration::from_millis(15)
}

fn config() -> SessionConfig {
    SessionConfig {
        channel: ChannelConfig::default(),
        high_mark: 1 << 20,
        low_mark: 1 << 18,
        pause_after_secs: 2,
        backoff: quick,
        stable_after: Duration::from_secs(3600),
    }
}

fn win(id: u32, active: u8, cells: &str, name: &str) -> String {
    format!("@{id} {active} {} {name}", layout(cells))
}

fn pane(id: u32, window: u32, size: (u32, u32), cursor: (u32, u32)) -> String {
    format!(
        "%{id} @{window} {} {} 1 0 0 {} {} 77 sh",
        size.0, size.1, cursor.0, cursor.1
    )
}

/// Attaches a session to the scripted tmux and starts its mirror. The app refuses its first
/// `fail_blocks` block creations.
fn start(script: Shared, fail_blocks: u32) -> Rig {
    start_refusing(script, |app| app.fail_create_block = fail_blocks)
}

/// Like [`start`], with the app set up by `refuse` before the mirror runs.
fn start_refusing(script: Shared, refuse: impl FnOnce(&mut App)) -> Rig {
    let host = FakeHost::default();
    refuse(&mut host.app());
    let current: Arc<Mutex<Option<Say>>> = Arc::default();
    let (script_c, current_c) = (script.clone(), current.clone());
    let connect: Connect = Arc::new(move || {
        let (script, current) = (script_c.clone(), current_c.clone());
        Box::pin(async move {
            let (ours, theirs) = duplex(1 << 22);
            let (reader, writer) = split(ours);
            let (server_read, out) = split(theirs);
            let end = ServerEnd {
                lines: BufReader::new(server_read).lines(),
                out,
                count: 0,
            };
            let (tx, rx) = mpsc::unbounded_channel();
            *current.lock().unwrap() = Some(tx);
            serve(script, end, rx);
            Ok(Stream::new(reader, writer))
        })
    });
    let key = SessionKey::new("local", "work");
    let (handle, events) = Manager::new()
        .attach(key.clone(), connect, config())
        .unwrap();
    let (mirror, task) = spawn(Arc::new(host.clone()), key, handle.clone(), events);
    Rig {
        host,
        script,
        current,
        handle,
        mirror,
        task,
    }
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..250 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never: {what}");
}

/// A session with two windows: `one` (a single pane) and `two` (two panes side by side).
fn two_windows() -> Shared {
    let script = Shared::default();
    {
        let mut s = script.lock().unwrap();
        s.windows = vec![
            win(0, 1, "80x24,0,0,0", "one"),
            win(1, 0, "80x24,0,0{40x24,0,0,1,39x24,41,0,2}", "two"),
        ];
        s.panes = vec![
            pane(0, 0, (80, 24), (3, 1)),
            pane(1, 1, (40, 24), (0, 0)),
            pane(2, 1, (39, 24), (5, 2)),
        ];
        s.captures.insert("%0".into(), "$ ls\nfile".into());
        s.captures.insert("%1".into(), "left".into());
        s.captures.insert("%2".into(), "right".into());
    }
    script
}

async fn attached() -> Rig {
    let rig = start(two_windows(), 0);
    let host = rig.host.clone();
    until("both tabs painted", || {
        host.block_of("%2")
            .is_some_and(|b| !host.written(&b).is_empty())
    })
    .await;
    rig
}

// ── tests ───────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn attaching_makes_a_tab_for_each_window_and_a_block_for_each_pane() {
    let rig = attached().await;
    let host = &rig.host;
    assert!(host.tab_named("one").is_some() && host.tab_named("two").is_some());
    assert_eq!(host.count("create_block"), 3);
    let tab = host.tab_named("two").unwrap();
    let app = host.app();
    let tab_meta = &app.tabs[&tab].1;
    assert_eq!(tab_meta[meta::SESSION], "work");
    assert_eq!(tab_meta[meta::CONN], "local");
    assert_eq!(tab_meta[meta::WINDOW], "@1");
    let block = app
        .blocks
        .iter()
        .find(|(_, (_, m))| m[meta::PANE] == "%2")
        .unwrap()
        .1;
    assert_eq!(block.1["view"], "term");
    assert_eq!(block.1["controller"], "tmux");
    assert_eq!(
        (block.1[meta::COLS].as_u64(), block.1[meta::ROWS].as_u64()),
        (Some(39), Some(24))
    );
    let tree = &app.layouts[&tab];
    assert_eq!(tree.children.len(), 2);
    assert_eq!(tree.children[0].size, 40.0);
}

#[tokio::test]
async fn each_pane_is_painted_from_its_capture_with_the_cursor_where_tmux_has_it() {
    let rig = attached().await;
    let block = rig.host.block_of("%0").unwrap();
    assert_eq!(rig.host.written(&block), "$ ls\r\nfile\x1b[2;4H");
    assert!(rig
        .script
        .lock()
        .unwrap()
        .seen
        .iter()
        .any(|l| l.starts_with("capture-pane -p -t %0 -e")));
}

#[tokio::test]
async fn output_goes_to_the_block_of_its_pane_in_order() {
    let rig = attached().await;
    let block = rig.host.block_of("%1").unwrap();
    let before = rig.host.written(&block);
    rig.say("%extended-output %1 0 : one \\015\\012\n%output %1 two\n");
    let host = rig.host.clone();
    until("output written", || {
        host.written(&block).ends_with("one \r\ntwo")
    })
    .await;
    assert!(host.written(&block).starts_with(&before));
    let other = host.block_of("%2").unwrap();
    assert!(!host.written(&other).contains("two"));
}

#[tokio::test]
async fn a_new_layout_of_the_same_panes_resets_the_tab_and_sizes_without_new_blocks() {
    let rig = attached().await;
    let creates = rig.host.count("create_block");
    let sets = rig.host.count("set_layout");
    let new = layout("80x24,0,0{30x24,0,0,1,49x24,31,0,2}");
    rig.say(&format!("%layout-change @1 {new} {new} *\n"));
    let host = rig.host.clone();
    until("layout set", || host.count("set_layout") == sets + 1).await;
    assert_eq!(host.count("create_block"), creates);
    let tab = host.tab_named("two").unwrap();
    assert_eq!(host.app().layouts[&tab].children[0].size, 30.0);
    let block = host.block_of("%1").unwrap();
    assert_eq!(host.app().blocks[&block].1[meta::COLS].as_u64(), Some(30));
}

#[tokio::test]
async fn a_split_makes_a_block_that_is_painted_and_leaves_the_others_alone() {
    let rig = attached().await;
    let painted_before = rig
        .script
        .lock()
        .unwrap()
        .seen
        .iter()
        .filter(|l| l.starts_with("capture-pane"))
        .count();
    {
        let mut s = rig.script.lock().unwrap();
        let cells = "80x24,0,0{40x24,0,0,1,39x24,41,0[39x12,41,0,2,39x11,41,13,3]}";
        s.windows[1] = win(1, 0, cells, "two");
        s.panes.push(pane(3, 1, (39, 11), (0, 0)));
        s.captures.insert("%3".into(), "fresh".into());
    }
    let new = layout("80x24,0,0{40x24,0,0,1,39x24,41,0[39x12,41,0,2,39x11,41,13,3]}");
    rig.say(&format!("%layout-change @1 {new} {new} *\n"));
    let host = rig.host.clone();
    until("the new pane painted", || {
        host.block_of("%3")
            .is_some_and(|b| host.written(&b).starts_with("fresh"))
    })
    .await;
    let painted = rig
        .script
        .lock()
        .unwrap()
        .seen
        .iter()
        .filter(|l| l.starts_with("capture-pane"))
        .count();
    assert_eq!(painted, painted_before + 1, "only the new pane");
    let tab = host.tab_named("two").unwrap();
    assert_eq!(host.app().layouts[&tab].children[1].children.len(), 2);
}

#[tokio::test]
async fn a_pane_moved_to_another_window_gets_a_block_in_the_new_tab_and_keeps_working() {
    let rig = attached().await;
    let host = rig.host.clone();
    let old_block = host.block_of("%2").unwrap();
    {
        // join-pane: %2 leaves window @1 for window @0, which is listed first.
        let mut s = rig.script.lock().unwrap();
        s.windows[0] = win(0, 1, "80x24,0,0{40x24,0,0,0,39x24,41,0,2}", "one");
        s.windows[1] = win(1, 0, "80x24,0,0,1", "two");
        s.panes = vec![
            pane(0, 0, (40, 24), (0, 0)),
            pane(2, 0, (39, 24), (5, 2)),
            pane(1, 1, (80, 24), (0, 0)),
        ];
        s.captures.insert("%2".into(), "moved".into());
    }
    let new = layout("80x24,0,0{40x24,0,0,0,39x24,41,0,2}");
    rig.say(&format!(
        "%layout-change @0 {new} {new} *
"
    ));
    until("the pane has a block in the first tab", || {
        host.block_of("%2")
            .is_some_and(|b| b != old_block && host.written(&b).starts_with("moved"))
    })
    .await;
    let (one, two) = (
        host.tab_named("one").unwrap(),
        host.tab_named("two").unwrap(),
    );
    let block = host.block_of("%2").unwrap();
    let app = host.app();
    assert_eq!(
        app.blocks[&block].0, one,
        "in the tab of the window it is in now"
    );
    assert!(
        !app.blocks.contains_key(&old_block),
        "the old block is gone"
    );
    let leaf = |t: &LayoutNode, b: &str| {
        t.children
            .iter()
            .any(|c| c.data.as_ref().is_some_and(|d| d.block_id == b))
    };
    assert!(
        leaf(&app.layouts[&one], &block),
        "the layout shows the new block"
    );
    assert!(
        app.layouts[&two].children.is_empty(),
        "window two is one pane now"
    );
    drop(app);
    // Its output reaches the new block.
    rig.say(
        "%output %2 live
",
    );
    until("output follows the pane", || {
        host.written(&block).ends_with("live")
    })
    .await;
}

#[tokio::test]
async fn a_pane_that_closes_loses_its_block_and_the_layout_follows() {
    let rig = attached().await;
    {
        let mut s = rig.script.lock().unwrap();
        s.windows[1] = win(1, 0, "80x24,0,0,1", "two");
        s.panes.retain(|p| !p.starts_with("%2 "));
    }
    let new = layout("80x24,0,0,1");
    rig.say(&format!("%layout-change @1 {new} {new} *\n"));
    let host = rig.host.clone();
    until("block deleted", || host.count("delete_block") == 1).await;
    assert!(host.block_of("%2").is_none() && host.block_of("%1").is_some());
    let tab = host.tab_named("two").unwrap();
    until("layout is one leaf", || {
        host.app().layouts[&tab].children.is_empty()
    })
    .await;
}

#[tokio::test]
async fn a_new_window_a_closed_window_and_a_rename_follow_tmux() {
    let rig = attached().await;
    {
        let mut s = rig.script.lock().unwrap();
        s.windows.push(win(2, 0, "80x24,0,0,4", "three"));
        s.panes.push(pane(4, 2, (80, 24), (0, 0)));
    }
    rig.say("%window-add @2\n");
    let host = rig.host.clone();
    until("third tab", || host.tab_named("three").is_some()).await;
    assert_eq!(host.count("create_tab"), 3, "the others are not made again");

    rig.say("%window-renamed @2 renamed\n");
    until("renamed", || host.tab_named("renamed").is_some()).await;

    rig.say("%window-close @2\n");
    until("closed", || host.tab_named("renamed").is_none()).await;
    assert!(host.block_of("%4").is_none(), "its blocks go with it");
}

#[tokio::test]
async fn a_dropped_link_marks_the_tabs_and_the_reconnect_repaints_without_making_them_again() {
    let rig = attached().await;
    let host = rig.host.clone();
    let tab = host.tab_named("one").unwrap();
    let creates = host.count("create_tab");
    rig.script
        .lock()
        .unwrap()
        .captures
        .insert("%0".into(), "after".into());
    rig.drop_link();
    let block = host.block_of("%0").unwrap();
    until("repainted on the new connection", || {
        host.written(&block).contains("\x1b[2J\x1b[Hafter")
    })
    .await;
    until("tab up again", || {
        host.app().tabs[&tab]
            .1
            .get(meta::LINK)
            .and_then(|v| v.as_str())
            == Some("up")
    })
    .await;
    assert_eq!(
        host.count("create_tab"),
        creates,
        "the tabs are the same ones"
    );
    assert_eq!(host.count("create_block"), 3);
    // The link went down in between: the tab was told so.
    assert!(host.count("update_tab_meta") >= 4);
}

#[tokio::test]
async fn a_window_closed_while_the_link_was_down_is_removed_on_reconnect() {
    let rig = attached().await;
    let host = rig.host.clone();
    {
        let mut s = rig.script.lock().unwrap();
        s.windows.truncate(1);
        s.panes.truncate(1);
    }
    rig.drop_link();
    until("window two removed", || host.tab_named("two").is_none()).await;
    assert!(host.tab_named("one").is_some());
}

#[tokio::test]
async fn hiding_a_window_removes_its_tab_and_keeps_it_away_until_shown() {
    let rig = attached().await;
    let host = rig.host.clone();
    rig.mirror.send(MirrorCommand::HideWindow(WindowId(1)));
    until("tab removed", || host.tab_named("two").is_none()).await;
    // Something happens in the hidden window: it stays hidden.
    let new = layout("80x24,0,0{30x24,0,0,1,49x24,31,0,2}");
    rig.say(&format!(
        "%layout-change @1 {new} {new} *\n%window-add @7\n"
    ));
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(host.tab_named("two").is_none());
    rig.mirror.send(MirrorCommand::ShowWindow(WindowId(1)));
    until("tab back", || host.tab_named("two").is_some()).await;
    assert_eq!(host.count("create_tab"), 3);
}

#[tokio::test]
async fn killing_and_sizing_a_window_are_commands_to_tmux_and_change_no_tab_themselves() {
    let rig = attached().await;
    let host = rig.host.clone();
    let before = host.log().len();
    rig.mirror.send(MirrorCommand::ResizeWindow {
        window: WindowId(1),
        cols: 120,
        rows: 40,
    });
    rig.mirror.send(MirrorCommand::KillWindow(WindowId(1)));
    let script = rig.script.clone();
    until("both sent", || {
        let s = script.lock().unwrap();
        s.seen.contains(&"refresh-client -C @1:120x40".to_string())
            && s.seen.contains(&"kill-window -t @1".to_string())
    })
    .await;
    assert_eq!(
        host.log().len(),
        before,
        "the tab changes when tmux says the window is gone"
    );
}

#[tokio::test]
async fn the_end_of_the_session_removes_every_tab_and_gives_the_reason() {
    let rig = attached().await;
    rig.say("%exit server exited\n");
    let reason = tokio::time::timeout(Duration::from_secs(5), rig.task)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reason, EndReason::Exit(Some("server exited".into())));
    assert!(rig.host.app().tabs.is_empty() && rig.host.app().blocks.is_empty());
}

#[tokio::test]
async fn detaching_removes_the_tabs_and_leaves_tmux_alone() {
    let rig = attached().await;
    rig.handle.detach();
    let reason = tokio::time::timeout(Duration::from_secs(5), rig.task)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reason, EndReason::Detached);
    assert!(rig.host.app().tabs.is_empty());
    assert!(!rig
        .script
        .lock()
        .unwrap()
        .seen
        .iter()
        .any(|l| l.starts_with("kill")));
}

#[tokio::test]
async fn an_app_that_refused_once_is_asked_again_at_the_next_change() {
    // The first block cannot be made: that attach stops where it is, and says so in the log.
    let rig = start(two_windows(), 1);
    let host = rig.host.clone();
    until("the first attach ended", || host.count("create_tab") >= 1).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(host.block_of("%2").is_none(), "it stopped at the refusal");
    rig.say("%window-add @9\n");
    until("every block made", || {
        host.block_of("%2")
            .is_some_and(|b| !host.written(&b).is_empty())
    })
    .await;
    assert!(host.block_of("%0").is_some() && host.block_of("%1").is_some());
    assert_eq!(host.count("create_tab"), 2, "no tab twice");
}

#[tokio::test]
async fn a_pane_made_before_the_app_refused_the_next_is_painted_at_the_retry() {
    // Window `one` and the first pane of `two` are made; the app then refuses the second pane of
    // `two`, so that attach stops before painting the first pane of `two`.
    let rig = start_refusing(two_windows(), |app| {
        app.blocks_before_refusal = 2;
        app.fail_create_block = 1;
    });
    let host = rig.host.clone();
    until("the first attach ended", || host.block_of("%1").is_some()).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(host.block_of("%2").is_none(), "it stopped at the refusal");
    let first = host.block_of("%1").unwrap();
    assert!(host.written(&first).is_empty(), "not painted yet");
    rig.say("%window-add @9\n");
    until("every pane painted", || {
        ["%0", "%1", "%2"].iter().all(|p| {
            host.block_of(p)
                .is_some_and(|b| !host.written(&b).is_empty())
        })
    })
    .await;
    assert_eq!(host.block_of("%1").unwrap(), first, "its block was kept");
    assert_eq!(host.written(&first).matches("left").count(), 1, "painted once");
}

#[tokio::test]
async fn a_pane_whose_layout_the_app_refused_is_painted_and_laid_out_at_the_retry() {
    let rig = start_refusing(two_windows(), |app| app.fail_set_layout = 1);
    let host = rig.host.clone();
    until("the first attach ended", || host.block_of("%0").is_some()).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let block = host.block_of("%0").unwrap();
    assert!(host.written(&block).is_empty(), "not painted yet");
    rig.say("%window-add @9\n");
    until("every pane painted", || {
        ["%0", "%1", "%2"].iter().all(|p| {
            host.block_of(p)
                .is_some_and(|b| !host.written(&b).is_empty())
        })
    })
    .await;
    assert_eq!(host.block_of("%0").unwrap(), block, "its block was kept");
    assert_eq!(host.count("set_layout"), 2, "both tabs laid out once the app took it");
}

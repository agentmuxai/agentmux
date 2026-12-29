// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What agents left running in the background, and what a quit does about it
//! (`docs/specs/SPEC_UPGRADE_FOR_USERS_AND_AGENTS_2026_10_15.md` §6.2).
//!
//! Everything an agent starts runs in its pane's process tracker (a Windows
//! job object, a Linux cgroup), which nothing can leave, `Start-Process`
//! included; a quit closes the panes and the trackers with them, so it stops
//! a dev server or a whole `task dev` AgentMux an agent started. That stays
//! so (letting processes escape a pane was rejected on purpose:
//! `SPEC_BACKGROUND_TASK_TEARDOWN_SURVIVAL_2026_08_20.md` §0). What changes is
//! that it no longer happens without a word:
//!
//! - **Before:** [`running`] lists it, by agent ([`describe`]): the version
//!   panel shows the list while an upgrade waits to restart, the launcher's
//!   dialog (`updates/stopping.txt`, [`write_for_launcher`]) and an agent
//!   asking for the upgrade are told.
//! - **At a stop** ([`record_stopping`]): from the quit's session save
//!   ([`at_quit`]) and from srv's own teardown, which is all a stop with no
//!   window runs. It is recorded; at a quit on Windows another AgentMux
//!   among it is also told the session
//!   is ending (`WM_QUERYENDSESSION`), so it saves all its windows as at an
//!   OS shutdown before its tracker stops it. Its windows aren't closed: a
//!   close deletes the window's workspace, and stopped as it is, its windows
//!   all come back on its next start. Elsewhere it is stopped with its pane
//!   as before, which keeps its windows the same way.
//! - **At a window close** ([`record_closing`]): a close that stops a window's
//!   panes ends what ran in them too, so it is recorded the same way.
//! - **After:** each agent that resumes is told what of its own was stopped
//!   ([`on_registered`]), once, with its next turn, so it can start it again.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::backend::process_tracker::TrackedProcess;

/// The record of what was stopped, in the channel folder (beside
/// `upgrade_notice`'s): a version's own data folder is new after an upgrade.
pub const RECORD_FILE: &str = "agentmux-stopped-at-quit.json";
/// How long after a stop resumed agents are still told: AgentMux may not be
/// started again for days.
const TELL_FOR: Duration = Duration::from_secs(14 * 24 * 60 * 60);
/// The key the note waits under until the agent's next message.
const NOTE_KEY: &str = "background-work";
/// How long another AgentMux has to save its windows, within the host's
/// 1.5 s for the whole quit save.
const SAVE_WAIT_MS: u32 = 900;
/// The longest command shown for one item.
const MAX_LABEL: usize = 90;

/// Executables of an AgentMux instance: its launcher, host and srv. An
/// agent's own `agentmux-mcp` and `agentmux-bashwrap` are plumbing, not one.
const AGENTMUX_IMAGES: [&str; 4] = ["agentmux", "agentmux-launcher", "agentmux-cef", "agentmux-srv"];
/// The AgentMux process that owns the windows.
const HOST_IMAGE: &str = "agentmux-cef";

/// One process tree an agent left running.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Work {
    /// The agent's name, as it is addressed.
    pub agent: String,
    /// Its id for the note (the registry uid, or the name).
    pub key: String,
    /// The tree's root command, shortened.
    pub label: String,
    /// The tree holds another AgentMux.
    pub agentmux: bool,
    /// When its root started (unix ms), 0 if unknown.
    pub started_at_ms: u64,
    /// Its AgentMux host process, asked to save its windows at a quit.
    #[serde(skip)]
    pub hosts: Vec<u32>,
    /// When it was recorded as stopped (unix ms). 0 until then, and in a
    /// record from an older build, where the record's own time stands.
    #[serde(default)]
    pub stopped_at_ms: i64,
    /// Stopped because its window closed, not by a quit: the note says which.
    #[serde(default)]
    pub window_closed: bool,
}

/// Lowercased executable name without directory or `.exe`.
fn image(p: &TrackedProcess) -> String {
    let path = if p.exe.is_empty() { p.command.split_whitespace().next().unwrap_or("") } else { &p.exe };
    image_of(path)
}

/// The name of the program at `path`: lowercased, without directory or `.exe`.
pub(crate) fn image_of(path: &str) -> String {
    let base = path.trim_matches('"').rsplit(['\\', '/']).next().unwrap_or(path).to_ascii_lowercase();
    base.strip_suffix(".exe").map(str::to_string).unwrap_or(base)
}

/// `command` cut to [`MAX_LABEL`] characters, on one line.
fn shorten(command: &str) -> String {
    let one_line = command.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() <= MAX_LABEL {
        return one_line;
    }
    let mut cut: String = one_line.chars().take(MAX_LABEL - 1).collect();
    cut.push('…');
    cut
}

/// The process that runs an agent's command.
const WRAPPER_IMAGE: &str = "agentmux-bashwrap";

/// The process trees among `members` (what an agent started: the tracker's
/// `list_block`), each with its root first: a member whose parent isn't one.
pub fn tree_members(members: &[TrackedProcess]) -> Vec<Vec<&TrackedProcess>> {
    let pids: HashSet<u32> = members.iter().map(|p| p.pid).collect();
    let mut children: HashMap<u32, Vec<&TrackedProcess>> = HashMap::new();
    for p in members {
        if let Some(parent) = p.parent_pid.filter(|pp| pids.contains(pp) && *pp != p.pid) {
            children.entry(parent).or_default().push(p);
        }
    }
    let roots = members.iter().filter(|p| p.parent_pid.is_none_or(|pp| !pids.contains(&pp) || pp == p.pid));
    roots
        .map(|root| {
            let mut tree = vec![root];
            let mut seen = HashSet::from([root.pid]);
            let mut i = 0;
            while i < tree.len() {
                for c in children.get(&tree[i].pid).into_iter().flatten() {
                    if seen.insert(c.pid) {
                        tree.push(c);
                    }
                }
                i += 1;
            }
            tree
        })
        .collect()
}

/// Whether `tree` is a command an agent ran through its Bash tool, which is still at work.
pub fn has_wrapper(tree: &[&TrackedProcess]) -> bool {
    tree.iter().any(|p| image(p) == WRAPPER_IMAGE)
}

/// What a tree is called: its first process that is not AgentMux's own wrapper.
pub fn tree_label(tree: &[&TrackedProcess]) -> String {
    let named = tree.iter().find(|p| image(p) != WRAPPER_IMAGE).or(tree.first());
    named.map(|p| shorten(if p.command.is_empty() { &p.exe } else { &p.command })).unwrap_or_default()
}

/// One [`Work`] for each of the [`tree_members`] of `members`.
pub fn trees(agent: &str, key: &str, members: &[TrackedProcess]) -> Vec<Work> {
    let mut out: Vec<Work> = tree_members(members)
        .into_iter()
        .map(|tree| {
            let images: Vec<String> = tree.iter().map(|p| image(p)).collect();
            Work {
                agent: agent.to_string(),
                key: key.to_string(),
                label: tree_label(&tree),
                agentmux: images.iter().any(|i| AGENTMUX_IMAGES.contains(&i.as_str())),
                started_at_ms: tree[0].started_at_ms,
                hosts: tree
                    .iter()
                    .zip(&images)
                    .filter(|(p, i)| {
                        // The host itself, not its CEF helpers (renderer, GPU):
                        // they have a `--type=` and a host for a parent.
                        let parent_is_host =
                            tree.iter().zip(&images).any(|(q, qi)| Some(q.pid) == p.parent_pid && *qi == HOST_IMAGE);
                        *i == HOST_IMAGE && !p.command.contains("--type=") && !parent_is_host
                    })
                    .map(|(p, _)| p.pid)
                    .collect(),
                stopped_at_ms: 0,
                window_closed: false,
            }
        })
        .collect();
    out.sort_by_key(|w| (!w.agentmux, w.started_at_ms));
    out
}

/// What every running agent left running now, by agent.
pub fn running() -> Vec<Work> {
    running_in(|_| true)
}

/// [`running`], of the agents in the panes `wanted` names.
fn running_in(wanted: impl Fn(&str) -> bool) -> Vec<Work> {
    let Some(registry) = crate::backend::process_tracker::registry::global() else { return Vec::new() };
    let handler = crate::backend::reactive::get_global_handler();
    let mut out = Vec::new();
    for r in handler.list_agents().into_iter().filter(|r| wanted(&r.block_id)) {
        let members = registry.list_block(&r.block_id);
        if members.is_empty() {
            continue;
        }
        let key = r.uid.clone().unwrap_or_else(|| r.agent_id.clone());
        out.extend(trees(&r.agent_id, &key, &members));
    }
    out
}

/// "2 h", "35 min", "a moment", for how long something ran.
fn ran_for(started_at_ms: u64, now_ms: u64) -> Option<String> {
    if started_at_ms == 0 || now_ms <= started_at_ms {
        return None;
    }
    let mins = (now_ms - started_at_ms) / 60_000;
    Some(match mins {
        0 => "a moment".to_string(),
        1..=59 => format!("{mins} min"),
        _ => format!("{} h", mins / 60),
    })
}

/// One line for the user: "Agent-1: an AgentMux instance (`task dev`), running 9 h".
pub fn describe(w: &Work, now_ms: u64) -> String {
    let what = if w.agentmux { format!("an AgentMux instance (`{}`)", w.label) } else { format!("`{}`", w.label) };
    match ran_for(w.started_at_ms, now_ms) {
        Some(t) => format!("{}: {what}, running {t}", w.agent),
        None => format!("{}: {what}", w.agent),
    }
}

/// Where the launcher reads the list for its dialog: beside the staged
/// update (`updates/` in this version's data folder).
pub fn launcher_file() -> Option<PathBuf> {
    std::env::var_os("AGENTMUX_DATA_DIR").filter(|d| !d.is_empty()).map(|d| PathBuf::from(d).join("updates").join("stopping.txt"))
}

/// Write `lines` for the launcher's dialog (an empty list removes the file).
pub fn write_for_launcher(lines: &[String]) {
    let Some(path) = launcher_file() else { return };
    if lines.is_empty() {
        let _ = std::fs::remove_file(&path);
        return;
    }
    if let Err(e) = write_list(&path, lines) {
        tracing::warn!(path = %path.display(), error = %e, "background work: couldn't write the list for the launcher");
    }
}

/// The list holds command lines from the person's terminals: a new file each time (an old one would keep its
/// permissions), which on unix its owner alone may read.
fn write_list(path: &Path, lines: &[String]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let _ = std::fs::remove_file(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    std::io::Write::write_all(&mut options.open(path)?, lines.join("\n").as_bytes())
}

/// Removes the lists no launcher read and removed (a launcher of an older version leaves its own), in every version's
/// data folder under `versions`.
fn forget_lists(versions: &Path) {
    let Ok(entries) = std::fs::read_dir(versions) else { return };
    for version in entries.flatten() {
        let _ = std::fs::remove_file(version.path().join("data").join("updates").join("stopping.txt"));
    }
}

// ── At a stop ───────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Record {
    at_ms: i64,
    items: Vec<Work>,
}

fn record_path(dir: &Path) -> PathBuf {
    dir.join(RECORD_FILE)
}

fn read(dir: &Path) -> Option<Record> {
    std::fs::read(record_path(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

fn write(dir: &Path, record: &Record) {
    let path = record_path(dir);
    if record.items.is_empty() {
        let _ = std::fs::remove_file(&path);
        return;
    }
    let tmp = path.with_extension("json.tmp");
    let written = serde_json::to_vec_pretty(record)
        .map_err(|e| e.to_string())
        .and_then(|b| std::fs::write(&tmp, b).map_err(|e| e.to_string()))
        .and_then(|()| std::fs::rename(&tmp, &path).map_err(|e| e.to_string()));
    if let Err(e) = written {
        tracing::warn!(path = %path.display(), error = %e, "background work: couldn't save what was stopped");
    }
}

/// The channel folder the record lives in.
fn channel_dir() -> Option<PathBuf> {
    agentmux_common::DataPaths::from_env().map(|p| p.instance_dir)
}

/// Serializes read-modify-write of the record.
static RECORD_LOCK: Mutex<()> = Mutex::new(());

/// Notes handed to an agent and not yet sent with a message, by the pane
/// holding each. A held note lives in memory only.
static TOLD_NOT_READ: Mutex<Vec<(String, Vec<Work>)>> = Mutex::new(Vec::new());

/// Whether two items are the same piece of work.
fn same(a: &Work, b: &Work) -> bool {
    a.key == b.key && a.label == b.label && a.started_at_ms == b.started_at_ms
}

/// The recorded items still to be told at `now_ms`.
fn pending(dir: &Path, now_ms: i64) -> Vec<Work> {
    let Some(record) = read(dir) else { return Vec::new() };
    let at_ms = record.at_ms;
    record
        .items
        .into_iter()
        .map(|mut w| {
            if w.stopped_at_ms == 0 {
                w.stopped_at_ms = at_ms;
            }
            w
        })
        .filter(|w| now_ms - w.stopped_at_ms < TELL_FOR.as_millis() as i64)
        .collect()
}

/// Add `found` to the record. It only adds: a later stop that finds nothing
/// running (closing the windows already stopped it all) leaves what the quit
/// recorded.
fn keep(dir: &Path, found: &[Work], now_ms: i64) {
    if found.is_empty() {
        return;
    }
    let _guard = RECORD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut items = pending(dir, now_ms);
    for w in found {
        let mut w = w.clone();
        if w.stopped_at_ms == 0 {
            w.stopped_at_ms = now_ms;
        }
        items.retain(|old| !same(old, &w));
        items.push(w);
    }
    write(dir, &Record { at_ms: now_ms, items });
}

/// `told` have been handed to their agent: take them off the record.
fn forget(dir: &Path, told: &[Work]) {
    let _guard = RECORD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut record) = read(dir) else { return };
    record.items.retain(|w| !told.iter().any(|t| same(t, w)));
    write(dir, &record);
}

/// The items of notes still waiting for their agent's next message.
fn still_unread() -> Vec<Work> {
    TOLD_NOT_READ
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|(block_id, _)| crate::backend::reactive::held_notes::holds(block_id, NOTE_KEY))
        .flat_map(|(_, items)| items.iter().cloned())
        .collect()
}

/// Every pane is about to close: record what agents left running, and what
/// they were to be told of and haven't read yet, for their note after the
/// next start. Returns what runs now.
pub async fn record_stopping() -> Vec<Work> {
    let work = tokio::task::spawn_blocking(running).await.unwrap_or_default();
    let now = agentmux_common::time::now_ms_u64();
    if !work.is_empty() {
        tracing::info!(stopping = ?work.iter().map(|w| describe(w, now)).collect::<Vec<_>>(), "background work: stopping what agents left running");
    }
    if let Some(dir) = channel_dir() {
        let mut found = still_unread();
        found.extend(work.iter().cloned());
        keep(&dir, &found, now as i64);
    }
    work
}

/// A window is closing and the panes `block_ids` are about to be stopped: record what their agents left running, so
/// each is told when it is next opened, in this run of srv or a later one.
pub async fn record_closing(block_ids: &[String]) {
    let closing: HashSet<String> = block_ids.iter().cloned().collect();
    let found = tokio::task::spawn_blocking(move || running_in(|b| closing.contains(b))).await.unwrap_or_default();
    if found.is_empty() {
        return;
    }
    let now = agentmux_common::time::now_ms();
    let work: Vec<Work> = found.into_iter().map(|w| Work { window_closed: true, stopped_at_ms: now, ..w }).collect();
    tracing::info!(stopping = ?work.iter().map(|w| describe(w, now as u64)).collect::<Vec<_>>(), "background work: a window close stops what agents left running");
    if let Some(dir) = channel_dir() {
        keep(&dir, &work, now);
    }
    if let Some(Some(state)) = STATE.get() {
        remember(state, &work);
    }
}

/// Add `work` to what this run has to tell, also to an agent it has told before.
fn remember(state: &State, work: &[Work]) {
    let mut items = state.items.lock().unwrap_or_else(|e| e.into_inner());
    let mut telling = state.telling.lock().unwrap_or_else(|e| e.into_inner());
    for w in work {
        items.retain(|old| !same(old, w));
        items.push(w.clone());
        telling.remove(&w.key);
    }
}

/// `told` are in their agent's hands: take them from what this run has to tell. Only those, since a window close
/// may have added newer work of the same agent while the note was on its way.
fn drop_told(state: &State, told: &[Work]) {
    state.items.lock().unwrap_or_else(|e| e.into_inner()).retain(|w| !told.iter().any(|t| same(t, w)));
}

/// `items`, after what the note still unread in `block_id` says of the same agent: a new note replaces that one, and
/// its items are no longer kept anywhere else.
fn with_unread(block_id: &str, key: &str, items: Vec<Work>) -> Vec<Work> {
    let unread = TOLD_NOT_READ.lock().unwrap_or_else(|e| e.into_inner());
    let mut all: Vec<Work> = unread
        .iter()
        .filter(|(b, _)| b == block_id && crate::backend::reactive::held_notes::holds(b, NOTE_KEY))
        .flat_map(|(_, held)| held.iter())
        .filter(|w| w.key == key && !items.iter().any(|new| same(new, w)))
        .cloned()
        .collect();
    all.extend(items);
    all
}

/// A quit is about to close every pane (`SaveSessionSnapshot` with
/// `for_quit`): [`record_stopping`], and on Windows tell another AgentMux
/// among it that the session is ending, so it saves its windows before its
/// tracker stops it.
pub async fn at_quit() {
    let work = record_stopping().await;
    let hosts: Vec<u32> = work.iter().flat_map(|w| w.hosts.iter().copied()).collect();
    if !hosts.is_empty() {
        // All at once, so several instances still answer within the one wait.
        let _ = tokio::task::spawn_blocking(move || {
            std::thread::scope(|s| {
                for pid in &hosts {
                    s.spawn(move || save_windows_of(*pid));
                }
            })
        })
        .await;
    }
}

/// Tell host process `pid` the session is ending, as Windows does at a
/// shutdown: `WM_QUERYENDSESSION` to one of its visible windows, which saves
/// every window (`client/wndproc.rs`'s session-end flush), and waits for the
/// answer up to [`SAVE_WAIT_MS`]. Nothing is closed.
#[cfg(windows)]
fn save_windows_of(pid: u32) {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, TRUE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsWindowVisible, SendMessageTimeoutW, SMTO_ABORTIFHUNG,
        WM_QUERYENDSESSION,
    };
    struct Find {
        pid: u32,
        found: HWND,
    }
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam is the `Find` passed below, alive for the whole call.
        let find = unsafe { &mut *(lparam as *mut Find) };
        let mut owner = 0u32;
        // SAFETY: hwnd comes from EnumWindows; owner is a valid out pointer.
        unsafe { GetWindowThreadProcessId(hwnd, &mut owner) };
        if owner == find.pid && unsafe { IsWindowVisible(hwnd) } != 0 {
            find.found = hwnd;
            return 0;
        }
        TRUE
    }
    let mut find = Find { pid, found: std::ptr::null_mut() };
    // SAFETY: the callback only reads its window and writes `find`.
    unsafe { EnumWindows(Some(each), &mut find as *mut Find as LPARAM) };
    if find.found.is_null() {
        return;
    }
    let mut answer = 0usize;
    // SAFETY: a message to a window handle; the timeout bounds the wait.
    unsafe { SendMessageTimeoutW(find.found, WM_QUERYENDSESSION, 0, 0, SMTO_ABORTIFHUNG, SAVE_WAIT_MS, &mut answer) };
    tracing::info!(pid, "background work: told another AgentMux to save its windows");
}

/// Off Windows nothing is sent: stopped with its pane, another AgentMux keeps
/// its windows for its next start.
#[cfg(not(windows))]
fn save_windows_of(_pid: u32) {}

// ── After the next start ────────────────────────────────────────────────────

struct State {
    dir: PathBuf,
    items: Mutex<Vec<Work>>,
    /// Agents a note is on its way to.
    telling: Mutex<HashSet<String>>,
}

static STATE: OnceLock<Option<State>> = OnceLock::new();

/// At srv start: what was stopped, if recently enough to still be told. A window close adds to it while srv runs.
pub fn init() {
    write_for_launcher(&[]);
    if let Some(dir) = channel_dir() {
        forget_lists(&dir.join("versions"));
    }
    let state = channel_dir().map(|dir| {
        let items = pending(&dir, agentmux_common::time::now_ms());
        if items.is_empty() {
            let _ = std::fs::remove_file(record_path(&dir));
        } else {
            tracing::info!(items = items.len(), "background work: agents will be told what was stopped");
        }
        State { dir, items: Mutex::new(items), telling: Mutex::new(HashSet::new()) }
    });
    let _ = STATE.set(state);
}

/// The time of day of `ms`, with the day when that isn't today.
fn day_and_time(ms: i64, now_ms: i64) -> Option<(bool, String)> {
    use crate::backend::person_zone::format;
    let today = format(ms, "%F")? == format(now_ms, "%F")?;
    Some((today, format(ms, if today { "%H:%M" } else { "%-d %b at %H:%M" })?))
}

/// The note for `items`, all of one agent's, stopped by a quit or a window close, the last at `at_ms`.
pub fn note_text(items: &[Work], at_ms: i64) -> String {
    let now = agentmux_common::time::now_ms();
    let at = day_and_time(at_ms, now)
        .map(|(today, t)| if today { format!(" at {t}") } else { format!(" on {t}") })
        .unwrap_or_default();
    let list: Vec<String> = items
        .iter()
        .map(|w| {
            let started = day_and_time(w.started_at_ms as i64, now)
                .filter(|_| w.started_at_ms > 0)
                .map(|(_, t)| format!(", started {t}"))
                .unwrap_or_default();
            if w.agentmux {
                format!("an AgentMux instance (`{}`{started})", w.label)
            } else {
                format!("`{}`{started}", w.label)
            }
        })
        .collect();
    let (when, who) = match items.iter().filter(|w| w.window_closed).count() {
        0 => ("When AgentMux quit", "it"),
        n if n == items.len() => ("When your window was closed", "AgentMux"),
        _ => ("When your window was closed or AgentMux quit", "AgentMux"),
    };
    format!(
        "[AgentMux] {when}{at}, {who} stopped what you had running in the background: {}. Start it again if you still need it.",
        list.join("; ")
    )
}

/// An agent registered in `block_id`: if a stop ended something of
/// its own, tell it once. Called under the handler lock, so the agent is
/// looked up, and told, from a task of its own.
pub fn on_registered(block_id: &str) {
    let Some(Some(state)) = STATE.get() else { return };
    if state.items.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
        return;
    }
    let block_id = block_id.to_string();
    tokio::spawn(async move {
        let Some(Some(state)) = STATE.get() else { return };
        let handler = crate::backend::reactive::get_global_handler();
        let Some(key) = handler
            .list_agents()
            .into_iter()
            .find(|r| r.block_id == block_id)
            .map(|r| r.uid.unwrap_or(r.agent_id))
        else {
            return;
        };
        let items: Vec<Work> = {
            let now = agentmux_common::time::now_ms();
            let all = state.items.lock().unwrap_or_else(|e| e.into_inner());
            // However long srv has run since it started.
            all.iter().filter(|w| w.key == key && now - w.stopped_at_ms < TELL_FOR.as_millis() as i64).cloned().collect()
        };
        if items.is_empty() || !state.telling.lock().unwrap_or_else(|e| e.into_inner()).insert(key.clone()) {
            return;
        }
        let items = with_unread(&block_id, &key, items);
        let at_ms = items.iter().map(|w| w.stopped_at_ms).max().unwrap_or_default();
        let text = note_text(&items, at_ms);
        use crate::backend::upgrade_notice::{deliver_with_retry, Undelivered, RETRIES, RETRY_GAP};
        let delivered = deliver_with_retry(
            || {
                let target = handler
                    .list_agents()
                    .into_iter()
                    .find(|r| r.block_id == block_id)
                    .map(|r| r.uid.unwrap_or(r.agent_id))
                    .ok_or_else(|| Undelivered::Gone("not registered any more".into()))?;
                handler.hold_system_note(&target, NOTE_KEY, &text).map_err(Undelivered::Retry)
            },
            RETRIES,
            RETRY_GAP,
        )
        .await;
        match delivered {
            Ok(()) => {
                // Held, not sent: a note never starts a turn, it goes with the agent's next message.
                tracing::info!(agent = %key, items = items.len(), "background work: the note on what was stopped is held for the agent's next message");
                {
                    let mut unread = TOLD_NOT_READ.lock().unwrap_or_else(|e| e.into_inner());
                    unread.retain(|(b, _)| *b != block_id);
                    unread.push((block_id.clone(), items.clone()));
                }
                drop_told(state, &items);
                forget(&state.dir, &items);
            }
            Err(e) => {
                tracing::info!(agent = %key, error = %e, "background work: note not delivered; the next registration tries again");
                state.telling.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
            }
        }
    });
}

#[cfg(test)]
#[path = "background_work_tests.rs"]
mod tests;

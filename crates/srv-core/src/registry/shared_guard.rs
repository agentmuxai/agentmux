// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Two AgentMux installs of different versions must not write the shared stores together.
//!
//! `~/.agentmux/shared/` is account-wide on purpose: the agents' definitions, history
//! (`agents/transcripts/filestore.db`), accounts and identities follow the person across installs
//! and channels. Each install is otherwise isolated, so a Store install and a portable one could
//! run side by side and both write those files, each with its own SQLite and schema.
//!
//! Two guards:
//! - **One writer version.** Each srv that uses the shared folder takes the next place in
//!   `locks/srv-writers/<n>.json` (its pid, start time, version and channel). A srv that finds a live
//!   srv of another version in an earlier place waits [`WAIT`] for it to exit (an upgrade restarts srv, and the old one may still be
//!   leaving), and then runs without the shared folder, as it does when there is none: its agents,
//!   accounts and history are this channel's own until it is restarted alone. It records an incident
//!   that says so. Same-version srvs share as before: one SQLite, one schema, WAL across processes.
//! - **A newer store than this build.** A store whose `user_version` is above this build's was
//!   refused already (`check_schema_compat`) and the srv fell back, with a line in the log only. It
//!   now records an incident too, so the person is told to update.
//!
//! A srv that registered later never makes an earlier one defer, so the earliest live srv of a version
//! keeps the folder for as long as it runs. The order is the order of registration, not process age:
//! a srv that started later but registered first is the owner.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::backend::storage::error::StoreError;

#[path = "shared_guard_follow.rs"]
mod follow;
#[path = "shared_guard_one.rs"]
mod one;

/// How long a srv waits for an earlier srv of another version to exit before it runs without the
/// shared folder.
const WAIT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(500);

/// Set when this srv runs without the shared folder (`registry::resolve_state_root` reads it).
static DEFERRED: AtomicBool = AtomicBool::new(false);

/// The owner and advice captured when this srv gave up the shared folder at boot.
static DEFERRED_OWNER: Mutex<Option<SharedFolderDeferred>> = Mutex::new(None);

/// Set when this srv asked the Headless that holds the shared folder to update to this srv's version.
static FOLLOW_ASKED: AtomicBool = AtomicBool::new(false);

/// Set once the person has been told this start that the shared files are newer than this build.
static TOLD_TOO_NEW: AtomicBool = AtomicBool::new(false);

/// Lets a test act as a srv that gave the shared folder up, on its own thread.
#[cfg(any(test, feature = "test-support"))]
thread_local! {
    pub static FORCE_DEFERRED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether this srv gave the shared folder up to an earlier srv of another version.
pub fn deferred() -> bool {
    #[cfg(any(test, feature = "test-support"))]
    if FORCE_DEFERRED.with(|f| f.get()) {
        return true;
    }
    DEFERRED.load(Ordering::Relaxed)
}

/// The folder the machine shares between channels, for the files srv keeps there itself (layouts, task
/// media), or `None` while this srv has given the folder up, as with the shared stores.
pub fn host_dir() -> Option<PathBuf> {
    if deferred() {
        return None;
    }
    agentmux_common::DataPaths::from_env().map(|p| p.shared_dir)
}

/// This channel's user-state folder, for the files srv keeps there itself (bookmarks, browser profiles, the
/// start page, custom harnesses), or `None` while this srv has given the folder up.
pub fn state_dir() -> Option<PathBuf> {
    if deferred() {
        return None;
    }
    agentmux_common::DataPaths::from_env().map(|p| p.state_dir)
}

/// Set by a Headless on the `migrate --prepare` it runs: that process's place in the shared folder is a Headless's. A
/// subcommand otherwise reads as a desktop, and a Headless starting beside a copy that was left running would refuse to
/// start for a desktop app that is not there.
pub const PREPARE_FOR_HEADLESS_ENV: &str = "AGENTMUX_PREPARE_FOR_HEADLESS";

/// Was this process started to prepare a Headless's data ([`PREPARE_FOR_HEADLESS_ENV`])?
pub(crate) fn prepares_for_headless() -> bool {
    std::env::var_os(PREPARE_FOR_HEADLESS_ENV).is_some()
}

pub(super) fn counts_as_headless(hostless: bool, prepares_for_headless: Option<&std::ffi::OsStr>) -> bool {
    hostless || prepares_for_headless.is_some()
}

/// A srv that uses the shared folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Writer {
    pub pid: u32,
    /// The process start time (seconds): a reused pid does not pass for the srv that wrote the file.
    pub started_s: u64,
    /// Linux: [`start_mark`] of the process. `None` elsewhere, and in files written before it was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_mark: Option<String>,
    pub version: String,
    pub channel: String,
    /// Started as a Headless server (no desktop window). Files written before this field existed read as a desktop.
    #[serde(default)]
    pub headless: bool,
}

impl Writer {
    fn this(sys: &sysinfo::System, version: &str) -> Writer {
        let pid = std::process::id();
        Writer {
            pid,
            started_s: crate::backend::transcript::framer::start_time(sys, pid).unwrap_or(0),
            start_mark: start_mark(pid),
            version: version.to_string(),
            channel: std::env::var("AGENTMUX_INSTANCE_CHANNEL").unwrap_or_default(),
            headless: counts_as_headless(agentmux_common::server_kind::server_kind().is_hostless(), std::env::var_os(PREPARE_FOR_HEADLESS_ENV).as_deref()),
        }
    }

    fn label(&self) -> String {
        if self.channel.is_empty() {
            format!("AgentMux {}", self.version)
        } else {
            format!("AgentMux {} ({})", self.version, self.channel)
        }
    }
}

/// How a start went.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Claim {
    /// This srv uses the shared folder.
    Owner,
    /// An earlier srv of another version has it; this one runs without.
    Deferred(Writer),
    /// A srv of the other kind (a Headless for a desktop, a desktop for a Headless) is running: one AgentMux per machine, so this
    /// one does not start (`one`). It is not registered.
    Refused(Writer),
}

/// A registered srv: its place in the order of registration, and who it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entry {
    pub seq: u64,
    pub writer: Writer,
}

/// Linux: this boot's id and the ticks since boot at which `pid` started. The start time in seconds is the boot time
/// plus those ticks, and Linux moves its boot time when the clock is set, so seconds alone can't say it is the same
/// process.
fn start_mark(pid: u32) -> Option<String> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The 22nd field. The name before it may hold spaces and parentheses, so count from its closing one.
    let ticks = stat.rsplit_once(')')?.1.split_whitespace().nth(19)?;
    Some(format!("{}:{ticks}", boot.trim()))
}

/// Whether the process now under `w`'s pid, started at `started_s` with `mark`, is the one that wrote `w`.
fn same_start(w: &Writer, started_s: u64, mark: Option<&str>) -> bool {
    match (w.start_mark.as_deref(), mark) {
        (Some(recorded), Some(now)) => recorded == now,
        _ => started_s.abs_diff(w.started_s) <= 1,
    }
}

/// Whether the srv that wrote `w` is still running. A zombie has exited: it stays in the process table until its parent
/// collects it, which in a container with no init process is never.
fn running(sys: &sysinfo::System, w: &Writer) -> bool {
    sys.process(sysinfo::Pid::from_u32(w.pid)).is_some_and(|p| {
        p.status() != sysinfo::ProcessStatus::Zombie
            && crate::backend::transcript::framer::is_srv(&p.name().to_string_lossy())
            && same_start(w, p.start_time(), start_mark(w.pid).as_deref())
    })
}

fn writers_dir(shared_root: &Path) -> PathBuf {
    shared_root.join("locks").join("srv-writers")
}

fn seq_of(path: &Path) -> Option<u64> {
    if path.extension()? != "json" {
        return None;
    }
    path.file_stem()?.to_str()?.parse().ok()
}

/// The registered srvs other than `me` that are still running, and the files of those whose process is gone.
fn scan_others(dir: &Path, me: u32, alive: &dyn Fn(&Writer) -> bool) -> (Vec<Entry>, Vec<PathBuf>) {
    let (mut live, mut dead) = (Vec::new(), Vec::new());
    let Ok(entries) = std::fs::read_dir(dir) else { return (live, dead) };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(seq) = seq_of(&path) else { continue };
        let Some(writer) = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Writer>(&b).ok()) else { continue };
        if writer.pid == me {
            continue;
        }
        if alive(&writer) {
            live.push(Entry { seq, writer });
        } else {
            dead.push(path);
        }
    }
    (live, dead)
}

/// The registered srvs other than `me` that are still running; a file whose process is gone is
/// removed.
fn live_others(dir: &Path, me: u32, alive: &dyn Fn(&Writer) -> bool) -> Vec<Entry> {
    let (live, dead) = scan_others(dir, me, alive);
    for path in dead {
        let _ = std::fs::remove_file(path);
    }
    live
}

/// The highest place taken, or 0.
fn highest(dir: &Path) -> std::io::Result<u64> {
    Ok(std::fs::read_dir(dir)?.flatten().filter_map(|e| seq_of(&e.path())).max().unwrap_or(0))
}

/// Link `aside` into place `start`, or the next free one: a hard link fails if another srv took that
/// number, so two srvs never share a place. Returns the place.
fn link_from(dir: &Path, aside: &Path, start: u64) -> std::io::Result<u64> {
    let mut seq = start;
    loop {
        match std::fs::hard_link(aside, dir.join(format!("{seq}.json"))) {
            Ok(()) => return Ok(seq),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => seq += 1,
            Err(e) => return Err(e),
        }
    }
}

/// Take the next place in the order, as a file `<seq>.json` that is whole from the moment it exists
/// (written aside and linked into place). A srv that picked its number, then stalled while others
/// registered, finds a higher place taken once it is linked: it gives its place back and takes a new
/// one, so a place never ranks a srv ahead of one that was already running when it was published.
fn register(dir: &Path, me: &Writer) -> std::io::Result<u64> {
    std::fs::create_dir_all(dir)?;
    let aside = dir.join(format!("{}.tmp", me.pid));
    std::fs::write(&aside, serde_json::to_vec(me).unwrap_or_default())?;
    let placed = settle(dir, &aside, highest(dir)? + 1);
    let _ = std::fs::remove_file(&aside);
    placed
}

/// [`link_from`] `start`, repeated while a higher place than the one got is already taken.
fn settle(dir: &Path, aside: &Path, start: u64) -> std::io::Result<u64> {
    let mut seq = link_from(dir, aside, start)?;
    for _ in 0..8 {
        if highest(dir)? <= seq {
            break;
        }
        let _ = std::fs::remove_file(dir.join(format!("{seq}.json")));
        seq = link_from(dir, aside, highest(dir)? + 1)?;
    }
    Ok(seq)
}

/// The srv of another version that registered before `my_seq`, if any: the one `me` gives the
/// folder to.
fn blocker(my_seq: u64, me: &Writer, others: &[Entry]) -> Option<Writer> {
    others.iter().filter(|o| o.writer.version != me.version && o.seq < my_seq).min_by_key(|o| o.seq).map(|o| o.writer.clone())
}

/// Register `me` in `dir`, then wait up to `wait` for an earlier-registered srv of another version
/// to exit. A srv that gives the folder up removes its file.
pub(crate) fn claim_in(dir: &Path, me: &Writer, alive: &dyn Fn(&Writer) -> bool, wait: Duration, poll: Duration) -> Claim {
    claim_in_with(dir, me, alive, wait, poll, &mut |_| None)
}

/// A longer wait that `on_blocked` asks for: what it started should make the owner leave within `wait`. `failed` is asked at every
/// look and says that what it started has ended without the owner leaving, so the longer wait is dropped.
pub(crate) struct Extension {
    pub wait: Duration,
    pub failed: Box<dyn FnMut() -> bool>,
}

/// [`claim_in`], and `on_blocked` is told once about the srv that holds the folder, when there is one. It answers a longer wait
/// when it has started something that makes that srv leave (an update), and the wait is the longer of the two while that goes on.
pub(crate) fn claim_in_with(
    dir: &Path,
    me: &Writer,
    alive: &dyn Fn(&Writer) -> bool,
    wait: Duration,
    poll: Duration,
    on_blocked: &mut dyn FnMut(&Writer) -> Option<Extension>,
) -> Claim {
    let seq = match register(dir, me) {
        Ok(seq) => seq,
        Err(e) => {
            tracing::warn!(error = %e, dir = %dir.display(), "shared guard: couldn't register this srv; the shared folder is used unguarded");
            return Claim::Owner;
        }
    };
    let (plain, started, mut wait, mut told, mut extension) = (wait, Instant::now(), wait, false, None::<Extension>);
    loop {
        match blocker(seq, me, &live_others(dir, me.pid, alive)) {
            None => return Claim::Owner,
            Some(b) => {
                if !std::mem::replace(&mut told, true) {
                    extension = on_blocked(&b);
                    wait = wait.max(extension.as_ref().map_or(Duration::ZERO, |e| e.wait));
                }
                // What was started has ended and the owner is still here: nothing more is coming, so the plain wait is all there is.
                if extension.as_mut().is_some_and(|e| (e.failed)()) {
                    extension = None;
                    wait = plain;
                }
                if started.elapsed() >= wait {
                    let _ = std::fs::remove_file(dir.join(format!("{seq}.json")));
                    return Claim::Deferred(b);
                }
                std::thread::sleep(poll);
            }
        }
    }
}

/// What the person is told to do about the srv that holds the folder.
fn deferred_advice(me: &Writer, owner: &Writer, asked: bool) -> String {
    if asked {
        return format!("It is being updated to {}: restart this one when that has finished.", me.version);
    }
    if owner.headless && follow::older(&me.version, &owner.version) {
        return format!("Update {} to {}, or close {}, then restart this one.", me.label(), owner.version, owner.label());
    }
    if owner.headless {
        return "Run `agentmux update` for it, or close it, then restart this one.".to_string();
    }
    format!("Update {} to {}, or close it, then restart this one.", owner.label(), me.version)
}

/// The words the person is told when this srv gives the folder up. `asked`: this srv asked the owner to update to its version.
pub(crate) fn deferred_incident(me: &Writer, owner: &Writer, asked: bool) -> agentmux_common::incidents::Incident {
    let mut i = agentmux_common::incidents::Incident::new(
        "shared_stores_in_use",
        format!(
            "{} is using your shared agents, accounts and history, so {} started without them. {}",
            owner.label(),
            me.label(),
            deferred_advice(me, owner, asked)
        ),
        "srv",
    );
    i.cause = Some("Two AgentMux installs of different versions must not write the same files at the same time.".to_string());
    i.did = vec!["This AgentMux left your shared files alone.".to_string()];
    i.lost = vec!["Until it is restarted alone, it shows only its own channel's agents and history, and saves no account or sign-in.".to_string()];
    i
}

/// The words the person is told when the shared files are newer than this build.
pub(crate) fn too_new_incident(db: &str, found: i64, expected: i64, me: &Writer) -> agentmux_common::incidents::Incident {
    let mut i = agentmux_common::incidents::Incident::new(
        "shared_store_newer",
        format!("{} is older than your data ({db} is at version {found}; this one reads up to {expected}). Update AgentMux to use it.", me.label()),
        "srv",
    );
    i.cause = Some("A newer AgentMux changed your shared files.".to_string());
    i.did = vec![format!("This AgentMux did not open {db}, so it did not change it.")];
    i.lost = vec!["Until it is updated, it shows only its own channel's agents, accounts and history.".to_string()];
    i
}

/// The words the person is told when a shared database did not open for any other reason.
pub(crate) fn unavailable_incident(db: &str, why: &str, version: &str) -> agentmux_common::incidents::Incident {
    let mut i = agentmux_common::incidents::Incident::new(
        "shared_store_unavailable",
        format!("AgentMux {version} could not open {db}, so it started without it. Restart AgentMux to try again."),
        "srv",
    );
    i.cause = Some(why.to_string());
    i.did = vec![
        "It tried more than once, then went on without that file.".to_string(),
        "While it stands in, accounts and credentials are not saved.".to_string(),
    ];
    i.lost = vec!["Until a restart opens it, what that file holds is not shown.".to_string()];
    i
}

/// A shared database this start gave up on: the person is told, whatever the cause.
pub fn note_gave_up(db: &str, e: &StoreError) {
    match e {
        StoreError::SchemaTooNew { .. } => note_open_failure(e),
        _ => note_unavailable(db, &e.to_string()),
    }
}

/// [`note_gave_up`] for a cause the store never saw, such as its folder not being made.
pub fn note_unavailable(db: &str, why: &str) {
    record(&unavailable_incident(db, why, env!("CARGO_PKG_VERSION")));
}

fn record(incident: &agentmux_common::incidents::Incident) {
    tracing::warn!(target: "incidents", kind = %incident.kind, what = %incident.what, "incident recorded");
    let Some(paths) = agentmux_common::DataPaths::from_env() else { return };
    let path = paths.data_dir.join(agentmux_common::incidents::FILE_NAME);
    if let Err(e) = agentmux_common::incidents::append(&path, incident) {
        tracing::warn!(error = %e, "shared guard: couldn't write the incident");
    }
}

/// A shared store that did not open: when it is because the files are newer than this build, say so.
pub fn note_open_failure(e: &StoreError) {
    if let StoreError::SchemaTooNew { db, found, expected } = e {
        // Up to three stores fail the same way in one start; one notice says it.
        if TOLD_TOO_NEW.swap(true, Ordering::Relaxed) {
            return;
        }
        let sys = crate::backend::transcript::framer::scan_processes();
        record(&too_new_incident(db, *found, *expected, &Writer::this(&sys, env!("CARGO_PKG_VERSION"))));
    }
}

/// The same srvs, as their records.
fn writers_beside(version: &str) -> Vec<Writer> {
    let Some(root) = crate::registry::resolve_state_root() else { return Vec::new() };
    let sys = crate::backend::transcript::framer::scan_processes();
    let alive = |w: &Writer| {
        running(&sys, w)
    };
    writers_in(&writers_dir(&root), std::process::id(), version, &alive)
}

/// The other srvs using the shared folder now, whatever their version: each one's pid, the channel it said (empty when it
/// said none; `None` when nothing says which it is) and its label. A srv that gave the folder up to another one says
/// only that.
pub fn others_running_on() -> Vec<(u32, Option<String>, String)> {
    if deferred() {
        let pid = facts().and_then(|f| f.deferred).map_or(0, |d| d.pid);
        return vec![(pid, None, "another version of AgentMux".to_string())];
    }
    writers_beside("").iter().map(|w| (w.pid, Some(w.channel.clone()), w.label())).collect()
}

fn writers_in(dir: &Path, me: u32, version: &str, alive: &dyn Fn(&Writer) -> bool) -> Vec<Writer> {
    live_others(dir, me, alive).into_iter().filter(|e| e.writer.version != version).map(|e| e.writer).collect()
}

fn labels_of(writers: &[Writer]) -> Vec<String> {
    let mut labels: Vec<String> = writers.iter().map(Writer::label).collect();
    labels.sort();
    labels.dedup();
    labels
}

fn others_in(dir: &Path, me: u32, version: &str, alive: &dyn Fn(&Writer) -> bool) -> Vec<String> {
    labels_of(&writers_in(dir, me, version, alive))
}

/// Why an upgrade (or a rollback) to `version` is refused now: another AgentMux, of another version, is using the shared folder.
pub fn beside_refusal(version: &str) -> Option<String> {
    let writers = writers_beside(version);
    let text = refusal_text(&labels_of(&writers), version)?;
    Some(match desktop_hint(&writers, version, env!("CARGO_PKG_VERSION")) {
        Some(hint) => format!("{text} ({hint})"),
        None => text,
    })
}

/// What to say about a desktop beside, if there is one, for a move from `mine` to `version`. A desktop that starts later brings a
/// Headless that is behind it up to its own version (`follow`), so "update the desktop first" is only right for an upgrade, and only
/// for a desktop that is behind `version`. Going back is the other way round: a desktop on a newer version would bring the Headless
/// forward again, so both must be on `version`. A desktop already ahead of `version` has nothing to update.
fn desktop_hint(writers: &[Writer], version: &str, mine: &str) -> Option<String> {
    let desktops: Vec<&Writer> = writers.iter().filter(|w| !w.headless).collect();
    if desktops.is_empty() {
        return None;
    }
    if follow::older(version, mine) {
        return Some(format!(
            "going back to {version} needs every AgentMux on {version}: a desktop on a newer version brings AgentMux Headless forward again when it starts, so close the desktop, or take it back to {version} too"
        ));
    }
    if let Some(ahead) = desktops.iter().find(|w| follow::older(version, &w.version)) {
        return Some(format!(
            "the desktop is on {}, which is newer than {version}, so updating it changes nothing: close it first",
            ahead.version
        ));
    }
    Some("a desktop that is updated first brings AgentMux Headless to its version when it starts".to_string())
}

/// [`beside_refusal`], as it was a few seconds ago when it was asked just then: the status is read every second while an upgrade is
/// followed, and each look reads the process table.
pub fn beside_refusal_recent(version: &str) -> Option<String> {
    static RECENT: Mutex<Option<std::collections::HashMap<String, (Instant, Option<String>)>>> = Mutex::new(None);
    let mut recent = RECENT.lock().unwrap_or_else(|e| e.into_inner());
    let map = recent.get_or_insert_with(Default::default);
    if let Some((_, answer)) = map.get(version).filter(|(at, _)| at.elapsed() < Duration::from_secs(5)) {
        return answer.clone();
    }
    let answer = beside_refusal(version);
    map.insert(version.to_string(), (Instant::now(), answer.clone()));
    answer
}

fn refusal_text(others: &[String], version: &str) -> Option<String> {
    if others.is_empty() {
        return None;
    }
    Some(format!(
        "{} is using the shared folder (your agents, accounts and history), so AgentMux Headless {version} would not start beside it: update it to {version} too, or close it, then try again",
        others.join(" and ")
    ))
}

/// Claim the shared folder for this srv, or give it up to an earlier srv of another version.
/// Before any shared store is opened. A srv with no shared folder (a bare run) has nothing to claim.
pub fn claim_at_boot(version: &str) {
    let Some((me, claim)) = claim_this_process(version, true) else { return };
    match claim {
        Claim::Owner => tracing::info!(version, "shared guard: this srv uses the shared folder"),
        Claim::Refused(owner) => {
            tracing::error!(owner_pid = owner.pid, owner_headless = owner.headless, "shared guard: a srv of the other kind is running; not starting");
            let code = one::refuse(&me, &owner, crate::registry::resolve_state_root().as_deref());
            // A Headless is supervised by a service that starts it again after any exit but 0, and this refusal does not clear until
            // the desktop is closed. The desktop's launcher reads the code.
            std::process::exit(if me.headless { 0 } else { code });
        }
        Claim::Deferred(owner) => {
            record(&deferred_incident(&me, &owner, FOLLOW_ASKED.load(Ordering::Relaxed)));
            // Without the shared folder this srv cannot prepare its own data either, so it must not
            // start on data that needs it: it would run on files no migration has touched.
            if let Some(reason) = agentmux_common::DataPaths::from_env().and_then(|p| crate::migrations::data_needs_preparing(&p.data_dir, version)) {
                tracing::error!(%reason, "shared guard: this srv's data needs preparing and the shared folder is held by another version; not starting");
                std::process::exit(refuse_beside(&owner, &reason));
            }
            let deferred_owner = deferred_of(&me, &owner, FOLLOW_ASKED.load(Ordering::Relaxed));
            *DEFERRED_OWNER.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(deferred_owner);
            DEFERRED.store(true, Ordering::Relaxed);
            tracing::warn!(owner_pid = owner.pid, owner_version = %owner.version, "shared guard: another version holds the shared folder; running without it");
        }
    }
}

/// For `agentmux run`, which starts an AgentMux Headless: the label of the desktop srv that runs on this computer and uses the
/// shared folder `shared_root`, when there is one. Nothing is registered or removed. One AgentMux per computer, so a Headless that
/// finds one does not start (`one`).
pub fn desktop_beside_headless(shared_root: &Path) -> Option<String> {
    if std::env::var_os(one::ALLOW_ENV).is_some() {
        return None;
    }
    let sys = crate::backend::transcript::framer::scan_processes();
    let me = Writer { headless: true, ..Writer::this(&sys, env!("CARGO_PKG_VERSION")) };
    let alive = |w: &Writer| {
        running(&sys, w)
    };
    one::other_kind(&writers_dir(shared_root), &me, &alive).map(|owner| owner.label())
}

/// Give up this process's place among the writers of the shared folder; how many places went. Only for a process that is
/// about to end at once (a shutdown that did not finish in time): while it can still write, it keeps its place, because the
/// place is what keeps a srv of another version from writing the same stores. It does not log: a caller that cannot afford to
/// block on the log does that apart.
pub fn release_this_process() -> usize {
    let Some(root) = crate::registry::resolve_state_root() else { return 0 };
    release_in(&writers_dir(&root), std::process::id())
}

/// Remove the places in `dir` that process `pid` holds; how many were removed.
pub(crate) fn release_in(dir: &Path, pid: u32) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    let mut released = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if seq_of(&path).is_none() {
            continue;
        }
        let mine = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Writer>(&b).ok()).is_some_and(|w| w.pid == pid);
        if mine && std::fs::remove_file(&path).is_ok() {
            released += 1;
        }
    }
    released
}

/// Registers this process with the writers of the shared folder; `None` when there is no shared folder.
/// `ask_update`: a Headless install that is behind is asked to update (a srv does; `migrate` leaves that to the srv that starts next).
fn claim_this_process(version: &str, ask_update: bool) -> Option<(Writer, Claim)> {
    let root = crate::registry::resolve_state_root()?;
    let sys = crate::backend::transcript::framer::scan_processes();
    let me = Writer::this(&sys, version);
    let alive = |w: &Writer| {
        let sys = crate::backend::transcript::framer::scan_processes();
        running(&sys, w)
    };
    // A Headless install that is behind this srv is brought to this version, so the two share the folder.
    let mut ask = |owner: &Writer| match follow::decide(&root, owner, &me.version) {
        follow::Follow::Update(target) if ask_update => {
            let mut child = follow::start(&target, &me.version)?;
            FOLLOW_ASKED.store(true, Ordering::Relaxed);
            // The supervisor gives a srv 30 seconds to say it is ready and kills it at the end of that. A start that is slow on
            // purpose says so, as a migration does, and is given longer.
            eprintln!("{}", agentmux_common::srv_stderr::migrating_line("waiting-for-headless-update", &owner.version));
            Some(Extension {
                wait: follow::UPDATE_WAIT,
                // The update installs the latest release only: a desktop that is not on it cannot bring the Headless to its own
                // version, and the update ends at once. Then the person is told what to do, not that an update is on its way.
                failed: Box::new(move || {
                    let ended = child.try_wait().map(|s| s.is_some()).unwrap_or(true);
                    if ended {
                        FOLLOW_ASKED.store(false, Ordering::Relaxed);
                    }
                    ended
                }),
            })
        }
        _ => {
            eprintln!("{}", agentmux_common::srv_stderr::migrating_line("waiting-for-another-version", &owner.version));
            None
        }
    };
    // One AgentMux per machine: before this srv takes a place, a srv of the other kind that is running refuses it. Only a srv that
    // starts as itself: `migrate` is a subcommand, not a server of either kind, so it asks nothing here
    // (the Headless's `agentmux run` asks before it prepares, `desktop_beside_headless`, and the srv asks again when it starts).
    if ask_update && std::env::var_os(one::ALLOW_ENV).is_none() {
        if let Some(owner) = one::other_kind(&writers_dir(&root), &me, &alive) {
            return Some((me, Claim::Refused(owner)));
        }
    }
    let claim = claim_in_with(&writers_dir(&root), &me, &alive, WAIT, POLL, &mut ask);
    Some((me, claim))
}

/// `migrate` (applying, or `--prepare`) changes the shared stores, so it takes the same claim a srv does.
/// Returns the exit code when it must not run. It records no notice: the srv the launcher starts next
/// claims on its own and tells the person about the same conflict.
pub(crate) fn claim_for_migrate(data_dir: &Path) -> Option<i32> {
    let version = env!("CARGO_PKG_VERSION");
    let (_, claim) = claim_this_process(version, false)?;
    match claim {
        Claim::Owner | Claim::Refused(_) => None,
        Claim::Deferred(owner) => Some(migrate_exit_code(&owner, crate::migrations::data_needs_preparing(data_dir, version))),
    }
}

/// `SHARED_FOLDER_HELD_EXIT` when another version holds the shared folder and this data needs preparing, `0` (nothing to do)
/// when it holds it and the data is ready.
fn migrate_exit_code(owner: &Writer, needs_preparing: Option<String>) -> i32 {
    let Some(reason) = needs_preparing else { return 0 };
    refuse_beside(owner, &reason)
}

/// Say why this srv does not start (to the person, and as a line the supervisor reads) and return the exit code
/// that tells a supervisor the refusal will not clear by itself.
fn refuse_beside(owner: &Writer, reason: &str) -> i32 {
    eprintln!("agentmux-srv: {} is using the shared folder and this data needs preparing ({reason}). Close it and start this one again.", owner.label());
    eprintln!("{}", agentmux_common::srv_stderr::shared_folder_held_line(&owner.label(), reason));
    agentmux_common::srv_stderr::SHARED_FOLDER_HELD_EXIT
}

/// One srv that uses the shared folder, as the version panel names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SharedFolderUser {
    pub version: String,
    /// The install channel (`stable`, a dev build's own); empty when the srv did not say.
    pub channel: String,
    /// A Headless server, as against the desktop's own srv.
    pub headless: bool,
}

/// The earlier srv that holds the shared folder while this one runs without it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SharedFolderDeferred {
    /// What the holding srv calls itself: `AgentMux <version> (<channel>)`.
    pub label: String,
    /// The holding srv's process id.
    pub pid: u32,
    pub version: String,
    /// The install channel (`stable`, a dev build's own); empty when the srv did not say.
    pub channel: String,
    /// A Headless server, as against the desktop's own srv.
    pub headless: bool,
    /// What the person can do about it.
    pub advice: String,
}

impl SharedFolderDeferred {
    /// The one line a status bar or tool answer shows.
    pub fn line(&self) -> String {
        format!("running without your accounts: {} (pid {}) holds the shared folder. {}", self.label, self.pid, self.advice)
    }
}

/// Who uses the account-wide shared folder (agents, accounts, history) besides this srv.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SharedFolderFacts {
    /// This srv.
    pub own: SharedFolderUser,
    /// Whether this srv uses the shared folder; `false` when it gave the folder up to an earlier srv of another version.
    pub shared: bool,
    /// The other live srvs that use it, by the order they registered.
    pub others: Vec<SharedFolderUser>,
    /// A desktop and a Headless server both use the folder (this srv and one other, or two others).
    pub desktop_and_headless: bool,
    /// The earlier srv that holds the shared folder while this one runs without it; `null` when this srv uses it.
    pub deferred: Option<SharedFolderDeferred>,
}

fn user_of(w: &Writer) -> SharedFolderUser {
    SharedFolderUser { version: w.version.clone(), channel: w.channel.clone(), headless: w.headless }
}

fn deferred_of(me: &Writer, owner: &Writer, asked: bool) -> SharedFolderDeferred {
    SharedFolderDeferred {
        label: owner.label(),
        pid: owner.pid,
        version: owner.version.clone(),
        channel: owner.channel.clone(),
        headless: owner.headless,
        advice: deferred_advice(me, owner, asked),
    }
}

/// The line a deferred srv shows on Presence/Identity answers, or `None` when this srv uses the shared folder.
pub fn deferred_line() -> Option<String> {
    if !deferred() {
        return None;
    }
    facts()?.deferred.map(|d| d.line())
}

/// Who uses the shared folder now, for the version panel, whether or not this srv still uses it. `None` when there is no shared folder (a bare run).
pub fn facts() -> Option<SharedFolderFacts> {
    // Also while this srv gave the folder up: that is when the panel most needs to say who has it.
    let root = crate::registry::state_root_ignoring_deferral()?;
    let sys = crate::backend::transcript::framer::scan_processes();
    let me = Writer::this(&sys, env!("CARGO_PKG_VERSION"));
    let alive = |w: &Writer| {
        running(&sys, w)
    };
    let boot_owner = DEFERRED_OWNER.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    let facts = facts_in(&writers_dir(&root), &me, !deferred(), &alive);
    Some(with_boot_deferred_owner(facts, boot_owner))
}

fn facts_in(dir: &Path, me: &Writer, shared: bool, alive: &dyn Fn(&Writer) -> bool) -> SharedFolderFacts {
    // Looks only: a read of the facts does not clean up the files of srvs that are gone.
    let (mut entries, _gone) = scan_others(dir, me.pid, alive);
    entries.sort_by_key(|e| e.seq);
    let others: Vec<SharedFolderUser> = entries.iter().map(|e| user_of(&e.writer)).collect();
    let own = user_of(me);
    let all = others.iter().chain(shared.then_some(&own));
    let desktop_and_headless = all.clone().any(|u| u.headless) && all.clone().any(|u| !u.headless);
    let deferred = if shared {
        None
    } else {
        entries.first().map(|e| deferred_of(me, &e.writer, FOLLOW_ASKED.load(Ordering::Relaxed)))
    };
    SharedFolderFacts { own, shared, others, desktop_and_headless, deferred }
}

fn with_boot_deferred_owner(mut facts: SharedFolderFacts, boot_owner: Option<SharedFolderDeferred>) -> SharedFolderFacts {
    if facts.shared || facts.deferred.is_some() {
        return facts;
    }
    facts.deferred = boot_owner;
    facts
}

#[cfg(test)]
#[path = "shared_guard_tests.rs"]
mod tests;

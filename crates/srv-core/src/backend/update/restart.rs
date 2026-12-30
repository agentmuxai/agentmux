// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! "Upgrade & restart", srv's half
//! (`docs/specs/SPEC_UPGRADE_FOR_USERS_AND_AGENTS_2026_10_15.md` §4.1, §8.2,
//! phase 3b).
//!
//! Once a release is staged (`update::download`), a restart that is decided (the user's click or own turn, or
//! an approved request whose in-app countdown ran out with no veto) waits for
//! every agent to finish its turn (for as long as that takes, with who is
//! waited for read again every pass; "Now" skips the wait, and Cancel stops
//! it), then srv asks the launcher to restart into the new
//! version with an `AGENTMUXSRV-UPGRADE ... confirmed:1` line on its stderr. The launcher
//! checks the folder and the release's digest again and, the restart being decided, restarts
//! without asking again (`crates/launcher/src/upgrade_restart.rs`); `restarting` can't be
//! cancelled from here. If nothing has happened three
//! minutes later (the launcher refused the file, or an AgentMux that can't restart itself, or a
//! prompt it still had to show was declined), the
//! status goes back to ready and says so: when and why the restart wasn't
//! confirmed (`not_confirmed_at`, `not_confirmed`), and the agents that asked
//! are told. The launcher says why in its answer file and its own log.
//!
//! What the wait is for, and nothing else: an agent whose process is alive
//! and which is in the middle of a turn ([`busy_controllers`]). A turn held
//! up by a request that is being retried is still a turn, and the status says
//! so, since such a wait can be long. What agents left running in the
//! background is not waited for: it is listed, and the restart stops it.
//! Editor files with unsaved edits are waited for the same way
//! ([`unsaved_files`]): the person saves them, or says to go on without.
//! So is a locked keyring (Linux): a new AgentMux can't open what this one has already read. A restart nobody pressed is
//! refused while it is locked ([`KEYRING_LOCKED`]); a person's press waits for the unlock, or for their word to go on.
//! With nothing to wait for the state is `restarting` at once: `waiting`
//! always names what it waits for.
//!
//! A Headless install has no launcher to ask: once the agents are out of their turns, this server writes the plan, starts the
//! helper that carries the upgrade on and ends itself (`update::handover`, `hand_over_headless` below).
//!
//! Every change of state happens under [`RUN`], checked against the run it
//! belongs to, so a Cancel can never be overtaken by a run it stopped.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use agentmux_common::srv_stderr::{UpgradeTarget, INSTALL_RESULT_FILE, UPGRADE_DECLINED_FILE};

use crate::backend::blockcontroller::{BlockControllerRuntimeStatus, STATUS_DONE};
use crate::backend::update::check::{self, AppUpdateStatus, DownloadStatus, WaitingOn};
use crate::backend::update::{restart_acp, terminal_work, unsaved_files};

pub(super) const POLL: Duration = Duration::from_secs(2);
/// How long the launcher has to quit and restart (or, for a prompt it still has to show, to ask the user). Longer
/// than the launcher counts a Yes (`ANSWER_WITHIN`, 150 s in `crates/launcher/src/upgrade_restart.rs`), so once
/// this says the restart didn't happen, no open prompt can still start one.
const RESTART_GRACE: Duration = Duration::from_secs(3 * 60);

/// `why` of the wait on a locked keyring.
pub(super) const KEYRING_WHY: &str = "keyring_locked";

/// What a restart nobody pressed is refused with while the keyring is locked. An agent reads it too: it says who can unlock.
pub const KEYRING_LOCKED: &str = "the keyring is locked, so AgentMux would come back unable to open its sign-ins and keys; unlock the keyring first (Unlock in the Vault, which only the person at this computer can do)";

/// The current run, bumped by every start and cancel. Held across each
/// change of state, so a run that was cancelled changes nothing.
static RUN: Mutex<u64> = Mutex::new(0);

pub(super) fn run_lock() -> std::sync::MutexGuard<'static, u64> {
    RUN.lock().unwrap_or_else(|e| e.into_inner())
}

/// Do `f` only if `run` is still the current run.
pub(super) fn if_current(run: u64, f: impl FnOnce()) -> bool {
    let current = run_lock();
    if *current != run {
        return false;
    }
    f();
    true
}

/// While the restart waits or is asked for, `stopping` ([`stopping_now`]) is
/// listed with it. Gathered by the caller, outside [`RUN`]: it scans every
/// agent's and terminal's processes. The launcher's copy on disk holds command
/// lines, so it is written only as the launcher is asked ([`run`]) and removed
/// by every other state.
fn set(d: &DownloadStatus, state: &str, waiting_on: Vec<WaitingOn>, error: Option<String>, stopping: Vec<String>) {
    let stopping = if matches!(state, "waiting" | "restarting") { stopping } else { Vec::new() };
    if state != "restarting" {
        crate::backend::background_work::write_for_launcher(&[]);
    }
    check::set_download(Some(with_wait(d, state, waiting_on, error, stopping)));
}

/// `d` in `state`. Only `waiting` says who is waited for, and it always names someone: a wait for nobody is not a
/// wait, so it is said as `restarting`, which is what comes next.
fn with_wait(d: &DownloadStatus, state: &str, waiting_on: Vec<WaitingOn>, error: Option<String>, stopping: Vec<String>) -> DownloadStatus {
    let waiting_on = if state == "waiting" { waiting_on } else { Vec::new() };
    let state = if state == "waiting" && waiting_on.is_empty() { "restarting" } else { state };
    // A new wait, restart or ready state is not the last attempt's "not confirmed": it goes with it.
    DownloadStatus {
        state: state.to_string(),
        waiting_for: waiting_on.len() as u32,
        waiting_on,
        error,
        stopping,
        not_confirmed_at: None,
        not_confirmed: None,
        // A person cancelling the restart, or a restart that stays unconfirmed, is a
        // lasting failure for unattended apply: require a fresh staged download before
        // the Headless timer can try again.
        ready_at: (state != "ready").then_some(d.ready_at).flatten(),
        ..d.clone()
    }
}

/// The reason word a restart that nothing answered carries (no launcher answer in time).
const UNANSWERED: &str = "unanswered";

/// What happened, in words, for `why` (a `not_confirmed` word).
fn why_words(why: &str) -> &'static str {
    match why {
        "no" => "the user answered No",
        "timed_out" => "nobody answered the prompt before it closed itself",
        "too_late" => "an answer came after the prompt had lapsed",
        UNANSWERED => "the launcher didn't restart AgentMux in time (it may have refused the file, or this AgentMux can't restart itself)",
        _ => "the restart was declined",
    }
}

/// `ms` (Unix) as "16:33 UTC".
fn clock(ms: u64) -> String {
    chrono::DateTime::from_timestamp_millis(ms as i64).map_or_else(|| "an unknown time".into(), |t| t.format("%H:%M UTC").to_string())
}

/// What the version panel and the status say after a restart that was not confirmed.
fn not_confirmed_line(why: &str, at_ms: u64) -> String {
    format!(
        "The restart didn't go ahead at {}: {}. The release is downloaded; start the upgrade again from the version panel.",
        clock(at_ms),
        why_words(why)
    )
}

/// What an agent that asked for the upgrade is told.
fn not_confirmed_note(version: &str, why: &str, at_ms: u64) -> String {
    format!(
        "[AgentMux] The upgrade to {version} did not happen: the restart didn't go ahead at {}: {}. The release is downloaded and waiting. Ask again if it's still wanted.",
        clock(at_ms),
        why_words(why)
    )
}

/// The restart the launcher was asked for did not happen: back to `ready`, with why and when, and the agents that
/// asked told. Only if `run` is still the current run.
fn not_confirmed(run: u64, d: &DownloadStatus, why: &str, askers: &[String]) {
    let at = agentmux_common::time::now_ms_u64();
    let line = not_confirmed_line(why, at);
    let marked = if_current(run, || {
        crate::backend::background_work::write_for_launcher(&[]);
        check::set_download(Some(DownloadStatus {
            not_confirmed_at: Some(at),
            not_confirmed: Some(why.to_string()),
            ..with_wait(d, "ready", Vec::new(), Some(line.clone()), Vec::new())
        }));
    });
    if !marked {
        return;
    }
    tracing::info!(version = %d.version, why, "upgrade: the restart wasn't confirmed");
    let note = not_confirmed_note(&d.version, why, at);
    for block_id in askers {
        crate::backend::upgrade_request::tell(block_id, &note);
    }
}

/// What the restart stops, a line each: what agents left running, then what runs in terminal panes.
pub async fn stopping_now() -> Vec<String> {
    let all = || {
        let mut lines = stopping();
        lines.extend(terminal_work::lines(agentmux_common::time::now_ms_u64()));
        lines
    };
    tokio::task::spawn_blocking(all).await.unwrap_or_default()
}

/// The part of [`stopping_now`] that an agent is told: a person's own command lines stay with the person.
pub async fn stopping_of_agents_now() -> Vec<String> {
    tokio::task::spawn_blocking(stopping).await.unwrap_or_default()
}

/// `status` as an agent is answered it: where it lists what a restart stops, only what agents left running.
pub async fn for_an_agent(mut status: AppUpdateStatus) -> AppUpdateStatus {
    if let Some(d) = status.download.as_mut().filter(|d| !d.stopping.is_empty()) {
        d.stopping = stopping_of_agents_now().await;
    }
    status
}

/// What agents left running now, a line each.
pub(crate) fn stopping() -> Vec<String> {
    let now = agentmux_common::time::now_ms_u64();
    crate::backend::background_work::running().iter().map(|w| crate::backend::background_work::describe(w, now)).collect()
}

/// A pane's controller, as the wait reads it.
#[derive(Debug, Clone, Default)]
struct Seen {
    block: String,
    kind: String,
    status: BlockControllerRuntimeStatus,
    /// The agent's name; empty for a pane that has none.
    agent: String,
    /// When its turn started, for a controller that says (`TurnActivityTracker::pass_started_ms`).
    pass: Option<i64>,
    /// Its CLI is trying a request to the model again now: `Some(None)` when the request got no answer (the
    /// network), `Some(Some(status))` when the API answered with that HTTP status.
    retry: Option<Option<u16>>,
}

/// One agent the restart waits for: what a window is told, and its line for the log (block id, kind, process state).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Busy {
    on: WaitingOn,
    log: String,
    /// The controller's block, and whether it speaks ACP (a turn that cannot be asked to pause: `update::restart_acp`).
    block: String,
    acp: bool,
    pass: Option<i64>,
}

/// The controllers in the middle of a turn.
///
/// A controller whose process has ended can't be in a turn: a `turn_active` left behind by an agent that stopped
/// or errored mid-turn is not counted, or the restart would wait for something that will never finish. An agent
/// whose request is being retried is still in its turn and is waited for; it says why, since the retries of a
/// request that gets no answer can go on for minutes.
fn busy_controllers(controllers: &[Seen]) -> Vec<Busy> {
    controllers
        .iter()
        .filter(|c| c.status.turn_active && c.status.shellprocstatus != STATUS_DONE)
        .map(|c| {
            let acp = c.kind == crate::backend::blockcontroller::BLOCK_CONTROLLER_ACP;
            let (why, held_up) = match c.retry {
                None if acp => ("acp_turn", ", cannot be asked to pause"),
                None => ("turn", ""),
                Some(None) => ("network_retry", ", retrying after no answer from the API"),
                Some(Some(_)) => ("api_retry", ", retrying after an API error"),
            };
            Busy {
                on: WaitingOn { agent: c.agent.clone(), why: why.to_string(), cancel_in_s: None, files: None },
                log: format!("{} ({}, {}{held_up})", c.block, c.kind, c.status.shellprocstatus),
                block: c.block.clone(),
                acp,
                pass: c.pass,
            }
        })
        .collect()
}

/// Agents in the middle of a turn, read now each time it is asked and never kept.
fn busy_now() -> Vec<Busy> {
    let names: std::collections::HashMap<String, String> =
        crate::backend::reactive::get_global_handler().list_agents().into_iter().map(|a| (a.block_id, a.agent_id)).collect();
    let seen: Vec<Seen> = crate::backend::blockcontroller::get_all_controllers()
        .iter()
        .map(|(block, c)| Seen {
            block: block.clone(),
            kind: c.controller_type().to_string(),
            status: c.get_runtime_status(),
            agent: names.get(block).cloned().unwrap_or_default(),
            retry: crate::backend::agent_api_retry::current_api_retry(block).retry.map(|r| r.error_status),
            pass: c.turn_tracker().and_then(|t| t.pass_started_ms()),
        })
        .collect();
    busy_controllers(&seen)
}

/// What a restart goes ahead without waiting for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Skip {
    pub agents: bool,
    pub unsaved: bool,
    /// Commands in terminals are asked about only for a person's own press of Upgrade & restart.
    pub terminals: bool,
    /// A locked keyring, gone past only on a person's word.
    pub keyring: bool,
}

/// What `now` (Restart anyway) skips, clicked while `shown` was waited for. Unsaved files, and commands in terminals, only
/// when the person was told of them: one that appeared since, or a first request that says `now`, is waited for and shown.
fn skipped(by_person: bool, now: bool, shown: &[WaitingOn]) -> Skip {
    let told = |why: &str| now && shown.iter().any(|w| w.why == why);
    Skip {
        agents: now,
        unsaved: told(unsaved_files::WHY),
        terminals: !by_person || told(terminal_work::WHY),
        keyring: by_person && told(KEYRING_WHY),
    }
}

/// The agents in a turn and the unsaved files now, but for what is skipped.
fn held_by(skip: Skip) -> (Vec<Busy>, Option<WaitingOn>) {
    let busy = if skip.agents { Vec::new() } else { busy_now() };
    (busy, if skip.unsaved { None } else { unsaved_files::waiting_on() })
}

/// Whether the restart waits for the keyring to be unlocked. Reads the lock state only: no dialog.
fn waits_for_keyring(skip: Skip) -> bool {
    !skip.keyring && crate::identity::linux_keyring::is_locked()
}

/// The list a window is told: the files, the locked keyring (`keyring`), the command in a terminal (`command`), the agents.
/// While the person is asked about any but the last no harness's turn is cancelled, so none is said to be.
fn waited_for(busy: &[Busy], unsaved: Option<WaitingOn>, keyring: bool, command: bool) -> Vec<WaitingOn> {
    let held = unsaved.is_some() || keyring || command;
    let no_agent = |why: &str| WaitingOn { agent: String::new(), why: why.into(), cancel_in_s: None, files: None };
    let keyring = keyring.then(|| no_agent(KEYRING_WHY));
    let command = command.then(|| no_agent(terminal_work::WHY));
    let agents = busy.iter().map(|b| match b.on.why.as_str() {
        "acp_turn" if held => WaitingOn { why: "turn".into(), ..b.on.clone() },
        _ => b.on.clone(),
    });
    unsaved.into_iter().chain(keyring).chain(command).chain(agents).collect()
}

/// How the new version is put in place once the agents are out of their turns.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Handover {
    /// The launcher is asked to restart into it (`AGENTMUXSRV-UPGRADE`).
    Launcher(UpgradeTarget),
    /// A Headless install: this server writes the plan, starts the helper and stops (`update::handover`).
    Headless,
}

/// What the restart is for: the staged release of the latest version, and how it is put in place.
fn choose(status: &AppUpdateStatus) -> Result<(DownloadStatus, Handover), String> {
    if status.install == "headless-user" {
        return staged_headless(status).map(|d| (d, Handover::Headless));
    }
    staged(status).map(|(d, target)| (d, Handover::Launcher(target)))
}

/// The staged release of the latest version, which is a newer one and has finished downloading.
fn staged_download(status: &AppUpdateStatus) -> Result<DownloadStatus, String> {
    let d = status
        .download
        .clone()
        .filter(|d| status.latest.as_deref() == Some(d.version.as_str()))
        .ok_or("download the new version first")?;
    if !matches!(d.state.as_str(), "ready" | "waiting") {
        return Err("the new version isn't ready yet".into());
    }
    // A ready download of an older or equal version (a stale status, or a release pulled between
    // the check and this click) is not a restart into a new version: only a person's explicit
    // rollback replaces an install with an older one, and it is not this button (task #49105).
    if !crate::backend::update::check::is_newer(&d.version, &status.current) {
        tracing::info!(
            offered = %d.version,
            running = %status.current,
            "update: {} is not newer than {}; not restarting into it",
            d.version,
            status.current
        );
        return Err(format!("{} isn't newer than {}; not restarting into it", d.version, status.current));
    }
    Ok(d)
}

/// A Headless install's staged version folder, whole, beside the running one.
fn staged_headless(status: &AppUpdateStatus) -> Result<DownloadStatus, String> {
    let d = staged_download(status)?;
    let folder = d.folder.as_deref().map(PathBuf::from).ok_or("the new version isn't ready yet")?;
    if !crate::backend::update::download::is_staged_headless(&folder, &d.version) {
        return Err(format!("{} is gone; download the new version again", folder.display()));
    }
    Ok(d)
}

/// The staged release of the latest version for the launcher, if it is still on disk.
fn staged(status: &AppUpdateStatus) -> Result<(DownloadStatus, UpgradeTarget), String> {
    let d = staged_download(status)?;
    // A portable's new folder, a setup.exe install's installer, or an
    // AppImage's next one.
    if let Some(folder) = d.folder.as_deref().map(PathBuf::from) {
        if !crate::backend::update::download::is_staged_portable(&folder, &d.version) {
            return Err(format!("{} is gone; download the new version again", folder.display()));
        }
        // On Linux the tarball's script, which sets the library path for the
        // new folder's binaries before it starts the launcher.
        let launcher = folder.join(if cfg!(windows) { "agentmux.exe" } else { "agentmux.sh" });
        return Ok((d, UpgradeTarget::Launcher(launcher)));
    }
    let installer = PathBuf::from(d.installer.as_deref().ok_or("the new version isn't ready yet")?);
    if !installer.is_file() {
        return Err(format!("{} is gone; download the new version again", installer.display()));
    }
    // An AppImage is started as it is, like a portable's launcher.
    if status.install == "linux-appimage" {
        return Ok((d, UpgradeTarget::Launcher(installer)));
    }
    // The release's digest goes with it: the launcher checks the file it runs.
    let sha256 = status
        .asset
        .as_ref()
        .filter(|a| installer.file_name().is_some_and(|n| n == a.name.as_str()))
        .map(|a| a.sha256.to_ascii_lowercase())
        .ok_or("the new version's checksum is unknown; check for updates again")?;
    Ok((d, UpgradeTarget::Installer { installer, sha256 }))
}

/// Start "Upgrade & restart". `askers` are the panes of the agents that asked for it: they are told if the restart
/// is not confirmed (the user's own click has none). A person's own press goes through [`start_pressed`].
pub fn start(now: bool, askers: Vec<String>) -> Result<AppUpdateStatus, String> {
    begin(false, now, askers)
}

/// "Upgrade & restart", "Restart now" or "Restart anyway" pressed by the person: a command still running in a terminal is
/// asked about first.
pub fn start_pressed(now: bool) -> Result<AppUpdateStatus, String> {
    begin(true, now, Vec::new())
}

fn begin(by_person: bool, now: bool, askers: Vec<String>) -> Result<AppUpdateStatus, String> {
    // Before the lock: they read the process table and ask the keyring.
    let command = by_person && terminal_work::runs();
    let locked = crate::identity::linux_keyring::is_locked();
    let mut current = run_lock();
    // A rollback that waits for agents or has handed over is the one restart under way: an upgrade does not supersede it.
    if let Some(why) = super::rollback::busy() {
        return Err(why);
    }
    let (d, target) = choose(&check::current_status())?;
    // Before anything waits or stops: another AgentMux of another version would keep the new one from starting.
    if matches!(target, Handover::Headless) {
        if let Some(why) = crate::registry::shared_guard::beside_refusal(&d.version) {
            return Err(why);
        }
    }
    let skip = skipped(by_person, now, &d.waiting_on);
    let keyring = locked && !skip.keyring;
    // Nobody is at a panel to be asked, or to unlock. Before the run is counted: a refusal leaves a wait under way alone.
    if keyring && !by_person {
        return Err(KEYRING_LOCKED.into());
    }
    *current += 1;
    let run_id = *current;
    let (busy, unsaved) = held_by(skip);
    // With nothing to wait for (or "Now") this says `restarting` at once: the launcher is asked a moment later.
    // What the restart stops follows from `run`, off the async threads.
    set(&d, "waiting", waited_for(&busy, unsaved, keyring, command && !skip.terminals), None, Vec::new());
    drop(current);
    tokio::spawn(run(run_id, d, target, skip, askers));
    Ok(check::current_status())
}

/// Stop waiting (the user's Cancel, through the host). Once the launcher is asked, the restart has started and
/// can't be cancelled here.
pub fn cancel() -> Result<AppUpdateStatus, String> {
    let mut current = run_lock();
    // A rollback that is still waiting for agents is stopped the same way.
    if super::rollback::cancel_waiting() {
        *current += 1;
        return Ok(check::current_status());
    }
    let status = check::current_status();
    match status.download.as_ref() {
        Some(d) if d.state == "restarting" => {
            Err("AgentMux has started to restart into the new version; it can't be cancelled now".into())
        }
        Some(d) if d.state == "waiting" => {
            *current += 1;
            set(d, "ready", Vec::new(), None, Vec::new());
            Ok(check::current_status())
        }
        _ => Ok(status),
    }
}

/// Where the launcher leaves a No (`updates/` of this version's data folder).
fn declined_file() -> Option<PathBuf> {
    std::env::var_os("AGENTMUX_DATA_DIR")
        .filter(|d| !d.is_empty())
        .map(|d| PathBuf::from(d).join("updates").join(UPGRADE_DECLINED_FILE))
}

/// Why a `.deb`/`.rpm` upgrade to `version` didn't happen, as the launcher
/// left it in `updates/<version>/` ([`INSTALL_RESULT_FILE`]): the password was
/// refused or couldn't be asked for, the file failed its checks, or the install
/// failed. Taken out as it is read, and ignored when it is for another version
/// or a day old, so an old attempt can't speak for a new one.
pub(crate) fn take_install_failure(updates: &Path, version: &str) -> Option<String> {
    let file = updates.join(version).join(INSTALL_RESULT_FILE);
    let fresh = std::fs::metadata(&file)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < Duration::from_secs(24 * 60 * 60));
    let text = std::fs::read_to_string(&file).ok()?;
    let _ = std::fs::remove_file(&file);
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    // The file is the user's to write: one line, so a stray process can't put a paragraph in the panel. It is long enough
    // for the launcher's commands for a service, whose end is what the person has to type.
    let error: String = json.get("error")?.as_str()?.lines().next().unwrap_or("").trim().chars().take(1000).collect();
    (fresh && json.get("version")?.as_str()? == version && !error.is_empty()).then(|| format!("The install didn't finish: {error}"))
}

/// Why the launcher answered No (or the question lapsed) for `version`, as a `not_confirmed` word, if `file` names
/// it. Each request clears the file before it asks and each answer is taken out as it is read, so one left by an
/// earlier attempt can't answer a new question, however soon the user tries again. A file from a launcher that
/// gives no reason says `declined`.
fn take_declined(file: &Path, version: &str) -> Option<&'static str> {
    let text = std::fs::read_to_string(file).ok()?;
    let (named, why) = agentmux_common::srv_stderr::parse_declined(&text);
    if named != version {
        return None;
    }
    let _ = std::fs::remove_file(file);
    Some(why.map_or("declined", |w| w.as_str()))
}

/// An ACP harness cannot be asked to pause, so a turn of one that outlasts the grace is cancelled (`update::restart_acp`).
/// Each such agent's line says how long it has left. What is done to a controller is done only while `run` is still the
/// current run, so a restart the person cancelled leaves the harness alone; `false` says it is not.
fn pause_acp_turns(run: u64, turns: &mut restart_acp::AcpTurns, busy: &mut [Busy]) -> bool {
    pause_acp_turns_with(run, turns, busy, &mut |action| perform(action))
}

/// [`pause_acp_turns`], with what is done to a controller given: it answers whether a cancel was sent.
fn pause_acp_turns_with(run: u64, turns: &mut restart_acp::AcpTurns, busy: &mut [Busy], act: &mut dyn FnMut(&restart_acp::Action) -> bool) -> bool {
    let now = std::time::Instant::now();
    let in_turn: Vec<(String, Option<i64>)> = busy.iter().filter(|b| b.acp).map(|b| (b.block.clone(), b.pass)).collect();
    let mut actions = turns.step(now, &in_turn);
    let current = if_current(run, || {
        while let Some(action) = actions.pop() {
            if !act(&action) {
                if let restart_acp::Action::Cancel(block) = &action {
                    actions.push(turns.cancel_failed(block));
                }
            }
        }
    });
    for b in busy.iter_mut().filter(|b| b.acp) {
        b.on.cancel_in_s = Some(turns.cancel_in_s(&b.block, now));
    }
    current
}

/// Does `action` to the controller. A cancel answers whether it was sent; a stop is always counted as done.
fn perform(action: &restart_acp::Action) -> bool {
    match action {
        restart_acp::Action::Cancel(block) => {
            let sent = crate::backend::blockcontroller::get_controller(block).map(|c| c.cancel_turn());
            tracing::info!(%block, ?sent, "upgrade: asked an ACP harness to cancel its turn so the restart can go ahead");
            matches!(sent, Some(Ok(())))
        }
        restart_acp::Action::Stop(block) => {
            tracing::info!(%block, "upgrade: an ACP harness did not end its cancelled turn; stopping it");
            if let Some(c) = crate::backend::blockcontroller::get_controller(block) {
                let _ = c.interrupt_turn();
            }
            true
        }
    }
}

/// Wait for every agent to finish its turn and every Editor file to be saved, for as long as that takes, but for what `skip`
/// says not to wait for. It ends when nothing is left, or when the
/// user cancels (which supersedes this run: `false`). Who is waited for is read again each pass and logged whenever that
/// changes, so a wait that doesn't end can be explained; `waiting` is told who, and what the restart stops, on each pass.
pub(super) async fn wait_for_agents(run_id: u64, skip: Skip, version: &str, mut waiting: impl FnMut(Vec<WaitingOn>, Vec<String>)) -> bool {
    let mut last_busy: Option<Vec<String>> = None;
    let mut acp_turns = restart_acp::AcpTurns::default();
    loop {
        let (mut busy, unsaved) = held_by(skip);
        let command = !skip.terminals && tokio::task::spawn_blocking(terminal_work::runs).await.unwrap_or(false);
        // Read each pass, so that a keyring locked while the agents were waited for is still seen.
        let keyring = waits_for_keyring(skip);
        if busy.is_empty() && unsaved.is_none() && !keyring && !command {
            return true;
        }
        // A person may take hours to save a file, unlock or answer for a command: a harness's turn is not cancelled before that.
        if unsaved.is_none() && !keyring && !command && !pause_acp_turns(run_id, &mut acp_turns, &mut busy) {
            return false;
        }
        let files = unsaved.iter().map(|u| format!("unsaved files: {:?}", u.files));
        let terminal = command.then(|| "a command in a terminal".to_string());
        let locked = keyring.then(|| "a locked keyring".to_string());
        let lines: Vec<String> = files.chain(locked).chain(terminal).chain(busy.iter().map(|b| b.log.clone())).collect();
        if last_busy.as_ref() != Some(&lines) {
            tracing::info!(version, busy = ?lines, "upgrade: waiting for agents, for files to be saved, for the keyring to be unlocked or for the person's word on a command in a terminal");
            last_busy = Some(lines);
        }
        let listed = stopping_now().await;
        if !if_current(run_id, || waiting(waited_for(&busy, unsaved, keyring, command), listed)) {
            return false;
        }
        tokio::time::sleep(POLL).await;
    }
}

async fn run(run_id: u64, d: DownloadStatus, target: Handover, skip: Skip, askers: Vec<String>) {
    if !wait_for_agents(run_id, skip, &d.version, |on, listed| set(&d, "waiting", on, None, listed)).await {
        return;
    }
    let listed = stopping_now().await;
    let target = match target {
        Handover::Launcher(target) => target,
        Handover::Headless => return hand_over_headless(run_id, d, listed, askers).await,
    };
    let declined = declined_file();
    let asked = if_current(run_id, || {
        // In the same guarded step that asks, so a run that was superseded while it
        // listed what it stops can't remove a newer run's answer. Before the
        // launcher is asked: an answer from an earlier attempt isn't this one's.
        if let Some(file) = declined.as_deref() {
            let _ = std::fs::remove_file(file);
        }
        crate::backend::background_work::write_for_launcher(&listed);
        set(&d, "restarting", Vec::new(), None, listed);
        tracing::info!(version = %d.version, target = ?target, "upgrade: asking the launcher to restart");
        // Asked only once the restart is decided: the user's own click or turn, or an approved request's in-app
        // countdown that ran out with no veto. The launcher asks nothing more.
        eprintln!("{}", agentmux_common::srv_stderr::upgrade_line(&d.version, &target, true));
    });
    if !asked {
        return;
    }
    // The launcher is told to go ahead. It asks only about a file it refuses or a
    // package install's own permission prompt; a No to that (or a question that
    // lapsed) comes back as a file, so the panel stops saying "Restarting" at
    // once; with no answer at all the grace runs out.
    let grace_ends = tokio::time::Instant::now() + RESTART_GRACE;
    while tokio::time::Instant::now() < grace_ends {
        tokio::time::sleep(POLL).await;
        if !if_current(run_id, || {}) {
            return;
        }
        // A `.deb`/`.rpm` upgrade the launcher couldn't start: it says why.
        if let Some(why) = take_install_failure(&crate::backend::update::download::updates_root(), &d.version) {
            tracing::info!(version = %d.version, %why, "upgrade: the package install didn't start");
            if_current(run_id, || set(&d, "ready", Vec::new(), Some(why), Vec::new()));
            return;
        }
        if let Some(why) = declined.as_deref().and_then(|f| take_declined(f, &d.version)) {
            tracing::info!(version = %d.version, why, "upgrade: the restart was declined");
            not_confirmed(run_id, &d, why, &askers);
            return;
        }
    }
    // Nothing came back: say so the same way, with its own reason.
    not_confirmed(run_id, &d, UNANSWERED, &askers);
}

/// How long after the helper is started this server waits to be stopped before it looks at what the helper said. The server
/// goes within seconds when the hand-over works; the helper's own wait for it to leave is 120 s.
pub(super) const HEADLESS_GRACE: Duration = Duration::from_secs(5 * 60);

/// The wording for an upgrade that was decided and could not be started, for an agent that asked for it.
fn headless_not_started_note(version: &str, why: &str) -> String {
    format!("[AgentMux] The upgrade to {version} did not start: {why}. The release is staged and waiting. Ask again if it's still wanted.")
}

/// A Headless install: write the plan, start the helper, and stop this server (`update::handover`). Nothing after the helper is
/// started can be cancelled: the status says `restarting` until the server is gone, or until the helper says it could not
/// make this server leave.
async fn hand_over_headless(run_id: u64, d: DownloadStatus, listed: Vec<String>, askers: Vec<String>) {
    let kind = check::install_kind();
    let current = check::current_status().current;
    let plan = match crate::backend::update::handover::plan_here(&kind, &current, &d.version) {
        Ok(plan) => plan,
        Err(why) => return headless_not_started(run_id, &d, &why, &askers),
    };
    if !if_current(run_id, || {
        set(&d, "restarting", Vec::new(), None, listed);
        tracing::info!(from = %plan.from, to = %plan.to, "upgrade: handing over to the helper");
    }) {
        return;
    }
    let started = plan.clone();
    match tokio::task::spawn_blocking(move || crate::backend::update::handover::hand_over(&started)).await {
        Ok(Ok(())) => {}
        Ok(Err(why)) => return headless_not_started(run_id, &d, &why, &askers),
        Err(e) => return headless_not_started(run_id, &d, &format!("the hand-over stopped unexpectedly: {e}"), &askers),
    }
    // This server is stopping. If it is still here when the helper has given up on it, say what the helper said.
    let grace_ends = tokio::time::Instant::now() + HEADLESS_GRACE;
    while tokio::time::Instant::now() < grace_ends {
        tokio::time::sleep(POLL).await;
        if let Some(report) = crate::backend::update::handover::report_for(&plan) {
            let why = report.failure_line().unwrap_or_else(|| format!("The upgrade to {} finished.", report.to));
            tracing::warn!(version = %d.version, %why, "upgrade: the helper answered while this server was still running");
            if_current(run_id, || set(&d, "ready", Vec::new(), Some(why.clone()), Vec::new()));
            for block_id in &askers {
                crate::backend::upgrade_request::tell(block_id, &headless_not_started_note(&d.version, &why));
            }
            return;
        }
    }
}

/// The hand-over was decided and did not start: back to `ready`, with why, and the agents that asked told.
fn headless_not_started(run_id: u64, d: &DownloadStatus, why: &str, askers: &[String]) {
    tracing::warn!(version = %d.version, why, "upgrade: the hand-over did not start");
    let line = format!("The upgrade to {} did not start: {why}.", d.version);
    if if_current(run_id, || set(d, "ready", Vec::new(), Some(line.clone()), Vec::new())) {
        for block_id in askers {
            crate::backend::upgrade_request::tell(block_id, &headless_not_started_note(&d.version, why));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentmux_common::srv_stderr::{declined_text, Declined};

    fn controller(turn_active: bool, process: &str) -> BlockControllerRuntimeStatus {
        BlockControllerRuntimeStatus { turn_active, shellprocstatus: process.to_string(), ..Default::default() }
    }

    fn seen(list: &[(&str, &str, BlockControllerRuntimeStatus)]) -> Vec<Seen> {
        list.iter()
            .map(|(block, kind, status)| Seen { block: block.to_string(), kind: kind.to_string(), status: status.clone(), ..Default::default() })
            .collect()
    }

    /// The log's lines for who is waited for.
    fn busy(list: &[(&str, &str, BlockControllerRuntimeStatus)]) -> Vec<String> {
        busy_controllers(&seen(list)).into_iter().map(|b| b.log).collect()
    }

    fn agent(name: &str, turn_active: bool, retry: Option<Option<u16>>) -> Seen {
        Seen { block: format!("b-{name}"), kind: "persistent".into(), status: controller(turn_active, "running"), agent: name.into(), retry, pass: None }
    }

    fn on(agent: &str, why: &str) -> WaitingOn {
        WaitingOn { agent: agent.into(), why: why.into(), cancel_in_s: None, files: None }
    }

    #[test]
    fn an_agent_retrying_a_request_is_waited_for_and_says_what_holds_it_up() {
        let list = [
            agent("Vmer", true, Some(None)),
            agent("Deke", true, Some(Some(529))),
            agent("Posa", true, None),
            // A retry left from a turn that has ended holds nothing up.
            agent("Idle", false, Some(None)),
        ];
        let busy = busy_controllers(&list);
        assert_eq!(waited_for(&busy, None, false, false), [on("Vmer", "network_retry"), on("Deke", "api_retry"), on("Posa", "turn")]);
        assert_eq!(busy[0].log, "b-Vmer (persistent, running, retrying after no answer from the API)");
        assert_eq!(busy[1].log, "b-Deke (persistent, running, retrying after an API error)");
        assert_eq!(busy[2].log, "b-Posa (persistent, running)");
        // Its process ended mid-retry: nothing is left to finish.
        let mut gone = agent("Vmer", true, Some(None));
        gone.status.shellprocstatus = "done".into();
        assert!(busy_controllers(&[gone]).is_empty());
    }

    #[test]
    fn an_acp_harness_in_a_turn_is_waited_for_as_one_that_cannot_be_asked_to_pause() {
        let mut harness = agent("Deephar", true, None);
        harness.kind = "acp".into();
        let busy = busy_controllers(&[harness, agent("Posa", true, None)]);
        assert_eq!(busy.iter().map(|b| (b.on.why.as_str(), b.acp)).collect::<Vec<_>>(), [("acp_turn", true), ("turn", false)]);
        assert_eq!(busy[0].block, "b-Deephar");
        assert!(busy[0].log.contains("cannot be asked to pause"));
    }

    #[test]
    fn the_seconds_left_before_an_acp_turn_is_cancelled_are_on_its_line_and_only_its_line() {
        let mut harness = agent("Deephar", true, None);
        harness.kind = "acp".into();
        let mut busy = busy_controllers(&[harness, agent("Posa", true, None)]);
        let mut turns = restart_acp::AcpTurns::default();
        let run = *run_lock();
        assert!(pause_acp_turns(run, &mut turns, &mut busy));
        assert!(busy[0].on.cancel_in_s.is_some_and(|s| s > 100 && s <= 120), "{:?}", busy[0].on);
        assert_eq!(busy[1].on.cancel_in_s, None);
    }

    #[test]
    fn a_run_that_was_cancelled_does_nothing_to_a_harness_even_when_its_grace_is_up() {
        let mut harness = agent("Deephar", true, None);
        harness.kind = "acp".into();
        let mut busy = busy_controllers(&[harness]);
        let mut turns = restart_acp::AcpTurns::default();
        // The turn was first seen two minutes ago.
        let long_ago = std::time::Instant::now().checked_sub(restart_acp::GRACE + Duration::from_secs(1)).expect("a clock that far in");
        turns.step(long_ago, &[("b-Deephar".to_string(), None)]);
        let mut done = Vec::new();
        let stale = *run_lock() + 1;
        assert!(!pause_acp_turns_with(stale, &mut turns, &mut busy, &mut |a| { done.push(a.clone()); true }), "a superseded run is told so");
        assert!(done.is_empty(), "and touched nothing: {done:?}");
        let mut turns = restart_acp::AcpTurns::default();
        turns.step(long_ago, &[("b-Deephar".to_string(), None)]);
        let current = *run_lock();
        assert!(pause_acp_turns_with(current, &mut turns, &mut busy, &mut |a| { done.push(a.clone()); true }));
        assert_eq!(done, [restart_acp::Action::Cancel("b-Deephar".into())], "the current run cancels it");
    }

    #[test]
    fn a_cancel_that_was_not_sent_stops_the_harness_in_the_same_pass() {
        let mut harness = agent("Deephar", true, None);
        harness.kind = "acp".into();
        let mut busy = busy_controllers(&[harness]);
        let mut turns = restart_acp::AcpTurns::default();
        let long_ago = std::time::Instant::now().checked_sub(restart_acp::GRACE + Duration::from_secs(1)).expect("a clock that far in");
        turns.step(long_ago, &[("b-Deephar".to_string(), None)]);
        let mut done = Vec::new();
        let run = *run_lock();
        pause_acp_turns_with(run, &mut turns, &mut busy, &mut |a| { done.push(a.clone()); !matches!(a, restart_acp::Action::Cancel(_)) });
        assert_eq!(done, [restart_acp::Action::Cancel("b-Deephar".into()), restart_acp::Action::Stop("b-Deephar".into())]);
    }

    #[test]
    fn a_restart_waits_for_unsaved_files_and_goes_on_without_them_only_once_the_person_was_told() {
        let files = WaitingOn { files: Some(2), ..on("", unsaved_files::WHY) };
        let mut harness = agent("Deephar", true, None);
        harness.kind = "acp".into();
        let busy = busy_controllers(&[harness]);
        // The files first; the harness is not said to be cancelled, since it is not while the files wait.
        assert_eq!(waited_for(&busy, Some(files.clone()), false, false), [files.clone(), on("Deephar", "turn")]);
        assert_eq!(waited_for(&busy, None, false, false), [on("Deephar", "acp_turn")]);
        // With nobody in a turn it is still a wait, never `restarting`.
        let waiting = with_wait(&download("ready", None), "waiting", waited_for(&[], Some(files.clone()), false, false), None, Vec::new());
        assert_eq!((waiting.state.as_str(), waiting.waiting_on.as_slice()), ("waiting", &[files.clone()][..]));
        // Restart now, and what an agent asked for or the timer starts.
        assert_eq!(skipped(false, false, &[]), Skip { agents: false, unsaved: false, terminals: true, keyring: false });
        // "Restart anyway" while only agents were shown, or as the first request: the files are asked about first.
        assert_eq!(skipped(false, true, &[on("Vmer", "turn")]), Skip { agents: true, unsaved: false, terminals: true, keyring: false });
        assert_eq!(skipped(false, true, &[files, on("Vmer", "turn")]), Skip { agents: true, unsaved: true, terminals: true, keyring: false });
    }

    #[test]
    fn only_a_persons_own_press_is_held_for_a_command_in_a_terminal() {
        let command = on("", terminal_work::WHY);
        // The timer and an agent's request are not a person's press: nothing holds them.
        assert!(skipped(false, false, &[]).terminals && skipped(false, true, &[]).terminals);
        // The person's press is held, "Restart now" too while no command was shown to them.
        assert!(!skipped(true, false, &[]).terminals);
        assert!(!skipped(true, true, &[on("Vmer", "turn")]).terminals);
        // "Restart anyway" once it was shown goes on.
        assert!(skipped(true, true, &[command, on("Vmer", "turn")]).terminals);
    }

    #[tokio::test]
    async fn a_restart_with_a_locked_keyring_is_never_taken_silently() {
        if crate::test_support::ran_in_own_process() { return; } // it sets the one update status every test here shares
        use crate::identity::linux_keyring::fake;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("agentmux-99.0.0-x64-portable");
        crate::backend::update::download::fake_portable(&folder, "99.0.0");
        let mut staged = download("ready", Some(&folder));
        staged.version = "99.0.0".into();
        check::set_status_for_tests(AppUpdateStatus { latest: Some("99.0.0".into()), download: Some(staged), ..status(None) });
        fake::set_locked(true);
        let state = || check::current_status().download.unwrap().state;
        // An agent's request, a steward's or the timer: refused, and nothing changes.
        for now in [false, true] {
            assert_eq!(start(now, Vec::new()).unwrap_err(), KEYRING_LOCKED);
            assert_eq!(state(), "ready");
        }
        // The person's press, "Restart now" too: it waits and says why.
        for now in [false, true] {
            let said = start_pressed(now).unwrap().download.unwrap();
            assert_eq!(said.state, "waiting");
            assert!(said.waiting_on.iter().any(|w| w.why == KEYRING_WHY), "{:?}", said.waiting_on);
            cancel().unwrap();
        }
        // A request refused while the person's press waits leaves that wait running.
        start_pressed(false).unwrap();
        let under_way = *run_lock();
        assert_eq!(start(false, Vec::new()).unwrap_err(), KEYRING_LOCKED);
        assert_eq!((*run_lock(), state().as_str()), (under_way, "waiting"));
        // "Restart anyway", once the lock was shown to them, goes on.
        assert_eq!(start_pressed(true).unwrap().download.unwrap().state, "restarting");
        fake::set_locked(false);
    }

    #[tokio::test(start_paused = true)]
    async fn a_keyring_locked_while_the_restart_waits_is_waited_for_until_it_is_unlocked() {
        use crate::identity::linux_keyring::fake;
        fake::set_locked(true);
        let skip = Skip { agents: true, unsaved: true, terminals: true, keyring: false };
        let run_id = *run_lock();
        let mut said = Vec::new();
        let done = wait_for_agents(run_id, skip, "0.59.27", |on, _| {
            said.push(on.into_iter().map(|w| w.why).collect::<Vec<_>>());
            fake::set_locked(false);
        })
        .await;
        assert!(done);
        assert_eq!(said, [[KEYRING_WHY]]);
    }

    #[test]
    fn a_command_in_a_terminal_is_one_question_with_the_files_and_the_agents() {
        let files = WaitingOn { files: Some(2), ..on("", unsaved_files::WHY) };
        let command = on("", terminal_work::WHY);
        let mut harness = agent("Deephar", true, None);
        harness.kind = "acp".into();
        let busy = busy_controllers(&[harness]);
        assert_eq!(waited_for(&busy, Some(files.clone()), false, true), [files, command.clone(), on("Deephar", "turn")]);
        // A harness's turn is not cancelled while the person is asked.
        assert_eq!(waited_for(&busy, None, false, true), [command.clone(), on("Deephar", "turn")]);
        // With nothing else it is still a wait, never `restarting`.
        let waiting = with_wait(&download("ready", None), "waiting", waited_for(&[], None, false, true), None, Vec::new());
        assert_eq!((waiting.state.as_str(), waiting.waiting_on.as_slice()), ("waiting", &[command][..]));
    }

    #[tokio::test(start_paused = true)]
    async fn the_wait_ends_by_itself_once_the_files_are_saved() {
        let store = std::sync::Arc::new(unsaved_files::store_with(&[Some(1), Some(1)]));
        unsaved_files::init(store.clone(), || true);
        let run_id = *run_lock();
        let mut said = Vec::new();
        let done = wait_for_agents(run_id, Skip { agents: true, unsaved: false, terminals: true, keyring: false }, "0.59.27", |on, _| {
            said.push(on.iter().map(|w| w.files).collect::<Vec<_>>());
            // The person saves one file, sees that another is left, and saves that.
            unsaved_files::say(&store, said.len() - 1, 0);
        })
        .await;
        assert!(done);
        assert_eq!(said, [[Some(2)], [Some(1)]]);
        // Said to go on without them: nothing is waited for.
        unsaved_files::say(&store, 0, 4);
        assert!(wait_for_agents(run_id, Skip { agents: true, unsaved: true, terminals: true, keyring: false }, "0.59.27", |_, _| panic!("a wait")).await);
        unsaved_files::say(&store, 0, 0);
    }

    #[test]
    fn a_wait_always_names_someone_and_a_wait_for_nobody_is_the_restart() {
        let d = download("ready", None);
        let waiting = with_wait(&d, "waiting", vec![on("Vmer", "turn"), on("Deke", "network_retry")], None, vec!["Vmer: `task dev`".into()]);
        assert_eq!((waiting.state.as_str(), waiting.waiting_for), ("waiting", 2));
        assert_eq!(waiting.waiting_on, [on("Vmer", "turn"), on("Deke", "network_retry")]);
        assert_eq!(waiting.stopping, ["Vmer: `task dev`"]);
        // Nobody in a turn, or "Now": never `waiting` with a count of 0.
        let nobody = with_wait(&d, "waiting", Vec::new(), None, Vec::new());
        assert_eq!((nobody.state.as_str(), nobody.waiting_for, nobody.waiting_on.len()), ("restarting", 0, 0));
        // Who was waited for is not carried into the states after the wait.
        for state in ["restarting", "ready"] {
            let after = with_wait(&waiting, state, vec![on("Vmer", "turn")], None, Vec::new());
            assert_eq!((after.state.as_str(), after.waiting_for, after.waiting_on.len()), (state, 0, 0));
        }
        let mut staged = d.clone();
        staged.ready_at = Some(1_000);
        assert_eq!(with_wait(&staged, "waiting", Vec::new(), None, Vec::new()).ready_at, Some(1_000));
        assert_eq!(with_wait(&staged, "ready", Vec::new(), None, Vec::new()).ready_at, None);
    }

    #[test]
    fn only_a_controller_with_a_live_process_in_a_turn_is_waited_for() {
        let list = [
            ("b-working", "persistent", controller(true, "running")),
            ("b-starting", "acp", controller(true, "init")),
            ("b-idle", "persistent", controller(false, "running")),
            // A turn flag left behind by an agent that stopped or errored mid-turn.
            ("b-stuck", "persistent", controller(true, "done")),
        ];
        assert_eq!(busy(&list), ["b-working (persistent, running)", "b-starting (acp, init, cannot be asked to pause)"]);
    }

    #[test]
    fn nobody_in_a_turn_means_nothing_to_wait_for() {
        let list = [("b-idle", "persistent", controller(false, "running")), ("b-done", "subprocess", controller(false, "done"))];
        assert!(busy(&list).is_empty());
        assert!(busy(&[]).is_empty());
    }

    #[test]
    fn the_count_follows_the_controllers_each_time_it_is_asked() {
        let mut list = vec![("b1", "persistent", controller(true, "running")), ("b2", "persistent", controller(true, "running"))];
        assert_eq!(busy(&list).len(), 2);
        list[0].2.turn_active = false;
        assert_eq!(busy(&list), ["b2 (persistent, running)"]);
        list[1].2.shellprocstatus = "done".into();
        assert!(busy(&list).is_empty(), "an agent whose process ended is no longer waited for");
    }

    #[tokio::test]
    async fn an_agent_is_not_answered_with_the_commands_in_the_persons_terminals() {
        let typed = "Terminal: `deploy --token abc`".to_string();
        let waiting = DownloadStatus { stopping: vec![typed.clone()], ..download("waiting", None) };
        let answered = for_an_agent(status(Some(waiting))).await.download.unwrap();
        assert!(!answered.stopping.contains(&typed), "{:?}", answered.stopping);
    }

    fn status(download: Option<DownloadStatus>) -> AppUpdateStatus {
        AppUpdateStatus {
            state: "available".into(),
            current: "0.59.26".into(),
            latest: Some("0.59.27".into()),
            url: None,
            notes: None,
            published_at: None,
            checked_ms: 0,
            install: "windows-portable".into(),
            asset: None,
            can_download: true,
            download_blocked: None,
            download,
            install_first: None,
            behind: Vec::new(),
            upgrade_notice: None,
            rev: 0,
        }
    }

    fn download(state: &str, folder: Option<&std::path::Path>) -> DownloadStatus {
        DownloadStatus {
            version: "0.59.27".into(),
            state: state.into(),
            received: 1,
            total: 1,
            error: None,
            folder: folder.map(|f| f.display().to_string()),
            installer: None,
            waiting_for: 0,
            waiting_on: Vec::new(),
            stopping: Vec::new(),
            not_confirmed_at: None,
            not_confirmed: None,
            ready_at: None,
        }
    }

    #[test]
    fn an_install_failure_is_read_once_for_its_version_and_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("0.60.2");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(INSTALL_RESULT_FILE);
        assert_eq!(take_install_failure(dir.path(), "0.60.2"), None, "nothing left");
        std::fs::write(&file, r#"{"version": "0.60.2", "error": "dnf couldn't install the package"}"#).unwrap();
        assert_eq!(take_install_failure(dir.path(), "0.60.1"), None, "another version has no folder");
        assert_eq!(
            take_install_failure(dir.path(), "0.60.2").as_deref(),
            Some("The install didn't finish: dnf couldn't install the package")
        );
        assert!(!file.exists(), "taken out as it is read");
        // For another version than its folder's, or without a reason: nothing to say.
        std::fs::write(&file, r#"{"version": "0.60.9", "error": "x"}"#).unwrap();
        assert_eq!(take_install_failure(dir.path(), "0.60.2"), None);
        std::fs::write(&file, r#"{"version": "0.60.2", "error": " "}"#).unwrap();
        assert_eq!(take_install_failure(dir.path(), "0.60.2"), None);
        std::fs::write(&file, "not json").unwrap();
        assert_eq!(take_install_failure(dir.path(), "0.60.2"), None);
        // The file is the user's to write: the panel gets one line of it, and no more than the longest of ours needs.
        let long = format!("{}\nsecond line", "x".repeat(5000));
        std::fs::write(&file, serde_json::json!({ "version": "0.60.2", "error": long }).to_string()).unwrap();
        let said = take_install_failure(dir.path(), "0.60.2").unwrap();
        assert_eq!(said, format!("The install didn't finish: {}", "x".repeat(1000)));
    }

    /// What a service that systemd starts again is told (the launcher's `upgrade_package`): the commands come last,
    /// so a cut takes away what the person has to type.
    #[test]
    fn the_commands_to_install_it_by_hand_reach_the_person_whole() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("0.60.103");
        std::fs::create_dir_all(&folder).unwrap();
        let error = "AgentMux runs as the service agentmux.service, and systemd starts it again as soon as it closes, before \
                     the new version is installed. Do it yourself in this order: systemctl --user stop agentmux.service; then \
                     sudo apt install /home/someone/.agentmux/channels/stable/versions/0.60.102/data/updates/0.60.103/AgentMux_0.60.103_amd64.deb; \
                     then systemctl --user start agentmux.service";
        std::fs::write(folder.join(INSTALL_RESULT_FILE), serde_json::json!({ "version": "0.60.103", "error": error }).to_string()).unwrap();
        assert_eq!(take_install_failure(dir.path(), "0.60.103"), Some(format!("The install didn't finish: {error}")));
    }

    #[test]
    fn a_no_is_taken_once_and_only_for_the_version_asked() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(UPGRADE_DECLINED_FILE);
        assert_eq!(take_declined(&file, "0.59.37"), None, "no answer yet");
        std::fs::write(&file, "0.59.36\n").unwrap();
        assert_eq!(take_declined(&file, "0.59.37"), None, "an answer about another version");
        assert!(file.exists(), "...is left alone");
        // From a launcher that gives no reason.
        std::fs::write(&file, "0.59.37\n").unwrap();
        assert_eq!(take_declined(&file, "0.59.37"), Some("declined"));
        assert!(!file.exists(), "taken out as it is read");
        assert_eq!(take_declined(&file, "0.59.37"), None, "so it can't answer a second question");
        // With the reason the launcher left.
        for why in [Declined::No, Declined::TimedOut, Declined::TooLate] {
            std::fs::write(&file, declined_text("0.59.37", why)).unwrap();
            assert_eq!(take_declined(&file, "0.59.37"), Some(why.as_str()));
        }
    }

    #[test]
    fn a_restart_nobody_confirmed_says_so_with_why_and_when_and_clears_with_the_next_attempt() {
        // 2026-11-19 16:33:41 UTC.
        let at = 1_795_106_021_000u64;
        for (why, words) in [
            ("no", "answered No"),
            ("timed_out", "nobody answered"),
            ("too_late", "had lapsed"),
            (UNANSWERED, "didn't restart AgentMux in time"),
            ("declined", "was declined"),
        ] {
            let line = not_confirmed_line(why, at);
            assert!(line.contains("16:33 UTC") && line.contains(words) && !line.contains("150"), "{why}: {line}");
            let note = not_confirmed_note("0.59.35", why, at);
            assert!(note.starts_with("[AgentMux] The upgrade to 0.59.35 did not happen") && note.contains("16:33 UTC") && note.contains(words) && !note.contains("150"), "{why}: {note}");
        }
        // It is on the status as a word and a time (what a remote answer carries), and goes with the next wait or restart.
        let d = download("ready", None);
        assert_eq!((d.not_confirmed_at, d.not_confirmed.clone()), (None, None));
        let marked = DownloadStatus { not_confirmed_at: Some(at), not_confirmed: Some("timed_out".into()), ..d.clone() };
        for state in ["waiting", "restarting", "ready"] {
            let next = with_wait(&marked, state, vec![on("Vmer", "turn")], None, Vec::new());
            assert_eq!((next.not_confirmed_at, next.not_confirmed), (None, None), "{state}");
        }
    }

    #[test]
    fn a_cancelled_run_changes_nothing() {
        let run_id = {
            let mut current = run_lock();
            *current += 1;
            *current
        };
        let mut ran = false;
        assert!(if_current(run_id, || ran = true));
        assert!(ran);
        *run_lock() += 1; // a Cancel, or a newer start
        assert!(!if_current(run_id, || panic!("a stale run changed the state")));
    }

    #[test]
    fn a_staged_release_that_is_not_newer_than_this_install_is_not_restarted_into() {
        // A stale status, or a release pulled between the check and the click: ready, but not new.
        for (current, latest) in [("0.59.28", "0.59.27"), ("0.59.27", "0.59.27")] {
            let mut s = status(Some(download("ready", None)));
            s.current = current.into();
            s.latest = Some(latest.into());
            let err = staged(&s).unwrap_err();
            assert!(err.contains("isn't newer than"), "{latest} vs {current}: {err}");
        }
    }

    #[test]
    fn a_headless_install_is_handed_over_to_the_helper_and_only_from_a_whole_staged_folder() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("0.59.27");
        let mut s = status(Some(download("ready", Some(&folder))));
        s.install = "headless-user".into();
        // Not there, then half there, then whole: only the whole folder is handed over to.
        assert!(choose(&s).unwrap_err().contains("download the new version again"));
        std::fs::create_dir_all(folder.join("bin")).unwrap();
        assert!(choose(&s).unwrap_err().contains("download the new version again"));
        let (cli, srv) = crate::backend::update::download::headless_programs();
        std::fs::create_dir_all(folder.join("web")).unwrap();
        std::fs::write(folder.join("bin").join(cli), b"").unwrap();
        std::fs::write(folder.join("bin").join(srv), b"").unwrap();
        std::fs::write(folder.join("web").join("index.html"), b"").unwrap();
        std::fs::write(folder.join("VERSION"), "0.59.27\n").unwrap();
        assert_eq!(choose(&s).unwrap().1, Handover::Headless);
        // The same checks as every install: still downloading, or not newer.
        let mut still = s.clone();
        still.download = Some(download("downloading", Some(&folder)));
        assert!(choose(&still).is_err());
        let mut same = s.clone();
        same.current = "0.59.27".into();
        assert!(choose(&same).unwrap_err().contains("isn't newer than"));
        // Another install keeps the launcher, which wants its own files.
        let mut portable = status(Some(download("ready", Some(&folder))));
        portable.install = "windows-portable".into();
        assert!(choose(&portable).unwrap_err().contains("download the new version again"));
    }

    #[test]
    fn a_hand_over_that_did_not_start_says_so_in_words_an_agent_can_use() {
        let note = headless_not_started_note("0.59.27", "systemd-run ended with exit status: 1");
        assert!(note.starts_with("[AgentMux] The upgrade to 0.59.27 did not start: systemd-run ended"), "{note}");
        assert!(note.contains("staged and waiting"));
    }

    #[test]
    fn only_a_staged_release_that_is_still_there_can_be_restarted_into() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("agentmux-0.59.27-x64-portable");
        assert!(staged(&status(None)).is_err());
        assert!(staged(&status(Some(download("downloading", None)))).is_err());
        // Ready, but the folder was deleted since.
        let err = staged(&status(Some(download("ready", Some(&folder))))).unwrap_err();
        assert!(err.contains("download the new version again"), "{err}");

        crate::backend::update::download::fake_portable(&folder, "0.59.27");
        let (d, t) = staged(&status(Some(download("ready", Some(&folder))))).unwrap();
        let launcher = folder.join(if cfg!(windows) { "agentmux.exe" } else { "agentmux.sh" });
        assert_eq!((d.version.as_str(), t), ("0.59.27", UpgradeTarget::Launcher(launcher)));

        // A setup.exe install restarts through its downloaded installer.
        let installer = dir.path().join("AgentMux-0.59.27-x64-setup.exe");
        let mut setup = download("ready", None);
        setup.installer = Some(installer.display().to_string());
        assert!(staged(&status(Some(setup.clone()))).unwrap_err().contains("download the new version again"));
        std::fs::write(&installer, b"x").unwrap();
        // Not without the release's digest to check it against.
        assert!(staged(&status(Some(setup.clone()))).unwrap_err().contains("checksum"));
        let mut with_asset = status(Some(setup));
        with_asset.asset = Some(crate::backend::update::check::ReleaseAsset {
            name: "AgentMux-0.59.27-x64-setup.exe".into(),
            size: 1,
            url: String::new(),
            sha256: "AB".repeat(32),
        });
        assert_eq!(staged(&with_asset).unwrap().1, UpgradeTarget::Installer { installer: installer.clone(), sha256: "ab".repeat(32) });
        // An AppImage's next one is started as it is.
        let mut appimage = with_asset.clone();
        appimage.install = "linux-appimage".into();
        assert_eq!(staged(&appimage).unwrap().1, UpgradeTarget::Launcher(installer));
        // A macOS app restarts through its staged .dmg, with the release's digest.
        let dmg = dir.path().join("AgentMux_0.59.27_arm64.dmg");
        std::fs::write(&dmg, b"x").unwrap();
        let mut mac = download("ready", None);
        mac.installer = Some(dmg.display().to_string());
        let mut mac = status(Some(mac));
        mac.install = "macos-app".into();
        assert!(staged(&mac).unwrap_err().contains("checksum"));
        mac.asset = Some(crate::backend::update::check::ReleaseAsset {
            name: "AgentMux_0.59.27_arm64.dmg".into(),
            size: 1,
            url: String::new(),
            sha256: "CD".repeat(32),
        });
        let (d, target) = staged(&mac).unwrap();
        assert_eq!(target, UpgradeTarget::Installer { installer: dmg.clone(), sha256: "cd".repeat(32) });
        assert_eq!(
            agentmux_common::srv_stderr::upgrade_line(&d.version, &target, true),
            format!("AGENTMUXSRV-UPGRADE version:0.59.27 confirmed:1 sha256:{} installer:{}", "cd".repeat(32), dmg.display())
        );
        // A download of an older release than the latest doesn't count.
        let mut newer = status(Some(download("ready", Some(&folder))));
        newer.latest = Some("0.59.28".into());
        assert!(staged(&newer).is_err());
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Restart resume (SPEC_ALWAYS_AVAILABLE_AGENTS_2026_10_27.md D7). An agent that is running when srv stops
//! has a process only while srv lives. A pane in a tab is brought back by the window that shows it
//! (`controller_backstop` covers the ones no window opens); an agent with no pane has no window at all, so
//! this resumes it: the parked blocks whose agent was wanted running and was active within its idle window.
//!
//! An agent that was running when srv exited is resumed whatever its recorded desired state says: a
//! live process with `desired=stopped` means something started it without recording that
//! (`desired=running` is written by `start_agent`, and an explicit stop ends the process too), so the
//! record is the stale half. Without this a restart left such an agent stopped.
//!
//! It resumes the most recently active first, one start at a time with a pause between, through
//! `start_agent`: the same spawn gate, per-account warm-up slot and start limit as any other start. It
//! stops at the cap instead of making room (`start_agent_without_eviction`), so a long list does not stop the
//! agents it just resumed. Left stopped, and started by their first message or by being opened: an agent
//! with no session to resume (it starts lazily anyway), one the user stopped, one that was idle past its
//! window, and one a terminal view starts. One whose account is signed out or out of quota is left stopped
//! and remembered: it is started when that sign-in works again ([`sign_in_returned`]) or the limit is over
//! ([`start_after_limit`]).

use std::collections::HashSet;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use crate::backend::agent_session::{agent_current_zone, agent_zone_for_block_meta, global_transcript_store, is_valid_definition_id, OUTPUT_FILE};
use crate::backend::storage::filestore::FileStore;
use crate::backend::blockcontroller;
use crate::backend::obj;

use super::app_api::agent_attach::{desired_of, stopped_this_run, DESIRED_RUNNING, DESIRED_STOPPED};
use super::AppState;

mod handover;
pub(super) mod lock_wait;

/// How long after startup the resume runs: long enough for srv to be up and the first windows to ask
/// for their panes. It does not wait for the windows to finish: a window that shows an agent first is
/// seen by the check right before each start (`still_wanted`), and a window that attaches to an agent
/// already started finds its process running.
const DELAY: Duration = Duration::from_secs(10);
/// Between two starts, so a long list does not start in one burst (`start_agent` has its own gates too).
const GAP: Duration = Duration::from_secs(2);
/// A start that takes longer than this is logged once, naming the agent. The starts run one at a time, so
/// one that never returns holds back every agent after it, and until now left no line saying so (niche's
/// 0.60.9 to 0.60.10 restart wrote no closing line for eight minutes).
const SLOW_START: Duration = Duration::from_secs(60);

/// The parked agents that were running when srv last exited, in the channel folder
/// ([`record_running_at_exit`]).
const RUNNING_FILE: &str = "agentmux-running-at-exit.json";

/// Beside it, the handed-over agents ([`start_extra`]'s) that the last exit left unstarted: those waiting for the
/// keyring's unlock, and those that start had not come to.
const EXTRA_FILE: &str = "agentmux-extra-at-exit.json";

/// The agents the last exit left running that this start has not resumed yet: a second exit before
/// the resume ran carries them into its own list.
static PENDING: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// [`PENDING`], for [`EXTRA_FILE`].
static PENDING_EXTRA: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// An agent that start-up would have started, had its account not been out of quota or its sign-in refused.
#[derive(Clone, Debug)]
struct LeftForAccount {
    uid: String,
    /// It has no pane; otherwise it is in a tab no window showed.
    parked: bool,
    /// See [`Candidate::was_running`].
    was_running: bool,
}

/// Those agents, by block, until their limit is over ([`start_after_limit`]) or their sign-in works ([`sign_in_returned`]).
static LEFT_FOR_ACCOUNT: std::sync::LazyLock<Mutex<std::collections::HashMap<String, LeftForAccount>>> = std::sync::LazyLock::new(Default::default);

fn left_for_account() -> std::sync::MutexGuard<'static, std::collections::HashMap<String, LeftForAccount>> {
    LEFT_FOR_ACCOUNT.lock().unwrap_or_else(|e| e.into_inner())
}

/// The startup backstop left the agent of `block`, in a tab, stopped for its account alone.
pub(super) fn leave_for_account(state: &AppState, block: &obj::Block) {
    if let Some(agent) = crate::sagas::park_agents::agent_of_block(state, &block.oid, block) {
        left_for_account().insert(block.oid.clone(), LeftForAccount { uid: agent.id, parked: false, was_running: false });
    }
}

/// At app exit, before the agents are closed: keep which parked agents (no pane; a window
/// brings its own panes back) have a running process, by definition id. The next start
/// resumes these whatever their last turn was: an agent the idle sweep keeps running
/// (it holds a claimed task) must not be dropped by a restart for having been quiet.
/// Replaces the last list; none removes it.
pub(crate) async fn record_running_at_exit(state: &AppState, ids: &[String]) {
    say_who_was_woken_not_wanted(state).await;
    let st = state.clone();
    let ids: HashSet<String> = ids.iter().cloned().collect();
    let pending = PENDING.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let pending_extra = PENDING_EXTRA.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let (running, extra) = tokio::task::spawn_blocking(move || (to_record(&st, &ids, pending), extra_to_record(&st, pending_extra))).await.unwrap_or_default();
    if let Some(paths) = agentmux_common::DataPaths::from_env() {
        save_exit_snapshot(&EXIT_SNAPSHOT, &paths.instance_dir, &running, &extra);
        // And every agent that is up, with or without a pane, for a server of another channel with no windows to take over (the desktop quits, Headless starts).
        let up: Vec<String> = super::agent_lifecycle::live_agents(state).into_iter().map(|l| l.uid).collect();
        handover::record_exit(&paths.state_dir, &crate::backend::reactive::registry::local_channel_id(), agentmux_common::server_kind::server_kind().name(), agentmux_common::time::now_ms_u64(), &up);
    }
}

/// The running agents among `blocks` (`(name, block)`) whose block records them as stopped by an earlier run: something woke
/// them without recording that they were wanted, so the next start does not bring them back.
fn woken_not_wanted<'a>(blocks: impl IntoIterator<Item = (&'a str, &'a obj::Block)>) -> Vec<String> {
    blocks
        .into_iter()
        .filter(|(_, block)| desired_of(block).as_deref() == Some(DESIRED_STOPPED) && !stopped_this_run(&block.oid))
        .map(|(name, _)| name.to_string())
        .collect()
}

/// At exit, one line naming the agents that are running although they are recorded as stopped, so an agent that was working before
/// an upgrade and is gone after it is explained by the log: "woken, not wanted".
async fn say_who_was_woken_not_wanted(state: &AppState) {
    let st = state.clone();
    let running = tokio::task::spawn_blocking(move || {
        super::agent_lifecycle::live_agents(&st)
            .into_iter()
            .filter_map(|l| st.mstore.get::<obj::Block>(&l.block_id).ok().flatten().map(|b| (l.agent_id, b)))
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    let names = woken_not_wanted(running.iter().map(|(name, block)| (name.as_str(), block)));
    if !names.is_empty() {
        tracing::info!(agents = %names.join(", "), "restart resume: running at exit but recorded as stopped (woken, not wanted); a restart will not start them again");
    }
}

/// The list [`record_running_at_exit`] saves: the parked agents of `ids` that are up, the `pending` ones, the host
/// agents left stopped for the person's go-ahead that nobody has answered, and those still waiting for the end of their
/// account's limit or of the keyring's lock. BLOCKING (store reads).
fn to_record(state: &AppState, ids: &HashSet<String>, pending: Vec<String>) -> Vec<String> {
    let Ok(blocks) = super::app_api::agent_block::blocks_in_tabs_or_parked(&state.mstore) else {
        return Vec::new();
    };
    let waiting = waiting_for_the_person();
    let limited: Vec<String> = left_for_account().values().filter(|left| left.parked).map(|left| left.uid.clone()).collect();
    let pending = without_stopped(state, pending.into_iter().chain(waiting).chain(limited).chain(lock_wait::parked_uids()).collect());
    let uids: Vec<String> = blocks
        .into_iter()
        .filter(|(block, tab)| tab.is_none() && ids.contains(&block.oid))
        .filter(|(block, _)| is_up(block))
        .filter(|(block, _)| crate::sagas::park_agents::is_parkable(state, &block.oid))
        .filter_map(|(block, _)| crate::sagas::park_agents::agent_of_block(state, &block.oid, &block).map(|a| a.id))
        .collect();
    with_pending(uids, &pending)
}

/// The host agents restart resume left stopped for want of the person's go-ahead for a shared folder, and that they
/// have not answered: they have no controller, so they are not up at exit, and without the list the next start would
/// lose the card and the way back.
fn waiting_for_the_person() -> Vec<String> {
    let now = agentmux_common::time::now_ms_u64();
    crate::backend::folder_overlap_asks::asks().list(now).into_iter().filter(|ask| ask.agent.is_empty()).map(|ask| ask.host_id).collect()
}

/// Whether the agent in `block` is up, as the Agents list shows it: a persistent agent has a running process,
/// and a container agent has its controller, which holds no process between turns (each turn is a `docker exec`,
/// so its status stays `init` or `done` while the agent waits for its next message). Without the second half a
/// restart left every idle container agent off the exit list, "wanted running" and stopped, with nothing to start
/// it (task #2283). A stop leaves the container agent's controller registered at `done` too, so the controller
/// alone says nothing: it must also be wanted running, and not stopped in this run.
fn is_up(block: &obj::Block) -> bool {
    let Some(controller) = blockcontroller::get_controller(&block.oid) else { return false };
    controller.get_runtime_status().shellprocstatus == blockcontroller::STATUS_RUNNING
        || (crate::backend::runtime_adapter::RuntimeKind::of_block_meta(&block.meta).is_container()
            && desired_of(block).as_deref() == Some(DESIRED_RUNNING)
            && !stopped_this_run(&block.oid))
}

/// The `pending` agents (definition ids) minus the ones stopped in this run: the stop is remembered in
/// memory only, so an exit before the resume ran would otherwise carry the agent into the next start's
/// list and lose the stop. BLOCKING (store reads).
fn without_stopped(state: &AppState, pending: Vec<String>) -> Vec<String> {
    pending
        .into_iter()
        .filter(|uid| match super::app_api::agent_block::find_agent_block_by_uid(&state.mstore, uid) {
            Ok(Some(found)) => !stopped_this_run(&found.block.oid),
            _ => true,
        })
        .collect()
}

/// `running` and the `pending` ones too, each once, in order. An agent on the list is resumed whatever
/// its recorded desired state says, but not when it was stopped in this run, so carrying one along does
/// no harm.
fn with_pending(mut running: Vec<String>, pending: &[String]) -> Vec<String> {
    running.extend(pending.iter().cloned());
    running.sort();
    running.dedup();
    running
}

fn write_running(dir: &Path, uids: &[String]) {
    write_list(dir, RUNNING_FILE, uids);
}

/// The list in the file `name`; none removes it.
fn write_list(dir: &Path, name: &str, uids: &[String]) {
    let path = dir.join(name);
    if uids.is_empty() {
        let _ = std::fs::remove_file(&path);
        return;
    }
    let tmp = path.with_extension("json.tmp");
    let written = serde_json::to_vec(uids)
        .map_err(|e| e.to_string())
        .and_then(|bytes| std::fs::write(&tmp, bytes).map_err(|e| e.to_string()))
        .and_then(|()| std::fs::rename(&tmp, &path).map_err(|e| e.to_string()));
    if let Err(e) = written {
        tracing::warn!(path = %path.display(), error = %e, "restart resume: could not save the agents an exit leaves to the next start");
    }
}

/// The agents the last exit left running. The file stays until the resume has run ([`clear_running`]),
/// so a crash during the wait does not lose them.
fn read_running(dir: &Path) -> Vec<String> {
    read_list(dir, RUNNING_FILE)
}

fn read_list(dir: &Path, name: &str) -> Vec<String> {
    std::fs::read(dir.join(name)).ok().and_then(|b| serde_json::from_slice::<Vec<String>>(&b).ok()).unwrap_or_default()
}

/// The resume has run: the lists are spent.
fn clear_running(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(RUNNING_FILE));
    let _ = std::fs::remove_file(dir.join(EXTRA_FILE));
}

/// [`EXTRA_FILE`]'s list at an exit: the `pending` agents and the handed-over ones waiting for the unlock. BLOCKING (store reads).
fn extra_to_record(state: &AppState, pending: Vec<String>) -> Vec<String> {
    without_stopped(state, with_pending(pending, &lock_wait::handed_over_uids()))
}

/// The agents this start's [`start_extra`] is given: the ones `handed_over` to it now, and the ones the last exit left
/// ([`EXTRA_FILE`]), which no handover names again.
fn extra_at_start(dir: Option<&Path>, handed_over: Vec<String>) -> Vec<String> {
    with_pending(dir.map(|d| read_list(d, EXTRA_FILE)).unwrap_or_default(), &handed_over)
}

/// Whether this run's exit has already written its own list. Held while the file is written or
/// removed, so the resume's cleanup and an exit's write never interleave.
static EXIT_SNAPSHOT: Mutex<bool> = Mutex::new(false);

/// An exit's lists: written, and from now on the resume's cleanup leaves the file alone (an exit that
/// overlaps the delayed resume would otherwise lose what it just saved).
fn save_exit_snapshot(recorded: &Mutex<bool>, dir: &Path, uids: &[String], extra: &[String]) {
    let mut recorded = recorded.lock().unwrap_or_else(|e| e.into_inner());
    write_running(dir, uids);
    write_list(dir, EXTRA_FILE, extra);
    *recorded = true;
}

/// The resume has run, so the list this start read is spent: removed unless an exit has written
/// its own list since, which is the next start's.
fn spend_start_snapshot(recorded: &Mutex<bool>, dir: &Path) {
    let recorded = recorded.lock().unwrap_or_else(|e| e.into_inner());
    if !*recorded {
        clear_running(dir);
    }
}

/// Resume once, [`DELAY`] after startup.
pub(crate) fn install(state: &AppState) {
    let state = state.clone();
    let for_limits = state.clone();
    crate::backend::limit_wake::install_start(Box::new(move |block_id| {
        let state = for_limits.clone();
        Box::pin(async move { start_after_limit(&state, &block_id).await })
    }));
    lock_wait::install(&state);
    // Read now, and kept until the resume has run: an exit before then carries these agents into its own list.
    let dir = agentmux_common::DataPaths::from_env().map(|p| p.instance_dir);
    let running_at_exit = dir.as_deref().map(read_running).unwrap_or_default();
    *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = running_at_exit.clone();
    let running_at_exit: HashSet<String> = running_at_exit.into_iter().collect();
    // A server with no window (Headless, Web) has no pane of the desktop's to bring back: the agents a desktop on this computer left
    // running are taken now (and marked as taken), and started below with the auto-start ones.
    let handed_over = if agentmux_common::server_kind::server_kind().is_hostless() {
        agentmux_common::DataPaths::from_env()
            .map(|p| handover::take(&p.state_dir, &crate::backend::reactive::registry::local_channel_id(), agentmux_common::server_kind::server_kind().name(), agentmux_common::time::now_ms_u64()))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let handed_over = extra_at_start(dir.as_deref(), handed_over);
    *PENDING_EXTRA.lock().unwrap_or_else(|e| e.into_inner()) = handed_over.clone();
    tokio::spawn(async move {
        tokio::time::sleep(DELAY).await;
        let n = run_once_with(&state, &running_at_exit).await;
        let extra = start_extra(&state, &handed_over).await;
        PENDING.lock().unwrap_or_else(|e| e.into_inner()).clear();
        // The ones the lock held back are in its list by now.
        PENDING_EXTRA.lock().unwrap_or_else(|e| e.into_inner()).clear();
        if let Some(dir) = &dir {
            spend_start_snapshot(&EXIT_SNAPSHOT, dir);
        }
        // Always one line: a start that logs nothing cannot be told from a resume that never ran.
        tracing::info!(resumed = n, on_exit_list = running_at_exit.len(), handed_over_or_left_unstarted = handed_over.len(), started_by_handover_or_auto_start = extra, "restart resume: started the parked agents that were running");
    });
}

/// A parked agent that should come back: its definition id and its block.
#[derive(Debug, PartialEq)]
struct Candidate {
    uid: String,
    block_id: String,
    last_active_ms: u64,
    /// It had a running process when srv exited and has not been stopped in this run, so a recorded
    /// `desired=stopped` (read from the database, possibly stale) does not hold it back.
    was_running: bool,
}

/// Whether an agent last active at `last_active_ms` is within `window` of `now` (`None`: no window, so
/// any agent that ran is).
fn active_within(last_active_ms: u64, now_ms: u64, window_ms: Option<u64>) -> bool {
    window_ms.is_none_or(|w| now_ms.saturating_sub(last_active_ms) <= w)
}

/// The latest write time (ms) of the transcript files `sources` name (a store and a zone each).
fn latest_write_ms(sources: &[(&FileStore, &str)]) -> Option<u64> {
    sources.iter().filter_map(|(store, zone)| store.stat(zone, OUTPUT_FILE).ok().flatten()).map(|f| f.modts.max(0) as u64).max()
}

/// When the agent's transcript was last written (ms): its last turn. `None` when it has none. A turn is
/// appended to the agent's zone in the global transcript store and, unless that took it, to the block's
/// own zone in this channel's store (an older layout kept the agent's zone there too): the newest of
/// them. The controller names the agent's zone by the block's `agentId` meta, which for a block launched
/// from a template is the template's id; the bound instance's id (`uid`) names the other.
pub(crate) fn last_active_ms(state: &AppState, uid: &str, block: &obj::Block) -> Option<u64> {
    let mut zones: Vec<String> = agent_zone_for_block_meta(&block.meta).into_iter().collect();
    if is_valid_definition_id(uid) {
        zones.push(agent_current_zone(uid));
    }
    zones.dedup();
    if zones.is_empty() {
        return None;
    }
    let mut sources: Vec<(&FileStore, &str)> = vec![(state.filestore.as_ref(), block.oid.as_str())];
    for zone in &zones {
        sources.push((state.filestore.as_ref(), zone.as_str()));
        if let Some(global) = global_transcript_store() {
            sources.push((global.as_ref(), zone.as_str()));
        }
    }
    latest_write_ms(&sources)
}

/// Whether `block_id` is the block `start_agent` runs for the agent `uid`, parked. Old layouts can hold
/// several blocks for one agent and a start picks one by its own rule (a live process, then a pane over
/// a parked block, then the lowest id): the checks for resuming have to be made on that block.
fn is_the_agents_block(state: &AppState, uid: &str, block_id: &str) -> bool {
    matches!(
        super::app_api::agent_block::find_agent_block_by_uid(&state.mstore, uid),
        Ok(Some(found)) if found.block.oid == block_id && found.tab_id.is_none()
    )
}

/// Whether `c` is still to be resumed now: stopped agents and agents a window or a message started in the
/// meantime are not. The wait between two starts is long enough for either.
fn still_wanted(state: &AppState, c: &Candidate) -> bool {
    let Ok(Some(block)) = state.mstore.get::<obj::Block>(&c.block_id) else {
        return false;
    };
    // An agent on the exit list is resumed over a recorded `stopped` read from the database, but not
    // over a stop decided in this run: that one is the user's.
    (desired_of(&block).as_deref() == Some(DESIRED_RUNNING) || (c.was_running && !stopped_this_run(&c.block_id)))
        && blockcontroller::get_controller(&c.block_id).is_none()
        && is_the_agents_block(state, &c.uid, &c.block_id)
}

/// Whether the agent `uid` was stopped in this run (BLOCKING: a store read).
fn stopped_in_this_run(state: &AppState, uid: &str) -> bool {
    matches!(
        super::app_api::agent_block::find_agent_block_by_uid(&state.mstore, uid),
        Ok(Some(found)) if stopped_this_run(&found.block.oid)
    )
}

/// The parked agent blocks to resume, most recently active first.
#[cfg(test)]
fn candidates(state: &AppState) -> Vec<Candidate> {
    candidates_with(state, &HashSet::new())
}

/// [`candidates`], and every agent in `running_at_exit` (definition ids) whatever its last turn: it was
/// running when srv exited. One the idle sweep keeps running (a claimed task, a held message, the build
/// slot) counts as recent too, so a crash, which leaves no list, does not drop it either. One that only its account's limit
/// holds back is not in the answer; it is noted for [`start_after_limit`].
fn candidates_with(state: &AppState, running_at_exit: &HashSet<String>) -> Vec<Candidate> {
    let Ok(blocks) = super::app_api::agent_block::blocks_in_tabs_or_parked(&state.mstore) else {
        return Vec::new();
    };
    let now = agentmux_common::time::now_ms_u64();
    let mut skipped: Vec<(String, &'static str)> = Vec::new();
    let mut found: Vec<Candidate> = blocks
        .into_iter()
        .filter(|(_, tab)| tab.is_none())
        .filter_map(|(block, _)| {
            if !crate::sagas::park_agents::is_parkable(state, &block.oid) {
                return None;
            }
            let uid = crate::sagas::park_agents::agent_of_block(state, &block.oid, &block)?.id;
            let was_running = running_at_exit.contains(&uid) && !stopped_this_run(&block.oid);
            let mut skip = |why: &'static str| {
                if was_running {
                    skipped.push((uid.clone(), why));
                }
            };
            if desired_of(&block).as_deref() != Some(DESIRED_RUNNING) && !was_running {
                return None;
            }
            if obj::meta_get_string(&block.meta, "agent:sessionid", "").is_empty() {
                skip("it has no session to resume");
                return None;
            }
            if blockcontroller::get_controller(&block.oid).is_some() {
                skip("it already has a controller");
                return None;
            }
            if let Some(why) = super::controller_backstop::starts_no_controller(&block) {
                skip(why);
                return None;
            }
            if !is_the_agents_block(state, &uid, &block.oid) {
                skip("it is not the block its agent starts");
                return None;
            }
            let last_active_ms = last_active_ms(state, &uid, &block)?;
            let window = super::agent_lifecycle::idle_window_of(state, &block);
            let kept = was_running || {
                let slug = state.mstore.agent_def_get(&uid).ok().flatten().map(|d| d.slug).filter(|s| !s.is_empty());
                super::agent_lifecycle::exempt_agent(state, slug.as_deref().unwrap_or(&uid), &uid).is_some()
            };
            if !kept && !active_within(last_active_ms, now, window) {
                return None;
            }
            if super::controller_backstop::failed_on_its_account(&block) {
                skip(match super::controller_backstop::signed_out(&block) {
                    true => "its account is signed out; it is started when that sign-in works",
                    false => "its account is out of quota; it is started when the limit is over",
                });
                left_for_account().insert(block.oid.clone(), LeftForAccount { uid, parked: true, was_running });
                return None;
            }
            Some(Candidate { uid, block_id: block.oid, last_active_ms, was_running })
        })
        .collect();
    // Each agent on the list that no block resumes, once, with the reason.
    for uid in running_at_exit {
        if found.iter().any(|c| &c.uid == uid) {
            continue;
        }
        let why = match skipped.iter().find(|(s, _)| s == uid) {
            Some((_, why)) => *why,
            None if stopped_in_this_run(state, uid) => "it was stopped in this run",
            None => "it has no parked block now (a window shows it, or it is not parkable), or no recorded turn",
        };
        tracing::info!(agent = %uid, "restart resume: not resumed although it was running at exit: {why}");
    }
    found.sort_by(|a, b| b.last_active_ms.cmp(&a.last_active_ms).then_with(|| a.uid.cmp(&b.uid)));
    // One start per agent, the most recently active of its blocks: the list is in that order.
    let mut seen = std::collections::HashSet::new();
    found.retain(|c| seen.insert(c.uid.clone()));
    found
}

/// The agents with `auto_start` on (the definition's "start it when AgentMux starts"), by definition id. A seeded template, a
/// hidden one and one whose harness runs in a terminal view (a term view starts it) are not.
fn auto_start_agents(state: &AppState) -> Vec<String> {
    let Ok(defs) = state.mstore.agent_def_list() else {
        return Vec::new();
    };
    defs.into_iter().filter(|d| d.auto_start != 0 && d.is_seeded == 0 && d.user_hidden == 0 && !runs_in_a_terminal(&d.provider)).map(|d| d.id).collect()
}

/// Whether the harness runs in a terminal view (which starts it once attached: a start has no view), or was removed.
fn runs_in_a_terminal(provider: &str) -> bool {
    crate::backend::providers::retired_reason(provider).is_some()
        || crate::backend::providers::get_provider(provider).is_some_and(|p| p.controller_type == crate::backend::providers::ControllerType::Terminal)
}

/// The agents [`start_extra`] starts, each once: the handed-over ones, then the `auto_start` ones, without an agent that already runs, one
/// stopped in this run, one that was deleted since, or one whose harness runs in a terminal view.
fn extra_wanted(state: &AppState, handed_over: &[String]) -> Vec<String> {
    let running: HashSet<String> = super::agent_lifecycle::live_agents(state).into_iter().map(|l| l.uid).collect();
    let mut wanted: Vec<String> = handed_over.to_vec();
    wanted.extend(auto_start_agents(state));
    let mut seen = HashSet::new();
    wanted.retain(|uid| seen.insert(uid.clone()) && !running.contains(uid) && !stopped_in_this_run(state, uid));
    wanted.retain(|uid| matches!(state.mstore.agent_def_get(uid), Ok(Some(def)) if !runs_in_a_terminal(&def.provider)));
    wanted
}

/// Whether `uid` is still one to start: not running now (a message or a window may have started it) and not stopped in this run.
fn extra_still_wanted(state: &AppState, uid: &str) -> bool {
    !stopped_in_this_run(state, uid) && !super::agent_lifecycle::live_agents(state).into_iter().any(|l| l.uid == uid)
}

/// How [`start_extra`]'s agent `uid` waits for the unlock: which of its two lists it came from decides whether a quit names it.
fn waiting_extra(uid: &str, handed_over: &[String]) -> lock_wait::Waiting {
    lock_wait::Waiting::Extra { uid: uid.to_string(), handed_over: handed_over.iter().any(|h| h == uid) }
}

/// Starts, with no pane, the agents that no block of this channel brings back: the `handed_over` ones (running when the desktop of
/// another channel quit, or left unstarted by the last exit: [`extra_at_start`]) and the `auto_start` ones, each once, after the parked agents that were running here. An agent that
/// already runs, one stopped in this run and one another AgentMux on this computer holds (the start's own lease check refuses it)
/// are left. A stop recorded in an earlier run does not hold an `auto_start` agent back: the person asked for it to start with
/// AgentMux. With the setting that keeps agents without a pane off (`agents:always_available`) nothing is started, as for the parked
/// agents ([`run_once_with`]). Returns how many started.
async fn start_extra(state: &AppState, handed_over: &[String]) -> usize {
    if !crate::sagas::park_agents::enabled(state) {
        return 0;
    }
    let wanted = extra_wanted(state, handed_over);
    let mut started = 0;
    let last = wanted.len().saturating_sub(1);
    for (i, uid) in wanted.iter().enumerate() {
        // It may have been stopped, or started by a message or a window, while the ones before it started.
        if !extra_still_wanted(state, uid) {
            continue;
        }
        let start = super::app_api::agent_attach::start_agent_without_eviction(state, uid);
        tokio::pin!(start);
        let result = tokio::select! {
            r = &mut start => r,
            () = tokio::time::sleep(SLOW_START) => {
                tracing::warn!(agent = %uid, secs = SLOW_START.as_secs(), position = i + 1, of = last + 1, "restart resume: still starting this agent (handed over or auto start); the ones after it wait");
                start.await
            }
        };
        match result {
            Ok(_) => started += 1,
            Err(e) if e.starts_with("capacity:") => {
                tracing::info!("restart resume: {e}; the rest stay stopped and start on their first message");
                break;
            }
            Err(e) if e.contains(crate::backend::folder_overlap::OPEN_REFUSAL_CODE) => {
                tracing::warn!(agent = %uid, "restart resume: left stopped, it waits for the person's go-ahead for a shared folder");
            }
            Err(e) => {
                tracing::warn!(agent = %uid, "restart resume: could not start it (handed over or auto start): {e}");
                lock_wait::note_if_locked(waiting_extra(uid, handed_over));
            }
        }
        if i < last {
            tokio::time::sleep(GAP).await;
        }
    }
    started
}

/// The person went ahead with every pair that held parked agent `uid` (its block `block_id`) stopped at restart: it
/// comes back as restart resume would have started it, unless something started or stopped it since.
pub(crate) async fn resume_after_go_ahead(state: &AppState, uid: &str, block_id: &str) {
    resume_one(state, uid, block_id, true, "the person's go-ahead").await;
}

/// Starts the parked agent `uid` once what held it back is over (`after`), if it is still one to start.
async fn resume_one(state: &AppState, uid: &str, block_id: &str, was_running: bool, after: &str) {
    let c = Candidate { uid: uid.to_string(), block_id: block_id.to_string(), last_active_ms: 0, was_running };
    if !still_wanted(state, &c) {
        return;
    }
    match super::app_api::agent_attach::start_agent_without_eviction(state, uid).await {
        Ok(_) => tracing::info!(agent = %uid, "restart resume: started after {after}"),
        Err(e) => {
            tracing::warn!(agent = %uid, "restart resume: could not start it after {after}: {e}");
            lock_wait::note_if_locked(lock_wait::Waiting::Parked { uid: uid.to_string(), block_id: block_id.to_string(), was_running });
        }
    }
}

/// [`start_extra`]'s one agent, when the keyring's lock held it back.
async fn start_extra_one(state: &AppState, uid: &str) {
    if !crate::sagas::park_agents::enabled(state) || !extra_still_wanted(state, uid) {
        return;
    }
    if let Err(e) = super::app_api::agent_attach::start_agent_without_eviction(state, uid).await {
        tracing::warn!(agent = %uid, "restart resume: could not start it after the keyring was unlocked: {e}");
    }
}

/// The usage limit of the agent in `block_id` is over. When start-up left it stopped for that limit alone it comes back now, as
/// start-up would have started it, unless something started or stopped it since. Any other pane is left as it is.
pub(crate) async fn start_after_limit(state: &AppState, block_id: &str) {
    start_left(state, block_id, "its account's limit is over").await;
}

/// A sign-in cleared panes' refused state: the agents start-up left stopped for that are started, as start-up would have.
pub(crate) fn sign_in_returned(state: &AppState) {
    // Blocks of this server's store: the list is one per process.
    let blocks: Vec<String> = left_for_account().keys().filter(|b| matches!(state.mstore.get::<obj::Block>(b), Ok(Some(_)))).cloned().collect();
    let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
    let state = state.clone();
    runtime.spawn(async move {
        for block in blocks {
            start_left(&state, &block, "its account signed in again").await;
        }
    });
}

/// Starts the agent start-up left in `block_id`, once what held it back is over (`after`).
async fn start_left(state: &AppState, block_id: &str, after: &str) {
    let Some(left) = left_for_account().remove(block_id) else { return };
    let uid = left.uid.clone();
    let after_lock = if left.parked {
        lock_wait::Waiting::Parked { uid: uid.clone(), block_id: block_id.to_string(), was_running: left.was_running }
    } else {
        lock_wait::Waiting::InTab { block_id: block_id.to_string() }
    };
    let (st, block) = (state.clone(), block_id.to_string());
    if !tokio::task::spawn_blocking(move || still_left(&st, &block, left)).await.unwrap_or(false) {
        return;
    }
    match super::app_api::agent_attach::start_agent_without_eviction(state, &uid).await {
        Ok(_) => tracing::info!(agent = %uid, "restart resume: started, {after}"),
        Err(e) if e.starts_with("capacity:") => tracing::info!(agent = %uid, "restart resume: {after}, but {e}; it starts on its first message"),
        Err(e) if e.contains(crate::backend::folder_overlap::OPEN_REFUSAL_CODE) => {
            tracing::warn!(agent = %uid, "restart resume: left stopped, it waits for the person's go-ahead for a shared folder");
            super::app_api::folder_overlap::ask_for_resumed(state, &uid, block_id);
        }
        Err(e) => {
            tracing::warn!(agent = %uid, "restart resume: could not start it although {after}: {e}");
            lock_wait::note_if_locked(after_lock);
        }
    }
}

/// Whether the agent start-up left in `block_id` is still to be started. BLOCKING (store reads).
fn still_left(state: &AppState, block_id: &str, left: LeftForAccount) -> bool {
    let Ok(Some(block)) = state.mstore.get::<obj::Block>(block_id) else { return false };
    if super::controller_backstop::failed_on_its_account(&block) {
        // Another account's reason still holds it, or this one again: it waits for the next.
        left_for_account().insert(block_id.to_string(), left);
        return false;
    }
    if left.parked {
        let c = Candidate { uid: left.uid, block_id: block_id.to_string(), last_active_ms: 0, was_running: left.was_running };
        return crate::sagas::park_agents::enabled(state) && still_wanted(state, &c);
    }
    desired_of(&block).as_deref() != Some(DESIRED_STOPPED)
        && blockcontroller::get_controller(block_id).is_none()
        && matches!(super::app_api::agent_block::find_agent_block_by_uid(&state.mstore, &left.uid), Ok(Some(found)) if found.block.oid == block_id)
}

/// Resume the agents [`candidates`] names. Returns how many started.
#[cfg(test)]
pub(crate) async fn run_once(state: &AppState) -> usize {
    run_once_with(state, &HashSet::new()).await
}

/// [`run_once`] with the agents the last exit left running ([`candidates_with`]).
pub(crate) async fn run_once_with(state: &AppState, running_at_exit: &HashSet<String>) -> usize {
    if !crate::sagas::park_agents::enabled(state) {
        return 0;
    }
    let mut started = 0;
    let all = candidates_with(state, running_at_exit);
    let last = all.len().saturating_sub(1);
    tracing::info!(candidates = all.len(), "restart resume: starting the parked agents one after the other");
    for (i, c) in all.into_iter().enumerate() {
        // It may have been stopped, or started by a message or a window, while this ran.
        if !still_wanted(state, &c) {
            continue;
        }
        let start = super::app_api::agent_attach::start_agent_without_eviction(state, &c.uid);
        tokio::pin!(start);
        let result = tokio::select! {
            r = &mut start => r,
            () = tokio::time::sleep(SLOW_START) => {
                tracing::warn!(agent = %c.uid, block_id = %c.block_id, secs = SLOW_START.as_secs(), position = i + 1, of = last + 1, "restart resume: still starting this agent; the ones after it wait");
                start.await
            }
        };
        match result {
            Ok(_) => started += 1,
            Err(e) if e.starts_with("capacity:") => {
                tracing::info!("restart resume: {e}; the rest stay stopped and start on their first message");
                break;
            }
            Err(e) if e.contains(crate::backend::folder_overlap::OPEN_REFUSAL_CODE) => {
                tracing::warn!(agent = %c.uid, "restart resume: left stopped, it waits for the person's go-ahead for a shared folder");
                super::app_api::folder_overlap::ask_for_resumed(state, &c.uid, &c.block_id);
            }
            Err(e) => {
                tracing::warn!(agent = %c.uid, "restart resume: could not start it: {e}");
                lock_wait::note_if_locked(lock_wait::Waiting::Parked { uid: c.uid.clone(), block_id: c.block_id.clone(), was_running: c.was_running });
            }
        }
        if i < last {
            tokio::time::sleep(GAP).await;
        }
    }
    started
}

#[cfg(test)]
mod tests;

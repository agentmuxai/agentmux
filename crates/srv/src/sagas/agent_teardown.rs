// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Agent teardown — the ONE path that stops what an agent owns
// (docs/specs/SPEC_AGENT_TEARDOWN_SINGLE_PATH_2026_10_01.md).
//
// Every way of ending an agent calls this with a `Policy`; nothing else in
// srv stops an agent's processes (the structural test below pins it):
//
// | Consumer                                              | Policy            |
// |-------------------------------------------------------|-------------------|
// | pane × / tab × / window-tab ×, ClosePane, a window ×   | `Policy::close()` |
// |   that deletes the window's contents                  |                   |
// |   (`close_pane`, `delete_block`, `delete_tab`,        |                   |
// |   `delete_workspace`; the orphan reaper via close_pane)|                   |
// | A window × or a workspace switch that keeps the       | `Policy::keep_window()` |
// |   window's contents (`session_closed::keep_workspace`)|                   |
// | `/quit`, `QuitSelf`, no-arg `ClosePane` (`self_quit`)  | `Policy::quit()`  |
// | Shut down that keeps the agent's programs (`self_quit`) | `Policy::shut_down_keeping()` |
// | Stop, `agent.stop`, `FleetBulkStop` Stop               | `Policy::stop(..)`|
// | The pane's `AgentStop`, the watchdog (no `AppState`)   | `Policy::stop_cli_only(..)` |
// |   (`stop_now`; the watchdog then releases the claims   |                   |
// |   itself, `watchdog::after_stop`, since this keeps them)|                  |
// | Controller replace (`resync_controller`)              | `Policy::replace()` |
// | App exit (`main.rs`)                                  | `Policy::app_exit()` |
// | A drawer closed, a `/btw` throwaway, a spawn rollback, | `discard`         |
// |   the backstop after a close                          |                   |
//
// `Shell()` and `!cmd` processes join the agent's tracker when they spawn
// (`track_adopted`), and a graceful teardown closes the agent's PtyShell
// drawers first, so all of them end with it.
//
// Phase 1 moved today's behaviour here unchanged, encoded as policies: the
// close and quit paths are the former `close_pane::shutdown_one` and
// `self_quit`'s claim/shell steps, verbatim; Stop is `ctrl.stop()`. Phase 2 adds controller
// replace (`stop_for_replace`, unchanged) and app exit, which now closes every
// agent gracefully instead of leaving them to the launcher's backstop. Later
// phases change what a policy covers (spec §10) without touching the consumers.

use serde::Serialize;

use crate::backend::blockcontroller;
use crate::backend::process_tracker::registry::AgentProcessRegistry;
pub(crate) use crate::backend::work_claims::release_claims;
use crate::backend::storage::work_queue::work_state;
use crate::backend::work_claims::claims_held_by;
use crate::server::agent_resources::{self, AgentIdentity, AgentResources};
use crate::server::AppState;

use super::close_pane::{exit_line, process_extra, process_line, publish_shutdown, save_final_state, short_command, ShutdownExtra};

/// How the agent's own process is stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CliStop {
    /// Stop routing input to it, end the turn, ask it to exit, force-kill at
    /// the deadline, then drop the block's process tracker (which takes what
    /// the agent started) and save its final state (spec §6.2 steps 1, 4–9).
    Graceful,
    /// `controller.stop()` and nothing else: the controller stays registered
    /// and the tracker is kept, so what the agent started keeps running
    /// (today's Stop; spec §5).
    StopOnly { graceful: bool },
    /// The controller is being replaced by a new one for the same block
    /// (session restart): only its own CLI process dies; the tracker and
    /// every declared-background task survive and are adopted by the new
    /// controller (`SPEC_BACKGROUND_TASK_TEARDOWN_SURVIVAL_2026_08_20.md`).
    Replace,
}

/// What one teardown covers (spec §5). A consumer picks a constructor; it
/// never adds its own kill code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub cli: CliStop,
    /// Release the agent's work-queue claims (R7) and report the crons that
    /// target it (R8, kept).
    pub release_claims: bool,
    /// Stop the srv-spawned `Shell()` sessions it started (R3).
    pub stop_shell_sessions: bool,
    /// Stop its background work explicitly: its declared `run_in_background`
    /// tasks (R2) and, for Stop, whatever else its tracker lists. A graceful
    /// close takes all of it anyway with the tracker; this is for Stop, which
    /// keeps the tracker (spec §5, §7.4).
    pub stop_background: bool,
    /// Stop a container agent's container (R6), which also drops its
    /// dev-proxy routes. Stopped, not removed: the next launch restarts it
    /// (`ContainerManager::ensure_running`), and its volume keeps its state.
    pub stop_container: bool,
    /// Close the agent's drawers though its block stays: a graceful close always does.
    pub close_drawers: bool,
    /// Dock the floating panes the agent opened into its own tab (choice 4 of
    /// `SPEC_AGENT_PANE_PLACEMENT_FLOATING_2026_11_22.md`). Only for a Stop: the agent's pane and tab stay, so the
    /// panes have a tab to go back to; a closing pane or tab would take them with it.
    pub dock_floaters: bool,
    /// The pane comes back with its window: a session it holds on another computer keeps running there
    /// (`Controller::shutdown_keeping`) instead of ending with the pane.
    pub keeps_sessions: bool,
    /// The block goes with the agent, so what the person typed that srv still holds for it goes to the agent's message
    /// box first (`return_typed`). Not at app exit: the block stays, and so does what is stored on it.
    pub keep_typed: bool,
}

impl Policy {
    /// A pane, tab, window-tab or window closing: the agent and everything
    /// it runs, `Shell()` sessions included; claims stay until their lease
    /// expires, as before (spec §5).
    pub const fn close() -> Self {
        Self { cli: CliStop::Graceful, release_claims: false, stop_shell_sessions: true, stop_background: false, stop_container: true, close_drawers: false, dock_floaters: false, keeps_sessions: false, keep_typed: true }
    }
    /// A window closing whose contents are kept: as [`Policy::close`], but its panes come back.
    pub const fn keep_window() -> Self {
        Self { keeps_sessions: true, ..Self::close() }
    }
    /// `/quit`, `QuitSelf`, no-argument `ClosePane`: everything (spec §0).
    pub const fn quit() -> Self {
        Self { cli: CliStop::Graceful, release_claims: true, stop_shell_sessions: true, stop_background: false, stop_container: true, close_drawers: false, dock_floaters: false, keeps_sessions: false, keep_typed: true }
    }
    /// Shut down with the agent's programs kept: a Stop that keeps them, of an agent whose pane goes too, so its
    /// drawers close, no pane is docked beside it, and what the person typed goes to its message box.
    pub const fn shut_down_keeping() -> Self {
        Self { dock_floaters: false, close_drawers: true, keep_typed: true, ..Self::stop(true, false) }
    }
    /// Stop (`agent.stop`, `FleetBulkStop`): the CLI, and its background
    /// work only if asked: all of it then, its `Shell()` sessions too. Its
    /// claims go back to the pool (spec §5). The block and its drawers stay.
    pub const fn stop(graceful: bool, stop_background: bool) -> Self {
        Self { cli: CliStop::StopOnly { graceful }, release_claims: true, stop_shell_sessions: stop_background, stop_background, stop_container: false, close_drawers: false, dock_floaters: true, keeps_sessions: false, keep_typed: false }
    }
    /// The watchdog's max-runtime / idle stop: the CLI only, as it always
    /// has been. Its claims stay, since it may be restarted on the next
    /// message.
    pub const fn stop_cli_only(graceful: bool) -> Self {
        Self { cli: CliStop::StopOnly { graceful }, release_claims: false, stop_shell_sessions: false, stop_background: false, stop_container: false, close_drawers: false, dock_floaters: false, keeps_sessions: false, keep_typed: false }
    }
    /// Restart / controller replace: the CLI only; background tasks survive.
    pub const fn replace() -> Self {
        Self { cli: CliStop::Replace, release_claims: false, stop_shell_sessions: false, stop_background: false, stop_container: false, close_drawers: false, dock_floaters: false, keeps_sessions: false, keep_typed: false }
    }
    /// App exit: every agent closes gracefully and its `Shell()` sessions
    /// stop. Claims stay: the agent comes back with the app and its lease
    /// covers the gap (spec §5). Its panes come back too, so what they hold on other
    /// computers stays, also of a pane its window's close has detached a moment ago.
    pub const fn app_exit() -> Self {
        Self { cli: CliStop::Graceful, release_claims: false, stop_shell_sessions: true, stop_background: false, stop_container: true, close_drawers: false, dock_floaters: false, keeps_sessions: true, keep_typed: false }
    }
}

/// Setting: does Stop keep the agent's `run_in_background` tasks (dev
/// servers) running when the caller doesn't say? Per user, default `true`,
/// today's behaviour (spec §11 O2).
pub const SETTING_STOP_KEEPS_BACKGROUND: &str = "agent:stopkeepsbackground";

/// App exit's overall cap (spec §11 O3), the leftover-shell sweep included:
/// every agent closes concurrently under it. The launcher waits longer than
/// this for srv to exit on every quit (`SRV_EXIT_WAIT`, `quiesce_srv`), so
/// it force-kills srv only if the teardown overran.
pub const APP_EXIT_CAP: std::time::Duration = agentmux_common::process::SRV_APP_EXIT_CAP;

/// The grace the leftover-shell sweep gives its kill tasks. [reagent #1422 P2]
const SHELL_SWEEP_GRACE: std::time::Duration = std::time::Duration::from_millis(800);

/// What a teardown did, for the consumer's summary and the audit.
#[derive(Clone, Debug, Default, Serialize)]
pub struct TeardownReport {
    pub block_id: String,
    /// The agent's id, else its block id.
    pub agent: String,
    pub released_claims: usize,
    pub stopped_shells: usize,
    /// Cron jobs still targeting the agent (kept).
    pub crons_targeting: Vec<String>,
    /// Background tasks, and other programs it left running, stopped
    /// explicitly (Stop with `stop_background`).
    pub stopped_background: usize,
    /// Stop only: the CLI stop failed. Nothing else was touched (claims and
    /// background tasks stay), and [`stop`] returns this as its error.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_error: Option<String>,
    /// The container agent's container that was stopped, if any.
    pub stopped_container: Option<String>,
    /// Running Docker Compose containers from the agent's working directory,
    /// left running and reported (`compose_containers_left`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub containers_left: Vec<String>,
    /// Processes from `before` still running after the teardown and one more
    /// forced kill each (spec §6.2 step 8). Empty is the goal.
    pub survivors: Vec<agent_resources::ProcessEntry>,
    /// What the person typed that nothing had run, put in the agent's draft (`Policy::keep_typed`).
    #[serde(skip)]
    pub(crate) typed: super::return_typed::Returned,
    /// What it owned when the teardown began.
    pub before: AgentResources,
}

/// Every teardown and window close in flight. Each runs as its own task, so
/// a caller that stops waiting can't cut it short: an HTTP handler whose
/// client hung up (the host gives `CloseWindow` 2 s) or srv's servers
/// stopping on quit. [`app_exit`] waits for all of them.
static CLOSES: std::sync::LazyLock<tokio_util::task::TaskTracker> =
    std::sync::LazyLock::new(tokio_util::task::TaskTracker::new);

/// Run `fut` to completion as a tracked task, even if the caller is dropped
/// first; [`app_exit`] waits for it. `None` if it panicked.
pub(crate) async fn detached<T: Send + 'static>(fut: impl std::future::Future<Output = T> + Send + 'static) -> Option<T> {
    CLOSES.spawn(fut).await.ok()
}

/// Tear down every block in `block_ids` concurrently, under ONE deadline:
/// ten agents take one grace period, not ten. Each runs [`detached`].
pub async fn run_many(state: &AppState, block_ids: &[String], policy: Policy) -> Vec<TeardownReport> {
    let deadline = std::time::Instant::now() + blockcontroller::SHUTDOWN_GRACE;
    futures_util::future::join_all(block_ids.iter().map(|id| run_detached(state, id, policy, deadline, None))).await
}

async fn run_detached(state: &AppState, block_id: &str, policy: Policy, deadline: std::time::Instant, by_agentmux: Option<&str>) -> TeardownReport {
    let (st, id, why) = (state.clone(), block_id.to_string(), by_agentmux.map(String::from));
    let report = detached(async move { run_one(&st, &id, policy, deadline, why.as_deref()).await }).await;
    report.unwrap_or_else(|| {
        tracing::error!(block_id, "agent_teardown: teardown panicked");
        TeardownReport { agent: block_id.to_string(), block_id: block_id.to_string(), ..Default::default() }
    })
}

/// [`run_many`] for one block.
pub async fn run(state: &AppState, block_id: &str, policy: Policy) -> TeardownReport {
    run_many(state, std::slice::from_ref(&block_id.to_string()), policy)
        .await
        .pop()
        .unwrap_or_default()
}

/// [`Policy::stop_cli_only`]'s entry, for callers with no `AppState` (the
/// watchdog, the pane's `AgentStop` command): `controller.stop()` only.
/// Errors with `NOT_RUNNING` when the block has no controller.
pub fn stop_now(block_id: &str, graceful: bool) -> Result<(), String> {
    debug_assert!(matches!(Policy::stop_cli_only(graceful).cli, CliStop::StopOnly { .. }));
    let ctrl = blockcontroller::get_controller(block_id)
        .ok_or_else(|| format!("NOT_RUNNING: no controller for block {block_id}"))?;
    ctrl.stop(graceful, blockcontroller::STATUS_DONE)?;
    // Its background browser sessions close with it, as for a full stop.
    crate::server::browser_session_close::close_for_stop(block_id);
    Ok(())
}

/// Somebody is stopping the agent in `block_id`: the message of the turn in flight is not started again.
pub fn end_turn_for_stop(block_id: &str) {
    if let Some(ctrl) = blockcontroller::get_controller(block_id) {
        ctrl.end_turn_for_stop();
    }
}

/// [`stop_now`] for a stop somebody asked for ([`end_turn_for_stop`]).
pub fn stop_asked_now(block_id: &str, graceful: bool) -> Result<(), String> {
    end_turn_for_stop(block_id);
    stop_now(block_id, graceful)
}

/// Stop (`agent.stop`, `FleetBulkStop`, a deferred `Stop` action):
/// [`Policy::stop`]. `stop_background` is the caller's answer to "also stop
/// its background tasks?"; `None` takes the user's setting
/// ([`SETTING_STOP_KEEPS_BACKGROUND`]). Errors with `NOT_RUNNING` when the
/// block has no controller, as `agent.stop` always has.
pub async fn stop(state: &AppState, block_id: &str, graceful: bool, stop_background: Option<bool>) -> Result<TeardownReport, String> {
    // Said before the run ends, so the turn end it causes is never judged or continued.
    crate::backend::user_stop::note_user_stop(block_id);
    end_run(state, block_id, stop_policy(state, graceful, stop_background), None).await
}

/// The first half of a Shut down that keeps the agent's programs ([`Policy::shut_down_keeping`]): the agent stops, and its
/// block is still where it was.
pub async fn stop_keeping_programs(state: &AppState, block_id: &str) -> Result<TeardownReport, String> {
    crate::backend::user_stop::note_user_stop(block_id);
    end_run(state, block_id, Policy::shut_down_keeping(), None).await
}

/// [`stop`] as AgentMux decides it by itself (`why`): a restart does not resume the agent either,
/// but nobody chose to have it off, so a message may start it again.
pub async fn stop_by_agentmux(state: &AppState, block_id: &str, why: &str) -> Result<TeardownReport, String> {
    let tracker = blockcontroller::get_controller(block_id).and_then(|c| c.turn_tracker());
    if let Some(tracker) = &tracker {
        tracker.note_agentmux_stop(true);
    }
    // Read before the stop: a start that comes in during it registers anew, and that must stay.
    let stopped = state.reactive_handler.get_agent_by_block(block_id).map(|r| r.registration_nonce);
    let report = end_run(state, block_id, stop_policy(state, true, None), Some(why)).await.inspect_err(|_| {
        if let Some(tracker) = &tracker {
            tracker.note_agentmux_stop(false);
        }
    })?;
    forget_registration(state, block_id, stopped);
    Ok(report)
}

/// An agent AgentMux stopped keeps no registration, so what is sent to it meets the rules for a stopped agent.
/// `stopped` is the stopped run's registration: only that one, or one with no number (0), is removed.
pub(crate) fn forget_registration(state: &AppState, block_id: &str, stopped: Option<u64>) {
    let nonce = stopped.unwrap_or(0);
    if nonce != 0 {
        state.reactive_handler.unregister_block_if_nonce(block_id, nonce);
    } else if state.reactive_handler.get_agent_by_block(block_id).is_some_and(|r| r.registration_nonce == 0) {
        state.reactive_handler.unregister_block(block_id);
    }
    let data_dir = crate::backend::base::get_mux_data_dir();
    crate::backend::reactive::registry::remove_for_block(&data_dir, block_id, Some(nonce));
    crate::backend::reactive::registry::remove_shared_for_block_from_env(block_id, Some(nonce));
}

/// [`Policy::stop`], with the user's setting where the caller doesn't say.
fn stop_policy(state: &AppState, graceful: bool, stop_background: Option<bool>) -> Policy {
    Policy::stop(graceful, stop_background.unwrap_or_else(|| !stop_keeps_background(state)))
}

/// A stop, with the agent recorded as wanted stopped (`stop_cli`), so a restart does not resume it.
async fn end_run(
    state: &AppState,
    block_id: &str,
    policy: Policy,
    by_agentmux: Option<&str>,
) -> Result<TeardownReport, String> {
    if blockcontroller::get_controller(block_id).is_none() {
        return Err(format!("NOT_RUNNING: no controller for block {block_id}"));
    }
    let deadline = std::time::Instant::now() + blockcontroller::SHUTDOWN_GRACE;
    let report = run_detached(state, block_id, policy, deadline, by_agentmux).await;
    match report.stop_error {
        Some(e) => Err(e),
        None => Ok(report),
    }
}

/// Record the agent as wanted stopped and stop its CLI; a stop that fails leaves it wanted as it was. In one go, and not
/// earlier in the teardown: a turn that the old CLI still begins would count as begun after the stop.
fn stop_cli(state: &AppState, block_id: &str, graceful: bool, by_agentmux: Option<&str>) -> Result<(), String> {
    use crate::server::app_api::agent_attach::{begin_stop, tell_the_board, undo_stop};
    let before = begin_stop(state, block_id, by_agentmux);
    let how = if by_agentmux.is_none() { stop_asked_now } else { stop_now };
    how(block_id, graceful).inspect_err(|_| undo_stop(state, block_id, before))?;
    tell_the_board(state);
    Ok(())
}

fn stop_keeps_background(state: &AppState) -> bool {
    state
        .config_watcher
        .get_settings()
        .extra
        .get(SETTING_STOP_KEEPS_BACKGROUND)
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}

/// Drop a block's controller and process tracker at once, with no graceful
/// phase: for a controller that isn't an agent to wind down (a PtyShell
/// drawer the user closed, a `/btw` throwaway, a spawn being rolled back) and
/// as the backstop after a close that already ran the teardown (idempotent;
/// finds nothing left).
pub fn discard(block_id: &str) {
    blockcontroller::delete_controller(block_id);
}

/// The replace policy's entry, for `resync_controller` (synchronous, below
/// the saga layer, and already holding the old controller): stop its own CLI
/// process only (`Policy::replace`).
pub fn replace_now(ctrl: &dyn blockcontroller::Controller) -> Result<(), String> {
    debug_assert!(matches!(Policy::replace().cli, CliStop::Replace));
    ctrl.stop_for_replace(blockcontroller::STATUS_DONE)
}

/// Take out the controller of an agent that left a pane, before another agent is given it: its own process is asked to
/// exit, and this resolves once it has. What it left running stays, as on a replace: the process tracker is kept.
pub async fn end_left_behind(block_id: &str) {
    let Some(ctrl) = blockcontroller::take_controller(block_id) else { return };
    // A shell's stop takes its whole process tree; its replace ends only the shell's own process.
    if matches!(ctrl.controller_type(), blockcontroller::BLOCK_CONTROLLER_SHELL | blockcontroller::BLOCK_CONTROLLER_CMD) {
        let _ = replace_now(ctrl.as_ref());
        return;
    }
    let deadline = std::time::Instant::now() + blockcontroller::SHUTDOWN_GRACE;
    detached(async move { ctrl.shutdown(deadline).await }).await;
}

/// App exit (`main.rs`, after the servers stop): tear down every live agent
/// with `Policy::app_exit()`, concurrently, and wait for every close already
/// in flight, all under [`APP_EXIT_CAP`]. Then stop any `Shell()` session left
/// over (one whose agent is already gone, or whose teardown hit the cap).
/// Returns how many controllers it closed.
pub async fn app_exit(state: &AppState) -> usize {
    // Durable SSH panes detach rather than end their sessions: they live on
    // on their hosts for the next start to reattach (durable_ssh.rs).
    crate::backend::blockcontroller::durable_ssh::note_app_exiting();
    let all: Vec<String> = blockcontroller::get_all_controllers().into_keys().collect();
    // A drawer is closed by its parent's teardown (`close_sub_blocks`); listing
    // it here too would run two teardowns of one block at once.
    let ids = {
        let (st, ids) = (state.clone(), all.clone());
        tokio::task::spawn_blocking(move || without_sub_blocks(&st, ids)).await.unwrap_or(all)
    };
    let cap = APP_EXIT_CAP.saturating_sub(SHELL_SWEEP_GRACE);
    // Before the close interrupts them: the next start tells these agents to
    // carry on (`upgrade_notice`).
    record_turns_in_flight(state, &ids).await;
    // And which parked agents are running, for the restart resume to bring back whatever their last turn.
    crate::server::restart_resume::record_running_at_exit(state, &ids).await;
    // And what they left running in the background, which goes with their panes. A stop with no window has no
    // quit save to record it.
    crate::backend::background_work::record_stopping().await;
    // Before the close: the queue goes with the controller.
    ids.iter().for_each(|id| super::return_typed::return_queued_at_quit(state, id));
    let all_closed = async {
        run_many(state, &ids, Policy::app_exit()).await;
        // And every close already in flight: its controller has left the
        // registry, so the list above doesn't have it (a window closed just
        // before the quit, whose host stopped waiting for the reply).
        CLOSES.close();
        CLOSES.wait().await;
    };
    if tokio::time::timeout(cap, all_closed).await.is_err() {
        tracing::warn!(agents = ids.len(), "app exit: teardown hit the cap; the launcher's backstop takes the rest");
    }
    // And for a pane with no controller left, whose window never closed.
    super::queued_copy::blocks().iter().for_each(|id| super::return_typed::return_queued_at_quit(state, id));
    // The person's terminals are closed too: their programs with windows go on after the app (`left_running`).
    release_persons_terminals(state);
    // The kill tasks run taskkill/killpg asynchronously; give them a brief
    // grace to complete before srv exits. [reagent #1422 P2]
    let live = state.shell_sessions.stop_all();
    if live > 0 {
        tracing::info!(count = live, "app exit: stopping leftover persistent shells");
        tokio::time::sleep(SHELL_SWEEP_GRACE).await;
    }
    ids.len()
}

/// Closes the person's terminals for the app's exit, so that their programs with windows go on. One still registered
/// (the cap was hit, or it opened after the list was made) is taken out first: ending its shell would otherwise run
/// close-on-exit, which deletes the pane from the layout, and it is to be there at the next start.
pub(crate) fn release_persons_terminals(state: &AppState) {
    for block_id in state.process_tracker.persons_terminals() {
        drop(blockcontroller::take_controller(&block_id));
    }
    state.process_tracker.release_persons_terminals();
}

/// Add the agents with a turn running among the panes in `ids` to the list the
/// next start tells to carry on (`upgrade_notice::record_interrupted`). A GUI
/// quit has closed most of them already (`note_turn_cut_off_by_quit`), so this
/// catches what is left when srv exits on its own. It only adds: none running
/// leaves the list as it is. Nothing here can fail the exit.
async fn record_turns_in_flight(state: &AppState, ids: &[String]) {
    let controllers = blockcontroller::get_all_controllers();
    let busy: Vec<String> = ids
        .iter()
        .filter(|id| controllers.get(*id).is_some_and(|c| c.get_runtime_status().turn_active))
        .cloned()
        .collect();
    let st = state.clone();
    let agents = tokio::task::spawn_blocking(move || {
        distinct_agents(busy.iter().filter_map(|id| {
            let block = st.mstore.get::<crate::backend::obj::Block>(id).ok().flatten()?;
            Some(crate::backend::obj::meta_get_string(&block.meta, "agentId", ""))
        }))
    })
    .await
    .unwrap_or_default();
    if let Some(paths) = agentmux_common::DataPaths::from_env() {
        crate::backend::upgrade_notice::record_interrupted(&paths.instance_dir, &agents, agentmux_common::time::now_ms());
    }
    if !agents.is_empty() {
        tracing::info!(count = agents.len(), "app exit: agents with a turn in flight recorded");
    }
}

/// A quit is closing the windows (the GUI saved its session record a moment
/// ago) and the agent in `block_id` has a turn running that the close is about
/// to interrupt: keep it for the next start to tell it to carry on. The windows
/// close before srv exits, so by `app_exit` these agents are already gone.
async fn note_turn_cut_off_by_quit(state: &AppState, block_id: &str) {
    let st = state.clone();
    let id = block_id.to_string();
    let agent = tokio::task::spawn_blocking(move || {
        if !crate::server::service::session_closed::quit_under_way(&st.mstore) {
            return None;
        }
        let block = st.mstore.get::<crate::backend::obj::Block>(&id).ok().flatten()?;
        distinct_agents([crate::backend::obj::meta_get_string(&block.meta, "agentId", "")]).pop()
    })
    .await
    .ok()
    .flatten();
    if let (Some(agent), Some(paths)) = (agent, agentmux_common::DataPaths::from_env()) {
        crate::backend::upgrade_notice::record_interrupted(&paths.instance_dir, &[agent], agentmux_common::time::now_ms());
    }
}

/// The agent ids in `ids`, each once, none empty (a pane that is no agent's
/// has none).
fn distinct_agents(ids: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut agents: Vec<String> = ids.into_iter().map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect();
    agents.sort();
    agents.dedup();
    agents
}

/// `ids` minus any that is a sub-block (PtyShell drawer) of another block in
/// it. Store reads: call off the async workers.
pub(crate) fn without_sub_blocks(state: &AppState, ids: Vec<String>) -> Vec<String> {
    let subs: std::collections::HashSet<String> = ids
        .iter()
        .filter_map(|id| state.mstore.get::<crate::backend::obj::Block>(id).ok().flatten())
        .flat_map(|b| b.subblockids.unwrap_or_default())
        .collect();
    ids.into_iter().filter(|id| !subs.contains(id)).collect()
}

async fn run_one(state: &AppState, block_id: &str, policy: Policy, deadline: std::time::Instant, by_agentmux: Option<&str>) -> TeardownReport {
    let started = std::time::Instant::now();
    // Identity and inventory while the block is still registered (step 2).
    let who = AgentIdentity::of(state, block_id);
    // Store reads (SQLite) off the async workers: a bulk close runs this
    // for every block at once.
    let before = {
        let (st, id) = (state.clone(), block_id.to_string());
        tokio::task::spawn_blocking(move || agent_resources::snapshot(&st, &id))
            .await
            .unwrap_or_default()
    };
    let mut report = TeardownReport {
        block_id: block_id.to_string(),
        agent: who.label(block_id),
        before: before.clone(),
        ..Default::default()
    };

    // Before the stop: what is told apart from what a new CLI of the agent's runs.
    let cli = policy.stop_background.then(|| super::end_leftovers::StoppedCli::of(&state.process_tracker, block_id));

    let only_leftovers = is_about_leftovers(state, block_id, &policy).await;

    // Stop: the CLI first. If it fails the agent is still running, so its
    // claims and background tasks must stay too (ReAgent P1 on #4174).
    let asked_at_ms = agentmux_common::time::now_ms();
    let mut kept = None;
    if let CliStop::StopOnly { graceful } = policy.cli {
        kept = keep_waiting_typed(state, &policy, block_id);
        if let Err(e) = stop_cli(state, block_id, graceful, by_agentmux) {
            tracing::warn!(block_id = %block_id, error = %e, "agent_teardown: stop failed; nothing else touched");
            report.stop_error = Some(e);
            return report;
        }
    }
    let stopped = StoppedAgent::note(block_id, &policy, &before, asked_at_ms);

    // Step 3: non-process resources, so nothing new reaches a dying agent.
    release_resources(state, &who, &policy, &mut report).await;

    if policy.stop_background {
        report.stopped_background = stop_background_tasks(&before).await;
        if let (CliStop::StopOnly { .. }, Some(cli)) = (policy.cli, cli) {
            end_leftovers(state, &mut report, stopped, cli, only_leftovers.then_some(deadline)).await;
        }
    }

    close_drawers_without_a_pane(state, &policy, only_leftovers, &before, deadline).await;

    match policy.cli {
        CliStop::StopOnly { .. } => keep_left_typed(state, block_id, kept, &mut report).await, // stopped first, above
        CliStop::Replace => {
            if let Some(ctrl) = blockcontroller::get_controller(block_id) {
                if let Err(e) = replace_now(ctrl.as_ref()) {
                    tracing::debug!(block_id = %block_id, error = %e, "agent_teardown: replace");
                }
            }
        }
        CliStop::Graceful => {
            let kept = keep_waiting_typed(state, &policy, block_id);
            // PtyShell drawers first (spec §6.6), so teardown doesn't depend on
            // the pane being mounted to send `deletesubblock`.
            close_sub_blocks(state, &before.sub_blocks, deadline).await;
            // A block the close would have kept, deleted all the same (a second block of its agent, or a failed park):
            // its view's unregister was ignored, so what was filed under its names goes here.
            let dropped = if policy == Policy::close() && super::park_agents::keeps_block(state, block_id) {
                state.reactive_handler.names_for_block(block_id)
            } else {
                Vec::new()
            };
            report.survivors = close_cli(state, block_id, &who, &before, policy.keeps_sessions, deadline, started).await;
            keep_left_typed(state, block_id, kept, &mut report).await;
            super::park_agents::forget_unheld_names(state, &dropped);
            if policy.stop_container {
                report.stopped_container = stop_container(state, block_id, &before, deadline).await;
            }
            report.containers_left = compose_containers_left(state, block_id, &before, deadline).await;
        }
    }
    report
}

/// What waited for the agent, in its message box now, and the controller that says once the process is gone what that
/// was given and never began with. `None` where the policy keeps nothing.
type KeptTyped = Option<(Option<std::sync::Arc<dyn blockcontroller::Controller>>, super::return_typed::Returned)>;

/// To be asked before the CLI is ended: its queue goes with it.
fn keep_waiting_typed(state: &AppState, policy: &Policy, block_id: &str) -> KeptTyped {
    policy.keep_typed.then(|| {
        let waited = super::return_typed::return_waiting_typed(state, block_id);
        (blockcontroller::get_controller(block_id), waited)
    })
}

/// The rest of [`keep_waiting_typed`], once the CLI is ended.
async fn keep_left_typed(state: &AppState, block_id: &str, kept: KeptTyped, report: &mut TeardownReport) {
    if let Some((ctrl, waited)) = kept {
        report.typed = super::return_typed::return_left_by_process(state, block_id, ctrl, waited).await;
    }
}

/// The agent's claims, floating panes and shell sessions, as `policy` has it.
async fn release_resources(state: &AppState, who: &AgentIdentity, policy: &Policy, report: &mut TeardownReport) {
    let block_id = report.block_id.clone();
    if policy.release_claims {
        let reason = if matches!(policy.cli, CliStop::StopOnly { .. }) { "agent stopped" } else { "agent quit" };
        let (released, crons, given_up) = release_claims_and_list_crons(state, who, reason).await;
        crate::server::agent_status_handlers::claims_given_up(state, &block_id, &given_up).await;
        report.released_claims = released;
        report.crons_targeting = crons;
    }
    if let (true, Some(uid)) = (policy.dock_floaters, who.uid.as_deref()) {
        // Its background sessions close with it: the dock below takes only the floaters the person sees.
        crate::server::browser_session_close::close_for_stop(&block_id);
        crate::server::pane_dock::dock_all(state, uid, &block_id).await;
    }
    if policy.stop_shell_sessions {
        report.stopped_shells = report
            .before
            .shell_sessions
            .iter()
            .filter(|s| state.shell_sessions.stop(&s.shell_id))
            .count();
    }
}

/// Whether `policy` is a stop with background work of an agent that is stopped already: it is about what that agent left
/// running. Asked before the stop, which records the agent as stopped.
async fn is_about_leftovers(state: &AppState, block_id: &str, policy: &Policy) -> bool {
    let stops_background = policy.stop_background && matches!(policy.cli, CliStop::StopOnly { .. });
    stops_background && of_block(state, block_id, crate::server::left_running::is_stopped).await
}

/// Closes the drawers of an agent whose block stays while its pane goes, or is gone: nothing would show them.
async fn close_drawers_without_a_pane(state: &AppState, policy: &Policy, only_leftovers: bool, before: &AgentResources, deadline: std::time::Instant) {
    let has_no_pane = crate::server::app_api::agent_block::is_parked;
    if policy.close_drawers || (only_leftovers && of_block(state, &before.block_id, has_no_pane).await) {
        close_sub_blocks(state, &before.sub_blocks, deadline).await;
    }
}

/// Ends what the tracker of a stopped agent lists, and its rows. With `container_deadline` its container is only there for
/// what the agent left in it, and stops too.
async fn end_leftovers(
    state: &AppState,
    report: &mut TeardownReport,
    mut stopped: StoppedAgent,
    cli: super::end_leftovers::StoppedCli,
    container_deadline: Option<std::time::Instant>,
) {
    let block_id = report.block_id.clone();
    report.stopped_background += super::end_leftovers::end_all(&state.process_tracker, &block_id, cli).await;
    if let Some(deadline) = container_deadline {
        report.stopped_container = stop_container(state, &block_id, &report.before, deadline).await;
        stopped.ends_all |= report.stopped_container.is_some();
    }
    stopped.end_rows(state, &block_id).await;
}

async fn of_block(state: &AppState, block_id: &str, is: fn(&crate::backend::obj::Block) -> bool) -> bool {
    let (st, id) = (state.clone(), block_id.to_string());
    tokio::task::spawn_blocking(move || st.mstore.get::<crate::backend::obj::Block>(&id).ok().flatten().is_some_and(|b| is(&b))).await.unwrap_or(false)
}

/// Stop a container agent's container (spec §6.7), unless another live pane
/// runs the same agent in it. Docker's own SIGTERM → SIGKILL grace is bounded
/// by what's left of the teardown's deadline.
async fn stop_container(
    state: &AppState,
    block_id: &str,
    before: &AgentResources,
    deadline: std::time::Instant,
) -> Option<String> {
    let name = before.container.clone()?;
    let shared = {
        let (st, id, n) = (state.clone(), block_id.to_string(), name.clone());
        tokio::task::spawn_blocking(move || agent_resources::container_shared(&st, &id, &n)).await.unwrap_or(true)
    };
    if shared {
        tracing::info!(block_id = %block_id, container = %name, "agent_teardown: container still in use; kept");
        return None;
    }
    let cm = state.container_manager.get().await?;
    let grace = deadline.saturating_duration_since(std::time::Instant::now()).as_secs().max(1) as i64;
    match cm.stop(&name, grace).await {
        Ok(()) => {
            publish_shutdown(state, block_id, "container", format!("stopped container {name}"), ShutdownExtra::default());
            Some(name)
        }
        // The name is reserved when the agent is made, but the container is created only after its sign-in: an agent that was
        // never signed in has none, and stopping nothing is not a failure.
        Err(e) if container_is_missing(&e) => {
            tracing::info!(block_id = %block_id, container = %name, "agent_teardown: no such container (never created, or already gone); nothing to stop");
            None
        }
        Err(e) => {
            tracing::warn!(block_id = %block_id, container = %name, error = %e, "agent_teardown: container stop failed");
            None
        }
    }
}

/// Whether the daemon answered that the container does not exist.
fn container_is_missing(e: &crate::backend::container::ContainerError) -> bool {
    matches!(e, crate::backend::container::ContainerError::Docker(bollard::errors::Error::DockerResponseServerError { status_code: 404, .. }))
}

#[cfg(test)]
mod container_missing_tests {
    use super::container_is_missing;
    use crate::backend::container::ContainerError;

    #[test]
    fn only_a_404_from_the_daemon_means_the_container_is_not_there() {
        let docker = |status_code| ContainerError::Docker(bollard::errors::Error::DockerResponseServerError { status_code, message: "No such container: agentmux-x".to_string() });
        assert!(container_is_missing(&docker(404)));
        assert!(!container_is_missing(&docker(500)));
        assert!(!container_is_missing(&ContainerError::NotAvailable("no daemon".to_string())));
    }
}

/// Running Docker Compose containers started from the agent's working
/// directory (`docker compose up -d`): they belong to the Docker daemon, not
/// the agent's process tree, so no tracker ends them. Reported, not stopped:
/// a person may be using them too. Skipped when the agent works in `/` or
/// the home directory, where every project would match.
async fn compose_containers_left(
    state: &AppState,
    block_id: &str,
    before: &AgentResources,
    deadline: std::time::Instant,
) -> Vec<String> {
    let dir = std::path::PathBuf::from(&before.cwd);
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(std::path::PathBuf::from);
    if before.cwd.is_empty() || dir.parent().is_none() || home.as_deref() == Some(dir.as_path()) {
        return Vec::new();
    }
    let Some(cm) = state.container_manager.get().await else { return Vec::new() };
    // A daemon that accepts but never answers must not hold up the close.
    let wait = deadline.saturating_duration_since(std::time::Instant::now()).max(std::time::Duration::from_secs(1));
    let names = match tokio::time::timeout(wait, cm.running_compose_containers_under(&dir)).await {
        Ok(Ok(names)) => names,
        Ok(Err(e)) => {
            tracing::warn!(block_id = %block_id, error = %e, "agent_teardown: listing Compose containers failed");
            return Vec::new();
        }
        Err(_) => {
            tracing::warn!(block_id = %block_id, "agent_teardown: Docker didn't list Compose containers in time");
            return Vec::new();
        }
    };
    for name in &names {
        publish_shutdown(
            state,
            block_id,
            "container",
            format!("container {name} (Docker Compose, in this agent's folder) is still running"),
            ShutdownExtra { container: Some(name.clone()), outcome: Some("left".into()), ..Default::default() },
        );
    }
    names
}

/// An agent whose CLI has just been stopped.
struct StoppedAgent {
    at_ms: i64,
    /// The stop ends everything the agent had started.
    ends_all: bool,
}

impl StoppedAgent {
    fn note(block_id: &str, policy: &Policy, before: &AgentResources, asked_at_ms: i64) -> Self {
        // What the agent runs in a container is not ended here, and is looked for there (`background_task_container_sweep`).
        let ends_all = policy.stop_background && matches!(policy.cli, CliStop::StopOnly { .. }) && before.container.is_none();
        if ends_all {
            crate::backend::background_task_sweep::background_work_ended(block_id, asked_at_ms);
        }
        Self { at_ms: agentmux_common::time::now_ms(), ends_all }
    }

    /// Ends what is recorded of the background calls that the stop has ended: the CLI that would have said so is gone.
    async fn end_rows(self, state: &AppState, block_id: &str) {
        let (st, id) = (state.clone(), block_id.to_string());
        let rows = move || crate::backend::background_task_sweep::after_a_stop(&st.mstore, &st.broker, &id, self.at_ms, self.ends_all);
        let _ = tokio::task::spawn_blocking(rows).await;
    }
}

/// Stop the agent's running `run_in_background` tasks, each with its process
/// tree, after re-checking each PID is still that task. Returns how many.
async fn stop_background_tasks(before: &AgentResources) -> usize {
    if before.background_tasks.is_empty() {
        return 0;
    }
    let tasks = before.background_tasks.clone();
    tokio::task::spawn_blocking(move || {
        let pids = agent_resources::live_background_pids(&tasks);
        for pid in &pids {
            tracing::info!(pid, "agent_teardown: stopping a background task");
            agentmux_common::process::kill_process_group(*pid);
        }
        pids.len()
    })
    .await
    .unwrap_or(0)
}

/// Close a parent's sub-blocks (PtyShell drawers) the way a pane closes,
/// concurrently and under the parent's deadline.
async fn close_sub_blocks(state: &AppState, sub_blocks: &[String], deadline: std::time::Instant) {
    if sub_blocks.is_empty() {
        return;
    }
    let subs = sub_blocks.iter().map(|id| Box::pin(run_one(state, id, Policy::close(), deadline, None)));
    futures_util::future::join_all(subs).await;
    // Their processes are gone. Nothing deletes a drawer's record through a
    // close saga's `finish_close`, so lift the respawn guard here: if the
    // parent's close then fails, its drawer can be reopened.
    for id in sub_blocks {
        blockcontroller::unmark_closing(id);
    }
}

/// The process of a closing pane: interrupt its turn, ask it to exit, force it at `deadline`. With `keeps_sessions` a session it
/// holds on another computer is left running there; without, one that nothing holds here any more is ended too. Answers the
/// controller's type (empty when there was none) and how it went.
async fn end_controller(
    state: &AppState,
    block_id: &str,
    ctrl: Option<std::sync::Arc<dyn blockcontroller::Controller>>,
    keeps_sessions: bool,
    deadline: std::time::Instant,
) -> (String, blockcontroller::StopOutcome) {
    match ctrl {
        Some(ctrl) => {
            if ctrl.get_runtime_status().turn_active {
                publish_shutdown(state, block_id, "interrupt", "turn interrupted".into(), ShutdownExtra::default());
                note_turn_cut_off_by_quit(state, block_id).await;
            }
            let outcome = if keeps_sessions { ctrl.shutdown_keeping(deadline) } else { ctrl.shutdown(deadline) }.await;
            (ctrl.controller_type().to_string(), outcome)
        }
        None => {
            if !keeps_sessions {
                super::durable_sessions::end_left_behind(state, block_id);
            }
            (String::new(), blockcontroller::StopOutcome::NotRunning)
        }
    }
}

/// The per-agent close (`SPEC_AGENT_PANE_CLOSE_GRACEFUL_SHUTDOWN_2026_09_18.md`
/// §4.2), then the verify step (agent teardown spec §6.2 step 8). Returns the
/// survivors.
async fn close_cli(
    state: &AppState,
    block_id: &str,
    who: &AgentIdentity,
    before: &AgentResources,
    keeps_sessions: bool,
    deadline: std::time::Instant,
    started: std::time::Instant,
) -> Vec<agent_resources::ProcessEntry> {
    let label = if who.agent_id.is_empty() { "agent".to_string() } else { who.agent_id.clone() };
    // 1. Stop routing input: no respawn (resync_controller refuses), no
    //    jekt/muxbus delivery, and — once out of CONTROLLER_REGISTRY — no
    //    AgentInput either.
    blockcontroller::mark_closing(block_id);
    state.reactive_handler.unregister_block(block_id);
    // A container's pre-start has no controller: end it before the container is stopped below.
    crate::server::agent_handlers::container_turn::cancel_prestart(block_id);
    let ctrl = blockcontroller::take_controller(block_id);
    // 2–4. End the turn, ask the process to exit, force-kill at the deadline;
    //      resolves once it has actually exited.
    let (controller_type, outcome) = end_controller(state, block_id, ctrl, keeps_sessions, deadline).await;
    let (step, text, extra) = exit_line(&label, &outcome, started.elapsed());
    publish_shutdown(state, block_id, step, text, extra);
    // 4b. What it started gets the same chance: SIGTERM to its whole tree,
    //     then a short wait, before the release below kills what's left.
    terminate_members(state, block_id, deadline).await;
    let ending = release_processes(state, block_id, before);
    // 5b. Verify: everything in the snapshot that was to end is gone, else
    //     force it once more and report what's left.
    let mut survivors = verify_gone(&ending, &state.process_tracker).await;
    for p in &survivors {
        publish_shutdown(
            state,
            block_id,
            "survivor",
            format!("still running: {} (pid {})", short_command(&p.command), p.pid),
            process_extra(p.pid, &p.command, "survived"),
        );
    }
    // 5c. What still carries the agent's env tag got out of its tracker
    //     (started through systemd or launchd, or a best-effort miss).
    //     Reported, not killed: it may be an app the agent opened for the user.
    for p in escaped(block_id, &survivors, before.container.is_some()).await {
        if state.process_tracker.was_left_running(p.pid) {
            continue;
        }
        publish_shutdown(
            state,
            block_id,
            "survivor",
            format!("still running, outside the agent's tracking: {} (pid {})", short_command(&p.command), p.pid),
            process_extra(p.pid, &p.command, "escaped"),
        );
        survivors.push(p);
    }
    blockcontroller::mark_closing_stopped(block_id);
    crate::backend::host_grant::revoke_credentials(block_id);
    // Any AWS sessions srv minted for this agent leave memory with its container. They are keyed by the agent token's
    // uid (the bound instance), which a block launched from a template does not carry in `agentId`: drop both.
    let sessions = crate::identity::aws_broker::sessions::global();
    if let Some(uid) = crate::backend::agent_resolve::uid_for_block(&state.mstore, block_id) {
        sessions.revoke_agent(&uid);
    }
    if let Some(block) = state.mstore.get::<crate::backend::obj::Block>(block_id).ok().flatten() {
        let agent = crate::backend::obj::meta_get_string(&block.meta, "agentId", "");
        if !agent.is_empty() {
            sessions.revoke_agent(&agent);
        }
    }
    // 6. Save final state.
    save_final_state(state, block_id);
    publish_shutdown(state, block_id, "saved", "conversation saved".into(), ShutdownExtra::default());
    publish_shutdown(state, block_id, "done", "closing".into(), ShutdownExtra::default());
    tracing::info!(
        block_id = %block_id,
        controller_type = %controller_type,
        outcome = outcome.as_str(),
        elapsed_ms = started.elapsed().as_millis() as u64,
        survivors = survivors.len(),
        "agent_shutdown"
    );
    survivors
}

/// Step 5 of [`close_cli`]: release the block's processes and say what that
/// ended. Returns what was to end, for the verify step.
fn release_processes(state: &AppState, block_id: &str, before: &AgentResources) -> Vec<agent_resources::ProcessEntry> {
    // 5. Only now drop the process tracker — anything the agent itself
    //    started dies with it, but the agent got to exit first. Whatever is
    //    still alive at this point is what the release kills.
    let alive: std::collections::HashSet<u32> =
        state.process_tracker.list_block(block_id).into_iter().map(|p| p.pid).collect();
    // From a terminal the person opened, this leaves the programs with windows running: what it left is no survivor,
    // to be ended below or listed.
    state.process_tracker.remove(block_id);
    blockcontroller::release_block_processes(block_id);
    let ending: Vec<_> = before.processes.iter().filter(|p| !state.process_tracker.was_left_running(p.pid)).cloned().collect();
    for p in &ending {
        let killed = alive.contains(&p.pid);
        publish_shutdown(
            state,
            block_id,
            "process",
            process_line(&p.command, p.pid, killed),
            process_extra(p.pid, &p.command, if killed { "killed" } else { "stopped" }),
        );
    }
    ending
}

/// The longest wait after SIGTERM to what an agent started; never past the
/// teardown's deadline.
const MEMBERS_GRACE_MAX: std::time::Duration = std::time::Duration::from_secs(2);

/// Ask everything in the block's tree to exit and wait until it has, or the
/// grace passes. Returns at once where the tracker has no graceful signal
/// (Windows), nothing is left, or the deadline has passed (the release's
/// kill follows straight away).
async fn terminate_members(state: &AppState, block_id: &str, deadline: std::time::Instant) {
    let grace = deadline.saturating_duration_since(std::time::Instant::now()).min(MEMBERS_GRACE_MAX);
    if grace.is_zero() {
        return;
    }
    let registry = state.process_tracker.clone();
    let id = block_id.to_string();
    let count = move || {
        let (r, id) = (registry.clone(), id.clone());
        tokio::task::spawn_blocking(move || r.member_count(&id))
    };
    if count().await.unwrap_or(0) == 0 {
        return;
    }
    let (r, id) = (state.process_tracker.clone(), block_id.to_string());
    if !tokio::task::spawn_blocking(move || r.terminate(&id)).await.unwrap_or(false) {
        return;
    }
    let until = std::time::Instant::now() + grace;
    while std::time::Instant::now() < until {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        if count().await.unwrap_or(0) == 0 {
            return;
        }
    }
}

/// Live processes tagged with `block_id` (`process_tracker::scan`) that
/// aren't already in `known`. Two scans [`ESCAPE_SETTLE`] apart: one the
/// tracker's kill is still ending shows in the first only.
///
/// A container agent has none on the host: its processes carry the same tag, and Linux shows them to this scan under host
/// pids until the container is stopped, which is what ends them (a later step), so they are no survivors to report.
async fn escaped(block_id: &str, known: &[agent_resources::ProcessEntry], in_container: bool) -> Vec<agent_resources::ProcessEntry> {
    if in_container {
        return Vec::new();
    }
    let scan = |id: String| async move {
        tokio::task::spawn_blocking(move || crate::backend::process_tracker::scan::tagged(&id))
            .await
            .unwrap_or_default()
    };
    let first = scan(block_id.to_string()).await;
    if first.is_empty() {
        return Vec::new();
    }
    tokio::time::sleep(ESCAPE_SETTLE).await;
    scan(block_id.to_string())
        .await
        .into_iter()
        .filter(|p| first.iter().any(|f| f.pid == p.pid && f.started_at_ms == p.started_at_ms))
        .filter(|p| !known.iter().any(|k| k.pid == p.pid))
        .map(|p| agent_resources::ProcessEntry { pid: p.pid, command: p.command, started_at_ms: p.started_at_ms })
        .collect()
}

const ESCAPE_SETTLE: std::time::Duration = std::time::Duration::from_millis(300);

/// How long the verify step waits for the tracker's release to take effect,
/// before and after its one forced kill per survivor.
const VERIFY_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);

/// Spec §6.2 step 8: wait for every process in the snapshot to be gone. Any
/// still running (same PID and start time) gets one forced kill of its tree;
/// whatever is left after that is returned. Never kills a PID the OS has
/// reused: `survivors` re-checks the start time right before the kill. Nor one
/// a closed terminal left running, or what that started: the kill's tree stops
/// there. It asks at the kill, so a second teardown of the pane, which finds the
/// tracker already taken, learns of them too.
async fn verify_gone(before: &[agent_resources::ProcessEntry], registry: &std::sync::Arc<AgentProcessRegistry>) -> Vec<agent_resources::ProcessEntry> {
    if before.is_empty() {
        return Vec::new();
    }
    let mut left = wait_gone(before.to_vec()).await;
    left.retain(|p| !registry.was_left_running(p.pid));
    if left.is_empty() {
        return left;
    }
    for p in &left {
        tracing::warn!(pid = p.pid, command = %p.command, "agent_teardown: forcing a survivor");
        let (pid, started) = (p.pid, p.started_at_ms);
        let registry = registry.clone();
        let _ = tokio::task::spawn_blocking(move || {
            agent_resources::kill_tree_sparing(pid, started, &|pid| registry.was_left_running(pid))
        })
        .await;
    }
    left = wait_gone(left).await;
    left
}

/// Poll until none of `procs` is running or [`VERIFY_WAIT`] passes; returns
/// the ones still running.
async fn wait_gone(mut procs: Vec<agent_resources::ProcessEntry>) -> Vec<agent_resources::ProcessEntry> {
    let until = std::time::Instant::now() + VERIFY_WAIT;
    loop {
        procs = tokio::task::spawn_blocking(move || agent_resources::survivors(&procs)).await.unwrap_or_default();
        if procs.is_empty() || std::time::Instant::now() >= until {
            return procs;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

/// Release the agent's work claims, so the items go back to the pool now
/// rather than when the 120 s lease expires, and list the crons that target
/// it (kept: a cron is a deliberate schedule that resumes when the agent is
/// reopened). SQLite reads and writes, off the async workers.
async fn release_claims_and_list_crons(state: &AppState, who: &AgentIdentity, reason: &'static str) -> (usize, Vec<String>, Vec<String>) {
    let (identity_store, jobs_store) = (state.work_store.clone(), crate::server::cron::jobs_store(state));
    let mstore = state.mstore.clone();
    let (a, u) = (who.agent_id.clone(), who.uid.clone());
    let result = tokio::task::spawn_blocking(move || {
        let claimed = identity_store.work_queue_claimed_by(&a, u.as_deref().unwrap_or("")).unwrap_or_default();
        let held: Vec<String> = claims_held_by(&claimed, &a, u.as_deref()).iter().map(|w| w.id.clone()).collect();
        let released = release_claims(&identity_store, &mstore, &a, u.as_deref(), reason, agentmux_common::time::now_ms());
        let still = |id: &String| identity_store.work_queue_get(id).ok().flatten().is_some_and(|i| i.state == work_state::CLAIMED);
        let given_up: Vec<String> = held.into_iter().filter(|id| !still(id)).collect();
        let crons = jobs_store
            .and_then(|s| s.cron_list().ok())
            .map(|jobs| agent_resources::crons_targeting(&jobs, &a, u.as_deref()))
            .unwrap_or_default();
        (released, crons, given_up)
    })
    .await
    .unwrap_or_default();
    if result.0 > 0 {
        crate::server::work_queue::publish_changed(state);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The watchdog's release: the agent's claims go back to the pool with the
    /// reason, the attempt counted; another agent's claim is left alone.
    #[test]
    fn release_claims_returns_one_agents_tasks_with_the_reason_and_counts_the_attempt() {
        use crate::backend::storage::work_queue::{work_state, ClaimFilter, WorkItem};
        let dir = tempfile::tempdir().unwrap();
        let store = crate::backend::storage::store::Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
        for id in ["w1", "w2"] {
            let item = WorkItem {
                id: id.into(),
                title: "t".into(),
                payload: "p".into(),
                kind: String::new(),
                target_agent: String::new(),
                target_group: String::new(),
                priority: 0,
                state: work_state::OPEN.into(),
                claimed_by: String::new(),
                target_agent_uid: String::new(),
                claimed_by_uid: String::new(),
                claim_expires: None,
                attempts: 0,
                max_attempts: 3,
                created_by: "tester".into(),
                created_by_uid: String::new(),
                created_at: 1000,
                updated_at: 1000,
                not_before: None,
                result: String::new(),
            };
            store.work_queue_enqueue(&item).unwrap();
        }
        let claim_as = |agent: &str, uid: &str| {
            let f = ClaimFilter { kind: None, agent_id: agent.into(), agent_uid: uid.into(), groups: vec![] };
            store.work_queue_claim(&f, 2000, 120_000).unwrap().expect("an open item")
        };
        let lark = claim_as("Lark", "uid-lark");
        let korp = claim_as("Korp", "uid-korp");

        let reason = "stopped by the watchdog after 4 h";
        assert_eq!(release_claims(&store, &store, "Lark", Some("uid-lark"), reason, 3000), 1);
        let back = store.work_queue_get(&lark.id).unwrap().unwrap();
        assert_eq!((back.state.as_str(), back.attempts, back.result.as_str()), (work_state::OPEN, 1, reason));
        assert_eq!(store.work_queue_get(&korp.id).unwrap().unwrap().state, work_state::CLAIMED, "another agent's claim stays");
        assert_eq!(release_claims(&store, &store, "Lark", Some("uid-lark"), reason, 3000), 0, "nothing left to release");
    }

    #[test]
    fn policies_encode_todays_scopes() {
        assert_eq!(Policy::close(), Policy { cli: CliStop::Graceful, release_claims: false, stop_shell_sessions: true, stop_background: false, stop_container: true, close_drawers: false, dock_floaters: false, keeps_sessions: false, keep_typed: true });
        assert_eq!(Policy::quit(), Policy { cli: CliStop::Graceful, release_claims: true, stop_shell_sessions: true, stop_background: false, stop_container: true, close_drawers: false, dock_floaters: false, keeps_sessions: false, keep_typed: true });
        assert_eq!(Policy::stop(false, false).cli, CliStop::StopOnly { graceful: false });
        // Stop releases claims; it keeps shells and background tasks, or ends both when asked.
        assert!(Policy::stop(true, false).release_claims);
        assert!(!Policy::stop(true, false).stop_shell_sessions && !Policy::stop(true, false).stop_background);
        assert!(Policy::stop(true, true).stop_shell_sessions && Policy::stop(true, true).stop_background);
        // Shut down with its programs kept: what a Stop keeps, without the drawers.
        assert_eq!(Policy::shut_down_keeping(), Policy { dock_floaters: false, close_drawers: true, keep_typed: true, ..Policy::stop(true, false) });
        // Containers stop with a closing agent, never on Stop or a restart.
        assert!(Policy::close().stop_container && Policy::quit().stop_container && Policy::app_exit().stop_container);
        assert!(!Policy::stop(true, true).stop_container && !Policy::replace().stop_container);
        // The watchdog's stop is the CLI only.
        let w = Policy::stop_cli_only(true);
        assert!(!w.release_claims && !w.stop_shell_sessions && !w.stop_background);
        assert_eq!(Policy::replace(), Policy { cli: CliStop::Replace, release_claims: false, stop_shell_sessions: false, stop_background: false, stop_container: false, close_drawers: false, dock_floaters: false, keeps_sessions: false, keep_typed: false });
        assert_eq!(Policy::app_exit(), Policy { cli: CliStop::Graceful, release_claims: false, stop_shell_sessions: true, stop_background: false, stop_container: true, close_drawers: false, dock_floaters: false, keeps_sessions: true, keep_typed: false });
        // Only a Stop docks the floating panes its agent opened: its pane and tab stay for them to go back to.
        assert!(Policy::stop(true, false).dock_floaters && !Policy::stop_cli_only(true).dock_floaters && !Policy::close().dock_floaters && !Policy::quit().dock_floaters);
        // App exit covers the CLI's own grace and the shell sweep.
        assert!(APP_EXIT_CAP.saturating_sub(SHELL_SWEEP_GRACE) > blockcontroller::SHUTDOWN_GRACE);
    }

    /// The single path (spec §3 G1, §9.1): outside this module and the
    /// process machinery itself, nothing in srv stops an agent's processes.
    #[test]
    fn nothing_else_stops_an_agent() {
        // (file suffix, why it may) — every entry is a definition, the
        // machinery's own internals, or a phase-2 consumer named in the spec.
        const ALLOWED: &[(&str, &str)] = &[
            ("sagas/agent_teardown.rs", "the one path"),
            ("backend/blockcontroller/mod.rs", "defines release_block_processes and delete_controller"),
            ("backend/blockcontroller/persistent/", "the controller's own shutdown internals"),
            ("backend/blockcontroller/shell/", "the controller's own stop internals"),
            ("backend/process_tracker/", "the tracker itself"),
            ("backend/shell_node.rs", "ShellSessionRegistry's own stop/stop_all"),
            ("server/http_shell.rs", "the ShellStop tool: the agent stopping one shell on purpose"),
            ("server/vault_rotate.rs", "a Vault rotation stopping its own set or verify command that ran past its time"),
        ];
        const PATTERNS: &[&str] = &[
            "release_block_processes(",
            "shell_sessions.stop(",
            ".stop_all()",
            ".shutdown(deadline",
            "ctrl.stop(",
            ".stop_for_replace(",
            "delete_controller(",
        ];
        let mut offenders = Vec::new();
        for root in crate::test_support::server_src_roots() {
            let mut stack = vec![root.clone()];
            while let Some(dir) = stack.pop() {
                for entry in std::fs::read_dir(&dir).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        stack.push(path);
                        continue;
                    }
                    if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                        continue;
                    }
                    let rel = path.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
                    // Test modules in their own files (`tests.rs`, `tests/`).
                    let is_test_file = rel.ends_with("tests.rs") || rel.contains("/tests/");
                    if is_test_file || ALLOWED.iter().any(|(a, _)| rel.starts_with(a) || rel == *a) {
                        continue;
                    }
                    let text = std::fs::read_to_string(&path).unwrap();
                    // Code only: skip comment lines and everything from a test module on.
                    // (A test-only item the core also builds for the server's tests carries the feature form.)
                    let cut = ["#[cfg(test)]", "#[cfg(any(test, feature = \"test-support\"))]"].iter().filter_map(|m| text.find(m)).min();
                    let code = &text[..cut.unwrap_or(text.len())];
                    for (i, line) in code.lines().enumerate() {
                        let t = line.trim_start();
                        if t.starts_with("//") {
                            continue;
                        }
                        if let Some(p) = PATTERNS.iter().find(|p| line.contains(*p)) {
                            offenders.push(format!("{rel}:{}: `{p}`", i + 1));
                        }
                    }
                }
            }
        }
        assert!(
            offenders.is_empty(),
            "an agent's processes are stopped only by sagas::agent_teardown (spec SPEC_AGENT_TEARDOWN_SINGLE_PATH §3 G1); \
             route these through it:\n{}",
            offenders.join("\n")
        );
    }

    #[test]
    fn the_agents_with_a_turn_in_flight_are_listed_once_and_a_pane_with_no_agent_is_left_out() {
        let ids = ["b", " a ", "", "b", "  "].map(String::from);
        assert_eq!(distinct_agents(ids), vec!["a".to_string(), "b".to_string()]);
        assert!(distinct_agents(Vec::new()).is_empty());
    }
}

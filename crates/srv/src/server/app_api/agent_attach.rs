// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// An agent that already has a block, when it is opened or started
// (docs/specs/SPEC_ALWAYS_AVAILABLE_AGENTS_2026_10_27.md §3.1, §5.1, §9 P1 PR C): `agent.open` gives
// it a pane by attaching its parked block, or focuses the pane that shows it, instead of making a
// second block; a start with no pane runs it as a parked block. The agent's desired state, whether
// it should be running, is block meta (`agent:desired`), the agent's own state while it has one block.

use super::agent_open_steps::record_launch_and_tell;
use super::*;
use crate::server::AppState;
use agentmux_common::ipc::{Command, Event};

/// Block meta: whether the agent should be running, `running` or `stopped`. Open, start and a
/// message that starts it set `running`; an explicit stop sets `stopped`. `META_STOPPED_BY_AGENTMUX`
/// is beside a `stopped` that AgentMux decided by itself; every other write of the desired state removes it.
pub(crate) use crate::backend::blockcontroller::core::{DESIRED_STOPPED, META_DESIRED};
use crate::backend::blockcontroller::core::META_STOPPED_BY_AGENTMUX;
pub(crate) const DESIRED_RUNNING: &str = "running";

/// Marks an open that is a start: the block it makes is parked, not placed in a layout.
pub(super) const START_PARKED: &str = "agent:start_parked";

/// The blocks whose agent was set to stopped since this srv started and not started again, and when
/// (unix ms). A recorded `stopped` read from the database at startup is not in it: it may be stale
/// (something started the agent without recording it), while one in here was decided in this run, so
/// it is binding.
static STOPPED_THIS_RUN: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, u64>>> = std::sync::LazyLock::new(Default::default);

/// Whether `block_id`'s agent was set to stopped in this run and not started since.
pub(crate) fn stopped_this_run(block_id: &str) -> bool {
    stopped_at_ms(block_id).is_some()
}

/// When `block_id`'s agent was set to stopped in this run (unix ms), if it was and has not been started since.
pub(crate) fn stopped_at_ms(block_id: &str) -> Option<u64> {
    STOPPED_THIS_RUN.lock().unwrap_or_else(|e| e.into_inner()).get(block_id).copied()
}

/// Held while a desired state is decided and written, so the record in `STOPPED_THIS_RUN` and the
/// block's meta change together: a conditional start ([`set_running_unless_stopped_since`]) cannot
/// overwrite a stop that lands between its check and its write. Never held across a store
/// transaction's own work (nothing inside one calls these).
static DESIRED_WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Record the agent's desired state on its block. Best effort: a failed write costs a restart's
/// resume, not the start or stop itself. A `stopped` is logged with the caller that decided it: an
/// agent that comes back from a restart stopped has to be traceable to the code that stopped it.
/// The open windows are told: a Fleet row says "stopped" from this meta, and a stop often ends in no other
/// change of the block.
#[track_caller]
pub(crate) fn set_desired(state: &AppState, block_id: &str, desired: &str) {
    record_desired(&state.mstore, block_id, desired, None);
    crate::backend::blockcontroller::core::broadcast_block_update(&state.mstore, &state.event_bus, block_id);
    if desired == DESIRED_STOPPED {
        tell_the_board(state);
    }
}

/// An open Kanban names each holder's state, and a stop changes no task: it is told to read again.
pub(crate) fn tell_the_board(state: &AppState) {
    crate::server::work_queue::publish_changed(state);
}

/// Record a `stopped` that AgentMux decided by itself, with `why`, in one write. Nobody chose it, so a
/// message may start the agent again ([`stopped_on_purpose`]).
#[track_caller]
pub(crate) fn set_stopped_by_agentmux(state: &AppState, block_id: &str, why: &str) {
    record_desired(&state.mstore, block_id, DESIRED_STOPPED, Some(why));
    // Stopping its process unregistered it, which dropped its relay names: subscribe them again (`jekt_start`).
    crate::muxbus::cloud_subscriber::live_names::registration_changed();
    crate::backend::blockcontroller::core::broadcast_block_update(&state.mstore, &state.event_bus, block_id);
    tell_the_board(state);
}

/// Whether the block records a stop AgentMux decided by itself.
pub(crate) fn stopped_by_agentmux(block: &Block) -> bool {
    desired_of(block).as_deref() == Some(DESIRED_STOPPED) && !obj::meta_get_string(&block.meta, META_STOPPED_BY_AGENTMUX, "").is_empty()
}

/// Whether the block records a stop that somebody chose: `stopped`, and not decided by AgentMux itself.
pub(crate) fn stopped_on_purpose(block: &Block) -> bool {
    blockcontroller::core::stopped_on_purpose(&block.meta)
}

/// The write behind [`set_desired`] and [`set_stopped_by_agentmux`], which also tell the open windows.
#[track_caller]
pub(crate) fn record_desired(mstore: &Store, block_id: &str, desired: &str, by_agentmux: Option<&str>) {
    let _deciding = DESIRED_WRITE.lock().unwrap_or_else(|e| e.into_inner());
    if desired == DESIRED_STOPPED {
        write_stopped(mstore, block_id, by_agentmux);
    } else {
        STOPPED_THIS_RUN.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id);
        write_desired(mstore, block_id, Some(desired), by_agentmux);
    }
}

/// Record a `stopped`, with `DESIRED_WRITE` held. Returns when it was decided (unix ms).
#[track_caller]
fn write_stopped(mstore: &Store, block_id: &str, by_agentmux: Option<&str>) -> u64 {
    let caller = std::panic::Location::caller();
    tracing::info!(block_id, caller = %format!("{}:{}", caller.file(), caller.line()), by_agentmux, "agent desired state set to stopped");
    let at = agentmux_common::time::now_ms_u64();
    STOPPED_THIS_RUN.lock().unwrap_or_else(|e| e.into_inner()).insert(block_id.to_string(), at);
    crate::backend::worker_failure_note::note_stopped(block_id);
    write_desired(mstore, block_id, Some(DESIRED_STOPPED), by_agentmux);
    at
}

/// What a stop that has begun wrote over ([`begin_stop`]), for [`undo_stop`].
pub(crate) struct BeforeStop {
    desired: Option<String>,
    by_agentmux: Option<String>,
    stopped_at: Option<u64>,
    /// When this stop was recorded: another time on record is a newer decision.
    at: u64,
}

/// Record the agent as stopped just before its process is, with `by_agentmux` when AgentMux decided it by itself. Not
/// after the stop: a message that comes while it is still at work starts the agent, which would then be recorded as stopped.
#[track_caller]
pub(crate) fn begin_stop(state: &AppState, block_id: &str, by_agentmux: Option<&str>) -> BeforeStop {
    let before = {
        let _deciding = DESIRED_WRITE.lock().unwrap_or_else(|e| e.into_inner());
        let block = state.mstore.get::<Block>(block_id).ok().flatten();
        let recorded = |key| block.as_ref().map(|b| obj::meta_get_string(&b.meta, key, "")).filter(|v| !v.is_empty());
        BeforeStop {
            desired: recorded(META_DESIRED),
            by_agentmux: recorded(META_STOPPED_BY_AGENTMUX),
            stopped_at: stopped_at_ms(block_id),
            at: write_stopped(&state.mstore, block_id, by_agentmux),
        }
    };
    blockcontroller::core::broadcast_block_update(&state.mstore, &state.event_bus, block_id);
    before
}

/// The stop failed: the agent is wanted as it was before it, unless something was recorded since.
pub(crate) fn undo_stop(state: &AppState, block_id: &str, before: BeforeStop) {
    {
        let _deciding = DESIRED_WRITE.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut stopped = STOPPED_THIS_RUN.lock().unwrap_or_else(|e| e.into_inner());
            if stopped.get(block_id) != Some(&before.at) {
                return;
            }
            match before.stopped_at {
                Some(at) => stopped.insert(block_id.to_string(), at),
                None => stopped.remove(block_id),
            };
        }
        write_desired(&state.mstore, block_id, before.desired.as_deref(), before.by_agentmux.as_deref());
    }
    blockcontroller::core::broadcast_block_update(&state.mstore, &state.event_bus, block_id);
}

/// `None` removes what is recorded.
fn write_desired(mstore: &Store, block_id: &str, desired: Option<&str>, by_agentmux: Option<&str>) {
    let mut meta = obj::MetaMapType::new();
    meta.insert(META_DESIRED.to_string(), json!(desired));
    meta.insert(META_STOPPED_BY_AGENTMUX.to_string(), json!(by_agentmux));
    if desired.is_some_and(|d| d != DESIRED_STOPPED) {
        meta.insert(super::agent_open::HELD_META_KEY.to_string(), json!(null));
    }
    if let Err(e) = crate::server::service::update_object_meta(mstore, &format!("block:{block_id}"), &meta) {
        tracing::warn!(block_id, desired, "could not record the agent's desired state: {e}");
    }
    if desired == Some(DESIRED_RUNNING) {
        // It hears now how its requests to the person ended while it was stopped.
        crate::backend::vault::request_notes::on_started(block_id);
    }
}

/// Record the agent as wanted running, unless a stop was decided as, or after, `started_at_ms`: the
/// turn that began then is the one the stop ended or the agent quit in. The check and the write are one
/// step against [`set_desired`], so a stop that lands in between is not undone. Returns whether it wrote.
pub(crate) fn set_running_unless_stopped_since(mstore: &Store, block_id: &str, started_at_ms: u64) -> bool {
    let _deciding = DESIRED_WRITE.lock().unwrap_or_else(|e| e.into_inner());
    {
        let mut stopped = STOPPED_THIS_RUN.lock().unwrap_or_else(|e| e.into_inner());
        if stopped.get(block_id).is_some_and(|at| *at >= started_at_ms) {
            return false;
        }
        stopped.remove(block_id);
    }
    write_desired(mstore, block_id, Some(DESIRED_RUNNING), None);
    true
}

/// Whether the agent of `block`, whose pane was just shown, runs again. A resync that could not resume it is no error: it
/// leaves a controller that waits for the next message, so only the controller's own status says that a process runs.
pub(crate) fn runs_when_shown(block: &Block) -> bool {
    let Some(controller) = blockcontroller::get_controller(&block.oid) else { return false };
    if controller.controller_type() == blockcontroller::BLOCK_CONTROLLER_SUBPROCESS {
        // One process per turn: with none it is idle, not stopped (`agent_state::decide`), unless the agent is open in another pane.
        return !blockcontroller::core::closed_for_another_pane(&block.meta);
    }
    controller.get_runtime_status().shellprocstatus == blockcontroller::STATUS_RUNNING
}

/// The desired state a block records, if any.
pub(crate) fn desired_of(block: &Block) -> Option<String> {
    let v = obj::meta_get_string(&block.meta, META_DESIRED, "");
    (!v.is_empty()).then_some(v)
}

/// Dispatch to the reducer, mirror to SQLite and publish: what `agent.open` does for a block.
async fn dispatch_all(state: &AppState, cmd: Command) -> Result<Vec<Event>, String> {
    let events = crate::server::service::dispatch_to_reducer(state, cmd).await;
    if let Some(msg) = events.iter().find_map(|e| match e {
        Event::Error { message, .. } => Some(message.clone()),
        _ => None,
    }) {
        return Err(msg);
    }
    for ev in &events {
        if let Err(e) = crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore) {
            tracing::warn!("agent attach: mstore apply failed: {e}");
        }
    }
    crate::server::service::publish_events(state, &events);
    Ok(events)
}

/// The controller an agent's pane runs. A container agent's turns are `docker exec`s of a subprocess
/// controller, whatever its provider defaults to (claude's is persistent, which skips the container exec); an ACP harness
/// that runs in a container is the exception, driven by the ACP controller that starts it there (as `open_controller_type`).
pub(super) fn controller_type_of(agent: &crate::backend::storage::agents::AgentDefinition, provider: &providers::ProviderConfig) -> &'static str {
    if agent.runtime().is_container() {
        if provider.controller_type_str() == "acp" && crate::backend::container::acp_start::runs_in_container(provider.id) {
            return "acp";
        }
        "subprocess"
    } else {
        provider.controller_type_str()
    }
}

/// Register the block's controller when it has none (a pane the frontend made, or a parked block
/// after a restart), resuming the agent's session. An open is a start: a controller whose process has
/// ended is resynced too, which restarts it in place. `tab_id` is empty for a parked block.
fn ensure_controller(
    state: &AppState,
    agent: &crate::backend::storage::agents::AgentDefinition,
    provider: &providers::ProviderConfig,
    block_id: &str,
    tab_id: &str,
) -> Result<(), String> {
    let ended = blockcontroller::get_block_controller_status(block_id).is_some_and(|s| s.shellprocstatus == blockcontroller::STATUS_DONE);
    if blockcontroller::get_controller(block_id).is_some() && !ended {
        return Ok(());
    }
    start_controller(state, agent, provider, block_id, tab_id)
}

/// Create the block's controller and start it. One whose process has ended is replaced; one that runs is kept, because a
/// window may have made or restarted it since the caller looked, and replacing it would kill the process that just started.
pub(super) fn start_controller(
    state: &AppState,
    agent: &crate::backend::storage::agents::AgentDefinition,
    provider: &providers::ProviderConfig,
    block_id: &str,
    tab_id: &str,
) -> Result<(), String> {
    let mstore = &state.mstore;
    let controller_type = controller_type_of(agent, provider);
    let mut meta_update = obj::MetaMapType::new();
    meta_update.insert("controller".to_string(), json!(controller_type));
    meta_update.insert("agentProvider".to_string(), json!(&agent.provider));
    let _ = crate::server::service::update_object_meta(mstore, &format!("block:{block_id}"), &meta_update);
    // The launch is recorded before the resync: a controller can report its session id during it,
    // and that capture finds the row by block (#3584).
    record_launch_and_tell(state, &agent.id, block_id, &super::agent_open_steps::agent_work_dir(agent))?;
    let block = mstore.must_get::<Block>(block_id).map_err(|e| format!("agent.open: reload block: {e}"))?;
    resync_for_start(state, &block, tab_id)
}

/// The resync a start asks for: it runs an agent somebody stopped, and keeps a process that runs.
pub(in crate::server) fn resync_for_start(state: &AppState, block: &Block, tab_id: &str) -> Result<(), String> {
    let mstore = &state.mstore;
    blockcontroller::resync_controller(
        block,
        tab_id,
        None,
        blockcontroller::resync_steps::Force::IfEnded,
        true,
        Some(state.broker.clone()),
        Some(state.event_bus.clone()),
        Some(mstore.clone()),
        Some(state.filestore.clone()),
        Some(state.id_store.clone()),
        Some(state.identity_store.clone()),
        mstore.shared_agent_registry(),
        state.boot_id.clone(),
        &state.auth_key,
        Some(state.config_watcher.clone()),
    )
}

tokio::task_local! {
    /// Set around a start that a message asked for: when it last looked whether somebody had stopped the agent.
    pub(crate) static UNLESS_STOPPED_SINCE: u64;
}

/// Refuses a start a message asked for when a stop was decided since it looked: asked before anything is started.
fn stopped_while_it_waited(block_id: &str) -> Result<(), String> {
    let stopped = UNLESS_STOPPED_SINCE.try_with(|since| stopped_at_ms(block_id).is_some_and(|at| at >= *since));
    match stopped.unwrap_or(false) {
        true => Err("not started: the agent was stopped while its start waited".to_string()),
        false => Ok(()),
    }
}

/// A start under way records the agent as wanted running. One a message asked for is refused when a stop was decided
/// since it looked: it may have waited for its turn at admission.
pub(super) fn record_start(state: &AppState, block_id: &str) -> Result<(), String> {
    let Ok(since) = UNLESS_STOPPED_SINCE.try_with(|since| *since) else {
        set_desired(state, block_id, DESIRED_RUNNING);
        return Ok(());
    };
    if !set_running_unless_stopped_since(&state.mstore, block_id, since) {
        return Err("not started: the agent was stopped while its start waited".to_string());
    }
    crate::backend::blockcontroller::core::broadcast_block_update(&state.mstore, &state.event_bus, block_id);
    Ok(())
}

/// [`ensure_controller`], and the agent is wanted running from now on. A start that is refused (its pane is closing, its
/// harness was removed, a sealed environment value can't be opened) is the caller's answer, and changes nothing it wanted.
fn start_in_place(
    state: &AppState,
    agent: &crate::backend::storage::agents::AgentDefinition,
    provider: &providers::ProviderConfig,
    block_id: &str,
    tab_id: &str,
) -> Result<(), String> {
    stopped_while_it_waited(block_id)?;
    ensure_controller(state, agent, provider, block_id, tab_id)?;
    record_start(state, block_id)
}

/// Bring the window to the pane that shows `block_id` in `tab_id`: `block.reveal` makes it its pane's
/// visible member and tells its window to restore, un-magnify and focus it; where that finds no open
/// window, its tab is made active and its pane focused here.
async fn focus_shown(state: &AppState, tab_id: &str, block_id: &str) {
    let router = crate::server::notify_handlers::router_for(state);
    if matches!(crate::server::notify_handlers::reveal_block(state, &router, block_id.to_string(), false).await, Ok(r) if r.found) {
        return;
    }
    let (workspace_id, node_id) = {
        let s = state.srv_state.lock().await;
        let ws = s.workspaces.iter().find(|(_, w)| w.tab_ids.iter().any(|t| t == tab_id)).map(|(id, _)| id.clone());
        let node = s
            .tabs
            .get(tab_id)
            .and_then(|t| t.rootnode.as_ref())
            .and_then(|root| crate::backend::layout::find_leaf_containing_block(root, block_id))
            .map(|n| n.id.clone());
        (ws, node)
    };
    if let Some(workspace_id) = workspace_id {
        if let Err(e) = dispatch_all(state, Command::SetActiveTab { workspace_id, tab_id: tab_id.to_string() }).await {
            tracing::warn!(tab_id, "agent.open: could not activate the tab of the open agent: {e}");
        }
    }
    if let Some(node_id) = node_id {
        if let Err(e) = dispatch_all(state, Command::SetFocusedNode { tab_id: tab_id.to_string(), node_id }).await {
            tracing::warn!(tab_id, block_id, "agent.open: could not focus the open agent's pane: {e}");
        }
    }
}

/// A new block made by a start: out of its tab at once, so it is the agent's parked block.
pub(super) async fn park_new(state: &AppState, tab_id: &str, block_id: &str) -> Result<(), String> {
    dispatch_all(state, Command::ParkBlock { tab_id: tab_id.to_string(), block_id: block_id.to_string() })
        .await
        .map(|_| ())
        .map_err(|e| format!("agent.open: ParkBlock: {e}"))
}

/// What `agent.open` (or a start, `headless`) does when the agent already has a block. The agent has one
/// pane: [`super::agent_block::decide_agent_pane`] says which, and every path that would add one asks it,
/// so no open makes a second (task #5419):
///   - in `tab_id`: that pane, as before (a start leaves it as it is);
///   - parked: attach it to `tab_id` and place its pane, no new block (a start leaves it parked);
///   - shown in another tab, window or not running: that pane, focused and restarted in place, no second one.
///
/// A pane being filled in (`into_block`, a layout import) never takes another's agent: the placeholder is
/// left as a picker and the agent's pane is returned, when a window shows it (or it is parked).
///
/// `None`: nothing to reuse, the caller makes the block.
pub(super) async fn reuse_existing_pane(
    state: &AppState,
    agent: &crate::backend::storage::agents::AgentDefinition,
    provider: &providers::ProviderConfig,
    cmd: &CommandAgentOpenData,
    tab_id: &str,
    headless: bool,
    into_block: Option<&str>,
) -> Result<Option<AgentOpenResult>, String> {
    let mstore = &state.mstore;
    let result = |block_id: &str, tab: &str, created_provider: &str| {
        let status = blockcontroller::get_block_controller_status(block_id)
            .map(|s| s.shellprocstatus)
            .unwrap_or_else(|| "init".to_string());
        AgentOpenResult {
            block_id: block_id.to_string(),
            tab_id: tab.to_string(),
            agent_id: cmd.agent_id.clone(),
            provider: created_provider.to_string(),
            controller_type: controller_type_of(agent, provider).to_string(),
            status,
            created: false,
        }
    };

    let found = match super::agent_block::decide_agent_pane(mstore, &agent.id)? {
        super::agent_block::AgentPanePlan::Reuse(found) => found,
        super::agent_block::AgentPanePlan::Create => return Ok(None),
    };
    let block_id = found.block.oid.clone();
    match found.tab_id {
        Some(shown_in) if !tab_id.is_empty() && shown_in == tab_id => {
            start_in_place(state, agent, provider, &block_id, tab_id)?;
            Ok(Some(result(&block_id, tab_id, &agent.provider)))
        }
        // A layout import fills a placeholder; it does not move or start an agent that is somewhere else.
        // A pane in a workspace no window shows is saved contents, not a pane to keep: the import is the agent's pane now.
        Some(shown_in) if into_block.is_some() => {
            if super::agent_block::shown_tabs(mstore).contains(&shown_in) {
                Ok(Some(result(&block_id, &shown_in, &agent.provider)))
            } else {
                Ok(None)
            }
        }
        None if into_block.is_some() => Ok(Some(result(&block_id, "", &agent.provider))),
        None => {
            if headless {
                start_in_place(state, agent, provider, &block_id, "")?;
                return Ok(Some(result(&block_id, "", &agent.provider)));
            }
            dispatch_all(state, Command::AttachBlock { block_id: block_id.clone(), dst_tab_id: tab_id.to_string(), dst_index: u32::MAX })
                .await
                .map_err(|e| format!("agent.open: AttachBlock: {e}"))?;
            let placement = super::pane::resolve_placement(
                cmd.split_direction.as_deref(),
                cmd.split_reference_block_id.as_deref(),
                cmd.focus.unwrap_or(true),
            );
            if let Err(e) = crate::server::service::layout_intents::place_block(state, tab_id, &block_id, placement).await {
                tracing::warn!("agent.open: placing the attached pane failed: {e}");
            }
            start_in_place(state, agent, provider, &block_id, tab_id)?;
            Ok(Some(result(&block_id, tab_id, &agent.provider)))
        }
        Some(shown_in) => {
            tracing::info!(agent = %agent.id, block_id = %block_id, tab_id = %shown_in, "agent.open: the agent already has a pane in another tab: reusing it");
            let started = start_in_place(state, agent, provider, &block_id, &shown_in);
            if !headless && cmd.focus.unwrap_or(true) {
                focus_shown(state, &shown_in, &block_id).await;
            }
            // The pane is brought up either way: it is where the person sees the agent that did not start.
            started?;
            Ok(Some(result(&block_id, &shown_in, &agent.provider)))
        }
    }
}

/// The tab `agent.open` works in, or the agent's existing pane when it has one (`Err`: nothing more to
/// do). A start of a terminal-tier CLI is refused: its term view starts it, and a start
/// has none. A start needs no tab to run an agent that already has a block, so with no tab left it only
/// reuses that block; a first block still needs a tab.
pub(super) async fn tab_or_reuse(
    state: &AppState,
    agent: &crate::backend::storage::agents::AgentDefinition,
    provider: &providers::ProviderConfig,
    cmd: &CommandAgentOpenData,
    headless: bool,
    into_block: Option<&str>,
) -> Result<Result<String, AgentOpenResult>, String> {
    if headless && provider.controller_type == providers::ControllerType::Terminal {
        return Err(format!("agent.start: {} runs in a terminal pane and has no headless mode", agent.provider));
    }
    let tab_id = match super::resolve_tab_id(&state.mstore, cmd.tab_id.as_deref()) {
        Ok(tab_id) => tab_id,
        Err(e) if headless => return reuse_existing_pane(state, agent, provider, cmd, "", true, into_block).await?.map(Err).ok_or(e),
        Err(e) => return Err(e),
    };
    Ok(match reuse_existing_pane(state, agent, provider, cmd, &tab_id, headless, into_block).await? {
        Some(done) => Err(done),
        None => Ok(tab_id),
    })
}

/// Start the agent with no pane: its block (made and parked if it has none) with its process running
/// and its session resumed. Returns the block. Admission, the spawn gate and the lease apply as for
/// `agent.open`. Needs an active tab to create a first block in.
pub(crate) async fn start_agent(state: &AppState, agent_id: &str) -> Result<String, String> {
    // A start over the cap (or the host's commit limit) stops an idle agent with no view, or is refused.
    crate::server::agent_lifecycle::admit_start(state, agent_id).await?;
    start_admitted(state, agent_id).await
}

/// [`start_agent`] for Start pressed in `pane`. When the agent runs in another pane, or is started in one, nothing would change
/// where the person looks: `pane` then says where the agent is. One that runs is not admitted again, which could stop another.
pub(crate) async fn start_agent_from(state: &AppState, agent_id: &str, pane: Option<&str>) -> Result<String, String> {
    use blockcontroller::{one_live_pane, persistent};
    let has_it = match pane.and_then(|pane| one_live_pane::had_by(&state.mstore, pane)) {
        Some(other) => other,
        None => start_agent(state, agent_id).await?,
    };
    if let Some(pane) = pane.filter(|pane| *pane != has_it) {
        let refusal = persistent::held_elsewhere_error(&has_it, false);
        one_live_pane::tell(pane, &refusal, &Some(state.mstore.clone()), &Some(state.event_bus.clone()), Some(&*state.broker));
    }
    Ok(has_it)
}

/// [`start_agent`] that never stops another agent to make room: over the cap or the commit limit it is
/// refused (`Err("capacity: ...")`). Restart resume starts the agents that were running this way.
pub(crate) async fn start_agent_without_eviction(state: &AppState, agent_id: &str) -> Result<String, String> {
    crate::server::agent_lifecycle::admit_start_without_eviction(state, agent_id).await?;
    start_admitted(state, agent_id).await
}

/// What a start tells `agent.open`: it makes no pane.
pub(super) fn start_markers() -> obj::MetaMapType {
    let mut marker = obj::MetaMapType::new();
    marker.insert(START_PARKED.to_string(), json!(true));
    marker
}

/// The start itself, once admitted: a failure gives the admission's room back.
async fn start_admitted(state: &AppState, agent_id: &str) -> Result<String, String> {
    let marker = start_markers();
    let opened = super::agent_open::open_agent_inner(
        state,
        CommandAgentOpenData {
            agent_id: agent_id.to_string(),
            tab_id: None,
            split_direction: None,
            split_reference_block_id: None,
            focus: Some(false),
            into_block_id: None,
        },
        None,
        marker,
    )
    .await
    .map_err(|e| {
        crate::server::agent_lifecycle::release_start(state, agent_id);
        e
    })?;
    // A start that has no pane to send a first turn to is still reachable: every start path (`Agents start`, a message,
    // restart resume), not only a message's, puts the agent in the delivery registry. Without it a message to an agent
    // that was started and has not had a turn was held as "not running" until someone opened its pane. A persistent CLI
    // this start already spawned registers itself, under its own nonce: a registration made here first would make its
    // retry (after a busy lock) stand aside, and outlive the process. One that waits for its first message has no other.
    let spawned = crate::backend::blockcontroller::get_controller(&opened.block_id).is_some_and(|c| {
        c.as_any()
            .downcast_ref::<crate::backend::blockcontroller::persistent::PersistentSubprocessController>()
            .is_some_and(|p| !p.needs_spawn())
    });
    if !spawned {
        crate::server::jekt_start::note_started(&opened.block_id);
        crate::server::jekt_start::make_addressable(state, agent_id, &opened.block_id, 0);
    }
    Ok(opened.block_id)
}

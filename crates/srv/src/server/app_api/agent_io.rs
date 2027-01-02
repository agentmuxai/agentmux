use super::*;
use crate::backend::runtime_adapter::{RuntimeAdapter, RuntimeKind};

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    register_agent_send(engine, state);
    register_agent_stop(engine, state);
    register_agent_status(engine, state);
    register_agent_list(engine, state);
    register_agent_output(engine, state);
    register_agent_process_list(engine, state);
    register_agent_tracked_blocks(engine, state);
    register_swarm_other_instances(engine, state);
    register_ambient_outcomes(engine);
    register_agent_open_panes(engine, state);
    register_agent_kill_process(engine, state);
    register_agent_kill_tree(engine, state);
    crate::server::agent_runtime::register(engine, state);
}

fn register_agent_process_list(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let process_tracker = state.process_tracker.clone();
    engine.register_typed(COMMAND_AGENT_PROCESS_LIST, move |cmd: AgentProcessListCommand, _ctx| {
        let process_tracker = process_tracker.clone();
        async move {
                let members = process_tracker.list_block(&cmd.block_id);
                let confidence = process_tracker.confidence_of(&cmd.block_id);
                let processes: Vec<AgentProcessInfo> = members
                    .into_iter()
                    .map(|m| AgentProcessInfo {
                        pid: m.pid,
                        command: m.command,
                        rss_bytes: m.rss_bytes,
                        started_at_ms: m.started_at_ms,
                    })
                    .collect();
                Ok(AgentProcessListResult {
                    block_id: cmd.block_id,
                    confidence,
                    processes,
                })
        }
    });
}

fn register_agent_tracked_blocks(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    // No argument: `Value` takes whatever the caller sends.
    engine.register_typed(COMMAND_AGENT_TRACKED_BLOCKS, move |_data: serde_json::Value, _ctx| {
        let state = state.clone();
        async move {
                // Was: `process_tracker.list_all_blocks()` unioned with
                // `reactive::get_global_handler().list_active_blocks()` — two
                // structurally different, independently-populated registries
                // concatenated with no reconciliation (a provider-chain
                // anti-pattern — see
                // docs/specs/REPORT_PROCESS_ARCHITECTURE_STATE_AND_RETHINK_2026_07_22.md
                // §1/§3.0.2). `ProcessBroker::list_agent_panes()` sources
                // discovery from `blockcontroller::get_all_controllers()`
                // instead (authoritative for every controller type, closing
                // the coverage gap the old `process_tracker`-only half had
                // for `shell`/`acp` blocks) filtered down to agent panes —
                // `list()` alone would also include plain terminals, which
                // this RPC's contract has never included (reagent/codex P1).
                let block_ids: Vec<String> = state
                    .process_broker
                    .list_agent_panes()
                    .into_iter()
                    .map(|status| status.block_id)
                    .collect();
                let ids = block_ids.clone();
                let left_running = tokio::task::spawn_blocking(move || crate::server::left_running::unlisted(&state, &ids)).await.unwrap_or_default();
                Ok(AgentTrackedBlocksResult { block_ids, left_running })
        }
    });
}

/// This machine's label for each account signed in on it, by the account's stable
/// id. An account with no stable id (an API key, say) is left out.
fn account_labels(id_store: &crate::backend::storage::store::Store) -> crate::backend::swarm_remote::AccountLabels {
    let all = id_store.identity_list(None).unwrap_or_default();
    all.iter()
        .filter_map(|a| Some((crate::identity::stable_account::stable_account_id(a)?, super::agent_spawn::account_label_in(a, &all))))
        .collect()
}

/// `swarm.other-instances`: this machine's other channels (the host-global shared
/// registry) and the LAN hosts (the LAN discovery peer list), with their agents'
/// names (Phases 1 and 2 of SPEC_SWARM_OTHER_HOSTS_AND_CHANNELS_2026_10_02.md)
/// and, where their instance reports it, their state (Phase 4). No content, no
/// credentials and no addresses. A peer's agent's account is named only when the
/// same account is signed in here, and then by this machine's own label for it.
fn register_swarm_other_instances(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let hostname = state.hostname.clone();
    let own_url = state.local_web_url.clone();
    let lan_discovery = state.lan_discovery.clone();
    let http = state.local_http_client.clone();
    let id_store = state.id_store.clone();
    let gate = state.clone();
    // The response stays `Value`: the frontend models the snapshot with its own
    // types (swarm-remote.ts), which the stub keeps (generated-manifest.json `returns`).
    engine.register_typed(COMMAND_SWARM_OTHER_INSTANCES, move |_data: serde_json::Value, _ctx| {
        let hostname = hostname.clone();
        let own_url = own_url.clone();
        let lan_peers = lan_discovery.get_instances();
        let http = http.clone();
        let id_store = id_store.clone();
        let gate = gate.clone();
        async move {
                // Directory, file and store reads; off the async runtime's worker
                // threads. The definitions give an older channel's agents their
                // provider (REPORT_SWARM_REMOTE_PROVIDER_ICON_RCA_2026_10_18.md §6.1);
                // this machine's accounts name the ones a peer's agents run on.
                let (entries, defined, account_labels) = tokio::task::spawn_blocking(move || {
                    let entries = crate::registry::resolve_shared_reactive_dir()
                        .map(|dir| crate::backend::reactive::registry::list_all_shared(&dir))
                        .unwrap_or_default();
                    let defined = crate::backend::swarm_remote::defined_providers(&entries);
                    (entries, defined, account_labels(&id_store))
                })
                .await
                .unwrap_or_default();
                let own_addrs = crate::backend::lan::listeners::cached_local_addresses();
                let own_wan_id = crate::backend::swarm_cloud::own_wan_id();
                let own_channel = crate::backend::reactive::registry::local_channel_id();
                let now_ms = agentmux_common::time::now_ms_u64();
                let targets = crate::backend::swarm_remote::channel_status_targets(&entries, &own_channel, &own_url, now_ms);
                let statuses = crate::backend::swarm_remote::channel_statuses(&http, &targets).await;
                let mut snapshot = crate::backend::swarm_remote::snapshot(
                    &entries,
                    &statuses,
                    &lan_peers,
                    &own_addrs,
                    &crate::backend::swarm_remote::paired_computers(),
                    &hostname,
                    &own_channel,
                    &own_url,
                    now_ms,
                );
                crate::backend::swarm_remote::fill_defined_providers(&mut snapshot, &entries, &defined);
                crate::backend::swarm_remote::fill_account_labels(&mut snapshot, &account_labels);
                crate::backend::swarm_remote::mark_mine(&mut snapshot, &lan_peers, |id| crate::server::lan_computers::is_mine_now(&gate, id));
                // Not waited for: what it learns shows at the next read.
                crate::server::lan_computers::ask_about(&gate, lan_peers.iter().map(|p| (p.install_id.clone(), p.address.clone())).collect());
                let cloud = crate::muxbus::cloud_installs::view().await;
                crate::backend::swarm_cloud::add_cloud(&mut snapshot, cloud.as_ref(), own_wan_id.as_deref(), &lan_peers, now_ms);
                serde_json::to_value(&snapshot).map_err(|e| format!("swarm.other-instances: {e}"))
        }
    });
}

/// `ambient.outcomes`: how ambient calls have ended since srv started, so "the
/// swarm has been blank for an hour" is visible without a database copy
/// (SPEC_AMBIENT_SWARM_SUMMARY_HARDENING_2026_10_02.md section 5.8).
fn register_ambient_outcomes(engine: &Arc<WshRpcEngine>) {
    // `Value` response, as for swarm.other-instances: the frontend keeps its own type.
    engine.register_typed(COMMAND_AMBIENT_OUTCOMES, |_data: serde_json::Value, _ctx| async move {
        serde_json::to_value(crate::ambient::outcome::snapshot()).map_err(|e| format!("ambient.outcomes: {e}"))
    });
}

/// `agent.open-panes`: every agent pane in this instance, wherever it is.
/// A renderer only knows the panes in its own window, so "is this agent
/// open?" asked of a renderer misses one in a floating or other window —
/// My agents then offered a reattach for an agent that was live, and the
/// second pane could never run (SPEC_AGENT_SAME_PROCESS_DUPLICATE_PANE_
/// RECOVERY_2026_10_01.md §2 G0). Same source as `agent.tracked-blocks`.
fn register_agent_open_panes(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let process_broker = state.process_broker.clone();
    let mstore = state.mstore.clone();
    engine.register_typed(COMMAND_AGENT_OPEN_PANES, move |_data: serde_json::Value, _ctx| {
        let process_broker = process_broker.clone();
        let mstore = mstore.clone();
        async move {
                let block_ids: Vec<String> = process_broker
                    .list_agent_panes()
                    .into_iter()
                    .map(|status| status.block_id)
                    .collect();
                let panes = tokio::task::spawn_blocking(move || open_agent_panes(&mstore, &block_ids))
                    .await
                    .map_err(|e| format!("agent.open-panes: {e}"))?;
                Ok(AgentOpenPanesResult { panes })
        }
    });
}

/// Where each of `block_ids` is open: its agent, tab, and the windows
/// showing its workspace. The agent is resolved like the rest of srv
/// resolves a block's agent (`instance_get_active_for_block`: `agentId`,
/// the legacy `agent:id`, a template-launched row, the latest launch on the
/// block) so a pane from an older build is not reported closed (Codex P1 on
/// #4127); the raw meta id is the fallback when that finds no row. Blocks
/// with no resolvable agent or no parent tab are skipped. Workspaces and
/// windows are read once for the whole list.
pub(crate) fn open_agent_panes(store: &Store, block_ids: &[String]) -> Vec<AgentOpenPane> {
    let workspaces = store.get_all::<Workspace>().unwrap_or_default();
    let windows = store.get_all::<obj::Window>().unwrap_or_default();
    let mut panes: Vec<AgentOpenPane> = block_ids
        .iter()
        .filter_map(|block_id| {
            let block = store.get::<Block>(block_id).ok().flatten()?;
            let agent_id = match store.instance_get_active_for_block(block_id) {
                Ok(Some(row)) if !row.id.is_empty() => row.id,
                _ => {
                    let meta_id = obj::meta_get_string(&block.meta, "agentId", "");
                    if meta_id.is_empty() {
                        obj::meta_get_string(&block.meta, "agent:id", "")
                    } else {
                        meta_id
                    }
                }
            };
            if agent_id.is_empty() {
                return None;
            }
            let tab_id = block.parentoref.strip_prefix("tab:")?.to_string();
            let tab = store.get::<Tab>(&tab_id).ok().flatten()?;
            let mut window_ids: Vec<String> = workspaces
                .iter()
                .find(|w| w.tabids.contains(&tab_id) || w.pinnedtabids.contains(&tab_id))
                .map(|ws| {
                    windows
                        .iter()
                        .filter(|w| w.workspaceid == ws.oid)
                        .map(|w| w.oid.clone())
                        .collect()
                })
                .unwrap_or_default();
            window_ids.sort();
            Some(AgentOpenPane { block_id: block_id.clone(), agent_id, tab_id, tab_name: tab.name, window_ids })
        })
        .collect();
    panes.sort_by(|a, b| a.block_id.cmp(&b.block_id));
    panes
}

/// Every pane of the agent whose definition id is `agent_id`, in every
/// window and tab of this instance, running or not (a pane whose agent has
/// stopped, a pane in a window nobody is looking at): where it is open, as
/// [`open_agent_panes`] reports it. `window_ids` is empty for a pane no window
/// shows. One agent should have one pane; a caller that is about to make one
/// (an import, a restore, a drag) asks this first and reuses what it finds
/// instead of creating a second.
pub(crate) fn agent_panes_of(store: &Store, agent_id: &str) -> Vec<AgentOpenPane> {
    if agent_id.is_empty() {
        return Vec::new();
    }
    let agent_blocks: Vec<String> = store
        .get_all::<Block>()
        .unwrap_or_default()
        .into_iter()
        .filter(|b| {
            ["agentId", "agent:id", "view"].iter().any(|k| {
                let v = obj::meta_get_string(&b.meta, k, "");
                !v.is_empty() && (*k != "view" || v == "agent")
            })
        })
        .map(|b| b.oid)
        .collect();
    open_agent_panes(store, &agent_blocks)
        .into_iter()
        .filter(|pane| pane.agent_id == agent_id)
        .collect()
}

/// An agent's connection ends processes only under its own block or a worker's it opened. Another
/// agent's go through `agent.stop`, which gives the person their override window, so killing them
/// directly would skip it.
pub(crate) async fn refuse_other_agents_processes(state: &AppState, caller: &str, block_id: &str) -> Result<(), String> {
    match window_caller_for(state, caller, block_id).await {
        Some(_) => Err(format!(
            "FORBIDDEN: block {block_id} belongs to another agent; stop it with Agents stop (its user gets a window to keep it running)"
        )),
        None => Ok(()),
    }
}

/// `fleet.bulk-stop` from the agent `caller`: its own block and its workers stop at once, every
/// other agent's opens the override window (`pending` in the answer) and stops when it runs out.
/// A `staged` rollout can't be applied to those windows (they all open at once), so it is refused
/// when any target is another agent's.
pub(crate) async fn agent_bulk_stop(
    state: &AppState,
    caller: &str,
    targets: Vec<String>,
    signal: Option<&str>,
    staged: Option<StagePlanInput>,
) -> Result<FleetActionResult, String> {
    let (mut waits, mut at_once, mut by) = (Vec::new(), Vec::new(), None);
    for block_id in targets {
        match window_caller_for(state, caller, &block_id).await {
            Some(who) => {
                by.get_or_insert(who);
                waits.push(block_id);
            }
            None => at_once.push(block_id),
        }
    }
    if staged.is_some() && !waits.is_empty() {
        return Err("staged rollouts don't apply to other agents' blocks from an agent; stop them without `staged`".to_string());
    }
    let mut result = if at_once.is_empty() {
        FleetActionResult::default()
    } else {
        super::fleet::fleet_bulk_stop_impl(state, at_once, signal, staged.clone(), false).await
    };
    if let Some(by) = by {
        let (now, pending) = super::fleet::fleet_stop_keep_pane_with_override(state, &by, waits, signal, staged).await;
        result.succeeded.extend(now.succeeded);
        result.failed.extend(now.failed);
        result.aborted_early |= now.aborted_early;
        result.pending.extend(pending.into_iter().map(|v| v.block_id));
    }
    Ok(result)
}

fn register_agent_kill_process(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_AGENT_KILL_PROCESS, move |cmd: AgentKillProcessCommand, ctx| {
        let state = state.clone();
        async move {
                refuse_other_agents_processes(&state, &ctx.agent_id, &cmd.block_id).await?;
                tracing::info!(
                    block_id = %cmd.block_id,
                    pid = cmd.pid,
                    "agent.kill-process"
                );
                let ok = state.process_tracker.kill_pid(&cmd.block_id, cmd.pid);
                Ok(AgentKillResult { ok })
        }
    });
}

fn register_agent_kill_tree(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_AGENT_KILL_TREE, move |cmd: AgentKillTreeCommand, ctx| {
        let state = state.clone();
        async move {
                refuse_other_agents_processes(&state, &ctx.agent_id, &cmd.block_id).await?;
                tracing::info!(block_id = %cmd.block_id, "agent.kill-tree");
                let ok = state.process_tracker.kill_tree(&cmd.block_id);
                Ok(AgentKillResult { ok })
        }
    });
}

/// The environment an `agent.send` spawn is given: `cmd:env` through
/// `build_persistent_spawn_env`, exactly as the `agentinput` path builds it
/// — identity gate, MuxBus token, wrapper auth, agent identity (UID + token
/// for a row-backed block, `AGENTMUX_AGENT_ID` from `agentName` when
/// `cmd:env` lacks it), git identity, tools PATH. Identity M4b-1 (spec
/// §6.5.8); factored out so the carriage is testable.
pub(crate) async fn agent_send_spawn_env(
    mstore: Arc<crate::backend::storage::store::Store>,
    id_store: Arc<crate::backend::storage::store::Store>,
    identity_store: Arc<crate::backend::storage::store::Store>,
    broker: Option<Arc<crate::backend::mps::Broker>>,
    block: &Block,
    block_id: &str,
    auth_key: &str,
) -> Result<std::collections::HashMap<String, String>, crate::identity::resolver::SpawnGateError> {
    let env_vars = crate::backend::blockcontroller::cmd_env_of(&block.meta);
    crate::backend::spawn_env::build::build_persistent_spawn_env(
        mstore,
        id_store,
        identity_store,
        broker,
        &block.meta,
        block_id,
        auth_key,
        env_vars,
    )
    .await
}

/// The launch settings `agent.send` reads from the block's metadata, shared by
/// the persistent and subprocess dispatch.
struct SendLaunch {
    cli_command: String,
    cli_args: Vec<String>,
    working_dir: String,
    env_vars: std::collections::HashMap<String, String>,
    session_id_field: String,
}

/// A pre-spawn identity gate refusal: put the error frame where the pane
/// reads it, record the structured failure, and return the RPC error.
fn refuse_spawn_gate(
    state: &AppState,
    block_id: &str,
    gate: &crate::identity::resolver::SpawnGateError,
) -> String {
    show_refused_spawn(state, block_id, &gate.to_string());
    gate.turn_error()
}

/// As `agentinput` does first: a harness other than Claude Code is not started on the host in a folder a
/// container agent can write (`mcp_folder_rule`), and the pane is told why. A Claude turn there goes on, and the
/// pane is told which servers of the folder's own file it is not given. Asked off the async workers (it reads
/// the disk).
async fn folder_gate(state: &AppState, block: &Block) -> Result<(), String> {
    let meta = block.meta.clone();
    let refusal = tokio::task::spawn_blocking(move || crate::backend::mcp_folder_rule::turn_refusal(&meta))
        .await
        .unwrap_or_else(|_| Some(crate::backend::mcp_folder_rule::TURN_REFUSAL.to_string()));
    if let Some(why) = refusal {
        show_refused_spawn(state, &block.oid, &why);
        return Err(why);
    }
    crate::server::mcp_folder_notice::tell(&state.broker, &state.filestore, &state.mstore, block).await;
    Ok(())
}

/// Put a refused spawn's reason where the pane reads it, and record the structured failure.
fn show_refused_spawn(state: &AppState, block_id: &str, reason: &str) {
    let error_frame = serde_json::json!({
        "type": "result",
        "is_error": true,
        "subtype": "error_during_execution",
        "error": {"message": format!("[AgentMux] {reason}")}
    })
    .to_string();
    // Some(filestore): the frame must be PERSISTED to the
    // block file, not just live-broadcast — otherwise the
    // error vanishes on pane reload/reconnect (reagent P1,
    // PR #2164 round 2). And to the agent's global zone,
    // which is what a pane with an agentId reloads from
    // (Phase 5a-3c).
    // Not for a refusal the recovery row below tells by itself (`only_in_the_notice`).
    if !blockcontroller::one_live_pane::only_in_the_notice(reason, &state.filestore, &state.mstore, block_id) {
        let global_zone = crate::backend::transcript::append::resolve_global_output_zone(
            &Some(state.mstore.clone()),
            block_id,
        );
        crate::backend::blockcontroller::shell::handle_append_block_file(
            &state.broker,
            block_id,
            crate::backend::blockcontroller::subprocess::SUBPROCESS_OUTPUT_SUBJECT,
            format!("{error_frame}\n").as_bytes(),
            Some(&state.filestore),
            global_zone.as_deref(),
        );
    }
    // codex P1, PR #2802: same fix as agent_handlers/
    // input.rs's agentinput handler — the frame above
    // only lands in the block's raw output log, which
    // the recovery banner does NOT read from. Classify
    // + persist + publish so the structured card
    // (agent:last_failure meta + EVENT_AGENT_FAILURE)
    // populates for this pre-spawn refusal too.
    let gate_failure = crate::agents::failure::classify(
        None,
        None,
        reason,
        None,
    );
    crate::backend::blockcontroller::core::persist_last_failure(
        block_id,
        Some(&gate_failure),
        &Some(state.mstore.clone()),
        &Some(state.event_bus.clone()),
    );
    state.broker.publish_event::<crate::backend::mps_events::AgentFailed>(&gate_failure, vec![format!("block:{block_id}")], 1);
}

/// `agent.send` to a persistent-CLI block. Returns the controller's session id.
fn send_via_persistent(
    persistent_ctrl: &blockcontroller::persistent::PersistentSubprocessController,
    block: &Block,
    launch: SendLaunch,
    message: String,
    record: crate::backend::message_origin::RecordOrigin,
) -> Result<Option<String>, String> {
    let SendLaunch { cli_command, cli_args, working_dir, env_vars, session_id_field } = launch;
    // Container agents use per-turn docker exec — incompatible with a
    // long-lived persistent subprocess. Fail loudly instead of silently
    // spawning the CLI on the host.
    if !RuntimeKind::of_block_meta(&block.meta).adapter().accepts_persistent_controller() {
        return Err("container agents require a subprocess controller; this provider uses a persistent controller".to_string());
    }
    // Resume parity with the subprocess path: pass the resume
    // flag + captured session id so a respawn (e.g. after a
    // /model change) continues the same conversation.
    let resume_flag = obj::meta_get_string(
        &block.meta, "agent:resume_flag", "--resume",
    );
    let persisted_session_id = obj::meta_get_string(
        &block.meta, "agent:sessionid", "",
    );
    let config = blockcontroller::persistent::PersistentSpawnConfig {
        cli_command,
        cli_args,
        working_dir,
        env_vars,
        session_id_field,
        resume_flag,
        session_id: persisted_session_id,
        message_id: None,
    };
    persistent_ctrl.send_message_from(message, config, None, record)?;
    Ok(persistent_ctrl.session_id())
}

/// `agent.send` to a per-turn subprocess block (a host CLI or a container exec).
async fn send_via_subprocess(
    state: &AppState,
    subprocess_ctrl: &blockcontroller::subprocess::SubprocessController,
    block: &Block,
    block_id: &str,
    launch: SendLaunch,
    message: String,
    record: crate::backend::message_origin::RecordOrigin,
) -> Result<(), String> {
    let SendLaunch { cli_command, cli_args, working_dir, mut env_vars, session_id_field } = launch;
    let resume_flag = obj::meta_get_string(
        &block.meta, "agent:resume_flag", "--resume",
    );
    let resume_strategy = obj::meta_get_string(
        &block.meta,
        "agent:resume_strategy",
        if session_id_field == "thread_id" {
            "codex-exec"
        } else if resume_flag.is_empty() {
            "none"
        } else {
            "flag"
        },
    );
    let prompt_arg_flag =
        obj::meta_get_string(&block.meta, "agent:prompt_arg_flag", "");
    // Picker reattach (parallel of the websocket-path
    // logic): hydrate the persisted session id from
    // block meta so spawn_turn appends --resume <sid>
    // on the FIRST turn after reattach.
    let persisted_session_id = obj::meta_get_string(
        &block.meta, "agent:sessionid", "",
    );

    // Container agent: a Docker socket API exec per turn (P1a: no secrets in argv).
    // Host agent: a regular CLI subprocess. The adapter is the one place the two differ.
    let adapter: Box<dyn RuntimeAdapter> = match RuntimeKind::of_block_meta(&block.meta) {
        RuntimeKind::Host => RuntimeKind::Host.adapter(),
        RuntimeKind::Container => {
            let cm = state.container_manager.get_or_explain().await?;
            // The same container, mounts and `AGENTMUX_LOCAL_URL` rewrite the
            // `agentinput` path builds: without the rewrite a container agent opened
            // via the MuxAPI path gets no sidecar URL at all.
            Box::new(crate::server::agent_handlers::container_turn::container_adapter_for_block(
                cm,
                block_id,
                &block.meta,
                &mut env_vars,
                &working_dir,
                state.broker.clone(),
                state.filestore.clone(),
                state.mstore.clone(),
            ))
        }
    };
    adapter.materialize(subprocess_ctrl);
    // Cross-process session-lease key (registry::LeaseStore). Only a host turn enforces it.
    let instance_id = obj::meta_get_string(&block.meta, "agentId", "");
    let config = blockcontroller::subprocess::SubprocessSpawnConfig {
        cli_command,
        cli_args,
        working_dir,
        env_vars,
        message,
        resume_flag,
        resume_strategy,
        prompt_arg_flag,
        session_id_field,
        message_id: None,
        session_id: if persisted_session_id.is_empty() { None } else { Some(persisted_session_id) },
        instance_id,
        record: Some(record.clone()),
    };
    adapter.launch(subprocess_ctrl, config)?;
    Ok(())
}

/// The controller a sent message goes to. A turn is asked of the agent from here on, whatever then refuses or fails it.
fn controller_for_send(block_id: &str) -> Result<Arc<dyn blockcontroller::Controller>, String> {
    let ctrl = blockcontroller::get_controller(block_id).ok_or_else(|| format!("NOT_RUNNING: no controller for block {block_id}"))?;
    crate::backend::worker_failure_note::note_turn_asked(block_id);
    Ok(ctrl)
}

/// `agent.send`: deliver a message to the agent running in a block, by
/// whichever controller type the block has.
pub(crate) async fn agent_send(state: &AppState, cmd: CommandAgentSendData) -> Result<AgentSendResult, String> {
    tracing::info!(block_id = %cmd.block_id, "agent.send");
    // The caller of this command is not proven here, so it is never the human.
    let record = crate::backend::message_origin::RecordOrigin::new(
        crate::backend::message_origin::MessageOrigin::of(crate::backend::blockcontroller::health::TriggerKind::Agent),
    );

    let ctrl = controller_for_send(&cmd.block_id)?;

    // Re-read spawn config from block metadata (same pattern as agentinput)
    let block: Block = state
        .mstore
        .get(&cmd.block_id)
        .map_err(|e| format!("agent.send: {e}"))?
        .ok_or_else(|| format!("BLOCK_NOT_FOUND: {}", cmd.block_id))?;

    let cli_command = obj::meta_get_string(&block.meta, "cmd", "claude");
    let cli_args: Vec<String> = match block.meta.get("cmd:args") {
        Some(serde_json::Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect(),
        _ => vec![],
    };
    folder_gate(state, &block).await?;
    crate::backend::blockcontroller::refuse_sealed_env(&cmd.block_id, &block.meta)?;
    // Same backstop as `agentinput`: this path has no frontend rebuild.
    let cli_args = crate::backend::agent_runtime::turn_flags(&block.meta, cli_args);
    let working_dir = obj::meta_get_string(&block.meta, "cmd:cwd", "");
    // Identity M4b-1 (spec §6.5.8): the same env builder as
    // `agentinput`, so a row-backed block's process carries its
    // UID + token — and the wrapper auth, MuxBus, identity and
    // PATH vars `agentinput` gives — instead of a hand copy that
    // had only the identity gate. Same gate error, same arm below.
    let env_vars = match agent_send_spawn_env(
        state.mstore.clone(),
        state.id_store.clone(),
        state.identity_store.clone(),
        Some(state.broker.clone()),
        &block,
        &cmd.block_id,
        // Identity M4b-1: `build_persistent_spawn_env` re-injects the wrapper's
        // auth key, as `agentinput` does.
        &state.auth_key,
    )
    .await
    {
        Ok(env) => env,
        Err(gate) => return Err(refuse_spawn_gate(state, &cmd.block_id, &gate)),
    };
    let session_id_field = obj::meta_get_string(
        &block.meta, "agent:session_id_field", "session_id",
    );
    let launch = SendLaunch { cli_command, cli_args, working_dir, env_vars, session_id_field };

    // The notes waiting for the agent go with this message as with any other, a change of its factory rules among them.
    let (message, notes) = crate::backend::reactive::held_notes::attach_unless_command(&cmd.block_id, &cmd.message);
    let record = crate::backend::message_origin::RecordOrigin { notes: notes.note_texts(), ..record };
    // Dispatch to persistent or subprocess controller
    let mut session_id = None;
    // App Server owns a persistent thread/turn process and has its own
    // typed protocol path — mirrors the websocket agentinput dispatch in
    // agent_handlers/input.rs, which was already updated for this
    // controller type. Without this branch, an app-server-backed agent
    // opened via agent.open could never receive a turn via agent.send
    // (ReAgent P1, PR #3215).
    if let Some(app_server_ctrl) = ctrl
        .as_any()
        .downcast_ref::<blockcontroller::app_server_controller::AppServerController>()
    {
        blockcontroller::Controller::start(app_server_ctrl, block.meta.clone(), None, false)?;
        app_server_ctrl.send_message_from(message, Vec::new(), false, Some(&record))?;
    } else if let Some(persistent_ctrl) = ctrl
        .as_any()
        .downcast_ref::<blockcontroller::persistent::PersistentSubprocessController>()
    {
        session_id = send_via_persistent(persistent_ctrl, &block, launch, message, record)?;
    } else if let Some(subprocess_ctrl) = ctrl
        .as_any()
        .downcast_ref::<blockcontroller::subprocess::SubprocessController>()
    {
        send_via_subprocess(state, subprocess_ctrl, &block, &cmd.block_id, launch, message, record).await?;
    } else if let Some(acp_ctrl) =
        blockcontroller::session_agent::session_agent(ctrl.as_ref())
    {
        // If the agent exited, start it again; the message waits
        // for the new session.
        acp_ctrl.ensure_started(block.meta.clone())?;
        acp_ctrl.send_message(message, None, Some(&record))?;
    } else {
        return Err("NOT_RUNNING: controller type not supported".to_string());
    }
    notes.queued(); // each controller says when it has written the words

    Ok(AgentSendResult {
        block_id: cmd.block_id,
        status: "running".to_string(),
        session_id,
    })
}

/// `agent.send` from a connection: the text goes into the agent's input unmarked, as the person's own turn, so only the
/// AgentMux window sends it. An agent reaches another agent with the Message tool, which is delivered as a jekt.
pub(crate) async fn agent_send_from(state: &AppState, ctx: &RpcContext, cmd: CommandAgentSendData) -> Result<AgentSendResult, String> {
    crate::server::agent_handlers::window_only(ctx)?;
    agent_send(state, cmd).await
}

fn register_agent_send(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_AGENT_SEND, move |cmd: CommandAgentSendData, ctx| {
        let s = s.clone();
        async move { agent_send_from(&s, &ctx, cmd).await }
    });
}

/// Core `agent.stop` logic, factored out so `fleet.bulk-stop`
/// (`server/app_api/fleet.rs`) can loop it per target instead of
/// duplicating the controller-lookup/stop/status-read sequence.
pub(crate) async fn stop_one_agent_block(
    state: &AppState,
    block_id: &str,
    signal: Option<&str>,
    stop_background: Option<bool>,
) -> Result<AgentStopResult, String> {
    tracing::info!(block_id = %block_id, signal = ?signal, ?stop_background, "agent.stop");

    let force = matches!(signal, Some("SIGKILL") | Some("SIGTERM"));
    crate::sagas::agent_teardown::stop(state, block_id, !force, stop_background).await?;

    let exit_code = blockcontroller::get_block_controller_status(block_id)
        .map(|s| s.shellprocexitcode);

    Ok(AgentStopResult {
        block_id: block_id.to_string(),
        status: "done".to_string(),
        exit_code,
    })
}

fn register_agent_stop(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_AGENT_STOP_API, move |cmd: CommandAgentStopApiData, ctx| {
        let state = state.clone();
        async move {
            // A connection registered as an agent that stops another agent waits for the person's
            // override window, like `Agents stop`; the window's own connection stops at once.
            if let Some(pending) = override_window_for(&state, &ctx.agent_id, &cmd).await {
                return Ok(pending);
            }
            if ctx.agent_id.trim().is_empty() {
                crate::server::job_actions::person_stopped(&state, &cmd.block_id);
            }
            stop_one_agent_block(&state, &cmd.block_id, cmd.signal.as_deref(), cmd.stop_background).await
        }
    });
}

/// The agent an override window is opened for, when `caller` (a connection's registered agent,
/// empty for the person's window) acts on `block_id` that is another agent's: `Some(by)`, the caller's
/// uid (its name when it has none). `None` for the window itself, the agent's own block and a worker
/// it opened, which it ends at once.
pub(crate) async fn window_caller_for(state: &AppState, caller: &str, block_id: &str) -> Option<String> {
    if caller.trim().is_empty() {
        return None;
    }
    let (store, block, name) = (state.mstore.clone(), block_id.to_string(), caller.to_string());
    let (caller_uid, target_uid) = tokio::task::spawn_blocking(move || {
        (crate::backend::agent_resolve::resolve_agent_id(&store, &name).ok(), crate::backend::agent_resolve::uid_for_block(&store, &block))
    })
    .await
    .ok()?;
    if let (Some(c), Some(t)) = (&caller_uid, &target_uid) {
        if !super::agent_lifecycle::needs_window(&state.mstore, c, t) {
            return None;
        }
    }
    Some(caller_uid.unwrap_or_else(|| caller.to_string()))
}

/// The answer when `agent.stop` on `cmd.block_id` opened an override window for the agent `caller`
/// (a connection's registered agent, empty for the window), or `None` when the stop is immediate:
/// the window's own, the agent's own block, or a worker it opened.
async fn override_window_for(state: &AppState, caller: &str, cmd: &CommandAgentStopApiData) -> Option<AgentStopResult> {
    let by = window_caller_for(state, caller, &cmd.block_id).await?;
    let (_, pending) = super::fleet::fleet_stop_keep_pane_with_override_opts(state, &by, vec![cmd.block_id.clone()], cmd.signal.as_deref(), cmd.stop_background, None).await;
    pending.into_iter().next().map(|_| AgentStopResult { block_id: cmd.block_id.clone(), status: "pending_override".to_string(), exit_code: None })
}

fn register_agent_status(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let mstore = state.mstore.clone();

    engine.register_typed(COMMAND_AGENT_STATUS, move |cmd: CommandAgentStatusData, _ctx| {
        let mstore = mstore.clone();
        async move {
                let block: Block = mstore
                    .get(&cmd.block_id)
                    .map_err(|e| format!("agent.status: {e}"))?
                    .ok_or_else(|| format!("BLOCK_NOT_FOUND: {}", cmd.block_id))?;

                let agent_id = obj::meta_get_string(&block.meta, "agentId", "");
                let provider = obj::meta_get_string(&block.meta, "agentProvider", "");
                let controller_type = obj::meta_get_string(&block.meta, "controller", "");

                let runtime = blockcontroller::get_block_controller_status(&cmd.block_id);
                let status = runtime.as_ref()
                    .map(|s| s.shellprocstatus.clone())
                    .unwrap_or_else(|| "init".to_string());
                let exit_code = runtime.as_ref()
                    .and_then(|s| if s.shellprocstatus == "done" { Some(s.shellprocexitcode) } else { None });
                let pid = None; // PID not currently exposed in status struct

                // Get session ID from block meta
                let session_id = block.meta.get("agent:sessionid")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());

                Ok(AgentStatusResult {
                    block_id: cmd.block_id,
                    agent_id,
                    provider,
                    controller_type,
                    status,
                    session_id,
                    pid,
                    exit_code,
                })
        }
    });
}

/// The agents of `agent.list`: every agent block in a tab or parked (a parked one has an empty `tab_id`).
pub(crate) fn agent_list_entries(mstore: &Store, gate: crate::backend::turn_gate::GateMode) -> Result<Vec<AgentListEntry>, String> {
    let mut agents = Vec::new();
    for (block, tab) in super::agent_block::blocks_in_tabs_or_parked(mstore)? {
        let agent_id = obj::meta_get_string(&block.meta, "agentId", "");
        if agent_id.is_empty() {
            continue;
        }
        let provider = obj::meta_get_string(&block.meta, "agentProvider", "");
        let status = blockcontroller::get_block_controller_status(&block.oid)
            .map(|s| s.shellprocstatus)
            .unwrap_or_else(|| "init".to_string());
        let session_id = block.meta.get("agent:sessionid").and_then(|v| v.as_str()).map(|s| s.to_string());
        let route_cost_usd = crate::backend::model_gateway::spend::session_usd(&agent_id);
        let gate = crate::backend::turn_gate::scope_of(gate, &provider).map(str::to_string);
        agents.push(AgentListEntry { block_id: block.oid.clone(), tab_id: tab.unwrap_or_default(), agent_id, provider, status, session_id, route_cost_usd, gate });
    }
    Ok(agents)
}

fn register_agent_list(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let mstore = state.mstore.clone();
    let state = state.clone();

    // No argument: `Value` takes whatever the caller sends.
    engine.register_typed(COMMAND_AGENT_LIST, move |_data: serde_json::Value, _ctx| {
        let mstore = mstore.clone();
        let state = state.clone();
        async move {
                let agents = agent_list_entries(&mstore, crate::server::turn_gate_layer::mode(&state)).map_err(|e| format!("agent.list: {e}"))?;

                Ok(AgentListResult { agents })
        }
    });
}

fn register_agent_output(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let broker = state.broker.clone();

    engine.register_typed(COMMAND_AGENT_OUTPUT, move |cmd: CommandAgentOutputData, _ctx| {
        let broker = broker.clone();
        async move {
                let scope = format!("block:{}", cmd.block_id);
                let max = cmd.max_lines.unwrap_or(1000);
                let after = cmd.after_line.unwrap_or(0);

                // Read persisted blockfile events from broker history
                let mut all_lines: Vec<String> = Vec::new();
                {
                    let events = broker.read_event_history(
                        crate::backend::mps::EVENT_BLOCK_FILE,
                        &scope,
                        max + after, // read enough to cover offset
                    );
                    for event in events {
                        if let Some(ref data) = event.data {
                            if let Some(data64) = data.get("data64").and_then(|v| v.as_str()) {
                                if let Ok(bytes) = base64::engine::general_purpose::STANDARD
                                    .decode(data64)
                                {
                                    let text = String::from_utf8_lossy(&bytes);
                                    for line in text.lines() {
                                        if !line.trim().is_empty() {
                                            all_lines.push(line.to_string());
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                let total = all_lines.len();
                let lines: Vec<String> = all_lines.into_iter()
                    .skip(after)
                    .take(max)
                    .collect();
                let has_more = after + lines.len() < total;

                Ok(AgentOutputResult {
                    block_id: cmd.block_id,
                    lines,
                    total_lines: total,
                    has_more,
                })
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::agents::test_agent_def;
    use crate::backend::storage::store::Store;

    fn block_with(store: &Store, block_id: &str, agent_id: &str) -> Block {
        let mut block = Block {
            oid: block_id.to_string(),
            parentoref: String::new(),
            version: 0,
            runtimeopts: None,
            stickers: None,
            meta: {
                let mut m = obj::MetaMapType::new();
                m.insert("view".to_string(), serde_json::json!("agent"));
                m.insert("agentId".to_string(), serde_json::json!(agent_id));
                m.insert("agentName".to_string(), serde_json::json!("AgentY"));
                m.insert("cmd:env".to_string(), serde_json::json!({"KEEP_ME": "1"}));
                m
            },
            subblockids: None,
        };
        store.insert(&mut block).unwrap();
        block
    }

    async fn env_for(
        store: &Arc<Store>,
        block: &Block,
    ) -> std::collections::HashMap<String, String> {
        agent_send_spawn_env(
            store.clone(),
            store.clone(),
            store.clone(),
            None,
            block,
            &block.oid,
            "test-key",
        )
        .await
        .expect("no spawn gate for a provider without credentials")
    }

    /// Identity M4b-1 (spec §6.5.8): an `agent.send` spawn on a row-backed
    /// block carries that row's UID and its own token — the env
    /// `agentinput` builds — plus the block's `cmd:env` and the wrapper
    /// auth key. Before M4b-1 it got `cmd:env` + identity injection only.
    #[tokio::test]
    async fn an_agent_send_spawn_carries_the_rows_uid_and_token() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store.apply_identity_schema_for_tests().unwrap();
        // A provider with no credential class, so the spawn gate (which
        // refuses an OAuth-class agent with no bound account) stays out of
        // a test about identity carriage.
        let mut def = test_agent_def(
            "uid-send-y",
            "AgentY",
            "test-no-credentials",
            "agent",
            1,
            "",
        );
        def.slug = "agenty".to_string();
        store.agent_def_insert(&mut def).unwrap();
        let block = block_with(&store, "block-send-y", "uid-send-y");

        let env = env_for(&store, &block).await;
        assert_eq!(
            env.get("AGENTMUX_AGENT_UID").map(String::as_str),
            Some("uid-send-y")
        );
        let token = store
            .agent_token_load("uid-send-y")
            .unwrap()
            .expect("minted");
        assert_eq!(env.get("AGENTMUX_AGENT_TOKEN"), Some(&token));
        assert_eq!(
            env.get("KEEP_ME").map(String::as_str),
            Some("1"),
            "cmd:env kept"
        );
        // The instance key is the person's: the agent holds its own grant in its place.
        let grant = env.get("AGENTMUX_AUTH_KEY").expect("a credential");
        assert_ne!(grant, "test-key");
        let held = crate::backend::host_grant::grant_for(grant).expect("a host grant");
        assert_eq!((held.block_id.as_str(), held.agent_token.as_str()), ("block-send-y", token.as_str()));
    }

    /// Plain-`gh` guard: a spawn built through `build_persistent_spawn_env` —
    /// the path `agentinput`, eager resume and `agent.send` all share — points
    /// `GH_CONFIG_DIR` at the agent's login-free dir, overriding a value the
    /// block's `cmd:env` carries (e.g. a human's real gh config).
    #[tokio::test]
    async fn an_agent_send_spawn_overrides_gh_config_dir_with_the_guard_dir() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store.apply_identity_schema_for_tests().unwrap();
        let mut def = test_agent_def("uid-gh-y", "AgentY", "test-no-credentials", "agent", 1, "");
        def.slug = "agenty".to_string();
        store.agent_def_insert(&mut def).unwrap();
        let mut block = block_with(&store, "block-gh-y", "uid-gh-y");
        block.meta.insert(
            "cmd:env".to_string(),
            serde_json::json!({"GH_CONFIG_DIR": "/home/human/.config/gh"}),
        );
        store.update(&mut block).unwrap();

        let env = env_for(&store, &block).await;
        let dir = std::path::PathBuf::from(env.get("GH_CONFIG_DIR").expect("always set"));
        assert_eq!(dir.parent(), Some(crate::backend::gh_guard::guard_config_home().as_path()));
        assert!(
            dir.file_name().unwrap().to_string_lossy().starts_with("gh-"),
            "{}",
            dir.display()
        );
        assert_ne!(dir, std::path::PathBuf::from("/home/human/.config/gh"));
    }

    /// A block with no row (a provider-key pane) gets neither.
    #[tokio::test]
    async fn an_agent_send_spawn_without_a_row_carries_no_uid_or_token() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store.apply_identity_schema_for_tests().unwrap();
        let block = block_with(&store, "block-send-none", "claude");
        let env = env_for(&store, &block).await;
        assert!(!env.contains_key("AGENTMUX_AGENT_UID"));
        assert!(!env.contains_key("AGENTMUX_AGENT_TOKEN"));
    }
}

#[cfg(test)]
mod open_panes_tests {
    use super::*;
    use crate::backend::storage::store::Store;

    fn insert_tab(store: &Store, name: &str) -> Tab {
        let mut tab = Tab { oid: uuid::Uuid::new_v4().to_string(), name: name.to_string(), ..Default::default() };
        store.insert(&mut tab).unwrap();
        tab
    }

    fn insert_workspace(store: &Store, tab_ids: &[&str]) -> Workspace {
        let mut ws = Workspace {
            oid: uuid::Uuid::new_v4().to_string(),
            tabids: tab_ids.iter().map(|t| t.to_string()).collect(),
            ..Default::default()
        };
        store.insert(&mut ws).unwrap();
        ws
    }

    fn insert_window(store: &Store, workspace_id: &str) -> obj::Window {
        let mut w = obj::Window { oid: uuid::Uuid::new_v4().to_string(), workspaceid: workspace_id.to_string(), ..Default::default() };
        store.insert(&mut w).unwrap();
        w
    }

    fn insert_block(store: &Store, tab_id: &str, agent_id: Option<&str>) -> String {
        let mut meta = obj::MetaMapType::new();
        if let Some(a) = agent_id {
            meta.insert("agentId".to_string(), serde_json::json!(a));
        }
        let mut block = Block {
            oid: uuid::Uuid::new_v4().to_string(),
            parentoref: format!("tab:{tab_id}"),
            meta,
            ..Default::default()
        };
        store.insert(&mut block).unwrap();
        block.oid
    }

    /// The 2026-10-01 case: Korp torn off into a floating window (its own
    /// workspace and `Window`), a second agent in the main window. Both are
    /// reported, each with the window that shows it.
    #[test]
    fn lists_agent_panes_in_every_window_including_a_floating_one() {
        let store = Store::open_in_memory().unwrap();
        let main_tab = insert_tab(&store, "Tab 2");
        let main_ws = insert_workspace(&store, &[&main_tab.oid]);
        let main_win = insert_window(&store, &main_ws.oid);
        let float_tab = insert_tab(&store, "");
        let float_ws = insert_workspace(&store, &[&float_tab.oid]);
        let float_win = insert_window(&store, &float_ws.oid);

        let agent3 = insert_block(&store, &main_tab.oid, Some("agent3-def"));
        let korp = insert_block(&store, &float_tab.oid, Some("korp-def"));

        let panes = open_agent_panes(&store, &[agent3.clone(), korp.clone()]);
        let korp_pane = panes.iter().find(|p| p.block_id == korp).expect("floating pane listed");
        assert_eq!(korp_pane.agent_id, "korp-def");
        assert_eq!(korp_pane.tab_id, float_tab.oid);
        assert_eq!(korp_pane.window_ids, vec![float_win.oid]);
        let a3 = panes.iter().find(|p| p.block_id == agent3).expect("main pane listed");
        assert_eq!(a3.tab_name, "Tab 2");
        assert_eq!(a3.window_ids, vec![main_win.oid]);
    }

    /// Every pane of one agent, wherever it is, and no other agent's.
    #[test]
    fn agent_panes_of_finds_all_of_an_agents_panes_and_only_its_own() {
        let store = Store::open_in_memory().unwrap();
        let tab_a = insert_tab(&store, "Tab 4");
        let ws_a = insert_workspace(&store, &[&tab_a.oid]);
        let win_a = insert_window(&store, &ws_a.oid);
        let tab_b = insert_tab(&store, "Tab 4");
        let ws_b = insert_workspace(&store, &[&tab_b.oid]);
        let win_b = insert_window(&store, &ws_b.oid);
        // A workspace no window shows.
        let tab_c = insert_tab(&store, "Parked");
        insert_workspace(&store, &[&tab_c.oid]);

        let first = insert_block(&store, &tab_a.oid, Some("qtest-def"));
        let second = insert_block(&store, &tab_b.oid, Some("qtest-def"));
        let parked = insert_block(&store, &tab_c.oid, Some("qtest-def"));
        let other = insert_block(&store, &tab_a.oid, Some("korp-def"));
        insert_block(&store, &tab_a.oid, None);

        let panes = agent_panes_of(&store, "qtest-def");
        let mut got: Vec<&str> = panes.iter().map(|p| p.block_id.as_str()).collect();
        got.sort();
        let mut want = vec![first.as_str(), second.as_str(), parked.as_str()];
        want.sort();
        assert_eq!(got, want);
        assert!(!panes.iter().any(|p| p.block_id == other));
        let by_block = |id: &str| panes.iter().find(|p| p.block_id == id).unwrap();
        assert_eq!(by_block(&first).window_ids, vec![win_a.oid]);
        assert_eq!(by_block(&second).window_ids, vec![win_b.oid]);
        assert!(by_block(&parked).window_ids.is_empty(), "a pane no window shows is still a pane");
        assert!(agent_panes_of(&store, "nobody-def").is_empty());
        assert!(agent_panes_of(&store, "").is_empty());
    }

    /// A pane from an older build carries only the legacy `agent:id` key.
    #[test]
    fn resolves_a_legacy_agent_id_pane_to_its_agent_row() {
        let store = Store::open_in_memory().unwrap();
        let mut def = crate::backend::storage::agents::test_agent_def(
            "uid-legacy",
            "Korp",
            "test-no-credentials",
            "agent",
            1,
            "",
        );
        store.agent_def_insert(&mut def).unwrap();
        let tab = insert_tab(&store, "t");
        insert_workspace(&store, &[&tab.oid]);
        let mut meta = obj::MetaMapType::new();
        meta.insert("agent:id".to_string(), serde_json::json!("uid-legacy"));
        let mut block = Block {
            oid: uuid::Uuid::new_v4().to_string(),
            parentoref: format!("tab:{}", tab.oid),
            meta,
            ..Default::default()
        };
        store.insert(&mut block).unwrap();

        let panes = open_agent_panes(&store, &[block.oid.clone()]);
        assert_eq!(panes.len(), 1);
        assert_eq!(panes[0].agent_id, "uid-legacy");
    }

    #[test]
    fn skips_non_agent_and_orphan_blocks_and_reports_a_windowless_workspace() {
        let store = Store::open_in_memory().unwrap();
        let tab = insert_tab(&store, "t");
        insert_workspace(&store, &[&tab.oid]); // open in no window
        let terminal = insert_block(&store, &tab.oid, None);
        let agent = insert_block(&store, &tab.oid, Some("def"));
        let missing = "no-such-block".to_string();

        let panes = open_agent_panes(&store, &[terminal, agent.clone(), missing]);
        assert_eq!(panes.len(), 1);
        assert_eq!(panes[0].block_id, agent);
        assert!(panes[0].window_ids.is_empty());
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The steps of [`resync_controller`], one function each: pick the effective controller type,
//! decide what to do with a controller the block already has, then build and start a new one of
//! the right type. Moved out of `resync_controller` without a change in behaviour.

use super::*;

/// Whether a resync replaces the controller the block already has. A plain `bool` is `Always` or `Never`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Force {
    Never,
    Always,
    /// Only one whose process has ended. Decided once it is this resync's turn: another resync of the block may have
    /// started that process again while this one waited, and it is kept.
    IfEnded,
}

impl From<bool> for Force {
    fn from(force: bool) -> Self {
        if force { Self::Always } else { Self::Never }
    }
}

impl Force {
    /// Whether to replace the block's controller as it is now. Asked while the block's resync lock is held.
    pub(super) fn applies_to(self, block_id: &str) -> bool {
        match self {
            Self::Never => false,
            Self::Always => true,
            Self::IfEnded => get_block_controller_status(block_id).is_some_and(|s| s.shellprocstatus == STATUS_DONE),
        }
    }
}

/// Everything `resync_controller` was called with, gathered so the steps share one value
/// instead of fifteen parameters.
pub(super) struct ResyncCtx<'a> {
    pub block: &'a Block,
    /// Somebody stopped this agent, or it is open in another pane: register its controller, start nothing.
    pub leave_stopped: bool,
    pub tab_id: &'a str,
    pub rt_opts: Option<serde_json::Value>,
    pub force: bool,
    pub respawn_if_done: bool,
    pub broker: Option<Arc<Broker>>,
    pub event_bus: Option<Arc<EventBus>>,
    pub mstore: Option<Arc<Store>>,
    pub filestore: Option<Arc<FileStore>>,
    pub id_store: Option<Arc<Store>>,
    pub identity_store: Option<Arc<Store>>,
    pub registry: Option<Arc<crate::registry::Registry>>,
    pub boot_id: Arc<str>,
    pub auth_key: &'a str,
    pub config: Option<Arc<crate::backend::wconfig::ConfigState>>,
}

/// The controllers that start the agent's CLI themselves, on the machine srv runs on. The ACP controller does, except for a
/// harness that runs in a container (`acp_start::runs_in_container`): it starts that one in the agent's container.
const HOST_SIDE_CONTROLLERS: [&str; 3] = [BLOCK_CONTROLLER_ACP, BLOCK_CONTROLLER_MSP, BLOCK_CONTROLLER_APP_SERVER];

/// Container agents (agentMode == "container") require a subprocess controller for
/// per-turn docker exec. Persistent is incompatible. Override any stale "persistent"
/// value that may have been written before this invariant was enforced at creation time.
/// A controller that starts the CLI on this computer (ACP, MSP, app-server) is refused for a container
/// agent's pane, whatever its meta says: the agent runs in its container.
pub(super) fn effective_controller_type(block: &Block, controller_type: String) -> Result<String, String> {
    let runtime = super::super::runtime_adapter::RuntimeKind::of_block_meta(&block.meta).adapter();
    let harness = super::super::obj::meta_get_string(&block.meta, "agentProvider", "");
    let runs_there = controller_type == BLOCK_CONTROLLER_ACP && super::super::container::acp_start::runs_in_container(&harness);
    if runtime.kind().is_container() && !runs_there && HOST_SIDE_CONTROLLERS.contains(&controller_type.as_str()) {
        tracing::warn!(block_id = %block.oid, controller_type = %controller_type, "container agent's pane has a host-side controller in meta — refusing to start it");
        return Err(format!(
            "this agent runs in its container; its pane's {controller_type} controller would start it on this computer, so it is not started"
        ));
    }
    if !runtime.accepts_persistent_controller() && controller_type == BLOCK_CONTROLLER_PERSISTENT {
        tracing::warn!(
            block_id = %block.oid,
            "container agent has persistent controller in meta — overriding to subprocess"
        );
        Ok(BLOCK_CONTROLLER_SUBPROCESS.to_string())
    } else {
        Ok(controller_type)
    }
}

impl ResyncCtx<'_> {
    /// Keep, start or replace the controller the block has, or create one.
    pub(super) fn run(self, controller_type: &str, asked: Force) -> Result<(), String> {
        let block_id = self.block.oid.clone();
        let (mstore, event_bus, broker) = (self.mstore.clone(), self.event_bus.clone(), self.broker.clone());
        let existing = get_controller(&block_id).and_then(|ctrl| self.resync_existing(&ctrl, controller_type));
        let result = existing.unwrap_or_else(|| self.create_and_start(controller_type));
        match result {
            // The agent runs in another pane: this one says so and offers to move it. Only whoever asked for a start gets it as an error.
            Err(refusal) if persistent::is_held_elsewhere_error(&refusal) => {
                one_live_pane::tell(&block_id, &refusal, &mstore, &event_bus, broker.as_deref());
                if asked == Force::IfEnded { Err(refusal) } else { Ok(()) }
            }
            result => result,
        }
    }

    /// Decide what to do with the controller the block already has. `Some(result)` ends the
    /// resync with that result; `None` means the old controller was stopped and removed, so a
    /// new one is to be created.
    pub(super) fn resync_existing(
        &self,
        ctrl: &Arc<dyn Controller>,
        controller_type: &str,
    ) -> Option<Result<(), String>> {
        let block_id = &self.block.oid;
        let block_meta = &self.block.meta;
        let needs_replace = if ctrl.controller_type() != controller_type || self.force {
            true // Type changed or forced restart
        } else {
            let status = ctrl.get_runtime_status();
            // Check if connection changed
            let new_conn = super::super::obj::meta_get_string(block_meta, META_KEY_CONNECTION, "local");
            status.shellprocconnname != new_conn
        };

        // A forced resync that lands mid-turn on a persistent agent must NOT
        // tear the controller down: doing so kills the CLI process with the
        // user's in-flight message already written to its stdin, and nothing
        // replays it — `stop_process` records a `StopRequested` (which the
        // resume machine reads as an explicit user stop and so suppresses the
        // retry), the old controller's queue is discarded with it, and the
        // replacement "spawns on first message", i.e. does nothing. The turn
        // vanished with no response and no error. Diagnosed live on AgentX,
        // 2026-08-28.
        //
        // Instead the controller restarts itself the moment the turn ends,
        // picking up the new `cmd:args` (rebuilt from block meta at spawn) on
        // the next message. Nothing is lost by waiting: model/effort flags are
        // baked in at spawn, so they could never have applied to the turn
        // already running.
        //
        // Scoped to a runtime-config tweak: the controller must be persistent
        // now AND still be persistent afterwards. A controller-TYPE change is a
        // genuine replacement that has to happen immediately, even mid-turn.
        //
        // Checking only the EXISTING type was a real bug: the container-agent
        // override (`effective_controller_type`) rewrites `controller_type`
        // persistent -> subprocess, so a forced resync landing mid-turn on such
        // a block would have deferred and silently kept the persistent
        // controller — the exact incompatibility that override exists to
        // correct, and the opposite of what this comment claims.
        if needs_replace
            && is_runtime_config_only_replace(ctrl.controller_type(), controller_type, self.force)
        {
            if let Some(p) = ctrl
                .as_any()
                .downcast_ref::<persistent::PersistentSubprocessController>()
            {
                if p.request_restart_when_idle() {
                    return Some(Ok(()));
                }
            }
        }

        if needs_replace {
            // stop_for_replace + remove_controller_entry_only, NOT stop +
            // delete_controller: a session restart/resync must not tear
            // down the block's shared process tracker — only the old
            // controller's own CLI process should die. See
            // docs/specs/SPEC_BACKGROUND_TASK_TEARDOWN_SURVIVAL_2026_08_20.md.
            let _ = crate::backend::teardown_hooks::hooks().replace_now(ctrl.as_ref());
            if let Some(old) = ctrl.as_any().downcast_ref::<super::subprocess::SubprocessController>() {
                old.hand_over_held_to_replacement();
            }
            remove_controller_entry_only(block_id);
            return None;
        }

        // Existing controller is fine, just check if it needs starting
        let status = ctrl.get_runtime_status();
        tracing::info!(
            block_id = %block_id,
            status = %status.shellprocstatus,
            "[dnd-debug] existing controller — skipping spawn (no cmd:cwd seed)"
        );
        if status.shellprocstatus == STATUS_INIT {
            return Some(self.restart_existing(ctrl));
        }
        if status.shellprocstatus == STATUS_DONE {
            if self.respawn_if_done {
                return Some(self.restart_existing(ctrl));
            }
            return Some(Err(RESYNC_ERR_ALREADY_EXITED.to_string()));
        }
        Some(Ok(()))
    }

    fn restart_existing(&self, ctrl: &Arc<dyn Controller>) -> Result<(), String> {
        if self.leave_stopped {
            return Ok(());
        }
        refresh_agent_skill_files(&self.block.meta, &self.mstore, &self.id_store, &self.identity_store);
        ctrl.start(self.block.meta.clone(), self.rt_opts.clone(), self.force)
    }

    /// Create a controller of `controller_type`, register it and start it.
    ///
    /// Not in a folder a container agent can write, for a controller that starts the agent's CLI itself
    /// ([`start_refusal`]).
    pub(super) fn create_and_start(self, controller_type: &str) -> Result<(), String> {
        if let Some(why) = start_refusal(controller_type, &self.block.meta) {
            return Err(why);
        }
        refresh_agent_skill_files(&self.block.meta, &self.mstore, &self.id_store, &self.identity_store);
        // A durable controller that just set `plain` asked for a plain shell next time; take it
        // once so the restart cannot route back to the same failing probe.
        let plain_next = durable_mode::take_plain_next(&self.block.oid);
        match controller_type {
            // A durable SSH pane: the shell lives in the helper's session on the
            // host, reached over ssh (durable_ssh.rs), or in a tmux session
            // AgentMux owns there when the helper cannot be used (tmux support
            // spec §4). Same `shell` type and connection name as the meta says,
            // so a resync keeps it.
            BLOCK_CONTROLLER_SHELL
                if !plain_next
                    && (durable_mode::wants(
                        &self.block.meta,
                        self.config.as_ref().map(|c| c.get_full_config()).as_deref(),
                    ) || (durable_mode::tmux_fallback_on(
                        &self.block.meta,
                        self.config.as_ref().map(|c| c.get_full_config()).as_deref(),
                    ) && !crate::backend::tmux::known_missing(
                        &super::super::obj::meta_get_string(
                            &self.block.meta,
                            META_KEY_CONNECTION,
                            "",
                        ),
                    ))) =>
            {
                self.start_durable_ssh()
            }
            BLOCK_CONTROLLER_SHELL | BLOCK_CONTROLLER_CMD => self.start_shell(controller_type),
            BLOCK_CONTROLLER_SUBPROCESS => self.start_subprocess(),
            BLOCK_CONTROLLER_PERSISTENT => self.start_persistent(),
            BLOCK_CONTROLLER_ACP => self.start_acp(),
            BLOCK_CONTROLLER_MSP => self.start_msp(),
            BLOCK_CONTROLLER_APP_SERVER => self.start_app_server(),
            BLOCK_CONTROLLER_TMUX => self.start_tmux(),
            _ => Err(format!("unknown controller type: {controller_type}")),
        }
    }

    /// When the user declines the helper, the pane restarts as a plain
    /// SSH terminal: the same resync, forced, which then finds the
    /// pane no longer durable (durable_mode::wants).
    fn durable_fallback(&self) -> durable_ssh::Fallback {
        let block_id = self.block.oid.clone();
        let (tab_id, rt_opts) = (self.tab_id.to_string(), self.rt_opts.clone());
        let (broker, event_bus, mstore, filestore) = (
            self.broker.clone(),
            self.event_bus.clone(),
            self.mstore.clone(),
            self.filestore.clone(),
        );
        let (id_store, identity_store, registry) =
            (self.id_store.clone(), self.identity_store.clone(), self.registry.clone());
        let (boot_id, auth_key, config) = (self.boot_id.clone(), self.auth_key.to_string(), self.config.clone());
        Arc::new(move || {
            let Some(block) = mstore.as_ref().and_then(|s| s.get::<Block>(&block_id).ok().flatten()) else {
                return false;
            };
            // Still durable: a restart would only start the same
            // durable controller again. Leave the pane stopped.
            if durable_mode::wants(&block.meta, config.as_ref().map(|c| c.get_full_config()).as_deref()) {
                tracing::warn!(block_id = %block_id, "durable ssh: still durable, not falling back");
                return false;
            }
            if let Err(e) = resync_controller(
                &block,
                &tab_id,
                rt_opts.clone(),
                true,
                true,
                broker.clone(),
                event_bus.clone(),
                mstore.clone(),
                filestore.clone(),
                id_store.clone(),
                identity_store.clone(),
                registry.clone(),
                boot_id.clone(),
                &auth_key,
                config.clone(),
            ) {
                tracing::warn!(block_id = %block_id, error = %e, "durable ssh: plain terminal fallback failed");
                return false;
            }
            true
        })
    }

    fn start_durable_ssh(self) -> Result<(), String> {
        let fallback = self.durable_fallback();
        let ctrl = Arc::new(durable_ssh::DurableSshController::new(
            self.block.oid.clone(),
            self.broker,
            self.event_bus,
            self.mstore,
            self.filestore,
            self.auth_key.to_string(),
            self.config.clone(),
            Some(fallback),
        ));
        register_controller(&self.block.oid, ctrl.clone());
        ctrl.start(self.block.meta.clone(), self.rt_opts, self.force)
    }

    fn start_shell(self, controller_type: &str) -> Result<(), String> {
        let ctrl = shell::ShellController::new(
            controller_type.to_string(),
            self.tab_id.to_string(),
            self.block.oid.clone(),
            self.broker,
            self.event_bus,
            self.mstore,
            self.filestore,
            self.auth_key.to_string(),
        )
        .with_config(self.config);
        let ctrl = Arc::new(ctrl);
        register_controller(&self.block.oid, ctrl.clone());
        let result = ctrl.start(self.block.meta.clone(), self.rt_opts, self.force);
        // ShellController::new starts with is_agent_pane: false and start()
        // only sets it (synchronously, before returning — shell/lifecycle.rs's
        // start()) after actually spawning. register_controller's notification
        // above therefore fired before list_agent_panes()'s is_agent() filter
        // would have included this block; notify again now that start() has
        // run so the classified state gets an authoritative announcement too,
        // instead of depending solely on a proxy event or the poll.
        notify_tracked_blocks_changed();
        result
    }

    fn start_subprocess(self) -> Result<(), String> {
        let ctrl = subprocess::SubprocessController::new(
            self.tab_id.to_string(),
            self.block.oid.clone(),
            self.broker,
            self.event_bus,
            self.mstore,
            self.filestore,
            self.registry,
            self.boot_id,
        );
        let ctrl = Arc::new(ctrl);
        ctrl.set_self_ref();
        register_controller(&self.block.oid, ctrl.clone());
        // What the controller this one replaces had queued behind its turn runs now.
        if !self.leave_stopped {
            ctrl.run_queue_left_by_replaced();
        }
        let result = start_new(ctrl.as_ref(), self.leave_stopped, self.block, self.rt_opts, self.force);
        notify_tracked_blocks_changed();
        result
    }

    fn start_persistent(self) -> Result<(), String> {
        let ctrl = persistent::PersistentSubprocessController::new(
            self.tab_id.to_string(),
            self.block.oid.clone(),
            self.broker,
            self.event_bus,
            self.mstore,
            self.filestore,
        )
        .with_identity_stores(self.id_store, self.identity_store, self.auth_key.to_string())
        // One live instance per agent (SPEC_AGENT_SINGLE_LIVE_INSTANCE_2026_09_24).
        .with_agent_lease_store(self.registry, self.boot_id);
        let ctrl = Arc::new(ctrl);
        ctrl.set_self_ref();
        register_controller(&self.block.oid, ctrl.clone());
        let result = start_new(ctrl.as_ref(), self.leave_stopped, self.block, self.rt_opts, self.force);
        notify_tracked_blocks_changed();
        result
    }

    fn start_acp(self) -> Result<(), String> {
        if let Some(refusal) = handed_over_start_refusal(&self.mstore, &self.block.meta) {
            return Err(refusal);
        }
        let ctrl = acp::AcpController::new(
            self.tab_id.to_string(),
            self.block.oid.clone(),
            self.broker,
            self.event_bus,
            self.mstore,
            self.filestore,
        )
        .with_auth_key(self.auth_key.to_string())
        .with_identity_store(self.identity_store.clone())
        .with_id_store(self.id_store.clone());
        let ctrl = Arc::new(ctrl);
        register_controller(&self.block.oid, ctrl.clone());
        let result = start_new(ctrl.as_ref(), self.leave_stopped, self.block, self.rt_opts, self.force);
        notify_tracked_blocks_changed();
        result
    }

    fn start_msp(self) -> Result<(), String> {
        if let Some(refusal) = handed_over_start_refusal(&self.mstore, &self.block.meta) {
            return Err(refusal);
        }
        let ctrl = msp::MspController::new(
            self.block.oid.clone(),
            self.broker,
            self.event_bus,
            self.mstore,
            self.filestore,
        )
        .with_auth_key(self.auth_key.to_string())
        .with_identity_store(self.identity_store.clone())
        .with_id_store(self.id_store.clone());
        let ctrl = Arc::new(ctrl);
        register_controller(&self.block.oid, ctrl.clone());
        let result = start_new(ctrl.as_ref(), self.leave_stopped, self.block, self.rt_opts, self.force);
        notify_tracked_blocks_changed();
        result
    }

    /// A mirrored tmux pane: the keys typed in it go to the pane of the attached session.
    fn start_tmux(self) -> Result<(), String> {
        let ctrl = Arc::new(tmux_pane::TmuxPaneController::new(self.block.oid.clone()));
        register_controller(&self.block.oid, ctrl.clone());
        ctrl.start(self.block.meta.clone(), self.rt_opts, self.force)
    }

    fn start_app_server(self) -> Result<(), String> {
        if let Some(refusal) = handed_over_start_refusal(&self.mstore, &self.block.meta) {
            return Err(refusal);
        }
        let ctrl = app_server_controller::AppServerController::new(
            self.block.oid.clone(),
            self.broker,
            self.event_bus,
            self.mstore,
            self.filestore,
        )
        .with_identity_store(self.identity_store.clone());
        let ctrl = Arc::new(ctrl);
        ctrl.set_self_ref();
        register_controller(&self.block.oid, ctrl.clone());
        start_new(ctrl.as_ref(), self.leave_stopped, self.block, self.rt_opts, self.force)
    }
}

/// Whether this resync leaves the agent stopped: somebody stopped it or it is open in another pane, and nobody asks for a start. `IfEnded` asks for one
/// also where there is no ended process to replace, as for an agent with no controller yet after a restart. Only for a
/// controller that runs an agent's CLI, not a terminal's shell or command.
pub(super) fn leaves_stopped(block: &Block, controller_type: &str, asked: Force) -> bool {
    let runs_an_agent = matches!(
        controller_type,
        BLOCK_CONTROLLER_SUBPROCESS | BLOCK_CONTROLLER_PERSISTENT | BLOCK_CONTROLLER_ACP | BLOCK_CONTROLLER_MSP | BLOCK_CONTROLLER_APP_SERVER
    );
    if asked != Force::Never || !runs_an_agent {
        return false;
    }
    let elsewhere = core::closed_for_another_pane(&block.meta);
    let leaves = elsewhere || core::stopped_on_purpose(&block.meta);
    if leaves {
        tracing::info!(block_id = %block.oid, elsewhere, "resync_controller: the agent is recorded as stopped, or open in another pane; its controller is registered and not started");
    }
    leaves
}

/// A controller that can be registered for an agent somebody stopped. Every agent controller has to say how.
pub(super) trait LeftStopped: Controller {
    /// Say `done`, as after a stop, on a controller that has started nothing: no process is ended and no record is written.
    /// The next message or an explicit start runs the agent.
    fn left_stopped(&self);
}

/// Start the agent controller just registered, or leave it stopped for an agent somebody stopped.
fn start_new<C: LeftStopped>(ctrl: &C, leave_stopped: bool, block: &Block, rt_opts: Option<serde_json::Value>, force: bool) -> Result<(), String> {
    if leave_stopped {
        ctrl.left_stopped();
        Ok(())
    } else {
        ctrl.start(block.meta.clone(), rt_opts, force).inspect_err(|e| {
            if persistent::is_held_elsewhere_error(e) {
                ctrl.left_stopped();
            }
        })
    }
}

/// The refusal to start a pane's agent here while its shared record says it was handed to another computer: the controllers
/// below have no lease path of their own, and a resync reaches them without a turn.
pub(super) fn handed_over_start_refusal(mstore: &Option<Arc<Store>>, meta: &crate::backend::obj::MetaMapType) -> Option<String> {
    let uid = crate::backend::obj::meta_get_string(meta, "agentId", "");
    let name = crate::backend::obj::meta_get_string(meta, "agentName", "");
    crate::backend::agent_admission::handed_over_check(mstore.as_ref()?, &uid, &name)
}

/// Why a controller of `controller_type` is not created for the agent on a pane with `meta`: its CLI starts
/// with the controller (a terminal agent, a session agent, an app-server agent), and in a folder a container
/// agent can write nothing on that path keeps a CLI to the MCP servers set in AgentMux, Claude Code included
/// (`mcp_folder_rule::refusal`). A turn-based agent's controller (subprocess, persistent) starts no CLI: each
/// turn starts it, and asks `mcp_folder_rule::turn_refusal` there.
pub(super) fn start_refusal(controller_type: &str, meta: &crate::backend::obj::MetaMapType) -> Option<String> {
    if matches!(controller_type, BLOCK_CONTROLLER_SUBPROCESS | BLOCK_CONTROLLER_PERSISTENT) {
        return None;
    }
    crate::backend::mcp_folder_rule::refusal(meta)
}

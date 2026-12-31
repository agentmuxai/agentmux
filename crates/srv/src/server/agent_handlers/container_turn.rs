// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! Getting a container agent's container ready for a turn: the container is
//! running, and the provider CLI is installed in it.
//!
//! This is the first thing a container turn does, inside the turn's own task
//! (`SubprocessController::spawn_container_turn`), NOT inside the RPC handler
//! that accepted the message: downloading the image takes minutes, and the RPC
//! engine drops a handler after five seconds, which cancelled the download for
//! good. The handler only records the [`ContainerStartup`] on the controller
//! and queues the turn.
//!
//! Spec: docs/specs/SPEC_CONTAINER_AGENTS_AT_PARITY_2026_10_27.md (P0, P1, P2),
//! docs/specs/SPEC_CONTAINER_AGENTS_WORK_FOR_EVERYONE_2026_10_07.md.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use serde_json::{json, Value};

use crate::backend::cli_notice::{self, ContainerStartState, InstallState};
use crate::backend::container::{CliProvision, ContainerError, ContainerManager, ContainerMountSpec, StartEvent, StartObserver};
use crate::backend::container::if_dropped::IfDropped;
use crate::backend::container::cli::CliInstall;
use crate::backend::container::image::resolve_container_image;
use crate::backend::container::own_login;
use crate::backend::runtime_adapter::{ContainerAdapter, ContainerLaunch, RuntimeAdapter, RuntimeKind};

/// Everything needed to get a container agent's container ready, owned, so it
/// can outlive the request that asked for it.
pub(crate) struct ContainerStartup {
    pub cm: ContainerManager,
    pub block_id: String,
    pub container_name: String,
    /// The stored `agent:container_image`; empty means the default image.
    pub image: String,
    pub volumes: Vec<String>,
    pub mount_spec: ContainerMountSpec,
    /// The agent is pointed at a gateway route: a missing Claude login does not stop its container from starting.
    pub login_optional: bool,
    /// The agent's own environment as its turn gets it: what the sign-in question is asked with.
    pub auth_env: Vec<(String, String)>,
    pub provider_id: String,
    pub container_command: String,
    pub broker: Arc<crate::backend::mps::Broker>,
    pub filestore: Arc<crate::backend::storage::filestore::FileStore>,
    pub mstore: Arc<crate::backend::storage::store::Store>,
}

/// Why a container is not ready for a turn; each carries the text the pane gets.
enum Refused {
    /// Everything is up and only the Claude sign-in is missing.
    SignIn(String),
    Other(String),
}

impl Refused {
    fn message(self) -> String {
        match self {
            Self::SignIn(message) | Self::Other(message) => message,
        }
    }
}

/// The step the controller runs at the start of each container turn.
pub(crate) fn startup_step(startup: ContainerStartup) -> crate::backend::blockcontroller::subprocess::StartupStep {
    use crate::backend::blockcontroller::subprocess::StartupFailure;
    let startup = Arc::new(startup);
    Arc::new(move || {
        let startup = Arc::clone(&startup);
        Box::pin(async move {
            startup.run_reporting(true).await.map_err(|refused| match refused {
                Refused::SignIn(message) => {
                    let asked = Arc::clone(&startup);
                    let signed_in: crate::backend::blockcontroller::subprocess::SignInCheck = Arc::new(move || {
                        let asked = Arc::clone(&asked);
                        Box::pin(async move { asked.signed_in_now().await })
                    });
                    StartupFailure { message, signed_in: Some(signed_in) }
                }
                Refused::Other(message) => message.into(),
            })
        })
    })
}

/// What `claude auth status` is asked with: the turn's environment, without what is the host's alone and without
/// AgentMux's own credentials, which the question has no use for.
fn sign_in_question_env(env_vars: &std::collections::HashMap<String, String>) -> Vec<(String, String)> {
    env_vars
        .iter()
        .filter(|(name, _)| !crate::backend::agent_env_scope::host_only(name) && !name.starts_with("AGENTMUX_"))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

impl ContainerStartup {
    /// For the container agent in `block_meta`: its container, and the mounts for the account bound to it
    /// (`env_vars` as the identity injection left them) and its workspace. `AGENTMUX_LOCAL_URL` in
    /// `env_vars` is rewritten to how the container reaches this srv. The turn's start-up and the
    /// pre-start both build theirs here, so the container is the same whichever comes first.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn for_block(
        cm: ContainerManager,
        block_id: &str,
        block_meta: &crate::backend::obj::MetaMapType,
        env_vars: &mut std::collections::HashMap<String, String>,
        working_dir: &str,
        broker: Arc<crate::backend::mps::Broker>,
        filestore: Arc<crate::backend::storage::filestore::FileStore>,
        mstore: Arc<crate::backend::storage::store::Store>,
    ) -> Self {
        let mut spec = ContainerSpec::of(block_meta, env_vars, working_dir);
        let login_optional = crate::backend::container::mounts::on_a_gateway_route(env_vars);
        let auth_env = sign_in_question_env(env_vars);
        spec.mount_spec.limits = crate::backend::container::limits::ContainerLimits::of_agent(&mstore, &crate::backend::obj::meta_get_string(block_meta, "agentId", ""));
        // What `set_files` may upload from: the folder the container sees as /workspace.
        crate::backend::spawn_env::workspaces::record_container_workspace(block_id, spec.mount_spec.workspace_host_dir.as_deref());
        Self {
            cm,
            block_id: block_id.to_string(),
            container_name: spec.container_name,
            image: spec.image,
            volumes: spec.volumes,
            mount_spec: spec.mount_spec,
            login_optional,
            auth_env,
            provider_id: spec.provider_id,
            container_command: spec.container_command,
            broker,
            filestore,
            mstore,
        }
    }
}

/// The adapter for the container agent in `block_meta`: its container is readied at the start of each
/// turn, and a turn is a `docker exec` in it. See [`ContainerStartup::for_block`] for what `env_vars` and
/// `working_dir` are used for.
#[allow(clippy::too_many_arguments)]
pub(crate) fn container_adapter_for_block(
    cm: ContainerManager,
    block_id: &str,
    block_meta: &crate::backend::obj::MetaMapType,
    env_vars: &mut std::collections::HashMap<String, String>,
    working_dir: &str,
    broker: Arc<crate::backend::mps::Broker>,
    filestore: Arc<crate::backend::storage::filestore::FileStore>,
    mstore: Arc<crate::backend::storage::store::Store>,
) -> ContainerAdapter {
    let startup = ContainerStartup::for_block(cm.clone(), block_id, block_meta, env_vars, working_dir, broker, filestore, mstore);
    let image = resolve_container_image(&startup.image);
    let launch = ContainerLaunch {
        cm,
        container_name: startup.container_name.clone(),
        container_command: startup.container_command.clone(),
        provider_id: startup.provider_id.clone(),
        startup: startup_step(startup),
    };
    tracing::info!(
        block_id = %block_id,
        container = %launch.container_name,
        image = %image,
        "container agent turn: bollard exec (env via Docker socket, not argv)",
    );
    ContainerAdapter::with_launch(launch)
}

/// What a container agent's pane says about its container, apart from the services that run it.
struct ContainerSpec {
    container_name: String,
    image: String,
    volumes: Vec<String>,
    mount_spec: ContainerMountSpec,
    provider_id: String,
    container_command: String,
}

impl ContainerSpec {
    fn of(block_meta: &crate::backend::obj::MetaMapType, env_vars: &mut std::collections::HashMap<String, String>, working_dir: &str) -> Self {
        use crate::backend::obj::meta_get_string;
        // The agent id (a UUID) is always valid as a Docker name; a display name can have spaces.
        let agent_id = meta_get_string(block_meta, "agentId", "");
        let volumes_json = meta_get_string(block_meta, "agent:container_volumes", "[]");
        // `CLAUDE_CONFIG_DIR` is a host path, host-only (`agent_env_scope`), so mounting it is the
        // only way the in-container CLI sees the bound account's credentials.
        let mount_spec = ContainerMountSpec::for_agent(env_vars, working_dir, &agent_id);
        // A container can't reach the loopback address this process sees.
        if let Ok(local_url) = std::env::var("AGENTMUX_LOCAL_URL") {
            env_vars.insert("AGENTMUX_LOCAL_URL".to_string(), RuntimeKind::Container.adapter().srv_endpoint(&local_url));
        }
        Self {
            container_name: crate::backend::container::container_name_for_slug(&agent_id),
            image: meta_get_string(block_meta, "agent:container_image", ""),
            volumes: serde_json::from_str(&volumes_json).unwrap_or_default(),
            mount_spec,
            provider_id: meta_get_string(block_meta, "agentProvider", "claude"),
            container_command: meta_get_string(block_meta, "agent:container_command", "claude"),
        }
    }
}

/// Whether a pre-start applies: a container agent whose pane has run nothing yet. A pane that is running a
/// turn, or has run one, is left to the turn's own start-up.
fn prestart_applies(agent_mode: &str, runtime_status: &str) -> bool {
    RuntimeKind::of_agent_mode(agent_mode).is_container() && runtime_status == crate::backend::blockcontroller::STATUS_INIT
}

/// Where a block's pre-start is.
enum Prestart {
    /// Preparing; no task yet.
    Preparing,
    /// The pane closed before the task existed: it must not start one.
    Cancelled,
    /// Running; closing the pane aborts it.
    Running(tokio::task::AbortHandle),
}

/// Blocks whose pre-start is under way, so a second request for one does nothing, and how to end it.
static PRESTARTING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, Prestart>>> =
    std::sync::LazyLock::new(Default::default);

struct PrestartSlot(String);

impl PrestartSlot {
    fn take(block_id: &str) -> Option<Self> {
        let mut map = PRESTARTING.lock().unwrap_or_else(|e| e.into_inner());
        match map.entry(block_id.to_string()) {
            std::collections::hash_map::Entry::Occupied(_) => None,
            std::collections::hash_map::Entry::Vacant(v) => {
                v.insert(Prestart::Preparing);
                Some(Self(block_id.to_string()))
            }
        }
    }

    /// Whether the pane closed while this was preparing.
    fn cancelled(&self) -> bool {
        matches!(PRESTARTING.lock().unwrap_or_else(|e| e.into_inner()).get(&self.0), Some(Prestart::Cancelled))
            || crate::backend::blockcontroller::is_closing(&self.0)
    }

    /// The task exists. If the pane closed since `cancelled` was asked, it ends here.
    fn running(&self, task: tokio::task::AbortHandle) {
        let mut map = PRESTARTING.lock().unwrap_or_else(|e| e.into_inner());
        match map.get_mut(&self.0) {
            Some(state @ Prestart::Preparing) => *state = Prestart::Running(task),
            _ => task.abort(),
        }
    }
}

/// End the pre-start of a pane that is closing, so a start still pulling its image can't create and run a
/// container for a pane that is gone. The caller stops the container afterwards. Nothing under way: nothing done.
pub(crate) fn cancel_prestart(block_id: &str) {
    // Aborted outside the lock: ending the task drops its slot, which takes the lock.
    let task = match PRESTARTING.lock().unwrap_or_else(|e| e.into_inner()).get_mut(block_id) {
        Some(state @ Prestart::Preparing) => {
            *state = Prestart::Cancelled;
            None
        }
        Some(Prestart::Running(task)) => Some(task.clone()),
        _ => None,
    };
    if let Some(task) = task {
        task.abort();
    }
}

impl Drop for PrestartSlot {
    fn drop(&mut self) {
        PRESTARTING.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
    }
}

/// Begin a new container agent's start (image, container, CLI) in the background, so its first message
/// finds a warm container. Only for a container agent whose pane has run nothing, and only once its account
/// resolves (the mounts carry the account's credentials: starting without them would make the wrong
/// container). The first message's own start-up shares the container's locks, so nothing is done twice.
pub(crate) async fn prestart(deps: &super::input::AgentTurnDeps, block_id: String) -> Result<(), String> {
    let Some(block) = deps.mstore.get::<crate::backend::obj::Block>(&block_id).map_err(|e| format!("prestart: load block: {e}"))? else {
        return Ok(());
    };
    let agent_mode = crate::backend::obj::meta_get_string(&block.meta, "agentMode", "host");
    // An ACP harness's controller makes its own container as the pane starts; a second, Claude-shaped start would only race it.
    if crate::backend::container::acp_start::runs_in_container(&crate::backend::obj::meta_get_string(&block.meta, "agentProvider", "")) {
        return Ok(());
    }
    // A harness with no container build makes no container: its first message is refused with the reason (`container_build_refusal`).
    let provider = crate::backend::obj::meta_get_string(&block.meta, "agentProvider", "");
    if !provider.is_empty() && !crate::backend::container::acp_start::has_container_build(&provider) {
        return Ok(());
    }
    let status = crate::backend::blockcontroller::get_controller(&block_id).map(|c| c.get_runtime_status().shellprocstatus);
    if !prestart_applies(&agent_mode, status.as_deref().unwrap_or("")) {
        return Ok(());
    }
    let Some(slot) = PrestartSlot::take(&block_id) else { return Ok(()) };
    let began = Instant::now();
    let cm = match deps.container_manager.get_or_explain().await {
        Ok(cm) => cm,
        Err(e) => {
            // Nobody asked for this start, so no turn ends with the reason: the pane's start row says it.
            let provider = crate::backend::obj::meta_get_string(&block.meta, "agentProvider", "claude");
            let frame = cli_notice::container_start_frame(&uuid::Uuid::new_v4().to_string(), &provider, "", ContainerStartState::Failed, None, None, Some(&e));
            cli_notice::append_to_pane(&deps.broker, &deps.filestore_gate, &deps.mstore, &block_id, &frame);
            return Err(e);
        }
    };
    let working_dir = crate::backend::obj::meta_get_string(&block.meta, "cmd:cwd", "");
    let mut env_vars = match crate::backend::spawn_env::build::build_persistent_spawn_env(
        deps.mstore.clone(),
        deps.id_store.clone(),
        deps.identity_store.clone(),
        Some(deps.broker.clone()),
        &block.meta,
        &block_id,
        &deps.auth_key,
        crate::backend::blockcontroller::cmd_env_of(&block.meta),
    )
    .await
    {
        Ok(env) => env,
        Err(e) => {
            tracing::info!(block_id = %block_id, error = %e, "container pre-start skipped: no account to start it with yet");
            return Ok(());
        }
    };
    let startup = ContainerStartup::for_block(
        cm,
        &block_id,
        &block.meta,
        &mut env_vars,
        &working_dir,
        deps.broker.clone(),
        deps.filestore_gate.clone(),
        deps.mstore.clone(),
    );
    // The pane may have closed while the account and mounts were resolved; closing sees the entry from here on.
    if slot.cancelled() {
        return Ok(());
    }
    // The slot outlives the task (the waiter below drops it), so the handle is always set on a live entry.
    let task = tokio::spawn({
        let slot_block = block_id.clone();
        async move {
            // A failure is on the pane as the start row's Failed state; the first message tries again.
            match startup.run_quietly().await {
                Ok(()) => startup.note_waiting_for_message(began.elapsed().as_secs_f64()),
                Err(e) => tracing::info!(block_id = %slot_block, error = %e, "container pre-start did not finish"),
            }
        }
    });
    slot.running(task.abort_handle());
    tokio::spawn(async move {
        // Holds the slot until the pre-start ends, however it ends (finished, failed or aborted).
        let _ = task.await;
        drop(slot);
    });
    Ok(())
}

/// A container a sign-in can run in.
pub(crate) struct SignInTarget {
    pub cm: ContainerManager,
    pub container: String,
    /// The CLI as the container names it.
    pub command: String,
}

/// The container of the pane's agent, up, with its CLI and its account's login folder mounted, as a turn would have it:
/// what a sign-in needs. Being signed out is not a failure here.
pub(crate) async fn ready_for_sign_in(deps: &super::input::AgentTurnDeps, block_id: &str) -> Result<SignInTarget, String> {
    let block = deps.mstore.get::<crate::backend::obj::Block>(block_id).ok().flatten().ok_or("the agent's pane is gone")?;
    let cm = deps.container_manager.get_or_explain().await?;
    let working_dir = crate::backend::obj::meta_get_string(&block.meta, "cmd:cwd", "");
    let mut env_vars = crate::backend::spawn_env::build::build_persistent_spawn_env(
        deps.mstore.clone(),
        deps.id_store.clone(),
        deps.identity_store.clone(),
        Some(deps.broker.clone()),
        &block.meta,
        block_id,
        &deps.auth_key,
        crate::backend::blockcontroller::cmd_env_of(&block.meta),
    )
    .await
    .map_err(|e| e.to_string())?;
    let startup = ContainerStartup::for_block(
        cm.clone(),
        block_id,
        &block.meta,
        &mut env_vars,
        &working_dir,
        deps.broker.clone(),
        deps.filestore_gate.clone(),
        deps.mstore.clone(),
    );
    match cm.running_with_login(&startup.container_name, &startup.mount_spec).await {
        Ok(Some(true)) => {}
        Ok(Some(false)) => return Err("This agent's container doesn't have this account's login folder. Send it a message when it is idle, then sign in.".to_string()),
        // Not running, so there is no turn in it to lose.
        Ok(None) => match startup.run_reporting(false).await {
            Ok(()) | Err(Refused::SignIn(_)) => {}
            Err(refused) => return Err(refused.message()),
        },
        Err(e) => {
            tracing::warn!(container = %startup.container_name, error = %e, "container sign-in: could not look at the container");
            return Err("Couldn't check the agent's container, so the sign-in didn't start. Try again.".to_string());
        }
    }
    Ok(SignInTarget { cm, container: startup.container_name.clone(), command: startup.container_command.clone() })
}

/// The `result` frame that ends a turn with an error and carries `message`.
pub(crate) fn error_result_frame(message: &str) -> Value {
    json!({
        "type": "result",
        "is_error": true,
        "subtype": "error_during_execution",
        "error": {"message": format!("[AgentMux] {message}")}
    })
}

/// What a container agent's turn does to its workspace folder on the host before the container has it: the
/// folder is marked as a container agent's, so a host agent given it later gets only the MCP servers AgentMux
/// writes (`mcp_folder_rule`), and signing keys an earlier launch left in its `.mcp.json` come out.
fn before_the_container_has_the_folder(dir: &str) {
    crate::backend::mcp_folder_rule::mark(dir);
    crate::backend::mcp_json_identity::strip_workspace_signing_keys(dir);
}

/// The containers whose CLI has answered that it is signed in to Claude, so a turn does not ask again. Each is kept with the
/// login folder it answered for: an agent moved to another account gets a container of the same name on another folder.
fn signed_in_containers() -> std::sync::MutexGuard<'static, std::collections::HashSet<(String, String)>> {
    static SIGNED_IN: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<(String, String)>>> = std::sync::OnceLock::new();
    SIGNED_IN.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// A container started anew is asked again.
fn forget_signed_in(container: &str) {
    signed_in_containers().retain(|(name, _)| name != container);
}

/// The container's own Claude login folder is there to be mounted. A mount that would expose the other accounts' logins is
/// refused for every agent; a folder that can't be made stops a plan agent with the reason, and only drops the mount for an
/// agent on a gateway route, which has no Claude login to use.
fn own_login_outcome(spec: &ContainerMountSpec, optional: bool) -> Result<Option<String>, ContainerError> {
    let Some(dir) = spec.claude_config_host_dir.clone() else { return Ok(None) };
    if let Some(root) = own_login::logins_home() {
        if own_login::is_exposed(&root, &spec.bound_host_dirs()) {
            return Err(ContainerError::NoLogin("the folder that holds the containers' Claude logins would be visible inside a container".to_string()));
        }
    }
    match own_login::ensure_dir(&dir) {
        Ok(()) => Ok(Some(dir)),
        Err(reason) if optional => {
            tracing::info!(reason = %reason, "container agent: no login folder to mount; it runs on its route's key");
            Ok(None)
        }
        Err(reason) => Err(ContainerError::NoLogin(reason)),
    }
}

/// The `agent:container_image` the pane `block_id` has now, or `captured` when the pane cannot be read.
fn image_the_pane_says(mstore: &crate::backend::storage::store::Store, block_id: &str, captured: &str) -> String {
    match mstore.get::<crate::backend::obj::Block>(block_id) {
        Ok(Some(block)) => crate::backend::obj::meta_get_string(&block.meta, "agent:container_image", captured),
        _ => captured.to_string(),
    }
}

impl ContainerStartup {
    /// Start the container, then make sure the provider CLI is in it. The pane
    /// shows each step that takes time (frames persisted, so they survive a
    /// reload). On failure it gets a plain-language error frame and the same
    /// text is returned.
    pub(crate) async fn run(&self) -> Result<(), String> {
        self.run_reporting(true).await.map_err(Refused::message)
    }

    /// [`run`](Self::run) for a start nobody asked for yet (the pre-start): a failure shows as its start or
    /// install row, with no error result on the pane, since no turn is there to end with one.
    pub(crate) async fn run_quietly(&self) -> Result<(), String> {
        // No turn holds the container here, so an agent whose container runs an older agent image than this
        // AgentMux moves to the current one before it starts, and the pane says so. (A turn's own start holds the
        // update gate shared for the whole turn, so it cannot do this: it would always find the gate taken.)
        crate::server::app_api::container_update::update_if_idle(
            &self.cm,
            &self.container_name,
            &self.current_image(),
            &self.provider_id,
            &self.block_id,
            &self.broker,
            &self.filestore,
            &self.mstore,
        )
        .await;
        self.run_reporting(false).await.map_err(Refused::message)
    }

    /// The image the pane says now: a message queued behind a turn captured its image when it was sent, and the image
    /// may have been changed since (`Agents update_container` with `container_image`), so the pane's record is read again.
    fn current_image(&self) -> String {
        image_the_pane_says(&self.mstore, &self.block_id, &self.image)
    }

    async fn run_reporting(&self, report_failure: bool) -> Result<(), Refused> {
        // The workspace is mounted into the container: signing keys an earlier launch wrote into its
        // .mcp.json come out before it starts (and a launch no longer writes them), and it is marked.
        if let Some(dir) = self.mount_spec.workspace_host_dir.clone() {
            let _ = tokio::task::spawn_blocking(move || before_the_container_has_the_folder(&dir)).await;
        }
        // The container is never given the host's Claude login: it signs in on its own, in a file of its own that AgentMux only mounts.
        let mut mount_spec = self.mount_spec.clone();
        match own_login_outcome(&mount_spec, self.login_optional) {
            Ok(dir) => mount_spec.claude_config_host_dir = dir,
            Err(e) => return Err(Refused::Other(self.fail(&e, report_failure))),
        }
        let image = resolve_container_image(&self.current_image());
        let row = cli_notice::ContainerStartRow::new(&self.provider_id);
        // Whether anything was shown: a container that was already up says
        // nothing, so a normal turn gets no start-up row.
        let shown = AtomicBool::new(false);
        let say = |frame: Value| cli_notice::append_to_pane(&self.broker, &self.filestore, &self.mstore, &self.block_id, &frame);
        let start_row = |state: ContainerStartState, percent: Option<u8>, image: &str, error: Option<&str>| say(row.frame(state, percent, image, error));
        // A stop drops this future while the row says "Downloading…"; the
        // guard then ends that row so a reload doesn't show it for good.
        let row_open = IfDropped::new(|| {
            if shown.load(Ordering::Relaxed) {
                start_row(ContainerStartState::Failed, None, &image, Some("Stopped before the container was ready"));
            }
        });
        let observe = |event: StartEvent<'_>| {
            shown.store(true, Ordering::Relaxed);
            say(row.on(event, &image));
        };
        if let Err(e) = self.ensure_container(&image, &mount_spec, &observe).await {
            if shown.load(Ordering::Relaxed) {
                start_row(ContainerStartState::Failed, None, &image, Some(&e.user_message()));
            }
            row_open.disarm();
            return Err(Refused::Other(self.fail(&e, report_failure)));
        }
        // Dev servers the agent asked to have kept up come back with the container.
        crate::backend::dev_keepalive::restore_in_background(&self.cm, &self.container_name);
        self.note_large_caches();
        if shown.load(Ordering::Relaxed) {
            start_row(ContainerStartState::Ready, None, &image, None);
        } else {
            let (cm, name) = (&self.cm, &self.container_name);
            crate::server::app_api::container_update::note_outdated(cm, name, &self.current_image(), &self.provider_id, &self.block_id, &self.broker, &self.filestore, &self.mstore).await;
        }
        row_open.disarm();

        let Some(install) = CliInstall::for_provider(&self.provider_id, &self.container_command) else {
            return Ok(());
        };
        let install_id = uuid::Uuid::new_v4().to_string();
        let notice = |state: InstallState, seconds: Option<f64>, error: Option<&str>| {
            let frame = cli_notice::install_frame(&install_id, &install.provider_id, &install.version, state, seconds, error);
            cli_notice::append_to_pane(&self.broker, &self.filestore, &self.mstore, &self.block_id, &frame);
        };

        let started_install = AtomicBool::new(false);
        // Same for a stop during the install, which also reaps it in the container.
        let install_open = IfDropped::new(|| {
            if started_install.load(Ordering::Relaxed) {
                notice(InstallState::Failed, None, Some("Stopped before the install finished"));
            }
        });
        let outcome = self
            .cm
            .provision_cli(&self.container_name, &install, || {
                started_install.store(true, Ordering::Relaxed);
                notice(InstallState::Installing, None, None);
            })
            .await;
        install_open.disarm();
        match outcome {
            Ok(CliProvision::Present) => self.require_sign_in(report_failure).await,
            Ok(CliProvision::Installed { seconds }) => {
                notice(InstallState::Installed, Some(seconds), None);
                self.require_sign_in(report_failure).await
            }
            Err(e) => {
                if started_install.load(Ordering::Relaxed) {
                    let detail = match &e {
                        ContainerError::CliInstall { detail, .. } => detail.clone(),
                        other => other.to_string(),
                    };
                    notice(InstallState::Failed, None, Some(&detail));
                }
                Err(Refused::Other(self.fail(&e, report_failure)))
            }
        }
    }

    /// A plan agent whose container has no Claude sign-in stops here with what to do, in plain words, instead of failing its turn
    /// on a refused request. The container's own CLI is asked (`claude auth status`, its exit code only): AgentMux does not
    /// read the login folder. A CLI that can't be asked, or an agent that needs no Claude login (a gateway route, a key, another
    /// harness), is let through.
    async fn require_sign_in(&self, report_failure: bool) -> Result<(), Refused> {
        match self.ask_sign_in().await {
            Some(false) => Err(Refused::SignIn(self.fail(&ContainerError::NoLogin(own_login::sign_in_message()), report_failure))),
            _ => Ok(()),
        }
    }

    /// Whether the container's CLI says it is signed in. `None` when it can't be asked, or there is nothing to ask
    /// (no Claude login is needed). A yes is remembered, so later turns do not ask.
    async fn ask_sign_in(&self) -> Option<bool> {
        let login = self.mount_spec.claude_config_host_dir.clone()?;
        if self.login_optional || self.provider_id != "claude" {
            return None;
        }
        let asked = (self.container_name.clone(), login);
        // Asked until it answers signed in: a sign-in is not lost between turns, and a turn that fails on a refused login says so itself.
        if signed_in_containers().contains(&asked) {
            return Some(true);
        }
        use crate::backend::container::acp_channel::{DockerExec, ExecApi, ExecRequest, AGENT_USER};
        let exec = DockerExec::new(self.cm.clone(), self.container_name.clone());
        let argv = crate::backend::container::acp_start::harness_argv(&self.container_command, &["auth".to_string(), "status".to_string()]);
        let request = ExecRequest { argv, env: self.auth_env.clone(), working_dir: Some(crate::backend::container::CONTAINER_WORKSPACE_DIR.to_string()), user: AGENT_USER.to_string(), attach_stdin: false };
        let signed_in = match exec.run_short(request).await.ok()?.exit {
            Some(code) => code == 0,
            None => return None,
        };
        if signed_in {
            signed_in_containers().insert(asked);
        }
        Some(signed_in)
    }

    /// The watch for a sign-in that a kept message waits for. A container that can't be asked (stopped since) is
    /// started again, quietly, which asks once more.
    async fn signed_in_now(&self) -> bool {
        match self.ask_sign_in().await {
            Some(signed_in) => signed_in,
            None => self.run_reporting(false).await.is_ok(),
        }
    }

    /// The container up with its tools in it. A container started anew ran nothing before, so the rows the pane's
    /// dock still holds for what ran in the old one can only be stale: they end here.
    async fn ensure_container(&self, image: &str, mount_spec: &ContainerMountSpec, observe: StartObserver<'_>) -> Result<(), ContainerError> {
        let started = self.cm.ensure_running_observed(&self.container_name, image, &self.volumes, &[], mount_spec, observe).await?;
        if started {
            forget_signed_in(&self.container_name);
            crate::backend::background_task_exit::end_for_restarted_container(&self.mstore, &self.broker, &self.block_id);
        }
        self.cm.hold_kept_note(&self.container_name, &self.block_id);
        self.cm.check_image_tools(&self.container_name, image).await
    }

    /// Once per agent per run: a row in the pane when the agent's cache volumes have grown past the warning level.
    /// Docker's disk-usage report can be slow, so it runs on its own.
    fn note_large_caches(&self) {
        let (cm, name, block_id) = (self.cm.clone(), self.container_name.clone(), self.block_id.clone());
        let (broker, filestore, mstore) = (self.broker.clone(), self.filestore.clone(), self.mstore.clone());
        tokio::spawn(async move {
            crate::server::app_api::container_caches::note_if_large(&cm, &name, &block_id, &broker, &filestore, &mstore).await;
        });
    }

    /// A pre-start of a fresh pane that finished with no message on its way: the pane would sit silent, so say it is ready
    /// and waiting for the user. Nothing is said when a turn has begun (its own rows speak) or the pane has closed.
    fn note_waiting_for_message(&self, seconds: f64) {
        let status = crate::backend::blockcontroller::get_controller(&self.block_id).map(|c| c.get_runtime_status().shellprocstatus);
        if !prestart_applies("container", status.as_deref().unwrap_or("")) {
            return;
        }
        // A resumed pane has its history and composer on screen, and is not "starting": it gets no row at each reopen.
        let resumed = match self.mstore.get::<crate::backend::obj::Block>(&self.block_id) {
            Ok(Some(block)) => !crate::backend::obj::meta_get_string(&block.meta, "agent:sessionid", "").is_empty(),
            _ => true,
        };
        if resumed {
            return;
        }
        let frame = cli_notice::agent_ready_frame(&uuid::Uuid::new_v4().to_string(), &self.provider_id, seconds);
        cli_notice::append_to_pane(&self.broker, &self.filestore, &self.mstore, &self.block_id, &frame);
    }

    /// Log `e`, write its plain-language message to the pane, and return it.
    fn fail(&self, e: &ContainerError, report: bool) -> String {
        tracing::warn!(block_id = %self.block_id, container = %self.container_name, error = %e, "container agent could not start");
        let message = e.user_message();
        if !report {
            return message;
        }
        let line = format!("{}\n", error_result_frame(&message));
        let zone = crate::backend::transcript::append::resolve_global_output_zone(
            &Some(self.mstore.clone()),
            &self.block_id,
        );
        crate::backend::blockcontroller::shell::handle_append_block_file(
            &self.broker,
            &self.block_id,
            crate::backend::blockcontroller::subprocess::SUBPROCESS_OUTPUT_SUBJECT,
            line.as_bytes(),
            Some(&self.filestore),
            zone.as_deref(),
        );
        message
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_in_answered_for_one_login_folder_says_nothing_of_another_or_of_a_container_started_anew() {
        let name = format!("signed-in-test-{}", uuid::Uuid::new_v4());
        signed_in_containers().insert((name.clone(), "/logins/a".to_string()));
        assert!(!signed_in_containers().contains(&(name.clone(), "/logins/b".to_string())), "moved to another account: asked again");
        forget_signed_in(&name);
        assert!(!signed_in_containers().contains(&(name, "/logins/a".to_string())), "started anew: asked again");
    }

    #[test]
    fn the_containers_login_file_is_mounted_unless_it_would_expose_the_others() {
        let none = ContainerMountSpec::default();
        assert!(matches!(own_login_outcome(&none, false), Ok(None)), "an agent with no bound account mounts none");
        // A folder that is not one of the container logins is mounted as given and not touched.
        let elsewhere = ContainerMountSpec { claude_config_host_dir: Some("/elsewhere/login".to_string()), ..Default::default() };
        assert!(matches!(own_login_outcome(&elsewhere, false), Ok(Some(dir)) if dir == "/elsewhere/login"));
        // The safety refusal is never skipped, whatever the agent is on.
        let root = agentmux_common::data_paths::agentmux_root().unwrap();
        let exposed = ContainerMountSpec {
            claude_config_host_dir: Some("/elsewhere/login".to_string()),
            workspace_host_dir: Some(root.to_string_lossy().into_owned()),
            ..Default::default()
        };
        assert!(matches!(own_login_outcome(&exposed, true), Err(ContainerError::NoLogin(_))));
        assert!(matches!(own_login_outcome(&exposed, false), Err(ContainerError::NoLogin(_))));
    }

    #[test]
    fn a_prestart_applies_only_to_a_container_pane_that_has_run_nothing() {
        use crate::backend::blockcontroller::{STATUS_DONE, STATUS_INIT, STATUS_RUNNING};
        assert!(prestart_applies("container", STATUS_INIT));
        assert!(!prestart_applies("container", STATUS_RUNNING), "a turn is running: its own start-up has it");
        assert!(!prestart_applies("container", STATUS_DONE), "a turn has run");
        assert!(!prestart_applies("container", ""), "no controller yet");
        assert!(!prestart_applies("host", STATUS_INIT));
    }

    #[test]
    fn a_second_prestart_for_the_same_block_does_nothing_until_the_first_ends() {
        let first = PrestartSlot::take("block-prestart-slot").expect("the first takes it");
        assert!(PrestartSlot::take("block-prestart-slot").is_none());
        assert!(PrestartSlot::take("block-prestart-other").is_some(), "another block is its own");
        drop(first);
        assert!(PrestartSlot::take("block-prestart-slot").is_some(), "free again once it ended");
    }

    #[tokio::test]
    async fn closing_a_pane_ends_its_prestart_and_frees_its_slot() {
        let slot = PrestartSlot::take("block-prestart-cancel").expect("the first takes it");
        assert!(!slot.cancelled());
        let task = tokio::spawn(std::future::pending::<()>());
        slot.running(task.abort_handle());
        let waiter = tokio::spawn(async move {
            let _ = task.await;
            drop(slot);
        });
        cancel_prestart("block-prestart-cancel");
        waiter.await.unwrap();
        assert!(PrestartSlot::take("block-prestart-cancel").is_some(), "free once it ended");
        // Nothing under way, or no such block: nothing happens.
        cancel_prestart("block-prestart-cancel");
        cancel_prestart("block-never-prestarted");
    }

    #[tokio::test]
    async fn a_pane_closed_while_the_prestart_prepares_never_starts_it() {
        let slot = PrestartSlot::take("block-prestart-early").expect("taken");
        cancel_prestart("block-prestart-early");
        assert!(slot.cancelled(), "the prestart sees the close before it spawns");
        // Closed in the instant between that check and the spawn: the task ends as soon as it is registered.
        let task = tokio::spawn(std::future::pending::<()>());
        slot.running(task.abort_handle());
        assert!(task.await.unwrap_err().is_cancelled());
        drop(slot);
        assert!(PrestartSlot::take("block-prestart-early").is_some(), "free again");
    }

    #[test]
    fn the_spec_comes_from_the_panes_meta_and_the_env_the_turn_would_use() {
        let mut meta = crate::backend::obj::MetaMapType::new();
        meta.insert("agentId".into(), json!("3f2a-agent"));
        meta.insert("agent:container_image".into(), json!("example/agent:1"));
        meta.insert("agent:container_volumes".into(), json!(r#"["/a:/b"]"#));
        meta.insert("agentProvider".into(), json!("codex"));
        meta.insert("agent:container_command".into(), json!("codex"));
        let mut env = std::collections::HashMap::new();
        let spec = ContainerSpec::of(&meta, &mut env, "/work");
        assert_eq!(spec.container_name, crate::backend::container::container_name_for_slug("3f2a-agent"));
        assert_eq!((spec.image.as_str(), spec.provider_id.as_str(), spec.container_command.as_str()), ("example/agent:1", "codex", "codex"));
        assert_eq!(spec.volumes, vec!["/a:/b".to_string()]);
        // Nothing set: the defaults the turn uses.
        let bare = ContainerSpec::of(&crate::backend::obj::MetaMapType::new(), &mut env, "");
        assert_eq!((bare.provider_id.as_str(), bare.container_command.as_str(), bare.image.as_str()), ("claude", "claude", ""));
    }

    /// A message queued behind a turn captured its image when it was sent; the image changed during that turn is what it starts.
    #[tokio::test]
    async fn a_queued_message_starts_the_image_the_pane_says_now_not_the_one_it_captured() {
        let state = crate::server::tests::test_state();
        let mut block = crate::backend::obj::Block { oid: "block-image-now".to_string(), ..Default::default() };
        block.meta.insert("agent:container_image".to_string(), json!("example/agent:new"));
        state.mstore.insert(&mut block).unwrap();
        assert_eq!(image_the_pane_says(&state.mstore, "block-image-now", "example/agent:captured"), "example/agent:new");
        // Nothing stored on the pane, or no such pane: what was captured stands.
        let mut bare = crate::backend::obj::Block { oid: "block-image-bare".to_string(), ..Default::default() };
        state.mstore.insert(&mut bare).unwrap();
        assert_eq!(image_the_pane_says(&state.mstore, "block-image-bare", "example/agent:captured"), "example/agent:captured");
        assert_eq!(image_the_pane_says(&state.mstore, "block-never-made", "example/agent:captured"), "example/agent:captured");
    }

    #[test]
    fn the_sign_in_question_gets_the_turns_environment_but_not_what_is_the_hosts() {
        let env: std::collections::HashMap<String, String> = [
            ("CLAUDE_CODE_OAUTH_TOKEN", "placeholder"),
            ("CLAUDE_CONFIG_DIR", "/host/only"),
            ("AGENTMUX_AUTH_KEY", "placeholder"),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
        let names: Vec<String> = sign_in_question_env(&env).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["CLAUDE_CODE_OAUTH_TOKEN"]);
    }

    #[test]
    fn the_error_frame_is_a_terminal_error_result_with_the_agentmux_prefix() {
        let frame = error_result_frame("Couldn't start the container for this agent: x");
        assert_eq!(frame["type"], "result");
        assert_eq!(frame["is_error"], true);
        assert_eq!(
            frame["error"]["message"],
            "[AgentMux] Couldn't start the container for this agent: x"
        );
    }
}

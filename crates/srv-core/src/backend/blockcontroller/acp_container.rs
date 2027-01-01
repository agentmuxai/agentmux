// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The start of an ACP harness that runs in its agent's container (SPEC_ACP_AGENTS_IN_CONTAINERS_2026_12_09.md section 3).
//!
//! The controller's `start` is synchronous and the container is not ready for seconds (an image to pull, a CLI to install), so
//! the session is registered at once, with its `initialize` waiting in the channel, and a task makes the container and starts the
//! harness. Messages that come in meanwhile wait in the same channel. A stop that comes first ends the task before it starts
//! anything.

use super::*;
use crate::backend::container::acp_start::{self, AcpContainer, HomeConfig, PaneReport};
use crate::backend::container::{ContainerMountSpec, CONTAINER_WORKSPACE_DIR};
use crate::backend::runtime_adapter::{RuntimeAdapter, RuntimeKind};

impl AcpController {
    /// A second handle on the same controller state, for the task that finishes the start: every field that is shared is shared.
    fn task_view(&self) -> AcpController {
        AcpController {
            tab_id: self.tab_id.clone(),
            block_id: self.block_id.clone(),
            inner: Arc::clone(&self.inner),
            broker: self.broker.clone(),
            event_bus: self.event_bus.clone(),
            mstore: self.mstore.clone(),
            id_store: self.id_store.clone(),
            identity_store: self.identity_store.clone(),
            filestore: self.filestore.clone(),
            health_monitor: Arc::clone(&self.health_monitor),
            next_rpc_id: Arc::clone(&self.next_rpc_id),
            outstanding_prompt_ids: Arc::clone(&self.outstanding_prompt_ids),
            srv_cancelled_prompts: Arc::clone(&self.srv_cancelled_prompts),
            start_lock: Mutex::new(()),
            auth_key: self.auth_key.clone(),
        }
    }

    /// Starts the harness of the agent on `meta` in its container. Everything but the container itself is done here: the session is
    /// registered, `initialize` is queued, and what the container needs is handed to a task.
    // No account step here: a container is given no host sign-in folder (`GROK_HOME` is the agent's own volume), so
    // a linked account reaches it neither as its folder nor as the shared one. Of these harnesses only Grok takes one.
    pub(super) fn start_in_container(
        &self,
        meta: &crate::backend::obj::MetaMapType,
        provider: &str,
        cwd: &str,
        args: Vec<String>,
        mcp_json: Option<String>,
    ) -> Result<(), String> {
        let provider = crate::backend::providers::resolve_provider_alias(provider).to_string();
        if !acp_start::runs_in_container(&provider) {
            return Err(format!("{provider} does not run in a container yet. Run it on the host."));
        }
        let container_name = crate::backend::container::container_of_meta(meta).ok_or("this pane's agent has no id to name a container by")?;
        // The harness as the image names it: the pane's own word, else the provider's usual command.
        let command = crate::backend::obj::meta_get_string(meta, "agent:container_command", "");
        let command = if command.is_empty() {
            crate::backend::providers::get_provider(&provider).map(|p| p.cli_command.to_string()).unwrap_or_default()
        } else {
            command
        };

        let host_env = self.spawn_env(meta);
        let agent_name = crate::backend::obj::meta_get_string(meta, "agentName", "");
        let compact_at = crate::backend::compact_point::point_for_meta(self.mstore.as_deref(), meta).at;
        let (env, home_config) = self.container_env(&host_env, &provider, &agent_name, compact_at);
        let mut mount_spec = ContainerMountSpec::for_agent(&host_env, cwd, &crate::backend::mcp_config_file::agent_of(meta));
        // A harness other than Claude Code has no Claude login or memory to bring in.
        mount_spec.claude_config_host_dir = None;
        mount_spec.memory_host_dir = None;
        let agent_id = crate::backend::obj::meta_get_string(meta, "agentId", "");
        if let Some(store) = &self.mstore {
            mount_spec.limits = crate::backend::container::limits::ContainerLimits::of_agent(store, &agent_id);
        }
        // What `set_files` may upload from: the folder the container sees as /workspace.
        crate::backend::spawn_env::workspaces::record_container_workspace(&self.block_id, mount_spec.workspace_host_dir.as_deref());
        let volumes: Vec<String> = serde_json::from_str(&crate::backend::obj::meta_get_string(meta, "agent:container_volumes", "[]")).unwrap_or_default();
        let report = match (&self.broker, &self.filestore, &self.mstore) {
            (Some(broker), Some(filestore), Some(mstore)) => Some(PaneReport { broker: broker.clone(), filestore: filestore.clone(), mstore: mstore.clone() }),
            _ => None,
        };
        let request = AcpContainer {
            block_id: self.block_id.clone(),
            container_name,
            image: crate::backend::obj::meta_get_string(meta, "agent:container_image", ""),
            volumes,
            mount_spec,
            provider_id: provider,
            command,
            args,
            env: env.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            home_config,
            report,
        };

        let generation = self.begin_process();
        let (kill_tx, kill_rx) = tokio::sync::oneshot::channel::<bool>();
        let msg_rx = self.register_running(0, kill_tx);
        {
            let mut inner = self.inner.lock().unwrap();
            inner.in_container = true;
            inner.turn_gate = Some(ContainerTurnGate::new(request.container_name.clone(), self.health_monitor.clone()));
            inner.mcp_json = mcp_json;
            inner.mcp_env = env;
        }
        self.send_initialize_at(CONTAINER_WORKSPACE_DIR.to_string());
        tokio::spawn(self.task_view().finish_container_start(generation, request, msg_rx, kill_rx));
        Ok(())
    }

    /// The environment the harness is given in the container: this pane's own, as a container agent gets it (the token in the
    /// place of the instance key, host-only names left out), with what is the container's own for the harness, and the config
    /// file the harness's endpoint is written into.
    fn container_env(
        &self,
        host_env: &HashMap<String, String>,
        provider: &str,
        agent_name: &str,
        compact_at: u64,
    ) -> (HashMap<String, String>, Vec<HomeConfig>) {
        let mut host = host_env.clone();
        let adapter = RuntimeKind::Container.adapter();
        if let Ok(local) = std::env::var("AGENTMUX_LOCAL_URL") {
            host.insert("AGENTMUX_LOCAL_URL".to_string(), adapter.srv_endpoint(&local));
        }
        let mut env: HashMap<String, String> = adapter.credentials(&self.block_id, &host).into_iter().collect();
        let home_config = match provider {
            "hermes" => vec![hermes_container_env(&mut env)],
            "opencode" => {
                opencode_container_env(&mut env);
                Vec::new()
            }
            "pi" => pi_container_env(&mut env),
            "grok" => grok_container_env(&mut env),
            "dsh" => dsh_container_env(&mut env, crate::backend::dsh_key::vault_key(self.identity_store.as_deref(), agent_name), compact_at),
            _ => Vec::new(),
        };
        (env, home_config)
    }

    /// Makes the container and starts the harness in it, then connects the session's pipes; a failure ends the session.
    async fn finish_container_start(
        self,
        generation: u64,
        request: AcpContainer,
        msg_rx: mpsc::Receiver<String>,
        mut kill_rx: tokio::sync::oneshot::Receiver<bool>,
    ) {
        let made = tokio::select! {
            made = async {
                let manager = crate::backend::container::mounts::read_exec::installed_manager().await?;
                let env = manager.prepare_acp_container(&request).await?;
                Ok::<_, String>((manager, env))
            } => made,
            _ = &mut kill_rx => return,
        };
        let launched = match made {
            Ok((manager, env)) => {
                // The harness's MCP servers get the environment it ends up with (the listener's address, the tied token).
                {
                    let mut inner = self.inner.lock().unwrap();
                    if inner.generation == generation {
                        inner.mcp_env = env.iter().cloned().collect();
                    }
                }
                manager.launch_acp(&request, env).await
            }
            Err(e) => Err(e),
        };
        match launched {
            Ok(session) => {
                self.spawn_stderr_drain(session.stderr);
                self.spawn_stdin_writer(session.stdin, msg_rx);
                let stdout_reader = self.spawn_stdout_reader(session.stdout);
                self.wait_for_process(generation, spawn_steps::AcpProcess::Container(session.process), stdout_reader, kill_rx);
            }
            Err(e) => self.fail_container_start(generation, &e),
        }
    }

    /// The start did not get as far as a session: say why in the pane and end the session as an exit does.
    fn fail_container_start(&self, generation: u64, error: &str) {
        tracing::warn!(block_id = %self.block_id, error, "ACP harness could not start in its container");
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.generation != generation {
                return;
            }
            inner.proc_exit_code = -1;
            inner.stdin_tx = None;
            inner.kill_tx = None;
            Self::set_status(&mut inner, STATUS_DONE);
        }
        let turn_was_active = self.health_monitor.is_active_turn();
        if turn_was_active {
            self.health_monitor.note_turn_failed();
        }
        self.health_monitor.set_active_turn(false);
        // The start's own rows (the image, the install) say where it stopped; this says why, as an error the person reads.
        error_in_pane(&self.block_id, self.broker.as_ref(), self.filestore.as_ref(), &self.mstore, error, turn_was_active);
        self.publish_status();
    }
}

/// How often a held gate looks whether its turn is over.
const GATE_POLL: std::time::Duration = std::time::Duration::from_millis(250);

/// The update gate of the container a harness runs in (`drift::update_gate`), held shared while a turn runs there, as a
/// subprocess turn holds it: an update or a cache clear is refused meanwhile, and one asked for runs when the turn ends.
pub(super) struct ContainerTurnGate {
    container_name: String,
    health: Arc<TurnActivityTracker>,
    held: Arc<Mutex<bool>>,
}

impl ContainerTurnGate {
    pub(super) fn new(container_name: String, health: Arc<TurnActivityTracker>) -> Self {
        Self { container_name, health, held: Arc::new(Mutex::new(false)) }
    }

    /// A prompt is on its way: call once the turn is marked active. A turn ends in many places (an answer, a stop, the
    /// harness exiting), all of which mark it idle, so that is what the hold watches.
    pub(super) fn hold(&self) {
        let mut held = self.held.lock().unwrap();
        if *held {
            return;
        }
        let gate = crate::backend::container::drift::update_gate(&self.container_name);
        // Held exclusively: an update is removing the container, so there is nothing left to hold.
        let Ok(guard) = gate.clone().try_read_owned() else { return };
        *held = true;
        let (held, health, container_name) = (self.held.clone(), self.health.clone(), self.container_name.clone());
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(GATE_POLL).await;
                let mut held = held.lock().unwrap();
                if !health.is_active_turn() {
                    *held = false;
                    break;
                }
            }
            drop(guard);
            if let Some(action) = crate::backend::container::drift::take_deferred_update(&container_name) {
                let updating = gate.write_owned().await;
                action().await;
                drop(updating);
            }
        });
    }
}

impl AcpInner {
    /// Holds the container's update gate for the turn just marked active; nothing for a harness that is not in one.
    pub(super) fn hold_turn_gate(&self) {
        if let Some(gate) = &self.turn_gate {
            gate.hold();
        }
    }
}

/// How a harness in a container ended, for the pane.
pub(super) struct HarnessEnd<'a> {
    pub code: i32,
    pub reason: Option<&'a str>,
    /// A turn was running: the pane's turn ends too.
    pub turn_was_active: bool,
}

impl HarnessEnd<'_> {
    /// What to tell the person: the reason when the channel has one, else the exit code; nothing for a clean exit.
    pub(super) fn text(&self) -> Option<String> {
        match (self.reason, self.code) {
            (Some(reason), _) => Some(format!("The harness stopped: {reason}.")),
            (None, 0) => None,
            (None, code) => Some(format!("The harness stopped with exit code {code}.")),
        }
    }

    /// The pane's error line (the one a failed prompt gets, which the pane shows as an error), and the end of the turn it ended.
    pub(super) fn note_in_pane(
        &self,
        block_id: &str,
        broker: Option<&Arc<mps::Broker>>,
        filestore: Option<&Arc<FileStore>>,
        mstore: &Option<Arc<Store>>,
    ) {
        let Some(text) = self.text() else { return };
        error_in_pane(block_id, broker, filestore, mstore, &text, self.turn_was_active);
    }
}

/// `text` as the pane's error line (the line a failed prompt gets), and, when a turn was running, the end of that turn.
fn error_in_pane(block_id: &str, broker: Option<&Arc<mps::Broker>>, filestore: Option<&Arc<FileStore>>, mstore: &Option<Arc<Store>>, text: &str, end_turn: bool) {
    let Some(broker) = broker else { return };
    let zone = crate::backend::transcript::append::resolve_global_output_zone(mstore, block_id);
    let error = serde_json::json!({ "jsonrpc": "2.0", "id": 0, "error": { "code": -32603, "message": text } });
    let mut out = format!("{error}\n");
    if end_turn {
        out.push_str(&format!("{TURN_ENDED_BY_ERROR}\n"));
    }
    super::super::shell::handle_append_block_file(broker, block_id, ACP_OUTPUT_SUBJECT, out.as_bytes(), filestore, zone.as_deref());
}

/// The variables that make Hermes choose AWS Bedrock as its provider when it has none (its provider auto-detection).
pub(super) const BEDROCK_SIGNALS: [&str; 8] = [
    "AWS_PROFILE",
    "AWS_ACCESS_KEY_ID",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    "AWS_BEARER_TOKEN_BEDROCK",
    "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
    "AWS_CONTAINER_CREDENTIALS_FULL_URI",
    "AWS_WEB_IDENTITY_TOKEN_FILE",
];

/// Hermes in a container (`pub(super)` for its tests): its home is a folder of the agent's own volume, and an endpoint the agent names is written into that
/// home's `config.yaml` (`hermes_model_block`), with a loopback address changed to the one a container reaches this machine by.
pub(super) fn hermes_container_env(env: &mut HashMap<String, String>) -> HomeConfig {
    env.insert("HERMES_HOME".to_string(), acp_start::provider_home("hermes"));
    // Hermes with no provider chosen takes the first one it finds a credential for, and any of these makes it pick AWS
    // Bedrock, which its container install cannot run (no boto3): the first prompt then fails with a pip hint. The AWS
    // broker sets none of them (`aws_broker::container::env_for`), but an agent's own environment may. A Hermes with
    // none of them says "No LLM provider configured", which the pane answers with its sign-in.
    for name in BEDROCK_SIGNALS {
        env.remove(name);
    }
    let url = env.get("OPENAI_BASE_URL").map(|u| crate::backend::container::rewrite_local_url_for_container(u.trim())).filter(|u| !u.is_empty());
    if let Some(url) = url {
        env.insert("OPENAI_BASE_URL".to_string(), url);
    }
    HomeConfig {
        file: "config.yaml".to_string(),
        // From the environment the harness is given in the end: a gateway address may be the forwarder's by then.
        edit: Box::new(|existing, env| {
            let named = |key: &str| env.iter().find(|(k, _)| k == key).map(|(_, v)| v.trim().to_string()).filter(|v| !v.is_empty());
            match super::super::hermes_model_block::edit(existing, named("OPENAI_BASE_URL").as_deref(), named("HERMES_MODEL").as_deref(), named("OPENAI_API_KEY").is_some()) {
                super::super::hermes_model_block::Edit::Write(text) => Some(text),
                super::super::hermes_model_block::Edit::Keep => None,
            }
        }),
    }
}

/// OpenCode in a container (`pub(super)` for its tests): it keeps its sign-in and its session database under `XDG_DATA_HOME`, which
/// is the host's folder in the environment it comes with, and so becomes a folder of the agent's own volume. Its route (a
/// model route's whole config, in `OPENCODE_CONFIG_CONTENT`) needs no file: the gateway's address in it is already the
/// container's, as for every gateway variable (`credential::point_gateway_at_srv`).
pub(super) fn opencode_container_env(env: &mut HashMap<String, String>) {
    env.insert("XDG_DATA_HOME".to_string(), acp_start::provider_home("opencode"));
}

/// Pi in a container (`pub(super)` for its tests): its folder is one of the agent's own volume. An agent on a model route gets
/// Pi's two files in a folder of that (`route`, which is then Pi's own folder, as the host's `agents/<id>` is; `pi_route`):
/// `models.json`, the config the route names the gateway in (its address is the container's by the time the files are written),
/// and `settings.json`, the route's model as the only one enabled, with the sessions kept in the folder above. An agent that is
/// not on a route has Pi's own folder, which holds no route file, and runs on the keys its environment carries; one that was on a
/// route and left it never reads the route folder again.
///
/// The container's environment holds no `AWS_PROFILE` (`aws_broker::container::env_for`): Pi offers Amazon Bedrock and starts
/// on it whenever that variable is set, and a grant is not for models.
pub(super) fn pi_container_env(env: &mut HashMap<String, String>) -> Vec<HomeConfig> {
    use crate::backend::model_gateway::launch::{ROUTE_FILE_VAR, ROUTE_MODEL_VAR};
    let home = acp_start::provider_home("pi");
    let named = |env: &[(String, String)], key: &str| env.iter().find(|(k, _)| k == key).map(|(_, v)| v.trim().to_string()).filter(|v| !v.is_empty());
    let on_route = env.get(ROUTE_FILE_VAR).is_some_and(|v| !v.trim().is_empty());
    let own = if on_route { format!("{home}/route") } else { home.clone() };
    env.insert("PI_CODING_AGENT_DIR".to_string(), own);
    super::super::pi_route::skip_version_check(env);
    vec![
        HomeConfig { file: "route/models.json".to_string(), edit: Box::new(move |_, env| named(env, ROUTE_FILE_VAR)) },
        HomeConfig {
            file: "route/settings.json".to_string(),
            edit: Box::new(move |existing, env| {
                named(env, ROUTE_FILE_VAR)?;
                let model = named(env, ROUTE_MODEL_VAR)?;
                // The container's paths use `/`, whatever joined them on the host this runs on.
                let text = super::super::pi_route::settings(existing, &model, std::path::Path::new(&home));
                let mut settings: serde_json::Value = serde_json::from_str(&text).ok()?;
                if let Some(dir) = settings["sessionDir"].as_str().map(|d| d.replace('\\', "/")) {
                    settings["sessionDir"] = serde_json::json!(dir);
                }
                Some(settings.to_string())
            }),
        },
    ]
}

/// Grok in a container (`pub(super)` for its tests): its home is a folder of the agent's own volume, which holds the folder
/// the agent works in as trusted (Grok reads the project's rules only in a trusted folder, as on the host: `acp_prelaunch`). An
/// agent on a model route has its home in a folder of that (`route`) with the route's `config.toml` (`grok_route`), the gateway's
/// address in it the container's by the time it is written. One that is not on a route has Grok's own folder, which holds no route
/// file, so one that was on a route and left it never reads the route again.
pub(super) fn grok_container_env(env: &mut HashMap<String, String>) -> Vec<HomeConfig> {
    use crate::backend::model_gateway::launch::ROUTE_URL_VAR;
    let home = acp_start::provider_home("grok");
    let on_route = env.get(ROUTE_URL_VAR).is_some_and(|v| !v.trim().is_empty());
    let (own, trusted) = if on_route { (format!("{home}/route"), "route/trusted_folders.toml") } else { (home, "trusted_folders.toml") };
    env.insert("GROK_HOME".to_string(), own);
    vec![
        HomeConfig { file: "route/config.toml".to_string(), edit: Box::new(|_, env| super::super::grok_route::route_config(env)) },
        HomeConfig {
            file: trusted.to_string(),
            edit: Box::new(|existing, _| super::super::acp_prelaunch::trusted_folders_text(existing.unwrap_or_default(), CONTAINER_WORKSPACE_DIR)),
        },
    ]
}

/// DeepSeek Harness in a container: its home is a folder of the agent's own volume, so no other agent's credentials and none of
/// the host's are in it (`DSH_HOME` is the harness's, `providers/dsh.rs`). It signs in with a key, which is the Vault's, put in the
/// credential file of that home as the harness starts (`dsh_key::merge`) and read again by the harness while it runs. The file
/// lives in the agent's volume only: never a host mount, and the key is in no environment variable, definition or transcript.
/// `key` is `None` when the Vault holds none, and nothing is written.
pub(super) fn dsh_container_env(env: &mut HashMap<String, String>, key: Option<zeroize::Zeroizing<String>>, compact_at: u64) -> Vec<HomeConfig> {
    env.insert("DSH_HOME".to_string(), acp_start::provider_home("dsh"));
    // DeepSeek strips every variable with `KEY` in its name from the shells it runs, which would leave the container's git settings
    // (`GIT_CONFIG_KEY_0` ...) half there: they go in `GIT_CONFIG_PARAMETERS` instead, as for a host launch (`acp_prelaunch::prepare_env`).
    // The host process's own variables are not the container's, so none are read.
    crate::backend::publish_guard::git_config_as_parameters(env, |_| None);
    // The patch that turns the session-log upload to DeepSeek off, which the host's launch writes before the harness starts and a
    // container's never reaches.
    vec![
        acp_start::dsh_credentials(key),
        HomeConfig { file: "cordis.patch.yml".to_string(), edit: Box::new(move |existing, _| super::super::acp_prelaunch::dsh_container_patch(existing, compact_at)) },
    ]
}

#[cfg(test)]
#[path = "acp_container_tests.rs"]
mod tests;

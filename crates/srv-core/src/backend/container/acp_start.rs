// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Starting an ACP harness in an agent's container (SPEC_ACP_AGENTS_IN_CONTAINERS_2026_12_09.md sections 3 and 4).
//!
//! What the controller asks for is one [`AcpContainer`]; [`ContainerManager::prepare_acp_container`] makes everything it needs and
//! [`ContainerManager::launch_acp`] runs the harness behind an [`acp_channel`] session:
//!
//! 1. the shared, read-only copy of the harness's CLI (`shared_cli`), installed by a helper the first time;
//! 2. the agent's container, with that copy mounted where the CLI expects to be (the same path the helper installed it at);
//! 3. the harness's home folder in the agent's own volume, with its config file when the agent names an endpoint;
//! 4. (the launch) the session itself.
//!
//! The pane is told each step that takes a while, as a container agent's pane always was.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use super::acp_channel::{self, AcpExecSpec, DockerExec, LaunchedExec};
use super::image::{resolve_container_image, CONTAINER_CLI_DIR};
use super::shared_cli::{SharedCli, AGENT_UID};
use super::if_dropped::IfDropped;
use super::{CliProvision, ContainerError, ContainerManager, ContainerMountSpec, StartEvent, CONTAINER_CLAUDE_DIR, CONTAINER_WORKSPACE_DIR};
use crate::backend::cli_notice::{self, ContainerStartState, InstallState};

/// The harnesses that run in a container over ACP today.
const HARNESSES: &[&str] = &["hermes", "opencode", "pi", "grok", "dsh"];

/// Whether `provider_id` (an alias is resolved) runs in a container as an ACP harness.
pub fn runs_in_container(provider_id: &str) -> bool {
    HARNESSES.contains(&crate::backend::providers::resolve_provider_alias(provider_id))
}

/// Whether a harness has a container build at all: Claude Code, which the image carries, and the ACP harnesses that run from a
/// shared copy of their CLI. Every other harness (Codex, Gemini, Copilot, DeepSeek) stays native. The New Agent form's
/// `containerSupported` is the same list (`defaults/cli-catalog.ts`).
pub fn has_container_build(provider_id: &str) -> bool {
    crate::backend::providers::resolve_provider_alias(provider_id) == "claude" || runs_in_container(provider_id)
}

/// What a new agent is told when it is asked to run in a container and its harness has no container build: the line the New
/// Agent form shows (`agentCreate.runtime.nativeOnly`), with what to do.
pub fn native_only_message(name: &str) -> String {
    format!("{name} can only run as a Native agent. Make it a Native agent (runtime: native).")
}

/// Whether a new agent of `provider_id` is put in a container when nobody said where. A harness whose usual sign-in is an
/// account's (Grok's `grok login`) is not: the account's sign-in is never carried into a container, so there it would start
/// signed out. It still runs in a container for a person who asks for one, with a route or a key. DeepSeek Harness is the same
/// for its key: it is the Vault's, put in the container's own credential store when the agent starts, so a person who has none
/// yet chooses a container knowing that.
pub fn container_by_default(provider_id: &str) -> bool {
    runs_in_container(provider_id) && !matches!(crate::backend::providers::resolve_provider_alias(provider_id), "grok" | "dsh")
}

/// Where a harness keeps its own files in the container: inside the agent's own volume (the one at [`CONTAINER_CLAUDE_DIR`],
/// which the image makes the agent's), so it lasts as long as the agent and no other agent's reaches it.
pub fn provider_home(provider_id: &str) -> String {
    format!("{CONTAINER_CLAUDE_DIR}/{provider_id}")
}

/// The credential file of DeepSeek Harness's home with the Vault's key in it (`dsh_key::merge` keeps the file's other lines); with
/// `None`, a file left as it is.
pub fn dsh_credentials(key: Option<zeroize::Zeroizing<String>>) -> HomeConfig {
    HomeConfig {
        file: crate::backend::dsh_key::CREDENTIALS.to_string(),
        edit: Box::new(move |existing, _| key.as_deref().map(|key| crate::backend::dsh_key::merge(existing.unwrap_or_default(), key))),
    }
}

/// What reading a file of the harness's home in the container came to.
#[derive(Debug, PartialEq, Eq)]
enum Existing {
    Text(String),
    /// The file is not there: the container said so.
    Absent,
    /// The read did not happen or did not finish, or the file is too big to have been read whole.
    Unreadable,
}

/// `cat`'s answer as the file's state: `cat` of a missing file ends 1 with "No such file"; any other way it fails is not "no file".
fn existing_text(read: Result<(Option<i64>, &[u8], &[u8]), &str>) -> Existing {
    match read {
        Ok((Some(0), stdout, _)) => Existing::Text(String::from_utf8_lossy(stdout).into_owned()),
        Ok((Some(1), _, stderr)) if String::from_utf8_lossy(stderr).contains("No such file") => Existing::Absent,
        _ => Existing::Unreadable,
    }
}

/// The pane a start reports to.
#[derive(Clone)]
pub struct PaneReport {
    pub broker: Arc<crate::backend::mps::Broker>,
    pub filestore: Arc<crate::backend::storage::filestore::FileStore>,
    pub mstore: Arc<crate::backend::storage::store::Store>,
}

/// A config file of the harness's home, edited from what is there: `edit` gets the file's text (`None` when there is none) and
/// the environment the harness will run with (the gateway's address may be the forwarder's by then), and answers the text to
/// write, or `None` to leave the file as it is.
pub struct HomeConfig {
    /// The file's path under the harness's home folder.
    pub file: String,
    pub edit: Box<dyn Fn(Option<&str>, &[(String, String)]) -> Option<String> + Send + Sync>,
}

/// What the controller needs started.
pub struct AcpContainer {
    pub block_id: String,
    pub container_name: String,
    /// The image stored for the agent; empty means the default.
    pub image: String,
    /// The agent's own volumes (`source:target[:ro]`).
    pub volumes: Vec<String>,
    pub mount_spec: ContainerMountSpec,
    pub provider_id: String,
    /// The harness's command as the image names it, and its arguments.
    pub command: String,
    pub args: Vec<String>,
    /// The session's environment, as the container is to see it.
    pub env: Vec<(String, String)>,
    /// The config files the harness has in its home.
    pub home_config: Vec<HomeConfig>,
    pub report: Option<PaneReport>,
}

impl AcpContainer {
    fn say(&self, frame: &Value) {
        if let Some(r) = &self.report {
            cli_notice::append_to_pane(&r.broker, &r.filestore, &r.mstore, &self.block_id, frame);
        }
    }
}

/// The argument vector of the harness: it runs through `sh` so the install's folders are on `PATH` after the image's own, whichever
/// way the CLI was installed (its entry point may be a script that finds its interpreter by `PATH`).
pub fn harness_argv(command: &str, args: &[String]) -> Vec<String> {
    let script = format!(r#"PATH="$PATH:{}"; export PATH; exec "$@""#, super::cli::cli_path_dirs());
    let mut argv: Vec<String> = ["sh", "-c", script.as_str(), "agentmux-harness", command].iter().map(|s| s.to_string()).collect();
    argv.extend(args.iter().cloned());
    argv
}

/// The tar that makes `home` (a folder under [`CONTAINER_CLAUDE_DIR`]) and the given files in it (name, text), owned by the agent user.
fn home_tar(home: &str, files: &[(&str, &str)]) -> std::io::Result<Vec<u8>> {
    let rel = home.strip_prefix(&format!("{CONTAINER_CLAUDE_DIR}/")).unwrap_or(home).trim_matches('/');
    let mut builder = tar::Builder::new(Vec::new());
    let mut path = String::new();
    for part in rel.split('/').filter(|p| !p.is_empty()) {
        path.push_str(part);
        path.push('/');
        let mut dir = tar::Header::new_gnu();
        dir.set_entry_type(tar::EntryType::Directory);
        dir.set_mode(0o700);
        dir.set_uid(AGENT_UID);
        dir.set_gid(AGENT_UID);
        dir.set_size(0);
        dir.set_mtime(0);
        builder.append_data(&mut dir, &path, std::io::empty())?;
    }
    // A file in a folder of the home (`route/models.json`) has that folder made as the agent's too, not left to the extraction.
    let mut made: Vec<String> = Vec::new();
    for (name, _) in files {
        let mut folder = String::new();
        for part in name.split('/').rev().skip(1).collect::<Vec<_>>().into_iter().rev() {
            folder = format!("{folder}{part}/");
            if made.contains(&folder) {
                continue;
            }
            let mut dir = tar::Header::new_gnu();
            dir.set_entry_type(tar::EntryType::Directory);
            dir.set_mode(0o700);
            dir.set_uid(AGENT_UID);
            dir.set_gid(AGENT_UID);
            dir.set_size(0);
            dir.set_mtime(0);
            builder.append_data(&mut dir, format!("{rel}/{folder}"), std::io::empty())?;
            made.push(folder.clone());
        }
    }
    for (name, text) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(text.len() as u64);
        header.set_mode(0o600);
        header.set_uid(AGENT_UID);
        header.set_gid(AGENT_UID);
        header.set_mtime(0);
        builder.append_data(&mut header, format!("{}/{name}", rel), text.as_bytes())?;
    }
    builder.into_inner()
}

impl ContainerManager {
    /// The volume mounted at the CLI folder of `container`, `None` when it has none or is not there.
    async fn cli_volume_of(&self, container: &str) -> Option<String> {
        let details = self.inner.docker.inspect_container(container, None::<bollard::container::InspectContainerOptions>).await.ok()?;
        details
            .mounts?
            .into_iter()
            .find(|m| m.destination.as_deref() == Some(CONTAINER_CLI_DIR))
            .and_then(|m| m.name)
    }

    /// Removes `container` when the volume at its CLI folder is an empty stand-in (`shared_cli_lost`), so that both are
    /// made again. Answers whether it did. Removed, not kept aside (`keep_aside`): a kept container would go on holding
    /// the stand-in, and no harness has run from it.
    async fn discard_lost_cli(&self, container: &str, cli: &SharedCli, image: &str) -> Result<bool, String> {
        if self.cli_volume_of(container).await != Some(cli.volume_name()) {
            return Ok(false);
        }
        if !self.shared_cli_lost(cli, image).await.map_err(|e| e.user_message())? {
            return Ok(false);
        }
        tracing::warn!(container, "the shared CLI volume was removed before the container held it: making both again");
        let _ = self.stop(container, 10).await;
        self.remove(container, true).await.map_err(|e| e.user_message())?;
        Ok(true)
    }

    /// Makes what the harness of `req` needs (the module's doc, steps 1 to 3) and answers the environment it is to run with. A
    /// harness on a model route has its gateway token tied to this container here, so no other container can use it. Dropping
    /// this part-way leaves nothing half-made that the next call does not finish.
    pub async fn prepare_acp_container(&self, req: &AcpContainer) -> Result<Vec<(String, String)>, String> {
        let image = resolve_container_image(&req.image);
        if let Some(dir) = req.mount_spec.workspace_host_dir.clone() {
            // The folder is mounted into a container: signing keys an earlier launch wrote into its `.mcp.json` come out, and it is marked.
            let _ = tokio::task::spawn_blocking(move || {
                crate::backend::mcp_folder_rule::mark(&dir);
                crate::backend::mcp_json_identity::strip_workspace_signing_keys(&dir);
            })
            .await;
        }
        // Whose gateway token this is, taken before the container is readied: readying it can recreate the container, which ends
        // the token the start made.
        let claim = super::key_route::claim(&req.env).map_err(|e| e.user_message())?;
        let arch = self.daemon_arch().await.ok_or_else(|| "Docker did not say which processor it runs on".to_string())?;
        let cli = SharedCli::for_provider(&req.provider_id, &req.command, arch)
            .ok_or_else(|| format!("AgentMux has no copy of {} it can install for a container on this machine yet", req.command))?;
        // An agent can have been left on an empty stand-in for the volume: that container goes first.
        self.discard_lost_cli(&req.container_name, &cli, &image).await?;
        self.provision_shared(req, &cli, &image).await?;

        let mut volumes = req.volumes.clone();
        volumes.push(format!("{}:{CONTAINER_CLI_DIR}:ro", cli.volume_name()));
        self.run_container(req, &cli, &image, &volumes).await?;
        // Nothing holds the volume between the install and the container's creation, so another AgentMux's sweep can take
        // it. The container holds it from here on: look once, and make both again if it was taken.
        if self.discard_lost_cli(&req.container_name, &cli, &image).await? {
            self.provision_shared(req, &cli, &image).await?;
            self.run_container(req, &cli, &image, &volumes).await?;
        }
        let mut env = req.env.clone();
        // Starting the container is what binds the listener on the first start after srv restarts: the address the harness
        // and its token's tie use is the listener's from here on, as for a Claude Code turn.
        super::listener::point_env_at_listener(&mut env);
        if let Some(claim) = claim {
            super::key_route::bind(self, &req.container_name, &mut env, &claim).await.map_err(|e| e.user_message())?;
        }
        self.put_home(req, &env).await?;
        Ok(env)
    }

    /// Starts the harness of `req` in its container, which [`prepare_acp_container`](Self::prepare_acp_container) made. Short, and
    /// not to be dropped part-way: a session it had started would run on with nobody to stop it.
    pub async fn launch_acp(&self, req: &AcpContainer, env: Vec<(String, String)>) -> Result<LaunchedExec, String> {
        let spec = AcpExecSpec { argv: harness_argv(&req.command, &req.args), env, working_dir: CONTAINER_WORKSPACE_DIR.to_string() };
        acp_channel::launch(Arc::new(DockerExec::new(self.clone(), req.container_name.clone())), spec)
            .await
            .map_err(|e| e.user_message())
    }

    /// The shared copy of the CLI, with an install row in the pane when it takes an install.
    async fn provision_shared(&self, req: &AcpContainer, cli: &SharedCli, image: &str) -> Result<(), String> {
        let install_id = uuid::Uuid::new_v4().to_string();
        let notice = |state: InstallState, seconds: Option<f64>, error: Option<&str>| {
            req.say(&cli_notice::install_frame(&install_id, &cli.provider_id, &cli.version, state, seconds, error));
        };
        let started = AtomicBool::new(false);
        let open = IfDropped::new(|| {
            if started.load(Ordering::Relaxed) {
                notice(InstallState::Failed, None, Some("Stopped before the install finished"));
            }
        });
        let outcome = self
            .ensure_shared_cli(cli, image, &|_: &str| {}, || {
                started.store(true, Ordering::Relaxed);
                notice(InstallState::Installing, None, None);
            })
            .await;
        open.disarm();
        match outcome {
            Ok(CliProvision::Present) => Ok(()),
            Ok(CliProvision::Installed { seconds }) => {
                notice(InstallState::Installed, Some(seconds), None);
                Ok(())
            }
            Err(e) => {
                let detail = match &e {
                    ContainerError::CliInstall { detail, .. } => detail.clone(),
                    other => other.to_string(),
                };
                if started.load(Ordering::Relaxed) {
                    notice(InstallState::Failed, None, Some(&detail));
                }
                tracing::warn!(block_id = %req.block_id, error = %e, "the shared CLI for a container agent could not be made");
                Err(e.user_message())
            }
        }
    }

    /// The agent's container, running with the shared CLI volume at the CLI folder. A container that has another volume there (the
    /// pin moved on, or it was made before this agent used the shared copy) is made again: Docker cannot change a mount.
    async fn run_container(&self, req: &AcpContainer, cli: &SharedCli, image: &str, volumes: &[String]) -> Result<(), String> {
        let start = cli_notice::ContainerStartRow::new(&req.provider_id);
        let shown = AtomicBool::new(false);
        let row = |state: ContainerStartState, percent: Option<u8>, image: &str, error: Option<&str>| req.say(&start.frame(state, percent, image, error));
        let open = IfDropped::new(|| {
            if shown.load(Ordering::Relaxed) {
                row(ContainerStartState::Failed, None, image, Some("Stopped before the container was ready"));
            }
        });
        let observe = |event: StartEvent<'_>| {
            shown.store(true, Ordering::Relaxed);
            req.say(&start.on(event, image));
        };
        let name = req.container_name.as_str();
        let made: Result<(), ContainerError> = async {
            self.ensure_running_observed(name, image, volumes, &[], &req.mount_spec, &observe).await?;
            if self.cli_volume_of(name).await.is_some_and(|v| v != cli.volume_name()) {
                tracing::info!(container = name, "the container's CLI volume is not the shared one: making the container again");
                if self.keep_aside(name).await.is_some() {
                    observe(StartEvent::Rebuilding);
                }
                self.ensure_running_observed(name, image, volumes, &[], &req.mount_spec, &observe).await?;
            }
            self.hold_kept_note(name, &req.block_id);
            self.check_image_tools(name, image).await
        }
        .await;
        open.disarm();
        match made {
            Ok(()) => {
                if shown.load(Ordering::Relaxed) {
                    row(ContainerStartState::Ready, None, image, None);
                }
                Ok(())
            }
            Err(e) => {
                tracing::warn!(block_id = %req.block_id, container = name, error = %e, "container agent could not start");
                if shown.load(Ordering::Relaxed) {
                    row(ContainerStartState::Failed, None, image, Some(&e.user_message()));
                }
                Err(e.user_message())
            }
        }
    }

    /// The harness's home folder in the container, with its config file made from what is there.
    async fn put_home(&self, req: &AcpContainer, env: &[(String, String)]) -> Result<(), String> {
        self.put_home_files(&req.container_name, &req.provider_id, &req.home_config, env).await
    }

    /// Puts the Vault's DeepSeek key in the credential file of the DeepSeek Harness's home in the running container
    /// `container_name`: the harness reads that file again while it runs, so a key added after the agent started reaches its next
    /// turn with no restart.
    pub async fn put_dsh_key(&self, container_name: &str, key: zeroize::Zeroizing<String>) -> Result<(), String> {
        self.put_home_files(container_name, "dsh", &[dsh_credentials(Some(key))], &[]).await
    }

    async fn put_home_files(&self, container_name: &str, provider_id: &str, configs: &[HomeConfig], env: &[(String, String)]) -> Result<(), String> {
        let home = provider_home(provider_id);
        let mut files: Vec<(String, String)> = Vec::new();
        for config in configs {
            let path = format!("{home}/{}", config.file);
            let read = self.exec_read(container_name, &["cat".to_string(), path], &[], Duration::from_secs(10), 1 << 20).await;
            let existing = match existing_text(read.as_ref().map(|out| (out.exit, out.stdout.as_slice(), out.stderr.as_slice())).map_err(|e| e.as_str())) {
                Existing::Text(text) => Some(text),
                Existing::Absent => None,
                // Not read (a timeout, a container that is not running): writing would replace a file that may hold other lines.
                Existing::Unreadable => {
                    tracing::warn!(container = container_name, file = %config.file, "the harness's file could not be read, so it is left as it is");
                    continue;
                }
            };
            if let Some(text) = (config.edit)(existing.as_deref(), env) {
                files.push((config.file.clone(), text));
            }
        }
        let named: Vec<(&str, &str)> = files.iter().map(|(n, t)| (n.as_str(), t.as_str())).collect();
        let tar = home_tar(&home, &named).map_err(|e| format!("could not pack the harness's files: {e}"))?;
        self.inner
            .docker
            .upload_to_container(
                container_name,
                Some(bollard::container::UploadToContainerOptions { path: CONTAINER_CLAUDE_DIR, no_overwrite_dir_non_dir: "true" }),
                tar.into(),
            )
            .await
            .map_err(|e| ContainerError::from(e).user_message())
    }
}

#[cfg(test)]
#[path = "acp_start_tests.rs"]
mod tests;

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Making the shared copy of an agent's CLI (`shared_cli.rs`): the volume, the install helper container that fills it, and
//! the check that it is complete. One install per machine, one at a time per volume.
//!
//! Nothing starts an agent from this yet; the controller does in a later part of the build
//! (`SPEC_ACP_AGENTS_IN_CONTAINERS_2026_12_09.md`, delivery order).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use bollard::container::{AttachContainerOptions, CreateContainerOptions, ListContainersOptions, LogOutput, StartContainerOptions, UploadToContainerOptions};
use bollard::volume::{CreateVolumeOptions, ListVolumesOptions, RemoveVolumeOptions};
use futures_util::StreamExt as _;
use tokio::sync::Mutex;

use crate::backend::cli_download;
use crate::backend::container::cli::install_failure_detail;
use crate::backend::container::image::CONTAINER_CLI_DIR;
use crate::backend::container::oneshot::{wait, Remove};
use crate::backend::container::shared_cli::{self, Arch, HelperFile, SharedCli, VOLUME_LABEL};
use crate::backend::container::{CliProvision, ContainerError, ContainerManager};

/// How much of the helper's output is kept for an error message.
const TAIL_BYTES: usize = 16 * 1024;
/// The check that a volume is complete runs `test -f`: a minute is far more than it needs.
const CHECK_LIMIT: Duration = Duration::from_secs(60);

/// Volumes known complete in this process, so a second agent runs no check of one that is still there.
static READY: LazyLock<std::sync::Mutex<HashSet<String>>> = LazyLock::new(Default::default);
/// One install at a time per volume: a second agent that wants the same CLI waits for the first and then finds it done.
static LOCKS: LazyLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = LazyLock::new(Default::default);

/// What the helper container did.
#[derive(Debug)]
pub(super) struct HelperRun {
    pub exit: i64,
    pub output: String,
    pub timed_out: bool,
}

impl ContainerManager {
    /// The daemon's CPU architecture, which is the architecture of every container it runs.
    pub async fn daemon_arch(&self) -> Option<Arch> {
        let info = self.inner.docker.info().await.ok()?;
        Arch::from_docker(info.architecture.as_deref()?)
    }

    /// Makes sure the shared copy of `cli` is complete, installing it on first use. `on_line` gets each line the install
    /// says (the pane's progress); `on_install_start` runs just before an install begins, never when it is already there.
    /// A failed or stopped install leaves nothing behind: the volume is removed, so the next try starts clean.
    pub async fn ensure_shared_cli(
        &self,
        cli: &SharedCli,
        image: &str,
        on_line: &(dyn Fn(&str) + Sync),
        on_install_start: impl FnOnce(),
    ) -> Result<CliProvision, ContainerError> {
        let volume = cli.volume_name();
        if self.still_ready(&volume).await {
            return Ok(CliProvision::Present);
        }
        let lock = LOCKS.lock().await.entry(volume.clone()).or_default().clone();
        let _held = lock.lock().await;
        if self.still_ready(&volume).await {
            return Ok(CliProvision::Present);
        }
        let fail = |detail: String| ContainerError::CliInstall { command: cli.command.clone(), detail };

        let image = self.helper_image(image).await?;
        if self.shared_cli_complete(&image, cli).await? {
            mark_ready(&volume);
            self.remove_old_shared_volumes(cli).await;
            return Ok(CliProvision::Present);
        }

        on_install_start();
        // What is there is a half-made install (or nothing): start from an empty volume.
        self.drop_shared_volume(&volume).await;
        let host_file = match cli.host_download() {
            Some((spec, asset)) => {
                let cancel = AtomicBool::new(false);
                let say = |_: &'static str, line: &str| on_line(line);
                Some(cli_download::fetch_exe_bytes(spec, asset, &say, &cancel).await.map_err(|e| fail(e.to_string()))?)
            }
            None => None,
        };
        if !self.ensure_network_exists().await {
            return Err(fail("the agents' Docker network could not be made".to_string()));
        }
        self.inner
            .docker
            .create_volume(CreateVolumeOptions::<String> {
                name: volume.clone(),
                labels: HashMap::from([(VOLUME_LABEL.to_string(), cli.provider_id.clone())]),
                ..Default::default()
            })
            .await?;

        let limits = cli.limits();
        tracing::info!(volume = %volume, command = %cli.command, version = %cli.version, "installing the shared provider CLI");
        let started = Instant::now();
        let files = cli.files(host_file.as_deref());
        let run = self.run_helper(&image, &volume, true, true, &cli.install_argv(), &files, limits.run, on_line).await;
        let run = match run {
            Ok(run) => run,
            Err(e) => {
                self.drop_shared_volume(&volume).await;
                return Err(e);
            }
        };
        if run.exit == 0 && !run.timed_out {
            mark_ready(&volume);
            self.remove_old_shared_volumes(cli).await;
            return Ok(CliProvision::Installed { seconds: started.elapsed().as_secs_f64() });
        }
        self.drop_shared_volume(&volume).await;
        let detail = install_failure_detail(Some(run.exit), run.timed_out, run.timed_out.then_some(true), &run.output);
        tracing::warn!(volume = %volume, command = %cli.command, detail = %detail, "the shared provider CLI install failed");
        Err(fail(detail))
    }

    /// Known complete, and still there: another AgentMux on the same Docker may have removed it as an older one, and a
    /// container that mounts a name that is gone gets a new, empty volume, which has no label.
    async fn still_ready(&self, volume: &str) -> bool {
        is_ready(volume) && self.inner.docker.inspect_volume(volume).await.is_ok_and(|v| v.labels.contains_key(VOLUME_LABEL))
    }

    /// Whether the volume under this CLI's name is such an empty stand-in: it is there with no label and no install.
    pub(super) async fn shared_cli_lost(&self, cli: &SharedCli, image: &str) -> Result<bool, ContainerError> {
        match self.inner.docker.inspect_volume(&cli.volume_name()).await {
            Ok(volume) if !volume.labels.contains_key(VOLUME_LABEL) => {}
            _ => return Ok(false),
        }
        let image = self.helper_image(image).await?;
        Ok(!self.shared_cli_complete(&image, cli).await?)
    }

    /// The image a helper runs from, pulled when this machine does not have it.
    async fn helper_image(&self, image: &str) -> Result<String, ContainerError> {
        if self.has_image_locally(image).await {
            return Ok(image.to_string());
        }
        self.pull_with_fallback(image, &|_| {}).await
    }

    /// Removes this provider's volumes for other versions and architectures. Docker refuses one a container still uses,
    /// a stopped one too: that one is tried again the next time AgentMux first needs this CLI.
    async fn remove_old_shared_volumes(&self, cli: &SharedCli) {
        let filters = HashMap::from([("label".to_string(), vec![format!("{VOLUME_LABEL}={}", cli.provider_id)])]);
        let list = match self.inner.docker.list_volumes(Some(ListVolumesOptions { filters })).await {
            Ok(list) => list,
            Err(e) => {
                tracing::warn!(provider = %cli.provider_id, error = %e, "can't list old shared CLI volumes");
                return;
            }
        };
        let current = cli.volume_name();
        for volume in list.volumes.unwrap_or_default().into_iter().map(|v| v.name).filter(|n| *n != current) {
            forget_ready(&volume);
            // Not forced: a volume in use stays.
            match self.inner.docker.remove_volume(&volume, None::<RemoveVolumeOptions>).await {
                Ok(()) => tracing::info!(volume = %volume, "removed an old shared CLI volume"),
                Err(bollard::errors::Error::DockerResponseServerError { status_code: 404 | 409, .. }) => {}
                Err(e) => tracing::warn!(volume = %volume, error = %e, "could not remove an old shared CLI volume"),
            }
        }
    }

    /// Whether the volume exists and holds a complete install.
    async fn shared_cli_complete(&self, image: &str, cli: &SharedCli) -> Result<bool, ContainerError> {
        let volume = cli.volume_name();
        if self.inner.docker.inspect_volume(&volume).await.is_err() {
            return Ok(false);
        }
        let run = self.run_helper(image, &volume, false, false, &cli.check_argv(), &[], CHECK_LIMIT, &|_: &str| {}).await?;
        Ok(run.exit == 0 && !run.timed_out)
    }

    /// Removes the volume if there is one, after any stopped install helper that holds it (a Docker restart leaves one). A
    /// volume in use by any other container stays, with a warning.
    async fn drop_shared_volume(&self, volume: &str) {
        forget_ready(volume);
        if self.inner.docker.inspect_volume(volume).await.is_err() {
            return;
        }
        self.remove_stopped_helpers(volume).await;
        if let Err(e) = self.inner.docker.remove_volume(volume, Some(RemoveVolumeOptions { force: true })).await {
            tracing::warn!(volume = %volume, error = %e, "could not remove a shared CLI volume");
        }
    }

    /// Removes the install helpers that hold `volume` and are not running: another AgentMux on this computer may be
    /// installing into it right now, and its helper stays.
    async fn remove_stopped_helpers(&self, volume: &str) {
        let filters = HashMap::from([
            ("label".to_string(), vec![shared_cli::HELPER_LABEL.to_string()]),
            ("volume".to_string(), vec![volume.to_string()]),
            ("status".to_string(), ["created", "exited", "dead"].map(String::from).to_vec()),
        ]);
        let options = ListContainersOptions { all: true, filters, ..Default::default() };
        let helpers = match self.inner.docker.list_containers(Some(options)).await {
            Ok(list) => list,
            Err(e) => return tracing::warn!(volume = %volume, error = %e, "could not look for leftover install helpers"),
        };
        for id in helpers.into_iter().filter_map(|c| c.id) {
            if let Err(e) = self.inner.docker.remove_container(&id, None).await {
                tracing::warn!(volume = %volume, helper = %id, error = %e, "could not remove a leftover install helper");
            }
        }
    }

    /// Runs `argv` once in a helper container with the volume mounted, and says how it ended. The container is removed
    /// whatever happens, including when this future is dropped. `files` are written into the volume first.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn run_helper(
        &self,
        image: &str,
        volume: &str,
        write: bool,
        network: bool,
        argv: &[String],
        files: &[HelperFile],
        limit: Duration,
        on_line: &(dyn Fn(&str) + Sync),
    ) -> Result<HelperRun, ContainerError> {
        let docker = &self.inner.docker;
        let name = format!("agentmux-cli-helper-{}", uuid::Uuid::new_v4().simple());
        docker
            .create_container(Some(CreateContainerOptions { name: name.as_str(), platform: None }), shared_cli::helper_config(image, volume, write, network, argv))
            .await?;
        let remove = Remove { docker: docker.clone(), name: name.clone(), done: false };
        if !files.is_empty() {
            let tar = shared_cli::upload_tar(files).map_err(|e| ContainerError::NotAvailable(format!("could not pack the install files: {e}")))?;
            docker
                .upload_to_container(&name, Some(UploadToContainerOptions { path: CONTAINER_CLI_DIR, no_overwrite_dir_non_dir: "true" }), tar.into())
                .await?;
        }
        // Attached before it starts, so every byte it says comes through.
        let attached = docker
            .attach_container(&name, Some(AttachContainerOptions::<String> { stream: Some(true), stdout: Some(true), stderr: Some(true), logs: Some(false), ..Default::default() }))
            .await?;
        docker.start_container(&name, None::<StartContainerOptions<String>>).await?;
        let mut tail = String::new();
        let ended = tokio::time::timeout(limit, async { tokio::join!(wait(docker, &name), collect(attached.output, on_line, &mut tail)).0 }).await;
        remove.now().await;
        match ended {
            Ok(code) => Ok(HelperRun { exit: code.map_err(ContainerError::NotAvailable)?, output: tail, timed_out: false }),
            Err(_) => Ok(HelperRun { exit: -1, output: tail, timed_out: true }),
        }
    }
}

fn is_ready(volume: &str) -> bool {
    READY.lock().map(|set| set.contains(volume)).unwrap_or(false)
}

fn mark_ready(volume: &str) {
    if let Ok(mut set) = READY.lock() {
        set.insert(volume.to_string());
    }
}

fn forget_ready(volume: &str) {
    if let Ok(mut set) = READY.lock() {
        set.remove(volume);
    }
}

/// Reads the helper's output to its end: each whole line goes to `on_line`, and the last [`TAIL_BYTES`] are kept in `tail`.
async fn collect(
    mut output: impl futures_util::Stream<Item = Result<LogOutput, bollard::errors::Error>> + Unpin,
    on_line: &(dyn Fn(&str) + Sync),
    tail: &mut String,
) {
    let mut partial = String::new();
    while let Some(item) = output.next().await {
        let bytes = match item {
            Ok(LogOutput::StdOut { message }) | Ok(LogOutput::StdErr { message }) => message,
            Ok(_) => continue,
            Err(_) => break,
        };
        let text = String::from_utf8_lossy(&bytes);
        tail.push_str(&text);
        if tail.len() > TAIL_BYTES {
            let from = tail.len() - TAIL_BYTES;
            let cut = (from..=tail.len()).find(|i| tail.is_char_boundary(*i)).unwrap_or(tail.len());
            tail.drain(..cut);
        }
        partial.push_str(&text);
        while let Some(end) = partial.find('\n') {
            let line: String = partial.drain(..=end).collect();
            let line = line.trim();
            if !line.is_empty() {
                on_line(line);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::mark_ready;
    use crate::backend::blockcontroller::subprocess::fake_docker::FakeDocker;

    /// A container that mounts a removed volume's name gets a new, empty one with no label: a copy this process knew of is
    /// not taken as still there.
    #[tokio::test]
    async fn a_volume_made_again_without_the_label_is_not_ready() {
        let fake = FakeDocker::start().await;
        let (kept, remade) = ("agentmux-test-kept", "agentmux-test-remade");
        {
            let mut state = fake.state.lock().unwrap();
            state.volumes.extend([kept.to_string(), remade.to_string()]);
            state.labelled.push(kept.to_string());
        }
        mark_ready(kept);
        mark_ready(remade);
        let manager = fake.manager();
        assert!(manager.still_ready(kept).await);
        assert!(!manager.still_ready(remade).await);
    }

    /// A Docker restart during a first install leaves the helper stopped and still holding the half-made volume.
    #[tokio::test]
    async fn a_stopped_install_helper_does_not_keep_the_half_made_volume() {
        let fake = FakeDocker::start().await;
        {
            let mut state = fake.state.lock().unwrap();
            state.volumes.push("agentmux-test-cli".to_string());
            state.holders.push(("left-over".to_string(), "agentmux-test-cli".to_string()));
        }
        fake.manager().drop_shared_volume("agentmux-test-cli").await;
        let state = fake.state.lock().unwrap();
        assert!(state.volumes.is_empty(), "the volume is gone");
        let query = &state.list_queries[0];
        for asked in ["agentmux.cli-helper", "agentmux-test-cli", "exited"] {
            assert!(query.contains(asked), "only stopped helpers of this volume: {query}");
        }
    }
}

#[cfg(test)]
mod itests {
    use super::*;

    /// Needs Docker: `cargo test -p agentmux-srv-core -- --ignored itest_old_shared_cli`
    #[tokio::test]
    #[ignore]
    async fn itest_old_shared_cli_volumes_go_and_the_current_and_other_providers_stay() {
        let cm = ContainerManager::connect().expect("connect to docker (set DOCKER_HOST)");
        cm.check_available().await.expect("docker daemon must be reachable");
        let mut cli = SharedCli::for_provider("grok", "grok", Arch::X86_64).expect("grok has a shared copy");
        // Not a real provider's label: the test removes every unused volume that carries it.
        cli.provider_id = "itest-sweep".to_string();
        let current = cli.volume_name();
        let old = "agentmux-itest-sweep-old".to_string();
        let other = "agentmux-itest-sweep-other".to_string();
        for (name, provider) in [(&current, "itest-sweep"), (&old, "itest-sweep"), (&other, "itest-sweep-other")] {
            let labels = HashMap::from([(VOLUME_LABEL.to_string(), provider.to_string())]);
            let options = CreateVolumeOptions::<String> { name: name.clone(), labels, ..Default::default() };
            cm.inner.docker.create_volume(options).await.expect("create a volume");
        }

        cm.remove_old_shared_volumes(&cli).await;

        let mut there = Vec::new();
        for name in [&current, &old, &other] {
            there.push(cm.inner.docker.inspect_volume(name).await.is_ok());
            let _ = cm.inner.docker.remove_volume(name, None::<RemoveVolumeOptions>).await;
        }
        assert_eq!(there, [true, false, true]);
    }
}

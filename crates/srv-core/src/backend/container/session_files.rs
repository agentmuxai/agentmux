// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A container agent's provider session files, reached through its container
//! (`SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` section 5.4).
//!
//! The provider's home in a container is the per-agent volume at [`CONTAINER_CLAUDE_DIR`]. A session is two paths in
//! it, named from the project folder and the session id alone: `projects/<project>/<sid>.jsonl` and
//! `projects/<project>/<sid>/`. Nothing here lists a folder or names anything else.
//!
//! - **Reading** is the archive API (`docker cp`), which works on a running and on a stopped container.
//! - **Removing** is `rm` through an exec when the container runs; when it is stopped, a short helper container of the
//!   same image that mounts only the agent's volume, has no network and no capability but the one `rm` needs, and is
//!   removed when it ends.

use std::collections::HashMap;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Component, Path};
use std::time::Duration;

use bollard::container::{Config, CreateContainerOptions, DownloadFromContainerOptions, RemoveContainerOptions, StartContainerOptions};
use bollard::models::{HostConfig, Mount, MountTypeEnum};
use futures_util::StreamExt as _;

use super::mounts::claude_volume_name;
use bollard::models::ContainerInspectResponse;
use super::{ContainerManager, CONTAINER_CLAUDE_DIR};
use crate::backend::transcript::provider_end::valid_sid;

/// The label every helper container carries, so a leftover can be found.
pub const HELPER_LABEL: &str = "agentmux.session-end";
/// How long the removal may take, in a helper or an exec.
const REMOVE_LIMIT: Duration = Duration::from_secs(60);
/// The most a staged copy of one session may hold. A session larger than this is not staged, so not removed.
const STAGE_LIMIT: u64 = 4 << 30;

/// A project folder name: one plain path part, as the provider names it (the working folder with its separators
/// turned into `-`).
pub fn valid_project(project: &str) -> bool {
    !project.is_empty() && project.len() <= 200 && project != "." && project != ".." && project.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// The two paths of one session in the container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionPaths {
    pub jsonl: String,
    pub folder: String,
}

/// `None` unless both names are plain: nothing is ever named from a string with a separator in it.
pub fn session_paths(project: &str, sid: &str) -> Option<SessionPaths> {
    (valid_project(project) && valid_sid(sid)).then(|| {
        let base = format!("{CONTAINER_CLAUDE_DIR}/projects/{project}");
        SessionPaths { jsonl: format!("{base}/{sid}.jsonl"), folder: format!("{base}/{sid}") }
    })
}

/// The removal as an argv, run directly (no shell): exactly the two paths, the folder with what is under it.
pub fn remove_argv(paths: &SessionPaths) -> Vec<String> {
    ["rm", "-rf", "--", paths.jsonl.as_str(), paths.folder.as_str()].map(str::to_string).to_vec()
}

/// The helper container's configuration. Pure, so the locks are testable without a runtime.
pub fn helper_config(image: &str, user: Option<&str>, volume: &str, paths: &SessionPaths) -> Config<String> {
    let argv = remove_argv(paths);
    Config {
        image: Some(image.to_string()),
        entrypoint: Some(vec![argv[0].clone()]),
        cmd: Some(argv[1..].to_vec()),
        user: user.filter(|u| !u.is_empty()).map(str::to_string),
        network_disabled: Some(true),
        tty: Some(false),
        open_stdin: Some(false),
        labels: Some(HashMap::from([(HELPER_LABEL.to_string(), "1".to_string())])),
        host_config: Some(HostConfig {
            network_mode: Some("none".to_string()),
            readonly_rootfs: Some(true),
            // The one capability `rm` needs to remove what another user's folders hold.
            cap_drop: Some(vec!["ALL".to_string()]),
            cap_add: Some(vec!["DAC_OVERRIDE".to_string()]),
            security_opt: Some(vec!["no-new-privileges".to_string()]),
            memory: Some(128 * 1024 * 1024),
            memory_swap: Some(128 * 1024 * 1024),
            pids_limit: Some(32),
            init: Some(true),
            mounts: Some(vec![Mount {
                target: Some(CONTAINER_CLAUDE_DIR.to_string()),
                source: Some(volume.to_string()),
                typ: Some(MountTypeEnum::VOLUME),
                read_only: Some(false),
                ..Default::default()
            }]),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// Unpack the archive of one path of a session (what `docker cp` gives) into `dest`. `top` is the one name the archive
/// may hold at its root (`<sid>.jsonl` or `<sid>`). Only regular files and folders, only under `top`: a link, a device,
/// a name that climbs out or a second root is an error and leaves nothing to trust. Returns how many bytes it wrote.
pub fn extract(archive: impl std::io::Read, top: &str, dest: &Path) -> Result<u64, String> {
    let mut archive = tar::Archive::new(archive);
    archive.set_preserve_permissions(false);
    archive.set_unpack_xattrs(false);
    let mut written = 0u64;
    for entry in archive.entries().map_err(|e| format!("the archive: {e}"))? {
        let mut entry = entry.map_err(|e| format!("the archive: {e}"))?;
        let kind = entry.header().entry_type();
        if !(kind.is_file() || kind.is_dir()) {
            return Err("the session holds a link or a special file".to_string());
        }
        let path = entry.path().map_err(|e| format!("the archive: {e}"))?.into_owned();
        let mut parts = path.components();
        if !matches!(parts.next(), Some(Component::Normal(first)) if first == top) || !parts.all(|c| matches!(c, Component::Normal(_))) {
            return Err("the archive names a file outside the session".to_string());
        }
        written += entry.header().size().unwrap_or(0);
        if written > STAGE_LIMIT {
            return Err("the session is too large to stage".to_string());
        }
        if !entry.unpack_in(dest).map_err(|e| format!("the archive: {e}"))? {
            return Err("the archive names a file outside the session".to_string());
        }
    }
    Ok(written)
}

fn is_missing(e: &bollard::errors::Error) -> bool {
    matches!(e, bollard::errors::Error::DockerResponseServerError { status_code: 404, .. })
}

impl ContainerManager {
    /// Copy one session's files out of the container into `dest` (a project folder on the host): `<sid>.jsonl` and
    /// `<sid>/`, as they are. A path the container does not have is not copied; a session with neither leaves `dest`
    /// empty. Works on a stopped container.
    pub async fn session_files_stage_out(&self, container_name: &str, project: &str, sid: &str, dest: &Path) -> Result<(), String> {
        let paths = session_paths(project, sid).ok_or("not a session this can name")?;
        // The archive API answers 404 for a path the container lacks and for a container that is gone: only the first
        // is a session that is not there, so the second is told apart here, before any path is asked for.
        self.inner.docker.inspect_container(container_name, None).await.map_err(|e| format!("couldn't inspect the container: {e}"))?;
        for (path, top) in [(&paths.jsonl, format!("{sid}.jsonl")), (&paths.folder, sid.to_string())] {
            let mut stream = self.inner.docker.download_from_container(container_name, Some(DownloadFromContainerOptions { path: path.as_str() }));
            // The archive goes to an unnamed file that is gone with this call, then is unpacked from there.
            let mut spool = tempfile::tempfile().map_err(|e| format!("a place to stage: {e}"))?;
            let mut got = 0u64;
            while let Some(chunk) = stream.next().await {
                match chunk {
                    Ok(bytes) => {
                        got += bytes.len() as u64;
                        if got > STAGE_LIMIT + (1 << 20) {
                            return Err("the session is too large to stage".to_string());
                        }
                        spool.write_all(&bytes).map_err(|e| format!("a place to stage: {e}"))?;
                    }
                    Err(e) if is_missing(&e) => {
                        got = 0;
                        break;
                    }
                    Err(e) => return Err(format!("couldn't read the container's files: {e}")),
                }
            }
            if got == 0 {
                continue;
            }
            spool.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
            extract(std::io::BufReader::new(spool), &top, dest)?;
        }
        Ok(())
    }

    /// Remove one session's files from the container, by session id: through an exec when it runs, through a helper
    /// container on its volume when it does not. A session that is not there is removed.
    pub async fn session_files_remove(&self, container_name: &str, project: &str, sid: &str) -> Result<(), String> {
        let paths = session_paths(project, sid).ok_or("not a session this can name")?;
        let info = self.inner.docker.inspect_container(container_name, None).await.map_err(|e| format!("couldn't inspect the container: {e}"))?;
        if info.state.as_ref().and_then(|s| s.running) == Some(true) {
            let out = self.exec_collect(container_name, &remove_argv(&paths), REMOVE_LIMIT).await.map_err(|e| format!("couldn't remove the files: {e}"))?;
            return match (out.timed_out, out.exit) {
                (false, Some(0)) => Ok(()),
                (true, _) => Err("removing the files took too long".to_string()),
                (false, code) => Err(format!("removing the files failed ({code:?})")),
            };
        }
        let config = info.config.as_ref();
        let image = config.and_then(|c| c.image.clone()).filter(|i| !i.is_empty()).ok_or("the container names no image")?;
        let user = config.and_then(|c| c.user.clone());
        let name = format!("agentmux-session-end-{}", uuid::Uuid::new_v4().simple());
        let docker = &self.inner.docker;
        docker
            .create_container(Some(CreateContainerOptions { name: name.as_str(), platform: None }), helper_config(&image, user.as_deref(), &claude_volume_of(&info, container_name), &paths))
            .await
            .map_err(|e| format!("couldn't create the helper container: {e}"))?;
        let ran = async {
            docker.start_container(&name, None::<StartContainerOptions<String>>).await.map_err(|e| format!("couldn't start the helper container: {e}"))?;
            match tokio::time::timeout(REMOVE_LIMIT, super::oneshot::wait(docker, &name)).await {
                Ok(Ok(0)) => Ok(()),
                Ok(Ok(code)) => Err(format!("removing the files failed ({code})")),
                Ok(Err(e)) => Err(e),
                Err(_) => Err("removing the files took too long".to_string()),
            }
        }
        .await;
        let _ = docker.remove_container(&name, Some(RemoveContainerOptions { force: true, v: true, ..Default::default() })).await;
        ran
    }
}

/// The volume the container has at the provider's home: the one its own mount names (an agent on a server of its own has one per
/// server), or the container's own when the inspect says none.
fn claude_volume_of(info: &ContainerInspectResponse, container_name: &str) -> String {
    info.mounts
        .iter()
        .flatten()
        .find(|m| m.destination.as_deref() == Some(CONTAINER_CLAUDE_DIR))
        .and_then(|m| m.name.clone())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| claude_volume_name(container_name))
}

#[cfg(test)]
#[path = "session_files_tests.rs"]
mod tests;

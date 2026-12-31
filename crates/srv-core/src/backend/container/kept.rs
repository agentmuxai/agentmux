// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A replacement AgentMux makes on its own keeps the container it takes away: renamed and left stopped, so what was put in it
//! outside the mounts is still there. One is kept per agent, until the next replacement or the agent's deletion.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use bollard::container::{ListContainersOptions, RenameContainerOptions};
use bollard::models::MountPoint;

use super::mount_source::fold_mount_source;
use super::mounts::RETIRED_CREDENTIALS_TARGET;
use super::own_login::CONTAINER_LOGIN_DIR;
use super::{ContainerError, ContainerManager, ContainerMountSpec};

/// A kept container's name begins so: not with `container_status::NAME_PREFIX`, so no list or event of agent containers takes it for one.
fn kept_prefix(container_name: &str) -> String {
    format!("kept-{container_name}.")
}

/// Notes of kept containers not yet given to a pane, by container name. A replacement can happen at a pre-start, before the
/// agent is registered for messages, so the note waits here for a start in a pane.
static UNTOLD: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

impl ContainerManager {
    /// Holds for the next turn in the pane `block_id` the note that a container of `container_name` was kept, if one waits.
    pub fn hold_kept_note(&self, container_name: &str, block_id: &str) {
        if let Some(note) = UNTOLD.lock().unwrap_or_else(|e| e.into_inner()).remove(container_name) {
            crate::backend::reactive::held_notes::hold(block_id, "container-kept", &note);
        }
    }

    /// Stops `container_name`, takes it off its name and keeps it, then removes the one kept before. Answers the kept name.
    /// `None`: it could not be kept, nothing was removed, and it is still there under its name.
    pub async fn keep_aside(&self, container_name: &str) -> Option<String> {
        let _ = self.stop(container_name, 10).await;
        // A running container can be renamed too, and would go on running under the other name.
        if !matches!(self.find_container(container_name).await, Ok(Some(state)) if state != "running") {
            return None;
        }
        let kept = format!("{}{}", kept_prefix(container_name), agentmux_common::time::now_ms());
        if let Err(e) = self.inner.docker.rename_container(container_name, RenameContainerOptions { name: kept.clone() }).await {
            tracing::warn!(container = container_name, error = %e, "could not keep the old container: it stays in use until a later start");
            return None;
        }
        tracing::info!(container = container_name, kept = %kept, "kept the old container, stopped");
        self.forget_cli_ready(container_name).await;
        self.remove_kept(container_name, Some(&kept)).await;
        UNTOLD.lock().unwrap_or_else(|e| e.into_inner()).insert(container_name.to_string(), note_of(&kept));
        Some(kept)
    }

    /// Whether `container_name` mounts an account's login that `spec` no longer asks for: the account was unbound or changed.
    /// An inspect that fails proves nothing, so it counts as one.
    pub(super) async fn holds_an_unbound_login(&self, container_name: &str, spec: &ContainerMountSpec) -> bool {
        let Ok(details) = self.inner.docker.inspect_container(container_name, None).await else { return true };
        let wanted = Self::desired_owned_mounts(container_name, spec);
        unbound_login(&details.mounts.unwrap_or_default(), &wanted)
    }

    /// For a sign-in, which must not stop or replace a container a turn may be in: `None` when `container_name` is not
    /// running, else whether it mounts the login folder `spec` asks for, and no other. An error when Docker didn't say.
    pub async fn running_with_login(&self, container_name: &str, spec: &ContainerMountSpec) -> Result<Option<bool>, ContainerError> {
        if self.find_container(container_name).await?.as_deref() != Some("running") {
            return Ok(None);
        }
        let mounts = self.inner.docker.inspect_container(container_name, None).await?.mounts.unwrap_or_default();
        let wanted = Self::desired_owned_mounts(container_name, spec);
        // A container made without the folder has nowhere to keep the login.
        let has_folder = mounts.iter().any(|m| m.destination.as_deref() == Some(CONTAINER_LOGIN_DIR));
        Ok(Some(!unbound_login(&mounts, &wanted) && (has_folder || !wanted.contains_key(CONTAINER_LOGIN_DIR))))
    }

    /// Removes the kept containers of `container_name`, all but `except`.
    pub(super) async fn remove_kept(&self, container_name: &str, except: Option<&str>) {
        let prefix = kept_prefix(container_name);
        let filters = HashMap::from([("name", vec![prefix.as_str()])]);
        let list = self.inner.docker.list_containers(Some(ListContainersOptions { all: true, filters, ..Default::default() })).await;
        let names = list.unwrap_or_default().into_iter().flat_map(|c| c.names.unwrap_or_default()).map(|n| n.trim_start_matches('/').to_string());
        // The filter matches anywhere in a name: only this agent's prefix followed by a time is one of its own.
        let kept = names.filter(|n| n.strip_prefix(&prefix).is_some_and(|at| !at.is_empty() && at.bytes().all(|b| b.is_ascii_digit())));
        for name in kept.filter(|n| Some(n.as_str()) != except).collect::<Vec<_>>() {
            if let Err(e) = self.remove(&name, true).await {
                tracing::warn!(container = %name, error = %e, "could not remove a kept container");
            }
        }
    }
}

/// Whether one of `mounts` is a login that `wanted`, the folders the spec asks for by their place in the container, does not.
fn unbound_login(mounts: &[MountPoint], wanted: &HashMap<String, String>) -> bool {
    mounts.iter().any(|m| {
        let Some(target) = m.destination.as_deref().filter(|d| *d == CONTAINER_LOGIN_DIR || *d == RETIRED_CREDENTIALS_TARGET) else { return false };
        wanted.get(target).map(|s| fold_mount_source(s)) != m.name.as_deref().or(m.source.as_deref()).map(fold_mount_source)
    })
}

/// What the agent is told: what is where.
fn note_of(kept: &str) -> String {
    format!(
        "[AgentMux] The container you run in was replaced. Your workspace, sessions and caches are there. Other files from before \
         are in the stopped container {kept}, kept until the next replacement. `docker cp {kept}:<path> <destination>` (or \
         `podman cp`), run where your container runs, copies one out; ask your person if you can't run it there."
    )
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::super::{ContainerError, ContainerManager, ContainerMountSpec};

    /// A runtime with one stopped agent container that has drifted: it answers a rename with `rename` and its inspect with
    /// `inspect`. Records what it is asked.
    async fn runtime(rename: u16, inspect: &'static str) -> (ContainerManager, Arc<Mutex<Vec<String>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let asked = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = asked.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let seen = seen.clone();
                tokio::spawn(async move {
                    let (mut buf, mut chunk) = (Vec::<u8>::new(), [0u8; 4096]);
                    loop {
                        let whole = buf.windows(4).position(|w| w == b"\r\n\r\n").and_then(|end| {
                            let head = String::from_utf8_lossy(&buf[..end]).into_owned();
                            let body = head.to_ascii_lowercase().lines().find_map(|l| l.strip_prefix("content-length:")?.trim().parse::<usize>().ok()).unwrap_or(0);
                            (buf.len() >= end + 4 + body).then_some((head, end + 4 + body))
                        });
                        let Some((head, used)) = whole else {
                            match sock.read(&mut chunk).await {
                                Ok(0) | Err(_) => return,
                                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                            }
                            continue;
                        };
                        buf.drain(..used);
                        let request = head.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
                        let (status, body) = if request.contains("/containers/json") {
                            (200, r#"[{"Names":["/agentmux-a1"],"State":"exited"}]"#)
                        } else if request.contains("/containers/agentmux-a1/json") {
                            (200, inspect)
                        } else if request.contains("/images/") {
                            (200, "{}")
                        } else if request.contains("/rename") {
                            (rename, "")
                        } else if request.contains("/stop") || request.contains("/start") {
                            (204, "")
                        } else {
                            (500, r#"{"message":"no"}"#)
                        };
                        seen.lock().unwrap().push(request);
                        let answer = format!("HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}", body.len());
                        if sock.write_all(answer.as_bytes()).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });
        let docker = bollard::Docker::connect_with_http(&format!("http://{addr}"), 5, bollard::API_DEFAULT_VERSION).unwrap();
        (ContainerManager::with_docker(docker, None), asked)
    }

    /// The start of a drifted container keeps it. When it can't be kept it is started as it is, unless it mounts a login the
    /// agent no longer has: then it is not started. It is removed in no case.
    #[tokio::test]
    async fn a_replacement_the_agent_did_not_ask_for_never_removes_the_old_container() {
        const OLD_LOGIN: &str = r#"{"Mounts":[{"Type":"bind","Source":"/logins/a","Destination":"/home/agent/.claude-login"}]}"#;
        let (rename_it, start_it) = ("/containers/agentmux-a1/rename?name=kept-agentmux-a1.", "/containers/agentmux-a1/start");
        for (rename, inspect, asks, starts) in [(204, "{}", rename_it, false), (409, "{}", start_it, true), (409, OLD_LOGIN, rename_it, false)] {
            let (manager, asked) = runtime(rename, inspect).await;
            // With the rename through, making the new one fails here: only what became of the old one is looked at.
            let spec = ContainerMountSpec::default();
            let limit = std::time::Duration::from_secs(30);
            let outcome = tokio::time::timeout(limit, manager.ensure_running_observed("agentmux-a1", "img:1", &[], &[], &spec, &|_| {})).await.expect("the start ends");
            assert_eq!(matches!(outcome, Err(ContainerError::OldLoginMounted)), inspect == OLD_LOGIN, "{rename}: {outcome:?}");
            let asked = asked.lock().unwrap();
            assert!(asked.iter().any(|r| r.contains(asks)), "{rename}: {asked:?}");
            assert_eq!(asked.iter().any(|r| r.contains(start_it)), starts, "{rename} {inspect}: {asked:?}");
            assert!(!asked.iter().any(|r| r.starts_with("DELETE ") && r.contains("/containers/")), "{rename}: {asked:?}");
            // The note of a kept one waits for a pane, whoever is registered then.
            let pane = format!("pane-kept-{rename}-{starts}");
            manager.hold_kept_note("agentmux-a1", &pane);
            assert_eq!(crate::backend::reactive::held_notes::holds(&pane, "container-kept"), rename == 204, "{rename}");
        }
    }
}

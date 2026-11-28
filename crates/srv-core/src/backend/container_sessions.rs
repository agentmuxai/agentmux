// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The end of a container agent's provider session (`SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` section 5.4).
//!
//! A container agent's session files are in its container's volume, not on the host. The end of a session is the host
//! path's (`transcript::provider_end::end_session`: prove against the store, import what it lacks, verify, remove), run
//! on a **staged copy** of the session's two paths, with the removal done in the container by session id:
//!
//! 1. the session's files are copied out of the container into an owner-only folder of the host's temp area;
//! 2. the proof and the import run on that copy, as for a host agent;
//! 3. when the proof has passed, the caller's admission is taken (the agent's lease: a running agent holds it, so its
//!    session is never touched), the container's files are copied out a second time and must equal the first copy,
//!    and only then is `<sid>.jsonl` and `<sid>/` removed in the container: through an exec when it runs, through a
//!    short helper container on the volume when it is stopped (`ContainerManager::session_files_remove`);
//! 4. the staged copy is overwritten and removed, and its folder with it, whatever the outcome.
//!
//! Nothing here decides *when* a session ends or *which* ids AgentMux started: the caller names one session of one
//! container. Like the host path it removes by exact session id and never lists or sweeps a folder.

use std::path::Path;

use crate::backend::container::session_files::{session_paths, valid_project};
use crate::backend::container::ContainerManager;
use crate::backend::transcript::provider_end::{end_session, fingerprint, Hold, Outcome, SessionFiles, Zone};

/// Where a container's session files can be reached. Blocking, and called from a blocking thread: [`DockerHome`] is
/// the container; a test's is a folder.
pub trait ContainerHome {
    /// Copy the session's files (`<sid>.jsonl` and `<sid>/`, those that exist) into `dest`.
    fn stage_out(&self, project: &str, sid: &str, dest: &Path) -> Result<(), String>;
    /// Remove the session's files, by session id.
    fn remove(&self, project: &str, sid: &str) -> Result<(), String>;
}

/// A container reached through the container runtime.
pub struct DockerHome {
    manager: ContainerManager,
    container: String,
    runtime: tokio::runtime::Handle,
}

impl DockerHome {
    /// For use on a blocking thread of the runtime `runtime` is the handle of (`spawn_blocking`).
    pub fn new(manager: ContainerManager, container: impl Into<String>, runtime: tokio::runtime::Handle) -> Self {
        Self { manager, container: container.into(), runtime }
    }
}

impl ContainerHome for DockerHome {
    fn stage_out(&self, project: &str, sid: &str, dest: &Path) -> Result<(), String> {
        self.runtime.block_on(self.manager.session_files_stage_out(&self.container, project, sid, dest))
    }

    fn remove(&self, project: &str, sid: &str) -> Result<(), String> {
        self.runtime.block_on(self.manager.session_files_remove(&self.container, project, sid))
    }
}

/// Copy the session out into a fresh `<root>/<n>/<project>` and say where, `None` when the container has no file of it.
fn stage(home: &dyn ContainerHome, root: &Path, n: u32, project: &str, sid: &str) -> Result<Option<SessionFiles>, String> {
    let dir = root.join(n.to_string()).join(project);
    std::fs::create_dir_all(&dir).map_err(|e| format!("a place to stage: {e}"))?;
    home.stage_out(project, sid, &dir)?;
    let files = SessionFiles::at(&dir, sid).ok_or("not a session this can name")?;
    Ok((files.jsonl.exists() || files.folder.exists()).then_some(files))
}

/// Prove, import and remove one session of a container agent: see the module's text. `read` are the zones that may hold
/// the conversation and `zone` is where what the store lacks is imported, as for [`end_session`]; `admit` is the
/// caller's last word, run after the proof and before anything is removed (an `Err` stops with nothing removed; what it
/// returns is held until the removal is done). A session the container no longer holds is already ended: `Ok` with
/// nothing counted. Every failure removes nothing, in the container or here.
pub fn end_container_session(
    home: &dyn ContainerHome,
    project: &str,
    sid: &str,
    read: &[&dyn Zone],
    zone: &dyn Zone,
    admit: &mut dyn FnMut() -> Result<Box<dyn Hold>, String>,
) -> Result<Outcome, String> {
    if !valid_project(project) || session_paths(project, sid).is_none() {
        return Err("not a session this can name".to_string());
    }
    // Owner-only, and gone when this returns whatever happens.
    let staged = tempfile::Builder::new().prefix("agentmux-session-end-").tempdir().map_err(|e| format!("a place to stage: {e}"))?;
    let Some(files) = stage(home, staged.path(), 0, project, sid)? else { return Ok(Outcome::default()) };
    let proved = fingerprint(&files)?;
    let mut remove_in_container = || -> Result<Box<dyn Hold>, String> {
        let held = admit()?;
        // The agent cannot start now. Look once more at what the container holds: it must be what was proved.
        let again = stage(home, staged.path(), 1, project, sid)?.ok_or("the session's files are gone from the container")?;
        if fingerprint(&again)? != proved {
            return Err("the session's files changed in the container after they were proved".to_string());
        }
        home.remove(project, sid)?;
        Ok(held)
    };
    end_session(&files, read, zone, &mut remove_in_container, &mut |_, _| {})
}

#[cfg(test)]
#[path = "container_sessions_tests.rs"]
mod tests;

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The host folders a Run step is given (docs/specs/SPEC_DRONE_GENERAL_AUTOMATION_2026_11_11.md §3.6).
//!
//! A step's `mounts` is a list of `{ "path": "<a folder on this computer>", "to": "/work", "write": false }`.
//! The folder appears at `to` in the container, **read-only unless `write` is `true`**. Nothing else of the host is
//! there. A step that writes is listed with the graph's writes outside AgentMux, which is what the person sees when
//! they turn the drone on.
//!
//! * [`parse`] is pure: it reads what was written in the graph and refuses what can never be right. A path is written
//!   in the graph, never a `{{reference}}` (a command's folders are not built from outside text).
//! * [`resolve`] looks at the disk, when the step runs: the folder must exist, and must not be one AgentMux keeps
//!   for itself or one that holds credentials (the home folder and what contains it, AgentMux's own data besides an
//!   agent's workspace, the system's folders, and the usual credential folders of a user). It is checked on the path
//!   as the disk resolves it, so a link to a protected folder is refused as that folder.
//!
//! * [`inside_folders`] is for a drone a **container agent** saved: a container agent can't read or write the host
//!   outside its own mounts, so a step it made may be given only folders inside its own, and a read-only one stays
//!   read-only. It is checked when the agent saves the graph, and again each time the step runs, against the author's
//!   mounts as they are then (a drone doesn't keep a folder its author lost).
//!
//! A mount is a bind of the host's folder: what the command writes in a writable one is on the host when it ends.

use std::path::Path;

use serde_json::Value;

use crate::backend::container::mounts::writable::{agent_folders, AgentFolder};
use crate::backend::container::oneshot::OneShotMount;
use crate::backend::fs_ops::ProtectedPaths;
use crate::drone::types::{DroneGraph, FlowNode};
use crate::server::AppState;

/// The most folders one step may be given.
pub(crate) const MAX_MOUNTS: usize = 4;
/// Where in the container nothing is mounted: the container's own special folders.
const RESERVED: [&str; 4] = ["/proc", "/sys", "/dev", "/tmp"];
/// What a user keeps credentials in, relative to their home folder. Neither these nor a folder holding one is given.
const CREDENTIAL_FOLDERS: [&str; 11] =
    [".ssh", ".aws", ".gnupg", ".kube", ".docker", ".azure", ".config/gcloud", ".config/gh", ".password-store", "library/keychains", "appdata/roaming"];

/// One folder, as written.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MountSpec {
    pub path: String,
    pub to: String,
    pub write: bool,
}

/// The `mounts` of a Run block, as written. `None` and `null` are no mounts.
pub(crate) fn parse(value: Option<&Value>) -> Result<Vec<MountSpec>, String> {
    let items = match value {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(items)) => items,
        Some(_) => return Err("run block: `mounts` must be a list of { path, to, write }".to_string()),
    };
    if items.len() > MAX_MOUNTS {
        return Err(format!("run block: `mounts` names at most {MAX_MOUNTS} folders"));
    }
    let specs = items.iter().enumerate().map(|(i, item)| one(i, item)).collect::<Result<Vec<_>, _>>()?;
    for (i, a) in specs.iter().enumerate() {
        if let Some(b) = specs[..i].iter().find(|b| a.to == b.to || a.to.starts_with(&format!("{}/", b.to)) || b.to.starts_with(&format!("{}/", a.to))) {
            return Err(format!("run block: `mounts` has `{}` and `{}`, and one is inside the other", b.to, a.to));
        }
    }
    Ok(specs)
}

fn one(i: usize, item: &Value) -> Result<MountSpec, String> {
    let at = format!("run block: `mounts[{i}]`");
    let map = item.as_object().ok_or_else(|| format!("{at} must be an object of path, to and write"))?;
    if let Some(key) = map.keys().find(|k| !["path", "to", "write"].contains(&k.as_str())) {
        return Err(format!("{at} has `{key}`; a folder is {{ path, to, write }}"));
    }
    let text = |key: &str| match map.get(key) {
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.trim().to_string()),
        _ => Err(format!("{at} needs `{key}` as text")),
    };
    let (path, to) = (text("path")?, text("to")?);
    let write = match map.get("write") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(format!("{at}: `write` must be true or false")),
    };
    host_path_ok(&path).map_err(|e| format!("{at}: `path` {e}"))?;
    container_path_ok(&to).map_err(|e| format!("{at}: `to` {e}"))?;
    Ok(MountSpec { path, to, write })
}

/// An absolute path written in the graph, with no way up out of itself.
fn host_path_ok(path: &str) -> Result<(), String> {
    if path.contains("{{") {
        return Err("must be written in the graph, not a {{reference}}".to_string());
    }
    if path.chars().any(char::is_control) {
        return Err("has a control character".to_string());
    }
    let bytes = path.as_bytes();
    let drive = bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && (bytes[2] == b'/' || bytes[2] == b'\\');
    if !(path.starts_with('/') || drive) {
        return Err("must be an absolute path".to_string());
    }
    if path.split(['/', '\\']).any(|part| part == "..") {
        return Err("must not go up with `..`".to_string());
    }
    Ok(())
}

/// A place in the container's own file tree, not one of its special folders, and not the root.
fn container_path_ok(to: &str) -> Result<(), String> {
    if !to.starts_with('/') || to.len() == 1 {
        return Err("must be an absolute folder in the container, such as /work".to_string());
    }
    if to.ends_with('/') || to.contains("//") || to.split('/').any(|part| part == ".." || part == ".") {
        return Err("must be a plain path, with no trailing slash, `.` or `..`".to_string());
    }
    if to.chars().any(|c| c.is_control() || c == ':' || c == ',') {
        return Err("must not have a colon, a comma or a control character".to_string());
    }
    if let Some(reserved) = RESERVED.iter().find(|r| to == **r || to.starts_with(&format!("{r}/"))) {
        return Err(format!("must not be {reserved}, which the container keeps for itself"));
    }
    Ok(())
}

/// The folders on this computer, checked on the disk and ready to hand to the container.
pub(crate) fn resolve(specs: &[MountSpec]) -> Result<Vec<OneShotMount>, String> {
    if specs.is_empty() {
        return Ok(Vec::new());
    }
    let protected = ProtectedPaths::current();
    let home = agentmux_common::home::dir().map(|h| h.canonicalize().unwrap_or(h));
    specs.iter().map(|m| given(m, &protected, home.as_deref())).collect()
}

fn given(m: &MountSpec, protected: &ProtectedPaths, home: Option<&Path>) -> Result<OneShotMount, String> {
    let refused = |why: String| format!("run block: the folder `{}` can't be given to a command: {why}", m.path);
    let canon = std::fs::canonicalize(&m.path).map_err(|e| refused(format!("it can't be read ({e})")))?;
    if !canon.is_dir() {
        return Err(refused("it is not a folder".to_string()));
    }
    protected.check(&canon).map_err(refused)?;
    let source = docker_path(&canon);
    if let Some(home) = home {
        if let Some(folder) = credential_folder(&source, &docker_path(home)) {
            return Err(refused(format!("it is, or holds, `{folder}` of your home folder, where credentials are kept")));
        }
    }
    Ok(OneShotMount { source, target: m.to.clone(), read_only: !m.write })
}

/// The credential folder `source` is, is inside or holds, when it is one (both as [`docker_path`] writes them).
fn credential_folder(source: &str, home: &str) -> Option<&'static str> {
    let (source, home) = (source.to_lowercase(), home.to_lowercase());
    let rest = source.strip_prefix(&format!("{}/", home.trim_end_matches('/')))?;
    CREDENTIAL_FOLDERS.iter().copied().find(|d| rest == *d || rest.starts_with(&format!("{d}/")) || d.starts_with(&format!("{rest}/")))
}

/// A path the way a container runtime is given it: forward slashes, and no `\\?\` prefix the disk adds on Windows.
pub(super) fn docker_path(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    text.strip_prefix("//?/").map(str::to_string).unwrap_or(text)
}

/// How a path is compared with an agent's folders: as the disk resolves it, and without case where the disk has none.
fn compared(path: &Path) -> String {
    let text = docker_path(&path.canonicalize().unwrap_or_else(|_| path.to_path_buf()));
    if cfg!(any(windows, target_os = "macos")) { text.to_lowercase() } else { text }
}

/// `Ok` when every folder of `specs` is inside one of `folders` (an agent's own mounts), and a folder to write is inside
/// one that is writable. The refusal says why and what to do instead.
pub(crate) fn inside_folders(specs: &[MountSpec], folders: &[AgentFolder]) -> Result<(), String> {
    let roots: Vec<(String, bool)> = folders.iter().map(|f| (compared(&f.host), f.writable)).collect();
    for m in specs {
        let here = compared(Path::new(&m.path));
        let inside = |root: &str| here == root || here.starts_with(&format!("{}/", root.trim_end_matches('/')));
        if !roots.iter().any(|(root, _)| inside(root)) {
            return Err(format!(
                "the folder `{}` is on the host, outside this agent's own mounts, and a container agent can't give a step a host folder it has no mount for; use a folder inside your workspace, or ask a native agent or the person to make the step",
                m.path
            ));
        }
        if m.write && !roots.iter().any(|(root, writable)| *writable && inside(root)) {
            return Err(format!("the folder `{}` is mounted read-only for this agent, so a step can't be given it to write; use `write: false`, or a folder you can write", m.path));
        }
    }
    Ok(())
}

/// What the agent `slug` may give a step: `Ok(None)` for an agent on the host (only `resolve`'s rules apply), the folders of
/// its container for a container agent, and an error for an agent that is not here any more.
fn folders_of_author(state: &AppState, slug: &str) -> Result<Option<Vec<AgentFolder>>, String> {
    let defs = state.mstore.agent_def_list().map_err(|e| format!("the agent that saved this drone can't be read: {e}"))?;
    let Some(def) = defs.into_iter().find(|d| d.slug == slug) else {
        return Err(format!("the agent `{slug}` that saved this drone is not on this computer, so its folders can't be told; save the drone again from a person's editor"));
    };
    if !def.runtime().is_container() {
        return Ok(None);
    }
    let dir = if def.working_directory.trim().is_empty() { crate::backend::storage::agents::default_agent_working_dir(&def.name) } else { def.working_directory.clone() };
    Ok(Some(agent_folders(&dir, &def.container_volumes)))
}

/// A graph the agent `slug` saves: the folders of its Run steps must be ones that agent may give.
pub(crate) fn check_graph_author(state: &AppState, slug: &str, graph: &DroneGraph) -> Result<(), String> {
    for node in graph.nodes.iter().filter(|n| n.data.get("kind").and_then(Value::as_str) == Some("run")) {
        // A step that is not set rightly is the graph check's to say.
        let Ok(specs) = parse(node.data.get("mounts")) else { continue };
        if specs.is_empty() {
            continue;
        }
        if let Some(folders) = folders_of_author(state, slug)? {
            inside_folders(&specs, &folders).map_err(|e| format!("node {}: {e}", node.id))?;
        }
    }
    Ok(())
}

/// A step about to run: when the drone's newest version was saved by a container agent, its folders must still be that
/// agent's now.
pub(crate) fn check_run_author(state: &AppState, drone_id: &str, node: &FlowNode, specs: &[MountSpec]) -> Result<(), String> {
    use crate::drone::versions::{DroneVersionStore, Pin};
    if specs.is_empty() {
        return Ok(());
    }
    let saved_by = state.id_store.version_resolve(drone_id, Pin::Latest).ok().flatten().map(|v| v.saved_by).unwrap_or_default();
    let Some(slug) = saved_by.strip_prefix("agent:") else { return Ok(()) };
    match folders_of_author(state, slug)? {
        Some(folders) => inside_folders(specs, &folders).map_err(|e| format!("node {}: {e}", node.id)),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "run_mounts_tests.rs"]
mod tests;

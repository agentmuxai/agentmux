// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `--settings` an agent's own flags name, while the turn gate enforces, where AgentMux names none of its own: a host
//! agent in its AgentMux folder, and an agent in a container. The CLI reads the last `--settings` alone, and what it names
//! can turn every hook off, so the gate's hook is merged into it and the turn is given the merged copy. A turn whose
//! settings can't be read or written is not started. With the gate off or in shadow the flags are left as they are.
//!
//! In a container the file is read, and the copy named, by the path the container sees, with the wrapper that runs there.
//!
//! A host agent in a person's project has its settings merged with AgentMux's (`claude_project_settings`); a folder a
//! container agent can write keeps nothing of the agent's own `--settings` (`agent_mcp_flag`).

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::backend::claude_project_settings as project;
use crate::backend::container::{CONTAINER_MCP_CONFIG_DIR, CONTAINER_WORKSPACE_DIR};
use crate::backend::obj::{meta_get_string, MetaMapType};
use crate::backend::runtime_adapter::RuntimeKind;

/// The copy given to a container agent whose folder is AgentMux's own, in that folder.
const IN_WORKSPACE: &str = ".claude/agentmux-turn-settings.json";

/// `args` with the agent's own `--settings` replaced by the copy that carries the gate's hook. Idempotent.
pub fn with_gate(meta: &MetaMapType, args: Vec<String>) -> Vec<String> {
    with_gate_if(crate::backend::turn_gate::enforcing(), meta, args)
}

fn with_gate_if(enforcing: bool, meta: &MetaMapType, args: Vec<String>) -> Vec<String> {
    match prepared(enforcing, meta, &args) {
        Some(Ok(given)) => project::with_only(args, given),
        // The turn is refused (`refusal_if`); what is built all the same carries the gate's hook alone.
        Some(Err(_)) => project::with_only(args, crate::backend::turn_gate_rows::gate_settings()),
        None => args,
    }
}

/// Why the turn of the agent on a pane with `meta` is not started: what its own `--settings` names can't be given the
/// gate's hook.
pub(crate) fn refusal_if(enforcing: bool, meta: &MetaMapType) -> Option<String> {
    let args: Vec<String> = meta.get("cmd:args").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
    prepared(enforcing, meta, &args)?.err()
}

/// What the turn is given for `--settings`, or what its person is told. `None` when the flags stay as they are.
fn prepared(enforcing: bool, meta: &MetaMapType, args: &[String]) -> Option<Result<String, String>> {
    if !enforcing || crate::backend::providers::resolve_provider_alias(&meta_get_string(meta, "agentProvider", "")) != "claude" {
        return None;
    }
    let named = crate::backend::agent_runtime::flag_value(args, &["--settings"])?;
    let container = RuntimeKind::of_block_meta(meta).is_container();
    let work_dir = meta_get_string(meta, "cmd:cwd", "");
    let agent = crate::backend::mcp_config_file::agent_of(meta);
    // A host agent in a person's project, or in a folder a container agent can write, is given AgentMux's settings.
    if !container
        && (crate::backend::mcp_folder_rule::folder_of(meta).is_some()
            || crate::backend::mcp_config_file::relocated_settings_path(&work_dir, &agent).is_some_and(|ours| ours.is_file()))
    {
        return None;
    }
    if named.trim_start().starts_with('{') {
        // Inline JSON is not repeated: it can hold the agent's environment values.
        let unreadable = || refusal("the JSON given inline", "it can't be read as settings", "Fix it");
        return Some(parsed(named).ok_or_else(unreadable).and_then(|theirs| with_the_gate(theirs, "the agent's own --settings, given inline,")?.ok_or_else(unreadable)));
    }
    Some(if container { in_container(named, &work_dir, &agent) } else { on_host(named, &work_dir, &agent) })
}

fn refusal(shown: &str, why: &str, fix: &str) -> String {
    format!("This agent's turn was not started. The turn gate is on enforce, and its hook has to be added to the agent's own --settings ({shown}), but {why}. {fix}, or take --settings out of the agent's flags.")
}

fn parsed(text: &str) -> Option<Value> {
    serde_json::from_str::<Value>(text).ok().filter(Value::is_object)
}

/// `theirs` with the gate's hook in it, the wrapper by name, when what that gives holds only what the gate takes; else
/// what the person is told, naming the key. `Ok(None)` when the hook can't be added to it.
fn with_the_gate(mut theirs: Value, shown: &str) -> Result<Option<String>, String> {
    project::only_adding(&mut theirs);
    if project::keep_gate(&mut theirs, &[crate::backend::turn_gate_rows::hook_entry_for(true)]).is_none() {
        return Ok(None);
    }
    match crate::backend::claude_settings_check::first_unusable(&theirs) {
        Some(key) => Err(crate::backend::claude_settings_check::refusal(shown, &key)),
        None => Ok(serde_json::to_string(&theirs).ok()),
    }
}

fn on_host(named: &str, work_dir: &str, agent: &str) -> Result<String, String> {
    let unreadable = || refusal(named, "AgentMux can't read it as a settings file", "Fix the file");
    let theirs = project::read_settings(named, work_dir).ok_or_else(unreadable)?;
    let text = with_the_gate(theirs, &format!("the agent's own --settings ({named})"))?.ok_or_else(unreadable)?;
    let expanded = crate::backend::blockcontroller::core::expand_home_dir(work_dir);
    agentmux_common::mcp_config_path::host_only_dir_for(Path::new(&expanded), agent)
        .and_then(|dir| project::write_named(&dir, &text))
        .map(|path| path.to_string_lossy().into_owned())
        .ok_or_else(|| refusal(named, "AgentMux could not write the copy it would give the agent", "Check that the disk has room"))
}

/// The file and the copy both go by the path the container sees. The folder is the agent's to write, so what is read
/// is a regular file that is in it when opened, under the size limit, and nothing is written through a link that leaves it.
fn in_container(named: &str, work_dir: &str, agent: &str) -> Result<String, String> {
    let unreadable = || {
        let why = format!("AgentMux can't read it as a settings file in the agent's folder, which the container sees as {CONTAINER_WORKSPACE_DIR}");
        refusal(named, &why, &format!("Put the file there and name it by its path under {CONTAINER_WORKSPACE_DIR}"))
    };
    let expanded = crate::backend::blockcontroller::core::expand_home_dir(work_dir);
    let folder = crate::backend::workdir_fs::Workdir::open(Path::new(&expanded)).map_err(|_| unreadable())?;
    // A person's project keeps the agent's MCP config outside it, and that folder is mounted in the container, read-only.
    let config = crate::backend::mcp_config_file::relocated_path(work_dir, agent);
    let mounted = config.as_deref().filter(|config| config.is_file()).and_then(Path::parent);

    let (inside, file): (PathBuf, PathBuf) = match named.strip_prefix(CONTAINER_MCP_CONFIG_DIR).and_then(|rest| rest.strip_prefix('/')) {
        // The copy a turn was given before: a plain file name in that folder, and only where it is mounted.
        Some(name) => {
            let dir = mounted.filter(|_| is_plain_name(name)).ok_or_else(unreadable)?;
            (dir.to_path_buf(), dir.join(name))
        }
        None => {
            let rel = match named.strip_prefix(CONTAINER_WORKSPACE_DIR) {
                Some(rest) if rest.starts_with('/') => rest.trim_start_matches('/'),
                _ if named.starts_with('/') || named.starts_with('~') => return Err(unreadable()),
                _ => named,
            };
            (PathBuf::from(&expanded), folder.resolve(rel).map_err(|_| unreadable())?)
        }
    };
    let theirs = read_confined(&file, &inside).and_then(|text| parsed(&text)).ok_or_else(unreadable)?;
    let text = with_the_gate(theirs, &format!("the agent's own --settings ({named})"))?.ok_or_else(unreadable)?;

    let unwritten = || refusal(named, "AgentMux has nowhere to write the copy it would give the container", "Start the agent again");
    // A person's project: the copy goes to the mounted folder.
    if config.is_some() {
        let path = mounted.and_then(|dir| project::write_named(dir, &text)).ok_or_else(unwritten)?;
        let name = path.file_name().and_then(|n| n.to_str()).ok_or_else(unwritten)?;
        return Ok(format!("{CONTAINER_MCP_CONFIG_DIR}/{name}"));
    }
    // AgentMux's own folder.
    folder.write(IN_WORKSPACE, text.as_bytes(), false).map_err(|_| unwritten())?;
    Ok(format!("{CONTAINER_WORKSPACE_DIR}/{IN_WORKSPACE}"))
}

/// A file's name with nothing that would lead anywhere else.
fn is_plain_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && !name.contains(['/', '\\', ':'])
}

/// The text of `file`, when what opens is a regular file in `inside` and under the size limit.
fn read_confined(file: &Path, inside: &Path) -> Option<String> {
    use crate::backend::confined_read::{read_to_string_within, MAX_BYTES};
    let inside = std::fs::canonicalize(inside).ok()?;
    read_to_string_within(file, Some(&inside)).filter(|text| (text.len() as u64) < MAX_BYTES)
}

#[cfg(test)]
#[path = "claude_own_settings_tests.rs"]
mod tests;

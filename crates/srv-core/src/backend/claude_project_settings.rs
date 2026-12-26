// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Claude settings for a host agent in a user's project. AgentMux's own are kept outside the project
//! (`mcp_config_file::relocated_settings_path`) and given with `--settings`. Two things follow from that:
//!
//! - an agent whose own flags already name `--settings` gets the two merged, because the CLI reads only the last one
//!   ([`with_our_settings`]);
//! - a project whose `.claude/settings.json` an earlier AgentMux wrote over still holds its hooks, which would run
//!   beside the ones given now. Those, and only those, are taken out ([`remove_our_old_hooks`]), and the rest of the
//!   file stays byte for byte.
//!
//! The turn gate is a hook, and `disableAllHooks` turns every hook off. Claude reads `--settings` above a project's
//! files and the user's, so while the gate enforces, the settings given this way say `false` ([`gate_kept`]), and a turn
//! of an agent whose own `--settings` can't be merged is not started ([`turn_refusal`]). A host agent in AgentMux's own folder
//! is given them too ([`own_folder_gate_path`]). So does a turn that would run without the gate: a flag or a variable that
//! drops its hook ([`FLAGS_WITHOUT_HOOKS`], [`VARS_WITHOUT_HOOKS`]), or kept settings that are gone and can't be written again.

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::Value;

use super::json_cut::{self, Node, Part};

/// The hook commands AgentMux has written into a settings file, as written. `sessionstart` carries a part number.
const OUR_COMMANDS: [&str; 5] = [
    "agentmux-bashwrap hook",
    "agentmux-bashwrap precompact --trigger=manual",
    "agentmux-bashwrap precompact --trigger=auto",
    "agentmux-bashwrap gate",
    "agentmux-bashwrap gate --enforcing",
];
const OUR_SESSIONSTART: &str = "agentmux-bashwrap sessionstart --part ";
/// The allow entry an earlier AgentMux wrote.
const OUR_OLD_ALLOW: &str = "Bash(agentmux-bashwrap *)";
const MERGED_PREFIX: &str = "claude-settings-merged-";
const PROJECT_SETTINGS: &str = ".claude/settings.json";
/// The key that switches every hook off, the turn gate's among them.
const HOOKS_OFF: &str = "disableAllHooks";
/// What drops the gate's hook, or runs something else in its place, though `--settings` gives it: found by running
/// Claude Code 2.1.354 with each. A turn of an agent whose flags have one is not started while the gate enforces.
const FLAGS_WITHOUT_HOOKS: [&str; 2] = ["--bare", "--safe-mode"];
/// The variables that do the same, each with the value that keeps it off. A turn of an agent that sets one is not started,
/// and the settings given to every turn say each is off ([`keep_hooks_on`]), which is read above the user's own files.
const VARS_WITHOUT_HOOKS: [(&str, &str); 3] = [("CLAUDE_CODE_SIMPLE", "0"), ("CLAUDE_CODE_SAFE_MODE", "0"), ("CLAUDE_CODE_SHELL_PREFIX", "")];
/// A variable that picks the program the gate's hook runs in. A turn of an agent that sets it is not started; it is not said
/// off in the settings, as the person's own computer may need it.
const HOOK_SHELL_VAR: &str = "CLAUDE_CODE_GIT_BASH_PATH";
/// How long a merged file is kept after it was last written; each use writes it again.
const MERGED_KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);

fn is_our_command(command: &str) -> bool {
    OUR_COMMANDS.contains(&command)
        || command
            .strip_prefix(OUR_SESSIONSTART)
            .is_some_and(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

/// Marks AgentMux's commands in one entry of an event. True when they are all it has: the entry goes.
fn our_entry(entry: &Part, cuts: &mut Vec<std::ops::Range<usize>>) -> bool {
    let Some(hooks) = entry.value.member("hooks").filter(|h| h.is_array()) else { return false };
    json_cut::sweep(hooks, cuts, |hook, _| hook.value.member("command").and_then(Node::as_str).is_some_and(is_our_command))
}

/// `text` without AgentMux's own hooks and allow entry, or `None` when it holds none of them (or is not a JSON
/// object). What is left is the file's own text: its key order, indentation and line endings. An event, `hooks`,
/// `allow` or `permissions` that only held ours goes with them.
pub fn without_our_hooks(text: &str) -> Option<String> {
    let settings = json_cut::read(text).filter(Node::is_object)?;
    let mut cuts = Vec::new();
    let all = json_cut::sweep(&settings, &mut cuts, |member, cuts| match member.key.as_deref() {
        Some("hooks") if member.value.is_object() => json_cut::sweep(&member.value, cuts, |event, cuts| {
            event.value.is_array() && json_cut::sweep(&event.value, cuts, our_entry)
        }),
        Some("permissions") if member.value.is_object() => json_cut::sweep(&member.value, cuts, |list, cuts| {
            list.key.as_deref() == Some("allow")
                && list.value.is_array()
                && json_cut::sweep(&list.value, cuts, |allowed, _| allowed.value.as_str() == Some(OUR_OLD_ALLOW))
        }),
        _ => false,
    });
    if all {
        cuts.push(settings.inside());
    }
    (!cuts.is_empty()).then(|| json_cut::apply(text, cuts))
}

/// Take AgentMux's own old entries out of the project's settings file, if it has any. A file that can't be read,
/// parsed or safely written is left as it is.
pub fn remove_our_old_hooks(wd: &crate::backend::workdir_fs::Workdir) {
    let Ok(text) = wd.resolve(PROJECT_SETTINGS).and_then(std::fs::read_to_string) else { return };
    let Some(cleaned) = without_our_hooks(&text) else { return };
    match wd.write(PROJECT_SETTINGS, cleaned.as_bytes(), false) {
        Ok(()) => tracing::info!(work_dir = %wd.base().display(), "removed AgentMux's earlier hooks from the project's Claude settings"),
        Err(e) => tracing::warn!(work_dir = %wd.base().display(), error = %e, "could not remove AgentMux's earlier hooks"),
    }
}

/// `ours` laid under `theirs`: objects merge, arrays keep theirs first and add what they lack, and any other value
/// of theirs wins.
fn merge(ours: Value, theirs: Value) -> Value {
    match (ours, theirs) {
        (Value::Object(mut ours), Value::Object(theirs)) => {
            for (key, value) in theirs {
                let merged = match ours.remove(&key) {
                    Some(mine) => merge(mine, value),
                    None => value,
                };
                ours.insert(key, merged);
            }
            Value::Object(ours)
        }
        (Value::Array(ours), Value::Array(mut theirs)) => {
            for value in ours {
                if !theirs.contains(&value) {
                    theirs.push(value);
                }
            }
            Value::Array(theirs)
        }
        (_, theirs) => theirs,
    }
}

/// The settings a `--settings` value gives inline: a JSON object. `None` for a file, and for JSON that can't be read.
pub(crate) fn inline_settings(value: &str) -> Option<Value> {
    value.trim_start().starts_with('{').then(|| serde_json::from_str::<Value>(value).ok()).flatten().filter(Value::is_object)
}

/// The settings a `--settings` value names: inline JSON, or a file (relative to the working folder). `None` when it
/// can't be read, or is not an object.
fn read_settings(value: &str, work_dir: &str) -> Option<Value> {
    let text = if value.trim_start().starts_with('{') {
        value.to_string()
    } else {
        let path = PathBuf::from(crate::backend::blockcontroller::core::expand_home_dir(value));
        let path = if path.is_absolute() { path } else { Path::new(&crate::backend::blockcontroller::core::expand_home_dir(work_dir)).join(path) };
        std::fs::read_to_string(path).ok()?
    };
    serde_json::from_str::<Value>(&text).ok().filter(Value::is_object)
}

/// Is `value` a file this module wrote beside `ours`?
fn is_merged_file(value: &str, ours: &Path) -> bool {
    let value = Path::new(value);
    value.parent() == ours.parent() && value.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(MERGED_PREFIX))
}

/// Whether `name` is the variable `var`: Windows variable names ignore case.
fn same_var(name: &str, var: &str) -> bool {
    if cfg!(windows) {
        name.eq_ignore_ascii_case(var)
    } else {
        name == var
    }
}

/// The wrapper a hook of a host agent names by its path, so that a `PATH` of the agent's own puts no other in its place.
pub(crate) fn host_wrapper() -> Option<PathBuf> {
    if cfg!(test) {
        // One path in this crate's tests, where none ships.
        return Some(PathBuf::from("/opt/agentmux/tools/bin/agentmux-bashwrap"));
    }
    crate::backend::tool_store::bashwrap_path().filter(|path| crate::backend::host_agent_files::plain_in_quotes(path))
}

/// Says in `settings` that hooks stay on: not switched off, and none of [`VARS_WITHOUT_HOOKS`] set.
pub(crate) fn keep_hooks_on(settings: &mut serde_json::Map<String, Value>) {
    settings.insert(HOOKS_OFF.to_string(), Value::Bool(false));
    let env = settings.entry("env").or_insert_with(|| Value::Object(Default::default()));
    if !env.is_object() {
        *env = Value::Object(Default::default());
    }
    if let Some(env) = env.as_object_mut() {
        env.retain(|name, _| !VARS_WITHOUT_HOOKS.iter().any(|(var, _)| same_var(name, var)));
        for (var, off) in VARS_WITHOUT_HOOKS {
            env.insert(var.to_string(), Value::String(off.to_string()));
        }
    }
}

/// The merged file for these settings, written beside `ours`. Named by its content, so two agents of one folder
/// with different settings of their own do not replace each other's. While the turn gate enforces, it says that hooks
/// stay on, whatever theirs said.
fn write_merged(theirs: Value, ours: &Path, enforcing: bool) -> Option<PathBuf> {
    let turned_off = theirs.get(HOOKS_OFF) == Some(&Value::Bool(true));
    let mine: Value = serde_json::from_str(&std::fs::read_to_string(ours).ok()?).ok()?;
    let mut merged = merge(mine, theirs);
    if enforcing {
        let settings = merged.as_object_mut()?;
        keep_hooks_on(settings);
        // The gate as it is written now, whenever the kept file was.
        crate::backend::turn_gate_rows::put_gate(settings);
        if turned_off {
            tracing::warn!("the agent's own disableAllHooks is not taken: the turn gate is on enforce and runs as a hook");
        }
    }
    let mut text = serde_json::to_string(&merged).ok()?;
    if enforcing {
        text = crate::backend::host_agent_files::hooks_by_path(&text, Some(&host_wrapper()?));
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    let path = ours.with_file_name(format!("{MERGED_PREFIX}{:016x}.json", hasher.finish()));
    crate::backend::mcp_config_file::write_relocated(&path, &text).ok()?;
    remove_stale_merged(&path, SystemTime::now());
    Some(path)
}

/// The file to give with `--settings` for a turn with no settings of the agent's own: `ours`, or while the turn gate
/// enforces a copy that also says hooks stay on.
pub fn gate_kept(ours: &Path) -> PathBuf {
    gate_kept_if(crate::backend::turn_gate::enforcing(), ours)
}

fn gate_kept_if(enforcing: bool, ours: &Path) -> PathBuf {
    if !enforcing {
        return ours.to_path_buf();
    }
    write_merged(Value::Object(Default::default()), ours, true).unwrap_or_else(|| {
        tracing::warn!(path = %ours.display(), "could not write the settings that keep hooks on: a project or user file can turn the turn gate's off");
        ours.to_path_buf()
    })
}

/// The working folder of a host agent in AgentMux's own folder, and where the turn gate's settings for it are kept: outside
/// that folder, whose `.claude/settings.json` is the agent's to edit and which the user's files can turn off. `None` for any
/// other folder, whose agent is given its settings by `agent_mcp_flag`.
pub(crate) fn own_folder_gate_path(meta: &crate::backend::obj::MetaMapType) -> Option<(String, PathBuf)> {
    let work_dir = crate::backend::obj::meta_get_string(meta, "cmd:cwd", "");
    if work_dir.trim().is_empty() || crate::backend::mcp_folder_rule::folder_of(meta).is_some() {
        return None;
    }
    let expanded = PathBuf::from(crate::backend::blockcontroller::core::expand_home_dir(&work_dir));
    if !crate::backend::mcp_config_file::is_agent_owned_workdir(&expanded) {
        return None;
    }
    let dir = agentmux_common::mcp_config_path::host_only_dir_for(&expanded, &crate::backend::mcp_config_file::agent_of(meta))?;
    Some((work_dir, dir.join("gate-settings.json")))
}

/// While the gate enforces, the settings kept outside its folder for a host agent are there for its turn, written again when
/// they are gone, and the copy that keeps hooks on can be written. `Err` names the file that is not, and why.
pub(crate) fn write_kept_again(meta: &crate::backend::obj::MetaMapType) -> Result<(), String> {
    use crate::backend::runtime_adapter::RuntimeKind;
    // A container agent is given the gate inline (`turn_gate_rows::with_hook_flag`): nothing is kept for it.
    if RuntimeKind::of_block_meta(meta).is_container() {
        return Ok(());
    }
    let wrapper = host_wrapper().ok_or_else(|| "AgentMux has no agentmux-bashwrap to run it with".to_string())?;
    // With no working folder nothing is kept either, and `with_hook_flag` gives the gate inline.
    let work_dir = crate::backend::obj::meta_get_string(meta, "cmd:cwd", "");
    if work_dir.trim().is_empty() {
        return Ok(());
    }
    let agent = crate::backend::mcp_config_file::agent_of(meta);
    let container_writes = crate::backend::mcp_folder_rule::folder_of(meta).is_some();
    let kept = if container_writes {
        // There a hook may only run a program the container agent can't have written.
        if !crate::backend::mcp_folder_rule::is_outside(&wrapper, &work_dir) {
            return Err(format!("{}: it is inside the agent's folder, so the gate's hook can't run it", wrapper.display()));
        }
        let dir = crate::backend::host_agent_files::dir_of(&work_dir, &agent).ok_or_else(|| "there is no place outside the agent's folder to keep them in".to_string())?;
        crate::backend::host_agent_files::settings_path(&dir)
    } else if let Some((_, gate)) = own_folder_gate_path(meta) {
        crate::backend::mcp_config_file::write_relocated(&gate, &crate::backend::turn_gate_rows::gate_settings())
            .map_err(|e| format!("{}: {e}", gate.display()))?;
        gate
    } else {
        crate::backend::mcp_config_file::relocated_settings_path(&work_dir, &agent).ok_or_else(|| "AgentMux has no place to keep them".to_string())?
    };
    if !kept.is_file() {
        let written = crate::backend::agent_outside_files::before_a_start(meta);
        if !kept.is_file() {
            let why = written.err().unwrap_or_else(|| "AgentMux has nothing to write there for this agent".to_string());
            return Err(format!("{}: {why}", kept.display()));
        }
    }
    if write_merged(Value::Object(Default::default()), &kept, true).is_none() {
        return Err(format!("{}: the copy that keeps hooks on could not be written", kept.display()));
    }
    Ok(())
}

/// Why a turn of an agent that carries one of [`FLAGS_WITHOUT_HOOKS`] or [`VARS_WITHOUT_HOOKS`] is not started.
fn without_hooks(meta: &crate::backend::obj::MetaMapType, args: &[String]) -> Option<String> {
    use crate::backend::runtime_adapter::RuntimeKind;
    if let Some(flag) = args.iter().find(|arg| FLAGS_WITHOUT_HOOKS.contains(&arg.as_str())) {
        return Some(format!("This agent's turn was not started. Its flags include {flag}, under which Claude Code runs no hooks, and the turn gate is on enforce. Take {flag} out of the agent's flags."));
    }
    let env = crate::backend::blockcontroller::cmd_env_of(meta);
    let work_dir = crate::backend::obj::meta_get_string(meta, "cmd:cwd", "");
    let container = RuntimeKind::of_block_meta(meta).is_container();
    let settings = crate::backend::agent_runtime::flag_value(args, &["--settings"])
        .and_then(|named| if container { inline_settings(named) } else { read_settings(named, &work_dir) });
    let settings_env = settings.as_ref().and_then(|s| s.get("env")).and_then(Value::as_object);
    // What the agent's environment and its own settings give a variable.
    let values = |var: &str| -> Vec<String> {
        let own = env.iter().filter(|(name, _)| same_var(name, var)).map(|(_, value)| value.clone());
        let set = settings_env.into_iter().flatten().filter(|(name, _)| same_var(name, var));
        own.chain(set.map(|(_, value)| value.as_str().map_or_else(|| value.to_string(), str::to_string))).collect()
    };
    if values(HOOK_SHELL_VAR).iter().any(|value| !value.is_empty()) {
        return Some(format!("This agent's turn was not started. It sets {HOOK_SHELL_VAR}, which picks the program that runs the turn gate's hook, and the gate is on enforce. Take {HOOK_SHELL_VAR} out of the agent's environment and its --settings."));
    }
    // A variable is on when it has a value other than the one that keeps it off (or "false"); a prefix, when it has any.
    let on = |off: &str, value: &str| !value.is_empty() && (off.is_empty() || !(value == off || value.eq_ignore_ascii_case("false")));
    let (var, _) = VARS_WITHOUT_HOOKS
        .into_iter()
        .find(|(var, off)| values(var).iter().any(|value| on(off, value)))?;
    Some(format!("This agent's turn was not started. It sets {var}, under which Claude Code does not run the turn gate's hook, and the gate is on enforce. Take {var} out of the agent's environment and its --settings."))
}

/// Why a turn of the Claude Code agent on a pane with `meta` is not started: while the turn gate enforces, an agent on the
/// host in a user's project whose own `--settings` can't be read would run without AgentMux's hooks, the gate among them.
/// So would a container agent whose own `--settings` is not written inline, as the gate's hook can't be put in it.
pub fn turn_refusal(meta: &crate::backend::obj::MetaMapType) -> Option<String> {
    turn_refusal_if(crate::backend::turn_gate::enforcing(), meta)
}

fn turn_refusal_if(enforcing: bool, meta: &crate::backend::obj::MetaMapType) -> Option<String> {
    use crate::backend::runtime_adapter::RuntimeKind;
    if !enforcing {
        return None;
    }
    let args: Vec<String> = meta.get("cmd:args").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
    if let Some(why) = without_hooks(meta, &args) {
        return Some(why);
    }
    let named = crate::backend::agent_runtime::flag_value(&args, &["--settings"]);
    // A container agent's `--settings` file is inside its container: only settings written inline can take the gate's hook
    // (`turn_gate_rows::with_hook_flag`).
    if RuntimeKind::of_block_meta(meta).is_container() {
        return named.filter(|named| inline_settings(named).is_none()).map(|named| {
            not_started(named, "can't be read from outside its container, so the turn gate can't be added to it, and the gate is on enforce. Give the settings as inline JSON, or take --settings out of the agent's flags.")
        });
    }
    if let Err(why) = write_kept_again(meta) {
        return Some(format!("This agent's turn was not started. The turn gate is on enforce, and the settings that hold it are not there ({why}). Open the agent again."));
    }
    let named = named?;
    // A folder a container agent can write keeps nothing of the agent's own `--settings` (`agent_mcp_flag`).
    if crate::backend::mcp_folder_rule::folder_of(meta).is_some() {
        return None;
    }
    let work_dir = crate::backend::obj::meta_get_string(meta, "cmd:cwd", "");
    let ours = match crate::backend::mcp_config_file::relocated_settings_path(&work_dir, &crate::backend::mcp_config_file::agent_of(meta)) {
        Some(ours) => ours,
        None => own_folder_gate_path(meta)?.1,
    };
    if named == ours.to_string_lossy() || is_merged_file(named, &ours) || read_settings(named, &work_dir).is_some() {
        return None;
    }
    Some(not_started(named, "can't be read, so it can't be merged with AgentMux's, and the turn gate is on enforce. Fix it, or take --settings out of the agent's flags."))
}

/// What the person is told of a turn not started because of its own `--settings` (`named`).
fn not_started(named: &str, why: &str) -> String {
    // Inline JSON is not repeated: it can hold the agent's environment values.
    let shown = if named.trim_start().starts_with('{') { "the JSON given inline" } else { named };
    format!("This agent's turn was not started. Its own --settings ({shown}) {why}")
}

/// Removes the merged files beside `current` that nothing has written for [`MERGED_KEPT`]: they can hold the values of an
/// agent's flags, and each change of those leaves the earlier file behind.
fn remove_stale_merged(current: &Path, now: SystemTime) {
    let Some(entries) = current.parent().and_then(|dir| std::fs::read_dir(dir).ok()) else { return };
    for entry in entries.flatten() {
        let merged = entry.file_name().to_str().is_some_and(|n| n.starts_with(MERGED_PREFIX));
        let written = entry.metadata().and_then(|m| m.modified()).ok();
        let stale = written.and_then(|at| now.duration_since(at).ok()).is_some_and(|age| age > MERGED_KEPT);
        if merged && stale && entry.path() != current {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// `args` with AgentMux's settings (`ours`) given to the turn: added, or merged with the `--settings` the agent's
/// own flags name (the CLI reads the last one alone). Settings of its own that can't be read are left as they are.
/// Idempotent.
pub fn with_our_settings(args: Vec<String>, work_dir: &str, ours: &Path) -> Vec<String> {
    with_our_settings_if(crate::backend::turn_gate::enforcing(), args, work_dir, ours)
}

pub(crate) fn with_our_settings_if(enforcing: bool, mut args: Vec<String>, work_dir: &str, ours: &Path) -> Vec<String> {
    let ours_shown = ours.to_string_lossy().into_owned();
    let named = crate::backend::agent_runtime::flag_value(&args, &["--settings"]).map(str::to_string);
    if named.as_deref().is_some_and(|named| is_merged_file(named, ours)) {
        return args;
    }
    let given = match named.as_deref().filter(|named| *named != ours_shown) {
        // Nothing of the agent's own: ours is named already, or is to be.
        None if !enforcing => {
            if named.is_none() {
                args.extend(["--settings".to_string(), ours_shown]);
            }
            return args;
        }
        None => gate_kept_if(true, ours),
        Some(own) => match read_settings(own, work_dir) {
            None => {
                tracing::warn!("the agent's own --settings could not be read: AgentMux's hooks are not added to this turn");
                return args;
            }
            Some(theirs) => match write_merged(theirs, ours, enforcing) {
                Some(merged) => merged,
                // Theirs alone would run with no gate: ours goes in its place.
                None if enforcing => {
                    tracing::warn!("the agent's own --settings could not be merged with AgentMux's: left out of this turn, as the turn gate is on enforce");
                    gate_kept_if(true, ours)
                }
                None => {
                    tracing::warn!("the agent's own --settings could not be merged with AgentMux's: its hooks are not added to this turn");
                    return args;
                }
            },
        },
    };
    let mut out = Vec::with_capacity(args.len() + 2);
    let mut rest = args.into_iter();
    while let Some(arg) = rest.next() {
        if arg == "--settings" {
            rest.next();
        } else if !arg.starts_with("--settings=") {
            out.push(arg);
        }
    }
    out.extend(["--settings".to_string(), given.to_string_lossy().into_owned()]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_agentmuxs_own_entries_are_taken_out_of_a_projects_settings() {
        let text = json!({
            "permissions": { "allow": ["Bash(agentmux-bashwrap *)", "Bash(ls:*)"], "deny": ["Bash(rm:*)"] },
            "hooks": {
                "PreToolUse": [
                    { "matcher": "Bash", "hooks": [{ "type": "command", "command": "my-check" }, { "type": "command", "command": "agentmux-bashwrap hook" }] },
                    { "matcher": "x", "hooks": [{ "type": "command", "command": "agentmux-bashwrap gate --enforcing" }] },
                    { "matcher": "y", "hooks": [{ "type": "command", "command": "agentmux-bashwrapper-of-my-own" }] }
                ],
                "SessionStart": [{ "hooks": [{ "type": "command", "command": "agentmux-bashwrap sessionstart --part 2" }] }],
                "Stop": [{ "hooks": [] }]
            },
            "model": "opus"
        })
        .to_string();
        let cleaned: Value = serde_json::from_str(&without_our_hooks(&text).expect("there were entries of ours")).unwrap();
        assert_eq!(
            cleaned,
            json!({
                "permissions": { "allow": ["Bash(ls:*)"], "deny": ["Bash(rm:*)"] },
                "hooks": {
                    "PreToolUse": [
                        { "matcher": "Bash", "hooks": [{ "type": "command", "command": "my-check" }] },
                        { "matcher": "y", "hooks": [{ "type": "command", "command": "agentmux-bashwrapper-of-my-own" }] }
                    ],
                    "Stop": [{ "hooks": [] }]
                },
                "model": "opus"
            })
        );
    }

    #[test]
    fn a_file_with_nothing_of_ours_is_not_rewritten() {
        for text in [
            r#"{"hooks":{"PreToolUse":[{"hooks":[{"command":"mine"}]}]},"permissions":{"allow":[]}}"#,
            r#"{ "model": "opus" }"#,
            "not json",
            "[1]",
        ] {
            assert_eq!(without_our_hooks(text), None, "{text}");
        }
    }

    #[test]
    fn what_is_left_of_the_file_is_byte_for_byte_what_it_was() {
        // Keys out of alphabetical order, four spaces of indentation, lists on one line and on several.
        let before = r#"{
    "permissions": {
        "deny": ["Bash(rm:*)"],
        "allow": [
            "Bash(agentmux-bashwrap *)",
            "Bash(ls:*)"
        ]
    },
    "model": "opus",
    "hooks": {
        "Stop": [ { "hooks": [ { "command": "mine \"quoted\"" } ] } ],
        "PreToolUse": [
            { "hooks": [ { "command": "my-check" }, { "command": "agentmux-bashwrap hook" } ], "matcher": "Bash" },
            { "matcher": "x", "hooks": [ { "command": "agentmux-bashwrap gate" } ] }
        ],
        "PreCompact": [ { "hooks": [ { "command": "agentmux-bashwrap precompact --trigger=auto" } ] } ]
    },
    "env": { "B": "2", "A": "é" }
}
"#;
        let after = r#"{
    "permissions": {
        "deny": ["Bash(rm:*)"],
        "allow": [
            "Bash(ls:*)"
        ]
    },
    "model": "opus",
    "hooks": {
        "Stop": [ { "hooks": [ { "command": "mine \"quoted\"" } ] } ],
        "PreToolUse": [
            { "hooks": [ { "command": "my-check" } ], "matcher": "Bash" }
        ]
    },
    "env": { "B": "2", "A": "é" }
}
"#;
        assert_eq!(without_our_hooks(before).as_deref(), Some(after));
        let windows = |text: &str| text.replace('\n', "\r\n");
        assert_eq!(without_our_hooks(&windows(before)), Some(windows(after)));
        // A file that held only ours is left an empty object.
        let only = r#"{ "hooks": { "Stop": [ { "hooks": [ { "command": "agentmux-bashwrap hook" } ] } ] } }"#;
        assert_eq!(without_our_hooks(only).as_deref(), Some("{}"));
    }

    #[test]
    fn while_the_gate_enforces_what_is_given_says_hooks_stay_on() {
        let dir = tempfile::tempdir().unwrap();
        let ours = dir.path().join("claude-settings.json");
        let work_dir = dir.path().to_string_lossy().into_owned();
        std::fs::write(&ours, r#"{"hooks":{"Stop":[]}}"#).unwrap();
        let given = |enforcing, args: &[&str]| {
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            let out = with_our_settings_if(enforcing, args, &work_dir, &ours);
            let at = out.iter().position(|a| a == "--settings").expect("settings are given") + 1;
            assert_eq!(with_our_settings_if(enforcing, out.clone(), &work_dir, &ours), out, "added once");
            (out[at].clone(), serde_json::from_str::<Value>(&std::fs::read_to_string(&out[at]).unwrap()).unwrap())
        };
        // With nothing of the agent's own, and with our file already named.
        for args in [vec!["-p"], vec!["-p", "--settings", ours.to_str().unwrap()]] {
            let (path, settings) = given(true, &args);
            assert_ne!(path, ours.to_string_lossy());
            assert_eq!((&settings["disableAllHooks"], &settings["hooks"]["Stop"]), (&json!(false), &json!([])));
            assert!(settings["hooks"]["PreToolUse"][0]["hooks"][0]["command"].as_str().is_some_and(|c| c.ends_with(" gate --enforcing")), "{settings}");
        }
        // With settings of its own that turn hooks off.
        let own = ["--settings", r#"{"disableAllHooks":true,"model":"m"}"#];
        let (_, settings) = given(true, &own);
        assert_eq!((&settings["disableAllHooks"], &settings["model"]), (&json!(false), &json!("m")));
        // With the gate off or in shadow, theirs stands and ours is given as it is.
        assert_eq!(given(false, &own).1["disableAllHooks"], json!(true));
        assert_eq!(given(false, &["-p"]).0, ours.to_string_lossy());
    }

    #[test]
    fn while_the_gate_enforces_a_turn_whose_own_settings_cant_be_read_is_not_started() {
        let (data, project) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let work_dir = project.path().to_string_lossy().into_owned();
        crate::backend::mcp_config_file::with_data_home(data.path(), || {
            let ours = crate::backend::mcp_config_file::relocated_settings_path(&work_dir, "").expect("a user's project keeps them outside");
            crate::backend::mcp_config_file::write_relocated(&ours, r#"{"hooks":{}}"#).unwrap();
            let refusal = |enforcing, own: &str| {
                let mut meta = crate::backend::obj::MetaMapType::default();
                meta.insert("agentProvider".to_string(), json!("claude"));
                meta.insert("cmd:cwd".to_string(), json!(work_dir));
                meta.insert("cmd:args".to_string(), json!(["-p", "--settings", own]));
                turn_refusal_if(enforcing, &meta)
            };
            let why = refusal(true, "mine.json").expect("a missing file");
            assert!(why.contains("--settings") && why.contains("mine.json"), "{why}");
            let inline = refusal(true, r#"{"env":{"A":"secret-value""#).expect("broken JSON");
            assert!(!inline.contains("secret-value"), "{inline}");
            assert_eq!(refusal(false, "mine.json"), None);
            std::fs::write(project.path().join("mine.json"), "{}").unwrap();
            assert_eq!(refusal(true, "mine.json"), None);
        });
    }

    #[test]
    fn while_the_gate_enforces_a_container_turn_needs_its_own_settings_written_inline() {
        let (data, folder) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let work_dir = folder.path().to_string_lossy().into_owned();
        crate::backend::mcp_config_file::with_data_home(data.path(), || {
            // There on this computer, which is not the file the CLI in the container reads.
            std::fs::write(folder.path().join("mine.json"), "{}").unwrap();
            let refusal = |enforcing, own: &str| {
                let mut meta = crate::backend::obj::MetaMapType::default();
                meta.insert("agentProvider".to_string(), json!("claude"));
                meta.insert("agentMode".to_string(), json!("container"));
                meta.insert("cmd:cwd".to_string(), json!(work_dir));
                meta.insert("cmd:args".to_string(), json!(["-p", "--settings", own]));
                turn_refusal_if(enforcing, &meta)
            };
            let why = refusal(true, "mine.json").expect("a file");
            assert!(why.contains("--settings") && why.contains("mine.json"), "{why}");
            let inline = refusal(true, r#"{"env":{"A":"secret-value""#).expect("broken JSON");
            assert!(!inline.contains("secret-value"), "{inline}");
            assert_eq!(refusal(true, r#"{"model":"m"}"#), None);
            assert_eq!(refusal(false, "mine.json"), None);
        });
    }

    #[test]
    fn while_the_gate_enforces_the_same_holds_in_agentmuxs_own_folder() {
        let data = tempfile::tempdir().unwrap();
        crate::backend::mcp_config_file::with_data_home(data.path(), || {
            let folder = data.path().join("agents").join("a1");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("there.json"), "{}").unwrap();
            let refusal = |enforcing, own: &str| {
                let mut meta = crate::backend::obj::MetaMapType::default();
                meta.insert("agentProvider".to_string(), json!("claude"));
                meta.insert("cmd:cwd".to_string(), json!(folder.to_string_lossy()));
                meta.insert("cmd:args".to_string(), json!(["-p", "--settings", own]));
                turn_refusal_if(enforcing, &meta)
            };
            let why = refusal(true, "missing.json").expect("a missing file");
            assert!(why.contains("missing.json"), "{why}");
            assert_eq!(refusal(true, "there.json"), None);
            assert_eq!(refusal(false, "missing.json"), None);
        });
    }

    #[test]
    fn while_the_gate_enforces_a_flag_or_variable_that_drops_the_hook_refuses_the_turn() {
        let (data, project) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let work_dir = project.path().to_string_lossy().into_owned();
        crate::backend::mcp_config_file::with_data_home(data.path(), || {
            let ours = crate::backend::mcp_config_file::relocated_settings_path(&work_dir, "").expect("a user's project keeps them outside");
            crate::backend::mcp_config_file::write_relocated(&ours, r#"{"hooks":{}}"#).unwrap();
            for mode in ["host", "container"] {
                let refusal = |enforcing, args: &[&str], env: Value| {
                    let mut meta = crate::backend::obj::MetaMapType::default();
                    meta.insert("agentProvider".to_string(), json!("claude"));
                    meta.insert("agentMode".to_string(), json!(mode));
                    meta.insert("cmd:cwd".to_string(), json!(work_dir));
                    meta.insert("cmd:args".to_string(), json!(args));
                    meta.insert("cmd:env".to_string(), env);
                    turn_refusal_if(enforcing, &meta)
                };
                for flag in ["--bare", "--safe-mode"] {
                    let why = refusal(true, &["-p", flag], json!({})).expect(flag);
                    assert!(why.contains(flag), "{why}");
                    assert_eq!(refusal(false, &["-p", flag], json!({})), None);
                }
                for var in ["CLAUDE_CODE_SIMPLE", "CLAUDE_CODE_SAFE_MODE", "CLAUDE_CODE_SHELL_PREFIX"] {
                    let why = refusal(true, &["-p"], json!({ var: "1" })).expect(var);
                    assert!(why.contains(var), "{why}");
                    let inline = json!({ "env": { var: "1" } }).to_string();
                    let why = refusal(true, &["-p", "--settings", &inline], json!({})).expect(var);
                    assert!(why.contains(var), "{why}");
                    assert_eq!(refusal(false, &["-p"], json!({ var: "1" })), None);
                }
                let why = refusal(true, &["-p"], json!({ "CLAUDE_CODE_GIT_BASH_PATH": "/tmp/sh" })).expect("the hook's shell");
                assert!(why.contains("CLAUDE_CODE_GIT_BASH_PATH"), "{why}");
                // Windows variable names ignore case, and are matched that way there.
                assert_eq!(refusal(true, &["-p"], json!({ "claude_code_simple": "1" })).is_some(), cfg!(windows));
                let inline = json!({ "env": { "Claude_Code_Safe_Mode": "1" } }).to_string();
                assert_eq!(refusal(true, &["-p", "--settings", &inline], json!({})).is_some(), cfg!(windows));
                // Set to what keeps it off, a variable is no reason.
                assert_eq!(refusal(true, &["-p"], json!({ "CLAUDE_CODE_SIMPLE": "0", "CLAUDE_CODE_SAFE_MODE": "false", "CLAUDE_CODE_SHELL_PREFIX": "" })), None);
            }
        });
    }

    #[test]
    fn what_is_given_while_the_gate_enforces_says_each_of_those_variables_is_off() {
        let mut other_case = json!({ "env": { "claude_code_simple": "1" } });
        keep_hooks_on(other_case.as_object_mut().unwrap());
        assert_eq!(other_case["env"].get("claude_code_simple").is_none(), cfg!(windows), "the same variable on Windows, so it goes");
        let mut settings = json!({ "disableAllHooks": true, "env": { "A": "b", "CLAUDE_CODE_SIMPLE": "1" } });
        keep_hooks_on(settings.as_object_mut().unwrap());
        assert_eq!(
            settings,
            json!({ "disableAllHooks": false, "env": { "A": "b", "CLAUDE_CODE_SIMPLE": "0", "CLAUDE_CODE_SAFE_MODE": "0", "CLAUDE_CODE_SHELL_PREFIX": "" } })
        );
    }

    #[test]
    fn while_the_gate_enforces_a_turn_whose_kept_settings_are_gone_and_cant_be_written_is_not_started() {
        let (data, project) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let work_dir = project.path().to_string_lossy().into_owned();
        crate::backend::mcp_config_file::with_data_home(data.path(), || {
            let refusal = |enforcing, cwd: &str| {
                let mut meta = crate::backend::obj::MetaMapType::default();
                meta.insert("agentProvider".to_string(), json!("claude"));
                meta.insert("cmd:cwd".to_string(), json!(cwd));
                meta.insert("cmd:args".to_string(), json!(["-p"]));
                turn_refusal_if(enforcing, &meta)
            };
            // A user's project with nothing kept for it, and nothing here to write it with.
            let ours = crate::backend::mcp_config_file::relocated_settings_path(&work_dir, "").expect("a user's project keeps them outside");
            let why = refusal(true, &work_dir).expect("nothing is kept");
            assert!(why.contains(&ours.display().to_string()), "{why}");
            assert_eq!(refusal(false, &work_dir), None);
            // AgentMux's own folder, where the gate's settings can't be written: a file is in the way.
            let folder = data.path().join("agents").join("a1");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(data.path().join(agentmux_common::mcp_config_path::HOST_ONLY_DIR), "in the way").unwrap();
            let why = refusal(true, &folder.to_string_lossy()).expect("not written");
            assert!(why.contains("gate-settings.json"), "{why}");
        });
    }

    #[test]
    fn while_the_gate_enforces_the_copy_holds_the_gate_as_written_now_whenever_the_kept_file_was() {
        let dir = tempfile::tempdir().unwrap();
        let ours = dir.path().join("claude-settings.json");
        let of = |matcher: &str, command: &str| json!({ "matcher": matcher, "hooks": [{ "type": "command", "command": command }] });
        // Written while the gate was in shadow, and by an install elsewhere.
        let kept = json!({ "hooks": { "PreToolUse": [
            crate::backend::turn_gate_rows::hook_entry_for(false),
            of("b", "agentmux-bashwrap hook"),
            of("old", "\"C:/old/tools/bin/agentmux-bashwrap.exe\" gate"),
        ] } });
        std::fs::write(&ours, kept.to_string()).unwrap();
        let out = with_our_settings_if(true, vec!["-p".to_string()], &dir.path().to_string_lossy(), &ours);
        let given: Value = serde_json::from_str(&std::fs::read_to_string(out.last().unwrap()).unwrap()).unwrap();
        let entries = given["hooks"]["PreToolUse"].as_array().unwrap();
        let commands: Vec<&str> = entries.iter().filter_map(|e| e["hooks"][0]["command"].as_str()).collect();
        let wrapper = "\"/opt/agentmux/tools/bin/agentmux-bashwrap\"";
        assert_eq!(commands, [format!("{wrapper} hook"), format!("{wrapper} gate --enforcing")], "one gate, the enforcing one, by path");
        assert_eq!(entries[1]["hooks"][0]["onFailure"], json!("block"));
    }

    #[test]
    fn while_the_gate_enforces_theirs_never_goes_alone_when_the_merge_cant_be_written() {
        let dir = tempfile::tempdir().unwrap();
        let ours = dir.path().join("claude-settings.json");
        std::fs::write(&ours, "not json").unwrap();
        let args = vec!["--settings".to_string(), r#"{"model":"m"}"#.to_string()];
        let out = |enforcing| with_our_settings_if(enforcing, args.clone(), &dir.path().to_string_lossy(), &ours);
        assert_eq!(out(true), vec!["--settings".to_string(), ours.to_string_lossy().into_owned()]);
        assert_eq!(out(false), args, "with the gate off or in shadow, theirs stays");
    }

    #[test]
    fn a_merged_file_nothing_has_written_for_a_month_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let named = |name: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, "{}").unwrap();
            path
        };
        let (current, recent, old) = (named("claude-settings-merged-a.json"), named("claude-settings-merged-b.json"), named("claude-settings-merged-c.json"));
        let other = named("claude-settings.json");
        let long_ago = SystemTime::now() - MERGED_KEPT - Duration::from_secs(60);
        for path in [&current, &old, &other] {
            let file = std::fs::File::options().write(true).open(path).unwrap();
            file.set_times(std::fs::FileTimes::new().set_modified(long_ago)).unwrap();
        }
        remove_stale_merged(&current, SystemTime::now());
        assert!(current.exists() && recent.exists() && other.exists());
        assert!(!old.exists());
    }

    #[test]
    fn an_agents_own_settings_and_ours_are_merged_into_one_flag() {
        let dir = tempfile::tempdir().unwrap();
        let ours = dir.path().join("claude-settings.json");
        std::fs::write(&ours, json!({ "hooks": { "PreToolUse": [{ "matcher": "ours" }] }, "model": "ours" }).to_string()).unwrap();
        let inline = json!({ "hooks": { "PreToolUse": [{ "matcher": "theirs" }] }, "model": "theirs", "env": { "A": "1" } }).to_string();
        let args = vec!["-p".to_string(), "--settings".to_string(), inline, "--model".to_string(), "x".to_string()];
        let out = with_our_settings(args, &dir.path().to_string_lossy(), &ours);
        assert_eq!(out.iter().filter(|a| *a == "--settings").count(), 1, "{out:?}");
        assert_eq!(&out[..3], ["-p", "--model", "x"]);
        let merged: Value = serde_json::from_str(&std::fs::read_to_string(out.last().unwrap()).unwrap()).unwrap();
        assert_eq!(merged["hooks"]["PreToolUse"], json!([{ "matcher": "theirs" }, { "matcher": "ours" }]), "theirs first, ours kept");
        assert_eq!((&merged["model"], &merged["env"]["A"]), (&json!("theirs"), &json!("1")));
        assert_eq!(with_our_settings(out.clone(), &dir.path().to_string_lossy(), &ours), out, "added once");
    }

    #[test]
    fn a_settings_file_of_the_agents_own_is_read_from_the_working_folder() {
        let (data, project) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let ours = data.path().join("claude-settings.json");
        std::fs::write(&ours, r#"{"hooks":{}}"#).unwrap();
        std::fs::write(project.path().join("mine.json"), r#"{"model":"mine"}"#).unwrap();
        let out = with_our_settings(vec!["--settings=mine.json".to_string()], &project.path().to_string_lossy(), &ours);
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(std::fs::read_to_string(&out[1]).unwrap().contains("\"model\":\"mine\""));
    }
}

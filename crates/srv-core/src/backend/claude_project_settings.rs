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
//! files and the user's, so while the gate enforces, the settings given this way say `false` and carry the gate's hook
//! as written for enforcing, whatever the files they were made from hold ([`gate_kept`], [`with_our_settings`]), and a
//! turn of an agent whose own `--settings` can't be merged is not started ([`turn_refusal`]). Where AgentMux names no
//! settings of its own, the agent's own get the hook in `claude_own_settings`.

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

/// The settings a `--settings` value names: inline JSON, or a file (relative to the working folder). `None` when it
/// can't be read, or is not an object.
pub(crate) fn read_settings(value: &str, work_dir: &str) -> Option<Value> {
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

/// Is `command` the gate's hook: the wrapper, by name or by path, asked to `gate`?
fn is_gate_command(command: &str) -> bool {
    let command = command.strip_suffix(" --enforcing").unwrap_or(command);
    command.strip_suffix(" gate").is_some_and(|program| {
        let program = program.trim_matches('"');
        matches!(program.rsplit('/').next(), Some("agentmux-bashwrap" | "agentmux-bashwrap.exe"))
    })
}

/// Under enforce the agent's own `hooks` add to AgentMux's and never stand in their place.
pub(crate) fn only_adding(theirs: &mut Value) {
    let Some(theirs) = theirs.as_object_mut() else { return };
    match theirs.get_mut("hooks") {
        Some(Value::Object(events)) => events.retain(|_, list| list.is_array()),
        Some(_) => {
            theirs.remove("hooks");
        }
        None => {}
    }
}

/// `settings` as given while the turn gate enforces: hooks on, and `gate` in place of any other entry of the gate's hook.
/// What they were made from may have been written before the mode changed, or edited since.
pub(crate) fn keep_gate(settings: &mut Value, gate: &[Value]) -> Option<()> {
    let settings = settings.as_object_mut()?;
    settings.insert(HOOKS_OFF.to_string(), Value::Bool(false));
    let hooks = settings.entry("hooks").or_insert_with(|| serde_json::json!({}));
    if !hooks.is_object() {
        *hooks = serde_json::json!({});
    }
    let before_tools = hooks.as_object_mut()?.entry("PreToolUse").or_insert_with(|| serde_json::json!([]));
    if !before_tools.is_array() {
        *before_tools = serde_json::json!([]);
    }
    let entries = before_tools.as_array_mut()?;
    entries.retain_mut(|entry| {
        let Some(list) = entry.get_mut("hooks").and_then(Value::as_array_mut) else { return true };
        let had = list.len();
        list.retain(|hook| !hook.get("command").and_then(Value::as_str).is_some_and(is_gate_command));
        had == list.len() || !list.is_empty()
    });
    entries.extend_from_slice(gate);
    Some(())
}

/// The gate's entry for a folder a container agent can write: the wrapper by path, or no entry where none ships outside
/// the folder (`host_agent_files::settings_with_hooks_by_path`).
fn gate_by_path(work_dir: &str) -> Vec<Value> {
    let bare = serde_json::json!({ "hooks": { "PreToolUse": [crate::backend::turn_gate_rows::hook_entry_for(true)] } });
    let text = crate::backend::host_agent_files::settings_with_hooks_by_path(&bare.to_string(), work_dir);
    serde_json::from_str::<Value>(&text).ok().and_then(|given| given["hooks"]["PreToolUse"].as_array().cloned()).unwrap_or_default()
}

/// The merged file for these settings, written beside `ours`. Named by its content, so two agents of one folder
/// with different settings of their own do not replace each other's. `gate` is given while the turn gate enforces:
/// the file then carries those entries and says that hooks stay on, whatever `ours` or theirs hold.
fn write_merged(theirs: Value, ours: &Path, gate: Option<&[Value]>) -> Option<PathBuf> {
    let turned_off = theirs.get(HOOKS_OFF) == Some(&Value::Bool(true));
    let mine = std::fs::read_to_string(ours).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let merged = match gate {
        None => merge(mine?, theirs),
        Some(gate) => {
            // The files can change after the turn's check: what the gate does not take is never written.
            let merged = merged_with_gate(mine, theirs, gate).filter(|given| crate::backend::claude_settings_check::first_unusable(given).is_none())?;
            if turned_off {
                tracing::warn!("the agent's own disableAllHooks is not taken: the turn gate is on enforce and runs as a hook");
            }
            merged
        }
    };
    write_named(ours.parent()?, &serde_json::to_string(&merged).ok()?)
}

/// `text` as a settings file of its own in `dir`, named by its content.
pub(crate) fn write_named(dir: &Path, text: &str) -> Option<PathBuf> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    let path = dir.join(format!("{MERGED_PREFIX}{:016x}.json", hasher.finish()));
    crate::backend::mcp_config_file::write_relocated(&path, text).ok()?;
    remove_stale_merged(&path, SystemTime::now());
    Some(path)
}

/// `args` with every `--settings` of theirs taken out and `given` named instead.
pub(crate) fn with_only(args: Vec<String>, given: String) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len() + 2);
    let mut rest = args.into_iter();
    while let Some(arg) = rest.next() {
        if arg == "--settings" {
            rest.next();
        } else if !arg.starts_with("--settings=") {
            out.push(arg);
        }
    }
    out.extend(["--settings".to_string(), given]);
    out
}

/// What to give with `--settings` for a turn in `work_dir`, a folder a container agent can write: `ours`, or while the
/// turn gate enforces a copy that carries the gate's hook and says hooks stay on.
pub fn gate_kept(ours: &Path, work_dir: &str) -> String {
    if !crate::backend::turn_gate::enforcing() {
        return ours.to_string_lossy().into_owned();
    }
    gate_kept_with(&gate_by_path(work_dir), ours)
}

/// The copy of `ours` with `gate`; where no copy can be written, the gate's settings alone, given inline.
fn gate_kept_with(gate: &[Value], ours: &Path) -> String {
    match write_merged(Value::Object(Default::default()), ours, Some(gate)) {
        Some(copy) => copy.to_string_lossy().into_owned(),
        None => {
            tracing::warn!(path = %ours.display(), "could not write the copy of the agent's settings: the turn is given the turn gate's hook alone");
            serde_json::json!({ "disableAllHooks": false, "hooks": { "PreToolUse": gate } }).to_string()
        }
    }
}

/// Why a turn of the Claude Code agent on a pane with `meta` is not started: while the turn gate enforces, a turn that
/// could not be given the gate's hook. That is an agent in a folder a container agent can write where no wrapper ships
/// outside the folder, and an agent whose own `--settings` can't be read, which would stand in place of AgentMux's.
pub fn turn_refusal(meta: &crate::backend::obj::MetaMapType) -> Option<String> {
    use crate::backend::host_agent_files::{dir_of, wrapper_for};
    let enforcing = crate::backend::turn_gate::enforcing();
    turn_refusal_if(enforcing, meta, &|folder| wrapper_for(folder).is_some(), &|folder, agent| dir_of(folder, agent).is_some())
        .or_else(|| settings_refusal(enforcing, meta))
}

/// Why a turn is not started for what the settings made from AgentMux's own file for it would hold
/// (`claude_settings_check`). An agent's own settings given without AgentMux's are checked where they are prepared
/// (`claude_own_settings`).
fn settings_refusal(enforcing: bool, meta: &crate::backend::obj::MetaMapType) -> Option<String> {
    use crate::backend::runtime_adapter::RuntimeKind;
    if !enforcing {
        return None;
    }
    let agent = crate::backend::mcp_config_file::agent_of(meta);
    if let Some(folder) = crate::backend::mcp_folder_rule::folder_of(meta) {
        let ours = crate::backend::host_agent_files::dir_of(&folder, &agent).map(|dir| crate::backend::host_agent_files::settings_path(&dir))?;
        return merged_refusal(&ours, None, &folder);
    }
    if RuntimeKind::of_block_meta(meta).is_container() {
        return None;
    }
    let work_dir = crate::backend::obj::meta_get_string(meta, "cmd:cwd", "");
    let ours = crate::backend::mcp_config_file::relocated_settings_path(&work_dir, &agent).filter(|p| p.is_file())?;
    let args: Vec<String> = meta.get("cmd:args").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
    merged_refusal(&ours, crate::backend::agent_runtime::flag_value(&args, &["--settings"]), &work_dir)
}

/// [`settings_refusal`] for AgentMux's file `ours` and the `--settings` value `named` merged with it: the key is told of
/// in what `ours` alone would give, else in what the two give together.
fn merged_refusal(ours: &Path, named: Option<&str>, work_dir: &str) -> Option<String> {
    use crate::backend::claude_settings_check::{first_unusable, refusal};
    let gate = [crate::backend::turn_gate_rows::hook_entry_for(true)];
    let mine = read_settings(&ours.to_string_lossy(), work_dir);
    let unusable = |theirs: Value| merged_with_gate(mine.clone(), theirs, &gate).as_ref().and_then(first_unusable);
    if let Some(key) = unusable(Value::Object(Default::default())) {
        return Some(refusal("the settings AgentMux keeps for this agent", &key));
    }
    let own = named.filter(|named| *named != ours.to_string_lossy() && !is_merged_file(named, ours))?;
    // Inline JSON is not repeated: it can hold the agent's environment values.
    let shown = if own.trim_start().starts_with('{') { "the agent's own --settings, given inline,".to_string() } else { format!("the agent's own --settings ({own})") };
    read_settings(own, work_dir).and_then(unusable).map(|key| refusal(&shown, &key))
}

/// What a turn is given while the gate enforces: AgentMux's settings (`mine`, when they read) under the agent's (`theirs`,
/// whose hooks only add), with `gate` in them.
fn merged_with_gate(mine: Option<Value>, mut theirs: Value, gate: &[Value]) -> Option<Value> {
    only_adding(&mut theirs);
    let mine = mine.filter(Value::is_object).unwrap_or_else(|| Value::Object(Default::default()));
    let mut merged = merge(mine, theirs);
    keep_gate(&mut merged, gate)?;
    Some(merged)
}

/// `ships_a_wrapper` and `has_a_place` answer for a folder a container agent can write: a wrapper to name by path, and a
/// folder of AgentMux's own for the agent's settings.
fn turn_refusal_if(enforcing: bool, meta: &crate::backend::obj::MetaMapType, ships_a_wrapper: &dyn Fn(&str) -> bool, has_a_place: &dyn Fn(&str, &str) -> bool) -> Option<String> {
    use crate::backend::runtime_adapter::RuntimeKind;
    if !enforcing {
        return None;
    }
    // Such a folder keeps nothing of the agent's own `--settings`, and its turn has the gate's hook only by path.
    if let Some(folder) = crate::backend::mcp_folder_rule::folder_of(meta) {
        if !has_a_place(&folder, &crate::backend::mcp_config_file::agent_of(meta)) {
            return Some(NO_PLACE_FOR_SETTINGS.to_string());
        }
        return (!ships_a_wrapper(&folder)).then(|| NO_GATE_PROGRAM.to_string());
    }
    let work_dir = crate::backend::obj::meta_get_string(meta, "cmd:cwd", "");
    let ours = crate::backend::mcp_config_file::relocated_settings_path(&work_dir, &crate::backend::mcp_config_file::agent_of(meta)).filter(|p| p.is_file());
    let Some(ours) = ours.filter(|_| !RuntimeKind::of_block_meta(meta).is_container()) else {
        return crate::backend::claude_own_settings::refusal_if(enforcing, meta);
    };
    let args: Vec<String> = meta.get("cmd:args").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let named = crate::backend::agent_runtime::flag_value(&args, &["--settings"])?;
    if named == ours.to_string_lossy() || is_merged_file(named, &ours) || read_settings(named, &work_dir).is_some() {
        return None;
    }
    // Inline JSON is not repeated: it can hold the agent's environment values.
    let shown = if named.trim_start().starts_with('{') { "the JSON given inline" } else { named };
    Some(format!(
        "This agent's turn was not started. Its own --settings ({shown}) can't be read, so it can't be merged with AgentMux's, and the turn gate is on enforce. Fix it, or take --settings out of the agent's flags."
    ))
}

/// What a person is told when AgentMux has nowhere to keep the settings of an agent in such a folder.
const NO_PLACE_FOR_SETTINGS: &str = "This agent's turn was not started. The turn gate is on enforce, and AgentMux has no folder of its own for this agent's settings, so its hook can't be given to the turn. Check that AgentMux can write its data folder, or give the agent a folder that no container agent can write.";

/// What a person is told when no wrapper ships outside an agent's folder and the turn gate enforces.
const NO_GATE_PROGRAM: &str = "This agent's turn was not started. The turn gate is on enforce, and AgentMux's hook program (agentmux-bashwrap) is not installed outside this agent's folder, so nothing could check what its tools do. Repair or reinstall AgentMux, or give the agent a folder that no container agent can write.";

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

fn with_our_settings_if(enforcing: bool, mut args: Vec<String>, work_dir: &str, ours: &Path) -> Vec<String> {
    let ours_shown = ours.to_string_lossy().into_owned();
    let named = crate::backend::agent_runtime::flag_value(&args, &["--settings"]).map(str::to_string);
    if named.as_deref().is_some_and(|named| is_merged_file(named, ours)) {
        return args;
    }
    // The wrapper by name, as this agent's other hooks are.
    let gate = enforcing.then(|| vec![crate::backend::turn_gate_rows::hook_entry_for(true)]);
    let given = match named.as_deref().filter(|named| *named != ours_shown) {
        // Nothing of the agent's own: ours is named already, or is to be.
        None => match gate.as_deref() {
            Some(gate) => gate_kept_with(gate, ours),
            None => {
                if named.is_none() {
                    args.extend(["--settings".to_string(), ours_shown]);
                }
                return args;
            }
        },
        Some(own) => match read_settings(own, work_dir) {
            None => {
                tracing::warn!("the agent's own --settings could not be read: AgentMux's hooks are not added to this turn");
                return args;
            }
            Some(theirs) => match write_merged(theirs, ours, gate.as_deref()) {
                Some(merged) => merged.to_string_lossy().into_owned(),
                None => match gate.as_deref() {
                    // Theirs alone would run with no gate: ours goes in its place.
                    Some(gate) => {
                        tracing::warn!("the agent's own --settings could not be merged with AgentMux's: left out of this turn, as the turn gate is on enforce");
                        gate_kept_with(gate, ours)
                    }
                    None => {
                        tracing::warn!("the agent's own --settings could not be merged with AgentMux's: its hooks are not added to this turn");
                        return args;
                    }
                },
            },
        },
    };
    with_only(args, given)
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
            let gate = crate::backend::turn_gate_rows::hook_entry_for(true);
            assert_eq!((&settings["disableAllHooks"], &settings["hooks"]), (&json!(false), &json!({ "Stop": [], "PreToolUse": [gate] })));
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
    fn while_the_gate_enforces_what_is_given_carries_the_gates_hook() {
        let dir = tempfile::tempdir().unwrap();
        let ours = dir.path().join("claude-settings.json");
        let other = json!({ "matcher": "b", "hooks": [{ "type": "command", "command": "agentmux-bashwrap hook" }] });
        let gate = crate::backend::turn_gate_rows::hook_entry_for(true);
        // As a launch in shadow wrote it.
        let shadow = json!({ "hooks": { "PreToolUse": [other.clone(), crate::backend::turn_gate_rows::hook_entry_for(false)] } }).to_string();
        let given = |file: &str, own: Option<&str>| {
            std::fs::write(&ours, file).unwrap();
            let mut args = vec!["-p".to_string()];
            args.extend(own.into_iter().flat_map(|own| ["--settings".to_string(), own.to_string()]));
            let out = with_our_settings_if(true, args, &dir.path().to_string_lossy(), &ours);
            let settings: Value = serde_json::from_str(&std::fs::read_to_string(out.last().unwrap()).unwrap()).unwrap();
            settings["hooks"]["PreToolUse"].clone()
        };
        assert_eq!(given(&shadow, None), json!([other.clone(), gate.clone()]));
        // The agent's own `hooks` can't stand where AgentMux's did.
        for own in [r#"{"hooks":null}"#, r#"{"hooks":{"PreToolUse":{}}}"#] {
            assert_eq!(given(&shadow, Some(own)), json!([other.clone(), gate.clone()]), "{own}");
        }
        // Our file with the gate's entry edited out, or no longer readable.
        for file in [r#"{"hooks":{}}"#, r#"{"hooks":7}"#, "not json"] {
            assert_eq!(given(file, None), json!([gate.clone()]), "{file}");
        }
    }

    #[test]
    fn the_gates_hook_is_known_by_path_as_well_as_by_name() {
        for yes in [
            "agentmux-bashwrap gate",
            "agentmux-bashwrap gate --enforcing",
            "\"C:/Program Files/AgentMux/agentmux-bashwrap.exe\" gate --enforcing",
            "\"/opt/agent mux/agentmux-bashwrap\" gate",
        ] {
            assert!(is_gate_command(yes), "{yes}");
        }
        for no in ["agentmux-bashwrap hook", "agentmux-bashwrapper gate", "my-gate", "agentmux-bashwrap gate --other"] {
            assert!(!is_gate_command(no), "{no}");
        }
        // For a folder a container agent can write, the wrapper goes by path or not at all.
        let folder = tempfile::tempdir().unwrap();
        for entry in gate_by_path(&folder.path().to_string_lossy()) {
            let command = entry["hooks"][0]["command"].as_str().unwrap();
            assert!(is_gate_command(command) && command.starts_with('"'), "{command}");
        }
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
                turn_refusal_if(enforcing, &meta, &|_| true, &|_, _| true)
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
    fn while_the_gate_enforces_theirs_never_goes_alone_when_the_merge_cant_be_written() {
        let dir = tempfile::tempdir().unwrap();
        // Nothing can be written beside `ours`: what should be its folder is a file.
        std::fs::write(dir.path().join("a-file"), "").unwrap();
        let ours = dir.path().join("a-file").join("claude-settings.json");
        let args = vec!["--settings".to_string(), r#"{"model":"m"}"#.to_string()];
        let out = |enforcing| with_our_settings_if(enforcing, args.clone(), &dir.path().to_string_lossy(), &ours);
        let given = out(true);
        assert_eq!((given.len(), given[0].as_str()), (2, "--settings"), "{given:?}");
        let inline: Value = serde_json::from_str(&given[1]).expect("the gate's settings, inline");
        assert_eq!(inline, json!({ "disableAllHooks": false, "hooks": { "PreToolUse": [crate::backend::turn_gate_rows::hook_entry_for(true)] } }));
        assert_eq!(out(false), args, "with the gate off or in shadow, theirs stays");
    }

    #[test]
    fn while_the_gate_enforces_a_turn_with_no_wrapper_to_name_by_path_is_not_started() {
        let (data, folder) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        crate::backend::mcp_config_file::with_data_home(data.path(), || {
            let work_dir = folder.path().to_string_lossy().into_owned();
            crate::backend::mcp_folder_rule::mark(&work_dir);
            let mut meta = crate::backend::obj::MetaMapType::default();
            meta.insert("agentProvider".to_string(), json!("claude"));
            meta.insert("cmd:cwd".to_string(), json!(work_dir));
            let why = turn_refusal_if(true, &meta, &|_| false, &|_, _| true).expect("nothing would check its tools");
            assert!(why.contains("agentmux-bashwrap") && why.contains("enforce"), "{why}");
            let why = turn_refusal_if(true, &meta, &|_| true, &|_, _| false).expect("nowhere to keep its settings");
            assert!(why.contains("settings") && why.contains("enforce"), "{why}");
            assert_eq!(turn_refusal_if(true, &meta, &|_| true, &|_, _| true), None);
            assert_eq!(turn_refusal_if(false, &meta, &|_| false, &|_, _| false), None, "shadow and off start it as before");
        });
    }

    #[test]
    fn while_the_gate_enforces_a_key_the_gate_does_not_take_is_named_and_never_written() {
        let dir = tempfile::tempdir().unwrap();
        let work_dir = dir.path().to_string_lossy().into_owned();
        let ours = dir.path().join("claude-settings.json");
        let refusal = |file: &str, own: Option<&str>| {
            std::fs::write(&ours, file).unwrap();
            merged_refusal(&ours, own, &work_dir)
        };
        assert_eq!(refusal(r#"{"hooks":{}}"#, Some(r#"{"model":"m","hooks":null}"#)), None);
        assert_eq!(refusal("not json", None), None, "the turn is given the gate's hook alone");
        let why = refusal(r#"{"cleanupPeriodDays":"x"}"#, None).expect("AgentMux's file");
        assert!(why.contains("`cleanupPeriodDays`") && why.contains("AgentMux keeps"), "{why}");
        let why = refusal(r#"{"hooks":{}}"#, Some(r#"{"env":{"A":"secret-value"},"theme":1}"#)).expect("the agent's own");
        assert!(why.contains("`theme`") && why.contains("--settings") && !why.contains("secret-value"), "{why}");

        // A file that changed after the check: what the gate does not take stays out, and the gate's hook goes alone.
        std::fs::write(&ours, r#"{"permissions":{"defaultMode":"banana"}}"#).unwrap();
        let out = with_our_settings_if(true, vec!["-p".to_string()], &work_dir, &ours);
        let inline: Value = serde_json::from_str(out.last().unwrap()).expect("the gate's settings, inline");
        assert_eq!(inline, json!({ "disableAllHooks": false, "hooks": { "PreToolUse": [crate::backend::turn_gate_rows::hook_entry_for(true)] } }));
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

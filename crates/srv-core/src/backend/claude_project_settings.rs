// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Claude settings for a host agent in a user's project. AgentMux's own are kept outside the project
//! (`mcp_config_file::relocated_settings_path`) and given with `--settings`. Two things follow from that:
//!
//! - an agent whose own flags already name `--settings` gets the two merged, because the CLI reads only the last one
//!   ([`with_our_settings`]);
//! - a project whose `.claude/settings.json` an earlier AgentMux wrote over still holds its hooks, which would run
//!   beside the ones given now. Those, and only those, are taken out ([`remove_our_old_hooks`]).

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use serde_json::Value;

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

fn is_our_command(command: &str) -> bool {
    OUR_COMMANDS.contains(&command)
        || command
            .strip_prefix(OUR_SESSIONSTART)
            .is_some_and(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

/// Takes AgentMux's commands out of one event's entries. An entry is dropped only when that emptied it.
fn strip_entries(entries: &mut Vec<Value>) -> bool {
    let mut removed = false;
    entries.retain_mut(|entry| {
        let Some(hooks) = entry.get_mut("hooks").and_then(Value::as_array_mut) else { return true };
        let before = hooks.len();
        hooks.retain(|hook| !hook.get("command").and_then(Value::as_str).is_some_and(is_our_command));
        let took = hooks.len() != before;
        removed |= took;
        !(took && hooks.is_empty())
    });
    removed
}

/// `text` without AgentMux's own hooks and allow entry, or `None` when it holds none of them (or is not a JSON
/// object): nothing else is touched.
pub fn without_our_hooks(text: &str) -> Option<String> {
    let mut settings: serde_json::Map<String, Value> = serde_json::from_str(text).ok()?;
    let mut removed = false;
    if let Some(Value::Object(events)) = settings.get_mut("hooks") {
        let mut emptied = Vec::new();
        for (event, entries) in events.iter_mut() {
            if let Value::Array(entries) = entries {
                let took = strip_entries(entries);
                removed |= took;
                if took && entries.is_empty() {
                    emptied.push(event.clone());
                }
            }
        }
        for event in &emptied {
            events.remove(event);
        }
        if !emptied.is_empty() && events.is_empty() {
            settings.remove("hooks");
        }
    }
    if let Some(Value::Object(permissions)) = settings.get_mut("permissions") {
        if let Some(Value::Array(allow)) = permissions.get_mut("allow") {
            let before = allow.len();
            allow.retain(|entry| entry.as_str() != Some(OUR_OLD_ALLOW));
            if allow.len() != before {
                removed = true;
                if allow.is_empty() {
                    permissions.remove("allow");
                }
                if permissions.is_empty() {
                    settings.remove("permissions");
                }
            }
        }
    }
    if !removed {
        return None;
    }
    serde_json::to_string_pretty(&settings).ok().map(|text| text + "\n")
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

/// The settings a `--settings` value names: inline JSON, or a file (relative to the working folder).
fn read_settings(value: &str, work_dir: &str) -> Option<Value> {
    if value.trim_start().starts_with('{') {
        return serde_json::from_str(value).ok();
    }
    let path = PathBuf::from(crate::backend::blockcontroller::core::expand_home_dir(value));
    let path = if path.is_absolute() { path } else { Path::new(&crate::backend::blockcontroller::core::expand_home_dir(work_dir)).join(path) };
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// Is `value` a file this module wrote beside `ours`?
fn is_merged_file(value: &str, ours: &Path) -> bool {
    let value = Path::new(value);
    value.parent() == ours.parent() && value.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(MERGED_PREFIX))
}

/// The merged file for these settings, written beside `ours`. Named by its content, so two agents of one folder
/// with different settings of their own do not replace each other's.
fn write_merged(theirs: Value, ours: &Path) -> Option<PathBuf> {
    let mine: Value = serde_json::from_str(&std::fs::read_to_string(ours).ok()?).ok()?;
    let text = serde_json::to_string(&merge(mine, theirs)).ok()?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    let path = ours.with_file_name(format!("{MERGED_PREFIX}{:016x}.json", hasher.finish()));
    crate::backend::mcp_config_file::write_relocated(&path, &text).ok()?;
    Some(path)
}

/// `args` with AgentMux's settings (`ours`) given to the turn: added, or merged with the `--settings` the agent's
/// own flags name (the CLI reads the last one alone). Settings of its own that can't be read are left as they are.
/// Idempotent.
pub fn with_our_settings(mut args: Vec<String>, work_dir: &str, ours: &Path) -> Vec<String> {
    let ours_shown = ours.to_string_lossy().into_owned();
    let Some(named) = crate::backend::agent_runtime::flag_value(&args, &["--settings"]).map(str::to_string) else {
        args.extend(["--settings".to_string(), ours_shown]);
        return args;
    };
    if named == ours_shown || is_merged_file(&named, ours) {
        return args;
    }
    let Some(merged) = read_settings(&named, work_dir).and_then(|theirs| write_merged(theirs, ours)) else {
        tracing::warn!("the agent's own --settings could not be merged with AgentMux's: its hooks are not added to this turn");
        return args;
    };
    let mut out = Vec::with_capacity(args.len());
    let mut rest = args.into_iter();
    while let Some(arg) = rest.next() {
        if arg == "--settings" {
            rest.next();
        } else if !arg.starts_with("--settings=") {
            out.push(arg);
        }
    }
    out.extend(["--settings".to_string(), merged.to_string_lossy().into_owned()]);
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

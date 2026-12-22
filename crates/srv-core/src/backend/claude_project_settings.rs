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
/// with different settings of their own do not replace each other's. While the turn gate enforces, their switch that
/// turns every hook off is left out, since the gate is one.
fn write_merged(mut theirs: Value, ours: &Path, enforcing: bool) -> Option<PathBuf> {
    if enforcing && theirs.as_object_mut().and_then(|t| t.remove(HOOKS_OFF)) == Some(Value::Bool(true)) {
        tracing::warn!("left the agent's own disableAllHooks out of its settings: the turn gate is on enforce and runs as a hook");
    }
    let mine: Value = serde_json::from_str(&std::fs::read_to_string(ours).ok()?).ok()?;
    let text = serde_json::to_string(&merge(mine, theirs)).ok()?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    let path = ours.with_file_name(format!("{MERGED_PREFIX}{:016x}.json", hasher.finish()));
    crate::backend::mcp_config_file::write_relocated(&path, &text).ok()?;
    remove_stale_merged(&path, SystemTime::now());
    Some(path)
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

fn with_our_settings_if(enforcing: bool, mut args: Vec<String>, work_dir: &str, ours: &Path) -> Vec<String> {
    let ours_shown = ours.to_string_lossy().into_owned();
    let Some(named) = crate::backend::agent_runtime::flag_value(&args, &["--settings"]).map(str::to_string) else {
        args.extend(["--settings".to_string(), ours_shown]);
        return args;
    };
    if named == ours_shown || is_merged_file(&named, ours) {
        return args;
    }
    let Some(merged) = read_settings(&named, work_dir).and_then(|theirs| write_merged(theirs, ours, enforcing)) else {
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
    fn their_switch_that_turns_every_hook_off_is_left_out_only_while_the_gate_enforces() {
        let dir = tempfile::tempdir().unwrap();
        let ours = dir.path().join("claude-settings.json");
        std::fs::write(&ours, r#"{"hooks":{}}"#).unwrap();
        let args = vec!["--settings".to_string(), r#"{"disableAllHooks":true,"model":"m"}"#.to_string()];
        let merged = |enforcing| {
            let out = with_our_settings_if(enforcing, args.clone(), &dir.path().to_string_lossy(), &ours);
            serde_json::from_str::<Value>(&std::fs::read_to_string(&out[1]).unwrap()).unwrap()
        };
        assert_eq!(merged(true).get("disableAllHooks"), None);
        assert_eq!(merged(true)["model"], json!("m"));
        assert_eq!(merged(false)["disableAllHooks"], json!(true));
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

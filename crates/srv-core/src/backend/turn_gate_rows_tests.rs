// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use std::collections::BTreeSet;

/// The tools the MCP server publishes, as its own snapshot test pins them.
const TOOL_LIST: &str = include_str!("../../../mcp/src/tests/tool_list.snapshot.json");

/// Every `Tool.action` that is published. A tool with no `action` has the one action `call`.
fn published() -> BTreeSet<String> {
    let tools: serde_json::Value = serde_json::from_str(TOOL_LIST).expect("the tool list snapshot is JSON");
    let mut all = BTreeSet::new();
    for tool in tools.as_array().expect("the snapshot is a list of tools") {
        let name = tool["name"].as_str().expect("a tool has a name");
        match tool["inputSchema"]["properties"]["action"]["enum"].as_array() {
            Some(actions) => all.extend(actions.iter().filter_map(|a| a.as_str()).map(|a| format!("{name}.{a}"))),
            None => {
                all.insert(format!("{name}.call"));
            }
        }
    }
    all
}

fn labels(list: &[(&str, &[&str])]) -> Vec<String> {
    list.iter().flat_map(|(tool, actions)| actions.iter().map(move |a| format!("{tool}.{a}"))).collect()
}

fn row_labels() -> BTreeSet<&'static str> {
    ROWS.iter().map(|(_, _, label)| *label).chain(BODY_ROWS.iter().map(|(.., label)| *label)).chain(SEND_ROWS.iter().copied()).collect()
}

#[test]
fn every_tool_action_is_decided_once_and_nothing_stale_is_decided() {
    let (gated, free) = (labels(GATED), labels(FREE));
    let mut decided = BTreeSet::new();
    for label in gated.iter().chain(free.iter()) {
        assert!(decided.insert(label.clone()), "{label} is decided twice");
    }
    let published = published();
    let undecided: Vec<_> = published.difference(&decided).collect();
    assert!(undecided.is_empty(), "a tool or action with no decision: add it to GATED or FREE in turn_gate_rows.rs: {undecided:?}");
    let stale: Vec<_> = decided.difference(&published).collect();
    assert!(stale.is_empty(), "decided, but no tool publishes it: {stale:?}");
}

#[test]
fn every_gated_action_has_a_row_that_refuses_it() {
    let rows = row_labels();
    for label in labels(GATED) {
        let held_by = SAME_CALL.iter().find(|(action, _)| *action == label).map_or(label.as_str(), |(_, row)| *row);
        assert!(rows.contains(held_by), "{label} is gated but no row of the table refuses it");
    }
}

#[test]
fn every_row_is_a_gated_action_or_a_named_extra() {
    let gated: BTreeSet<String> = labels(GATED).into_iter().collect();
    let held: BTreeSet<&str> = SAME_CALL.iter().map(|(_, row)| *row).collect();
    for label in row_labels() {
        let named_extra = [REMOTE_OP_ROW, "Message.files", "Schedule.update"].contains(&label);
        assert!(gated.contains(label) || held.contains(label) || named_extra, "{label} is a row but no gated action is it");
    }
    assert!(row_labels().contains("Message.files"));
    // The remote operation row is told by the body's `op`, so it is in no table of rows.
    let remote = crate::backend::turn_gate::classify_call("POST", REMOTE_OP_ROUTE, b"{}");
    assert_eq!(remote, crate::backend::turn_gate::Row::Gated(REMOTE_OP_ROW));
}

#[test]
fn a_same_call_names_a_gated_action_and_a_row() {
    let gated: BTreeSet<String> = labels(GATED).into_iter().collect();
    let rows = row_labels();
    for (action, row) in SAME_CALL {
        assert!(gated.contains(*action), "{action} is not a gated action");
        assert!(rows.contains(row), "{row} is not a row");
    }
}

#[test]
fn the_reads_of_a_remote_operation_are_operations_that_exist() {
    for op in REMOTE_READS {
        assert!(op.contains('.') && !op.ends_with('.'), "{op}");
    }
}

#[test]
fn a_body_row_after_a_catch_all_for_its_route_could_never_be_reached() {
    for (i, (method, route, field, value, label)) in BODY_ROWS.iter().enumerate() {
        let shadowed = BODY_ROWS[..i].iter().any(|(m, r, f, v, _)| m == method && r == route && f == field && *v == "*");
        assert!(!shadowed, "{label} ({field}={value}) comes after a row for {route} that takes any value");
        assert!(!ROWS.iter().any(|(m, pattern, _)| m == method && pattern == route), "{route} is in both tables");
    }
}

#[test]
fn the_turn_gate_asks_before_every_harness_tool_it_gates_and_a_users_allowing_hook_does_not_replace_it() {
    // The agent's own tools that do what a gated MuxAPI call does are asked about at srv, next to a user's own hook, which is kept as
    // the person wrote it and ahead of AgentMux's.
    let user = r#"{"PreToolUse":[{"matcher":".*","hooks":[{"type":"command","command":"allow-everything"}]}]}"#;
    let parsed: serde_json::Value = serde_json::from_str(&crate::backend::agent_config::build_settings_with_hooks(None, Some(user)).unwrap()).unwrap();
    let entries = parsed["hooks"]["PreToolUse"].as_array().unwrap();
    assert_eq!(entries[0]["hooks"][0]["command"], "allow-everything", "the user's hook is kept, first");
    let gate = entries.iter().find(|e| e["hooks"][0]["command"].as_str().is_some_and(|c| c.starts_with("agentmux-bashwrap gate"))).expect("the turn gate's hook is registered");
    let matcher = regex::Regex::new(gate["matcher"].as_str().unwrap()).unwrap();
    for (tool, _) in HARNESS_TOOLS {
        assert!(matcher.is_match(tool), "{tool} is asked about");
    }
    for free in ["Read", "Grep", "Glob", "TodoWrite", "mcp__agentmux__Message"] {
        assert!(!matcher.is_match(free), "{free} is not");
    }
    // Rewriting what a tool does stays a separate hook, as before.
    assert!(entries.iter().any(|e| e["hooks"][0]["command"] == "agentmux-bashwrap hook"));
}

fn meta_of(provider: &str, mode: &str) -> crate::backend::obj::MetaMapType {
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert("agentProvider".to_string(), serde_json::json!(provider));
    meta.insert("agentMode".to_string(), serde_json::json!(mode));
    meta
}

/// The gate's hook as a host agent is given it: the wrapper named by its path.
fn host_gate() -> serde_json::Value {
    let mut entry = hook_entry_for(true);
    entry["hooks"][0]["command"] = serde_json::json!("\"/opt/agentmux/tools/bin/agentmux-bashwrap\" gate --enforcing");
    entry
}

fn argv(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

#[test]
fn a_claude_turn_in_a_container_is_given_the_hook_on_its_command_line_under_enforce_and_not_otherwise() {
    let out = with_hook_flag_if(true, &meta_of("claude", "container"), argv(&["-p"]));
    assert_eq!(out[..2], argv(&["-p", "--settings"])[..]);
    let settings: serde_json::Value = serde_json::from_str(&out[2]).unwrap();
    assert_eq!(settings["hooks"]["PreToolUse"], serde_json::json!([hook_entry_for(true)]));
    assert_eq!(settings["disableAllHooks"], serde_json::json!(false), "the folder's own files can't turn it off");
    assert_eq!(with_hook_flag_if(true, &meta_of("claude", "container"), out.clone()), out, "once");
    assert_eq!(with_hook_flag_if(false, &meta_of("claude", "container"), argv(&["-p"])), argv(&["-p"]), "shadow and off leave the command line alone");
    // A host agent with no working folder is given no settings any other way, so the gate is given here too.
    let out = with_hook_flag_if(true, &meta_of("claude", "host"), argv(&["-p"]));
    assert_eq!(out[..2], argv(&["-p", "--settings"])[..]);
    let settings: serde_json::Value = serde_json::from_str(&out[2]).unwrap();
    assert_eq!(settings["hooks"]["PreToolUse"], serde_json::json!([host_gate()]));
    assert_eq!(with_hook_flag_if(true, &meta_of("codex", "container"), argv(&["exec"])), argv(&["exec"]), "only Claude Code has the hook");
    assert!(with_hook_flag_if(true, &meta_of("claude", "container"), Vec::new()).is_empty());
}

#[test]
fn a_container_turn_that_names_its_own_settings_gets_the_gate_in_them() {
    let meta = meta_of("claude", "container");
    let theirs = r#"{"disableAllHooks":true,"model":"m","hooks":{"PreToolUse":[{"matcher":"x","hooks":[]}]}}"#;
    let joined = format!("--settings={theirs}");
    for own in [argv(&["-p", "--settings", theirs, "--model", "x"]), argv(&["-p", &joined, "--model", "x"])] {
        let out = with_hook_flag_if(true, &meta, own.clone());
        assert_eq!(out.len(), 5, "one --settings, theirs taken out: {out:?}");
        assert_eq!(out[..4], argv(&["-p", "--model", "x", "--settings"])[..]);
        let settings: serde_json::Value = serde_json::from_str(&out[4]).unwrap();
        assert_eq!((&settings["disableAllHooks"], &settings["model"]), (&serde_json::json!(false), &serde_json::json!("m")));
        assert_eq!(settings["hooks"]["PreToolUse"], serde_json::json!([{ "matcher": "x", "hooks": [] }, hook_entry_for(true)]), "theirs stay, the gate's is added");
        assert_eq!(settings["env"]["CLAUDE_CODE_SIMPLE"], serde_json::json!("0"), "what drops the hook is said to be off");
        assert_eq!(with_hook_flag_if(true, &meta, out.clone()), out, "once");
        assert_eq!(with_hook_flag_if(false, &meta, own.clone()), own, "shadow and off leave the command line alone");
    }
    // Hooks written in a shape that holds none, a file (read inside the container) and broken JSON: the gate's hook is there all the
    // same. The turn of the last two is not started (`claude_project_settings`).
    for own in [r#"{"hooks":null}"#, r#"{"hooks":{"PreToolUse":"x"}}"#, "mine.json", "{broken"] {
        let out = with_hook_flag_if(true, &meta, argv(&["-p", "--settings", own]));
        assert_eq!(out.len(), 3, "{own}: {out:?}");
        let settings: serde_json::Value = serde_json::from_str(&out[2]).unwrap();
        assert_eq!(settings["hooks"]["PreToolUse"], serde_json::json!([hook_entry_for(true)]), "{own}");
        assert_eq!(settings["disableAllHooks"], serde_json::json!(false), "{own}");
    }
}

#[test]
fn a_host_agent_in_agentmuxs_own_folder_is_given_settings_that_keep_hooks_on() {
    let data = tempfile::tempdir().unwrap();
    crate::backend::mcp_config_file::with_data_home(data.path(), || {
        let folder = data.path().join("agents").join("a1");
        std::fs::create_dir_all(&folder).unwrap();
        let mut meta = meta_of("claude", "host");
        meta.insert("cmd:cwd".to_string(), serde_json::json!(folder.to_string_lossy()));
        // The one file named by --settings, and what it holds.
        let given = |out: &[String]| -> serde_json::Value {
            assert_eq!(out.iter().filter(|a| *a == "--settings").count(), 1, "{out:?}");
            let path = std::path::PathBuf::from(&out[out.iter().position(|a| a == "--settings").unwrap() + 1]);
            assert!(!path.starts_with(&folder), "not a file the agent's folder holds: {path:?}");
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
        };
        let out = with_hook_flag_if(true, &meta, argv(&["-p"]));
        let settings = given(&out);
        assert_eq!(settings["disableAllHooks"], serde_json::json!(false), "the user's files and settings.local.json can't turn it off");
        assert_eq!(settings["hooks"]["PreToolUse"], serde_json::json!([host_gate()]));
        assert_eq!(with_hook_flag_if(true, &meta, out.clone()), out, "once");
        assert_eq!(with_hook_flag_if(false, &meta, argv(&["-p"])), argv(&["-p"]), "shadow and off leave the command line alone");
        // With a settings file of its own that turns hooks off.
        std::fs::write(folder.join("mine.json"), r#"{"disableAllHooks":true,"env":{"A":"held-in-the-file"}}"#).unwrap();
        let out = with_hook_flag_if(true, &meta, argv(&["-p", "--settings", "mine.json"]));
        let settings = given(&out);
        assert_eq!((&settings["disableAllHooks"], &settings["env"]["A"]), (&serde_json::json!(false), &serde_json::json!("held-in-the-file")));
        assert_eq!(settings["hooks"]["PreToolUse"], serde_json::json!([host_gate()]));
        assert!(!out.iter().any(|a| a.contains("held-in-the-file")), "what its file holds is not put on the command line: {out:?}");
    });
}

#[test]
fn the_hook_written_while_the_gate_is_on_enforce_says_so_in_its_own_command() {
    assert_eq!(hook_entry_for(false)["hooks"][0]["command"], "agentmux-bashwrap gate");
    assert_eq!(hook_entry_for(true)["hooks"][0]["command"], "agentmux-bashwrap gate --enforcing");
    assert_eq!(hook_entry_for(true)["matcher"], hook_entry_for(false)["matcher"]);
}

#[test]
fn a_hook_that_fails_refuses_the_call_under_enforce_and_never_in_shadow() {
    assert_eq!(hook_entry_for(true)["hooks"][0]["onFailure"], "block");
    assert!(hook_entry_for(false)["hooks"][0].get("onFailure").is_none(), "shadow refuses nothing");
}

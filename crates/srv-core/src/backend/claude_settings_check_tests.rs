// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use serde_json::json;

#[test]
fn what_agentmux_writes_is_taken() {
    for user in [None, Some(r#"{"model":"opus","permissions":{"allow":["Bash(ls *)"]},"autoMemoryEnabled":false}"#)] {
        let written = crate::backend::agent_config::build_settings_with_hooks(user, None).expect("settings");
        let written: Value = serde_json::from_str(&written).expect("json");
        assert_eq!(first_unusable(&written), None, "{written}");
    }
    let gate: Value = serde_json::from_str(&crate::backend::turn_gate_rows::gate_settings()).expect("json");
    assert_eq!(first_unusable(&gate), None, "{gate}");
}

#[test]
fn each_listed_key_is_taken_with_its_own_type() {
    let settings = json!({
        "disableAllHooks": false, "includeCoAuthoredBy": false, "autoMemoryEnabled": true, "autoMemoryDirectory": "~/m",
        "model": "opus", "outputStyle": "Explanatory", "cleanupPeriodDays": 30, "env": { "A": "1" },
        "attribution": { "commit": "", "pr": "" },
        "permissions": { "allow": ["Bash"], "ask": [], "deny": ["Read(./.env)"], "additionalDirectories": ["/a"], "defaultMode": "plan", "disableBypassPermissionsMode": "disable", "disableAutoMode": "disable" },
        "statusLine": { "type": "command", "command": "s", "padding": 0 },
        "hooks": { "Stop": [{ "matcher": "", "hooks": [{ "type": "command", "command": "c", "args": ["a"], "timeout": 1.5, "async": true, "asyncRewake": false, "statusMessage": "s", "once": false, "shell": "bash", "if": "Bash(git *)", "onFailure": "block" }] }] },
    });
    assert_eq!(first_unusable(&settings), None);
}

/// Each row: settings, and the key the person is told of.
#[test]
fn a_key_outside_the_list_or_of_another_type_is_named() {
    let hook = |handler: Value| json!({ "hooks": { "Stop": [{ "hooks": [handler] }] } });
    for (settings, key) in [
        (json!([]), "the settings themselves"),
        (json!({ "theme": "dark" }), "theme"),
        (json!({ "sandbox": {} }), "sandbox"),
        (json!({ "cleanupPeriodDays": "x" }), "cleanupPeriodDays"),
        (json!({ "cleanupPeriodDays": 0 }), "cleanupPeriodDays"),
        (json!({ "disableAllHooks": "no" }), "disableAllHooks"),
        (json!({ "model": 4 }), "model"),
        (json!({ "env": { "A": 7 } }), "env.A"),
        (json!({ "env": { "CLAUDE_CODE_SIMPLE": "1" } }), "env.CLAUDE_CODE_SIMPLE"),
        (json!({ "env": { "claude_code_safe_mode": "true" } }), "env.claude_code_safe_mode"),
        (json!({ "env": [] }), "env"),
        (json!({ "attribution": { "commit": false } }), "attribution.commit"),
        (json!({ "attribution": { "other": "" } }), "attribution.other"),
        (json!({ "permissions": { "allow": ["Bash", 7] } }), "permissions.allow[1]"),
        (json!({ "permissions": { "deny": "Bash" } }), "permissions.deny"),
        (json!({ "permissions": { "defaultMode": "banana" } }), "permissions.defaultMode"),
        (json!({ "permissions": { "other": [] } }), "permissions.other"),
        (json!({ "statusLine": { "type": "text" } }), "statusLine.type"),
        (json!({ "hooks": [] }), "hooks"),
        (json!({ "hooks": { "Stop": {} } }), "hooks.Stop"),
        (json!({ "hooks": { "Stop": [{ "matcher": "a" }] } }), "hooks.Stop[0].hooks"),
        (json!({ "hooks": { "Stop": [{ "matcher": 1, "hooks": [] }] } }), "hooks.Stop[0].matcher"),
        (hook(json!({ "type": "prompt", "command": "c" })), "hooks.Stop[0].hooks[0].type"),
        (hook(json!({ "type": "command" })), "hooks.Stop[0].hooks[0].command"),
        (hook(json!({ "type": "command", "command": "c", "timeout": "9" })), "hooks.Stop[0].hooks[0].timeout"),
        (hook(json!({ "type": "command", "command": "c", "extra": 1 })), "hooks.Stop[0].hooks[0].extra"),
    ] {
        assert_eq!(first_unusable(&settings).as_deref(), Some(key), "{settings}");
    }
}

/// The meta of a Claude Code agent's pane with `args`, run by `mode`.
fn pane(args: Value, mode: &str) -> MetaMapType {
    MetaMapType::from([("agentProvider".to_string(), json!("claude")), ("cmd:args".to_string(), args), ("agentMode".to_string(), json!(mode))])
}

fn vars(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
}

#[test]
fn a_flag_or_a_variable_that_takes_the_hooks_away_is_named() {
    let folder = tempfile::tempdir().unwrap();
    let config = folder.path().to_string_lossy().into_owned();
    let none = |_: &str| None;
    let why = |args: Value, mode: &str, set: &[(&str, &str)]| {
        let mut env = vars(set);
        env.insert("CLAUDE_CONFIG_DIR".to_string(), config.clone());
        hookless_start(&pane(args, mode), &env, &none)
    };
    assert_eq!(why(json!(["-p", "--bare"]), "host", &[]), Some(runs_no_hook("the flag `--bare`")));
    assert_eq!(why(json!(["--safe-mode"]), "container", &[]), Some(runs_no_hook("the flag `--safe-mode`")));
    assert_eq!(why(json!(["-p", "--model", "opus", "--barely"]), "host", &[]), None);
    for name in ["CLAUDE_CODE_SIMPLE", "CLAUDE_CODE_SAFE_MODE"] {
        for (value, on) in [("1", true), ("true", true), ("yes", true), ("", false), ("0", false), ("False", false)] {
            assert_eq!(why(json!([]), "container", &[(name, value)]).is_some_and(|why| why.contains(name)), on, "{name}={value}");
        }
    }
    let mut other = pane(json!(["--bare"]), "host");
    other.insert("agentProvider".to_string(), json!("codex"));
    assert_eq!(hookless_start(&other, &HashMap::new(), &none), None, "another harness's flags are its own");
}

#[test]
fn this_servers_variables_count_for_a_host_agent_unless_the_pane_sets_its_own() {
    let folder = tempfile::tempdir().unwrap();
    let config = folder.path().to_string_lossy().into_owned();
    let inherited = |name: &str| match name {
        "CLAUDE_CODE_SIMPLE" => Some("1".to_string()),
        "CLAUDE_CONFIG_DIR" => Some(config.clone()),
        _ => None,
    };
    assert!(hookless_start(&pane(json!([]), "host"), &HashMap::new(), &inherited).is_some());
    assert_eq!(hookless_start(&pane(json!([]), "container"), &HashMap::new(), &inherited), None);
    assert_eq!(hookless_start(&pane(json!([]), "host"), &vars(&[("CLAUDE_CODE_SIMPLE", "0")]), &inherited), None);
}

#[test]
fn a_variable_named_by_the_config_folders_settings_is_told_of_with_the_file() {
    let folder = tempfile::tempdir().unwrap();
    let env = vars(&[("CLAUDE_CONFIG_DIR", &folder.path().to_string_lossy())]);
    let none = |_: &str| None;
    let why = |settings: &str| {
        std::fs::write(folder.path().join("settings.json"), settings).unwrap();
        hookless_start(&pane(json!([]), "host"), &env, &none)
    };
    for settings in [r#"{"env":{"CLAUDE_CODE_SIMPLE":"1"}}"#, "\u{feff}{\"env\":{\"claude_code_safe_mode\":1}}"] {
        let why = why(settings).expect(settings);
        assert!(why.to_ascii_uppercase().contains("CLAUDE_CODE_S") && why.contains("settings.json"), "{why}");
    }
    for settings in [r#"{"env":{"CLAUDE_CODE_SIMPLE":"0","A":"1"}}"#, r#"{"env":{"CLAUDE_CODE_SIMPLE":null}}"#, r#"{"model":"opus"}"#, "not json"] {
        assert_eq!(why(settings), None, "{settings}");
    }
    let off_by_choice = json!({ "env": { "CLAUDE_CODE_SIMPLE": "0" } });
    assert_eq!(first_unusable(&off_by_choice), None);
}

#[test]
fn a_config_folders_settings_that_are_there_and_cannot_be_read_stop_the_start() {
    let folder = tempfile::tempdir().unwrap();
    let env = vars(&[("CLAUDE_CONFIG_DIR", &folder.path().to_string_lossy())]);
    let none = |_: &str| None;
    let file = folder.path().join("settings.json");
    let why = |mode: &str| hookless_start(&pane(json!([]), mode), &env, &none);
    let stopped = |mode: &str| why(mode).is_some_and(|why| why.contains("can't read") && why.contains("settings.json"));
    for mode in ["host", "container"] {
        let _ = std::fs::remove_file(&file);
        assert_eq!(why(mode), None, "{mode}: no file");
        std::fs::write(&file, " ".repeat(MAX_BYTES as usize + 1)).unwrap();
        assert!(stopped(mode), "{mode}: over the size limit");
        std::fs::write(&file, [0xffu8, 0xfe, b'{']).unwrap();
        assert!(stopped(mode), "{mode}: not text");
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(stopped(mode), "{mode}: not a regular file");
        std::fs::remove_dir(&file).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn a_link_is_no_settings_file_in_a_folder_a_container_can_write() {
    let folder = tempfile::tempdir().unwrap();
    let env = vars(&[("CLAUDE_CONFIG_DIR", &folder.path().to_string_lossy())]);
    let none = |_: &str| None;
    // It leads nowhere on this computer, and may lead somewhere in the container.
    std::os::unix::fs::symlink("/nowhere/on/this/computer", folder.path().join("settings.json")).unwrap();
    assert!(hookless_start(&pane(json!([]), "container"), &env, &none).is_some());
    assert_eq!(hookless_start(&pane(json!([]), "host"), &env, &none), None);
}

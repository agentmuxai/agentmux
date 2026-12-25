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

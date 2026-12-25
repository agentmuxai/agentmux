// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What Claude settings given with `--settings` may hold while the turn gate enforces: the keys here, each of its type and,
//! where the CLI takes only some values, one of them. Anything else is named to the person, and the turn is not started.
//!
//! The keys are those AgentMux writes and the ones Claude Code's reference gives a plain type for.

use serde_json::{Map, Value};

/// The values `permissions.defaultMode` takes. A CLI that meets another one loads nothing of the file, hooks included.
const MODES: &[&str] = &["default", "acceptEdits", "plan", "auto", "dontAsk", "bypassPermissions"];

/// The first key in `settings` that is not one of the list, or does not hold what it must, as the path to it
/// (`permissions.allow[2]`). `None` when the gate takes them all.
pub(crate) fn first_unusable(settings: &Value) -> Option<String> {
    let Some(settings) = settings.as_object() else { return Some("the settings themselves".to_string()) };
    fields(settings, "", &|key, value, at| match key {
        "disableAllHooks" | "includeCoAuthoredBy" | "autoMemoryEnabled" => held(value.is_boolean(), at),
        "autoMemoryDirectory" | "model" | "outputStyle" => held(value.is_string(), at),
        "cleanupPeriodDays" => held(value.as_u64().is_some_and(|days| days > 0), at),
        "env" => object(value, at, &|_, value, at| held(value.is_string(), at)),
        "attribution" => object(value, at, &|key, value, at| held(matches!(key, "commit" | "pr") && value.is_string(), at)),
        "permissions" => object(value, at, &permission),
        "statusLine" => object(value, at, &|key, value, at| {
            let good = match key {
                "type" => value == "command",
                "command" => value.is_string(),
                "padding" => value.is_number(),
                _ => false,
            };
            held(good, at)
        }),
        "hooks" => object(value, at, &|_, groups, at| array(groups, at, &matcher_group)),
        _ => Some(at.to_string()),
    })
}

fn permission(key: &str, value: &Value, at: &str) -> Option<String> {
    match key {
        "allow" | "ask" | "deny" | "additionalDirectories" => array(value, at, &|item, at| held(item.is_string(), at)),
        "defaultMode" => held(value.as_str().is_some_and(|mode| MODES.contains(&mode)), at),
        "disableBypassPermissionsMode" | "disableAutoMode" => held(value == "disable", at),
        _ => Some(at.to_string()),
    }
}

/// One entry of a hook event: an optional matcher and the handlers it runs.
fn matcher_group(group: &Value, at: &str) -> Option<String> {
    if group.get("hooks").is_none() {
        return Some(format!("{at}.hooks"));
    }
    object(group, at, &|key, value, at| match key {
        "matcher" => held(value.is_string(), at),
        "hooks" => array(value, at, &handler),
        _ => Some(at.to_string()),
    })
}

/// One handler: a command, with the fields the reference gives it.
fn handler(handler: &Value, at: &str) -> Option<String> {
    for required in ["type", "command"] {
        if handler.get(required).is_none() {
            return Some(format!("{at}.{required}"));
        }
    }
    object(handler, at, &|key, value, at| {
        let good = match key {
            "type" => value == "command",
            "command" | "statusMessage" | "if" => value.is_string(),
            "args" => value.as_array().is_some_and(|args| args.iter().all(Value::is_string)),
            "timeout" => value.as_f64().is_some_and(|seconds| seconds > 0.0),
            "async" | "asyncRewake" | "once" => value.is_boolean(),
            "shell" => value == "bash" || value == "powershell",
            "onFailure" => value == "continue" || value == "block",
            _ => false,
        };
        held(good, at)
    })
}

fn held(good: bool, at: &str) -> Option<String> {
    (!good).then(|| at.to_string())
}

/// Each field of `map` through `check`, with the path to it.
fn fields(map: &Map<String, Value>, at: &str, check: &dyn Fn(&str, &Value, &str) -> Option<String>) -> Option<String> {
    map.iter().find_map(|(key, value)| {
        let path = if at.is_empty() { key.clone() } else { format!("{at}.{key}") };
        check(key, value, &path)
    })
}

fn object(value: &Value, at: &str, check: &dyn Fn(&str, &Value, &str) -> Option<String>) -> Option<String> {
    match value.as_object() {
        Some(map) => fields(map, at, check),
        None => Some(at.to_string()),
    }
}

fn array(value: &Value, at: &str, check: &dyn Fn(&Value, &str) -> Option<String>) -> Option<String> {
    match value.as_array() {
        Some(items) => items.iter().enumerate().find_map(|(index, item)| check(item, &format!("{at}[{index}]"))),
        None => Some(at.to_string()),
    }
}

/// What the person is told when `shown`, the settings a turn would be given, holds `key`.
pub(crate) fn refusal(shown: &str, key: &str) -> String {
    format!("This agent's turn was not started. The turn gate is on enforce, and {shown} hold `{key}`, which AgentMux does not give a turn with the gate's hook. Change or remove it, then send again.")
}

#[cfg(test)]
#[path = "claude_settings_check_tests.rs"]
mod tests;

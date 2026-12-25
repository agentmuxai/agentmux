// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What Claude settings given with `--settings` may hold while the turn gate enforces: the keys here, each of its type and,
//! where the CLI takes only some values, one of them. Anything else is named to the person, and the turn is not started.
//!
//! The keys are those AgentMux writes and the ones Claude Code's reference gives a plain type for.
//!
//! The CLI also runs no hook given by `--settings` when it is started with some flags or environment variables, or when its
//! config folder's `settings.json` names those variables: they are listed here too, and it is not started ([`hookless_start`]).
//! Nor is it when that file is there and can't be read.

use std::collections::HashMap;
use std::path::Path;

use serde_json::{Map, Value};

use crate::backend::confined_read::{read_to_string_within, MAX_BYTES};
use crate::backend::obj::{meta_get_string, MetaMapType};
use crate::backend::runtime_adapter::RuntimeKind;

/// The values `permissions.defaultMode` takes. A CLI that meets another one loads nothing of the file, hooks included.
const MODES: &[&str] = &["default", "acceptEdits", "plan", "auto", "dontAsk", "bypassPermissions"];

/// Flags with which the CLI runs no hook given to it.
const HOOKLESS_FLAGS: &[&str] = &["--bare", "--safe-mode"];

/// Environment variables with which it does the same, whether its process has them or its settings' `env` names them.
const HOOKLESS_VARS: &[&str] = &["CLAUDE_CODE_SIMPLE", "CLAUDE_CODE_SAFE_MODE"];

/// Why the CLI of the agent on a pane with `meta` is not started: a flag or a variable it is started with, or a variable
/// its config folder's `settings.json` names, with which it runs no hook, or that file being one that can't be read. `env`
/// is what the process is given over this server's own (`inherited`), which a host agent's has too. The answer ends the
/// sentence the person is told and says what to do. `None` when nothing of the sort is there, or the agent is not Claude Code's.
pub(crate) fn hookless_start(meta: &MetaMapType, env: &HashMap<String, String>, inherited: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if crate::backend::providers::resolve_provider_alias(meta_get_string(meta, "agentProvider", "").trim()) != "claude" {
        return None;
    }
    let args = meta.get("cmd:args").and_then(Value::as_array);
    let given = |flag: &str| args.is_some_and(|args| args.iter().any(|arg| arg.as_str() == Some(flag)));
    if let Some(flag) = HOOKLESS_FLAGS.iter().find(|flag| given(flag)) {
        return Some(runs_no_hook(&format!("the flag `{flag}`")));
    }
    let container = RuntimeKind::of_block_meta(meta).is_container();
    let read = |name: &str| {
        let own = env.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.clone());
        own.or_else(|| inherited(name).filter(|_| !container))
    };
    if let Some(name) = HOOKLESS_VARS.iter().find(|name| read(name).is_some_and(|value| turns_on(&value))) {
        return Some(runs_no_hook(&format!("the environment variable `{name}`")));
    }
    // A container agent's config folder is one this computer mounts into it: with none named, there is none to read here.
    let folder = match read("CLAUDE_CONFIG_DIR").filter(|dir| !dir.is_empty()) {
        Some(dir) => dir,
        None if container => return None,
        None => "~/.claude".to_string(),
    };
    let expanded = crate::backend::blockcontroller::core::expand_home_dir(&folder);
    named_in_settings(&Path::new(&expanded).join("settings.json"), container)
}

fn runs_no_hook(with: &str) -> String {
    format!("with {with} Claude Code runs no hook, the gate's among them. Take it out, then send again.")
}

/// Why the settings file `file` stops the start: it is there and can't be read, or its `env` turns on a variable of the
/// list. One that does not parse as JSON names nothing.
fn named_in_settings(file: &Path, container: bool) -> Option<String> {
    let Ok(text) = settings_text(file, container) else {
        return Some(format!("AgentMux can't read {}, which can name a variable with which Claude Code runs no hook, the gate's among them. Make it a file under 1 MB that can be read, or remove it, then send again.", file.display()));
    };
    let settings: Value = serde_json::from_str(text?.trim_start_matches('\u{feff}')).ok()?;
    let name = settings.get("env")?.as_object()?.iter().find_map(|(key, value)| {
        let value = value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string());
        HOOKLESS_VARS.iter().find(|name| key.eq_ignore_ascii_case(name) && value != "null" && turns_on(&value))
    })?;
    Some(runs_no_hook(&format!("the environment variable `{name}`, set in the `env` of {},", file.display())))
}

/// The text of the settings file `file`. `Ok(None)` when there is none; `Err` when something is there that is not a
/// regular file, is not under the size limit or can't be read. In a folder a container can write (`container`), a link is
/// not a regular file, and what is opened has to be in that folder.
fn settings_text(file: &Path, container: bool) -> Result<Option<String>, ()> {
    let found = if container { std::fs::symlink_metadata(file) } else { std::fs::metadata(file) };
    match found {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Ok(found) if found.is_file() && found.len() < MAX_BYTES => {
            let folder = match file.parent().filter(|_| container) {
                Some(folder) => Some(std::fs::canonicalize(folder).map_err(|_| ())?),
                None => None,
            };
            // Measured again: the file can have grown since.
            read_to_string_within(file, folder.as_deref()).filter(|text| (text.len() as u64) < MAX_BYTES).map(Some).ok_or(())
        }
        _ => Err(()),
    }
}

/// Whether `value` turns one of those variables on. Any value but an empty one, `0` and `false` counts.
fn turns_on(value: &str) -> bool {
    !matches!(value.trim().to_ascii_lowercase().as_str(), "" | "0" | "false")
}

/// The first key in `settings` that is not one of the list, or does not hold what it must, as the path to it
/// (`permissions.allow[2]`). `None` when the gate takes them all.
pub(crate) fn first_unusable(settings: &Value) -> Option<String> {
    let Some(settings) = settings.as_object() else { return Some("the settings themselves".to_string()) };
    fields(settings, "", &|key, value, at| match key {
        "disableAllHooks" | "includeCoAuthoredBy" | "autoMemoryEnabled" => held(value.is_boolean(), at),
        "autoMemoryDirectory" | "model" | "outputStyle" => held(value.is_string(), at),
        "cleanupPeriodDays" => held(value.as_u64().is_some_and(|days| days > 0), at),
        "env" => object(value, at, &|key, value, at| {
            let off = HOOKLESS_VARS.iter().any(|name| key.eq_ignore_ascii_case(name));
            held(value.as_str().is_some_and(|value| !(off && turns_on(value))), at)
        }),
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

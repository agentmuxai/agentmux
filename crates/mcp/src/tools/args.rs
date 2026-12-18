// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Reading a tool's arguments, the one way every tool reads a piece of text.

use anyhow::{anyhow, bail, Result};
use serde_json::Value;

/// The text of the argument `key`, trimmed. `None` when it is missing, is not a string (a number
/// or a flag is not read as text), or is blank.
pub(super) fn arg_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// [`arg_str`], owned.
pub(super) fn str_arg(args: &Value, key: &str) -> Option<String> {
    arg_str(args, key).map(str::to_string)
}

/// The string argument `key`; an error naming it when missing or not a string.
pub(super) fn required_str<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("missing required parameter: {key}"))
}

/// The sidecar URL and auth key a tool needs to reach srv.
pub(super) fn require_srv_env(local_url: &str, auth_key: &str) -> Result<()> {
    if local_url.is_empty() || auth_key.is_empty() {
        bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }
    Ok(())
}

/// Shell tools also need the caller's block id to scope the shell to its pane.
pub(super) fn require_shell_env(local_url: &str, auth_key: &str, block_id: &str) -> Result<()> {
    require_srv_env(local_url, auth_key)?;
    if block_id.is_empty() {
        bail!(
            "neither AGENTMUX_AGENT_BUS_ID nor AGENTMUX_BLOCKID is set \
             — cannot associate the shell with a conversation pane. \
             Is this agent pane opened via AgentMux?"
        );
    }
    Ok(())
}

/// A JSON answer as indented text, or compact text when it can't be indented.
pub(super) fn pretty_json(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn text_is_trimmed_and_anything_else_is_absent() {
        let args = json!({ "name": "  Mirin \n", "blank": "   ", "empty": "", "count": 3, "flag": true, "none": null, "list": ["a"] });
        assert_eq!(arg_str(&args, "name"), Some("Mirin"));
        assert_eq!(str_arg(&args, "name"), Some("Mirin".to_string()));
        for absent in ["blank", "empty", "count", "flag", "none", "list", "missing"] {
            assert_eq!(arg_str(&args, absent), None, "{absent}");
            assert_eq!(str_arg(&args, absent), None, "{absent}");
        }
        assert_eq!(arg_str(&json!("not an object"), "name"), None);
    }
}

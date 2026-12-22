// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The permission mode of a container agent's turns. A turn is one `claude -p` run with nobody to answer a
//! permission prompt, so it runs in Plan or in Bypass.

use serde_json::Value;

use super::{runtime_over_stale_flags, spawn_runtime_from_args, with_runtime_flags, without_permission_flags};
use crate::backend::obj::MetaMapType;
use crate::backend::runtime_adapter::RuntimeKind;

/// The argv a turn of this pane runs with: `with_runtime_flags`, and for a container agent first what its Runtime
/// menu has chosen since `cmd:args` was stored (`runtime_over_stale_flags`). Its turns are one-shot and read
/// `cmd:args` again each time.
pub fn turn_flags(meta: &MetaMapType, args: Vec<String>) -> Vec<String> {
    let args = if RuntimeKind::of_block_meta(meta).is_container() { runtime_over_stale_flags(meta, args) } else { args };
    with_runtime_flags(meta, args)
}

/// A container pane's `cmd:args` with the mode its Runtime menu last chose (`agent:runtime`). The picker records it
/// there only, and a turn started without the pane (a message, `agent.send`) reads `cmd:args` as they are. A mode
/// the definition's own provider flags set stays, and so does a pane that has chosen none.
pub(super) fn with_chosen_mode(meta: &MetaMapType, args: Vec<String>) -> Vec<String> {
    let chosen = meta.get("agent:runtime").and_then(|r| r.get("permissionMode")).and_then(Value::as_str).filter(|v| !v.is_empty());
    let definition: Vec<String> = crate::backend::obj::meta_get_string(meta, "agent:provider_flags", "")
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let (Some(chosen), None) = (chosen, spawn_runtime_from_args(&definition).permission_mode) else {
        return args;
    };
    if args.is_empty() {
        return args;
    }
    let mut out = without_permission_flags(args);
    if chosen == "plan" {
        out.extend(["--permission-mode".to_string(), "plan".to_string()]);
    } else {
        out.push("--dangerously-skip-permissions".to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::runtime_over_stale_flags;
    use crate::backend::obj::MetaMapType;

    fn pane(mode: &str, provider_flags: &str) -> MetaMapType {
        let mut meta = MetaMapType::new();
        meta.insert("agentProvider".to_string(), json!("claude"));
        meta.insert("agent:runtime".to_string(), json!({ "permissionMode": mode }));
        meta.insert("agent:provider_flags".to_string(), json!(provider_flags));
        meta
    }

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_mode_picked_since_the_argv_was_stored_is_the_one_the_turn_runs() {
        let bypass = v(&["-p", "--dangerously-skip-permissions"]);
        let plan = v(&["-p", "--permission-mode", "plan"]);
        assert_eq!(runtime_over_stale_flags(&pane("plan", ""), bypass.clone()), plan);
        assert_eq!(runtime_over_stale_flags(&pane("bypass", ""), plan.clone()), bypass);
        assert_eq!(runtime_over_stale_flags(&pane("acceptEdits", ""), plan), bypass);
    }

    #[test]
    fn the_definitions_own_mode_stays() {
        let args = v(&["-p", "--permission-mode", "plan"]);
        assert_eq!(runtime_over_stale_flags(&pane("bypass", "--permission-mode plan"), args.clone()), args);
    }

    #[test]
    fn a_pane_that_chose_no_mode_keeps_its_argv() {
        let args = v(&["-p", "--permission-mode", "plan"]);
        assert_eq!(runtime_over_stale_flags(&pane("", ""), args.clone()), args);
    }
}

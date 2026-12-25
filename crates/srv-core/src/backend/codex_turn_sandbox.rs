// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The permission mode picked in a Codex pane's menu, put into the arguments of a turn. `codex exec` starts once per turn
//! from the pane's stored `cmd:args`, which the window remakes when the person sends a message; a turn anything else starts
//! reads them as they are. The flags here are the ones the menu builds (`buildRuntimeArgs.ts`, `codexSandbox`).

use serde_json::Value;

use super::obj::{meta_get_string, MetaMapType};

/// Full access: the catalog's own flag.
const FULL_ACCESS: &str = "--dangerously-bypass-approvals-and-sandbox";
const SANDBOX_KEY: &str = "sandbox_mode=";
/// Nobody can answer an approval in `exec`, so a sandboxed turn asks none.
const NO_APPROVALS: &str = "approval_policy=never";
/// `codex exec` refuses a folder that is not a git repository unless told to skip that check. Full access implies it, so
/// a sandbox in its place has to say it. Codex refuses the flag twice.
const SKIP_GIT_CHECK: &str = "--skip-git-repo-check";

/// The sandbox of a menu mode: `Some(None)` is full access, `None` a mode this does not know.
fn sandbox_of(mode: &str) -> Option<Option<&'static str>> {
    match mode {
        "bypass" => Some(None),
        // Codex's workspace-write does not write on Windows, so the writing modes are read only there.
        "acceptEdits" | "auto" => Some(Some(if cfg!(windows) { "read-only" } else { "workspace-write" })),
        "plan" | "default" => Some(Some("read-only")),
        _ => None,
    }
}

/// The agent's definition says how Codex is sandboxed: its choice, not the menu's.
fn fixed_by_definition(meta: &MetaMapType) -> bool {
    meta_get_string(meta, "agent:provider_flags", "").split_whitespace().any(|flag| {
        matches!(flag, FULL_ACCESS | "--sandbox" | "-s" | "--full-auto" | "--yolo") || flag.starts_with("--sandbox=") || flag.contains(SANDBOX_KEY)
    })
}

/// `args` with the pane's picked mode. Unchanged for another provider, a pane with no pick, and arguments that already say
/// it. Full access is put back only over a sandbox the menu set, never added to arguments that had none.
pub(crate) fn with_picked_sandbox(meta: &MetaMapType, args: Vec<String>) -> Vec<String> {
    let provider = meta_get_string(meta, "agentProvider", "");
    if super::providers::resolve_provider_alias(&provider) != "codex" || !args.iter().any(|a| a == "exec") || fixed_by_definition(meta) {
        return args;
    }
    let mode = meta.get("agent:runtime").and_then(|r| r.get("permissionMode")).and_then(Value::as_str);
    let Some(want) = mode.and_then(sandbox_of) else { return args };
    let current = args.windows(2).filter(|w| w[0] == "-c").find_map(|w| w[1].strip_prefix(SANDBOX_KEY));
    let full = args.iter().any(|a| a == FULL_ACCESS);
    let skips = args.iter().any(|a| a == SKIP_GIT_CHECK);
    let already = match want {
        Some(sandbox) => !full && skips && current == Some(sandbox),
        None => current.is_none(),
    };
    if already {
        return args;
    }

    let mut out = Vec::with_capacity(args.len() + 4);
    let mut rest = args.into_iter().peekable();
    while let Some(arg) = rest.next() {
        if arg == FULL_ACCESS || arg == SKIP_GIT_CHECK {
            continue;
        }
        if arg == "-c" && rest.peek().is_some_and(|v| v.starts_with(SANDBOX_KEY) || v == NO_APPROVALS) {
            rest.next();
            continue;
        }
        out.push(arg);
    }
    // The stdin marker `-` stays last.
    let marker = out.iter().rposition(|a| a == "-").map(|i| out.remove(i));
    match want {
        Some(sandbox) => {
            out.extend(["-c".to_string(), format!("{SANDBOX_KEY}{sandbox}"), "-c".to_string(), NO_APPROVALS.to_string()]);
            out.push(SKIP_GIT_CHECK.to_string());
        }
        None => out.push(FULL_ACCESS.to_string()),
    }
    out.extend(marker);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn meta(mode: &str, definition_flags: &str) -> MetaMapType {
        let mut meta = MetaMapType::new();
        meta.insert("agentProvider".to_string(), json!("codex"));
        meta.insert("agent:runtime".to_string(), json!({ "permissionMode": mode }));
        meta.insert("agent:provider_flags".to_string(), json!(definition_flags));
        meta
    }

    fn argv(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|p| p.to_string()).collect()
    }

    const STORED_FULL: &[&str] = &["exec", "--json", FULL_ACCESS, "--model", "gpt-5.6", "-"];
    const STORED_READ_ONLY: &[&str] =
        &["exec", "--json", "--model", "gpt-5.6", "-c", "sandbox_mode=read-only", "-c", NO_APPROVALS, SKIP_GIT_CHECK, "-"];

    #[test]
    fn a_read_only_pick_holds_over_stored_full_access() {
        for mode in ["default", "plan"] {
            assert_eq!(with_picked_sandbox(&meta(mode, ""), argv(STORED_FULL)), argv(STORED_READ_ONLY), "{mode}");
        }
    }

    #[test]
    fn a_writing_mode_is_the_menus_sandbox_for_this_system() {
        let want = if cfg!(windows) { "sandbox_mode=read-only" } else { "sandbox_mode=workspace-write" };
        for mode in ["acceptEdits", "auto"] {
            let out = with_picked_sandbox(&meta(mode, ""), argv(STORED_FULL));
            assert!(out.iter().any(|a| a == want) && !out.iter().any(|a| a == FULL_ACCESS), "{mode}: {out:?}");
            assert_eq!(out.last().map(String::as_str), Some("-"));
        }
    }

    #[test]
    fn full_access_comes_back_only_over_a_sandbox_the_menu_set() {
        let back = with_picked_sandbox(&meta("bypass", ""), argv(STORED_READ_ONLY));
        assert_eq!(back, argv(&["exec", "--json", "--model", "gpt-5.6", FULL_ACCESS, "-"]));
        let none = argv(&["exec", "--json", "-"]);
        assert_eq!(with_picked_sandbox(&meta("bypass", ""), none.clone()), none);
    }

    /// A pane saved without the flag has the right sandbox and still would not run outside a git repository.
    #[test]
    fn a_sandbox_stored_without_the_git_check_flag_gets_it_once() {
        let stored = argv(&["exec", "--json", "--model", "gpt-5.6", "-c", "sandbox_mode=read-only", "-c", NO_APPROVALS, "-"]);
        assert_eq!(with_picked_sandbox(&meta("default", ""), stored), argv(STORED_READ_ONLY));
        // The agent's own flags may have it already, after the stdin marker.
        let own = argv(&["exec", "--json", FULL_ACCESS, "-", SKIP_GIT_CHECK]);
        let out = with_picked_sandbox(&meta("default", SKIP_GIT_CHECK), own);
        assert_eq!(out.iter().filter(|a| *a == SKIP_GIT_CHECK).count(), 1, "{out:?}");
        assert_eq!(out.last().map(String::as_str), Some("-"));
    }

    #[test]
    fn arguments_that_already_say_it_and_what_is_not_the_menus_are_left_alone() {
        assert_eq!(with_picked_sandbox(&meta("bypass", ""), argv(STORED_FULL)), argv(STORED_FULL));
        assert_eq!(with_picked_sandbox(&meta("default", ""), argv(STORED_READ_ONLY)), argv(STORED_READ_ONLY));
        for flags in [FULL_ACCESS, "--sandbox workspace-write", "-c sandbox_mode=danger-full-access"] {
            assert_eq!(with_picked_sandbox(&meta("default", flags), argv(STORED_FULL)), argv(STORED_FULL), "{flags}");
        }
        assert_eq!(with_picked_sandbox(&meta("something-new", ""), argv(STORED_FULL)), argv(STORED_FULL));
        let mut claude = meta("default", "");
        claude.insert("agentProvider".to_string(), json!("claude"));
        assert_eq!(with_picked_sandbox(&claude, argv(STORED_FULL)), argv(STORED_FULL));
    }
}

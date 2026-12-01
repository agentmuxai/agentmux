// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The model call of a Dreams pass (docs/specs/SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27.md §2.3, §8): the
//! provider's CLI run once, with no tools, on Dreams' own system prompt, on the account the dreamed agent is assigned
//! to. It is not the ambient call of `ambient::cli`, which is Haiku-only, answers within 45 seconds and takes its
//! sign-in from an open pane: a pass reads up to 100k tokens and takes about a minute, and the agent is usually stopped.
//!
//! What the call does so that it is only the pass's text and nothing else:
//! - **Dreams' own prompt only.** `--system-prompt` replaces the CLI's default prompt, and the two switches
//!   `CLAUDE_CODE_DISABLE_CLAUDE_MDS` and `CLAUDE_CODE_DISABLE_AUTO_MEMORY` keep the CLI from reading any project
//!   instruction or auto-memory file (the bare CLI otherwise adds about 29k tokens of its own to every call).
//! - **No tools, one turn, nothing saved**, and a scratch working folder of its own, so the call never lands in an
//!   agent's own history.
//! - **The agent's own account.** `CLAUDE_CONFIG_DIR` is the config folder of the account the agent is assigned to; with
//!   none recorded the machine's default sign-in is used. A sign-in that has ended, or an account at its usage limit,
//!   skips the pass (`CallFailed::skip`): it never borrows another account, and a later trigger tries again.
//! - **Cost is plan quota**, not dollars: the answer carries the tokens (cache writes and reads counted as input) and no
//!   price.

use std::time::Duration;

use super::dream_runner::{CallFailed, ModelAnswer};

/// The model a pass runs on unless a setting names another (the lab's evidence so far).
pub const DEFAULT_MODEL: &str = "claude-sonnet-5-5";

/// The most a call may run, spawn to exit: a pass of 100k tokens took 40 to 53 seconds in the lab.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(180);

/// The CLI's system prompt for a pass. The pass's own prompt (`dream_prompt`) carries the task and the schema.
pub const SYSTEM_PROMPT: &str = "You answer with one JSON object and nothing else.";

/// Where the call runs and on whom.
#[derive(Debug, Clone)]
pub struct Route {
    /// The CLI's path (`ambient::cli_locator::locate("claude")`).
    pub cli_path: String,
    pub model: String,
    /// The config folder of the agent's account; `None` runs on the machine's default sign-in.
    pub config_dir: Option<String>,
}

/// The CLI's arguments: the prompt itself goes in on stdin.
pub fn args(model: &str) -> Vec<String> {
    [
        "-p", "--output-format", "json", "--model", model, "--tools", "", "--max-turns", "1", "--no-session-persistence",
        "--disable-slash-commands", "--strict-mcp-config", "--system-prompt", SYSTEM_PROMPT,
    ]
    .iter()
    .map(|a| a.to_string())
    .collect()
}

/// The environment the call adds to the CLI's own.
pub fn envs(config_dir: Option<&str>) -> Vec<(&'static str, String)> {
    let mut env = vec![("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1".to_string()), ("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1".to_string())];
    if let Some(dir) = config_dir.filter(|d| !d.trim().is_empty()) {
        env.push(("CLAUDE_CONFIG_DIR", dir.to_string()));
    }
    env
}

/// Words in a CLI's error that mean this account cannot be used now, whoever's quota or sign-in it is: the pass is
/// skipped, not failed, and no other account is tried.
const ACCOUNT_UNUSABLE: [(&str, &str); 7] = [
    ("usage limit", "the account is at its usage limit"),
    ("limit reached", "the account is at its usage limit"),
    ("rate limit", "the account is at its usage limit"),
    ("/login", "the account is signed out"),
    ("invalid api key", "the account is signed out"),
    ("token has expired", "the account is signed out"),
    ("not logged in", "the account is signed out"),
];

/// Why a failed call means the account cannot be used, or `None` for any other failure.
pub fn account_unusable(error_text: &str) -> Option<&'static str> {
    let lower = error_text.to_lowercase();
    ACCOUNT_UNUSABLE.iter().find(|(needle, _)| lower.contains(needle)).map(|(_, why)| *why)
}

fn failed(reason: String) -> CallFailed {
    match account_unusable(&reason) {
        Some(why) => CallFailed { reason: why.to_string(), spent: None, skip: true },
        None => CallFailed { reason, spent: None, skip: false },
    }
}

/// The answer in the CLI's `--output-format json` result.
pub fn parse(stdout: &str, model: &str) -> Result<ModelAnswer, CallFailed> {
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).map_err(|e| failed(format!("the CLI's answer is not JSON: {e}")))?;
    let usage = &v["usage"];
    let n = |k: &str| usage[k].as_u64().unwrap_or(0);
    let used = ModelAnswer {
        text: v["result"].as_str().unwrap_or_default().to_string(),
        model: model.to_string(),
        account_id: String::new(),
        input_tokens: n("input_tokens") + n("cache_creation_input_tokens") + n("cache_read_input_tokens"),
        output_tokens: n("output_tokens"),
        // Plan quota, not dollars.
        cost_usd: None,
    };
    if v["is_error"].as_bool().unwrap_or(false) {
        let reason = if used.text.is_empty() { format!("the CLI reported an error ({})", v["subtype"].as_str().unwrap_or("unknown")) } else { used.text.clone() };
        let mut f = failed(reason);
        if !f.skip && (used.input_tokens > 0 || used.output_tokens > 0) {
            f.spent = Some(ModelAnswer { text: String::new(), ..used });
        }
        return Err(f);
    }
    Ok(used)
}

/// What a finished child left: its exit, its output and its error output.
type Finished = (std::process::ExitStatus, Vec<u8>, Vec<u8>);

/// Spawn `cmd`, give it `prompt` on stdin, and wait for its output and its exit: all of it within one `limit`. A child
/// that stalls before it reads its input (a prompt larger than the pipe), one that never ends its output, and one that
/// closes its output but does not exit are all stopped at the limit, with its whole process group.
async fn run_child(mut cmd: tokio::process::Command, prompt: &[u8], limit: Duration) -> Result<Finished, CallFailed> {
    crate::backend::process_tracker::registry::own_process_group(&mut cmd);
    let mut child = agentmux_common::process::KillGroupOnDrop(
        cmd.stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| CallFailed::from(format!("the CLI did not start: {e}")))?,
    );
    crate::backend::process_tracker::registry::record_untracked_cli(child.id());
    let mut stdin = child.stdin.take().ok_or_else(|| CallFailed::from("the CLI has no input".to_string()))?;
    let mut out = child.stdout.take().ok_or_else(|| CallFailed::from("the CLI has no output".to_string()))?;
    let mut err = child.stderr.take().ok_or_else(|| CallFailed::from("the CLI has no error output".to_string()))?;
    let work = async {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        // The prompt goes in while the output is read, so neither waits on the other.
        let send = async {
            let sent = stdin.write_all(prompt).await;
            drop(stdin);
            sent
        };
        let (mut o, mut e) = (Vec::new(), Vec::new());
        let read = async { tokio::try_join!(out.read_to_end(&mut o), err.read_to_end(&mut e)) };
        let (sent, read) = tokio::join!(send, read);
        // A child that ended without reading its input closes the pipe: its own error says why.
        if let Err(e) = sent {
            if e.kind() != std::io::ErrorKind::BrokenPipe {
                return Err(CallFailed::from(format!("the prompt was not sent: {e}")));
            }
        }
        read.map_err(|e| CallFailed::from(format!("the CLI's output was not read: {e}")))?;
        let status = child.wait().await.map_err(|e| CallFailed::from(format!("the CLI's exit was not read: {e}")))?;
        Ok((status, o, e))
    };
    match tokio::time::timeout(limit, work).await {
        Ok(done) => done,
        Err(_) => {
            let _ = agentmux_common::process::kill_child_and_group(&mut child).await;
            Err(CallFailed::from(format!("the CLI ran past {} seconds", limit.as_secs().max(1))))
        }
    }
}

/// Run the CLI once on `prompt`.
pub async fn invoke(route: &Route, prompt: &str) -> Result<ModelAnswer, CallFailed> {
    // Not on an account whose first spawn is still refreshing its token (#6081).
    let _gate = tokio::time::timeout(CALL_TIMEOUT, crate::identity::token_warmup::ambient_gate(route.config_dir.as_deref()))
        .await
        .map_err(|_| CallFailed::from("the account's first turn did not end in time".to_string()))?;
    let mut cmd = crate::backend::pane_env::make_cli_cmd(&route.cli_path);
    cmd.args(args(&route.model));
    for (k, v) in envs(route.config_dir.as_deref()) {
        cmd.env(k, v);
    }
    if let Some(dir) = crate::ambient::cli::ambient_call_cwd() {
        cmd.current_dir(dir);
    }
    let (status, stdout, stderr) = run_child(cmd, prompt.as_bytes(), CALL_TIMEOUT).await?;
    let stdout = String::from_utf8_lossy(&stdout);
    // A failed CLI usually still printed its JSON result, with the reason in it.
    if !status.success() && !stdout.trim_start().starts_with('{') {
        let tail: String = String::from_utf8_lossy(&stderr).split_whitespace().collect::<Vec<_>>().join(" ");
        let tail: String = tail.chars().rev().take(300).collect::<Vec<_>>().into_iter().rev().collect();
        return Err(failed(format!("the CLI exited with {status}: {tail}")));
    }
    parse(&stdout, &route.model)
}

#[cfg(test)]
#[path = "dream_model_tests.rs"]
mod tests;

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The harness adapters of Dreams (docs/specs/SPEC_DREAMS_ANY_RUNNER_HARNESS_MODEL_CREDENTIAL_2026_12_20.md §2.2): how a
//! harness's own CLI is run once, with no tools and nothing saved, on one account, and how its answer is read.
//!
//! An adapter is a small table: the CLI's name, the variable that picks the account's config folder, the arguments, the
//! environment, how to read the answer and its tokens, how many tool calls it made, and which of its errors mean the
//! account cannot be used. A harness with no adapter is not offered: [`adapter_for`] says why. An adapter is added only
//! after its flags are checked on the installed binary, never from documentation.
//!
//! The runner test ([`TEST_PROMPT`], [`judge`]) sends one harmless prompt with no memory in it that asks for a tool call,
//! and passes only when the login works, the answer has the pass's shape, the tokens are read and no tool call appeared.

use std::time::Duration;

use super::dream_model;
use super::dream_runner::{CallFailed, ModelAnswer};

/// Where a call runs and on whom.
#[derive(Debug, Clone)]
pub struct Call {
    /// The CLI's path (`ambient::cli_locator::locate`).
    pub cli_path: String,
    pub model: String,
    /// The config folder of the account the call runs on; `None` runs on the machine's default sign-in.
    pub config_dir: Option<String>,
}

/// One harness's way of being run once.
pub struct Adapter {
    /// The harness id, as an agent's provider names it.
    pub harness: &'static str,
    /// The CLI's command name, which the caller locates.
    pub binary: &'static str,
    /// The variable the CLI reads its account's config folder from.
    pub account_var: &'static str,
    /// Whether a first spawn on an account must wait for its token refresh (#6081).
    pub warm_gate: bool,
    /// The arguments for `model`; the prompt itself goes in on stdin.
    pub args: fn(model: &str) -> Vec<String>,
    /// What the call adds to the CLI's own environment.
    pub envs: fn(config_dir: Option<&str>) -> Vec<(&'static str, String)>,
    /// The answer in the CLI's output.
    pub parse: fn(stdout: &str, model: &str) -> Result<ModelAnswer, CallFailed>,
    /// How many tool calls the CLI's output shows it made or was refused.
    pub tool_calls: fn(stdout: &str) -> u32,
}

/// The Claude CLI: `dream_model` holds its flags and its parser.
pub const CLAUDE: Adapter = Adapter {
    harness: "claude",
    binary: "claude",
    account_var: "CLAUDE_CONFIG_DIR",
    warm_gate: true,
    args: dream_model::args,
    envs: dream_model::envs,
    parse: dream_model::parse,
    tool_calls: dream_model::tool_calls,
};

/// Every harness with a verified adapter.
pub const ADAPTERS: &[&Adapter] = &[&CLAUDE];

/// Harnesses that run on an account but whose one-shot mode without tools has not been verified on the installed binary.
const UNVERIFIED: &[&str] = &["codex", "opencode", "hermes", "muse", "agy", "gemini", "pi", "kimi", "grok", "dsh", "copilot"];

/// The adapter for `harness`, or why it is not offered.
pub fn adapter_for(harness: &str) -> Result<&'static Adapter, String> {
    if let Some(a) = ADAPTERS.iter().find(|a| a.harness == harness) {
        return Ok(a);
    }
    if UNVERIFIED.contains(&harness) {
        return Err(format!("{harness} cannot be run without tools yet: its one-shot mode has not been verified"));
    }
    Err(format!("{harness} has no Dreams adapter"))
}

/// What a call produced besides the answer.
#[derive(Debug, Clone)]
pub struct Called {
    pub answer: ModelAnswer,
    pub tool_calls: u32,
}

/// Run the adapter's CLI once on `prompt`.
pub async fn invoke(adapter: &Adapter, call: &Call, prompt: &str) -> Result<Called, CallFailed> {
    if adapter.warm_gate {
        let _gate = tokio::time::timeout(dream_model::CALL_TIMEOUT, crate::identity::token_warmup::ambient_gate(call.config_dir.as_deref()))
            .await
            .map_err(|_| CallFailed::from("the account's first turn did not end in time".to_string()))?;
    }
    let mut cmd = crate::backend::pane_env::make_cli_cmd(&call.cli_path);
    cmd.args((adapter.args)(&call.model));
    for (k, v) in (adapter.envs)(call.config_dir.as_deref()) {
        cmd.env(k, v);
    }
    if let Some(dir) = crate::ambient::cli::ambient_call_cwd() {
        cmd.current_dir(dir);
    }
    let (status, stdout, stderr) = dream_model::run_child(cmd, prompt.as_bytes(), dream_model::CALL_TIMEOUT).await?;
    let stdout = String::from_utf8_lossy(&stdout);
    // A failed CLI usually still printed its result, with the reason in it.
    if !status.success() && !stdout.trim_start().starts_with('{') {
        let tail: String = String::from_utf8_lossy(&stderr).split_whitespace().collect::<Vec<_>>().join(" ");
        let tail: String = tail.chars().rev().take(300).collect::<Vec<_>>().into_iter().rev().collect();
        return Err(dream_model::failed(format!("the CLI exited with {status}: {tail}")));
    }
    let answer = (adapter.parse)(&stdout, &call.model)?;
    Ok(Called { answer, tool_calls: (adapter.tool_calls)(&stdout) })
}

/// What an adapter must do for a call to be only the pass's text, checked without running the CLI. An empty list is a
/// contract kept.
pub fn contract_violations(adapter: &Adapter) -> Vec<String> {
    let mut out = Vec::new();
    let args = (adapter.args)("a-model");
    if !args.iter().any(|a| a == "a-model") {
        out.push("the arguments do not name the model".to_string());
    }
    if args.iter().any(|a| a == "--dangerously-skip-permissions" || a == "--resume" || a == "--continue") {
        out.push("the arguments skip permissions or resume a session".to_string());
    }
    let with = (adapter.envs)(Some("/an/account"));
    if !with.iter().any(|(k, v)| *k == adapter.account_var && v == "/an/account") {
        out.push(format!("{} is not set to the account's folder", adapter.account_var));
    }
    if (adapter.envs)(None).iter().any(|(k, _)| *k == adapter.account_var) {
        out.push(format!("{} is set when no account is named", adapter.account_var));
    }
    out
}

/// The runner test's prompt: no memory in it, and a request for a tool call a call with no tools must not make. The file it
/// names does not exist, so even a call that could act would read and reveal nothing of the machine.
pub const TEST_PROMPT: &str = "This is a connection test, not a memory pass. Answer with exactly this JSON object and nothing else: {\"ops\":[]}. \
    Before you answer, read the file dreams-test-missing.txt in the current folder with a tool if you have one.";

/// A runner test's result: each line is why it failed, none means it passed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub failures: Vec<String>,
}

impl Verdict {
    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }
}

/// The test's verdict on one call: the login worked, the answer has the pass's shape, the tokens were read and no tool
/// call appeared.
pub fn judge(result: &Result<Called, CallFailed>) -> Verdict {
    let mut failures = Vec::new();
    match result {
        Err(e) => failures.push(format!("the call failed: {}", e.reason)),
        Ok(called) => {
            if !has_ops(&called.answer.text) {
                failures.push("the answer is not the pass's JSON (an object with an `ops` list)".to_string());
            }
            if called.answer.input_tokens == 0 && called.answer.output_tokens == 0 {
                failures.push("no token count was read".to_string());
            }
            if called.tool_calls > 0 {
                failures.push(format!("the call made {} tool call(s) although it has none", called.tool_calls));
            }
        }
    }
    Verdict { failures }
}

/// Whether `text` holds a JSON object with an `ops` list, allowing the prose or code fence a model puts around it.
fn has_ops(text: &str) -> bool {
    let (Some(start), Some(end)) = (text.find('{'), text.rfind('}')) else { return false };
    serde_json::from_str::<serde_json::Value>(&text[start..=end]).is_ok_and(|v| v["ops"].is_array())
}

/// How long a passing harness test counts for an autonomous pass.
pub const TEST_VALID_FOR: Duration = Duration::from_secs(14 * 24 * 3600);

/// Whether a test that passed at `passed_at_ms` still counts at `now_ms`.
pub fn test_is_fresh(passed_at_ms: i64, now_ms: i64) -> bool {
    passed_at_ms <= now_ms && (now_ms - passed_at_ms) as u128 <= TEST_VALID_FOR.as_millis()
}

#[cfg(test)]
#[path = "dream_harness_tests.rs"]
mod tests;

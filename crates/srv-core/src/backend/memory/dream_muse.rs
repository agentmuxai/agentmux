// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Muse Code adapter for a Dreams call (SPEC_DREAMS_ANY_RUNNER §2.2). Checked on the installed binary (1.4.14-R7309.1, run
//! on a signed-in login, exit 0): `muse exec --json --preset empty` with the shell, write, web and user-input tools disabled,
//! no session log and `--approval-mode never`, in a scratch workspace, made no tool call and answered. Its output is one JSON
//! event per line. The failure of a run is in its own terminal event, not in the exit code, which stays 0.
//!
//! Two things in the output are the adapter's to handle: a reminder pass re-runs the answer, so the terminal text holds the
//! answer twice and only its first JSON value is the answer; and the usage event reports the tokens of every model call.

use std::path::Path;

use serde_json::Value;

use super::dream_harness::{Adapter, PromptIn, PROMPT_FILE};
use super::dream_model::failed;
use super::dream_runner::{CallFailed, ModelAnswer};

/// The adapter.
pub const MUSE: Adapter = Adapter {
    harness: "muse",
    binary: "muse",
    // Muse keeps muse/auth.json and its settings under XDG_CONFIG_HOME.
    account_var: "XDG_CONFIG_HOME",
    warm_gate: false,
    args,
    prompt: PromptIn::File(scratch_args),
    envs,
    parse,
    tool_calls,
};

/// The arguments for `model`: a headless run with every tool the harness can withhold withheld.
pub fn args(model: &str) -> Vec<String> {
    let mut out: Vec<String> = [
        "exec", "--json", "--preset", "empty", "--disable-shell", "--disable-write", "--disable-web-tools", "--disable-request-user-input",
        "--no-session-log", "--approval-mode", "never",
    ]
    .iter()
    .map(|a| a.to_string())
    .collect();
    if !model.trim().is_empty() {
        out.extend(["--model".to_string(), model.trim().to_string()]);
    }
    out
}

/// The scratch folder as the workspace, and the prompt file in it.
fn scratch_args(dir: &Path) -> Vec<String> {
    vec!["--workspace".to_string(), dir.display().to_string(), "--prompt-file".to_string(), dir.join(PROMPT_FILE).display().to_string()]
}

/// The environment the call adds to the CLI's own.
pub fn envs(config_dir: Option<&str>) -> Vec<(&'static str, String)> {
    let mut env = vec![("MUSE_NO_AUTO_UPDATE", "1".to_string()), ("TBH_DISABLE_TELEMETRY", "1".to_string())];
    if let Some(dir) = config_dir.filter(|d| !d.trim().is_empty()) {
        env.push(("XDG_CONFIG_HOME", dir.to_string()));
    }
    env
}

/// The events of the output, in order: the lines that are JSON objects with a `payload_type`.
fn events(stdout: &str) -> impl Iterator<Item = (String, Value)> + '_ {
    stdout.lines().map(str::trim).filter(|l| l.starts_with('{')).filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter_map(|mut v| {
        let kind = v["payload_type"].as_str()?.to_string();
        Some((kind, v["payload"].take()))
    })
}

/// The first JSON value of `text` as written, or all of it when it does not start with one.
fn first_value(text: &str) -> String {
    let t = text.trim();
    let mut values = serde_json::Deserializer::from_str(t).into_iter::<Value>();
    match values.next() {
        Some(Ok(_)) => t[..values.byte_offset()].to_string(),
        _ => t.to_string(),
    }
}

/// The answer in the run's events.
pub fn parse(stdout: &str, model: &str) -> Result<ModelAnswer, CallFailed> {
    let (mut tokens_in, mut tokens_out) = (0u64, 0u64);
    let mut end: Option<(bool, String)> = None;
    for (kind, p) in events(stdout) {
        match kind.as_str() {
            "run.usage" => {
                for m in p["models"].as_array().into_iter().flatten() {
                    tokens_in += m["input_tokens"].as_u64().unwrap_or(0);
                    tokens_out += m["output_tokens"].as_u64().unwrap_or(0);
                }
            }
            "run.terminal.completed" => end = Some((true, p["text"].as_str().unwrap_or_default().to_string())),
            "run.terminal.failed" => {
                let why = p["reason"].as_str().or_else(|| p["text"].as_str()).unwrap_or_default().to_string();
                end = Some((false, why));
            }
            _ => {}
        }
    }
    let Some((completed, text)) = end else { return Err(failed("Muse ended without a result".to_string())) };
    if !completed {
        let mut f = failed(if text.is_empty() { "Muse reported a failed run".to_string() } else { text });
        if !f.skip && (tokens_in > 0 || tokens_out > 0) {
            f.spent = Some(ModelAnswer { model: model.to_string(), input_tokens: tokens_in, output_tokens: tokens_out, ..Default::default() });
        }
        return Err(f);
    }
    // Plan quota, not dollars.
    Ok(ModelAnswer { text: first_value(&text), model: model.to_string(), account_id: String::new(), input_tokens: tokens_in, output_tokens: tokens_out, cost_usd: None })
}

/// How many tasks the run proposed that were not the model's own answer or a reminder: any other kind is taken for a tool call.
pub fn tool_calls(stdout: &str) -> u32 {
    events(stdout)
        .filter(|(kind, _)| kind == "task.lifecycle.proposed")
        .filter(|(_, p)| p["event"]["task_kind"].as_str().is_some_and(|k| !k.starts_with("model.") && !k.starts_with("reminder.")))
        .count() as u32
}

#[cfg(test)]
#[path = "dream_muse_tests.rs"]
mod tests;

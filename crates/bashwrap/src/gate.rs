// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `gate` subcommand: the PreToolUse hook of the agent's own tools (a shell, a write of a file, a fetch)
//! (docs/specs/SPEC_SENSITIVE_JEKT_TURN_GATE_2026_11_26.md §4A). It asks srv one question with the agent's own token: may this agent
//! make this call now. srv answers from the same gate as the MuxAPI calls, so an agent that a message AgentMux could not prove reached
//! is refused here, whatever it was told.
//!
//! - A refusal is the hook's `deny` with srv's words, which the agent sees as the tool's error.
//! - **No answer in time, or one that cannot be read:** under `enforce` the call is refused with "AgentMux did not answer; retry", so
//!   the agent retries instead of carrying on unchecked. Under `shadow`, and when it is not known that the gate is on `enforce`, the
//!   call goes ahead. Whether the gate is on `enforce` is what srv's last answer said, kept in a small file in the temp folder.
//! - **A hook input that cannot be read** (not a tool call, or one that names no tool) is refused under `enforce` in the same way; srv
//!   is still told, so that `shadow` counts it.
//! - The hook is written with `--enforcing` while the gate is on `enforce`, which makes the no-answer case a refusal whatever its file says.
//! - The hook never sends what a call writes or runs: its digest, and a short line that says what it is about.

use anyhow::Result;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::time::Duration;

use crate::mps_client::WpsClient;

const CHECK_PATH: &str = "/api/v1/agent/turn-gate/check";
/// How long srv has to answer before the call is treated as unanswered.
const ANSWER_WITHIN: Duration = Duration::from_secs(2);
/// What the agent is told when srv did not answer and the gate is on `enforce`.
pub const NO_ANSWER: &str = "AgentMux did not answer; retry";
/// What the agent is told when the hook cannot read which call is about to run and the gate is on `enforce`.
pub const UNREADABLE: &str = "AgentMux could not read this call; retry";
/// How much of a call's words are sent.
const SUMMARY_CHARS: usize = 160;
/// The fields of a tool's input that say what the call is about, in the order they are shown.
const SUMMARY_FIELDS: &[&str] = &["command", "file_path", "notebook_path", "url", "query"];

#[derive(Default, Deserialize)]
struct PreToolUse {
    #[serde(default)]
    tool_name: String,
    #[serde(default)]
    tool_input: Value,
    #[serde(default)]
    tool_use_id: String,
}

/// What the hook is started with.
#[derive(clap::Args)]
pub struct Args {
    /// The gate was on `enforce` when AgentMux wrote this hook into the agent's settings or command line. It is part of the hook's own
    /// command, which the agent's tools cannot change in a turn that has started, so it is what the hook knows of the mode when its
    /// own memory (a file in the temp folder, which they can) has been deleted or rewritten.
    #[arg(long)]
    pub enforcing: bool,
}

/// What srv said.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    Allow { enforcing: bool },
    Refuse { enforcing: bool, reason: String },
}

/// The call's input as one identifier: the same input is the same digest, whatever order its keys were written in.
pub fn digest_of(tool: &str, input: &Value) -> String {
    let mut hash = Sha256::new();
    hash.update(tool.as_bytes());
    hash.update([0]);
    hash.update(canonical(input).as_bytes());
    format!("{:x}", hash.finalize()).chars().take(32).collect()
}

fn canonical(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let sorted: std::collections::BTreeMap<&String, &Value> = map.iter().collect();
            let fields: Vec<String> = sorted.iter().map(|(key, v)| format!("{}:{}", Value::String((*key).clone()), canonical(v))).collect();
            format!("{{{}}}", fields.join(","))
        }
        Value::Array(items) => format!("[{}]", items.iter().map(canonical).collect::<Vec<_>>().join(",")),
        other => other.to_string(),
    }
}

/// The call in words: the tool and the fields of its input that say what it is about, cut short.
pub fn summary_of(tool: &str, input: &Value) -> String {
    let mut words = vec![tool.to_string()];
    for field in SUMMARY_FIELDS {
        if let Some(text) = input.get(*field).and_then(Value::as_str) {
            words.push(format!("{field}={text}"));
        }
    }
    words.join(" ").chars().map(|c| if c.is_control() { ' ' } else { c }).take(SUMMARY_CHARS).collect()
}

/// The hook's stdout for what srv said, and for no answer. `enforcing_before` is what the last answer said about the gate.
pub fn response_for(answer: Option<Answer>, enforcing_before: bool) -> Value {
    match answer {
        Some(Answer::Allow { .. }) => json!({}),
        Some(Answer::Refuse { reason, .. }) => deny(&reason),
        None if enforcing_before => deny(NO_ANSWER),
        None => json!({}),
    }
}

fn deny(reason: &str) -> Value {
    json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": reason } })
}

/// Read srv's reply: `None` when it cannot be read.
pub fn read_answer(reply: &Value) -> Option<Answer> {
    let enforcing = reply.get("enforcing")?.as_bool()?;
    match reply.get("verdict")?.as_str()? {
        "allow" => Some(Answer::Allow { enforcing }),
        "refuse" => Some(Answer::Refuse { enforcing, reason: reply.get("reason").and_then(Value::as_str).unwrap_or(NO_ANSWER).to_string() }),
        _ => None,
    }
}

/// Where the last answer's mode is kept, by agent.
fn mode_file() -> std::path::PathBuf {
    let who = std::env::var("AGENTMUX_AGENT_ID").unwrap_or_default();
    let who: String = who.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(64).collect();
    std::env::temp_dir().join(format!("agentmux-turn-gate-{who}.mode"))
}

fn enforcing_before() -> bool {
    std::fs::read_to_string(mode_file()).is_ok_and(|text| text.trim() == "enforce")
}

fn remember(enforcing: bool) {
    let _ = std::fs::write(mode_file(), if enforcing { "enforce" } else { "other" });
}

/// Ask srv, and the hook's stdout for what came back.
async fn decide(stdin_payload: &str, enforcing_by_command: bool) -> Value {
    let call = serde_json::from_str::<PreToolUse>(stdin_payload).ok().filter(|call| !call.tool_name.is_empty());
    let unreadable = call.is_none();
    let before = enforcing_by_command || enforcing_before();
    let answer = ask(&call.unwrap_or_default()).await;
    if let Some(Answer::Allow { enforcing } | Answer::Refuse { enforcing, .. }) = &answer {
        remember(*enforcing);
    }
    if unreadable && before {
        return deny(UNREADABLE);
    }
    response_for(answer, before)
}

async fn ask(call: &PreToolUse) -> Option<Answer> {
    let client = WpsClient::from_env()?;
    let token = std::env::var("AGENTMUX_AGENT_TOKEN").ok();
    let body = json!({ "tool": call.tool_name, "id": call.tool_use_id, "digest": digest_of(&call.tool_name, &call.tool_input), "summary": summary_of(&call.tool_name, &call.tool_input) });
    let reply = client.post_json(CHECK_PATH, token.as_deref(), &body, ANSWER_WITHIN).await.ok()?;
    read_answer(&reply)
}

pub async fn run(args: Args) -> Result<()> {
    let mut buf = String::new();
    std::io::stdin().read_to_string(&mut buf)?;
    let response = decide(&buf, args.enforcing).await;
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout, "{response}")?;
    Ok(())
}

#[cfg(test)]
#[path = "gate_tests.rs"]
mod tests;

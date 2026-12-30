// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a Claude Code session holds that ends with its process and that no background shell row shows: subagents,
//! workflows and other tasks the CLI lists as live, and timers set inside the session. An idle agent that has any is
//! not stopped (`server::agent_lifecycle`), for at most [`KEEPS_FOR_MS`].
//!
//! Read from the agent's own stream:
//! - `system` `background_tasks_changed` is the CLI's whole list of live tasks. Shells (`local_bash`, which `Monitor`
//!   is too) are left to [`super::background_set`], which checks their processes.
//! - A `ScheduleWakeup` call holds until its time; a `CronCreate` call for the whole limit (which jobs are still
//!   set is not on the stream).
//!
//! Only Claude Code's persistent sessions say this. Other harnesses give no way to know, so nothing is held for them.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use serde_json::Value;

/// The longest a task or a timer keeps its agent from being stopped: as long as a background shell does.
pub const KEEPS_FOR_MS: u64 = 4 * 60 * 60 * 1000;
/// A wake-up fires a little after its time.
const WAKE_GRACE_MS: u64 = 60_000;

#[derive(Debug, Default)]
struct Held {
    /// The id of each listed task that is not a shell, and when it started (or was first listed).
    tasks: Vec<(String, u64)>,
    /// When a `ScheduleWakeup` is due, `0` for none.
    wake_at: u64,
    /// When the latest `CronCreate` was called, `0` for none.
    cron_at: u64,
}

static HELD: LazyLock<Mutex<HashMap<String, Held>>> = LazyLock::new(Default::default);

fn held() -> std::sync::MutexGuard<'static, HashMap<String, Held>> {
    HELD.lock().unwrap_or_else(|e| e.into_inner())
}

/// A new process for `block_id`: what the last one held is gone with it.
pub fn forget(block_id: &str) {
    held().remove(block_id);
}

/// One parsed line of the agent's stdout.
pub fn note_stream_line(block_id: &str, line: &Value, now_ms: u64) {
    match line.get("type").and_then(Value::as_str) {
        Some("system") => note_task_list(block_id, line, now_ms),
        Some("assistant") => note_timers(block_id, line, now_ms),
        _ => {}
    }
}

fn note_task_list(block_id: &str, line: &Value, now_ms: u64) {
    if line.get("subtype").and_then(Value::as_str) != Some("background_tasks_changed") {
        return;
    }
    let Some(tasks) = line.get("tasks").and_then(Value::as_array) else { return };
    let mut all = held();
    let entry = all.entry(block_id.to_string()).or_default();
    let others = tasks
        .iter()
        .filter(|t| t.get("task_type").and_then(Value::as_str) != Some("local_bash"))
        .map(|t| {
            let id = t.get("task_id").and_then(Value::as_str).unwrap_or_default().to_string();
            // Each list replaces the last: a task with no start time keeps the one it was first seen at.
            let seen = entry.tasks.iter().find(|(held, _)| *held == id).map(|(_, at)| *at);
            let started = t.get("start_time").and_then(Value::as_u64).or(seen).unwrap_or(now_ms);
            (id, started)
        })
        .collect();
    entry.tasks = others;
}

fn note_timers(block_id: &str, line: &Value, now_ms: u64) {
    let Some(content) = line.pointer("/message/content").and_then(Value::as_array) else { return };
    for call in content.iter().filter(|c| c.get("type").and_then(Value::as_str) == Some("tool_use")) {
        let input = call.get("input");
        match call.get("name").and_then(Value::as_str) {
            Some("ScheduleWakeup") => {
                let stop = input.and_then(|i| i.get("stop")).and_then(Value::as_bool) == Some(true);
                let delay = input.and_then(|i| i.get("delaySeconds")).and_then(Value::as_f64).unwrap_or(0.0);
                // The CLI keeps a wake-up between one minute and one hour away.
                let wake_at = if stop { 0 } else { now_ms + (delay.clamp(60.0, 3600.0) as u64) * 1000 + WAKE_GRACE_MS };
                held().entry(block_id.to_string()).or_default().wake_at = wake_at;
            }
            Some("CronCreate") => held().entry(block_id.to_string()).or_default().cron_at = now_ms,
            _ => {}
        }
    }
}

/// Why the session in `block_id` holds something a stop would end, if it does.
pub fn keeps_awake(block_id: &str, now_ms: u64) -> Option<&'static str> {
    let held = held();
    let held = held.get(block_id)?;
    if held.tasks.iter().any(|(_, started)| now_ms.saturating_sub(*started) < KEEPS_FOR_MS) {
        return Some("runs a background subagent or workflow");
    }
    let timer = held.wake_at > now_ms || (held.cron_at > 0 && now_ms.saturating_sub(held.cron_at) < KEEPS_FOR_MS);
    timer.then_some("has a timer set in its session")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const T: u64 = 1_800_000_000_000;

    fn list(tasks: Value) -> Value {
        json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": tasks })
    }

    fn call(name: &str, input: Value) -> Value {
        json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "name": name, "input": input }] } })
    }

    #[test]
    fn a_listed_subagent_or_workflow_keeps_the_agent_until_it_leaves_the_list_or_the_limit_passes() {
        for kind in ["local_agent", "local_workflow"] {
            let block = format!("isw-{kind}");
            note_stream_line(&block, &list(json!([{ "task_id": "a1", "task_type": kind, "start_time": T }])), T);
            assert!(keeps_awake(&block, T + 60_000).is_some(), "{kind}");
            assert!(keeps_awake(&block, T + KEEPS_FOR_MS).is_none(), "{kind}: not for good");
            note_stream_line(&block, &list(json!([])), T + 90_000);
            assert!(keeps_awake(&block, T + 90_000).is_none(), "{kind}: it ended");
        }
    }

    #[test]
    fn a_task_listed_without_a_start_time_is_timed_from_when_it_was_first_listed() {
        let agent = json!({ "task_id": "a1", "task_type": "local_agent" });
        note_stream_line("isw-untimed", &list(json!([agent.clone()])), T);
        note_stream_line("isw-untimed", &list(json!([agent, { "task_id": "b1", "task_type": "local_bash" }])), T + KEEPS_FOR_MS - 1);
        assert!(keeps_awake("isw-untimed", T + KEEPS_FOR_MS).is_none(), "a later list does not restart the limit");
    }

    #[test]
    fn a_listed_shell_is_left_to_the_background_shell_rule() {
        note_stream_line("isw-shell", &list(json!([{ "task_id": "b1", "task_type": "local_bash", "start_time": T }])), T);
        assert!(keeps_awake("isw-shell", T).is_none());
    }

    #[test]
    fn a_wake_up_keeps_the_agent_until_it_is_due_and_stopping_the_loop_ends_that() {
        note_stream_line("isw-wake", &call("ScheduleWakeup", json!({ "delaySeconds": 1200 })), T);
        assert!(keeps_awake("isw-wake", T + 1_200_000).is_some());
        assert!(keeps_awake("isw-wake", T + 1_200_000 + WAKE_GRACE_MS).is_none());
        note_stream_line("isw-wake", &call("ScheduleWakeup", json!({ "delaySeconds": 1200 })), T);
        note_stream_line("isw-wake", &call("ScheduleWakeup", json!({ "stop": true })), T);
        assert!(keeps_awake("isw-wake", T).is_none());
    }

    #[test]
    fn a_session_cron_keeps_the_agent_for_the_limit_and_a_new_process_holds_nothing() {
        note_stream_line("isw-cron", &call("CronCreate", json!({ "cron": "0 * * * *", "prompt": "look" })), T);
        assert!(keeps_awake("isw-cron", T + KEEPS_FOR_MS - 1).is_some());
        assert!(keeps_awake("isw-cron", T + KEEPS_FOR_MS).is_none());
        forget("isw-cron");
        assert!(keeps_awake("isw-cron", T).is_none());
    }

    #[test]
    fn a_tool_that_sets_no_timer_holds_nothing() {
        note_stream_line("isw-other", &call("Bash", json!({ "command": "ls" })), T);
        note_stream_line("isw-other", &call("mcp__agentmux__Schedule", json!({ "action": "create" })), T);
        assert!(keeps_awake("isw-other", T).is_none());
    }
}

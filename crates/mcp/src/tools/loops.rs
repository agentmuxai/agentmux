// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! In-process prompt loops (Loop, LoopStop, LoopList).

use super::*;

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    match name {
        "Loop" => run_loop(arguments, cx).await,
        "LoopStop" => run_loop_stop(arguments, cx).await,
        "LoopList" => run_loop_list(arguments, cx).await,
        _ => Err(not_in_family()),
    }
}

/// A loop is a timer in this process: where the process ends with the turn, it would fire only until then.
fn refuse_in_one_turn(one_turn: bool) -> Result<()> {
    if one_turn {
        anyhow::bail!(
            "`every` doesn't work for this agent: its tool process ends with each turn, so the loop would end with this \
             one. Use `cron` instead, which AgentMux keeps (at most every 15 minutes for an agent's trigger)."
        );
    }
    Ok(())
}

async fn run_loop(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    refuse_in_one_turn(crate::self_keys::one_turn_process())?;
    let ToolCtx { local_url, auth_key, client, loops, loop_counter, .. } = *cx;
    let prompt = arguments
        .get("prompt")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: prompt"))?
        .to_string();

    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }

    let self_id = std::env::var("AGENTMUX_AGENT_ID")
        .ok()
        .filter(|s| !s.is_empty());
    let target = arguments
        .get("to")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or_else(|| self_id.clone())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "no loop target: pass `to`, or ensure AGENTMUX_AGENT_ID is set for a self-loop"
            )
        })?;

    let interval_str = arguments
        .get("interval")
        .and_then(|v| v.as_str())
        .unwrap_or("10m")
        .to_string();
    let interval = parse_interval(&interval_str)?;
    let immediate = arguments
        .get("immediate")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let max_iterations: Option<u64> = arguments
        .get("max_iterations")
        .and_then(|v| v.as_u64())
        .filter(|&n| n > 0);

    let n = loop_counter.fetch_add(1, Ordering::Relaxed) + 1;
    let loop_id = format!("loop-{n}");

    let interval_display = format_duration(interval);
    let fire_count = Arc::new(AtomicU64::new(0));
    let handle = LoopTask {
        client: client.clone(),
        local_url: local_url.to_string(),
        auth_key: auth_key.to_string(),
        source: self_id,
        target: target.clone(),
        prompt: prompt.clone(),
        interval,
        immediate,
        max_iterations,
        fire_count: Arc::clone(&fire_count),
    }
    .spawn();

    let started_at = agentmux_common::time::now_secs_u64();

    loops.lock().unwrap().insert(loop_id.clone(), LoopEntry {
        handle,
        prompt,
        target: target.clone(),
        interval_secs: interval.as_secs(),
        max_iterations,
        fire_count,
        started_at,
    });

    let cap_note = match max_iterations {
        Some(n) => format!(", auto-stops after {n} fires"),
        None => String::new(),
    };
    Ok(format!(
        "Started {loop_id}: injecting to '{target}' every {interval_display}{cap_note}\
         {}. Stop it with Schedule action \"delete\" and id {loop_id}; Schedule action \"list\" shows them all.",
        if immediate { ", first run now" } else { "" }
    ))
}

/// What a running loop needs: it injects `prompt` to `target` every `interval`.
struct LoopTask {
    client: reqwest::Client,
    local_url: String,
    auth_key: String,
    source: Option<String>,
    target: String,
    prompt: String,
    interval: Duration,
    immediate: bool,
    max_iterations: Option<u64>,
    fire_count: Arc<AtomicU64>,
}

impl LoopTask {
    /// Starts the loop: a first wait unless `immediate`, then a fire per interval until the cap.
    fn spawn(self) -> JoinHandle<()> {
        let url = format!("{}/agentmux/reactive/inject", self.local_url.trim_end_matches('/'));
        tokio::spawn(async move {
            if !self.immediate {
                tokio::time::sleep(self.interval).await;
            }
            loop {
                crate::self_keys::refresh_if_stale(&self.client, &self.local_url, &self.auth_key).await;
                let req = signed_jekt(self.source.clone(), &self.target, &self.prompt);
                let _ = self
                    .client
                    .post(&url)
                    .header(AUTH_KEY_HEADER, &self.auth_key)
                    .json(&req)
                    .send()
                    .await;
                let fired = self.fire_count.fetch_add(1, Ordering::Relaxed) + 1;
                if let Some(max) = self.max_iterations {
                    if fired >= max {
                        break;
                    }
                }
                tokio::time::sleep(self.interval).await;
            }
        })
    }
}

async fn run_loop_stop(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { loops, .. } = *cx;
    let loop_id = arguments
        .get("loop_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: loop_id"))?;

    let removed = loops.lock().unwrap().remove(loop_id);
    match removed {
        Some(entry) => {
            entry.handle.abort();
            Ok(format!(
                "stopped {loop_id} (fired {} time(s))",
                entry.fire_count.load(Ordering::Relaxed)
            ))
        }
        None => Ok(format!("{loop_id} was not running (unknown or already stopped)")),
    }
}

async fn run_loop_list(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { loops, .. } = *cx;
    let wanted = arguments.get("id").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    let reg = loops.lock().unwrap();
    if let Some(id) = wanted {
        return Ok(match reg.get(id) {
            Some(entry) => loop_line(id, entry),
            None => format!("No loop {id} is running in this session."),
        });
    }
    if reg.is_empty() {
        return Ok("No loops running in this session.".to_string());
    }
    let mut lines = vec![format!("{} loop(s) in this session:", reg.len())];
    lines.extend(reg.iter().map(|(id, entry)| loop_line(id, entry)));
    Ok(lines.join("\n"))
}

/// One loop as `list` shows it.
fn loop_line(id: &str, entry: &LoopEntry) -> String {
    let fired = entry.fire_count.load(Ordering::Relaxed);
    let status = match entry.max_iterations {
        Some(max) if fired >= max => format!("DONE ({fired}/{max})"),
        Some(max) => format!("running ({fired}/{max})"),
        None => format!("running ({fired} fired, unlimited)"),
    };
    let interval = format_duration(Duration::from_secs(entry.interval_secs));
    let prompt_preview: String = entry.prompt.chars().take(60).collect();
    let age_secs = agentmux_common::time::now_secs_u64().saturating_sub(entry.started_at);
    format!("  {id}  every={interval}  to='{}'  status={status}  age={age_secs}s  prompt='{prompt_preview}'", entry.target)
}

#[cfg(test)]
mod one_turn_tests {
    use super::*;

    #[test]
    fn a_loop_is_refused_where_the_process_ends_with_the_turn() {
        let said = refuse_in_one_turn(true).unwrap_err().to_string();
        assert!(said.contains("cron") && said.contains("15 minutes"), "{said}");
        assert!(refuse_in_one_turn(false).is_ok());
    }
}

#[cfg(test)]
mod call_tests;

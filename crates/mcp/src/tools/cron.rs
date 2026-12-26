// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Scheduled prompts (Cron*).

use super::*;

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    match name {
        "CronCreate" => run_cron_create(arguments, cx).await,
        "CronDelete" => run_cron_delete(arguments, cx).await,
        "CronList" => run_cron_list(arguments, cx).await,
        "CronPause" => run_cron_pause(arguments, cx).await,
        "CronResume" => run_cron_resume(arguments, cx).await,
        "CronHistory" => run_cron_history(arguments, cx).await,
        "CronRunNow" => run_cron_run_now(arguments, cx).await,
        "CronReport" => run_cron_report(arguments, cx).await,
        _ => Err(not_in_family()),
    }
}

/// The definition of a job that runs a drone (`Schedule` create with `drone_id`): the drone is the action, and the trigger is a cron
/// schedule or an event. What starts a run is read by the drone as `{{trigger.*}}`.
fn drone_job_body(arguments: &Value) -> Result<Value> {
    let text = |key: &str| arguments.get(key).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
    let drone_id = text("drone_id").ok_or_else(|| anyhow::anyhow!("missing required parameter: drone_id"))?;
    let name = text("name").ok_or_else(|| anyhow::anyhow!("missing required parameter: name"))?;
    let trigger = match (text("expression"), arguments.get("event").filter(|v| v.is_object())) {
        (Some(cron), None) => {
            let mut t = serde_json::json!({ "kind": "cron", "cron": cron });
            // Without one, srv reads the schedule in the person's zone.
            if let Some(tz) = text("tz") {
                t["tz"] = serde_json::json!(tz);
            }
            t
        }
        (None, Some(event)) => {
            let mut t = event.clone();
            t["kind"] = serde_json::json!("event");
            t
        }
        _ => anyhow::bail!("Schedule create with drone_id needs exactly one of cron or event"),
    };
    let mut body = serde_json::json!({
        "jobVersion": 1,
        "name": name,
        "trigger": trigger,
        "action": { "kind": "drone", "drone_id": drone_id },
    });
    if let Some(policy) = arguments.get("policy").filter(|v| v.is_object()) {
        body["policy"] = policy.clone();
    }
    Ok(body)
}

async fn run_drone_job_create(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, client, .. } = *cx;
    let body = drone_job_body(arguments)?;
    let url = format!("{}/agentmux/jobs", local_url.trim_end_matches('/'));
    let resp = client.post(&url).header(AUTH_KEY_HEADER, auth_key).json(&body).send().await
        .map_err(|e| anyhow::anyhow!("cron create request failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("Schedule create failed: HTTP {status} — {text}");
    }
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let job = &v["job"];
    let notes: String = v["notes"].as_array().into_iter().flatten().filter_map(|n| n.as_str()).map(|n| format!("\nNote: {n}")).collect();
    let drone_id = v["drone_id"].as_str().or_else(|| body["action"]["drone_id"].as_str()).unwrap_or("?");
    let drone_name = v["drone_name"].as_str().filter(|s| !s.is_empty()).unwrap_or(drone_id);
    let trigger_id = v["trigger_id"].as_str().or_else(|| job["id"].as_str()).unwrap_or("?");
    Ok(format!(
        "Added trigger '{}' to drone '{}' (trigger id={}, drone id={})\nRuns drone {}\nTrigger: {}\nNext fire: {}{notes}",
        job["name"].as_str().unwrap_or("?"),
        drone_name,
        trigger_id,
        drone_id,
        drone_id,
        job["trigger_kind"].as_str().or_else(|| body["trigger"]["kind"].as_str()).unwrap_or("?"),
        job["next_fire"].as_str().unwrap_or("none (an event starts it)"),
    ))
}

async fn run_cron_create(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    if arguments.get("drone_id").is_some() {
        return run_drone_job_create(arguments, cx).await;
    }
    let name = arguments.get("name").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: name"))?;
    let expression = arguments.get("expression").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: expression"))?;
    let prompt = arguments.get("prompt").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: prompt"))?;
    let target = arguments.get("to").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: to (target agent id)"))?;
    let max_fires = arguments.get("max_fires").and_then(|v| v.as_i64()).filter(|&n| n > 0);
    let max_age_secs = arguments.get("max_age_secs").and_then(|v| v.as_i64()).filter(|&n| n > 0);
    let catch_up = arguments.get("catch_up").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    let tz = arguments.get("tz").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    let policy = arguments.get("policy").filter(|v| v.is_object());
    let template = arguments.get("template").filter(|v| !v.is_null());
    let params = arguments.get("params").filter(|v| v.is_object());
    let self_id = std::env::var("AGENTMUX_AGENT_ID").ok().filter(|s| !s.is_empty()).unwrap_or_default();
    // Identity M3 (spec §5.4): resolve the target while the author is
    // present; the job then fires by uid, never by resolving a name.
    let target_uid = resolve_agent_name_at_boundary(&client, local_url, auth_key, target).await?;

    let url = format!("{}/agentmux/jobs", local_url.trim_end_matches('/'));
    let body = serde_json::json!({
        "name": name, "expression": expression, "prompt": prompt,
        "target": target, "target_uid": target_uid.unwrap_or_default(),
        "created_by": self_id, "max_fires": max_fires,
        "max_age_secs": max_age_secs, "catch_up": catch_up,
        "tz": tz, "policy": policy, "template": template, "params": params,
    });
    let resp = client.post(&url).header(AUTH_KEY_HEADER, auth_key).json(&body).send().await
        .map_err(|e| anyhow::anyhow!("cron create request failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("Schedule create failed: HTTP {status} — {text}");
    }
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let job = &v["job"];
    // What srv changed in the request: a cap clamped to the default, a timeout added.
    let notes: String = v["notes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| n.as_str())
        .map(|n| format!("\nNote: {n}"))
        .collect();
    let drone_id = v["drone_id"].as_str().unwrap_or("?");
    let trigger_id = v["trigger_id"].as_str().or_else(|| job["id"].as_str()).unwrap_or("?");
    Ok(format!(
        "Created one-step drone '{}' (drone id={}, trigger id={})\nSends the prompt to {}\nExpression: {} {}\nNext fire: {}{notes}",
        job["name"].as_str().unwrap_or(name),
        drone_id,
        trigger_id,
        target,
        expression,
        job["tz"].as_str().unwrap_or("UTC"),
        job["next_fire"].as_str().unwrap_or("unknown"),
    ))
}

async fn run_cron_delete(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let id = arguments.get("id").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: id"))?;
    let url = format!("{}/agentmux/jobs/{}", local_url.trim_end_matches('/'), id);
    let resp = client.delete(&url).header(AUTH_KEY_HEADER, auth_key).send().await
        .map_err(|e| anyhow::anyhow!("cron delete request failed: {e}"))?;
    let status = resp.status();
    if status.as_u16() == 404 {
        return Ok(format!("Trigger '{id}' not found (already deleted or wrong id)"));
    }
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("Schedule delete failed: HTTP {status} — {text}");
    }
    Ok(format!("Deleted trigger {id}"))
}

/// The most of a run's summary `list` shows; `history`, or `list` with an `id`, gives it whole.
const LIST_SUMMARY_CHARS: usize = 120;

/// A job's last run for `list`, its summary cut short unless the job was asked for by `id`.
fn last_run_line(run: &serde_json::Value, whole: bool) -> String {
    let summary = run["summary"].as_str().unwrap_or("");
    if whole || summary.chars().count() <= LIST_SUMMARY_CHARS {
        return run_brief(run);
    }
    let mut cut = run.clone();
    cut["summary"] = serde_json::Value::String(format!("{}…", summary.chars().take(LIST_SUMMARY_CHARS).collect::<String>()));
    run_brief(&cut)
}

async fn run_cron_list(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let url = format!("{}/agentmux/jobs", local_url.trim_end_matches('/'));
    let resp = client.get(&url).header(AUTH_KEY_HEADER, auth_key).send().await
        .map_err(|e| anyhow::anyhow!("cron list request failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("Schedule list failed: HTTP {status} — {text}");
    }
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let jobs = v["jobs"].as_array().cloned().unwrap_or_default();
    // Pause all: the operator's switch over every job.
    let paused_all = v.get("paused_all").filter(|p| p.is_object()).map(|p| {
        format!(
            "The operator paused every trigger (Pause all, {}): scheduled fires are skipped and run_now is refused until they resume them.",
            ago(p["set_at_ms"].as_i64().unwrap_or(0))
        )
    });
    if jobs.is_empty() {
        return Ok(paused_all.map(|p| format!("{p}
No drone triggers configured.")).unwrap_or_else(|| "No drone triggers configured.".to_string()));
    }
    let flag = |k: &str| arguments.get(k).and_then(serde_json::Value::as_bool).unwrap_or(false);
    let (all, mine) = (flag("all"), flag("mine"));
    let id = arguments.get("id").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    let enabled = |j: &serde_json::Value| j["enabled"].as_bool().unwrap_or(false);
    let yours = |j: &serde_json::Value| j["mine"].as_bool().unwrap_or(false);
    let shown: Vec<&serde_json::Value> = jobs
        .iter()
        .filter(|j| match id {
            Some(id) => j["id"].as_str() == Some(id),
            None if mine => yours(j),
            None => all || enabled(j),
        })
        .collect();
    // By default the paused ones are only counted: there are far more of them than anyone is looking for.
    let hidden = (id.is_none() && !mine && !all).then(|| jobs.iter().filter(|j| !enabled(j)).collect::<Vec<_>>()).filter(|h| !h.is_empty());
    let mut lines: Vec<String> = paused_all.into_iter().collect();
    lines.push(match (shown.len(), id) {
        (0, Some(id)) => format!("No drone trigger has the id {id}."),
        (0, None) if mine => format!("None of the {} drone trigger(s) is yours.", jobs.len()),
        (0, None) => "No enabled drone triggers.".to_string(),
        (n, _) => format!("{n} drone trigger(s):"),
    });
    for j in shown {
        let status_str = if j["enabled"].as_bool().unwrap_or(false) {
            "enabled".to_string()
        } else {
            match j["paused_reason"].as_str().map(str::trim).filter(|r| !r.is_empty()) {
                Some(reason) => format!("paused: {reason}"),
                None => "paused".to_string(),
            }
        };
        let next = j["next_fire"].as_str().unwrap_or("—");
        let fires = j["fire_count"].as_i64().unwrap_or(0);
        let max = j["max_fires"].as_i64().map(|n| format!("/{n}")).unwrap_or_default();
        let age_bound = j["expires_in_secs"].as_i64().map(|n| format!("  expires_in={n}s")).unwrap_or_default();
        let last = j.get("last_run").filter(|r| r.is_object()).map(|r| last_run_line(r, id.is_some())).unwrap_or_else(|| "none".to_string());
        // A cap skips its runs today; they resume at the operator's midnight.
        let over_cap = j["over_cap"].as_str().map(|c| format!("  OVER CAP TODAY ({c})")).unwrap_or_default();
        // Scheduled fires that reached no one (not counted in fires=), and why the last did
        let missed = match j["missed_count"].as_i64().unwrap_or(0) {
            0 => String::new(),
            n => format!("  missed={n} ({})", j["last_miss_reason"].as_str().unwrap_or("")),
        };
        let drone_id = j["drone_id"].as_str().unwrap_or("");
        let drone_name = j["drone_name"].as_str().unwrap_or("");
        let drone_label = if !drone_name.is_empty() {
            drone_name.to_string()
        } else if !drone_id.is_empty() {
            format!("{drone_id} (drone missing)")
        } else {
            "(drone missing)".to_string()
        };
        lines.push(format!(
            "  {}  {}  [{}]  drone={drone_label}  fires={fires}{max}{missed}{over_cap}  next={}  expr='{}'{age_bound}\n      last run: {last}",
            j["id"].as_str().unwrap_or("?"),
            j["name"].as_str().unwrap_or("?"),
            status_str,
            next,
            j["expression"].as_str().unwrap_or("?"),
        ));
    }
    if let Some(hidden) = hidden {
        let of_yours = hidden.iter().filter(|j| yours(j)).count();
        lines.push(format!(
            "{} paused trigger(s) not shown ({of_yours} yours): list with all: true, or mine: true for yours.",
            hidden.len()
        ));
    }
    Ok(lines.join("\n"))
}

async fn run_cron_pause(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let id = arguments.get("id").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: id"))?;
    cron_set_enabled(client, local_url, auth_key, id, "pause").await
}

async fn run_cron_resume(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let id = arguments.get("id").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: id"))?;
    cron_set_enabled(client, local_url, auth_key, id, "resume").await
}

async fn run_cron_history(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let id = arguments.get("id").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: id"))?;
    let limit = arguments.get("limit").and_then(|v| v.as_i64()).filter(|&n| n > 0).unwrap_or(20);
    let url = format!("{}/agentmux/jobs/{}/runs?limit={limit}", local_url.trim_end_matches('/'), id);
    let resp = client.get(&url).header(AUTH_KEY_HEADER, auth_key).send().await
        .map_err(|e| anyhow::anyhow!("cron history request failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("Schedule history failed: HTTP {status} — {text}");
    }
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let runs = v["runs"].as_array().cloned().unwrap_or_default();
    if runs.is_empty() {
        return Ok(format!("No runs recorded for trigger {id}."));
    }
    let mut lines = vec![format!("{} run(s) of trigger {id}, newest first:", runs.len())];
    lines.extend(runs.iter().map(|r| format!("  {}", run_brief(r))));
    Ok(lines.join("\n"))
}

async fn run_cron_run_now(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let id = arguments.get("id").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: id"))?;
    let url = format!("{}/agentmux/jobs/{}/run", local_url.trim_end_matches('/'), id);
    let resp = client.post(&url).header(AUTH_KEY_HEADER, auth_key).json(&serde_json::json!({})).send().await
        .map_err(|e| anyhow::anyhow!("cron run_now request failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if status.as_u16() == 404 {
        return Ok(format!("Trigger '{id}' not found"));
    }
    if !status.is_success() {
        anyhow::bail!("Schedule run_now failed: HTTP {status} — {text}");
    }
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let run_id = v["run_id"].as_str().unwrap_or("(not recorded)");
    match v["outcome"].as_str().unwrap_or("failed") {
        "delivered" => Ok(format!("Ran trigger {id} now: delivered (run {run_id})")),
        other => Ok(format!(
            "Ran trigger {id} now: {other} (run {run_id}){}",
            v["error"].as_str().map(|e| format!(" — {e}")).unwrap_or_default()
        )),
    }
}

async fn run_cron_report(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let run_id = arguments.get("run_id").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: run_id (from the line that ends the scheduled prompt)"))?;
    let outcome = arguments.get("outcome").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: outcome (ok, findings or failed)"))?;
    let summary = arguments.get("summary").and_then(|v| v.as_str()).unwrap_or("");
    let links = arguments.get("links").cloned().unwrap_or(serde_json::Value::Null);
    let url = format!("{}/agentmux/jobs/runs/{}/report", local_url.trim_end_matches('/'), run_id);
    let body = serde_json::json!({ "outcome": outcome, "summary": summary, "links": links });
    let resp = client.post(&url).header(AUTH_KEY_HEADER, auth_key).json(&body).send().await
        .map_err(|e| anyhow::anyhow!("cron report request failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("Schedule report failed: HTTP {status} — {text}");
    }
    Ok(format!("Reported run {run_id}: {outcome}"))
}

/// One run on one line: state (and reason), outcome, when, cost, summary.
fn run_brief(r: &serde_json::Value) -> String {
    let s = |k: &str| r[k].as_str().unwrap_or("");
    // A run that ended while waiting keeps `pending`: its end time says it waits no more (srv's `ended_pending`).
    let mut state = match s("state") {
        "pending" if r["ended_at_ms"].is_i64() => (if s("reason") == "expired" { "missed" } else { "skipped" }).to_string(),
        other => other.to_string(),
    };
    if !s("reason").is_empty() {
        state = format!("{state} ({})", s("reason"));
    }
    let skips = r["skip_count"].as_i64().filter(|&n| n > 1).map(|n| format!(" x{n}")).unwrap_or_default();
    let when = r["scheduled_for_ms"].as_i64().or_else(|| r["started_at_ms"].as_i64()).map(ago).unwrap_or_default();
    let cost = match (r["cost_known"].as_bool(), r["cost_usd"].as_f64()) {
        (Some(true), Some(c)) => format!("  ${c:.2}{}", if r["cost_partial"].as_bool() == Some(true) { " (partial)" } else { "" }),
        _ => String::new(),
    };
    let summary = if s("summary").is_empty() { String::new() } else { format!("  \"{}\"", s("summary")) };
    // Only when it isn't ok: an interrupted run must not read like an
    // ordinary unreported one.
    let infra = match s("infra") {
        "" | "ok" => String::new(),
        other => format!("  infra={other}"),
    };
    format!("{}  {state}{skips}{infra}  outcome={}  {when}{cost}{summary}", s("id"), s("outcome"))
}

/// A ms epoch relative to now: "12 min ago", "in 3 h".
fn ago(ms: i64) -> String {
    let diff = agentmux_common::time::now_ms() - ms;
    let mins = diff.abs() / 60_000;
    let span = match mins {
        0 => return "just now".to_string(),
        m if m < 120 => format!("{m} min"),
        m if m < 48 * 60 => format!("{} h", m / 60),
        m => format!("{} d", m / (24 * 60)),
    };
    if diff >= 0 { format!("{span} ago") } else { format!("in {span}") }
}

#[cfg(test)]
mod call_tests;

#[cfg(test)]
mod tests {
    use super::{drone_job_body, run_brief};
    use serde_json::json;

    #[test]
    fn a_drone_job_is_a_definition_with_the_drone_as_its_action_and_one_trigger() {
        let cron = drone_job_body(&json!({ "drone_id": " d1 ", "name": "Morning", "expression": "0 9 * * 1-5", "tz": "Europe/Berlin", "policy": { "overlap": "skip" } })).unwrap();
        assert_eq!(cron["jobVersion"], 1);
        assert_eq!(cron["action"], json!({ "kind": "drone", "drone_id": "d1" }));
        assert_eq!(cron["trigger"], json!({ "kind": "cron", "cron": "0 9 * * 1-5", "tz": "Europe/Berlin" }));
        assert_eq!(cron["policy"]["overlap"], "skip");
        let no_zone = drone_job_body(&json!({ "drone_id": "d1", "name": "n", "expression": "* * * * *" })).unwrap();
        assert_eq!(no_zone["trigger"], json!({ "kind": "cron", "cron": "* * * * *" }), "srv decides the zone and names it in its answer");
        assert!(no_zone.get("policy").is_none());
        let event = drone_job_body(&json!({ "drone_id": "d1", "name": "n", "event": { "source": "file_watch", "filter": { "path": "/a/b/c" } } })).unwrap();
        assert_eq!(event["trigger"], json!({ "kind": "event", "source": "file_watch", "filter": { "path": "/a/b/c" } }));
        assert!(drone_job_body(&json!({ "name": "n", "expression": "* * * * *" })).is_err(), "a drone is needed");
        assert!(drone_job_body(&json!({ "drone_id": "d1", "expression": "* * * * *" })).is_err(), "a name is needed");
        assert!(drone_job_body(&json!({ "drone_id": "d1", "name": "n" })).is_err(), "a trigger is needed");
        assert!(drone_job_body(&json!({ "drone_id": "d1", "name": "n", "expression": "* * * * *", "event": { "source": "poll" } })).is_err(), "not both");
    }

    #[test]
    fn a_run_that_ended_while_waiting_does_not_read_as_pending() {
        let run = |reason: &str, ended: serde_json::Value| {
            run_brief(&json!({ "id": "r1", "state": "pending", "reason": reason, "outcome": "unknown", "ended_at_ms": ended }))
        };
        assert!(run("paused", json!(1_800_000_000_000i64)).contains("skipped (paused)"), "{}", run("paused", json!(1)));
        assert!(run("expired", json!(1_800_000_000_000i64)).contains("missed (expired)"));
        assert!(run("target_stopped", serde_json::Value::Null).contains("pending (target_stopped)"), "still waiting");
    }

    #[test]
    fn a_run_line_names_its_infra_status_unless_ok() {
        let run = |infra: &str| {
            serde_json::json!({ "id": "r1", "state": "finished", "infra": infra, "outcome": "unknown", "skip_count": 0 })
        };
        assert!(run_brief(&run("interrupted")).contains("finished  infra=interrupted  outcome=unknown"), "{}", run_brief(&run("interrupted")));
        assert!(run_brief(&run("error")).contains("infra=error"));
        for quiet in ["ok", ""] {
            let line = run_brief(&run(quiet));
            assert!(line.contains("finished  outcome=unknown") && !line.contains("infra="), "{line}");
        }
    }
}

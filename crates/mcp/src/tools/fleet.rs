// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Agent-to-agent messaging and fleet operations. Not advertised: `Agents`
//! (agents_tool.rs), `Message` (message_tool.rs) and `Stop` (stop_tool.rs)
//! call these by their old names.

use super::*;

/// `urgent: true` on a send or broadcast: deliver now, even to a session that
/// has been idle for about an hour (srv holds a routine message for such a
/// session until it is next active).
fn urgent_priority(arguments: &Value) -> Option<String> {
    arguments.get("urgent").and_then(|v| v.as_bool()).unwrap_or(false).then(|| "urgent".to_string())
}

/// `reply` on a send: `none` (no reply wanted: the marker says `REPLY=none`, and srv refuses an answer to it), `optional` or
/// `required`. `ok`, or anything else, is an ordinary message with nothing said.
fn reply_arg(arguments: &Value) -> Option<String> {
    arguments.get("reply").and_then(|v| v.as_str()).filter(|r| matches!(*r, "none" | "optional" | "required")).map(str::to_string)
}

/// `kind` on a send: what the message is. srv fills it when absent and refuses a value it does not know.
fn kind_arg(arguments: &Value) -> Option<String> {
    text_arg(arguments, "kind", 32)
}

/// A short text argument (`task`, `thread`, `kind`), trimmed; an overlong one is cut just past its bound, for srv to refuse.
fn text_arg(arguments: &Value, name: &str, max: usize) -> Option<String> {
    let text = arguments.get(name)?.as_str()?.trim();
    (!text.is_empty()).then(|| text.chars().take(max + 1).collect())
}

/// The `kind`, `reply_within`, `expires_in`, `task`, `thread`, `quote_of`, `act_on` and `sensitive_action` of a send, when it names any.
fn terms_arg(arguments: &Value) -> Option<Box<agentmux_common::message_terms::MessageTerms>> {
    let terms = agentmux_common::message_terms::MessageTerms {
        kind: kind_arg(arguments),
        reply_within: seconds_arg(arguments, "reply_within"),
        expires_in: seconds_arg(arguments, "expires_in"),
        task: text_arg(arguments, "task", 64),
        thread: text_arg(arguments, "thread", 64),
        quote_of: text_arg(arguments, "quote_of", 64),
        act_on: text_arg(arguments, "act_on", 128),
        action: text_arg(arguments, "sensitive_action", 32),
    };
    (terms != Default::default()).then(|| Box::new(terms))
}

/// A whole number of seconds (`reply_within`, `expires_in`); any other value is left out.
fn seconds_arg(arguments: &Value, name: &str) -> Option<u64> {
    arguments.get(name)?.as_u64()
}

/// `in_reply_to` on a send: the MSGID of the message this one answers.
fn in_reply_to_arg(arguments: &Value) -> Option<String> {
    arguments
        .get("in_reply_to")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|id| !id.is_empty() && id.len() <= 128)
        .map(str::to_string)
}

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    match name {
        "SendMessage" => run_send_message(arguments, cx).await,
        "DiscoverAgents" | "FleetList" => run_discover_agents(arguments, false, cx).await,
        "FleetBroadcast" => run_fleet_broadcast(arguments, cx).await,
        "FleetBulkStop" => run_fleet_bulk_stop(arguments, cx).await,
        _ => Err(not_in_family()),
    }
}

async fn run_send_message(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, client, .. } = *cx;
    let to = arguments
        .get("to")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: to"))?;
    let message = arguments
        .get("message")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: message"))?;

    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }

    let source_agent = std::env::var("AGENTMUX_AGENT_ID")
        .ok()
        .filter(|s| !s.is_empty());

    let url = format!(
        "{}/agentmux/reactive/inject",
        local_url.trim_end_matches('/')
    );
    // Files go into this agent's attachment store first; the jekt
    // names them (SPEC_JEKT_FILE_TRANSFER_2026_10_05.md §3.1).
    let files = match super::send_files::files_arg(arguments)? {
        Some(paths) => {
            let local = super::send_files::check(&paths)?;
            Some(super::send_files::upload(local, cx).await?)
        }
        None => None,
    };
    let sent_names: Vec<String> = files.iter().flatten().map(|f| f.name.clone()).collect();
    let mut req = signed_jekt_with_files(source_agent, to, message, files);
    req.priority = urgent_priority(arguments);
    req.reply = reply_arg(arguments);
    req.in_reply_to = in_reply_to_arg(arguments);
    req.terms = terms_arg(arguments);

    let resp = client
        .post(&url)
        .header(AUTH_KEY_HEADER, auth_key)
        .json(&req)
        .timeout(crate::tool_helpers::INJECT_TIMEOUT)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("{}", crate::tool_helpers::inject_transport_error(&e)))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("inject failed: HTTP {status} — {text}");
    }

    let result: Value = resp
        .json()
        .await
        .map_err(|e| anyhow::anyhow!("response parse failed: {e}"))?;

    let outcome = send_message_outcome(to, &result)?;
    Ok(if sent_names.is_empty() {
        outcome
    } else {
        // Fewer arrive when a file fails its hash on the way or the
        // receiver withholds them; its message says which.
        let arrived = result.get("files_delivered").and_then(Value::as_u64);
        match arrived.filter(|n| (*n as usize) < sent_names.len()) {
            Some(n) => format!(
                "{outcome}\nFiles: {} ({n} of {} arrived). Why: {}",
                sent_names.join(", "),
                sent_names.len(),
                why_files_short(files_note(&result))
            ),
            None => format!("{outcome}\nFiles: {}", sent_names.join(", ")),
        }
    })
}

/// What narrows or shapes the answer (spec SPEC_MUXAPI_AGENT_LIVE_FACTS §5): passed to srv as the query string.
const DISCOVERY_PARAMS: &[&str] = &["fields", "detail", "state", "model", "provider", "runtime", "account", "seat", "limit", "offset", "group_by"];

/// The query for the discovery endpoint from a call's arguments: only the parameters it knows, each as text.
pub(super) fn discovery_query(arguments: &Value, status: bool) -> Vec<(&'static str, String)> {
    let mut query: Vec<(&'static str, String)> = DISCOVERY_PARAMS
        .iter()
        .filter_map(|key| {
            let text = match arguments.get(*key)? {
                Value::String(s) => s.trim().to_string(),
                Value::Number(n) => n.to_string(),
                _ => return None,
            };
            (!text.is_empty()).then_some((*key, text))
        })
        .collect();
    if status {
        query.push(("view", "status".to_string()));
    }
    query
}

/// DiscoverAgents, its fleet-framed alias FleetList and `Agents status`: one call to the discovery endpoint, returned as it came.
pub(super) async fn run_discover_agents(arguments: &Value, status: bool, cx: &ToolCtx<'_>) -> Result<String> {
    let result = discover_value(arguments, status, false, cx).await?;
    Ok(serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string()))
}

/// This machine's discovery answer as a value; with `all_hosts` it also names the LAN peers (`Agents` with `host: all`).
pub(super) async fn discover_value(arguments: &Value, status: bool, all_hosts: bool, cx: &ToolCtx<'_>) -> Result<Value> {
    let ToolCtx { local_url, auth_key, .. } = *cx;
    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }

    let mut query = discovery_query(arguments, status);
    if all_hosts {
        query.push(("host", "all".to_string()));
    }
    let query: Vec<(&str, &str)> = query.iter().map(|(k, v)| (*k, v.as_str())).collect();
    cx.get_json("/agentmux/discovery", &query, "discovery").await
}

async fn run_fleet_broadcast(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, client, .. } = *cx;
    let (targets, message) = broadcast_args(arguments)?;

    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }
    let source_agent = std::env::var("AGENTMUX_AGENT_ID")
        .ok()
        .filter(|s| !s.is_empty());

    // Files go into this agent's attachment store once; each target's
    // jekt names them, signed for that target, exactly as `send` does
    // (SPEC_JEKT_FILE_TRANSFER_2026_10_05.md §3.1). srv then applies
    // the per-tier rules to each one: a verified sender, the LAN size
    // limits.
    let files = match super::send_files::files_arg(arguments)? {
        Some(paths) => {
            let local = super::send_files::check(&paths)?;
            Some(super::send_files::upload(local, cx).await?)
        }
        None => None,
    };
    let sent_names: Vec<String> = files.iter().flatten().map(|f| f.name.clone()).collect();

    let block_to_agent = discovered_block_to_agent(cx).await?;

    // Same signed single-target delivery `Message` send uses, looped
    // once per target — this process signs with its copy of the
    // agent's keys (srv mints, stores and serves them), so signing
    // happens here (see this tool's doc comment). Never a single
    // aggregate result: per-target success/failure is collected below regardless of
    // how many targets fail. Sent in chunks with a pause between
    // them — `/agentmux/reactive/inject` shares ReactiveHandler's
    // global rate limiter (10/sec, hard reset per second, not a
    // smooth refill — crates/srv-core/src/backend/reactive/mod.rs's
    // RATE_LIMIT_MAX), and a tight loop past ~10 targets would
    // otherwise deterministically fail the tail of any larger
    // broadcast with "rate limit exceeded" (Codex P1, same review).
    // Mirrors `fleet_broadcast_impl`'s own chunking constants —
    // kept in sync by hand since this is a separate process/crate
    // with no dependency on agentmux-srv internals.
    const BROADCAST_CHUNK_SIZE: usize = 10;
    const BROADCAST_CHUNK_PAUSE: std::time::Duration = std::time::Duration::from_millis(1100);

    let url = format!("{}/agentmux/reactive/inject", local_url.trim_end_matches('/'));
    let priority = urgent_priority(arguments);
    let mut succeeded: Vec<String> = Vec::new();
    let mut held: Vec<serde_json::Value> = Vec::new();
    let mut queued: Vec<serde_json::Value> = Vec::new();
    let mut failed: Vec<serde_json::Value> = Vec::new();
    // Delivered targets that got fewer files than were sent.
    let mut files_short: Vec<serde_json::Value> = Vec::new();
    for (chunk_idx, chunk) in targets.chunks(BROADCAST_CHUNK_SIZE).enumerate() {
        if chunk_idx > 0 {
            tokio::time::sleep(BROADCAST_CHUNK_PAUSE).await;
        }
        for target in chunk {
            let target = target.clone();
            // LAN/WAN discovery entries carry no block_id at all
            // (they're not local blocks) — a target that doesn't
            // match any known block_id is used AS the agent name
            // directly, letting `/agentmux/reactive/inject`'s own
            // cross-tier cascade attempt it. This can never make a
            // genuinely-wrong block_id succeed silently: it still
            // fails, just via the inject endpoint's own "agent not
            // found" rather than this pre-check.
            let target_agent = block_to_agent.get(&target).cloned().unwrap_or_else(|| target.clone());
            let mut req = signed_jekt_with_files(source_agent.clone(), &target_agent, message, files.clone());
            req.priority = priority.clone();
            req.reply = reply_arg(arguments);
            let outcome = post_jekt(client, &url, auth_key, &req).await;
            match outcome {
                Ok(Sent::Delivered(arrived, note)) => {
                    // Fewer arrive when a file fails its hash on the
                    // way or the receiver withholds them, as in `send`.
                    if let Some(n) = arrived.filter(|n| (*n as usize) < sent_names.len()) {
                        files_short.push(json!({ "id": target, "arrived": n, "why": why_files_short(note.as_deref()) }));
                    }
                    succeeded.push(target);
                }
                Ok(Sent::Held(reason)) => held.push(json!({ "id": target, "held": reason })),
                Ok(Sent::Queued(request_id, ttl, held_copy)) => queued.push(queued_entry(target, request_id, ttl, held_copy)),
                Err(error) => failed.push(json!({ "id": target, "error": error })),
            }
        }
    }

    Ok(broadcast_report(succeeded, failed, held, queued, &sent_names, files_short))
}

/// What a broadcast says of one target whose message is only queued at the cloud relay.
fn queued_entry(target: String, request_id: String, ttl: Option<i64>, held_copy: bool) -> Value {
    let mut entry = json!({ "id": target, "request_id": request_id });
    if held_copy {
        entry["held_copy"] = json!(true);
    }
    if let Some(secs) = ttl.filter(|s| *s > 0) {
        entry["delivery_ttl_seconds"] = json!(secs);
    }
    entry
}

/// The targets and message a broadcast was given, refused when either is missing.
fn broadcast_args(arguments: &Value) -> Result<(Vec<String>, &str)> {
    let targets = arguments
        .get("targets")
        .and_then(|v| v.as_array())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: targets"))?
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect::<Vec<_>>();
    if targets.is_empty() {
        anyhow::bail!("targets must be a non-empty array of block_id (host/cross-channel) or agent name (LAN/WAN) strings");
    }
    let message = arguments
        .get("message")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: message"))?;
    Ok((targets, message))
}

/// Each local and cross-channel agent's block id mapped to its name, from discovery.
///
/// `/agentmux/reactive/inject`'s `target_agent` resolves by
/// agent UID or registered AGENT NAME only (`resolve_target`,
/// crates/srv-core/src/backend/reactive/handler.rs) — never by
/// block_id, even though this tool's own advertised contract
/// (MESSAGE_TOOL, broadcast) is block_id values from Agents list, to
/// stay consistent with Stop agents' targeting scheme. The
/// WS-RPC path (`fleet_broadcast_impl`, agentmux-srv) already
/// resolves block_id -> agent_id via `get_agent_by_block` before
/// injecting; this MCP path talks to srv over plain HTTP with no
/// access to that in-process registry, so it resolves the same
/// way DiscoverAgents/FleetList already do: read
/// `/agentmux/discovery`'s `host.addressable` (each entry already
/// carries both `agent_id` and a live `block_id`) and map through
/// it before signing/injecting (Codex P1 + reagent P0, PR #2687
/// review — every advertised call failed "agent not found"
/// without this).
///
/// REPORT_CROSS_INSTANCE_CONTROL_ROBUSTNESS_AUDIT_2026_08_22.md:
/// `host.addressable` alone missed `host.cross_channel` entries
/// (a different channel on this SAME host — those genuinely have
/// a `block_id` in this host's namespace, discovery just wasn't
/// being read for it) and LAN/WAN entries (which have NO
/// `block_id` at all — only an agent name, since they're not
/// local blocks). Both are folded in below: `cross_channel`
/// extends the same block_id->name map (identical shape), and
/// any target string that doesn't match ANY known block_id falls
/// through to being used AS a literal agent name — safe because
/// `/agentmux/reactive/inject`'s own cross-tier cascade
/// (cross-channel -> LAN -> WAN muxbus relay,
/// `server/reactive.rs`) already resolves by name across every
/// tier; an invalid name just fails the same "not found" way it
/// always did.
async fn discovered_block_to_agent(cx: &ToolCtx<'_>) -> Result<std::collections::HashMap<String, String>> {
    let ToolCtx { local_url, auth_key, client, .. } = *cx;
    let discovery_url = format!("{}/agentmux/discovery", local_url.trim_end_matches('/'));
    let discovery_resp = client
        .get(&discovery_url)
        .header(AUTH_KEY_HEADER, auth_key)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("discovery request failed: {e}"))?;
    if !discovery_resp.status().is_success() {
        let status = discovery_resp.status();
        let text = discovery_resp.text().await.unwrap_or_default();
        anyhow::bail!("discovery failed: HTTP {status} — {text}");
    }
    let discovery: Value = discovery_resp
        .json()
        .await
        .map_err(|e| anyhow::anyhow!("discovery response parse failed: {e}"))?;
    Ok(build_block_to_agent_map(&discovery))
}

/// One signed jekt posted to inject: delivered, held until the agent is next active, or why not.
async fn post_jekt(client: &reqwest::Client, url: &str, auth_key: &str, req: &InjectRequest) -> std::result::Result<Sent, String> {
    let resp = client
        .post(url)
        .header(AUTH_KEY_HEADER, auth_key)
        .json(req)
        .timeout(crate::tool_helpers::INJECT_TIMEOUT)
        .send()
        .await
        .map_err(|e| crate::tool_helpers::inject_transport_error(&e))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(format!("HTTP {status} — {text}"));
    }
    let result: Value = resp
        .json()
        .await
        .map_err(|e| format!("response parse failed: {e}"))?;
    if result.get("success").and_then(|v| v.as_bool()) == Some(true) {
        // Same test as `send`: srv names the receiving block only when a pane took it; the relay
        // leaves it out because "queued is not delivered".
        if result.get("block_id").and_then(|v| v.as_str()).is_none() {
            let id = result.get("request_id").and_then(|v| v.as_str()).unwrap_or_default();
            let ttl = result.get("delivery_ttl_seconds").and_then(|v| v.as_i64());
            return Ok(Sent::Queued(id.to_string(), ttl, result.get("held_copy_host").is_some_and(Value::is_string)));
        }
        Ok(Sent::Delivered(result.get("files_delivered").and_then(Value::as_u64), files_note(&result).map(str::to_string)))
    } else if let Some(reason) = crate::tool_helpers::held_for(&result) {
        // Kept by srv until the agent can take it, not lost: say so apart from the failures.
        Ok(Sent::Held(reason))
    } else {
        Err(result
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown error")
            .to_string())
    }
}

/// What a broadcast says of its held targets. Only an idle, quota or digest hold can be woken: for the others, sending
/// again stores or delivers a second copy.
fn held_note(held: &[Value]) -> String {
    let mut note = "held: the message is kept and delivered when the agent can take it; do not send it again".to_string();
    let wakes = |entry: &Value| matches!(entry["held"].as_str(), Some(crate::tool_helpers::HELD_IDLE | crate::tool_helpers::HELD_QUOTA | crate::tool_helpers::HELD_DIGEST));
    if held.iter().any(wakes) {
        note.push_str(
            ". The exception: an \"idle\" one waits until the agent is next active (its session has been idle), a \"quota\" one until then or until quota mode is off, and a \"digest\" one up to 10 minutes, to arrive with others; if it is work that cannot wait, or a failure, a stop or a changed head, send it again with urgent: true to deliver it now",
        );
    }
    note
}

/// What a broadcast tells the agent: who it reached, who held it, who failed, and the files it carried.
fn broadcast_report(succeeded: Vec<String>, failed: Vec<Value>, held: Vec<Value>, queued: Vec<Value>, sent_names: &[String], files_short: Vec<Value>) -> String {
    let mut result = json!({ "succeeded": succeeded, "failed": failed });
    if !queued.is_empty() {
        // The window the relay declared, when any entry carries one; the standing 30 minutes otherwise.
        let window = queued.iter().find(|e| e.get("delivery_ttl_seconds").is_some()).map(crate::tool_helpers::relay_window_words).unwrap_or_else(|| "30 min".to_string());
        result["queued_unconfirmed"] = json!(queued);
        result["queued_unconfirmed_note"] = json!(format!(
            "queued_unconfirmed: queued at the cloud relay and not confirmed yet; it may already have arrived, so do not send it again now. The relay drops it after {window} if nothing picks it up; if the target has not answered by then, check it is running and addressable (Agents list) and send it again. One marked held_copy is also held here and is not to be sent again: you are told how it ends"
        ));
    }
    if !held.is_empty() {
        result["held_note"] = json!(held_note(&held));
        result["held"] = json!(held);
    }
    if !sent_names.is_empty() {
        result["files"] = json!(sent_names);
        result["files_short"] = json!(files_short);
    }
    serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string())
}

async fn run_fleet_bulk_stop(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, .. } = *cx;
    let targets = arguments
        .get("targets")
        .and_then(|v| v.as_array())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: targets"))?
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect::<Vec<_>>();
    if targets.is_empty() {
        anyhow::bail!("targets must be a non-empty array of block_id strings");
    }
    let signal = arguments.get("signal").and_then(|v| v.as_str()).map(str::to_string);
    let staged = arguments.get("staged").cloned();

    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }

    let mut body = json!({ "targets": targets, "signal": signal });
    if let Some(staged) = staged {
        body["staged"] = staged;
    }
    // Names this agent on the user's banner and in the audit log.
    if let Ok(auth) = sign_ui_automation_auth() {
        body["auth"] = serde_json::to_value(auth).unwrap_or(Value::Null);
    }
    let mut result = cx.post_json("/api/v1/fleet/bulk-stop", &body, "fleet bulk-stop").await?;
    if result["status"] == "pending_user_override" {
        // The user's 10 s window runs in srv, which tells this agent by note if it is kept or fails:
        // answer now with what was opened. Several targets share one window.
        let pending = result["pending"].as_array().cloned().unwrap_or_default();
        let windows = pending_windows(&pending, result["deadline_ms"].as_i64(), agentmux_common::time::now_ms());
        let note = result["note"].as_str().map(str::to_string);
        result = json!({ "succeeded": result["succeeded"], "failed": result["failed"], "pending": windows });
        add_stop_notes(&mut result, note, &pending);
        let said = result["note"].as_str().map_or_else(|| pending_note(30), |n| format!("{n}; {}", pending_note(30)));
        result["note"] = json!(said);
    } else if result.get("kept_by_user").is_none() {
        // Nothing waited (all refused or already gone): the same shape.
        result["kept_by_user"] = json!([]);
    }

    Ok(serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string()))
}

/// The receiver's reason that files did not arrive, as srv passed it on.
fn files_note(result: &Value) -> Option<&str> {
    result.get("files_note").and_then(Value::as_str).filter(|n| !n.is_empty())
}

/// What to tell the sender when fewer files arrived than were sent: the receiver's reason, or that it gave none (a
/// receiver on an older AgentMux counts the files but does not say why).
fn why_files_short(note: Option<&str>) -> String {
    match note {
        Some(why) => why.trim().to_string(),
        None => "the receiving AgentMux gave no reason; if it is older than this one, update it, or send the content in the message".to_string(),
    }
}

/// How one broadcast target took its jekt.
enum Sent {
    /// Delivered; carries how many of its files arrived, when srv said, and the receiver's reason when fewer did.
    Delivered(Option<u64>, Option<String>),
    /// Kept by srv for the reason given (`idle`, `quota`, `usage_limit`, ...), not lost.
    Held(String),
    /// Only queued at the cloud relay: no receiver has seen it, and it is dropped when the
    /// window the relay declared (`delivery_ttl_seconds`, when it declared one) runs out.
    /// The last says a copy is also held here, so it is not one to send again.
    Queued(String, Option<i64>, bool),
}

#[cfg(test)]
mod call_tests;

#[cfg(test)]
mod broadcast_files_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex};

    /// A stand-in for srv: discovery knows no one, the attachment store keeps
    /// whatever it is given, and inject records each request and says
    /// `delivered` files arrived.
    struct StubSrv {
        url: String,
        injected: Arc<Mutex<Vec<Value>>>,
    }

    fn read_request(conn: &mut std::net::TcpStream) -> (String, Vec<u8>) {
        let mut raw = Vec::new();
        let mut buf = [0u8; 4096];
        let head_end = loop {
            if let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                break i + 4;
            }
            let n = conn.read(&mut buf).unwrap();
            assert!(n > 0, "connection closed before the headers ended");
            raw.extend_from_slice(&buf[..n]);
        };
        let head = String::from_utf8_lossy(&raw[..head_end]).to_ascii_lowercase();
        let request_line = head.lines().next().unwrap_or_default().to_string();
        let length = head
            .lines()
            .find_map(|l| l.strip_prefix("content-length:"))
            .and_then(|v| v.trim().parse::<usize>().ok());
        let chunked = head.contains("transfer-encoding: chunked");
        // An upload is streamed, so it arrives chunked.
        while match length {
            Some(n) => raw.len() < head_end + n,
            None => chunked && !raw.ends_with(b"0\r\n\r\n"),
        } {
            let n = conn.read(&mut buf).unwrap();
            assert!(n > 0, "connection closed before the body ended");
            raw.extend_from_slice(&buf[..n]);
        }
        (request_line, raw[head_end..].to_vec())
    }

    fn stub_srv(delivered: u64) -> StubSrv {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let injected = Arc::new(Mutex::new(Vec::new()));
        let seen = injected.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let mut conn = conn.unwrap();
                let seen = seen.clone();
                std::thread::spawn(move || {
                    let (line, body) = read_request(&mut conn);
                    let answer = if line.contains("/agentmux/discovery") {
                        json!({ "host": { "addressable": [] } })
                    } else if line.contains("/attachments/upload") {
                        json!({ "id": "ab".repeat(32), "bytes": 5 })
                    } else {
                        let req: Value = serde_json::from_slice(&body).unwrap();
                        let relay_only = req["target_agent"].as_str().is_some_and(|t| t.starts_with("relay-"));
                        let old = req["target_agent"].as_str().is_some_and(|t| t.starts_with("old-"));
                        seen.lock().unwrap().push(req);
                        if relay_only {
                            // No receiving block: the relay took it, no pane has.
                            json!({ "success": true, "request_id": "inj-7" })
                        } else {
                            let mut answer = json!({ "success": true, "block_id": "b1", "files_delivered": delivered });
                            // A receiver that counts the files and says why, unless it is the older kind.
                            if delivered == 0 && !old {
                                answer["files_note"] = json!("1 file sent with this message was withheld: the sender's signature failed verification.");
                            }
                            answer
                        }
                    }
                    .to_string();
                    let _ = write!(
                        conn,
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                        answer.len()
                    );
                });
            }
        });
        StubSrv { url, injected }
    }

    async fn broadcast(srv: &StubSrv, args: Value) -> Result<Value> {
        let client = reqwest::Client::new();
        let loops = LoopRegistry::default();
        let counter = std::sync::atomic::AtomicU64::new(0);
        let cx = ToolCtx { local_url: &srv.url, auth_key: "key", block_id: "", client: &client, loops: &loops, loop_counter: &counter };
        let out = call("FleetBroadcast", &args, &cx).await?;
        Ok(serde_json::from_str(&out)?)
    }

    fn file_in(dir: &tempfile::TempDir) -> String {
        let path = dir.path().join("report.txt");
        std::fs::write(&path, b"hello").unwrap();
        path.to_string_lossy().into_owned()
    }

    /// Every target's jekt names the files, under a msgid that binds them, so
    /// a LAN recipient gets what a direct send gives it.
    #[tokio::test]
    async fn each_target_gets_the_files_signed_into_its_jekt() {
        use agentmux_common::jekt_files::{msgid_binds, JektFile};
        let (srv, dir) = (stub_srv(1), tempfile::tempdir().unwrap());
        let out = broadcast(&srv, json!({ "targets": ["lan-a", "lan-b"], "message": "look", "files": [file_in(&dir)] })).await.unwrap();

        assert_eq!(out["succeeded"], json!(["lan-a", "lan-b"]));
        assert_eq!(out["failed"], json!([]));
        assert_eq!(out["files"], json!(["report.txt"]));
        assert_eq!(out["files_short"], json!([]));
        let sent = srv.injected.lock().unwrap();
        assert_eq!(sent.len(), 2);
        for (req, target) in sent.iter().zip(["lan-a", "lan-b"]) {
            assert_eq!(req["target_agent"], target);
            let files: Vec<JektFile> = serde_json::from_value(req["files"].clone()).expect("the jekt carries its files");
            assert_eq!(files.len(), 1);
            assert_eq!(files[0].name, "report.txt");
            assert!(msgid_binds(req["request_id"].as_str().unwrap(), &files));
        }
        assert_ne!(sent[0]["request_id"], sent[1]["request_id"], "each target is signed on its own");
    }

    /// A target that took the message but not every file is named, not
    /// counted as a plain success.
    #[tokio::test]
    async fn a_target_that_got_fewer_files_is_named() {
        let (srv, dir) = (stub_srv(0), tempfile::tempdir().unwrap());
        let out = broadcast(&srv, json!({ "targets": ["lan-a"], "message": "look", "files": [file_in(&dir)] })).await.unwrap();
        assert_eq!(out["succeeded"], json!(["lan-a"]));
        assert_eq!(
            out["files_short"],
            json!([{ "id": "lan-a", "arrived": 0, "why": "1 file sent with this message was withheld: the sender's signature failed verification." }])
        );
    }

    /// A receiver that counts the files but sends no reason is named as such, so the sender knows to update it or
    /// send the content inline, instead of reading a bare count.
    #[tokio::test]
    async fn a_receiver_that_gives_no_reason_is_said_to_have_given_none() {
        let (srv, dir) = (stub_srv(0), tempfile::tempdir().unwrap());
        let out = broadcast(&srv, json!({ "targets": ["old-a"], "message": "look", "files": [file_in(&dir)] })).await.unwrap();
        let why = out["files_short"][0]["why"].as_str().unwrap();
        assert!(why.contains("gave no reason") && why.contains("older"), "{why}");
    }

    /// `send` says why next to the count.
    #[test]
    fn why_files_short_gives_the_reason_or_says_there_was_none() {
        assert_eq!(why_files_short(Some(" withheld: x. ")), "withheld: x.");
        assert!(why_files_short(None).contains("gave no reason"));
        assert_eq!(files_note(&json!({ "files_note": "" })), None);
        assert_eq!(files_note(&json!({ "files_note": "why" })), Some("why"));
    }

    /// A file that can't be sent stops the broadcast before any target is
    /// messaged.
    #[tokio::test]
    async fn a_missing_file_sends_nothing() {
        let (srv, dir) = (stub_srv(1), tempfile::tempdir().unwrap());
        let missing = dir.path().join("nope.txt").to_string_lossy().into_owned();
        let err = broadcast(&srv, json!({ "targets": ["lan-a"], "message": "look", "files": [missing] })).await.unwrap_err().to_string();
        assert!(err.contains("nope.txt"), "{err}");
        assert!(srv.injected.lock().unwrap().is_empty());
    }

    /// A copy only the relay took is not a delivery: it is named apart, with its id, and not counted as succeeded.
    #[tokio::test]
    async fn a_relay_only_copy_is_not_reported_as_delivered() {
        let srv = stub_srv(0);
        let out = broadcast(&srv, json!({ "targets": ["lan-a", "relay-masty"], "message": "hi" })).await.unwrap();
        assert_eq!(out["succeeded"], json!(["lan-a"]));
        assert_eq!(out["queued_unconfirmed"], json!([{ "id": "relay-masty", "request_id": "inj-7" }]));
        assert!(out["queued_unconfirmed_note"].as_str().unwrap().contains("may already have arrived"));
        assert_eq!(out["failed"], json!([]));
    }

    /// Without files a broadcast is what it was.
    #[tokio::test]
    async fn a_broadcast_without_files_carries_none() {
        let srv = stub_srv(0);
        let out = broadcast(&srv, json!({ "targets": ["lan-a"], "message": "hi" })).await.unwrap();
        assert_eq!(out, json!({ "succeeded": ["lan-a"], "failed": [] }));
        let sent = srv.injected.lock().unwrap();
        assert!(sent[0].get("files").is_none_or(Value::is_null));
    }
}

#[cfg(test)]
mod urgent_tests {
    #[test]
    fn reply_none_and_in_reply_to_are_read_from_the_arguments() {
        use super::{in_reply_to_arg, reply_arg};
        use serde_json::json;
        assert_eq!(reply_arg(&json!({ "reply": "none" })), Some("none".to_string()));
        assert_eq!(reply_arg(&json!({ "reply": "ok" })), None);
        assert_eq!(reply_arg(&json!({ "reply": "required" })), Some("required".to_string()));
        assert_eq!(reply_arg(&json!({ "reply": "optional" })), Some("optional".to_string()));
        assert_eq!(reply_arg(&json!({ "reply": "sure" })), None);
        let terms = json!({ "kind": " question ", "reply_within": 300, "expires_in": 3600.5, "task": "#49653", "thread": "" });
        assert_eq!(super::kind_arg(&terms), Some("question".to_string()));
        assert_eq!(super::seconds_arg(&terms, "reply_within"), Some(300));
        assert_eq!(super::seconds_arg(&terms, "expires_in"), None, "a fraction is not a number of seconds");
        assert_eq!(super::text_arg(&terms, "task", 64), Some("#49653".to_string()));
        assert_eq!(super::text_arg(&terms, "thread", 64), None);
        assert_eq!(super::terms_arg(&json!({ "message": "hi" })), None, "no terms named, none carried");
        assert_eq!(super::terms_arg(&terms).unwrap().reply_within, Some(300));
        assert_eq!(super::text_arg(&json!({ "task": "t".repeat(500) }), "task", 64).unwrap().chars().count(), 65);
        assert_eq!(reply_arg(&json!({})), None);
        assert_eq!(in_reply_to_arg(&json!({ "in_reply_to": " m-1 " })), Some("m-1".to_string()));
        assert_eq!(in_reply_to_arg(&json!({ "in_reply_to": "" })), None);
        assert_eq!(in_reply_to_arg(&json!({ "in_reply_to": "x".repeat(200) })), None);
    }

    use super::*;
    use serde_json::json;

    #[test]
    fn urgent_true_is_the_only_thing_that_sets_a_priority() {
        assert_eq!(urgent_priority(&json!({ "urgent": true })), Some("urgent".to_string()));
        assert_eq!(urgent_priority(&json!({ "urgent": false })), None);
        assert_eq!(urgent_priority(&json!({})), None);
        assert_eq!(urgent_priority(&json!({ "urgent": "yes" })), None, "not a boolean");
    }
}

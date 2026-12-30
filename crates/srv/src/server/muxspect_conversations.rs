// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `GET /api/v1/muxspect/conversations`: every agent's latest activity across the tiers, in one call.
//! Split out of `muxspect_handlers.rs`, which keeps the preview helpers this uses.

use axum::extract::State;
use axum::response::{IntoResponse, Json};
use serde_json::json;

use super::muxspect_handlers::{last_line_preview_and_activity, truncate_preview, CROSS_CHANNEL_PREVIEW_TIMEOUT_MS};
use super::AppState;

/// `GET /api/v1/muxspect/conversations` — a single-call, all-tier glance at
/// every agent's most recent activity, so an agent (or a human via `muxspect
/// conversations`) doesn't have to compose `DiscoverAgents` +
/// N×`GetAgentTranscript` calls by hand. See
/// `docs/specs/SPEC_MUXSPECT_CROSS_TIER_CONVERSATION_VISIBILITY_2026_08_21.md`
/// Phase A.
///
/// Host and cross-channel entries carry a `last_message_preview` (the tail
/// non-blank transcript line) and `turn_active`, read directly for host
/// (this instance's own `mstore`/`filestore`) and via a single best-effort
/// forwarded HTTP call per channel for cross-channel (same auth/loopback
/// pattern `handle_reactive_inject`'s Tier 2b and this instance's own
/// `handle_muxspect_verify_sender` already use — see those for the security
/// rationale; not repeated here). LAN and WAN entries carry no preview
/// (`remote_fetch_required: true`) — Phase A deliberately does not invent a
/// remote-read protocol for those tiers; see the spec's Phase B/C.
///
/// Always 200 — an empty `agents` list is a legitimate result, not an
/// error, matching every other handler in this file.
pub async fn handle_muxspect_conversations(State(state): State<AppState>) -> impl IntoResponse {
    let work_facts = super::work_facts_handlers::start_conversation_facts(&state); // beside the previews below
    let mut agents = host_conversation_rows(&state).await;
    agents.extend(cross_channel_conversation_rows(&state).await);
    agents.extend(lan_conversation_rows(&state));
    agents.extend(wan_conversation_rows());
    super::work_facts_handlers::annotate_conversations(work_facts, &mut agents).await; // their `work`
    Json(json!({ "agents": agents })).into_response()
}

/// Host tier — direct local read, no network.
async fn host_conversation_rows(state: &AppState) -> Vec<serde_json::Value> {
    let mut rows = Vec::new();
    for reg in state.reactive_handler.list_agents() {
        let (m, f, b) = (state.mstore.clone(), state.filestore.clone(), reg.block_id.clone());
        let (preview, activity_ms) = super::transcript_tail::off_worker(move || last_line_preview_and_activity(&m, &f, &b)).await;
        let turn_active = crate::backend::blockcontroller::get_block_controller_status(&reg.block_id).map(|s| s.turn_active).unwrap_or(false);
        let (agent_state, unavailable) = crate::backend::agent_state::state_and_unavailable(&state.mstore, &reg.block_id);
        rows.push(json!({
            "name": reg.agent_id,
            "tier": "host",
            "block_id": reg.block_id,
            "turn_active": turn_active,
            "state": agent_state, "unavailable": unavailable, // never its account: other hosts receive this
            // Transcript-write time (last_line_preview_and_activity), else registration time.
            "last_activity_ms": activity_ms.unwrap_or(reg.last_seen),
            "last_message_preview": preview,
        }));
    }
    rows
}

/// Cross-channel tier — one best-effort forwarded call per channel, ALL concurrent, so a single dead or
/// slow channel adds its `CROSS_CHANNEL_PREVIEW_TIMEOUT_MS` to the total once, not once per channel.
/// `forwarded=true` caps each call at the single-hop guard `handle_reactive_transcript`'s own
/// cross-channel fallback uses (see `TranscriptQuery::forwarded`): from the target's point of view this
/// call is a forward.
async fn cross_channel_conversation_rows(state: &AppState) -> Vec<serde_json::Value> {
    let own_channel = std::env::var("AGENTMUX_CHANNEL").unwrap_or_else(|_| "stable".to_string());
    let local_url = state.local_web_url.clone();
    let Some(shared_dir) = crate::registry::resolve_shared_reactive_dir() else {
        return Vec::new();
    };
    let cross_channel_entries: Vec<_> = crate::backend::reactive::registry::list_all_shared(&shared_dir)
        .into_iter()
        .filter(|e| e.channel != own_channel && e.local_url != local_url)
        .collect();

    let mut join_set = tokio::task::JoinSet::new();
    for entry in cross_channel_entries {
        join_set.spawn(cross_channel_row(state.local_http_client.clone(), entry));
    }
    let mut rows = Vec::new();
    while let Some(res) = join_set.join_next().await {
        // A panicked or cancelled task just doesn't contribute a row: best-effort, like the whole tier.
        if let Ok(value) = res {
            rows.push(value);
        }
    }
    rows
}

/// One cross-channel agent's row. A timeout, connection or parse failure lists the agent anyway, with
/// no preview.
async fn cross_channel_row(
    http_client: reqwest::Client,
    entry: crate::backend::reactive::registry::AgentEntry,
) -> serde_json::Value {
    let mut preview: Option<String> = None;
    let mut turn_active: Option<bool> = None;

    let fetch = http_client
        .get(format!("{}/agentmux/reactive/transcript", entry.local_url))
        .header(agentmux_common::AUTH_KEY_HEADER, &entry.auth_key)
        .query(&[("agent", entry.agent_id.as_str()), ("max_lines", "1"), ("forwarded", "true")])
        .send();

    if let Ok(Ok(resp)) =
        tokio::time::timeout(std::time::Duration::from_millis(CROSS_CHANNEL_PREVIEW_TIMEOUT_MS), fetch).await
    {
        if resp.status().is_success() {
            if let Ok(body) = resp.json::<serde_json::Value>().await {
                turn_active = body.get("turn_active").and_then(|v| v.as_bool());
                preview = body
                    .get("lines")
                    .and_then(|v| v.as_array())
                    .and_then(|arr| arr.last())
                    .and_then(|v| v.as_str())
                    .map(truncate_preview);
            }
        }
    }

    json!({
        "name": entry.agent_id,
        "tier": "cross-channel",
        "channel": entry.channel,
        "block_id": entry.block_id,
        "turn_active": turn_active,
        "last_activity_ms": entry.updated_at,
        "last_message_preview": preview,
    })
}

/// LAN tier — liveness only, no remote-read protocol in Phase A.
fn lan_conversation_rows(state: &AppState) -> Vec<serde_json::Value> {
    let mut rows = Vec::new();
    for lan_instance in state.lan_discovery.get_instances() {
        for agent_name in &lan_instance.agents {
            rows.push(json!({
                "name": agent_name,
                "tier": "lan",
                "host": format!("{}:{}", lan_instance.address, lan_instance.port),
                "remote_fetch_required": true,
            }));
        }
    }
    rows
}

/// WAN tier — liveness only, no remote-read protocol in Phase A.
fn wan_conversation_rows() -> Vec<serde_json::Value> {
    let Some(subscriber) = crate::muxbus::cloud_subscriber::get_global_subscriber() else {
        return Vec::new();
    };
    subscriber
        .subscribed_agents()
        .into_iter()
        .map(|agent_name| json!({ "name": agent_name, "tier": "wan", "remote_fetch_required": true }))
        .collect()
}

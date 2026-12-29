// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `GET /api/v1/muxspect/find`: which running instances have a controller or agent matching a block id or agent name.
//! Split out of `muxspect_handlers.rs`, which keeps the preview timeout this uses.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json};
use serde_json::json;

use super::muxspect_handlers::CROSS_CHANNEL_PREVIEW_TIMEOUT_MS;
use super::AppState;

#[derive(serde::Deserialize)]
pub struct MuxspectFindQuery {
    pub block_id: Option<String>,
    pub agent: Option<String>,
}

/// `GET /api/v1/muxspect/find?block_id=X` or `?agent=X` — Ext 4 of
/// `docs/reports/REPORT_MUXSPECT_MUXLOG_CROSS_CHANNEL_INSPECTION_2026_08_22.md`:
/// "which running instance(s), if any, have a controller or subagent
/// dispatch matching block_id/agent X" — the query that debugging session
/// needed and had no tool for, ending in manual filesystem/env-var
/// archaeology across every channel by hand.
///
/// Checks THIS instance first (host tier, no network) via the same
/// `ProcessBroker::list()` `handle_muxspect_list` uses (so "found" here
/// means the same thing `muxspect list` would show, not a different
/// existence check invented for this endpoint) and, for an `agent` query,
/// `reactive_handler.list_agents()` (same source `handle_muxspect_conversations`'s
/// host tier and `verify-sender` use).
///
/// Then checks every OTHER channel via the shared reactive registry
/// (`resolve_shared_reactive_dir` + `list_all_shared` — the exact mechanism
/// `handle_muxspect_conversations`'s cross-channel tier already uses, see
/// that handler's own doc comment for the security rationale) WITHOUT any
/// network call at all for basic existence: `AgentEntry` already carries
/// `block_id`/`agent_id`/`channel`/`local_url`, so a match there already
/// answers "which channel" before any forwarding happens. Only a MATCHED
/// cross-channel entry gets a forwarded `describe` call (same
/// single-forwarded-hop / timeout discipline as the conversations handler)
/// to fill in process/controller detail — unmatched channels cost nothing.
///
/// Always 200 — zero results is a legitimate answer ("not found on this
/// host, in any known channel"), not an error, same posture as every other
/// handler in this file. `results` can have more than one entry only if the
/// same block_id/agent name somehow exists in more than one place at once
/// (a real, worth-surfacing anomaly, not something to silently collapse to
/// the first match).
///
/// **Cross-channel `block_id` scope (reagent P2 on PR #2745):** the
/// cross-channel tier only searches the shared `AgentEntry` registry —
/// agent-registered blocks. A plain shell/terminal block, or any other
/// non-agent controller, in a DIFFERENT channel is not findable by
/// `block_id` here (the host tier above has no such limit — it searches
/// this instance's FULL `ProcessBroker::list()`, any controller type).
/// Reaching a non-agent controller cross-channel would need a remote
/// `/api/v1/muxspect/list`-style forward-and-filter, not just a registry
/// lookup — out of scope for this change; see
/// `SPEC_MUXSPECT_CROSS_INSTANCE_FIND_2026_08_22.md`'s Non-goals.
///
/// True when a forwarded `describe` response's `process_status.lifecycle`
/// reads `"unknown"` — `broker::process::Lifecycle::Unknown`'s own doc
/// comment: "no controller found for this block_id at all." A `None`
/// input (the forward itself failed/timed out) is NOT the same as this —
/// deliberately returns `false` for that case, since "we couldn't ask" is
/// not the same claim as "we asked and it's confirmed gone." Pure
/// (extracted from the async handler above) for direct unit testing —
/// reagent P1 on PR #2745 found the un-extracted inline version reported
/// "found": true unconditionally, with no test coverage of the "gone but
/// still registered" case at all.
fn describe_lifecycle_is_unknown(describe: Option<&serde_json::Value>) -> bool {
    describe
        .and_then(|d| d.get("process_status"))
        .and_then(|ps| ps.get("lifecycle"))
        .and_then(|l| l.as_str())
        == Some("unknown")
}

pub async fn handle_muxspect_find(
    State(state): State<AppState>,
    Query(q): Query<MuxspectFindQuery>,
) -> impl IntoResponse {
    if q.block_id.as_deref().unwrap_or("").is_empty() && q.agent.as_deref().unwrap_or("").is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "provide block_id or agent" })),
        )
            .into_response();
    }

    let own_channel = std::env::var("AGENTMUX_CHANNEL").unwrap_or_else(|_| "stable".to_string());
    let mut results = find_on_host(&state, &q, &own_channel);
    results.extend(find_in_other_channels(&state, &q, &own_channel).await);

    Json(json!({
        "query": { "block_id": q.block_id, "agent": q.agent },
        "results": results,
    }))
    .into_response()
}

/// Host tier: no network, the same source `handle_muxspect_list` and
/// `handle_muxspect_conversations` use. `list_agents()` (a mutex lock and a full clone of the
/// agent map) is fetched once, not once per block.
fn find_on_host(state: &AppState, q: &MuxspectFindQuery, own_channel: &str) -> Vec<serde_json::Value> {
    let mut results = Vec::new();
    let agents = state.reactive_handler.list_agents();
    for status in state.process_broker.list() {
        let block_matches = q.block_id.as_deref().is_some_and(|b| b == status.block_id);
        let agent_matches = q.agent.as_deref().is_some_and(|name| {
            agents
                .iter()
                .any(|r| r.block_id == status.block_id && r.agent_id.eq_ignore_ascii_case(name))
        });
        if !block_matches && !agent_matches {
            continue;
        }
        results.push(json!({
            "tier": "host",
            "channel": own_channel,
            "block_id": status.block_id,
            "found": true,
            "process_status": &status,
        }));
    }
    results
}

/// Cross-channel tier: `AgentEntry` already carries `block_id` and `agent_id`, so matching costs
/// no network call and only a match is forwarded. A registry match can be stale, so two checks
/// guard it: `should_evict_on_forward_failure` (the registry's own eviction test: real PID
/// liveness and the forward-failure grace age) drops entries already known to be stale, and a
/// forwarded `describe` whose lifecycle is "unknown" (the remote broker no longer knows the
/// block) is reported with `found: false`.
async fn find_in_other_channels(state: &AppState, q: &MuxspectFindQuery, own_channel: &str) -> Vec<serde_json::Value> {
    let mut results = Vec::new();
    if let Some(shared_dir) = crate::registry::resolve_shared_reactive_dir() {
        let local_url = state.local_web_url.clone();
        let matches: Vec<_> = crate::backend::reactive::registry::list_all_shared(&shared_dir)
            .into_iter()
            .filter(|e| e.channel != own_channel && e.local_url != local_url)
            .filter(|e| {
                q.block_id.as_deref().is_some_and(|b| b == e.block_id)
                    || q.agent.as_deref().is_some_and(|name| e.agent_id.eq_ignore_ascii_case(name))
            })
            .filter(|e| !crate::backend::reactive::registry::should_evict_on_forward_failure(e))
            .collect();

        let mut join_set = tokio::task::JoinSet::new();
        for entry in matches {
            let http_client = state.local_http_client.clone();
            join_set.spawn(async move {
                let fetch = http_client
                    .get(format!("{}/api/v1/muxspect/describe", entry.local_url))
                    .header(agentmux_common::AUTH_KEY_HEADER, &entry.auth_key)
                    .query(&[("block_id", entry.block_id.as_str())])
                    .send();

                let describe = match tokio::time::timeout(
                    std::time::Duration::from_millis(CROSS_CHANNEL_PREVIEW_TIMEOUT_MS),
                    fetch,
                )
                .await
                {
                    Ok(Ok(resp)) if resp.status().is_success() => resp.json::<serde_json::Value>().await.ok(),
                    _ => None, // timeout/connect/parse failure: still report the match, just without detail
                };

                let lifecycle_unknown = describe_lifecycle_is_unknown(describe.as_ref());

                json!({
                    "tier": "cross-channel",
                    "channel": entry.channel,
                    "block_id": entry.block_id,
                    "agent_id": entry.agent_id,
                    "found": !lifecycle_unknown,
                    "describe": describe,
                })
            });
        }
        while let Some(res) = join_set.join_next().await {
            if let Ok(value) = res {
                results.push(value);
            }
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn json_body(resp: axum::response::Response) -> serde_json::Value {
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        serde_json::from_slice(&body).unwrap()
    }

    // reagent P1 on PR #2745 — pins describe_lifecycle_is_unknown, the
    // pure piece extracted from handle_muxspect_find's cross-channel
    // staleness check.
    #[test]
    fn describe_lifecycle_is_unknown_true_for_lifecycle_unknown() {
        let describe = json!({ "process_status": { "lifecycle": "unknown" } });
        assert!(describe_lifecycle_is_unknown(Some(&describe)));
    }

    #[test]
    fn describe_lifecycle_is_unknown_false_for_a_real_lifecycle() {
        for lifecycle in ["running", "idle", "done", "error"] {
            let describe = json!({ "process_status": { "lifecycle": lifecycle } });
            assert!(!describe_lifecycle_is_unknown(Some(&describe)), "lifecycle={lifecycle}");
        }
    }

    #[test]
    fn describe_lifecycle_is_unknown_false_when_the_forward_itself_failed() {
        // None (the describe call timed out/errored) is NOT the same claim
        // as "confirmed gone" — "we couldn't ask" must not read as "unknown".
        assert!(!describe_lifecycle_is_unknown(None));
    }

    #[test]
    fn describe_lifecycle_is_unknown_false_for_malformed_or_missing_fields() {
        assert!(!describe_lifecycle_is_unknown(Some(&json!({}))));
        assert!(!describe_lifecycle_is_unknown(Some(&json!({ "process_status": {} }))));
        assert!(!describe_lifecycle_is_unknown(Some(&json!({ "process_status": { "lifecycle": 123 } }))));
    }

    fn find_query(block_id: Option<&str>, agent: Option<&str>) -> Query<MuxspectFindQuery> {
        Query(MuxspectFindQuery { block_id: block_id.map(str::to_string), agent: agent.map(str::to_string) })
    }

    #[tokio::test]
    async fn handle_muxspect_find_without_a_block_or_an_agent_is_a_400() {
        for (block_id, agent) in [(None, None), (Some(""), None), (None, Some("")), (Some(""), Some(""))] {
            let state = crate::server::tests::test_state();
            let resp = handle_muxspect_find(State(state), find_query(block_id, agent)).await.into_response();
            assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{block_id:?} {agent:?}");
            let body = json_body(resp).await;
            assert_eq!(body["error"], "provide block_id or agent");
        }
    }

    #[tokio::test]
    async fn handle_muxspect_find_for_an_unknown_block_is_a_200_with_no_host_match_and_echoes_the_query() {
        let state = crate::server::tests::test_state();
        let unique = uuid::Uuid::new_v4();
        let block_id = format!("find-test-block-{unique}");
        let resp = handle_muxspect_find(State(state), find_query(Some(&block_id), None)).await.into_response();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = json_body(resp).await;
        assert_eq!(body["query"]["block_id"], block_id);
        assert_eq!(body["query"]["agent"], serde_json::Value::Null);
        let results = body["results"].as_array().expect("results array");
        assert!(results.iter().all(|r| r["tier"] != "host"), "no host controller for this block: {results:?}");
    }

    #[tokio::test]
    async fn handle_muxspect_find_for_an_unknown_agent_echoes_the_query_and_matches_nothing_on_the_host_tier() {
        let state = crate::server::tests::test_state();
        let unique = uuid::Uuid::new_v4();
        let agent = format!("find-test-agent-{unique}");
        let resp = handle_muxspect_find(State(state), find_query(None, Some(&agent))).await.into_response();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = json_body(resp).await;
        assert_eq!(body["query"]["agent"], agent);
        let results = body["results"].as_array().expect("results array");
        assert!(results.iter().all(|r| r["tier"] != "host"), "{results:?}");
    }
}

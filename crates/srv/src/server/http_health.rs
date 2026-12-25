// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Health, diagnostics, LAN instances, discovery, WPS publish.
//! Split out of server/mod.rs unchanged (SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md §4.1).

use super::*;

// ---- Health ----

/// `status` is `ok`, or `degraded` when the messaging path is stuck or srv is panicking in bulk (`messaging_health`). The HTTP
/// status stays 200 either way: `agentmux`'s `health_ok` reads anything else as "no server here".
pub(super) async fn health_handler(State(state): State<AppState>) -> Json<serde_json::Value> {
    let messaging = super::messaging_health::MessagingHealth::probe(state.reactive_handler).await;
    Json(json!({
        "status": messaging.status(),
        "version": state.version,
        "messaging": messaging.to_json(),
    }))
}

/// Saga durability PR 2 — operator visibility into the durable saga
/// log. Returns the most-recent 50 saga lifecycle rows + an in-flight
/// count derived from `unresolved_sagas`.
///
/// **Why a JSON HTTP endpoint and not a launcher `--diag sagas`
/// pipe-IPC client.** The `--diag srv` pipe transport (see
/// `crates/launcher/src/diag.rs`) routes through `Tool` registration
/// + a 2 s observation window with `GetSrvSnapshot` + `GetEvents`.
/// Adding `GetSagaLogSnapshot` to the IPC `Command` enum + an
/// `Event::SagaLogSnapshot` variant with a Vec of `SagaSnapshot`
/// triples the touched-files surface for one operator command.
/// JSON HTTP is the precedent for raw operator queries (cf
/// `/api/lan-instances`) and matches the spec §9 PR 2 phrasing
/// "tightened scope". Promoting to first-class `--diag sagas` via
/// pipe IPC is a follow-up if anyone asks.
///
/// Operator workflow today:
/// ```text
/// curl -s -H "X-AuthKey: $KEY" http://127.0.0.1:$PORT/agentmux/diag/sagas | jq .
/// ```
/// Response shape:
/// ```json
/// {
///   "recent": [ { "saga_id": ..., "name": ..., "state": ..., ... }, ... ],
///   "in_flight_count": 1,
///   "recently_failed_count": 0,
///   "total_returned": 50
/// }
/// ```
pub(super) async fn handle_diag_sagas(State(state): State<AppState>) -> Json<serde_json::Value> {
    const LIMIT: u32 = 50;
    let recent = match state.saga_log.snapshot_recent(LIMIT) {
        Ok(rows) => rows,
        Err(e) => {
            return Json(json!({
                "error": format!("snapshot_recent failed: {}", e),
            }));
        }
    };
    let in_flight = match state.saga_log.unresolved_sagas() {
        Ok(rows) => rows.len(),
        Err(e) => {
            tracing::warn!("[diag/sagas] unresolved_sagas failed: {}", e);
            0
        }
    };
    let recently_failed = recent
        .iter()
        .filter(|s| s.state == "failed" || s.state == "failed_compensation")
        .count();
    Json(json!({
        "recent": recent,
        "in_flight_count": in_flight,
        "recently_failed_count": recently_failed,
        "total_returned": recent.len(),
    }))
}

pub(super) async fn handle_lan_instances(State(state): State<AppState>) -> Json<serde_json::Value> {
    Json(json!(state.lan_discovery.get_instances()))
}

/// `GET /agentmux/discovery` — a unified, agent-facing view of what exists and
/// what is reachable across the muxbus delivery tiers, so an agent can resolve a
/// target before sending. Aggregates:
///   - `host.addressable`: the authoritative Tier-1/2 reachable set
///     (`reactive_handler.list_agents()` — every entry has a live block_id).
///   - `host.agents`: this host's agent directory (SQLite `instance_list`),
///     each flagged `addressable` iff its name is in the reachable set.
///   - `lan`: Tier-3 mDNS peers (each `LanInstance` carries its own `agents`).
///   - `wan.local_agents_subscribed`: **this host's own** agents that are
///     subscribed to the Tier-4 cloud relay (empty when no token). It is NOT a
///     list of remote agents reachable over WAN — nothing here can answer that
///     question, because the relay exposes no directory. Named
///     `wan.subscribed_agents` until 2026-09-06, which read as "agents
///     reachable via cloud" under a heading called `wan` in a response whose
///     whole purpose is reachability, and produced a wrong diagnosis. See
///     REPORT_NETWORK_ARCHITECTURE_DRYNESS_AND_ROBUST_LAN_2026_09_06.md §6.
/// Addressing is case-insensitive (registration lowercases the key). Authed like
/// the other reactive routes; agents reach it via AGENTMUX_LOCAL_URL + X-AuthKey.
/// See SPEC_MUXBUS_AGENT_DISCOVERY_AND_PERSISTENT_DELIVERY_2026_06_16.
pub(super) async fn handle_discovery(State(state): State<AppState>) -> Json<serde_json::Value> {
    // Tier-1/2 reachable set — the authoritative "addressable" answer. Keep the
    // live block_id per name (lowercased) so an addressable row can surface its
    // real delivery block; the SQLite directory below does not carry one.
    let reachable = state.reactive_handler.list_agents();
    let agents = host_agents(&state).await;

    let wan_agents = crate::muxbus::cloud_subscriber::get_global_subscriber()
        .map(|s| s.subscribed_agents())
        .unwrap_or_default();

    let lan = state.lan_discovery.get_instances();
    let version = state.version.clone();
    let local_url = state.local_web_url.clone();
    let cross_channel = cross_channel_agents(&local_url);

    Json(json!({
        "host": {
            "version": version,
            "hostname": state.hostname.clone(),
            // So a QR- or manually-paired client can name this channel
            // (SPEC_LAN_FLEET_FEED_2026_10_03.md §5).
            "channel": crate::backend::reactive::registry::local_channel_id(), "build_kind": agentmux_common::build_kind::build_kind().label(),
            "local_url": local_url,
            "addressable": reachable,
            "agents": agents,
            // The assistants the person connected: read-only entries, not agents (they have no pane or process).
            "assistants": crate::server::assistant::discovery_rows(),
            "cross_channel": cross_channel, "unreadable": unreadable_records(&state),
        },
        "lan": lan,
        "wan": { "local_agents_subscribed": wan_agents },
    }))
}

/// This host's agent directory, as `host.agents` of the discovery answer has it.
pub(super) async fn host_agents(state: &AppState) -> Vec<serde_json::Value> {
    let reachable_block = state.reactive_handler.list_agents().into_iter().map(|a| (a.agent_id.to_lowercase(), a.block_id)).collect();
    host_agent_rows(state, &reachable_block).await
}

/// This host's agent directory: the live SQLite instances, then the agents created on another channel of
/// this host that have a definition and no row here yet. `reachable_block` maps a lowercased agent name to
/// its live block.
async fn host_agent_rows(
    state: &AppState,
    reachable_block: &std::collections::HashMap<String, String>,
) -> Vec<serde_json::Value> {
    // Host directory (live SQLite instances). `instance_list` already excludes
    // hidden (user_hidden = 0) and template rows in SQL, and the consolidated
    // path leaves block_id/status empty (storage/agents/instance.rs) — so addressability AND the
    // live block_id come from the reachable set. `block_id` is null for a
    // known-but-unreachable agent; the always-empty `status` is omitted.
    let instances = state.mstore.instance_list(None, None).unwrap_or_default();
    // Each agent's seat, by its definition (SPEC_AGENT_SEATS_IN_THE_UI_2026_10_23.md
    // §4): `null` when it has none.
    let defs = state.mstore.agent_def_list().unwrap_or_default();
    // What a routine message to each would do now (`availability_view`).
    let cold_after_ms = crate::backend::cold_hold::cold_after_ms(&state.config_watcher.get_full_config().settings.extra)
        .and_then(|ms| u64::try_from(ms).ok());
    let (now_ms, net) = (agentmux_common::time::now_ms_u64(), crate::connectivity::status());
    // Every created agent's runtime state, with or without a pane (`agent_runtime::list`).
    let runtime: std::collections::HashMap<String, crate::server::agent_runtime::AgentRuntime> = {
        let looked = state.clone();
        tokio::task::spawn_blocking(move || crate::server::agent_runtime::list(&looked, now_ms))
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|r| (r.agent_id.clone(), r))
            .collect()
    };
    let listed: std::collections::HashSet<String> = instances.iter().map(|i| i.id.clone()).collect();
    let mut agents: Vec<serde_json::Value> = instances
        .into_iter()
        .map(|i| {
            // A row with no name of its own (one made before names were stored on it) is listed under its
            // definition's, so it isn't a nameless entry that no name reaches.
            let name = listed_name(&i.instance_name, runtime.get(&i.id).map(|r| r.name.as_str()));
            let live_block = (!name.is_empty()).then(|| reachable_block.get(&name.to_lowercase()).cloned()).flatten();
            // By the agent's UID, not its name: two agents can share a display name, and a name
            // the registry normalised ("Loap #3") misses the name-keyed map above.
            let availability_block = super::availability_view::block_of_uid(&state.reactive_handler, &i.id);
            json!({
                "name": name,
                "id": i.id,
                "definition_id": i.definition_id,
                "working_directory": i.working_directory,
                "addressable": live_block.is_some(),
                "block_id": live_block,
                "seat": crate::backend::agent_seat::summary_in(&state.mstore, &defs, &i.definition_id),
                "spend": super::spend_watch::view(&state.mstore, &state.identity_store, &state.config_watcher.get_settings().extra, &defs, &i.definition_id),
                "availability": super::availability_view::describe_block(&state.mstore, availability_block.as_deref(), runtime.get(&i.id).and_then(|r| r.block_id.as_deref()), &net, cold_after_ms, now_ms),
                "runtime": runtime.get(&i.id),
            })
        })
        .collect();
    // An agent created on another channel of this host has a definition and no row here yet.
    let mut elsewhere: Vec<&crate::server::agent_runtime::AgentRuntime> =
        runtime.values().filter(|r| !listed.contains(&r.agent_id)).collect();
    elsewhere.sort_by(|a, b| a.agent_id.cmp(&b.agent_id));
    agents.extend(elsewhere.into_iter().map(|r| {
        json!({
            "name": r.name,
            "id": r.agent_id,
            "definition_id": r.agent_id,
            "addressable": false,
            "block_id": r.block_id,
            "seat": crate::backend::agent_seat::summary_in(&state.mstore, &defs, &r.agent_id),
            "availability": super::availability_view::describe_block(&state.mstore, None, r.block_id.as_deref(), &net, cold_after_ms, now_ms),
            "runtime": r,
        })
    }));
    agents
}

/// Tier 2b — other channels' agents on this same host (issue #1916), via
/// the host-global shared registry. Excludes this instance's own channel
/// (already covered by `agents`/`addressable`) and this instance's
/// own URL (a stale self-entry from a prior crash, if any).
fn cross_channel_agents(local_url: &str) -> Vec<serde_json::Value> {
    let own_channel = std::env::var("AGENTMUX_CHANNEL").unwrap_or_else(|_| "stable".to_string());
    crate::registry::resolve_shared_reactive_dir()
        .map(|shared_dir| {
            crate::backend::reactive::registry::list_all_shared(&shared_dir)
                .into_iter()
                .filter(|e| e.channel != own_channel && e.local_url != local_url)
                .map(|e| {
                    json!({
                        "name": e.agent_id,
                        "channel": e.channel,
                        "local_url": e.local_url,
                        "block_id": e.block_id,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The agent records on this host that this build cannot read (a newer AgentMux wrote them, or the file is damaged), each with
/// why: they are on disk and kept exactly as they are, but they are not in `agents`, and an agent that does not appear is a
/// question nobody can answer. `kind` says which record it is (`definition` or `instance`).
fn unreadable_records(state: &AppState) -> Vec<serde_json::Value> {
    let row = |kind: &str, r: crate::registry::UnreadableRecord| json!({ "kind": kind, "id": r.id, "name": r.name, "provider": r.provider, "reason": r.reason });
    let defs = state.mstore.shared_def_registry().and_then(|d| d.list_unreadable().ok()).unwrap_or_default();
    let instances = state.mstore.shared_agent_registry().and_then(|r| r.list_unreadable().ok()).unwrap_or_default();
    defs.into_iter().map(|r| row("definition", r)).chain(instances.into_iter().map(|r| row("instance", r))).collect()
}

/// The name a host agent is listed under: its row's, else its definition's.
fn listed_name(instance_name: &str, definition_name: Option<&str>) -> String {
    if instance_name.is_empty() { definition_name.unwrap_or_default().to_string() } else { instance_name.to_string() }
}

pub(super) async fn stub_501() -> impl IntoResponse {
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(json!({"error": "not implemented"})),
    )
}

/// Auth-gated MPS publish endpoint
/// (SPEC_STREAMING_BASH_RUNNER_2026_05_11.md §3.2). `agentmux-bashwrap`
/// POSTs here while running a Bash command; we forward to the
/// in-process MPS broker so subscribed frontends receive the event.
/// A client event declared in `mps_events` (`client_events!`) must carry its
/// payload type, or it is refused with 400; any other event `mps_events`
/// declares is srv's alone, and refused with 400.
pub(super) async fn handle_wps_publish(
    State(state): State<AppState>,
    Json(req): Json<WpsPublishRequest>,
) -> impl IntoResponse {
    // Note: this endpoint used to special-case `compaction_started` to
    // forward into the target block's `HealthMonitor` (silence-detector
    // compaction awareness) — removed along with the unresponsive
    // detector itself, see
    // docs/specs/SPEC_REMOVE_AGENT_UNRESPONSIVE_DETECTION_2026_08_25.md.
    // `agentmux-bashwrap`'s `precompact` POST still lands here and is now
    // a harmless no-op broadcast like any other MPS event — left as-is
    // rather than removing the route, since deleting it isn't warranted
    // just to avoid one no-op publish.
    // A wrapper's report of which tool call it runs (Tower's "started by"):
    // kept here, not broadcast, since the pane would take an unknown op for
    // output (`backend::tool_calls`).
    if req.event == "tool_chunk" {
        if let Some((pid, call)) = crate::backend::tool_calls::parse_report(&req.scopes, &req.data) {
            crate::backend::tool_calls::record(pid, call);
            return (StatusCode::OK, Json(json!({"ok": true})));
        }
    }
    // A declared client event goes out typed, or not at all if its data isn't its payload.
    match crate::backend::mps_events::publish_client_event(&state.broker, &req.event, &req.data, &req.scopes, req.persist) {
        Some(Ok(())) => return (StatusCode::OK, Json(json!({"ok": true}))),
        Some(Err(e)) => return (StatusCode::BAD_REQUEST, Json(json!({"error": e}))),
        None => {}
    }
    // Any other declared event is srv's: its subscribers read it as its payload type.
    if crate::backend::mps_events::is_srv_event(&req.event) {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": format!("{}: only srv publishes this event", req.event)})));
    }
    // untyped-relay: publishes an undeclared event a process outside srv built (an external
    // tool), as it was sent.
    let event = crate::backend::mps::MuxEvent {
        event: req.event,
        scopes: req.scopes,
        sender: String::new(),
        persist: req.persist,
        data: Some(req.data),
    };
    state.broker.publish(event);
    (StatusCode::OK, Json(json!({"ok": true})))
}

#[cfg(test)]
mod name_tests {
    use super::listed_name;

    #[test]
    fn a_row_with_no_name_is_listed_under_its_definitions() {
        assert_eq!(listed_name("Loap #3", Some("Loap-3")), "Loap #3", "the row's own name wins");
        assert_eq!(listed_name("", Some("Tansy")), "Tansy");
        assert_eq!(listed_name("", None), "", "no definition either: still empty, not invented");
    }
}

#[cfg(test)]
mod unreadable_tests {
    use super::*;

    #[tokio::test]
    async fn discovery_lists_the_records_it_cannot_read_with_why_instead_of_leaving_the_agent_out() {
        let state = crate::server::tests::test_state();
        let dir = tempfile::tempdir().unwrap();
        state.mstore.set_def_registry(std::sync::Arc::new(crate::registry::DefinitionStore::open(dir.path().join("definitions")).unwrap()));
        assert!(unreadable_records(&state).is_empty());
        let newer = json!({ "schema_version": 2, "data": { "id": "nova-id", "name": "Nova", "provider": "claude" } });
        std::fs::write(dir.path().join("definitions").join("nova-id.json"), serde_json::to_vec_pretty(&newer).unwrap()).unwrap();
        let listed = unreadable_records(&state);
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!((listed[0]["kind"].as_str(), listed[0]["id"].as_str(), listed[0]["name"].as_str()), (Some("definition"), Some("nova-id"), Some("Nova")));
        assert!(listed[0]["reason"].as_str().unwrap().contains("newer AgentMux"), "{listed:?}");
    }
}

#[cfg(test)]
mod discovery_tests {
    use super::*;

    async fn discover(state: &AppState) -> serde_json::Value {
        let Json(body) = handle_discovery(State(state.clone())).await;
        body
    }

    #[tokio::test]
    async fn discovery_has_a_host_a_lan_and_a_wan_section() {
        let state = crate::server::tests::test_state();
        let body = discover(&state).await;
        let host = &body["host"];
        assert_eq!(host["hostname"], "test-host");
        for key in ["version", "channel", "build_kind", "local_url", "addressable", "agents", "assistants", "cross_channel", "unreadable"] {
            assert!(host.get(key).is_some(), "host.{key} missing: {host}");
        }
        assert!(host["addressable"].is_array() && host["agents"].is_array() && host["assistants"].is_array() && host["unreadable"].is_array());
        assert!(body["lan"].is_array());
        assert!(body["wan"]["local_agents_subscribed"].is_array());
    }

    #[tokio::test]
    async fn a_registered_agent_is_in_the_addressable_set_with_its_block() {
        let state = crate::server::tests::test_state();
        let unique = uuid::Uuid::new_v4();
        let (agent, block) = (format!("discovery-agent-{unique}"), format!("discovery-block-{unique}"));
        state.reactive_handler.register_agent(&agent, &block, None).unwrap();
        let body = discover(&state).await;
        let found = body["host"]["addressable"].as_array().unwrap().iter().find(|a| a["agent_id"] == agent.as_str()).cloned();
        assert_eq!(found.expect("registered agent is addressable")["block_id"], block);
    }

    #[tokio::test]
    async fn a_defined_agent_with_no_pane_is_listed_as_not_addressable() {
        let state = crate::server::tests::test_state();
        let mut def = crate::backend::storage::agents::test_agent_def("quiet-agent-id", "Quiet", "claude", "host", 1, "");
        state.mstore.agent_def_insert(&mut def).unwrap();
        let body = discover(&state).await;
        let agents = body["host"]["agents"].as_array().unwrap();
        let row = agents.iter().find(|a| a["definition_id"] == "quiet-agent-id").unwrap_or_else(|| panic!("{agents:?}")).clone();
        assert_eq!(row["name"], "Quiet");
        assert_eq!(row["addressable"], false);
        assert!(row["block_id"].is_null());
        assert!(row.get("availability").is_some() && row.get("runtime").is_some() && row.get("seat").is_some());
    }
}

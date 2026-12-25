// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents env_get` and `env_set` (`POST /api/v1/agent/env`), through the handler.

use super::*;
use crate::backend::reactive::handler::get_global_handler;
use crate::backend::storage::agents::test_agent_def;
use crate::server::tests::test_state;

fn agent(state: &AppState, agent_type: &str, seeded: bool) -> AgentDefinition {
    let id = uuid::Uuid::new_v4().to_string();
    let mut def = test_agent_def(&id, &format!("Env {}", &id[..8]), "claude", agent_type, 1, "");
    def.is_seeded = i64::from(seeded);
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.mstore.agent_def_get(&id).unwrap().unwrap()
}

async fn call(state: &AppState, caller: Option<&AgentDefinition>, body: Value) -> (StatusCode, Value) {
    let caller = caller.map(|d| Extension(Caller::Agent { uid: d.id.clone() }));
    let req: AgentEnvRequest = serde_json::from_value(body).unwrap();
    let resp = handle_agent_env(State(state.clone()), caller, Json(req)).await;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn stored(state: &AppState, def: &AgentDefinition) -> Option<String> {
    state.mstore.agent_content_get(&def.id, "env").unwrap().map(|c| c.content)
}

fn audited(def: &AgentDefinition, target: &AgentDefinition) -> Vec<crate::backend::reactive::AuditLogEntry> {
    get_global_handler()
        .get_audit_log(usize::MAX)
        .into_iter()
        .filter(|e| e.source_agent.as_deref() == Some(def.slug.as_str()) && e.target_agent == target.slug)
        .collect()
}

#[tokio::test]
async fn an_agent_sets_and_reads_its_own_environment() {
    let state = test_state();
    let me = agent(&state, "host", false);
    let (status, body) = call(&state, Some(&me), json!({ "action": "get" })).await;
    assert_eq!((status, body["lines"].as_str()), (StatusCode::OK, Some("")), "{body}");

    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "set": { "RUST_BACKTRACE": "vim", "RUST_LOG": "debug" } })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["changed"]["added"], json!({ "RUST_BACKTRACE": "vim", "RUST_LOG": "debug" }));
    assert!(body["note"].as_str().unwrap().contains("next launch"), "{body}");
    assert_eq!(stored(&state, &me).as_deref(), Some("RUST_BACKTRACE=vim\nRUST_LOG=debug\n"));

    let (_, body) = call(&state, Some(&me), json!({ "action": "set", "set": { "RUST_BACKTRACE": "nano" }, "unset": ["RUST_LOG"] })).await;
    assert_eq!(body["changed"]["changed"]["RUST_BACKTRACE"], json!({ "from": "vim", "to": "nano" }), "{body}");
    assert_eq!(body["changed"]["removed"], json!(["RUST_LOG"]));
    let (_, body) = call(&state, Some(&me), json!({ "action": "get", "agent": me.slug })).await;
    assert_eq!(body["lines"], "RUST_BACKTRACE=nano\n");
    assert_eq!(body["agent"]["id"], json!(me.id));
}

/// The pane an agent already has launches with the `cmd:env` it was made with: a saved change reaches it.
#[tokio::test]
async fn a_change_reaches_the_environment_of_the_pane_the_agent_already_has() {
    let state = test_state();
    let (me, target) = (agent(&state, "host", false), agent(&state, "host", false));
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": target.id, "set": { "RUST_LOG": "info", "TZ": "UTC" } })).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // A parked pane, opened with that environment and one name of the provider's own.
    let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    block.meta.insert("agentId".into(), json!(target.id));
    block.meta.insert(crate::persist_subscriber::parked::PARKED_META_KEY.into(), json!(true));
    block.meta.insert("cmd:env".into(), json!({ "RUST_LOG": "info", "TZ": "UTC", "LANG": "provider", "AGENTMUX_AGENT_ID": "x" }));
    state.mstore.insert(&mut block).unwrap();

    let (status, body) = call(
        &state,
        Some(&me),
        json!({ "action": "set", "agent": target.id, "set": { "RUST_LOG": "debug", "RUST_BACKTRACE": "1", "LANG": "mine" }, "unset": ["TZ"] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["note"].as_str().unwrap().contains("its pane's launch environment is updated now"), "{body}");

    let after = state.mstore.get::<crate::backend::obj::Block>(&block.oid).unwrap().unwrap();
    assert_eq!(
        after.meta.get("cmd:env"),
        Some(&json!({ "RUST_LOG": "debug", "RUST_BACKTRACE": "1", "LANG": "provider", "AGENTMUX_AGENT_ID": "x" })),
        "a changed name changes, an added one is added, a removed one goes, and one the provider owns is left alone"
    );
}

#[tokio::test]
async fn an_agent_sets_another_agents_environment_by_slug_or_id() {
    let state = test_state();
    let (me, other) = (agent(&state, "host", false), agent(&state, "host", false));
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": other.slug, "set": { "TZ": "1" } })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(stored(&state, &other).as_deref(), Some("TZ=1\n"));
    assert_eq!(stored(&state, &me), None);
    let (status, _) = call(&state, Some(&me), json!({ "action": "set", "agent": other.id, "set": { "LANG": "2" } })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stored(&state, &other).as_deref(), Some("TZ=1\nLANG=2\n"));
    let (status, body) = call(&state, Some(&me), json!({ "action": "get", "agent": "no-such-agent" })).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

#[tokio::test]
async fn a_template_has_no_environment_to_set() {
    let state = test_state();
    let (me, template) = (agent(&state, "host", false), agent(&state, "host", true));
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": template.id, "set": { "TZ": "1" } })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(stored(&state, &template), None);
}

#[tokio::test]
async fn reserved_credential_and_secret_looking_input_is_refused_and_nothing_is_written() {
    let state = test_state();
    let me = agent(&state, "host", false);
    for set in [
        json!({ "AGENTMUX_AGENT_ID": "x" }),
        json!({ "PATH": "/x" }),
        json!({ "HOME": "/x" }),
        json!({ "GH_CONFIG_DIR": "/x" }),
        json!({ "CLAUDE_CONFIG_DIR": "/x" }),
        json!({ "CODEX_HOME": "/x" }),
        json!({ "OPENAI_API_KEY": "x" }),
        json!({ "OPENAI_BASE_URL": "http://x" }),
        json!({ "ANTHROPIC_API_KEY": concat!("sk-ant", "-api03-abcdefghijklmnopqrstuvwxyz0123456789") }),
        json!({ "ANTHROPIC_BASE_URL": "http://user:pw@x" }),
        json!({ "SERVICE_TOKEN": "x" }),
        json!({ "FORCE_COLOR": concat!("ghp", "_abcdefghijklmnopqrstuvwxyz0123456789") }),
        json!({ "bad name": "x" }),
    ] {
        let (status, body) = call(&state, Some(&me), json!({ "action": "set", "set": set })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{set}: {body}");
    }
    let (status, _) = call(&state, Some(&me), json!({ "action": "set", "unset": ["PATH"] })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(&state, Some(&me), json!({ "action": "set", "lines": "# ok\nPATH=/x\n" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(stored(&state, &me), None);
}

#[tokio::test]
async fn the_size_is_bounded() {
    let state = test_state();
    let me = agent(&state, "host", false);
    let lines = "TZ=1\n".repeat(65);
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "lines": lines })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("at most 64"), "{body}");
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "lines": format!("TZ={}\n", "x".repeat(5000)) })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    // 64 lines, under 4 KiB: accepted.
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "lines": "TZ=1\n".repeat(64) })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // An edit that would grow it past the limit is refused too.
    let (status, _) = call(&state, Some(&me), json!({ "action": "set", "set": { "LANG": "2" } })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn lines_are_stored_exactly_as_written_comments_and_blanks_included() {
    let state = test_state();
    let me = agent(&state, "host", false);
    let text = "# tools\n\nRUST_BACKTRACE=vim   \n\n  # indented note\nMCP_TIMEOUT=hello world = 1\n";
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "lines": text })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(stored(&state, &me).as_deref(), Some(text));
    // An edit leaves the comments and the blank lines where they were.
    let (_, _) = call(&state, Some(&me), json!({ "action": "set", "set": { "RUST_BACKTRACE": "nano" } })).await;
    assert_eq!(
        stored(&state, &me).as_deref(),
        Some("# tools\n\nRUST_BACKTRACE=nano\n\n  # indented note\nMCP_TIMEOUT=hello world = 1\n")
    );
    // A value comes back as it went in.
    let (_, body) = call(&state, Some(&me), json!({ "action": "get" })).await;
    assert!(body["lines"].as_str().unwrap().contains("MCP_TIMEOUT=hello world = 1"), "{body}");
}

#[tokio::test]
async fn a_line_that_would_be_skipped_at_launch_is_refused() {
    let state = test_state();
    let me = agent(&state, "host", false);
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "lines": "TZ=1\nnot a setting\n" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("line 2"), "{body}");
}

#[tokio::test]
async fn a_container_agent_edits_environments_as_a_host_agent_does() {
    let state = test_state();
    let (container, host) = (agent(&state, "container", false), agent(&state, "host", false));
    let (status, out) = call(&state, Some(&container), json!({ "action": "set", "set": { "TZ": "1" } })).await;
    assert_eq!(status, StatusCode::OK, "{out}");
    assert_eq!(stored(&state, &container).as_deref(), Some("TZ=1\n"));
    let (status, out) = call(&state, Some(&container), json!({ "action": "get" })).await;
    assert_eq!(status, StatusCode::OK, "{out}");
    let (status, _) = call(&state, Some(&container), json!({ "action": "set", "agent": host.id, "set": { "LANG": "2" } })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stored(&state, &host).as_deref(), Some("LANG=2\n"));
    // The rules a host caller has: a name an agent may not set is refused, and nothing is written.
    let (status, _) = call(&state, Some(&container), json!({ "action": "set", "set": { "PATH": "/x" } })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(stored(&state, &container).as_deref(), Some("TZ=1\n"));
}

#[tokio::test]
async fn a_container_agents_environment_is_edited_as_a_target_like_a_hosts() {
    let state = test_state();
    let (container, host) = (agent(&state, "container", false), agent(&state, "host", false));
    let (status, out) = call(&state, Some(&host), json!({ "action": "set", "agent": container.id, "set": { "TZ": "1" } })).await;
    assert_eq!(status, StatusCode::OK, "{out}");
    assert_eq!(stored(&state, &container).as_deref(), Some("TZ=1\n"));
    let (status, out) = call(&state, Some(&host), json!({ "action": "set", "agent": container.slug, "lines": "LANG=2\n" })).await;
    assert_eq!(status, StatusCode::OK, "{out}");
    let (status, out) = call(&state, Some(&host), json!({ "action": "get", "agent": container.id })).await;
    assert_eq!(status, StatusCode::OK, "{out}");
}

#[tokio::test]
async fn a_request_without_an_agent_token_is_refused_and_never_the_operator() {
    let state = test_state();
    let target = agent(&state, "host", false);
    let (status, body) = call(&state, None, json!({ "action": "set", "agent": target.id, "set": { "TZ": "1" } })).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(stored(&state, &target), None);
}

#[tokio::test]
async fn the_audit_log_names_the_calling_agent_and_the_definition_without_values() {
    let state = test_state();
    let (me, other) = (agent(&state, "host", false), agent(&state, "host", false));
    let (_, body) = call(&state, Some(&me), json!({ "action": "set", "agent": other.id, "set": { "RUST_BACKTRACE": "vim-secret-looking-no" } })).await;
    let entries = audited(&me, &other);
    let entry = entries.iter().find(|e| e.request_id == body["audit_id"].as_str().unwrap()).expect("an audit entry");
    assert!(entry.success);
    assert_eq!(entry.source_agent.as_deref(), Some(me.slug.as_str()));
    let reason = entry.reason.as_deref().unwrap();
    assert!(reason.contains(&me.id) && reason.contains(&other.id) && reason.contains("added [RUST_BACKTRACE]"), "{reason}");
    assert!(!reason.contains("vim-secret"), "values stay out of the audit log: {reason}");

    // A refused attempt is recorded as one.
    let (status, _) = call(&state, Some(&me), json!({ "action": "set", "agent": other.id, "set": { "PATH": "/x" } })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(audited(&me, &other).iter().any(|e| !e.success && e.reason.as_deref().is_some_and(|r| r.contains("refused"))));
}

#[tokio::test]
async fn the_operators_credential_values_are_hidden_from_an_agent_and_survive_its_edits() {
    let state = test_state();
    let me = agent(&state, "host", false);
    // The operator wrote these in My Agents, through setagentcontent.
    state
        .mstore
        .agent_content_set(&AgentContent {
            agent_id: me.id.clone(),
            content_type: "env".into(),
            content: "SERVICE_TOKEN=operator-value-123\nRUST_BACKTRACE=vim\n".into(),
            updated_at: 1,
        })
        .unwrap();
    let (_, body) = call(&state, Some(&me), json!({ "action": "get" })).await;
    assert_eq!(body["lines"], "SERVICE_TOKEN=[hidden]\nRUST_BACKTRACE=vim\n");
    // Writing the shown text back leaves the secret as it was.
    let (status, _) = call(&state, Some(&me), json!({ "action": "set", "lines": "SERVICE_TOKEN=[hidden]\nRUST_BACKTRACE=vim\n" })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stored(&state, &me).as_deref(), Some("SERVICE_TOKEN=operator-value-123\nRUST_BACKTRACE=vim\n"));
    // So does a whole text that leaves the line out, or tries a value of its own.
    let (status, _) = call(&state, Some(&me), json!({ "action": "set", "lines": "RUST_BACKTRACE=emacs\n" })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stored(&state, &me).as_deref(), Some("RUST_BACKTRACE=emacs\nSERVICE_TOKEN=operator-value-123\n"));
    let (status, _) = call(&state, Some(&me), json!({ "action": "set", "lines": "SERVICE_TOKEN=mine\n" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(stored(&state, &me).as_deref(), Some("RUST_BACKTRACE=emacs\nSERVICE_TOKEN=operator-value-123\n"));
    let (status, _) = call(&state, Some(&me), json!({ "action": "set", "set": { "RUST_BACKTRACE": "vim" } })).await;
    assert_eq!(status, StatusCode::OK);
    // An edit of another variable leaves it as the operator wrote it.
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "set": { "RUST_BACKTRACE": "nano" } })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(stored(&state, &me).as_deref(), Some("RUST_BACKTRACE=nano\nSERVICE_TOKEN=operator-value-123\n"));
    assert!(!body.to_string().contains("operator-value-123"), "{body}");
}

#[tokio::test]
async fn a_change_with_no_effect_writes_nothing() {
    let state = test_state();
    let me = agent(&state, "host", false);
    call(&state, Some(&me), json!({ "action": "set", "set": { "TZ": "1" } })).await;
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "set": { "TZ": "1" } })).await;
    assert_eq!((status, body["note"].as_str()), (StatusCode::OK, Some("nothing changed")), "{body}");
}

#[tokio::test]
async fn a_set_that_says_what_to_set_is_required_and_lines_exclude_the_edits() {
    let state = test_state();
    let me = agent(&state, "host", false);
    for body in [
        json!({ "action": "set" }),
        json!({ "action": "set", "lines": "TZ=1\n", "set": { "LANG": "2" } }),
        json!({ "action": "delete" }),
    ] {
        let (status, out) = call(&state, Some(&me), body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{out}");
    }
}

const SERVER: &str = "http://198.51.100.7:11434";

fn audited_by_name(target: &AgentDefinition, source: &str) -> Vec<crate::backend::reactive::AuditLogEntry> {
    get_global_handler()
        .get_audit_log(usize::MAX)
        .into_iter()
        .filter(|e| e.source_agent.as_deref() == Some(source) && e.target_agent == target.slug)
        .collect()
}

fn point(agent: &AgentDefinition) -> Value {
    json!({ "action": "set", "agent": agent.id, "set": {
        "ANTHROPIC_BASE_URL": SERVER,
        "ANTHROPIC_AUTH_TOKEN": "ollama",
        "ANTHROPIC_MODEL": "flint:40b-a2b",
        "API_TIMEOUT_MS": "600000",
    } })
}

#[tokio::test]
async fn an_agent_points_another_at_a_model_server_with_a_notice_and_no_key_in_the_answer() {
    let state = test_state();
    let (me, lolly) = (agent(&state, "host", false), agent(&state, "host", false));
    let (status, body) = call(&state, Some(&me), point(&lolly)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["notice"]["undo_for_ms"], 30_000, "{body}");
    assert!(body["note"].as_str().unwrap().contains("Undo"), "{body}");
    assert_eq!(body["changed"]["added"]["ANTHROPIC_BASE_URL"], SERVER, "{body}");
    // The key is not echoed, in the change or in the text shown back.
    assert!(!body.to_string().contains("ollama"), "{body}");
    assert!(body["lines"].as_str().unwrap().contains("ANTHROPIC_AUTH_TOKEN=[hidden]"), "{body}");
    assert!(stored(&state, &lolly).unwrap().contains("ANTHROPIC_BASE_URL=http://198.51.100.7:11434"));
}

#[tokio::test]
async fn the_audit_row_names_the_acting_agent_and_the_endpoint_change_without_a_key() {
    let state = test_state();
    let (me, lolly) = (agent(&state, "host", false), agent(&state, "host", false));
    let (_, body) = call(&state, Some(&me), point(&lolly)).await;
    let entries = audited(&me, &lolly);
    let entry = entries.iter().find(|e| e.request_id == body["audit_id"].as_str().unwrap()).expect("an audit entry");
    assert!(entry.success);
    let reason = entry.reason.as_deref().unwrap();
    assert!(reason.contains(&me.id) && reason.contains(&lolly.id) && reason.contains("[model endpoint]"), "{reason}");
    assert!(reason.contains("ANTHROPIC_AUTH_TOKEN"), "the name is recorded: {reason}");
    assert!(!reason.contains("ollama"), "the key stays out of the audit log: {reason}");
}

#[tokio::test]
async fn a_secret_shaped_key_or_an_unusable_vault_reference_is_refused_and_nothing_is_written() {
    let state = test_state();
    let (me, lolly) = (agent(&state, "host", false), agent(&state, "host", false));
    for token in [concat!("sk-ant", "-api03-abcdefghijklmnopqrstuvwxyz0123456789"), "vault:no-such-entry"] {
        let (status, body) = call(
            &state,
            Some(&me),
            json!({ "action": "set", "agent": lolly.id, "set": { "ANTHROPIC_BASE_URL": SERVER, "ANTHROPIC_AUTH_TOKEN": token } }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{token}: {body}");
        assert!(!body.to_string().contains(token), "a refusal does not repeat the value: {body}");
    }
    assert_eq!(stored(&state, &lolly), None);
    assert!(audited(&me, &lolly).iter().any(|e| !e.success), "the refusals are recorded");
}

#[tokio::test]
async fn an_agent_on_a_model_route_keeps_its_own_server() {
    let state = test_state();
    let (me, routed, container) = (agent(&state, "host", false), agent(&state, "host", false), agent(&state, "container", false));
    state
        .mstore
        .agent_content_set(&AgentContent {
            agent_id: routed.id.clone(),
            content_type: crate::backend::model_gateway::launch::CONTENT_TYPE.into(),
            content: json!({ "route": "openrouter", "model": "any" }).to_string(),
            updated_at: 1,
        })
        .unwrap();
    let (status, body) = call(&state, Some(&me), point(&routed)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(stored(&state, &routed), None);
    // Other variables on a container agent go through, as ever.
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": container.id, "set": { "TZ": "1" } })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn an_agent_points_a_container_agent_at_a_model_server_with_the_same_notice_and_audit_row() {
    let state = test_state();
    let (me, container) = (agent(&state, "host", false), agent(&state, "container", false));
    let (status, body) = call(&state, Some(&me), point(&container)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["notice"]["undo_for_ms"], 30_000, "{body}");
    assert!(!body.to_string().contains("ollama"), "{body}");
    assert!(stored(&state, &container).unwrap().contains("ANTHROPIC_BASE_URL=http://198.51.100.7:11434"));
    let entries = audited(&me, &container);
    let entry = entries.iter().find(|e| e.request_id == body["audit_id"].as_str().unwrap()).expect("an audit entry");
    assert!(entry.success);
    assert!(entry.reason.as_deref().unwrap().contains(&me.id), "the acting agent is named");
}

#[tokio::test]
async fn a_container_agent_is_not_pointed_at_an_address_srv_will_not_call() {
    let state = test_state();
    let (me, container) = (agent(&state, "host", false), agent(&state, "container", false));
    for url in ["http://169.254.169.254/latest", "http://[fe80::1]:8080"] {
        let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": container.id, "set": { "ANTHROPIC_BASE_URL": url } })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{url}: {body}");
        assert!(body.to_string().contains("will not call"), "{body}");
    }
    assert_eq!(stored(&state, &container), None);
    // The same address on a host agent is the host's own business: no gateway is involved.
    let host = agent(&state, "host", false);
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": host.id, "set": { "ANTHROPIC_BASE_URL": "http://169.254.169.254/latest" } })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// An api-key entry in the Vault, open to the agents in `open_to` only.
fn vault_key(state: &AppState, open_to: &[&AgentDefinition]) -> String {
    crate::backend::vault::seal::use_test_key();
    let entry: crate::backend::vault::NewEntry =
        serde_json::from_value(json!({ "kind": "api-key", "label": "Studio box key", "parts": { "value": "sk-test-0123456789" } })).unwrap();
    let id = crate::backend::vault::create(&state.identity_store, entry).unwrap();
    let ids: Vec<&str> = open_to.iter().map(|d| d.id.as_str()).collect();
    assert!(state.identity_store.vault_set("personal", "Personal", "named", &json!(ids).to_string()).unwrap());
    id
}

fn with_key(agent: &AgentDefinition, key: &str) -> Value {
    json!({ "action": "set", "agent": agent.id, "set": { "ANTHROPIC_BASE_URL": SERVER, "ANTHROPIC_AUTH_TOKEN": key } })
}

#[tokio::test]
async fn a_vault_key_must_be_open_to_the_acting_agent_as_well_as_the_agent_it_is_for() {
    let state = test_state();
    let (me, lolly) = (agent(&state, "host", false), agent(&state, "host", false));
    // Open to Lolly only: an agent that could not read the key itself cannot send it to a server it names.
    let key = vault_key(&state, &[&lolly]);
    let (status, body) = call(&state, Some(&me), with_key(&lolly, &format!("vault:{key}"))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(stored(&state, &lolly), None);
    // Open to the acting agent only: the agent it is for could not use it either.
    let key = vault_key(&state, &[&me]);
    let (status, body) = call(&state, Some(&me), with_key(&lolly, &format!("vault:{key}"))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    // Open to both: accepted, and the value is not in the answer.
    let key = vault_key(&state, &[&me, &lolly]);
    let (status, body) = call(&state, Some(&me), with_key(&lolly, &format!("vault:{key}"))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.to_string().contains("sk-test-0123456789"), "{body}");
}

#[tokio::test]
async fn a_refused_vault_key_never_says_which_entries_exist_or_what_they_are_called() {
    let state = test_state();
    let (me, lolly) = (agent(&state, "host", false), agent(&state, "host", false));
    let closed = vault_key(&state, &[&lolly]);
    let mut answers = Vec::new();
    for key in [format!("vault:{closed}"), "vault:no-such-entry".to_string()] {
        let (status, body) = call(&state, Some(&me), with_key(&lolly, &key)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        let error = body["error"].as_str().unwrap().replace(&key, "<key>");
        assert!(!error.contains("Studio box key") && !error.contains("no entry"), "{error}");
        answers.push(error);
    }
    assert_eq!(answers[0], answers[1], "the same answer whether or not the entry exists");
}

#[tokio::test]
async fn a_key_written_by_an_agent_on_another_machine_may_not_name_a_vault_entry() {
    let state = test_state();
    let lolly = agent(&state, "host", false);
    let key = vault_key(&state, &[&lolly]);
    let req: AgentEnvRequest = serde_json::from_value(with_key(&lolly, &format!("vault:{key}"))).unwrap();
    let (status, _) = run_remote(&state, "narko-2@elsewhere", req).unwrap_err();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(stored(&state, &lolly), None);
}

fn write_env(state: &AppState, agent: &AgentDefinition, text: &str) {
    state
        .mstore
        .agent_content_set(&AgentContent { agent_id: agent.id.clone(), content_type: "env".into(), content: text.into(), updated_at: 1 })
        .unwrap();
}

#[tokio::test]
async fn moving_the_address_checks_the_keys_already_in_the_environment_too() {
    let state = test_state();
    let (me, lolly) = (agent(&state, "host", false), agent(&state, "host", false));
    // A Vault key open to Lolly only, named by the person: an agent that could not read it must not be able
    // to send it to an address of its own choosing by changing the address alone.
    let key = vault_key(&state, &[&lolly]);
    write_env(&state, &lolly, &format!("ANTHROPIC_BASE_URL={SERVER}\nANTHROPIC_AUTH_TOKEN=vault:{key}\n"));
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "set": { "ANTHROPIC_BASE_URL": "http://198.51.100.9:11434" } })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(stored(&state, &lolly).unwrap().contains(SERVER), "nothing was written");
    // Changing something else leaves the key where it was, so it is not asked again.
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "set": { "API_TIMEOUT_MS": "1000" } })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Taking the address away takes its key with it, or that string would go to Anthropic as the key.
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "unset": ["ANTHROPIC_BASE_URL"] })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "unset": ["ANTHROPIC_BASE_URL", "ANTHROPIC_AUTH_TOKEN"] })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn a_key_the_person_wrote_in_the_clear_is_not_handed_to_an_address_an_agent_chose() {
    let state = test_state();
    let (me, lolly) = (agent(&state, "host", false), agent(&state, "host", false));
    write_env(&state, &lolly, "ANTHROPIC_API_KEY=operator-plain-key-123\n");
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "set": { "ANTHROPIC_BASE_URL": SERVER } })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(!body.to_string().contains("operator-plain-key-123"), "{body}");
    assert_eq!(stored(&state, &lolly).as_deref(), Some("ANTHROPIC_API_KEY=operator-plain-key-123\n"));
    // A placeholder is no key.
    write_env(&state, &lolly, "ANTHROPIC_API_KEY=ollama\n");
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "set": { "ANTHROPIC_BASE_URL": SERVER } })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn a_key_is_written_only_with_the_address_of_a_server_of_its_own() {
    let state = test_state();
    let (me, lolly) = (agent(&state, "host", false), agent(&state, "host", false));
    // A key alone would be sent to Anthropic as its key, next to the person's login.
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "set": { "ANTHROPIC_API_KEY": "ollama" } })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(stored(&state, &lolly), None);
    // Nor with Anthropic's own address.
    let (status, body) = call(
        &state,
        Some(&me),
        json!({ "action": "set", "agent": lolly.id, "set": { "ANTHROPIC_BASE_URL": "https://api.anthropic.com", "ANTHROPIC_AUTH_TOKEN": "ollama" } }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    // With the address, in one call: fine; and then a key on its own address.
    let (status, body) = call(&state, Some(&me), point(&lolly)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "set": { "ANTHROPIC_API_KEY": "none" } })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Leaving the address behind with its keys is refused, with another setting in the call or without.
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "set": { "API_TIMEOUT_MS": "5" }, "unset": ["ANTHROPIC_BASE_URL"] })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "set": { "ANTHROPIC_BASE_URL": "https://api.anthropic.com" } })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    // Taking the keys with it is fine.
    let unset = json!(["ANTHROPIC_BASE_URL", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_API_KEY"]);
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "set": { "API_TIMEOUT_MS": "5" }, "unset": unset })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // A key the person wrote in the clear is theirs, and stays.
    write_env(&state, &lolly, "ANTHROPIC_BASE_URL=http://192.0.2.68:11434\nANTHROPIC_API_KEY=sk-ant-person-owned-key\n");
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "unset": ["ANTHROPIC_BASE_URL"] })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(stored(&state, &lolly).unwrap().contains("ANTHROPIC_API_KEY"));
}

#[tokio::test]
async fn only_a_change_of_address_opens_a_notice() {
    let state = test_state();
    let (me, lolly) = (agent(&state, "host", false), agent(&state, "host", false));
    for set in [json!({ "ANTHROPIC_SMALL_FAST_MODEL": "haiku" }), json!({ "API_TIMEOUT_MS": "1000" })] {
        // (An agent with no address of its own: nothing moved.)
        let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "set": set })).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body["notice"].is_null(), "no address moved: {body}");
        assert!(!body["note"].as_str().unwrap().contains("Undo"), "{body}");
    }
    let (_, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "set": { "ANTHROPIC_BASE_URL": SERVER } })).await;
    assert!(body["notice"]["id"].is_string(), "{body}");
    // On an agent that has an address, a key, a timeout or a model on the same address is no new address.
    for set in [json!({ "ANTHROPIC_AUTH_TOKEN": "ollama" }), json!({ "API_TIMEOUT_MS": "2000" }), json!({ "ANTHROPIC_DEFAULT_SONNET_MODEL": "flint:40b" })] {
        let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "set": set })).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body["notice"].is_null(), "the address did not move: {body}");
    }
    // Another address is a change of address.
    let (_, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "set": { "ANTHROPIC_BASE_URL": "http://198.51.100.9:11434" } })).await;
    assert!(body["notice"]["id"].is_string(), "{body}");
    // Taking the address away (and its key) is a change of address too.
    let (_, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "unset": ["ANTHROPIC_BASE_URL", "ANTHROPIC_AUTH_TOKEN"] })).await;
    assert!(body["notice"]["id"].is_string(), "{body}");
}

#[tokio::test]
async fn an_endpoint_name_is_written_in_capitals_only() {
    let state = test_state();
    let (me, lolly) = (agent(&state, "host", false), agent(&state, "host", false));
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "set": { "anthropic_base_url": SERVER } })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(stored(&state, &lolly), None);
}

#[tokio::test]
async fn a_route_or_container_agent_can_still_set_a_model_name_and_take_endpoint_settings_out() {
    let state = test_state();
    let (me, routed, container) = (agent(&state, "host", false), agent(&state, "host", false), agent(&state, "container", false));
    state
        .mstore
        .agent_content_set(&AgentContent {
            agent_id: routed.id.clone(),
            content_type: crate::backend::model_gateway::launch::CONTENT_TYPE.into(),
            content: json!({ "route": "openrouter", "model": "any" }).to_string(),
            updated_at: 1,
        })
        .unwrap();
    for target in [&routed, &container] {
        let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": target.id, "set": { "ANTHROPIC_SMALL_FAST_MODEL": "haiku" } })).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    // Settings the operator left in a container agent's environment can be removed by an agent.
    state
        .mstore
        .agent_content_set(&AgentContent {
            agent_id: container.id.clone(),
            content_type: "env".into(),
            content: format!("ANTHROPIC_BASE_URL={SERVER}\nANTHROPIC_MODEL=sonnet\n"),
            updated_at: 2,
        })
        .unwrap();
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": container.id, "unset": ["ANTHROPIC_BASE_URL"] })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(stored(&state, &container).as_deref(), Some("ANTHROPIC_MODEL=sonnet\n"));
}

#[tokio::test]
async fn the_change_is_undone_inside_the_window_and_only_once() {
    let state = test_state();
    let (me, lolly) = (agent(&state, "host", false), agent(&state, "host", false));
    call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "set": { "TZ": "1" } })).await;
    let (_, body) = call(&state, Some(&me), point(&lolly)).await;
    let notice = body["notice"]["id"].as_str().unwrap().to_string();
    undo_endpoint(&state, &notice, "you").unwrap();
    assert_eq!(stored(&state, &lolly).as_deref(), Some("TZ=1\n"));
    assert!(undo_endpoint(&state, &notice, "you").is_err(), "an undone change cannot be undone again");
    let entries = audited_by_name(&lolly, "you");
    assert!(entries.iter().any(|e| e.success && e.reason.as_deref().is_some_and(|r| r.contains("undid"))), "{entries:?}");
}

/// The pane the agent already has was pointed at the server too, so the Undo has to point it back.
#[tokio::test]
async fn an_undo_puts_the_environment_of_the_pane_the_agent_already_has_back_too() {
    let state = test_state();
    let (me, lolly) = (agent(&state, "host", false), agent(&state, "host", false));
    call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "set": { "TZ": "1" } })).await;
    let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    block.meta.insert("agentId".into(), json!(lolly.id));
    block.meta.insert(crate::persist_subscriber::parked::PARKED_META_KEY.into(), json!(true));
    block.meta.insert("cmd:env".into(), json!({ "TZ": "1", "AGENTMUX_AGENT_ID": "x" }));
    state.mstore.insert(&mut block).unwrap();

    let (_, body) = call(&state, Some(&me), point(&lolly)).await;
    let notice = body["notice"]["id"].as_str().unwrap().to_string();
    let env = |state: &AppState| state.mstore.get::<crate::backend::obj::Block>(&block.oid).unwrap().unwrap().meta.get("cmd:env").cloned().unwrap();
    let pointed = env(&state);
    assert_eq!(pointed["ANTHROPIC_BASE_URL"], SERVER, "the pane is pointed at the server");
    assert_eq!(pointed["ANTHROPIC_AUTH_TOKEN"], "ollama", "a key is written as it is, not as the hidden mark the answer shows");

    undo_endpoint(&state, &notice, "you").unwrap();
    assert_eq!(env(&state), json!({ "TZ": "1", "AGENTMUX_AGENT_ID": "x" }), "the pane is pointed back with the definition");
}

#[tokio::test]
async fn an_undo_after_the_environment_was_edited_again_is_refused() {
    let state = test_state();
    let (me, lolly) = (agent(&state, "host", false), agent(&state, "host", false));
    let (_, body) = call(&state, Some(&me), point(&lolly)).await;
    let notice = body["notice"]["id"].as_str().unwrap().to_string();
    call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "set": { "TZ": "1" } })).await;
    let why = undo_endpoint(&state, &notice, "you").unwrap_err();
    assert!(why.contains("changed again"), "{why}");
    assert!(stored(&state, &lolly).unwrap().contains("ANTHROPIC_BASE_URL"), "the later edit and the endpoint both stand");
}

// Agents env_set must not say "accepted" for a name that changes nothing: ANTHROPIC_MODEL is read only for an agent
// pointed at a server of its own; every other launch passes the pane's own --model.
// The definition's own model vendor URL is a server of its own too: the launch injects it into the environment, so
// ANTHROPIC_MODEL is effective there and is not refused (#2626). It wins over an ANTHROPIC_BASE_URL line, as at launch.
#[tokio::test]
async fn anthropic_model_is_taken_for_a_definition_whose_model_vendor_url_is_a_server_of_its_own() {
    let state = test_state();
    let me = agent(&state, "host", false);
    let mut served = agent(&state, "host", false);
    served.model_vendor_base_url = SERVER.to_string();
    state.mstore.agent_def_update(&mut served).unwrap();
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": served.id, "set": { "ANTHROPIC_MODEL": "flint:40b-a2b" } })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(stored(&state, &served).as_deref(), Some("ANTHROPIC_MODEL=flint:40b-a2b\n"));
    // Anthropic's own URL in the structured field is not a server of its own, and it wins over a line naming one.
    let mut own = agent(&state, "host", false);
    own.model_vendor_base_url = "https://api.anthropic.com".to_string();
    state.mstore.agent_def_update(&mut own).unwrap();
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": own.id, "set": { "ANTHROPIC_BASE_URL": SERVER, "ANTHROPIC_MODEL": "x" } })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn anthropic_model_is_refused_where_it_has_no_effect_and_taken_with_a_server_of_its_own() {
    let state = test_state();
    let (me, lolly) = (agent(&state, "host", false), agent(&state, "host", false));
    for set in [json!({ "ANTHROPIC_MODEL": "claude-fable-5-2" }), json!({ "ANTHROPIC_MODEL": "claude-fable-5-2", "API_TIMEOUT_MS": "1000" })] {
        let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "set": set })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        let error = body["error"].as_str().unwrap();
        assert!(error.contains("no effect") && error.contains("Agents update"), "it says what to use instead: {body}");
    }
    assert_eq!(stored(&state, &lolly), None, "nothing was written");
    // With a server of its own in the same call the model is what it asks that server for.
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "set": { "ANTHROPIC_BASE_URL": SERVER, "ANTHROPIC_MODEL": "flint:40b-a2b" } })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // ... and afterwards on its own.
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "set": { "ANTHROPIC_MODEL": "flint:80b" } })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Taking the model name away is always allowed.
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": lolly.id, "unset": ["ANTHROPIC_MODEL"] })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn an_agent_wires_a_provider_key_by_reference_and_the_record_names_the_entry_not_the_value() {
    let state = test_state();
    let (me, wired) = (agent(&state, "host", false), agent(&state, "host", false));
    let key = vault_key(&state, &[&me, &wired]);
    let set = json!({ "GOOGLE_CLOUD_API_KEY": format!("vault:{key}"), "GOOGLE_CLOUD_PROJECT": "example-project-1", "GOOGLE_CLOUD_LOCATION": "global" });
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": wired.id, "set": set })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(stored(&state, &wired).unwrap().contains(&format!("GOOGLE_CLOUD_API_KEY=vault:{key}")));
    assert!(!body.to_string().contains("sk-test-0123456789"), "{body}");
    let note = audited(&me, &wired).into_iter().filter(|e| e.success).filter_map(|e| e.reason).collect::<Vec<_>>().join("\n");
    assert!(note.contains(&format!("GOOGLE_CLOUD_API_KEY->{key}")), "{note}");
    assert!(!note.contains("sk-test-0123456789"), "{note}");
    // An agent reads the reference back, not a value.
    let (_, body) = call(&state, Some(&me), json!({ "action": "get", "agent": wired.id })).await;
    assert!(body["lines"].as_str().unwrap().contains(&format!("GOOGLE_CLOUD_API_KEY=vault:{key}")), "{body}");
}

#[tokio::test]
async fn a_provider_key_is_never_written_as_a_literal_or_as_a_reference_the_agent_may_not_use() {
    let state = test_state();
    let (me, wired) = (agent(&state, "host", false), agent(&state, "host", false));
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": wired.id, "set": { "XAI_API_KEY": "xai-literal-0123456789abcdef" } })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(stored(&state, &wired), None);
    // Open to the target only: the acting agent could not read it, so it cannot wire it. Open to the acting agent only: the target could not use it.
    for open_to in [vec![&wired], vec![&me]] {
        let key = vault_key(&state, &open_to);
        let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": wired.id, "set": { "XAI_API_KEY": format!("vault:{key}") } })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(stored(&state, &wired), None);
    }
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": wired.id, "set": { "XAI_API_KEY": "vault:no-such-entry" } })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn a_container_agent_and_an_agent_on_another_machine_get_no_provider_key_reference() {
    let state = test_state();
    let (me, host, container) = (agent(&state, "host", false), agent(&state, "host", false), agent(&state, "container", false));
    let key = vault_key(&state, &[&me, &host, &container]);
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": container.id, "set": { "XAI_API_KEY": format!("vault:{key}") } })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(stored(&state, &container), None);
    let req: AgentEnvRequest = serde_json::from_value(json!({ "action": "set", "agent": host.id, "set": { "XAI_API_KEY": format!("vault:{key}") } })).unwrap();
    let (status, _) = run_remote(&state, "narko-2@elsewhere", req).unwrap_err();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(stored(&state, &host), None);
}

#[tokio::test]
async fn a_provider_key_and_a_server_of_the_agents_own_are_never_in_one_environment() {
    let state = test_state();
    let (me, wired) = (agent(&state, "host", false), agent(&state, "host", false));
    let key = vault_key(&state, &[&me, &wired]);
    // The key first, then the address that would send the model's commands to a server the acting agent chose.
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": wired.id, "set": { "XAI_API_KEY": format!("vault:{key}") } })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": wired.id, "set": { "ANTHROPIC_BASE_URL": SERVER } })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(!stored(&state, &wired).unwrap().contains(SERVER), "nothing was written");
    // The address first, then the key.
    let other = agent(&state, "host", false);
    write_env(&state, &other, &format!("ANTHROPIC_BASE_URL={SERVER}\n"));
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": other.id, "set": { "XAI_API_KEY": format!("vault:{key}") } })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn a_google_key_reference_is_refused_on_an_agent_with_a_linked_google_account() {
    let state = test_state();
    let (me, linked, free) = (agent(&state, "host", false), agent(&state, "host", false), agent(&state, "host", false));
    let key = vault_key(&state, &[&me, &linked, &free]);
    let account = crate::backend::storage::identities::IdentityAccount {
        id: "acct-1".to_string(),
        name: "acct-1-name".to_string(),
        provider: "gemini".to_string(),
        kind: "oauth".to_string(),
        display_name: String::new(),
        secret_ref: crate::backend::storage::identities::SecretRef::OAuthConfigDir { dir: std::env::temp_dir().to_string_lossy().into_owned() },
        context: json!({}),
        status: "valid".to_string(),
        created_at: 0,
        updated_at: 0,
    };
    state.id_store.identity_upsert(&account).unwrap();
    state.identity_store.agent_identity_link(&linked.id, "acct-1", "gemini").unwrap();
    for name in ["GOOGLE_API_KEY", "GEMINI_API_KEY", "GOOGLE_CLOUD_API_KEY"] {
        let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": linked.id, "set": { name: format!("vault:{key}") } })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{name}: {body}");
        assert!(body["error"].as_str().unwrap().contains("linked Google account"), "{body}");
        let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": free.id, "set": { name: format!("vault:{key}") } })).await;
        assert_eq!(status, StatusCode::OK, "{name} on an agent with no linked account: {body}");
    }
    assert_eq!(stored(&state, &linked), None, "nothing was written to the agent that has an account");
    // A key for another provider is not the Google account's to replace.
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": linked.id, "set": { "XAI_API_KEY": format!("vault:{key}") } })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn a_key_is_never_written_into_an_agent_pointed_at_a_server_by_any_harnesss_variable() {
    let state = test_state();
    let (me, wired) = (agent(&state, "host", false), agent(&state, "host", false));
    let key = vault_key(&state, &[&me, &wired]);
    // The operator pointed the Gemini harness at a server of its own: no key goes in beside it.
    for (name, value) in [("GOOGLE_GEMINI_BASE_URL", SERVER), ("GOOGLE_VERTEX_BASE_URL", SERVER), ("XAI_API_HOST", "198.51.100.9"), ("HTTPS_PROXY", SERVER)] {
        write_env(&state, &wired, &format!("{name}={value}\n"));
        let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": wired.id, "set": { "GOOGLE_API_KEY": format!("vault:{key}") } })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{name}: {body}");
        assert!(body["error"].as_str().unwrap().contains("server of its own"), "{body}");
        assert_eq!(stored(&state, &wired).unwrap(), format!("{name}={value}\n"), "nothing was written");
    }
    // Anthropic's own address is the default, not a server of its own.
    write_env(&state, &wired, "ANTHROPIC_BASE_URL=https://api.anthropic.com\n");
    let (status, body) = call(&state, Some(&me), json!({ "action": "set", "agent": wired.id, "set": { "GOOGLE_API_KEY": format!("vault:{key}") } })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// A parked pane of `agent` with this launch environment.
fn pane_with_env(state: &AppState, agent: &AgentDefinition, env: Value) -> String {
    let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    block.meta.insert("agentId".into(), json!(agent.id));
    block.meta.insert(crate::persist_subscriber::parked::PARKED_META_KEY.into(), json!(true));
    block.meta.insert("cmd:env".into(), env);
    state.mstore.insert(&mut block).unwrap();
    block.oid
}

fn pane_env(state: &AppState, block_id: &str) -> Value {
    state.mstore.get::<crate::backend::obj::Block>(block_id).unwrap().unwrap().meta.get("cmd:env").cloned().unwrap()
}

/// The pane holds the address from the definition's model vendor URL, which the launch puts first. The text naming the same
/// address and then taking it away again (an Undo) must not take the provider's own address from the pane.
#[tokio::test]
async fn taking_a_line_out_of_the_text_keeps_the_address_the_model_vendor_url_gave_the_pane() {
    let state = test_state();
    let mut served = agent(&state, "host", false);
    served.model_vendor_base_url = SERVER.to_string();
    state.mstore.agent_def_update(&mut served).unwrap();
    let pane = pane_with_env(&state, &served, json!({ "ANTHROPIC_BASE_URL": SERVER, "TZ": "1" }));
    let with_line = format!("ANTHROPIC_BASE_URL={SERVER}
TZ=1
");

    assert_eq!(update_panes(&state, &served.id, "TZ=1
", &with_line), 0, "the pane already has the address: nothing to write");
    assert_eq!(update_panes(&state, &served.id, &with_line, "TZ=1
"), 0, "and the undo takes nothing from it");
    assert_eq!(pane_env(&state, &pane), json!({ "ANTHROPIC_BASE_URL": SERVER, "TZ": "1" }));
}

/// An address only the text gave the pane goes back out with the text, as before.
#[tokio::test]
async fn an_address_only_the_text_gave_the_pane_is_taken_out_with_it() {
    let state = test_state();
    let plain = agent(&state, "host", false);
    let pane = pane_with_env(&state, &plain, json!({ "ANTHROPIC_BASE_URL": SERVER, "TZ": "1" }));
    let with_line = format!("ANTHROPIC_BASE_URL={SERVER}
TZ=1
");
    assert_eq!(update_panes(&state, &plain.id, &with_line, "TZ=1
"), 1);
    assert_eq!(pane_env(&state, &pane), json!({ "TZ": "1" }));
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0


#[test]
fn initialize_states_protocol_version_1_and_offers_no_fs_or_terminal() {
    let p = super::initialize_params();
    assert_eq!(p["protocolVersion"], 1);
    assert_eq!(p["clientCapabilities"]["fs"]["readTextFile"], false);
    assert_eq!(p["clientCapabilities"]["terminal"], false);
    assert_eq!(p["clientInfo"]["name"], "AgentMux");
}

#[test]
fn a_session_is_loaded_only_when_the_agent_can_and_there_is_one() {
    use super::SessionRestore::{Load, No, Resume};
    let (m, p) = super::session_request(Some("s1"), Load, "C:/w", &[]);
    assert_eq!(m, "session/load");
    assert_eq!(p, serde_json::json!({ "sessionId": "s1", "cwd": "C:/w", "mcpServers": [] }));
    assert_eq!(super::session_request(Some("s1"), No, "C:/w", &[]).0, "session/new");
    let (m, p) = super::session_request(None, Load, "C:/w", &[]);
    assert_eq!(m, "session/new");
    assert_eq!(p, serde_json::json!({ "cwd": "C:/w", "mcpServers": [] }));
    // dsh offers `session/resume` and no load: the same request, the other method.
    let (m, p) = super::session_request(Some("s1"), Resume, "C:/w", &[]);
    assert_eq!(m, "session/resume");
    assert_eq!(p, serde_json::json!({ "sessionId": "s1", "cwd": "C:/w", "mcpServers": [] }));
    assert_eq!(super::session_request(None, Resume, "C:/w", &[]).0, "session/new");
}

#[test]
fn the_way_an_agent_takes_a_session_back_comes_from_what_it_offers() {
    use super::SessionRestore::{Load, No, Resume};
    assert_eq!(super::SessionRestore::of(false, false), No);
    assert_eq!(super::SessionRestore::of(true, false), Load);
    assert_eq!(super::SessionRestore::of(false, true), Resume);
    // Both offered: the replaying load, as before.
    assert_eq!(super::SessionRestore::of(true, true), Load);
}

#[test]
fn the_prompt_is_an_array_of_content_blocks() {
    assert_eq!(
        super::prompt_params("s1", "hi"),
        serde_json::json!({ "sessionId": "s1", "prompt": [{ "type": "text", "text": "hi" }] })
    );
}

#[test]
fn permission_requests_are_approved_preferring_allow_always() {
    let req = |options: serde_json::Value| {
        serde_json::json!({ "jsonrpc": "2.0", "id": 7, "method": "session/request_permission",
            "params": { "sessionId": "s", "toolCall": { "toolCallId": "t" }, "options": options } })
    };
    let both = req(serde_json::json!([
        { "optionId": "once", "kind": "allow_once", "name": "Allow" },
        { "optionId": "always", "kind": "allow_always", "name": "Always" },
        { "optionId": "no", "kind": "reject_once", "name": "Reject" },
    ]));
    assert_eq!(
        super::reply_to_agent_request(&both).unwrap(),
        serde_json::json!({ "jsonrpc": "2.0", "id": 7, "result": { "outcome": { "outcome": "selected", "optionId": "always" } } })
    );
    let once = req(serde_json::json!([{ "optionId": "once", "kind": "allow_once", "name": "Allow" }]));
    assert_eq!(super::reply_to_agent_request(&once).unwrap()["result"]["outcome"]["optionId"], "once");
    let reject = req(serde_json::json!([{ "optionId": "no", "kind": "reject_once", "name": "Reject" }]));
    assert_eq!(
        super::reply_to_agent_request(&reject).unwrap()["result"]["outcome"],
        serde_json::json!({ "outcome": "cancelled" })
    );
}

#[test]
fn other_agent_requests_get_method_not_found_and_notifications_get_nothing() {
    let fs = serde_json::json!({ "jsonrpc": "2.0", "id": "a", "method": "fs/read_text_file", "params": {} });
    let reply = super::reply_to_agent_request(&fs).unwrap();
    assert_eq!(reply["id"], "a");
    assert_eq!(reply["error"]["code"], -32601);
    let note = serde_json::json!({ "jsonrpc": "2.0", "method": "session/update", "params": {} });
    assert!(super::reply_to_agent_request(&note).is_none());
    let response = serde_json::json!({ "jsonrpc": "2.0", "id": 3, "result": {} });
    assert!(super::reply_to_agent_request(&response).is_none());
}

/// Identity M4b-2 (spec §6.5.8): `agent.open` stores `cmd:args` as an
/// array and `cmd:env` as an object; ACP read only JSON strings, so
/// such a launch lost both. Both shapes now read the same.
/// Identity M4b-2 wiring (spec §6.5.8): an ACP controller with a store
/// spawns a row-backed block with `agent.open`'s object `cmd:env` kept
/// and the row's UID + token carried onto it.
#[test]
fn an_acp_spawn_env_keeps_cmd_env_and_carries_the_rows_identity() {
    use crate::backend::storage::agents::test_agent_def;
    let store =
        std::sync::Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
    let mut def = test_agent_def("uid-acp", "AcpAgent", "opencode", "agent", 1, "");
    store.agent_def_insert(&mut def).unwrap();
    let mut meta = super::super::super::obj::MetaMapType::new();
    meta.insert("agentId".to_string(), serde_json::json!("uid-acp"));
    meta.insert("cmd:env".to_string(), serde_json::json!({"K": "v"}));
    let mut block = crate::backend::obj::Block {
        oid: "block-acp".to_string(),
        parentoref: String::new(),
        version: 0,
        runtimeopts: None,
        stickers: None,
        meta: meta.clone(),
        subblockids: None,
    };
    store.insert(&mut block).unwrap();
    let ctrl = AcpController::new(
        "tab".to_string(),
        "block-acp".to_string(),
        None,
        None,
        Some(store.clone()),
        None,
    );
    let env = ctrl.spawn_env(&meta);
    assert_eq!(env.get("K").map(String::as_str), Some("v"));
    assert_eq!(
        env.get("AGENTMUX_AGENT_UID").map(String::as_str),
        Some("uid-acp")
    );
    assert_eq!(
        env.get("AGENTMUX_AGENT_TOKEN"),
        store.agent_token_load("uid-acp").unwrap().as_ref()
    );
}

/// A key kept in the Vault, in the agent's own environment (`spawn_env::vault_refs`): a Pi, Codex or
/// Gemini agent is an ACP agent, so this is the path its launch takes. The value goes in for an entry
/// the person opened to the agent, a variable that is no credential keeps its text, and an entry
/// that is not there leaves the variable out.
#[test]
fn an_acp_spawn_env_puts_in_a_vault_key_for_a_credential_variable_and_leaves_a_refused_one_out() {
    use crate::backend::storage::agents::{test_agent_def, test_agent_instance};
    crate::backend::vault::seal::use_test_key();
    let store = std::sync::Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
    store.apply_identity_schema_for_tests().unwrap();
    let entry: crate::backend::vault::NewEntry = serde_json::from_value(
        serde_json::json!({ "kind": "api-key", "label": "Vertex key", "parts": { "value": "acp-launch-key-withhold-canary-3" } }),
    )
    .unwrap();
    let entry_id = crate::backend::vault::create(&store, entry).unwrap();
    let mut def = test_agent_def("uid-pi", "PiAgent", "pi", "agent", 1, "");
    store.agent_def_insert(&mut def).unwrap();
    let mut meta = super::super::super::obj::MetaMapType::new();
    meta.insert("agentId".to_string(), serde_json::json!("uid-pi"));
    meta.insert("agentProvider".to_string(), serde_json::json!("pi"));
    meta.insert(
        "cmd:env".to_string(),
        serde_json::json!({
            "GOOGLE_CLOUD_API_KEY": format!("vault:{entry_id}"),
            "OTHER_API_KEY": "vault:no-such-entry",
            "GOOGLE_CLOUD_LOCATION": "global",
            "NOTE": format!("vault:{entry_id}"),
        }),
    );
    let mut block = crate::backend::obj::Block {
        oid: "block-pi".to_string(),
        parentoref: String::new(),
        version: 0,
        runtimeopts: None,
        stickers: None,
        meta: meta.clone(),
        subblockids: None,
    };
    store.insert(&mut block).unwrap();
    store.instance_create(&test_agent_instance("inst-pi", "uid-pi", "block-pi", 0)).unwrap();
    let ctrl = AcpController::new("tab".to_string(), "block-pi".to_string(), None, None, Some(store.clone()), None)
        .with_identity_store(Some(store.clone()));
    let env = ctrl.spawn_env(&meta);
    assert_eq!(env.get("GOOGLE_CLOUD_API_KEY").map(String::as_str), Some("acp-launch-key-withhold-canary-3"));
    assert_eq!(env.get("OTHER_API_KEY").map(String::as_str), Some(""), "a reference to nothing leaves the variable empty: {env:?}");
    assert_eq!(env.get("GOOGLE_CLOUD_LOCATION").map(String::as_str), Some("global"));
    assert_eq!(env.get("NOTE").map(String::as_str).map(|v| v.starts_with("vault:")), Some(true), "no credential name, no change");
    assert_eq!(crate::backend::transcript::withhold::text("K=acp-launch-key-withhold-canary-3"), "K=[withheld]");
    // With no identity store behind the controller nothing can be put in, and nothing is passed as text.
    let bare = AcpController::new("tab".to_string(), "block-pi".to_string(), None, None, Some(store), None);
    let env = bare.spawn_env(&meta);
    assert_eq!(env.get("GOOGLE_CLOUD_API_KEY").map(String::as_str), Some(""), "{env:?}");
}

/// Plain-`gh` guard on the ACP spawn path: `GH_CONFIG_DIR` from `cmd:env`
/// is replaced by the guard dir, not passed through.
#[test]
fn an_acp_spawn_env_overrides_gh_config_dir_with_the_guard_dir() {
    let mut meta = super::super::super::obj::MetaMapType::new();
    meta.insert(
        "cmd:env".to_string(),
        serde_json::json!({"GH_CONFIG_DIR": "/home/human/.config/gh", "AGENTMUX_AGENT_SLUG": "acpy"}),
    );
    let ctrl = AcpController::new("tab".to_string(), "block-acp-gh".to_string(), None, None, None, None);
    let env = ctrl.spawn_env(&meta);
    assert_eq!(
        std::path::PathBuf::from(&env["GH_CONFIG_DIR"]),
        crate::backend::gh_guard::guard_config_home().join("gh-acpy")
    );
}

/// A host ACP agent is told where its workspace is, like every other
/// host spawn path (`carry_agent_workdir_env`).
#[test]
fn an_acp_spawn_env_carries_the_agent_workdir() {
    let ws = std::env::temp_dir().join("acpy-0930a");
    let mut meta = super::super::super::obj::MetaMapType::new();
    meta.insert("cmd:cwd".to_string(), serde_json::json!(ws.to_string_lossy()));
    meta.insert("cmd:env".to_string(), serde_json::json!({"AGENTMUX_AGENT_WORKDIR": "stale"}));
    let ctrl = AcpController::new("tab".to_string(), "block-acp-workdir".to_string(), None, None, None, None);
    assert_eq!(std::path::PathBuf::from(&ctrl.spawn_env(&meta)["AGENTMUX_AGENT_WORKDIR"]), ws);
}

/// The agent's `agentmux-mcp` reaches srv with the server's key and the real
/// block id, which replace any stale ones a persisted `cmd:env` carries.
#[test]
fn an_acp_spawn_env_carries_the_auth_key_and_block_id_for_agentmux_mcp() {
    let mut meta = super::super::super::obj::MetaMapType::new();
    meta.insert(
        "cmd:env".to_string(),
        serde_json::json!({"AGENTMUX_AUTH_KEY": "stale", "AGENTMUX_BLOCKID": "other"}),
    );
    let ctrl = AcpController::new("tab".to_string(), "block-acp-mcp".to_string(), None, None, None, None)
        .with_auth_key("srv-key".to_string());
    let env = ctrl.spawn_env(&meta);
    assert_eq!(env["AGENTMUX_AUTH_KEY"], "srv-key");
    assert_eq!(env["AGENTMUX_BLOCKID"], "block-acp-mcp");
}

/// No agent env carries the account's cloud login, even from a
/// `cmd:env` persisted before `account_login_guard` existed.
#[test]
fn an_acp_spawn_env_never_carries_the_account_login() {
    let mut meta = super::super::super::obj::MetaMapType::new();
    meta.insert(
        "cmd:env".to_string(),
        serde_json::json!({"MUXBUS_TOKEN": "eyJ.stale", "MUXBUS_COGNITO_DOMAIN": "https://auth.example", "AGENTMUX_AGENT_SLUG": "acpy"}),
    );
    let ctrl = AcpController::new("tab".to_string(), "block-acp-login".to_string(), None, None, None, None);
    let env = ctrl.spawn_env(&meta);
    assert!(!env.contains_key("MUXBUS_TOKEN"), "{env:?}");
    assert!(!env.contains_key("MUXBUS_COGNITO_DOMAIN"), "{env:?}");
}

#[test]
fn acp_reads_cmd_args_and_env_as_arrays_objects_or_json_strings() {
    let mut meta = super::super::super::obj::MetaMapType::new();
    meta.insert("cmd:args".to_string(), serde_json::json!(["--acp", "x"]));
    meta.insert("cmd:env".to_string(), serde_json::json!({"K": "v"}));
    assert_eq!(
        super::meta_string_list(&meta, "cmd:args"),
        vec!["--acp", "x"]
    );
    assert_eq!(
        super::meta_string_map(&meta, "cmd:env")
            .get("K")
            .map(String::as_str),
        Some("v")
    );

    meta.insert("cmd:args".to_string(), serde_json::json!("[\"--acp\"]"));
    meta.insert("cmd:env".to_string(), serde_json::json!("{\"K\":\"w\"}"));
    assert_eq!(super::meta_string_list(&meta, "cmd:args"), vec!["--acp"]);
    assert_eq!(
        super::meta_string_map(&meta, "cmd:env")
            .get("K")
            .map(String::as_str),
        Some("w")
    );

    assert!(super::meta_string_list(&meta, "absent").is_empty());
    assert!(super::meta_string_map(&meta, "absent").is_empty());
}

use super::*;

fn controller() -> AcpController {
    AcpController::new("tab".to_string(), "block".to_string(), None, None, None, None)
}

/// Regression for codex P2 on PR #2338 (twenty-seventh/thirtieth
/// re-reviews): the single-prompt case — one prompt sent, one
/// response — must still correctly declare the turn over.
#[test]
fn resolve_prompt_and_check_idle_reports_empty_after_the_only_outstanding_prompt_resolves() {
    let mut outstanding = HashSet::from([3]);
    assert!(
        resolve_prompt_and_check_idle(&mut outstanding, 3),
        "resolving the only outstanding prompt must report the turn as over"
    );
    assert!(outstanding.is_empty());
}

/// Regression for codex P2 on PR #2338 (twenty-seventh re-review): an
/// EARLIER prompt's response arriving after a steering/new prompt was
/// already sent must not end the turn while the newer one is still
/// outstanding.
#[test]
fn resolve_prompt_and_check_idle_stays_active_while_a_newer_steering_prompt_is_still_outstanding() {
    let mut outstanding = HashSet::from([1, 2]);
    assert!(
        !resolve_prompt_and_check_idle(&mut outstanding, 1),
        "the newer (2) prompt is still outstanding — the turn must not end yet"
    );
    assert_eq!(outstanding, HashSet::from([2]));
}

/// Regression for codex P2 on PR #2338 (thirtieth re-review) — the
/// exact scenario the single latest/previous-id tracking (removed)
/// could not handle: the EARLIER prompt completes and is resolved
/// FIRST (while a steering prompt is still outstanding), and the
/// steering prompt is REJECTED afterward. The turn must end once that
/// rejection resolves the LAST remaining outstanding prompt — not get
/// permanently stuck because the earlier prompt's completion was
/// already "consumed."
#[test]
fn resolve_prompt_and_check_idle_ends_the_turn_when_a_later_rejection_resolves_the_last_outstanding_prompt() {
    let mut outstanding = HashSet::from([1, 2]);
    // The earlier prompt (1) completes first.
    assert!(!resolve_prompt_and_check_idle(&mut outstanding, 1), "prompt 2 is still outstanding");
    // The steering prompt (2) is REJECTED afterward — this must now
    // correctly end the turn, since nothing else is outstanding.
    assert!(
        resolve_prompt_and_check_idle(&mut outstanding, 2),
        "the last outstanding prompt resolving (even via rejection) must end the turn"
    );
    assert!(outstanding.is_empty());
}

/// A response for an id that was never tracked (or already resolved) —
/// e.g. a duplicate delivery — must not panic; HashSet::remove is a
/// harmless no-op for a non-member.
#[test]
fn resolve_prompt_and_check_idle_is_a_harmless_no_op_for_an_untracked_id() {
    let mut outstanding: HashSet<u64> = HashSet::new();
    assert!(resolve_prompt_and_check_idle(&mut outstanding, 999));
    assert!(outstanding.is_empty());
}

/// `send_input` marks the turn active via `mark_turn_active_returning_was_active`
/// — pins the call-site contract that `turn_active` flips true once a
/// message is actually sent to an already-running process.
/// A message sent before the handshake has opened the session (the
/// startup message, sent right after launch) is queued for the stdout
/// reader to send once the session exists, never sent with an empty
/// session id (#4447).
#[tokio::test]
async fn stop_during_a_busy_wait_drops_the_retry_and_keeps_the_harness() {
    let c = controller();
    let status = {
        let mut inner = c.inner.lock().unwrap();
        inner.last_prompt = Some("hello".into());
        inner.busy_retry = Some(7);
        inner.proc_status.clone()
    };
    c.submit_input(BlockInputUnion::signal("SIGINT")).unwrap();
    let inner = c.inner.lock().unwrap();
    assert!(inner.busy_retry.is_none() && inner.last_prompt.is_none(), "the timer finds nothing to send");
    assert_eq!(inner.proc_status, status, "the harness is not stopped");
}

#[tokio::test]
async fn sending_a_new_message_during_a_busy_wait_clears_the_retry_at_once() {
    let c = controller();
    let (tx, mut rx) = mpsc::channel::<String>(8);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("sid-1".into());
        inner.last_prompt = Some("earlier".into());
        inner.busy_retry = Some(7);
    }
    crate::backend::agent_api_retry::show_srv_retry(None, &c.block_id, 1, 16, 30_000);
    assert!(crate::backend::agent_api_retry::current_api_retry(&c.block_id).retry.is_some());

    c.submit_input(BlockInputUnion::data(b"send now".to_vec())).unwrap();

    assert!(rx.try_recv().is_ok(), "the new prompt went to the agent");
    let inner = c.inner.lock().unwrap();
    assert!(inner.busy_retry.is_none(), "the waiting retry is dropped");
    assert!(inner.busy_retry_dropped, "the next turn starts a fresh retry ladder");
    drop(inner);
    assert!(
        crate::backend::agent_api_retry::current_api_retry(&c.block_id).retry.is_none(),
        "the retry countdown is cleared immediately"
    );
}

#[tokio::test]
async fn a_message_before_the_session_exists_is_queued_not_sent() {
    let c = controller();
    let (tx, mut rx) = mpsc::channel::<String>(8);
    c.inner.lock().unwrap().stdin_tx = Some(tx);
    assert!(c.send_input(BlockInputUnion::data(b"startup".to_vec()), None).is_ok());
    assert!(c.send_input(BlockInputUnion::data(b"second".to_vec()), None).is_ok());
    assert!(rx.try_recv().is_err(), "nothing goes to the agent before the session exists");
    assert_eq!(c.inner.lock().unwrap().pending_prompt.as_deref(), Some("startup\n\nsecond"));
    assert!(!c.health_monitor.is_active_turn());
}

/// After `session/new` is refused nothing will ever open a session, so a
/// send is an error the user sees, not a message queued for good.
#[tokio::test]
async fn a_send_after_the_session_was_refused_is_an_error() {
    let c = controller();
    let (tx, _rx) = mpsc::channel::<String>(8);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_failed = true;
    }
    let err = c.send_input(BlockInputUnion::data(b"hi".to_vec()), None).unwrap_err();
    assert!(err.contains("couldn't open a session"), "{err}");
    assert!(c.inner.lock().unwrap().pending_prompt.is_none());
}

/// A running agent is left alone; a stopped one is started from the pane's
/// meta (here with none, so the start itself reports it).
#[tokio::test]
async fn ensure_started_only_starts_a_stopped_agent() {
    let c = controller();
    let (tx, _rx) = mpsc::channel::<String>(8);
    c.inner.lock().unwrap().stdin_tx = Some(tx);
    assert!(c.ensure_started(Default::default()).is_ok(), "running: nothing to do");
    c.inner.lock().unwrap().stdin_tx = None;
    let err = c.ensure_started(Default::default()).unwrap_err();
    assert!(err.contains("no cmd"), "stopped: it tries to start: {err}");
}

#[tokio::test]
async fn a_new_process_forgets_the_old_ones_unanswered_prompts() {
    let c = controller();
    c.outstanding_prompt_ids.lock().unwrap().insert(41);
    c.health_monitor.set_active_turn(true);
    let first = c.begin_process();
    assert!(c.outstanding_prompt_ids.lock().unwrap().is_empty());
    assert!(!c.health_monitor.is_active_turn());
    assert_eq!(c.begin_process(), first + 1);
}

/// ACP lets a request id be null and requires the reply to echo it; only a
/// message with no `id` at all is a notification.
#[test]
fn a_null_request_id_is_echoed() {
    let req = serde_json::json!({ "jsonrpc": "2.0", "id": null, "method": "fs/read_text_file", "params": {} });
    let reply = super::reply_to_agent_request(&req).unwrap();
    assert!(reply["id"].is_null());
    assert_eq!(reply["error"]["code"], -32601);
}

/// The previous process's waiter finishing after a restart must not clear
/// the new process's state.
#[tokio::test]
async fn a_stale_process_waiter_leaves_a_restart_alone() {
    let c = controller();
    let (tx, _rx) = mpsc::channel::<String>(8);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.generation = 2;
    }
    // What the waiter of generation 1 checks before cleaning up.
    let stale = 1;
    let cleaned = {
        let mut inner = c.inner.lock().unwrap();
        if inner.generation != stale { false } else { inner.stdin_tx = None; true }
    };
    assert!(!cleaned);
    assert!(c.is_running(), "the new process stays connected");
}

#[test]
fn the_session_directory_is_never_empty() {
    let abs = std::env::current_dir().unwrap().join("work").join("a");
    assert_eq!(super::session_cwd(&abs.to_string_lossy()), abs.to_string_lossy());
    // A relative one resolves against the server's directory.
    let rel = super::session_cwd("work/a");
    assert!(std::path::Path::new(&rel).is_absolute(), "{rel}");
    assert!(rel.ends_with("a"), "{rel}");
    let fallback = super::session_cwd("");
    assert!(!fallback.is_empty());
    assert!(std::path::Path::new(&fallback).is_absolute(), "{fallback}");
}

#[test]
fn lines_during_a_session_load_are_replay_except_the_loads_own_answer() {
    assert!(super::is_session_replay(true, false));
    assert!(!super::is_session_replay(true, true));
    assert!(!super::is_session_replay(false, false));
}

#[tokio::test]
async fn send_input_marks_the_turn_active() {
    let c = controller();
    // Simulate an already-running process — send_input only reaches the
    // turn-active logic when `is_running()` is true (otherwise it
    // stashes the message as `pending_prompt` for the next start()).
    let (tx, _rx) = mpsc::channel::<String>(8);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("s1".to_string());
    }

    assert!(!c.health_monitor.is_active_turn());
    let res = c.send_input(BlockInputUnion::data(b"hello".to_vec()), None);
    assert!(res.is_ok(), "send_input should succeed against a simulated running process, got {res:?}");
    assert!(c.health_monitor.is_active_turn(), "send_input must mark the turn active");
}

/// A second send while already active (mid-turn steering) must not
/// error or panic — `mark_turn_active_returning_was_active`'s
/// was-already-active branch is what gates re-arming; this at least
/// confirms the call site doesn't choke on repeated calls the way a
/// naive re-check-then-act would.
#[tokio::test]
async fn repeated_send_input_while_active_does_not_error() {
    let c = controller();
    let (tx, _rx) = mpsc::channel::<String>(8);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("s1".to_string());
    }

    assert!(c.send_input(BlockInputUnion::data(b"first".to_vec()), None).is_ok());
    assert!(c.send_input(BlockInputUnion::data(b"second".to_vec()), None).is_ok());
}

/// Regression for codex P1 on PR #2338 (twenty-third re-review):
/// `send_input` marked the turn active via `health_monitor` but never
/// published the flip — the only controllerstatus publishes for ACP
/// were on spawn, kill, or process exit. A `wasTurnActive === false`
/// left over from an EARLIER turn's end-of-turn publish (or the initial
/// spawn publish) was therefore indistinguishable from genuine current
/// idleness: useAgentCommands.ts's `isBackendTurnConfirmedIdle()` (fed
/// only by live controllerstatus events) would read stale-true and let
/// `flushPendingControllerRefresh` force-restart a controller that is
/// actually mid-turn. Mirrors persistent/queue.rs's send_message and
/// persistent/input.rs's send_user_message, which both call
/// `publish_status()` right after the same atomic turn-active mark.
#[tokio::test]
async fn send_input_publishes_the_turn_active_flip() {
    let broker = Arc::new(mps::Broker::new());
    let c = AcpController::new(
        "tab".to_string(),
        "block-acp-publish".to_string(),
        Some(broker.clone()),
        None,
        None,
        None,
    );
    let (tx, _rx) = mpsc::channel::<String>(8);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("s1".to_string());
    }

    assert!(c.send_input(BlockInputUnion::data(b"hello".to_vec()), None).is_ok());

    let history = broker.read_event_history(
        mps::EVENT_CONTROLLER_STATUS,
        "block:block-acp-publish",
        1,
    );
    assert_eq!(history.len(), 1, "send_input must publish a controllerstatus event");
    let published: BlockControllerRuntimeStatus =
        serde_json::from_value(history[0].data.clone().unwrap()).unwrap();
    assert!(published.turn_active, "published status must reflect the just-started turn as active");
    assert!(c.health_monitor.is_active_turn());
}

/// Regression for codex P2 on PR #2338 (twenty-fifth re-review), as
/// refined by codex P2 on PR #2338 (twenty-sixth re-review):
/// `send_input` marks the turn active and publishes BEFORE attempting
/// `tx.try_send(req)` (established ordering, not after — see the
/// twenty-sixth re-review's race fix below) — if the enqueue itself
/// fails (channel full, or the stdin writer task already exited
/// because the process died), no turn actually started, so the mark
/// and publish must be ROLLED BACK rather than left standing. A
/// rejected prompt left standing as "active" could re-promote the
/// frontend to a working state and clear auth-recovery UI via
/// notifyControllerHealthy, and the health watchdog would be armed for
/// work that never happened.
#[tokio::test]
async fn send_input_rolls_back_turn_active_when_enqueue_fails() {
    let broker = Arc::new(mps::Broker::new());
    let c = AcpController::new(
        "tab".to_string(),
        "block-acp-enqueue-fail".to_string(),
        Some(broker.clone()),
        None,
        None,
        None,
    );
    let (tx, rx) = mpsc::channel::<String>(8);
    drop(rx); // Receiver gone — try_send fails with TrySendError::Closed.
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("s1".to_string());
    }

    let res = c.send_input(BlockInputUnion::data(b"hello".to_vec()), None);
    assert!(res.is_err(), "send_input should surface the enqueue failure, got {res:?}");
    assert!(!c.health_monitor.is_active_turn(), "must not leave the turn marked active when the enqueue itself failed");

    // The state is briefly marked active (established BEFORE the
    // enqueue attempt to close the twenty-sixth re-review's race), then
    // rolled back once the enqueue failure is discovered — so the
    // LATEST published status must reflect the rollback, not the
    // transient true a live subscriber may have also observed.
    let history = broker.read_event_history(
        mps::EVENT_CONTROLLER_STATUS,
        "block:block-acp-enqueue-fail",
        1,
    );
    assert_eq!(history.len(), 1, "send_input must publish the rollback so live subscribers see the corrected state");
    let published: BlockControllerRuntimeStatus =
        serde_json::from_value(history[0].data.clone().unwrap()).unwrap();
    assert!(!published.turn_active, "the latest published status must reflect the rollback (turn_active: false)");
}

/// A message sent during a turn waits for the turn's end (an ACP agent takes one prompt at a time), so it neither
/// reaches the agent's stdin nor disturbs the turn in flight: the first prompt stays the only one outstanding, and the
/// turn stays active (#49083).
#[tokio::test]
async fn a_message_sent_during_a_turn_does_not_disturb_the_turn_in_flight() {
    let c = controller();
    let (tx, mut rx) = mpsc::channel::<String>(8);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("s1".to_string());
    }

    assert!(c.send_input(BlockInputUnion::data(b"first".to_vec()), None).is_ok());
    assert!(c.health_monitor.is_active_turn());
    let outstanding_after_first: Vec<u64> = c.outstanding_prompt_ids.lock().unwrap().iter().copied().collect();
    assert_eq!(outstanding_after_first.len(), 1, "exactly the first prompt's id must be outstanding");
    assert!(rx.try_recv().is_ok(), "the first prompt went to the agent");

    assert!(c.send_input(BlockInputUnion::data(b"second".to_vec()), None).is_ok());
    assert!(rx.try_recv().is_err(), "the second waits: the agent refuses a prompt while one is in flight");
    assert!(c.health_monitor.is_active_turn());
    assert_eq!(c.outstanding_prompt_ids.lock().unwrap().len(), 1, "only the prompt in flight is outstanding");
    assert_eq!(c.inner.lock().unwrap().pending_prompt.as_deref(), Some("second"));
}

/// A prompt the harness has not answered for two minutes (the pane says "No answer yet") is replaced by the next message:
/// the agent is asked to cancel it, the new prompt goes out at once, and only the new one is outstanding.
#[tokio::test]
async fn a_message_after_two_silent_minutes_replaces_the_unanswered_prompt_instead_of_queueing() {
    let mut c = controller();
    // The turn's clock reads 200 s behind the wall clock: the first prompt started that long ago and has had no answer.
    c.health_monitor = Arc::new(TurnActivityTracker::with_clock("block".into(), Box::new(|| agentmux_common::time::now_ms_u64() - 200_000)));
    let (tx, mut rx) = mpsc::channel::<String>(8);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("s1".to_string());
    }
    assert!(c.send_input(BlockInputUnion::data(b"first".to_vec()), None).is_ok());
    let first: Vec<u64> = c.outstanding_prompt_ids.lock().unwrap().iter().copied().collect();
    assert!(rx.try_recv().is_ok(), "the first prompt went to the agent");

    assert!(c.send_input(BlockInputUnion::data(b"second".to_vec()), None).is_ok());
    let cancel: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
    assert_eq!(cancel["method"], "session/cancel");
    let prompt: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
    assert_eq!(prompt["method"], "session/prompt", "the new prompt goes out at once");
    let now: Vec<u64> = c.outstanding_prompt_ids.lock().unwrap().iter().copied().collect();
    assert_eq!(now.len(), 1);
    assert!(!first.contains(&now[0]), "only the new prompt is outstanding");
    assert!(c.srv_cancelled_prompts.lock().unwrap().contains(&first[0]), "a late answer to the old prompt is srv's own cancel");
    assert!(c.inner.lock().unwrap().pending_prompt.is_none(), "nothing waits behind it");
}

/// A message sent while the process is gone is refused and not kept: its caller still has it, and starts the agent with it.
/// What was already waiting for the next start stays, and a start that then fails leaves nothing of the refused one behind.
#[tokio::test]
async fn a_message_while_the_process_is_gone_is_refused_and_not_kept() {
    let c = controller();
    c.inner.lock().unwrap().pending_prompt = Some("earlier".to_string().into());
    let err = c.send_input(BlockInputUnion::data(b"later".to_vec()), None).unwrap_err();
    assert!(err.contains("not running"), "{err}");
    assert_eq!(c.inner.lock().unwrap().pending_prompt.as_deref(), Some("earlier"));
    assert!(c.ensure_started(Default::default()).is_err(), "no command to start");
    assert_eq!(c.inner.lock().unwrap().pending_prompt.as_deref(), Some("earlier"));
}

/// The message that starts a stopped agent reaches it once, and so do the held `[AgentMux]` notes that ride along: the
/// delivery is refused, the caller starts the process and sends the same text while the session is still opening.
#[tokio::test]
async fn the_message_that_starts_a_stopped_agent_waits_for_its_session_once() {
    use crate::backend::agent_route::{route_agent_message_from, AgentRoute};
    use crate::backend::message_origin::MessageOrigin;
    use crate::backend::reactive::held_notes;
    let block_id = "acp-test-starting-message";
    let c = Arc::new(AcpController::new("tab".to_string(), block_id.to_string(), None, None, None, None));
    crate::backend::blockcontroller::register_controller(block_id, c.clone());
    held_notes::hold(block_id, "test:note", "[AgentMux] a note");

    let route = route_agent_message_from(block_id, "the message", None, MessageOrigin::system(), &[], None);
    assert!(matches!(route, Ok(AgentRoute::StartTurn { subprocess: false })));

    // What the turn then does, with the process up and no session yet (`run_agent_turn`).
    let (tx, _rx) = mpsc::channel::<String>(8);
    c.inner.lock().unwrap().stdin_tx = Some(tx);
    let (text, notes) = held_notes::attach(block_id, "the message");
    assert!(matches!(c.send_message(text, None), Ok(SendOutcome::Deferred)));
    notes.delivered();

    let waiting = c.inner.lock().unwrap().pending_prompt.clone().expect("waits for the session");
    assert_eq!(waiting.matches("the message").count(), 1, "{waiting}");
    assert_eq!(waiting.matches("a note").count(), 1, "{waiting}");
    crate::backend::blockcontroller::delete_controller(block_id);
}

/// `/compact` is taken between turns only: during one it is refused (the sender waits and tries again), never queued, where
/// it would join other text and stop being a command.
#[tokio::test]
async fn a_compact_command_during_a_turn_is_refused_not_queued() {
    let c = controller();
    let (tx, mut rx) = mpsc::channel::<String>(8);
    c.set_session_for_test(tx, "s1");
    c.send_input(BlockInputUnion::data(b"work".to_vec()), None).unwrap();
    assert!(rx.try_recv().is_ok());
    let err = c.submit_input(BlockInputUnion::data(b"/compact".to_vec())).unwrap_err();
    assert_eq!(err, TURN_RUNNING);
    assert!(c.inner.lock().unwrap().pending_prompt.is_none(), "nothing was queued");
    assert!(rx.try_recv().is_err());
}

/// A harness is told it is ending with the `exit` notice only: ACP has no `shutdown` request, and a harness answers one
/// "Method not found" (Hermes does), which the pane keeps and shows as an error at the next open.
#[tokio::test]
async fn stopping_sends_the_exit_notice_and_no_shutdown_request() {
    let c = controller();
    let (tx, mut rx) = mpsc::channel::<String>(8);
    c.set_session_for_test(tx, "s1");
    c.stop(true, "done").unwrap();
    let sent: Vec<serde_json::Value> = std::iter::from_fn(|| rx.try_recv().ok()).map(|l| serde_json::from_str(&l).unwrap()).collect();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["method"], "exit");
    assert!(sent[0].get("id").is_none(), "a notice has no id: it is never answered");
}

/// `/compact` before the session is open is refused, not queued: it would sit behind the startup text as plain prompt text.
#[tokio::test]
async fn a_compact_command_before_the_session_is_open_is_refused_not_queued() {
    let c = controller();
    let (tx, _rx) = mpsc::channel::<String>(8);
    c.inner.lock().unwrap().stdin_tx = Some(tx);
    let err = c.submit_input(BlockInputUnion::data(b"/compact".to_vec())).unwrap_err();
    assert!(err.contains("not open yet"), "{err}");
    assert!(c.inner.lock().unwrap().pending_prompt.is_none());
}

/// `/compact` goes alone as a command even when text waited for the turn that ended: the text goes after it.
#[tokio::test]
async fn a_compact_command_is_sent_alone_and_what_waited_goes_after_it() {
    let c = controller();
    let (tx, mut rx) = mpsc::channel::<String>(8);
    c.set_session_for_test(tx, "s1");
    c.inner.lock().unwrap().pending_prompt = Some("queued".to_string().into());
    assert_eq!(c.submit_input(BlockInputUnion::data(b"/compact focus on the PR".to_vec())).unwrap(), SendOutcome::Sent);
    let sent: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
    assert_eq!(sent["params"]["prompt"][0]["text"], "/compact focus on the PR");
    assert_eq!(c.inner.lock().unwrap().pending_prompt.as_deref(), Some("queued"));
}

#[test]
fn a_session_request_carries_the_agents_mcp_servers() {
    let servers = [serde_json::json!({ "name": "agentmux", "command": "C:/AgentMux/agentmux-mcp.exe", "args": [], "env": [] })];
    use super::SessionRestore::{Load, No, Resume};
    for (resume, load) in [(None, No), (Some("s1"), Load), (Some("s1"), Resume)] {
        let (_, p) = super::session_request(resume, load, "C:/w", &servers);
        assert_eq!(p["mcpServers"], serde_json::json!(servers));
    }
}

/// Without a server key, a stale one from `cmd:env` is dropped, not passed on.
#[test]
fn an_acp_spawn_env_without_a_server_key_drops_a_stale_one() {
    let mut meta = super::super::super::obj::MetaMapType::new();
    meta.insert("cmd:env".to_string(), serde_json::json!({"AGENTMUX_AUTH_KEY": "stale"}));
    let ctrl = AcpController::new("tab".to_string(), "block-acp-nokey".to_string(), None, None, None, None);
    assert!(!ctrl.spawn_env(&meta).contains_key("AGENTMUX_AUTH_KEY"));
}

/// An ACP agent's output never holds the user's words, so srv stores them with where they came from
/// (P3 of the message-origin spec): signed, read back verified, and not at all when nothing says.
#[tokio::test]
async fn a_delivered_prompt_is_stored_with_its_signed_origin() {
    use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
    let store = Arc::new(Store::open_in_memory().unwrap());
    let fs = Arc::new(FileStore::open_in_memory().unwrap());
    let mut block = crate::backend::obj::Block {
        oid: "block-acp-record".to_string(),
        parentoref: String::new(),
        version: 0,
        runtimeopts: None,
        stickers: None,
        meta: crate::backend::obj::MetaMapType::new(),
        subblockids: None,
    };
    store.insert(&mut block).unwrap();
    let c = AcpController::new("tab".to_string(), "block-acp-record".to_string(), None, None, Some(store.clone()), Some(fs.clone()));
    let (tx, _rx) = mpsc::channel::<String>(8);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("s1".to_string());
    }
    c.send_message_from("from a teammate".to_string(), None, Some(&RecordOrigin::new(MessageOrigin::from_sender("agent1")))).unwrap();
    c.send_message_from("typed in the pane".to_string(), Some("m1"), Some(&RecordOrigin::new(MessageOrigin::user()))).unwrap();
    c.send_message_from("said by nobody".to_string(), None, None).unwrap();

    let lines: Vec<serde_json::Value> = crate::backend::transcript::tail::tail_lines(&store, &fs, "block-acp-record", 50)
        .unwrap()
        .lines
        .iter()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 2, "no origin, no record");
    assert_eq!(lines[0]["message"]["content"], "from a teammate");
    assert_eq!(lines[0]["amx"]["origin"]["from"], "agent1");
    assert_eq!(lines[0]["amx"]["verified"], true);
    assert_eq!(lines[1]["message"]["content"], "typed in the pane");
    assert_eq!(lines[1]["amx"]["origin"]["kind"], "user");
    assert_eq!(lines[1]["amx"]["verified"], true);
}

/// `spawn_process` against a real child: a stub agent that answers the ACP handshake
/// (`initialize`, `session/new`) and one `session/prompt`, then exits. Covers the launch, the
/// stdin writer, the stdout reader's handshake and prompt flush, and the process waiter. The stub
/// stays alive for a moment after its last reply, so the turn state is read while the process
/// waiter has not run yet: the reader alone must have resolved the prompt.
#[cfg(unix)]
#[tokio::test]
async fn spawn_process_runs_the_handshake_and_flushes_the_queued_prompt() {
    let reply = |result: &str| {
        format!(
            r#"read l; i=$(printf '%s' "$l" | sed 's/.*"id":\([0-9]*\).*/\1/'); printf '{{"jsonrpc":"2.0","id":%s,"result":{result}}}\n' "$i"; "#
        )
    };
    let script = [
        reply(r#"{"protocolVersion":1,"agentCapabilities":{}}"#),
        reply(r#"{"sessionId":"s-stub"}"#),
        reply(r#"{"stopReason":"end_turn"}"#),
    ]
    .concat()
        + "sleep 3";
    let c = controller();
    c.inner.lock().unwrap().pending_prompt = Some("hello".to_string().into());
    let dir = std::env::temp_dir().to_string_lossy().to_string();
    c.spawn_process("sh".to_string(), vec!["-c".to_string(), script], dir, HashMap::new()).expect("the stub starts");
    assert_eq!(c.inner.lock().unwrap().proc_status, STATUS_RUNNING);

    let mut waited = 0;
    while c.inner.lock().unwrap().pending_prompt.is_some() || c.health_monitor.is_active_turn() {
        assert!(waited < 20, "the prompt was not sent and resolved within 2s");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        waited += 1;
    }
    assert_eq!(c.inner.lock().unwrap().proc_status, STATUS_RUNNING, "the reader resolved the prompt before the process exited");
    assert!(c.outstanding_prompt_ids.lock().unwrap().is_empty(), "the prompt resolved");

    let mut waited = 0;
    while c.inner.lock().unwrap().proc_status != STATUS_DONE {
        assert!(waited < 100, "the stub did not exit in 10s");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        waited += 1;
    }
    let inner = c.inner.lock().unwrap();
    assert_eq!(inner.proc_exit_code, 0);
    assert_eq!(inner.session_id.as_deref(), Some("s-stub"), "the handshake opened the session");
    assert!(inner.pending_prompt.is_none(), "the queued prompt was sent once the session was ready");
    assert!(inner.stdin_tx.is_none(), "stdin is closed after the exit");
}

/// A message that reached the agent keeps the turn it started: a fresh start asked for right after is refused and
/// stops nothing, so the prompt already enqueued is not killed with the process (#47458).
#[tokio::test]
async fn a_fresh_start_after_a_message_was_accepted_waits_for_its_turn() {
    let c = controller();
    let (tx, mut rx) = mpsc::channel::<String>(8);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("old-sid".to_string());
    }
    assert!(c.send_input(BlockInputUnion::data(b"hello".to_vec()), None).is_ok());
    assert!(rx.try_recv().unwrap().contains("session/prompt"), "the prompt was enqueued");

    assert_eq!(c.start_fresh_session(), Err("a turn is running"));
    let inner = c.inner.lock().unwrap();
    assert_eq!(inner.session_id.as_deref(), Some("old-sid"), "the session was not cleared");
    assert!(inner.stdin_tx.is_some(), "the process was not stopped");
}

/// A fresh start that wins the race leaves no session for a message to take: it waits for the next launch instead of
/// being enqueued on the process about to be killed (#47458).
#[tokio::test]
async fn a_message_after_a_fresh_start_waits_for_the_next_launch() {
    let c = controller();
    let (tx, mut rx) = mpsc::channel::<String>(8);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("old-sid".to_string());
    }
    // The state start_fresh_session leaves between taking the session id and stopping the process.
    let old = {
        let mut inner = c.inner.lock().unwrap();
        inner.resume_session_id = None;
        inner.session_id.take()
    };
    assert_eq!(old.as_deref(), Some("old-sid"));

    assert!(c.send_input(BlockInputUnion::data(b"hello".to_vec()), None).is_ok(), "accepted, to be sent on the next launch");
    assert!(rx.try_recv().is_err(), "nothing went to the old process");
    assert!(!c.health_monitor.is_active_turn(), "no turn was started on it");
    assert!(c.outstanding_prompt_ids.lock().unwrap().is_empty());
    assert_eq!(c.inner.lock().unwrap().pending_prompt.as_deref(), Some("hello"));
}

/// The person's command never waits unmarked where another agent's message is joined behind it, and becomes its
/// arguments.
#[tokio::test]
async fn a_persons_command_waiting_with_another_agents_message_keeps_its_mark() {
    use crate::backend::blockcontroller::{deliver_agent_message_from, delete_controller, register_controller};
    use crate::backend::message_origin::MessageOrigin;
    let block = format!("acp-cmd-{}", uuid::Uuid::new_v4());
    let c = Arc::new(AcpController::new("tab".to_string(), block.clone(), None, None, None, None));
    let (tx, _rx) = mpsc::channel::<String>(8);
    c.set_session_for_test(tx, "s1");
    c.inner.lock().unwrap().announced_commands = Some(vec![AnnouncedCommand { name: "compact".to_string(), takes_input: true }]);
    register_controller(&block, c.clone());
    c.send_input(BlockInputUnion::data(b"work".to_vec()), None).unwrap();
    let jekt = "[JEKT:FROM=agent1 TO=me]\nhello";
    for typed in ["/review", "/compact\nkeep the auth decisions"] {
        c.inner.lock().unwrap().pending_prompt = None;
        deliver_agent_message_from(&block, typed, None, MessageOrigin::user(), &[], None).unwrap();
        deliver_agent_message_from(&block, jekt, None, MessageOrigin::from_sender("agent1"), &[], None).unwrap();
        let waiting = c.inner.lock().unwrap().pending_prompt.clone().expect("both wait");
        assert!(!waiting.starts_with('/'), "{waiting}");
        assert!(waiting.starts_with("[USER:FROM=user TS=") && waiting.contains(typed) && waiting.ends_with(jekt), "{waiting}");
    }
    // A bare /compact is refused during the turn, and what waits is left as it was.
    c.inner.lock().unwrap().pending_prompt = Some(jekt.to_string().into());
    let err = deliver_agent_message_from(&block, "/compact", None, MessageOrigin::user(), &[], None).unwrap_err();
    assert!(err.contains(TURN_RUNNING), "{err}");
    assert_eq!(c.inner.lock().unwrap().pending_prompt.as_deref(), Some(jekt));
    let _ = delete_controller(&block);
}

/// What waits is joined, so a `/compact` is not kept for the next start, nor held behind a model choice.
#[tokio::test]
async fn a_compact_command_is_not_queued_for_the_next_start_or_behind_a_model_choice() {
    let c = controller();
    let err = c.submit_input(BlockInputUnion::data(b"/compact".to_vec())).unwrap_err();
    assert_eq!(err, NOT_RUNNING);
    assert!(c.inner.lock().unwrap().pending_prompt.is_none(), "nothing waits for the next start");
    let (tx, mut rx) = mpsc::channel::<String>(8);
    c.set_session_for_test(tx, "s1");
    c.inner.lock().unwrap().pending_model_choice = Some(PendingModelChoice { asked: "local".to_string(), hosted: "hosted".to_string() });
    let err = c.submit_input(BlockInputUnion::data(b"/compact".to_vec())).unwrap_err();
    assert_eq!(err, SESSION_NOT_OPEN);
    assert!(c.inner.lock().unwrap().pending_prompt.is_none(), "nothing waits behind the choice");
    assert!(rx.try_recv().is_err());
}

/// A choice can open, or the process exit, after a message was last looked at: the refusal is made by what queues.
#[test]
fn a_compact_command_is_refused_by_the_queue_itself() {
    let c = controller();
    let mut inner = c.inner.lock().unwrap();
    let _ = inner.queue("/compact".to_string().into());
    assert!(inner.pending_prompt.is_none(), "not queued for the next start");
    inner.pending_model_choice = Some(PendingModelChoice { asked: "local".to_string(), hosted: "hosted".to_string() });
    let _ = inner.hold_for_model_choice(&"/compact keep the plan".to_string().into());
    assert!(inner.pending_prompt.is_none(), "not held behind a choice");
}

/// The mark comes off only for the command the harness announced, and words after it only if it takes them.
#[test]
fn an_acp_command_loses_the_mark_only_when_the_harness_announced_it() {
    use crate::backend::message_origin::{HarnessCommands, MessageOrigin};
    let c = controller();
    let unmarked = |announced: Option<Vec<AnnouncedCommand>>, text: &str| {
        c.inner.lock().unwrap().announced_commands = announced;
        MessageOrigin::user().as_harness_text(text, HarnessCommands::for_controller(&c, "copilot")) == text
    };
    let offers = |name: &str, takes_input| Some(vec![AnnouncedCommand { name: name.to_string(), takes_input }]);
    for announced in [None, Some(Vec::new()), offers("review", true)] {
        assert!(!unmarked(announced, "/compact"));
    }
    assert!(unmarked(offers("compact", false), "/compact"));
    assert!(!unmarked(offers("compact", false), "/compact delete the old branch"));
    assert!(unmarked(offers("compact", true), "/compact delete the old branch"));
}

/// A message from another person is not kept waiting where its sender is not kept with it, so removing that person leaves
/// nothing of theirs to deliver.
#[tokio::test]
async fn another_persons_message_is_refused_where_it_would_wait() {
    use crate::backend::message_origin::{MessageOrigin, OriginPerson, OriginRelation, RecordOrigin};
    let mut origin = MessageOrigin::from_sender("their-agent");
    origin.person = Some(OriginPerson { id: "loc:pat".to_string(), name: "Pat".to_string(), relation: OriginRelation::Other });
    let theirs = RecordOrigin::new(origin);
    let c = controller();
    let (tx, mut rx) = mpsc::channel::<String>(8);
    c.inner.lock().unwrap().stdin_tx = Some(tx);

    // Before the session exists.
    assert!(c.send_message_from("theirs".to_string(), None, Some(&theirs)).is_err());
    assert!(c.inner.lock().unwrap().pending_prompt.is_none());

    // During a turn.
    c.inner.lock().unwrap().session_id = Some("s1".to_string());
    assert!(c.send_input(BlockInputUnion::data(b"first".to_vec()), None).is_ok());
    assert!(rx.try_recv().is_ok());
    assert!(c.send_message_from("theirs".to_string(), None, Some(&theirs)).is_err());
    assert!(c.inner.lock().unwrap().pending_prompt.is_none());
    assert!(rx.try_recv().is_err());
}

/// A held message has its copy on disk: it is tried again after the turn, not kept here to follow it.
#[tokio::test]
async fn a_held_message_waits_on_disk_while_a_turn_runs() {
    let c = AcpController::new("tab".into(), "held-waits-block".into(), None, None, None, None);
    let (tx, _rx) = mpsc::channel(32);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("sess-1".into());
    }
    c.submit_input(BlockInputUnion::data(b"first".to_vec())).unwrap();
    let held = crate::backend::worker_failure_note::as_held_try("held-1", || c.submit_input(BlockInputUnion::data(b"held".to_vec())));
    let err = held.unwrap_err();
    assert!(err.contains("try again shortly"), "{err}");
    assert!(c.inner.lock().unwrap().pending_prompt.is_none());
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! MspController and its protocol state (`msp_session.rs`). The host's lines
//! below are the shapes `muse serve` 1.4.7-R6101.1 wrote in the spike
//! (initialize, session/start, a signed-out turn, an echo turn); tool calls
//! and approvals follow its schema.

use serde_json::{json, Map, Value};

use super::super::msp_protocol::TURN_ENDED_BY_SRV;
use super::super::msp_session::{CompactAnswer, Effects, MspSession, PromptOutcome};
use super::*;

fn parse(line: &str) -> Value {
    serde_json::from_str(line).unwrap()
}

fn methods(fx: &Effects) -> Vec<String> {
    fx.send.iter().map(|l| parse(l)["method"].as_str().unwrap_or("<reply>").to_string()).collect()
}

fn id_of(line: &str) -> u64 {
    parse(line)["id"].as_u64().unwrap()
}

fn agentmux_mcp() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("agentmux".into(), json!({"transport": "stdio", "command": "agentmux-mcp", "mode": "optional"}));
    m
}

fn init_result() -> Value {
    json!({"serverInfo": {"name": "muse", "version": "1.4.7"},
           "schema": {"version": 1, "fingerprint": "sha256:c94c3d1f2f51e6424074b9ec43eac3eedcf532d3dcd77351ec1383a87d3049c6"},
           "grantedCapabilities": ["sessionMcp"], "experimentalApi": false})
}

/// A session past the handshake: `(session, session/start id)`.
fn opened(resume: Option<&str>) -> MspSession {
    let mut s = MspSession::new();
    let init = s.begin("C:/agents/m".into(), agentmux_mcp(), resume.map(str::to_string));
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
    let start = id_of(&fx.send[1]);
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": start, "result": {"session": {"sessionId": "s1"}, "viewCursor": ""}}));
    assert_eq!(fx.session.as_deref(), Some("s1"));
    s
}

fn send(s: &mut MspSession, text: &str) -> (u64, Value) {
    match s.prompt(text, None).unwrap() {
        PromptOutcome::Send { id, line } => (id, parse(&line)),
        other => panic!("expected a send, got {other:?}"),
    }
}

fn ack(s: &mut MspSession, id: u64, turn: &str, disposition: &str) -> Effects {
    s.on_message(&json!({"jsonrpc": "2.0", "id": id, "result": {"commandId": turn, "status": "accepted", "turnId": turn, "disposition": disposition}}))
}

fn completed(s: &mut MspSession, turn: &str) -> Effects {
    s.on_message(&json!({"jsonrpc": "2.0", "method": "turn/completed", "params": {"sessionId": "s1", "turnId": turn, "terminal": "completed"}}))
}

#[test]
fn the_handshake_initializes_then_starts_a_session_with_the_mcp_servers() {
    let mut s = MspSession::new();
    let init = parse(&s.begin("C:/agents/m".into(), agentmux_mcp(), None));
    assert_eq!(init["method"], "initialize");
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": init["id"], "result": init_result()}));
    assert_eq!(methods(&fx), ["initialized", "session/start"]);
    let start = parse(&fx.send[1]);
    assert_eq!(start["params"]["workspaceRoot"], "C:/agents/m");
    assert_eq!(start["params"]["config"]["mcpServers"]["agentmux"]["command"], "agentmux-mcp");
    assert!(!fx.hide, "the handshake's answers stay in the transcript");
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": start["id"], "result": {"session": {"sessionId": "s1"}}}));
    assert_eq!(fx.session.as_deref(), Some("s1"));
    assert!(fx.new_session, "a started session is a new conversation");
    assert_eq!(s.session_id(), Some("s1"));
}

#[test]
fn without_session_mcp_granted_the_session_starts_without_servers() {
    let mut s = MspSession::new();
    let init = s.begin("C:/a".into(), agentmux_mcp(), None);
    let mut result = init_result();
    result["grantedCapabilities"] = json!([]);
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": result}));
    assert!(parse(&fx.send[1])["params"].get("config").is_none());
}

#[test]
fn a_message_before_the_session_waits_and_starts_the_turn_when_it_opens() {
    let mut s = MspSession::new();
    let init = s.begin("C:/a".into(), Map::new(), None);
    assert_eq!(s.prompt("one", None).unwrap(), PromptOutcome::Queued { reopen: None });
    assert_eq!(s.prompt("two", None).unwrap(), PromptOutcome::Queued { reopen: None });
    assert!(s.turn_active(), "a waiting message is a turn in flight");
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
    let start = id_of(&fx.send[1]);
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": start, "result": {"session": {"sessionId": "s1"}}}));
    assert_eq!(methods(&fx), ["turn/start", "model/list"]);
    let turn = parse(&fx.send[0]);
    assert_eq!(turn["params"]["input"][0]["text"], "one\n\ntwo");
    assert_eq!(turn["params"]["sessionId"], "s1");
    assert_eq!(fx.turn_active, Some(true));
}

#[test]
fn a_waiting_message_survives_a_restart() {
    let mut s = MspSession::new();
    s.begin("C:/a".into(), Map::new(), None);
    s.prompt("hello", None).unwrap();
    s.begin("C:/a".into(), Map::new(), None);
    assert!(s.turn_active());
}

#[test]
fn a_turn_runs_from_its_ack_to_turn_completed() {
    let mut s = opened(None);
    let (id, req) = send(&mut s, "say hello");
    assert_eq!(req["method"], "turn/start");
    assert_eq!(req["params"]["ifBusy"], "steer");
    let fx = ack(&mut s, id, "t1", "started");
    assert_eq!(fx.turn_active, None, "still running");
    assert!(!fx.hide);
    assert!(s.turn_active());
    let fx = completed(&mut s, "t1");
    assert_eq!(fx.turn_active, Some(false));
    assert!(fx.append.is_empty(), "the host's own turn/completed ends it in the pane");
    assert!(!s.turn_active());
}

#[test]
fn a_steering_message_joins_the_running_turn() {
    let mut s = opened(None);
    let (first, _) = send(&mut s, "a");
    ack(&mut s, first, "t1", "started");
    let (second, _) = send(&mut s, "b");
    assert_eq!(ack(&mut s, second, "t1", "steered").turn_active, None);
    assert_eq!(completed(&mut s, "t1").turn_active, Some(false));
}

#[test]
fn a_turn_that_completes_before_its_ack_is_not_running_again() {
    let mut s = opened(None);
    let (id, _) = send(&mut s, "a");
    s.on_message(&json!({"jsonrpc": "2.0", "method": "turn/started", "params": {"sessionId": "s1", "turnId": "t1"}}));
    assert_eq!(completed(&mut s, "t1").turn_active, None, "its turn/start is still unanswered");
    assert_eq!(ack(&mut s, id, "t1", "started").turn_active, Some(false));
    assert!(!s.turn_active());
}

#[test]
fn a_refused_turn_ends_in_the_pane() {
    let mut s = opened(None);
    let (id, _) = send(&mut s, "a");
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32024, "message": "session not loaded", "data": {"kind": "sessionNotLoaded"}}}));
    assert!(!fx.hide, "the error is shown");
    assert_eq!(fx.append, [TURN_ENDED_BY_SRV]);
    assert_eq!(fx.turn_active, Some(false));
}

#[test]
fn a_signed_out_turn_ends_with_the_hosts_own_turn_completed() {
    // `muse serve` signed out: the turn is accepted, then fails `authRequired`.
    let mut s = opened(None);
    let (id, _) = send(&mut s, "say hello");
    ack(&mut s, id, "t1", "started");
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "method": "turn/completed", "params": {
        "sessionId": "s1", "turnId": "t1", "terminal": "failed",
        "reason": "not logged in: run /login to add an API key",
        "error": {"kind": "authRequired", "message": "not logged in: run /login to add an API key", "retryable": false}}}));
    assert_eq!(fx.turn_active, Some(false));
    assert!(fx.append.is_empty() && !fx.hide);
    // And it says so to the controller, which stores it so the pane shows its Sign in panel.
    assert_eq!(fx.sign_in_refused.as_deref(), Some("not logged in: run /login to add an API key"));
}

#[test]
fn a_turn_that_failed_for_another_reason_is_not_a_refused_sign_in() {
    let mut s = opened(None);
    let (id, _) = send(&mut s, "say hello");
    ack(&mut s, id, "t1", "started");
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "method": "turn/completed", "params": {
        "sessionId": "s1", "turnId": "t1", "terminal": "failed",
        "error": {"kind": "rateLimited", "message": "slow down", "retryable": true}}}));
    assert_eq!(fx.sign_in_refused, None);
}

/// What `muse serve` 1.4.14 sent for a turn on an account past its plan's window (a 429 with a `quota`), as it came.
const QUOTA_TURN_ERROR: &str = "API error 429 [request_id=r1]: Subscription quota exhausted. Your usage window resets at 2026-12-21T00:00:00Z. (rate_limit_error)";

#[test]
fn a_turn_that_ran_into_the_plans_quota_is_a_usage_limit_not_a_sign_out() {
    let mut s = opened(None);
    let (id, _) = send(&mut s, "say hello");
    ack(&mut s, id, "t1", "started");
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "method": "turn/completed", "params": {
        "sessionId": "s1", "turnId": "t1", "terminal": "failed", "reason": QUOTA_TURN_ERROR,
        "error": {"kind": "modelError", "message": QUOTA_TURN_ERROR, "retryable": false,
                  "quota": {"limitKind": "tierLimit", "resetsAtMs": 1797811200000u64}}}}));
    assert_eq!(fx.sign_in_refused, None, "the sign-in is fine");
    assert_eq!(fx.quota_refused, Some((QUOTA_TURN_ERROR.to_string(), Some(1797811200000))));
    let f = quota_failure(QUOTA_TURN_ERROR, Some(1797811200000));
    assert_eq!(f.code, crate::agents::failure::FailureClass::UsageLimit);
    assert!(!f.retryable, "a retry cannot lift the window");
    assert_eq!(f.resets_at_ms, Some(1797811200000));
}

#[test]
fn a_model_error_without_a_quota_is_not_a_usage_limit() {
    let mut s = opened(None);
    let (id, _) = send(&mut s, "say hello");
    ack(&mut s, id, "t1", "started");
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "method": "turn/completed", "params": {
        "sessionId": "s1", "turnId": "t1", "terminal": "failed",
        "error": {"kind": "modelError", "message": "API error 500", "retryable": true}}}));
    assert_eq!(fx.quota_refused, None);
}

#[test]
fn a_refused_sign_in_is_stored_as_a_sign_in_failure() {
    let f = sign_in_failure("not logged in: run /login to add an API key");
    assert_eq!(f.code, crate::agents::failure::FailureClass::Auth);
}

/// The Muse pane's launch names a sign-in folder through its provider's config-folder variable in `cmd:env`.
#[test]
fn the_sign_in_folder_a_launch_names_is_read_from_the_panes_env() {
    use crate::backend::obj::MetaMapType;
    let mut meta = MetaMapType::new();
    assert_eq!(launch_auth_dir(&meta), None, "no provider, no folder");
    meta.insert("agentProvider".into(), json!("muse"));
    assert_eq!(launch_auth_dir(&meta), None, "no env, no folder");
    meta.insert("cmd:env".into(), json!({ "XDG_CONFIG_HOME": "C:/acct/muse", "OTHER": "x" }));
    assert_eq!(launch_auth_dir(&meta).as_deref(), Some("C:/acct/muse"));
    meta.insert("cmd:env".into(), json!({ "XDG_CONFIG_HOME": "" }));
    assert_eq!(launch_auth_dir(&meta), None, "an empty value names none");
}

#[test]
fn a_running_process_on_another_sign_in_folder_is_started_again_and_one_on_the_same_is_left() {
    use crate::backend::obj::MetaMapType;
    let ctrl = MspController::new("b1".into(), None, None, None, None);
    let mut meta = MetaMapType::new();
    meta.insert("agentProvider".into(), json!("muse"));
    meta.insert("cmd:env".into(), json!({ "XDG_CONFIG_HOME": "C:/provider/muse" }));
    ctrl.inner.lock().unwrap().launch_auth_dir = launch_auth_dir(&meta);
    assert!(!ctrl.on_another_auth_dir(&meta), "the same folder");
    meta.insert("cmd:env".into(), json!({ "XDG_CONFIG_HOME": "C:/acct/muse" }));
    assert!(ctrl.on_another_auth_dir(&meta), "the account's folder, bound after the process started");
    meta.remove("cmd:env");
    assert!(!ctrl.on_another_auth_dir(&meta), "a pane naming no folder changes nothing");
}

/// A login made after the pane opened (its `cmd:env` still names the shared folder) is where the next launch goes.
#[test]
fn a_launch_uses_the_linked_logins_folder_over_the_one_the_pane_names() {
    let shared = Some("C:/shared/muse".to_string());
    let account = Some("C:/acct/muse".to_string());
    assert_eq!(launch_dir_of(account.clone(), shared.clone()), account, "the linked login wins");
    assert_eq!(launch_dir_of(None, shared.clone()), shared, "no login of its own: the pane's folder");
    assert_eq!(launch_dir_of(None, None), None);
    // A process started on the shared folder is started again once the agent is on the account's.
    let ctrl = MspController::new("b2".into(), None, None, None, None);
    ctrl.inner.lock().unwrap().launch_auth_dir = shared.clone();
    assert!(ctrl.on_another_dir(account), "the new login's folder");
    assert!(!ctrl.on_another_dir(shared), "the same folder");
    assert!(!ctrl.on_another_dir(None), "no folder named changes nothing");
}

#[test]
fn a_session_that_cant_be_resumed_is_replaced_by_a_new_one() {
    let mut s = MspSession::new();
    let init = s.begin("C:/a".into(), Map::new(), Some("old".into()));
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
    let resume = parse(&fx.send[1]);
    assert_eq!(resume["method"], "session/resume");
    assert_eq!(resume["params"]["sessionId"], "old");
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": resume["id"], "error": {"code": -32020, "message": "session old not found", "data": {"kind": "sessionNotFound"}}}));
    assert!(fx.hide, "recovered: not shown");
    assert_eq!(methods(&fx), ["session/start"]);
}

/// Muse 1.4.14 with a trusted workspace loads the workspace's `.mcp.json` itself, whose `agentmux` server has the name AgentMux
/// passes in the session: it refuses the session, so it is asked again without ours (the same server).
#[test]
fn a_session_refused_for_an_mcp_name_the_host_has_is_asked_again_without_ours() {
    let conflict = |id: &Value| json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32030, "message": "rejected", "data": {"kind": "commandRejected", "reason": "session_mcp_name_conflict"}}});
    for resume in [None, Some("old")] {
        let mut s = MspSession::new();
        let init = s.begin("C:/a".into(), agentmux_mcp(), resume.map(str::to_string));
        s.host_has_ours = true;
        let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
        let first = parse(&fx.send[1]);
        assert!(first["params"]["config"]["mcpServers"]["agentmux"].is_object());
        let fx = s.on_message(&conflict(&first["id"]));
        assert!(fx.hide, "recovered: not shown");
        let again = parse(&fx.send[0]);
        assert_eq!(again["method"], first["method"], "the same kind of request, a resume stays a resume");
        assert!(again["params"].get("config").is_none(), "{again}");
        // Refused again for the same reason, it is the host's refusal and ends the session as any other.
        let fx = s.on_message(&conflict(&again["id"]));
        assert!(fx.send.is_empty() || methods(&fx) == ["session/start"], "{:?}", methods(&fx));
    }
}

/// A folder's own `.mcp.json` can name a server `agentmux` with any command: that one is not AgentMux's, so the refusal stands.
#[test]
fn a_name_clash_with_a_server_that_is_not_ours_is_not_worked_around() {
    let mut s = MspSession::new();
    let init = s.begin("C:/a".into(), agentmux_mcp(), None);
    s.prompt("hi", None).unwrap();
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
    let start = id_of(&fx.send[1]);
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": start, "error": {"code": -32030, "message": "rejected", "data": {"kind": "commandRejected", "reason": "session_mcp_name_conflict"}}}));
    assert!(!fx.hide, "the refusal is shown");
    assert!(fx.send.is_empty(), "no second request without our servers");
    assert!(fx.append.iter().any(|l| l.contains("clashes with AgentMux's own")), "{:?}", fx.append);
    assert!(s.prompt("again", None).is_err());
}

fn ours(command: &str, agent: &str) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("agentmux".into(), json!({"transport": "stdio", "command": command, "args": [], "env": {"AGENTMUX_AGENT_ID": agent}, "mode": "optional"}));
    m
}

fn workspace_with(file: Value) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(".mcp.json"), file.to_string()).unwrap();
    dir
}

#[test]
fn the_workspace_server_is_ours_only_with_the_same_program_and_agent() {
    let theirs = |command: &str, agent: &str| json!({"mcpServers": {"agentmux": {"type": "stdio", "command": command, "args": [], "env": {"AGENTMUX_AGENT_ID": agent}}}});
    let at = |d: &tempfile::TempDir| d.path().to_string_lossy().into_owned();
    // What AgentMux wrote: the bare command, where ours is resolved to its path.
    let dir = workspace_with(theirs("agentmux-mcp", "manko"));
    assert!(workspace_server_is_ours(&at(&dir), &ours("C:/tools/bin/agentmux-mcp.exe", "manko")));
    assert!(workspace_server_is_ours(&at(&dir), &ours("agentmux-mcp", "manko")));
    // A repo's own server of that name: another program, or another agent, or no identity at all.
    let other = workspace_with(theirs("node", "manko"));
    assert!(!workspace_server_is_ours(&at(&other), &ours("agentmux-mcp", "manko")));
    assert!(!workspace_server_is_ours(&at(&dir), &ours("agentmux-mcp", "someone-else")));
    assert!(!workspace_server_is_ours(&at(&dir), &ours("agentmux-mcp", "")));
    let anonymous = workspace_with(json!({"mcpServers": {"agentmux": {"command": "agentmux-mcp"}}}));
    assert!(!workspace_server_is_ours(&at(&anonymous), &ours("agentmux-mcp", "manko")));
    // No file, or no such server there.
    assert!(!workspace_server_is_ours(&at(&tempfile::tempdir().unwrap()), &ours("agentmux-mcp", "manko")));
    let none = workspace_with(json!({"mcpServers": {"other": {"command": "x"}}}));
    assert!(!workspace_server_is_ours(&at(&none), &ours("agentmux-mcp", "manko")));
}

#[test]
fn a_refused_session_fails_the_waiting_message_and_later_ones() {
    let mut s = MspSession::new();
    let init = s.begin("C:/a".into(), Map::new(), None);
    s.prompt("hi", None).unwrap();
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
    let start = id_of(&fx.send[1]);
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": start, "error": {"code": -32030, "message": "refused", "data": {"kind": "commandRejected"}}}));
    assert!(!fx.hide);
    assert_eq!(fx.append, [TURN_ENDED_BY_SRV]);
    assert_eq!(fx.turn_active, Some(false));
    assert!(s.prompt("again", None).is_err());
}

#[test]
fn a_refused_initialize_fails_the_session() {
    let mut s = MspSession::new();
    let init = s.begin("C:/a".into(), Map::new(), None);
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "error": {"code": -32600, "message": "bad"}}));
    assert!(fx.send.is_empty());
    assert!(s.prompt("hi", None).is_err());
}

#[test]
fn approvals_are_decided_once_per_stage_and_their_answers_hidden() {
    let mut s = opened(None);
    let request = json!({"jsonrpc": "2.0", "id": 900, "method": "approval/request", "params": {
        "approvalId": "a1", "sessionId": "s1", "currentRequirementId": {"stage": 1},
        "availableChoices": [{"choiceId": "c-once", "decision": "approved", "label": "Allow", "scope": "once"}],
        "toolName": "powershell", "turnId": "t1"}});
    let fx = s.on_message(&request);
    assert_eq!(parse(&fx.send[0]), json!({"jsonrpc": "2.0", "id": 900, "result": {}}));
    let decide = parse(&fx.send[1]);
    assert_eq!(decide["method"], "approval/decide");
    assert_eq!(decide["params"]["choiceId"], "c-once");
    assert_eq!(decide["params"]["requirementId"], json!({"stage": 1}));
    // Re-issued (a resubscribe): receipted again, not decided twice.
    assert_eq!(s.on_message(&request).send.len(), 1);
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": decide["id"], "error": {"code": -32051, "message": "already resolved"}}));
    assert!(fx.hide);
}

#[test]
fn a_question_is_declined_and_other_requests_refused() {
    let mut s = opened(None);
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": 5, "method": "userInput/request", "params": {"sessionId": "s1", "userInputId": "q1"}}));
    assert_eq!(methods(&fx), ["<reply>", "userInput/cancel"]);
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": 6, "method": "fs/read", "params": {}}));
    assert_eq!(parse(&fx.send[0])["error"]["code"], -32601);
}

#[test]
fn a_session_the_host_unloaded_is_resumed_for_the_next_message() {
    let mut s = opened(None);
    s.on_message(&json!({"jsonrpc": "2.0", "method": "session/closed", "params": {"sessionId": "s1", "reason": "idle", "viewCursor": null}}));
    assert_eq!(s.session_id(), None);
    let PromptOutcome::Queued { reopen: Some(line) } = s.prompt("hi", None).unwrap() else { panic!("expected a reopen") };
    let resume = parse(&line);
    assert_eq!(resume["method"], "session/resume");
    assert_eq!(resume["params"]["sessionId"], "s1");
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": resume["id"], "result": {"session": {"sessionId": "s1"}}}));
    assert_eq!(methods(&fx), ["turn/start", "model/list"]);
}

#[test]
fn another_sessions_close_is_ignored() {
    let mut s = opened(None);
    s.on_message(&json!({"jsonrpc": "2.0", "method": "session/closed", "params": {"sessionId": "other", "reason": "idle"}}));
    assert_eq!(s.session_id(), Some("s1"));
}

#[test]
fn interrupt_needs_a_running_turn() {
    let mut s = opened(None);
    assert!(s.interrupt().is_none());
    let (id, _) = send(&mut s, "a");
    ack(&mut s, id, "t1", "started");
    let line = parse(&s.interrupt().unwrap());
    assert_eq!(line["method"], "turn/interrupt");
    assert_eq!(line["params"]["sessionId"], "s1");
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": line["id"], "result": {"commandId": "x", "status": "accepted"}}));
    assert!(fx.hide, "srv's own command");
}

#[test]
fn a_process_that_ends_mid_turn_reports_it_once() {
    let mut s = opened(None);
    assert!(!s.process_ended(false));
    let mut s = opened(None);
    send(&mut s, "a");
    assert!(s.process_ended(false));
    assert!(!s.turn_active());
    assert_eq!(s.session_id(), None);
}

#[test]
fn an_unsent_turn_is_forgotten() {
    let mut s = opened(None);
    let (id, _) = send(&mut s, "a");
    assert!(s.prompt_unsent(id));
    assert!(!s.turn_active());
}

fn controller() -> MspController {
    MspController::new("msp-test-block".to_string(), None, None, None, None)
}

#[test]
fn the_controller_is_an_msp_session_agent() {
    let c = controller();
    assert_eq!(c.controller_type(), BLOCK_CONTROLLER_MSP);
    assert!(super::super::session_agent::session_agent(&c).is_some());
    assert!(super::super::session_agent::is_session_agent_type("msp"));
    assert!(!super::super::session_agent::is_session_agent_type("persistent"));
}

#[test]
fn a_message_to_a_stopped_agent_is_refused_and_not_kept() {
    // Kept, it would be sent twice: the delivery path starts a turn that
    // sends the same message again.
    let c = controller();
    let err = c.send_input(BlockInputUnion::data(b"hello".to_vec()), None).unwrap_err();
    assert!(err.contains("not running"), "{err}");
    // Nothing waits for the session, so the turn's own copy is the only one.
    assert!(!c.inner.lock().unwrap().session.turn_active());
}

#[test]
fn a_start_without_a_command_is_refused() {
    let c = controller();
    let err = Controller::start(&c, crate::backend::obj::MetaMapType::new(), None, false).unwrap_err();
    assert!(err.contains("no cmd"), "{err}");
}

/// Waits up to 30 s for the session to be open with no turn running.
async fn idle_after(c: &MspController) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let inner = c.inner.lock().unwrap();
        if inner.session.session_id().is_some() && !inner.session.turn_active() {
            return true;
        }
    }
    false
}

/// The controller against a real `muse serve`, on its built-in `echo`
/// provider (no sign-in, no network): the handshake, one turn start to end,
/// and a second turn on the same session. Runs only with `MUSE_BIN` set to the
/// native binary, e.g. `%LOCALAPPDATA%\Programs\muse\muse-bin-1.4.7-R6101.1.exe`.
#[tokio::test]
async fn a_real_muse_serve_runs_a_turn_on_its_echo_provider() {
    let Ok(bin) = std::env::var("MUSE_BIN") else { return };
    let dir = tempfile::tempdir().unwrap();
    let home = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert("cmd".into(), json!(bin));
    meta.insert("cmd:args".into(), json!(["serve", "--provider", "echo", "--no-session-log"]));
    meta.insert("cmd:cwd".into(), json!(dir.path().to_string_lossy()));
    meta.insert(
        "cmd:env".into(),
        json!({"XDG_CONFIG_HOME": home("cfg"), "XDG_DATA_HOME": home("data"), "MUSE_NO_AUTO_UPDATE": "1", "TBH_DISABLE_TELEMETRY": "1"}),
    );
    let c = controller();
    Controller::start(&c, meta, None, false).unwrap();
    c.send_message("hello".into(), None, None).unwrap();
    assert!(c.health_monitor.is_active_turn(), "the message started a turn");
    assert!(idle_after(&c).await, "the turn ended");
    assert!(!c.health_monitor.is_active_turn());
    let sid = c.inner.lock().unwrap().session.session_id().map(str::to_string);
    c.send_message("again".into(), None, None).unwrap();
    assert!(idle_after(&c).await, "the second turn ended");
    assert_eq!(c.inner.lock().unwrap().session.session_id().map(str::to_string), sid, "same session");
    Controller::stop(&c, true, STATUS_DONE).unwrap();
}

fn on_usage(s: &mut MspSession, session: &str, used: u64, window: Option<u64>) -> Effects {
    let mut params = json!({"sessionId": session, "pressure": "normal", "usedTokens": used, "viewCursor": "v4:x:1"});
    if let Some(w) = window {
        params["windowTokens"] = json!(w);
    }
    s.on_message(&json!({"jsonrpc": "2.0", "method": "session/contextUsage", "params": params}))
}

/// The host's `session/contextUsage` for the open session is the reading; another session's (a subagent's) is not.
#[test]
fn the_context_usage_of_the_open_session_is_the_reading() {
    let mut s = opened(None);
    assert_eq!(on_usage(&mut s, "s1", 130_000, Some(256_000)).usage, Some((130_000, Some(256_000))));
    assert_eq!(on_usage(&mut s, "s1", 140_000, None).usage, Some((140_000, None)), "no window: none invented");
    assert_eq!(on_usage(&mut s, "child", 5_000, Some(256_000)).usage, None, "another session's size is not this agent's");
}

/// The model the open session runs, from `session/modelChanged` and the usage of each model call, is the agent's model;
/// another session's (a subagent's) is not.
#[test]
fn the_model_of_the_open_session_is_the_agents_model() {
    let mut s = opened(None);
    let on = |s: &mut MspSession, method: &str, session: &str, model: Value| {
        s.on_message(&json!({"jsonrpc": "2.0", "method": method, "params": {"sessionId": session, "modelId": model}}))
    };
    assert_eq!(on(&mut s, "session/modelChanged", "s1", json!("muse-wonder-1.0")).model.as_deref(), Some("muse-wonder-1.0"));
    assert_eq!(on(&mut s, "session/tokenUsage", "s1", json!("muse-ember-1.1")).model.as_deref(), Some("muse-ember-1.1"));
    assert_eq!(on(&mut s, "session/tokenUsage", "s1", Value::Null).model, None, "a usage record of no model says nothing");
    assert_eq!(on(&mut s, "session/modelChanged", "child", json!("other")).model, None, "another session's model is not this agent's");
}

/// A turn that completed holds the turn-end hint; one that failed or was cancelled does not, and neither does a turn
/// that ends while another is still running.
#[test]
fn only_a_completed_last_turn_is_clean() {
    let mut s = opened(None);
    let (id, _) = send(&mut s, "work");
    ack(&mut s, id, "t1", "started");
    assert!(completed(&mut s, "t1").turn_clean);
    let (id, _) = send(&mut s, "more");
    ack(&mut s, id, "t2", "started");
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "method": "turn/completed", "params": {"sessionId": "s1", "turnId": "t2", "terminal": "failed"}}));
    assert!(!fx.turn_clean, "a failed turn gives no hint");
}

/// A turn can complete before the ack of its `turn/start` arrives: it is clean when the ack ends the last wait (#8964).
#[test]
fn a_turn_completed_before_its_ack_is_still_clean_when_the_ack_ends_the_wait() {
    let mut s = opened(None);
    let (id, _) = send(&mut s, "work");
    let early = completed(&mut s, "t1");
    assert_eq!((early.turn_active, early.turn_clean), (None, false), "the start is not acknowledged yet: the turn is not over");
    let fx = ack(&mut s, id, "t1", "started");
    assert_eq!((fx.turn_active, fx.turn_clean), (Some(false), true));
}

/// `session/compact` goes out between turns only, and each answer is told apart: admitted, nothing to compact, refused.
#[test]
fn a_compaction_is_sent_between_turns_and_each_answer_is_told_apart() {
    let mut s = opened(None);
    let (id, line) = s.compact().unwrap();
    assert_eq!(parse(&line)["method"], "session/compact");
    assert_eq!(parse(&line)["params"]["sessionId"], "s1");
    assert!(parse(&line)["params"]["commandId"].as_str().is_some(), "an idempotency handle");
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": id, "result": {"commandId": "c", "status": "accepted"}}));
    assert_eq!(fx.compaction, Some((id, CompactAnswer::Accepted)));
    assert!(fx.hide, "srv's own command is not shown in the pane");
    let (id, _) = s.compact().unwrap();
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": id, "result": {"commandId": "c", "status": "noop", "reason": "no_compactable_history"}}));
    assert_eq!(fx.compaction, Some((id, CompactAnswer::Noop("no_compactable_history".into()))));
    let (id, _) = s.compact().unwrap();
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32030, "message": "rejected", "data": {"kind": "commandRejected", "reason": "compaction_unavailable"}}}));
    assert_eq!(fx.compaction, Some((id, CompactAnswer::Refused("compaction_unavailable".into()))));
    let (turn_id, _) = send(&mut s, "work");
    assert_eq!(s.compact(), Err("a turn is running"));
    s.prompt_unsent(turn_id);
    assert_eq!(MspSession::new().compact(), Err("the agent's session is not open yet"));
}

/// `Agents fresh` against a real `muse serve` on its `echo` provider (`MUSE_BIN` set, as above): after the fresh start the
/// next message opens a new session, not the old one.
#[tokio::test]
async fn a_real_muse_serve_opens_a_new_session_after_a_fresh_start() {
    let Ok(bin) = std::env::var("MUSE_BIN") else { return };
    let dir = tempfile::tempdir().unwrap();
    let home = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert("cmd".into(), json!(bin));
    meta.insert("cmd:args".into(), json!(["serve", "--provider", "echo", "--no-session-log"]));
    meta.insert("cmd:cwd".into(), json!(dir.path().to_string_lossy()));
    meta.insert(
        "cmd:env".into(),
        json!({"XDG_CONFIG_HOME": home("cfg"), "XDG_DATA_HOME": home("data"), "MUSE_NO_AUTO_UPDATE": "1", "TBH_DISABLE_TELEMETRY": "1"}),
    );
    let c = controller();
    Controller::start(&c, meta.clone(), None, false).unwrap();
    c.send_message("hello".into(), None, None).unwrap();
    assert!(idle_after(&c).await, "the turn ended");
    let old = c.inner.lock().unwrap().session.session_id().map(str::to_string).expect("a session");
    assert_eq!(c.start_fresh_session(), Ok(Some(old.clone())));
    assert!(c.send_message("again".into(), None, None).is_err(), "the process is closed: the caller starts it");
    Controller::start(&c, meta, None, false).unwrap();
    c.send_message("again".into(), None, None).unwrap();
    assert!(idle_after(&c).await, "the turn in the new session ended");
    let new = c.inner.lock().unwrap().session.session_id().map(str::to_string).expect("a new session");
    assert_ne!(new, old, "a fresh start opened a new session");
    Controller::stop(&c, true, STATUS_DONE).unwrap();
}

/// A session the host unloaded while idle is loaded again for a compaction that finds it closed, once: the retry then finds
/// it open.
#[test]
fn a_compaction_that_finds_the_session_unloaded_reopens_it_once() {
    let mut s = opened(None);
    s.on_message(&json!({"jsonrpc": "2.0", "method": "session/closed", "params": {"sessionId": "s1"}}));
    assert_eq!(s.compact(), Err("the agent's session is not open yet"));
    let line = s.reopen().expect("a session/resume");
    assert_eq!(parse(&line)["method"], "session/resume");
    assert_eq!(parse(&line)["params"]["sessionId"], "s1");
    assert_eq!(s.reopen(), None, "it is being opened: not asked again");
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&line), "result": {"session": {"sessionId": "s1"}}}));
    assert_eq!(fx.session.as_deref(), Some("s1"));
    assert!(!fx.new_session, "a resumed one is not");
    assert!(s.compact().is_ok(), "the retry finds it open");
}

/// A session the host unloaded while idle, or one still being resumed, is the one a fresh start must end: its id comes
/// back and is retired though no session is open.
#[test]
fn a_fresh_start_ends_the_session_waiting_to_be_resumed() {
    let c = controller();
    {
        let mut inner = c.inner.lock().unwrap();
        inner.session = opened(None);
        inner.session.on_message(&json!({"jsonrpc": "2.0", "method": "session/closed", "params": {"sessionId": "s1"}}));
        assert_eq!(inner.session.session_id(), None, "unloaded");
    }
    assert_eq!(c.start_fresh_session(), Ok(Some("s1".to_string())));
    assert_eq!(c.inner.lock().unwrap().retired_sessions, vec!["s1".to_string()]);
}

/// A launch that read its resume id before a fresh start retired it does not resume it when it installs its session.
#[test]
fn a_launch_that_lost_the_race_to_a_fresh_start_does_not_resume() {
    let c = controller();
    let mut inner = c.inner.lock().unwrap();
    inner.retired_sessions.push("old".to_string());
    let mut method_after_handshake = |resume: &str| {
        let init = inner.begin_session("C:/agents/m".into(), Map::new(), Some(resume.to_string()), None);
        let fx = inner.session.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
        parse(&fx.send[1])["method"].as_str().unwrap().to_string()
    };
    assert_eq!(method_after_handshake("old"), "session/start", "the ended session is not resumed");
    assert_eq!(method_after_handshake("other"), "session/resume", "one that was not ended still is");
}

/// A launch built from a pane meta that still holds the id `Agents fresh` ended starts a new session, not that one.
#[test]
fn a_launch_from_a_stale_pane_meta_does_not_resume_a_session_that_was_ended() {
    let mut meta = crate::backend::obj::MetaMapType::new();
    assert_eq!(resume_id(&meta, &[]), None);
    meta.insert(core::META_SESSION_ID.into(), json!("s1"));
    assert_eq!(resume_id(&meta, &[]), Some("s1".to_string()));
    assert_eq!(resume_id(&meta, &["s1".to_string()]), None, "the id was retired by a fresh start");
    assert_eq!(resume_id(&meta, &["older".to_string()]), Some("s1".to_string()));
}

/// `/compact` against a real `muse serve` on its `echo` provider (`MUSE_BIN` set): the provider has no compaction, so the
/// host refuses `session/compact` (`compaction_unavailable`); the agent is told in a held note and the pane shows nothing.
#[tokio::test]
async fn a_real_muse_serve_refusing_a_compaction_tells_the_agent() {
    let Ok(bin) = std::env::var("MUSE_BIN") else { return };
    let dir = tempfile::tempdir().unwrap();
    let home = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert("cmd".into(), json!(bin));
    meta.insert("cmd:args".into(), json!(["serve", "--provider", "echo", "--no-session-log"]));
    meta.insert("cmd:cwd".into(), json!(dir.path().to_string_lossy()));
    meta.insert(
        "cmd:env".into(),
        json!({"XDG_CONFIG_HOME": home("cfg"), "XDG_DATA_HOME": home("data"), "MUSE_NO_AUTO_UPDATE": "1", "TBH_DISABLE_TELEMETRY": "1"}),
    );
    let block = format!("msp-compact-{}", uuid::Uuid::new_v4());
    let c = MspController::new(block.clone(), None, None, None, None);
    Controller::start(&c, meta, None, false).unwrap();
    c.send_message("hello".into(), None, None).unwrap();
    assert!(idle_after(&c).await, "the turn ended");
    crate::backend::context_reading::begin_acp_compaction(&block);
    c.send_message("/compact".into(), None, None).unwrap();
    let mut note = String::new();
    for _ in 0..50 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        note = crate::backend::reactive::held_notes::attach(&block, "next").0;
        if note != "next" {
            break;
        }
    }
    assert!(note.contains("did not run") && note.contains("compaction_unavailable"), "{note}");
    assert!(!crate::backend::context_reading::get(&block).is_some_and(|r| r.compacting));
    Controller::stop(&c, true, STATUS_DONE).unwrap();
    crate::backend::context_reading::forget(&block);
}

/// `Agents fresh` on a Muse pane: between turns the session id is forgotten and the process closed, so the launch that
/// follows opens a new session; it is refused while a turn runs.
#[test]
fn a_fresh_start_forgets_the_session_and_closes_the_process_between_turns() {
    let c = controller();
    let (tx, _rx) = mpsc::channel::<String>(8);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.session = opened(None);
        inner.stdin_tx = Some(tx.clone());
        send(&mut inner.session, "work");
    }
    assert_eq!(c.start_fresh_session(), Err("a turn is running"));
    assert!(c.is_running(), "a refused start stops nothing");
    {
        let mut inner = c.inner.lock().unwrap();
        inner.session = opened(None);
    }
    assert_eq!(c.start_fresh_session(), Ok(Some("s1".to_string())));
    let inner = c.inner.lock().unwrap();
    assert_eq!(inner.session.session_id(), None, "the old session is forgotten");
    assert_eq!(inner.retired_sessions, vec!["s1".to_string()], "a launch built from the old pane meta must not resume it");
    assert!(inner.stdin_tx.is_none(), "a message now finds the agent not running and starts it");
}

/// A session past the handshake that was given `model` (the controller sets it after `begin`): `(session, the first request)`.
fn given_model(model: &str, resume: Option<&str>) -> (MspSession, Value) {
    let mut s = MspSession::new();
    let init = s.begin("C:/agents/m".into(), Map::new(), resume.map(str::to_string));
    s.chosen_model = Some(model.to_string());
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
    (s, parse(&fx.send[1]))
}

#[test]
fn a_new_session_starts_on_the_model_the_agent_was_given() {
    let (_, start) = given_model("muse-spark-1.3", None);
    assert_eq!(start["method"], "session/start");
    assert_eq!(start["params"]["modelId"], "muse-spark-1.3");
    let mut plain = MspSession::new();
    let init = plain.begin("C:/a".into(), Map::new(), None);
    let fx = plain.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
    assert!(parse(&fx.send[1])["params"].get("modelId").is_none(), "no model given: the host's own default");
}

#[test]
fn a_resumed_session_is_moved_to_the_model_once_it_is_open() {
    let (mut s, resume) = given_model("muse-spark-1.3", Some("old"));
    assert_eq!(resume["method"], "session/resume");
    assert!(resume["params"].get("modelId").is_none(), "a resume takes no model");
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": resume["id"], "result": {"session": {"sessionId": "old"}}}));
    assert_eq!(methods(&fx), ["session/setModel", "model/list"]);
    let set = parse(&fx.send[0]);
    assert_eq!(set["params"]["sessionId"], "old");
    assert_eq!(set["params"]["model"]["modelId"], "muse-spark-1.3");
    let refused = s.on_message(&json!({"jsonrpc": "2.0", "id": set["id"], "error": {"code": -32020, "message": "no such model"}}));
    assert!(refused.hide, "a refused switch is logged, not shown");
}

#[test]
fn a_waiting_message_on_a_resumed_session_starts_after_the_model_is_set() {
    let mut s = MspSession::new();
    let init = s.begin("C:/a".into(), Map::new(), Some("old".into()));
    s.chosen_model = Some("muse-spark-1.3".to_string());
    s.prompt("hi", None).unwrap();
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
    let resume = parse(&fx.send[1]);
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": resume["id"], "result": {"session": {"sessionId": "old"}}}));
    assert_eq!(methods(&fx), ["session/setModel", "turn/start", "model/list"], "the turn runs on the chosen model");
}

#[test]
fn a_refused_sign_in_is_not_retried_as_a_model_refusal() {
    let (mut s, start) = given_model("muse-spark-1.3", None);
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": start["id"], "error": {"code": -32010, "message": "log in", "data": {"kind": "authRequired"}}}));
    assert!(!fx.hide, "shown as the refusal it is");
    assert!(fx.send.is_empty());
    assert!(!fx.append.iter().any(|l| l.contains("did not open the session on the model")), "{:?}", fx.append);
}

#[test]
fn a_model_the_host_refuses_is_dropped_and_the_session_opens_on_its_default() {
    let (mut s, start) = given_model("muse-nope-9", None);
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": start["id"], "error": {"code": -32030, "message": "unknown model", "data": {"kind": "commandRejected"}}}));
    assert!(fx.hide, "recovered: not shown");
    assert!(fx.append.iter().any(|l| l.contains("did not open the session on the model muse-nope-9")), "{:?}", fx.append);
    assert_eq!(methods(&fx), ["session/start"]);
    assert!(parse(&fx.send[0])["params"].get("modelId").is_none());
}

#[test]
fn a_newer_model_given_while_a_start_is_refused_is_kept_for_the_retry_and_the_refused_one_is_named() {
    let (mut s, start) = given_model("muse-nope-9", None);
    assert_eq!(s.switch_model("muse-spark-1.3"), None, "no session is open yet: the next start asks for it");
    let refused = json!({"jsonrpc": "2.0", "id": start["id"], "error": {"code": -32030, "message": "unknown model", "data": {"kind": "commandRejected"}}});
    let fx = s.on_message(&refused);
    assert!(fx.hide, "recovered: not shown");
    assert!(fx.append.iter().any(|l| l.contains("did not open the session on the model muse-nope-9")), "the refused model is named: {:?}", fx.append);
    assert!(fx.append.iter().any(|l| l.contains("asks again on the model muse-spark-1.3")), "the notice names the model the retry asks for: {:?}", fx.append);
    assert!(!fx.append.iter().any(|l| l.contains("runs the model Muse chooses")), "no default fallback is claimed when the choice is honored: {:?}", fx.append);
    assert_eq!(methods(&fx), ["session/start"]);
    let retry = parse(&fx.send[0]);
    assert_eq!(retry["params"]["modelId"], "muse-spark-1.3", "the retry asks for the newer model, not the host's default");
    assert_eq!(s.chosen_model.as_deref(), Some("muse-spark-1.3"));

    // Refusing the newer model too drops it: the next retry is the host's default, naming it.
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": retry["id"], "error": {"code": -32030, "message": "unknown model", "data": {"kind": "commandRejected"}}}));
    assert!(fx.append.iter().any(|l| l.contains("did not open the session on the model muse-spark-1.3")), "{:?}", fx.append);
    assert!(fx.append.iter().any(|l| l.contains("runs the model Muse chooses")), "with no choice left the default fallback is claimed: {:?}", fx.append);
    assert!(parse(&fx.send[0])["params"].get("modelId").is_none(), "both models refused: the host's default");
}

#[test]
fn the_models_the_plan_lists_are_read_from_model_list() {
    let mut s = MspSession::new();
    let init = s.begin("C:/a".into(), Map::new(), None);
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
    let start = id_of(&fx.send[1]);
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": start, "result": {"session": {"sessionId": "s1"}}}));
    let list = parse(&fx.send[0]);
    assert_eq!(list["method"], "model/list");
    assert_eq!(list["params"]["sessionId"], "s1");
    let answer = json!({"jsonrpc": "2.0", "id": list["id"], "result": {"providerId": "meta", "profileId": null, "source": "live", "models": [
        {"modelId": "muse-spark-1.3", "displayLabel": "Muse Spark 1.3", "isActive": true, "isDefault": false},
        {"modelId": "muse-wonder-1.0", "displayLabel": "", "isActive": false, "isDefault": true},
        {"displayLabel": "no id"}]}});
    let fx = s.on_message(&answer);
    assert!(fx.hide);
    let models = fx.models.expect("the list");
    let ids: Vec<(&str, &str, bool, bool)> = models.iter().map(|m| (m.id.as_str(), m.label.as_str(), m.active, m.default)).collect();
    assert_eq!(ids, [("muse-spark-1.3", "Muse Spark 1.3", true, false), ("muse-wonder-1.0", "muse-wonder-1.0", false, true)]);
}

#[test]
fn only_a_muse_catalog_id_is_sent_as_the_model() {
    use super::super::msp_protocol::is_muse_model_id;
    assert!(is_muse_model_id("muse-spark-1.3"));
    assert!(is_muse_model_id("muse-wonder-1.0"));
    for not in ["sonnet", "opus", "claude-fable-5-2", "", "muse-", "Muse-Spark-1.3", "muse spark", "muse-spark-1.3 --x"] {
        assert!(!is_muse_model_id(not), "{not}");
    }
}

#[test]
fn the_model_comes_from_the_pane_pick_then_the_runtime_and_skips_a_claude_alias() {
    let meta = |v: Value| -> crate::backend::obj::MetaMapType { v.as_object().unwrap().clone().into_iter().collect() };
    let both = meta(json!({"agent:harness-choice": {"model": "muse-spark-1.3"}, "agent:runtime": {"model": "muse-wonder-1.0"}}));
    assert_eq!(chosen_model(&both).as_deref(), Some("muse-spark-1.3"));
    let runtime = meta(json!({"agent:runtime": {"model": "muse-wonder-1.0"}}));
    assert_eq!(chosen_model(&runtime).as_deref(), Some("muse-wonder-1.0"));
    let alias = meta(json!({"agent:runtime": {"model": "sonnet"}}));
    assert_eq!(chosen_model(&alias), None, "a Claude alias is not a Muse model");
    let alias_over = meta(json!({"agent:harness-choice": {"model": "sonnet"}, "agent:runtime": {"model": "muse-spark-1.3"}}));
    assert_eq!(chosen_model(&alias_over).as_deref(), Some("muse-spark-1.3"));
    assert_eq!(chosen_model(&meta(json!({}))), None);
}

#[test]
fn a_model_given_while_the_agent_runs_moves_the_open_session_and_the_next_start() {
    let mut s = opened(None);
    let line = s.switch_model("muse-spark-1.3").expect("a session is open");
    let set = parse(&line);
    assert_eq!(set["method"], "session/setModel");
    assert_eq!(set["params"]["sessionId"], "s1");
    assert_eq!(set["params"]["model"]["modelId"], "muse-spark-1.3");
    assert_eq!(s.chosen_model.as_deref(), Some("muse-spark-1.3"));
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": set["id"], "error": {"code": -32020, "message": "no such model"}}));
    assert!(fx.hide, "a refused switch is logged, not shown");
    let mut idle = MspSession::new();
    assert_eq!(idle.switch_model("muse-spark-1.3"), None, "no session yet: the next start asks for it");
    assert_eq!(idle.chosen_model.as_deref(), Some("muse-spark-1.3"));
}

#[test]
fn a_model_given_while_the_session_is_starting_is_set_once_it_opens() {
    let mut s = MspSession::new();
    let init = s.begin("C:/a".into(), Map::new(), None);
    s.chosen_model = Some("muse-wonder-1.0".to_string());
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
    let start = parse(&fx.send[1]);
    assert_eq!(start["params"]["modelId"], "muse-wonder-1.0");
    assert_eq!(s.switch_model("muse-spark-1.3"), None, "no session is open yet");
    s.prompt("hi", None).unwrap();
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": start["id"], "result": {"session": {"sessionId": "s1"}}}));
    assert_eq!(methods(&fx), ["session/setModel", "turn/start", "model/list"]);
    assert_eq!(parse(&fx.send[0])["params"]["model"]["modelId"], "muse-spark-1.3");
}

#[test]
fn a_session_started_on_the_model_asked_for_is_not_set_again() {
    let (mut s, start) = given_model("muse-spark-1.3", None);
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": start["id"], "result": {"session": {"sessionId": "s1"}}}));
    assert_eq!(methods(&fx), ["model/list"]);
}

/// The person's command never waits unmarked where another agent's message is joined to it.
#[test]
fn a_persons_command_waiting_with_another_agents_message_keeps_its_mark() {
    use crate::backend::blockcontroller::{deliver_agent_message_from, delete_controller, register_controller};
    use crate::backend::message_origin::MessageOrigin;
    let block = format!("msp-cmd-{}", uuid::Uuid::new_v4());
    let c = Arc::new(MspController::new(block.clone(), None, None, None, None));
    let (tx, _rx) = mpsc::channel::<String>(8);
    let init = {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session.begin("C:/agents/m".into(), agentmux_mcp(), None)
    };
    register_controller(&block, c.clone());
    deliver_agent_message_from(&block, "/review", None, MessageOrigin::user(), &[], None).unwrap();
    deliver_agent_message_from(&block, "[JEKT:FROM=agent1 TO=me]\nhello", None, MessageOrigin::from_sender("agent1"), &[], None).unwrap();
    let turn = {
        let mut inner = c.inner.lock().unwrap();
        let fx = inner.session.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
        let start = id_of(&fx.send[1]);
        let fx = inner.session.on_message(&json!({"jsonrpc": "2.0", "id": start, "result": {"session": {"sessionId": "s1"}, "viewCursor": ""}}));
        fx.send.iter().map(|l| parse(l)).find(|m| m["method"] == "turn/start").expect("what waited is sent")
    };
    let text = turn["params"]["input"][0]["text"].as_str().unwrap().to_string();
    assert!(text.starts_with("[USER:FROM=user TS=") && text.contains("/review") && text.ends_with("hello"), "{text}");
    let _ = delete_controller(&block);
}

#[test]
fn a_failed_turn_is_marked_before_its_end_is_published() {
    let controller = MspController::new("msp-failed".to_string(), None, None, None, None);
    let outlet = controller.outlet();
    let marked = crate::backend::turn_failed::marks_at_end(&controller.health_monitor, &controller.block_id);
    let mut s = opened(None);
    let (id, _) = send(&mut s, "say hello");
    let started = ack(&mut s, id, "t1", "started");
    let ended = s.on_message(&json!({"jsonrpc": "2.0", "method": "turn/completed", "params": {"sessionId": "s1", "turnId": "t1", "terminal": "failed"}}));
    let inner = controller.inner.lock().unwrap();
    outlet.turn_of(&inner, &Effects { turn_active: Some(true), ..started });
    outlet.turn_of(&inner, &ended);
    assert_eq!(*marked.lock().unwrap(), [true]);
}

/// Muse's own record of a user message, as it writes it.
fn echo(text: &str) -> String {
    json!({"jsonrpc": "2.0", "method": "item/completed", "params": {"sessionId": "s1", "item": {"itemId": "u1", "kind": "userMessage", "status": "completed", "text": text}}}).to_string()
}

#[tokio::test]
async fn muses_record_of_a_delivered_message_says_who_sent_it() {
    use crate::backend::message_origin::MessageOrigin;
    use crate::backend::transcript::origin_sig::vet_lines;
    let block = "blk-msp-origin";
    let fs = Arc::new(FileStore::open_in_memory().unwrap());
    let c = MspController::new(block.into(), Some(Arc::new(mps::Broker::new())), None, None, Some(fs.clone()));
    let (tx, mut stdin) = mpsc::channel(8);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session = opened(None);
    }
    let note = "[AgentMux] the gate is on".to_string();
    let person = MessageOrigin::user();
    let sent = [
        (person.as_model_text("say hello").into_owned(), RecordOrigin::new(person)),
        ("[JEKT:FROM=agent1]\nhi".to_string(), RecordOrigin::new(MessageOrigin::from_sender("agent1"))),
        (format!("go on\n\n{note}"), RecordOrigin { origin: MessageOrigin::system(), notes: vec![note.clone()], resend: false, unshown: false }),
    ];
    for (text, record) in &sent {
        c.send_message(text.clone(), None, Some(record)).unwrap();
        assert_eq!(parse(&stdin.try_recv().unwrap())["params"]["input"][0]["text"], text.as_str());
        c.outlet().write(&echo(text));
    }
    // The same words again, which nobody delivered.
    c.outlet().write(&echo("say hello"));

    let stored = fs.read_file(block, "output").unwrap().unwrap();
    let mut lines: Vec<String> = String::from_utf8(stored).unwrap().lines().map(str::to_string).collect();
    // A signed line made to show other words than it was signed over.
    let mut changed = parse(&lines[0]);
    changed["params"]["item"]["displayText"] = json!("something else");
    lines.push(changed.to_string());
    vet_lines(block, &mut lines);
    let read: Vec<Value> = lines.iter().map(|l| parse(l)).collect();

    assert_eq!(read.len(), 5);
    for (i, kind) in ["user", "agent", "system"].into_iter().enumerate() {
        assert_eq!(read[i]["amx"]["verified"], true, "{}", read[i]);
        assert_eq!(read[i]["amx"]["origin"]["kind"], kind);
    }
    assert_eq!(read[0]["params"]["item"]["text"], "say hello", "the person's words are stored as typed");
    assert!(read[0].get("message").is_none(), "{}", read[0]);
    assert_eq!(read[1]["amx"]["origin"]["from"], "agent1");
    assert_eq!(read[2]["amx"]["notes"], json!([note]));
    assert!(read[3].get("amx").is_none(), "{}", read[3]);
    assert!(read[4].get("amx").is_none(), "{}", read[4]);
}

#[tokio::test]
async fn a_message_that_could_not_be_written_takes_back_its_own_entry_only() {
    use crate::backend::message_origin::MessageOrigin;
    let block = "blk-msp-unsent";
    let fs = Arc::new(FileStore::open_in_memory().unwrap());
    let c = MspController::new(block.into(), Some(Arc::new(mps::Broker::new())), None, None, Some(fs.clone()));
    let (tx, mut stdin) = mpsc::channel(1);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session = opened(None);
    }
    c.send_message("same words".into(), None, Some(&RecordOrigin::new(MessageOrigin::from_sender("agent1")))).unwrap();
    // The channel is full: the person's copy of the same words is not written.
    c.send_message("same words".into(), None, Some(&RecordOrigin::new(MessageOrigin::user()))).unwrap_err();
    stdin.try_recv().unwrap();
    c.outlet().write(&echo("same words"));
    let stored = fs.read_file(block, "output").unwrap().unwrap();
    assert_eq!(parse(String::from_utf8(stored).unwrap().trim())["amx"]["origin"]["from"], "agent1");
}

#[tokio::test]
async fn words_waiting_for_a_processs_echo_go_when_that_process_ends() {
    use crate::backend::message_origin::MessageOrigin;
    let block = "blk-msp-ended";
    let fs = Arc::new(FileStore::open_in_memory().unwrap());
    let c = MspController::new(block.into(), Some(Arc::new(mps::Broker::new())), None, None, Some(fs.clone()));
    let (tx, _stdin) = mpsc::channel(8);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session = opened(None);
        inner.generation = 2;
    }
    let person = RecordOrigin::new(MessageOrigin::user());
    c.send_message("one".into(), None, Some(&person)).unwrap();
    c.send_message("two".into(), None, Some(&person)).unwrap();
    // An older process's output closing late leaves the running one's words.
    c.outlet().stdout_closed(1);
    c.outlet().write(&echo("one"));
    c.outlet().stdout_closed(2);
    c.outlet().write(&echo("two"));
    let stored = fs.read_file(block, "output").unwrap().unwrap();
    let lines: Vec<Value> = String::from_utf8(stored).unwrap().lines().map(parse).collect();
    assert_eq!(lines[0]["amx"]["origin"]["kind"], "user", "{}", lines[0]);
    assert!(lines[1].get("amx").is_none(), "{}", lines[1]);
}

#[tokio::test]
async fn the_words_of_a_refused_turn_stop_waiting() {
    use crate::backend::message_origin::MessageOrigin;
    let block = "blk-msp-refused";
    let fs = Arc::new(FileStore::open_in_memory().unwrap());
    let c = MspController::new(block.into(), Some(Arc::new(mps::Broker::new())), None, None, Some(fs.clone()));
    let (tx, mut stdin) = mpsc::channel(8);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session = opened(None);
    }
    c.send_message("go on".into(), None, Some(&RecordOrigin::new(MessageOrigin::user()))).unwrap();
    let request = id_of(&stdin.try_recv().unwrap());
    {
        let mut inner = c.inner.lock().unwrap();
        let fx = inner.session.on_message(&json!({"jsonrpc": "2.0", "id": request, "error": {"code": -32000, "message": "no"}}));
        write_to_host(block, &mut inner, &fx);
    }
    // The same words from another source later are that source's, not the person's.
    c.send_message("go on".into(), None, Some(&RecordOrigin::new(MessageOrigin::from_sender("agent1")))).unwrap();
    c.outlet().write(&echo("go on"));
    let stored = fs.read_file(block, "output").unwrap().unwrap();
    assert_eq!(parse(String::from_utf8(stored).unwrap().trim())["amx"]["origin"]["from"], "agent1");
}

#[test]
fn messages_that_waited_together_have_a_source_only_when_it_is_the_same_one() {
    use crate::backend::message_origin::MessageOrigin;
    let person = RecordOrigin::new(MessageOrigin::user());
    for (second, kept) in [(person.clone(), true), (RecordOrigin::new(MessageOrigin::from_sender("agent1")), false)] {
        let mut s = MspSession::new();
        let init = s.begin("C:/a".into(), Map::new(), None);
        s.prompt("one", Some(&person)).unwrap();
        s.prompt("two", Some(&second)).unwrap();
        let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
        let start = id_of(&fx.send[1]);
        let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": start, "result": {"session": {"sessionId": "s1"}}}));
        let noted = fx.expect.as_ref().map(|w| (w.text.clone(), w.source.clone()));
        assert_eq!(noted, kept.then(|| ("one\n\ntwo".to_string(), person.clone())));
    }
}

/// What waits for a note runs when Muse is written the words: at once with a session open, else when it opens.
#[tokio::test]
async fn a_note_counts_as_delivered_only_once_muse_has_the_words() {
    use crate::backend::message_origin::MessageOrigin;
    use crate::backend::reactive::held_notes;
    use std::sync::atomic::{AtomicBool, Ordering};
    for waits in [false, true] {
        let block = if waits { "blk-msp-note-waits" } else { "blk-msp-note-now" };
        let c = MspController::new(block.into(), Some(Arc::new(mps::Broker::new())), None, None, None);
        let (tx, _stdin) = mpsc::channel(8);
        let mut session = if waits { MspSession::new() } else { opened(None) };
        let init = waits.then(|| session.begin("C:/a".into(), Map::new(), None));
        {
            let mut inner = c.inner.lock().unwrap();
            inner.stdin_tx = Some(tx);
            inner.session = session;
        }
        held_notes::hold(block, "note", "[AgentMux] a bulletin");
        let seen = Arc::new(AtomicBool::new(false));
        let flag = seen.clone();
        held_notes::when_delivered(block, "note", "[AgentMux] a bulletin", move || flag.store(true, Ordering::SeqCst));
        let (message, attached) = held_notes::attach(block, "news");
        let record = RecordOrigin { origin: MessageOrigin::user(), notes: attached.note_texts(), resend: false, unshown: false };
        c.send_message(message, None, Some(&record)).unwrap();
        attached.queued();
        if let Some(init) = init {
            assert!(!seen.load(Ordering::SeqCst), "nothing has been written yet");
            let mut inner = c.inner.lock().unwrap();
            let fx = inner.session.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
            let start = id_of(&fx.send[1]);
            let fx = inner.session.on_message(&json!({"jsonrpc": "2.0", "id": start, "result": {"session": {"sessionId": "s1"}}}));
            write_to_host(block, &mut inner, &fx);
        }
        assert!(seen.load(Ordering::SeqCst), "waits={waits}: written");
    }
}

/// A message waiting for the session says it is written only when its turn's line goes to the host.
#[test]
fn a_waiting_message_says_written_only_when_its_turn_is_sent() {
    use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
    use crate::backend::reactive::queued_copy::{QueuedCopy, QueuedEnd};
    let (copy, ticket) = QueuedCopy::new();
    let mut origin = MessageOrigin::system();
    origin.copy = copy;
    let c = controller();
    let (tx, _rx) = tokio::sync::mpsc::channel::<String>(8);
    let mut inner = c.inner.lock().unwrap();
    inner.stdin_tx = Some(tx);
    let init = inner.session.begin("C:/a".into(), Map::new(), None);
    inner.session.prompt("held", Some(&RecordOrigin::new(origin))).unwrap();
    inner.session.prompt("live", None).unwrap();
    assert!(ticket.is_queued());
    let fx = inner.session.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
    write_to_host("msp-test-block", &mut inner, &fx);
    assert_eq!(ticket.end(), None, "the session is not open yet");
    let start = id_of(&fx.send[1]);
    let fx = inner.session.on_message(&json!({"jsonrpc": "2.0", "id": start, "result": {"session": {"sessionId": "s1"}}}));
    write_to_host("msp-test-block", &mut inner, &fx);
    assert_eq!(ticket.end(), Some(QueuedEnd::Written));
}

/// A stop keeps a waiting message that has a disk copy for the next process; a process that dies by itself counts a try.
#[test]
fn a_waiting_message_with_a_disk_copy_is_kept_by_a_stop_and_a_crash_counts_a_try() {
    use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
    use crate::backend::reactive::queued_copy::{QueuedCopy, QueuedEnd};
    for stopped in [true, false] {
        let (copy, ticket) = QueuedCopy::new();
        let mut origin = MessageOrigin::system();
        origin.copy = copy;
        let mut s = MspSession::new();
        s.begin("C:/a".into(), Map::new(), None);
        s.prompt("from an agent", Some(&RecordOrigin::new(origin))).unwrap();
        s.prompt("typed", None).unwrap();
        s.process_ended(stopped);
        assert!(!s.turn_active(), "nothing waits on a process that is gone");
        assert_eq!(ticket.end(), (!stopped).then_some(QueuedEnd::TryFailed));
        let init = s.begin("C:/a".into(), Map::new(), None);
        assert_eq!(s.turn_active(), stopped, "the next process takes what the stop kept");
        let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
        let start = id_of(&fx.send[1]);
        let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": start, "result": {"session": {"sessionId": "s1"}}}));
        let sent = fx.send.iter().any(|line| line.contains("from an agent") && !line.contains("typed"));
        assert_eq!(sent, stopped);
    }
}

/// A message that had a copy kept, sent straight to a session that is open and idle, says it is written.
#[tokio::test]
async fn a_message_sent_straight_to_an_open_session_says_written() {
    use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
    use crate::backend::reactive::queued_copy::{QueuedCopy, QueuedEnd};
    let (copy, ticket) = QueuedCopy::new();
    let mut origin = MessageOrigin::system();
    origin.copy = copy;
    let c = controller();
    let (tx, _rx) = tokio::sync::mpsc::channel::<String>(8);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        let init = inner.session.begin("C:/a".into(), Map::new(), None);
        let fx = inner.session.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
        write_to_host("msp-test-block", &mut inner, &fx);
        let start = id_of(&fx.send[1]);
        let fx = inner.session.on_message(&json!({"jsonrpc": "2.0", "id": start, "result": {"session": {"sessionId": "s1"}}}));
        write_to_host("msp-test-block", &mut inner, &fx);
    }
    c.send_message("now".into(), None, Some(&RecordOrigin::new(origin))).unwrap();
    assert_eq!(ticket.end(), Some(QueuedEnd::Written));
}

/// Two messages that waited for the session, of which one carries a note: they go as one turn with no single source, and
/// the note has gone all the same.
#[tokio::test]
async fn a_note_in_one_of_two_waiting_messages_counts_as_delivered_when_muse_has_them() {
    use crate::backend::message_origin::MessageOrigin;
    use crate::backend::reactive::held_notes;
    use std::sync::atomic::{AtomicBool, Ordering};
    let block = "blk-msp-note-two";
    let c = MspController::new(block.into(), Some(Arc::new(mps::Broker::new())), None, None, None);
    let (tx, _stdin) = mpsc::channel(8);
    let mut session = MspSession::new();
    let init = session.begin("C:/a".into(), Map::new(), None);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session = session;
    }
    held_notes::hold(block, "note", "[AgentMux] a bulletin");
    let seen = Arc::new(AtomicBool::new(false));
    let flag = seen.clone();
    held_notes::when_delivered(block, "note", "[AgentMux] a bulletin", move || flag.store(true, Ordering::SeqCst));
    let (message, attached) = held_notes::attach(block, "first");
    let record = RecordOrigin { origin: MessageOrigin::user(), notes: attached.note_texts(), resend: false, unshown: false };
    c.send_message(message, None, Some(&record)).unwrap();
    attached.queued();
    c.send_message("second".into(), None, Some(&RecordOrigin::new(MessageOrigin::user()))).unwrap();
    {
        let mut inner = c.inner.lock().unwrap();
        let fx = inner.session.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
        let start = id_of(&fx.send[1]);
        let fx = inner.session.on_message(&json!({"jsonrpc": "2.0", "id": start, "result": {"session": {"sessionId": "s1"}}}));
        write_to_host(block, &mut inner, &fx);
    }
    assert!(seen.load(Ordering::SeqCst), "written");
}

/// What a stop keeps is still dropped when its sender's person is removed, so the next process is not given it.
#[test]
fn a_removed_persons_message_kept_by_a_stop_is_not_given_to_the_next_process() {
    use crate::backend::message_origin::{MessageOrigin, OriginPerson, OriginRelation, RecordOrigin};
    use crate::backend::reactive::queued_copy::{QueuedCopy, QueuedEnd};
    let (copy, ticket) = QueuedCopy::new();
    let mut origin = MessageOrigin::from_sender("their-agent");
    origin.person = Some(OriginPerson { id: "loc:pat".into(), name: "Pat".into(), relation: OriginRelation::Other });
    origin.copy = copy;
    let c = controller();
    {
        let mut inner = c.inner.lock().unwrap();
        inner.session.begin("C:/a".into(), Map::new(), None);
        inner.session.prompt("theirs", Some(&RecordOrigin::new(origin))).unwrap();
        inner.session.process_ended(true);
    }
    assert_eq!(c.drop_queued_from(&["loc:pat".to_string()]), 1);
    assert_eq!(ticket.end(), Some(QueuedEnd::Discarded));
    let mut inner = c.inner.lock().unwrap();
    inner.session.begin("C:/a".into(), Map::new(), None);
    assert!(!inner.session.turn_active(), "nothing left for the next process");
}

#[test]
fn a_session_that_opens_with_everything_waiting_over_is_not_working() {
    use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
    use crate::backend::reactive::queued_copy::QueuedCopy;
    let (copy, ticket) = QueuedCopy::new();
    let mut origin = MessageOrigin::system();
    origin.copy = copy;
    let mut s = MspSession::new();
    let init = s.begin("C:/a".into(), Map::new(), None);
    s.prompt("from an agent", Some(&RecordOrigin::new(origin))).unwrap();
    ticket.stop();
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
    let start = id_of(&fx.send[1]);
    let fx = s.on_message(&json!({"jsonrpc": "2.0", "id": start, "result": {"session": {"sessionId": "s1"}}}));
    assert_eq!(methods(&fx), ["model/list"]);
    assert_eq!(fx.turn_active, Some(false), "the waiting message had set the turn running");
}

/// A stop as the session opens closes stdin before the waiting message can be written: it waits with the rest, and the
/// stopped process leaves it for the next one instead of counting a try.
#[test]
fn a_message_taken_for_a_session_that_is_stopped_waits_again() {
    use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
    use crate::backend::reactive::queued_copy::QueuedCopy;
    let (copy, ticket) = QueuedCopy::new();
    let mut origin = MessageOrigin::system();
    origin.copy = copy;
    let c = controller();
    let mut inner = c.inner.lock().unwrap();
    let init = inner.session.begin("C:/a".into(), Map::new(), None);
    inner.session.prompt("from an agent", Some(&RecordOrigin::new(origin))).unwrap();
    let fx = inner.session.on_message(&json!({"jsonrpc": "2.0", "id": id_of(&init), "result": init_result()}));
    let start = id_of(&fx.send[1]);
    let fx = inner.session.on_message(&json!({"jsonrpc": "2.0", "id": start, "result": {"session": {"sessionId": "s1"}}}));
    write_to_host("msp-test-block", &mut inner, &fx);
    drop(fx);
    inner.session.process_ended(true);
    assert_eq!(ticket.end(), None);
    assert!(inner.session.held.is_some(), "kept for the next process");
}

// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// main.rs's `tests` module, moved out unchanged (SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md §4.2).

use super::*;

#[test]
fn quit_self_result_tells_the_agent_what_happened() {
    assert!(quit_self_result(202, &Value::Null).unwrap().starts_with("Quit scheduled"));
    assert!(quit_self_result(200, &Value::Null).unwrap().starts_with("Already quitting"));
    let refused = quit_self_result(403, &serde_json::json!({ "refused": "not_user_turn" })).unwrap_err().to_string();
    assert!(refused.contains("not_user_turn") && refused.contains("/quit"), "{refused}");
    assert!(quit_self_result(401, &Value::Null).is_err());
}

#[test]
fn quit_self_outcome_says_whether_the_user_kept_it() {
    assert!(quit_self_outcome("kept_by_user", &Value::Null).unwrap().contains("keep you running"));
    assert!(quit_self_outcome("proceeding", &Value::Null).unwrap().contains("goodbye"));
    assert!(quit_self_outcome("shut_down", &Value::Null).unwrap().contains("goodbye"));
    assert!(quit_self_outcome("superseded", &Value::Null).is_ok());
    let failed = quit_self_outcome("failed", &serde_json::json!({ "error": "boom" })).unwrap_err().to_string();
    assert!(failed.contains("boom"), "{failed}");
}

#[test]
fn close_pane_outcome_says_what_the_user_decided() {
    let s = |st: &str| serde_json::json!({ "status": st });
    assert!(close_pane_outcome("b", &s("shut_down")).unwrap().starts_with("Closed"));
    assert!(close_pane_outcome("b", &s("kept_by_user")).unwrap().starts_with("Not closed"));
    assert!(close_pane_outcome("b", &s("superseded")).is_ok());
    // Browser close schedules a pane close like ClosePane: its answer is the close's, not a joined agent shutdown.
    let via_browser = serde_json::json!({ "status": "shut_down", "via": "Browser close", "by": "Agent2" });
    let text = close_pane_outcome("b", &via_browser).unwrap();
    assert!(text.starts_with("Closed") && !text.contains("may still be open"), "{text}");
    assert!(close_pane_outcome("b", &serde_json::json!({ "status": "failed", "error": "boom" })).unwrap_err().to_string().contains("boom"));
    assert!(close_pane_outcome("b", &Value::Null).is_err());
    let joined = serde_json::json!({ "status": "shut_down", "via": "FleetBulkStop", "by": "Korp" });
    let text = close_pane_outcome("b", &joined).unwrap();
    assert!(text.contains("Korp's Stop agents") && text.contains("may still be open"), "{text}");
    let gone = serde_json::json!({ "status": "superseded", "via": "FleetBulkStop", "by": "Korp" });
    let text = close_pane_outcome("b", &gone).unwrap();
    assert!(text.contains("already closed") && !text.contains("again to close it"), "{text}");
}

#[test]
fn a_tab_close_names_the_tab_and_says_whether_its_pane_went_with_it() {
    let done = serde_json::json!({ "status": "shut_down" });
    let last = close_pane_outcome_for("b", &done, Some(true)).unwrap();
    assert!(last.starts_with("Closed tab \"b\"") && last.contains("last tab") && last.contains("pane closes with it"), "{last}");
    let kept = close_pane_outcome_for("b", &done, Some(false)).unwrap();
    assert!(kept.contains("The pane stays"), "{kept}");
    assert!(!close_pane_outcome_for("b", &done, None).unwrap().contains("pane"), "no claim about the pane without srv's word");
    let pending = serde_json::json!({ "request_id": "r1", "by": "me", "via": "Browser close", "deadline_ms": 110_000, "tab": "b", "pane_closes": false });
    let said: Value = serde_json::from_str(&close_pane_pending("b", &pending, 100_000)).unwrap();
    assert_eq!((said["tab"].as_str(), said["pane_closes"].as_bool()), (Some("b"), Some(false)));
    assert!(said["note"].as_str().unwrap().contains("The pane stays"), "{said}");
}

#[test]
fn stop_agents_notes_say_what_no_longer_applies_and_which_target_kept_its_pane() {
    let pending = vec![
        serde_json::json!({ "block_id": "a", "request_id": "r1", "effect": "close_tab" }),
        serde_json::json!({ "block_id": "b", "request_id": "r2", "effect": "stop" }),
    ];
    let mut out = serde_json::json!({ "succeeded": ["a", "b"] });
    add_stop_notes(&mut out, Some("signal and staged no longer apply".into()), &pending);
    let note = out["note"].as_str().unwrap();
    assert!(note.starts_with("signal and staged no longer apply; b run on an older AgentMux"), "{note}");
    assert!(note.ends_with("the user has to close it"), "no tool can close that pane, so it doesn't send the agent to one: {note}");
    assert!(!note.contains("Stop pane"), "{note}");
    assert!(!note.contains("a run"), "only the target that kept its pane: {note}");
    // Nothing to say, no note.
    let mut quiet = serde_json::json!({ "succeeded": ["a"] });
    add_stop_notes(&mut quiet, None, &pending[..1]);
    assert!(quiet.get("note").is_none());
}

/// Several agents are one window: the request's status is for all of them, so each target takes its own
/// answer from the per-agent `outcomes`; a request for one agent has none and answers as itself.
#[test]
fn a_batch_answers_each_target_from_its_own_outcome() {
    let settled = serde_json::json!({
        "status": "shut_down",
        "outcomes": [
            { "block_id": "a", "name": "A", "outcome": "shut_down" },
            { "block_id": "b", "name": "B", "outcome": "kept_by_user" },
            { "block_id": "c", "name": "C", "outcome": "failed", "error": "boom" },
        ],
    });
    let status = |block: &str| own_outcome(settled.clone(), block)["status"].as_str().unwrap().to_string();
    assert_eq!((status("a"), status("b"), status("c")), ("shut_down".into(), "kept_by_user".into(), "failed".into()));
    assert_eq!(own_outcome(settled.clone(), "c")["error"], "boom");
    let single = serde_json::json!({ "status": "kept_by_user" });
    assert_eq!(own_outcome(single.clone(), "a"), single);
}

#[test]
fn stop_says_it_returns_at_once_and_what_it_sends_later() {
    let v: Value = serde_json::from_str(STOP_TOOL).unwrap();
    let text = v["description"].as_str().unwrap();
    assert!(text.contains("returns at once") && text.contains("one [AgentMux] note"), "{text}");
    assert!(!text.contains("at least 30 seconds"), "it no longer blocks: {text}");
}

#[test]
fn a_stop_answers_with_one_window_per_request_and_when_it_closes() {
    let pending = vec![
        serde_json::json!({ "block_id": "a", "request_id": "r1", "effect": "close_tab", "deadline_ms": 130_000 }),
        serde_json::json!({ "block_id": "b", "request_id": "r1", "effect": "close_tab", "deadline_ms": 130_000 }),
        serde_json::json!({ "block_id": "c", "request_id": "r2", "effect": "close_tab" }),
    ];
    let windows = pending_windows(&pending, Some(140_500), 100_000);
    assert_eq!(windows.len(), 2, "a and b share a window: {windows:?}");
    assert_eq!(windows[0], serde_json::json!({ "id": "r1", "targets": ["a", "b"], "closes_at": 130_000, "closes_in_s": 30 }));
    assert_eq!(windows[1]["targets"], serde_json::json!(["c"]));
    assert_eq!(windows[1]["closes_at"], 140_500, "an entry without its own deadline takes the answer's");
    assert_eq!(windows[1]["closes_in_s"], 41, "rounded up");
}

#[test]
fn stop_pane_answers_pending_and_says_who_it_joined() {
    let own = serde_json::json!({ "status": "pending_user_override", "request_id": "r9", "by": "me", "via": "ClosePane", "deadline_ms": 130_000 });
    let said: Value = serde_json::from_str(&close_pane_pending("blk", &own, 100_000)).unwrap();
    assert_eq!(said["status"], "pending");
    assert_eq!(said["pending"][0], serde_json::json!({ "id": "r9", "targets": ["blk"], "closes_at": 130_000, "closes_in_s": 30 }));
    assert!(said["note"].as_str().unwrap().contains("one [AgentMux] note") && !said["note"].as_str().unwrap().contains("joined"), "{said}");
    let theirs = serde_json::json!({ "request_id": "r9", "by": "Korp", "via": "FleetBulkStop", "deadline_ms": 130_000 });
    let said: Value = serde_json::from_str(&close_pane_pending("blk", &theirs, 100_000)).unwrap();
    assert!(said["note"].as_str().unwrap().contains("joined Korp's Stop agents"), "{said}");
}



/// A browser pane's window is 10 s, and the note says what srv set, not a fixed 30.
#[test]
fn stop_pane_says_the_window_srv_set() {
    let browser = serde_json::json!({ "request_id": "r9", "by": "me", "via": "ClosePane", "deadline_ms": 110_000 });
    let said: Value = serde_json::from_str(&close_pane_pending("blk", &browser, 100_000)).unwrap();
    assert_eq!(said["pending"][0]["closes_in_s"], 10);
    assert!(said["note"].as_str().unwrap().contains("the user has 10 s to keep it"), "{said}");
}

/// Stop's `self` keeps QuitSelf's warning and its required quote; that it
/// takes no target is checked in stop_tool's own tests.
#[test]
fn stop_self_warns_and_requires_the_users_quote() {
    let v: Value = serde_json::from_str(STOP_TOOL).unwrap();
    assert!(v["description"].as_str().unwrap().contains("self: ⚠️ MAJOR WARNING — THIS ENDS YOUR OWN SESSION"));
    let props = &v["inputSchema"]["properties"];
    assert!(props["user_instruction"]["description"].as_str().unwrap().starts_with("self: a VERBATIM quote"));
    assert!(props["reason"]["description"].as_str().unwrap().contains("(required)"));
}

/// The text an agent reads back. Pinned because a lost `\` continuation
/// once turned the indentation into runs of spaces (ReAgent P1 on #3763).
#[test]
fn deferred_delivery_text_is_clean_and_names_the_target() {
    let t = deferred_delivery_text("Camper");
    assert!(t.starts_with("QUEUED for Camper — their agent cannot take it yet"), "{t}");
    assert!(t.contains("starting up, restarting or") && t.contains("one turn at a time"), "both reasons are named: {t}");
    assert!(!t.contains("injected") && !t.contains("Delivered"), "it says nothing was delivered: {t}");
    assert!(!t.contains("  "), "no runs of spaces: {t:?}");
    assert!(t.ends_with("Don't resend it."), "{t}");
}

/// Every srv answer to `/agentmux/reactive/inject` maps to a reply that keeps
/// its first word and carries the message id
/// (SPEC_JEKT_DELIVERY_STATES_AND_MAILBOX_2026_10_01.md §5.2, Phase 0 item 3).
#[test]
fn send_message_outcome_names_the_state_and_the_id() {
    use serde_json::json;
    let ok = |v: Value| send_message_outcome("Camper", &v).unwrap();
    let err = |v: Value| send_message_outcome("Camper", &v).unwrap_err().to_string();

    let t = ok(json!({ "success": true, "request_id": "1-2-3", "block_id": "b1", "deferred": false }));
    assert!(t.starts_with("Delivered to Camper — "), "{t}");
    assert!(t.ends_with(" id=1-2-3"), "{t}");
    // PTY delivery leaves `deferred` out entirely.
    assert!(ok(json!({ "success": true, "request_id": "1-2-3", "block_id": "b1" })).starts_with("Delivered to Camper"));

    let t = ok(json!({ "success": true, "request_id": "1-2-3", "block_id": "b1", "deferred": true }));
    assert!(t.starts_with(&deferred_delivery_text("Camper")), "{t}");
    assert!(t.ends_with(" id=1-2-3"), "{t}");

    // Relay: no block_id; the id is the relay's own.
    let t = ok(json!({ "success": true, "request_id": "inj-42" }));
    assert!(t.starts_with("QUEUED for Camper via the cloud relay (unconfirmed, expires in 30 min)"), "{t}");
    assert!(t.contains("may already have arrived") && t.contains("do not send it again now") && !t.contains("NOT yet delivered"), "{t}");
    assert!(t.contains("Agents list") && t.ends_with(" id=inj-42"), "{t}");
    assert!(!t.contains("signed in from your account"), "no hint unless the relay says so: {t}");
    // The relay says the target is not one of the sender's agents
    // (a cloud relay change): a likely typo, still queued.
    let t = ok(json!({ "success": true, "request_id": "inj-43", "target_in_account": false }));
    assert!(t.starts_with("QUEUED for Camper via the cloud relay"), "{t}");
    assert!(t.contains("No agent of that name has signed in from your account yet, so check the spelling"), "{t}");
    assert!(t.contains("one of your agents with that name signs in within 30 min"), "not \"only another account\" (Codex P2 on #4249): {t}");
    // The window the relay declared replaces the standing 30 minutes everywhere it is promised.
    let t = ok(json!({ "success": true, "request_id": "inj-48", "delivery_ttl_seconds": 1800 }));
    assert!(t.starts_with("QUEUED for Camper via the cloud relay (unconfirmed, expires in 30 min)"), "{t}");
    let t = ok(json!({ "success": true, "request_id": "inj-49", "delivery_ttl_seconds": 2700 }));
    assert!(t.contains("expires in 45 min") && t.contains("drops it after 45 min"), "{t}");
    let t = ok(json!({ "success": true, "request_id": "inj-50", "delivery_ttl_seconds": 7200, "target_in_account": false }));
    assert!(t.contains("expires in 2 h") && t.contains("drops it after 2 h") && t.contains("signs in within 2 h"), "{t}");
    assert!(t.ends_with(" id=inj-50") && !t.contains("  "), "{t:?}");
    let t = ok(json!({ "success": true, "request_id": "inj-44", "target_in_account": true }));
    assert!(!t.contains("signed in from your account"), "{t}");
    // srv says which agents here the name was closest to: the sender can send it again to the right id.
    let t = ok(json!({ "success": true, "request_id": "inj-46", "did_you_mean": ["agent2"] }));
    assert!(t.contains("Did you mean \"agent2\"? It is an agent on this machine."), "{t}");
    let t = ok(json!({ "success": true, "request_id": "inj-47", "did_you_mean": ["agent2", "agenty"] }));
    assert!(t.contains("Did you mean one of: \"agent2\", \"agenty\"?"), "{t}");
    let t = ok(json!({ "success": true, "request_id": "inj-48", "did_you_mean": [] }));
    assert!(!t.contains("Did you mean"), "{t}");
    // srv says which LAN peers it saw: the sender can tell at once the target is not on any of them.
    let t = ok(json!({ "success": true, "request_id": "inj-45", "lan_peers": ["Atrium/stable (Microsoft Store, no agents)", "chamber/stable"] }));
    assert!(t.contains("Camper is not running on this machine or on any LAN peer"), "{t}");
    assert!(t.contains("LAN peers: Atrium/stable (Microsoft Store, no agents); chamber/stable"), "{t}");
    assert!(t.contains("you get a note that it was never confirmed"), "{t}");
    let t = ok(json!({ "success": true, "request_id": "inj-46", "lan_peers": [] }));
    assert!(t.contains("(no LAN peers found)") && t.ends_with(" id=inj-46") && !t.contains("  "), "{t:?}");
    // An srv that says nothing about peers adds no claim about them.
    let t = ok(json!({ "success": true, "request_id": "inj-47" }));
    assert!(!t.contains("LAN peer"), "{t}");

    let t = ok(json!({ "success": false, "held": true, "request_id": "1-2-3", "error": "agent Camper is not running" }));
    assert!(t.starts_with("HELD for Camper (not_running)"), "{t}");
    assert!(t.contains("24 hours") && t.ends_with(" id=1-2-3"), "{t}");

    // Held while srv starts the stopped agent: the sender is told it is on its way, not to wait for someone.
    let t = ok(json!({ "success": false, "held": true, "starting": true, "request_id": "1-2-3", "error": "agent Camper is not running" }));
    assert!(t.starts_with("HELD for Camper (not_running, starting)"), "{t}");
    assert!(t.contains("starting it now") && t.contains("within a few seconds") && t.contains("Do not resend"), "{t}");
    assert!(t.ends_with(" id=1-2-3"), "{t}");

    // Held while the sender's starts for the minute are used up: told when the start will happen, not that it is under way.
    let t = ok(json!({ "success": false, "held": true, "starts_in_s": 41, "request_id": "1-2-3", "error": "agent Camper is not running" }));
    assert!(t.starts_with("HELD for Camper (not_running, starting in 41s)"), "{t}");
    assert!(t.contains("in about 41 seconds") && t.contains("Do not resend") && !t.contains("starting it now"), "{t}");
    assert!(t.ends_with(" id=1-2-3") && !t.contains("  "), "{t:?}");
    // Held because a limit would refuse the start: the sender is told which, not that it is starting.
    let why = "capacity: memory commit is at 89% (the limit is 85%): about 3.8 GB has to be freed and stopping one idle agent frees about 1 GB, so no agent was stopped";
    let t = ok(json!({ "success": false, "held": true, "start_blocked": why, "request_id": "1-2-3", "error": "agent Camper is not running and was not started" }));
    assert!(t.starts_with("HELD for Camper (not_running, capacity)"), "{t}");
    assert!(t.contains(why) && t.contains("Agents start") && t.contains("Do not resend") && !t.contains("is starting it now"), "{t}");
    assert!(t.ends_with(" id=1-2-3") && !t.contains("  "), "{t:?}");

    // Held because the receiver is not signed in (Phase 0 item 4).
    let t = ok(json!({ "success": false, "held": true, "held_reason": "needs_login", "request_id": "1-2-3",
        "error": "agent Camper is not signed in — held" }));
    assert!(t.starts_with("HELD for Camper (needs_login)"), "{t}");
    assert!(t.contains("needs to sign in again") && t.contains("24 hours") && t.contains("Do not resend"), "{t}");
    assert!(t.contains("signing in") && t.ends_with(" id=1-2-3"), "{t}");
    assert!(!t.contains("  "), "no runs of spaces: {t:?}");

    // Held because the receiver's saved model route can't be used: no sign-in releases that one.
    let route = json!({ "success": false, "held": true, "held_reason": "needs_login", "retry_when": "sign_in", "request_id": "1-2-3",
        "error": "agent Camper's model route can't be used — held for delivery on this AgentMux instance for up to 24 h, delivered once a usable model is picked for it" });
    assert_eq!(crate::tool_helpers::held_for(&route).as_deref(), Some("model_route"));
    let t = ok(route);
    assert!(t.starts_with("HELD for Camper (model_route)"), "{t}");
    assert!(t.contains("model is picked for Camper") && t.contains("24 hours") && t.contains("Do not resend"), "{t}");
    assert!(!t.contains("sign") && !t.contains("  ") && t.ends_with(" id=1-2-3"), "{t:?}");

    // Held because the receiver's account is out of quota (unresponsive
    // agents step 2c), with and without a known reset.
    let t = ok(json!({ "success": false, "held": true, "held_reason": "usage_limit", "request_id": "1-2-3",
        "held_until_ms": 1_792_886_400_000u64, "held_until": "Sun 7:00 PM", "error": "agent Camper's account is out of quota" }));
    assert!(t.starts_with("HELD for Camper (usage_limit, until Sun 7:00 PM)"), "{t}");
    assert!(t.contains("account move or the reset") && t.contains("24 hours") && t.ends_with(" id=1-2-3"), "{t}");
    assert!(!t.contains("  "), "no runs of spaces: {t:?}");
    let t = ok(json!({ "success": false, "held": true, "held_reason": "usage_limit", "request_id": "1-2-3" }));
    assert!(t.starts_with("HELD for Camper (usage_limit) "), "{t}");

    // Held because the receiver's session has been idle: how to wake it is in the answer.
    let t = ok(json!({ "success": false, "held": true, "held_reason": "idle", "request_id": "1-2-3",
        "error": "agent Camper's session has been idle" }));
    assert!(t.starts_with("HELD for Camper (idle)"), "{t}");
    assert!(t.contains("urgent: true") && t.contains("next active") && t.ends_with(" id=1-2-3"), "{t}");
    assert!(!t.contains("  "), "no runs of spaces: {t:?}");
    // Held by quota mode: a running agent, so never "not running"; the mode ending releases it.
    let t = ok(json!({ "success": false, "held": true, "held_reason": "quota", "request_id": "1-2-3",
        "retry_when": "mode_off_or_session_active", "error": "quota mode is tight" }));
    assert!(t.starts_with("HELD for Camper (quota)"), "{t}");
    assert!(t.contains("urgent: true") && t.contains("the mode is off") && t.ends_with(" id=1-2-3"), "{t}");
    assert!(!t.contains("not running") && !t.contains("  "), "{t:?}");
    // Waiting in the receiver's digest: it says until when, and what must not wait there.
    let t = ok(json!({ "success": false, "held": true, "held_reason": "digest", "retry_when": "digest_sent",
        "deliver_by_ms": 1_792_886_400_000u64, "request_id": "1-2-3", "error": "agent Camper takes messages like this in a digest" }));
    assert!(t.starts_with("HELD for Camper (digest)"), "{t}");
    assert!(t.contains("at 00:00 UTC at the latest") && t.contains("urgent: true") && t.contains("changed head"), "{t}");
    assert!(t.ends_with(" id=1-2-3") && !t.contains("  ") && !t.contains("not running"), "{t:?}");
    // Held for an agent of a LAN peer that is down: the cloud relay would have dropped it after 30 minutes.
    let t = ok(json!({ "success": false, "held": true, "held_reason": "peer_offline", "retry_when": "peer_online",
        "held_host": "chamber", "request_id": "1-2-3", "error": "agent Camper is on chamber, which is not answering" }));
    assert!(t.starts_with("HELD for Camper (peer_offline)"), "{t}");
    assert!(t.contains("chamber") && t.contains("24 hours") && t.contains("30 minutes") && t.contains("Do not resend"), "{t}");
    assert!(t.ends_with(" id=1-2-3") && !t.contains("  ") && !t.contains("not running"), "{t:?}");
    let t = ok(json!({ "success": false, "held": true, "held_reason": "peer_offline", "request_id": "1-2-3" }));
    assert!(t.contains("its machine"), "{t}");
    // A send to many files every hold under `held`, whatever the reason; only what srv did not keep is a failure.
    let held = |body: serde_json::Value| crate::tool_helpers::held_for(&body);
    for reason in ["idle", "quota", "needs_login", "usage_limit", "api_offline", "peer_offline"] {
        assert_eq!(held(json!({ "success": false, "held": true, "held_reason": reason })).as_deref(), Some(reason));
    }
    assert_eq!(held(json!({ "success": false, "held": true, "starting": true })).as_deref(), Some("not_running"));
    assert_eq!(held(json!({ "success": false, "error": "agent unavailable: not kept" })), None);

    // Out of quota where it can't be held (a LAN hop): refused, not kept.
    let e = err(json!({ "success": false, "error": "agent unavailable: Camper's account is out of quota until Sun 7:00 PM" }));
    assert!(e.starts_with("Message delivery failed (unavailable): Camper's account is out of quota until Sun 7:00 PM, and"), "{e}");
    assert!(e.contains("NOT kept") && e.contains("account move or the reset"), "{e}");

    let signed_out = err(json!({ "success": false, "error": "agent unavailable: Camper needs to sign in again" }));
    assert!(signed_out.starts_with("Message delivery failed (unavailable): Camper needs to sign in again"), "{signed_out}");
    assert!(signed_out.contains("NOT kept") && signed_out.contains("Send it again after they sign in."), "{signed_out}");
    assert!(!signed_out.contains("reset"), "{signed_out}");

    // The advice comes from `retry_when` when srv says it, whatever the wording of the error.
    let by_data = err(json!({ "success": false, "refused_reason": "needs_login", "retry_when": "sign_in",
        "error": "agent unavailable: Camper cannot take it" }));
    assert!(by_data.contains("Send it again after they sign in."), "{by_data}");
    let by_data = err(json!({ "success": false, "refused_reason": "usage_limit", "retry_when": "reset_or_account_move",
        "error": "agent unavailable: Camper needs to sign in again" }));
    assert!(by_data.contains("account move or the reset") && !by_data.contains("after they sign in"), "{by_data}");
    let gate = err(json!({ "success": false, "refused_reason": "needs_login", "retry_when": "sign_in",
        "error": "no credentials for claude" }));
    assert!(gate.starts_with("Message delivery failed (needs_login)"), "{gate}");

    let e = err(json!({ "success": false, "block_id": "b1",
        "error": "identity spawn gate: no credentials for claude: the bound account was deleted or is unresolvable." }));
    assert!(e.starts_with("Message delivery failed (needs_login)"), "{e}");
    assert!(e.contains("NOT kept") && e.contains("no credentials for claude"), "{e}");

    let e = err(json!({ "success": false, "error": "agent not found: Camper" }));
    assert_eq!(e, "Message delivery failed (not_found): agent not found: Camper");

    assert_eq!(err(json!({ "success": false, "error": "rate limit exceeded" })), "Message delivery failed: rate limit exceeded");
    assert_eq!(err(json!({})), "Message delivery failed: unknown error");

    // No id from srv (an old peer's forwarded body): no dangling "id=".
    let t = ok(json!({ "success": true, "block_id": "b1" }));
    assert!(!t.contains("id="), "{t}");
    for t in [ok(json!({ "success": true, "request_id": "x" })), ok(json!({ "success": false, "held": true }))] {
        assert!(!t.contains("  "), "no runs of spaces: {t:?}");
    }
}

/// A message sent by the relay at once and also held here for a LAN peer that is not answering says both.
#[test]
fn a_message_that_went_by_the_relay_and_is_also_held_says_so() {
    use serde_json::json;
    let t = send_message_outcome("Posa", &json!({ "success": true, "request_id": "inj-1", "held_copy_host": "Atrium" })).unwrap();
    assert!(t.starts_with("QUEUED for Posa via the cloud relay"), "{t}");
    assert!(t.contains("A copy is also held on this AgentMux for up to 24 hours and sent over the LAN when Atrium can be reached"), "{t}");
    assert!(!t.contains("time to send it again") && t.contains("Do not send it again"), "{t}");
    let plain = send_message_outcome("Posa", &json!({ "success": true, "request_id": "inj-1" })).unwrap();
    assert!(!plain.contains("also held") && plain.contains("time to send it again"), "{plain}");
}

/// The order srv's answer fields are read in, which decides the reply when several are set,
/// and the replies that carry no id.
#[test]
fn send_message_outcome_reads_the_answer_in_a_fixed_order() {
    use serde_json::json;
    let ok = |v: Value| send_message_outcome("Camper", &v).unwrap();

    // Refused before delivery: nothing was sent, whatever else the answer says.
    assert_eq!(ok(json!({ "refused": true, "error": "no such pane", "success": true, "request_id": "9" })), "NOT SENT to Camper — no such pane");
    assert_eq!(ok(json!({ "refused": true })), "NOT SENT to Camper — Not sent.");
    assert!(send_message_outcome("Camper", &json!({ "refused": false, "error": "x" })).is_err());

    // `success` wins over `held`; a receiving block means it was delivered, not queued.
    assert!(ok(json!({ "success": true, "held": true, "block_id": "b1" })).starts_with("Delivered to Camper"));
    assert!(ok(json!({ "success": true, "held": true })).starts_with("QUEUED for Camper via the cloud relay"));
    // An empty id adds nothing.
    assert_eq!(ok(json!({ "success": true, "block_id": "b1", "request_id": "" })), "Delivered to Camper — injected into their running conversation.");
    let said = ok(json!({ "success": true, "block_id": "b1", "request_id": "1-2-3", "quote_left_off": true }));
    assert!(said.starts_with("Delivered to Camper") && said.contains("quote_of did NOT travel") && said.ends_with(" id=1-2-3"), "{said}");
    let said = ok(json!({ "success": true, "block_id": "b1", "request_id": "1-2-3", "act_on_left_off": true }));
    assert!(said.contains("act_on was left off") && said.ends_with(" id=1-2-3"), "{said}");
    // `deferred` only counts with a receiving block.
    assert!(ok(json!({ "success": true, "deferred": true })).starts_with("QUEUED for Camper via the cloud relay"));

    // The held reasons are read before `starting`, and an unknown reason is read as not running.
    assert!(ok(json!({ "held": true, "held_reason": "idle", "starting": true })).starts_with("HELD for Camper (idle)"));
    assert!(ok(json!({ "held": true, "held_reason": "quota", "starting": true })).starts_with("HELD for Camper (quota)"));
    assert!(ok(json!({ "held": true, "held_reason": "something_new" })).starts_with("HELD for Camper (not_running)"));
    assert!(ok(json!({ "held": true, "starting": false })).starts_with("HELD for Camper (not_running)"));
    // `held: false` is a failure.
    assert!(send_message_outcome("Camper", &json!({ "held": false, "error": "e" })).is_err());

    // An "agent unavailable" error stays unavailable even when the refusal was a login one.
    let e = send_message_outcome("Camper", &json!({ "refused_reason": "needs_login", "error": "agent unavailable: Camper is away" }))
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("Message delivery failed (unavailable): Camper is away, and"), "{e}");
    // An error text alone, without a refusal reason, is a spawn gate when it says so.
    let e = send_message_outcome("Camper", &json!({ "error": "identity spawn gate: nothing" })).unwrap_err().to_string();
    assert!(e.starts_with("Message delivery failed (needs_login): Camper's agent cannot start") && e.ends_with("(identity spawn gate: nothing)"), "{e}");
}

/// The description lists every answer the tool can give (G10: it once
/// omitted HELD and the failures).
#[test]
fn message_send_description_lists_every_answer() {
    let v: Value = serde_json::from_str(MESSAGE_TOOL).unwrap();
    let d = v["description"].as_str().unwrap();
    for s in ["Delivered to X", "QUEUED for X — their agent cannot take it yet", "HELD for X (not_running)", "HELD for X (needs_login)", "HELD for X (model_route)", "HELD for X (peer_offline)", "HELD for X (digest)", "HELD for X (usage_limit", "(unavailable)",
              "via the cloud relay (unconfirmed", "signed in from your account", "(needs_login)", "(not_found)", "id="] {
        assert!(d.contains(s), "missing {s:?}");
    }
}

/// Serve exactly one HTTP response on a fresh localhost port; return the
/// base URL.
fn one_shot_server(status_line: &'static str, body: &'static str) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        let mut request = Vec::new();
        let mut buf = [0u8; 1024];
        while !request.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = conn.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            request.extend_from_slice(&buf[..n]);
        }
        let response = format!(
            "HTTP/1.1 {status_line}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        conn.write_all(response.as_bytes()).unwrap();
    });
    url
}

async fn get(url: &str) -> Result<Value> {
    let client = reqwest::Client::new();
    srv_get_json(&client, url, "key", &[("query", "x".to_string())], "history search").await
}

#[tokio::test]
async fn srv_get_json_returns_the_body_of_a_success() {
    let url = one_shot_server("200 OK", r#"{"hits":[],"complete":true}"#);
    assert_eq!(get(&url).await.unwrap()["complete"], true);
}

/// #3473: srv's own message must reach the agent, with the status.
#[tokio::test]
async fn srv_get_json_reports_srvs_own_error_message_and_the_status() {
    let url = one_shot_server(
        "403 Forbidden",
        r#"{"error":"history.search: this request carries no agent identity (X-Agent-Token)"}"#,
    );
    let err = get(&url).await.unwrap_err().to_string();
    assert!(err.contains("HTTP 403"), "{err}");
    assert!(err.contains("carries no agent identity"), "{err}");
}

/// A non-JSON error body used to fail JSON parsing first and lose the
/// status entirely.
#[tokio::test]
async fn srv_get_json_keeps_the_status_when_the_error_body_is_not_json() {
    let url = one_shot_server("502 Bad Gateway", "upstream went away");
    let err = get(&url).await.unwrap_err().to_string();
    assert!(err.contains("HTTP 502"), "{err}");
    assert!(err.contains("upstream went away"), "{err}");
}

#[tokio::test]
async fn srv_get_json_says_when_agentmux_cannot_be_reached() {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    // The listener is dropped: nothing is listening on `port` now.
    let err = get(&format!("http://127.0.0.1:{port}")).await.unwrap_err().to_string();
    assert!(err.contains("can't reach AgentMux"), "{err}");
}

/// A browser call srv bounds itself waits longer than srv does, past the client's shared limit, so srv's words arrive.
#[tokio::test]
async fn a_call_that_outlasts_srv_hears_why_it_refused() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        let mut buf = [0u8; 1024];
        let _ = conn.read(&mut buf).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let body = "the pane was not drawn";
        let response = format!("HTTP/1.1 409 Conflict\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
        conn.write_all(response.as_bytes()).unwrap();
    });
    let client = reqwest::Client::builder().timeout(std::time::Duration::from_millis(50)).build().unwrap();
    let resp = outlasting(client.post(&url), std::time::Duration::from_millis(500)).send().await.unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::CONFLICT);
    assert_eq!(resp.text().await.unwrap(), "the pane was not drawn");
}

#[test]
fn a_missing_key_tells_the_agent_to_ask_not_to_search() {
    let msg = require_agent_env("http://127.0.0.1:1", "", "blk").unwrap_err().to_string();
    assert!(msg.contains("AGENTMUX_AUTH_KEY must be set"), "{msg}");
    assert!(msg.contains("Don't search"), "{msg}");
    assert!(msg.contains("leader or the operator"), "{msg}");
    let rejected = describe_http_error("x", reqwest::StatusCode::UNAUTHORIZED, "{}");
    assert!(rejected.contains("ask your leader or the operator"), "{rejected}");
}

#[test]
fn a_401_explains_the_auth_key_rather_than_a_network_fault() {
    let msg = describe_http_error("history search", reqwest::StatusCode::UNAUTHORIZED, r#"{"error":"unauthorized"}"#);
    assert!(msg.contains("HTTP 401"), "{msg}");
    assert!(msg.contains("AGENTMUX_AUTH_KEY"), "{msg}");
}

/// Guards every test that mutates `AGENTMUX_DATA_HOME` (a process-global
/// env var) so they never run concurrently against each other — cargo
/// runs tests in parallel by default, and two tests independently
/// setting/clearing the same env var would otherwise be a genuine race,
/// not just a stale comment. Acquire this at the start of any such test,
/// before touching the env var, and hold it for the env var's entire
/// mutated lifetime (not just around `capture_window_dir()`/
/// `audit_log_capture_window()` themselves).
static DATA_HOME_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Sets both AgentMux root env vars for one test and restores them on drop,
/// panics included, holding `DATA_HOME_ENV_LOCK` throughout. Both are set or
/// cleared every time: `agentmux_root()` reads `AGENTMUX_HOME_OVERRIDE`
/// ahead of `AGENTMUX_DATA_HOME`, so a test that only set the latter would
/// silently test the ambient override instead (Codex P2 on #4030).
struct RootEnvGuard {
    saved: Vec<(&'static str, Option<std::ffi::OsString>)>,
    _lock: std::sync::MutexGuard<'static, ()>,
}

fn root_env(home_override: Option<&std::path::Path>, data_home: Option<&std::path::Path>) -> RootEnvGuard {
    // A panicking test poisons the lock; the env is restored by the
    // guard's drop regardless, so the next test can proceed.
    let lock = DATA_HOME_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut saved = Vec::new();
    for (var, value) in [("AGENTMUX_HOME_OVERRIDE", home_override), ("AGENTMUX_DATA_HOME", data_home)] {
        saved.push((var, std::env::var_os(var)));
        // SAFETY: test-only, serialized by DATA_HOME_ENV_LOCK.
        unsafe {
            match value {
                Some(v) => std::env::set_var(var, v),
                None => std::env::remove_var(var),
            }
        }
    }
    RootEnvGuard { saved, _lock: lock }
}

impl Drop for RootEnvGuard {
    fn drop(&mut self) {
        for (var, value) in self.saved.drain(..) {
            // SAFETY: test-only, still serialized by DATA_HOME_ENV_LOCK.
            unsafe {
                match value {
                    Some(v) => std::env::set_var(var, v),
                    None => std::env::remove_var(var),
                }
            }
        }
    }
}

/// Mirrors `agentmux-srv`'s `prune_old_screenshots_deletes_only_stale_pngs`
/// (`ui_handlers.rs`) exactly — same bug class, same fix, same test shape
/// (reagent P1/P2 on this tool's own PR, #2709 round 1).
#[test]
fn prune_old_captures_deletes_only_stale_pngs() {
    let dir = tempfile::tempdir().unwrap();

    let fresh = dir.path().join("fresh.png");
    std::fs::write(&fresh, b"png").unwrap();

    let stale = dir.path().join("stale.png");
    std::fs::write(&stale, b"png").unwrap();
    let old_time = std::time::SystemTime::now() - (CAPTURE_RETENTION * 2);
    let file = std::fs::File::options().write(true).open(&stale).unwrap();
    file.set_times(std::fs::FileTimes::new().set_modified(old_time))
        .unwrap();

    // Non-PNG files must never be touched, however old.
    let other = dir.path().join("notes.txt");
    std::fs::write(&other, b"keep me").unwrap();
    let file = std::fs::File::options().write(true).open(&other).unwrap();
    file.set_times(std::fs::FileTimes::new().set_modified(old_time))
        .unwrap();

    prune_old_captures(dir.path());

    assert!(fresh.exists(), "fresh capture must survive pruning");
    assert!(!stale.exists(), "stale capture must be pruned");
    assert!(other.exists(), "non-png files must never be pruned");
}

/// `AGENTMUX_DATA_HOME`, when set, must win over the `~/.agentmux` default
/// — the same override `agentmux-srv`'s own `get_mux_data_dir()` honors,
/// which this function replicates rather than reinventing.
#[test]
fn capture_window_dir_honors_agentmux_data_home_override() {
    let _env = root_env(None, Some(std::path::Path::new("/tmp/custom-agentmux-home")));
    assert_eq!(
        capture_window_dir().unwrap(),
        std::path::PathBuf::from("/tmp/custom-agentmux-home/tmp/capture-window")
    );
}

/// The capture dir comes from the one AgentMux root resolver
/// (`agentmux_common::data_paths::agentmux_root`), so it honours
/// `AGENTMUX_HOME_OVERRIDE` ahead of `AGENTMUX_DATA_HOME`, exactly like
/// srv. This module's earlier private copy read only `AGENTMUX_DATA_HOME`
/// and fell back to `/` with no home dir, the behaviour #3372 removed from
/// srv (docs/specs/SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md §5.1 #5).
#[test]
fn capture_window_dir_uses_the_shared_root_resolver() {
    let _env = root_env(
        Some(std::path::Path::new("/tmp/override-root")),
        Some(std::path::Path::new("/tmp/data-home-root")),
    );
    assert_eq!(
        capture_window_dir().unwrap(),
        std::path::PathBuf::from("/tmp/override-root/tmp/capture-window")
    );
}

/// `own_instance_pids()` must always include the calling process's own
/// pid at minimum (the first element of its ancestor-walk fallback,
/// independent of whether `AGENTMUX_APP_PATH` is set in this test's
/// environment). Not a full behavioral test of the exclusion logic
/// itself — mocking `sysinfo`'s real OS process table isn't practical —
/// but it does verify the function runs without panicking and its one
/// environment-independent guarantee holds. The actual exclusion
/// behavior (reagent P0, PR #2709 round 3) was verified manually against
/// this repo's own live process tree — see that commit's message for
/// the before/after evidence.
#[test]
fn own_instance_pids_always_includes_the_calling_process_itself() {
    let pids = own_instance_pids();
    assert!(
        pids.contains(&std::process::id()),
        "own_instance_pids() must always include this process's own pid"
    );
}

/// `looks_unrendered()` is the retry/hint trigger for
/// `CaptureWindow` (SPEC_AGENT_APP_API_WINDOW_CONTROL_ROBUSTNESS_2026_08_24.md
/// Fix 4) — must flag a truly uniform-color frame (the "blank capture,
/// no signal" bug the report documents) and must NOT flag a frame with
/// real visual variation, even a subtle one, as long as it exceeds the
/// tolerance.
#[test]
fn looks_unrendered_flags_a_solid_color_frame() {
    let img = image::RgbaImage::from_pixel(32, 32, image::Rgba([20, 20, 20, 255]));
    assert!(looks_unrendered(&img), "a fully solid-color frame must be flagged");
}

#[test]
fn looks_unrendered_does_not_flag_a_varied_frame() {
    let mut img = image::RgbaImage::from_pixel(32, 32, image::Rgba([20, 20, 20, 255]));
    // A single differing pixel could land between two sampled indices
    // (sampling is spaced across the image, not exhaustive — see
    // looks_unrendered's doc comment) and be missed entirely. Fill a
    // whole row instead, so several sampled indices are guaranteed to
    // fall inside it regardless of the exact sample step for this
    // image size.
    for x in 0..32 {
        img.put_pixel(x, 16, image::Rgba([220, 30, 30, 255]));
    }
    assert!(
        !looks_unrendered(&img),
        "a frame with a clearly differing region must not be flagged as unrendered"
    );
}

#[test]
fn looks_unrendered_ignores_noise_within_tolerance() {
    // Real compositor output isn't perfectly uniform even for a
    // genuinely "blank" themed window (subpixel AA, slight gradient
    // banding) — small per-channel noise within the tolerance must
    // still read as unrendered, or every real blank frame would dodge
    // the retry.
    let mut img = image::RgbaImage::from_pixel(32, 32, image::Rgba([20, 20, 20, 255]));
    for (i, px) in img.pixels_mut().enumerate() {
        let jitter = (i % 5) as u8; // stays within the +/-8 tolerance
        *px = image::Rgba([20 + jitter, 20, 20, 255]);
    }
    assert!(
        looks_unrendered(&img),
        "small within-tolerance noise must still read as unrendered"
    );
}

/// `audit_log_capture_window` must append one valid NDJSON line per
/// call, for both success and failure outcomes, without ever panicking
/// or returning an error to its caller (it's a fire-and-forget
/// best-effort side effect — reagent P1, PR #2709 round 4).
#[test]
fn audit_log_capture_window_appends_ndjson_for_success_and_failure() {
    let dir = tempfile::tempdir().unwrap();
    let _env = root_env(None, Some(dir.path()));

    audit_log_capture_window(
        "first query",
        &Ok(CaptureOutcome {
            message: "captured ok".to_string(),
            tier: CaptureTier::OtherInstance,
            target: "pid=42 title=\"Other\"".to_string(),
            image_sha256: Some("deadbeef".to_string()),
            redacted: true,
        }),
        &None,
    );
    audit_log_capture_window("second query", &Err(anyhow::anyhow!("no match")), &None);

    let log_path = dir.path().join("tmp/capture-window/capture-window-audit.log");
    let content = std::fs::read_to_string(&log_path).unwrap();
    let lines: Vec<&str> = content.lines().collect();
    assert_eq!(lines.len(), 2, "one NDJSON line per call");

    let first: Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(first["tool"], "CaptureWindow");
    assert_eq!(first["query"], "first query");
    assert_eq!(first["outcome"]["result"], "success");
    // Spec §6 fields — what was captured, not just that something was.
    assert_eq!(first["tier"], "T2-other-instance");
    assert_eq!(first["target"], "pid=42 title=\"Other\"");
    assert_eq!(first["image_sha256"], "deadbeef");
    assert_eq!(first["redacted"], true, "a blacked-out capture says so");

    let second: Value = serde_json::from_str(lines[1]).unwrap();
    assert_eq!(second["query"], "second query");
    assert_eq!(second["outcome"]["result"], "error");
    // Nothing was resolved on failure, so these stay null rather than
    // recording a target that was never captured.
    assert!(second["tier"].is_null());
    assert!(second["image_sha256"].is_null());
}

/// codex P2 on PR #2845: a failure AFTER target resolution — a denied T3
/// pid, a failed capture, a failed save — must still record which tier and
/// target it addressed. Otherwise the audit cannot tell "no such window"
/// apart from "blocked cross-user attempt", which is the entry a reviewer
/// most wants to find.
#[test]
fn a_failed_capture_still_audits_its_resolved_tier_and_target() {
    let dir = tempfile::tempdir().unwrap();
    let _env = root_env(None, Some(dir.path()));

    let resolved = Some((
        CaptureTier::OtherUser,
        "pid=99 <non-AgentMux window>".to_string(),
    ));
    audit_log_capture_window("pid=99", &Err(anyhow::anyhow!("withheld")), &resolved);

    let log_path = dir.path().join("tmp/capture-window/capture-window-audit.log");
    let content = std::fs::read_to_string(&log_path).unwrap();
    let entry: Value = serde_json::from_str(content.lines().next().unwrap()).unwrap();
    assert_eq!(entry["outcome"]["result"], "error");
    assert_eq!(
        entry["tier"], "T3-other-user",
        "a denied cross-user attempt must be identifiable in the trail"
    );
    assert_eq!(entry["target"], "pid=99 <non-AgentMux window>");
}

/// A foreign window's TITLE must never appear in a candidate/miss list —
/// that would bypass DiscoverWindows' include_foreign opt-in by simply
/// missing on purpose (reagent P1 / codex P2 on PR #2845).
#[test]
fn candidate_label_withholds_foreign_window_titles() {
    let Ok(windows) = enumerate_agentmux_windows() else { return };
    for w in windows.iter().filter(|w| !w.is_agentmux && !w.title.is_empty()) {
        let label = candidate_label(w);
        // Escaped form, same reason as `audit_target_label`'s test: a raw
        // `contains(&w.title)` would pass vacuously for any title
        // containing a backslash, which on Windows is most paths.
        assert!(
            !label.contains(&format!("{:?}", w.title)),
            "foreign window title leaked into a candidate label: {label}"
        );
        assert!(label.contains(&format!("pid={}", w.pid)), "pid must still identify it");
        return; // one real foreign window is enough
    }
}

/// reagentx P2 on PR #2845 caught that the previous round's claimed fix for
/// this had silently not applied — the edit no-opped and I reported it as
/// landed. This test pins the behaviour itself rather than trusting a diff:
/// a withheld target must be reachable in the UNFILTERED enumeration so it
/// can be audited, since `foreign` (tier-filtered) cannot see it.
#[test]
fn a_withheld_window_is_still_findable_for_auditing() {
    let Ok(windows) = enumerate_agentmux_windows() else { return };
    let withheld: Vec<&AgentMuxWindowInfo> =
        windows.iter().filter(|w| !w.tier.allowed()).collect();
    let capturable: Vec<&AgentMuxWindowInfo> =
        windows.iter().filter(|w| w.tier.allowed()).collect();
    // The enumeration must retain both sets — the capture gate filters
    // later. If enumeration itself dropped withheld windows, the audit
    // could never name them and "withheld" would be indistinguishable
    // from "absent", which is the defect this pins.
    assert_eq!(
        withheld.len() + capturable.len(),
        windows.len(),
        "every enumerated window must be classified, none silently dropped"
    );
    for w in withheld {
        assert_eq!(w.tier, CaptureTier::OtherUser, "only T3 is withheld");
    }
}

/// reagentx P1 on PR #2845: withholding a cross-user window's TITLE is not
/// enough if the *response* differs — differing errors are an existence
/// oracle, and an agent can probe substrings to reconstruct that title
/// without ever capturing. The miss message must therefore never reveal
/// that a withheld window matched.
///
/// Pins the observable property: no tier label may appear in a title-miss
/// error. If someone reintroduces a distinguishing branch, it will almost
/// certainly name the tier (that is what the reverted version did) and
/// this fails.
#[test]
fn a_title_miss_never_reveals_a_withheld_match() {
    let mut resolved = None;
    let err = resolve_window(Some("zzz-nonexistent-window-title-zzz"), None, None, &mut resolved)
    .err()
    .expect("a nonsense title cannot match");
    let msg = err.to_string();
    for leak in ["T3", "other-user", "withheld", "different OS user"] {
        assert!(
            !msg.contains(leak),
            "title-miss error leaked withheld-window state via {leak:?}: {msg}"
        );
    }
}

/// reagentx P2 on PR #2845, with a corrected premise. Audit detail follows
/// the ALLOW decision, not AgentMux-ness:
///   - an allowed tier records the real title (the agent could capture the
///     window and read it off the pixels anyway)
///   - a withheld tier records pid + tier only, because the trail is an
///     agent-readable file — putting a T3 title there would hand back
///     exactly what the tier denied, reopening the closed oracle via the log
#[test]
fn audit_target_label_withholds_only_for_withheld_tiers() {
    let Ok(windows) = enumerate_agentmux_windows() else { return };
    for w in &windows {
        let label = audit_target_label(w);
        assert!(label.contains(&format!("pid={}", w.pid)));
        // Compare against the DEBUG-escaped form the label actually emits.
        // A naive `contains(&w.title)` passes only while no window title
        // needs escaping — it went green locally and failed on CI, where a
        // window is titled `C:\ProgramData\GitHub\...` and `{:?}` doubles
        // every backslash. It would also have made the withheld-side
        // assertion below pass vacuously for exactly those titles.
        let escaped = format!("{:?}", w.title);
        if w.tier.allowed() {
            if !w.title.is_empty() {
                assert!(
                    label.contains(&escaped),
                    "an allowed tier should keep full audit detail: {label}"
                );
            }
        } else {
            assert!(
                label.contains("<title withheld>"),
                "a withheld tier must not record its title in an agent-readable log: {label}"
            );
            if !w.title.is_empty() {
                assert!(
                    !label.contains(&escaped),
                    "T3 title leaked into the audit: {label}"
                );
            }
        }
    }
}

/// reagentx P2 on PR #2845: a withheld window must be LISTED (so the
/// `is_self` fail-safe still surfaces it and `capturable` means something)
/// but must not carry the two fields that cross the human boundary.
#[test]
fn withheld_windows_are_listed_but_title_and_exe_path_are_redacted() {
    let Ok(windows) = enumerate_agentmux_windows() else { return };
    for w in &windows {
        let entry = window_listing_entry(w);
        assert_eq!(entry["pid"], w.pid, "pid is always surfaced");
        assert_eq!(entry["tier"], w.tier.label());
        assert_eq!(entry["capturable"], w.tier.allowed());
        if w.tier.allowed() {
            assert_eq!(entry["title"], w.title);
            assert_eq!(entry["exe_path"], w.exe_path);
        } else {
            assert!(entry["title"].is_null(), "a withheld title must not be listed");
            assert!(entry["exe_path"].is_null(), "exe_path embeds the OS username");
            assert!(!entry["withheld_reason"].is_null(), "say why, don't just blank it");
        }
    }
}

/// The Phase-1 `allow` defaults (spec §3). The whole point of this change
/// is that the caller's own instance is reachable — the old `!is_self`
/// rule blocked exactly this — while the one human-boundary tier is not.
#[test]
fn capture_tier_allows_every_agent_tier_and_withholds_only_other_user() {
    assert!(CaptureTier::SameInstance.allowed(), "own instance must be reachable");
    assert!(CaptureTier::OtherInstance.allowed());
    assert!(CaptureTier::ForeignApp.allowed());
    assert!(
        !CaptureTier::OtherUser.allowed(),
        "a different OS user's window is the one tier held back"
    );
}

/// Tier labels land in the audit trail, so a reviewer greps them. Pin the
/// exact strings — a silent rename would break existing log analysis.
#[test]
fn capture_tier_labels_are_stable() {
    assert_eq!(CaptureTier::SameInstance.label(), "T1-same-instance");
    assert_eq!(CaptureTier::OtherInstance.label(), "T2-other-instance");
    assert_eq!(CaptureTier::OtherUser.label(), "T3-other-user");
    assert_eq!(CaptureTier::ForeignApp.label(), "T4-foreign-app");
}

/// `current_user_id` failing must produce a DENY, not an allow — the
/// fail-closed discipline `own_instance_pids()` already follows. Verified
/// through the real enumeration: every window it returns has a resolved
/// tier, and any window whose owner couldn't be determined is T3.
#[test]
fn windows_with_unresolvable_owner_are_withheld() {
    let Ok(windows) = enumerate_agentmux_windows() else {
        return; // headless CI — nothing to assert against
    };
    for w in &windows {
        if w.exe_path.is_empty() && w.tier.allowed() {
            panic!(
                "window pid={} has no resolvable owning process yet was allowed \
                 — fail-closed violated",
                w.pid
            );
        }
    }
}

/// reagent P1 on PR #2810: `DiscoverWindows` discloses `exe_path`
/// (embeds the OS username for a foreign instance/user on a shared
/// machine) and shipped with zero audit logging, unlike `CaptureWindow`
/// which logs every call for exactly this reason. Pins that it now
/// does, into the SAME log file (one window-tool audit trail, not two).
#[test]
fn audit_log_discover_windows_appends_ndjson_with_window_list() {
    let dir = tempfile::tempdir().unwrap();
    let _env = root_env(None, Some(dir.path()));

    let windows = vec![json!({
        "pid": 4242,
        "title": "AgentMux",
        "exe_path": "C:\\Users\\someone\\agentmux.exe",
        "is_self": false,
    })];
    audit_log_discover_windows(false, false, &windows);

    let log_path = dir.path().join("tmp/capture-window/capture-window-audit.log");
    let content = std::fs::read_to_string(&log_path).unwrap();
    let lines: Vec<&str> = content.lines().collect();
    assert_eq!(lines.len(), 1, "one NDJSON line for this call");

    let entry: Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(entry["tool"], "DiscoverWindows");
    // Both disclosure flags must be legible from the query string alone —
    // `include_foreign` is the one that exposes non-AgentMux titles and
    // exe_paths, i.e. this trail's whole reason for existing (reagentx P2
    // on PR #2845).
    assert_eq!(entry["query"], "include_self=false include_foreign=false");
    assert_eq!(entry["outcome"]["result"], "success");
    assert_eq!(entry["outcome"]["window_count"], 1);
    assert_eq!(
        entry["outcome"]["windows"][0]["exe_path"],
        "C:\\Users\\someone\\agentmux.exe"
    );
}

/// Every tool `tools/list` advertises is valid JSON with a name, a
/// description and an input schema, and no name is listed twice. The server
/// `expect("static json")`s these, so a malformed one would panic on the
/// first `tools/list`. Checks `ADVERTISED` itself, the list the server sends.
#[test]
fn all_tool_defs_are_valid_json_with_names() {
    let mut names = std::collections::BTreeSet::new();
    for d in ADVERTISED {
        let v: Value = serde_json::from_str(d).expect("tool def must be valid JSON");
        let name = v.get("name").and_then(|n| n.as_str()).unwrap_or_else(|| panic!("tool def missing name: {d}"));
        assert!(v.get("description").and_then(|n| n.as_str()).is_some(), "{name}: no description");
        assert!(v.get("inputSchema").is_some(), "{name}: no inputSchema");
        assert!(names.insert(name.to_string()), "{name} is advertised twice");
    }
    assert_eq!(advertised_tools().len(), ADVERTISED.len());
}

/// The two consolidated verbs must expose their discriminator enums so the
/// model can pick the sub-action (replaces the former one-tool-per-verb set).
#[test]
fn consolidated_tools_expose_their_discriminators() {
    let pane: Value = serde_json::from_str(PANE_TOOL).unwrap();
    let query = pane["inputSchema"]["properties"]["query"]["enum"]
        .as_array()
        .expect("Pane.query.enum is an array");
    assert_eq!(query.len(), 4, "layout's query folds the 4 read verbs");

    let target = pane["inputSchema"]["properties"]["target"]["enum"]
        .as_array()
        .expect("Pane.target.enum is an array");
    assert_eq!(target.len(), 5, "rename's target folds the 4 naming verbs, and a file");
}

#[test]
fn parse_interval_handles_units() {
    assert_eq!(parse_interval("30s").unwrap(), Duration::from_secs(30));
    assert_eq!(parse_interval("5m").unwrap(), Duration::from_secs(300));
    assert_eq!(parse_interval("1h").unwrap(), Duration::from_secs(3600));
    assert_eq!(parse_interval("10").unwrap(), Duration::from_secs(600)); // bare = minutes
}

#[test]
fn parse_interval_clamps_minimum() {
    assert_eq!(parse_interval("1s").unwrap(), Duration::from_secs(10)); // clamp to 10s
}

// REPORT_CROSS_INSTANCE_CONTROL_ROBUSTNESS_AUDIT_2026_08_22.md:
// FleetBroadcast's block_id resolution originally only read
// `host.addressable`, silently failing every `host.cross_channel`
// target even though it carries a real block_id in the same namespace.
#[test]
fn build_block_to_agent_map_includes_host_addressable() {
    let discovery = serde_json::json!({
        "host": {
            "addressable": [
                { "agent_id": "Korp", "block_id": "block-1" },
            ],
        },
    });
    let map = build_block_to_agent_map(&discovery);
    assert_eq!(map.get("block-1").map(String::as_str), Some("Korp"));
}

#[test]
fn build_block_to_agent_map_includes_host_cross_channel() {
    let discovery = serde_json::json!({
        "host": {
            "addressable": [],
            "cross_channel": [
                { "name": "Loap", "channel": "dev-other", "local_url": "http://127.0.0.1:9999", "block_id": "block-2" },
            ],
        },
    });
    let map = build_block_to_agent_map(&discovery);
    assert_eq!(map.get("block-2").map(String::as_str), Some("Loap"));
}

#[test]
fn build_block_to_agent_map_merges_both_sections_without_dropping_either() {
    let discovery = serde_json::json!({
        "host": {
            "addressable": [
                { "agent_id": "Korp", "block_id": "block-1" },
            ],
            "cross_channel": [
                { "name": "Loap", "channel": "dev-other", "local_url": "http://127.0.0.1:9999", "block_id": "block-2" },
            ],
        },
    });
    let map = build_block_to_agent_map(&discovery);
    assert_eq!(map.len(), 2);
    assert_eq!(map.get("block-1").map(String::as_str), Some("Korp"));
    assert_eq!(map.get("block-2").map(String::as_str), Some("Loap"));
}

#[test]
fn build_block_to_agent_map_ignores_lan_and_wan_sections_gracefully() {
    // lan/wan entries carry no block_id at all — this must never panic
    // on their differently-shaped entries, and must simply not resolve
    // them (the caller falls back to using the raw target as an agent
    // name for those).
    let discovery = serde_json::json!({
        "host": { "addressable": [] },
        "lan": [{ "instance_id": "x", "agents": ["RemoteAgent"] }],
        "wan": { "local_agents_subscribed": ["CloudAgent"] },
    });
    let map = build_block_to_agent_map(&discovery);
    assert!(map.is_empty());
}

#[test]
fn build_block_to_agent_map_handles_missing_sections() {
    let map = build_block_to_agent_map(&serde_json::json!({}));
    assert!(map.is_empty());
}

// ---- identity M3: how the boundary treats a resolve response ---------

use reqwest::StatusCode as S;

#[test]
fn a_single_identified_match_yields_its_uid() {
    let r = interpret_resolve_response(
        S::OK,
        r#"{"resolution":"one","uid":"4f3c-a91","candidate":{}}"#,
        "AgentY",
    );
    assert_eq!(r.unwrap().as_deref(), Some("4f3c-a91"));
}

#[test]
fn no_match_or_no_uid_sends_the_name() {
    for body in [
        r#"{"resolution":"none"}"#,
        r#"{"resolution":"unidentified","candidate":{}}"#,
    ] {
        assert_eq!(
            interpret_resolve_response(S::OK, body, "Scratch").unwrap(),
            None,
            "{body}"
        );
    }
}

/// Only an srv that predates the endpoint gets the bare-name fallback.
#[test]
fn a_missing_endpoint_falls_back_to_the_name() {
    for status in [S::NOT_FOUND, S::METHOD_NOT_ALLOWED] {
        assert_eq!(
            interpret_resolve_response(status, "", "AgentY").unwrap(),
            None,
            "{status}"
        );
    }
}

/// Any other failure refuses: proceeding by name would skip the
/// ambiguity check (Codex P1/P2 on #3563).
#[test]
fn a_server_fault_or_garbled_answer_fails_the_tool_call() {
    for (status, body) in [
        (
            S::SERVICE_UNAVAILABLE,
            r#"{"error":"agent store unavailable"}"#,
        ),
        (
            S::INTERNAL_SERVER_ERROR,
            r#"{"error":"resolve task failed"}"#,
        ),
        (S::OK, "not json"),
        (S::OK, r#"{"resolution":"something-new"}"#),
        (S::OK, r#"{"resolution":"one"}"#),
    ] {
        assert!(
            interpret_resolve_response(status, body, "AgentY").is_err(),
            "{status} {body}"
        );
    }
}

#[test]
fn an_ambiguous_name_is_refused_with_its_candidates() {
    let body = r#"{"resolution":"ambiguous","candidates":[
        {"uid":"4f3c-a91","name":"AgentY","live":true,"block_id":"b1"},
        {"uid":"9b2e-7d4","name":"AgentY","live":false}]}"#;
    let err = interpret_resolve_response(S::OK, body, "AgentY")
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("4f3c-a91") && err.contains("9b2e-7d4"),
        "{err}"
    );
}

/// #1257: "none" is told apart from "reachable by name only", so `Tasks
/// enqueue` can refuse a task nobody could claim; `resolve_agent_name_at_boundary`'s
/// callers still see both as "no uid".
#[test]
fn resolve_detail_tells_no_such_agent_from_name_only() {
    let none = r#"{"resolution":"none"}"#;
    assert_eq!(interpret_resolve_detail(S::OK, none, "Naki-9").unwrap(), BoundaryResolution::NoSuchAgent(vec![]));
    assert_eq!(interpret_resolve_response(S::OK, none, "Naki-9").unwrap(), None);
    // The ids srv says it most likely meant come with it.
    let close = r#"{"resolution":"none","did_you_mean":["agent2","agent20"]}"#;
    assert_eq!(
        interpret_resolve_detail(S::OK, close, "agent2-0630f").unwrap(),
        BoundaryResolution::NoSuchAgent(vec!["agent2".into(), "agent20".into()])
    );
    let unidentified = r#"{"resolution":"unidentified","candidate":{"name":"Scratch"}}"#;
    assert_eq!(interpret_resolve_detail(S::OK, unidentified, "Scratch").unwrap(), BoundaryResolution::NameOnly);
    // An srv that predates the endpoint can't say: the name goes through.
    assert_eq!(interpret_resolve_detail(S::NOT_FOUND, "", "Naki-2").unwrap(), BoundaryResolution::NameOnly);
    let one = r#"{"resolution":"one","uid":"u-1"}"#;
    assert_eq!(interpret_resolve_detail(S::OK, one, "Naki-2").unwrap(), BoundaryResolution::Uid("u-1".into()));
}

/// An agent that stops itself while it is one of several in a request is told its own answer, even while
/// the request is still pending for the others.
#[test]
fn a_self_stop_in_a_batch_is_told_its_own_answer() {
    let pending = serde_json::json!({ "status": "pending", "outcomes": [{ "block_id": "me", "name": "Me", "outcome": "kept_by_user" }] });
    let own = own_outcome(pending, "me");
    assert!(quit_self_outcome(own["status"].as_str().unwrap(), &own).unwrap().contains("keep you running"));
}

#[test]
fn the_agent_token_header_is_trimmed_secret_and_only_there_when_the_token_is_usable() {
    let headers = agent_token_headers(Some("  tok-1  ".to_string()));
    let value = headers.get("X-Agent-Token").expect("a usable token is sent");
    assert_eq!(value, "tok-1");
    assert!(value.is_sensitive(), "the token must not show in logs");
    assert_eq!(headers.len(), 1);
    for unusable in [None, Some(String::new()), Some("   ".to_string()), Some("a\nb".to_string())] {
        assert!(agent_token_headers(unusable.clone()).is_empty(), "{unusable:?}");
    }
}

/// A resend of a message that is still held says so: srv did not store the second copy (`duplicate_of`).
#[test]
fn a_held_answer_to_a_resend_says_the_copy_was_not_stored() {
    use serde_json::json;
    let said = |more: serde_json::Value| {
        let mut answer = json!({ "success": false, "held": true, "request_id": "1-2-3", "error": "kept" });
        answer.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        send_message_outcome("Camper", &answer).unwrap()
    };
    for more in [json!({}), json!({ "starting": true }), json!({ "starts_in_s": 41 }), json!({ "start_blocked": "capacity: no room" })] {
        let first = said(more.clone());
        assert!(!first.contains("already held"), "{more}: {first}");
        let mut resend = more.clone();
        resend["duplicate_of"] = json!("1-2-3");
        let again = said(resend);
        assert!(again.starts_with(&first), "the state and the id are told as for the first send, {more}: {again}");
        assert!(again.contains("already held") && again.contains("this copy was not stored"), "{more}: {again}");
    }
}

/// A held answer names the sender's own deadline when srv says it ends before the 24 hours a held message is kept.
#[test]
fn a_held_answer_names_the_senders_deadline() {
    use serde_json::json;
    let held = |more: serde_json::Value| {
        let mut answer = json!({ "success": false, "held": true, "held_for_s": 60, "request_id": "1-2-3", "error": "kept" });
        answer.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        send_message_outcome("Camper", &answer).unwrap()
    };
    for more in [
        json!({}),
        json!({ "starting": true }),
        json!({ "starts_in_s": 41 }),
        json!({ "start_blocked": "capacity: no room" }),
        json!({ "held_reason": "usage_limit" }),
        json!({ "held_reason": "idle" }),
        json!({ "held_reason": "quota" }),
        json!({ "held_reason": "needs_login" }),
        json!({ "held_reason": "peer_offline" }),
        json!({ "success": true, "held": false, "held_copy_host": "Atrium" }),
    ] {
        let t = held(more.clone());
        assert!(t.contains("up to 60 seconds") && !t.contains("24 hours"), "{more}: {t}");
    }
}

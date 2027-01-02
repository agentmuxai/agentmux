// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Tests of `jekt_start`: what a message to a stopped agent starts.

use super::*;
use crate::backend::message_origin::OriginRelation;
use crate::backend::reactive::types::{LanPerson, WanInstanceInfo, WanInstanceStatus};
use crate::backend::storage::jekt_held::HeldJekt;
use crate::sagas::park_agents_tests::{dispatch_apply, in_tab, seed_agent_block, seed_block, seed_workspace, set_always_available};
use crate::server::tests::test_state;
use agentmux_common::ipc::Command;

#[test]
fn a_message_starts_a_stopped_agent_only_when_the_setting_and_the_sender_allow_it() {
    assert!(starts_the_agent(true));
    assert!(!starts_the_agent(false), "the setting is off, or the sender's signature failed: the message waits");
}

#[test]
fn one_start_per_agent_is_in_flight_and_the_slot_frees_on_drop() {
    let first = StartSlot::claim("uid-slot").expect("free");
    assert!(StartSlot::claim("uid-slot").is_none(), "a second start of the same agent waits for the first");
    assert!(StartSlot::claim("uid-other").is_some(), "another agent is not blocked");
    drop(first);
    assert!(StartSlot::claim("uid-slot").is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_for_a_stopped_agent_runs_its_parked_block() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = seed_agent_block(&state, &tabs[0], "ag-msg").await;
    dispatch_apply(&state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: block.clone() }).await;

    start_once(&state, "ag-msg", "sender-msg").await.unwrap();

    let stored = state.mstore.get::<crate::backend::obj::Block>(&block).unwrap().unwrap();
    assert_eq!(crate::server::app_api::agent_attach::desired_of(&stored).as_deref(), Some("running"));
    assert_eq!(in_tab(&state, &block).await.as_deref(), Some(""), "no pane was made");
}

/// `Agents start` is not a message's start: a started agent with no pane and no turn yet is still reachable, so a message to it
/// is delivered and not held as "not running" until someone opens a pane.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_started_with_no_pane_is_addressable_whoever_started_it() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = seed_agent_block(&state, &tabs[0], "ag-paneless").await;
    dispatch_apply(&state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: block.clone() }).await;
    assert!(!state.reactive_handler.has_uid_registration("ag-paneless"));

    crate::server::app_api::agent_attach::start_agent(&state, "ag-paneless").await.unwrap();

    assert!(state.reactive_handler.has_uid_registration("ag-paneless"), "the start registered it for delivery");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fire_to_a_missing_agent_is_answered_as_before_with_or_without_the_setting() {
    let state = test_state();
    let req = || InjectionRequest { target_agent: "no-such-agent".into(), message: "m".into(), source_agent: Some("cron".into()), ..Default::default() };
    let off = deliver_cron(&state, "creator", req()).await;
    set_always_available(&state, true);
    let on = deliver_cron(&state, "creator", req()).await;
    assert_eq!(off["success"], serde_json::json!(false));
    assert_eq!(on["success"], serde_json::json!(false), "an agent that is defined nowhere is not started");
}

/// A sender of the agent's own. A sender has 5 starts a minute, counted in one table for the whole
/// test process, so under `cargo test` a shared name leaves a later test waiting for its start.
fn sender_of(agent: &str) -> String {
    format!("sender-{agent}")
}

async fn hold_for(state: &AppState, agent: &str, auth_via: crate::server::ReactiveAuthVia) -> Option<serde_json::Value> {
    hold_as(state, agent, auth_via, &sender_of(agent), "hi", &format!("req-{agent}")).await
}

async fn hold_as(state: &AppState, agent: &str, auth_via: crate::server::ReactiveAuthVia, source: &str, message: &str, id: &str) -> Option<serde_json::Value> {
    hold_with(state, agent, auth_via, source, message, id, None, None).await
}

#[allow(clippy::too_many_arguments)]
async fn hold_with(
    state: &AppState,
    agent: &str,
    auth_via: crate::server::ReactiveAuthVia,
    source: &str,
    message: &str,
    id: &str,
    reply: Option<&str>,
    priority: Option<&str>,
) -> Option<serde_json::Value> {
    use crate::server::reactive::{hold_for_absent_target, replay, HoldReason};
    let id = id.to_string();
    let req = InjectionRequest {
        reply: reply.map(str::to_string),
        priority: priority.map(str::to_string),
        target_agent: agent.to_string(),
        message: message.to_string(),
        source_agent: Some(source.to_string()),
        request_id: Some(id.clone()),
        delivery_tier: Some("host".to_string()),
        ..Default::default()
    };
    let resp: crate::backend::reactive::types::InjectionResponse = serde_json::from_value(serde_json::json!({
        "success": false, "request_id": id, "error": format!("agent not found: {agent}"), "timestamp": 0,
    }))
    .unwrap();
    hold_for_absent_target(state, auth_via, &req, &resp, HoldReason::NotRunning, &mut replay::reserve(&mut req.clone(), 0)).await
}

async fn desired_of(state: &AppState, block: &str) -> Option<String> {
    let stored = state.mstore.get::<crate::backend::obj::Block>(block).unwrap().unwrap();
    crate::server::app_api::agent_attach::desired_of(&stored)
}

/// A host-tier message to a stopped agent is held and starts it, with the setting on; with it off, and
/// for a LAN caller, nothing starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_message_starts_the_stopped_agent_only_for_a_host_sender_with_the_setting_on() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let off = seed_agent_block(&state, &tabs[0], "ag-off").await;
    let on = seed_agent_block(&state, &tabs[0], "ag-on").await;
    let lan = seed_agent_block(&state, &tabs[0], "ag-lan").await;
    for b in [&off, &on, &lan] {
        dispatch_apply(&state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: b.clone() }).await;
    }

    set_always_available(&state, false);
    let held = hold_for(&state, "ag-off", crate::server::ReactiveAuthVia::FullAuthKey).await.expect("held");
    assert_eq!(held["held"], true, "{held}");
    assert!(held.get("starting").is_none(), "setting off: nothing is starting, so the sender is not told it is: {held}");
    set_always_available(&state, true);
    assert!(hold_for(&state, "ag-lan", crate::server::ReactiveAuthVia::LanKey).await.is_none(), "a LAN caller is never held, so never starts one");
    let held = hold_for(&state, "ag-on", crate::server::ReactiveAuthVia::FullAuthKey).await.expect("held");
    assert_eq!(held["held"], true, "{held}");
    assert_eq!(held["starting"], true, "the sender is told the agent is being started: {held}");
    assert!(held["error"].as_str().unwrap().contains("starting it"), "{held}");

    // The start marks the agent running first and registers it a moment later: wait for both, or the registration
    // check below can run in between (it failed once in CI and passed on the retry).
    for _ in 0..100 {
        if desired_of(&state, &on).await.as_deref() == Some("running") && state.reactive_handler.has_uid_registration("ag-on") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(desired_of(&state, &on).await.as_deref(), Some("running"), "the held message started its agent");
    assert!(state.reactive_handler.has_uid_registration("ag-on"), "and it can be delivered to");
    assert_eq!(desired_of(&state, &off).await, None, "setting off: held, not started");
    assert_eq!(desired_of(&state, &lan).await, None, "LAN: not started");
}

/// A note that wants no reply waits for a stopped agent's next turn; one that may be answered, and an urgent one, start it.
#[test]
fn a_message_that_asks_no_turn_is_a_reply_none_that_is_not_urgent() {
    let req = |reply: Option<&str>, priority: Option<&str>| InjectionRequest { reply: reply.map(str::to_string), priority: priority.map(str::to_string), ..Default::default() };
    assert!(asks_no_turn(&req(Some("none"), None)));
    assert!(asks_no_turn(&req(Some("none"), Some("normal"))));
    for work in [req(None, None), req(Some("required"), None), req(Some("optional"), None), req(Some("ok"), None)] {
        assert!(!asks_no_turn(&work), "{:?}", work.reply);
    }
    assert!(!asks_no_turn(&req(Some("none"), Some("urgent"))), "urgent starts the agent");
    assert!(!asks_no_turn(&req(Some("none"), Some("high"))));
}

/// With the setting on, a host-tier note with reply none is held and the agent stays stopped; the same note urgent starts it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reply_none_note_is_held_without_starting_the_stopped_agent() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let note = seed_agent_block(&state, &tabs[0], "ag-note").await;
    let urgent = seed_agent_block(&state, &tabs[0], "ag-urgent").await;
    for b in [&note, &urgent] {
        dispatch_apply(&state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: b.clone() }).await;
    }
    set_always_available(&state, true);
    let via = crate::server::ReactiveAuthVia::FullAuthKey;
    let held = hold_with(&state, "ag-note", via, &sender_of("ag-note"), "FYI, #7 merged", "req-note", Some("none"), None).await.expect("held");
    assert_eq!(held["held"], true, "{held}");
    assert!(held.get("starting").is_none(), "the note starts nothing, so the sender is not told it does: {held}");
    assert!(held["error"].as_str().unwrap().contains("wants no reply"), "{held}");
    let held = hold_with(&state, "ag-urgent", via, &sender_of("ag-urgent"), "FYI, #7 merged", "req-urgent", Some("none"), Some("urgent")).await.expect("held");
    assert_eq!(held["starting"], true, "{held}");
    for _ in 0..100 {
        if desired_of(&state, &urgent).await.as_deref() == Some("running") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(desired_of(&state, &urgent).await.as_deref(), Some("running"), "urgent starts the agent");
    assert_eq!(desired_of(&state, &note).await, None, "the note leaves the agent stopped");
}

#[test]
fn a_sender_whose_signature_failed_does_not_start_an_agent() {
    let req = |sig_verified| InjectionRequest { sig_verified, ..Default::default() };
    assert!(may_start(&req(None)), "a sender with no key on file is as before");
    assert!(may_start(&req(Some(true))));
    assert!(!may_start(&req(Some(false))));
}

/// A fire to an agent defined here that runs nowhere starts it first; one that is already registered is left alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fire_starts_a_stopped_local_agent_and_leaves_a_running_one_alone() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let stopped = seed_agent_block(&state, &tabs[0], "ag-cron-stopped").await;
    let running = seed_agent_block(&state, &tabs[0], "ag-cron-running").await;
    for b in [&stopped, &running] {
        dispatch_apply(&state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: b.clone() }).await;
    }
    state.reactive_handler.register_agent_full("ag-cron-running", &running, None, 0, None, Some("ag-cron-running"), "test").unwrap();

    start_stopped_local_target(&state, "ag-cron-stopped", "job:t1").await;
    start_stopped_local_target(&state, "ag-cron-running", "job:t1").await;
    start_stopped_local_target(&state, "no-such-agent", "job:t1").await;

    assert_eq!(desired_of(&state, &stopped).await.as_deref(), Some("running"));
    assert!(state.reactive_handler.has_uid_registration("ag-cron-stopped"));
    assert_eq!(desired_of(&state, &running).await, None, "an agent that is running is not started again");
}

/// One sender gets its starts per minute; the next is refused and nothing starts, and a start that is not
/// needed (the agent already runs) spends none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sender_over_its_starts_per_minute_starts_nothing_more() {
    let state = test_state();
    state.config_watcher.update_settings(serde_json::from_value(serde_json::json!({ "agents:start_per_minute": 1 })).unwrap());
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let first = seed_agent_block(&state, &tabs[0], "ag-rate-1").await;
    let second = seed_agent_block(&state, &tabs[0], "ag-rate-2").await;
    for b in [&first, &second] {
        dispatch_apply(&state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: b.clone() }).await;
    }

    start_once(&state, "ag-rate-1", "rate-sender").await.unwrap();
    start_once(&state, "ag-rate-1", "rate-sender").await.expect("it already runs: a no-op, not a second start");
    let err = start_once(&state, "ag-rate-2", "rate-sender").await.unwrap_err();

    assert!(err.starts_with("START_RATE_LIMIT:"), "{err}");
    assert_eq!(desired_of(&state, &second).await, None, "the refused start started nothing");
    start_once(&state, "ag-rate-2", "another-sender").await.expect("another sender has its own minute");
}

/// A message counts against the sender's uid when its token attributed one (as `Agents start` does), else
/// the name it sent as.
#[test]
fn a_message_start_counts_against_the_senders_uid_not_its_name() {
    let mut req = InjectionRequest::default();
    req.source_agent = Some("qtest".into());
    assert_eq!(sender_key(&req), "qtest", "no attributed uid: the name it sent as");
    req.audit_source_uid = "uid-qtest".into();
    assert_eq!(sender_key(&req), "uid-qtest");
    req.source_agent = None;
    req.audit_source_uid.clear();
    assert_eq!(sender_key(&req), "unknown");
}

/// A sender that has spent its starts for the minute is told when the start will happen, not that it is
/// starting: the first message to a stopped agent used to be answered "starting" while the limit refused the
/// start in the background, so the sender sent it again and both ran (#49116).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_message_from_a_sender_out_of_starts_is_told_when_the_agent_will_start() {
    let state = test_state();
    set_always_available(&state, true);
    state.config_watcher.update_settings(serde_json::from_value(serde_json::json!({ "agents:start_per_minute": 1, "agents:always_available": true })).unwrap());
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = seed_agent_block(&state, &tabs[0], "ag-later").await;
    dispatch_apply(&state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: block.clone() }).await;
    crate::server::start_rate::allow(&state, "busy-sender").unwrap();

    let held = hold_as(&state, "ag-later", crate::server::ReactiveAuthVia::FullAuthKey, "busy-sender", "hi", "req-later").await.expect("held");

    assert_eq!(held["held"], true, "{held}");
    assert!(held.get("starting").is_none(), "the start is not under way, so the sender is not told it is: {held}");
    assert!(held["starts_in_s"].as_u64().is_some_and(|s| (1..=61).contains(&s)), "it says when: {held}");
    assert!(held["error"].as_str().unwrap().contains("starts in about"), "{held}");
    assert_eq!(desired_of(&state, &block).await, None, "nothing started yet");
    let kept = state.mstore.jekt_held_for_target("ag-later", 10).unwrap();
    assert_eq!(kept.len(), 1, "the message waits for the start");
    assert!(StartSlot::claim("ag-later").is_none(), "the pending start holds the agent's slot, so a burst of messages makes one start");
    // Another message while that start waits is told the same, not that the agent is "starting now".
    let next = hold_as(&state, "ag-later", crate::server::ReactiveAuthVia::FullAuthKey, "busy-sender", "and this", "req-later-2").await.expect("held");
    assert!(next.get("starting").is_none() && next["starts_in_s"].as_u64().is_some(), "{next}");
}

/// The same words from the same sender to a stopped agent are held once: a resend does not run the work twice.
/// Other words, or another sender, are other messages.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_same_message_resent_while_held_is_held_once() {
    let state = test_state();
    set_always_available(&state, false);
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = seed_agent_block(&state, &tabs[0], "ag-dup").await;
    dispatch_apply(&state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: block }).await;
    let via = crate::server::ReactiveAuthVia::FullAuthKey;

    let first = hold_as(&state, "ag-dup", via, "mirin", "run the check", "req-1").await.expect("held");
    let again = hold_as(&state, "ag-dup", via, "mirin", "run the check", "req-2").await.expect("held");
    let other_words = hold_as(&state, "ag-dup", via, "mirin", "run the other check", "req-3").await.expect("held");
    let other_sender = hold_as(&state, "ag-dup", via, "someone", "run the check", "req-4").await.expect("held");

    assert!(first.get("duplicate_of").is_none(), "{first}");
    assert_eq!(again["duplicate_of"], "req-1", "{again}");
    assert_eq!(again["request_id"], "req-1", "the id to follow is the held one: {again}");
    assert!(again["error"].as_str().unwrap().contains("not held twice"), "{again}");
    assert!(other_words.get("duplicate_of").is_none() && other_sender.get("duplicate_of").is_none());
    let ids: Vec<String> = state.mstore.jekt_held_for_target("ag-dup", 10).unwrap().into_iter().map(|r| r.request_id).collect();
    assert_eq!(ids, ["req-1", "req-3", "req-4"], "one copy of the repeated message");
}

/// #49422 (wish 69), on top of #49116: the start refused by the sender's minute is not lost. The
/// sender is told when it goes ahead, a resend while it waits is the same message held once, the
/// start runs by itself when the window opens, and the held message is delivered exactly once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_refused_by_the_senders_minute_is_retried_and_the_message_is_delivered_once() {
    let mut state = test_state();
    // A pane-less block delivered to by this fake sender: the replay's delivery, and nothing else
    // (the test state has no controller for a block it never opened).
    state.reactive_handler = Box::leak(Box::new(crate::backend::reactive::handler::ReactiveHandler::new()));
    let deliveries = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let received = deliveries.clone();
    state.reactive_handler.set_message_sender(std::sync::Arc::new(move |_block_id, message, _blocks, _origin, _expires_at_ms| {
        received.lock().unwrap().push(message.to_string());
        Ok(crate::backend::reactive::types::SenderDelivery::Delivered)
    }));
    set_always_available(&state, true);
    state.config_watcher.update_settings(serde_json::from_value(serde_json::json!({ "agents:start_per_minute": 1, "agents:always_available": true })).unwrap());
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = seed_agent_block(&state, &tabs[0], "ag-retry").await;
    dispatch_apply(&state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: block.clone() }).await;

    // The sender's one start for this minute is already spent, but its place frees in a few seconds:
    // the start is refused now and retried then. No test waits out a real minute.
    let sender = format!("retry-sender-{}", &uuid::Uuid::new_v4().to_string()[..8]);
    crate::server::start_rate::record_start_at(&sender, agentmux_common::time::now_ms_u64().saturating_sub(55_000));

    let held = hold_as(&state, "ag-retry", crate::server::ReactiveAuthVia::FullAuthKey, &sender, "run the check", "req-retry").await.expect("held");
    assert_eq!(held["held"], true, "{held}");
    assert!(held.get("starting").is_none(), "nothing is under way yet, so the sender is not told it is: {held}");
    assert!(held["starts_in_s"].as_u64().is_some_and(|s| (1..=61).contains(&s)), "the answer says when the start goes ahead: {held}");
    // A resend while the start waits is the same message: it is not held beside the first.
    let resent = hold_as(&state, "ag-retry", crate::server::ReactiveAuthVia::FullAuthKey, &sender, "run the check", "req-retry-2").await.expect("held");
    assert_eq!(resent["duplicate_of"], "req-retry", "{resent}");
    let kept = state.mstore.jekt_held_for_target("ag-retry", 10).unwrap();
    assert_eq!(kept.len(), 1, "one copy of the message waits for the start: {kept:?}");

    // The retry runs by itself when the window opens.
    let mut started = false;
    for _ in 0..400 {
        if state.reactive_handler.has_uid_registration("ag-retry") && desired_of(&state, &block).await.as_deref() == Some("running") {
            started = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(started, "a start refused by the limit is retried when the window opens");
    // The held message reaches it once, and is gone afterwards.
    let mut outcomes = Vec::new();
    for _ in 0..100 {
        outcomes.extend(crate::server::jekt_held::replay_pass(&state).await);
        if !deliveries.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(deliveries.lock().unwrap().len(), 1, "the held message is delivered once: {outcomes:?}");
    assert!(outcomes.contains(&("req-retry".to_string(), crate::server::jekt_held::ReplayOutcome::Delivered)), "{outcomes:?}");
    assert!(state.mstore.jekt_held_for_target("ag-retry", 10).unwrap().is_empty(), "the delivered row is gone");
    // Nothing is left to deliver on a later pass, and the resend was never a second copy.
    crate::server::jekt_held::replay_pass(&state).await;
    assert_eq!(deliveries.lock().unwrap().len(), 1, "never delivered twice");
}

/// A message another machine sent over the LAN, which this machine holds for a stopped agent, never starts that agent (#49632).
#[test]
fn a_message_from_a_lan_peer_does_not_start_an_agent() {
    let from = |tier: &str| InjectionRequest { delivery_tier: Some(tier.into()), source_agent: Some("a".into()), ..Default::default() };
    assert!(may_start(&from("host")));
    assert!(!may_start(&InjectionRequest { lan_verified: Some(true), ..from("lan") }));
    assert!(!may_start(&from("lan")));
}

/// An agent recorded as stopped keeps the messages held for it and is not started by them, urgent or not, unless the sender is
/// its lead; a stopped agent with no such record still starts (the test above).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_does_not_start_an_agent_that_is_stopped_on_purpose() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = seed_agent_block(&state, &tabs[0], "ag-wanted-stopped").await;
    dispatch_apply(&state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: block.clone() }).await;
    crate::server::app_api::agent_attach::set_desired(&state, &block, crate::server::app_api::agent_attach::DESIRED_STOPPED);
    set_always_available(&state, true);
    let via = crate::server::ReactiveAuthVia::FullAuthKey;

    for (id, reply, priority) in [("req-ws-work", None, None), ("req-ws-urgent", None, Some("urgent")), ("req-ws-note", Some("none"), None)] {
        let held = hold_with(&state, "ag-wanted-stopped", via, &sender_of("ag-wanted-stopped"), "work for you", id, reply, priority).await.expect("held");
        assert_eq!(held["held"], true, "{held}");
        assert!(held.get("starting").is_none() && held.get("starts_in_s").is_none(), "nothing is starting: {held}");
        assert!(held["error"].as_str().unwrap().contains("stopped on purpose"), "{held}");
    }
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(desired_of(&state, &block).await.as_deref(), Some("stopped"), "the messages left it stopped");
    assert!(!state.reactive_handler.has_uid_registration("ag-wanted-stopped"));
}

/// A Fleet row says "stopped" from the block's own record, so every write of it reaches the open windows: an agent
/// that was idle already changes nothing else when it is stopped.
#[tokio::test]
async fn the_open_windows_are_told_when_an_agent_is_stopped_or_wanted_running() {
    use crate::server::app_api::agent_attach::{set_desired, set_stopped_by_agentmux, DESIRED_RUNNING, DESIRED_STOPPED};
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = seed_agent_block(&state, &tabs[0], "ag-told").await;
    let mut window = state.event_bus.register_ws("told-conn", &tabs[0]);
    let mut told = || {
        let mut last = None;
        while let Ok(frame) = window.priority.try_recv() {
            if frame["eventtype"] == "waveobj:update" && frame["oref"] == format!("block:{block}") {
                last = frame["data"]["obj"]["meta"]["agent:desired"].as_str().map(str::to_string);
            }
        }
        last
    };
    set_desired(&state, &block, DESIRED_STOPPED);
    assert_eq!(told().as_deref(), Some("stopped"));
    set_desired(&state, &block, DESIRED_RUNNING);
    assert_eq!(told().as_deref(), Some("running"));
    set_stopped_by_agentmux(&state, &block, "idle with no view");
    assert_eq!(told().as_deref(), Some("stopped"));
}

/// A stop AgentMux made by itself is not one somebody chose: a message starts that agent again. A stop
/// somebody makes after it is chosen, and keeps the message waiting.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_starts_an_agent_the_idle_sweep_stopped() {
    use crate::server::app_api::agent_attach::{set_desired, set_stopped_by_agentmux, stopped_on_purpose, DESIRED_STOPPED};
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = seed_agent_block(&state, &tabs[0], "ag-idle-wake").await;
    dispatch_apply(&state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: block.clone() }).await;
    crate::backend::agent_state::test_support::register_quiet(&block, 1000);
    // A window under a millisecond: the first sweep finds it expired.
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert(crate::server::agent_lifecycle::META_IDLE_STOP_MINUTES.to_string(), serde_json::json!(0.00001));
    crate::server::service::update_object_meta(&state.mstore, &format!("block:{block}"), &meta).unwrap();
    set_always_available(&state, true);
    let via = crate::server::ReactiveAuthVia::FullAuthKey;
    let chosen = |state: &AppState| stopped_on_purpose(&state.mstore.get::<crate::backend::obj::Block>(&block).unwrap().unwrap());

    assert_eq!(crate::server::agent_lifecycle::sweep_once(&state).await, 1);
    assert_eq!(desired_of(&state, &block).await.as_deref(), Some("stopped"), "a restart does not resume it");
    assert!(!chosen(&state));

    set_desired(&state, &block, DESIRED_STOPPED);
    assert!(chosen(&state));
    let held = hold_as(&state, "ag-idle-wake", via, &sender_of("ag-idle-wake"), "work", "req-iw-chosen").await.expect("held");
    assert!(held.get("starting").is_none() && held["error"].as_str().unwrap().contains("stopped on purpose"), "{held}");

    set_stopped_by_agentmux(&state, &block, "idle with no view");
    let held = hold_as(&state, "ag-idle-wake", via, &sender_of("ag-idle-wake"), "more work", "req-iw-limits").await.expect("held");
    assert_eq!(held["starting"], true, "{held}");
    crate::backend::blockcontroller::delete_controller(&block);
}

/// A parked agent block stopped by AgentMux itself, or by a person with `by_agentmux` false.
async fn stopped_agent(state: &AppState, tab: &str, uid: &str, by_agentmux: bool) -> String {
    use crate::server::app_api::agent_attach::{set_desired, set_stopped_by_agentmux, DESIRED_STOPPED};
    let block = seed_agent_block(state, tab, uid).await;
    dispatch_apply(state, Command::ParkBlock { tab_id: tab.to_string(), block_id: block.clone() }).await;
    if by_agentmux {
        set_stopped_by_agentmux(state, &block, "idle with no view");
    } else {
        set_desired(state, &block, DESIRED_STOPPED);
    }
    block
}

/// Only what AgentMux stopped by itself stays subscribed at the relay, and nothing when agents do not stay available.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_an_agent_agentmux_stopped_is_still_listened_for() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    stopped_agent(&state, &tabs[0], "ag-asleep", true).await;
    stopped_agent(&state, &tabs[0], "ag-chosen", false).await;
    // A duplicate pane of it, closed as AgentMux closes one, is marked stopped by AgentMux. That does not undo the
    // person's stop.
    let closed = serde_json::json!({ "code": "open_in_other_pane" });
    let meta = serde_json::json!({ "view": "agent", "agentId": "ag-chosen", (crate::backend::blockcontroller::core::META_LAST_FAILURE): closed });
    let duplicate = seed_block(&state, &tabs[0], meta).await;
    crate::server::app_api::agent_attach::set_stopped_by_agentmux(&state, &duplicate, "duplicate pane");

    assert_eq!(sleeping_agents(&state), Some(vec!["ag-asleep".to_string()]));

    set_always_available(&state, false);
    assert_eq!(sleeping_agents(&state), Some(Vec::new()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_proven_lan_peer_starts_only_an_agent_agentmux_stopped() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    stopped_agent(&state, &tabs[0], "ag-lan-asleep", true).await;
    stopped_agent(&state, &tabs[0], "ag-lan-chosen", false).await;
    let from_lan = InjectionRequest { delivery_tier: Some("lan".into()), lan_verified: Some(true), source_agent: Some("peer".into()), ..Default::default() };

    assert!(may_start_sleeping(&state, &from_lan, "ag-lan-asleep"));
    assert!(!may_start_sleeping(&state, &from_lan, "ag-lan-chosen"), "stopped on purpose");
    assert!(!may_start_sleeping(&state, &InjectionRequest { lan_verified: None, ..from_lan.clone() }, "ag-lan-asleep"), "not proven");
    assert!(!may_start_sleeping(&state, &InjectionRequest { sig_verified: Some(false), ..from_lan.clone() }, "ag-lan-asleep"), "failed signature");
    assert!(!may_start_sleeping(&state, &InjectionRequest { unproven: true, ..from_lan }, "ag-lan-asleep"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_relayed_message_starts_an_agent_agentmux_stopped_and_waits_at_the_relay() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    let asleep = stopped_agent(&state, &tabs[0], "ag-relay-asleep", true).await;
    stopped_agent(&state, &tabs[0], "ag-relay-chosen", false).await;
    let notice = |target: &str| InjectionRequest { target_agent: target.into(), delivery_tier: Some("wan".into()), source_agent: Some("review-bot".into()), request_id: Some(format!("relay-{target}")), reagent_verified: Some(true), ..Default::default() };

    assert!(!wake_for_relayed(&state, &notice("ag-relay-chosen")), "stopped on purpose");
    assert!(!wake_for_relayed(&state, &InjectionRequest { reagent_verified: Some(false), ..notice("ag-relay-asleep") }), "failed signature");
    assert!(!wake_for_relayed(&state, &notice("ag-nowhere")));
    assert_eq!(desired_of(&state, &asleep).await.as_deref(), Some("stopped"), "none of those started it");

    assert!(wake_for_relayed(&state, &notice("ag-relay-asleep")));
    for _ in 0..100 {
        if state.reactive_handler.has_uid_registration("ag-relay-asleep") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(state.reactive_handler.has_uid_registration("ag-relay-asleep"), "it was started");
    assert!(!wake_for_relayed(&state, &notice("ag-relay-asleep")), "running now: the message is delivered as any other");
    crate::backend::blockcontroller::delete_controller(&asleep);
}

/// A message from the cloud to the agent `uid`, as the relay path builds one, before its sender's proof.
fn from_cloud(uid: &str) -> InjectionRequest {
    InjectionRequest { target_agent: uid.into(), delivery_tier: Some("wan".into()), source_agent: Some(sender_of(uid)), request_id: Some(format!("cloud-{uid}")), message: "work".into(), ..Default::default() }
}

fn signed_by_install(uid: &str, status: WanInstanceStatus) -> InjectionRequest {
    let instance = WanInstanceInfo { id: "i".repeat(26), label: "host~iiiiiiii".into(), status };
    InjectionRequest { wan_verified: Some(true), wan_instance: Some(instance), ..from_cloud(uid) }
}

/// Gives `req` to an agent AgentMux stopped by itself, in the order the relay path asks: whether it started the agent
/// (watched for 5 s), and what was kept here for it.
async fn relayed_to_sleeping(uid: &str, req: InjectionRequest) -> (bool, Vec<HeldJekt>) {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    let block = stopped_agent(&state, &tabs[0], uid, true).await;

    if !keep_for_sleeping(&state, &req) {
        wake_for_relayed(&state, &req);
    }

    let mut started = false;
    for _ in 0..50 {
        started = state.reactive_handler.has_uid_registration(uid);
        if started {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    if started {
        crate::backend::blockcontroller::delete_controller(&block);
    } else {
        assert_eq!(desired_of(&state, &block).await.as_deref(), Some("stopped"), "nothing started it");
    }
    (started, state.mstore.jekt_held_for_target(uid, 10).unwrap())
}

/// The one row kept for a message that starts nothing: kept for a day, still a message from the cloud.
fn kept_from_the_cloud(woken: bool, kept: Vec<HeldJekt>) -> HeldJekt {
    assert!(!woken, "it started the agent");
    assert_eq!(kept.len(), 1, "kept here, not given back to the relay");
    let row = kept.into_iter().next().unwrap();
    assert_eq!(row.delivery_tier, "wan", "replayed as from another machine, never as from this one");
    assert_eq!(row.expires_at_ms - row.sent_at_ms, agentmux_common::jekt_windows::HELD_TTL_MS);
    row
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_the_cloud_an_approved_install_of_the_persons_starts_the_agent() {
    let (woken, kept) = relayed_to_sleeping("ag-cloud-own", signed_by_install("ag-cloud-own", WanInstanceStatus::Approved)).await;
    assert!(woken, "it did not start the agent");
    // Kept too: if the start fails, the relay would drop it after 30 minutes.
    assert_eq!(kept.len(), 1);
}

/// Fails if the person's own words, or the reply it needs, are dropped by keeping it here instead of leaving it at the relay.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_the_cloud_an_own_message_a_row_cannot_hold_whole_wakes_the_agent_and_waits_at_the_relay() {
    use crate::backend::jekt_v2::{Delivery, Quoted};
    let quoted = |uid: &str, reply: &'static str| {
        let quote = (reply != "required").then(|| Box::new(Quoted { status: "unattested", typed: None, raw: None }));
        let v2 = Delivery { kind: "work", reply, priority: "normal", expires: None, due: None, quote, service: None, order: None, chain: None };
        InjectionRequest { v2: Some(v2), reply: (reply == "none").then(|| "none".to_string()), ..signed_by_install(uid, WanInstanceStatus::Approved) }
    };
    for (uid, reply) in [("ag-cloud-quoted", "optional"), ("ag-cloud-answer", "required")] {
        let (woken, kept) = relayed_to_sleeping(uid, quoted(uid, reply)).await;
        assert!(woken && kept.is_empty(), "{reply}: woken {woken}, kept {}", kept.len());
    }
    // One that asks no turn starts nothing, so only a copy here outlives the relay's 30 minutes.
    let (woken, kept) = relayed_to_sleeping("ag-cloud-note-quoted", quoted("ag-cloud-note-quoted", "none")).await;
    kept_from_the_cloud(woken, kept);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_the_cloud_a_signed_review_notice_starts_the_agent() {
    let (woken, kept) = relayed_to_sleeping("ag-cloud-review", InjectionRequest { reagent_verified: Some(true), ..from_cloud("ag-cloud-review") }).await;
    assert!(woken && kept.len() == 1);
}

/// Fails if senders that are not the person's own can fill an agent's hold, which would leave nobody able to wake it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_the_cloud_strangers_fill_only_a_small_share_of_the_hold() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    stopped_agent(&state, &tabs[0], "ag-cloud-full", true).await;
    let nth = |i: i64| InjectionRequest { request_id: Some(format!("s{i}")), message: format!("work {i}"), ..from_cloud("ag-cloud-full") };

    for i in 0..UNOWNED_PER_AGENT {
        assert!(keep_for_sleeping(&state, &nth(i)), "{i}");
    }
    assert!(!keep_for_sleeping(&state, &nth(UNOWNED_PER_AGENT)), "over the share it is given back, as before");
    let own = InjectionRequest { reply: Some("none".into()), message: "a note".into(), ..signed_by_install("ag-cloud-full", WanInstanceStatus::Approved) };
    assert!(keep_for_sleeping(&state, &own), "the person's own is still kept");
}

/// Fails if a stop removes the registration of a start made while it ran.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_leaves_the_registration_of_a_newer_start() {
    let state = test_state();
    state.reactive_handler.register_agent_full("ag-anew", "block-anew", None, 2, Some("ag-anew"), Some("ag-anew"), "registration.start").unwrap();

    crate::sagas::agent_teardown::forget_registration(&state, "block-anew", Some(1));
    assert!(state.reactive_handler.has_uid_registration("ag-anew"), "the newer start's");

    crate::sagas::agent_teardown::forget_registration(&state, "block-anew", Some(2));
    assert!(!state.reactive_handler.has_uid_registration("ag-anew"), "the stopped run's own");
}

/// Fails if a kept review notice is replayed as unproven.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_the_cloud_a_review_notice_that_is_kept_replays_as_verified() {
    let req = InjectionRequest { reagent_verified: Some(true), reagent_key_id: Some("reagent-v1".into()), reply: Some("none".into()), ..from_cloud("ag-cloud-note") };
    let (woken, kept) = relayed_to_sleeping("ag-cloud-note", req).await;
    let row = kept_from_the_cloud(woken, kept);
    assert_eq!(crate::backend::reactive::held_request::request_from_held(&row).reagent_verified, Some(true));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_the_cloud_an_unsigned_message_starts_nothing_and_is_kept() {
    let (woken, kept) = relayed_to_sleeping("ag-cloud-unsigned", from_cloud("ag-cloud-unsigned")).await;
    let row = kept_from_the_cloud(woken, kept);
    assert_eq!(crate::backend::reactive::held_request::request_from_held(&row).wan_verified, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_the_cloud_a_new_install_starts_nothing_and_is_kept() {
    let (woken, kept) = relayed_to_sleeping("ag-cloud-new", signed_by_install("ag-cloud-new", WanInstanceStatus::New)).await;
    let back = crate::backend::reactive::held_request::request_from_held(&kept_from_the_cloud(woken, kept));
    assert_eq!(back.wan_instance.map(|i| i.status), Some(WanInstanceStatus::New), "still a new install, not an approved one");
}

/// A note asks no turn, so nothing would start the agent before the relay dropped it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_the_cloud_a_note_of_the_persons_own_is_kept() {
    let note = InjectionRequest { reply: Some("none".into()), ..signed_by_install("ag-cloud-note", WanInstanceStatus::Approved) };
    let (woken, kept) = relayed_to_sleeping("ag-cloud-note", note).await;
    let back = crate::backend::reactive::held_request::request_from_held(&kept_from_the_cloud(woken, kept));
    assert_eq!(back.wan_instance.map(|i| i.status), Some(WanInstanceStatus::Approved));
}

/// The row of a sender that is not an approved install records it too, also when the message asked for no reply.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_the_cloud_a_new_installs_note_keeps_who_sent_it() {
    let note = InjectionRequest { reply: Some("none".into()), ..signed_by_install("ag-cloud-new-note", WanInstanceStatus::New) };
    let (woken, kept) = relayed_to_sleeping("ag-cloud-new-note", note).await;
    let back = crate::backend::reactive::held_request::request_from_held(&kept_from_the_cloud(woken, kept));
    assert_eq!(back.wan_instance.map(|i| i.status), Some(WanInstanceStatus::New));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_the_cloud_another_persons_agent_starts_nothing_and_is_kept() {
    // A signature that holds for an install this account does not list.
    let req = InjectionRequest { wan_verified: Some(true), ..from_cloud("ag-cloud-other") };
    let (woken, kept) = relayed_to_sleeping("ag-cloud-other", req).await;
    kept_from_the_cloud(woken, kept);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_the_cloud_a_failed_check_starts_nothing_and_is_not_kept() {
    // A held copy would come back as merely unsigned, so it goes the way it did.
    let req = InjectionRequest { reagent_verified: Some(false), ..from_cloud("ag-cloud-failed") };
    let (woken, kept) = relayed_to_sleeping("ag-cloud-failed", req).await;
    assert!(!woken && kept.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn over_the_lan_the_persons_own_computer_starts_the_agent_and_another_persons_never_does() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    stopped_agent(&state, &tabs[0], "ag-lan-who", true).await;
    let own = InjectionRequest { delivery_tier: Some("lan".into()), lan_verified: Some(true), source_agent: Some("peer".into()), ..Default::default() };
    let theirs = InjectionRequest {
        lan_person: Some(LanPerson { id: "acct:0123456789abcdef".into(), name: "Someone".into(), handle: "someone".into(), relation: OriginRelation::Other, paired: true }),
        ..own.clone()
    };

    assert!(may_start_sleeping(&state, &own, "ag-lan-who"));
    assert!(!may_start_sleeping(&state, &theirs, "ag-lan-who"), "another person's computer");
}

/// The agent `id` named `name`, which need not be its id, with a pane block of its own in `tab_id`.
async fn seed_named(state: &AppState, tab_id: &str, id: &str, name: &str) -> String {
    let block = seed_block(state, tab_id, serde_json::json!({ "view": "agent", "agentId": id })).await;
    let mut def = crate::backend::storage::agents::test_agent_def(id, name, "claude", "agent", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    let mut instance = crate::backend::storage::agents::test_agent_instance(id, id, &block, 1000);
    instance.session_id = "sess".to_string();
    state.mstore.instance_create(&instance).unwrap();
    block
}

/// "Job-Noa-2" reaches the pane of the agent now named "Job Noa 2". One renamed from it still has the id `job-noa-2`: a
/// job's message by that name neither starts it nor counts as one for a stopped agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_by_a_name_a_pane_answers_to_leaves_the_agent_with_that_id_alone() {
    use crate::server::app_api::agent_attach::{set_desired, DESIRED_STOPPED};
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let old = seed_named(&state, &tabs[0], "job-noa-2", "Old Noa").await;
    let new = seed_named(&state, &tabs[0], "job-noa-2-2", "Job Noa 2").await;
    dispatch_apply(&state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: old.clone() }).await;
    state.reactive_handler.register_agent_full("Job Noa 2", &new, None, 0, Some("job-noa-2-2"), Some("job-noa-2-2"), "test").unwrap();

    start_stopped_local_target(&state, "Job-Noa-2", "job:noa").await;
    assert!(!state.reactive_handler.has_uid_registration("job-noa-2"), "the job's message goes to the pane that answers");

    set_desired(&state, &old, DESIRED_STOPPED);
    let job = InjectionRequest {
        target_agent: "Job-Noa-2".to_string(),
        message: "m".to_string(),
        source_agent: Some("drone".to_string()),
        drone_run: Some(Box::new(crate::backend::reactive::types::DroneRun { job_run_id: "j-noa".to_string(), ..Default::default() })),
        ..Default::default()
    };
    assert!(!misses_a_stopped_agent(&state, &job), "the agent it reaches was not stopped");
}

#[test]
fn an_agent_a_prompt_waits_for_is_started_again_now_and_then() {
    assert!(start_again_due(None, true), "AgentMux stopped it, so nothing else brings it back");
    assert!(!start_again_due(None, false), "it may be coming back by itself");
    for sleeping in [true, false] {
        assert!(!start_again_due(Some(START_AGAIN_EVERY / 2), sleeping));
        assert!(start_again_due(Some(START_AGAIN_EVERY), sleeping));
    }
}

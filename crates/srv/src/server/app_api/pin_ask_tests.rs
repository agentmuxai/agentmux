// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent's ask to change a pin: nothing changes without the person's click on the card, and the click changes exactly what the
//! card showed (`pin_ask.rs`).

use super::*;
use crate::backend::storage::lan_peer_pin_installs::PinInstall;
use crate::server::reactive::lan_continuity;

fn asker() -> Asker {
    Asker { slug: "fenn".into(), name: "Fenn".into(), block_id: "pane-1".into() }
}

fn request(v: Value) -> AskRequest {
    serde_json::from_value(v).unwrap()
}

fn now() -> u64 {
    agentmux_common::time::now_ms_u64()
}

async fn rpc(state: &AppState, ctx: Option<RpcContext>, command: &'static str, data: Value) -> (String, Option<Value>) {
    let (engine, mut rx) = WshRpcEngine::new();
    super::super::pins::register(&engine, state);
    if let Some(ctx) = ctx {
        engine.set_rpc_context(ctx);
    }
    engine.handle_message(RpcMessage { command: command.into(), reqid: "r".into(), data: Some(data), ..Default::default() });
    let resp = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv()).await.unwrap().unwrap();
    (resp.error, resp.data)
}

async fn window(state: &AppState, id: &str, allow: bool) -> (String, Option<Value>) {
    rpc(state, Some(RpcContext::operator_for_tests()), COMMAND_PINS_ASK_ANSWER, json!({ "id": id, "allow": allow })).await
}

/// A name pinned to `old`, bound to an old install, with `new` refused for it under another install's certificate.
fn seed(state: &AppState, name: &str, old: &str, new: &str) {
    state.mstore.lan_peer_pubkey_pin_get_or_set(name, old).unwrap();
    let install = PinInstall { instance_id: "2vb2zq0000000000".into(), host_hint: "charlie".into() };
    assert!(state.mstore.lan_pin_bind(name, old, &install, 1).unwrap());
    refuse_key(name, new);
}

fn refuse_key(name: &str, key: &str) {
    let cert = agentmux_common::jekt_sign::WanKeyRecord {
        instance_id: "iavk4jc000000000".into(),
        agent_id: name.into(),
        channel: "lan".into(),
        key_fp: String::new(),
        instance_pubkey: String::new(),
        agent_pubkey: String::new(),
        host_hint: "charlie".into(),
        issued_at: 1,
        cert_sig: String::new(),
    };
    lan_refusals::pin_mismatch_with(name, key, Some(cert), Some("the install that vouched for the pin did not vouch for this key".into()));
}

fn move_req(name: &str, shown: &str) -> AskRequest {
    request(json!({ "change": "move", "kind": "lan", "agent_id": name, "expect": fingerprint(shown), "reason": "charlie now runs the stable install" }))
}

fn waiting(name: &str) -> Vec<PinAsk> {
    asks().list(now()).into_iter().filter(|a| a.agent_id == name).collect()
}

fn pinned(state: &AppState, name: &str) -> Option<String> {
    state.mstore.lan_peer_pubkey_pin_load(name).unwrap()
}

#[tokio::test]
async fn a_request_with_no_agent_token_is_refused() {
    let state = crate::server::tests::test_state();
    let refused = asker_named(&state, None, "no agent token").err().expect("refused");
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn only_the_window_answers_an_ask_and_an_agent_cannot_forget_without_one() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinask-a", "key-a", "key-b");
    let Value::Object(out) = ask(&state, &asker(), &move_req("pinask-a", "key-b"), now()).unwrap() else { panic!("object") };
    assert_eq!(out["status"], "asked");
    let id = waiting("pinask-a")[0].id.clone();
    let body = json!({ "id": id, "allow": true });
    let agent = || Some(RpcContext { agent_id: "AgentX".into(), ..Default::default() });
    for ctx in [None, agent()] {
        for command in [COMMAND_PINS_ASK_ANSWER, COMMAND_PINS_ASKS] {
            let (err, _) = rpc(&state, ctx.clone(), command, body.clone()).await;
            assert!(err.starts_with("FORBIDDEN"), "{command}: {err}");
        }
    }
    assert_eq!(pinned(&state, "pinask-a").as_deref(), Some("key-a"), "no card was answered, so nothing moved");
    assert_eq!(waiting("pinask-a").len(), 1, "and the ask still waits for the person");
    let (err, _) = rpc(&state, agent(), crate::backend::rpc_types::COMMAND_PINS_FORGET, json!({ "kind": "lan", "agent_id": "pinask-a" })).await;
    assert!(err.starts_with("FORBIDDEN"), "forget without a card stays the window's: {err}");
}

#[tokio::test]
async fn the_card_is_built_from_srvs_record_of_the_pin_and_nothing_moves_until_the_click() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinask-b", "key-a", "key-b");
    ask(&state, &asker(), &move_req("pinask-b", "key-b"), now()).unwrap();
    let card = waiting("pinask-b").remove(0);
    assert_eq!((card.change.as_str(), card.kind.as_str(), card.channel.as_str()), ("move", "lan", ""));
    assert_eq!((card.from.as_str(), card.to.as_str()), (fingerprint("key-a").as_str(), fingerprint("key-b").as_str()));
    assert_eq!(card.from_install, label("charlie", "2vb2zq0000000000"));
    assert_eq!(card.to_install, label("charlie", "iavk4jc000000000"));
    assert_eq!((card.agent.as_str(), card.asker_id.as_str(), card.block_id.as_str()), ("Fenn", "fenn", "pane-1"));
    assert_eq!(pinned(&state, "pinask-b").as_deref(), Some("key-a"));
    // Asking again with the same arguments is the same ask: the card is not rewritten, and the person is not asked twice.
    let again = ask(&state, &asker(), &move_req("pinask-b", "key-b"), now()).unwrap();
    assert_eq!(again["status"], "asked");
    assert_eq!(waiting("pinask-b").len(), 1);
    assert_eq!(waiting("pinask-b")[0].id, card.id);
}

#[tokio::test]
async fn allowing_moves_exactly_the_named_pin_once_and_the_log_names_the_agent_and_the_person() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinask-c", "key-a", "key-b");
    seed(&state, "pinask-c-other", "key-x", "key-y");
    ask(&state, &asker(), &move_req("pinask-c", "key-b"), now()).unwrap();
    let id = waiting("pinask-c")[0].id.clone();
    let (err, data) = window(&state, &id, true).await;
    assert_eq!(err, "");
    assert_eq!(data.unwrap()["outcome"], "changed");
    assert_eq!(pinned(&state, "pinask-c").as_deref(), Some("key-b"));
    assert_eq!(pinned(&state, "pinask-c-other").as_deref(), Some("key-x"), "no other pin moved");
    let logged = lan_continuity::AUDITED.lock().unwrap().iter().find(|e| e["agent"] == "pinask-c" && e["action"] == "adopt").cloned().expect("logged");
    assert_eq!((logged["by"].as_str(), logged["confirmed_by"].as_str()), (Some("fenn"), Some("person")), "{logged}");
    assert_eq!(logged["from"], fingerprint("key-a"));
    assert_eq!(logged["to"], fingerprint("key-b"));
    // One click is one change: a second click on the same card finds nothing, and the asking agent is told it was allowed.
    let (err, data) = window(&state, &id, true).await;
    assert_eq!(err, "");
    assert_eq!(data.unwrap()["outcome"], "gone");
    let told = ask(&state, &asker(), &move_req("pinask-c", "key-b"), now()).unwrap();
    assert_eq!(told["status"], "allowed");
    assert!(waiting("pinask-c").is_empty());
}

#[tokio::test]
async fn dont_allow_leaves_the_pin_and_the_same_ask_is_not_repeated_at_once() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinask-d", "key-a", "key-b");
    ask(&state, &asker(), &move_req("pinask-d", "key-b"), now()).unwrap();
    let id = waiting("pinask-d")[0].id.clone();
    let (err, data) = window(&state, &id, false).await;
    assert_eq!(err, "");
    assert_eq!(data.unwrap()["outcome"], "declined");
    assert_eq!(pinned(&state, "pinask-d").as_deref(), Some("key-a"));
    let told = ask(&state, &asker(), &move_req("pinask-d", "key-b"), now()).unwrap();
    assert_eq!(told["status"], "declined");
    assert!(waiting("pinask-d").is_empty(), "a no is not asked again at once");
    let by_person = lan_continuity::AUDITED.lock().unwrap().iter().any(|e| e["agent"] == "pinask-d" && e["action"] != "first-pin");
    assert!(!by_person, "nothing was logged as a pin change");
}

#[tokio::test]
async fn an_ask_nobody_answers_is_a_no_and_a_late_click_changes_nothing() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinask-e", "key-a", "key-b");
    let long_ago = now() - OPEN_MS - 1_000;
    // Asked when the ten minutes were already over by now.
    let card = PinAsk {
        id: "expired-card".into(),
        change: "move".into(),
        kind: "lan".into(),
        agent_id: "pinask-e".into(),
        channel: String::new(),
        from: fingerprint("key-a"),
        from_install: String::new(),
        to: fingerprint("key-b"),
        to_install: String::new(),
        reason: "charlie moved".into(),
        agent: "Fenn".into(),
        asker_id: "fenn".into(),
        block_id: "pane-1".into(),
        requested_ms: long_ago,
    };
    asks().ask(card, long_ago);
    let id = "expired-card".to_string();
    assert!(waiting("pinask-e").is_empty(), "it ended with the time");
    let (err, data) = window(&state, &id, true).await;
    assert_eq!(err, "");
    assert_eq!(data.unwrap()["outcome"], "gone");
    assert_eq!(pinned(&state, "pinask-e").as_deref(), Some("key-a"));
}

#[tokio::test]
async fn an_agent_cannot_change_what_the_card_showed_after_it_was_shown() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinask-f", "key-a", "key-b");
    ask(&state, &asker(), &move_req("pinask-f", "key-b"), now()).unwrap();
    let shown = waiting("pinask-f")[0].id.clone();

    // A different change for the same pin replaces the ask under a new id; a click on the old card answers nothing.
    let forget = request(json!({ "change": "forget", "kind": "lan", "agent_id": "pinask-f", "expect": fingerprint("key-a"), "reason": "start over" }));
    ask(&state, &asker(), &forget, now()).unwrap();
    let now_shown = waiting("pinask-f");
    assert_eq!(now_shown.len(), 1);
    assert_ne!(now_shown[0].id, shown);
    let (err, data) = window(&state, &shown, true).await;
    assert_eq!((err.as_str(), data.unwrap()["outcome"].as_str()), ("", Some("gone")));
    assert_eq!(pinned(&state, "pinask-f").as_deref(), Some("key-a"), "the old card's click changed nothing");

    // A click on a made-up id changes nothing either.
    let (err, data) = window(&state, "not-an-ask", true).await;
    assert_eq!((err.as_str(), data.unwrap()["outcome"].as_str()), ("", Some("gone")));
    assert_eq!(waiting("pinask-f").len(), 1);
}

#[tokio::test]
async fn a_click_after_what_was_refused_changed_moves_nothing() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinask-g", "key-a", "key-b");
    ask(&state, &asker(), &move_req("pinask-g", "key-b"), now()).unwrap();
    let id = waiting("pinask-g")[0].id.clone();
    // Another key is shown for the name before the person clicks: the key the card named is not the one refused now.
    refuse_key("pinask-g", "key-c");
    let (err, _) = window(&state, &id, true).await;
    assert!(err.contains("has changed since the list"), "{err}");
    assert_eq!(pinned(&state, "pinask-g").as_deref(), Some("key-a"));
    assert!(waiting("pinask-g").is_empty(), "the ask is spent, so the agent can ask again about what is refused now");
    // And the pin moving another way first ends the ask: the card is not about the pin that is held now.
    ask(&state, &asker(), &move_req("pinask-g", "key-c"), now()).unwrap();
    let id = waiting("pinask-g")[0].id.clone();
    state.mstore.lan_peer_pubkey_pin_replace("pinask-g", "key-z").unwrap();
    let (err, _) = window(&state, &id, true).await;
    assert!(err.contains("not the one the card showed"), "{err}");
    assert_eq!(pinned(&state, "pinask-g").as_deref(), Some("key-z"));
}

#[tokio::test]
async fn forgetting_needs_the_card_and_the_person_and_forgets_only_that_pin() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinask-h", "key-a", "key-b");
    seed(&state, "pinask-h-other", "key-x", "key-y");
    // The agent must name the pin it saw.
    let wrong = request(json!({ "change": "forget", "kind": "lan", "agent_id": "pinask-h", "expect": fingerprint("key-q"), "reason": "stale" }));
    assert!(ask(&state, &asker(), &wrong, now()).unwrap_err().message.contains("not the one named"));
    let right = request(json!({ "change": "forget", "kind": "lan", "agent_id": "pinask-h", "expect": fingerprint("key-a"), "reason": "stale" }));
    ask(&state, &asker(), &right, now()).unwrap();
    assert_eq!(pinned(&state, "pinask-h").as_deref(), Some("key-a"), "asking forgets nothing");
    let id = waiting("pinask-h")[0].id.clone();
    let (err, data) = window(&state, &id, true).await;
    assert_eq!((err.as_str(), data.unwrap()["outcome"].as_str()), ("", Some("changed")));
    assert_eq!(pinned(&state, "pinask-h"), None);
    assert_eq!(pinned(&state, "pinask-h-other").as_deref(), Some("key-x"));
    let logged = lan_continuity::AUDITED.lock().unwrap().iter().find(|e| e["agent"] == "pinask-h" && e["action"] == "forget").cloned().expect("logged");
    assert_eq!((logged["by"].as_str(), logged["confirmed_by"].as_str()), (Some("fenn"), Some("person")));
}

#[tokio::test]
async fn a_request_that_does_not_fit_what_srv_holds_is_refused_before_anyone_is_asked() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinask-i", "key-a", "key-b");
    let refused = |v: Value| ask(&state, &asker(), &request(v), now()).unwrap_err().message;
    let base = |extra: Value| {
        let mut v = json!({ "change": "move", "kind": "lan", "agent_id": "pinask-i", "expect": fingerprint("key-b"), "reason": "charlie moved" });
        for (k, val) in extra.as_object().unwrap() {
            v[k] = val.clone();
        }
        v
    };
    assert!(refused(base(json!({ "reason": "   " }))).contains("needs a reason"));
    assert!(refused(base(json!({ "reason": "x".repeat(MAX_REASON + 1) }))).contains("at most"));
    assert!(refused(base(json!({ "expect": fingerprint("key-other") }))).contains("has changed since the list"), "what the agent saw is not what is refused");
    assert!(refused(base(json!({ "expect": null }))).contains("say which key"));
    assert!(refused(base(json!({ "change": "delete" }))).contains("move or forget"));
    assert!(refused(base(json!({ "kind": "usb" }))).contains("unknown kind"));
    assert!(refused(base(json!({ "channel": "stable" }))).contains("no channel"));
    assert!(refused(base(json!({ "kind": "wan" }))).contains("needs its channel"));
    assert!(refused(base(json!({ "agent_id": "pinask-nobody" }))).contains("no lan pin"));
    assert!(waiting("pinask-i").is_empty(), "none of them asked the person");
    // A pane to show the card in is needed.
    let paneless = Asker { block_id: String::new(), ..asker() };
    let message = ask(&state, &paneless, &request(base(json!({}))), now()).unwrap_err().message;
    assert!(message.contains("no open pane"), "{message}");
}

#[test]
fn a_reason_is_one_line_of_plain_text() {
    assert_eq!(clean_reason("charlie\nnow runs\t the   stable install\u{7}").unwrap(), "charlie now runs the stable install");
}

#[tokio::test]
async fn another_agents_yes_is_not_told_to_an_agent_that_asked_for_something_else() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinask-j", "key-a", "key-b");
    ask(&state, &asker(), &move_req("pinask-j", "key-b"), now()).unwrap();
    let id = waiting("pinask-j")[0].id.clone();
    let (err, _) = window(&state, &id, true).await;
    assert_eq!(err, "");
    // The asking agent is told it was allowed.
    assert_eq!(ask(&state, &asker(), &move_req("pinask-j", "key-b"), now()).unwrap()["status"], "allowed");
    // The same agent naming another key, and another agent naming the same key, are not: nothing is refused for the name now.
    let other_key = ask(&state, &asker(), &move_req("pinask-j", "key-z"), now()).unwrap_err().message;
    assert!(other_key.contains("no other key has been shown"), "{other_key}");
    let other_agent = Asker { slug: "korp".into(), name: "Korp".into(), block_id: "pane-2".into() };
    let told = ask(&state, &other_agent, &move_req("pinask-j", "key-b"), now()).unwrap_err().message;
    assert!(told.contains("no other key has been shown"), "{told}");
}

#[tokio::test]
async fn two_agents_each_get_their_own_card_and_the_person_answering_one_ends_both() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinask-k", "key-a", "key-b");
    let korp = Asker { slug: "korp".into(), name: "Korp".into(), block_id: "pane-2".into() };
    ask(&state, &asker(), &move_req("pinask-k", "key-b"), now()).unwrap();
    ask(&state, &korp, &move_req("pinask-k", "key-b"), now()).unwrap();
    let cards = waiting("pinask-k");
    assert_eq!(cards.len(), 2);
    assert_eq!(cards.iter().map(|c| (c.agent.as_str(), c.block_id.as_str())).collect::<Vec<_>>(), vec![("Fenn", "pane-1"), ("Korp", "pane-2")]);
    let (err, data) = window(&state, &cards[0].id, true).await;
    assert_eq!((err.as_str(), data.unwrap()["outcome"].as_str()), ("", Some("changed")));
    assert_eq!(pinned(&state, "pinask-k").as_deref(), Some("key-b"));
    assert!(waiting("pinask-k").is_empty(), "the pin changed, so the other agent's card for it is gone too");
}

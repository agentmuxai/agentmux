// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent's ask to change a pin goes to the super agent's review and the person's countdown, and what ends it changes exactly what
//! was shown (`pin_ask.rs`, `pin_review.rs`, `pin_checks.rs`).

use std::time::Duration;

use super::*;
use crate::backend::sensitive_requests::{self as requests, Status};
use crate::backend::storage::lan_peer_pin_installs::PinInstall;
use crate::sagas::sensitive_window as window;
use crate::server::reactive::lan_cause::HostSays;
use crate::server::reactive::lan_continuity;

fn asker(slug: &str) -> Asker {
    Asker { uid: format!("uid-{slug}"), slug: slug.into(), name: slug.to_uppercase(), block_id: "pane-1".into() }
}

fn fenn() -> Asker {
    asker("fenn")
}

fn request(v: Value) -> AskRequest {
    serde_json::from_value(v).unwrap()
}

fn now() -> i64 {
    agentmux_common::time::now_ms()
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

fn forget_req(name: &str, pinned_key: &str) -> AskRequest {
    request(json!({ "change": "forget", "kind": "lan", "agent_id": name, "expect": fingerprint(pinned_key), "reason": "start over" }))
}

fn pinned(state: &AppState, name: &str) -> Option<String> {
    state.mstore.lan_peer_pubkey_pin_load(name).unwrap()
}

/// The sensitive request an ask filed, by its id in the answer.
fn filed(answer: &Value) -> requests::Request {
    requests::registry().get(answer["request_id"].as_str().expect("a request id")).expect("the request exists")
}

/// The super agent approves, and the countdown runs for `window_ms`.
fn approve_and_count_down(state: &AppState, id: &str, window_ms: u64) {
    crate::sagas::sensitive_runners::register_all();
    requests::registry().approve(id, "boss", now()).unwrap();
    window::open(state, id, Duration::from_millis(window_ms)).unwrap();
}

/// Waits until the countdown has ended one way or another, and says how.
async fn ended(id: &str) -> String {
    for _ in 0..400 {
        if let Some(v) = window::status(id) {
            if !matches!(v.status, "pending" | "proceeding") {
                return v.status.to_string();
            }
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the countdown of {id} never ended");
}

fn logged(agent: &str, action: &str) -> Value {
    lan_continuity::AUDITED.lock().unwrap().iter().find(|e| e["agent"] == agent && e["action"] == action).cloned().unwrap_or_else(|| panic!("no {action} logged for {agent}"))
}

#[tokio::test]
async fn a_request_with_no_agent_token_is_refused() {
    let state = crate::server::tests::test_state();
    let refused = asker_named(&state, None, "no agent token").err().expect("refused");
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_ask_is_filed_for_review_from_srvs_own_record_and_nothing_moves() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinrev-a", "key-a", "key-b");
    let first = ask(&state, &fenn(), &move_req("pinrev-a", "key-b"), now()).await.unwrap();
    assert_eq!(first["status"], "in_review", "{first}");
    let r = filed(&first);
    assert_eq!((r.op.as_str(), r.status), ("sender_key_repin", Status::Asked));
    let want = [("agent", "pinrev-a".to_string()), ("pin", "lan".to_string()), ("from", fingerprint("key-a")), ("to", fingerprint("key-b"))];
    assert_eq!(r.facts, want.into_iter().map(|(k, v)| (k.to_string(), v)).collect(), "only srv's own record is a fact");
    assert_eq!(r.reason, "charlie now runs the stable install", "the agent's own words are only the reason");
    assert_eq!(pinned(&state, "pinrev-a").as_deref(), Some("key-a"), "filing moves nothing");
    // The same call again asks where the same request stands: no second request is made.
    let again = ask(&state, &fenn(), &move_req("pinrev-a", "key-b"), now()).await.unwrap();
    assert_eq!((again["status"].as_str(), again["request_id"].as_str()), (Some("in_review"), first["request_id"].as_str()));
    assert_eq!(requests::registry().open_matching("sender_key_repin", "agent", "pinrev-a").len(), 1);
    // The pins screen says a change is under review, with the request's id.
    let (engine, mut rx) = WshRpcEngine::new();
    super::super::pins::register(&engine, &state);
    engine.set_rpc_context(RpcContext::operator_for_tests());
    engine.handle_message(RpcMessage { command: crate::backend::rpc_types::COMMAND_PINS_LIST.into(), reqid: "r".into(), data: Some(json!({})), ..Default::default() });
    let list = tokio::time::timeout(Duration::from_secs(10), rx.recv()).await.unwrap().unwrap().data.unwrap();
    let pin = list["lan"].as_array().unwrap().iter().find(|p| p["agent_id"] == "pinrev-a").unwrap().clone();
    assert_eq!(pin["review_id"], first["request_id"]);
}

#[tokio::test]
async fn an_unvetoed_countdown_moves_the_pin_and_the_log_names_who_asked_who_approved_and_that_it_ended() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinrev-b", "key-a", "key-b");
    seed(&state, "pinrev-b-other", "key-x", "key-y");
    let first = ask(&state, &fenn(), &move_req("pinrev-b", "key-b"), now()).await.unwrap();
    let id = first["request_id"].as_str().unwrap().to_string();
    approve_and_count_down(&state, &id, 30);
    assert_eq!(ended(&id).await, "done");
    assert_eq!(pinned(&state, "pinrev-b").as_deref(), Some("key-b"));
    assert_eq!(pinned(&state, "pinrev-b-other").as_deref(), Some("key-x"), "no other pin moved");
    let entry = logged("pinrev-b", "adopt");
    assert_eq!((entry["by"].as_str(), entry["approved_by"].as_str(), entry["countdown"].as_str()), (Some("fenn"), Some("boss"), Some("ended")), "{entry}");
    assert_eq!((&entry["from"], &entry["to"]), (&json!(fingerprint("key-a")), &json!(fingerprint("key-b"))));
    assert!(entry.get("confirmed_by").is_none(), "the person confirmed nothing: they did not veto");
    // The agent's next call is told it was allowed, though the pin has moved and there is no refused key to describe now.
    assert_eq!(ask(&state, &fenn(), &move_req("pinrev-b", "key-b"), now()).await.unwrap()["status"], "allowed");
}

#[tokio::test]
async fn a_veto_keeps_the_pin_is_logged_as_the_persons_and_the_agent_is_told_it_was_declined() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinrev-c", "key-a", "key-b");
    let first = ask(&state, &fenn(), &move_req("pinrev-c", "key-b"), now()).await.unwrap();
    let id = first["request_id"].as_str().unwrap().to_string();
    approve_and_count_down(&state, &id, 600_000);
    let seen = ask(&state, &fenn(), &move_req("pinrev-c", "key-b"), now()).await.unwrap();
    assert_eq!(seen["status"], "countdown", "{seen}");
    assert!(seen["seconds_left"].as_i64().unwrap() > 0);
    assert_eq!(window::veto(&state, &id), "vetoed");
    assert_eq!(pinned(&state, "pinrev-c").as_deref(), Some("key-a"));
    let entry = logged("pinrev-c", "vetoed");
    assert_eq!((entry["by"].as_str(), entry["approved_by"].as_str(), entry["vetoed_by"].as_str()), (Some("fenn"), Some("boss"), Some("person")), "{entry}");
    let told = ask(&state, &fenn(), &move_req("pinrev-c", "key-b"), now()).await.unwrap();
    assert_eq!((told["status"].as_str(), told["reason"].as_str()), (Some("declined"), Some("the person stopped it")));
    assert!(told["retry_after_seconds"].as_i64().unwrap() > 0, "not asked again for a while: {told}");
}

#[tokio::test]
async fn the_super_agent_saying_no_is_declined_with_its_reason() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinrev-d", "key-a", "key-b");
    let first = ask(&state, &fenn(), &move_req("pinrev-d", "key-b"), now()).await.unwrap();
    requests::registry().deny(first["request_id"].as_str().unwrap(), "boss", "no sign that the install moved", now()).unwrap();
    let told = ask(&state, &fenn(), &move_req("pinrev-d", "key-b"), now()).await.unwrap();
    assert_eq!((told["status"].as_str(), told["reason"].as_str()), (Some("declined"), Some("no sign that the install moved")));
    assert_eq!(pinned(&state, "pinrev-d").as_deref(), Some("key-a"));
}

#[tokio::test]
async fn a_host_that_holds_the_name_under_another_key_refuses_at_once_and_nobody_is_asked() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinrev-e", "key-a", "key-b");
    lan_refusals::set_host_says("pinrev-e", "key-b", HostSays::HoldsPinnedKey);
    let told = ask(&state, &fenn(), &move_req("pinrev-e", "key-b"), now()).await.unwrap();
    assert_eq!(told["status"], "refused", "{told}");
    assert!(told["reason"].as_str().unwrap().contains("hosts this name"), "one sentence why: {told}");
    assert!(requests::registry().open_matching("sender_key_repin", "agent", "pinrev-e").is_empty(), "the super agent was not asked");
    assert_eq!(pinned(&state, "pinrev-e").as_deref(), Some("key-a"));
    // A host that did not answer refuses nothing by itself.
    lan_refusals::set_host_says("pinrev-e", "key-b", HostSays::NoAnswer);
    assert_eq!(ask(&state, &fenn(), &move_req("pinrev-e", "key-b"), now()).await.unwrap()["status"], "in_review");
}

#[tokio::test]
async fn a_key_the_name_moved_off_is_not_taken_back_by_a_review() {
    let state = crate::server::tests::test_state();
    // Real base64, as a key is: "key-retired".
    let old = "a2V5LXJldGlyZWQ=";
    seed(&state, "pinrev-retired", "key-a", old);
    lan_continuity::retire(&state, "pinrev-retired", old, "operator");
    let answer = ask(&state, &fenn(), &move_req("pinrev-retired", old), now()).await.unwrap();
    assert_eq!(answer["status"], "refused", "{answer}");
    assert!(answer["reason"].as_str().unwrap().contains("retired"), "{answer}");
    assert!(requests::registry().open_matching("sender_key_repin", "agent", "pinrev-retired").is_empty(), "nobody is asked");
    assert_eq!(pinned(&state, "pinrev-retired").as_deref(), Some("key-a"));
}

#[tokio::test]
async fn one_name_speaking_from_two_installs_at_once_is_refused_at_once() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinrev-f", "key-a", "key-b");
    crate::backend::pin_seen::note("lan", "pinrev-f", "");
    let told = ask(&state, &fenn(), &move_req("pinrev-f", "key-b"), now()).await.unwrap();
    assert_eq!(told["status"], "refused", "{told}");
    assert!(told["reason"].as_str().unwrap().contains("both speaking"), "{told}");
    assert!(requests::registry().open_matching("sender_key_repin", "agent", "pinrev-f").is_empty());
}

#[tokio::test]
async fn what_is_checked_again_at_the_end_of_the_countdown_stops_a_change_that_no_longer_fits() {
    let state = crate::server::tests::test_state();
    // The host starts denying the key between approval and the end of the countdown.
    seed(&state, "pinrev-g", "key-a", "key-b");
    let id = ask(&state, &fenn(), &move_req("pinrev-g", "key-b"), now()).await.unwrap()["request_id"].as_str().unwrap().to_string();
    approve_and_count_down(&state, &id, 300);
    lan_refusals::set_host_says("pinrev-g", "key-b", HostSays::HoldsOtherKey);
    assert_eq!(ended(&id).await, "failed");
    assert_eq!(pinned(&state, "pinrev-g").as_deref(), Some("key-a"));
    let told = ask(&state, &fenn(), &move_req("pinrev-g", "key-b"), now()).await.unwrap();
    assert_eq!(told["status"], "refused", "the asker is told: {told}");
    assert!(told["reason"].as_str().unwrap().contains("stopped when the countdown ended"), "{told}");

    // The pin moves another way meanwhile: the request is not about the pin that is held now.
    seed(&state, "pinrev-h", "key-a", "key-b");
    let id = ask(&state, &fenn(), &move_req("pinrev-h", "key-b"), now()).await.unwrap()["request_id"].as_str().unwrap().to_string();
    approve_and_count_down(&state, &id, 300);
    state.mstore.lan_peer_pubkey_pin_replace("pinrev-h", "key-z").unwrap();
    let status = ended(&id).await;
    assert!(status == "failed" || status == "cancelled", "{status}");
    assert_eq!(pinned(&state, "pinrev-h").as_deref(), Some("key-z"), "nothing was changed on the request's word");
}

#[tokio::test]
async fn forgetting_takes_the_same_path_and_a_forget_the_pin_no_longer_matches_is_refused() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinrev-i", "key-a", "key-b");
    seed(&state, "pinrev-i-other", "key-x", "key-y");
    let wrong = ask(&state, &fenn(), &forget_req("pinrev-i", "key-q"), now()).await.unwrap_err();
    assert!(wrong.message.contains("not the one named"), "{}", wrong.message);
    let first = ask(&state, &fenn(), &forget_req("pinrev-i", "key-a"), now()).await.unwrap();
    let r = filed(&first);
    assert_eq!(r.op, "sender_pin_forget");
    assert_eq!(r.facts.keys().map(String::as_str).collect::<Vec<_>>(), ["agent", "from", "pin"]);
    assert_eq!(pinned(&state, "pinrev-i").as_deref(), Some("key-a"), "asking forgets nothing");
    let id = r.id.clone();
    approve_and_count_down(&state, &id, 30);
    assert_eq!(ended(&id).await, "done");
    assert_eq!(pinned(&state, "pinrev-i"), None);
    assert_eq!(pinned(&state, "pinrev-i-other").as_deref(), Some("key-x"));
    let entry = logged("pinrev-i", "forget");
    assert_eq!((entry["by"].as_str(), entry["approved_by"].as_str(), entry["countdown"].as_str()), (Some("fenn"), Some("boss"), Some("ended")));
}

#[tokio::test]
async fn two_agents_asking_for_the_same_change_join_one_request_and_each_is_told_where_it_stands() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinrev-j", "key-a", "key-b");
    let korp = asker("korp");
    let a = ask(&state, &fenn(), &move_req("pinrev-j", "key-b"), now()).await.unwrap();
    let b = ask(&state, &korp, &move_req("pinrev-j", "key-b"), now()).await.unwrap();
    assert_eq!(a["request_id"], b["request_id"], "the same change joins the open request");
    assert_eq!(requests::registry().open_matching("sender_key_repin", "agent", "pinrev-j").len(), 1);
    let id = a["request_id"].as_str().unwrap().to_string();
    approve_and_count_down(&state, &id, 30);
    assert_eq!(ended(&id).await, "done");
    assert_eq!(ask(&state, &korp, &move_req("pinrev-j", "key-b"), now()).await.unwrap()["status"], "allowed");
}

#[tokio::test]
async fn the_person_changing_the_pin_in_the_window_ends_the_open_request_and_a_name_with_a_request_stays_as_it_was() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinrev-k", "key-a", "key-b");
    let first = ask(&state, &fenn(), &move_req("pinrev-k", "key-b"), now()).await.unwrap();
    // A request being open changes nothing about what is trusted: the pin and what was refused are as they were.
    assert_eq!(pinned(&state, "pinrev-k").as_deref(), Some("key-a"));
    assert_eq!(lan_refusals::get("pinrev-k").unwrap().key_b64, "key-b");
    let req = crate::backend::rpc_types::CommandPinsChangeData { kind: "lan".into(), agent_id: "pinrev-k".into(), channel: None, expect: Some(fingerprint("key-b")) };
    super::super::pins::change(&state, &req, Change::Adopt, None).unwrap();
    assert_eq!(requests::registry().get(first["request_id"].as_str().unwrap()).unwrap().status, Status::Done, "nothing is left to run");
    assert_eq!(pinned(&state, "pinrev-k").as_deref(), Some("key-b"));
}

#[tokio::test]
async fn a_request_that_does_not_fit_what_srv_holds_is_refused_before_anything_is_filed() {
    let state = crate::server::tests::test_state();
    seed(&state, "pinrev-l", "key-a", "key-b");
    let base = |extra: Value| {
        let mut v = json!({ "change": "move", "kind": "lan", "agent_id": "pinrev-l", "expect": fingerprint("key-b"), "reason": "charlie moved" });
        for (k, val) in extra.as_object().unwrap() {
            v[k] = val.clone();
        }
        v
    };
    for (extra, text) in [
        (json!({ "reason": "   " }), "needs a reason"),
        (json!({ "reason": "x".repeat(MAX_REASON + 1) }), "at most"),
        (json!({ "expect": fingerprint("key-other") }), "has changed since the list"),
        (json!({ "expect": null }), "say which key"),
        (json!({ "change": "delete" }), "move or forget"),
        (json!({ "kind": "usb" }), "unknown kind"),
        (json!({ "channel": "stable" }), "no channel"),
        (json!({ "kind": "wan" }), "needs its channel"),
        (json!({ "agent_id": "pinrev-nobody" }), "no lan pin"),
    ] {
        let message = ask(&state, &fenn(), &request(base(extra)), now()).await.unwrap_err().message;
        assert!(message.contains(text), "{text}: {message}");
    }
    assert!(requests::registry().open_matching("sender_key_repin", "agent", "pinrev-l").is_empty(), "none of them was filed");
}

#[test]
fn a_reason_is_one_line_of_plain_text() {
    assert_eq!(clean_reason("charlie\nnow runs\t the   stable install\u{7}").unwrap(), "charlie now runs the stable install");
}

#[test]
fn the_two_operations_are_reviewed_thirty_second_countdowns_and_the_super_agent_is_shown_srvs_evidence_in_one_line() {
    for (op, facts) in [("sender_key_repin", vec!["agent", "pin", "from", "to"]), ("sender_pin_forget", vec!["agent", "pin", "from"])] {
        let spec = crate::backend::sensitive_ops::spec(op).unwrap();
        assert_eq!((spec.reviewed, spec.window_secs, spec.facts.to_vec()), (true, 30, facts), "{op}");
        assert_eq!(spec.fallback_window_secs(), 60, "with no super agent the countdown doubles");
        assert!(crate::backend::sensitive_ops::srv_built(op).is_some());
    }
    seed_free_evidence();
}

fn seed_free_evidence() {
    lan_refusals::pin_mismatch("pinrev-evidence", "key-b");
    let shown = Shown { from: "aaaa".into(), from_install: "charlie~2vb2zq00".into(), to: "bbbb".into(), to_install: "charlie~iavk4jc0".into() };
    let text = super::super::pin_checks::evidence("lan", "pinrev-evidence", "", Change::Adopt, &shown, agentmux_common::time::now_secs());
    assert!(!text.contains('\n') && text.starts_with("AgentMux's own record:"), "{text}");
    assert!(text.contains("pinned aaaa (bound to charlie~2vb2zq00)") && text.contains("refused for the name: bbbb") && text.contains("cause: "), "{text}");
    assert!(text.contains("what the name's host says: not asked yet (no answer)") && text.contains("no refusal check stands against it"), "{text}");
    lan_refusals::clear("pinrev-evidence");
}

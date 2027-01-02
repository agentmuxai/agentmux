// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::sync::{Arc, Mutex};

use super::{claim_and_deliver, given_back_undecided, origin_msg_id, steps, taken_ids, wan_request, AgentSyncOutcome, PendingInj, PendingResp};
use crate::backend::reactive::handler::ReactiveHandler;
use crate::backend::reactive::types::JektTier;
use crate::backend::storage::store::Store;

fn pulled(extra: serde_json::Value) -> PendingInj {
    let mut row = serde_json::json!({
        "id": "inj-1",
        "source_agent": "camper",
        "message": "hello",
        "priority": "normal",
    });
    row.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    serde_json::from_value(row).unwrap()
}

#[test]
fn a_declared_sensitive_tier_travels_with_a_wan_jekt() {
    for (raw, want) in [("sensitive", Some(JektTier::Sensitive)), ("info", None), ("coord", None)] {
        let req = wan_request(&pulled(serde_json::json!({ "jekt_tier": raw })), "agent2");
        assert_eq!(req.jekt_tier, want, "{raw}: only sensitive is taken from the relay");
        assert_eq!(req.delivery_tier.as_deref(), Some("wan"));
        assert_eq!(req.target_agent, "agent2");
        assert_eq!(req.request_id.as_deref(), Some("inj-1"));
    }
}

#[test]
fn an_empty_tier_is_none_declared_and_a_name_this_build_does_not_know_is_sensitive() {
    for raw in [serde_json::json!(""), serde_json::json!(null)] {
        let req = wan_request(&pulled(serde_json::json!({ "jekt_tier": raw })), "agent2");
        assert_eq!(req.jekt_tier, None, "{raw}");
    }
    // A newer AgentMux's tier name is read as the most careful tier, never as the default.
    for raw in [serde_json::json!("SENSITIVE"), serde_json::json!("urgent"), serde_json::json!("critical-v2")] {
        let req = wan_request(&pulled(serde_json::json!({ "jekt_tier": raw })), "agent2");
        assert_eq!(req.jekt_tier, Some(JektTier::Sensitive), "{raw}");
    }
}

#[test]
fn a_relay_message_is_remembered_under_the_id_its_copy_over_the_network_carries() {
    // The relay's own id for the delivery is `inj-1`; the sender's id, which its hold or outbox copy carries, is the one it signed.
    let inj = pulled(serde_json::json!({ "wan_msg_id": "msg-0001-abcd" }));
    let delivered = wan_request(&inj, "agent2");
    assert_eq!(delivered.request_id.as_deref(), Some("inj-1"));
    assert_eq!(origin_msg_id(&inj, &delivered).as_deref(), Some("msg-0001-abcd"));
    let late_copy = (Some("camper".to_string()), "agent2".to_string(), Some("msg-0001-abcd".to_string()));
    let kept = (delivered.source_agent.clone(), delivered.target_agent.clone(), origin_msg_id(&inj, &delivered));
    assert_eq!(taken_ids(&kept), taken_ids(&late_copy));
    assert_eq!(taken_ids(&kept), Some(("camper", "agent2", "msg-0001-abcd")));
}

#[test]
fn a_relay_message_that_names_no_origin_id_or_sender_is_not_remembered() {
    let unsigned = pulled(serde_json::json!({}));
    let delivered = wan_request(&unsigned, "agent2");
    assert_eq!(origin_msg_id(&unsigned, &delivered), None, "never the relay's own id");
    assert_eq!(origin_msg_id(&pulled(serde_json::json!({ "wan_msg_id": "" })), &delivered), None);
    assert_eq!(taken_ids(&(None, "agent2".into(), Some("msg-1".into()))), None);
    assert_eq!(taken_ids(&(Some("camper".into()), "agent2".into(), None)), None);
}

#[test]
fn a_row_without_a_tier_declares_none() {
    let req = wan_request(&pulled(serde_json::json!({})), "agent2");
    assert_eq!(req.jekt_tier, None);
}

/// Issue #3894: the sender's deadline the relay carries rides into the
/// delivery request, where the hold and the deferred queue then honour it.
/// A row without one, or with an unreadable one, behaves exactly as today.
#[test]
fn the_senders_deadline_from_the_relay_rides_into_the_request() {
    let req = wan_request(&pulled(serde_json::json!({ "expires_at": "2026-10-08T14:30:00Z" })), "agent2");
    assert_eq!(req.expires_at_ms, Some(1_791_469_800_000));
    for raw in [serde_json::json!(null), serde_json::json!("not a time"), serde_json::json!("")] {
        let req = wan_request(&pulled(serde_json::json!({ "expires_at": raw })), "agent2");
        assert_eq!(req.expires_at_ms, None, "{raw}");
    }
    let at_the_limit = pulled(serde_json::json!({ "created_at": "2026-10-08T14:00:00Z", "expires_at": "2026-10-08T14:30:00Z" }));
    assert_eq!(wan_request(&at_the_limit, "agent2").expires_at_ms, None, "the relay's own limit: no sender gave it");
}

#[test]
fn a_pull_with_fields_this_build_does_not_know_still_parses() {
    let body: PendingResp = serde_json::from_value(serde_json::json!({
        "injections": [{ "id": "inj-1", "message": "hello", "jekt_tier": "sensitive", "some_later_field": 1 }],
        "count": 1,
    }))
    .unwrap();
    assert_eq!(body.injections.len(), 1);
}

/// A cloud job's run event arrives as its own frame, with the signed body untouched.
#[test]
fn a_job_event_frame_carries_the_signed_body_and_nothing_else() {
    use super::super::ServerMsg;
    let frame = serde_json::json!({ "type": "job_event", "body": "{\"a\": 1}", "public_key": "k", "signature": "s" });
    match serde_json::from_value::<ServerMsg>(frame).unwrap() {
        ServerMsg::JobEvent { body, public_key, signature } => assert_eq!((body.as_str(), public_key.as_str(), signature.as_str()), ("{\"a\": 1}", "k", "s")),
        _ => panic!("not a job event"),
    }
    // A frame without the body or the signature is not one, so it can never reach the ledger half-formed.
    assert!(matches!(serde_json::from_value::<ServerMsg>(serde_json::json!({ "type": "job_event", "body": "x" })), Err(_)));
}

// ── claim_and_deliver, against a fake relay and a handler that records what it was given ──

const STAMP: &str = "2026-11-06T22:00:00Z";

/// One scripted answer of the fake relay: `"METHOD /path"`, status, JSON body.
type Route = (String, u16, serde_json::Value);

/// What the relay was asked: `"METHOD /path"`, the JSON body, the bearer token.
type Asked = Arc<Mutex<Vec<(String, serde_json::Value, String)>>>;

/// A fake relay. A route is answered in the order its entries are listed, the last one for as
/// long as the requests keep coming; a route not listed is a 404.
async fn relay(script: Vec<Route>) -> (String, Asked) {
    let asked: Asked = Arc::default();
    let left = Arc::new(Mutex::new(script));
    let app = axum::Router::new().fallback({
        let asked = Arc::clone(&asked);
        move |req: axum::extract::Request| {
            let (asked, left) = (Arc::clone(&asked), Arc::clone(&left));
            async move {
                let line = format!("{} {}", req.method(), req.uri().path());
                let auth = req.headers().get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                let bytes = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap_or_default();
                let body = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
                asked.lock().unwrap().push((line.clone(), body, auth));
                let mut left = left.lock().unwrap();
                let matching: Vec<usize> = (0..left.len()).filter(|i| left[*i].0 == line).collect();
                let answer = match matching.as_slice() {
                    [] => (404, serde_json::Value::Null),
                    [only] => (left[*only].1, left[*only].2.clone()),
                    [first, ..] => {
                        let entry = left.remove(*first);
                        (entry.1, entry.2)
                    }
                };
                drop(left);
                // Status 0: the connection is dropped with no answer.
                if answer.0 == 0 {
                    panic!("fake relay: the answer to {line} is lost");
                }
                (axum::http::StatusCode::from_u16(answer.0).unwrap(), axum::Json(answer.1))
            }
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), asked)
}

fn won(ids: &[&str]) -> Route {
    ("POST /reactive/ack".into(), 200, serde_json::json!({ "acknowledged": ids, "delivered_at": STAMP }))
}

fn released() -> Route {
    ("POST /reactive/release".into(), 200, serde_json::json!({ "ok": true }))
}

/// A running agent pane: its handler (leaked, as the process-global one is) and what it was typed.
fn live_pane(agent: &str) -> (&'static ReactiveHandler, Arc<Mutex<Vec<String>>>) {
    let typed: Arc<Mutex<Vec<String>>> = Arc::default();
    let handler: &'static ReactiveHandler = Box::leak(Box::new(ReactiveHandler::new()));
    let sink = Arc::clone(&typed);
    handler.set_input_sender(Arc::new(move |_block: &str, data: &[u8]| {
        sink.lock().unwrap().push(String::from_utf8_lossy(data).into_owned());
        Ok(())
    }));
    handler.register_agent(agent, &format!("blk-{agent}"), None).unwrap();
    (handler, typed)
}

fn agent_name() -> String {
    format!("agent-{}", uuid::Uuid::new_v4())
}

fn rows(rows: serde_json::Value) -> PendingResp {
    serde_json::from_value(serde_json::json!({ "injections": rows })).unwrap()
}

/// One pull of `body` for `agent`, claimed with the agent's own token (`using_per_agent`) or the shared one.
async fn claim(
    base: &str,
    agent: &str,
    handler: &'static ReactiveHandler,
    body: PendingResp,
    using_per_agent: bool,
) -> AgentSyncOutcome {
    let shared_store = Arc::new(Store::open_in_memory().unwrap());
    claim_and_deliver(base, agent, "shared-token", &reqwest::Client::new(), &shared_store, handler, body, "agent-token".into(), using_per_agent)
        .await
}

fn lines(asked: &Asked) -> Vec<String> {
    asked.lock().unwrap().iter().map(|(line, _, _)| line.clone()).collect()
}

fn body_of(asked: &Asked, line: &str) -> Vec<serde_json::Value> {
    asked.lock().unwrap().iter().filter(|(l, _, _)| l == line).map(|(_, body, _)| body.clone()).collect()
}

#[tokio::test]
async fn a_pull_with_nothing_in_it_claims_nothing() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    let (base, asked) = relay(vec![]).await;

    assert!(matches!(claim(&base, &agent, handler, rows(serde_json::json!([])), true).await, AgentSyncOutcome::Ok));

    assert!(lines(&asked).is_empty(), "no request to the relay");
    assert!(typed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn every_pulled_id_is_claimed_once_before_any_is_delivered_and_each_won_one_is_delivered_once() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    let (base, asked) = relay(vec![won(&["inj-1", "inj-2"])]).await;

    let pulled = rows(serde_json::json!([
        { "id": "inj-1", "source_agent": "camper", "message": "first words" },
        { "id": "inj-2", "source_agent": "camper", "message": "second words" },
    ]));
    assert!(matches!(claim(&base, &agent, handler, pulled, true).await, AgentSyncOutcome::Ok));

    assert_eq!(lines(&asked), ["POST /reactive/ack"], "one claim for the whole pull, nothing released");
    let claims = body_of(&asked, "POST /reactive/ack");
    assert_eq!(claims[0]["injection_ids"], serde_json::json!(["inj-1", "inj-2"]));
    assert!(claims[0]["attempt"].as_str().is_some_and(|a| a.len() == 36), "the claim names itself: {claims:?}");
    let typed = typed.lock().unwrap().join("\n");
    let (first, second) = (typed.find("first words"), typed.find("second words"));
    assert!(first.is_some() && second.is_some_and(|s| s > first.unwrap()), "delivered once each, in pull order: {typed}");
    assert_eq!(typed.matches("first words").count(), 1, "{typed}");
}

/// The first claim's answer is lost in the way `lost` says; the repeat is answered.
async fn claim_after_a_lost_answer(lost: Route) {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    let (base, asked) = relay(vec![lost, won(&["inj-1"])]).await;

    let pulled = rows(serde_json::json!([{ "id": "inj-1", "source_agent": "camper", "message": "once only" }]));
    assert!(matches!(claim(&base, &agent, handler, pulled, true).await, AgentSyncOutcome::Ok));

    let claims = body_of(&asked, "POST /reactive/ack");
    assert_eq!(claims.len(), 2, "asked once more");
    assert_eq!(claims[0], claims[1], "as the same claim");
    assert_eq!(typed.lock().unwrap().join("\n").matches("once only").count(), 1);
}

#[tokio::test]
async fn a_claim_whose_connection_drops_is_asked_again_as_the_same_claim() {
    claim_after_a_lost_answer(("POST /reactive/ack".into(), 0, serde_json::Value::Null)).await;
}

#[tokio::test]
async fn a_claim_whose_answer_cannot_be_read_is_asked_again_as_the_same_claim() {
    claim_after_a_lost_answer(("POST /reactive/ack".into(), 200, serde_json::json!("cut off"))).await;
}

#[tokio::test]
async fn a_claim_that_gets_no_answer_twice_is_left_for_the_next_pull() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    let (base, asked) = relay(vec![("POST /reactive/ack".into(), 0, serde_json::Value::Null)]).await;

    let pulled = rows(serde_json::json!([{ "id": "inj-1", "message": "not yet" }]));
    assert!(matches!(claim(&base, &agent, handler, pulled, true).await, AgentSyncOutcome::Ok));

    assert_eq!(lines(&asked), ["POST /reactive/ack", "POST /reactive/ack"], "twice and no more");
    assert!(typed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_claim_carries_the_token_the_pull_used_and_the_agent_it_is_for() {
    let agent = agent_name();
    let (handler, _typed) = live_pane(&agent);
    let (base, asked) = relay(vec![won(&[])]).await;

    claim(&base, &agent, handler, rows(serde_json::json!([{ "id": "inj-1", "message": "hello" }])), true).await;

    assert_eq!(asked.lock().unwrap()[0].2, "Bearer agent-token");
}

#[tokio::test]
async fn an_id_another_seat_won_is_not_delivered_here_and_not_released() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    let (base, asked) = relay(vec![won(&["inj-2"])]).await;

    let pulled = rows(serde_json::json!([
        { "id": "inj-1", "source_agent": "camper", "message": "taken by the other seat" },
        { "id": "inj-2", "source_agent": "camper", "message": "ours" },
    ]));
    claim(&base, &agent, handler, pulled, true).await;

    let typed = typed.lock().unwrap().join("\n");
    assert!(typed.contains("ours") && !typed.contains("taken by the other seat"), "{typed}");
    assert_eq!(lines(&asked), ["POST /reactive/ack"], "an id we never won is not ours to give back");
}

#[tokio::test]
async fn a_pull_whose_ids_were_all_won_elsewhere_delivers_nothing() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    let (base, asked) = relay(vec![won(&[])]).await;

    claim(&base, &agent, handler, rows(serde_json::json!([{ "id": "inj-1", "message": "redelivered" }])), true).await;

    assert!(typed.lock().unwrap().is_empty());
    assert_eq!(lines(&asked), ["POST /reactive/ack"]);
}

#[tokio::test]
async fn a_delivery_that_fails_gives_its_claim_back_with_the_stamp_the_claim_returned() {
    let agent = agent_name();
    // No pane holds the name: the handler refuses.
    let (handler, _) = live_pane(&agent_name());
    let (base, asked) = relay(vec![won(&["inj-1"]), released()]).await;

    claim(&base, &agent, handler, rows(serde_json::json!([{ "id": "inj-1", "message": "hello" }])), true).await;

    assert_eq!(lines(&asked), ["POST /reactive/ack", "POST /reactive/release"]);
    assert_eq!(body_of(&asked, "POST /reactive/release"), [serde_json::json!({ "injection_id": "inj-1", "delivered_at": STAMP })]);
    assert_eq!(asked.lock().unwrap()[1].2, "Bearer agent-token");
}

#[tokio::test]
async fn a_delivery_that_lands_is_not_released() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    let (base, asked) = relay(vec![won(&["inj-1"]), released()]).await;

    claim(&base, &agent, handler, rows(serde_json::json!([{ "id": "inj-1", "message": "hello" }])), true).await;

    assert_eq!(typed.lock().unwrap().join("").matches("hello").count(), 1);
    assert!(!lines(&asked).contains(&"POST /reactive/release".to_string()));
}

#[tokio::test]
async fn a_relay_notice_for_an_agent_out_of_quota_is_not_even_claimed_and_the_agent_is_told_once_it_can_work() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    crate::muxbus::server_hooks::TEST_LIMITED.lock().unwrap().push(agent.clone());
    let (base, asked) = relay(vec![]).await;

    claim(&base, &agent, handler, rows(serde_json::json!([{ "id": "inj-1", "message": "[muxreview] reviewed" }])), true).await;

    assert!(lines(&asked).is_empty(), "nothing claimed, nothing released: {:?}", lines(&asked));
    assert!(typed.lock().unwrap().is_empty());
    assert!(crate::muxbus::delivery_status::has_left_at_relay(&agent), "remembered, to tell it once");

    // Still limited: a second pull leaves it as it is.
    claim(&base, &agent, handler, rows(serde_json::json!([{ "id": "inj-1", "message": "[muxreview] reviewed" }])), true).await;
    assert!(lines(&asked).is_empty());
    assert!(crate::muxbus::delivery_status::has_left_at_relay(&agent));

    // The limit clears: the same message is claimed and delivered, and the note is spent.
    crate::muxbus::server_hooks::TEST_LIMITED.lock().unwrap().retain(|a| a != &agent);
    let (base, asked) = relay(vec![won(&["inj-1"])]).await;
    claim(&base, &agent, handler, rows(serde_json::json!([{ "id": "inj-1", "message": "[muxreview] reviewed" }])), true).await;
    assert_eq!(lines(&asked), ["POST /reactive/ack"]);
    assert_eq!(typed.lock().unwrap().join("").matches("[muxreview] reviewed").count(), 1);
    assert!(!crate::muxbus::delivery_status::has_left_at_relay(&agent), "told once");
}

/// Several agents are pulled with one request, and one with nothing waiting does not reach the claim.
#[tokio::test]
async fn an_agent_that_can_work_again_is_told_what_it_may_have_missed_when_a_pull_for_several_brings_it_nothing() {
    let agent = agent_name();
    let (handler, _) = live_pane(&agent);
    let (base, _) = relay(vec![]).await;
    let store = Arc::new(Store::open_in_memory().unwrap());
    crate::muxbus::delivery_status::left_at_relay(&agent);
    super::nothing_in_batch(&base, &agent, "shared-token", &reqwest::Client::new(), &store, handler, &rows(serde_json::json!([]))).await;
    assert!(!crate::muxbus::delivery_status::has_left_at_relay(&agent));
}

#[tokio::test]
async fn an_agent_that_could_work_all_along_is_never_told_anything() {
    let agent = agent_name();
    let (handler, _) = live_pane(&agent);
    let (base, _) = relay(vec![]).await;
    claim(&base, &agent, handler, rows(serde_json::json!([])), true).await;
    assert!(!crate::muxbus::delivery_status::has_left_at_relay(&agent));
}

#[tokio::test]
async fn a_signed_message_for_an_agent_out_of_quota_is_still_claimed_so_a_proven_peer_can_be_held() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    crate::muxbus::server_hooks::TEST_LIMITED.lock().unwrap().push(agent.clone());
    let (base, asked) = relay(vec![won(&["inj-1"]), released()]).await;

    claim(&base, &agent, handler, rows(serde_json::json!([{ "id": "inj-1", "message": "from a peer", "wan_sig": "x" }])), true).await;

    // Not proven here, so it goes back (a proven one is held by `hold_wan_for_unavailable`, before this).
    assert_eq!(lines(&asked), ["POST /reactive/ack", "POST /reactive/release"]);
    assert!(typed.lock().unwrap().is_empty());
    crate::muxbus::server_hooks::TEST_LIMITED.lock().unwrap().retain(|a| a != &agent);
}

#[tokio::test]
async fn once_the_agent_can_work_the_same_message_is_delivered() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    let (base, asked) = relay(vec![won(&["inj-1"]), released()]).await;

    claim(&base, &agent, handler, rows(serde_json::json!([{ "id": "inj-1", "message": "[muxreview] reviewed" }])), true).await;

    assert_eq!(typed.lock().unwrap().join("").matches("[muxreview] reviewed").count(), 1);
    assert!(!lines(&asked).contains(&"POST /reactive/release".to_string()));
}

#[tokio::test]
async fn a_rejected_agent_credential_is_retried_once_with_the_shared_token() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    let (base, asked) = relay(vec![
        ("POST /reactive/ack".into(), 401, serde_json::json!({})),
        won(&["inj-1"]),
    ])
    .await;

    claim(&base, &agent, handler, rows(serde_json::json!([{ "id": "inj-1", "message": "hello" }])), true).await;

    let auths: Vec<String> = asked.lock().unwrap().iter().map(|(_, _, auth)| auth.clone()).collect();
    assert_eq!(auths, ["Bearer agent-token", "Bearer shared-token"]);
    assert_eq!(typed.lock().unwrap().join("").matches("hello").count(), 1, "delivered after the retry");
}

#[tokio::test]
async fn a_rejected_shared_token_ends_the_call_by_what_the_status_says() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    let one = || rows(serde_json::json!([{ "id": "inj-1", "message": "hello" }]));

    let (base, asked) = relay(vec![("POST /reactive/ack".into(), 401, serde_json::json!({}))]).await;
    let expired = claim(&base, &agent, handler, one(), false).await;
    assert!(matches!(expired, AgentSyncOutcome::ReconnectSharedTokenExpired), "401: reconnect for a fresh token");
    assert_eq!(lines(&asked), ["POST /reactive/ack"], "no retry");

    let (base, asked) = relay(vec![("POST /reactive/ack".into(), 403, serde_json::json!({}))]).await;
    assert!(matches!(claim(&base, &agent, handler, one(), false).await, AgentSyncOutcome::Ok), "403: skip this agent");
    assert_eq!(lines(&asked), ["POST /reactive/ack"]);
    assert!(typed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_claim_that_did_not_succeed_delivers_and_releases_nothing() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    let one = || rows(serde_json::json!([{ "id": "inj-1", "message": "hello" }]));
    let not_json = ("POST /reactive/ack".to_string(), 200, serde_json::json!("not an ack"));
    // A 200 nobody can read may be a claim whose answer was lost, so it is asked once more; a refusal is not.
    for (answer, asks) in [
        (("POST /reactive/ack".to_string(), 500, serde_json::json!({})), 1),
        (("POST /reactive/ack".to_string(), 409, serde_json::json!({ "error": "not_holder" })), 1),
        (not_json, 2),
    ] {
        let status = answer.1;
        let (base, asked) = relay(vec![answer, released()]).await;
        assert!(matches!(claim(&base, &agent, handler, one(), true).await, AgentSyncOutcome::Ok), "{status}");
        assert_eq!(lines(&asked), vec!["POST /reactive/ack"; asks], "{status}: nothing to give back, nothing claimed");
        let names: std::collections::HashSet<_> = body_of(&asked, "POST /reactive/ack").iter().map(|b| b["attempt"].to_string()).collect();
        assert_eq!(names.len(), 1, "{status}: asked again as the same claim");
    }
    assert!(typed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_relay_that_cannot_be_reached_for_the_claim_delivers_nothing() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);

    let outcome = claim("http://127.0.0.1:1", &agent, handler, rows(serde_json::json!([{ "id": "inj-1", "message": "hello" }])), true).await;

    assert!(matches!(outcome, AgentSyncOutcome::Ok));
    assert!(typed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_release_the_relay_refuses_does_not_stop_the_next_one() {
    // The pane holds another name: every delivery here is refused.
    let nobody = agent_name();
    let (handler, _) = live_pane(&agent_name());
    let (base, asked) = relay(vec![
        won(&["inj-1", "inj-2"]),
        ("POST /reactive/release".into(), 500, serde_json::json!({})),
    ])
    .await;

    let pulled = rows(serde_json::json!([{ "id": "inj-1", "message": "a" }, { "id": "inj-2", "message": "b" }]));
    assert!(matches!(claim(&base, &nobody, handler, pulled, true).await, AgentSyncOutcome::Ok));

    assert_eq!(body_of(&asked, "POST /reactive/release").len(), 2);
}

#[tokio::test]
async fn a_release_that_got_no_answer_is_sent_again_at_the_next_pull_and_then_forgotten() {
    // The pane holds another name: the delivery is refused, so the claim is given back.
    let nobody = agent_name();
    let (handler, _) = live_pane(&agent_name());
    let lost = ("POST /reactive/release".into(), 0, serde_json::Value::Null);
    let (base, asked) = relay(vec![won(&["inj-1"]), lost, released()]).await;
    let shared_store = Arc::new(Store::open_in_memory().unwrap());
    let http = reqwest::Client::new();
    let pull = |body| claim_and_deliver(&base, &nobody, "shared-token", &http, &shared_store, handler, body, "agent-token".into(), true);

    pull(rows(serde_json::json!([{ "id": "inj-1", "message": "hello" }]))).await;
    assert_eq!(shared_store.relay_releases_for(&nobody).unwrap().len(), 1, "kept");

    pull(rows(serde_json::json!([]))).await;
    assert!(shared_store.relay_releases_for(&nobody).unwrap().is_empty(), "taken, so forgotten");

    pull(rows(serde_json::json!([]))).await;
    let releases = body_of(&asked, "POST /reactive/release");
    assert_eq!(releases.len(), 2, "once, and once more");
    assert_eq!(releases[0], releases[1]);
}

#[tokio::test]
async fn a_kept_release_the_relay_does_not_allow_holds_up_no_other() {
    let agent = agent_name();
    let (handler, _) = live_pane(&agent);
    let (base, asked) = relay(vec![("POST /reactive/release".into(), 403, serde_json::json!({})), released()]).await;
    let shared_store = Arc::new(Store::open_in_memory().unwrap());
    let now = agentmux_common::time::now_ms();
    shared_store.relay_release_keep(&agent, "inj-1", STAMP, now - 1).unwrap();
    shared_store.relay_release_keep(&agent, "inj-2", STAMP, now).unwrap();

    claim_and_deliver(&base, &agent, "shared-token", &reqwest::Client::new(), &shared_store, handler, rows(serde_json::json!([])), "agent-token".into(), true).await;

    assert_eq!(body_of(&asked, "POST /reactive/release").len(), 2, "both were sent");
    let kept = shared_store.relay_releases_for(&agent).unwrap();
    assert_eq!(kept.iter().map(|k| k.injection_id.as_str()).collect::<Vec<_>>(), ["inj-1"]);
}

#[test]
fn only_a_busy_receiver_or_an_uncertified_sender_key_is_a_transient_envelope_refusal() {
    use super::transient_refusal;
    assert!(transient_refusal("busy"), "a full dedup store clears as entries age out");
    assert!(transient_refusal("not_certified"), "the key directory may publish the key in between pulls");
    for code in ["malformed", "signature_invalid", "expired", "too_old", "replayed", "unknown_recipient", "unsupported_body", "not_permitted"] {
        assert!(!transient_refusal(code), "{code} is a property of the message, permanent for this copy");
    }
}

#[tokio::test]
async fn a_permanently_bad_envelope_stays_claimed_and_is_not_reoffered() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    let (base, asked) = relay(vec![won(&["inj-1"]), released()]).await;

    let junk = format!("{}not json", crate::backend::jekt_v2::PREFIX);
    let pulled = rows(serde_json::json!([{ "id": "inj-1", "source_agent": "camper", "message": junk }]));
    assert!(matches!(claim(&base, &agent, handler, pulled, true).await, AgentSyncOutcome::Ok));

    assert_eq!(lines(&asked), ["POST /reactive/ack"], "claimed, not delivered, and NOT released for another pull");
    assert!(typed.lock().unwrap().is_empty(), "nothing was delivered");
}

#[tokio::test]
async fn an_envelope_refused_transiently_gives_its_claim_back_to_pending() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    let (base, asked) = relay(vec![won(&["inj-1"]), released()]).await;

    // A service envelope whose sender key this install has not certified yet: the key directory
    // may publish it by the next pull, so the claim goes back instead of stranding as delivered.
    let wire = serde_json::json!({ "envelope": { "service": "svc-that-does-not-exist-50707", "from": { "key": "no-such-key" } } });
    let message = format!("{}{wire}", crate::backend::jekt_v2::PREFIX);
    let pulled = rows(serde_json::json!([{ "id": "inj-1", "source_agent": "camper", "message": message }]));
    assert!(matches!(claim(&base, &agent, handler, pulled, true).await, AgentSyncOutcome::Ok));

    assert_eq!(lines(&asked), ["POST /reactive/ack", "POST /reactive/release"], "claimed, refused transiently, released for a later pull");
    assert!(typed.lock().unwrap().is_empty(), "nothing was delivered");
}

/// Past its sender's deadline a message is not delivered; a minute before it, it is, and so is one at the relay's own limit (half an
/// hour), which no sender gave it. By the relay's clock: the claim time here is weeks from this computer's.
#[tokio::test]
async fn a_message_past_its_senders_deadline_is_not_delivered() {
    let cases = [
        ("2026-11-06T21:50:00Z", "2026-11-06T21:59:59Z", false),
        ("2026-11-06T21:50:00Z", STAMP, false),
        ("2026-11-06T21:50:00Z", "2026-11-06T22:01:00Z", true),
        ("2026-11-06T21:30:00Z", "2026-11-06T22:00:00.004Z", true),
    ];
    for (created_at, expires_at, delivered) in cases {
        let agent = agent_name();
        let (handler, typed) = live_pane(&agent);
        let (base, asked) = relay(vec![won(&["inj-1"]), released()]).await;
        let pulled = rows(serde_json::json!([{ "id": "inj-1", "source_agent": "camper", "message": "hello", "created_at": created_at, "expires_at": expires_at }]));
        assert!(matches!(claim(&base, &agent, handler, pulled, true).await, AgentSyncOutcome::Ok));
        assert_eq!(!typed.lock().unwrap().is_empty(), delivered, "{expires_at}");
        assert_eq!(body_of(&asked, "POST /reactive/release").len(), usize::from(!delivered), "the relay ends it: {expires_at}");
    }
}

#[test]
fn the_deadline_counts_the_time_spent_here_since_the_claim() {
    let at = crate::muxbus::delivery_status::notes::parse_created_at(STAMP).unwrap() + 60_000;
    let after = |secs| steps::past_deadline(Some(at), STAMP, std::time::Duration::from_secs(secs));
    assert_eq!((after(59), after(60)), (false, true));
    assert!(!steps::past_deadline(None, STAMP, std::time::Duration::from_secs(9_999)), "no deadline");
}

/// Whether it was delivered before can't be read: the message goes back to the relay, and is not delivered on a guess.
#[tokio::test]
async fn a_message_that_cannot_be_checked_now_gives_its_claim_back() {
    use crate::muxbus::wan_verify::{WanVerdict, NO_OWN_INSTANCE, REVOCATION_UNREADABLE, SEEN_UNREADABLE};
    let (base, asked) = relay(vec![released(), released(), released()]).await;
    let shared_store = Store::open_in_memory().unwrap();
    let inj = pulled(serde_json::json!({ "id": "inj-1" }));
    let back = |mut checked: steps::Checked| {
        let (base, inj, shared_store) = (&base, &inj, &shared_store);
        async move { given_back_undecided(base, &reqwest::Client::new(), "agent-token", "agenty", inj, STAMP, &mut checked, shared_store).await }
    };
    assert!(!back(steps::Checked::with_verdict(WanVerdict::default())).await, "nothing to wait for");
    assert!(!back(steps::Checked::with_verdict(WanVerdict::unchecked("wan_key_unavailable", "503"))).await, "delivered unproven, as before");
    assert!(lines(&asked).is_empty());
    for reason in [SEEN_UNREADABLE, REVOCATION_UNREADABLE, NO_OWN_INSTANCE] {
        assert!(back(steps::Checked::with_verdict(WanVerdict::unchecked(reason, "disk I/O error"))).await, "{reason}");
    }
    assert_eq!(lines(&asked), ["POST /reactive/release"; 3]);
    assert_eq!(body_of(&asked, "POST /reactive/release")[0]["injection_id"], "inj-1");
}

/// The relay is about to drop it: it is delivered, as a message nobody proved, and it says it may be a second copy.
#[tokio::test]
async fn a_message_that_can_wait_no_longer_is_delivered_unproven_as_a_possible_second_copy() {
    use crate::muxbus::wan_verify::{WanVerdict, SEEN_UNREADABLE};
    let (base, asked) = relay(vec![released()]).await;
    let shared_store = Arc::new(Store::open_in_memory().unwrap());
    let inj = pulled(serde_json::json!({ "expires_at": STAMP }));
    let mut checked = steps::Checked::with_verdict(WanVerdict::unchecked(SEEN_UNREADABLE, "disk I/O error"));
    assert!(!given_back_undecided(&base, &reqwest::Client::new(), "agent-token", "agenty", &inj, STAMP, &mut checked, &shared_store).await);
    assert!(lines(&asked).is_empty(), "nothing is given back");
    let req = steps::opened_request(&inj, "agenty", "agenty", &checked).unwrap();
    assert_eq!(req.message, format!("{}hello", super::undecided::MAY_BE_A_COPY));
    assert_eq!((req.wan_verified, req.wan_instance.is_none(), req.wan_reason.as_deref()), (None, true, Some(SEEN_UNREADABLE)));

    // A message that could be checked says nothing of the kind.
    let checked = steps::Checked::with_verdict(WanVerdict::default());
    assert_eq!(steps::opened_request(&inj, "agenty", "agenty", &checked).unwrap().message, "hello");
}

/// Unproven, a receipt counts for nothing: it goes back to the relay when another message would be delivered.
#[tokio::test]
async fn a_receipt_that_cannot_be_checked_goes_back_however_long_it_lasts() {
    use crate::muxbus::wan_verify::{WanVerdict, SEEN_UNREADABLE};
    let (base, asked) = relay(vec![released()]).await;
    let shared_store = Store::open_in_memory().unwrap();
    let receipt = format!("{}{{}}", crate::backend::jekt_receipts::PREFIX);
    let inj = pulled(serde_json::json!({ "message": receipt, "expires_at": STAMP }));
    let mut checked = steps::Checked::with_verdict(WanVerdict::unchecked(SEEN_UNREADABLE, "disk I/O error"));
    assert!(given_back_undecided(&base, &reqwest::Client::new(), "agent-token", "agenty", &inj, STAMP, &mut checked, &shared_store).await);
    assert_eq!(lines(&asked), ["POST /reactive/release"]);
}

#[tokio::test]
async fn a_manifest_the_cloud_limits_refuse_is_delivered_and_the_claim_kept() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    let (base, asked) = relay(vec![won(&["inj-1"]), released()]).await;

    let pulled = rows(serde_json::json!([{
        "id": "inj-1",
        "source_agent": "camper",
        "message": "with a file",
        "files": [{ "sha256": "not a hash", "name": "a.txt", "size": 3, "key": "AAAA", "blob_id": "blob-1" }],
    }]));
    claim(&base, &agent, handler, pulled, true).await;

    let typed = typed.lock().unwrap().join("");
    // The note that none were delivered comes from the server's steps (`server/jekt_cloud.rs`, tested there).
    assert!(typed.contains("with a file"), "{typed}");
    assert_eq!(lines(&asked), ["POST /reactive/ack"], "nothing to retry: no file was fetched");
}

#[tokio::test]
async fn what_the_sender_declared_and_signed_reaches_the_marker_unchanged() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    let (base, _asked) = relay(vec![won(&["inj-1"])]).await;

    let pulled = rows(serde_json::json!([{
        "id": "inj-1",
        "source_agent": "camper",
        "message": "do the thing",
        "priority": "high",
        "jekt_tier": "sensitive",
    }]));
    claim(&base, &agent, handler, pulled, true).await;

    let typed = typed.lock().unwrap().join("\n");
    for label in ["FROM=camper", "TIER=sensitive", "DELIVERY=wan", "TRUST=network-claimed", "PRIORITY=normal", "MSGID=inj-1"] {
        assert!(typed.contains(label), "{label} missing: {typed}");
    }
    assert!(!typed.contains("SIG="), "unsigned: no SIG label: {typed}");
    assert!(!typed.contains("PRIORITY=high"), "a priority is only ever normal or urgent: {typed}");
    assert!(typed.contains("do the thing"));
}

#[tokio::test]
async fn an_unsigned_message_with_no_tier_is_a_plain_network_claimed_coord_one() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    let (base, _asked) = relay(vec![won(&["inj-1"])]).await;

    claim(&base, &agent, handler, rows(serde_json::json!([{ "id": "inj-1", "source_agent": "camper", "message": "hi" }])), true).await;

    let typed = typed.lock().unwrap().join("\n");
    for label in ["TIER=coord", "DELIVERY=wan", "TRUST=network-claimed", "PRIORITY=normal"] {
        assert!(typed.contains(label), "{label} missing: {typed}");
    }
    assert!(!typed.contains("SIG="), "{typed}");
}

#[tokio::test]
async fn a_reagent_signature_that_does_not_check_is_marked_invalid_and_forced_sensitive() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    let (base, _asked) = relay(vec![won(&["inj-1"])]).await;
    let now = agentmux_common::time::now_secs();

    let pulled = rows(serde_json::json!([{
        "id": "inj-1",
        "source_agent": "reagent",
        "message": "review ready",
        "reagent_sig": "AAAA",
        "reagent_key_id": "not-a-key",
        "reagent_msg_id": "m-1",
        "reagent_ts_secs": now,
    }]));
    claim(&base, &agent, handler, pulled, true).await;

    let typed = typed.lock().unwrap().join("\n");
    assert!(typed.contains("SIG=invalid") && typed.contains("TIER=sensitive"), "{typed}");
}

#[tokio::test]
async fn a_partial_reagent_signature_is_read_as_unsigned_not_as_broken() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    let (base, _asked) = relay(vec![won(&["inj-1"])]).await;

    let pulled = rows(serde_json::json!([{
        "id": "inj-1",
        "source_agent": "reagent",
        "message": "review ready",
        "reagent_sig": "AAAA",
    }]));
    claim(&base, &agent, handler, pulled, true).await;

    let typed = typed.lock().unwrap().join("\n");
    assert!(!typed.contains("SIG="), "{typed}");
    assert!(typed.contains("TIER=coord"), "{typed}");
}

#[tokio::test]
async fn a_message_the_relay_held_for_minutes_says_when_it_was_sent() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    let (base, _asked) = relay(vec![won(&["inj-1", "inj-2"])]).await;
    let old = chrono::Utc::now() - chrono::Duration::minutes(30);
    let fresh = chrono::Utc::now();

    let pulled = rows(serde_json::json!([
        { "id": "inj-1", "source_agent": "camper", "message": "old news", "created_at": old.to_rfc3339() },
        { "id": "inj-2", "source_agent": "camper", "message": "fresh news", "created_at": fresh.to_rfc3339() },
    ]));
    claim(&base, &agent, handler, pulled, true).await;

    let typed = typed.lock().unwrap().join("\n");
    assert!(typed.contains("(sent ") && typed.contains(") old news"), "{typed}");
    assert!(!typed.contains(") fresh news"), "{typed}");
}

// ── sealed bodies ──

/// An agent's WAN keypair, and what a sender seals to after checking its offer.
fn sealing_agent(seed: u8, name: &str) -> (crate::backend::jekt_seal::Recipient, ([u8; 32], [u8; 32])) {
    use agentmux_common::jekt_sign::{generate_wan_keypair, WanKeyRecord};
    let (public, private) = generate_wan_keypair([seed; 32]);
    let record = WanKeyRecord::certify(&[9; 32], name, "stable", &public, "stockroom", 1_792_000_000).unwrap();
    let offer = crate::backend::jekt_seal::offer(&record.instance_id, name, &public, &private).unwrap();
    (crate::backend::jekt_seal::check_offer(&offer, &record, name).unwrap(), (public, private))
}

fn sealed_row(id: &str, text: &str, to: &crate::backend::jekt_seal::Recipient, agent: &str) -> PendingInj {
    pulled(serde_json::json!({ "id": id, "message": crate::muxbus::body_seal::seal(text, to, agent).unwrap() }))
}

#[test]
fn a_sealed_body_is_opened_before_anything_reads_it() {
    let (to, keys) = sealing_agent(1, "lazo");
    let mut injections = vec![sealed_row("inj-1", "the plan, as written", &to, "lazo"), pulled(serde_json::json!({ "id": "inj-2", "message": "plain" }))];
    let left = super::steps::open_bodies("lazo", &mut injections, |_| Some(keys));
    assert_eq!(left, 0);
    assert_eq!(injections.iter().map(|i| i.message.as_str()).collect::<Vec<_>>(), ["the plan, as written", "plain"]);
    // What is delivered is the text, whatever the relay stored.
    assert_eq!(wan_request(&injections[0], "lazo").message, "the plan, as written");
}

#[test]
fn a_body_that_does_not_open_here_is_taken_out_and_the_others_stay() {
    let (to, keys) = sealing_agent(1, "lazo");
    let (_, other_keys) = sealing_agent(2, "lazo");
    let mut injections = vec![
        sealed_row("inj-1", "for another install", &to, "lazo"),
        sealed_row("inj-2", "for this one", &to, "lazo"),
        sealed_row("inj-3", "for another agent", &to, "lark"),
    ];
    // This install holds another key for lazo: the first and the third do not open (the third is for lark).
    assert_eq!(super::steps::open_bodies("lazo", &mut injections, |_| Some(other_keys)), 3);
    assert!(injections.is_empty());
    // No key for the agent here at all.
    let mut injections = vec![sealed_row("inj-4", "x", &to, "lazo")];
    assert_eq!(super::steps::open_bodies("lazo", &mut injections, |_| None), 1);
    // The right key opens the second only.
    let mut injections = vec![sealed_row("inj-5", "for this one", &to, "lazo"), sealed_row("inj-6", "for lark", &to, "lark")];
    assert_eq!(super::steps::open_bodies("lazo", &mut injections, |_| Some(keys)), 1);
    assert_eq!(injections.len(), 1);
    assert_eq!(injections[0].message, "for this one");
}

#[tokio::test]
async fn a_sealed_body_that_does_not_open_is_not_claimed_and_a_plain_one_beside_it_is() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    // The tests have no WAN identity: nothing here can open a seal.
    let (to, _) = sealing_agent(1, &agent);
    let (base, asked) = relay(vec![won(&["inj-2"])]).await;

    let pulled = PendingResp { injections: vec![sealed_row("inj-1", "sealed words", &to, &agent), self::pulled(serde_json::json!({ "id": "inj-2", "source_agent": "camper", "message": "plain words" }))], expired: Vec::new() };
    claim(&base, &agent, handler, pulled, true).await;

    let claims = body_of(&asked, "POST /reactive/ack");
    assert_eq!(claims.iter().map(|c| c["injection_ids"].clone()).collect::<Vec<_>>(), [serde_json::json!(["inj-2"])], "only the plain one is claimed");
    let typed = typed.lock().unwrap().join("\n");
    assert!(typed.contains("plain words") && !typed.contains("sealed words") && !typed.contains(crate::muxbus::body_seal::PREFIX), "{typed}");
}

#[tokio::test]
async fn a_pull_of_only_sealed_bodies_that_do_not_open_claims_nothing() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    let (to, _) = sealing_agent(1, &agent);
    let (base, asked) = relay(vec![]).await;

    let pulled = PendingResp { injections: vec![sealed_row("inj-1", "sealed words", &to, &agent)], expired: Vec::new() };
    assert!(matches!(claim(&base, &agent, handler, pulled, true).await, AgentSyncOutcome::Ok));

    assert!(lines(&asked).is_empty(), "nothing claimed, nothing released");
    assert!(typed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_message_for_an_agent_agentmux_stopped_goes_back_to_the_relay_while_it_starts() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent_name());
    crate::muxbus::server_hooks::TEST_SLEEPING.lock().unwrap().push(agent.clone());
    // Notes are held through the process-wide handler, so the agent is known there for one to show.
    let global = crate::backend::reactive::handler::get_global_handler();
    global.register_agent(&agent, &format!("blk-global-{agent}"), None).unwrap();
    let (base, asked) = relay(vec![won(&["inj-1"]), released()]).await;

    claim(&base, &agent, handler, rows(serde_json::json!([{ "id": "inj-1", "message": "[muxreview] reviewed" }])), true).await;

    assert_eq!(lines(&asked), ["POST /reactive/ack", "POST /reactive/release"]);
    assert!(typed.lock().unwrap().is_empty());
    assert!(!crate::muxbus::delivery_status::has_left_at_relay(&agent));
    let told = global.holds_system_note(&agent, crate::muxbus::delivery_status::notes::LIMITED_KEY);
    assert!(!told, "it was only asleep: no note that it could not work");
    crate::muxbus::server_hooks::TEST_SLEEPING.lock().unwrap().retain(|a| a != &agent);
}

/// A stopped agent's relayed message is waiting, not left because the agent could not work: no note about it, and it is
/// not claimed and handed back again on every pull.
#[tokio::test]
async fn a_relayed_message_that_waits_for_a_start_is_given_back_once_and_no_note_is_queued() {
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    // Notes are held on the process's own handler.
    let global = crate::backend::reactive::handler::get_global_handler();
    let block = format!("notes-{agent}");
    global.register_agent(&agent, &block, None).unwrap();
    crate::muxbus::server_hooks::TEST_WAITING.lock().unwrap().push(agent.clone());
    let pulled = || rows(serde_json::json!([{ "id": "inj-1", "message": "[muxreview] reviewed" }]));
    let (base, asked) = relay(vec![won(&["inj-1"]), released()]).await;

    claim(&base, &agent, handler, pulled(), true).await;
    assert_eq!(lines(&asked), ["POST /reactive/ack", "POST /reactive/release"]);
    claim(&base, &agent, handler, pulled(), true).await;
    assert_eq!(lines(&asked).len(), 2, "not claimed again while it waits: {:?}", lines(&asked));
    assert!(typed.lock().unwrap().is_empty());

    crate::muxbus::server_hooks::TEST_WAITING.lock().unwrap().retain(|a| a != &agent);
    let (base, asked) = relay(vec![won(&["inj-1"])]).await;
    claim(&base, &agent, handler, pulled(), true).await;
    assert_eq!(lines(&asked), ["POST /reactive/ack"]);
    assert_eq!(typed.lock().unwrap().join("").matches("[muxreview] reviewed").count(), 1);

    let (message, notes) = crate::backend::reactive::held_notes::attach(&block, "hi");
    notes.delivered();
    assert_eq!(message, "hi", "nothing to tell: the message only waited");
    global.unregister_block(&block);
}

/// A relayed message that only waits in its agent's queue has not landed: the copies it replaced are told when it is written.
#[tokio::test]
async fn a_relayed_message_that_only_waits_in_a_queue_is_not_called_delivered() {
    use crate::backend::jekt_receipts::{take_waiting, tell_when_resent, Owed};
    let agent = agent_name();
    let (handler, typed) = live_pane(&agent);
    crate::muxbus::server_hooks::TEST_QUEUED.lock().unwrap().push("inj-queued-1".to_string());
    let owed = Owed { msg: "m-replaced".into(), env: "hash".into(), from: "loap".into(), to: "sender".into(), ..Default::default() };
    tell_when_resent("inj-queued-1", vec![owed]);
    let (base, _asked) = relay(vec![won(&["inj-queued-1"])]).await;
    claim(&base, &agent, handler, rows(serde_json::json!([{ "id": "inj-queued-1", "message": "hello" }])), true).await;
    assert_eq!(typed.lock().unwrap().join("").matches("hello").count(), 1);
    assert_eq!(take_waiting("inj-queued-1").len(), 1, "not told while it waits");
}

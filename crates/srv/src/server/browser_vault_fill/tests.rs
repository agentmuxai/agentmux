// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Browser` `fill` with `vault`: the decision table, and the whole flow against a
//! stand-in for the host.

use std::sync::{Arc, Mutex};

use axum::extract::{Path, State as AxState};
use axum::routing::post;
use axum::Router;

use super::*;
use crate::backend::vault::uses::Decision;
use crate::backend::vault::seal;
use crate::backend::vault::{create, NewEntry};

const VALUE: &str = "123-45-6789";

#[test]
fn the_decision_table_asks_unless_the_site_is_granted_and_the_field_fits() {
    // (origin known, password-like, fillable, granted, fits)
    assert_eq!(plan(true, false, true, true, true), Plan::Go);
    assert_eq!(plan(true, false, true, false, true), Plan::Ask { offer_always: true, reason: "the first time this entry is used on this site" });
    assert!(matches!(plan(true, false, true, true, false), Plan::Ask { offer_always: false, .. }), "a granted site but a field that doesn't fit asks");
    assert!(matches!(plan(true, false, true, false, false), Plan::Ask { offer_always: false, .. }), "\"Always\" only when it fits");
    assert!(matches!(plan(false, false, true, true, true), Plan::Refuse(_)), "no known site");
    assert!(matches!(plan(true, true, true, true, true), Plan::Refuse(m) if m.contains("password")), "never a password, granted or not");
    assert!(matches!(plan(true, false, false, true, true), Plan::Refuse(m) if m.contains("takes typed text")));
}

/// What the stand-in host saw, and what it answers.
#[derive(Default)]
struct Host {
    seen: Mutex<Vec<(String, Value)>>,
    field: Mutex<Value>,
    /// What the host says the form's card fields are.
    card: Mutex<Value>,
}

async fn host_route(AxState(h): AxState<Arc<Host>>, Path(route): Path<String>, Json(body): Json<Value>) -> Json<Value> {
    h.seen.lock().unwrap().push((route.clone(), body));
    match route.as_str() {
        "field_info" => Json(json!({ "ok": true, "data": h.field.lock().unwrap().clone() })),
        "card_form" => Json(json!({ "ok": true, "data": h.card.lock().unwrap().clone() })),
        "vault_fill" => Json(json!({ "ok": true, "data": { "filled": true, "validation": "", "changed_by_page": false } })),
        _ => Json(json!({ "ok": false, "error": "unknown" })),
    }
}

fn ssn_field(origin: &str) -> Value {
    json!({
        "origin": origin,
        "page": format!("{origin}/form"),
        "label": "Social Security Number",
        "fingerprint": "fp-1",
        "slots": ["tax-id"],
        "password_like": false,
        "fillable": true,
    })
}

struct Setup {
    state: AppState,
    host: Arc<Host>,
    auth: UiAutomationAuth,
    entry: String,
    /// The agent's permanent uid, which its standing grant is kept under; empty for an agent with none.
    uid: String,
}

async fn setup(field: Value) -> Setup {
    setup_with(field, true).await
}

async fn setup_with(field: Value, with_uid: bool) -> Setup {
    seal::use_test_key();
    let state = crate::server::tests::test_state();
    let host = Arc::new(Host::default());
    *host.field.lock().unwrap() = field;
    let app = Router::new().route("/agentmux/browser/:route", post(host_route)).with_state(host.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port, token: "host-token".into() });

    let agent = format!("filler-{}", uuid::Uuid::new_v4());
    let block = format!("block-{}", uuid::Uuid::new_v4());
    let uid = if with_uid { format!("uid-{}", uuid::Uuid::new_v4().simple()) } else { String::new() };
    state.reactive_handler.register_agent_full(&agent, &block, None, 1, None, Some(uid.as_str()).filter(|u| !u.is_empty()), "test.runtime").unwrap();
    let key = state.mstore.agent_jekt_key_ensure(&agent).unwrap();
    let ts = agentmux_common::time::now_secs();
    let sig = agentmux_common::jekt_sign::sign_jekt(&key, "ui-automation-identity", &agent, "__srv__", ts, "");
    let auth = UiAutomationAuth { agent_id: agent, ts_secs: ts, sig };
    let entry = create(
        &state.identity_store,
        NewEntry {
            kind: "ssn".into(),
            label: "Alex".into(),
            fields: Default::default(),
            tags: vec![],
            parts: crate::backend::vault::seal::Parts([("value".to_string(), VALUE.to_string())].into()),
        },
    )
    .unwrap();
    Setup { state, host, auth, entry, uid }
}

async fn fill(s: &Setup, vault: &str) -> (StatusCode, Value) {
    let req = VaultFillRequest { auth: s.auth.clone(), pane: None, ref_: "e7".into(), vault: Some(vault.into()), request_kind: None, request_label: None, reason: Some("fill the form for the test".into()) };
    let resp = handle_vault_fill(State(s.state.clone()), None, Json(req)).await;
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

/// Answers `agent`'s waiting use as the person would (through the host). The
/// registry is shared by every test, so it looks only at this agent's.
async fn answer_when_asked(agent: String, decision: Decision) -> UseRequest {
    for _ in 0..200 {
        if let Some(u) = uses::uses().list().into_iter().find(|u| u.agent == agent) {
            uses::uses().answer(&u.id, UseAnswer::of(decision));
            return u;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the use was never asked about");
}

fn routes(s: &Setup) -> Vec<String> {
    s.host.seen.lock().unwrap().iter().map(|(r, _)| r.clone()).collect()
}

fn typed(s: &Setup) -> Option<Value> {
    s.host.seen.lock().unwrap().iter().find(|(r, _)| r == "vault_fill").map(|(_, b)| b.clone())
}

fn activity_text(s: &Setup) -> String {
    serde_json::to_string(&crate::backend::vault::activity(&s.state.identity_store, 20).unwrap()).unwrap()
}

#[tokio::test]
async fn a_first_use_asks_the_person_and_the_value_never_reaches_the_agent() {
    let s = setup(ssn_field("https://irs.gov")).await;
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let (status, body) = fill(&s, &s.entry).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let asked = ask.await.unwrap();
    assert_eq!((asked.origin.as_str(), asked.field.as_str(), asked.entry_label.as_str()), ("https://irs.gov", "Social Security Number", "Alex"));
    assert!(asked.offer_always, "the field looks like an SSN");
    assert_eq!(asked.what, "Social Security number");

    // What the agent gets back.
    assert_eq!(body["data"]["filled_from_vault"], s.entry.as_str());
    assert_eq!(body["data"]["value"], "[secret: hidden]");
    assert!(!body.to_string().contains("123-45"), "{body}");
    // What the host was asked to type, bound to the site and field the person saw.
    let sent = typed(&s).expect("the host was asked to type");
    assert_eq!(sent["text"], VALUE);
    assert_eq!((sent["expect_origin"].as_str(), sent["expect_fingerprint"].as_str()), (Some("https://irs.gov"), Some("fp-1")));
    assert_eq!(routes(&s), ["field_info", "vault_fill"]);
    // The trail says what, where and the outcome, and never the value.
    let log = activity_text(&s);
    assert!(log.contains("filled a web form") && log.contains("https://irs.gov") && log.contains("done"), "{log}");
    assert!(!log.contains("123-45"), "{log}");
    // Once is once: no grant.
    assert!(!s.state.identity_store.vault_grant_check(&s.entry, "https://irs.gov").unwrap());
    // What the agent said it wants the entry for is on the card and in the entry's history.
    assert_eq!(asked.agent_reason, "fill the form for the test");
    let rows = crate::backend::vault::activity(&s.state.identity_store, 20).unwrap();
    assert_eq!(rows.iter().find(|r| r.action == "filled a web form").unwrap().reason, "fill the form for the test");
}

#[tokio::test]
async fn a_fill_from_an_entry_without_a_reason_is_refused_before_the_host_or_the_person_is_asked() {
    let s = setup(ssn_field("https://irs.gov")).await;
    for reason in [None, Some("short".to_string())] {
        let req = VaultFillRequest { auth: s.auth.clone(), pane: None, ref_: "e7".into(), vault: Some(s.entry.clone()), request_kind: None, request_label: None, reason };
        let resp = handle_vault_fill(State(s.state.clone()), None, Json(req)).await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        assert!(String::from_utf8_lossy(&body).contains("a reason is required"), "{body:?}");
    }
    assert!(routes(&s).is_empty(), "the host was never asked");
    assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id), "the person was never asked");
}

// The agent's call can be dropped while the person still has the prompt open: the request goes
// and every window is told, so the prompt doesn't stay.
#[tokio::test]
async fn a_dropped_call_takes_its_prompt_down() {
    let s = setup(ssn_field("https://irs.gov")).await;
    let agent = s.auth.agent_id.clone();
    let asking = {
        let (state, auth, entry) = (s.state.clone(), s.auth.clone(), s.entry.clone());
        tokio::spawn(async move {
            let req = VaultFillRequest { auth, pane: None, ref_: "e7".into(), vault: Some(entry), request_kind: None, request_label: None, reason: Some("fill the form for the test".into()) };
            handle_vault_fill(State(state), None, Json(req)).await
        })
    };
    let mut asked = None;
    for _ in 0..200 {
        asked = uses::uses().list().into_iter().find(|u| u.agent == agent);
        if asked.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let asked = asked.expect("the use was asked about");
    asking.abort();
    let _ = asking.await;
    assert!(uses::uses().get(&asked.id).is_none(), "the dropped call's request is gone");
    assert!(!uses::uses().answer(&asked.id, UseAnswer::of(Decision::Once)), "and it can't be answered");
    assert!(typed(&s).is_none());
}

#[tokio::test]
async fn always_grants_the_site_and_the_next_fill_doesnt_ask() {
    let s = setup(ssn_field("https://irs.gov")).await;
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Always));
    assert_eq!(fill(&s, &s.entry).await.0, StatusCode::OK);
    ask.await.unwrap();
    assert!(s.state.identity_store.vault_grant_check(&s.entry, "https://irs.gov").unwrap());

    // Granted site, field that fits: typed with no question.
    let (status, body) = fill(&s, &s.entry).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id), "it didn't ask");
    assert_eq!(routes(&s).iter().filter(|r| *r == "vault_fill").count(), 2);

    // The same entry on another site asks again.
    *s.host.field.lock().unwrap() = ssn_field("https://evil.example");
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Deny));
    let (status, body) = fill(&s, &s.entry).await;
    ask.await.unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(routes(&s).iter().filter(|r| *r == "vault_fill").count(), 2, "nothing was typed");

    // A revoked grant asks again.
    s.state.identity_store.vault_grant_revoke(&s.entry, "https://irs.gov").unwrap();
    *s.host.field.lock().unwrap() = ssn_field("https://irs.gov");
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    assert_eq!(fill(&s, &s.entry).await.0, StatusCode::OK);
    ask.await.unwrap();
}

#[tokio::test]
async fn a_field_that_doesnt_look_like_an_ssn_asks_and_offers_no_always() {
    // A comment box: the case a tricked agent would use to put the SSN where it can read it back.
    let mut comment = ssn_field("https://irs.gov");
    comment["slots"] = json!([]);
    comment["label"] = json!("Leave a comment");
    let s = setup(comment).await;
    {
        let created = s.state.identity_store.vault_get(&s.entry).unwrap().unwrap().created_at;
        s.state.identity_store.vault_grant_add(&s.entry, "https://irs.gov", 1, created).unwrap();
    }
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Deny));
    let (status, _) = fill(&s, &s.entry).await;
    let asked = ask.await.unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(!asked.offer_always);
    assert!(asked.reason.contains("doesn't look like"), "{}", asked.reason);
    assert!(typed(&s).is_none(), "Deny leaves the box empty");
    assert!(activity_text(&s).contains("denied"));
}

#[tokio::test]
async fn a_password_field_and_a_login_are_refused_without_asking() {
    let mut pw = ssn_field("https://irs.gov");
    pw["password_like"] = json!(true);
    let s = setup(pw).await;
    let (status, body) = fill(&s, &s.entry).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.to_string().contains("password or one-time-code"), "{body}");
    assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id) && typed(&s).is_none());

    let login = create(
        &s.state.identity_store,
        NewEntry {
            kind: "login".into(),
            label: "Example".into(),
            fields: [("site".to_string(), "https://example.com".to_string())].into(),
            tags: vec![],
            parts: crate::backend::vault::seal::Parts([("password".to_string(), "hunter2".to_string())].into()),
        },
    )
    .unwrap();
    let (status, body) = fill(&s, &login).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.to_string().contains("password"), "{body}");
    assert!(routes(&s).iter().all(|r| r != "vault_fill"));
}

#[tokio::test]
async fn an_unknown_entry_or_part_is_refused_by_name() {
    let s = setup(ssn_field("https://irs.gov")).await;
    let (status, body) = fill(&s, "no-such-entry").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.to_string().contains("no Vault entry"));
    let (status, body) = fill(&s, &format!("{}.cvc", s.entry)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.to_string().contains("its parts are value"), "{body}");
    assert!(routes(&s).is_empty(), "the host wasn't asked about a field");
}

#[tokio::test]
async fn an_unverified_caller_is_refused_before_anything_is_read() {
    let s = setup(ssn_field("https://irs.gov")).await;
    let mut forged = s.auth.clone();
    forged.sig = "not-a-signature".into();
    let req = VaultFillRequest { auth: forged, pane: None, ref_: "e7".into(), vault: Some(s.entry.clone()), request_kind: None, request_label: None, reason: Some("fill the form for the test".into()) };
    let resp = handle_vault_fill(State(s.state.clone()), None, Json(req)).await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    assert!(routes(&s).is_empty());
}

// An error from the host that quotes the value (a date parser's does) never reaches the agent.
#[tokio::test]
async fn a_host_error_that_quotes_the_value_is_cleaned_before_the_agent_sees_it() {
    let s = setup(ssn_field("https://irs.gov")).await;
    {
        let created = s.state.identity_store.vault_get(&s.entry).unwrap().unwrap().created_at;
        s.state.identity_store.vault_grant_add(&s.entry, "https://irs.gov", 1, created).unwrap();
    }
    let app = Router::new().route(
        "/agentmux/browser/:route",
        post(|Path(route): Path<String>| async move {
            if route == "field_info" {
                Json(json!({ "ok": true, "data": ssn_field("https://irs.gov") }))
            } else {
                Json(json!({ "ok": false, "error": "\"123-45-6789\" isn't a real date" }))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    *s.state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port, token: "host-token".into() });
    let (status, body) = fill(&s, &s.entry).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(!body.to_string().contains("123-45"), "{body}");
    assert!(body.to_string().contains("[hidden]") && body.to_string().contains("isn't a real date"), "{body}");
    assert!(!activity_text(&s).contains("123-45"));
}

#[tokio::test]
async fn the_host_refusing_the_fill_is_reported_as_failed_and_leaks_nothing() {
    let s = setup(ssn_field("https://irs.gov")).await;
    {
        let created = s.state.identity_store.vault_get(&s.entry).unwrap().unwrap().created_at;
        s.state.identity_store.vault_grant_add(&s.entry, "https://irs.gov", 1, created).unwrap();
    }
    // A host that answers the fill with an error.
    let app = Router::new().route(
        "/agentmux/browser/:route",
        post(|Path(route): Path<String>| async move {
            if route == "field_info" {
                Json(json!({ "ok": true, "data": ssn_field("https://irs.gov") }))
            } else {
                Json(json!({ "ok": false, "error": "the field changed while the person was reading the approval, so nothing was typed" }))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    *s.state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port, token: "host-token".into() });
    let (status, body) = fill(&s, &s.entry).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.to_string().contains("nothing was typed") && !body.to_string().contains("123-45"), "{body}");
    assert!(activity_text(&s).contains("failed"));
}

// A page's validation message can echo what it was just given; it is cleaned like an error.
#[tokio::test]
async fn a_validation_message_that_echoes_the_value_in_any_form_is_not_shown() {
    let s = setup(ssn_field("https://irs.gov")).await;
    let created = s.state.identity_store.vault_get(&s.entry).unwrap().unwrap().created_at;
    s.state.identity_store.vault_grant_add(&s.entry, "https://irs.gov", 1, created).unwrap();
    let app = Router::new().route(
        "/agentmux/browser/:route",
        post(|Path(route): Path<String>| async move {
            if route == "field_info" {
                Json(json!({ "ok": true, "data": ssn_field("https://irs.gov") }))
            } else {
                Json(json!({ "ok": true, "data": { "filled": true, "validation": "123456789 is not accepted", "changed_by_page": false } }))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    *s.state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port, token: "host-token".into() });
    let (status, body) = fill(&s, &s.entry).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.to_string().contains("123-45"), "{body}");
    assert!(!body.to_string().contains("123456789") && body.to_string().contains("flagged the value as invalid"), "{body}");
}

// An entry deleted and made again while the person decided has the same id: what they
// approved was the old one, so nothing is typed from the new one.
#[tokio::test]
async fn an_entry_made_again_while_the_person_decided_is_not_typed() {
    let s = setup(ssn_field("https://irs.gov")).await;
    let old = vault_get_created(&s);
    let again = NewEntry {
        kind: "ssn".into(),
        label: "Alex".into(),
        fields: Default::default(),
        tags: vec![],
        parts: crate::backend::vault::seal::Parts([("value".to_string(), "999-99-9999".to_string())].into()),
    };
    crate::backend::vault::delete(&s.state.identity_store, &s.entry).unwrap();
    // `created_at` has a one-millisecond clock.
    tokio::time::sleep(Duration::from_millis(5)).await;
    let id = create(&s.state.identity_store, again).unwrap();
    assert_eq!(id, s.entry, "the same kind and label get the same id");
    let err = crate::backend::vault::value_for_fill(&s.state.identity_store, &id, old, "value").err().unwrap();
    assert!(err.contains("replaced"), "{err}");
    assert!(!err.contains("999"));
}

fn vault_get_created(s: &Setup) -> i64 {
    s.state.identity_store.vault_get(&s.entry).unwrap().unwrap().created_at
}

// ── A value nobody has stored yet: the person types it in the prompt (spec §6.5) ──

async fn request_value(s: &Setup, kind: &str, label: &str) -> (StatusCode, Value) {
    let req = VaultFillRequest { auth: s.auth.clone(), pane: None, ref_: "e7".into(), vault: None, request_kind: Some(kind.into()), request_label: Some(label.into()), reason: None };
    let resp = handle_vault_fill(State(s.state.clone()), None, Json(req)).await;
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

/// Answers `agent`'s waiting use with a typed value, as the person would.
async fn type_when_asked(agent: String, value: &'static str, save: bool) -> UseRequest {
    for _ in 0..200 {
        if let Some(u) = uses::uses().list().into_iter().find(|u| u.agent == agent) {
            uses::uses().answer(&u.id, UseAnswer { decision: Decision::Once, value: Some(value.to_string().into()), save, by: uses::By::Person, choice: None, share: None });
            return u;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the use was never asked about");
}

#[tokio::test]
async fn a_value_the_person_types_is_filled_and_forgotten_unless_they_keep_it() {
    let s = setup(ssn_field("https://irs.gov")).await;
    let before = s.state.identity_store.vault_count().unwrap();
    let typing = tokio::spawn(type_when_asked(s.auth.agent_id.clone(), "987-65-4321", false));
    let (status, body) = request_value(&s, "ssn", "Sam's SSN").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let asked = typing.await.unwrap();
    assert!(asked.needs_value && !asked.offer_always, "the person types it, and no Always");
    assert_eq!((asked.entry_label.as_str(), asked.kind.as_str(), asked.what.as_str()), ("Sam's SSN", "ssn", "Social Security number"));
    assert!(asked.reason.contains("no Vault entry"), "{}", asked.reason);

    // The host was asked to type what the person typed, bound to the site and field they saw.
    let sent = typed(&s).expect("typed");
    assert_eq!(sent["text"], "987-65-4321");
    assert_eq!((sent["expect_origin"].as_str(), sent["expect_fingerprint"].as_str()), (Some("https://irs.gov"), Some("fp-1")));
    // The agent hears it was filled, by the person, and not kept; never the value.
    assert_eq!(body["data"]["typed_by_the_person"], true);
    assert_eq!(body["data"]["kept_in_vault"], false);
    assert!(!body.to_string().contains("987-65"), "{body}");
    assert_eq!(s.state.identity_store.vault_count().unwrap(), before, "nothing was kept");
    let log = activity_text(&s);
    assert!(log.contains("typed by the person") && !log.contains("987-65"), "{log}");
}

#[tokio::test]
async fn saving_a_typed_value_keeps_it_with_a_grant_for_the_site() {
    let s = setup(ssn_field("https://irs.gov")).await;
    let typing = tokio::spawn(type_when_asked(s.auth.agent_id.clone(), "987-65-4321", true));
    let (status, body) = request_value(&s, "ssn", "Sam's SSN").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    typing.await.unwrap();
    assert_eq!(body["data"]["kept_in_vault"], true);
    let id = body["data"]["filled_from_vault"].as_str().unwrap().to_string();
    assert_eq!(id, "ssn-sam-s-ssn");
    let row = s.state.identity_store.vault_get(&id).unwrap().expect("kept");
    assert_eq!(row.label, "Sam's SSN");
    let opened = seal::open(&seal::test_key(), &id, &row.sealed).unwrap();
    assert_eq!(opened.get("value"), Some("987-65-4321"));
    assert!(s.state.identity_store.vault_grant_check(&id, "https://irs.gov").unwrap(), "the field fits, so the site is granted");
    assert!(!body.to_string().contains("987-65"), "{body}");
    // The next fill from it asks nothing.
    let (status, again) = fill(&s, &id).await;
    assert_eq!(status, StatusCode::OK, "{again}");
}

#[tokio::test]
async fn saving_into_a_field_that_doesnt_fit_keeps_the_value_without_a_grant() {
    let mut comment = ssn_field("https://irs.gov");
    comment["slots"] = json!([]);
    let s = setup(comment).await;
    let typing = tokio::spawn(type_when_asked(s.auth.agent_id.clone(), "987-65-4321", true));
    let (status, body) = request_value(&s, "ssn", "Sam's SSN").await;
    typing.await.unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["data"]["filled_from_vault"].as_str().unwrap();
    assert!(!s.state.identity_store.vault_grant_check(id, "https://irs.gov").unwrap());
}

#[tokio::test]
async fn a_request_for_a_value_is_refused_for_a_password_a_login_a_bad_kind_or_no_label() {
    let mut pw = ssn_field("https://irs.gov");
    pw["password_like"] = json!(true);
    let s = setup(pw).await;
    let (status, body) = request_value(&s, "ssn", "x").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.to_string().contains("password or one-time-code"), "{body}");
    for (kind, label, why) in [("login", "Example", "password"), ("rocket", "x", "unknown kind"), ("ssn", "  ", "needs a label")] {
        let (status, body) = request_value(&s, kind, label).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{kind}: {body}");
        assert!(body.to_string().contains(why), "{kind}: {body}");
    }
    assert!(typed(&s).is_none() && uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id));
    // An entry and a request for a value together is a mistake.
    let req = VaultFillRequest { auth: s.auth.clone(), pane: None, ref_: "e7".into(), vault: Some(s.entry.clone()), request_kind: Some("ssn".into()), request_label: Some("x".into()), reason: Some("fill the form for the test".into()) };
    let resp = handle_vault_fill(State(s.state.clone()), None, Json(req)).await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn denying_a_request_for_a_value_types_nothing() {
    let s = setup(ssn_field("https://irs.gov")).await;
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Deny));
    let (status, _) = request_value(&s, "ssn", "Sam's SSN").await;
    ask.await.unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(typed(&s).is_none());
}

// A fill the person typed is a success in the pane's Log, not a refusal.
#[test]
fn every_kind_of_success_reads_as_allowed_in_the_pane_log() {
    assert_eq!(how_of("done"), How::Allowed);
    assert_eq!(how_of("done (typed by the person)"), How::Allowed);
    assert_eq!(how_of("denied"), How::Declined);
    assert_eq!(how_of("timed out"), How::TimedOut);
    assert_eq!(how_of("failed"), How::Refused("failed".into()));
}

// A whole card: one question, then every card field of the form.

const CARD_NUMBER: &str = "4111111111111111";

fn card_field(slot: &str, select: bool) -> Value {
    json!({ "ref": format!("e-{slot}"), "label": slot, "fingerprint": format!("fp-{slot}"), "slot": slot, "select": select, "max_length": null, "placeholder": "", "pattern": "" })
}

fn card_form(origin: &str, fields: Vec<Value>) -> Value {
    json!({ "origin": origin, "page": format!("{origin}/pay"), "fields": fields })
}

fn make_card(s: &Setup, year: &str, with_zip: bool) -> String {
    let mut parts = vec![("number", CARD_NUMBER), ("exp_month", "03"), ("exp_year", year), ("cvc", "123"), ("name", "Alex Doe")];
    if with_zip {
        parts.push(("zip", "94107"));
    }
    create(
        &s.state.identity_store,
        NewEntry {
            kind: "card".into(),
            label: "Probe Visa".into(),
            fields: Default::default(),
            tags: vec![],
            parts: crate::backend::vault::seal::Parts(parts.into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()),
        },
    )
    .unwrap()
}

fn typed_all(s: &Setup) -> Vec<Value> {
    s.host.seen.lock().unwrap().iter().filter(|(r, _)| r == "vault_fill").map(|(_, b)| b.clone()).collect()
}

#[tokio::test]
async fn a_whole_card_is_filled_after_one_question_and_no_value_reaches_the_agent() {
    let s = setup(ssn_field("https://shop.example")).await;
    *s.host.card.lock().unwrap() = card_form(
        "https://shop.example",
        vec![card_field("card-number", false), card_field("card-exp-month", true), card_field("card-exp-year", true), card_field("card-cvc", false), card_field("card-name", false), card_field("card-zip", false)],
    );
    let card = make_card(&s, "2099", true);
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let (status, body) = fill(&s, &card).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let asked = ask.await.unwrap();
    assert!(asked.what.starts_with("Visa •••• 1111, expires 03/99"), "{}", asked.what);
    assert!(asked.field.contains("number") && asked.field.contains("security code") && asked.field.contains("ZIP"), "{}", asked.field);
    assert!(asked.offer_always, "every field looks like the card's");

    let sent = typed_all(&s);
    assert_eq!(sent.len(), 6, "{sent:?}");
    let by = |slot: &str| sent.iter().find(|b| b["ref"] == format!("e-{slot}")).unwrap().clone();
    assert_eq!(by("card-number")["text"], CARD_NUMBER);
    assert_eq!((by("card-exp-month")["text"].as_str(), by("card-exp-month")["choose"].as_str()), (Some("03"), Some("month")));
    assert_eq!((by("card-exp-year")["text"].as_str(), by("card-exp-year")["choose"].as_str()), (Some("2099"), Some("year")));
    assert_eq!((by("card-cvc")["text"].as_str(), by("card-cvc")["choose"].as_str()), (Some("123"), None));
    assert_eq!(by("card-zip")["text"], "94107");
    assert_eq!(by("card-number")["expect_fingerprint"], "fp-card-number");

    assert_eq!(body["data"]["parts_filled"], json!(["number", "expiry", "security code", "name", "ZIP"]));
    for secret in [CARD_NUMBER, "94107", "Alex Doe"] {
        assert!(!body.to_string().contains(secret), "{body}");
        assert!(!activity_text(&s).contains(secret), "{}", activity_text(&s));
    }
    assert_eq!(body["data"]["value"], "[secret: hidden]");
    // The brand, last four and expiry are in the person's approval only, never in what the agent gets.
    for shown_to_the_person in ["1111", "Visa", "expires", "03/99"] {
        assert!(!body.to_string().contains(shown_to_the_person), "{shown_to_the_person}: {body}");
    }
    assert!(!s.state.identity_store.vault_grant_check(&card, "https://shop.example").unwrap(), "once is once");
}

#[tokio::test]
async fn a_part_the_card_lacks_is_listed_by_name_and_the_rest_is_filled() {
    let s = setup(ssn_field("https://shop.example")).await;
    *s.host.card.lock().unwrap() = card_form("https://shop.example", vec![card_field("card-number", false), card_field("card-cvc", false), card_field("card-zip", false)]);
    let card = make_card(&s, "2099", false);
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let (status, body) = fill(&s, &card).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    ask.await.unwrap();
    assert_eq!(body["data"]["parts_filled"], json!(["number", "security code"]));
    assert_eq!(body["data"]["parts_left"][0]["part"], "ZIP");
    assert_eq!(body["data"]["parts_left"][0]["why"], "the card has no billing ZIP saved");
    assert_eq!(typed_all(&s).len(), 2);
}

#[tokio::test]
async fn an_expired_card_asks_every_time_with_no_always_even_after_one_was_given() {
    let s = setup(ssn_field("https://shop.example")).await;
    *s.host.card.lock().unwrap() = card_form("https://shop.example", vec![card_field("card-number", false), card_field("card-cvc", false)]);
    let card = make_card(&s, "2020", true);
    let created = s.state.identity_store.vault_get(&card).unwrap().unwrap().created_at;
    s.state.identity_store.vault_grant_add(&card, "https://shop.example", agentmux_common::time::now_ms(), created).unwrap();
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let (status, body) = fill(&s, &card).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let asked = ask.await.unwrap();
    assert!(!asked.offer_always, "no Always for an expired card");
    assert!(asked.what.contains("expired 03/2020"), "{}", asked.what);
    assert_eq!(asked.reason, "the card has expired");
}

#[tokio::test]
async fn a_granted_card_that_is_current_fills_without_asking() {
    let s = setup(ssn_field("https://shop.example")).await;
    *s.host.card.lock().unwrap() = card_form("https://shop.example", vec![card_field("card-number", false)]);
    let card = make_card(&s, "2099", true);
    let created = s.state.identity_store.vault_get(&card).unwrap().unwrap().created_at;
    s.state.identity_store.vault_grant_add(&card, "https://shop.example", agentmux_common::time::now_ms(), created).unwrap();
    let (status, body) = fill(&s, &card).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id));
    assert_eq!(typed_all(&s).len(), 1);
}

#[tokio::test]
async fn a_form_with_no_card_number_expiry_or_code_is_refused_before_anyone_is_asked() {
    let s = setup(ssn_field("https://shop.example")).await;
    *s.host.card.lock().unwrap() = card_form("https://shop.example", vec![card_field("card-zip", false), card_field("card-name", false)]);
    let card = make_card(&s, "2099", true);
    let (status, body) = fill(&s, &card).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains(&format!("{card}.<part>")), "{body}");
    assert!(typed_all(&s).is_empty());
    assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id));
}

#[tokio::test]
async fn a_card_named_with_a_part_still_fills_one_field() {
    let s = setup(ssn_field("https://shop.example")).await;
    let card = make_card(&s, "2099", true);
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let (status, body) = fill(&s, &format!("{card}.cvc")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    ask.await.unwrap();
    assert_eq!(routes(&s), ["field_info", "vault_fill"]);
    assert_eq!(body["data"]["part"], "cvc");
}

// The picker: `card` with no default, or a named card the person may swap.

/// Answers `agent`'s waiting use as the person would, picking `card` (or none).
async fn pick_when_asked(agent: String, decision: Decision, card: Option<String>) -> UseRequest {
    for _ in 0..200 {
        if let Some(u) = uses::uses().list().into_iter().find(|u| u.agent == agent) {
            uses::uses().answer(&u.id, UseAnswer { choice: card, ..UseAnswer::of(decision) });
            return u;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the use was never asked about");
}

/// A second card, in the same Vault, with its own number and label.
fn make_second_card(s: &Setup, number: &str, label: &str) -> String {
    create(
        &s.state.identity_store,
        NewEntry {
            kind: "card".into(),
            label: label.into(),
            fields: Default::default(),
            tags: vec![],
            parts: crate::backend::vault::seal::Parts([("number", number), ("exp_month", "03"), ("exp_year", "2099"), ("cvc", "456")].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()),
        },
    )
    .unwrap()
}

fn one_card_form() -> Value {
    card_form("https://shop.example", vec![card_field("card-number", false), card_field("card-cvc", false)])
}

#[tokio::test]
async fn card_with_no_default_is_picked_by_the_person_and_the_picked_card_is_filled() {
    let s = setup(ssn_field("https://shop.example")).await;
    *s.host.card.lock().unwrap() = one_card_form();
    let first = make_card(&s, "2099", true);
    let second = make_second_card(&s, "5555555555554444", "Probe Mastercard");
    let ask = tokio::spawn(pick_when_asked(s.auth.agent_id.clone(), Decision::Once, Some(second.clone())));
    let (status, body) = fill(&s, "card").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let asked = ask.await.unwrap();
    // Nothing is preselected, both cards are offered, and "Always" is the per-card decision of the handler.
    assert_eq!((asked.entry_id.as_str(), asked.what.as_str()), ("", "card"));
    let offered: Vec<&str> = asked.choices.as_ref().unwrap().iter().map(|c| c.id.as_str()).collect();
    assert!(offered.contains(&first.as_str()) && offered.contains(&second.as_str()) && offered.len() == 2, "{offered:?}");
    assert!(asked.choices.as_ref().unwrap().iter().all(|c| c.detail.contains("••••")), "{:?}", asked.choices);
    assert_eq!(typed_all(&s)[0]["text"], "5555555555554444", "the card the person picked is the one typed");
    assert_eq!(body["data"]["filled_from_vault"], second);
    assert!(!body.to_string().contains("5555") && !body.to_string().contains("Mastercard"), "{body}");
}

#[tokio::test]
async fn a_named_card_can_be_swapped_for_another_when_the_person_has_more_than_one() {
    let s = setup(ssn_field("https://shop.example")).await;
    *s.host.card.lock().unwrap() = one_card_form();
    let first = make_card(&s, "2099", true);
    let second = make_second_card(&s, "5555555555554444", "Probe Mastercard");
    let ask = tokio::spawn(pick_when_asked(s.auth.agent_id.clone(), Decision::Once, Some(second.clone())));
    let (status, body) = fill(&s, &first).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let asked = ask.await.unwrap();
    assert_eq!(asked.entry_id, first, "the agent's card is preselected");
    assert_eq!(asked.choices.as_ref().map(Vec::len), Some(2));
    assert_eq!(typed_all(&s)[0]["text"], "5555555555554444");
    assert_eq!(body["data"]["filled_from_vault"], second);

    // With one card only, nobody picks.
    let lone = setup(ssn_field("https://shop.example")).await;
    *lone.host.card.lock().unwrap() = one_card_form();
    let only = make_card(&lone, "2099", true);
    let ask = tokio::spawn(answer_when_asked(lone.auth.agent_id.clone(), Decision::Once));
    let (status, body) = fill(&lone, &only).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(ask.await.unwrap().choices.is_none());
}

#[tokio::test]
async fn an_always_for_the_picked_card_is_for_that_card_on_that_site() {
    let s = setup(ssn_field("https://shop.example")).await;
    *s.host.card.lock().unwrap() = one_card_form();
    let first = make_card(&s, "2099", true);
    let second = make_second_card(&s, "5555555555554444", "Probe Mastercard");
    let ask = tokio::spawn(pick_when_asked(s.auth.agent_id.clone(), Decision::Always, Some(second.clone())));
    let (status, body) = fill(&s, &first).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    ask.await.unwrap();
    assert!(s.state.identity_store.vault_grant_check(&second, "https://shop.example").unwrap(), "the picked card is granted");
    assert!(!s.state.identity_store.vault_grant_check(&first, "https://shop.example").unwrap(), "the one the agent named is not");
}

#[tokio::test]
async fn nobody_picking_a_card_types_nothing_and_a_no_picks_nothing() {
    let s = setup(ssn_field("https://shop.example")).await;
    *s.host.card.lock().unwrap() = one_card_form();
    make_card(&s, "2099", true);
    make_second_card(&s, "5555555555554444", "Probe Mastercard");
    // An answer with no card (not possible through the host, which asks for one) fills nothing.
    let ask = tokio::spawn(pick_when_asked(s.auth.agent_id.clone(), Decision::Once, None));
    let (status, body) = fill(&s, "card").await;
    ask.await.unwrap();
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("no card was chosen"), "{body}");
    assert!(typed_all(&s).is_empty());
    // A no.
    let ask = tokio::spawn(pick_when_asked(s.auth.agent_id.clone(), Decision::Deny, None));
    let (status, _) = fill(&s, "card").await;
    ask.await.unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(typed_all(&s).is_empty());
}

/// The card sealed with something else, as one changed under another Vault key would be: it no longer opens.
fn break_card(s: &Setup, id: &str) {
    let mut row = s.state.identity_store.vault_get(id).unwrap().expect("the card");
    row.sealed = vec![0u8; row.sealed.len().max(32)];
    assert!(s.state.identity_store.vault_update(&row).unwrap());
}

#[tokio::test]
async fn a_card_that_does_not_open_stops_no_other_fill_and_is_never_offered() {
    let s = setup(ssn_field("https://shop.example")).await;
    *s.host.card.lock().unwrap() = one_card_form();
    let good = make_card(&s, "2099", true);
    let bad = make_second_card(&s, "5555555555554444", "Probe Mastercard");
    break_card(&s, &bad);
    // A named card still fills, and the broken one is not among the choices (so nobody picks).
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let (status, body) = fill(&s, &good).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(ask.await.unwrap().choices.is_none());
    // With no default, the person picks among the cards that open: the broken one is not there.
    let ask = tokio::spawn(pick_when_asked(s.auth.agent_id.clone(), Decision::Once, Some(good.clone())));
    let (status, body) = fill(&s, "card").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let offered: Vec<String> = ask.await.unwrap().choices.unwrap().into_iter().map(|c| c.id).collect();
    assert_eq!(offered, [good]);
}

#[tokio::test]
async fn a_card_that_is_the_only_one_and_does_not_open_says_so_and_asks_nobody() {
    let s = setup(ssn_field("https://shop.example")).await;
    *s.host.card.lock().unwrap() = one_card_form();
    let only = make_second_card(&s, "5555555555554444", "Probe Mastercard");
    break_card(&s, &only);
    let (status, body) = fill(&s, "card").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("no card saved that can be filled"), "{body}");
    assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id));
}

#[tokio::test]
async fn card_with_no_card_saved_says_so_and_asks_nobody() {
    let s = setup(ssn_field("https://shop.example")).await;
    *s.host.card.lock().unwrap() = one_card_form();
    let (status, body) = fill(&s, "card").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("you have no card saved"), "{body}");
    assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id));
}

// What the page did to the value is said without showing it; a request that names no entry and no typed
// value, or both, is refused by name.
#[tokio::test]
async fn a_page_that_reformats_the_value_is_noted_and_never_quoted() {
    let s = setup(ssn_field("https://irs.gov")).await;
    let created = s.state.identity_store.vault_get(&s.entry).unwrap().unwrap().created_at;
    s.state.identity_store.vault_grant_add(&s.entry, "https://irs.gov", 1, created).unwrap();
    let app = Router::new().route(
        "/agentmux/browser/:route",
        post(|Path(route): Path<String>| async move {
            if route == "field_info" {
                Json(json!({ "ok": true, "data": ssn_field("https://irs.gov") }))
            } else {
                Json(json!({ "ok": true, "data": { "filled": true, "validation": "", "changed_by_page": true } }))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    *s.state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port, token: "host-token".into() });
    let (status, body) = fill(&s, &s.entry).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["note"], "the page shortened or reformatted the value", "{body}");
    assert_eq!(body["data"]["value"], "[secret: hidden]");
    assert!(body["data"].get("validation").is_none(), "{body}");
    assert!(!body.to_string().contains("123-45"), "{body}");
}

#[tokio::test]
async fn a_request_must_name_an_entry_or_ask_for_a_value_and_not_both_or_neither() {
    let s = setup(ssn_field("https://irs.gov")).await;
    let ask = |vault: Option<&str>, kind: Option<&str>| {
        let req = VaultFillRequest {
            auth: s.auth.clone(),
            pane: None,
            ref_: "e7".into(),
            vault: vault.map(str::to_string),
            request_kind: kind.map(str::to_string),
            request_label: Some("Alex".into()),
            reason: Some("fill the form for the test".into()),
        };
        let state = s.state.clone();
        async move {
            let resp = handle_vault_fill(State(state), None, Json(req)).await;
            let status = resp.status();
            let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
            (status, String::from_utf8_lossy(&body).to_string())
        }
    };
    for (vault, kind) in [(Some(s.entry.as_str()), Some("ssn")), (None, None)] {
        let (status, body) = ask(vault, kind).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(body.contains("name an entry (vault), or ask for a value (request_value), not both"), "{body}");
    }
    assert!(routes(&s).is_empty(), "the host was not asked about the field");
}

// "Accept always for <agent>": the agent's own standing grant for one entry on one site.

fn api_key_field(origin: &str) -> Value {
    json!({ "origin": origin, "page": format!("{origin}/settings"), "label": "API key", "fingerprint": "fp-2", "slots": ["api-key"], "password_like": false, "fillable": true })
}

/// A setup whose agent has a permanent uid, and an API key entry (not an ID or a card) to fill.
async fn api_key_setup(origin: &str) -> (Setup, String) {
    let s = setup(api_key_field(origin)).await;
    let uid = s.uid.clone();
    let entry = create(
        &s.state.identity_store,
        NewEntry { kind: "api-key".into(), label: format!("Mail {}", uuid::Uuid::new_v4().simple()), fields: Default::default(), tags: vec![], parts: crate::backend::vault::seal::Parts([("value".to_string(), "sk_live_abcdefgh1234".to_string())].into()) },
    )
    .unwrap();
    (Setup { entry, ..s }, uid)
}

#[tokio::test]
async fn always_is_this_agents_own_on_this_site_and_a_new_site_or_another_agent_asks_again() {
    use crate::backend::vault::agent_grants;
    let (s, uid) = api_key_setup("https://mail.example").await;
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Always));
    assert_eq!(fill(&s, &s.entry).await.0, StatusCode::OK);
    let shown = ask.await.unwrap();
    assert!(shown.offer_always && shown.agent_grant, "the card says Accept always for <agent>");
    let store = &s.state.identity_store;
    assert!(agent_grants::held(store, &s.entry, (&s.auth.agent_id, &uid), agent_grants::FILL, "https://mail.example"), "kept under the agent's uid and the site");
    assert!(!store.vault_grant_check(&s.entry, "https://mail.example").unwrap(), "not a grant any agent may use");
    let log = activity_text(&s);
    assert!(log.contains("let an agent fill it without asking"), "the grant is in the history: {log}");

    // The same agent on the same site fills with no question, and the history says it used the grant.
    let (status, body) = fill(&s, &s.entry).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id), "it didn't ask");
    assert!(activity_text(&s).contains("done, under its standing grant"));

    // Another site asks again, and its card names the site.
    *s.host.field.lock().unwrap() = api_key_field("https://evil.example");
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Deny));
    assert_eq!(fill(&s, &s.entry).await.0, StatusCode::FORBIDDEN);
    assert_eq!(ask.await.unwrap().origin, "https://evil.example");

    // Another agent, on the same site, is asked: the grant is not the site's.
    *s.host.field.lock().unwrap() = api_key_field("https://mail.example");
    let other = format!("other-{}", uuid::Uuid::new_v4());
    s.state.reactive_handler.register_agent_full(&other, &format!("block-{}", uuid::Uuid::new_v4()), None, 2, None, Some("uid-another-agent"), "test.runtime").unwrap();
    let key = s.state.mstore.agent_jekt_key_ensure(&other).unwrap();
    let ts = agentmux_common::time::now_secs();
    let sig = agentmux_common::jekt_sign::sign_jekt(&key, "ui-automation-identity", &other, "__srv__", ts, "");
    let theirs = Setup { auth: UiAutomationAuth { agent_id: other.clone(), ts_secs: ts, sig }, state: s.state.clone(), host: s.host.clone(), entry: s.entry.clone(), uid: "uid-another-agent".into() };
    let ask = tokio::spawn(answer_when_asked(other, Decision::Deny));
    assert_eq!(fill(&theirs, &s.entry).await.0, StatusCode::FORBIDDEN);
    ask.await.unwrap();

    // Taking it back asks at once.
    let key = agent_grants::key(&uid, agent_grants::FILL, "https://mail.example");
    assert!(store.vault_grant_revoke(&s.entry, &key).unwrap());
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    assert_eq!(fill(&s, &s.entry).await.0, StatusCode::OK);
    ask.await.unwrap();
}

#[tokio::test]
async fn an_agent_without_a_uid_is_offered_no_always_for_an_entry_that_is_not_an_id_or_a_card() {
    let s = setup_with(api_key_field("https://mail.example"), false).await;
    let entry = create(
        &s.state.identity_store,
        NewEntry { kind: "api-key".into(), label: format!("Mail {}", uuid::Uuid::new_v4().simple()), fields: Default::default(), tags: vec![], parts: crate::backend::vault::seal::Parts([("value".to_string(), "sk_live_abcdefgh1234".to_string())].into()) },
    )
    .unwrap();
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    assert_eq!(fill(&s, &entry).await.0, StatusCode::OK);
    let shown = ask.await.unwrap();
    assert!(!shown.offer_always && !shown.agent_grant, "no uid, no standing grant to keep it under");
}

#[tokio::test]
async fn an_id_keeps_its_site_grant_and_is_offered_no_agent_grant() {
    let s = setup(ssn_field("https://irs.gov")).await;
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Always));
    assert_eq!(fill(&s, &s.entry).await.0, StatusCode::OK);
    let shown = ask.await.unwrap();
    assert!(shown.offer_always && !shown.agent_grant);
}

#[test]
fn auto_approve_covers_a_login_fill_and_no_other_kind() {
    assert!(covered_by_auto_approve("login"));
    for kind in ["api-key", "note", "card", "ssn", "passport", "bank-account"] {
        assert!(!covered_by_auto_approve(kind), "{kind} still asks");
    }
}

/// [`card_field`] under the reference `r`, declared by the page's markup or not.
fn field_at(r: &str, slot: &str, declared: bool) -> Value {
    let mut f = card_field(slot, false);
    f["ref"] = json!(r);
    f["fingerprint"] = json!(format!("fp-{r}"));
    f["declared"] = json!(declared);
    f
}

#[tokio::test]
async fn the_field_the_agent_named_gets_its_part_and_a_part_with_several_fields_is_left() {
    let s = setup(ssn_field("https://shop.example")).await;
    // `fill` names "e7": the second card number field. Two code fields, neither named nor declared.
    let fields = vec![field_at("e-other", "card-number", false), field_at("e7", "card-number", false), field_at("e-code-a", "card-cvc", false), field_at("e-code-b", "card-cvc", false)];
    *s.host.card.lock().unwrap() = card_form("https://shop.example", fields);
    let card = make_card(&s, "2099", true);
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let (status, body) = fill(&s, &card).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    ask.await.unwrap();
    let sent = typed_all(&s);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["ref"], "e7");
    assert_eq!(body["data"]["parts_left"][0]["part"], "security code");
}

#[tokio::test]
async fn the_declared_field_wins_over_one_that_only_looks_like_the_part() {
    let s = setup(ssn_field("https://shop.example")).await;
    let fields = vec![field_at("e-looks", "card-number", false), field_at("e-declared", "card-number", true)];
    *s.host.card.lock().unwrap() = card_form("https://shop.example", fields);
    let card = make_card(&s, "2099", true);
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let (status, body) = fill(&s, &card).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    ask.await.unwrap();
    assert_eq!(typed_all(&s)[0]["ref"], "e-declared");
}

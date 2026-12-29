// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use axum::body::Body;
use axum::http::Request;
use tower::ServiceExt;

const HOST: (&str, &str) = ("X-Host-Token", "host-ipc-token");

async fn send(app: &axum::Router, req: Request<Body>) -> (StatusCode, Value) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

fn post(uri: &str, headers: &[(&str, &str)], body: Value) -> Request<Body> {
    let mut b = Request::builder().uri(uri).method("POST").header("X-AuthKey", "test-secret-key").header("Content-Type", "application/json");
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    b.body(Body::from(body.to_string())).unwrap()
}

fn get(uri: &str) -> Request<Body> {
    Request::builder().uri(uri).header("X-AuthKey", "test-secret-key").body(Body::empty()).unwrap()
}

async fn app() -> axum::Router {
    crate::backend::vault::seal::use_test_key();
    let state = crate::server::tests::test_state();
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: "host-ipc-token".into() });
    crate::server::build_router(state)
}

fn new_ssn() -> Value {
    json!({ "op": "create", "kind": "ssn", "label": "Alex", "fields": { "owner": "Alex" }, "parts": { "value": "123-45-6789" } })
}

// §5.4: the instance key every agent holds can't write or read the Vault
// through the pane's route; only the host's token can.
#[tokio::test]
async fn only_the_host_reaches_the_panes_route() {
    let app = app().await;
    for op in [new_ssn(), json!({ "op": "list" }), json!({ "op": "delete", "id": "ssn-alex" })] {
        let (s, body) = send(&app, post("/api/v1/host/vault", &[], op.clone())).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{op}");
        assert!(body.to_string().contains("only the AgentMux host"));
        let (s, _) = send(&app, post("/api/v1/host/vault", &[("X-Host-Token", "a-guess")], op)).await;
        assert_eq!(s, StatusCode::FORBIDDEN);
    }
}

#[tokio::test]
async fn vault_key_backup_and_restore_are_host_only_and_the_kept_row_names_the_key_home() {
    let app = app().await;
    let path = std::env::temp_dir().join(format!("agentmux-key-test-{}.vaultkey", std::process::id()));
    let path_s = path.to_string_lossy().into_owned();
    for op in [
        json!({ "op": "key_backup", "path": path_s.as_str(), "passphrase": "correct horse battery" }),
        json!({ "op": "key_restore", "path": path_s.as_str(), "passphrase": "correct horse battery" }),
    ] {
        let (s, body) = send(&app, post("/api/v1/host/vault", &[], op.clone())).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{op}: {body}");
        let (s, body) = send(&app, post("/api/v1/vault", &[], op)).await;
        assert_ne!(s, StatusCode::OK, "the agent route does not reach the key: {body}");
    }
    // A refused backup is still a line in the Vault's activity.
    let (s, body) = send(&app, post("/api/v1/host/vault", &[HOST], json!({ "op": "key_backup", "path": path_s.as_str(), "passphrase": "short" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("at least"), "{body}");
    let (s, body) = send(&app, post("/api/v1/host/vault", &[HOST], json!({ "op": "kept" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let key = body["data"]["kept"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["managed_in"] == "vault-key")
        .expect("the Vault key's row");
    assert_eq!(key["label"], "Vault key");
    assert!(key["key_home"].as_str().is_some_and(|s| !s.is_empty()));
    let (s, body) = send(&app, post("/api/v1/host/vault", &[HOST], json!({ "op": "activity", "limit": 20 }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let text = body.to_string();
    assert!(text.contains("backed up the Vault key"), "{text}");
    assert!(text.contains("refused:"), "{text}");
}

#[tokio::test]
async fn a_vault_key_reset_is_host_only_needs_a_yes_and_is_refused_while_the_key_is_held() {
    let app = app().await;
    for op in [json!({ "op": "key_reset_status" }), json!({ "op": "key_reset", "confirmed": true })] {
        let (s, body) = send(&app, post("/api/v1/host/vault", &[], op.clone())).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{op}: {body}");
        let (s, body) = send(&app, post("/api/v1/vault", &[], op)).await;
        assert_ne!(s, StatusCode::OK, "the agent route does not reach the key: {body}");
    }
    let (s, body) = send(&app, post("/api/v1/host/vault", &[HOST], json!({ "op": "key_reset_status" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert!(body["data"]["offer"].is_null(), "nothing is offered while the key is held: {body}");
    let (s, body) = send(&app, post("/api/v1/host/vault", &[HOST], json!({ "op": "key_reset" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("yes"), "{body}");
    let (s, body) = send(&app, post("/api/v1/host/vault", &[HOST], json!({ "op": "key_reset", "confirmed": true }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("still holds"), "{body}");
}

#[tokio::test]
async fn the_pane_saves_and_lists_and_agents_see_only_names() {
    let app = app().await;
    let (s, body) = send(&app, post("/api/v1/host/vault", &[HOST], new_ssn())).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let id = body["data"]["id"].as_str().unwrap().to_string();

    let (_, body) = send(&app, post("/api/v1/host/vault", &[HOST], json!({ "op": "list" }))).await;
    let entry = body["data"]["entries"].as_array().unwrap().iter().find(|e| e["id"] == id.as_str()).unwrap().clone();
    assert_eq!(entry["tail"], "6789");
    assert!(!body.to_string().contains("123-45"), "the pane never gets a whole value: {body}");

    let (s, body) = send(&app, get("/api/v1/vault")).await;
    assert_eq!(s, StatusCode::OK);
    let text = body.to_string();
    assert!(text.contains(&id) && text.contains("\"label\":\"Alex\""), "{text}");
    for leak in ["6789", "tail", "owner", "fields", "sealed"] {
        assert!(!text.contains(leak), "an agent's list has no {leak}: {text}");
    }

    let (s, _) = send(&app, post("/api/v1/host/vault", &[HOST], json!({ "op": "delete", "id": id }))).await;
    assert_eq!(s, StatusCode::OK);
    let (_, body) = send(&app, get("/api/v1/vault")).await;
    assert!(!body.to_string().contains(&id));
}

#[tokio::test]
async fn an_entry_in_a_vault_closed_to_agents_is_the_persons_alone_until_they_move_it() {
    let app = app().await;
    let ops = |op: Value| post("/api/v1/host/vault", &[HOST], op);
    // Only the host makes, changes or empties a Vault, or moves an entry.
    for op in [json!({ "op": "vault_create", "name": "Mine", "agents": "none" }), json!({ "op": "move_entry", "id": "x", "vault_id": "personal" })] {
        let (s, _) = send(&app, post("/api/v1/host/vault", &[], op)).await;
        assert_eq!(s, StatusCode::FORBIDDEN);
    }
    let (s, body) = send(&app, ops(json!({ "op": "vault_create", "name": "Mine", "agents": "none" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let vault = body["data"]["vault"]["id"].as_str().unwrap().to_string();
    let mut ssn = new_ssn();
    ssn["vault"] = json!(vault);
    let (_, body) = send(&app, ops(ssn)).await;
    let id = body["data"]["id"].as_str().unwrap().to_string();

    let (_, body) = send(&app, ops(json!({ "op": "list" }))).await;
    let entry = body["data"]["entries"].as_array().unwrap().iter().find(|e| e["id"] == id.as_str()).unwrap().clone();
    assert_eq!(entry["vault_id"], vault.as_str(), "the pane lists it with its Vault");
    assert!(body["data"]["vaults"].as_array().unwrap().iter().any(|v| v["id"] == vault.as_str() && v["agents"]["mode"] == "none"));

    let agents_see = |body: &Value| body.to_string().contains(&id);
    let (_, body) = send(&app, get("/api/v1/vault")).await;
    assert!(!agents_see(&body), "an agent that proves nothing does not see it: {body}");
    let (s, body) = send(&app, post("/api/v1/vault/list", &[], json!({ "auth": null }))).await;
    assert_eq!(s, StatusCode::OK);
    assert!(!agents_see(&body), "nor does one that sends no identity: {body}");

    let (s, _) = send(&app, ops(json!({ "op": "move_entry", "id": id, "vault_id": "personal" }))).await;
    assert_eq!(s, StatusCode::OK);
    let (_, body) = send(&app, get("/api/v1/vault")).await;
    assert!(agents_see(&body) && body.to_string().contains("\"vault\":\"Personal\""), "{body}");
    let (s, body) = send(&app, ops(json!({ "op": "vault_delete", "id": vault }))).await;
    assert_eq!(s, StatusCode::OK, "an emptied Vault can go: {body}");
}

#[tokio::test]
async fn a_vault_change_that_names_no_agents_keeps_who_may_use_it() {
    let app = app().await;
    let ops = |op: Value| post("/api/v1/host/vault", &[HOST], op);
    let (s, body) = send(&app, ops(json!({ "op": "vault_create", "name": "Closed", "agents": "none" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let id = body["data"]["vault"]["id"].as_str().unwrap().to_string();
    for (name, change) in [("Left out", json!({})), ("Null", json!({ "agents": null }))] {
        let mut op = json!({ "op": "vault_update", "id": id, "name": name });
        op.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        let (s, body) = send(&app, ops(op)).await;
        assert_eq!(s, StatusCode::OK, "{body}");
        let (_, body) = send(&app, ops(json!({ "op": "list" }))).await;
        let now = body["data"]["vaults"].as_array().unwrap().iter().find(|v| v["id"] == id.as_str()).unwrap().clone();
        assert_eq!((now["name"].as_str(), now["agents"]["mode"].as_str()), (Some(name), Some("none")));
    }
}

#[tokio::test]
async fn an_agents_request_is_answered_with_the_new_entrys_id_only() {
    let app = app().await;
    let ask = {
        let app = app.clone();
        tokio::spawn(async move {
            send(&app, post("/api/v1/vault/request", &[], json!({ "kind": "api-key", "label": "Stripe test key", "why": "run the payment tests", "wait_secs": 20 }))).await
        })
    };
    let mut req = None;
    for _ in 0..100 {
        req = requests::requests().list().into_iter().find(|r| r.label == "Stripe test key");
        if req.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let req = req.expect("the request waits for the person");
    assert_eq!(req.agent, "Something on this computer (not a verified agent)", "an unsigned request names no agent");
    assert_eq!(req.why, "run the payment tests");

    let fill = json!({ "op": "create", "request_id": req.id, "kind": "api-key", "label": "Stripe test key", "parts": { "value": "sk_test_abcdef123456" } });
    let (s, _) = send(&app, post("/api/v1/host/vault", &[], fill.clone())).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "an agent can't answer for the person");
    assert!(!ask.is_finished());
    let (s, body) = send(&app, post("/api/v1/host/vault", &[HOST], fill)).await;
    assert_eq!(s, StatusCode::OK, "{body}");

    let (s, answer) = ask.await.unwrap();
    assert_eq!(s, StatusCode::OK);
    assert_eq!(answer["status"], "created");
    assert_eq!(answer["id"], "api-key-stripe-test-key");
    assert!(!answer.to_string().contains("sk_test"), "{answer}");
}

#[tokio::test]
async fn a_request_for_what_the_vault_holds_is_answered_with_the_match_and_asks_nobody() {
    let app = app().await;
    let login = json!({ "op": "create", "kind": "login", "label": "Staging admin", "fields": { "site": "https://staging.example.com", "username": "alexander" }, "parts": { "password": "request-sentinel-6620" } });
    let (s, made) = send(&app, post("/api/v1/host/vault", &[HOST], login)).await;
    assert_eq!(s, StatusCode::OK, "{made}");
    let id = made["data"]["id"].as_str().unwrap().to_string();

    let ask = |fields: Value| post("/api/v1/vault/request", &[], json!({ "kind": "login", "label": "Staging login", "why": "sign in to the staging site", "fields": fields, "wait_secs": 1 }));
    let (s, answer) = send(&app, ask(json!({ "site": "https://staging.example.com" }))).await;
    assert_eq!(s, StatusCode::OK, "{answer}");
    assert_eq!(answer["status"], "found", "{answer}");
    assert_eq!(answer["matches"][0]["id"], id.as_str());
    assert!(!answer.to_string().contains("request-sentinel"), "no value in the answer: {answer}");
    assert!(requests::requests().list().iter().all(|r| r.label != "Staging login"), "no form was opened for the person");

    // Another site fits nothing: a form opens (and times out unanswered here).
    let (_, answer) = send(&app, ask(json!({ "site": "https://other.example.com" }))).await;
    assert_eq!(answer["status"], "pending", "{answer}");
}

#[tokio::test]
async fn a_declined_request_says_so() {
    let app = app().await;
    let ask = {
        let app = app.clone();
        tokio::spawn(async move { send(&app, post("/api/v1/vault/request", &[], json!({ "kind": "ssn", "label": "Declined one", "reason": "need it to file the form", "wait_secs": 20 }))).await })
    };
    let mut id = None;
    for _ in 0..100 {
        id = requests::requests().list().into_iter().find(|r| r.label == "Declined one").map(|r| r.id);
        if id.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (s, _) = send(&app, post("/api/v1/host/vault", &[HOST], json!({ "op": "decline_request", "request_id": id.unwrap() }))).await;
    assert_eq!(s, StatusCode::OK);
    let (_, answer) = ask.await.unwrap();
    assert_eq!(answer["status"], "declined");
}

// §5.3: only the host says a Vault pane is showing; agents only ask.
#[tokio::test]
async fn only_the_host_says_a_vault_pane_is_showing() {
    let app = app().await;
    let on_screen = |app: axum::Router| async move { send(&app, get("/api/v1/vault/on_screen")).await.1["on_screen"].clone() };
    let note = |pane: &str, on: bool| json!({ "op": "on_screen", "pane": pane, "on": on });
    assert_eq!(on_screen(app.clone()).await, json!(false));
    let (s, _) = send(&app, post("/api/v1/host/vault", &[], note("p1", true))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = send(&app, post("/api/v1/host/vault", &[HOST], note("p1", true))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(on_screen(app.clone()).await, json!(true));
    let (s, _) = send(&app, post("/api/v1/host/vault", &[], note("p1", false))).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "an agent can't clear it");
    assert_eq!(on_screen(app.clone()).await, json!(true));
    send(&app, post("/api/v1/host/vault", &[HOST], note("p1", false))).await;
    assert_eq!(on_screen(app).await, json!(false));
}

// Two Vault panes: one hiding leaves the other's note in place.
#[tokio::test]
async fn one_pane_hiding_doesnt_clear_anothers_note() {
    let app = app().await;
    let on_screen = |app: axum::Router| async move { send(&app, get("/api/v1/vault/on_screen")).await.1["on_screen"].clone() };
    let note = |pane: &str, on: bool| json!({ "op": "on_screen", "pane": pane, "on": on });
    send(&app, post("/api/v1/host/vault", &[HOST], note("p1", true))).await;
    send(&app, post("/api/v1/host/vault", &[HOST], note("p2", true))).await;
    send(&app, post("/api/v1/host/vault", &[HOST], note("p1", false))).await;
    assert_eq!(on_screen(app.clone()).await, json!(true), "p2 still shows");
    send(&app, post("/api/v1/host/vault", &[HOST], note("p2", false))).await;
    assert_eq!(on_screen(app.clone()).await, json!(false));
    let (s, _) = send(&app, post("/api/v1/host/vault", &[HOST], json!({ "op": "on_screen", "on": true }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "a note names its pane");
}

#[tokio::test]
async fn a_request_for_an_unknown_kind_or_without_a_label_is_refused() {
    let app = app().await;
    let (s, body) = send(&app, post("/api/v1/vault/request", &[], json!({ "kind": "rocket", "label": "x" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("api-key"), "it lists the kinds");
    let (s, _) = send(&app, post("/api/v1/vault/request", &[], json!({ "kind": "ssn", "label": "  " }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

// A malformed save is refused without echoing what it carried.
#[tokio::test]
async fn a_malformed_entry_is_refused_without_quoting_its_value() {
    let app = app().await;
    let bad = json!({ "op": "create", "kind": "ssn", "label": "Alex", "parts": { "value": 123456789 } });
    let (s, body) = send(&app, post("/api/v1/host/vault", &[HOST], bad)).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(!body.to_string().contains("123456789"), "{body}");
}

// Only the host can fetch a value (after the OS confirmed the person); an agent holding the instance key can't.
#[tokio::test]
async fn only_the_host_can_fetch_a_value() {
    let app = app().await;
    let (_, body) = send(&app, post("/api/v1/host/vault", &[HOST], new_ssn())).await;
    let id = body["data"]["id"].as_str().unwrap().to_string();
    let ask = json!({ "op": "reveal", "id": id, "part": "value", "action": "copied" });
    let (s, body) = send(&app, post("/api/v1/host/vault", &[], ask.clone())).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert!(!body.to_string().contains("123-45"), "{body}");
    // Not without a fresh pass, which the host makes once the person has confirmed it is them.
    let (s, body) = send(&app, post("/api/v1/host/vault", &[HOST], ask.clone())).await;
    assert_ne!(s, StatusCode::OK, "{body}");
    assert!(!body.to_string().contains("123-45"), "{body}");
    let pass = json!({ "op": "pass", "id": id, "part": "value", "action": "copied" });
    let (s, _) = send(&app, post("/api/v1/host/vault", &[], pass.clone())).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "an agent can't make a pass");
    let (s, _) = send(&app, post("/api/v1/host/vault", &[HOST], pass)).await;
    assert_eq!(s, StatusCode::OK);
    let (s, body) = send(&app, post("/api/v1/host/vault", &[HOST], ask.clone())).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["data"]["value"], "123-45-6789");
    let (s, _) = send(&app, post("/api/v1/host/vault", &[HOST], ask)).await;
    assert_ne!(s, StatusCode::OK, "a pass is spent once");
    // Nothing an agent can read carries it.
    let (_, listed) = send(&app, get("/api/v1/vault")).await;
    assert!(!listed.to_string().contains("123-45"));
    let (_, act) = send(&app, post("/api/v1/host/vault", &[HOST], json!({ "op": "activity" }))).await;
    assert!(!act.to_string().contains("copied"), "fetching for a copy isn't a copy: {act}");
    let report = json!({ "op": "record_copy", "id": id, "part": "value", "done": true });
    let (s, _) = send(&app, post("/api/v1/host/vault", &[], report.clone())).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "an agent can't write the audit trail");
    let (s, _) = send(&app, post("/api/v1/host/vault", &[HOST], report)).await;
    assert_eq!(s, StatusCode::OK);
    let (_, act) = send(&app, post("/api/v1/host/vault", &[HOST], json!({ "op": "activity" }))).await;
    assert!(act.to_string().contains("copied") && !act.to_string().contains("123-45"), "{act}");
}

// A use that needs a typed value takes it with the answer, requires it to allow, and an answer
// without one can still deny.
#[tokio::test]
async fn an_answer_to_a_request_for_a_value_carries_what_the_person_typed() {
    use crate::backend::vault::uses::{self, Decision, UseRequest};
    let app = app().await;
    let host = |body: Value| post("/api/v1/host/vault", &[HOST], body);
    let request = |id: &str| UseRequest {
        id: id.into(),
        agent: "Agent1".into(),
        entry_id: String::new(),
        entry_label: "Sam's SSN".into(),
        what: "Social Security number".into(),
        origin: "https://irs.gov".into(),
        field: "SSN".into(),
        offer_always: false,
        reason: "no entry yet".into(),
        needs_value: true,
        kind: "ssn".into(),
        requested_ms: agentmux_common::time::now_ms_u64(),
        ..Default::default()
    };
    let rx = uses::uses().ask(request("typed-1"), std::time::Duration::from_secs(120));
    let (s, body) = send(&app, host(json!({ "op": "answer_use", "id": "typed-1", "decision": "once" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "no value: {body}");
    assert!(body.to_string().contains("type the value"));
    let (s, body) = send(&app, host(json!({ "op": "answer_use", "id": "typed-1", "decision": "once", "value": "987-65-4321", "save": true }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert!(!body.to_string().contains("987-65"));
    let got = rx.await.unwrap();
    assert_eq!((got.decision, got.value.as_deref().map(String::as_str), got.save), (Decision::Once, Some("987-65-4321"), true));

    let rx = uses::uses().ask(request("typed-2"), std::time::Duration::from_secs(120));
    let (s, _) = send(&app, host(json!({ "op": "answer_use", "id": "typed-2", "decision": "deny" }))).await;
    assert_eq!(s, StatusCode::OK, "denying needs no value");
    assert_eq!(rx.await.unwrap().decision, Decision::Deny);
}

// The person's answer to an agent's use of an entry comes only from the host, "always" only
// when it was offered, and a grant can be revoked.
#[tokio::test]
async fn answering_a_use_and_revoking_a_grant_go_through_the_host_only() {
    use crate::backend::vault::uses::{self, Decision, UseRequest};
    let app = app().await;
    let host = |body: Value| post("/api/v1/host/vault", &[HOST], body);
    let use_req = |id: &str, offer_always: bool| UseRequest {
        id: id.into(),
        agent: "Agent1".into(),
        entry_id: "ssn-alex".into(),
        entry_label: "Alex".into(),
        what: "Social Security number".into(),
        origin: "https://irs.gov".into(),
        field: "SSN".into(),
        offer_always,
        reason: "a new site".into(),
        kind: "ssn".into(),
        requested_ms: agentmux_common::time::now_ms_u64(),
        ..Default::default()
    };

    let rx = uses::uses().ask(use_req("answer-1", true), std::time::Duration::from_secs(120));
    let answer = json!({ "op": "answer_use", "id": "answer-1", "decision": "always" });
    let (s, _) = send(&app, post("/api/v1/host/vault", &[], answer.clone())).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "an agent can't answer for the person");
    let (s, body) = send(&app, host(answer.clone())).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(rx.await.unwrap().decision, Decision::Always);
    let (s, body) = send(&app, host(answer)).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "answered already: {body}");

    let rx = uses::uses().ask(use_req("answer-2", false), std::time::Duration::from_secs(120));
    let (s, body) = send(&app, host(json!({ "op": "answer_use", "id": "answer-2", "decision": "always" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(body.to_string().contains("isn't offered"), "{body}");
    let (s, _) = send(&app, host(json!({ "op": "answer_use", "id": "answer-2", "decision": "sometimes" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = send(&app, host(json!({ "op": "answer_use", "id": "answer-2", "decision": "deny" }))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(rx.await.unwrap().decision, Decision::Deny);

    // Revoking a grant that isn't there is refused, and an agent can't revoke at all.
    let (_, made) = send(&app, host(new_ssn())).await;
    let id = made["data"]["id"].as_str().unwrap().to_string();
    let revoke = json!({ "op": "revoke_grant", "entry_id": id, "origin": "https://irs.gov" });
    let (s, body) = send(&app, host(revoke.clone())).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "no such grant yet: {body}");
    let (s, _) = send(&app, post("/api/v1/host/vault", &[], revoke)).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
}

// Export and import go through the host only, and a value is never in what comes back.
#[tokio::test]
async fn export_and_import_work_through_the_host_without_a_value_in_any_answer() {
    let app = app().await;
    let host = |body: Value| post("/api/v1/host/vault", &[HOST], body);
    send(&app, host(new_ssn())).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.vault").to_string_lossy().into_owned();
    let export = json!({ "op": "export", "path": path, "passphrase": "correct horse battery staple" });

    let (s, _) = send(&app, post("/api/v1/host/vault", &[], export.clone())).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "an agent can't export");
    let (s, body) = send(&app, host(json!({ "op": "export", "path": "relative.vault", "passphrase": "correct horse battery staple" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
    let (s, body) = send(&app, host(export)).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!((body["data"]["count"].clone(), body["data"]["file_name"].clone()), (json!(1), json!("out.vault")));
    assert_eq!(body["data"]["links_only"], false, "the answer says a whole export is not links only: {body}");

    let (_, body) = send(&app, host(json!({ "op": "import_inspect", "path": path }))).await;
    assert_eq!(body["data"]["needs_passphrase"], true);
    let (s, body) = send(&app, host(json!({ "op": "import_inspect", "path": path, "passphrase": "wrong wrong wrong" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(body.to_string().contains("didn't open"));
    let (_, body) = send(&app, host(json!({ "op": "import_inspect", "path": path, "passphrase": "correct horse battery staple" }))).await;
    assert!(!body.to_string().contains("123-45"), "{body}");
    let token = body["data"]["preview"]["token"].as_str().unwrap().to_string();
    assert_eq!(body["data"]["preview"]["duplicates"], 1);
    let (s, body) = send(&app, host(json!({ "op": "import_commit", "token": token, "duplicates": "keep_both" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["result"]["added"], 1);
    assert!(!body.to_string().contains("123-45"));
    let (_, listed) = send(&app, get("/api/v1/vault")).await;
    assert_eq!(listed["entries"].as_array().unwrap().len(), 2);
    let (s, body) = send(&app, host(json!({ "op": "import_commit", "token": "nope", "duplicates": "skip" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(body.to_string().contains("expired"));
    let (_, p) = send(&app, host(json!({ "op": "suggest_passphrase" }))).await;
    assert_eq!(p["data"]["passphrase"].as_str().unwrap().split('-').count(), 8);
}

// Warden's list of standing permissions is metadata only: the host reads it, an agent can't, and it
// carries labels and grants, never a value.
#[tokio::test]
async fn the_standing_permissions_are_the_hosts_to_read_and_carry_no_value() {
    let app = app().await;
    let host = |body: Value| post("/api/v1/host/vault", &[HOST], body);
    send(&app, host(new_ssn())).await;
    let (s, _) = send(&app, post("/api/v1/host/vault", &[], json!({ "op": "grants" }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body) = send(&app, host(json!({ "op": "grants" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert!(body["data"]["granted"].is_array() && !body.to_string().contains("123-45"), "{body}");
}

// A key file the host chose but that is empty is refused as a key file, not silently treated as none.
#[tokio::test]
async fn an_empty_key_file_is_a_refused_key_file_and_not_no_key_file() {
    let app = app().await;
    let host = |body: Value| post("/api/v1/host/vault", &[HOST], body);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Keyed.kdbx");
    std::fs::write(&path, include_bytes!("../../../../srv-core/src/backend/vault/import/fixtures/pykeepass_keyfile_only.kdbx")).unwrap();
    let p = path.to_string_lossy().to_string();
    let (s, none) = send(&app, host(json!({ "op": "import_inspect", "path": p }))).await;
    assert_eq!((s, none["data"]["needs_passphrase"].as_bool()), (StatusCode::OK, Some(true)));
    let (s, empty) = send(&app, host(json!({ "op": "import_inspect", "path": p, "keyfile": "" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{empty}");
    assert!(empty.to_string().contains("key file"), "{empty}");
}

// The export is a `.vault` file or, asked for, a KeePass database: the host's route only, and nothing
// else is accepted as a format.
#[tokio::test]
async fn an_export_can_be_a_keepass_database_and_only_a_known_format() {
    let app = app().await;
    let host = |body: Value| post("/api/v1/host/vault", &[HOST], body);
    send(&app, host(new_ssn())).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.kdbx").to_string_lossy().into_owned();
    let (s, _) = send(&app, post("/api/v1/host/vault", &[], json!({ "op": "export", "path": path, "format": "kdbx", "passphrase": "correct horse battery staple" }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "an agent can't export in any format");
    let (s, body) = send(&app, host(json!({ "op": "export", "path": path, "format": "zip", "passphrase": "correct horse battery staple" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
    let (s, body) = send(&app, host(json!({ "op": "export", "path": path, "format": "kdbx", "passphrase": "correct horse battery staple" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(&bytes[..4], &[0x03, 0xD9, 0xA2, 0x9A]);
    assert!(!body.to_string().contains("123-45"), "{body}");
}

#[tokio::test]
async fn an_export_of_the_linked_entries_only_is_a_vault_file_with_no_value_in_it() {
    let app = app().await;
    let host = |body: Value| post("/api/v1/host/vault", &[HOST], body);
    send(&app, host(new_ssn())).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("links.vault").to_string_lossy().into_owned();
    let links = |format: &str| json!({ "op": "export", "path": path, "format": format, "links_only": true, "passphrase": "correct horse battery staple" });
    // With no linked entry there is nothing to write, whatever else the Vault holds.
    let (s, body) = send(&app, host(links("vault"))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("no linked entries"), "{body}");
    let link = json!({ "op": "create", "kind": "api-key", "label": "Mail provider key", "fields": { "link": "only", "source_kind": "aws-secret", "source_location": "prod/mailer" }, "parts": {} });
    let (s, body) = send(&app, host(link)).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    // No other format carries a link.
    let (s, body) = send(&app, host(links("kdbx"))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("as a Vault file"), "{body}");
    // The link alone is written: the SSN beside it holds a value and stays out.
    let (s, body) = send(&app, host(links("vault"))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!((body["data"]["count"].clone(), body["data"]["file_name"].clone()), (json!(1), json!("links.vault")));
    let (_, body) = send(&app, host(json!({ "op": "import_inspect", "path": path, "passphrase": "correct horse battery staple" }))).await;
    assert_eq!(body["data"]["preview"]["total"], 1, "{body}");
    assert!(!body.to_string().contains("123-45"), "{body}");
}

/// A state and a signed identity for a registered agent, as `Vault` `generate` sends.
fn signed_agent(state: &AppState) -> agentmux_common::api_types::UiAutomationAuth {
    let agent = format!("maker-{}", uuid::Uuid::new_v4());
    let block = format!("block-{}", uuid::Uuid::new_v4());
    state.reactive_handler.register_agent(&agent, &block, None).unwrap();
    let key = state.mstore.agent_jekt_key_ensure(&agent).unwrap();
    let ts = agentmux_common::time::now_secs();
    let sig = agentmux_common::jekt_sign::sign_jekt(&key, "ui-automation-identity", &agent, "__srv__", ts, "");
    agentmux_common::api_types::UiAutomationAuth { agent_id: agent, ts_secs: ts, sig }
}

// A window finds a parked agent's own row by the permanent id, so a request for a new entry carries it.
#[tokio::test]
async fn a_request_for_a_new_entry_carries_the_asking_agents_uid() {
    crate::backend::vault::seal::use_test_key();
    let state = crate::server::tests::test_state();
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: "host-ipc-token".into() });
    let (agent, block, uid) = (format!("asker-{}", uuid::Uuid::new_v4()), format!("block-{}", uuid::Uuid::new_v4()), uuid::Uuid::new_v4().to_string());
    state.reactive_handler.register_agent_full(&agent, &block, None, 0, None, Some(&uid), "test.vault").unwrap();
    let key = state.mstore.agent_jekt_key_ensure(&agent).unwrap();
    let ts = agentmux_common::time::now_secs();
    let sig = agentmux_common::jekt_sign::sign_jekt(&key, "ui-automation-identity", &agent, "__srv__", ts, "");
    let auth = agentmux_common::api_types::UiAutomationAuth { agent_id: agent, ts_secs: ts, sig };
    let app = crate::server::build_router(state);
    let label = format!("Upload token {}", uuid::Uuid::new_v4().simple());

    let (s, body) = send(&app, post("/api/v1/vault/request", &[], json!({ "kind": "api-key", "label": label, "why": "upload a build", "wait_secs": 0, "auth": auth }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let filed = requests::requests().list().into_iter().find(|r| r.label == label).expect("the form is waiting");
    assert_eq!(filed.agent_uid, uid);
}

// §4.1 of the generate spec: the answer names the entry and never holds its value.
#[tokio::test]
async fn generate_answers_with_the_entry_and_never_the_value() {
    crate::backend::vault::seal::use_test_key();
    let state = crate::server::tests::test_state();
    let auth = signed_agent(&state);
    let app = crate::server::build_router(state.clone());
    let (s, body) = send(
        &app,
        post("/api/v1/vault/generate", &[], json!({ "kind": "api-key", "label": "Webhook signing secret", "why": "sign test webhooks", "auth": auth })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let id = body["id"].as_str().unwrap().to_string();
    assert_eq!(body["status"], "created");
    crate::backend::vault::pass::issue(&id, "value", "revealed");
    let value = crate::backend::vault::reveal(&state.identity_store, &id, "value", "revealed").unwrap();
    assert!(!body.to_string().contains(value.as_str()), "the answer holds the value");
    let rows = crate::backend::vault::activity(&state.identity_store, 10).unwrap();
    assert!(rows.iter().any(|r| r.action == "generated" && r.actor == format!("agent:{}", auth.agent_id)));
}

#[tokio::test]
async fn generate_refuses_a_caller_without_a_proven_identity() {
    let app = app().await;
    let (s, body) = send(&app, post("/api/v1/vault/generate", &[], json!({ "kind": "api-key", "label": "x" }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    let forged = json!({ "agent_id": "AgentY", "ts_secs": agentmux_common::time::now_secs(), "sig": "00" });
    let (s, _) = send(&app, post("/api/v1/vault/generate", &[], json!({ "kind": "api-key", "label": "x", "auth": forged }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (_, list) = send(&app, get("/api/v1/vault")).await;
    assert_eq!(list["entries"], json!([]));
}

// QTest, 2026-10-27: a request asked again after the session ended opened a second form.
// The same agent asking for the same entry gets the one request, then its answer.
#[tokio::test]
async fn asking_again_for_the_same_entry_opens_no_second_form() {
    crate::backend::vault::seal::use_test_key();
    let state = crate::server::tests::test_state();
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: "host-ipc-token".into() });
    let auth = signed_agent(&state);
    let app = crate::server::build_router(state);
    let label = format!("Store client secret {}", uuid::Uuid::new_v4().simple());
    let ask = json!({ "kind": "api-key", "label": label, "why": "sign the Store upload", "wait_secs": 0, "auth": auth });

    let (s, first) = send(&app, post("/api/v1/vault/request", &[], ask.clone())).await;
    assert_eq!(s, StatusCode::OK, "{first}");
    assert_eq!(first["status"], "pending");
    let (_, second) = send(&app, post("/api/v1/vault/request", &[], ask.clone())).await;
    assert_eq!(second["status"], "pending");
    assert_eq!(second["request_id"], first["request_id"], "the retry joins the open request");
    assert_eq!(requests::requests().list().iter().filter(|r| r.label == label).count(), 1, "one form");

    let fill = json!({ "op": "create", "request_id": first["request_id"], "kind": "api-key", "label": label, "parts": { "value": "client-secret-value-123" } });
    let (s, body) = send(&app, post("/api/v1/host/vault", &[HOST], fill)).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (_, third) = send(&app, post("/api/v1/vault/request", &[], ask)).await;
    // The entry the person saved now fits the request, so the retry is answered with it, as an entry found.
    assert_eq!(third["status"], "found", "{third}");
    assert_eq!(third["matches"][0]["id"], body["data"]["id"]);
    assert!(!third.to_string().contains("client-secret-value"));
}

// The window holds a request's countdown while the person is in its card; only
// the host can, and only for one still waiting.
#[tokio::test]
async fn holding_a_countdown_goes_through_the_host_only() {
    use crate::backend::vault::uses::{self, UseRequest};
    let app = app().await;
    let req = UseRequest { id: "hold-1".into(), agent: "Agent1".into(), entry_label: "GitHub token".into(), kind: "api-key".into(), ..Default::default() };
    let _rx = uses::uses().ask(req, std::time::Duration::from_secs(120));
    let before = uses::uses().get("hold-1").unwrap().deadline_ms;
    let hold = json!({ "op": "hold_use", "id": "hold-1" });
    let (s, _) = send(&app, post("/api/v1/host/vault", &[], hold.clone())).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "an agent can't hold one");
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    let (s, body) = send(&app, post("/api/v1/host/vault", &[HOST], hold)).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert!(uses::uses().get("hold-1").unwrap().deadline_ms >= before, "held, never shortened");
    let (s, _) = send(&app, post("/api/v1/host/vault", &[HOST], json!({ "op": "hold_use", "id": "no-such" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    uses::uses().forget("hold-1");
}

// A whole-card question with a picker: the person's choice must be one of its cards, an expired one
// takes no "Always", and a card must be chosen to allow.
#[tokio::test]
async fn a_card_pick_must_be_one_of_the_questions_cards_and_never_always_for_an_expired_one() {
    use crate::backend::vault::uses::{self, Decision, UseChoice, UseRequest};
    let app = app().await;
    let host = |body: Value| post("/api/v1/host/vault", &[HOST], body);
    let choice = |id: &str, expired: bool| UseChoice { id: id.into(), label: id.into(), detail: format!("Visa {id}"), expired, default: false };
    let request = |id: &str, entry_id: &str| UseRequest {
        id: id.into(),
        agent: "Builder".into(),
        entry_id: entry_id.into(),
        entry_label: "a card".into(),
        what: "card".into(),
        origin: "https://shop.example".into(),
        field: "the card fields: number".into(),
        offer_always: true,
        reason: "no card was named".into(),
        kind: "card".into(),
        requested_ms: agentmux_common::time::now_ms_u64(),
        choices: Some(vec![choice("card-a", false), choice("card-old", true)]),
        ..Default::default()
    };

    // Nothing preselected: a card is needed to allow, but not to deny.
    let rx = uses::uses().ask(request("pick-1", ""), std::time::Duration::from_secs(120));
    let (s, body) = send(&app, host(json!({ "op": "answer_use", "id": "pick-1", "decision": "once" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("choose a card"), "{body}");
    // An id the agent or a page made up is not a choice.
    let (s, body) = send(&app, host(json!({ "op": "answer_use", "id": "pick-1", "decision": "once", "choice": "card-elsewhere" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("isn't one of the choices"), "{body}");
    // An expired card is allowed once, never always.
    let (s, body) = send(&app, host(json!({ "op": "answer_use", "id": "pick-1", "decision": "always", "choice": "card-old" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("Always isn't offered for that card"), "{body}");
    let (s, body) = send(&app, host(json!({ "op": "answer_use", "id": "pick-1", "decision": "always", "choice": "card-a" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let got = rx.await.unwrap();
    assert_eq!((got.decision, got.choice.as_deref()), (Decision::Always, Some("card-a")));

    // A preselected card stands when none is picked; a no carries no choice.
    let rx = uses::uses().ask(request("pick-2", "card-a"), std::time::Duration::from_secs(120));
    let (s, _) = send(&app, host(json!({ "op": "answer_use", "id": "pick-2", "decision": "once" }))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(rx.await.unwrap().choice.as_deref(), Some("card-a"));
    let rx = uses::uses().ask(request("pick-3", ""), std::time::Duration::from_secs(120));
    let (s, _) = send(&app, host(json!({ "op": "answer_use", "id": "pick-3", "decision": "deny" }))).await;
    assert_eq!(s, StatusCode::OK, "denying needs no card");
    assert_eq!(rx.await.unwrap().choice, None);
}

// What the pane's route says to an operation it does not know, and to the small reads and refusals
// that no other test reaches.
#[tokio::test]
async fn an_operation_that_does_not_exist_is_refused_by_name() {
    let app = app().await;
    let host = |body: Value| post("/api/v1/host/vault", &[HOST], body);
    let (s, body) = send(&app, host(json!({ "op": "frobnicate" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains(r#"unknown Vault operation \"frobnicate\""#), "{body}");
    let (s, body) = send(&app, host(json!({}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains(r#"unknown Vault operation \"\""#), "{body}");
}

#[tokio::test]
async fn the_waiting_requests_and_the_kept_keys_are_plain_lists() {
    let app = app().await;
    let host = |body: Value| post("/api/v1/host/vault", &[HOST], body);
    let (s, body) = send(&app, host(json!({ "op": "requests" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert!(body["data"]["requests"].is_array() && body["data"]["uses"].is_array(), "{body}");
    let (s, body) = send(&app, host(json!({ "op": "kept" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert!(body["data"]["kept"].is_array(), "{body}");
}

#[tokio::test]
async fn cancelling_an_import_that_is_not_there_is_not_an_error() {
    let app = app().await;
    let (s, body) = send(&app, post("/api/v1/host/vault", &[HOST], json!({ "op": "import_cancel", "token": "nope" }))).await;
    assert_eq!((s, body["ok"].as_bool()), (StatusCode::OK, Some(true)), "{body}");
}

#[tokio::test]
async fn a_pane_note_needs_a_pane_id_of_a_sane_length() {
    let app = app().await;
    let host = |body: Value| post("/api/v1/host/vault", &[HOST], body);
    for pane in ["", "   ", &"p".repeat(129)] {
        let (s, body) = send(&app, host(json!({ "op": "on_screen", "pane": pane, "on": true }))).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{pane:?}: {body}");
        assert!(body.to_string().contains("on_screen needs the pane's id"), "{body}");
    }
    let (s, _) = send(&app, host(json!({ "op": "on_screen", "pane": "p".repeat(128), "on": true }))).await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test]
async fn an_import_with_a_bad_column_mapping_or_a_key_file_that_is_not_base64_is_refused() {
    let app = app().await;
    let host = |body: Value| post("/api/v1/host/vault", &[HOST], body);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Any.csv");
    std::fs::write(&path, "a,b\n1,2\n").unwrap();
    let p = path.to_string_lossy().to_string();
    let (s, body) = send(&app, host(json!({ "op": "import_inspect", "path": p, "mapping": "not a mapping" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("invalid column mapping"), "{body}");
    let (s, body) = send(&app, host(json!({ "op": "import_inspect", "path": p, "keyfile": "!!not base64!!" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("wasn't passed on intact"), "{body}");
}

// The person's switch for an agent is the window's: the host's token reaches it, the agent route and a guess do not, and
// the list shows an agent turned off even with no line of its own.
#[tokio::test]
async fn the_switch_that_turns_an_agent_off_is_the_hosts_and_the_list_shows_it() {
    let app = app().await;
    let off = json!({ "op": "agent_use_off", "agent": "switch-a" });
    let (s, _) = send(&app, post("/api/v1/host/vault", &[], off.clone())).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body) = send(&app, post("/api/v1/vault", &[], off.clone())).await;
    assert_ne!(s, StatusCode::OK, "the agent route does not reach the switch: {body}");
    let (s, body) = send(&app, post("/api/v1/host/vault", &[HOST], off)).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (_, body) = send(&app, post("/api/v1/host/vault", &[HOST], json!({ "op": "agent_use_list" }))).await;
    let listed = body["data"]["agents"].as_array().cloned().unwrap_or_default();
    assert!(listed.iter().any(|a| a["agent"] == "switch-a" && a["off"] == true), "{body}");
    let (s, body) = send(&app, post("/api/v1/host/vault", &[HOST], json!({ "op": "agent_use_on", "agent": "switch-a" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (_, body) = send(&app, post("/api/v1/host/vault", &[HOST], json!({ "op": "agent_use_list" }))).await;
    assert!(!body["data"]["agents"].as_array().cloned().unwrap_or_default().iter().any(|a| a["agent"] == "switch-a"), "{body}");
}

// A notice on unusual use is read and answered only through the window's route; an answer for a kind that is not one is refused.
#[tokio::test]
async fn the_notices_are_the_hosts_and_a_made_up_kind_is_refused() {
    let app = app().await;
    let (s, _) = send(&app, post("/api/v1/host/vault", &[], json!({ "op": "notice_list" }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body) = send(&app, post("/api/v1/vault", &[], json!({ "op": "notice_list" }))).await;
    assert_ne!(s, StatusCode::OK, "the agent route does not reach the notices: {body}");
    let (s, body) = send(&app, post("/api/v1/host/vault", &[HOST], json!({ "op": "notice_list" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert!(body["data"]["notices"].is_array(), "{body}");
    let (s, _) = send(&app, post("/api/v1/host/vault", &[HOST], json!({ "op": "notice_fine", "agent": "a", "entry_id": "e", "kind": "bogus" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

// What is worth the person's review is the window's: the host's token reaches it, the agent route does not, and the answer
// names entries by id and label with the counts of each group.
#[tokio::test]
async fn the_review_is_the_hosts_and_answers_each_group_with_a_count() {
    let app = app().await;
    let ask = json!({ "op": "review" });
    let (s, _) = send(&app, post("/api/v1/host/vault", &[], ask.clone())).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body) = send(&app, post("/api/v1/vault", &[], ask.clone())).await;
    assert_ne!(s, StatusCode::OK, "the agent route does not reach the review: {body}");
    let (s, body) = send(&app, post("/api/v1/host/vault", &[HOST], ask)).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    for group in ["expired", "refused", "no_site", "unused", "never_used", "proposals"] {
        assert_eq!(body["data"][group]["count"], 0, "{group}: {body}");
        assert!(body["data"][group]["entries"].is_array(), "{group}: {body}");
    }
    assert!(body["data"]["duplicates"]["groups"].is_array() && body["data"]["agent_changes"]["seqs"].is_array(), "{body}");
}

#[test]
fn a_web_workspace_answers_at_once_for_what_nobody_there_can_give() {
    use agentmux_common::server_kind::{caps_for, ServerKind};
    let key = crate::backend::dsh_balance::KEY_LABEL;
    let web = caps_for(ServerKind::Web).vault_requests;
    assert!(super::someone_can_give(web, "api-key", key), "the page answers this one");
    for (kind, label) in [("api-key", "Stripe test key"), ("login", key), ("card", "Company card")] {
        assert!(!super::someone_can_give(web, kind, label), "{kind} {label}");
        for other in [ServerKind::Desktop, ServerKind::Headless] {
            assert!(super::someone_can_give(caps_for(other).vault_requests, kind, label), "{other:?} waits as before");
        }
    }
}

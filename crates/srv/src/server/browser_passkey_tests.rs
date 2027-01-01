// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Browser` `passkey`: the whole flow against a stand-in for the host.

use std::sync::{Arc, Mutex as StdMutex};

use axum::extract::{Path, State as AxState};
use axum::routing::post;
use axum::Router;

use super::*;
use crate::backend::obj::Block;
use crate::backend::vault::seal;
use crate::backend::vault::uses::{self, Decision, UseAnswer};

/// A made-up ES256 key (PKCS#8, made for these tests only).
const KEY: &str = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQg/QT0sJX5NPfZLq5080jwAupUw4Yp9ZiWgSa/ehiayAqhRANCAATt9JnOtJEorNcm8T3xzh7SZmJEnSWvRpaymbkKg/2IR04j9x7AkM1DlRYw5Pmr9PFkBzzIzlQDOdBtzpik/f9h";

/// What the stand-in host was asked, and what it answers when a step is waited for.
struct Host {
    seen: StdMutex<Vec<(String, Value)>>,
    page: StdMutex<String>,
    ended: StdMutex<Value>,
}

async fn host_route(AxState(h): AxState<Arc<Host>>, Path(route): Path<String>, Json(body): Json<Value>) -> Json<Value> {
    h.seen.lock().unwrap().push((route.clone(), body));
    match route.as_str() {
        "page_url" => Json(json!({ "ok": true, "data": { "url": format!("{}/login", h.page.lock().unwrap()) } })),
        "passkey_arm" => Json(json!({ "ok": true, "data": { "armed": true } })),
        "passkey_wait" => Json(json!({ "ok": true, "data": h.ended.lock().unwrap().clone() })),
        _ => Json(json!({ "ok": false, "error": "unknown" })),
    }
}

struct Setup {
    state: AppState,
    host: Arc<Host>,
    auth: UiAutomationAuth,
    block: String,
    site: String,
    profile: String,
}

async fn setup() -> Setup {
    seal::use_test_key();
    let state = crate::server::tests::test_state();
    let site = format!("https://p{}.example.com", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let host = Arc::new(Host { seen: Default::default(), page: StdMutex::new(site.clone()), ended: StdMutex::new(json!({ "outcome": "timeout" })) });
    let app = Router::new().route("/agentmux/browser/:route", post(host_route)).with_state(host.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port, token: "host-token".into() });

    let agent = format!("keyer-{}", uuid::Uuid::new_v4());
    let profile = "profile:a1b2c3d4".to_string();
    let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    block.meta.insert("view".into(), json!("browser"));
    block.meta.insert(crate::server::browser_identity::IDENTITY_META_KEY.into(), json!(profile));
    state.mstore.insert(&mut block).unwrap();
    let uid = format!("uid-{}", uuid::Uuid::new_v4().simple());
    state.reactive_handler.register_agent_full(&agent, &block.oid, None, 0, None, Some(&uid), "test.passkey").unwrap();
    let key = state.mstore.agent_jekt_key_ensure(&agent).unwrap();
    let ts = agentmux_common::time::now_secs();
    let sig = agentmux_common::jekt_sign::sign_jekt(&key, "ui-automation-identity", &agent, "__srv__", ts, "");
    Setup { state, host, auth: UiAutomationAuth { agent_id: agent, ts_secs: ts, sig }, block: block.oid, site, profile }
}

/// A passkey the browser made for the site of `s`, kept for its profile.
fn passkey(s: &Setup) -> String {
    let registered = Registered::from_host(&json!({ "credential_id": "Y3JlZC1pZA==", "rp_id": host_of(&s.site), "user_handle": "dXNlcg==", "private_key": KEY, "sign_count": 1, "resident": true, "user_name": "pat@example.test" })).unwrap();
    // The pace is one budget per entry id for the whole test process, so each test names its own.
    let label = format!("Intranet {}", s.block);
    let w = Where { origin: &s.site, profile: &s.profile, login_label: &label, login_user: "pat" };
    vault::create(&s.state.identity_store, passkeys::new_entry(&w, &registered)).unwrap()
}

fn host_of(site: &str) -> String {
    passkeys::host_of(site).unwrap()
}

/// A login of the site, in the agent's profile, tagged `tags`.
fn login(s: &Setup, tags: &[&str]) -> String {
    login_at(s, &s.site, tags)
}

fn login_at(s: &Setup, site: &str, tags: &[&str]) -> String {
    let fields = [("site", site), ("username", "pat@example.test"), ("profile", s.profile.as_str())];
    let entry = vault::NewEntry {
        kind: "login".into(),
        label: "Intranet sign-in".into(),
        fields: fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        tags: tags.iter().map(|t| t.to_string()).collect(),
        parts: vault::seal::Parts([("password".to_string(), "correct horse".to_string())].into()),
    };
    vault::create(&s.state.identity_store, entry).unwrap()
}

async fn call(s: &Setup, mode: &str, entry: Option<&str>) -> (StatusCode, Value) {
    let req = PasskeyRequest { auth: s.auth.clone(), pane: None, mode: Some(mode.into()), entry: entry.map(String::from), reason: Some("signing in to the intranet for the test".into()) };
    let resp = handle_passkey(State(s.state.clone()), None, Json(req)).await;
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

/// Answers `agent`'s waiting use as the person would.
async fn answer_when_asked(agent: String, decision: Decision) -> UseRequest {
    for _ in 0..200 {
        if let Some(u) = uses::uses().list().into_iter().find(|u| u.agent == agent) {
            uses::uses().answer(&u.id, UseAnswer::of(decision));
            return u;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the passkey step was never asked about");
}

fn armed(s: &Setup) -> Option<Value> {
    s.host.seen.lock().unwrap().iter().find(|(r, _)| r == "passkey_arm").map(|(_, b)| b.clone())
}

#[tokio::test]
async fn a_sign_in_hands_the_host_the_passkey_and_tells_the_agent_neither_key_nor_id() {
    let s = setup().await;
    let id = passkey(&s);
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let (status, body) = call(&s, "signin", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let asked = ask.await.unwrap();
    assert!(asked.passkey && asked.kind == "passkey" && asked.entry_id == id, "{asked:?}");
    let sent = armed(&s).expect("the host was asked to arm");
    assert_eq!(sent["mode"], "signin");
    assert_eq!(sent["credentials"][0]["privateKey"], KEY);
    assert_eq!(sent["credentials"][0]["rpId"], host_of(&s.site).as_str());
    assert_eq!(sent["seconds"], SIGNIN_SECONDS);
    let said = body.to_string();
    assert!(!said.contains(KEY) && !said.contains("Y3JlZC1pZA==") && !said.contains("pat@example"), "{said}");
    assert_eq!(body["data"]["armed"], true);
}

#[tokio::test]
async fn the_result_says_the_site_asked_and_the_sign_count_is_kept() {
    let s = setup().await;
    let id = passkey(&s);
    *s.host.ended.lock().unwrap() = json!({ "outcome": "asserted", "sign_count": 5 });
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    assert_eq!(call(&s, "signin", None).await.0, StatusCode::OK);
    ask.await.unwrap();
    let (status, body) = call(&s, "result", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["done"], true);
    assert!(body["data"]["note"].as_str().unwrap().contains("asked the passkey"), "{body}");
    assert_eq!(passkeys::load(&s.state.identity_store, &id).unwrap().sign_count, 5);
    let activity = serde_json::to_string(&vault::activity(&s.state.identity_store, 50).unwrap()).unwrap();
    assert!(activity.contains(passkeys::USED) && activity.contains("signing in to the intranet for the test"), "{activity}");
    assert!(!activity.contains(KEY), "{activity}");
    assert_eq!(call(&s, "result", None).await.0, StatusCode::NOT_FOUND, "a result is collected once");
}

#[tokio::test]
async fn a_step_the_page_never_used_gives_the_use_back() {
    let s = setup().await;
    let id = passkey(&s);
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    assert_eq!(call(&s, "signin", None).await.0, StatusCode::OK);
    ask.await.unwrap();
    let (_, body) = call(&s, "result", None).await;
    assert_eq!(body["data"]["done"], false);
    assert!(body["data"]["note"].as_str().unwrap().contains("Nothing happened"), "{body}");
    // Ten more uses fit: the one that did nothing was not counted.
    for _ in 0..passkeys::USES_PER_PASSKEY {
        passkeys::use_pace().admit(&id, agentmux_common::time::now_ms()).expect("room");
    }
}

#[tokio::test]
async fn a_no_arms_nothing_and_a_sign_in_without_a_reason_asks_nobody() {
    let s = setup().await;
    passkey(&s);
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Deny));
    assert_eq!(call(&s, "signin", None).await.0, StatusCode::FORBIDDEN);
    ask.await.unwrap();
    assert!(armed(&s).is_none());
    let req = PasskeyRequest { auth: s.auth.clone(), pane: None, mode: Some("signin".into()), entry: None, reason: None };
    let resp = handle_passkey(State(s.state.clone()), None, Json(req)).await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id));
}

#[tokio::test]
async fn a_page_that_is_not_secure_or_a_passkey_for_another_site_arms_nothing() {
    let s = setup().await;
    passkey(&s);
    *s.host.page.lock().unwrap() = "http://plain.example.com".into();
    let (status, body) = call(&s, "signin", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.to_string().contains("secure"), "{body}");
    *s.host.page.lock().unwrap() = "https://elsewhere.example.org".into();
    let (status, body) = call(&s, "signin", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("no passkey saved"), "{body}");
    assert!(armed(&s).is_none());
}

#[tokio::test]
async fn a_registration_asks_unless_the_login_is_a_test_account_and_keeps_what_the_page_makes() {
    let s = setup().await;
    let login = login(&s, &[]);
    *s.host.ended.lock().unwrap() = json!({
        "outcome": "registered",
        "credential": { "credential_id": "Y3JlZC1pZA==", "rp_id": host_of(&s.site), "user_handle": "dXNlcg==", "private_key": KEY, "sign_count": 0, "resident": true, "backup_eligible": true, "backup_state": true, "user_name": "pat@example.test", "display_name": "Pat" }
    });
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let (status, body) = call(&s, "register", Some(&login)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let asked = ask.await.unwrap();
    assert!(asked.silence_is_no && !asked.passkey && asked.kind == "login" && asked.entry_id == login, "{asked:?}");
    assert_eq!(armed(&s).unwrap()["mode"], "register");
    assert_eq!(armed(&s).unwrap()["seconds"], REGISTER_SECONDS);
    let (_, done) = call(&s, "result", None).await;
    assert_eq!(done["data"]["done"], true, "{done}");
    let said = done.to_string();
    assert!(said.contains("saved in the Vault") && !said.contains(KEY) && !said.contains("Y3JlZC1pZA=="), "{said}");
    let kept = s.state.identity_store.vault_list().unwrap().into_iter().find(|r| r.kind == "passkey").expect("the passkey was saved");
    let f = vault::signins::fields_of(&kept);
    assert_eq!(f.get("profile").map(String::as_str), Some(s.profile.as_str()));
    assert_eq!(f.get("site").map(String::as_str), Some(s.site.as_str()));
    let opened = seal::open(&seal::key(false).unwrap(), &kept.id, &kept.sealed).unwrap();
    assert_eq!(opened.get(passkeys::KEY), Some(KEY));
}

#[tokio::test]
async fn a_registration_on_a_login_for_another_site_or_with_no_login_arms_nothing() {
    let s = setup().await;
    let (status, body) = call(&s, "register", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("name the login"), "{body}");
    let elsewhere = login_at(&s, "https://other.example.com", &[]);
    let (status, body) = call(&s, "register", Some(&elsewhere)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(armed(&s).is_none());
}

#[tokio::test]
async fn a_registration_whose_passkey_could_not_be_kept_asks_nobody_and_arms_nothing() {
    let s = setup().await;
    let login = login(&s, &[]);
    let store = &s.state.identity_store;
    let closed = vault::vaults::create(store, "Closed", vault::vaults::VaultAgents::None).unwrap();
    vault::vaults::set_signin_vault(store, &s.profile, &closed.id).unwrap();
    let (status, body) = call(&s, "register", Some(&login)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("couldn't be kept"), "{body}");
    assert!(armed(&s).is_none(), "the browser was never asked to make a key");
}

#[tokio::test]
async fn a_page_that_left_while_the_person_was_asked_arms_nothing() {
    let s = setup().await;
    let login = login(&s, &[]);
    let (host, agent) = (s.host.clone(), s.auth.agent_id.clone());
    let ask = tokio::spawn(async move {
        let until = tokio::time::Instant::now() + Duration::from_secs(10);
        while uses::uses().list().iter().all(|u| u.agent != agent) {
            assert!(tokio::time::Instant::now() < until, "the passkey step was never asked about");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        *host.page.lock().unwrap() = "https://elsewhere.example.net".to_string();
        answer_when_asked(agent, Decision::Once).await
    });
    let (status, body) = call(&s, "register", Some(&login)).await;
    ask.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(armed(&s).is_none());
}

#[tokio::test]
async fn a_second_step_waits_for_the_first_and_an_unknown_mode_is_refused() {
    let s = setup().await;
    passkey(&s);
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    assert_eq!(call(&s, "signin", None).await.0, StatusCode::OK);
    ask.await.unwrap();
    // The first step has not been collected, but it has ended: a new one may start. One still armed is refused.
    let (tx, rx) = watch::channel(None::<Told>);
    STEPS.lock().insert(s.block.clone(), rx);
    let (status, body) = call(&s, "signin", None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    drop(tx);
    STEPS.lock().remove(&s.block);
    let (status, body) = call(&s, "wiggle", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.to_string().contains("mode is signin"), "{body}");
}

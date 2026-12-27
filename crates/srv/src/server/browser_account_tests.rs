// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Browser` `generate_password`, against a stand-in for the host.

use std::sync::{Arc, Mutex as StdMutex};

use axum::extract::{Path, State as AxState};
use axum::routing::post;
use axum::Router;

use super::*;
use crate::backend::obj::Block;
use crate::backend::vault::seal;
use crate::backend::vault::uses::{self, Decision, UseAnswer};

/// What the stand-in host was asked, and what it says the field is.
struct Host {
    /// What `signup_fill` answers; `null` for the usual success.
    fill: StdMutex<Value>,
    seen: StdMutex<Vec<(String, Value)>>,
    probe: StdMutex<Value>,
}

async fn host_route(AxState(h): AxState<Arc<Host>>, Path(route): Path<String>, Json(body): Json<Value>) -> Json<Value> {
    h.seen.lock().unwrap().push((route.clone(), body));
    match route.as_str() {
        "signup_probe" => Json(json!({ "ok": true, "data": h.probe.lock().unwrap().clone() })),
        "signup_fill" => Json(Some(h.fill.lock().unwrap().clone()).filter(|v| !v.is_null()).unwrap_or_else(|| json!({ "ok": true, "data": { "fields": 2 } }))),
        _ => Json(json!({ "ok": false, "error": "unknown" })),
    }
}

struct Setup {
    state: AppState,
    host: Arc<Host>,
    auth: UiAutomationAuth,
    block: String,
    site: String,
}

fn site() -> String {
    format!("https://s{}.example.com", &uuid::Uuid::new_v4().simple().to_string()[..8])
}

/// An agent with its own browser pane of `identity`, and a host that says a
/// sign-up form of a site of its own is under `e7`.
async fn setup(identity: Option<&str>) -> Setup {
    seal::use_test_key();
    let state = crate::server::tests::test_state();
    let site = site();
    let host = Arc::new(Host { fill: StdMutex::new(Value::Null), seen: StdMutex::new(Vec::new()), probe: StdMutex::new(json!({ "origin": site, "field": "t-1", "change": false, "minlength": 12 })) });
    let app = Router::new().route("/agentmux/browser/:route", post(host_route)).with_state(host.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port, token: "host-token".into() });

    let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    block.meta.insert("view".into(), json!("browser"));
    if let Some(i) = identity {
        block.meta.insert(crate::server::browser_identity::IDENTITY_META_KEY.into(), json!(i));
    }
    state.mstore.insert(&mut block).unwrap();
    let agent = format!("maker-{}", uuid::Uuid::new_v4());
    state.reactive_handler.register_agent(&agent, &block.oid, None).unwrap();
    let key = state.mstore.agent_jekt_key_ensure(&agent).unwrap();
    let ts = agentmux_common::time::now_secs();
    let sig = agentmux_common::jekt_sign::sign_jekt(&key, "ui-automation-identity", &agent, "__srv__", ts, "");
    let auth = UiAutomationAuth { agent_id: agent, ts_secs: ts, sig };
    Setup { state, host, auth, block: block.oid, site }
}

fn request(s: &Setup, ref_: Option<&str>, reason: Option<&str>) -> AccountRequest {
    AccountRequest { auth: s.auth.clone(), pane: None, ref_: ref_.map(String::from), username: Some("alex@example.com".into()), reason: reason.map(String::from) }
}

async fn generate(s: &Setup) -> (StatusCode, Value) {
    generate_with(s, request(s, Some("e12"), Some("sign up for the test shop's sandbox"))).await
}

async fn generate_with(s: &Setup, req: AccountRequest) -> (StatusCode, Value) {
    let resp = handle_generate_password(State(s.state.clone()), None, Json(req)).await;
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

/// Answers `agent`'s waiting use as the person would. The registry is shared by
/// every test, so it looks only at this agent's.
async fn answer_when_asked(agent: String, decision: Decision) -> UseRequest {
    for _ in 0..200 {
        if let Some(u) = uses::uses().list().into_iter().find(|u| u.agent == agent) {
            uses::uses().answer(&u.id, UseAnswer::of(decision));
            return u;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the account was never asked about");
}

fn asked_of(s: &Setup, route: &str) -> Vec<Value> {
    s.host.seen.lock().unwrap().iter().filter(|(r, _)| r == route).map(|(_, b)| b.clone()).collect()
}

/// The entries kept for the site: (id, tags, user name, password, profile).
fn kept(s: &Setup) -> Vec<(String, Vec<String>, String, String, String)> {
    s.state
        .identity_store
        .vault_list()
        .unwrap()
        .into_iter()
        .filter_map(|r| {
            let fields: std::collections::BTreeMap<String, String> = serde_json::from_str(&r.fields).unwrap_or_default();
            (fields.get("site").map(String::as_str) == Some(s.site.as_str())).then(|| {
                let tags: Vec<String> = serde_json::from_str(&r.tags).unwrap_or_default();
                let password = seal::open(&seal::key(false).unwrap(), &r.id, &r.sealed).unwrap().get("password").unwrap_or("").to_string();
                (r.id.clone(), tags, fields.get("username").cloned().unwrap_or_default(), password, fields.get("profile").cloned().unwrap_or_default())
            })
        })
        .collect()
}

#[tokio::test]
async fn the_person_is_asked_then_the_vault_keeps_the_password_before_the_site_sees_it() {
    let s = setup(None).await;
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let (status, body) = generate(&s).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let asked = ask.await.unwrap();
    assert!(asked.account && !asked.signin && asked.offer_always, "Always is offered for an account, which is not a sign-in");
    assert_eq!((asked.origin.as_str(), asked.entry_id.as_str(), asked.kind.as_str()), (s.site.as_str(), "", "login"));
    assert_eq!(asked.agent_reason, "sign up for the test shop's sandbox");

    let typed = asked_of(&s, "signup_fill");
    assert_eq!(typed.len(), 1, "the host was asked to type it once");
    let password = typed[0]["password"].as_str().unwrap().to_string();
    assert!(password.chars().count() >= 20, "a strong password, made under the field's own minimum");
    assert_eq!((typed[0]["origin"].as_str(), typed[0]["field"].as_str()), (Some(s.site.as_str()), Some("t-1")));

    let entries = kept(&s);
    assert_eq!(entries.len(), 1);
    assert_eq!((entries[0].1.as_slice(), entries[0].2.as_str(), entries[0].3.as_str(), entries[0].4.as_str()), ([signups::UNCONFIRMED.to_string()].as_slice(), "alex@example.com", password.as_str(), "personal"));
    assert_eq!(body["data"]["entry"].as_str(), Some(entries[0].0.as_str()));
    assert!(!body.to_string().contains(&password), "the agent is never told the password: {body}");
    assert_eq!(body["data"]["password"], "[secret: hidden]");

    let activity = serde_json::to_string(&crate::backend::vault::activity(&s.state.identity_store, 50).unwrap()).unwrap();
    assert!(activity.contains(&s.auth.agent_id) && activity.contains("filled on sign-up") && activity.contains("sign up for the test shop's sandbox"), "{activity}");
    assert!(!activity.contains(&password), "{activity}");
}

#[tokio::test]
async fn a_call_without_a_reason_or_a_field_asks_nobody() {
    let s = setup(None).await;
    for (req, needle) in [(request(&s, Some("e12"), None), "a reason is required"), (request(&s, None, Some("sign up for the test shop's sandbox")), "give ref")] {
        let (status, body) = generate_with(&s, req).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body["error"].as_str().unwrap().contains(needle), "{body}");
    }
    assert!(asked_of(&s, "signup_probe").is_empty() && asked_of(&s, "signup_fill").is_empty());
    assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id));
}

#[tokio::test]
async fn a_no_makes_no_password_and_types_nothing() {
    let s = setup(None).await;
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Deny));
    let (status, body) = generate(&s).await;
    ask.await.unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(asked_of(&s, "signup_fill").is_empty(), "nothing typed");
    assert!(kept(&s).is_empty(), "no entry made");
    let activity = serde_json::to_string(&crate::backend::vault::activity(&s.state.identity_store, 50).unwrap()).unwrap();
    assert!(activity.contains(&s.auth.agent_id) && activity.contains("denied"), "the refusal is recorded as the agent's: {activity}");
}

#[tokio::test]
async fn a_site_with_a_saved_sign_in_asks_about_a_new_account_every_time() {
    use crate::server::browser_site_permissions as perms;
    let s = setup(None).await;
    let space = crate::backend::vault::signins::Space { profile: "personal".into(), origin: s.site.clone(), realm: String::new(), proxy: false };
    crate::backend::vault::signins::save(&s.state.identity_store, &space, "sam@example.com", "the one that works").unwrap();
    perms::add_kind(&s.state, &s.auth.agent_id, &s.site, perms::ACCOUNTS).unwrap();
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Deny));
    let (status, body) = generate(&s).await;
    let asked = ask.await.unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(asked.account && !asked.offer_always && asked.silence_is_no, "asked again, with no Always, and silence is a no");
    assert!(asked.reason.contains("already saved"), "{}", asked.reason);
    assert!(asked_of(&s, "signup_fill").is_empty(), "nothing typed");
}

/// A password-change form on the site: the saved sign-in it changes, and a host that says the form is one.
fn change_form(s: &Setup, saved_as: &str, saved_password: &str) -> String {
    let space = crate::backend::vault::signins::Space { profile: "personal".into(), origin: s.site.clone(), realm: String::new(), proxy: false };
    let id = crate::backend::vault::signins::save(&s.state.identity_store, &space, saved_as, saved_password).unwrap();
    *s.host.probe.lock().unwrap() = json!({ "origin": s.site, "field": "t-1", "change": true, "minlength": 12, "username": saved_as });
    id
}

fn password_of(s: &Setup, id: &str) -> String {
    let row = s.state.identity_store.vault_get(id).unwrap().unwrap();
    seal::open(&seal::key(false).unwrap(), &row.id, &row.sealed).unwrap().get("password").unwrap_or("").to_string()
}

fn send_change(s: &Setup, password: &str) {
    let text = |v: &str| zeroize::Zeroizing::new(v.to_string());
    super::super::browser_change::sent(&s.state, &s.block, &s.site, text("alex@example.com"), text(password), false);
}

#[tokio::test]
async fn a_password_change_asks_every_time_and_keeps_the_new_password_beside_the_saved_one_until_the_site_has_it() {
    let s = setup(None).await;
    let saved = change_form(&s, "alex@example.com", "the one that works");
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let (status, body) = generate(&s).await;
    let asked = ask.await.unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(asked.account && asked.change && !asked.offer_always && asked.entry_id.is_empty(), "no Always, and no entry for a grant to answer for");
    assert_eq!(body["data"]["entry"].as_str(), Some(saved.as_str()), "the change is of the saved sign-in, not an entry of its own");

    let typed = asked_of(&s, "signup_fill");
    assert_eq!(typed.len(), 1);
    let new = typed[0]["password"].as_str().unwrap().to_string();
    assert!(new.chars().count() >= 20 && !body.to_string().contains(&new), "a strong password the agent is never told");
    assert_eq!(kept(&s).len(), 1, "no second entry");
    assert_eq!(password_of(&s, &saved), "the one that works", "the saved password is the one that works until the form is sent");
    let versions = crate::backend::vault::versions::list(&s.state.identity_store, &saved).unwrap();
    // Typed into the page: kept until a change is taken or the person settles it, seen sent or not.
    assert_eq!((versions.len(), versions[0].state.as_str(), versions[0].how.as_str()), (1, crate::backend::vault::versions::SENT, "password change"));

    // The form is sent with it: nothing changes until the site takes it.
    send_change(&s, &new);
    assert_eq!(password_of(&s, &saved), "the one that works", "sending alone changes nothing");
    // The form posts, and the site answers with no change form: the new password is the sign-in's, the old one kept 7 days.
    super::super::browser_change::posted(&s.block);
    super::super::browser_change::landed(&s.state, &s.block, false, true);
    assert_eq!(password_of(&s, &saved), new);
    let versions = crate::backend::vault::versions::list(&s.state.identity_store, &saved).unwrap();
    assert_eq!((versions.len(), versions[0].state.as_str()), (1, "previous"));

    let activity = serde_json::to_string(&crate::backend::vault::activity(&s.state.identity_store, 50).unwrap()).unwrap();
    assert!(activity.contains("filled on password change") && activity.contains("changed password") && activity.contains(&s.auth.agent_id), "{activity}");
    assert!(!activity.contains(&new) && !activity.contains("the one that works"), "{activity}");
}

/// A change an agent made, typed and sent: the sign-in's id and the new password.
async fn sent_change(s: &Setup) -> (String, String) {
    let saved = change_form(s, "alex@example.com", "the one that works");
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let (status, body) = generate(s).await;
    assert!(!ask.await.unwrap().agent_typed);
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["change"], true, "{body}");
    let new = asked_of(s, "signup_fill")[0]["password"].as_str().unwrap().to_string();
    send_change(s, &new);
    (saved, new)
}

/// The saved password is as it was, the pane asks the person, and the sent one is still there to take.
fn assert_asked(s: &Setup, saved: &str) {
    assert_eq!(password_of(s, saved), "the one that works");
    let block = s.state.mstore.get::<crate::backend::obj::Block>(&s.block).unwrap().unwrap();
    let strip = &block.meta["browser:signin_offer"];
    assert_eq!((strip["unconfirmed"].as_bool(), strip["update"].as_bool(), strip["saved"].as_bool()), (Some(true), Some(true), Some(false)), "{strip}");
    let versions = crate::backend::vault::versions::list(&s.state.identity_store, saved).unwrap();
    assert_eq!((versions.len(), versions[0].state.as_str()), (1, "sent, not confirmed"));
}

#[tokio::test]
async fn a_change_form_that_comes_back_leaves_the_saved_password_and_asks_the_person() {
    use super::super::browser_change as change;
    let s = setup(None).await;
    let (saved, _) = sent_change(&s).await;
    // The same form with an error, at this address or any other.
    change::posted(&s.block);
    change::landed(&s.state, &s.block, true, true);
    assert_asked(&s, &saved);
    // Nothing that happens later answers for the person.
    change::landed(&s.state, &s.block, false, true);
    change::form_gone(&s.state, &s.block);
    super::super::browser_signin_offer::settled(&s.state, &s.block);
    assert_asked(&s, &saved);
}

#[tokio::test]
async fn an_answer_with_an_error_or_a_page_the_form_did_not_post_to_asks_the_person() {
    use super::super::browser_change as change;
    for (posted, ok) in [(true, false), (false, true)] {
        let s = setup(None).await;
        let (saved, _) = sent_change(&s).await;
        if posted {
            change::posted(&s.block);
        }
        change::landed(&s.state, &s.block, false, ok);
        assert_asked(&s, &saved);
    }
}

#[tokio::test]
async fn a_slow_answer_to_a_posted_form_still_takes_the_new_password() {
    use super::super::browser_change as change;
    let s = setup(None).await;
    let (saved, new) = sent_change(&s).await;
    change::posted(&s.block);
    // The page hides its form while it waits: that says nothing yet.
    change::form_gone(&s.state, &s.block);
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(password_of(&s, &saved), "the one that works");
    change::landed(&s.state, &s.block, false, true);
    assert_eq!(password_of(&s, &saved), new);
}

#[tokio::test]
async fn a_form_that_returns_after_it_was_taken_for_gone_takes_the_change_back_and_asks() {
    use super::super::browser_change as change;
    let s = setup(None).await;
    let (saved, new) = sent_change(&s).await;
    // Hidden behind a spinner long enough to count as gone, then drawn again with an error.
    change::form_gone(&s.state, &s.block);
    assert_eq!(password_of(&s, &saved), new);
    change::form_back(&s.state, &s.block);
    assert_asked(&s, &saved);
    let lines = s.state.identity_store.vault_activity_all().unwrap();
    let took_back: Vec<String> = lines.into_iter().filter(|l| l.entry_id == saved && l.action == "took back a changed password").map(|l| l.actor).collect();
    assert_eq!(took_back, ["AgentMux"], "the app took it back, not the agent");
}

#[tokio::test]
async fn a_form_that_returns_after_the_watch_has_ended_takes_no_change_back() {
    use super::super::browser_change as change;
    let s = setup(None).await;
    let (saved, new) = sent_change(&s).await;
    change::form_gone(&s.state, &s.block);
    change::end_watch(&s.block);
    change::form_back(&s.state, &s.block);
    assert_eq!(password_of(&s, &saved), new);
}

#[tokio::test]
async fn a_form_a_script_sends_is_taken_once_it_has_gone() {
    let s = setup(None).await;
    let (saved, new) = sent_change(&s).await;
    super::super::browser_change::form_gone(&s.state, &s.block);
    assert_eq!(password_of(&s, &saved), new);
}

/// A fill that failed: the value is dropped only when the host says nothing went into the page.
#[tokio::test]
async fn a_change_the_page_may_have_is_kept_and_one_it_never_had_is_not() {
    for (error, kept_versions) in [
        ("the field didn't take the value, so nothing more was typed".to_string(), 1),
        (format!("no field was offered for this password {}", agentmux_common::browser_control_types::NOTHING_TYPED), 0),
    ] {
        let s = setup(None).await;
        let saved = change_form(&s, "alex@example.com", "the one that works");
        *s.host.fill.lock().unwrap() = json!({ "ok": false, "error": error });
        let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
        let (status, body) = generate(&s).await;
        ask.await.unwrap();
        assert_ne!(status, StatusCode::OK, "{body}");
        let versions = crate::backend::vault::versions::list(&s.state.identity_store, &saved).unwrap();
        assert_eq!(versions.len(), kept_versions, "{error}: {body}");
        assert_eq!(password_of(&s, &saved), "the one that works");
    }
}

#[tokio::test]
async fn an_always_for_new_accounts_never_answers_for_a_password_change() {
    use crate::server::browser_site_permissions as perms;
    let s = setup(None).await;
    change_form(&s, "alex@example.com", "the one that works");
    perms::add_kind(&s.state, &s.auth.agent_id, &s.site, perms::ACCOUNTS).unwrap();
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Deny));
    let (status, body) = generate(&s).await;
    ask.await.unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(asked_of(&s, "signup_fill").is_empty(), "nothing typed");
    assert!(crate::backend::vault::versions::list(&s.state.identity_store, &kept(&s)[0].0).unwrap().is_empty(), "no pending password kept");
    let activity = serde_json::to_string(&crate::backend::vault::activity(&s.state.identity_store, 50).unwrap()).unwrap();
    assert!(activity.contains("asked to change the password") && activity.contains("denied"), "{activity}");
}

#[tokio::test]
async fn a_password_change_with_no_saved_sign_in_or_in_incognito_asks_nobody() {
    let s = setup(None).await;
    *s.host.probe.lock().unwrap() = json!({ "origin": s.site, "field": "t-1", "change": true });
    let (status, body) = generate(&s).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("no saved sign-in"), "{body}");
    change_form(&s, "alex@example.com", "the one that works");
    let mut other = request(&s, Some("e12"), Some("change the test shop's password"));
    other.username = Some("someone-else".into());
    let (status, body) = generate_with(&s, other).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id), "nobody was asked");
    assert!(asked_of(&s, "signup_fill").is_empty());

    let incognito = setup(Some("incognito:jar-3")).await;
    *incognito.host.probe.lock().unwrap() = json!({ "origin": incognito.site, "field": "t-1", "change": true });
    let (status, body) = generate(&incognito).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("Incognito"), "{body}");
    assert!(uses::uses().list().iter().all(|u| u.agent != incognito.auth.agent_id));
}

#[tokio::test]
async fn the_forms_own_user_name_finds_the_sign_in_when_the_agent_names_none() {
    let s = setup(None).await;
    let saved = change_form(&s, "alex@example.com", "the one that works");
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let mut req = request(&s, Some("e12"), Some("change the test shop's password"));
    req.username = None;
    let (status, body) = generate_with(&s, req).await;
    ask.await.unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["entry"].as_str(), Some(saved.as_str()));
}

#[tokio::test]
async fn a_site_that_isnt_https_gets_no_password() {
    let s = setup(None).await;
    *s.host.probe.lock().unwrap() = json!({ "origin": "http://shop.example.com", "field": "t-1", "change": false });
    let (status, body) = generate(&s).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("isn't https"), "{body}");
    assert!(asked_of(&s, "signup_fill").is_empty());
}

#[tokio::test]
async fn a_field_whose_rules_leave_no_strong_password_gets_none_and_nobody_is_asked() {
    let s = setup(None).await;
    *s.host.probe.lock().unwrap() = json!({ "origin": s.site, "field": "t-1", "change": false, "maxlength": 6 });
    let (status, body) = generate(&s).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id));
    assert!(kept(&s).is_empty());
}

#[tokio::test]
async fn stop_during_the_countdown_makes_no_password() {
    let s = setup(None).await;
    let block = s.block.clone();
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let stopper = tokio::spawn(async move {
        for _ in 0..400 {
            let id = crate::server::browser_signin::pending_id(&block);
            if let Some(id) = id {
                return crate::server::browser_signin::stop(&block, &id);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Err("no notice showed".into())
    });
    let (status, body) = generate(&s).await;
    ask.await.unwrap();
    stopper.await.unwrap().unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(asked_of(&s, "signup_fill").is_empty(), "nothing typed after Stop");
    assert!(kept(&s).is_empty(), "and no entry made, since the password is made after the countdown");
}

#[tokio::test]
async fn a_notice_names_the_agent_and_the_site_on_the_pane_before_the_password_is_typed() {
    let s = setup(None).await;
    let (state, block) = (s.state.clone(), s.block.clone());
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let watcher = tokio::spawn(async move {
        for _ in 0..400 {
            let shown = state.mstore.get::<Block>(&block).unwrap().unwrap().meta.get(super::super::browser_signin::PENDING_META_KEY).cloned().unwrap_or(Value::Null);
            if !shown.is_null() {
                return shown;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Value::Null
    });
    let (status, body) = generate(&s).await;
    ask.await.unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    let shown = watcher.await.unwrap();
    assert_eq!((shown["kind"].as_str(), shown["agent"].as_str(), shown["origin"].as_str()), (Some("account"), Some(s.auth.agent_id.as_str()), Some(s.site.as_str())), "{shown}");
    let after = s.state.mstore.get::<Block>(&s.block).unwrap().unwrap().meta.get(super::super::browser_signin::PENDING_META_KEY).cloned().unwrap_or(Value::Null);
    assert!(after.is_null(), "the notice is gone once the password is typed");
}

#[tokio::test]
async fn an_incognito_tab_keeps_the_password_in_personal_tagged() {
    let s = setup(Some("incognito:jar-1")).await;
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let (status, body) = generate(&s).await;
    let asked = ask.await.unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(asked.reason.contains("Incognito"), "{}", asked.reason);
    let entries = kept(&s);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].4, "personal");
    assert!(entries[0].1.contains(&signups::FROM_INCOGNITO.to_string()) && entries[0].1.contains(&signups::UNCONFIRMED.to_string()), "{:?}", entries[0].1);
}

#[tokio::test]
async fn always_is_kept_for_this_agent_on_this_site_and_the_next_account_asks_nobody() {
    use crate::server::browser_site_permissions as perms;
    let s = setup(None).await;
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Always));
    let (status, body) = generate(&s).await;
    ask.await.unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(perms::may_make_accounts(&s.auth.agent_id, &s.site), "the person's Always is kept");
    assert!(!perms::may_make_accounts("someone-else", &s.site), "for this agent only");
    assert!(!perms::may_make_accounts(&s.auth.agent_id, "https://other.example.com"), "and this site only");

    // The second account: no prompt, but the countdown still shows before the password is typed.
    let (state, block) = (s.state.clone(), s.block.clone());
    let watcher = tokio::spawn(async move {
        for _ in 0..400 {
            let shown = state.mstore.get::<Block>(&block).unwrap().unwrap().meta.get(super::super::browser_signin::PENDING_META_KEY).cloned().unwrap_or(Value::Null);
            if !shown.is_null() {
                return shown;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Value::Null
    });
    let (status, body) = generate(&s).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id), "nobody was asked the second time");
    assert_eq!(watcher.await.unwrap()["kind"].as_str(), Some("account"), "the countdown still showed");
    assert_eq!(asked_of(&s, "signup_fill").len(), 2);
    assert!(body["data"].get("approval").is_none(), "an Always is not a went-ahead");
}

#[tokio::test]
async fn revoking_the_row_makes_the_next_account_ask_again() {
    use crate::server::browser_site_permissions as perms;
    let s = setup(None).await;
    let row = perms::add_kind(&s.state, &s.auth.agent_id, &s.site, perms::ACCOUNTS).unwrap();
    assert!(perms::may_make_accounts(&s.auth.agent_id, &s.site));
    assert!(perms::revoke(&s.state, &row.id).unwrap());
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Deny));
    let (status, body) = generate(&s).await;
    ask.await.unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(asked_of(&s, "signup_fill").is_empty());
}

#[tokio::test]
async fn an_incognito_tab_offers_no_always_and_a_row_does_not_skip_its_question() {
    use crate::server::browser_site_permissions as perms;
    let s = setup(Some("incognito:jar-2")).await;
    perms::add_kind(&s.state, &s.auth.agent_id, &s.site, perms::ACCOUNTS).unwrap();
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let (status, body) = generate(&s).await;
    let asked = ask.await.unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!asked.offer_always, "no Always in Incognito");
}

#[tokio::test]
async fn a_no_keeps_no_row() {
    let s = setup(None).await;
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Deny));
    let (status, _) = generate(&s).await;
    ask.await.unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(!crate::server::browser_site_permissions::may_make_accounts(&s.auth.agent_id, &s.site), "a no keeps nothing");
}

#[tokio::test]
async fn asking_again_after_the_site_refused_replaces_the_unconfirmed_password() {
    let s = setup(None).await;
    for _ in 0..2 {
        let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
        let (status, body) = generate(&s).await;
        ask.await.unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let typed = asked_of(&s, "signup_fill");
    assert_eq!(typed.len(), 2);
    assert_ne!(typed[0]["password"], typed[1]["password"], "a new password each time");
    let entries = kept(&s);
    assert_eq!(entries.len(), 1, "the refused password isn't left as an entry of its own");
    assert_eq!(entries[0].3, typed[1]["password"].as_str().unwrap());
}

fn strip_of(s: &Setup) -> Value {
    s.state.mstore.get::<Block>(&s.block).unwrap().unwrap().meta.get("browser:signin_offer").cloned().unwrap_or(Value::Null)
}

/// The person sends a change form, and the page moves on.
fn person_sends(s: &Setup, username: &str, password: &str) {
    let text = |v: &str| zeroize::Zeroizing::new(v.to_string());
    super::super::browser_change::sent(&s.state, &s.block, &s.site, text(username), text(password), false);
    super::super::browser_signin_offer::settled(&s.state, &s.block);
}

/// The form posted itself and the site answered: with the change form again or not, with an error or not.
fn site_answers(s: &Setup, form: bool, ok: bool) {
    super::super::browser_change::posted(&s.block);
    super::super::browser_change::landed(&s.state, &s.block, form, ok);
}

#[tokio::test]
async fn a_change_the_person_typed_is_saved_once_the_site_has_taken_it() {
    let s = setup(None).await;
    let saved = change_form(&s, "alex@example.com", "the one that works");
    person_sends(&s, "alex@example.com", "the new one");
    assert_eq!(password_of(&s, &saved), "the one that works", "a page moving on is not the site's answer");
    site_answers(&s, false, true);
    assert_eq!(password_of(&s, &saved), "the new one");
    let strip = strip_of(&s);
    assert_eq!((strip["update"].as_bool(), strip["saved"].as_bool()), (Some(true), Some(true)), "{strip}");
}

#[tokio::test]
async fn a_change_the_site_refuses_leaves_the_saved_password() {
    for (form, ok) in [(true, true), (false, false)] {
        let s = setup(None).await;
        let saved = change_form(&s, "alex@example.com", "the one that works");
        person_sends(&s, "alex@example.com", "the new one");
        site_answers(&s, form, ok);
        assert_eq!(password_of(&s, &saved), "the one that works", "form {form}, ok {ok}");
        let strip = strip_of(&s);
        assert_eq!((strip["unconfirmed"].as_bool(), strip["saved"].as_bool()), (Some(true), Some(false)), "{strip}");
    }
}

/// The person sends a change form that has no user-name field, and the site takes it.
fn takes_unnamed(s: &Setup, password: &str) {
    person_sends(s, "", password);
    site_answers(s, false, true);
}

/// The site's entries as (user name, password), sorted.
fn accounts(s: &Setup) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = kept(s).into_iter().map(|e| (e.2, e.3)).collect();
    all.sort();
    all
}

fn pair(user: &str, password: &str) -> (String, String) {
    (user.to_string(), password.to_string())
}

fn say_yes(s: &Setup) {
    use super::super::browser_signin_offer as offers;
    let strip = strip_of(s);
    offers::answer(&s.state, &s.block, strip["id"].as_str().unwrap(), offers::Answer::Save).unwrap();
}

#[tokio::test]
async fn a_change_with_no_user_name_asks_before_it_updates_the_only_sign_in() {
    let s = setup(None).await;
    let saved = change_form(&s, "alex@example.com", "the one that works");
    person_sends(&s, "", "the new one");
    assert!(strip_of(&s).is_null(), "nothing is asked before the site's answer");
    site_answers(&s, false, true);
    assert_eq!(accounts(&s), [pair("alex@example.com", "the one that works")], "nothing is written before a yes");
    let strip = strip_of(&s);
    let shown = (strip["update"].as_bool(), strip["saved"].as_bool(), strip["unconfirmed"].as_bool(), strip["user"].as_str());
    assert_eq!(shown, (Some(true), Some(false), Some(false), Some("al***")), "{strip}");
    // The page moving on leaves the question up.
    super::super::browser_signin_offer::settled(&s.state, &s.block);
    say_yes(&s);
    assert_eq!(accounts(&s), [pair("alex@example.com", "the new one")], "no second entry");
    let versions = crate::backend::vault::versions::list(&s.state.identity_store, &saved).unwrap();
    assert_eq!(versions.len(), 1, "the old password can be got back");
}

/// The strip asks which password works for `user`, and nothing says it was saved.
fn assert_asks_which_works(s: &Setup, user: &str) {
    let strip = strip_of(s);
    let shown = (strip["update"].as_bool(), strip["saved"].as_bool(), strip["unconfirmed"].as_bool(), strip["user"].as_str());
    assert_eq!(shown, (Some(true), Some(false), Some(true), Some(user)), "{strip}");
}

#[tokio::test]
async fn an_unclear_change_with_no_user_name_asks_which_password_works_and_writes_nothing_without_a_yes() {
    // The second is also what a page looks like that keeps its form after taking the change.
    for (form, ok) in [(false, false), (true, true)] {
        let s = setup(None).await;
        change_form(&s, "alex@example.com", "the one that works");
        person_sends(&s, "", "the new one");
        site_answers(&s, form, ok);
        assert_eq!(accounts(&s), [pair("alex@example.com", "the one that works")], "form {form}, ok {ok}");
        assert_asks_which_works(&s, "al***");
        say_yes(&s);
        assert_eq!(accounts(&s), [pair("alex@example.com", "the new one")]);
    }
}

#[tokio::test]
async fn a_change_with_no_user_name_touches_neither_of_several_sign_ins() {
    let s = setup(None).await;
    change_form(&s, "alex@example.com", "the first");
    change_form(&s, "sam@example.com", "the second");
    takes_unnamed(&s, "the new one");
    assert_eq!(accounts(&s), [pair("alex@example.com", "the first"), pair("sam@example.com", "the second")], "no third entry");
    assert!(strip_of(&s).is_null(), "and nothing says it was saved");
}

#[tokio::test]
async fn an_unclear_change_with_no_user_name_asks_nothing_when_there_are_several_sign_ins() {
    // A yes to the question would have had no account to write to but a new one.
    for (form, ok) in [(false, false), (true, true)] {
        let s = setup(None).await;
        change_form(&s, "alex@example.com", "the first");
        change_form(&s, "sam@example.com", "the second");
        person_sends(&s, "", "the new one");
        site_answers(&s, form, ok);
        assert!(strip_of(&s).is_null(), "form {form}, ok {ok}: {}", strip_of(&s));
        assert_eq!(accounts(&s), [pair("alex@example.com", "the first"), pair("sam@example.com", "the second")]);
    }
}

#[tokio::test]
async fn a_change_with_no_user_name_on_a_site_with_no_sign_in_is_saved_on_its_own() {
    let s = setup(None).await;
    takes_unnamed(&s, "the new one");
    assert_eq!(accounts(&s), [pair("", "the new one")]);
}

#[tokio::test]
async fn a_user_name_sent_alone_just_before_the_change_is_whose_it_is() {
    let s = setup(None).await;
    change_form(&s, "alex@example.com", "the one that works");
    let name = zeroize::Zeroizing::new("sam@example.com".to_string());
    super::super::browser_signin_offer::offer(&s.state, &s.block, &s.site, name, None);
    takes_unnamed(&s, "the new one");
    assert_eq!(accounts(&s), [pair("alex@example.com", "the one that works"), pair("sam@example.com", "the new one")]);
}

/// A password made on a sign-up: `sent` says whether its form was sent.
async fn signed_up(s: &Setup, sent: bool) -> String {
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let (status, body) = generate(s).await;
    ask.await.unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    let made = kept(s)[0].3.clone();
    if sent {
        let text = |v: &str| zeroize::Zeroizing::new(v.to_string());
        super::super::browser_signup::sent(&s.state, &s.block, &s.site, text("alex@example.com"), text(&made));
    }
    made
}

#[tokio::test]
async fn a_sign_up_never_sent_is_not_another_account_for_a_change() {
    let s = setup(None).await;
    let made = signed_up(&s, false).await;
    change_form(&s, "sam@example.com", "the one that works");
    takes_unnamed(&s, "the new one");
    say_yes(&s);
    assert_eq!(accounts(&s), [pair("alex@example.com", &made), pair("sam@example.com", "the new one")]);
}

#[tokio::test]
async fn a_sign_up_that_was_sent_is_another_account_for_a_change() {
    let s = setup(None).await;
    let made = signed_up(&s, true).await;
    change_form(&s, "sam@example.com", "the one that works");
    takes_unnamed(&s, "the new one");
    assert_eq!(accounts(&s), [pair("alex@example.com", &made), pair("sam@example.com", "the one that works")]);
    // What is left to ask is the sign-up's own question: whether its password worked.
    let strip = strip_of(&s);
    let shown = (strip["update"].as_bool(), strip["saved"].as_bool(), strip["unconfirmed"].as_bool(), strip["user"].as_str());
    assert_eq!(shown, (Some(false), Some(false), Some(true), Some("al***")), "{strip}");
}

/// The sign-ins can't be read while the change is looked at, and can again by the time the site answers.
#[tokio::test]
async fn a_change_with_no_user_name_keeps_nothing_when_the_sign_ins_cannot_be_read() {
    let s = setup(None).await;
    change_form(&s, "alex@example.com", "the one that works");
    change_form(&s, "sam@example.com", "another");
    let rename = |from: &str, to: &str| s.state.identity_store.conn().lock().unwrap().execute_batch(&format!("ALTER TABLE {from} RENAME TO {to}")).unwrap();
    rename("db_vault_signin_vaults", "away");
    person_sends(&s, "", "the new one");
    rename("away", "db_vault_signin_vaults");
    site_answers(&s, false, true);
    assert_eq!(accounts(&s), [pair("alex@example.com", "the one that works"), pair("sam@example.com", "another")]);
    assert!(strip_of(&s).is_null(), "{}", strip_of(&s));
}

#[tokio::test]
async fn a_sign_in_that_lists_the_site_is_another_account_for_a_change() {
    use crate::backend::vault::signins::{self, Space};
    let s = setup(None).await;
    change_form(&s, "alex@example.com", "the one that works");
    let other = Space { profile: "personal".into(), origin: "https://other.example.org".into(), realm: String::new(), proxy: false };
    let id = signins::save(&s.state.identity_store, &other, "sam@example.com", "another").unwrap();
    let row = s.state.identity_store.vault_get(&id).unwrap().unwrap();
    let mut fields = signins::fields_of(&row);
    fields.insert(signins::ALSO.to_string(), s.site.clone());
    let change = crate::backend::vault::EntryChange { id, label: row.label.clone(), fields, tags: Vec::new(), parts: Default::default(), clear: Vec::new() };
    crate::backend::vault::update(&s.state.identity_store, change).unwrap();
    takes_unnamed(&s, "the new one");
    assert_eq!(accounts(&s), [pair("alex@example.com", "the one that works")]);
    assert!(strip_of(&s).is_null(), "{}", strip_of(&s));
}

/// A change form sent while an agent's input is reaching the pane, and the site takes it.
fn agent_types(s: &Setup, username: &str, password: &str) {
    let text = |v: &str| zeroize::Zeroizing::new(v.to_string());
    crate::server::browser_owner::record(&s.block, &s.auth.agent_id);
    super::super::browser_change::sent(&s.state, &s.block, &s.site, text(username), text(password), true);
    site_answers(s, false, true);
}

#[tokio::test]
async fn a_change_an_agent_typed_is_kept_only_on_the_persons_yes_and_in_the_agents_name() {
    for (answer, then) in [(Decision::Once, "typed by the agent"), (Decision::Deny, "the one that works")] {
        let s = setup(None).await;
        let saved = change_form(&s, "alex@example.com", "the one that works");
        let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), answer));
        agent_types(&s, "", "typed by the agent");
        assert_eq!(password_of(&s, &saved), "the one that works", "nothing is written before the answer");
        let asked = ask.await.unwrap();
        assert!(asked.account && asked.change && !asked.offer_always);
        // The card says the agent typed it, and quotes no words as the agent's.
        assert!(asked.agent_typed && asked.agent_reason.is_empty(), "{asked:?}");
        let wanted = if matches!(answer, Decision::Once) { "changed password" } else { "asked to change the password" };
        let mut activity = String::new();
        for _ in 0..200 {
            activity = serde_json::to_string(&crate::backend::vault::activity(&s.state.identity_store, 50).unwrap()).unwrap();
            if activity.contains(wanted) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(activity.contains(wanted) && activity.contains(&s.auth.agent_id), "{activity}");
        assert_eq!(password_of(&s, &saved), then);
        assert_eq!(accounts(&s).len(), 1);
    }
}

#[tokio::test]
async fn the_account_of_a_typed_change_is_told_to_the_window_and_not_put_in_the_question() {
    let s = setup(None).await;
    change_form(&s, "alex@example.com", "the one that works");
    agent_types(&s, "", "typed by the agent");
    let mut waiting = None;
    for _ in 0..200 {
        waiting = uses::uses().list().into_iter().find(|u| u.agent == s.auth.agent_id);
        if waiting.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let asked = waiting.expect("the person is asked");
    let accounts = super::super::browser_change::asked_accounts();
    assert_eq!(accounts.get(&asked.id).map(String::as_str), Some("alex@example.com"));
    // The request is what the `vault` event carries, and what an agent may read.
    assert!(!serde_json::to_string(&asked).unwrap().contains("alex@example.com"));
    uses::uses().answer(&asked.id, UseAnswer::of(Decision::Deny));
}

/// The person sends a change form that the page's own script sends, and takes it down.
fn script_takes(s: &Setup, username: &str, password: &str) {
    person_sends(s, username, password);
    super::super::browser_change::form_gone(&s.state, &s.block);
}

fn form_returns(s: &Setup) {
    super::super::browser_change::form_back(&s.state, &s.block);
}

#[tokio::test]
async fn a_form_that_returns_takes_back_the_persons_saved_change_and_asks_which_password_works() {
    let s = setup(None).await;
    let saved = change_form(&s, "alex@example.com", "the one that works");
    script_takes(&s, "alex@example.com", "the new one");
    assert_eq!(password_of(&s, &saved), "the new one");
    form_returns(&s);
    assert_eq!(password_of(&s, &saved), "the one that works");
    assert_asks_which_works(&s, "al***");

    // An entry the change made goes again.
    let s = setup(None).await;
    script_takes(&s, "alex@example.com", "the new one");
    assert_eq!(accounts(&s), [pair("alex@example.com", "the new one")]);
    form_returns(&s);
    assert!(accounts(&s).is_empty(), "{:?}", accounts(&s));
}

#[tokio::test]
async fn a_form_that_returns_replaces_the_question_that_said_the_site_took_it() {
    let s = setup(None).await;
    change_form(&s, "alex@example.com", "the one that works");
    script_takes(&s, "", "the new one");
    assert_eq!(strip_of(&s)["unconfirmed"].as_bool(), Some(false), "{}", strip_of(&s));
    form_returns(&s);
    assert_eq!(accounts(&s), [pair("alex@example.com", "the one that works")]);
    assert_asks_which_works(&s, "al***");
}

#[tokio::test]
async fn a_form_that_returns_never_undoes_an_edit_made_since_the_change() {
    use crate::backend::vault::signins::{self, Space};
    // The password was edited.
    let s = setup(None).await;
    let saved = change_form(&s, "alex@example.com", "the one that works");
    script_takes(&s, "alex@example.com", "the new one");
    let space = Space { profile: "personal".into(), origin: s.site.clone(), realm: String::new(), proxy: false };
    signins::save(&s.state.identity_store, &space, "alex@example.com", "edited by hand").unwrap();
    form_returns(&s);
    assert_eq!(password_of(&s, &saved), "edited by hand");

    // An entry the change made was edited.
    let s = setup(None).await;
    script_takes(&s, "alex@example.com", "the new one");
    let row = s.state.identity_store.vault_get(&kept(&s)[0].0).unwrap().unwrap();
    let change = crate::backend::vault::EntryChange { id: row.id.clone(), label: "mine".into(), fields: signins::fields_of(&row), tags: Vec::new(), parts: Default::default(), clear: Vec::new() };
    crate::backend::vault::update(&s.state.identity_store, change).unwrap();
    form_returns(&s);
    assert_eq!(accounts(&s), [pair("alex@example.com", "the new one")]);
}

#[tokio::test]
async fn a_sign_in_that_cannot_be_opened_is_still_asked_about() {
    for (form, ok) in [(false, true), (true, true)] {
        let s = setup(None).await;
        let saved = change_form(&s, "alex@example.com", "the one that works");
        let mut row = s.state.identity_store.vault_get(&saved).unwrap().unwrap();
        row.sealed = vec![1; 48];
        assert!(s.state.identity_store.vault_update(&row).unwrap());
        person_sends(&s, "", "the new one");
        site_answers(&s, form, ok);
        let strip = strip_of(&s);
        assert_eq!((strip["update"].as_bool(), strip["saved"].as_bool(), strip["unconfirmed"].as_bool()), (Some(true), Some(false), Some(form)), "{strip}");
        assert_eq!(s.state.identity_store.vault_get(&saved).unwrap().unwrap().sealed, vec![1; 48], "nothing is written");
    }
}

#[tokio::test]
async fn a_sign_in_shared_with_the_driving_agent_is_another_account_for_a_change() {
    use crate::backend::vault::signins::{self, Space};
    let uid = format!("uid-{}", uuid::Uuid::new_v4().simple());
    let own = format!("profile:{}", crate::backend::browser_profiles_store::agent_profile_id(&uid));
    let s = setup(Some(&own)).await;
    s.state.reactive_handler.register_agent_full(&s.auth.agent_id, &s.block, None, 0, None, Some(&uid), "test.share").unwrap();
    crate::server::browser_owner::record(&s.block, &s.auth.agent_id);
    let at = |profile: &str| Space { profile: profile.to_string(), origin: s.site.clone(), realm: String::new(), proxy: false };
    signins::save(&s.state.identity_store, &at(&own), "alex@example.com", "the one that works").unwrap();
    let shared = signins::save(&s.state.identity_store, &at("personal"), "sam@example.com", "another").unwrap();
    crate::backend::vault::shares::add(&s.state.identity_store, &shared, &uid).unwrap();
    takes_unnamed(&s, "the new one");
    assert_eq!(accounts(&s), [pair("alex@example.com", "the one that works"), pair("sam@example.com", "another")]);
    assert!(strip_of(&s).is_null(), "{}", strip_of(&s));
}

/// The questions up for this test's agent.
fn up(s: &Setup) -> Vec<UseRequest> {
    uses::uses().list().into_iter().filter(|u| u.agent == s.auth.agent_id).collect()
}

async fn first_up(s: &Setup) -> UseRequest {
    for _ in 0..200 {
        if let Some(u) = up(s).pop() {
            return u;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("nothing was asked");
}

fn activity(s: &Setup) -> String {
    serde_json::to_string(&crate::backend::vault::activity(&s.state.identity_store, 50).unwrap()).unwrap()
}

#[tokio::test]
async fn a_change_an_agent_typed_that_the_site_did_not_clearly_take_is_not_asked_about() {
    for (form, ok) in [(true, true), (false, false)] {
        let s = setup(None).await;
        let saved = change_form(&s, "alex@example.com", "the one that works");
        crate::server::browser_owner::record(&s.block, &s.auth.agent_id);
        let text = |v: &str| zeroize::Zeroizing::new(v.to_string());
        super::super::browser_change::sent(&s.state, &s.block, &s.site, text(""), text("typed by the agent"), true);
        site_answers(&s, form, ok);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(up(&s).is_empty(), "form {form}, ok {ok}");
        assert_eq!(password_of(&s, &saved), "the one that works");
        assert!(activity(&s).contains("couldn't tell whether the site took a new password"), "{}", activity(&s));
        assert!(!activity(&s).contains("typed by the agent"), "{}", activity(&s));
    }
}

#[tokio::test]
async fn an_agents_question_goes_when_the_form_returns() {
    let s = setup(None).await;
    let saved = change_form(&s, "alex@example.com", "the one that works");
    crate::server::browser_owner::record(&s.block, &s.auth.agent_id);
    let text = |v: &str| zeroize::Zeroizing::new(v.to_string());
    super::super::browser_change::sent(&s.state, &s.block, &s.site, text(""), text("typed by the agent"), true);
    super::super::browser_change::form_gone(&s.state, &s.block);
    first_up(&s).await;
    form_returns(&s);
    assert!(up(&s).is_empty());
    assert_eq!(password_of(&s, &saved), "the one that works");
}

/// Another browser pane of the same sign-ins, driven by the same agent.
fn another_pane(s: &Setup) -> String {
    let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    block.meta.insert("view".into(), json!("browser"));
    s.state.mstore.insert(&mut block).unwrap();
    crate::server::browser_owner::record(&block.oid, &s.auth.agent_id);
    block.oid
}

#[tokio::test]
async fn a_form_that_returns_in_one_pane_leaves_the_question_another_panes_change_put_up() {
    let s = setup(None).await;
    change_form(&s, "alex@example.com", "the one that works");
    crate::server::browser_owner::record(&s.block, &s.auth.agent_id);
    let other = another_pane(&s);
    let text = |v: &str| zeroize::Zeroizing::new(v.to_string());
    let typed_in = |pane: &str, password: &str| {
        super::super::browser_change::sent(&s.state, pane, &s.site, text(""), text(password), true);
        super::super::browser_change::form_gone(&s.state, pane);
    };
    typed_in(&s.block, "typed in the first");
    let first = first_up(&s).await;
    typed_in(&other, "typed in the second");
    let second = first_up(&s).await;
    assert_ne!(second.id, first.id);
    form_returns(&s);
    assert_eq!(up(&s).iter().map(|u| u.id.clone()).collect::<Vec<_>>(), [second.id]);
}

/// A change form sent by the person in `pane`, with nothing to say what came of it.
fn unclear_change_in(s: &Setup, pane: &str, username: &str, password: &str) {
    let text = |v: &str| zeroize::Zeroizing::new(v.to_string());
    super::super::browser_change::sent(&s.state, pane, &s.site, text(username), text(password), false);
    super::super::browser_change::landed(&s.state, pane, true, true);
}

#[tokio::test]
async fn a_change_of_one_account_leaves_the_question_about_another_up() {
    let s = setup(None).await;
    change_form(&s, "alex@example.com", "the one that works");
    change_form(&s, "sam@example.com", "another");
    unclear_change_in(&s, &s.block, "alex@example.com", "the first new one");
    let first = strip_of(&s)["id"].clone();
    assert!(first.is_string(), "{}", strip_of(&s));
    unclear_change_in(&s, &another_pane(&s), "sam@example.com", "the second new one");
    assert_eq!(strip_of(&s)["id"], first, "{}", strip_of(&s));
}

#[tokio::test]
async fn an_unclear_change_leaves_the_question_about_one_the_site_took() {
    let s = setup(None).await;
    change_form(&s, "alex@example.com", "the one that works");
    person_sends(&s, "", "the one the site took");
    site_answers(&s, false, true);
    let first = strip_of(&s)["id"].clone();
    assert!(first.is_string(), "{}", strip_of(&s));
    unclear_change_in(&s, &another_pane(&s), "alex@example.com", "the unclear one");
    assert_eq!(strip_of(&s)["id"], first, "{}", strip_of(&s));
}

/// What pane `block` asks about a sign-in.
fn strip_in(s: &Setup, block: &str) -> Value {
    s.state.mstore.get::<Block>(block).unwrap().unwrap().meta.get("browser:signin_offer").cloned().unwrap_or(Value::Null)
}

/// A question about a change the site took is up in the first pane, and another pane's change of the account is unclear.
fn taken_then_unclear(s: &Setup) -> String {
    change_form(s, "alex@example.com", "the one that works");
    person_sends(s, "", "the one the site took");
    site_answers(s, false, true);
    let other = another_pane(s);
    unclear_change_in(s, &other, "alex@example.com", "the unclear one");
    other
}

#[tokio::test]
async fn an_unclear_change_is_asked_about_once_the_question_before_it_is_answered() {
    let s = setup(None).await;
    let other = taken_then_unclear(&s);
    assert!(strip_in(&s, &other).is_null(), "{}", strip_in(&s, &other));
    say_yes(&s);
    for _ in 0..100 {
        if !strip_in(&s, &other).is_null() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(strip_in(&s, &other)["unconfirmed"].as_bool(), Some(true), "{}", strip_in(&s, &other));
}

#[tokio::test]
async fn a_held_change_waits_while_its_pane_offers_another_sites_sign_in() {
    use super::super::browser_signin_offer as offers;
    let s = setup(None).await;
    let other = taken_then_unclear(&s);
    let text = |v: &str| zeroize::Zeroizing::new(v.to_string());
    offers::offer(&s.state, &other, "https://elsewhere.example", text("sam@example.com"), Some(text("another")));
    offers::settled(&s.state, &other);
    let newer = strip_in(&s, &other)["id"].clone();
    assert!(newer.is_string(), "{}", strip_in(&s, &other));
    say_yes(&s);
    // Several looks later the newer offer is still the one up.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(strip_in(&s, &other)["id"], newer, "{}", strip_in(&s, &other));
    offers::answer(&s.state, &other, newer.as_str().unwrap(), offers::Answer::NotNow).unwrap();
    for _ in 0..100 {
        if !strip_in(&s, &other).is_null() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(strip_in(&s, &other)["unconfirmed"].as_bool(), Some(true), "{}", strip_in(&s, &other));
}

/// The strip of `block` once it is another than `not`.
async fn next_strip(s: &Setup, block: &str, not: &Value) -> Value {
    for _ in 0..200 {
        let strip = strip_in(s, block);
        if !strip.is_null() && strip["id"] != not["id"] {
            return strip;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("nothing else came up: {}", strip_in(s, block));
}

fn answer_in(s: &Setup, block: &str, strip: &Value, answer: super::super::browser_signin_offer::Answer) {
    super::super::browser_signin_offer::answer(&s.state, block, strip["id"].as_str().unwrap(), answer).unwrap();
}

/// The person signs in to `site` in `pane`, and the page moves on.
fn signs_in(s: &Setup, pane: &str, site: &str, username: &str, password: &str) {
    use super::super::browser_signin_offer as offers;
    let text = |v: &str| zeroize::Zeroizing::new(v.to_string());
    offers::offer(&s.state, pane, site, text(username), Some(text(password)));
    offers::settled(&s.state, pane);
}

#[tokio::test]
async fn a_question_asked_at_once_waits_for_the_one_about_another_account() {
    use super::super::browser_signin_offer::Answer;
    let s = setup(None).await;
    let alex = change_form(&s, "alex@example.com", "the one that works");
    let sam = change_form(&s, "sam@example.com", "another");
    unclear_change_in(&s, &s.block, "alex@example.com", "the first new one");
    let first = strip_of(&s);
    unclear_change_in(&s, &s.block, "sam@example.com", "the second new one");
    assert_eq!(strip_of(&s), first);
    answer_in(&s, &s.block, &first, Answer::NotNow);
    let second = next_strip(&s, &s.block, &first).await;
    assert_eq!((second["user"].as_str(), second["unconfirmed"].as_bool()), (Some("sa***"), Some(true)), "{second}");
    answer_in(&s, &s.block, &second, Answer::Save);
    assert_eq!((password_of(&s, &alex), password_of(&s, &sam)), ("the one that works".into(), "the second new one".into()));
}

#[tokio::test]
async fn a_change_waiting_for_a_yes_is_not_replaced_by_a_question_about_another_site() {
    let s = setup(None).await;
    let saved = change_form(&s, "alex@example.com", "the one that works");
    takes_unnamed(&s, "the one the site took");
    let first = strip_of(&s);
    let text = |v: &str| zeroize::Zeroizing::new(v.to_string());
    super::super::browser_change::sent(&s.state, &s.block, &site(), text("sam@example.com"), text("elsewhere"), false);
    super::super::browser_change::landed(&s.state, &s.block, true, true);
    assert_eq!(strip_of(&s), first);
    say_yes(&s);
    assert_eq!(password_of(&s, &saved), "the one the site took");
    next_strip(&s, &s.block, &first).await;
}

#[tokio::test]
async fn a_change_the_site_took_is_saved_while_its_strip_waits_for_the_question_that_is_up() {
    use super::super::browser_signin_offer::Answer;
    let s = setup(None).await;
    change_form(&s, "alex@example.com", "the one that works");
    let sam = change_form(&s, "sam@example.com", "another");
    unclear_change_in(&s, &s.block, "alex@example.com", "the first new one");
    let first = strip_of(&s);
    person_sends(&s, "sam@example.com", "the second new one");
    site_answers(&s, false, true);
    assert_eq!(strip_of(&s), first);
    assert_eq!(password_of(&s, &sam), "the second new one");
    answer_in(&s, &s.block, &first, Answer::NotNow);
    let second = next_strip(&s, &s.block, &first).await;
    assert_eq!((second["user"].as_str(), second["saved"].as_bool()), (Some("sa***"), Some(true)), "{second}");
    answer_in(&s, &s.block, &second, Answer::Undo);
    assert_eq!(password_of(&s, &sam), "another");
}

#[tokio::test]
async fn a_sign_in_elsewhere_waits_for_the_question_that_is_up_and_is_kept_only_then() {
    use super::super::browser_signin_offer::Answer;
    use crate::backend::vault::signins::{self, Space};
    let s = setup(None).await;
    change_form(&s, "alex@example.com", "the one that works");
    unclear_change_in(&s, &s.block, "alex@example.com", "the new one");
    let first = strip_of(&s);
    let elsewhere = site();
    let space = Space { profile: "personal".into(), origin: elsewhere.clone(), realm: String::new(), proxy: false };
    let there = || signins::saved_as(&s.state.identity_store, &space, "sam@example.com", "sam's").unwrap();
    signs_in(&s, &s.block, &elsewhere, "sam@example.com", "sam's");
    assert_eq!(strip_of(&s), first);
    assert_eq!(there(), None, "nothing is kept that no strip says");
    answer_in(&s, &s.block, &first, Answer::NotNow);
    let second = next_strip(&s, &s.block, &first).await;
    assert_eq!((second["origin"].as_str(), second["saved"].as_bool()), (Some(elsewhere.as_str()), Some(true)), "{second}");
    assert_eq!(there(), Some(true));
}

#[tokio::test]
async fn a_later_sign_in_makes_a_held_change_of_its_account_out_of_date() {
    use super::super::browser_signin_offer::Answer;
    // In the tab that holds the change, and in another.
    for same_tab in [true, false] {
        let s = setup(None).await;
        let other = taken_then_unclear(&s);
        let saved = kept(&s)[0].0.clone();
        answer_in(&s, &s.block, &strip_of(&s), Answer::NotNow);
        let pane = if same_tab { other.clone() } else { another_pane(&s) };
        signs_in(&s, &pane, &s.site, "alex@example.com", "signed in with");
        let strip = strip_in(&s, &pane);
        answer_in(&s, &pane, &strip, Answer::NotNow);
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(strip_in(&s, &other).is_null(), "{}", strip_in(&s, &other));
        assert_eq!(password_of(&s, &saved), "signed in with");
        assert!(activity(&s).contains("a password change was not asked about"), "{}", activity(&s));
    }
}

fn sends_in(s: &Setup, pane: &str, site: &str, username: &str, password: &str) {
    let text = |v: &str| zeroize::Zeroizing::new(v.to_string());
    super::super::browser_change::sent(&s.state, pane, site, text(username), text(password), false);
}

fn takes_in(s: &Setup, pane: &str, site: &str, username: &str, password: &str) {
    sends_in(s, pane, site, username, password);
    super::super::browser_change::posted(pane);
    super::super::browser_change::landed(&s.state, pane, false, true);
}

fn space_of(site: &str) -> crate::backend::vault::signins::Space {
    crate::backend::vault::signins::Space { profile: "personal".into(), origin: site.into(), realm: String::new(), proxy: false }
}

#[tokio::test]
async fn a_sign_in_its_page_never_left_goes_with_the_next_one_in_the_tab() {
    use super::super::browser_signin_offer::{self as offers, Answer};
    use crate::backend::vault::signins;
    let s = setup(None).await;
    change_form(&s, "alex@example.com", "the one that works");
    unclear_change_in(&s, &s.block, "alex@example.com", "the new one");
    let elsewhere = site();
    signins::save(&s.state.identity_store, &space_of(&elsewhere), "carol", "carol's").unwrap();
    let text = |v: &str| zeroize::Zeroizing::new(v.to_string());
    offers::offer(&s.state, &s.block, &elsewhere, text("bob"), Some(text("not his password")));
    signs_in(&s, &s.block, &elsewhere, "carol", "carol's");
    answer_in(&s, &s.block, &strip_of(&s), Answer::NotNow);
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(strip_of(&s).is_null(), "{}", strip_of(&s));
    assert_eq!(signins::saved_as(&s.state.identity_store, &space_of(&elsewhere), "bob", "").unwrap(), None);
}

#[tokio::test]
async fn a_change_makes_a_waiting_sign_in_of_its_account_out_of_date_in_any_tab() {
    use super::super::browser_signin_offer::Answer;
    use crate::backend::vault::changes;
    // A change the person typed, and one made for an agent.
    for made in [false, true] {
        let s = setup(None).await;
        let alex = change_form(&s, "alex@example.com", "the one that works");
        change_form(&s, "sam@example.com", "another");
        unclear_change_in(&s, &s.block, "sam@example.com", "sam's new one");
        let first = strip_of(&s);
        signs_in(&s, &s.block, &s.site, "alex@example.com", "an earlier one");
        if made {
            let row = s.state.identity_store.vault_get(&alex).unwrap().unwrap();
            let change = changes::start(&s.state.identity_store, &row, "the newest", &s.auth.agent_id).unwrap();
            changes::typed(&s.state.identity_store, &change).unwrap();
        }
        takes_in(&s, &another_pane(&s), &s.site, "alex@example.com", "the newest");
        assert_eq!(password_of(&s, &alex), "the newest", "made {made}");
        answer_in(&s, &s.block, &first, Answer::NotNow);
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(password_of(&s, &alex), "the newest", "made {made}");
        assert!(strip_of(&s).is_null(), "made {made}: {}", strip_of(&s));
    }
}

#[tokio::test]
async fn a_form_that_returns_takes_down_only_the_question_of_its_own_change() {
    use super::super::browser_signin_offer::Answer;
    let s = setup(None).await;
    change_form(&s, "alex@example.com", "the one that works");
    takes_unnamed(&s, "the one the site took");
    let first = strip_of(&s);
    let elsewhere = site();
    let bob = crate::backend::vault::signins::save(&s.state.identity_store, &space_of(&elsewhere), "bob", "bob's").unwrap();
    sends_in(&s, &s.block, &elsewhere, "", "bob's new one");
    super::super::browser_change::form_gone(&s.state, &s.block);
    form_returns(&s);
    assert_eq!(strip_of(&s), first);
    answer_in(&s, &s.block, &first, Answer::NotNow);
    let second = next_strip(&s, &s.block, &first).await;
    assert_eq!((second["user"].as_str(), second["unconfirmed"].as_bool()), (Some("bo***"), Some(true)), "{second}");
    assert_eq!(password_of(&s, &bob), "bob's");
}

#[tokio::test]
async fn a_change_saved_with_a_strip_that_never_came_up_is_said_in_activity() {
    const SAID: &str = "a changed password was saved, and its notice was not shown";
    // Its tab closes, a newer change of the account comes, or a newer sign-in does.
    for then in ["closes", "changes", "signs in"] {
        let s = setup(None).await;
        change_form(&s, "alex@example.com", "the one that works");
        let sam = change_form(&s, "sam@example.com", "another");
        unclear_change_in(&s, &s.block, "alex@example.com", "the first new one");
        takes_in(&s, &s.block, &s.site, "sam@example.com", "sam's second");
        assert_eq!(password_of(&s, &sam), "sam's second");
        assert!(!activity(&s).contains(SAID), "{then}");
        match then {
            "closes" => {
                s.state.mstore.delete::<Block>(&s.block).unwrap();
            }
            "changes" => takes_in(&s, &another_pane(&s), &s.site, "sam@example.com", "sam's third"),
            _ => signs_in(&s, &s.block, &s.site, "sam@example.com", "sam's third"),
        }
        for _ in 0..100 {
            if activity(&s).contains(SAID) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(activity(&s).contains(SAID), "{then}: {}", activity(&s));
        assert!(!activity(&s).contains("sam's second"), "{then}");
        // Undoing nothing the person was not shown.
        assert_ne!(password_of(&s, &sam), "another", "{then}");
    }
}

#[tokio::test]
async fn a_sign_in_that_names_no_account_leaves_what_waits_about_a_named_one() {
    use super::super::browser_signin_offer::Answer;
    let s = setup(None).await;
    change_form(&s, "alex@example.com", "the one that works");
    sends_in(&s, &s.block, &site(), "sam@example.com", "sam's");
    super::super::browser_change::landed(&s.state, &s.block, true, true);
    let first = strip_of(&s);
    unclear_change_in(&s, &s.block, "alex@example.com", "the new one");
    signs_in(&s, &s.block, &s.site, "", "a password alone");
    answer_in(&s, &s.block, &first, Answer::NotNow);
    let second = next_strip(&s, &s.block, &first).await;
    assert_eq!((second["user"].as_str(), second["unconfirmed"].as_bool()), (Some("al***"), Some(true)), "{second}");
}

#[tokio::test]
async fn a_saved_change_that_is_put_back_takes_its_waiting_strip_along() {
    use super::super::browser_signin_offer::Answer;
    let s = setup(None).await;
    change_form(&s, "alex@example.com", "the one that works");
    let sam = change_form(&s, "sam@example.com", "another");
    unclear_change_in(&s, &s.block, "alex@example.com", "the first new one");
    let first = strip_of(&s);
    script_takes(&s, "sam@example.com", "sam's second");
    assert_eq!(password_of(&s, &sam), "sam's second");
    form_returns(&s);
    assert_eq!(password_of(&s, &sam), "another");
    assert!(!activity(&s).contains("its notice was not shown"), "{}", activity(&s));
    answer_in(&s, &s.block, &first, Answer::NotNow);
    let second = next_strip(&s, &s.block, &first).await;
    let asks = (second["user"].as_str(), second["unconfirmed"].as_bool(), second["saved"].as_bool());
    assert_eq!(asks, (Some("sa***"), Some(true), Some(false)), "{second}");
}

#[tokio::test]
async fn a_change_given_up_on_late_leaves_a_sign_in_made_after_it() {
    use super::super::browser_signin_offer::Answer;
    // The change is asked about, or held back for another question of its account.
    for held_back in [false, true] {
        let s = setup(None).await;
        let alex = change_form(&s, "alex@example.com", "the one that works");
        if held_back {
            takes_unnamed(&s, "the one the site took");
        }
        let (tab, late) = (another_pane(&s), another_pane(&s));
        sends_in(&s, &tab, &site(), "sam@example.com", "sam's");
        super::super::browser_change::landed(&s.state, &tab, true, true);
        let first = strip_in(&s, &tab);
        sends_in(&s, &late, &s.site, "alex@example.com", "never answered");
        signs_in(&s, &tab, &s.site, "alex@example.com", "signed in with");
        assert_eq!(strip_in(&s, &tab), first, "held back {held_back}");
        super::super::browser_change::give_up(&s.state, &late);
        assert_eq!(strip_in(&s, &late).is_null(), held_back, "{}", strip_in(&s, &late));
        answer_in(&s, &tab, &first, Answer::NotNow);
        let second = next_strip(&s, &tab, &first).await;
        assert_eq!((second["user"].as_str(), second["saved"].as_bool()), (Some("al***"), Some(true)), "held back {held_back}: {second}");
        assert_eq!(password_of(&s, &alex), "signed in with", "held back {held_back}");
    }
}

#[tokio::test]
async fn a_sign_in_takes_the_place_of_one_not_shown_yet_while_a_question_waits() {
    use super::super::browser_signin_offer::{self as offers, Answer};
    let s = setup(None).await;
    change_form(&s, "sam@example.com", "sam's");
    let text = |v: &str| zeroize::Zeroizing::new(v.to_string());
    offers::offer(&s.state, &s.block, &s.site, text("zoe"), Some(text("a mistyped name")));
    unclear_change_in(&s, &s.block, "sam@example.com", "sam's new one");
    signs_in(&s, &s.block, &s.site, "alex@example.com", "the right one");
    let first = strip_of(&s);
    assert_eq!((first["user"].as_str(), first["saved"].as_bool()), (Some("al***"), Some(true)), "{first}");
    let users: Vec<String> = accounts(&s).into_iter().map(|(user, _)| user).collect();
    assert_eq!(users, ["alex@example.com", "sam@example.com"]);
    answer_in(&s, &s.block, &first, Answer::NotNow);
    let second = next_strip(&s, &s.block, &first).await;
    assert_eq!((second["user"].as_str(), second["unconfirmed"].as_bool()), (Some("sa***"), Some(true)), "{second}");
}

#[tokio::test]
async fn a_second_try_at_a_sign_in_that_waits_is_the_one_that_comes_up() {
    use super::super::browser_signin_offer::Answer;
    let s = setup(None).await;
    let alex = change_form(&s, "alex@example.com", "the saved one");
    change_form(&s, "sam@example.com", "sam's");
    unclear_change_in(&s, &s.block, "sam@example.com", "sam's new one");
    let first = strip_of(&s);
    signs_in(&s, &s.block, &s.site, "alex@example.com", "a first try");
    signs_in(&s, &s.block, &s.site, "alex@example.com", "the right one");
    assert_eq!(strip_of(&s), first);
    answer_in(&s, &s.block, &first, Answer::NotNow);
    let second = next_strip(&s, &s.block, &first).await;
    assert_eq!((second["user"].as_str(), second["saved"].as_bool()), (Some("al***"), Some(true)), "{second}");
    assert_eq!(password_of(&s, &alex), "the right one");
}

#[tokio::test]
async fn a_sign_in_that_stood_for_a_waiting_question_and_goes_is_said_in_activity() {
    const SAID: &str = "a password change was not asked about";
    // Its tab closes, or another sign-in there follows before its page moved on.
    for closes in [true, false] {
        let s = setup(None).await;
        change_form(&s, "alex@example.com", "the saved one");
        change_form(&s, "sam@example.com", "sam's");
        unclear_change_in(&s, &s.block, "sam@example.com", "sam's new one");
        unclear_change_in(&s, &s.block, "alex@example.com", "the changed one");
        if closes {
            signs_in(&s, &s.block, &s.site, "alex@example.com", "the changed one");
            assert!(!activity(&s).contains(SAID), "{}", activity(&s));
            s.state.mstore.delete::<Block>(&s.block).unwrap();
        } else {
            let text = |v: &str| zeroize::Zeroizing::new(v.to_string());
            super::super::browser_signin_offer::offer(&s.state, &s.block, &s.site, text("alex@example.com"), Some(text("the changed one")));
            assert!(!activity(&s).contains(SAID), "{}", activity(&s));
            signs_in(&s, &s.block, &site(), "kim", "kim's");
        }
        for _ in 0..100 {
            if activity(&s).contains(SAID) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(activity(&s).contains(SAID), "closes {closes}: {}", activity(&s));
    }
}

#[tokio::test]
async fn an_unclear_change_never_asked_about_is_said_in_activity() {
    let s = setup(None).await;
    let other = taken_then_unclear(&s);
    s.state.mstore.delete::<Block>(&other).unwrap();
    for _ in 0..100 {
        if activity(&s).contains("a password change was not asked about") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(activity(&s).contains("a password change was not asked about"), "{}", activity(&s));
    assert!(!activity(&s).contains("the unclear one"), "{}", activity(&s));
}

#[tokio::test]
async fn a_question_in_a_closed_pane_holds_no_later_change_back() {
    let s = setup(None).await;
    change_form(&s, "alex@example.com", "the one that works");
    person_sends(&s, "", "the one the site took");
    site_answers(&s, false, true);
    let other = another_pane(&s);
    s.state.mstore.delete::<Block>(&s.block).unwrap();
    unclear_change_in(&s, &other, "alex@example.com", "the unclear one");
    assert_eq!(strip_in(&s, &other)["unconfirmed"].as_bool(), Some(true), "{}", strip_in(&s, &other));
}

#[tokio::test]
async fn an_agents_question_whose_pane_closed_holds_no_later_change_back() {
    let s = setup(None).await;
    change_form(&s, "alex@example.com", "the one that works");
    agent_types(&s, "", "typed by the agent");
    first_up(&s).await;
    let other = another_pane(&s);
    // The agent is registered on the first pane, so that is where its card is.
    s.state.mstore.delete::<Block>(&s.block).unwrap();
    unclear_change_in(&s, &other, "alex@example.com", "the unclear one");
    assert_eq!(strip_in(&s, &other)["unconfirmed"].as_bool(), Some(true), "{}", strip_in(&s, &other));
    assert!(up(&s).is_empty());
}

#[tokio::test]
async fn only_the_newest_question_about_a_sites_password_is_up() {
    let s = setup(None).await;
    let saved = change_form(&s, "alex@example.com", "the one that works");
    agent_types(&s, "", "the first typed");
    let first = first_up(&s).await;
    agent_types(&s, "", "the second typed");
    let second = first_up(&s).await;
    assert_ne!(second.id, first.id);
    assert_eq!(up(&s).len(), 1);
    // The person's own later change of the same site's password takes the agent's question down too.
    takes_unnamed(&s, "typed by the person");
    assert!(up(&s).is_empty());
    assert_eq!(password_of(&s, &saved), "the one that works");
}

#[path = "browser_change_unasked_tests.rs"]
mod unasked;

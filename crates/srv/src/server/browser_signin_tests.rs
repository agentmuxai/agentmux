// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Browser` `signin`: which sign-in is meant, and the whole flow against a
//! stand-in for the host.

use std::sync::{Arc, Mutex as StdMutex};

use axum::extract::{Path, State as AxState};
use axum::routing::post;
use axum::Router;

use super::*;
use crate::backend::obj::Block;
use crate::backend::vault::seal;
use crate::backend::vault::signins::Space;
use crate::backend::vault::uses::{Decision, UseAnswer};

fn found(rows: &[(&str, &str, &str)]) -> Vec<(String, String, String)> {
    rows.iter().map(|(e, o, u)| (e.to_string(), o.to_string(), u.to_string())).collect()
}

#[test]
fn the_sign_in_meant_is_the_one_named_or_the_only_one() {
    let two = found(&[("e1", "https://accounts.example.com", "alex@example.com"), ("e2", "https://accounts.example.com", "sam")]);
    assert_eq!(choose(two.clone(), Some("e2")).unwrap().0, "e2");
    assert!(choose(two.clone(), Some("e3")).is_err(), "not one the page can take");
    let many = choose(two, None).unwrap_err();
    assert!(many.contains("e1 (al***") && many.contains("e2 (sa***"), "{many}");
    assert!(!many.contains("alex@"), "only masked user names: {many}");
    assert_eq!(choose(found(&[("e1", "https://a.example.com", "alex")]), None).unwrap().0, "e1");
    assert!(choose(Vec::new(), None).is_err());
}

#[test]
fn a_grant_is_kept_under_a_key_no_site_can_have() {
    let key = grant_key("Agent1", "personal", "https://a.example.com");
    assert_eq!(key, "signin:Agent1|personal|https://a.example.com");
    assert!(!crate::server::browser_signin_fill::fillable(&key));
}

#[test]
fn only_the_notice_of_that_pane_is_stopped() {
    let (tx, mut rx) = oneshot::channel();
    PENDING.lock().insert("n1".into(), ("pane-a".into(), tx));
    assert!(stop("pane-b", "n1").is_err());
    assert!(rx.try_recv().is_err(), "still running");
    stop("pane-a", "n1").unwrap();
    assert!(rx.try_recv().is_ok());
    assert!(stop("pane-a", "n1").is_err(), "stopped once");
}

/// What the stand-in host was asked to type.
#[derive(Default)]
struct Host {
    seen: StdMutex<Vec<(String, Value)>>,
    /// What the sign-in answers: 0 typed it, 1 the page had the password and refused it, 2 no field took it.
    answer: std::sync::atomic::AtomicU8,
}

async fn host_route(AxState(h): AxState<Arc<Host>>, Path(route): Path<String>, Json(body): Json<Value>) -> Json<Value> {
    h.seen.lock().unwrap().push((route.clone(), body));
    match route.as_str() {
        "signin_fill" => match h.answer.load(std::sync::atomic::Ordering::Relaxed) {
            1 => Json(json!({ "ok": true, "data": { "filled": false, "username_filled": false, "typed": true, "note": "the page cleared the field" } })),
            2 => Json(json!({ "ok": false, "error": "no sign-in form is on the page now, so nothing was typed" })),
            _ => Json(json!({ "ok": true, "data": { "filled": true, "username_filled": true, "typed": true } })),
        },
        "totp_fill" => Json(json!({ "ok": true, "data": { "typed": true } })),
        _ => Json(json!({ "ok": false, "error": "unknown" })),
    }
}

struct Setup {
    state: AppState,
    host: Arc<Host>,
    auth: UiAutomationAuth,
    block: String,
    site: String,
    /// A container agent has no signing key: it is proven by its token.
    caller: Option<crate::server::caller::Caller>,
    /// The agent's permanent uid, which its "Always" is kept under.
    uid: String,
}

/// An agent with its own browser pane of `identity`, a sign-in form of a site
/// of its own on the page, and the host's stand-in.
async fn setup(identity: Option<&str>) -> Setup {
    setup_as(identity, None).await
}

/// [`setup`] for an agent with the permanent uid `uid`, which a share names.
async fn setup_as(identity: Option<&str>, uid: Option<&str>) -> Setup {
    setup_with(identity, uid, false).await
}

/// [`setup_as`], for a container agent when `container`: its pane's meta says so, as an agent's block does.
async fn setup_with(identity: Option<&str>, uid: Option<&str>, container: bool) -> Setup {
    seal::use_test_key();
    let state = crate::server::tests::test_state();
    let host = Arc::new(Host::default());
    let app = Router::new().route("/agentmux/browser/:route", post(host_route)).with_state(host.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port, token: "host-token".into() });

    let agent = format!("signer-{}", uuid::Uuid::new_v4());
    let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    block.meta.insert("view".into(), json!("browser"));
    if container {
        block.meta.insert("agentMode".into(), json!("container"));
        block.meta.insert("agentId".into(), json!(agent));
    }
    if let Some(i) = identity {
        block.meta.insert(crate::server::browser_identity::IDENTITY_META_KEY.into(), json!(i));
    }
    state.mstore.insert(&mut block).unwrap();
    // Every agent has a permanent uid, which its standing "Always" is kept under.
    let own_uid = uid.map(String::from).unwrap_or_else(|| format!("uid-{}", uuid::Uuid::new_v4().simple()));
    state.reactive_handler.register_agent_full(&agent, &block.oid, None, 0, None, Some(&own_uid), "test.share").unwrap();
    let key = state.mstore.agent_jekt_key_ensure(&agent).unwrap();
    let ts = agentmux_common::time::now_secs();
    let sig = agentmux_common::jekt_sign::sign_jekt(&key, "ui-automation-identity", &agent, "__srv__", ts, "");
    let auth = UiAutomationAuth { agent_id: agent, ts_secs: ts, sig };
    let site = format!("https://s{}.example.com", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    crate::server::browser_signin_fill::form(&state, &block.oid, &site);
    let caller = match (container, uid) {
        (true, Some(u)) => {
            let mut def = crate::backend::storage::agents::test_agent_def(u, &auth.agent_id, "claude", "agent", 1, "");
            def.slug = auth.agent_id.clone();
            state.mstore.agent_def_insert(&mut def).unwrap();
            state.mstore.attach_token_index().unwrap();
            Some(crate::server::caller::Caller::Agent { uid: u.to_string() })
        }
        _ => None,
    };
    Setup { state, host, auth, block: block.oid, site, caller, uid: own_uid }
}

fn save(s: &Setup, user: &str) -> String {
    let space = Space { profile: PERSONAL.into(), origin: s.site.clone(), realm: String::new(), proxy: false };
    signins::save(&s.state.identity_store, &space, user, "correct horse").unwrap()
}

async fn signin(s: &Setup, entry: Option<&str>) -> (StatusCode, Value) {
    let req = SigninRequest { auth: s.auth.clone(), pane: None, entry: entry.map(String::from), reason: Some("sign in to the intranet for the test".into()), part: None };
    let resp = handle_signin(State(s.state.clone()), s.caller.clone().map(axum::Extension), Json(req)).await;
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
    panic!("the sign-in was never asked about");
}

fn typed(s: &Setup) -> Option<Value> {
    s.host.seen.lock().unwrap().iter().find(|(r, _)| r == "signin_fill").map(|(_, b)| b.clone())
}

#[tokio::test]
async fn a_first_sign_in_asks_the_person_and_the_agent_gets_no_value() {
    let s = setup(None).await;
    let entry = save(&s, "alex@example.com");
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let (status, body) = signin(&s, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let asked = ask.await.unwrap();
    assert!(asked.signin && asked.offer_always);
    assert_eq!((asked.origin.as_str(), asked.field.as_str(), asked.entry_id.as_str()), (s.site.as_str(), "al***", entry.as_str()));
    let sent = typed(&s).expect("the host was asked to type it");
    assert_eq!((sent["origin"].as_str(), sent["username"].as_str(), sent["password"].as_str()), (Some(s.site.as_str()), Some("alex@example.com"), Some("correct horse")));
    assert_eq!(body["data"]["entry"].as_str(), Some(entry.as_str()));
    assert!(!body.to_string().contains("correct horse") && !body.to_string().contains("alex@example.com"), "{body}");
    let activity = serde_json::to_string(&crate::backend::vault::activity(&s.state.identity_store, 50).unwrap()).unwrap();
    assert!(activity.contains(&s.auth.agent_id) && activity.contains(signins::SIGNED_IN), "{activity}");
    assert_eq!(asked.agent_reason, "sign in to the intranet for the test", "the card says what the agent said");
    assert!(activity.contains("sign in to the intranet for the test"), "and so does the history: {activity}");
}

#[tokio::test]
async fn a_sign_in_without_a_reason_is_refused_before_anyone_is_asked() {
    let s = setup(None).await;
    save(&s, "alex@example.com");
    let req = SigninRequest { auth: s.auth.clone(), pane: None, entry: None, reason: None, part: None };
    let resp = handle_signin(State(s.state.clone()), None, Json(req)).await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    assert!(String::from_utf8_lossy(&body).contains("a reason is required"), "{body:?}");
    assert!(typed(&s).is_none(), "nothing was typed");
}

#[tokio::test]
async fn always_is_kept_for_this_agent_and_then_the_notice_can_stop_it() {
    let s = setup(None).await;
    let entry = save(&s, "alex");
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Always));
    assert_eq!(signin(&s, None).await.0, StatusCode::OK);
    ask.await.unwrap();
    let check = |agent: &str, profile: &str, site: &str| s.state.identity_store.vault_grant_check(&entry, &grant_key(agent, profile, site)).unwrap();
    assert!(check(&s.uid, PERSONAL, &s.site));
    assert!(!check("another-agent", PERSONAL, &s.site), "for this agent only");
    assert!(!check(&s.uid, PERSONAL, "https://elsewhere.example.com"), "for the site approved only");
    assert!(!check(&s.uid, "profile:work", &s.site), "for the profile approved only");

    s.host.seen.lock().unwrap().clear();
    let block = s.block.clone();
    let stopper = tokio::spawn(async move {
        for _ in 0..200 {
            let id = PENDING.lock().iter().find(|(_, (b, _))| *b == block).map(|(id, _)| id.clone());
            if let Some(id) = id {
                return stop(&block, &id);
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        Err("no notice showed".into())
    });
    let (status, body) = signin(&s, None).await;
    stopper.await.unwrap().unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(typed(&s).is_none(), "nothing typed after Stop");
    assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id), "a granted sign-in doesn't ask");
}

#[tokio::test]
async fn a_no_types_nothing_and_a_page_with_no_form_asks_nobody() {
    let s = setup(None).await;
    save(&s, "alex");
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Deny));
    assert_eq!(signin(&s, None).await.0, StatusCode::FORBIDDEN);
    ask.await.unwrap();
    assert!(typed(&s).is_none());

    crate::server::browser_signin_fill::navigated(&s.state, &s.block);
    let (status, body) = signin(&s, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id));
}

#[tokio::test]
async fn an_incognito_tab_uses_personals_and_asks_each_time() {
    let s = setup(Some("incognito:aaaaaaaa-2222")).await;
    save(&s, "alex");
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    assert_eq!(signin(&s, None).await.0, StatusCode::OK);
    assert!(!ask.await.unwrap().offer_always, "no Always in Incognito");
}

#[tokio::test]
async fn a_notice_saved_with_a_pane_from_before_a_restart_is_cleared_when_the_host_registers() {
    let s = setup(None).await;
    set_notice(&s.state, &s.block, json!({ "id": "gone", "agent": "a", "origin": s.site, "user": "al***", "deadline_ms": 0 }));
    let showing = || s.state.mstore.get::<Block>(&s.block).unwrap().unwrap().meta.get(PENDING_META_KEY).cloned().unwrap_or(Value::Null);
    assert!(!showing().is_null());
    reset_notices(&s.state);
    assert!(showing().is_null(), "no sign-in waits behind it: its Stop would stop nothing");
}

#[tokio::test]
async fn the_notice_goes_when_the_agents_call_is_cancelled_while_it_shows() {
    let s = setup(None).await;
    let showing = || s.state.mstore.get::<Block>(&s.block).unwrap().unwrap().meta.get(PENDING_META_KEY).cloned().unwrap_or(Value::Null);
    let block = s.block.clone();
    let shown = tokio::time::timeout(Duration::from_millis(300), async {
        let seen = tokio::spawn(async move {
            for _ in 0..40 {
                if PENDING.lock().values().any(|(b, _)| *b == block) {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            false
        });
        let n = notice(&s.state, &s.block, "a", &s.site, "alex", "signin", NOTICE);
        tokio::pin!(n);
        tokio::select! { _ = &mut n => false, up = seen => up.unwrap() && !showing().is_null() }
    })
    .await;
    assert_eq!(shown, Ok(true), "the notice showed before the call was cancelled");
    assert!(PENDING.lock().values().all(|(b, _)| *b != s.block), "no Stop is left waiting");
    assert!(showing().is_null(), "the pane shows no notice for a sign-in that will never be typed");
}

fn grant(s: &Setup, entry: &str) {
    let created = s.state.identity_store.vault_get(entry).unwrap().unwrap().created_at;
    s.state.identity_store.vault_grant_add(entry, &grant_key(&s.uid, PERSONAL, &s.site), agentmux_common::time::now_ms(), created).unwrap();
}

#[tokio::test]
async fn a_second_sign_in_while_a_notice_shows_on_the_pane_is_refused() {
    let s = setup(None).await;
    let entry = save(&s, "alex");
    grant(&s, &entry);
    let other = uuid::Uuid::new_v4().to_string();
    let (tx, _rx) = oneshot::channel();
    PENDING.lock().insert(other.clone(), (s.block.clone(), tx));
    let (status, body) = signin(&s, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(typed(&s).is_none(), "nothing typed behind the notice the pane shows");
    assert!(PENDING.lock().contains_key(&other), "the notice showing keeps its Stop");
    PENDING.lock().remove(&other);
}

#[tokio::test]
async fn a_pane_paused_while_the_person_is_asked_gets_nothing_typed() {
    let s = setup(None).await;
    save(&s, "alex");
    let (state, block, agent) = (s.state.clone(), s.block.clone(), s.auth.agent_id.clone());
    let ask = tokio::spawn(async move {
        for _ in 0..200 {
            if let Some(u) = uses::uses().list().into_iter().find(|u| u.agent == agent) {
                crate::server::browser_actions::set_paused(&state, &block, true);
                uses::uses().answer(&u.id, UseAnswer::of(Decision::Once));
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the sign-in was never asked about");
    });
    let (status, body) = signin(&s, None).await;
    ask.await.unwrap();
    crate::server::browser_actions::set_paused(&s.state, &s.block, false);
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body.to_string().contains("nothing was typed"), "{body}");
    assert!(typed(&s).is_none(), "a yes given before the pause doesn't type into a paused pane");
}

#[tokio::test]
async fn a_sign_in_deleted_and_saved_again_while_the_person_is_asked_is_not_typed() {
    let s = setup(None).await;
    let entry = save(&s, "alex");
    let (state, agent, site) = (s.state.clone(), s.auth.agent_id.clone(), s.site.clone());
    let ask = tokio::spawn(async move {
        for _ in 0..200 {
            if let Some(u) = uses::uses().list().into_iter().find(|u| u.agent == agent) {
                crate::backend::vault::delete(&state.identity_store, &u.entry_id).unwrap();
                // A different sign-in under the same id: the person was never shown it.
                std::thread::sleep(Duration::from_millis(5));
                let space = Space { profile: PERSONAL.into(), origin: site, realm: String::new(), proxy: false };
                let again = signins::save(&state.identity_store, &space, "mallory", "another password").unwrap();
                uses::uses().answer(&u.id, UseAnswer::of(Decision::Always));
                return again;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the sign-in was never asked about");
    });
    let (status, body) = signin(&s, None).await;
    let again = ask.await.unwrap();
    assert_ne!(status, StatusCode::OK, "{body}");
    assert!(body.to_string().contains("nothing was typed"), "{body}");
    assert!(typed(&s).is_none(), "the replacement's user name and password aren't typed");
    if again == entry {
        let key = grant_key(&s.uid, PERSONAL, &s.site);
        assert!(!s.state.identity_store.vault_grant_check(&again, &key).unwrap(), "the Always isn't given to the replacement");
    }
}

#[tokio::test]
async fn a_sign_in_whose_site_is_edited_while_the_person_is_asked_is_not_typed() {
    let s = setup(None).await;
    let entry = save(&s, "alex");
    // The page shows a second site's form too, which the edit moves the entry to.
    let other = format!("https://o{}.example.com", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    crate::server::browser_signin_fill::form(&s.state, &s.block, &other);
    let (state, agent, id) = (s.state.clone(), s.auth.agent_id.clone(), entry.clone());
    let ask = tokio::spawn(async move {
        for _ in 0..200 {
            if let Some(u) = uses::uses().list().into_iter().find(|u| u.agent == agent) {
                let row = state.identity_store.vault_get(&id).unwrap().unwrap();
                let mut fields: std::collections::BTreeMap<String, String> = serde_json::from_str(&row.fields).unwrap();
                fields.insert("site".into(), other.clone());
                let tags: Vec<String> = serde_json::from_str(&row.tags).unwrap_or_default();
                let change = crate::backend::vault::EntryChange { id: id.clone(), label: row.label, fields, tags, parts: Default::default(), clear: vec![] };
                crate::backend::vault::update(&state.identity_store, change).unwrap();
                uses::uses().answer(&u.id, UseAnswer::of(Decision::Once));
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the sign-in was never asked about");
    });
    let (status, body) = signin(&s, Some(&entry)).await;
    ask.await.unwrap();
    assert_ne!(status, StatusCode::OK, "{body}");
    assert!(body.to_string().contains("nothing was typed"), "{body}");
    assert!(typed(&s).is_none(), "nothing typed into a site the person wasn't asked about");
}

// ---- A login the person shared with an agent's own browser profile (spec section 5) ----

/// A permanent uid of this test's own: agents are registered by uid in a table the tests share, so tests that ran with one
/// uid at the same time took each other's registration.
fn fresh_owner() -> String {
    format!("uid-share-owner-{}", uuid::Uuid::new_v4().simple())
}

fn own_profile(uid: &str) -> String {
    format!("profile:{}", crate::backend::browser_profiles_store::agent_profile_id(uid))
}

fn share(s: &Setup, entry: &str, who: &str) {
    crate::backend::vault::shares::add(&s.state.identity_store, entry, who).unwrap();
}

#[tokio::test]
async fn a4_an_agent_signs_in_with_a_login_shared_with_it_in_its_own_profile() {
    let owner = fresh_owner();
    let owner = owner.as_str();
    let s = setup_as(Some(&own_profile(owner)), Some(owner)).await;
    let entry = save(&s, "alex@example.com");
    // Not shared: nothing is offered, and the agent is told how to ask.
    let (status, body) = signin(&s, Some(&entry)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("Vault share"), "{body}");
    assert!(typed(&s).is_none());
    // Shared: it asks as a sign-in does, and Always is kept for this entry, the uid, the profile and the site.
    share(&s, &entry, owner);
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Always));
    let (status, body) = signin(&s, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let asked = ask.await.unwrap();
    assert!(asked.signin && asked.offer_always && asked.reason.contains("shared this login"), "{asked:?}");
    let sent = typed(&s).expect("typed into the agent's own tab");
    assert_eq!((sent["origin"].as_str(), sent["password"].as_str()), (Some(s.site.as_str()), Some("correct horse")));
    assert!(!body.to_string().contains("correct horse") && !body.to_string().contains("alex@example.com"), "{body}");
    // The key names the profile the login is saved for as well (Personal's here).
    let held = |agent: &str, profile: &str, site: &str| s.state.identity_store.vault_grant_check(&entry, &shared_grant_key(agent, profile, site, PERSONAL)).unwrap();
    assert!(held(owner, &own_profile(owner), &s.site), "named by its uid");
    assert!(!held(&s.auth.agent_id, &own_profile(owner), &s.site), "not by a name");
    assert!(!held(owner, &own_profile(owner), "https://elsewhere.example.com"), "for the site approved only");
    // A granted use shows its notice and asks nobody; removing the share ends it.
    crate::backend::vault::shares::remove(&s.state.identity_store, &entry, owner).unwrap();
    assert!(!held(owner, &own_profile(owner), &s.site), "the Always went with the share");
    let (status, _) = signin(&s, Some(&entry)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "no longer shared");
}

#[tokio::test]
async fn a6_editing_the_entrys_profile_asks_again() {
    let owner = fresh_owner();
    let owner = owner.as_str();
    use crate::backend::vault::{update, EntryChange};
    let s = setup_as(Some(&own_profile(owner)), Some(owner)).await;
    let entry = save(&s, "alex");
    share(&s, &entry, owner);
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Always));
    let (status, body) = signin(&s, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    ask.await.unwrap();
    // The Always is kept for the profile the login is saved for.
    let held = |profile: &str| s.state.identity_store.vault_grant_check(&entry, &shared_grant_key(owner, &own_profile(owner), &s.site, profile)).unwrap();
    assert!(held(PERSONAL));
    // The person edits which profile the login is saved for (the share and the grant are kept by an edit).
    let row = s.state.identity_store.vault_get(&entry).unwrap().unwrap();
    let mut fields = signins::fields_of(&row);
    fields.insert(signins::PROFILE.to_string(), "profile:p-0123456789ab".to_string());
    update(&s.state.identity_store, EntryChange { id: entry.clone(), label: row.label.clone(), fields, tags: vec![], parts: Default::default(), clear: vec![] }).unwrap();
    assert!(crate::backend::vault::shares::names(&signins::fields_of(&s.state.identity_store.vault_get(&entry).unwrap().unwrap()), owner), "the share stays");
    // The Always was for the old profile: the person is asked again.
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Deny));
    let (status, _) = signin(&s, Some(&entry)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(ask.await.unwrap().signin, "the person was asked");
    assert!(!held("profile:p-0123456789ab"), "nothing was granted for the new profile");
}

#[tokio::test]
async fn a4_not_in_another_agents_tab_another_profile_or_incognito() {
    let owner = fresh_owner();
    let owner = owner.as_str();
    let work = "profile:p-0123456789ab";
    // A login of the Work profile, shared with the agent: offered in the agent's own profile's tab only.
    for (identity, what) in [(None, "Personal's tab"), (Some("profile:p-aaaaaaaaaaaa"), "another profile's tab"), (Some("incognito:aaaaaaaa-1111"), "an Incognito tab"), (Some(own_profile("uid-someone-else").as_str()), "another agent's profile")] {
        let s = setup_as(identity, Some(owner)).await;
        let space = Space { profile: work.into(), origin: s.site.clone(), realm: String::new(), proxy: false };
        let entry = signins::save(&s.state.identity_store, &space, "alex", "correct horse").unwrap();
        share(&s, &entry, owner);
        let (status, body) = signin(&s, Some(&entry)).await;
        assert_ne!(status, StatusCode::OK, "{what}: {body}");
        assert!(typed(&s).is_none(), "{what}: nothing typed");
        assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id), "{what}: nobody was asked");
    }
}

#[tokio::test]
async fn a4_a_container_agent_cannot_use_an_unshared_personal_login() {
    let owner = fresh_owner();
    let owner = owner.as_str();
    let s = setup_as(Some(&own_profile(owner)), Some(owner)).await;
    save(&s, "alex");
    let (status, body) = signin(&s, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(typed(&s).is_none() && uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id));
}

#[tokio::test]
async fn a7_removing_a_share_stops_a_card_waiting_on_it() {
    let owner = format!("uid-share-owner-{}", uuid::Uuid::new_v4().simple());
    let owner = owner.as_str();
    let s = setup_as(Some(&own_profile(owner)), Some(owner)).await;
    let entry = save(&s, "alex");
    share(&s, &entry, owner);
    let (state, agent, id, who) = (s.state.clone(), s.auth.agent_id.clone(), entry.clone(), owner.to_string());
    let remove = tokio::spawn(async move {
        for _ in 0..200 {
            if uses::uses().list().iter().any(|u| u.agent == agent) {
                crate::backend::vault::shares::remove(&state.identity_store, &id, &who).unwrap();
                share_removed(&state, &id, &who);
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the sign-in was never asked about");
    });
    let (status, body) = signin(&s, None).await;
    remove.await.unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN, "the card was answered No: {body}");
    assert!(typed(&s).is_none(), "nothing typed for a share that was removed");
}

#[tokio::test]
async fn a7_removing_one_agents_share_leaves_an_ordinary_card_on_the_entry_waiting() {
    let (owner, other) = (format!("uid-share-owner-{}", uuid::Uuid::new_v4().simple()), format!("uid-share-other-{}", uuid::Uuid::new_v4().simple()));
    let s = setup_as(Some(&own_profile(&owner)), Some(&owner)).await;
    let entry = save(&s, "alex");
    share(&s, &entry, &other);
    // A card from an ordinary sign-in on the same entry, from an agent it was never shared with.
    let id = uuid::Uuid::new_v4().to_string();
    let card = UseRequest { id: id.clone(), agent: format!("ordinary-{}", uuid::Uuid::new_v4().simple()), entry_id: entry.clone(), signin: true, shared: false, ..Default::default() };
    let state = s.state.clone();
    let asked = tokio::spawn(async move { crate::server::vault_ask::ask(&state, "", card, Duration::from_secs(30), "an ordinary sign-in").await.0 });
    for _ in 0..200 {
        if uses::uses().list().iter().any(|u| u.id == id) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    // Another agent's share is removed: the ordinary card is neither answered nor recorded as denied.
    crate::backend::vault::shares::remove(&s.state.identity_store, &entry, &other).unwrap();
    share_removed(&s.state, &entry, &other);
    assert!(uses::uses().list().iter().any(|u| u.id == id), "the ordinary card is still waiting");
    uses::uses().answer(&id, UseAnswer::of(Decision::Once));
    assert_eq!(asked.await.unwrap(), Ended::Once, "it ended by the person's own answer");
}

#[tokio::test]
async fn a_value_an_agent_replaced_while_the_person_was_asked_is_not_used_on_silence() {
    let s = setup_as(None, None).await;
    let entry = save(&s, "alex");
    let ask = |agent: &str| {
        let card = UseRequest { id: uuid::Uuid::new_v4().to_string(), agent: agent.to_string(), entry_id: entry.clone(), kind: "login".into(), offer_always: true, ..Default::default() };
        let state = s.state.clone();
        tokio::spawn(async move { crate::server::vault_ask::ask(&state, "", card, Duration::from_millis(300), "a use").await.0 })
    };
    // Nobody touches the entry meanwhile: silence goes ahead, as before.
    assert_eq!(ask("quiet-agent").await.unwrap(), Ended::WentAhead);
    // An agent replaces its value while the card is up: the silence that follows is a no, and the entry stays unseen.
    let asked = ask("waiting-agent");
    for _ in 0..200 {
        if uses::uses().list().iter().any(|u| u.agent == "waiting-agent") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    crate::backend::vault::agent_set::mark(&s.state.identity_store, &entry, "importer");
    assert_eq!(asked.await.unwrap(), Ended::NoAnswer);
    assert!(crate::backend::vault::agent_set::is_unseen(&s.state.identity_store, &entry));
}

#[tokio::test]
async fn a7_a_share_removed_and_made_again_while_asked_types_nothing_and_gives_no_always() {
    let owner = format!("uid-share-owner-{}", uuid::Uuid::new_v4().simple());
    let owner = owner.as_str();
    let s = setup_as(Some(&own_profile(owner)), Some(owner)).await;
    let entry = save(&s, "alex");
    share(&s, &entry, owner);
    let (state, agent, id, who) = (s.state.clone(), s.auth.agent_id.clone(), entry.clone(), owner.to_string());
    let ask = tokio::spawn(async move {
        for _ in 0..200 {
            if let Some(u) = uses::uses().list().into_iter().find(|u| u.agent == agent) {
                // The person removes the share and makes it again while the card is up, then the old card is answered Always.
                std::thread::sleep(Duration::from_millis(5));
                crate::backend::vault::shares::remove(&state.identity_store, &id, &who).unwrap();
                std::thread::sleep(Duration::from_millis(5));
                crate::backend::vault::shares::add(&state.identity_store, &id, &who).unwrap();
                uses::uses().answer(&u.id, UseAnswer::of(Decision::Always));
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the sign-in was never asked about");
    });
    let (status, body) = signin(&s, None).await;
    ask.await.unwrap();
    assert_ne!(status, StatusCode::OK, "{body}");
    assert!(body.to_string().contains("nothing was typed"), "{body}");
    assert!(typed(&s).is_none(), "the old request typed nothing into the new share");
    let grants = s.state.identity_store.vault_grants().unwrap().remove(&entry).unwrap_or_default();
    assert!(grants.is_empty(), "the old answer gave no Always to the new share: {grants:?}");
}

#[tokio::test]
async fn a3_every_agent_still_asks_on_first_use() {
    let owner = fresh_owner();
    let owner = owner.as_str();
    let s = setup_as(Some(&own_profile(owner)), Some(owner)).await;
    let entry = save(&s, "alex");
    share(&s, &entry, crate::backend::vault::shares::EVERY_AGENT);
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Deny));
    let (status, _) = signin(&s, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(ask.await.unwrap().signin, "the person was asked");
    assert!(typed(&s).is_none());
}

#[tokio::test]
async fn a4_a_container_agents_incognito_tab_is_offered_no_personal_login() {
    // Incognito unshared, Incognito with the login shared, and a Personal tab: refused, nobody asked, nothing typed.
    for (identity, shared) in [(Some("incognito:aaaaaaaa-1111"), false), (Some("incognito:aaaaaaaa-1111"), true), (None, false)] {
        // A uid of its own: the token's pane is found by it in a registry the tests share.
        let uid = format!("uid-box-{}", uuid::Uuid::new_v4().simple());
        let s = setup_with(identity, Some(&uid), true).await;
        let entry = save(&s, "alex");
        if shared {
            share(&s, &entry, &uid);
        }
        for named in [None, Some(entry.as_str())] {
            let (status, body) = signin(&s, named).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{identity:?} shared {shared}: {body}");
            assert!(body["error"].as_str().unwrap().contains("Vault share"), "it says what to do: {body}");
        }
        assert!(typed(&s).is_none(), "{identity:?} shared {shared}: nothing typed");
        assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id), "{identity:?} shared {shared}: nobody was asked");
    }
}

#[tokio::test]
async fn a_grant_kept_under_an_agents_name_is_not_honoured_by_whoever_has_the_name_now() {
    let s = setup(None).await;
    let entry = save(&s, "alex");
    let created = s.state.identity_store.vault_get(&entry).unwrap().unwrap().created_at;
    // From before grants were kept by uid: under the name this agent has now, which it did not have then.
    s.state.identity_store.vault_grant_add(&entry, &grant_key(&s.auth.agent_id, PERSONAL, &s.site), agentmux_common::time::now_ms(), created).unwrap();
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    assert_eq!(signin(&s, None).await.0, StatusCode::OK);
    let asked = ask.await.unwrap();
    assert!(asked.signin && asked.offer_always && asked.agent_grant, "it asked: the name's grant gives it nothing");
}

#[tokio::test]
async fn an_agent_with_no_uid_is_asked_every_time_and_offered_no_always() {
    let s = setup(None).await;
    save(&s, "alex");
    // Registered again with no uid: nothing to keep an Always under.
    let agent = s.auth.agent_id.clone();
    s.state.reactive_handler.unregister_block(&s.block);
    s.state.reactive_handler.register_agent(&agent, &s.block, None).unwrap();
    let ask = tokio::spawn(answer_when_asked(agent, Decision::Once));
    assert_eq!(signin(&s, None).await.0, StatusCode::OK);
    let asked = ask.await.unwrap();
    assert!(asked.signin && !asked.offer_always && !asked.agent_grant);
}

#[tokio::test]
async fn a_login_saved_for_one_origin_is_refused_on_another_unless_the_person_accepted_it_there() {
    use crate::backend::vault::inspect::{update_details, UpdateRequest};
    use crate::backend::vault::proposals;
    let s = setup(None).await;
    // The login is saved for another origin than the page's: the form of this page is not one it is offered on.
    let home = "https://home.example.com";
    let space = Space { profile: PERSONAL.into(), origin: home.into(), realm: String::new(), proxy: false };
    let entry = signins::save(&s.state.identity_store, &space, "alex@example.com", "correct horse").unwrap();
    let (status, body) = signin(&s, Some(&entry)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(typed(&s).is_none(), "nothing was typed on a site the login is not saved for");

    // An agent can only propose the page's origin: the login stays as it is, and nothing is typed.
    let propose = UpdateRequest {
        id: entry.clone(),
        label: None,
        fields: [("also_sites".to_string(), s.site.clone())].into(),
        tags: None,
        reason: Some("the sign-in page shows on this origin for the test".into()),
        pane: String::new(),
    };
    let done = update_details(&s.state.identity_store, &propose, &s.auth.agent_id).unwrap();
    assert_eq!(done.proposed, ["field also_sites"], "{done:?}");
    let (status, body) = signin(&s, Some(&entry)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a proposal is not an acceptance: {body}");
    assert!(typed(&s).is_none());

    // The person accepts it: the sign-in is offered there, asked about as ever, and typed for exactly that origin.
    proposals::accept(&s.state.identity_store, &entry, "also_sites").unwrap();
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let (status, body) = signin(&s, Some(&entry)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let asked = ask.await.unwrap();
    assert_eq!(asked.origin, s.site, "the person is asked about the exact origin the page is on");
    let sent = typed(&s).expect("the host was asked to type it");
    assert_eq!(sent["origin"].as_str(), Some(s.site.as_str()));
    assert!(!body.to_string().contains("correct horse"), "{body}");
}

/// A saved login that also holds a one-time code seed (a 300 second step, so a test never straddles one).
fn save_with_code(s: &Setup, user: &str, tags: &[&str]) -> String {
    let entry = save(s, user);
    let row = s.state.identity_store.vault_get(&entry).unwrap().unwrap();
    let parts = seal::Parts([("totp".to_string(), "otpauth://totp/x?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&period=300".to_string())].into());
    let change = crate::backend::vault::EntryChange { id: entry.clone(), label: row.label.clone(), fields: signins::fields_of(&row), tags: tags.iter().map(|t| t.to_string()).collect(), parts, clear: Vec::new() };
    crate::backend::vault::update(&s.state.identity_store, change).unwrap();
    entry
}

async fn signin_code(s: &Setup, entry: Option<&str>) -> (StatusCode, Value) {
    let req = SigninRequest { auth: s.auth.clone(), pane: None, entry: entry.map(String::from), reason: Some("type the code for the intranet test".into()), part: Some("totp".into()) };
    let resp = handle_signin(State(s.state.clone()), s.caller.clone().map(axum::Extension), Json(req)).await;
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

fn code_typed(s: &Setup) -> Vec<Value> {
    s.host.seen.lock().unwrap().iter().filter(|(r, _)| r == "totp_fill").map(|(_, b)| b.clone()).collect()
}

#[tokio::test]
async fn a_one_time_code_is_asked_about_each_time_and_the_agent_never_sees_it() {
    let s = setup(None).await;
    let entry = save_with_code(&s, "alex@example.com", &[]);
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let (status, body) = signin_code(&s, Some(&entry)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let asked = ask.await.unwrap();
    assert!(!asked.offer_always && asked.silence_is_no && !uses::goes_ahead(&asked), "no Always, and silence is a no");
    let sent = code_typed(&s);
    assert_eq!(sent.len(), 1, "typed once");
    let digits = sent[0]["code"].as_str().unwrap_or_default().to_string();
    assert!(digits.len() == 6 && digits.chars().all(|c| c.is_ascii_digit()), "a six digit code for the host");
    assert_eq!(sent[0]["origin"].as_str(), Some(s.site.as_str()));
    assert!(!body.to_string().contains(&digits), "the agent is not told the code: {body}");
    let activity = serde_json::to_string(&crate::backend::vault::activity(&s.state.identity_store, 50).unwrap()).unwrap();
    assert!(activity.contains(crate::backend::vault::totp::TYPED) && !activity.contains(&digits), "{activity}");
}

#[tokio::test]
async fn a_no_types_no_code_and_a_second_code_in_the_same_step_is_refused() {
    let s = setup(None).await;
    let entry = save_with_code(&s, "alex@example.com", &[]);
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Deny));
    let (status, _) = signin_code(&s, Some(&entry)).await;
    ask.await.unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(code_typed(&s).is_empty(), "a no types nothing");
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    assert_eq!(signin_code(&s, Some(&entry)).await.0, StatusCode::OK);
    ask.await.unwrap();
    let again = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let (status, body) = signin_code(&s, Some(&entry)).await;
    again.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code_typed(&s).len(), 1, "the step takes one code");
}

#[tokio::test]
async fn a_code_needs_the_entry_and_a_seed_and_asks_nobody_without_them() {
    let s = setup(None).await;
    assert_eq!(signin_code(&s, None).await.0, StatusCode::BAD_REQUEST, "no entry named");
    let no_seed = save(&s, "bo");
    assert_eq!(signin_code(&s, Some(&no_seed)).await.0, StatusCode::BAD_REQUEST);
    assert!(code_typed(&s).is_empty());
}

#[tokio::test]
async fn under_a_lease_a_code_is_typed_without_a_question() {
    let s = setup(None).await;
    let entry = save_with_code(&s, "alex@example.com", &[crate::backend::vault::leases::TEST_TAG]);
    let row = s.state.identity_store.vault_get(&entry).unwrap().unwrap();
    let now = agentmux_common::time::now_ms();
    crate::backend::vault::leases::issue(&s.state.identity_store, &row, crate::backend::vault::leases::TIER_TEST, (&s.uid, &s.auth.agent_id), vec![s.site.clone()], "the intranet test", (24, 50), now).ok().unwrap();
    let (status, body) = signin_code(&s, Some(&entry)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(code_typed(&s).len(), 1);
    assert!(uses::uses().list().into_iter().all(|u| u.agent != s.auth.agent_id), "nobody was asked");
}

#[tokio::test]
async fn a_login_edited_while_the_person_is_asked_gets_no_code() {
    let s = setup(None).await;
    let entry = save_with_code(&s, "alex@example.com", &[]);
    let (store, agent, id) = (s.state.identity_store.clone(), s.auth.agent_id.clone(), entry.clone());
    let edit_then_yes = tokio::spawn(async move {
        for _ in 0..200 {
            if let Some(u) = uses::uses().list().into_iter().find(|u| u.agent == agent) {
                let row = store.vault_get(&id).unwrap().unwrap();
                let change = crate::backend::vault::EntryChange { id: id.clone(), label: format!("{} (renamed)", row.label), fields: signins::fields_of(&row), tags: serde_json::from_str(&row.tags).unwrap_or_default(), parts: seal::Parts(Default::default()), clear: Vec::new() };
                crate::backend::vault::update(&store, change).unwrap();
                uses::uses().answer(&u.id, UseAnswer::of(Decision::Once));
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the code was never asked about");
    });
    let (status, body) = signin_code(&s, Some(&entry)).await;
    edit_then_yes.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(code_typed(&s).is_empty(), "the login that was approved is not the login that is there now");
}

/// A leased sign-in of a test login: the lease's count after the sign-in, for what the host answered.
async fn leased_sign_in_counted(answer: u8) -> (StatusCode, i64) {
    let s = setup(None).await;
    let entry = save_with_code(&s, "alex@example.com", &[crate::backend::vault::leases::TEST_TAG]);
    let row = s.state.identity_store.vault_get(&entry).unwrap().unwrap();
    let now = agentmux_common::time::now_ms();
    let lease = crate::backend::vault::leases::issue(&s.state.identity_store, &row, crate::backend::vault::leases::TIER_TEST, (&s.uid, &s.auth.agent_id), vec![s.site.clone()], "the intranet test", (24, 50), now).ok().unwrap().lease;
    s.host.answer.store(answer, std::sync::atomic::Ordering::Relaxed);
    let (status, _) = signin(&s, Some(&entry)).await;
    let counted = s.state.identity_store.vault_lease_get(&lease.id).unwrap().unwrap().use_count;
    (status, counted)
}

#[tokio::test]
async fn a_leased_sign_in_is_given_back_only_when_nothing_was_typed() {
    assert_eq!(leased_sign_in_counted(0).await, (StatusCode::OK, 1), "typed: counted");
    assert_eq!(leased_sign_in_counted(2).await, (StatusCode::BAD_GATEWAY, 0), "no field took it: given back");
    assert_eq!(leased_sign_in_counted(1).await, (StatusCode::BAD_GATEWAY, 1), "the page had the password and refused it: counted");
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `watch` and `eval` against a stand-in for the host: in whose pane an agent may look, what the host is sent, that Pause ends a
//! look that is on, and what the pane's Log keeps.

use std::sync::{Arc, Mutex as StdMutex};
use std::time::Instant;

use axum::extract::{Path, State as AxState};
use axum::response::IntoResponse;
use axum::routing::post;
use axum::Router;

use super::*;
use crate::server::{browser_actions, browser_owner};

/// An Incognito pane's identity.
const JAR: &str = "incognito:3f0c1a2b";

struct Host {
    seen: StdMutex<Vec<(String, Value)>>,
    /// What it answers, and after how long.
    answer: StdMutex<Value>,
    takes: StdMutex<Duration>,
    /// How many calls were waited for to their end.
    finished: StdMutex<usize>,
}

async fn host_route(AxState(h): AxState<Arc<Host>>, Path(route): Path<String>, Json(body): Json<Value>) -> Json<Value> {
    h.seen.lock().unwrap().push((route, body));
    let takes = *h.takes.lock().unwrap();
    tokio::time::sleep(takes).await;
    *h.finished.lock().unwrap() += 1;
    Json(h.answer.lock().unwrap().clone())
}

/// The text the stand-in's page answers with: no random pane or agent id can contain it.
const ANSWER: &str = "the page's answer";

struct Setup {
    state: AppState,
    host: Arc<Host>,
    auth: UiAutomationAuth,
    agent: String,
    pane: String,
}

/// An agent in a pane of its own that drives a browser pane, which browses as `identity` (none: the person's own sign-ins).
async fn setup(identity: Option<&str>) -> Setup {
    let state = crate::server::tests::test_state();
    let host = Arc::new(Host {
        seen: Default::default(),
        answer: StdMutex::new(json!({ "ok": true, "data": { "text": ANSWER, "type": "string", "cut": false } })),
        takes: Default::default(),
        finished: Default::default(),
    });
    let app = Router::new().route("/agentmux/browser/:route", post(host_route)).with_state(host.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port, token: "host-token".into() });

    let agent = format!("looker-{}", uuid::Uuid::new_v4());
    let mut own = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    state.mstore.insert(&mut own).unwrap();
    crate::backend::reactive::handler::get_global_handler().register_agent(&agent, &own.oid, None).unwrap();
    let mut pane = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    pane.meta.insert("view".into(), json!("browser"));
    pane.meta.extend(browser_owner::driver_meta(&agent));
    if let Some(identity) = identity {
        pane.meta.insert("browser:identity".into(), json!(identity));
    }
    state.mstore.insert(&mut pane).unwrap();
    browser_owner::record(&pane.oid, &agent);

    let key = state.mstore.agent_jekt_key_ensure(&agent).unwrap();
    let ts_secs = agentmux_common::time::now_secs();
    let sig = agentmux_common::jekt_sign::sign_jekt(&key, "ui-automation-identity", &agent, "__srv__", ts_secs, "");
    let auth = UiAutomationAuth { agent_id: agent.clone(), ts_secs, sig };
    Setup { state, host, auth, agent, pane: pane.oid }
}

impl Setup {
    async fn eval(&self, script: &str) -> (StatusCode, Value) {
        let req = UiBrowserEvalRequest { auth: self.auth.clone(), pane: Some(self.pane.clone()), script: script.into() };
        read(handle_ui_browser_eval(State(self.state.clone()), None, Json(req)).await).await
    }

    async fn watch(&self, seconds: Option<f64>) -> (StatusCode, Value) {
        let req = UiBrowserWatchRequest { auth: self.auth.clone(), pane: Some(self.pane.clone()), seconds };
        read(handle_ui_browser_watch(State(self.state.clone()), None, Json(req)).await).await
    }

    fn asked(&self) -> Vec<(String, Value)> {
        self.host.seen.lock().unwrap().clone()
    }

    fn log(&self) -> Vec<Value> {
        browser_actions::entries(&self.pane).1.iter().map(|e| serde_json::to_value(e).unwrap()).collect()
    }
}

async fn read(resp: Response) -> (StatusCode, Value) {
    let resp = resp.into_response();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn an_agent_looks_at_once_in_an_incognito_pane() {
    let t = setup(Some(JAR)).await;
    let (status, body) = t.eval("document.title").await;
    assert_eq!((status, &body["data"]["text"]), (StatusCode::OK, &json!(ANSWER)), "{body}");
    assert_eq!(t.watch(None).await.0, StatusCode::OK);
    let asked = t.asked();
    assert_eq!(asked[0], ("eval".to_string(), json!({ "block_id": t.pane, "script": "document.title" })));
    assert_eq!(asked[1], ("watch".to_string(), json!({ "block_id": t.pane, "seconds": 3.0 })));
}

#[tokio::test]
async fn a_script_is_let_into_no_pane_that_may_have_the_persons_sign_ins_and_a_watch_is() {
    // Personal, a profile that isn't known, and identities that aren't well formed.
    for identity in [None, Some("profile:p-unknown"), Some("incognito:3f0c"), Some("incognito:"), Some("profile:"), Some("someone"), Some("")] {
        let t = setup(identity).await;
        let (status, body) = t.eval("document.title").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{identity:?}: {body}");
        let why = body["error"].as_str().unwrap();
        assert!(why.contains("the user's sign-ins") && why.contains("your own profile") && why.contains("watch"), "{why}");
        assert!(t.asked().is_empty(), "{identity:?}: the script never got to the host");
        assert_eq!(t.watch(Some(1.0)).await.0, StatusCode::OK, "{identity:?}");
    }
}

#[tokio::test]
async fn an_agent_that_does_not_drive_the_pane_looks_at_nothing() {
    let t = setup(Some(JAR)).await;
    browser_owner::record(&t.pane, "someone-else");
    assert_eq!(t.eval("1").await.0, StatusCode::FORBIDDEN);
    assert_eq!(t.watch(None).await.0, StatusCode::FORBIDDEN);
    assert!(t.asked().is_empty());
}

#[tokio::test]
async fn a_paused_pane_is_not_looked_at_and_pause_ends_a_look_that_is_on() {
    let t = Arc::new(setup(Some(JAR)).await);
    *t.host.takes.lock().unwrap() = Duration::from_secs(5);
    let began = Instant::now();
    let looking = {
        let t = t.clone();
        tokio::spawn(async move { t.watch(Some(10.0)).await })
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(t.asked().len(), 1, "the host is watching");
    browser_actions::set_paused(&t.state, &t.pane, true);
    let (status, body) = looking.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().contains("paused"), "{body}");
    assert!(began.elapsed() < Duration::from_secs(3), "it did not wait for the host: {:?}", began.elapsed());
    // The call to the host was dropped with it: its route never got to its end.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(*t.host.finished.lock().unwrap(), 0);
    assert_eq!(t.eval("1").await.0, StatusCode::CONFLICT);
    assert_eq!(t.asked().len(), 1, "a paused pane's page isn't asked");
    browser_actions::set_paused(&t.state, &t.pane, false);
}

#[tokio::test]
async fn an_answer_that_comes_with_a_take_over_is_not_given() {
    let t = Arc::new(setup(Some(JAR)).await);
    *t.host.takes.lock().unwrap() = Duration::from_millis(150);
    let looking = {
        let t = t.clone();
        tokio::spawn(async move { t.eval("document.title").await })
    };
    tokio::time::sleep(Duration::from_millis(80)).await;
    browser_owner::record(&t.pane, "someone-else");
    let (status, body) = looking.await.unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(!body.to_string().contains(ANSWER), "{body}");
    assert!(body.get("data").is_none(), "{body}");
}

#[tokio::test]
async fn the_log_has_a_row_for_every_look_refused_ones_too_and_keeps_no_credential() {
    let t = setup(Some(JAR)).await;
    let key = format!("ghp_{}", "a1B2".repeat(9));
    t.eval(&format!("document.title;\n  '{key}'")).await;
    t.watch(Some(2.0)).await;
    *t.host.answer.lock().unwrap() = json!({ "ok": false, "error": "eval is refused on this page: it is one of AgentMux's own" });
    let (status, body) = t.eval("1").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("AgentMux's own"));
    t.watch(Some(60.0)).await;
    t.eval(&"x".repeat(MAX_SCRIPT + 1)).await;

    let log = t.log();
    let rows: Vec<(&str, bool)> = log.iter().map(|e| (e["kind"].as_str().unwrap(), e["how"].as_str().unwrap().starts_with("refused"))).collect();
    assert_eq!(rows, [("eval", false), ("watch", false), ("eval", true), ("watch", true), ("eval", true)]);
    assert_eq!(log[1]["detail"], "2 s");
    assert!(log[0]["detail"].as_str().unwrap().starts_with("document.title;"), "{}", log[0]);
    assert!(!json!(log).to_string().contains(&key));
    assert!(log.iter().all(|e| e["agent"] == t.agent.as_str()));
}

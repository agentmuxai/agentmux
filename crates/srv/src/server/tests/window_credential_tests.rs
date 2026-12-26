// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::server::build_router;
use crate::server::tests::test_state;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;

fn held() -> Credentials {
    Credentials { window: "window-key".to_string(), client: Some("client-key".to_string()) }
}

#[test]
fn the_window_credential_is_admitted_on_the_service_route_and_nowhere_else() {
    let held = held();
    assert_eq!(admits_with(&held, "window-key", "/agentmux/service"), Some(Credential::Window));
    assert_eq!(admits_with(&held, "window-key", "/api/v1/move-in/undo"), Some(Credential::Window));
    assert_eq!(admits_with(&held, "window-key", "/api/v1/agent/move-in"), None, "the agent tool's route is not the pane's");
    for path in ["/ws", "/agentmux/discovery", "/agentmux/reactive/inject", "/api/v1/agents"] {
        assert_eq!(admits_with(&held, "window-key", path), None, "{path}");
    }
}

#[test]
fn the_client_credential_is_admitted_on_the_websocket_route_and_nowhere_else() {
    let held = held();
    assert_eq!(admits_with(&held, "client-key", "/ws"), Some(Credential::Client));
    for path in ["/agentmux/service", "/agentmux/discovery", "/api/v1/agents"] {
        assert_eq!(admits_with(&held, "client-key", path), None, "{path}");
    }
}

#[test]
fn a_credential_that_is_not_held_is_admitted_nowhere() {
    let held = held();
    for presented in ["", "window-ke", "window-key ", "other", "client-key-"] {
        for path in ["/ws", "/agentmux/service"] {
            assert_eq!(admits_with(&held, presented, path), None, "{presented:?} on {path}");
        }
    }
    // With no client credential given, nothing is the client's.
    let without = Credentials { window: "window-key".to_string(), client: None };
    assert_eq!(admits_with(&without, "", "/ws"), None);
    assert_eq!(admits_with(&without, "client-key", "/ws"), None);
}

#[test]
fn the_window_credential_is_made_once_per_start_and_is_long() {
    assert_eq!(window_key(), window_key());
    assert!(window_key().len() >= 64, "{}", window_key().len());
    assert_ne!(window_key(), "test-secret-key");
}

async fn status_of(method: &str, uri: &str, key: &str, body: &str) -> StatusCode {
    let req = Request::builder()
        .uri(uri)
        .method(method)
        .header("X-AuthKey", key)
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    build_router(test_state()).oneshot(req).await.unwrap().status()
}

const CALL: &str = r#"{"service":"client","method":"GetClientData"}"#;

#[tokio::test]
async fn the_service_route_takes_the_window_credential_and_the_instance_key() {
    assert_eq!(status_of("POST", "/agentmux/service", window_key(), CALL).await, StatusCode::OK);
    assert_eq!(status_of("POST", "/agentmux/service", "test-secret-key", CALL).await, StatusCode::OK);
    assert_eq!(status_of("POST", "/agentmux/service", "not-a-key", CALL).await, StatusCode::UNAUTHORIZED);
}

async fn answer_of(key: &str, body: &str) -> serde_json::Value {
    let req = Request::builder()
        .uri("/agentmux/service")
        .method("POST")
        .header("X-AuthKey", key)
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = build_router(test_state()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    serde_json::from_slice(&axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap()
}

const HOST_SECRET: &str = "test-host-reg-secret";

#[tokio::test]
async fn the_host_secret_opens_the_service_route_for_the_methods_the_host_calls_and_no_other() {
    assert_eq!(answer_of(HOST_SECRET, CALL).await["success"], true, "a method the host calls");
    let unlisted = r#"{"service":"window","method":"AMethodNoListNames","args":[]}"#;
    let other = answer_of(HOST_SECRET, unlisted).await;
    assert_ne!(other["success"], true);
    assert!(other["error"].as_str().unwrap_or("").starts_with("FORBIDDEN"), "{other}");
    // The window's own credential is not refused it (the method is simply unknown), so the refusal is the host's alone.
    let window = answer_of(window_key(), unlisted).await;
    assert!(!window["error"].as_str().unwrap_or("").starts_with("FORBIDDEN"), "{window}");
}

#[tokio::test]
async fn the_host_secret_opens_no_other_route() {
    assert_eq!(status_of("GET", "/agentmux/discovery", HOST_SECRET, "").await, StatusCode::UNAUTHORIZED);
    assert_eq!(status_of("GET", "/ws", HOST_SECRET, "").await, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_window_credential_opens_no_other_route() {
    assert_eq!(status_of("GET", "/agentmux/discovery", "test-secret-key", "").await, StatusCode::OK);
    assert_eq!(status_of("GET", "/agentmux/discovery", window_key(), "").await, StatusCode::UNAUTHORIZED);
    assert_eq!(status_of("GET", "/ws", window_key(), "").await, StatusCode::UNAUTHORIZED);
}

#[test]
fn the_host_version_is_kept_when_it_is_a_plain_version_and_forgotten_when_a_registration_gives_none() {
    let slot = Mutex::new(None);
    let kept = |slot: &Mutex<Option<String>>| slot.lock().unwrap().clone();
    note_version_in(&slot, Some(&serde_json::json!("0.60.78")));
    assert_eq!(kept(&slot).as_deref(), Some("0.60.78"));
    note_version_in(&slot, None);
    assert_eq!(kept(&slot), None, "a registration with none replaces the last");
    for odd in [serde_json::json!(""), serde_json::json!(60), serde_json::json!("a b"), serde_json::json!("x".repeat(65)), serde_json::json!(["0.60.78"])] {
        note_version_in(&slot, Some(&serde_json::json!("0.60.78")));
        note_version_in(&slot, Some(&odd));
        assert_eq!(kept(&slot), None, "{odd}");
    }
}

fn uri(text: &str) -> axum::http::Uri {
    text.parse().unwrap()
}

fn empty() -> Tickets {
    Tickets { held: Vec::new() }
}

#[test]
fn a_ticket_opens_one_connection_and_is_used_up() {
    let now = Instant::now();
    let mut tickets = empty();
    let ticket = tickets.issue(now);
    assert!(tickets.redeem(&ticket, now));
    assert!(!tickets.redeem(&ticket, now), "a second use");
}

#[test]
fn a_ticket_that_was_never_issued_or_has_expired_opens_nothing() {
    let now = Instant::now();
    let mut tickets = empty();
    assert!(!tickets.redeem("", now));
    assert!(!tickets.redeem("never-issued", now));
    let ticket = tickets.issue(now);
    assert!(!tickets.redeem(&ticket, now + TICKET_LIFETIME + Duration::from_secs(1)));
    // Expiry used it up too.
    assert!(!tickets.redeem(&ticket, now));
}

#[test]
fn only_so_many_tickets_wait_and_the_oldest_goes_first() {
    let now = Instant::now();
    let mut tickets = empty();
    let first = tickets.issue(now);
    let later: Vec<String> = (0..MAX_TICKETS).map(|_| tickets.issue(now)).collect();
    assert!(!tickets.redeem(&first, now));
    assert!(tickets.redeem(later.last().unwrap(), now));
}

#[test]
fn the_ticket_is_read_from_the_websocket_route_only() {
    assert_eq!(ticket_in(&uri("/ws?tabid=1&ticket=abc")).as_deref(), Some("abc"));
    assert_eq!(ticket_in(&uri("/ws?ticket=abc&tabid=1")).as_deref(), Some("abc"));
    assert_eq!(ticket_in(&uri("/ws?tabid=1")), None);
    assert_eq!(ticket_in(&uri("/ws")), None);
    assert_eq!(ticket_in(&uri("/agentmux/service?ticket=abc")), None);
    assert_eq!(ticket_in(&uri("/api/v1/agents?ticket=abc")), None);
}

#[test]
fn the_service_issues_a_ticket_and_refuses_any_other_method_by_name() {
    let call = |method: &str| WebCallType { service: "window_credential".into(), method: method.into(), uicontext: None, args: vec![] };
    let answer = handle_service(&call("IssueWsTicket"), Some(Credential::Window));
    assert!(answer.success);
    let data = answer.data.unwrap();
    assert!(data["ticket"].as_str().is_some_and(|t| t.len() >= 64));
    assert_eq!(data["lifetime_ms"], 10_000);
    let refused = handle_service(&call("Nope"), Some(Credential::Window));
    assert_eq!(refused.error.as_deref(), Some("unknown window_credential method: Nope"));
}

#[test]
fn a_ticket_is_given_to_the_window_credential_and_to_nothing_else() {
    let call = WebCallType { service: "window_credential".into(), method: "IssueWsTicket".into(), uicontext: None, args: vec![] };
    for admitted_by in [None, Some(Credential::Client)] {
        let answer = handle_service(&call, admitted_by);
        assert!(!answer.success);
        assert!(answer.data.is_none());
    }
}

#[tokio::test]
async fn the_service_route_gives_no_ticket_to_the_instance_key() {
    let issue = r#"{"service":"window_credential","method":"IssueWsTicket"}"#;
    let req = Request::builder()
        .uri("/agentmux/service")
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(Body::from(issue))
        .unwrap();
    let resp = build_router(test_state()).oneshot(req).await.unwrap();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let answer: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    // A failed answer leaves `success` out of the JSON.
    assert!(answer["success"].is_null());
    assert!(answer["error"].as_str().is_some_and(|e| e.contains("own credential only")));
    assert!(answer["data"].is_null());
}

#[tokio::test]
async fn a_ticket_from_the_service_opens_the_socket_once() {
    let issue = r#"{"service":"window_credential","method":"IssueWsTicket"}"#;
    let req = Request::builder()
        .uri("/agentmux/service")
        .method("POST")
        .header("X-AuthKey", window_key())
        .header("Content-Type", "application/json")
        .body(Body::from(issue))
        .unwrap();
    let state = test_state();
    let resp = build_router(state.clone()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let answer: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let ticket = answer["data"]["ticket"].as_str().unwrap().to_string();
    let open = |ticket: String| {
        let state = state.clone();
        async move {
            let req = Request::builder().uri(format!("/ws?tabid=t1&ticket={ticket}")).body(Body::empty()).unwrap();
            build_router(state).oneshot(req).await.unwrap().status()
        }
    };
    // Admitted: what follows is the upgrade the plain request is not (it is anything but the refusal).
    assert_ne!(open(ticket.clone()).await, StatusCode::UNAUTHORIZED);
    assert_eq!(open(ticket).await, StatusCode::UNAUTHORIZED);
    assert_eq!(open("never-issued".to_string()).await, StatusCode::UNAUTHORIZED);
}

/// The Move in pane's routes, as a running desktop srv takes them: the window's credential reaches them, an agent's key does not.
#[tokio::test]
async fn the_move_in_panes_routes_refuse_the_instance_key() {
    use crate::server::dispatch_guard::Mode;
    let desktop = Mode { dev_open: false, headless: false, external_host: false, local_sign_in: false };
    let status = |key: String, path: &'static str| async move {
        let mut req = Request::builder()
            .uri(path)
            .method("POST")
            .header("X-AuthKey", key)
            .header("Content-Type", "application/json")
            .body(Body::from(r#"{"planId":"../x","requestId":"x","action":"dismiss"}"#))
            .unwrap();
        req.extensions_mut().insert(desktop);
        build_router(test_state()).oneshot(req).await.unwrap().status()
    };
    for path in ["/api/v1/move-in/vault/action", "/api/v1/move-in/undo", "/api/v1/move-in/status"] {
        assert_eq!(status("test-secret-key".to_string(), path).await, StatusCode::FORBIDDEN, "{path}");
    }
    let window = status(window_key().to_string(), "/api/v1/move-in/vault/action").await;
    assert!(window != StatusCode::FORBIDDEN && window != StatusCode::UNAUTHORIZED, "{window}");
}

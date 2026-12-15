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

#[tokio::test]
async fn the_window_credential_opens_no_other_route() {
    assert_eq!(status_of("GET", "/agentmux/discovery", "test-secret-key", "").await, StatusCode::OK);
    assert_eq!(status_of("GET", "/agentmux/discovery", window_key(), "").await, StatusCode::UNAUTHORIZED);
    assert_eq!(status_of("GET", "/ws", window_key(), "").await, StatusCode::UNAUTHORIZED);
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `host_ipc.Register`: who may register the paired host's UI-automation credentials, and what a
//! second registration does. The state's own secret is `test-host-reg-secret`.

use serde_json::json;

use super::{handle_host_ipc_service, secret_matches};
use crate::backend::service::{WebCallType, WebReturnType};
use crate::server::tests::test_state;
use crate::server::AppState;

const SECRET: &str = "test-host-reg-secret";

async fn register(state: &AppState, args: Vec<serde_json::Value>) -> WebReturnType {
    let call = WebCallType { service: "host_ipc".into(), method: "Register".into(), uicontext: None, args };
    handle_host_ipc_service(state, &call).await
}

async fn registered(state: &AppState) -> Option<(u16, String)> {
    state.host_ipc.lock().await.as_ref().map(|h| (h.port, h.token.clone()))
}

/// A server on a free loopback port that answers any request 200, standing for a live host.
async fn live_host() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf).await;
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok").await;
            });
        }
    });
    port
}

/// A loopback port nothing listens on, standing for a host that is gone.
async fn dead_port() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    listener.local_addr().unwrap().port()
}

#[test]
fn the_secret_check_accepts_only_the_same_secret() {
    assert!(secret_matches("abc", "abc"));
    assert!(!secret_matches("abc", "abd"));
    assert!(!secret_matches("abc", ""));
}

#[tokio::test]
async fn an_unknown_method_is_refused_by_name() {
    let state = test_state();
    let call = WebCallType { service: "host_ipc".into(), method: "Nope".into(), uicontext: None, args: vec![] };
    let answer = handle_host_ipc_service(&state, &call).await;
    assert_eq!(answer.error.as_deref(), Some("unknown host_ipc method: Nope"));
}

#[tokio::test]
async fn a_port_that_is_missing_or_too_large_is_refused() {
    let state = test_state();
    for args in [vec![], vec![json!("5000"), json!("tok"), json!(SECRET)], vec![json!(65536), json!("tok"), json!(SECRET)]] {
        let answer = register(&state, args).await;
        assert_eq!(answer.error.as_deref(), Some("host_ipc.Register: args[0] must be a valid port number"));
    }
    assert!(registered(&state).await.is_none());
}

#[tokio::test]
async fn a_token_that_is_missing_or_empty_is_refused() {
    let state = test_state();
    for args in [vec![json!(5000)], vec![json!(5000), json!("")], vec![json!(5000), json!(7)]] {
        let answer = register(&state, args).await;
        assert_eq!(answer.error.as_deref(), Some("host_ipc.Register: args[1] must be a non-empty token string"));
    }
}

#[tokio::test]
async fn nothing_registers_when_srv_has_no_secret_configured() {
    let mut state = test_state();
    state.host_reg_secret = None;
    let answer = register(&state, vec![json!(5000), json!("tok"), json!(SECRET)]).await;
    assert_eq!(
        answer.error.as_deref(),
        Some("host_ipc.Register: srv has no host-registration secret configured — refusing to accept any registration")
    );
    assert!(registered(&state).await.is_none());
}

#[tokio::test]
async fn a_wrong_or_missing_secret_is_refused_and_registers_nothing() {
    let state = test_state();
    for args in [vec![json!(5000), json!("tok"), json!("wrong")], vec![json!(5000), json!("tok")]] {
        let answer = register(&state, args).await;
        assert_eq!(
            answer.error.as_deref(),
            Some("host_ipc.Register: args[2] does not match this srv instance's host-registration secret")
        );
    }
    assert!(registered(&state).await.is_none());
}

#[tokio::test]
async fn the_right_secret_registers_the_port_and_token() {
    let state = test_state();
    let answer = register(&state, vec![json!(5000), json!("tok"), json!(SECRET)]).await;
    assert!(answer.success, "{:?}", answer.error);
    assert_eq!(registered(&state).await, Some((5000, "tok".to_string())));
}

#[tokio::test]
async fn the_same_registration_again_is_accepted_without_asking_the_host() {
    let state = test_state();
    let port = live_host().await;
    assert!(register(&state, vec![json!(port), json!("tok"), json!(SECRET)]).await.success);
    assert!(register(&state, vec![json!(port), json!("tok"), json!(SECRET)]).await.success);
    assert_eq!(registered(&state).await, Some((port, "tok".to_string())));
}

#[tokio::test]
async fn a_different_registration_is_refused_while_the_registered_host_is_alive() {
    let state = test_state();
    let port = live_host().await;
    assert!(register(&state, vec![json!(port), json!("tok"), json!(SECRET)]).await.success);
    let answer = register(&state, vec![json!(9), json!("other"), json!(SECRET)]).await;
    assert_eq!(
        answer.error.as_deref(),
        Some("host_ipc.Register: credentials already registered by a different, currently-live host")
    );
    assert_eq!(registered(&state).await, Some((port, "tok".to_string())));
}

#[tokio::test]
async fn a_different_registration_replaces_one_whose_host_is_gone() {
    let state = test_state();
    let gone = dead_port().await;
    assert!(register(&state, vec![json!(gone), json!("tok"), json!(SECRET)]).await.success);
    let answer = register(&state, vec![json!(9), json!("other"), json!(SECRET)]).await;
    assert!(answer.success, "{:?}", answer.error);
    assert_eq!(registered(&state).await, Some((9, "other".to_string())));
}

#[tokio::test]
async fn a_registration_that_passed_the_secret_is_answered_with_the_window_credential() {
    let state = test_state();
    let port = dead_port().await;
    let answer = register(&state, vec![json!(port), json!("tok"), json!(SECRET)]).await;
    assert!(answer.success, "{:?}", answer.error);
    let key = crate::server::window_credential::window_key();
    assert_eq!(answer.data, Some(json!({ "window_key": key })));
    // The same host registering again, with nothing changed, is told it again.
    let again = register(&state, vec![json!(port), json!("tok"), json!(SECRET)]).await;
    assert_eq!(again.data, Some(json!({ "window_key": key })));
}

#[tokio::test]
async fn a_registration_with_the_hosts_version_is_accepted_like_one_without() {
    let state = test_state();
    let port = 5000;
    let answer = register(&state, vec![json!(port), json!("tok"), json!(SECRET), json!("0.60.78")]).await;
    assert!(answer.success, "{:?}", answer.error);
    assert_eq!(registered(&state).await, Some((port, "tok".to_string())));
    // A fourth argument that is no version does not refuse the registration.
    let odd = register(&state, vec![json!(port), json!("tok"), json!(SECRET), json!({"v": 1})]).await;
    assert!(odd.success, "{:?}", odd.error);
}

#[tokio::test]
async fn a_registration_that_failed_is_not_told_the_window_credential() {
    let state = test_state();
    let key = crate::server::window_credential::window_key();
    for args in [vec![json!(1234), json!("tok")], vec![json!(1234), json!("tok"), json!("a-guess")], vec![json!(1234), json!("tok"), json!("")]] {
        let answer = register(&state, args).await;
        assert!(!answer.success);
        assert!(answer.data.is_none());
        assert!(!format!("{:?}", answer.error).contains(key));
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A widget's call over HTTP, through the router: the way of a request that is too big for the window's socket.

use axum::body::{Body, Bytes};
use axum::http::Request;
use tower::ServiceExt;

use super::*;
use crate::backend::widget::access::ERROR_PREFIX;

/// Installs a widget `id` that asks for `permissions`, approves it, and opens a session for one pane of it.
pub(in crate::server) fn session(id: &str, permissions: &[&str]) -> String {
    let svc = packages::WidgetPackages::for_tests();
    let dir = svc.widgets_dir.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let manifest = json!({ "manifestVersion": 1, "id": id, "name": "Draw", "version": "1.0.0", "permissions": permissions, "contributes": { "panes": [{ "name": "main", "label": "Draw" }] } });
    std::fs::write(dir.join("widget.json"), manifest.to_string()).unwrap();
    std::fs::write(dir.join("index.html"), format!("<p>{id}</p>")).unwrap();
    let hash = svc.rescan(&Default::default()).into_iter().find(|p| p.id == id).unwrap().hash;
    svc.approve(id, &hash, "").unwrap();
    access::sessions().open(&svc.rescan(&Default::default()), id, &hash).unwrap()
}

/// A pane's call, the way a big one goes.
pub(in crate::server) async fn pane_call(router: &axum::Router, token: &str, method: &str, params: Value) -> (StatusCode, Value) {
    let body = json!({ "token": token, "method": method, "params": params }).to_string();
    let req = Request::builder().method("POST").uri("/agentmux/widget/call").header("X-AuthKey", "test-secret-key").header("Content-Type", "application/json");
    let resp = router.clone().oneshot(req.body(Body::from(body)).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn a_big_call_goes_over_http_and_one_too_big_is_refused_in_words() {
    let router = crate::server::build_router(crate::server::tests::test_state());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let echo = axum::Router::new()
        .route("/", axum::routing::post(|body: Bytes| async move { body.len().to_string() }))
        .layer(axum::extract::DefaultBodyLimit::disable());
    tokio::spawn(async move { axum::serve(listener, echo).await });
    let origin = format!("http://127.0.0.1:{port}");
    let pane = session("big-calls.a", &[&format!("net:{origin}")]);
    let fetch = |n: usize| {
        use base64::Engine as _;
        json!({ "url": format!("{origin}/"), "method": "POST", "bodyBase64": base64::engine::general_purpose::STANDARD.encode(vec![7u8; n]) })
    };
    let (s, v) = pane_call(&router, &pane, "net.fetch", fetch(9 * 1024 * 1024)).await;
    assert_eq!((s, &v["result"]["body"]), (StatusCode::OK, &json!((9 * 1024 * 1024).to_string())), "{}", v["message"]);
    let (s, v) = pane_call(&router, &pane, "net.fetch", fetch(11 * 1024 * 1024)).await;
    assert_eq!((s, &v["data"]["limit"]), (StatusCode::PAYLOAD_TOO_LARGE, &json!("requestBody")));
    assert!(v["error"].as_str().unwrap().starts_with(ERROR_PREFIX));
    // The session is what allows it.
    let (s, _) = pane_call(&router, "made-up", "net.fetch", fetch(1)).await;
    assert_eq!(s, StatusCode::GONE);
}

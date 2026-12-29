// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The viewer routes and their credential (agentmux-mobile's
//! SPEC_AGENT_STATUS_AND_LIVE_PANE_FEED_2026_10_07 §9, §13.2, §13.3): pairing,
//! what the viewer token opens and what it doesn't, revoke, and the feed.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use futures_util::StreamExt;
use tower::ServiceExt;

use super::*;
use crate::backend::viewer::feed::FeedHub;
use crate::backend::viewer::{pairing, ViewerService};
use crate::server::tests::test_state;

type DataStream = axum::body::BodyDataStream;

fn viewer_router(state: &AppState) -> Router {
    build_viewer_router(state.clone())
}

fn request(method: Method, uri: &str, auth: Option<(&str, &str)>, body: Option<serde_json::Value>) -> Request<Body> {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some((name, value)) = auth {
        b = b.header(name, value);
    }
    match body {
        Some(json) => b.header("Content-Type", "application/json").body(Body::from(json.to_string())).unwrap(),
        None => b.body(Body::empty()).unwrap(),
    }
}

fn bearer(token: &str) -> Option<(&'static str, String)> {
    Some(("Authorization", format!("Bearer {token}")))
}

async fn send(app: &Router, method: Method, uri: &str, auth: Option<(&str, String)>) -> StatusCode {
    let auth = auth.as_ref().map(|(k, v)| (*k, v.as_str()));
    app.clone().oneshot(request(method, uri, auth, None)).await.unwrap().status()
}

async fn json_of(resp: axum::response::Response) -> serde_json::Value {
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&body).unwrap()
}

/// A paired device, recorded the way the pair route records one.
fn pair_device(state: &AppState, name: &str) -> (String, String) {
    let token = pairing::new_token();
    let device_id = uuid::Uuid::new_v4().to_string();
    state
        .mstore
        .viewer_device_insert(&device_id, &pairing::token_hash(&token), name, "", 1)
        .unwrap();
    (device_id, token)
}

fn pair_request(code: &str, from: [u8; 4], body: Option<serde_json::Value>) -> Request<Body> {
    let body = body.unwrap_or_else(|| serde_json::json!({ "code": code, "device_name": "Pixel 9" }));
    let mut req = request(Method::POST, "/agentmux/viewer/pair", None, Some(body));
    req.extensions_mut()
        .insert(axum::extract::ConnectInfo(std::net::SocketAddr::from((from, 40000))));
    req
}

// ---- Pairing ----

#[tokio::test]
async fn a_code_pairs_a_device_once() {
    let state = test_state();
    let app = viewer_router(&state);
    let (code, _) = state.viewer.pairing.start();

    let resp = app.clone().oneshot(pair_request(&code, [198, 51, 100, 2], None)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let json = json_of(resp).await;
    let token = json["token"].as_str().unwrap();
    assert!(token.starts_with("amxv_") && token.len() == 5 + 43, "{token}");
    assert_eq!(json["hostname"], "test-host");
    assert_eq!(json["version"], "0.28.20");
    assert!(json["channel"].as_str().is_some_and(|c| !c.is_empty()));
    let device_id = json["device_id"].as_str().unwrap();

    let devices = state.mstore.viewer_device_list().unwrap();
    let device = devices.iter().find(|d| d.device_id == device_id).expect("recorded");
    assert_eq!(device.device_name, "Pixel 9");
    let hashes = state.mstore.viewer_device_token_hashes().unwrap();
    assert!(hashes.iter().any(|(id, h)| id == device_id && *h == pairing::token_hash(token)));
    assert!(!hashes.iter().any(|(_, h)| h == token), "the token itself is never stored");

    // The token works.
    assert_eq!(send(&app, Method::GET, "/agentmux/viewer/hello", bearer(token)).await, StatusCode::OK);
    // The code doesn't, a second time.
    let again = app.oneshot(pair_request(&code, [198, 51, 100, 2], None)).await.unwrap();
    assert_eq!(again.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_pair_request_is_validated_before_the_code_is_spent() {
    let state = test_state();
    let app = viewer_router(&state);
    let (code, _) = state.viewer.pairing.start();
    for body in [
        serde_json::json!({ "code": code, "device_name": "" }),
        serde_json::json!({ "code": code, "device_name": "x".repeat(65) }),
        serde_json::json!({ "code": code, "device_name": "Pixel", "device_key": "not base64!" }),
        serde_json::json!({ "code": code, "device_name": "Pixel", "device_key": "AAAA" }),
        serde_json::json!({ "device_name": "Pixel" }),
    ] {
        let resp = app.clone().oneshot(pair_request(&code, [198, 51, 100, 3], Some(body.clone()))).await.unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{body}");
    }
    use base64::Engine as _;
    let key = base64::engine::general_purpose::STANDARD.encode(p256_public(&p256_pair()));
    let ok = serde_json::json!({ "code": code, "device_name": "x".repeat(64), "device_key": key });
    let resp = app.oneshot(pair_request(&code, [198, 51, 100, 3], Some(ok))).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "the code survived the bad requests");
    let device_id = json_of(resp).await["device_id"].as_str().unwrap().to_string();
    let device = state.mstore.viewer_device_list().unwrap().into_iter().find(|d| d.device_id == device_id).unwrap();
    assert_eq!(device.device_key, key);
}

#[tokio::test]
async fn wrong_codes_are_rate_limited_per_address() {
    let state = test_state();
    let app = viewer_router(&state);
    let (code, _) = state.viewer.pairing.start();
    for _ in 0..pairing::WRONG_PER_ADDRESS {
        let resp = app.clone().oneshot(pair_request("AAAAAAAAAA", [198, 51, 100, 9], None)).await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }
    let resp = app.clone().oneshot(pair_request(&code, [198, 51, 100, 9], None)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
    let resp = app.oneshot(pair_request(&code, [198, 51, 100, 10], None)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "another address still pairs");
}

#[tokio::test]
async fn pair_start_builds_the_qr_url() {
    let mut state = test_state();
    let dir = tempfile::tempdir().unwrap();
    state.viewer = ViewerService::new(Some(dir.path().to_path_buf()), &state.broker);
    assert_eq!(
        super::super::app_api::viewer::pair_start_impl(&state).err().as_deref(),
        Some(super::super::app_api::viewer::NOT_LISTENING),
        "no QR while the listener is down"
    );

    state.viewer.set_bound(vec![std::net::IpAddr::from([198, 51, 100, 7])], 29702);
    let before = agentmux_common::time::now_ms();
    let started = super::super::app_api::viewer::pair_start_impl(&state).unwrap();
    assert!(started.expires_ms >= before + 119_000 && started.expires_ms <= before + 121_000);
    let url = url::Url::parse(&started.url).unwrap();
    assert_eq!(url.scheme(), "agentmux");
    assert_eq!(url.host_str(), Some("pair"));
    let q: std::collections::HashMap<String, String> = url.query_pairs().into_owned().collect();
    assert_eq!(q["v"], "1");
    assert_eq!(q["host"], "198.51.100.7");
    assert_eq!(q["port"], "29702");
    assert_eq!(q["fp"], state.viewer.tls().unwrap().fingerprint);
    assert_eq!(q["fp"].len(), 64);
    assert_eq!(q["hostname"], "test-host");
    assert!(!q["channel"].is_empty());
    let code = &q["code"];
    assert_eq!(code.len(), 10);

    // That code pairs, and the next QR cancels it.
    let next = super::super::app_api::viewer::pair_start_impl(&state).unwrap();
    assert_ne!(next.url, started.url);
    assert_eq!(state.viewer.pairing.redeem(code, None), pairing::Redeem::Refused);
}

// ---- What the token opens ----

#[tokio::test]
async fn the_viewer_token_opens_the_viewer_routes_and_nothing_else() {
    let state = test_state();
    let (device_id, token) = pair_device(&state, "Pixel");
    let viewer = viewer_router(&state);
    let resp = viewer.clone().oneshot(request(Method::GET, "/agentmux/viewer/hello", None, None)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "no token");
    let auth = format!("Bearer {token}");
    let resp = viewer
        .clone()
        .oneshot(request(Method::GET, "/agentmux/viewer/hello", Some(("Authorization", &auth)), None))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let hello = json_of(resp).await;
    assert_eq!(hello["device_id"], device_id.as_str());
    assert_eq!(hello["hostname"], "test-host");
    assert_eq!(hello["version"], "0.28.20");
    assert_eq!(send(&viewer, Method::GET, "/agentmux/viewer/agents", bearer(&token)).await, StatusCode::OK);

    // Not on the loopback or LAN routers, in either header.
    let routers = crate::server::build_routers(state.clone());
    for (label, app) in [("full", routers.full), ("lan", routers.lan)] {
        for (method, uri) in [
            (Method::POST, "/agentmux/reactive/inject"),
            (Method::GET, "/agentmux/reactive/agent-names"),
            (Method::GET, "/agentmux/fleet"),
            (Method::GET, "/agentmux/discovery"),
            (Method::POST, "/agentmux/service"),
        ] {
            for auth in [bearer(&token), Some(("X-AuthKey", token.clone()))] {
                let status = send(&app, method.clone(), uri, auth).await;
                assert!(
                    status == StatusCode::UNAUTHORIZED || status == StatusCode::NOT_FOUND,
                    "{label} {uri} answered {status} to the viewer token"
                );
            }
        }
        // And the viewer routes aren't served there at all.
        let status = send(&app, Method::GET, "/agentmux/viewer/hello", Some(("X-AuthKey", "test-secret-key".into()))).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{label} must not serve viewer routes");
    }
}

#[tokio::test]
async fn the_lan_key_and_the_instance_key_open_no_viewer_route() {
    let state = test_state();
    let viewer = viewer_router(&state);
    for uri in [
        "/agentmux/viewer/hello",
        "/agentmux/viewer/agents",
        "/agentmux/viewer/agents/anyone/feed",
        "/agentmux/viewer/panes",
    ] {
        for key in ["test-secret-key", "test-lan-key"] {
            assert_eq!(send(&viewer, Method::GET, uri, Some(("X-AuthKey", key.into()))).await, StatusCode::UNAUTHORIZED);
            assert_eq!(send(&viewer, Method::GET, uri, bearer(key)).await, StatusCode::UNAUTHORIZED);
        }
        assert_eq!(send(&viewer, Method::GET, uri, bearer("amxv_not-a-paired-token")).await, StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
async fn hello_stamps_last_seen() {
    let state = test_state();
    let (device_id, token) = pair_device(&state, "Pixel");
    assert_eq!(send(&viewer_router(&state), Method::GET, "/agentmux/viewer/hello", bearer(&token)).await, StatusCode::OK);
    let device = state.mstore.viewer_device_list().unwrap().into_iter().find(|d| d.device_id == device_id).unwrap();
    assert!(device.last_seen_ms > 1, "stamped on use");
}

// ---- The send grant (agentmux-mobile's SPEC_SEND_FROM_THE_PHONE_2026_10_13 §4) ----

pub(super) fn p256_pair() -> ring::signature::EcdsaKeyPair {
    use ring::signature::{EcdsaKeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};
    let rng = ring::rand::SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
    EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).unwrap()
}

pub(super) fn p256_public(pair: &ring::signature::EcdsaKeyPair) -> Vec<u8> {
    use ring::signature::KeyPair as _;
    pair.public_key().as_ref().to_vec()
}

#[tokio::test]
async fn pairing_takes_a_p256_or_an_ed25519_key_and_nothing_else() {
    use base64::Engine as _;
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let state = test_state();
    let app = viewer_router(&state);
    let ed = ed25519_dalek::SigningKey::from_bytes(&[9u8; 32]).verifying_key();
    for (key, ok) in [
        (b64(&p256_public(&p256_pair())), true),
        (b64(ed.as_bytes()), true),
        (b64(&[4u8; 64]), false),
        (b64(&[2u8; 33]), false),
    ] {
        let (code, _) = state.viewer.pairing.start();
        let body = serde_json::json!({ "code": code, "device_name": "Pixel", "device_key": key });
        let resp = app.clone().oneshot(pair_request(&code, [198, 51, 100, 9], Some(body))).await.unwrap();
        assert_eq!(resp.status() == StatusCode::OK, ok, "{key}");
    }
}

async fn hello_send(app: &Router, token: &str) -> String {
    let resp = app.clone().oneshot(request(Method::GET, "/agentmux/viewer/hello", Some(("Authorization", &format!("Bearer {token}"))), None)).await.unwrap();
    json_of(resp).await["send"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn hello_says_whether_the_device_may_send() {
    use base64::Engine as _;
    let state = test_state();
    let app = viewer_router(&state);
    let token = pairing::new_token();
    let key = base64::engine::general_purpose::STANDARD.encode(p256_public(&p256_pair()));
    state.mstore.viewer_device_insert("keyed", &pairing::token_hash(&token), "Pixel", &key, 1).unwrap();
    assert_eq!(hello_send(&app, &token).await, "off", "off until the owner allows it");
    crate::server::app_api::viewer::can_send_impl(&state, "keyed", true).unwrap();
    assert_eq!(hello_send(&app, &token).await, "allowed");
    crate::server::app_api::viewer::can_send_impl(&state, "keyed", false).unwrap();
    assert_eq!(hello_send(&app, &token).await, "off", "turned off again");

    // A device that paired without a key can't be allowed: it must pair again.
    let (old, old_token) = pair_device(&state, "Old phone");
    let err = crate::server::app_api::viewer::can_send_impl(&state, &old, true).unwrap_err();
    assert!(err.contains("Pair it again"), "{err}");
    assert_eq!(hello_send(&app, &old_token).await, "off");
    // A grant set before its key was lost (not reachable today) reads as pair_again.
    state.mstore.viewer_device_set_can_send(&old, true).unwrap();
    assert_eq!(hello_send(&app, &old_token).await, "pair_again");

    assert!(crate::server::app_api::viewer::can_send_impl(&state, "nope", true).is_err());
}

// ---- Agents ----

fn register(state: &AppState, prefix: &str) -> (String, String) {
    let unique = uuid::Uuid::new_v4();
    let name = format!("{prefix}-{unique}");
    let block_id = uuid::Uuid::new_v4().to_string();
    state.reactive_handler.register_agent(&name, &block_id, None).unwrap();
    (name, block_id)
}

/// An agent whose block names its definition, so it can be hidden.
pub(crate) fn register_defined(state: &AppState, prefix: &str) -> (String, String, String) {
    let (name, block_id) = register(state, prefix);
    let def_id = uuid::Uuid::new_v4().to_string();
    let mut def = crate::backend::storage::agents::test_agent_def(&def_id, &name, "claude", "standalone", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    let mut block = crate::backend::obj::Block { oid: block_id.clone(), ..Default::default() };
    block.meta.insert("agentId".into(), serde_json::json!(def_id));
    block.meta.insert("agentProvider".into(), serde_json::json!("claude"));
    state.mstore.insert(&mut block).unwrap();
    (name, block_id, def_id)
}

#[tokio::test]
async fn agents_lists_this_channels_agents_without_hidden_ones() {
    let state = test_state();
    let (_, token) = pair_device(&state, "Pixel");
    let (shown, _, _) = register_defined(&state, "viewer-shown");
    let (hidden, _, hidden_def) = register_defined(&state, "viewer-hidden");
    assert!(state.mstore.agent_hide_from_devices_set(&hidden_def, true).unwrap());

    let auth = format!("Bearer {token}");
    let resp = viewer_router(&state)
        .oneshot(request(Method::GET, "/agentmux/viewer/agents", Some(("Authorization", &auth)), None))
        .await
        .unwrap();
    let json = json_of(resp).await;
    assert!(json["now_ms"].as_i64().unwrap() > 0);
    let agents = json["agents"].as_array().unwrap();
    let entry = agents.iter().find(|a| a["name"] == shown.as_str()).expect("listed");
    assert_eq!(entry["kind"], "host");
    assert!(entry.get("state").is_none() && entry.get("since_ms").is_none(), "status comes with phase 1");
    assert!(!agents.iter().any(|a| a["name"] == hidden.as_str()), "hidden from paired devices");
}

#[tokio::test]
async fn a_hidden_or_unknown_agent_has_no_feed() {
    let state = test_state();
    let (_, token) = pair_device(&state, "Pixel");
    let (hidden, _, def) = register_defined(&state, "viewer-hidden-feed");
    state.mstore.agent_hide_from_devices_set(&def, true).unwrap();
    let app = viewer_router(&state);
    assert_eq!(send(&app, Method::GET, &format!("/agentmux/viewer/agents/{hidden}/feed"), bearer(&token)).await, StatusCode::NOT_FOUND);
    assert_eq!(
        send(&app, Method::GET, "/agentmux/viewer/agents/no-such-agent-anywhere/feed", bearer(&token)).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(state.viewer.open_feeds(), 0, "a refused feed holds no place");
}

// ---- Panes ----

#[tokio::test]
async fn panes_lists_every_tab_pane_with_agent_names_and_leaves_hidden_agents_out() {
    use crate::backend::obj::{Tab, Window, Workspace};
    let state = test_state();
    let (_, token) = pair_device(&state, "Pixel");
    let (shown, shown_block, _) = register_defined(&state, "viewer-pane-agent");
    let (_, hidden_block, hidden_def) = register_defined(&state, "viewer-pane-hidden");
    state.mstore.agent_hide_from_devices_set(&hidden_def, true).unwrap();
    let term = uuid::Uuid::new_v4().to_string();
    let mut term_block = crate::backend::obj::Block { oid: term.clone(), ..Default::default() };
    term_block.meta.insert("view".into(), serde_json::json!("term"));
    term_block.meta.insert("frame:title".into(), serde_json::json!("build"));
    state.mstore.insert(&mut term_block).unwrap();
    let mut tab = Tab {
        oid: uuid::Uuid::new_v4().to_string(),
        name: "Work".into(),
        blockids: vec![shown_block.clone(), hidden_block.clone(), term.clone()],
        ..Default::default()
    };
    state.mstore.insert(&mut tab).unwrap();
    let mut ws = Workspace { oid: uuid::Uuid::new_v4().to_string(), tabids: vec![tab.oid.clone()], activetabid: tab.oid.clone(), ..Default::default() };
    state.mstore.insert(&mut ws).unwrap();
    let mut window = Window { oid: uuid::Uuid::new_v4().to_string(), workspaceid: ws.oid.clone(), ..Default::default() };
    state.mstore.insert(&mut window).unwrap();

    let resp = viewer_router(&state)
        .oneshot(request(Method::GET, "/agentmux/viewer/panes", Some(("Authorization", &format!("Bearer {token}"))), None))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let json = json_of(resp).await;
    assert!(json["now_ms"].as_u64().unwrap() > 0);
    assert_eq!(json["terminals_shared"], false, "terminals open on the device only once shared");
    // Tests share one object store, so only this test's window is looked at.
    let panes: Vec<&serde_json::Value> =
        json["panes"].as_array().unwrap().iter().filter(|p| p["window_id"] == window.oid.as_str()).collect();
    let ids: Vec<&str> = panes.iter().map(|p| p["block_id"].as_str().unwrap()).collect();
    assert_eq!(ids, [shown_block.as_str(), term.as_str()], "the hidden agent is left out");
    assert_eq!(panes[0]["kind"], "agent");
    assert_eq!(panes[0]["agent"], shown.as_str(), "the name its feed opens by");
    assert_eq!((panes[0]["tab"].as_str(), panes[0]["tab_active"].as_bool()), (Some("Work"), Some(true)));
    assert_eq!((panes[1]["kind"].as_str(), panes[1]["label"].as_str()), (Some("terminal"), Some("build")));
    assert!(panes[1].get("running").is_none(), "no controller: not known to run");
}

// ---- The feed ----

fn user_line(text: &str) -> String {
    serde_json::json!({ "type": "user", "message": { "role": "user", "content": text } }).to_string()
}

pub(crate) fn append(state: &AppState, block_id: &str, line: &str) {
    crate::backend::transcript::append::append_output_line(&state.broker, block_id, line, Some(&state.filestore), None);
}

async fn open_feed(state: &AppState, name: &str, token: &str, last_event_id: Option<&str>) -> (StatusCode, DataStream) {
    let mut b = Request::builder()
        .method(Method::GET)
        .uri(format!("/agentmux/viewer/agents/{name}/feed"))
        .header("Authorization", format!("Bearer {token}"));
    if let Some(id) = last_event_id {
        b = b.header("Last-Event-ID", id);
    }
    let resp = viewer_router(state).oneshot(b.body(Body::empty()).unwrap()).await.unwrap();
    let status = resp.status();
    (status, resp.into_body().into_data_stream())
}

async fn next_chunk(body: &mut DataStream) -> Option<String> {
    let chunk = tokio::time::timeout(std::time::Duration::from_secs(5), body.next()).await.ok()??;
    Some(String::from_utf8(chunk.unwrap().to_vec()).unwrap())
}

/// The next event: `(name, id, data)`, heartbeats skipped.
async fn next_event(body: &mut DataStream) -> Option<(String, Option<String>, serde_json::Value)> {
    loop {
        let chunk = next_chunk(body).await?;
        if chunk.starts_with(':') || chunk.starts_with("retry:") {
            continue;
        }
        let mut name = String::new();
        let mut id = None;
        let mut data = serde_json::Value::Null;
        for line in chunk.lines() {
            if let Some(v) = line.strip_prefix("event: ") {
                name = v.to_string();
            } else if let Some(v) = line.strip_prefix("id: ") {
                id = Some(v.to_string());
            } else if let Some(v) = line.strip_prefix("data: ") {
                data = serde_json::from_str(v).unwrap();
            }
        }
        return Some((name, id, data));
    }
}

fn lines_of(data: &serde_json::Value) -> Vec<String> {
    data["lines"].as_array().unwrap().iter().map(|l| l.as_str().unwrap().to_string()).collect()
}

#[tokio::test]
async fn a_feed_starts_with_a_snapshot_then_follows_appends_in_order() {
    let state = test_state();
    let (_, token) = pair_device(&state, "Pixel");
    let (name, block, _) = register_defined(&state, "viewer-feed");
    for i in 0..3 {
        append(&state, &block, &user_line(&format!("turn {i}")));
    }
    let (status, mut body) = open_feed(&state, &name, &token, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(next_chunk(&mut body).await.unwrap(), "retry: 3000\n\n");
    let (event, id, snap) = next_event(&mut body).await.unwrap();
    assert_eq!(event, "snapshot");
    assert_eq!(snap["provider"], "claude");
    assert_eq!(snap["from_line"], 0);
    assert_eq!(snap["next_line"], 3);
    let gen = snap["gen"].as_str().unwrap().to_string();
    assert!(!gen.is_empty());
    assert_eq!(id.as_deref(), Some(format!("{gen}:3").as_str()));
    assert_eq!(lines_of(&snap), (0..3).map(|i| user_line(&format!("turn {i}"))).collect::<Vec<_>>());

    append(&state, &block, "{\"type\":\"assistant\",\"n\":1}");
    append(&state, &block, "{\"type\":\"assistant\",\"n\":2}");
    let (event, id, a1) = next_event(&mut body).await.unwrap();
    assert_eq!(event, "append");
    assert_eq!((a1["gen"].as_str(), a1["line"].as_u64()), (Some(gen.as_str()), Some(3)));
    assert_eq!(lines_of(&a1), vec!["{\"type\":\"assistant\",\"n\":1}"]);
    assert_eq!(id.as_deref(), Some(format!("{gen}:4").as_str()));
    let (_, id, a2) = next_event(&mut body).await.unwrap();
    assert_eq!(a2["line"], 4);
    assert_eq!(id.as_deref(), Some(format!("{gen}:5").as_str()));
}

/// The canary on the device feed: a value srv holds secret is in neither the snapshot's lines (one stored earlier, one
/// written after) nor in what the feed follows.
#[tokio::test]
async fn a_feed_shows_nothing_srv_holds_secret_in_the_snapshot_or_in_what_follows() {
    use crate::backend::transcript::withhold;
    let state = test_state();
    let (_, token) = pair_device(&state, "Pixel");
    let (name, block, _) = register_defined(&state, "viewer-withhold");
    let (stored_before, written_after) = ("canary-feed-old-6620-AbCd", "canary-feed-new-3318-WxYz");
    append(&state, &block, &user_line(&format!("env {stored_before}")));
    withhold::register(stored_before);
    withhold::register(written_after);

    let (status, mut body) = open_feed(&state, &name, &token, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(next_chunk(&mut body).await.unwrap(), "retry: 3000\n\n");
    let (event, _, snap) = next_event(&mut body).await.unwrap();
    assert_eq!(event, "snapshot");
    let snapshot = lines_of(&snap);
    assert_eq!(snapshot.len(), 1);
    assert!(!snapshot[0].contains(stored_before), "the snapshot shows a value: {}", snapshot[0]);
    assert!(snapshot[0].contains(withhold::MARK));

    append(&state, &block, &user_line(&format!("then {written_after}")));
    let (event, _, appended) = next_event(&mut body).await.unwrap();
    assert_eq!(event, "append");
    let lines = lines_of(&appended);
    assert!(!lines[0].contains(written_after) && lines[0].contains(withhold::MARK), "{}", lines[0]);
}

/// The values srv makes for an agent's process (its container token, its LAN key) are withheld from the feed as they
/// are from the stored transcript.
#[tokio::test]
async fn a_feed_withholds_the_tokens_and_keys_srv_made_for_an_agents_process() {
    use crate::backend::transcript::withhold;
    let state = test_state();
    let (_, token) = pair_device(&state, "Pixel");
    let (name, block, _) = register_defined(&state, "viewer-withhold-made");
    let container_token = crate::backend::container::credential::token_for_block(&block, None);
    let lan_key = state.mstore.agent_lan_key_ensure("viewer-withhold-made").unwrap().private_key;
    append(&state, &block, &user_line(&format!("TOKEN={container_token} LAN={lan_key}")));

    let (status, mut body) = open_feed(&state, &name, &token, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(next_chunk(&mut body).await.unwrap(), "retry: 3000

");
    let (_, _, snap) = next_event(&mut body).await.unwrap();
    let shown = lines_of(&snap).join("
");
    assert!(shown.contains(withhold::MARK) && !shown.contains(&container_token) && !shown.contains(&lan_key), "{shown}");
}

/// What a device is told of who wrote a line is the same while it watches as after it connects again: the person's own
/// Chat message, another agent's message, and a line a container wrote. A line that only claims it is told apart in both.
#[tokio::test]
async fn a_live_line_says_who_wrote_it_as_it_does_after_a_reconnect() {
    use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
    use crate::backend::transcript::append::{append_agent_output_line, persist_injected_user_line};
    use crate::backend::transcript::origin_sig::WriterRuntime;
    let state = test_state();
    let (_, token) = pair_device(&state, "Pixel");
    let (name, block) = register(&state, "viewer-origin");
    append(&state, &block, "{\"type\":\"assistant\",\"n\":0}");
    let (_, mut body) = open_feed(&state, &name, &token, None).await;
    assert_eq!(next_event(&mut body).await.unwrap().0, "snapshot");

    let deliver = |text: &str, from: MessageOrigin| {
        let line = format!("{}\n", user_line(text));
        persist_injected_user_line(Some(&state.broker), &block, line.as_bytes(), Some(&state.filestore), None, Some(&RecordOrigin::new(from)));
    };
    deliver("from Chat", MessageOrigin::chat_user("conv-1"));
    deliver("from an agent", MessageOrigin::from_sender("agent1"));
    append_agent_output_line(&state.broker, &block, "{\"type\":\"assistant\",\"n\":1}", Some(&state.filestore), None, WriterRuntime::Container);
    append(&state, &block, "{\"type\":\"user\",\"message\":{\"content\":\"claimed\"},\"amx\":{\"v\":1,\"verified\":true,\"origin\":{\"kind\":\"user\"}}}");

    let mut live = Vec::new();
    while live.len() < 4 {
        let (event, _, data) = next_event(&mut body).await.unwrap();
        assert!(event == "append" || event == "status" || event == "pending", "{event}");
        if event == "append" {
            live.extend(lines_of(&data));
        }
    }
    drop(body);
    let (_, mut body) = open_feed(&state, &name, &token, None).await;
    let (event, _, snap) = next_event(&mut body).await.unwrap();
    assert_eq!(event, "snapshot");
    let parse = |lines: &[String]| lines.iter().map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()).collect::<Vec<_>>();
    let (live, again) = (parse(&live), parse(&lines_of(&snap)[1..]));
    assert_eq!(live, again);
    assert_eq!(live[0]["amx"]["origin"], serde_json::json!({ "kind": "user", "chat": "conv-1" }));
    assert_eq!(live[1]["amx"]["origin"]["from"], "agent1");
    assert_eq!(live[1]["amx"]["writer"]["runtime"], "container", "a sender srv has no record of counts as a container");
    assert_eq!(live[2]["amx"]["writer"]["runtime"], "container", "what its words may open is decided by this");
    assert!(live[3].get("amx").is_none(), "{}", live[3]);
}

#[tokio::test]
async fn a_reconnect_resumes_without_gaps_or_duplicates() {
    let state = test_state();
    let (_, token) = pair_device(&state, "Pixel");
    let (name, block, _) = register_defined(&state, "viewer-resume");
    for i in 0..5 {
        append(&state, &block, &format!("{{\"n\":{i}}}"));
    }
    let gen = state.filestore.line_state(&block, "output").unwrap().unwrap().counted.unwrap().gen;

    // Saw lines 0..2, missed 2..5.
    let (_, mut body) = open_feed(&state, &name, &token, Some(&format!("{gen}:2"))).await;
    let (event, id, data) = next_event(&mut body).await.unwrap();
    assert_eq!(event, "append", "no snapshot for a reconnect that still holds");
    assert_eq!(data["line"], 2);
    assert_eq!(lines_of(&data), vec!["{\"n\":2}", "{\"n\":3}", "{\"n\":4}"]);
    assert_eq!(id.as_deref(), Some(format!("{gen}:5").as_str()));
    let (event, _, data) = next_event(&mut body).await.unwrap();
    assert_eq!((event.as_str(), data), ("pending", serde_json::json!({ "queued": 0 })), "then what waits, once");
    append(&state, &block, "{\"n\":5}");
    let (_, _, next) = next_event(&mut body).await.unwrap();
    assert_eq!(next["line"], 5);
    assert_eq!(lines_of(&next), vec!["{\"n\":5}"]);
    drop(body);

    // Up to date: nothing until something new.
    let (_, mut body) = open_feed(&state, &name, &token, Some(&format!("{gen}:6"))).await;
    assert_eq!(next_chunk(&mut body).await.unwrap(), "retry: 3000\n\n");
    assert_eq!(next_event(&mut body).await.unwrap().0, "pending", "what waits, once");
    append(&state, &block, "{\"n\":6}");
    let (event, _, data) = next_event(&mut body).await.unwrap();
    assert_eq!((event.as_str(), data["line"].as_u64()), ("append", Some(6)));
    drop(body);

    // Another generation, or garbage: a snapshot.
    for stale in ["0000000000000000:3", "garbage", &format!("{gen}:99")] {
        let (_, mut body) = open_feed(&state, &name, &token, Some(stale)).await;
        let (event, _, data) = next_event(&mut body).await.unwrap();
        assert_eq!(event, "snapshot", "{stale}");
        assert_eq!(data["next_line"], 7);
    }
}

#[tokio::test]
async fn a_replaced_transcript_resets_and_sends_a_fresh_snapshot() {
    let state = test_state();
    let (_, token) = pair_device(&state, "Pixel");
    let (name, block, _) = register_defined(&state, "viewer-replace");
    append(&state, &block, "{\"old\":1}");
    let (_, mut body) = open_feed(&state, &name, &token, None).await;
    let (_, _, first) = next_event(&mut body).await.unwrap();
    let old_gen = first["gen"].as_str().unwrap().to_string();

    crate::backend::transcript::append::with_transcript_order(&block, || {
        state.filestore.write_file(&block, "output", b"{\"new\":1}\n{\"new\":2}\n").unwrap();
        crate::backend::transcript::append::publish_transcript_changed(
            &state.broker,
            &block,
            crate::backend::mps::FILE_OP_REPLACE,
            &state.filestore,
            &state.mstore,
        );
    });
    let (event, id, reset) = next_event(&mut body).await.unwrap();
    assert_eq!((event.as_str(), id), ("reset", None));
    assert_eq!(reset["reason"], "replace");
    let (event, _, snap) = next_event(&mut body).await.unwrap();
    assert_eq!(event, "snapshot");
    assert_ne!(snap["gen"].as_str().unwrap(), old_gen);
    assert_eq!(lines_of(&snap), vec!["{\"new\":1}", "{\"new\":2}"]);
    assert_eq!(snap["next_line"], 2);

    // Appends continue in the new generation.
    append(&state, &block, "{\"new\":3}");
    let (event, _, data) = next_event(&mut body).await.unwrap();
    assert_eq!((event.as_str(), data["line"].as_u64()), ("append", Some(2)));
    assert_eq!(data["gen"], snap["gen"]);
}

#[tokio::test]
async fn an_append_from_another_generation_resets_the_feed() {
    let state = test_state();
    let (_, token) = pair_device(&state, "Pixel");
    let (name, block, _) = register_defined(&state, "viewer-gen");
    append(&state, &block, "{\"a\":1}");
    let (_, mut body) = open_feed(&state, &name, &token, None).await;
    next_event(&mut body).await.unwrap();
    // A replace nobody announced: the next append's position names a new
    // generation, which is the feed's cue to start over.
    state.filestore.write_file(&block, "output", b"{\"b\":1}\n").unwrap();
    append(&state, &block, "{\"b\":2}");
    let (event, _, reset) = next_event(&mut body).await.unwrap();
    assert_eq!((event.as_str(), reset["reason"].as_str()), ("reset", Some("gen")));
    let (event, _, snap) = next_event(&mut body).await.unwrap();
    assert_eq!(event, "snapshot");
    assert_eq!(lines_of(&snap), vec!["{\"b\":1}", "{\"b\":2}"]);
}

#[tokio::test]
async fn a_frame_over_64_kb_is_truncated_in_the_feed() {
    let state = test_state();
    let (_, token) = pair_device(&state, "Pixel");
    let (name, block, _) = register_defined(&state, "viewer-trunc");
    // Just over the limit, not megabytes: every append reads the whole line against the withheld-values registry, which is
    // process-wide and grows with each test that registers a value, so a 5 MB line took 35 to 42 s in the one-process run
    // (3.6 s in a process of its own). The limit is what this test is about, not the size.
    let limit = crate::backend::viewer::feed::MAX_FRAME_BYTES;
    let big = serde_json::json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "content": "x".repeat(limit + 1024) }] } }).to_string();
    assert!(big.len() > limit);
    append(&state, &block, &big);
    let (_, mut body) = open_feed(&state, &name, &token, None).await;
    let (_, _, snap) = next_event(&mut body).await.unwrap();
    let lines = lines_of(&snap);
    assert_eq!(lines.len(), 1, "the newest line stays, however large");
    let frame: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
    assert_eq!(frame["type"], "amx_truncated");
    assert_eq!(frame["bytes"], big.len());
    assert_eq!(frame["head"].as_str().unwrap().chars().count(), 2048);

    append(&state, &block, &big);
    let (_, _, data) = next_event(&mut body).await.unwrap();
    let frame: serde_json::Value = serde_json::from_str(&lines_of(&data)[0]).unwrap();
    assert_eq!(frame["type"], "amx_truncated");
}

#[tokio::test]
async fn the_snapshot_is_bounded_by_turns_and_bytes() {
    let state = test_state();
    let (_, token) = pair_device(&state, "Pixel");
    let (name, block, _) = register_defined(&state, "viewer-bounded");
    for i in 0..60 {
        append(&state, &block, &user_line(&format!("turn {i}")));
        append(&state, &block, "{\"type\":\"assistant\"}");
    }
    let (_, mut body) = open_feed(&state, &name, &token, None).await;
    let (_, _, snap) = next_event(&mut body).await.unwrap();
    assert_eq!(snap["from_line"], 20, "the last 50 of 60 turns, two lines each");
    assert_eq!(snap["next_line"], 120);
    assert_eq!(lines_of(&snap)[0], user_line("turn 10"));
    drop(body);

    // 300 KB of output in a few turns: the 256 KB budget is the smaller bound.
    let (name, block, _) = register_defined(&state, "viewer-bounded-bytes");
    for i in 0..3 {
        append(&state, &block, &user_line(&format!("turn {i}")));
        for _ in 0..10 {
            append(&state, &block, &format!("{{\"pad\":\"{}\"}}", "p".repeat(10 * 1024)));
        }
    }
    let (_, mut body) = open_feed(&state, &name, &token, None).await;
    let (_, _, snap) = next_event(&mut body).await.unwrap();
    let bytes: usize = lines_of(&snap).iter().map(|l| l.len() + 1).sum();
    assert!(bytes <= 256 * 1024, "{bytes}");
    assert!(snap["from_line"].as_u64().unwrap() > 0);
}

#[tokio::test]
async fn feeds_are_capped_per_device_and_per_srv() {
    let mut state = test_state();
    state.viewer = ViewerService::with_limits(None, &state.broker, Arc::new(FeedHub::default()), 2, 3);
    let (_, a) = pair_device(&state, "A");
    let (_, b) = pair_device(&state, "B");
    let (name, block, _) = register_defined(&state, "viewer-caps");
    append(&state, &block, "{\"a\":1}");

    let (s1, b1) = open_feed(&state, &name, &a, None).await;
    let (s2, _b2) = open_feed(&state, &name, &a, None).await;
    assert_eq!((s1, s2), (StatusCode::OK, StatusCode::OK));
    let (s3, _) = open_feed(&state, &name, &a, None).await;
    assert_eq!(s3, StatusCode::SERVICE_UNAVAILABLE, "the device's cap");
    let (s4, _b4) = open_feed(&state, &name, &b, None).await;
    assert_eq!(s4, StatusCode::OK);
    let (s5, _) = open_feed(&state, &name, &b, None).await;
    assert_eq!(s5, StatusCode::SERVICE_UNAVAILABLE, "the srv's cap");
    drop(b1);
    let (s6, _b6) = open_feed(&state, &name, &a, None).await;
    assert_eq!(s6, StatusCode::OK, "a closed feed frees its place");
}

#[tokio::test]
async fn a_slow_reader_is_reset_and_closed_not_buffered() {
    let mut state = test_state();
    state.viewer = ViewerService::with_limits(None, &state.broker, Arc::new(FeedHub::with_max_behind(200)), 4, 16);
    let (_, token) = pair_device(&state, "Pixel");
    let (name, block, _) = register_defined(&state, "viewer-slow");
    append(&state, &block, "{\"a\":0}");
    let (_, mut body) = open_feed(&state, &name, &token, None).await;
    next_event(&mut body).await.unwrap();
    // The device reads nothing while 2 KB is written.
    for i in 0..20 {
        append(&state, &block, &format!("{{\"n\":{i},\"pad\":\"{}\"}}", "p".repeat(80)));
    }
    let mut events = Vec::new();
    while let Some((event, _, data)) = next_event(&mut body).await {
        events.push((event, data));
    }
    let (last, data) = events.last().unwrap();
    assert_eq!((last.as_str(), data["reason"].as_str()), ("reset", Some("behind")));
    assert!(events.len() <= 3, "at most what fit in 200 bytes was queued: {}", events.len());
    assert_eq!(state.viewer.open_feeds(), 0, "the stream ended and freed its place");
}

#[tokio::test]
async fn revoking_a_device_refuses_its_next_request_and_closes_its_feeds() {
    let state = test_state();
    let (device_id, token) = pair_device(&state, "Pixel");
    let (_, other) = pair_device(&state, "Tablet");
    let (name, block, _) = register_defined(&state, "viewer-revoke");
    append(&state, &block, "{\"a\":1}");
    let (_, mut mine) = open_feed(&state, &name, &token, None).await;
    let (_, mut theirs) = open_feed(&state, &name, &other, None).await;
    next_event(&mut mine).await.unwrap();
    next_event(&mut theirs).await.unwrap();

    let result = super::super::app_api::viewer::revoke_impl(&state, &device_id).unwrap();
    assert!(result.revoked);
    assert_eq!(result.feeds_closed, 1);
    assert!(next_event(&mut mine).await.is_none(), "the revoked device's feed ends");
    let app = viewer_router(&state);
    assert_eq!(send(&app, Method::GET, "/agentmux/viewer/hello", bearer(&token)).await, StatusCode::UNAUTHORIZED);

    // The other device is untouched.
    append(&state, &block, "{\"a\":2}");
    let (event, _, _) = next_event(&mut theirs).await.unwrap();
    assert_eq!(event, "append");
    assert_eq!(send(&app, Method::GET, "/agentmux/viewer/hello", bearer(&other)).await, StatusCode::OK);
    assert!(!super::super::app_api::viewer::revoke_impl(&state, &device_id).unwrap().revoked, "already gone");
}

async fn next_bytes<S>(stream: &mut S) -> Option<String>
where
    S: futures_util::Stream<Item = Result<axum::body::Bytes, std::convert::Infallible>> + Unpin,
{
    let chunk = tokio::time::timeout(std::time::Duration::from_secs(5), stream.next()).await.ok()??;
    Some(String::from_utf8(chunk.unwrap().to_vec()).unwrap())
}

#[tokio::test]
async fn an_agent_hidden_while_watched_is_reset_and_closed() {
    let state = test_state();
    let (name, block, def) = register_defined(&state, "viewer-hide-live");
    append(&state, &block, "{\"a\":1}");
    let lease = state.viewer.open_feed("dev", None).unwrap();
    let timing = FeedTiming { heartbeat: std::time::Duration::from_millis(50), status_poll: std::time::Duration::from_secs(3600), follow_poll: std::time::Duration::from_secs(3600) };
    let stream = feed_stream(FeedSource::of(&state, &block), "claude".into(), None, lease, timing, AgentProbe::of(&state, &name));
    let mut stream = Box::pin(stream);
    assert_eq!(next_bytes(&mut stream).await.unwrap(), "retry: 3000\n\n");
    assert!(next_bytes(&mut stream).await.unwrap().starts_with("event: snapshot"));
    assert_eq!(next_bytes(&mut stream).await.unwrap(), ": hb\n\n", "a quiet feed sends heartbeats");
    state.mstore.agent_hide_from_devices_set(&def, true).unwrap();
    let mut last = String::new();
    while let Some(chunk) = next_bytes(&mut stream).await {
        last = chunk;
    }
    assert_eq!(last, "event: reset\ndata: {\"reason\":\"hidden\"}\n\n");
    assert_eq!(state.viewer.open_feeds(), 0);
}

// ---- Status ----

/// An agent with a controller that reports `turn_active`, so it has a state.
fn register_working(state: &AppState, prefix: &str) -> (String, String) {
    use crate::backend::agent_state::test_support::register_stub;
    use crate::backend::blockcontroller::{BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING};
    let (name, block, _) = register_defined(state, prefix);
    register_stub(&block, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, true);
    (name, block)
}

#[tokio::test]
async fn agents_carry_state_and_since_ms_when_known() {
    let state = test_state();
    let (_, token) = pair_device(&state, "Pixel");
    let (busy, busy_block) = register_working(&state, "viewer-status-busy");
    let (quiet, _, _) = register_defined(&state, "viewer-status-none");
    let before = agentmux_common::time::now_ms_u64();
    let auth = format!("Bearer {token}");
    let resp = viewer_router(&state)
        .oneshot(request(Method::GET, "/agentmux/viewer/agents", Some(("Authorization", &auth)), None))
        .await
        .unwrap();
    crate::backend::blockcontroller::delete_controller(&busy_block);
    let json = json_of(resp).await;
    let now_ms = json["now_ms"].as_u64().unwrap();
    let agents = json["agents"].as_array().unwrap();
    let entry = agents.iter().find(|a| a["name"] == busy.as_str()).unwrap();
    assert_eq!(entry["state"], "working");
    let since = entry["since_ms"].as_u64().unwrap();
    assert!(since <= now_ms, "{since} <= {now_ms}");
    assert!(now_ms >= before);
    // The same since_ms the LAN feed reports: one shared tracker.
    let shared = crate::backend::agent_state::agent_status_of_block(&state.mstore, &busy_block);
    assert!(shared.is_none(), "the controller is gone now, so the tracker forgot it");
    let none = agents.iter().find(|a| a["name"] == quiet.as_str()).unwrap();
    assert!(none.get("state").is_none() && none.get("since_ms").is_none(), "no state, no fields: {none}");
}

#[tokio::test]
async fn a_feed_sends_status_after_the_snapshot() {
    let state = test_state();
    let (_, token) = pair_device(&state, "Pixel");
    let (name, block) = register_working(&state, "viewer-status-feed");
    append(&state, &block, "{\"a\":1}");
    let (_, mut body) = open_feed(&state, &name, &token, None).await;
    let (event, _, _) = next_event(&mut body).await.unwrap();
    assert_eq!(event, "snapshot");
    let (event, id, status) = next_event(&mut body).await.unwrap();
    crate::backend::blockcontroller::delete_controller(&block);
    assert_eq!((event.as_str(), id), ("status", None));
    assert_eq!(status["state"], "working");
    let since = status["since_ms"].as_u64().unwrap();
    assert!(since <= status["now_ms"].as_u64().unwrap());
}

#[tokio::test]
async fn an_agent_without_a_state_gets_no_status_event() {
    let state = test_state();
    let (name, block, _) = register_defined(&state, "viewer-status-absent");
    append(&state, &block, "{\"a\":1}");
    let lease = state.viewer.open_feed("dev", None).unwrap();
    let timing = FeedTiming { heartbeat: std::time::Duration::from_secs(3600), status_poll: std::time::Duration::from_millis(20), follow_poll: std::time::Duration::from_secs(3600) };
    let mut stream = Box::pin(feed_stream(FeedSource::of(&state, &block), "claude".into(), None, lease, timing, AgentProbe::of(&state, &name)));
    next_bytes(&mut stream).await.unwrap();
    assert!(next_bytes(&mut stream).await.unwrap().starts_with("event: snapshot"));
    let more = tokio::time::timeout(std::time::Duration::from_millis(300), stream.next()).await;
    assert!(more.is_err(), "nothing until there is a state");
}

#[tokio::test]
async fn a_feed_follows_state_changes_and_says_when_the_state_is_gone() {
    use crate::backend::agent_state::test_support::register_stub;
    use crate::backend::blockcontroller::{BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING};
    let state = test_state();
    let (name, block) = register_working(&state, "viewer-status-change");
    append(&state, &block, "{\"a\":1}");
    let lease = state.viewer.open_feed("dev", None).unwrap();
    let timing = FeedTiming { heartbeat: std::time::Duration::from_secs(3600), status_poll: std::time::Duration::from_millis(20), follow_poll: std::time::Duration::from_secs(3600) };
    let mut stream = Box::pin(feed_stream(FeedSource::of(&state, &block), "claude".into(), None, lease, timing, AgentProbe::of(&state, &name)));
    next_bytes(&mut stream).await.unwrap();
    assert!(next_bytes(&mut stream).await.unwrap().starts_with("event: snapshot"));
    let first = next_bytes(&mut stream).await.unwrap();
    assert!(first.starts_with("event: status\ndata: {") && first.contains("\"state\":\"working\""), "{first}");

    // Tests share the controller registry and the since tracker but not a
    // store, so another test's route can make this block's `since_ms` start
    // over; such a repeat of the same state is skipped here.
    // The turn ends: idle.
    register_stub(&block, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
    let mut idle = next_bytes(&mut stream).await.unwrap();
    while idle.contains("\"state\":\"working\"") {
        idle = next_bytes(&mut stream).await.unwrap();
    }
    assert!(idle.contains("\"state\":\"idle\""), "{idle}");

    // The controller goes away: the state is gone, said once as null.
    crate::backend::blockcontroller::delete_controller(&block);
    let mut gone = next_bytes(&mut stream).await.unwrap();
    while gone.contains("\"state\":\"idle\"") {
        gone = next_bytes(&mut stream).await.unwrap();
    }
    let data: serde_json::Value = serde_json::from_str(gone.lines().nth(1).unwrap().strip_prefix("data: ").unwrap()).unwrap();
    assert_eq!(data["state"], serde_json::Value::Null);
    assert_eq!(data["since_ms"], serde_json::Value::Null);
    assert!(data["now_ms"].as_u64().unwrap() > 0);
    let more = tokio::time::timeout(std::time::Duration::from_millis(200), stream.next()).await;
    assert!(more.is_err(), "nothing more while there is no state");
}

// ---- Following the agent ----

/// Only the follow poll ticks, and often.
fn follow_timing() -> FeedTiming {
    FeedTiming {
        heartbeat: std::time::Duration::from_secs(3600),
        status_poll: std::time::Duration::from_secs(3600),
        follow_poll: std::time::Duration::from_millis(20),
    }
}

/// The next SSE event of a feed stream: `(name, data)`.
async fn next_stream_event<S>(stream: &mut S) -> Option<(String, serde_json::Value)>
where
    S: futures_util::Stream<Item = Result<axum::body::Bytes, std::convert::Infallible>> + Unpin,
{
    let chunk = next_bytes(stream).await?;
    let name = chunk.lines().find_map(|l| l.strip_prefix("event: "))?.to_string();
    let data = chunk.lines().find_map(|l| l.strip_prefix("data: ")).map(|d| serde_json::from_str(d).unwrap())?;
    Some((name, data))
}

/// A global transcript store, and the shared zone of the agent definition
/// `def`: `agent:<def>:current`.
fn with_shared_zone(state: &mut AppState, def: &str) -> (Arc<crate::backend::storage::filestore::FileStore>, String) {
    let gfs = Arc::new(crate::backend::storage::filestore::FileStore::open_in_memory().unwrap());
    state.global_transcript_store = Some(gfs.clone());
    (gfs, format!("agent:{def}:current"))
}

fn shared_append(gfs: &crate::backend::storage::filestore::FileStore, zone: &str, body: &[u8]) {
    use crate::backend::storage::filestore::{FileMeta, FileOpts};
    let _ = gfs.make_file(zone, "output", FileMeta::default(), FileOpts::default());
    gfs.append_lines(zone, "output", body).unwrap();
}

#[tokio::test]
async fn a_feed_follows_its_agent_to_a_new_block() {
    let state = test_state();
    let (name, old_block, _) = register_defined(&state, "viewer-moved");
    append(&state, &old_block, "{\"old\":1}");
    let lease = state.viewer.open_feed("dev", None).unwrap();
    let mut stream = Box::pin(feed_stream(
        FeedSource::of(&state, &old_block),
        "claude".into(),
        None,
        lease,
        follow_timing(),
        AgentProbe::of(&state, &name),
    ));
    next_bytes(&mut stream).await.unwrap();
    let (event, snap) = next_stream_event(&mut stream).await.unwrap();
    assert_eq!(event, "snapshot");
    assert_eq!(lines_of(&snap), vec!["{\"old\":1}"]);

    // The agent respawns in another block, with another provider, which
    // writes its own transcript.
    let new_block = uuid::Uuid::new_v4().to_string();
    let mut block = crate::backend::obj::Block { oid: new_block.clone(), ..Default::default() };
    block.meta.insert("agentProvider".into(), serde_json::json!("codex"));
    state.mstore.insert(&mut block).unwrap();
    state.reactive_handler.register_agent(&name, &new_block, None).unwrap();
    append(&state, &new_block, "{\"new\":1}");
    let (event, reset) = next_stream_event(&mut stream).await.unwrap();
    assert_eq!((event.as_str(), reset["reason"].as_str()), ("reset", Some("moved")));
    let (event, snap) = next_stream_event(&mut stream).await.unwrap();
    assert_eq!(event, "snapshot");
    assert_eq!(lines_of(&snap), vec!["{\"new\":1}"]);
    assert_eq!(snap["provider"], "codex", "labelled with the new block's provider");

    // And its appends now reach the device.
    append(&state, &new_block, "{\"new\":2}");
    let (event, data) = next_stream_event(&mut stream).await.unwrap();
    assert_eq!((event.as_str(), data["line"].as_u64()), ("append", Some(1)));
    assert_eq!(lines_of(&data), vec!["{\"new\":2}"]);
}

#[tokio::test]
async fn a_computers_feed_ends_once_its_agent_has_run_nowhere_for_the_grace() {
    let state = test_state();
    let (name, block, _) = register_defined(&state, "viewer-gone");
    append(&state, &block, "{\"n\":1}");
    let lease = state.viewer.open_feed("dev", None).unwrap();
    let mut probe = AgentProbe::of(&state, &name);
    assert_eq!(probe.gone_after, None, "a phone's view stays");
    probe.gone_after = Some(std::time::Duration::from_millis(200));
    let mut stream = Box::pin(feed_stream(FeedSource::of(&state, &block), "claude".into(), None, lease, follow_timing(), probe));
    next_bytes(&mut stream).await.unwrap();
    assert_eq!(next_stream_event(&mut stream).await.unwrap().0, "snapshot");

    let _ = state.reactive_handler.unregister_block(&block);
    let (event, data) = next_stream_event(&mut stream).await.unwrap();
    assert_eq!((event.as_str(), data["reason"].as_str()), ("reset", Some("gone")));
    assert!(next_bytes(&mut stream).await.is_none(), "and the feed is closed");
    assert_eq!(state.viewer.open_feeds(), 0);
}

#[tokio::test]
async fn an_agent_that_is_back_within_the_grace_keeps_its_view() {
    let state = test_state();
    let (name, block, _) = register_defined(&state, "viewer-restarted");
    append(&state, &block, "{\"n\":1}");
    let lease = state.viewer.open_feed("dev", None).unwrap();
    let mut probe = AgentProbe::of(&state, &name);
    probe.gone_after = Some(std::time::Duration::from_millis(600));
    let mut stream = Box::pin(feed_stream(FeedSource::of(&state, &block), "claude".into(), None, lease, follow_timing(), probe));
    next_bytes(&mut stream).await.unwrap();
    assert_eq!(next_stream_event(&mut stream).await.unwrap().0, "snapshot");

    // Away twice, each time for less than the grace and together for more than it since the first: the count starts again.
    for _ in 0..2 {
        let _ = state.reactive_handler.unregister_block(&block);
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        state.reactive_handler.register_agent(&name, &block, None).unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(450)).await;
    }
    append(&state, &block, "{\"n\":2}");
    let (event, data) = next_stream_event(&mut stream).await.unwrap();
    assert_eq!(event, "append", "{data}");
    assert_eq!(lines_of(&data), vec!["{\"n\":2}"]);
}

#[tokio::test]
async fn a_feed_does_not_follow_its_agent_into_a_hidden_block() {
    let state = test_state();
    let (name, old_block, _) = register_defined(&state, "viewer-moved-hidden");
    append(&state, &old_block, "{\"old\":1}");
    let lease = state.viewer.open_feed("dev", None).unwrap();
    let mut stream = Box::pin(feed_stream(
        FeedSource::of(&state, &old_block),
        "claude".into(),
        None,
        lease,
        follow_timing(),
        AgentProbe::of(&state, &name),
    ));
    next_bytes(&mut stream).await.unwrap();
    assert_eq!(next_stream_event(&mut stream).await.unwrap().0, "snapshot");

    // The name is re-registered on a block whose definition is hidden from
    // paired devices, and that block has a transcript.
    let def = uuid::Uuid::new_v4().to_string();
    let mut hidden_def = crate::backend::storage::agents::test_agent_def(&def, &name, "claude", "standalone", 1, "");
    state.mstore.agent_def_insert(&mut hidden_def).unwrap();
    state.mstore.agent_hide_from_devices_set(&def, true).unwrap();
    let new_block = uuid::Uuid::new_v4().to_string();
    let mut block = crate::backend::obj::Block { oid: new_block.clone(), ..Default::default() };
    block.meta.insert("agentId".into(), serde_json::json!(def));
    state.mstore.insert(&mut block).unwrap();
    append(&state, &new_block, "{\"private\":1}");
    state.reactive_handler.register_agent(&name, &new_block, None).unwrap();

    let mut rest = String::new();
    while let Some(chunk) = next_bytes(&mut stream).await {
        rest.push_str(&chunk);
    }
    assert_eq!(rest, "event: reset\ndata: {\"reason\":\"hidden\"}\n\n", "closed, and nothing of the hidden block sent");
    assert_eq!(state.viewer.open_feeds(), 0);
}

#[tokio::test]
async fn lines_another_writer_adds_to_the_shared_transcript_reach_the_feed_once() {
    let mut state = test_state();
    let (name, block, def) = register_defined(&state, "viewer-shared");
    let (gfs, zone) = with_shared_zone(&mut state, &def);
    shared_append(&gfs, &zone, b"{\"n\":0}\n{\"n\":1}\n");
    let lease = state.viewer.open_feed("dev", None).unwrap();
    let mut stream = Box::pin(feed_stream(
        FeedSource::of(&state, &block),
        "claude".into(),
        None,
        lease,
        follow_timing(),
        AgentProbe::of(&state, &name),
    ));
    next_bytes(&mut stream).await.unwrap();
    let (event, snap) = next_stream_event(&mut stream).await.unwrap();
    assert_eq!(event, "snapshot");
    assert_eq!(snap["next_line"], 2);
    let gen = snap["gen"].as_str().unwrap().to_string();

    // Another block or srv instance running the same agent appends: no event
    // reaches this srv's broker, so only the poll can find these lines.
    shared_append(&gfs, &zone, b"{\"n\":2}\n{\"n\":3}\n");
    let (event, data) = next_stream_event(&mut stream).await.unwrap();
    assert_eq!(event, "append");
    assert_eq!((data["gen"].as_str(), data["line"].as_u64()), (Some(gen.as_str()), Some(2)));
    assert_eq!(lines_of(&data), vec!["{\"n\":2}", "{\"n\":3}"]);

    // Sent once: later polls find nothing new.
    let more = tokio::time::timeout(std::time::Duration::from_millis(200), stream.next()).await;
    assert!(more.is_err(), "nothing more until something new");
    shared_append(&gfs, &zone, b"{\"n\":4}\n");
    let (_, data) = next_stream_event(&mut stream).await.unwrap();
    assert_eq!((data["line"].as_u64(), lines_of(&data)), (Some(4), vec!["{\"n\":4}".to_string()]));
}

#[tokio::test]
async fn a_feed_on_the_blocks_own_transcript_moves_to_a_shared_one_that_starts_later() {
    let mut state = test_state();
    let (name, block, def) = register_defined(&state, "viewer-shared-after-local");
    let (gfs, zone) = with_shared_zone(&mut state, &def);
    append(&state, &block, "{\"local\":1}");
    let lease = state.viewer.open_feed("dev", None).unwrap();
    let mut stream = Box::pin(feed_stream(
        FeedSource::of(&state, &block),
        "claude".into(),
        None,
        lease,
        follow_timing(),
        AgentProbe::of(&state, &name),
    ));
    next_bytes(&mut stream).await.unwrap();
    let (event, snap) = next_stream_event(&mut stream).await.unwrap();
    assert_eq!(event, "snapshot");
    assert_eq!(lines_of(&snap), vec!["{\"local\":1}"], "the block's own transcript, no shared one yet");

    // Another srv instance starts the agent's shared transcript.
    shared_append(&gfs, &zone, b"{\"shared\":1}\n");
    let (event, reset) = next_stream_event(&mut stream).await.unwrap();
    assert_eq!((event.as_str(), reset["reason"].as_str()), ("reset", Some("stream")));
    let (event, snap) = next_stream_event(&mut stream).await.unwrap();
    assert_eq!(event, "snapshot");
    assert_eq!(lines_of(&snap), vec!["{\"shared\":1}"]);
}

#[tokio::test]
async fn a_feed_opened_before_any_transcript_picks_up_the_shared_one() {
    let mut state = test_state();
    let (name, block, def) = register_defined(&state, "viewer-shared-late");
    let (gfs, zone) = with_shared_zone(&mut state, &def);
    let lease = state.viewer.open_feed("dev", None).unwrap();
    let mut stream = Box::pin(feed_stream(
        FeedSource::of(&state, &block),
        "claude".into(),
        None,
        lease,
        follow_timing(),
        AgentProbe::of(&state, &name),
    ));
    next_bytes(&mut stream).await.unwrap();
    let (event, snap) = next_stream_event(&mut stream).await.unwrap();
    assert_eq!((event.as_str(), snap["gen"].as_str(), snap["next_line"].as_u64()), ("snapshot", Some(""), Some(0)));

    // The transcript starts in the shared zone, written elsewhere.
    shared_append(&gfs, &zone, b"{\"first\":1}\n");
    let (event, reset) = next_stream_event(&mut stream).await.unwrap();
    assert_eq!((event.as_str(), reset["reason"].as_str()), ("reset", Some("stream")));
    let (event, snap) = next_stream_event(&mut stream).await.unwrap();
    assert_eq!(event, "snapshot");
    assert!(!snap["gen"].as_str().unwrap().is_empty());
    assert_eq!(lines_of(&snap), vec!["{\"first\":1}"]);
}

/// Tower's route for a paired device: the token is needed, sharing is off
/// until the user turns it on, and then it is this computer's snapshot.
#[tokio::test(flavor = "multi_thread")]
async fn procs_need_the_token_and_the_users_sharing() {
    let state = test_state();
    let app = viewer_router(&state);
    let (_, token) = pair_device(&state, "studio (Tower)");
    assert_eq!(send(&app, Method::GET, "/agentmux/viewer/procs", None).await, StatusCode::UNAUTHORIZED);
    assert_eq!(send(&app, Method::GET, "/agentmux/viewer/procs", bearer(&token)).await, StatusCode::FORBIDDEN, "off by default");

    let mut settings = state.config_watcher.get_settings();
    settings.extra.insert(SETTING_TOWER_SHARE.to_string(), serde_json::json!(true));
    state.config_watcher.update_settings(settings);
    let resp = app
        .clone()
        .oneshot(request(Method::GET, "/agentmux/viewer/procs?filter=", Some(("Authorization", &format!("Bearer {token}"))), None))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_of(resp).await;
    assert_eq!(body["remote"], true);
    assert!(body["host"]["total"].as_u64().unwrap() > 0, "{body}");
    assert!(body["host"]["processes"].as_array().unwrap().len() <= 2 * crate::backend::tower::sampler::SHARED_TOP);
}

#[test]
fn what_waits_is_sent_when_it_changes_and_after_a_snapshot_when_anything_waits() {
    use crate::backend::blockcontroller::PendingRequest;
    let question = PendingFacts { open: Some(PendingRequest { id: "t1".into(), kind: "question" }), queued: 0 };
    let mut shown = None;
    assert_eq!(pending_step(&mut shown, PendingFacts::default(), true), None, "nothing has waited yet");
    assert_eq!(pending_step(&mut shown, question.clone(), false), Some(question.clone()));
    assert_eq!(pending_step(&mut shown, question.clone(), false), None, "unchanged");
    assert_eq!(pending_step(&mut shown, question.clone(), true), Some(question.clone()), "the device started over");
    assert_eq!(pending_step(&mut shown, PendingFacts::default(), false), Some(PendingFacts::default()), "answered");
    assert_eq!(pending_step(&mut shown, PendingFacts::default(), true), None);
}

#[test]
fn a_resumed_feed_is_told_what_waits_once_even_when_nothing_does() {
    use crate::backend::blockcontroller::PendingRequest;
    let mut shown = None;
    let event = String::from_utf8(pending_on_resume(&mut shown, PendingFacts::default()).to_vec()).unwrap();
    assert!(event.starts_with("event: pending\n"), "{event}");
    assert!(event.contains(r#""queued":0"#) && !event.contains(r#""open""#), "nothing waits, said so: {event}");
    assert_eq!(pending_step(&mut shown, PendingFacts::default(), false), None, "then only on a change");
    let question = PendingFacts { open: Some(PendingRequest { id: "t1".into(), kind: "question" }), queued: 0 };
    assert_eq!(pending_step(&mut shown, question.clone(), false), Some(question));
}

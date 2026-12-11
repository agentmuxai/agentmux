// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The service notice route: who may call it, and what this install's registry makes of what it signs.

use super::*;
use crate::backend::jekt_service_send::{b64url, Kind, Signer};
use crate::backend::jekt_services::{Entry, Services, Tier};

const NOW: i64 = 1_796_000_000;
const ID: &str = "svc-route-0001";
const INSTANCE: &str = "abcdefghijklmnopqrstuvwxyz";

/// A root with a signers file naming the signer `ci`, whose key is made from seed `[7; 32]`.
fn root(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("amx-notice-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("ci.key"), format!("{}\n", b64url(&[7; 32]))).unwrap();
    std::fs::write(dir.join(jekt_service_send::FILE), r#"{"signers":[{"name":"ci","key_file":"ci.key"}]}"#).unwrap();
    dir
}

fn registry(kinds: Vec<Kind>, to: &str) -> Services {
    Services(vec![Entry { name: "ci".into(), keys: vec![Signer::new("ci", [7; 32]).verifying_key()], kinds, max_tier: Tier::Coord, to: vec![to.into()] }])
}

fn request(signer: &str, kind: &str) -> NoticeRequest {
    NoticeRequest { signer: signer.into(), to: "parlo".into(), kind: kind.into(), text: "the build passed".into(), sensitive: false, expires_in: None }
}

#[tokio::test]
async fn an_agents_token_is_refused_on_the_route_and_nothing_is_delivered() {
    let state = crate::server::tests::test_state();
    let agent = Some(Extension(Caller::Agent { uid: "uid-an-agent".into() }));
    let resp = handle_service_notice(State(state), agent, Json(request("ci", "status"))).await;
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    let body = axum::body::to_bytes(resp.into_body(), 4096).await.unwrap();
    let said: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(said["success"], false);
    assert!(said["error"].as_str().unwrap().contains("not by an agent"), "{said}");
}

#[test]
fn a_signer_missing_from_the_registry_is_refused_with_the_registrys_code() {
    let dir = root("missing");
    let refused = prepare(&dir, &Services(Vec::new()), INSTANCE, &request("ci", "status"), ID, NOW).unwrap_err();
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.body["refused"], true);
    assert_eq!(refused.body["refused_reason"], "jekt_v2_not_certified", "{}", refused.body);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_kind_or_recipient_the_registry_entry_does_not_allow_is_refused_as_not_permitted() {
    let dir = root("permit");
    let wrong_kind = prepare(&dir, &registry(vec![Kind::Info], "*"), INSTANCE, &request("ci", "status"), ID, NOW).unwrap_err();
    assert_eq!(wrong_kind.body["refused_reason"], "jekt_v2_not_permitted");
    let wrong_agent = prepare(&dir, &registry(vec![Kind::Status], "someone-else"), INSTANCE, &request("ci", "status"), ID, NOW).unwrap_err();
    assert_eq!(wrong_agent.body["refused_reason"], "jekt_v2_not_permitted");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_notice_the_registry_accepts_is_delivered_as_that_service_with_the_entrys_tier() {
    let dir = root("accepted");
    let (text, delivery) = prepare(&dir, &registry(vec![Kind::Status], "*"), INSTANCE, &request("ci", "status"), ID, NOW).unwrap();
    assert_eq!((text.as_str(), delivery.kind, delivery.reply), ("the build passed", "status", "none"));
    let admitted = delivery.service.clone().expect("admitted as a service");
    assert_eq!((admitted.name.as_str(), admitted.tier), ("ci", Tier::Coord));
    let req = request_for("parlo", "ci", text, delivery);
    assert_eq!((req.source_agent.as_deref(), req.delivery_tier.as_deref(), req.reply.as_deref()), (Some("ci"), Some("host"), Some("none")));
    assert!(req.request_id.is_none(), "never held or replayed without what the registry admitted it as");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_signer_nobody_configured_and_a_kind_a_service_may_not_send_are_a_bad_request() {
    let dir = root("bad");
    let unknown = prepare(&dir, &registry(vec![Kind::Status], "*"), INSTANCE, &request("other", "status"), ID, NOW).unwrap_err();
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST);
    assert!(unknown.body["error"].as_str().unwrap().contains("no signer named other"), "{}", unknown.body);
    let work = prepare(&dir, &registry(vec![Kind::Status], "*"), INSTANCE, &request("ci", "work"), ID, NOW).unwrap_err();
    assert_eq!(work.status, StatusCode::BAD_REQUEST);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_notice_that_expires_is_not_delivered_after_its_expiry() {
    let dir = root("expiry");
    let asked = NoticeRequest { expires_in: Some(600), ..request("ci", "status") };
    let (text, delivery) = prepare(&dir, &registry(vec![Kind::Status], "*"), INSTANCE, &asked, ID, NOW).unwrap();
    assert_eq!(request_for("parlo", "ci", text, delivery).expires_at_ms, Some((NOW + 600) * 1000), "the envelope's expiry, in milliseconds");
    let (text, delivery) = prepare(&dir, &registry(vec![Kind::Status], "*"), INSTANCE, &request("ci", "status"), ID, NOW).unwrap();
    assert_eq!(request_for("parlo", "ci", text, delivery).expires_at_ms, None, "a notice that asked for none has none");
    let _ = std::fs::remove_dir_all(dir);
}

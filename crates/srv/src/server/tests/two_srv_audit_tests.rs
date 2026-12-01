// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The host's Audit rows for what a paired computer does, over the real pinned listener
//! (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §5.5): its pairing, a
//! wrong pairing code, its feed, and its sends, refused, not delivered or delivered to a running agent (with its
//! line's position), each naming the computer and how the host knows it, and never a message's text.

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use tower::ServiceExt;

use super::two_srv::{start_host, start_viewer, start_viewer_pinned_to};
use crate::backend::reactive::get_global_handler;
use crate::backend::reactive::types::AuditLogEntry;

/// The host's viewer rows that name `needle` (a device id, or a name), newest first. Tests share the handler.
fn rows_about(needle: &str) -> Vec<AuditLogEntry> {
    get_global_handler()
        .get_audit_log(100)
        .into_iter()
        .filter(|e| e.outcome.as_deref().is_some_and(|o| o.starts_with("viewer.")))
        .filter(|e| e.reason.as_deref().is_some_and(|r| r.contains(needle)) || e.source_agent.as_deref().is_some_and(|s| s.contains(needle)))
        .collect()
}

fn acts(rows: &[AuditLogEntry]) -> Vec<(String, bool)> {
    rows.iter().map(|r| (r.outcome.clone().unwrap_or_default(), r.success)).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_host_records_a_computers_pairing_feed_and_sends_by_name_and_never_their_text() {
    let host = start_host();
    let viewer = start_viewer(&host);
    let agent = host.seed_agent("two-srv-audit");
    host.allow_computers(true);
    let device = viewer.pair_as(&host, "audit-studio", Some("computer")).await.unwrap();
    let paired = rows_about(&device.device_id);
    assert_eq!(acts(&paired), [("viewer.pair".to_string(), true)]);
    assert_eq!(paired[0].source_agent.as_deref(), Some("audit-studio (computer)"));
    assert!(paired[0].reason.as_deref().unwrap().contains("the pairing code shown on this computer"));

    let mut feed = viewer.open_feed_as_computer(&device, &host, &agent.name).await.unwrap();
    assert_eq!(feed.next_event().await.expect("the snapshot").0, "snapshot");
    let opened = rows_about(&device.device_id);
    assert_eq!(opened[0].outcome.as_deref(), Some("viewer.feed-open"));
    assert_eq!(opened[0].target_agent, agent.name);
    assert!(opened[0].reason.as_deref().unwrap().contains("signed by its paired key"), "a computer's feed open is signed");

    // Sending is off until the host's person turns it on.
    let (status, _) = viewer.send(&device, &agent.name, "the secret plan", true).await.unwrap();
    assert_eq!(status, reqwest::StatusCode::FORBIDDEN);
    // On, but unsigned (what a stolen token alone could send).
    host.allow_send(&device);
    let (status, _) = viewer.send(&device, &agent.name, "the secret plan", false).await.unwrap();
    assert_eq!(status, reqwest::StatusCode::FORBIDDEN);
    // Signed, to an agent nothing runs for here: not delivered.
    let (status, _) = viewer.send(&device, &agent.name, "the secret plan", true).await.unwrap();
    assert_eq!(status, reqwest::StatusCode::CONFLICT);

    let rows = rows_about(&device.device_id);
    let sends: Vec<_> = rows.iter().filter(|r| r.outcome.as_deref() == Some("viewer.send")).collect();
    let errors: Vec<_> = sends.iter().map(|r| (r.success, r.error_message.clone().unwrap_or_default())).collect();
    assert_eq!(
        errors,
        [
            (false, "not delivered".to_string()),
            (false, "the request is not signed".to_string()),
            (false, "sending is off for this device".to_string()),
        ]
    );
    assert!(sends.iter().all(|r| r.target_agent == agent.name && r.source_agent.as_deref() == Some("audit-studio (computer)")));
    assert!(!format!("{rows:?}").contains("secret plan"), "never a message's text");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_code_is_recorded_only_while_a_code_is_shown_under_the_name_it_gave() {
    let host = start_host();
    // No pairing under way: a guess at the route is refused and not recorded, so a peer can't fill the Audit.
    assert_eq!(present(&host, "AAAAAAAAAA", "audit-wrong-code").await, StatusCode::UNAUTHORIZED);
    assert!(rows_about("audit-wrong-code").is_empty());

    let _shown = host.new_pairing_code();
    assert_eq!(present(&host, "AAAAAAAAAA", "audit-wrong-code").await, StatusCode::UNAUTHORIZED);
    let rows = rows_about("audit-wrong-code");
    assert_eq!(acts(&rows), [("viewer.pair".to_string(), false)]);
    assert_eq!(rows[0].source_agent.as_deref(), Some("audit-wrong-code (phone)"));
    assert_eq!(rows[0].error_message.as_deref(), Some("a wrong pairing code"));
    let reason = rows[0].reason.as_deref().unwrap();
    assert!(reason.contains("unpaired device") && !reason.contains("paired phone"), "{reason}");
}

#[tokio::test(flavor = "multi_thread")]
async fn each_send_outcome_writes_exactly_its_one_row_and_a_delivered_one_names_its_line() {
    let host = start_host();
    let viewer = start_viewer(&host);
    let agent = host.seed_agent("two-srv-audit-sends");
    let _stdin = host.run(&agent);
    host.allow_computers(true);
    let device = viewer.pair_as(&host, "audit-sender", Some("computer")).await.unwrap();
    let sends = || -> Vec<(bool, String)> {
        let rows = rows_about(&device.device_id);
        let sends = rows.iter().filter(|r| r.outcome.as_deref() == Some("viewer.send"));
        sends.map(|r| (r.success, r.error_message.clone().unwrap_or_default())).collect()
    };

    // Refused (403): one failed row.
    let (status, _) = viewer.send(&device, &agent.name, "the secret plan", true).await.unwrap();
    assert_eq!(status, reqwest::StatusCode::FORBIDDEN);
    assert_eq!(sends(), [(false, "sending is off for this device".to_string())]);

    // Delivered (202) to a running agent: one row, when its line is stored, naming the line and not the text.
    host.allow_send(&device);
    let (status, body) = viewer.send(&device, &agent.name, "the secret plan", true).await.unwrap();
    assert_eq!(status, reqwest::StatusCode::ACCEPTED, "{body}");
    assert_eq!(body["state"], "delivered");
    let rows = rows_about(&device.device_id);
    let delivered: Vec<_> = rows.iter().filter(|r| r.outcome.as_deref() == Some("viewer.send") && r.success).collect();
    assert_eq!(delivered.len(), 1, "{rows:?}");
    let reason = delivered[0].reason.as_deref().unwrap();
    assert!(reason.contains("signed by its paired key"), "{reason}");
    assert!(reason.contains("line ") || reason.contains("position is not known"), "{reason}");
    assert_eq!((delivered[0].source_agent.as_deref(), delivered[0].target_agent.as_str()), (Some("audit-sender (computer)"), agent.name.as_str()));
    assert!(!format!("{rows:?}").contains("secret plan"), "never a message's text");

    // A device pinned to another certificate refuses the host before sending anything: no row here.
    let wrong_pin = start_viewer_pinned_to(&host, &"0".repeat(64));
    assert!(wrong_pin.send(&device, &agent.name, "the secret plan", true).await.is_err());
    // Revoked (401): its token proves no device any more, so no row (an unproven request recorded would let anyone
    // fill the Audit).
    host.revoke(&device);
    let (status, _) = viewer.send(&device, &agent.name, "the secret plan", true).await.unwrap();
    assert_eq!(status, reqwest::StatusCode::UNAUTHORIZED);

    assert_eq!(sends(), [(true, String::new()), (false, "sending is off for this device".to_string())]);
}

/// Presents `code` under the name `device_name` to `host`'s pair route.
async fn present(host: &super::two_srv::Host, code: &str, device_name: &str) -> StatusCode {
    let body = serde_json::json!({ "code": code, "device_name": device_name }).to_string();
    let req = Request::builder()
        .method(Method::POST)
        .uri("/agentmux/viewer/pair")
        .header("Content-Type", "application/json")
        .body(Body::from(body))
        .unwrap();
    crate::server::http_viewer::build_viewer_router(host.state.clone()).oneshot(req).await.unwrap().status()
}

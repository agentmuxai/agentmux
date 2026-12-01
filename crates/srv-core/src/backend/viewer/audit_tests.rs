// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::reactive::get_global_handler;
use crate::backend::reactive::types::AuditLogEntry;

fn device(id: &str, name: &str, kind: DeviceKind) -> ViewerDevice {
    ViewerDevice {
        device_id: id.into(),
        device_name: name.into(),
        device_key: String::new(),
        created_ms: 0,
        last_seen_ms: 0,
        can_send: true,
        kind,
    }
}

/// The global handler's rows about `device_id` (tests share it), newest first.
fn rows_of(device_id: &str) -> Vec<AuditLogEntry> {
    get_global_handler()
        .get_audit_log(100)
        .into_iter()
        .filter(|e| e.reason.as_deref().is_some_and(|r| r.contains(device_id)))
        .collect()
}

#[test]
fn the_actor_is_user_at_computer_and_a_name_with_its_kind_otherwise() {
    let laptop = device("d1", "laptop", DeviceKind::Computer);
    assert_eq!(ViewerActor::of(&laptop, Some("alice")).label(), "alice@laptop");
    assert_eq!(ViewerActor::of(&laptop, None).label(), "laptop (computer)");
    assert_eq!(ViewerActor::of(&laptop, Some("  ")).label(), "laptop (computer)");
    // A phone names no person: its claim is not taken.
    let phone = device("d2", "Pixel 9", DeviceKind::Phone);
    assert_eq!(ViewerActor::of(&phone, Some("alice")).label(), "Pixel 9 (phone)");
}

#[test]
fn a_computers_person_is_kept_tidy_since_it_is_stored_beside_the_message() {
    let laptop = device("d1", "laptop", DeviceKind::Computer);
    assert_eq!(ViewerActor::of(&laptop, Some(" al\u{1}ice\n ")).user.as_deref(), Some("alice"));
    let long = "x".repeat(64 * 1024);
    assert_eq!(ViewerActor::of(&laptop, Some(&long)).user.map(|u| u.chars().count()), Some(MAX_NAME));
    assert_eq!(ViewerActor::of(&laptop, Some("\u{7}")).user, None);
}

#[test]
fn no_name_reads_as_an_agent_the_operator_or_the_person() {
    for name in ["agent:korp", "operator", "you", "unproven", "korp"] {
        let label = ViewerActor::of(&device("d", name, DeviceKind::Computer), None).label();
        assert!(!label.starts_with("agent:"), "{label}");
        assert!(label.contains(' ') || label.contains('@'), "{label}: the Audit shows it as written, never routes it");
        let label = ViewerActor::of(&device("d", "box", DeviceKind::Computer), Some(name)).label();
        assert!(!label.starts_with("agent:") && label.contains('@'), "{label}");
    }
    let odd = ViewerActor::of(&device("d", "a\u{7}b", DeviceKind::Phone), Some("x")).label();
    assert_eq!(odd, "ab (phone)", "control characters are dropped");
    assert_eq!(ViewerActor::of(&device("d", "box", DeviceKind::Computer), Some("a@b")).label(), "a-b@box");
}

#[test]
fn a_row_names_the_device_its_proof_and_that_the_person_is_the_computers_claim() {
    let actor = ViewerActor::of(&device("dev-row-1", "laptop", DeviceKind::Computer), Some("alice"));
    record(&actor, "feed-open", "korp", Proof::Signed, None, None);
    let row = &rows_of("dev-row-1")[0];
    assert_eq!(row.event_kind, "action");
    assert_eq!(row.source_agent.as_deref(), Some("alice@laptop"));
    assert_eq!(row.target_agent, "korp");
    assert_eq!(row.outcome.as_deref(), Some("viewer.feed-open"));
    assert!(row.success);
    let reason = row.reason.as_deref().unwrap();
    assert!(reason.contains("paired computer dev-row-1"), "{reason}");
    assert!(reason.contains("signed by its paired key"), "{reason}");
    assert!(reason.contains("claimed by the paired computer"), "{reason}");
}

#[test]
fn a_feed_records_its_close_when_its_lease_drops() {
    let broker = crate::backend::mps::Broker::new();
    let service = super::super::ViewerService::new(None, &broker);
    let lease = service.open_feed("dev-feed-1", Some("korp")).unwrap();
    let actor = ViewerActor::of(&device("dev-feed-1", "Pixel 9", DeviceKind::Phone), None);
    let lease = feed_opened(actor, "korp", Proof::Token, lease);
    assert_eq!(rows_of("dev-feed-1").len(), 1);
    drop(lease);
    let rows = rows_of("dev-feed-1");
    let acts: Vec<_> = rows.iter().map(|r| r.outcome.clone().unwrap()).collect();
    assert_eq!(acts, ["viewer.feed-close", "viewer.feed-open"]);
    assert_eq!(rows[0].source_agent.as_deref(), Some("Pixel 9 (phone)"));
}

#[test]
fn a_sent_message_is_recorded_where_its_line_landed_never_its_text() {
    let actor = ViewerActor::of(&device("dev-send-1", "laptop", DeviceKind::Computer), Some("alice"));
    expect_landing("blk", "laptop", "6f1c1b8e-0000-4000-8000-000000000001", actor, "korp");
    // Another device's message with no row waiting, then the stored record (as `origin::stamp` writes it).
    let records = concat!(
        "{\"type\":\"assistant\",\"message\":{\"content\":\"hi\"}}\n",
        "{\"amx\":{\"device\":\"laptop\",\"message_id\":\"6f1c1b8e-0000-4000-8000-000000000001\",\"user\":\"alice\",\"via\":\"viewer\"},",
        "\"message\":{\"content\":\"the secret plan\",\"role\":\"user\"},\"type\":\"user\"}\n",
    );
    let pos = [
        StreamPos { stream: "b:blk".into(), gen: "g1".into(), line: 4, lines: 6 },
        StreamPos { stream: "g:korp".into(), gen: "g7".into(), line: 40, lines: 42 },
    ];
    note_landed("blk", records.as_bytes(), &pos, true);
    let rows = rows_of("dev-send-1");
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!((row.outcome.as_deref(), row.target_agent.as_str()), (Some("viewer.send"), "korp"));
    let reason = row.reason.as_deref().unwrap();
    assert!(reason.contains("line g7:41 of g:korp"), "the agent's zone, the second line of the run: {reason}");
    assert!(!format!("{row:?}").contains("secret plan"), "never the text");
    // Stored once: a later write of the same bytes records nothing more.
    note_landed("blk", records.as_bytes(), &pos, true);
    assert_eq!(rows_of("dev-send-1").len(), 1);
}

#[test]
fn a_message_that_quotes_the_field_in_its_text_is_not_taken_for_the_sent_one() {
    let actor = ViewerActor::of(&device("dev-send-2", "Pixel 9", DeviceKind::Phone), None);
    let id = "6f1c1b8e-0000-4000-8000-000000000002";
    expect_landing("blk", "Pixel 9", id, actor, "korp");
    let text = format!("\"message_id\":\"{id}\"");
    let line = serde_json::json!({ "type": "user", "message": { "role": "user", "content": text } }).to_string() + "\n";
    note_landed("blk", line.as_bytes(), &[], true);
    assert!(rows_of("dev-send-2").is_empty(), "the text's quotes are escaped in the record");
}

/// The record `origin::stamp` stores for `device`'s message `id`.
fn stored(device: &str, id: &str) -> String {
    let amx = serde_json::json!({ "via": "viewer", "device": device, "message_id": id });
    serde_json::json!({ "type": "user", "message": { "role": "user", "content": "hi" }, "amx": amx }).to_string() + "\n"
}

fn at(stream: &str, line: u64) -> [StreamPos; 1] {
    [StreamPos { stream: stream.into(), gen: "g1".into(), line, lines: line + 1 }]
}

#[test]
fn two_devices_with_the_same_message_id_each_get_their_own_lines_row() {
    // A message id is the device's own: two devices may send the same one, to the same agent or another.
    let id = "6f1c1b8e-0000-4000-8000-000000000003";
    let phone = ViewerActor::of(&device("dev-same-id-phone", "Pixel 9", DeviceKind::Phone), None);
    let laptop = ViewerActor::of(&device("dev-same-id-laptop", "laptop", DeviceKind::Computer), None);
    expect_landing("blk-a", "Pixel 9", id, phone, "korp");
    expect_landing("blk-b", "laptop", id, laptop, "opaz");
    // The laptop's line lands first, in its own block: only its row is written, at its line.
    note_landed("blk-b", stored("laptop", id).as_bytes(), &at("g:opaz", 7), true);
    assert!(rows_of("dev-same-id-phone").is_empty(), "the phone's message has not landed");
    let laptop_row = &rows_of("dev-same-id-laptop")[0];
    assert_eq!(laptop_row.target_agent, "opaz");
    assert!(laptop_row.reason.as_deref().unwrap().contains("line g1:7 of g:opaz"));
    note_landed("blk-a", stored("Pixel 9", id).as_bytes(), &at("g:korp", 3), true);
    let phone_row = &rows_of("dev-same-id-phone")[0];
    assert_eq!(phone_row.target_agent, "korp");
    assert!(phone_row.reason.as_deref().unwrap().contains("line g1:3 of g:korp"));
}

#[test]
fn a_message_stored_nowhere_is_recorded_as_not_stored() {
    let id = "6f1c1b8e-0000-4000-8000-000000000004";
    let actor = ViewerActor::of(&device("dev-not-stored", "Pixel 9", DeviceKind::Phone), None);
    expect_landing("blk", "Pixel 9", id, actor, "korp");
    // Both the agent's zone and the block's copy failed: nothing was written.
    note_landed("blk", stored("Pixel 9", id).as_bytes(), &[], false);
    let row = &rows_of("dev-not-stored")[0];
    assert!(!row.success);
    assert_eq!(row.error_message.as_deref(), Some("delivered, but its line was not stored"));
}

#[test]
fn a_message_stored_in_an_uncounted_file_is_recorded_as_sent_with_no_position() {
    let id = "6f1c1b8e-0000-4000-8000-000000000005";
    let actor = ViewerActor::of(&device("dev-uncounted", "Pixel 9", DeviceKind::Phone), None);
    expect_landing("blk", "Pixel 9", id, actor, "korp");
    // Written, but to a file whose lines aren't counted: stored, with no position to name.
    note_landed("blk", stored("Pixel 9", id).as_bytes(), &[], true);
    let row = &rows_of("dev-uncounted")[0];
    assert!(row.success, "{row:?}");
    assert!(row.reason.as_deref().unwrap().contains("its line's position is not known"));
}

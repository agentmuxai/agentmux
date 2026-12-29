// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A paired device's message delivered to a running agent is stored with who sent it, and gets exactly one Audit
//! row (`viewer.send`) naming its line, never its text. Through the path the viewer's send route takes
//! (`deliver_agent_message_from`): the person's mark before the words, and any notes srv held after them.

use super::super::*;
use crate::backend::reactive::held_notes;
use crate::backend::reactive::types::AuditLogEntry;
use crate::backend::storage::viewer_devices::{DeviceKind, ViewerDevice};
use crate::backend::viewer::audit::ViewerActor;
use crate::backend::viewer::origin::{self, DeviceOrigin};

fn controller_with_store(block_id: &str) -> (Arc<PersistentSubprocessController>, mpsc::Receiver<String>, Arc<FileStore>) {
    let broker = Arc::new(crate::backend::mps::Broker::new());
    let filestore = Arc::new(FileStore::open_in_memory().unwrap());
    let c = Arc::new(PersistentSubprocessController::new(
        "tab".to_string(),
        block_id.to_string(),
        Some(broker),
        None,
        None,
        Some(filestore.clone()),
    ));
    let (tx, rx) = mpsc::channel::<String>(8);
    c.inner.lock().unwrap().stdin_tx = Some(tx);
    (c, rx, filestore)
}

fn stored_user_records(filestore: &FileStore, block_id: &str) -> Vec<serde_json::Value> {
    let bytes = filestore.read_file(block_id, PERSISTENT_OUTPUT_SUBJECT).unwrap().unwrap_or_default();
    String::from_utf8_lossy(&bytes)
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["type"] == "user")
        .collect()
}

/// The `viewer.send` rows about `device_id` (tests share the handler).
fn send_rows(device_id: &str) -> Vec<AuditLogEntry> {
    crate::backend::reactive::get_global_handler()
        .get_audit_log(200)
        .into_iter()
        .filter(|e| e.outcome.as_deref() == Some("viewer.send") && e.reason.as_deref().is_some_and(|r| r.contains(device_id)))
        .collect()
}

/// What the send route (`origin::expect`) and `deliver_agent_message_from` do with a computer's words for a running
/// persistent agent.
fn send_from_device(c: &PersistentSubprocessController, block_id: &str, device_id: &str, message_id: &str, text: &str) {
    let device = ViewerDevice {
        device_id: device_id.into(),
        device_name: "studio".into(),
        device_key: String::new(),
        created_ms: 0,
        last_seen_ms: 0,
        can_send: true,
        kind: DeviceKind::Computer,
    };
    let sender = (ViewerActor::of(&device, Some("alice")), "korp".to_string());
    origin::expect(block_id, text, DeviceOrigin { device: "studio".into(), message_id: message_id.into(), sender: Some(sender) });
    let from = MessageOrigin::user();
    let message = from.as_model_text(text).into_owned();
    let (message, held) = held_notes::attach(block_id, &message);
    let record = RecordOrigin { origin: from, notes: held.note_texts(), resend: false, unshown: false };
    c.send_user_message_with_images_from(message, None, Vec::new(), record, None, held.keyed_notes()).unwrap();
    held.delivered();
}

#[tokio::test]
async fn a_devices_message_to_a_running_agent_is_stored_with_its_sender_and_gets_one_send_row() {
    let block_id = "block-device-send";
    let device_id = "dev-delivered-row";
    let (c, _rx, fs) = controller_with_store(block_id);

    send_from_device(&c, block_id, device_id, "6f1c1b8e-0000-4000-8000-0000000000d1", "the secret plan");

    let records = stored_user_records(&fs, block_id);
    assert_eq!(records.len(), 1);
    let amx = &records[0]["amx"];
    assert_eq!(amx["via"], "viewer", "{amx}");
    assert_eq!(amx["device"], "studio");
    assert_eq!(amx["message_id"], "6f1c1b8e-0000-4000-8000-0000000000d1");
    assert_eq!(amx["user"], "alice");
    assert_eq!(amx["origin"]["kind"], "user");
    assert_eq!(records[0]["message"]["content"], "the secret plan", "stored as typed, without the mark");

    let rows = send_rows(device_id);
    assert_eq!(rows.len(), 1, "exactly one row: {rows:?}");
    let row = &rows[0];
    assert!(row.success, "{row:?}");
    assert_eq!((row.source_agent.as_deref(), row.target_agent.as_str()), (Some("alice@studio"), "korp"));
    let reason = row.reason.as_deref().unwrap();
    assert!(reason.contains("signed by its paired key") && reason.contains("claimed by the paired computer"), "{reason}");
    assert!(reason.contains("line ") || reason.contains("position is not known"), "names where its line is: {reason}");
    assert!(!format!("{row:?}").contains("secret plan"), "never the text");
}

#[tokio::test]
async fn a_devices_message_that_carries_held_notes_still_gets_its_row() {
    let block_id = "block-device-send-notes";
    let device_id = "dev-delivered-notes";
    let (c, _rx, fs) = controller_with_store(block_id);
    held_notes::hold(block_id, "upgrade", "[AgentMux] AgentMux was upgraded");

    send_from_device(&c, block_id, device_id, "6f1c1b8e-0000-4000-8000-0000000000d2", "run the tests");

    let records = stored_user_records(&fs, block_id);
    assert_eq!(records[0]["amx"]["via"], "viewer", "{}", records[0]);
    assert_eq!(send_rows(device_id).len(), 1);
}

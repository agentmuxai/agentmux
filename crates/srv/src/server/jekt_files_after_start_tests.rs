// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Files that arrive before anything on this computer has used a file.

use super::*;
use crate::server::tests::test_state;
use agentmux_common::jekt_files::JektFile;
use sha2::Digest;

const BYTES: &[u8] = b"sent before anyone here used a file";

#[tokio::test]
async fn a_server_that_has_served_no_upload_keeps_a_received_file() {
    let state = test_state();
    crate::server::attachments::start(&state);
    state.reactive_handler.register_agent("ag-f-after-start", "block-ag-f-after-start", None).unwrap();
    let sha = hex::encode(sha2::Sha256::digest(BYTES));
    let files = vec![JektFile { sha256: sha.clone(), name: "first.txt".into(), size: BYTES.len() as u64 }];
    let req = InjectionRequest {
        target_agent: "ag-f-after-start".into(),
        message: "see the file".into(),
        source_agent: Some("sender".into()),
        request_id: Some(jekt_files::bind_msgid("m-after-start", &files)),
        delivery_tier: Some("channel".into()),
        files: Some(files),
        ..Default::default()
    };
    let mut reader = BYTES;
    let answer = receive(&state, crate::server::ReactiveAuthVia::FullAuthKey, "", req, &mut reader).await;
    assert_eq!(answer["files_delivered"].as_u64(), Some(1), "{answer}");
    assert!(attachments::get().and_then(|svc| svc.store().find_blob(&sha)).is_some(), "the file is there");
}

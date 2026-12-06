// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The key that names whose shell a pane is cannot be written by a client.

#[test]
fn a_client_cannot_name_whose_shell_a_pane_is() {
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert(crate::backend::host_grant::META_KEY_SHELL_OF_AGENT_BLOCK.to_string(), serde_json::json!("some-agent-block"));
    let refused = crate::server::browser_owner::guard_client_meta_write("block:x", &meta).unwrap_err();
    assert!(refused.contains("written only by AgentMux itself"), "{refused}");
}

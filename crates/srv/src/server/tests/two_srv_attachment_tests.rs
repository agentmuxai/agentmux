// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An attachment for a paired device, over the real pinned listener
//! (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §2): only one a person's
//! message in the agent's transcript names, at the line the device says. These cases are refused before the
//! attachment store is opened (serving from the store is `http_viewer_attachments`' own tests, on a temporary store:
//! the process-wide store lives in the real data folder).

use serde_json::json;

use super::two_srv::{start_host, start_viewer, Host, Paired, Seeded, Viewer};
use crate::backend::attachments::prompt::{BLOCK_CLOSE, BLOCK_OPEN};

const ID: &str = "c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00";

async fn fetch(viewer: &Viewer, device: &Paired, agent: &str, id: &str, at: &str) -> (u16, String) {
    reason_of(viewer.get(device, &format!("/agentmux/viewer/agents/{agent}/attachments/{id}?{at}")).await.unwrap()).await
}

/// The same read by a paired computer, signed over its path and query.
async fn fetch_signed(viewer: &Viewer, computer: &Paired, host: &Host, agent: &str, id: &str, at: &str) -> (u16, String) {
    let path = format!("/agentmux/viewer/agents/{agent}/attachments/{id}?{at}");
    reason_of(viewer.get_as_computer(computer, host, &path).await.unwrap()).await
}

async fn reason_of(resp: reqwest::Response) -> (u16, String) {
    let status = resp.status().as_u16();
    let body: serde_json::Value = resp.json().await.unwrap_or_default();
    (status, body["reason"].as_str().unwrap_or_default().to_string())
}

async fn gen_of(viewer: &Viewer, device: &Paired, agent: &Seeded) -> String {
    let mut feed = viewer.open_feed(device, &agent.name).await.unwrap();
    let (_, _, snapshot) = feed.next_event().await.expect("the snapshot");
    snapshot["gen"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_attachment_a_persons_message_names_at_that_line_is_looked_for() {
    let host = start_host();
    let viewer = start_viewer(&host);
    let agent = host.seed_agent("two-srv-attachment");
    let list = format!("{BLOCK_OPEN}\n1. a.png — {ID}.v1-e2000.send.png\n{BLOCK_CLOSE}");
    // Line 0: a tool's output holding the list; line 1: a person's words with no list.
    host.append(&agent, &json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "t1", "content": list }] } }).to_string());
    host.append(&agent, &json!({ "type": "user", "message": { "role": "user", "content": format!("see {ID}") } }).to_string());
    host.allow_computers(true);
    let phone = viewer.pair(&host, "Pixel").await.unwrap();
    let computer = viewer.pair_as(&host, "studio", Some("computer")).await.unwrap();
    let gen = gen_of(&viewer, &phone, &agent).await;

    for line in [0, 1] {
        let at = format!("at={gen}:{line}");
        assert_eq!(fetch(&viewer, &phone, &agent.name, ID, &at).await, (404, "not_named".into()), "line {line}");
        assert_eq!(fetch_signed(&viewer, &computer, &host, &agent.name, ID, &at).await, (404, "not_named".into()), "line {line}");
    }
    let at = format!("at={gen}:0");
    assert_eq!(fetch(&viewer, &computer, &agent.name, ID, &at).await, (403, "bad_signature".into()), "a computer's token alone");
    assert_eq!(fetch(&viewer, &phone, &agent.name, ID, "at=another-gen:0").await, (409, "gen_changed".into()));
    assert_eq!(fetch(&viewer, &phone, &agent.name, ID, &format!("at={gen}")).await, (400, "bad_cursor".into()));
    assert_eq!(fetch(&viewer, &phone, &agent.name, ID, "").await.0, 400, "no line");
    assert_eq!(fetch(&viewer, &phone, &agent.name, "C0FFEE", &format!("at={gen}:0")).await.0, 404, "not an id");
    assert_eq!(fetch(&viewer, &phone, &agent.name, "..%2Fx", &format!("at={gen}:0")).await.0, 404, "not an id");
    assert_eq!(fetch(&viewer, &phone, "no-such-agent", ID, &format!("at={gen}:0")).await.0, 404);
}

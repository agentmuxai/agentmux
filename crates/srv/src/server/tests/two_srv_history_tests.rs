// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent's older history for a paired device, over the real pinned listener
//! (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §2): pages before the
//! feed's snapshot, by the feed's own `gen:line`, vetted like the feed.

use super::two_srv::{start_host, start_viewer, Host, Paired, Seeded, Viewer};

fn user_line(text: &str) -> String {
    serde_json::json!({ "type": "user", "message": { "role": "user", "content": text } }).to_string()
}

async fn page(viewer: &Viewer, device: &Paired, agent: &Seeded, query: &str) -> (u16, serde_json::Value) {
    let resp = viewer.get(device, &format!("/agentmux/viewer/agents/{}/history?{query}", agent.name)).await.unwrap();
    let status = resp.status().as_u16();
    (status, resp.json().await.unwrap_or_default())
}

/// The agent's transcript generation, as the feed's snapshot names it.
async fn gen_of(viewer: &Viewer, device: &Paired, agent: &Seeded) -> String {
    let mut feed = viewer.open_feed(device, &agent.name).await.unwrap();
    let (event, _, snapshot) = feed.next_event().await.expect("the snapshot");
    assert_eq!(event, "snapshot");
    snapshot["gen"].as_str().unwrap().to_string()
}

fn seeded_with(host: &Host, prefix: &str, lines: usize) -> Seeded {
    let agent = host.seed_agent(prefix);
    for i in 0..lines {
        host.append(&agent, &user_line(&format!("line {i}")));
    }
    agent
}

fn texts(page: &serde_json::Value) -> Vec<String> {
    page["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| serde_json::from_str::<serde_json::Value>(l.as_str().unwrap()).unwrap()["message"]["content"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_pages_back_through_an_agents_history_by_the_feeds_numbering() {
    let host = start_host();
    let viewer = start_viewer(&host);
    let agent = seeded_with(&host, "two-srv-history", 30);
    let device = viewer.pair(&host, "laptop").await.unwrap();
    let gen = gen_of(&viewer, &device, &agent).await;

    let (status, newest) = page(&viewer, &device, &agent, &format!("before={gen}:30&limit=10")).await;
    assert_eq!(status, 200, "{newest}");
    assert_eq!((newest["gen"].as_str(), newest["from_line"].as_u64(), newest["before"].as_u64()), (Some(gen.as_str()), Some(20), Some(30)));
    assert_eq!(texts(&newest), (20..30).map(|i| format!("line {i}")).collect::<Vec<_>>());
    assert_eq!(newest["more"], true);

    let (_, oldest) = page(&viewer, &device, &agent, &format!("before={gen}:5&limit=10")).await;
    assert_eq!(texts(&oldest), (0..5).map(|i| format!("line {i}")).collect::<Vec<_>>());
    assert_eq!((oldest["from_line"].as_u64(), &oldest["more"]), (Some(0), &serde_json::json!(false)));

    let (_, whole) = page(&viewer, &device, &agent, &format!("before={gen}:30")).await;
    assert_eq!(texts(&whole).len(), 30, "no limit: up to 2,000 lines");
    let (_, empty) = page(&viewer, &device, &agent, &format!("before={gen}:0")).await;
    assert_eq!((empty["lines"].as_array().map(Vec::len), &empty["more"]), (Some(0), &serde_json::json!(false)));
}

#[tokio::test(flavor = "multi_thread")]
async fn another_generation_a_bad_cursor_and_an_unknown_agent_are_refused() {
    let host = start_host();
    let viewer = start_viewer(&host);
    let agent = seeded_with(&host, "two-srv-history-refused", 3);
    let device = viewer.pair(&host, "laptop").await.unwrap();
    let gen = gen_of(&viewer, &device, &agent).await;

    let (status, body) = page(&viewer, &device, &agent, "before=another-gen:2").await;
    assert_eq!((status, body["reason"].as_str()), (409, Some("gen_changed")));
    let (status, body) = page(&viewer, &device, &agent, &format!("before={gen}:4")).await;
    assert_eq!((status, body["reason"].as_str()), (400, Some("bad_cursor")), "past the end");
    for bad in ["before=2", &format!("before={gen}:x"), ""] {
        let (status, _) = page(&viewer, &device, &agent, bad).await;
        assert_eq!(status, 400, "{bad}");
    }
    let resp = viewer.get(&device, &format!("/agentmux/viewer/agents/no-such-agent/history?before={gen}:1")).await.unwrap();
    assert_eq!(resp.status().as_u16(), 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_allowed_computer_reads_history_signed_and_its_token_alone_reads_nothing() {
    let host = start_host();
    let viewer = start_viewer(&host);
    let agent = seeded_with(&host, "two-srv-history-computer", 4);
    host.allow_computers(true);
    let phone = viewer.pair(&host, "Pixel").await.unwrap();
    let gen = gen_of(&viewer, &phone, &agent).await;
    let computer = viewer.pair_as(&host, "studio", Some("computer")).await.unwrap();
    let (status, body) = page(&viewer, &computer, &agent, &format!("before={gen}:4&limit=2")).await;
    assert_eq!((status, body["reason"].as_str()), (403, Some("bad_signature")), "the token alone: {body}");

    let path = format!("/agentmux/viewer/agents/{}/history?before={gen}:4&limit=2", agent.name);
    let resp = viewer.get_as_computer(&computer, &host, &path).await.unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(texts(&resp.json().await.unwrap()), ["line 2", "line 3"]);
}

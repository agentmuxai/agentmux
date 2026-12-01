// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Another computer as a paired device, over the real pinned listener
//! (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §5.1): refused until the
//! host's person allows computers, then let in to its agents and nothing else, and shut out again, open feed and all,
//! when the person stops allowing them. A phone is not affected.

use super::two_srv::{start_host, start_viewer, Next};

/// Replaces the agent's transcript on the host, as a rewrite does (a new generation, then a fresh snapshot to feeds).
fn replace_transcript(host: &super::two_srv::Host, agent: &super::two_srv::Seeded, content: &[u8]) {
    let state = &host.state;
    crate::backend::transcript::append::with_transcript_order(&agent.block_id, || {
        state.filestore.write_file(&agent.block_id, "output", content).unwrap();
        crate::backend::transcript::append::publish_transcript_changed(
            &state.broker,
            &agent.block_id,
            crate::backend::mps::FILE_OP_REPLACE,
            &state.filestore,
            &state.mstore,
        );
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rewrite_after_the_person_stops_allowing_computers_sends_the_computer_no_fresh_snapshot() {
    let host = start_host();
    let viewer = start_viewer(&host);
    let agent = host.seed_agent("two-srv-computer-rewrite");
    host.append(&agent, &user_line("before"));
    host.allow_computers(true);
    let device = viewer.pair_as(&host, "studio", Some("computer")).await.unwrap();
    let mut feed = viewer.open_feed_as_computer(&device, &host, &agent.name).await.unwrap();
    assert_eq!(feed.next_event().await.expect("the snapshot").0, "snapshot");

    host.allow_computers(false);
    replace_transcript(&host, &agent, b"{\"secret_after\":1}\n");
    loop {
        match feed.next().await {
            Next::Event(name, _, data) => {
                assert_ne!(name, "snapshot", "no fresh snapshot reaches a shut-out computer: {data}");
                assert!(!data.to_string().contains("secret_after"), "{data}");
            }
            Next::Ended => break,
            Next::Failed(why) => panic!("the host should end the feed: {why}"),
        }
    }
}

fn user_line(text: &str) -> String {
    serde_json::json!({ "type": "user", "message": { "role": "user", "content": text } }).to_string()
}

async fn reason_of(resp: reqwest::Response) -> (u16, String) {
    let status = resp.status().as_u16();
    let json: serde_json::Value = resp.json().await.unwrap_or_default();
    (status, json["reason"].as_str().unwrap_or_default().to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_cant_pair_until_the_hosts_person_allows_computers_and_a_phone_still_can() {
    let host = start_host();
    let viewer = start_viewer(&host);
    let err = viewer.pair_as(&host, "studio", Some("computer")).await.err().expect("off by default");
    assert!(err.contains("403") && err.contains("computers_off"), "{err}");
    assert!(host.state.mstore.viewer_device_list().unwrap().is_empty(), "nothing was paired");
    viewer.pair(&host, "Pixel").await.expect("a phone pairs as before");

    host.allow_computers(true);
    let device = viewer.pair_as(&host, "studio", Some("computer")).await.unwrap();
    let stored = host.state.mstore.viewer_device_get(&device.device_id).unwrap().unwrap();
    assert_eq!(stored.kind, crate::backend::storage::viewer_devices::DeviceKind::Computer);
    let err = viewer.pair_as(&host, "studio", Some("tablet")).await.err().expect("an unknown kind");
    assert!(err.contains("400"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_allowed_computer_reaches_the_agents_and_nothing_else_and_hello_says_remote_panes() {
    let host = start_host();
    let viewer = start_viewer(&host);
    host.allow_computers(true);
    let device = viewer.pair_as(&host, "studio", Some("computer")).await.unwrap();

    let hello: serde_json::Value = viewer.get(&device, "/agentmux/viewer/hello").await.unwrap().json().await.unwrap();
    assert_eq!(hello["remote_panes"], 1);
    assert_eq!(viewer.get(&device, "/agentmux/viewer/agents").await.unwrap().status(), 200);
    for path in ["/agentmux/viewer/procs", "/agentmux/viewer/panes", "/agentmux/viewer/sysinfo", "/agentmux/viewer/terminals/b1/feed"] {
        let (status, reason) = reason_of(viewer.get(&device, path).await.unwrap()).await;
        assert_eq!((status, reason.as_str()), (403, "not_for_computers"), "{path}");
    }
    // A phone keeps every route it had (each still answers by its own sharing setting).
    let phone = viewer.pair(&host, "Pixel").await.unwrap();
    for path in ["/agentmux/viewer/procs", "/agentmux/viewer/panes", "/agentmux/viewer/sysinfo"] {
        let (_, reason) = reason_of(viewer.get(&phone, path).await.unwrap()).await;
        assert_ne!(reason, "not_for_computers", "{path}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn when_the_person_stops_allowing_computers_a_computers_feed_ends_and_its_requests_are_refused() {
    let host = start_host();
    let viewer = start_viewer(&host);
    let agent = host.seed_agent("two-srv-computer");
    host.append(&agent, &user_line("hello"));
    host.allow_computers(true);
    let device = viewer.pair_as(&host, "studio", Some("computer")).await.unwrap();
    let phone = viewer.pair(&host, "Pixel").await.unwrap();
    let mut feed = viewer.open_feed_as_computer(&device, &host, &agent.name).await.unwrap();
    assert_eq!(feed.next_event().await.expect("the snapshot").0, "snapshot");
    let mut phone_feed = viewer.open_feed(&phone, &agent.name).await.unwrap();
    assert_eq!(phone_feed.next_event().await.expect("the phone's snapshot").0, "snapshot");

    host.allow_computers(false);
    host.append(&agent, &user_line("after"));
    loop {
        match feed.next().await {
            Next::Event(name, _, data) => {
                assert_ne!(name, "append", "nothing more reaches the computer: {data}");
                if name == "reset" {
                    assert_eq!(data["reason"], "hidden");
                }
            }
            Next::Ended => break,
            Next::Failed(why) => panic!("the host should end the feed, not leave it: {why}"),
        }
    }
    let (status, reason) = reason_of(viewer.get(&device, "/agentmux/viewer/hello").await.unwrap()).await;
    assert_eq!((status, reason.as_str()), (403, "computers_off"));
    let (event, _, appended) = phone_feed.next_event().await.expect("the phone's feed goes on");
    assert_eq!((event.as_str(), appended["lines"][0].as_str()), ("append", Some(user_line("after").as_str())));
}

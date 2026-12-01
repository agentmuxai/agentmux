// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who is watching the host's agents, as the host's window reads it (`viewer.watching`), and "Stop viewing"
//! (`viewer.stop-watching`), over the real pinned listener
//! (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §5.2).

use super::two_srv::{start_host, start_viewer, Next};
use crate::server::app_api::viewer::{stop_watching_impl, watching_impl};

#[tokio::test(flavor = "multi_thread")]
async fn the_host_lists_who_watches_and_who_drove_and_stopping_holds_until_allowed() {
    let host = start_host();
    let viewer = start_viewer(&host);
    let agent = host.seed_agent("two-srv-watching");
    let device = viewer.pair(&host, "Pixel").await.unwrap();
    assert!(watching_impl(&host.state).unwrap().watching.is_empty());

    let mut feed = viewer.open_feed(&device, &agent.name).await.unwrap();
    assert_eq!(feed.next_event().await.expect("the snapshot").0, "snapshot");
    let listed = watching_impl(&host.state).unwrap().watching;
    assert_eq!(listed.len(), 1);
    assert_eq!((listed[0].device_name.as_str(), listed[0].device_kind.as_str(), listed[0].agent.as_str()), ("Pixel", "phone", agent.name.as_str()));
    assert_eq!(listed[0].last_sent_ms, None, "watching, not driving");
    assert_eq!(listed[0].block_id.as_deref(), Some(agent.block_id.as_str()), "the agent's pane, for its strip");

    // What the input route records once a send is delivered (a seeded agent has no process to deliver to).
    host.state.viewer.note_sent(&device.device_id, &agent.name, 42);
    assert_eq!(watching_impl(&host.state).unwrap().watching[0].last_sent_ms, Some(42), "it drove the agent");

    assert_eq!(stop_watching_impl(&host.state, &device.device_id, false).feeds_closed, 1);
    loop {
        match feed.next().await {
            Next::Event(..) => {}
            Next::Ended => break,
            Next::Failed(why) => panic!("the host should end the feed: {why}"),
        }
    }
    let resp = viewer.get(&device, &format!("/agentmux/viewer/agents/{}/feed", agent.name)).await.unwrap();
    assert_eq!(resp.status().as_u16(), 403);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["reason"], "stopped_by_host");
    assert!(watching_impl(&host.state).unwrap().watching.is_empty());

    stop_watching_impl(&host.state, &device.device_id, true);
    let mut again = viewer.open_feed(&device, &agent.name).await.expect("allowed again");
    assert_eq!(again.next_event().await.expect("the snapshot").0, "snapshot");
}

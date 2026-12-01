// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who the agent is, in the feed's first event, over the real pinned listener
//! (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §2): its name as
//! registered and the colour its own pane is drawn in; a colour that isn't one is left out.

use super::two_srv::{start_host, start_viewer, Host, Seeded};

fn set_color(host: &Host, agent: &Seeded, color: &str) {
    let content = crate::backend::storage::content::AgentContent {
        agent_id: agent.def_id.clone(),
        content_type: "ui:color".into(),
        content: color.into(),
        updated_at: 1,
    };
    host.state.mstore.agent_content_set(&content).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_snapshot_says_who_the_agent_is() {
    let host = start_host();
    let viewer = start_viewer(&host);
    let agent = host.seed_agent("two-srv-identity");
    set_color(&host, &agent, "#3b82f6");
    let device = viewer.pair(&host, "laptop").await.unwrap();

    let mut feed = viewer.open_feed(&device, &agent.name).await.unwrap();
    let (event, _, snapshot) = feed.next_event().await.expect("the snapshot");
    assert_eq!(event, "snapshot");
    assert_eq!(snapshot["agent"]["name"], agent.name.as_str());
    assert_eq!(snapshot["agent"]["color"], "#3b82f6");
    assert!(snapshot["agent"].get("seat").is_none(), "no seat set: {snapshot}");

    set_color(&host, &agent, "red; background:url(x)");
    let mut feed = viewer.open_feed(&device, &agent.name).await.unwrap();
    let (_, _, snapshot) = feed.next_event().await.expect("the snapshot");
    assert!(snapshot["agent"].get("color").is_none(), "not a colour: {snapshot}");
}

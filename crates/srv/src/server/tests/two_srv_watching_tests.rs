// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who is watching the host's agents, as the host's window reads it (`viewer.watching`), and "Stop viewing"
//! (`viewer.stop-watching`), over the real pinned listener
//! (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §5.2).

use super::two_srv::{start_host, start_viewer, Next};
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{RpcContext, RpcMessage};
use crate::server::app_api::viewer::{stop_watching_impl, watching_impl};
use crate::server::AppState;

async fn call_stop_watching(state: &AppState, ctx: RpcContext, device_id: &str, resume: bool) -> RpcMessage {
    let (engine, mut rx) = WshRpcEngine::new();
    crate::server::app_api::viewer::register(&engine, state);
    engine.set_rpc_context(ctx);
    let data = serde_json::json!({ "device_id": device_id, "resume": resume });
    engine.handle_message(RpcMessage { command: "viewer.stop-watching".to_string(), reqid: "req-1".to_string(), data: Some(data), ..Default::default() });
    tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv()).await.unwrap().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_window_lets_a_stopped_device_watch_again() {
    let host = start_host();
    let viewer = start_viewer(&host);
    let device = viewer.pair(&host, "Pixel").await.unwrap();
    let path = "/agentmux/viewer/agents";

    let stopped = call_stop_watching(&host.state, RpcContext::default(), &device.device_id, false).await;
    assert!(stopped.error.is_empty(), "the handler asks no proof to stop: {}", stopped.error);
    let agent = RpcContext { agent_id: "korp".into(), operator_proven: true, ..Default::default() };
    for ctx in [RpcContext::default(), agent] {
        let refused = call_stop_watching(&host.state, ctx, &device.device_id, true).await;
        assert!(refused.error.starts_with("FORBIDDEN"), "{}", refused.error);
        assert_eq!(viewer.get(&device, path).await.unwrap().status().as_u16(), 403, "still stopped");
    }

    let allowed = call_stop_watching(&host.state, RpcContext::operator_for_tests(), &device.device_id, true).await;
    assert!(allowed.error.is_empty(), "{}", allowed.error);
    assert_eq!(viewer.get(&device, path).await.unwrap().status().as_u16(), 200, "allowed by the person");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_host_lists_who_watches_and_who_drove_and_stopping_holds_until_allowed() {
    let host = start_host();
    let viewer = start_viewer(&host);
    let agent = host.seed_agent("two-srv-watching");
    let device = viewer.pair(&host, "Pixel").await.unwrap();
    assert!(watching_impl(&host.state).unwrap().watching.is_empty());
    assert!(stop_watching_impl(&host.state, "not-a-paired-device", false).is_err(), "only a paired device is stopped");

    let mut feed = viewer.open_feed(&device, &agent.name).await.unwrap();
    assert_eq!(feed.next_event().await.expect("the snapshot").0, "snapshot");
    let listed = watching_impl(&host.state).unwrap().watching;
    assert_eq!(listed.len(), 1);
    assert_eq!((listed[0].device_name.as_str(), listed[0].device_kind.as_str(), listed[0].agent.as_str()), ("Pixel", "phone", agent.name.as_str()));
    assert_eq!(listed[0].last_sent_ms, None, "watching, not driving");
    assert_eq!(listed[0].block_id.as_deref(), Some(agent.block_id.as_str()), "the agent's pane, for its strip");

    // What the input route records once a send is delivered (a seeded agent has no process to deliver to). It takes a
    // send only from a device with Can send, and only such a device is shown as driving.
    host.state.mstore.viewer_device_set_can_send(&device.device_id, true).unwrap();
    host.state.viewer.note_sent(&device.device_id, &agent.name, 42);
    assert_eq!(watching_impl(&host.state).unwrap().watching[0].last_sent_ms, Some(42), "it drove the agent");

    assert_eq!(stop_watching_impl(&host.state, &device.device_id, false).unwrap().feeds_closed, 1);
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

    stop_watching_impl(&host.state, &device.device_id, true).unwrap();
    let mut again = viewer.open_feed(&device, &agent.name).await.expect("allowed again");
    assert_eq!(again.next_event().await.expect("the snapshot").0, "snapshot");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_device_reads_and_sends_nothing_but_hello_until_allowed_again() {
    let host = start_host();
    let viewer = start_viewer(&host);
    let agent = host.seed_agent("two-srv-watching-hold");
    let line = serde_json::json!({ "type": "user", "message": { "role": "user", "content": "hello" } }).to_string();
    host.append(&agent, &line);
    let device = viewer.pair(&host, "Pixel").await.unwrap();
    let mut feed = viewer.open_feed(&device, &agent.name).await.unwrap();
    let (_, _, snapshot) = feed.next_event().await.expect("the snapshot");
    let gen = snapshot["gen"].as_str().unwrap().to_string();
    let history = format!("/agentmux/viewer/agents/{}/history?before={gen}:1", agent.name);
    let attachment = format!("/agentmux/viewer/agents/{}/attachments/{}?at={gen}:0", agent.name, "c0ffee00".repeat(8));
    assert_eq!(viewer.get(&device, &history).await.unwrap().status().as_u16(), 200, "before the stop");

    stop_watching_impl(&host.state, &device.device_id, false).unwrap();
    for path in ["/agentmux/viewer/agents", history.as_str(), attachment.as_str()] {
        let resp = viewer.get(&device, path).await.unwrap();
        assert_eq!(resp.status().as_u16(), 403, "{path}");
        assert_eq!(resp.json::<serde_json::Value>().await.unwrap()["reason"], "stopped_by_host", "{path}");
    }
    let (status, body) = viewer.send(&device, &agent.name, "still here?", true).await.unwrap();
    assert_eq!((status.as_u16(), body["reason"].as_str()), (403, Some("stopped_by_host")), "a send");
    assert_eq!(viewer.get(&device, "/agentmux/viewer/hello").await.unwrap().status().as_u16(), 200, "hello still answers");

    stop_watching_impl(&host.state, &device.device_id, true).unwrap();
    assert_eq!(viewer.get(&device, &history).await.unwrap().status().as_u16(), 200, "allowed again");
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The peer list after another computer's AgentMux restarted: the entry from before the restart leaves once it has stopped
//! answering and the new one answers, and two copies that run side by side on one computer are left alone.

use mdns_sd::{ServiceEvent, ServiceInfo};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::handle_event_tests::test_discovery;
use super::{LanDiscovery, LanInstance, SERVICE_TYPE};

fn now() -> u64 {
    agentmux_common::time::now_secs_u64()
}

/// A listener on loopback that gives every request the answer `status`; a 200 carries an agent list.
async fn answering(status: &'static str) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut request = [0u8; 4096];
                let _ = stream.read(&mut request).await;
                let body = r#"{"agents":[]}"#;
                let answer = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                let _ = stream.write_all(answer.as_bytes()).await;
            });
        }
    });
    port
}

/// A port where nothing listens.
async fn closed() -> u16 {
    tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port()
}

/// An entry of install `install` on channel `channel`; `polled` is when it last answered, 0 for never.
fn entry(install: &str, channel: &str, port: u16, key: &str, polled: u64) -> LanInstance {
    serde_json::from_value(serde_json::json!({
        "instance_id": "", "hostname": "other-computer", "version": "0.60.9", "channel": channel, "address": "127.0.0.1",
        "port": port, "auth_key": key, "agents": [], "first_seen": now() - 100, "last_seen": now() - 1,
        "last_polled_ok": polled, "other_ttl_secs": 4500, "install_id": install
    }))
    .unwrap()
}

fn table(entries: Vec<LanInstance>) -> LanDiscovery {
    let discovery = test_discovery("this-computer", 1);
    for (n, e) in entries.into_iter().enumerate() {
        discovery.instances.write().insert(format!("entry-{n}._agentmux._tcp.local."), e);
    }
    discovery
}

async fn poll(discovery: &LanDiscovery) {
    let http = crate::http_client::local_client_with(|b| b.timeout(std::time::Duration::from_secs(5)));
    discovery.poll_peers_once(&http).await;
}

fn listed_ports(discovery: &LanDiscovery) -> Vec<u16> {
    let mut ports: Vec<u16> = discovery.get_all_instances().iter().map(|i| i.port).collect();
    ports.sort_unstable();
    ports
}

#[tokio::test]
async fn after_a_restart_on_a_new_port_only_the_new_entry_is_listed() {
    let (old, new) = (closed().await, answering("200 OK").await);
    let discovery = table(vec![entry("install-a", "stable", old, "old-key", now() - 20), entry("install-a", "stable", new, "new-key", 0)]);
    poll(&discovery).await;
    assert_eq!(listed_ports(&discovery), [new]);
}

#[tokio::test]
async fn an_old_port_that_now_refuses_the_old_key_is_not_listed() {
    let (old, new) = (answering("401 Unauthorized").await, answering("200 OK").await);
    let discovery = table(vec![entry("install-a", "stable", old, "old-key", now() - 20), entry("install-a", "stable", new, "new-key", 0)]);
    poll(&discovery).await;
    assert_eq!(listed_ports(&discovery), [new]);
}

#[tokio::test]
async fn the_old_entry_leaves_the_table_after_two_rounds_without_an_answer() {
    let (old, new) = (closed().await, answering("200 OK").await);
    let discovery = table(vec![entry("install-a", "stable", old, "old-key", now() - 20), entry("install-a", "stable", new, "new-key", 0)]);
    poll(&discovery).await;
    assert_eq!(discovery.instances.read().len(), 2, "one unanswered round removes nothing");
    poll(&discovery).await;
    let left: Vec<u16> = discovery.instances.read().values().map(|i| i.port).collect();
    assert_eq!(left, [new]);
}

#[tokio::test]
async fn another_channel_and_another_install_on_the_same_computer_are_left_alone() {
    let running = answering("200 OK").await;
    let discovery = table(vec![
        entry("install-a", "stable", running, "k1", 0),
        entry("install-a", "dev", closed().await, "k2", now() - 20),
        entry("install-b", "stable", closed().await, "k3", now() - 20),
    ]);
    poll(&discovery).await;
    poll(&discovery).await;
    assert_eq!(discovery.instances.read().len(), 3);
    assert_eq!(discovery.get_all_instances().len(), 3);
}

#[tokio::test]
async fn a_new_claim_that_does_not_answer_removes_nothing() {
    let (running, claimed) = (answering("200 OK").await, closed().await);
    let discovery = table(vec![entry("install-a", "stable", running, "k", now() - 20), entry("install-a", "stable", claimed, "other", 0)]);
    poll(&discovery).await;
    poll(&discovery).await;
    assert_eq!(discovery.instances.read().len(), 2);
    assert!(listed_ports(&discovery).contains(&running));
}

#[test]
fn a_restart_on_the_same_port_takes_the_new_key_from_its_announcement() {
    let discovery = test_discovery("this-computer", 1);
    let announced = |key: &str| {
        let properties = [("hostname", "other-computer"), ("auth_key", key)];
        ServiceInfo::new(SERVICE_TYPE, "agentmux-other-computer-29701", "other-computer.local.", "192.0.2.7", 29701, &properties[..]).unwrap()
    };
    discovery.handle_event(ServiceEvent::ServiceResolved(announced("old-key")));
    discovery.handle_event(ServiceEvent::ServiceResolved(announced("new-key")));
    let keys: Vec<String> = discovery.get_all_instances().into_iter().map(|i| i.auth_key).collect();
    assert_eq!(keys, ["new-key"]);
}

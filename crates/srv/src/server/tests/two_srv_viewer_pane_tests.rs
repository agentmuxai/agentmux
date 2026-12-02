// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The viewing srv's channel for a remote agent (`backend::remote_panes::pane`) against the real host listener
//! (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §4, §7): the feed fills
//! the ring, new lines follow, one channel serves every pane of the agent, and a revoke on the host ends it.

use std::time::Duration;

use crate::backend::remote_panes::host;
use crate::backend::remote_panes::pane::{Change, Connection, Panes, MAX_PANES};
use crate::backend::tower::peers::test_support::peers_in;

use super::two_srv::{start_host, Host};

fn link(host: &Host) -> String {
    format!(
        "agentmux://pair?v=1&host={}&port={}&fp={}&code={}&hostname=studio",
        host.addr.ip(),
        host.addr.port(),
        host.fingerprint,
        host.new_pairing_code()
    )
}

/// The next change that `want` picks out, within ten seconds.
async fn until<T>(changes: &mut tokio::sync::broadcast::Receiver<Change>, mut want: impl FnMut(&Change) -> Option<T>) -> T {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match changes.recv().await {
                Ok(change) => {
                    if let Some(found) = want(&change) {
                        return found;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(e) => panic!("the pane's changes ended: {e}"),
            }
        }
    })
    .await
    .expect("no such change in ten seconds")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remote_agent_is_watched_through_one_channel_until_the_host_revokes_this_computer() {
    let host = start_host();
    host.allow_computers(true);
    let agent = host.seed_agent("viewer-pane");
    host.append(&agent, r#"{"type":"user","message":{"role":"user","content":"first"}}"#);
    let dir = tempfile::tempdir().unwrap();
    let (peers, _) = peers_in(dir.path());
    let peer = host::pair(peers, &link(&host), "laptop").await.unwrap();
    let panes = Panes::new(peers);

    let pane = panes.open(&peer.id, &agent.name).unwrap();
    let mut changes = pane.subscribe();
    until(&mut changes, |c| matches!(c, Change::Snapshot { .. }).then_some(())).await;
    let (_, held) = pane.ring.lock().range(0, 100);
    assert!(held.iter().any(|l| l.contains("first")), "{held:?}");
    assert_eq!(pane.facts().connection, Some(Connection::Live));

    // A second pane of the same agent shares the channel; it stays open until both close.
    let again = panes.open(&peer.id, &agent.name).unwrap();
    assert!(std::sync::Arc::ptr_eq(&pane, &again));
    assert_eq!(panes.len(), 1);

    host.append(&agent, r#"{"type":"assistant","message":{"role":"assistant","content":"second"}}"#);
    let (line, count) = until(&mut changes, |c| match c {
        Change::Append { line, count } => Some((*line, *count)),
        _ => None,
    })
    .await;
    assert_eq!(count, 1);
    let (_, new) = pane.ring.lock().range(line, 1);
    assert!(new[0].contains("second"), "{new:?}");

    // Revoked on the host: the feed ends, saying the pairing is gone, and is not tried again.
    crate::server::app_api::viewer::revoke_impl(&host.state, &peer.device_id).unwrap();
    let reason = until(&mut changes, |c| match c {
        Change::Connection(Connection::Ended { reason, .. }) => Some(reason.clone()),
        _ => None,
    })
    .await;
    assert_eq!(reason, "unpaired");

    panes.close(&peer.id, &agent.name);
    assert!(panes.get(&peer.id, &agent.name).is_some(), "one pane still shows it");
    panes.close(&peer.id, &agent.name);
    assert!(panes.is_empty(), "the last close drops it");
}

/// What the window gets: `remotepane.open` gives what is held, and each change is told (srv publishes it as
/// `remotepane:<computer>:<agent>`) in the shape the window reads.
#[tokio::test(flavor = "multi_thread")]
async fn the_window_opens_a_remote_agent_and_is_told_its_changes() {
    let host = start_host();
    host.allow_computers(true);
    let agent = host.seed_agent("viewer-window");
    host.append(&agent, r#"{"type":"user","message":{"role":"user","content":"hello"}}"#);
    let dir = tempfile::tempdir().unwrap();
    let (peers, _) = peers_in(dir.path());
    let peer = host::pair(peers, &link(&host), "laptop").await.unwrap();
    let told = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
    let on_change: crate::backend::remote_panes::pane::OnChange = {
        let told = told.clone();
        std::sync::Arc::new(move |computer: &str, agent: &str, change: &Change| {
            told.lock().push((crate::backend::remote_panes::wire::broker_event_id(computer, agent), crate::backend::remote_panes::wire::change(change)));
        })
    };
    let panes = Panes::new(peers).with_on_change(on_change);
    let req = crate::backend::rpc_types::RemotePaneOpenReq { block_id: "block-1".into(), computer: peer.id.clone(), agent: agent.name.clone() };
    let opened = crate::server::app_api::remote_panes::open(&panes, &req).unwrap();
    assert_eq!(opened.event, format!("remotepane:{}:{}", peer.id, agent.name));

    let pane = panes.get(&peer.id, &agent.name).unwrap();
    let mut changes = pane.subscribe();
    if pane.ring.lock().next_line() == 0 {
        until(&mut changes, |c| matches!(c, Change::Snapshot { .. }).then_some(())).await;
    }
    let again = crate::server::app_api::remote_panes::open(&panes, &req).unwrap();
    assert!(again.lines.lines.iter().any(|l| l.contains("hello")), "{:?}", again.lines);
    assert_eq!(again.connection.state, "live");
    let kinds: Vec<String> = told.lock().iter().map(|(_, c)| c.kind.clone()).collect();
    assert!(kinds.contains(&"snapshot".to_string()) && kinds.contains(&"connection".to_string()), "{kinds:?}");
    assert!(told.lock().iter().all(|(event, _)| *event == opened.event));

    panes.close_for("block-1");
    assert!(panes.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn no_more_than_six_remote_agents_are_open_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let (peers, _) = peers_in(dir.path());
    let panes = Panes::new(peers);
    // Nothing is paired as "p": each feed ends at once, but the panes stay open until closed.
    for n in 0..MAX_PANES {
        panes.open("p", &format!("agent-{n}")).unwrap();
    }
    assert!(panes.open("p", "one-more").err().is_some_and(|e| e.contains("At most 6")));
    panes.open("p", "agent-0").expect("an open one opens again");
    panes.close("p", "agent-1");
    panes.open("p", "one-more").expect("room after a close");
}

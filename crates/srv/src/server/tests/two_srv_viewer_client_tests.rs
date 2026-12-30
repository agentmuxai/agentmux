// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The viewing side's own client (`backend::remote_panes`) against the real host listener
//! (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md, phase 2): it pairs as a
//! computer with a key of its own, and the host takes its signed feed open and its signed send, the way the test
//! client of the host-side suite does.

use crate::backend::remote_panes::host::{self, Host as Remote, Refusal};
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

/// Reads the feed until its first event, and gives its name.
async fn first_event(mut feed: reqwest::Response) -> String {
    let mut buf = String::new();
    while let Some(chunk) = tokio::time::timeout(std::time::Duration::from_secs(10), feed.chunk()).await.expect("the feed is silent").unwrap() {
        buf.push_str(&String::from_utf8_lossy(&chunk));
        if let Some(line) = buf.lines().find_map(|l| l.strip_prefix("event: ")) {
            return line.to_string();
        }
    }
    panic!("the feed ended before its first event: {buf}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_pairs_with_its_own_key_then_watches_and_sends_signed() {
    let host = start_host();
    let agent = host.seed_agent("viewer-client");
    let _stdin = host.run(&agent);
    let dir = tempfile::tempdir().unwrap();
    let (peers, tokens) = peers_in(dir.path());

    // Not while the host's person doesn't allow computers: the refusal says where to allow it, and nothing is kept.
    let err = host::pair(peers, &link(&host), "laptop").await.unwrap_err();
    assert!(err.contains("Allow computers paired by link to watch agents here"), "{err}");
    assert!(err.contains("Block every computer"), "{err}");
    assert!(peers.computers().is_empty() && tokens.0.lock().unwrap().is_empty());

    host.allow_computers(true);
    let peer = host::pair(peers, &link(&host), "laptop").await.unwrap();
    assert!(peer.computer);
    assert!(peers.list().is_empty(), "Tower doesn't list a pairing to watch agents");
    let kept = tokens.0.lock().unwrap().keys().cloned().collect::<std::collections::BTreeSet<_>>();
    assert_eq!(kept, [peer.secret_key(), peer.signing_key_secret()].into_iter().collect(), "the token and the key, in the secret store");
    let on_disk = std::fs::read_to_string(dir.path().join(crate::backend::tower::peers::FILE)).unwrap();
    assert!(!on_disk.contains(&tokens.0.lock().unwrap()[&peer.signing_key_secret()]), "no key on disk");
    let device = host.state.mstore.viewer_device_get(&peer.device_id).unwrap().expect("the host lists it");
    assert_eq!(device.kind, crate::backend::storage::viewer_devices::DeviceKind::Computer);

    let remote = Remote::connect(peers, &peer.id).await.unwrap();
    let hello = remote.hello().await.unwrap();
    assert_eq!(hello.send, "off");

    // The feed open is signed with the key the host pinned: its snapshot comes first.
    let feed = remote.open_feed(&agent.name, None).await.unwrap();
    assert_eq!(first_event(feed).await, "snapshot");

    // Sending is off until the host's person turns it on; then the signed send is delivered.
    let off = remote.send(&agent.name, "run the tests", &uuid::Uuid::new_v4().to_string(), Some("ana")).await.unwrap_err();
    assert!(matches!(&off, Refusal::Refused { status: 403, .. }), "{off:?}");
    host.state.mstore.viewer_device_set_can_send(&peer.device_id, true).unwrap();
    let (status, body) = remote.send(&agent.name, "run the tests", &uuid::Uuid::new_v4().to_string(), Some("ana")).await.unwrap();
    assert_eq!((status, body["state"].as_str()), (reqwest::StatusCode::ACCEPTED, Some("delivered")));

    // Revoked on the host: the next request says the pairing is gone.
    crate::server::app_api::viewer::revoke_impl(&host.state, &peer.device_id).unwrap();
    assert!(remote.hello().await.unwrap_err().unpaired());

    // Forgotten here: the token and the key go from the secret store.
    peers.forget(&peer.id).unwrap();
    assert!(tokens.0.lock().unwrap().is_empty() && peers.computers().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_with_another_certificate_is_not_reached() {
    let host = start_host();
    host.allow_computers(true);
    let dir = tempfile::tempdir().unwrap();
    let (peers, _) = peers_in(dir.path());
    let err = host::pair(peers, &link(&host).replace(&host.fingerprint, &"0".repeat(64)), "laptop").await.unwrap_err();
    assert!(err.contains("isn't the one it was paired with") || err.contains("Can't reach"), "{err}");
    assert!(peers.computers().is_empty());
}

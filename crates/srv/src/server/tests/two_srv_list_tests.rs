// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One of my computers let in by its list, over the real pinned listener
//! (docs/specs/SPEC_ONE_LAN_PAIRING_WITH_A_FEATURE_LIST_2026_12_26.md sections 5, 6 and 10): refused until ticked,
//! connected with no code, held to what is ticked now, and nothing else changed for any other device.

use super::two_srv::{start_host, start_viewer, Host, Seeded};
use crate::backend::lan::envelope;
use crate::backend::remote_panes::by_list::{self, Offered, PairProof, CHALLENGE_PATH, PAIR_PATH};
use crate::backend::remote_panes::host::{Host as There, Refusal};
use crate::backend::rpc_types::CommandLanComputersSetData;
use crate::backend::tower::peers::{test_support::peers_in, Peer, Peers};
use crate::backend::viewer::client::pinned_client;
use crate::server::lan_gate::test_support::{peer_id, SEED};

/// The host, its own install id, and the id of the computer of mine that is paired with it.
fn host_with_my_computer() -> (Host, String, String) {
    let host = start_host();
    let mine = peer_id(&host.state);
    let own = crate::server::lan_gate::origin::own_install_id(&host.state).unwrap();
    (host, own, mine)
}

fn offered(host: &Host, own: &str) -> Offered {
    Offered {
        install_id: own.to_string(),
        address: host.addr.ip().to_string(),
        port: host.addr.port(),
        fingerprint: host.fingerprint.clone(),
        hostname: "studio".to_string(),
        channel: String::new(),
    }
}

async fn tick(host: &Host, computer: &str, watch: bool, drive: bool) {
    let cmd = CommandLanComputersSetData { install_id: computer.to_string(), watch, drive };
    crate::server::app_api::lan_computers::set_impl(&host.state, &cmd).await.unwrap();
}

async fn connect(peers: &'static Peers, host: &Host, own: &str, seed: &[u8; 32]) -> Result<Peer, String> {
    by_list::connect(peers, &offered(host, own), seed, "laptop").await
}

async fn status_of(peers: &'static Peers, peer: &Peer) -> Result<String, u16> {
    match There::connect(peers, &peer.id).await.unwrap().hello().await {
        Ok(hello) => Ok(hello.send),
        Err(Refusal::Refused { status, .. }) => Err(status),
        Err(other) => panic!("{other:?}"),
    }
}

async fn watches(peers: &'static Peers, peer: &Peer, agent: &Seeded) -> bool {
    There::connect(peers, &peer.id).await.unwrap().open_feed(&agent.name, None).await.is_ok()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_is_not_ticked_is_not_let_in() {
    let (host, own, _mine) = host_with_my_computer();
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let err = connect(peers, &host, &own, &SEED).await.unwrap_err();
    assert!(err.contains("403"), "{err}");
    assert!(host.state.mstore.viewer_device_list().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_ticked_computer_connects_with_no_code_and_is_held_to_what_is_ticked_now() {
    let (host, own, mine) = host_with_my_computer();
    let agent = host.seed_agent("two-srv-list-watch");
    tick(&host, &mine, true, false).await;
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let peer = connect(peers, &host, &own, &SEED).await.unwrap();
    assert!(peer.computer);
    assert_eq!(peer.install_id, own);

    // Watch, with `viewer:allowcomputers` off: that setting is about computers paired by link.
    assert_eq!(status_of(peers, &peer).await, Ok("off".to_string()));
    assert!(watches(peers, &peer, &agent).await);
    let device = &host.state.mstore.viewer_device_list().unwrap()[0];
    assert!(!device.can_send, "drive was not ticked");

    tick(&host, &mine, true, true).await;
    assert_eq!(status_of(peers, &peer).await, Ok("allowed".to_string()));
    tick(&host, &mine, true, false).await;
    assert_eq!(status_of(peers, &peer).await, Ok("off".to_string()));

    tick(&host, &mine, false, false).await;
    assert!(host.state.mstore.viewer_device_list().unwrap().is_empty(), "no device is left for a build that knows no list");
    assert_eq!(status_of(peers, &peer).await, Err(401));
}

#[tokio::test(flavor = "multi_thread")]
async fn blocking_every_computer_refuses_a_ticked_one_and_keeps_its_list() {
    let (host, own, mine) = host_with_my_computer();
    tick(&host, &mine, true, false).await;
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let peer = connect(peers, &host, &own, &SEED).await.unwrap();
    let block = |on: bool| {
        let mut settings = host.state.config_watcher.get_settings();
        settings.extra.insert(crate::server::lan_computers::SETTING_BLOCK_COMPUTERS.to_string(), serde_json::json!(on));
        host.state.config_watcher.update_settings(settings);
    };
    block(true);
    assert_eq!(status_of(peers, &peer).await, Err(403));
    block(false);
    assert_eq!(status_of(peers, &peer).await, Ok("off".to_string()));
}

#[tokio::test(flavor = "multi_thread")]
async fn ticking_one_computer_changes_nothing_for_a_phone_or_a_link_paired_computer() {
    let (host, _own, mine) = host_with_my_computer();
    let viewer = start_viewer(&host);
    host.allow_computers(true);
    let linked = viewer.pair_as(&host, "old-laptop", Some("computer")).await.unwrap();
    let phone = viewer.pair(&host, "Pixel").await.unwrap();
    host.allow_computers(false);
    let before: Vec<_> = host.state.mstore.viewer_device_list().unwrap();

    tick(&host, &mine, true, true).await;

    assert_eq!(host.state.mstore.viewer_device_list().unwrap(), before);
    assert_eq!(viewer.get(&linked, "/agentmux/viewer/hello").await.unwrap().status(), 403, "still off for links");
    assert_eq!(viewer.get(&phone, "/agentmux/viewer/hello").await.unwrap().status(), 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn another_install_and_a_proof_for_another_listener_get_no_token() {
    let (host, own, mine) = host_with_my_computer();
    tick(&host, &mine, true, true).await;
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let stranger = connect(peers, &host, &own, &[5; 32]).await.unwrap_err();
    assert!(stranger.contains("403"), "{stranger}");

    let client = pinned_client(&host.fingerprint, std::time::Duration::from_secs(10)).unwrap();
    let post = |path: &'static str, body: Vec<u8>| {
        let mut req = client.post(format!("https://{}{path}", host.addr));
        for (name, value) in envelope::sign(&SEED, "POST", path, &body, &own, agentmux_common::time::now_secs()) {
            req = req.header(name, value);
        }
        req.body(body).send()
    };
    let unsigned = client.post(format!("https://{}{CHALLENGE_PATH}", host.addr)).body("{}").send().await.unwrap();
    assert_eq!(unsigned.status(), 401);
    let challenge: serde_json::Value = post(CHALLENGE_PATH, b"{}".to_vec()).await.unwrap().json().await.unwrap();
    let key = crate::backend::remote_panes::key::ComputerKey::generate().unwrap();
    let proof = |fingerprint: &str| {
        serde_json::to_vec(&PairProof {
            challenge: challenge["challenge"].as_str().unwrap().to_string(),
            fingerprint: fingerprint.to_string(),
            device_key: key.public(),
            device_name: "laptop".to_string(),
        })
        .unwrap()
    };
    let elsewhere = post(PAIR_PATH, proof(&"a".repeat(64))).await.unwrap();
    assert_eq!(elsewhere.status(), 403);
    // The challenge was spent by that answer.
    let again = post(PAIR_PATH, proof(&host.fingerprint)).await.unwrap();
    assert_eq!(again.status(), 403);
    assert!(host.state.mstore.viewer_device_list().unwrap().is_empty());
}

/// A computer that is ticked and connected, with one paired device.
async fn connected(peers: &'static Peers, host: &Host, own: &str, mine: &str) -> (Peer, String) {
    tick(host, mine, true, false).await;
    let peer = connect(peers, host, own, &SEED).await.unwrap();
    let device = host.state.mstore.viewer_device_list().unwrap()[0].device_id.clone();
    (peer, device)
}

fn grant_of(host: &Host, computer: &str) -> (bool, bool) {
    let grant = crate::server::lan_computers::identity(&host.state).unwrap().lan_grant_get(computer).unwrap();
    (grant.watch, grant.drive)
}

#[tokio::test(flavor = "multi_thread")]
async fn unpairing_from_either_side_leaves_no_device_and_no_list() {
    for by in ["me", "peer"] {
        let (host, own, mine) = host_with_my_computer();
        let dir = tempfile::tempdir().unwrap();
        let (peers, _tokens) = peers_in(dir.path());
        let (peer, _device) = connected(peers, &host, &own, &mine).await;

        crate::server::lan_pairing::ops::end(&host.state, &mine, by).expect("it was paired");

        assert!(host.state.mstore.viewer_device_list().unwrap().is_empty(), "{by}");
        assert_eq!(grant_of(&host, &mine), (false, false), "{by}");
        assert_eq!(status_of(peers, &peer).await, Err(401), "{by}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_it_in_the_device_list_unticks_it_so_it_does_not_come_back() {
    let (host, own, mine) = host_with_my_computer();
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let (_peer, device) = connected(peers, &host, &own, &mine).await;

    let (result, listed) = crate::server::app_api::viewer::remove_impl(&host.state, &device).unwrap();
    assert!(result.revoked);
    assert_eq!(listed.as_deref(), Some(mine.as_str()));
    assert_eq!(grant_of(&host, &mine), (false, false));
    // What the next offer would make it do.
    let again = connect(peers, &host, &own, &SEED).await.unwrap_err();
    assert!(again.contains("403"), "{again}");
    assert!(host.state.mstore.viewer_device_list().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn can_drive_in_the_device_list_and_drive_in_its_row_are_one_value() {
    let (host, own, mine) = host_with_my_computer();
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let (peer, device) = connected(peers, &host, &own, &mine).await;

    crate::server::app_api::viewer::can_send_impl(&host.state, &device, true).unwrap();
    assert_eq!(grant_of(&host, &mine), (true, true));
    assert_eq!(status_of(peers, &peer).await, Ok("allowed".to_string()));
    crate::server::app_api::viewer::can_send_impl(&host.state, &device, false).unwrap();
    assert_eq!(grant_of(&host, &mine), (true, false));
    assert_eq!(status_of(peers, &peer).await, Ok("off".to_string()));
}

#[test]
fn an_agent_and_a_connection_that_is_not_the_window_are_refused_the_lists() {
    use crate::backend::rpc_types::RpcContext;
    use crate::server::dispatch_guard::{decide, Mode, Verdict};
    // As a shipped srv decides: the guard is open inside tests, so its rule is asked directly.
    let agent = RpcContext { agent_id: "korp".into(), operator_proven: true, ..Default::default() };
    for command in ["lan.computers.set", "lan.computers.list"] {
        let data = serde_json::json!({ "install_id": "x", "watch": true, "drive": true });
        for ctx in [agent.clone(), RpcContext::default()] {
            let verdict = decide(command, &data, &ctx, Mode::default());
            assert!(matches!(verdict, Verdict::Refuse(_)), "{command}: {verdict:?}");
        }
        assert_eq!(decide(command, &data, &RpcContext::operator_for_tests(), Mode::default()), Verdict::Allow, "{command}");
    }
}

/// How the pane ends: its reason and what it says.
async fn ended(pane: &crate::backend::remote_panes::pane::RemotePane) -> (String, String) {
    use crate::backend::remote_panes::pane::Connection;
    for _ in 0..200 {
        if let Some(Connection::Ended { reason, message }) = pane.facts().connection {
            return (reason, message);
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the pane did not end: {:?}", pane.facts().connection);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unticked_computer_is_told_the_access_ended_not_to_pair_again() {
    use crate::backend::remote_panes::pane::{Connection, Panes};
    let (host, own, mine) = host_with_my_computer();
    let agent = host.seed_agent("two-srv-list-ended");
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let (peer, _device) = connected(peers, &host, &own, &mine).await;
    let panes = Panes::new(peers);
    let pane = panes.open(&peer.id, &agent.name).unwrap();
    for _ in 0..200 {
        if pane.facts().connection == Some(Connection::Live) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(pane.facts().connection, Some(Connection::Live));

    tick(&host, &mine, false, false).await;
    let (reason, message) = ended(&pane).await;
    assert_eq!(reason, "withdrawn");
    assert!(message.starts_with("Access ended by ") && !message.contains("Pair"), "{message}");

    // As for a computer that was away at the untick: it still keeps the entry, and opens a pane later.
    panes.close(&peer.id, &agent.name);
    let later = panes.open(&peer.id, &agent.name).unwrap();
    assert_eq!(ended(&later).await.0, "withdrawn");
}

/// Wait until the pane's connection is as `wanted` says, for as long as the longest wait between two tries and more.
async fn until_connection(
    pane: &crate::backend::remote_panes::pane::RemotePane,
    wanted: impl Fn(&crate::backend::remote_panes::pane::Connection) -> bool,
) -> crate::backend::remote_panes::pane::Connection {
    for _ in 0..900 {
        if let Some(c) = pane.facts().connection.filter(|c| wanted(c)) {
            return c;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("not so: {:?}", pane.facts().connection);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_view_cut_by_a_block_says_why_and_comes_back_by_itself_once_unblocked() {
    use crate::backend::remote_panes::pane::{Connection, Panes};
    let (host, own, mine) = host_with_my_computer();
    let agent = host.seed_agent("two-srv-list-blocked");
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let (peer, _device) = connected(peers, &host, &own, &mine).await;
    let panes = Panes::new(peers);
    let pane = panes.open(&peer.id, &agent.name).unwrap();
    until_connection(&pane, |c| *c == Connection::Live).await;

    let block = |on: bool| {
        let mut settings = host.state.config_watcher.get_settings();
        settings.extra.insert(crate::server::lan_computers::SETTING_BLOCK_COMPUTERS.to_string(), serde_json::json!(on));
        host.state.config_watcher.update_settings(settings);
    };
    block(true);
    // The feed notices at its next event.
    host.append(&agent, r#"{"type":"assistant","message":{"role":"assistant","content":"after the block"}}"#);
    let held = until_connection(&pane, |c| matches!(c, Connection::OnHold { .. } | Connection::Ended { .. })).await;
    assert!(matches!(&held, Connection::OnHold { message } if message.contains("is not letting this computer watch")), "{held:?}");

    block(false);
    until_connection(&pane, |c| *c == Connection::Live).await;
}

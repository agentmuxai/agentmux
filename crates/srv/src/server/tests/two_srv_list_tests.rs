// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One of my computers let in by its list, over the real pinned listener
//! (docs/specs/SPEC_ONE_LAN_PAIRING_WITH_A_FEATURE_LIST_2026_12_26.md sections 5, 6 and 10): refused until ticked,
//! connected with no code, held to what is ticked now, and nothing else changed for any other device.

use super::two_srv::{listen_again, listen_at, listen_on, start_host, start_viewer, Host, Seeded};
use crate::backend::lan::envelope;
use crate::backend::remote_panes::by_list::{self, Offered, PairProof, CHALLENGE_PATH, PAIR_PATH};
use crate::backend::remote_panes::host::{pair as pair_by_link, Host as There, Refusal};
use crate::backend::rpc_types::CommandLanComputersSetData;
use crate::backend::tower::peers::{test_support::peers_in, Peer, Peers};
use crate::backend::viewer::client::pinned_client;
use crate::server::lan_gate::test_support::{peer_id, SEED};
use crate::server::lan_viewer_offer::{ask, take, Outcome, ViewerOffer, ASK_PATH};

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
    by_list::connect(peers, &offered(host, own), seed, "laptop").await.map_err(|e| e.to_string())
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

/// The link a host shows, naming itself "studio".
fn link_to(host: &Host) -> String {
    let (ip, port, fingerprint) = (host.addr.ip(), host.addr.port(), &host.fingerprint);
    format!("agentmux://pair?v=1&host={ip}&port={port}&fp={fingerprint}&code={}&hostname=studio", host.new_pairing_code())
}

/// A computer paired by link that is then ticked keeps one entry, the list's, under the id it had: what is open on it
/// goes on, and no older entry answers for it. So whether links are still let in there or not.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_connect_takes_over_the_pairing_by_link_with_the_same_computer() {
    for links_left_on in [true, false] {
        let (host, own, mine) = host_with_my_computer();
        host.allow_computers(true);
        let dir = tempfile::tempdir().unwrap();
        let (peers, tokens) = peers_in(dir.path());
        let first = pair_by_link(peers, &link_to(&host), "laptop").await.unwrap();
        let second = pair_by_link(peers, &link_to(&host), "laptop").await.unwrap();
        assert_eq!(peers.computers().len(), 2);
        host.allow_computers(links_left_on);
        tick(&host, &mine, true, false).await;

        let listed = connect(peers, &host, &own, &SEED).await.unwrap();

        let kept = peers.computers();
        assert_eq!(kept.len(), 1, "{links_left_on}: {kept:?}");
        assert_eq!((kept[0].id.as_str(), kept[0].install_id.as_str()), (first.id.as_str(), own.as_str()));
        assert_ne!(listed.id, second.id);
        let secrets: std::collections::BTreeSet<_> = tokens.0.lock().unwrap().keys().cloned().collect();
        assert_eq!(secrets, [listed.secret_key(), listed.signing_key_secret()].into_iter().collect());
        assert_eq!(status_of(peers, &listed).await, Ok("off".to_string()), "let in by the list");
    }
}

/// A name is not a computer: a pairing by link with another computer of the same name stays beside the list's.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_connect_leaves_another_computer_of_the_same_name_as_it_is() {
    let (host, own, mine) = host_with_my_computer();
    let another = start_host();
    another.allow_computers(true);
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let linked = pair_by_link(peers, &link_to(&another), "laptop").await.unwrap();
    tick(&host, &mine, true, false).await;

    let listed = connect(peers, &host, &own, &SEED).await.unwrap();

    let mut kept: Vec<(String, String)> = peers.computers().into_iter().map(|p| (p.id, p.install_id)).collect();
    kept.sort();
    let mut both = vec![(linked.id, String::new()), (listed.id, own)];
    both.sort();
    assert_eq!(kept, both);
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
            also_held: Vec::new(),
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

/// The second request's body is its four fields, the devices it also holds when it says so, and nothing else.
#[tokio::test(flavor = "multi_thread")]
async fn a_pairing_body_with_a_field_missing_added_mistyped_or_too_long_is_refused() {
    let (host, own, mine) = host_with_my_computer();
    tick(&host, &mine, true, false).await;
    let client = pinned_client(&host.fingerprint, std::time::Duration::from_secs(10)).unwrap();
    let post = |path: &'static str, body: Vec<u8>| {
        let mut req = client.post(format!("https://{}{path}", host.addr));
        for (name, value) in envelope::sign(&SEED, "POST", path, &body, &own, agentmux_common::time::now_secs()) {
            req = req.header(name, value);
        }
        req.body(body).send()
    };
    let challenge: serde_json::Value = post(CHALLENGE_PATH, b"{}".to_vec()).await.unwrap().json().await.unwrap();
    let good = serde_json::json!({
        "challenge": challenge["challenge"],
        "fingerprint": host.fingerprint,
        "device_key": crate::backend::remote_panes::key::ComputerKey::generate().unwrap().public(),
        "device_name": "laptop",
    });

    let mut refused = Vec::new();
    for field in ["challenge", "fingerprint", "device_key", "device_name"] {
        let mut body = good.clone();
        body.as_object_mut().unwrap().remove(field);
        refused.push(body);
    }
    for (field, value) in [
        ("more", serde_json::json!("x")),
        ("device_name", serde_json::json!(7)),
        ("challenge", serde_json::json!("a".repeat(65))),
        ("fingerprint", serde_json::json!("a".repeat(65))),
        ("device_key", serde_json::json!("A".repeat(89))),
        ("device_name", serde_json::json!("x".repeat(257))),
        ("also_held", serde_json::json!("x")),
        ("also_held", serde_json::json!(["x"])),
        ("also_held", serde_json::json!([{ "device_id": "a" }])),
        ("also_held", serde_json::json!([{ "device_id": "a", "signature": "b", "more": 1 }])),
        ("also_held", serde_json::json!([{ "device_id": "a".repeat(65), "signature": "b" }])),
        ("also_held", serde_json::json!([{ "device_id": "a", "signature": "b".repeat(97) }])),
    ] {
        let mut body = good.clone();
        body[field] = value;
        refused.push(body);
    }
    for body in refused {
        let answer = post(PAIR_PATH, serde_json::to_vec(&body).unwrap()).await.unwrap();
        assert_eq!(answer.status(), 400, "{body}");
    }
    assert!(host.state.mstore.viewer_device_list().unwrap().is_empty());

    // A body over the limit, by the handler itself: the route's limit would refuse it before the handler ran.
    use crate::server::http_viewer_computer_pair::{handle_pair, MAX_BODY};
    let long = vec![b' '; MAX_BODY + 1];
    let mut headers = axum::http::HeaderMap::new();
    for (name, value) in envelope::sign(&SEED, "POST", PAIR_PATH, &long, &own, agentmux_common::time::now_secs()) {
        headers.insert(axum::http::HeaderName::from_bytes(name.as_bytes()).unwrap(), value.parse().unwrap());
    }
    let answer = handle_pair(axum::extract::State(host.state.clone()), headers, long.into()).await;
    assert_eq!(answer.status(), 413);

    // None of those spent the challenge: the body as it should be still pairs.
    let paired = post(PAIR_PATH, serde_json::to_vec(&good).unwrap()).await.unwrap();
    assert_eq!(paired.status(), 200);
    assert_eq!(host.state.mstore.viewer_device_list().unwrap().len(), 1);
}

/// A view opened by link and then taken over answers to the list on the watched computer: what is unticked there stops it
/// there, with nothing from the watching side.
#[tokio::test(flavor = "multi_thread")]
async fn a_taken_over_link_pairing_answers_to_the_list_on_the_watched_computer() {
    let (host, own, mine) = host_with_my_computer();
    host.allow_computers(true);
    let agent = host.seed_agent("taken-over");
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let linked = pair_by_link(peers, &link_to(&host), "laptop").await.unwrap();
    // The view opened by link: it holds the old pairing's token and key, whatever the watching side keeps later.
    let old = There::connect(peers, &linked.id).await.unwrap();
    let mut feed = old.open_feed(&agent.name, None).await.unwrap();

    tick(&host, &mine, true, true).await;
    connect(peers, &host, &own, &SEED).await.unwrap();
    assert_eq!(old.hello().await.unwrap().send, "allowed");

    tick(&host, &mine, true, false).await;
    assert_eq!(old.hello().await.unwrap().send, "off");
    let refused = old.send(&agent.name, "hello", &uuid::Uuid::new_v4().to_string(), None).await.unwrap_err();
    assert!(matches!(refused, Refusal::Refused { status: 403, .. }), "{refused:?}");
    tick(&host, &mine, true, true).await;
    assert_eq!(old.hello().await.unwrap().send, "allowed");

    tick(&host, &mine, false, false).await;
    let ended = async { while let Ok(Some(_)) = feed.chunk().await {} };
    tokio::time::timeout(std::time::Duration::from_secs(10), ended).await.expect("the old view's feed ends");
    assert!(old.hello().await.is_err(), "and its token is no longer taken");
}

/// The row left over from a pairing by link is older than the list's own: removing it ends that pairing and unticks
/// nothing, and removing the list's own row unticks the computer as before.
#[tokio::test(flavor = "multi_thread")]
async fn removing_the_row_a_take_over_left_behind_unticks_nothing() {
    let (host, own, mine) = host_with_my_computer();
    host.allow_computers(true);
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let linked = pair_by_link(peers, &link_to(&host), "laptop").await.unwrap();
    tick(&host, &mine, true, true).await;
    connect(peers, &host, &own, &SEED).await.unwrap();
    let wan = crate::server::lan_computers::identity(&host.state).unwrap();

    let (_, told) = crate::server::app_api::viewer::remove_impl(&host.state, &linked.device_id).unwrap();

    assert_eq!(told, None, "there is nothing to tell it");
    let grant = wan.lan_grant_get(&mine).unwrap();
    assert!(grant.watch && grant.drive);
    let left = host.state.mstore.viewer_device_list().unwrap();
    assert_eq!(left.len(), 1);
    let (_, told) = crate::server::app_api::viewer::remove_impl(&host.state, &left[0].device_id).unwrap();
    assert_eq!(told.as_deref(), Some(mine.as_str()));
    assert!(!wan.lan_grant_get(&mine).unwrap().watch);
}

/// Naming a device is not enough: only one signed for with that pairing's own key is filed under the computer.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_the_computer_cannot_sign_for_stays_as_it_was() {
    let (host, own, mine) = host_with_my_computer();
    host.allow_computers(true);
    tick(&host, &mine, true, false).await;
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let another = pair_by_link(peers, &link_to(&host), "another").await.unwrap();

    let client = pinned_client(&host.fingerprint, std::time::Duration::from_secs(10)).unwrap();
    let post = |path: &'static str, body: Vec<u8>| {
        let mut req = client.post(format!("https://{}{path}", host.addr));
        for (name, value) in envelope::sign(&SEED, "POST", path, &body, &own, agentmux_common::time::now_secs()) {
            req = req.header(name, value);
        }
        req.body(body).send()
    };
    let challenge: serde_json::Value = post(CHALLENGE_PATH, b"{}".to_vec()).await.unwrap().json().await.unwrap();
    let challenge = challenge["challenge"].as_str().unwrap().to_string();
    let key = crate::backend::remote_panes::key::ComputerKey::generate().unwrap();
    let signature = key.takeover_signature(&challenge, &host.fingerprint, &another.device_id).unwrap();
    let proof = PairProof {
        challenge,
        fingerprint: host.fingerprint.clone(),
        device_key: key.public(),
        device_name: "laptop".to_string(),
        also_held: vec![by_list::HeldDevice { device_id: another.device_id.clone(), signature }],
    };
    let resp = post(PAIR_PATH, serde_json::to_vec(&proof).unwrap()).await.unwrap();
    assert_eq!(resp.status(), 200);
    let wan = crate::server::lan_computers::identity(&host.state).unwrap();
    assert_eq!(wan.lan_grant_device_install(&another.device_id).unwrap(), None);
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
async fn unpairing_on_the_watching_computer_forgets_how_it_watched_and_ends_its_view() {
    use crate::backend::remote_panes::pane::{Connection, Panes};
    let (host, own, mine) = host_with_my_computer();
    let agent = host.seed_agent("two-srv-list-unpaired-here");
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let (peer, _device) = connected(peers, &host, &own, &mine).await;
    let panes = Panes::new(peers).with_install_key(std::sync::Arc::new(|| Some(SEED)));
    let pane = panes.open(&peer.id, &agent.name).unwrap();
    until_connection(&pane, |c| *c == Connection::Live).await;

    // Another computer's pairing ending leaves it.
    crate::server::lan_viewer_offer::unpaired(&panes, "another-install");
    assert_eq!(peers.computers().len(), 1);

    crate::server::lan_viewer_offer::unpaired(&panes, &own);
    assert!(peers.computers().is_empty(), "nothing is left for a click to reconnect with");
    let (reason, _) = ended(&pane).await;
    assert_eq!(reason, "forgotten");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_is_using_its_pairing_is_not_said_to_be_out_of_reach() {
    use crate::server::app_api::lan_computers::list_impl;
    let (host, own, mine) = host_with_my_computer();
    let agent = host.seed_agent("two-srv-list-reached");
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let (peer, _device) = connected(peers, &host, &own, &mine).await;
    // Without a viewer port the list says this computer is not listening, whatever else is true.
    host.state.viewer.advertised_port_handle().store(host.addr.port(), std::sync::atomic::Ordering::Relaxed);
    // As after a restart: telling it failed, and it has not been told again yet.
    host.state.viewer.offer_trouble.lock().insert(mine.clone(), "unreached");
    let why = || async { list_impl(&host.state).await.unwrap().computers.into_iter().find(|c| c.install_id == mine).unwrap().why_not };
    assert!(why().await.is_some());

    let there = There::connect(peers, &peer.id).await.unwrap();
    let _feed = there.open_feed(&agent.name, None).await.unwrap();
    assert_eq!(why().await, None);
    assert!(!host.state.viewer.offer_trouble.lock().contains_key(&mine), "nor once the view is closed");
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
    let panes = Panes::new(peers).with_install_key(std::sync::Arc::new(|| Some(SEED)));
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

/// Only watching by link is turned off there: an open view says that, naming the computer, and so does one opened after.
#[tokio::test(flavor = "multi_thread")]
async fn a_view_by_link_says_which_computer_no_longer_lets_links_watch_it() {
    use crate::backend::remote_panes::pane::{Connection, Panes};
    let (host, _own, _mine) = host_with_my_computer();
    host.allow_computers(true);
    let (open, later) = (host.seed_agent("by-link"), host.seed_agent("later"));
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let linked = pair_by_link(peers, &link_to(&host), "laptop").await.unwrap();
    let panes = Panes::new(peers);
    let pane = panes.open(&linked.id, &open.name).unwrap();
    until_connection(&pane, |c| *c == Connection::Live).await;

    host.allow_computers(false);
    let says = format!("{} doesn't let a computer paired by link watch its agents now.", linked.hostname);
    for pane in [pane, panes.open(&linked.id, &later.name).unwrap()] {
        let ended = until_connection(&pane, |c| matches!(c, Connection::Ended { .. })).await;
        assert!(matches!(&ended, Connection::Ended { message, .. } if message.starts_with(&says)), "{ended:?}");
    }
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
    assert!(!by_list::says_not_ticked(&peer, &SEED).await, "a block is not an untick");
    // The feed notices at its next event.
    host.append(&agent, r#"{"type":"assistant","message":{"role":"assistant","content":"after the block"}}"#);
    let held = until_connection(&pane, |c| matches!(c, Connection::OnHold { .. } | Connection::Ended { .. })).await;
    assert!(matches!(&held, Connection::OnHold { message } if message.contains("is not letting this computer watch")), "{held:?}");

    block(false);
    until_connection(&pane, |c| *c == Connection::Live).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_view_goes_on_by_itself_when_the_watched_computer_offers_itself_from_another_port() {
    use crate::backend::remote_panes::pane::{Connection, Panes};
    use crate::backend::storage::wan_identity::pairings::{Made, Pairing, Relation};
    let (host, own, _mine) = host_with_my_computer();
    let agent = host.seed_agent("two-srv-list-moved");

    // The watching computer: an srv state with an install key of its own, paired on the watched one as its own.
    let watcher = crate::server::tests::test_state();
    let _ = peer_id(&watcher);
    let watcher_id = crate::server::lan_gate::origin::own_install_id(&watcher).unwrap();
    let seed = crate::server::lan_computers::identity(&watcher).unwrap().instance_ensure(&watcher.hostname).unwrap().private_key;
    let wan = crate::server::lan_computers::identity(&host.state).unwrap();
    wan.lan_pairing_put(&Pairing { install_id: watcher_id.clone(), public_key: String::new(), host_hint: "laptop".into(), person_id: "loc:test".into(), person_name: "Test".into(), nickname: "laptop".into(), relation: Relation::Own, made: Made::Hand, paired_at: 1, last_seen_at: 1, seal: String::new() }).unwrap();
    tick(&host, &watcher_id, true, false).await;

    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let offer = |port: u16| ViewerOffer {
        purpose: String::new(),
        to: watcher_id.clone(),
        hostname: "studio".to_string(),
        channel: String::new(),
        port,
        fingerprint: host.fingerprint.clone(),
        watch: true,
        drive: false,
        counter: 1,
    };
    take(&watcher, peers, &own, host.addr.ip(), offer(host.addr.port())).await;
    let id = peers.computers()[0].id.clone();
    let device = || host.state.mstore.viewer_device_list().unwrap()[0].device_id.clone();
    let first = device();

    let panes = Panes::new(peers).with_install_key(std::sync::Arc::new(move || Some(seed)));
    let pane = panes.open(&id, &agent.name).unwrap();
    until_connection(&pane, |c| *c == Connection::Live).await;

    // Between the old token going and the new one being held, the list still ticked: the view keeps trying.
    crate::server::app_api::viewer::revoke_impl(&host.state, &first).unwrap();
    let between = until_connection(&pane, |c| {
        matches!(c, Connection::Ended { .. }) || matches!(c, Connection::Reconnecting { why } if why.contains("again"))
    })
    .await;
    assert!(matches!(between, Connection::Reconnecting { .. }), "{between:?}");

    // It is back on another port and offers itself again: the same entry, and the open view is live by itself.
    let (moved, _stop) = listen_again(&host);
    host.stop.cancel();
    take(&watcher, peers, &own, moved.ip(), offer(moved.port())).await;
    let kept = peers.computers();
    assert_eq!(kept.len(), 1);
    assert_eq!((kept[0].id.as_str(), kept[0].port), (id.as_str(), moved.port()));
    for _ in 0..900 {
        if host.state.viewer.has_feed(&device()) && pane.facts().connection == Some(Connection::Live) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the view did not come back: {:?}", pane.facts().connection);
}

/// A watching computer with an srv state of its own, paired both ways with `host` as the same person's and ticked for
/// Watch there when `ticked`: the state, and the offer `host` would send it for `port` under `counter`.
async fn watcher_of(host: &Host, own: &str, ticked: bool) -> (crate::server::AppState, impl Fn(u16, i64) -> ViewerOffer) {
    use crate::backend::storage::wan_identity::pairings::{Made, Pairing, Relation};
    let watcher = crate::server::tests::test_state();
    let _ = peer_id(&watcher);
    let watcher_id = crate::server::lan_gate::origin::own_install_id(&watcher).unwrap();
    let paired = |id: &str| Pairing { install_id: id.to_string(), public_key: String::new(), host_hint: "mine".into(), person_id: "loc:test".into(), person_name: "Test".into(), nickname: "mine".into(), relation: Relation::Own, made: Made::Hand, paired_at: 1, last_seen_at: 1, seal: String::new() };
    crate::server::lan_computers::identity(&host.state).unwrap().lan_pairing_put(&paired(&watcher_id)).unwrap();
    crate::server::lan_computers::identity(&watcher).unwrap().lan_pairing_put(&paired(own)).unwrap();
    if ticked {
        tick(host, &watcher_id, true, false).await;
    }
    let fingerprint = host.fingerprint.clone();
    let offer = move |port: u16, counter: i64| ViewerOffer {
        purpose: String::new(),
        to: watcher_id.clone(),
        hostname: "studio".to_string(),
        channel: String::new(),
        port,
        fingerprint: fingerprint.clone(),
        watch: true,
        drive: false,
        counter,
    };
    (watcher, offer)
}

/// A port nothing listens on now.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// Start taking `offer` as the watching computer does: it goes on by itself.
fn taking(watcher: &crate::server::AppState, peers: &'static Peers, own: &str, host: &Host, offer: ViewerOffer) -> tokio::task::JoinHandle<()> {
    let (watcher, own, address) = (watcher.clone(), own.to_string(), host.addr.ip());
    tokio::spawn(async move { take(&watcher, peers, &own, address, offer).await })
}

async fn finishes(task: tokio::task::JoinHandle<()>) {
    tokio::time::timeout(std::time::Duration::from_secs(20), task).await.expect("nothing left to try").unwrap();
}

/// Stands in for the LAN side of the host: it answers an ask with `says`, and `watcher` sees it as the install `own`.
async fn answering(watcher: &crate::server::AppState, own: &str, says: serde_json::Value) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let route = axum::routing::post(move || {
        let says = says.clone();
        async move { axum::Json(says) }
    });
    let router = axum::Router::new().route(ASK_PATH, route);
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let found = serde_json::from_value(serde_json::json!({
        "instance_id": "v0", "hostname": "studio", "version": "0.61.0", "address": "127.0.0.1", "port": port,
        "auth_key": "k", "agents": [], "first_seen": 0, "last_seen": 0, "other_ttl_secs": 4500, "install_id": own
    }))
    .unwrap();
    watcher.lan_discovery.seed_peers_for_test(vec![found]);
}

fn asking(watcher: &crate::server::AppState, peers: &'static Peers, own: &str) -> tokio::task::JoinHandle<Result<Outcome, String>> {
    let (watcher, own) = (watcher.clone(), own.to_string());
    tokio::spawn(async move { ask(&watcher, peers, &own).await })
}

#[tokio::test(flavor = "multi_thread")]
async fn after_forget_asking_brings_the_offer_and_the_pairing_back() {
    let (host, own, _mine) = host_with_my_computer();
    let (watcher, offer) = watcher_of(&host, &own, true).await;
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    finishes(taking(&watcher, peers, &own, &host, offer(host.addr.port(), 1))).await;
    let id = peers.computers()[0].id.clone();
    peers.forget(&id).unwrap();

    answering(&watcher, &own, serde_json::json!({ "watch": true })).await;
    let asked = asking(&watcher, peers, &own);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    // The host, asked, offers again.
    finishes(taking(&watcher, peers, &own, &host, offer(host.addr.port(), 2))).await;

    let back = peers.computers()[0].id.clone();
    assert_eq!(asked.await.unwrap(), Ok(Outcome::Connected(back.clone())));
    // Kept now, so asking again asks nobody.
    assert_eq!(ask(&watcher, peers, &own).await, Ok(Outcome::Connected(back)));
}

#[tokio::test(flavor = "multi_thread")]
async fn asking_says_whether_it_is_the_tick_the_block_or_the_connection_that_stands_in_the_way() {
    let (host, own, _mine) = host_with_my_computer();
    let (watcher, offer) = watcher_of(&host, &own, true).await;
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());

    answering(&watcher, &own, serde_json::json!({ "watch": false })).await;
    assert_eq!(ask(&watcher, peers, &own).await, Ok(Outcome::NotTicked));
    answering(&watcher, &own, serde_json::json!({ "watch": true, "blocked": true })).await;
    assert_eq!(ask(&watcher, peers, &own).await, Ok(Outcome::Blocked));

    answering(&watcher, &own, serde_json::json!({ "watch": true })).await;
    let port = free_port();
    let asked = asking(&watcher, peers, &own);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let task = taking(&watcher, peers, &own, &host, offer(port, 1));
    assert_eq!(asked.await.unwrap(), Ok(Outcome::Unreached(port)), "ticked, and no connection came of it");
    task.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn asking_a_computer_from_before_asking_says_it_is_too_old() {
    let (host, own, _mine) = host_with_my_computer();
    let (watcher, _offer) = watcher_of(&host, &own, true).await;
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    // A LAN side with no such route.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, axum::Router::new()).await.unwrap() });
    let found = serde_json::from_value(serde_json::json!({
        "instance_id": "v0", "hostname": "studio", "version": "0.60.0", "address": "127.0.0.1", "port": port,
        "auth_key": "k", "agents": [], "first_seen": 0, "last_seen": 0, "other_ttl_secs": 4500, "install_id": own
    }))
    .unwrap();
    watcher.lan_discovery.seed_peers_for_test(vec![found]);

    assert_eq!(ask(&watcher, peers, &own).await, Ok(Outcome::TooOld));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connect_that_fails_is_tried_again_until_the_listener_is_there() {
    let (host, own, _mine) = host_with_my_computer();
    let (watcher, offer) = watcher_of(&host, &own, true).await;
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let port = free_port();
    let task = taking(&watcher, peers, &own, &host, offer(port, 1));
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert!(peers.computers().is_empty() && !task.is_finished(), "still trying");
    let _listening = listen_on(&host, port);
    finishes(task).await;
    assert_eq!(peers.computers().len(), 1, "connected with no new offer");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_withdrawal_ends_the_tries_and_a_newer_offer_replaces_them() {
    let (host, own, _mine) = host_with_my_computer();
    let (watcher, offer) = watcher_of(&host, &own, true).await;
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());

    let port = free_port();
    let waiting = taking(&watcher, peers, &own, &host, offer(port, 1));
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    let withdrawal = ViewerOffer { watch: false, port: 0, fingerprint: String::new(), ..offer(0, 2) };
    take(&watcher, peers, &own, host.addr.ip(), withdrawal).await;
    let _listening = listen_on(&host, port);
    finishes(waiting).await;
    assert!(peers.computers().is_empty(), "no further try");

    let replaced = taking(&watcher, peers, &own, &host, offer(free_port(), 3));
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    finishes(taking(&watcher, peers, &own, &host, offer(host.addr.port(), 4))).await;
    finishes(replaced).await;
    let kept = peers.computers();
    assert_eq!((kept.len(), kept[0].port), (1, host.addr.port()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_that_says_not_ticked_is_not_tried_again() {
    let (host, own, _mine) = host_with_my_computer();
    let (watcher, offer) = watcher_of(&host, &own, false).await;
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    finishes(taking(&watcher, peers, &own, &host, offer(host.addr.port(), 1))).await;
    assert!(peers.computers().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_list_that_cannot_be_read_is_not_called_unticked() {
    use crate::backend::storage::wan_identity::WanIdentityStore;
    let host = start_host();
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("wan.db");
    host.state.mstore.set_wan_identity(std::sync::Arc::new(WanIdentityStore::open(&database).unwrap()));
    let mine = peer_id(&host.state);
    let own = crate::server::lan_gate::origin::own_install_id(&host.state).unwrap();
    let peers_dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(peers_dir.path());
    let (peer, _device) = connected(peers, &host, &own, &mine).await;

    rusqlite::Connection::open(&database).unwrap().execute("DROP TABLE lan_computer_grants", []).unwrap();
    assert!(!by_list::says_not_ticked(&peer, &SEED).await);
    let err = connect(peers, &host, &own, &SEED).await.unwrap_err();
    assert!(err.contains("503"), "{err}");
}

/// Have the network of `watcher` show the install `id` at `address`.
fn on_the_network(watcher: &crate::server::AppState, id: &str, address: &str) {
    let found = serde_json::from_value(serde_json::json!({
        "instance_id": "v0", "hostname": "studio", "version": "0.61.0", "address": address, "port": 1,
        "auth_key": "k", "agents": [], "first_seen": 0, "last_seen": 0, "other_ttl_secs": 4500, "install_id": id
    }))
    .unwrap();
    watcher.lan_discovery.seed_peers_for_test(vec![found]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_first_connect_uses_the_address_the_network_has_now() {
    let (host, own, _mine) = host_with_my_computer();
    let (watcher, offer) = watcher_of(&host, &own, true).await;
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    on_the_network(&watcher, &own, "127.0.0.1");
    // The offer came from an address the computer no longer has: nothing listens there.
    let gone: std::net::IpAddr = "::1".parse().unwrap();
    let taken = take(&watcher, peers, &own, gone, offer(host.addr.port(), 1));
    tokio::time::timeout(std::time::Duration::from_secs(20), taken).await.expect("connected where it is now");
    assert_eq!(peers.computers()[0].host, "127.0.0.1");
    assert!(host.state.mstore.viewer_device_list().unwrap()[0].last_seen_ms > 0, "the host has seen the pairing used");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_open_view_follows_the_watched_computer_to_a_new_address() {
    follows_to_the_new_address("two-srv-list-new-address", &["::1"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_open_view_follows_when_the_network_still_lists_the_old_address_too() {
    follows_to_the_new_address("two-srv-list-both-addresses", &["127.0.0.1", "::1"]).await;
}

/// A view is open; the watched computer is then at `::1` only, with the same port and certificate, while the network
/// shows `shown`.
async fn follows_to_the_new_address(agent_name: &str, shown: &[&str]) {
    use crate::backend::remote_panes::pane::{Connection, Panes};
    let (host, own, mine) = host_with_my_computer();
    let agent = host.seed_agent(agent_name);
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let (peer, device) = connected(peers, &host, &own, &mine).await;
    let network = std::sync::Arc::new(std::sync::Mutex::new(vec![host.addr.ip().to_string()]));
    let seen = network.clone();
    let panes = Panes::new(peers)
        .with_install_key(std::sync::Arc::new(|| Some(SEED)))
        .with_addresses(std::sync::Arc::new(move |_: &str| seen.lock().unwrap().clone()));
    let pane = panes.open(&peer.id, &agent.name).unwrap();
    until_connection(&pane, |c| *c == Connection::Live).await;

    // The same port and certificate, at another address.
    let _moved = listen_at(&host, "::1", host.addr.port());
    host.stop.cancel();
    *network.lock().unwrap() = shown.iter().map(|address| address.to_string()).collect();
    host.state.viewer.close_device_feeds(&device);
    for _ in 0..900 {
        if peers.computers()[0].host == "::1" && pane.facts().connection == Some(Connection::Live) && host.state.viewer.has_feed(&device) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the view did not follow: {:?} at {}", pane.facts().connection, peers.computers()[0].host);
}

/// What the watching computer's client gets for a send.
async fn sends(there: &There, agent: &Seeded, text: &str) -> Result<u16, (u16, String)> {
    match there.send(&agent.name, text, &uuid::Uuid::new_v4().to_string(), None).await {
        Ok((status, _)) => Ok(status.as_u16()),
        Err(Refusal::Refused { status, reason, .. }) => Err((status, reason)),
        Err(other) => panic!("{other:?}"),
    }
}

/// The status each thing a watching computer can ask for is answered with: who is there, the feed, older lines, a send.
async fn answers(there: &There, agent: &Seeded) -> [u16; 4] {
    fn status<T>(answer: Result<T, Refusal>) -> u16 {
        match answer.err() {
            None => 200,
            Some(Refusal::Refused { status, .. }) => status,
            Some(other) => panic!("{other:?}"),
        }
    }
    [
        status(there.hello().await),
        status(there.open_feed(&agent.name, None).await),
        status(there.history(&agent.name, "1:1", 10).await),
        status(there.send(&agent.name, "after the untick", &uuid::Uuid::new_v4().to_string(), None).await),
    ]
}

/// Every line the agent's process has been given since the last look.
fn given(stdin: &mut tokio::sync::mpsc::Receiver<String>) -> String {
    std::iter::from_fn(|| stdin.try_recv().ok()).collect::<Vec<_>>().join("\n")
}

#[tokio::test(flavor = "multi_thread")]
async fn drive_unticked_refuses_the_next_send_of_a_computer_already_connected() {
    let (host, own, mine) = host_with_my_computer();
    let agent = host.seed_agent("two-srv-list-untick-drive");
    let mut stdin = host.run(&agent);
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let (peer, device) = connected(peers, &host, &own, &mine).await;
    tick(&host, &mine, true, true).await;
    // One client from here on, as an open view has: the same token, told once that it may send.
    let there = There::connect(peers, &peer.id).await.unwrap();
    assert_eq!(there.hello().await.unwrap().send, "allowed");
    assert_eq!(sends(&there, &agent, "while ticked").await, Ok(202));
    assert!(given(&mut stdin).contains("while ticked"));

    tick(&host, &mine, true, false).await;
    assert_eq!(sends(&there, &agent, "after the untick").await, Err((403, "send_off".to_string())));
    // The list is asked at each send, so a device record that still says yes changes nothing.
    host.state.mstore.viewer_device_set_can_send(&device, true).unwrap();
    assert_eq!(sends(&there, &agent, "after the untick, again").await, Err((403, "send_off".to_string())));
    assert!(!given(&mut stdin).contains("after the untick"));
    // Watching goes on.
    assert!(watches(peers, &peer, &agent).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn watch_unticked_ends_the_open_view_and_refuses_every_later_request() {
    use crate::backend::remote_panes::pane::{Connection, Panes};
    let (host, own, mine) = host_with_my_computer();
    let agent = host.seed_agent("two-srv-list-untick-watch");
    let mut stdin = host.run(&agent);
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let (peer, device) = connected(peers, &host, &own, &mine).await;
    tick(&host, &mine, true, true).await;
    let there = There::connect(peers, &peer.id).await.unwrap();
    assert_eq!(sends(&there, &agent, "while ticked").await, Ok(202));
    let panes = Panes::new(peers).with_install_key(std::sync::Arc::new(|| Some(SEED)));
    let pane = panes.open(&peer.id, &agent.name).unwrap();
    until_connection(&pane, |c| *c == Connection::Live).await;

    tick(&host, &mine, false, false).await;
    assert_eq!(ended(&pane).await.0, "withdrawn");
    assert!(!host.state.viewer.has_feed(&device), "the open view's feed is closed");
    assert_eq!(answers(&there, &agent).await, [401; 4]);
    assert!(!given(&mut stdin).contains("after the untick"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_list_without_watch_refuses_every_request_while_the_device_record_still_stands() {
    let (host, own, mine) = host_with_my_computer();
    let agent = host.seed_agent("two-srv-list-gate");
    let mut stdin = host.run(&agent);
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let (peer, _device) = connected(peers, &host, &own, &mine).await;
    tick(&host, &mine, true, true).await;
    let there = There::connect(peers, &peer.id).await.unwrap();
    assert_eq!(sends(&there, &agent, "while ticked").await, Ok(202));

    // Only the list changes: nothing revokes the device, so what refuses is the list, asked at each request.
    crate::server::lan_computers::identity(&host.state).unwrap().lan_grant_set(&mine, false, false, 1).unwrap();
    assert_eq!(host.state.mstore.viewer_device_list().unwrap().len(), 1);
    assert_eq!(answers(&there, &agent).await, [403; 4]);
    assert!(!given(&mut stdin).contains("after the untick"));
}

/// Wait until the open pane knows `wanted` about sending: a few of the feed's looks, at most.
async fn until_send(pane: &crate::backend::remote_panes::pane::RemotePane, wanted: &str) {
    for _ in 0..100 {
        if pane.facts().send == wanted {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("still {:?}, not {wanted:?}", pane.facts().send);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_open_view_is_told_when_drive_is_ticked_and_when_it_is_unticked() {
    use crate::backend::remote_panes::pane::{Connection, Panes};
    let (host, own, mine) = host_with_my_computer();
    let agent = host.seed_agent("two-srv-list-told");
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let (peer, _device) = connected(peers, &host, &own, &mine).await;
    let panes = Panes::new(peers).with_install_key(std::sync::Arc::new(|| Some(SEED)));
    let pane = panes.open(&peer.id, &agent.name).unwrap();
    until_connection(&pane, |c| *c == Connection::Live).await;
    until_send(&pane, "off").await;

    // Ticked as the person's click does it, with no offer sent: the open feed itself says so.
    tick(&host, &mine, true, true).await;
    until_send(&pane, "allowed").await;
    tick(&host, &mine, true, false).await;
    until_send(&pane, "off").await;
    assert_eq!(pane.facts().connection, Some(Connection::Live), "the view stays");
}

#[tokio::test(flavor = "multi_thread")]
async fn after_watch_is_unticked_the_watching_computer_says_who_stopped_it_not_that_they_are_unpaired() {
    use crate::backend::remote_panes::pane::Panes;
    let (host, own, _mine) = host_with_my_computer();
    let agent = host.seed_agent("two-srv-list-stopped");
    let (watcher, offer) = watcher_of(&host, &own, true).await;
    let watcher_id = crate::server::lan_gate::origin::own_install_id(&watcher).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    take(&watcher, peers, &own, host.addr.ip(), offer(host.addr.port(), 1)).await;
    let id = peers.computers()[0].id.clone();
    let there = There::connect(peers, &id).await.unwrap();

    // Unticked on the watched computer, before the watching one has heard: the token is refused.
    tick(&host, &watcher_id, false, false).await;
    let refusal = there.send(&agent.name, "still there?", &uuid::Uuid::new_v4().to_string(), None).await.unwrap_err();
    // The name is the one that computer answers with as it connects.
    assert_eq!(there.send_refused(&refusal), "test-host no longer lets this computer watch it.");

    // And once it has: the entry is gone, and what is asked of it still says whose doing that was.
    let withdrawal = ViewerOffer { watch: false, port: 0, fingerprint: String::new(), ..offer(0, 2) };
    take(&watcher, peers, &own, host.addr.ip(), withdrawal).await;
    assert!(peers.computers().is_empty());
    let answer = There::connect(peers, &id).await.err().expect("nothing is kept to connect with");
    assert_eq!(answer, "test-host no longer lets this computer watch it.");
    let panes = Panes::new(peers);
    let (reason, message) = ended(&panes.open(&id, &agent.name).unwrap()).await;
    assert_eq!(reason, "withdrawn");
    assert_eq!(message, "Access ended by test-host: it no longer lets this computer watch it.");
}

#[tokio::test(flavor = "multi_thread")]
async fn once_drive_is_unticked_the_computer_is_no_longer_shown_as_driving() {
    use crate::server::app_api::viewer::watching_impl;
    let (host, own, mine) = host_with_my_computer();
    let agent = host.seed_agent("two-srv-list-shown");
    let _stdin = host.run(&agent);
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let (peer, _device) = connected(peers, &host, &own, &mine).await;
    tick(&host, &mine, true, true).await;
    let there = There::connect(peers, &peer.id).await.unwrap();
    let _feed = there.open_feed(&agent.name, None).await.unwrap();
    assert_eq!(sends(&there, &agent, "while ticked").await, Ok(202));
    let driving = || watching_impl(&host.state).unwrap().watching.iter().map(|w| w.last_sent_ms.is_some()).collect::<Vec<_>>();
    assert_eq!(driving(), [true]);

    tick(&host, &mine, true, false).await;
    assert_eq!(driving(), [false], "still watching, and not driving");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_view_waits_for_an_agent_of_a_computer_that_has_only_just_restarted() {
    use crate::backend::remote_panes::pane::{Connection, Panes};
    let (host, own, mine) = host_with_my_computer();
    let agent = host.seed_agent("two-srv-list-restarted");
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let (peer, device) = connected(peers, &host, &own, &mine).await;
    let panes = Panes::new(peers).with_install_key(std::sync::Arc::new(|| Some(SEED)));
    let pane = panes.open(&peer.id, &agent.name).unwrap();
    until_connection(&pane, |c| *c == Connection::Live).await;

    // As after a restart: the feed is gone, and the agent is not there again until its pane is.
    let _ = host.state.reactive_handler.unregister_block(&agent.block_id);
    host.state.viewer.close_device_feeds(&device);
    let waiting = until_connection(&pane, |c| {
        matches!(c, Connection::Ended { .. }) || matches!(c, Connection::OnHold { message } if message.contains("right now"))
    })
    .await;
    assert!(matches!(waiting, Connection::OnHold { .. }), "{waiting:?}");

    host.state.reactive_handler.register_agent(&agent.name, &agent.block_id, None).unwrap();
    until_connection(&pane, |c| *c == Connection::Live).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_send_refused_for_an_agent_that_is_gone_leaves_the_view_waiting_without_drive() {
    use crate::backend::remote_panes::pane::{Connection, Panes, GONE_GRACE};
    use crate::backend::rpc_types::RemotePaneSendReq;
    use crate::server::http_viewer::AgentProbe;
    let (host, own, mine) = host_with_my_computer();
    let agent = host.seed_agent("two-srv-list-gone-send");
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let (peer, device) = connected(peers, &host, &own, &mine).await;
    crate::server::app_api::viewer::can_send_impl(&host.state, &device, true).unwrap();
    // A computer's feed ends for an agent that stays gone.
    assert_eq!(AgentProbe::of(&host.state, &agent.name).for_device(&host.state, &device).gone_after, Some(GONE_GRACE));
    let panes = Panes::new(peers).with_install_key(std::sync::Arc::new(|| Some(SEED)));
    let pane = panes.open(&peer.id, &agent.name).unwrap();
    until_connection(&pane, |c| *c == Connection::Live).await;

    let _ = host.state.reactive_handler.unregister_block(&agent.block_id);
    let req = RemotePaneSendReq { computer: peer.id.clone(), agent: agent.name.clone(), message: "hello".into(), message_id: uuid::Uuid::new_v4().to_string() };
    let refused = crate::server::app_api::remote_panes::send(&panes, &req).await.unwrap_err();
    assert!(refused.contains("has no such agent any more"), "{refused}");
    let held = until_connection(&pane, |c| matches!(c, Connection::OnHold { .. } | Connection::Ended { .. })).await;
    assert!(matches!(held, Connection::OnHold { ref message } if message.contains("right now")), "{held:?}");

    host.state.reactive_handler.register_agent(&agent.name, &agent.block_id, None).unwrap();
    until_connection(&pane, |c| *c == Connection::Live).await;
}

/// Which row is which does not go by when each was made: the list's own row unticks the computer though it reads as the
/// older of the two.
#[tokio::test(flavor = "multi_thread")]
async fn the_lists_own_row_unticks_the_computer_whatever_its_age_reads() {
    let (host, own, mine) = host_with_my_computer();
    host.allow_computers(true);
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let linked = pair_by_link(peers, &link_to(&host), "laptop").await.unwrap();
    tick(&host, &mine, true, true).await;
    connect(peers, &host, &own, &SEED).await.unwrap();
    let store = &host.state.mstore;
    let row = store.viewer_device_list().unwrap().into_iter().find(|d| d.device_id != linked.device_id).unwrap();
    store.viewer_device_delete(&row.device_id).unwrap();
    store.viewer_device_insert_kind(&row.device_id, "hash", &row.device_name, &row.device_key, 1, row.kind).unwrap();

    let (_, told) = crate::server::app_api::viewer::remove_impl(&host.state, &row.device_id).unwrap();

    assert_eq!(told.as_deref(), Some(mine.as_str()));
    assert!(!crate::server::lan_computers::identity(&host.state).unwrap().lan_grant_get(&mine).unwrap().watch);
}

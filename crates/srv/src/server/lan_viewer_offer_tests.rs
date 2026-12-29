// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! When a ticked computer is told, against a stand-in that keeps what it is sent, and which offers this one refuses.

use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::Request;
use tower::ServiceExt;

use super::*;
use crate::backend::storage::viewer_devices::DeviceKind;
use crate::backend::storage::wan_identity::pairings::{Made, Pairing, Relation};
use crate::server::lan_gate::classify::{self, Dir};
use crate::server::lan_gate::test_support::peer_id;
use crate::server::routes::build_routers_with;
use crate::server::tests::two_srv::{start_host, Host};

/// The offers the other computer was sent, and the status it answers them with.
#[derive(Clone)]
struct Other {
    got: Arc<Mutex<Vec<ViewerOffer>>>,
    answers: Arc<Mutex<StatusCode>>,
    port: u16,
}

impl Other {
    /// Start it, and announce it on `host`'s network as the install `id`.
    async fn on(host: &Host, id: &str, answers: StatusCode) -> Other {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let other = Other { got: Default::default(), answers: Arc::new(Mutex::new(answers)), port };
        let (got, answers) = (other.got.clone(), other.answers.clone());
        let router = axum::Router::new().route(
            PATH,
            axum::routing::post(move |body: Bytes| {
                let (got, answers) = (got.clone(), answers.clone());
                async move {
                    got.lock().unwrap().push(serde_json::from_slice(&body).unwrap());
                    let status = *answers.lock().unwrap();
                    status
                }
            }),
        );
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        other.announce(host, id, "0.61.0");
        // An offer names this computer's viewer port, so there has to be one.
        host.state.viewer.advertised_port_handle().store(host.addr.port(), std::sync::atomic::Ordering::Relaxed);
        other
    }

    /// Announce it on `host`'s network as running AgentMux `version`.
    fn announce(&self, host: &Host, id: &str, version: &str) {
        let found = serde_json::from_value(json!({
            "instance_id": "v0", "hostname": "study-pc", "version": version, "address": "127.0.0.1", "port": self.port,
            "auth_key": "k", "agents": [], "first_seen": 0, "last_seen": 0, "other_ttl_secs": 4500, "install_id": id
        }))
        .unwrap();
        host.state.lan_discovery.seed_peers_for_test(vec![found]);
    }

    fn answer_with(&self, status: StatusCode) {
        *self.answers.lock().unwrap() = status;
    }

    fn offers(&self) -> Vec<(bool, bool)> {
        self.got.lock().unwrap().iter().map(|o| (o.watch, o.drive)).collect()
    }
}

fn block(host: &Host, on: bool) {
    let mut settings = host.state.config_watcher.get_settings();
    settings.extra.insert(lan_computers::SETTING_BLOCK_COMPUTERS.to_string(), json!(on));
    host.state.config_watcher.update_settings(settings);
}

/// Tick or untick, each change at its own time, as the window's are.
pub(super) fn tick(host: &Host, id: &str, watch: bool) {
    static AT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(1);
    let at = AT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    lan_computers::identity(&host.state).unwrap().lan_grant_set(id, watch, false, at).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_blocked_computer_is_sent_nothing_and_is_offered_to_once_unblocked() {
    let host = start_host();
    let mine = peer_id(&host.state);
    let other = Other::on(&host, &mine, StatusCode::ACCEPTED).await;
    tick(&host, &mine, true);
    block(&host, true);
    let mut memory = Memory::default();
    look(&host.state, &mut memory, 100).await;
    assert!(matches!(send(&host.state, &mine).await, Err(NotSent::Waiting(_))));
    assert!(other.offers().is_empty(), "no withdrawal over a block");

    block(&host, false);
    look(&host.state, &mut memory, 115).await;
    assert_eq!(other.offers(), [(true, false)]);
    look(&host.state, &mut memory, 130).await;
    assert_eq!(other.offers().len(), 1, "once is enough");

    tick(&host, &mine, false);
    assert!(matches!(send(&host.state, &mine).await, Ok(false)));
    assert_eq!(other.offers().last(), Some(&(false, false)), "an untick is told");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_computer_is_sent_nothing_while_the_directory_cannot_be_asked() {
    let host = start_host();
    let _ = peer_id(&host.state);
    let id = "offer-directory-unreachable";
    let other = Other::on(&host, id, StatusCode::ACCEPTED).await;
    tick(&host, id, true);
    classify::directory_says_for_test(id, Dir::Unknown);
    let mut memory = Memory::default();
    look(&host.state, &mut memory, 100).await;
    assert!(other.offers().is_empty(), "no withdrawal on no answer");

    classify::directory_says_for_test(id, Dir::Live);
    look(&host.state, &mut memory, 115).await;
    assert_eq!(other.offers(), [(true, false)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agentmux_too_old_for_offers_is_named_and_asked_less_and_less_often() {
    let host = start_host();
    let mine = peer_id(&host.state);
    let other = Other::on(&host, &mine, StatusCode::NOT_FOUND).await;
    tick(&host, &mine, true);
    let mut memory = Memory::default();
    let mut now = 0;
    // An hour of looks, one every fifteen seconds.
    for _ in 0..240 {
        look(&host.state, &mut memory, now).await;
        now += EVERY.as_secs() as i64;
    }
    let asked = other.offers().len();
    assert!((5..=9).contains(&asked), "{asked}");
    assert_eq!(host.state.viewer.offer_trouble.lock().get(&mine), Some(&"too_old"));

    // It is updated, and announces its new version: the wait it had earned is dropped.
    other.answer_with(StatusCode::ACCEPTED);
    other.announce(&host, &mine, "0.62.0");
    look(&host.state, &mut memory, now).await;
    assert_eq!(other.offers().len(), asked + 1);
    assert_eq!(host.state.viewer.offer_trouble.lock().get(&mine), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tick_after_an_untick_is_offered_again_though_its_first_send_failed() {
    let host = start_host();
    let mine = peer_id(&host.state);
    let other = Other::on(&host, &mine, StatusCode::ACCEPTED).await;
    let mut memory = Memory::default();
    tick(&host, &mine, true);
    look(&host.state, &mut memory, 100).await;

    // Unticked and ticked again between two looks; the withdrawal arrives, the send after the second tick does not.
    tick(&host, &mine, false);
    assert!(matches!(send(&host.state, &mine).await, Ok(false)));
    tick(&host, &mine, true);
    other.answer_with(StatusCode::INTERNAL_SERVER_ERROR);
    assert!(send(&host.state, &mine).await.is_err());

    other.answer_with(StatusCode::ACCEPTED);
    look(&host.state, &mut memory, 115).await;
    assert_eq!(other.offers().last(), Some(&(true, false)));
    assert_eq!(other.offers().len(), 4, "{:?}", other.offers());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_is_not_one_of_mine_now_is_sent_nothing() {
    let host = start_host();
    let _ = peer_id(&host.state);
    let id = "offer-not-listed";
    let other = Other::on(&host, id, StatusCode::ACCEPTED).await;
    tick(&host, id, true);
    classify::directory_says_for_test(id, Dir::NotLive);
    assert!(matches!(send(&host.state, id).await, Err(NotSent::Waiting("that computer is not one of yours now"))));
    assert!(other.offers().is_empty());
    assert_eq!(host.state.viewer.offer_trouble.lock().get(id), None, "not a computer that could not be reached");
    assert!(lan_computers::identity(&host.state).unwrap().lan_grant_get(id).unwrap().watch, "and its list is kept");
}

async fn why_not(host: &Host, id: &str) -> Option<String> {
    let rows = crate::server::app_api::lan_computers::list_impl(&host.state).await.unwrap().computers;
    rows.into_iter().find(|c| c.install_id == id).expect("it has a row").why_not
}

#[tokio::test(flavor = "multi_thread")]
async fn a_ticked_computers_row_says_what_stands_in_the_way() {
    let host = start_host();
    let mine = peer_id(&host.state);
    tick(&host, &mine, true);
    assert_eq!(why_not(&host, &mine).await.as_deref(), Some("not_listening"));
    let other = Other::on(&host, &mine, StatusCode::INTERNAL_SERVER_ERROR).await;
    assert_eq!(why_not(&host, &mine).await, None);
    assert!(send(&host.state, &mine).await.is_err());
    assert_eq!(why_not(&host, &mine).await.as_deref(), Some("unreached"));
    other.answer_with(StatusCode::NOT_FOUND);
    assert!(send(&host.state, &mine).await.is_err());
    assert_eq!(why_not(&host, &mine).await.as_deref(), Some("too_old"));
    host.state.lan_discovery.seed_peers_for_test(vec![]);
    assert_eq!(why_not(&host, &mine).await.as_deref(), Some("away"));
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_a_computer_from_the_device_list_tells_it() {
    let host = start_host();
    let mine = peer_id(&host.state);
    let other = Other::on(&host, &mine, StatusCode::ACCEPTED).await;
    tick(&host, &mine, true);
    let device = "removed-computers-device";
    lan_computers::identity(&host.state).unwrap().lan_grant_device_add(device, &mine).unwrap();
    host.state.mstore.viewer_device_insert_kind(device, device, "laptop", "", 1, DeviceKind::Computer).unwrap();
    crate::server::app_api::viewer::remove_and_tell(&host.state, device).unwrap();
    for _ in 0..100 {
        if !other.offers().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(other.offers(), [(false, false)]);
}

/// Looks every [`EVERY`] for ten minutes from `now`.
async fn ten_minutes(host: &Host, memory: &mut Memory, now: &mut i64) {
    for _ in 0..40 {
        look(&host.state, memory, *now).await;
        *now += EVERY.as_secs() as i64;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_offer_that_led_to_no_connection_is_made_again_until_it_has() {
    let host = start_host();
    let mine = peer_id(&host.state);
    // It answers 202 and does no more, as one that restarts before it connects.
    let other = Other::on(&host, &mine, StatusCode::ACCEPTED).await;
    tick(&host, &mine, true);
    let (mut memory, mut now) = (Memory::default(), 0);
    ten_minutes(&host, &mut memory, &mut now).await;
    let asked = other.offers().len();
    assert!((4..=7).contains(&asked), "less and less often: {asked}");

    let device = "connected-computers-device";
    lan_computers::identity(&host.state).unwrap().lan_grant_device_add(device, &mine).unwrap();
    host.state.mstore.viewer_device_insert_kind(device, device, "laptop", "", agentmux_common::time::now_ms(), DeviceKind::Computer).unwrap();
    ten_minutes(&host, &mut memory, &mut now).await;
    assert!(other.offers().len() > asked, "a pairing it never used is no connection");

    host.state.mstore.viewer_device_touch(device, agentmux_common::time::now_ms()).unwrap();
    let asked = other.offers().len();
    ten_minutes(&host, &mut memory, &mut now).await;
    assert_eq!(other.offers().len(), asked);
}

/// A computer that posts to the LAN router, with an install key no other test uses: its pairing as `relation`, if any.
fn poster(host: &Host, tag: u8, relation: Option<Relation>) -> ([u8; 32], String) {
    let seed = [tag; 32];
    let public = ed25519_dalek::SigningKey::from_bytes(&seed).verifying_key().to_bytes();
    let id = agentmux_common::jekt_sign::wan_instance_id(&public);
    if let Some(relation) = relation {
        let now = agentmux_common::time::now_secs();
        let pairing = Pairing { install_id: id.clone(), public_key: String::new(), host_hint: "study-pc".into(), person_id: "loc:test".into(), person_name: "Test".into(), nickname: "test".into(), relation, made: Made::Hand, paired_at: now, last_seen_at: now, seal: String::new() };
        lan_computers::identity(&host.state).unwrap().lan_pairing_put(&pairing).unwrap();
    }
    (seed, id)
}

/// Post `offer` to the LAN router with the LAN key, under `seed`'s install envelope when one is given.
async fn post(app: &axum::Router, host: &Host, seed: Option<&[u8; 32]>, offer: &ViewerOffer) -> StatusCode {
    let body = serde_json::to_vec(offer).unwrap();
    let mut request = Request::builder()
        .method("POST")
        .uri(PATH)
        .header(agentmux_common::AUTH_KEY_HEADER, host.state.lan_key.clone())
        .header("content-type", "application/json")
        .extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 40_000))));
    if let Some(seed) = seed {
        let me = crate::server::lan_gate::origin::own_install_id(&host.state).unwrap();
        for (name, value) in crate::backend::lan::envelope::sign(seed, "POST", PATH, &body, &me, agentmux_common::time::now_secs()) {
            request = request.header(name, value);
        }
    }
    app.clone().oneshot(request.body(Body::from(body)).unwrap()).await.unwrap().status()
}

/// Post `ask` to the LAN router as [`post`] posts an offer: the status and, when it answered one, what it said.
async fn post_ask(app: &axum::Router, host: &Host, seed: Option<&[u8; 32]>, ask: &ViewerAsk) -> (StatusCode, Option<Asked>) {
    let body = serde_json::to_vec(ask).unwrap();
    let mut request = Request::builder()
        .method("POST")
        .uri(ASK_PATH)
        .header(agentmux_common::AUTH_KEY_HEADER, host.state.lan_key.clone())
        .header("content-type", "application/json")
        .extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 40_000))));
    if let Some(seed) = seed {
        let me = crate::server::lan_gate::origin::own_install_id(&host.state).unwrap();
        for (name, value) in crate::backend::lan::envelope::sign(seed, "POST", ASK_PATH, &body, &me, agentmux_common::time::now_secs()) {
            request = request.header(name, value);
        }
    }
    let response = app.clone().oneshot(request.body(Body::from(body)).unwrap()).await.unwrap();
    let status = response.status();
    let said = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
    (status, serde_json::from_slice(&said).ok())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_asks_is_told_what_the_list_says_and_is_offered_to_no_more_often_than_that() {
    let host = start_host();
    let _ = peer_id(&host.state);
    let app = build_routers_with(host.state.clone(), None).lan;
    let (mine, mine_id) = poster(&host, 0xB4, Some(Relation::Own));
    let (theirs, _) = poster(&host, 0xB5, Some(Relation::Other));
    let other = Other::on(&host, &mine_id, StatusCode::ACCEPTED).await;
    let ask = ViewerAsk { purpose: ASK_PURPOSE.to_string(), to: crate::server::lan_gate::origin::own_install_id(&host.state).unwrap() };
    let told = || async {
        let (status, said) = post_ask(&app, &host, Some(&mine), &ask).await;
        assert_eq!(status, StatusCode::OK);
        let said = said.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        (said.watch, said.blocked, other.offers().len())
    };

    assert_eq!(post_ask(&app, &host, None, &ask).await.0, StatusCode::FORBIDDEN, "no envelope");
    assert_eq!(post_ask(&app, &host, Some(&theirs), &ask).await.0, StatusCode::FORBIDDEN, "another person's computer");
    let other_purpose = ViewerAsk { purpose: PURPOSE.to_string(), to: ask.to.clone() };
    assert_eq!(post_ask(&app, &host, Some(&mine), &other_purpose).await.0, StatusCode::BAD_REQUEST);
    let for_another = ViewerAsk { purpose: ASK_PURPOSE.to_string(), to: mine_id.clone() };
    assert_eq!(post_ask(&app, &host, Some(&mine), &for_another).await.0, StatusCode::BAD_REQUEST);

    assert_eq!(told().await, (false, false, 0), "not ticked: told so, and sent nothing");
    tick(&host, &mine_id, true);
    assert_eq!(told().await, (true, false, 1));
    assert_eq!(told().await, (true, false, 1), "asked again at once: no second offer");
    tokio::time::sleep(ASK_EVERY).await;
    assert_eq!(told().await, (true, false, 2));
    tokio::time::sleep(ASK_EVERY).await;
    block(&host, true);
    assert_eq!(told().await, (true, true, 2), "blocked: said, and sent nothing");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_offer_is_refused_unless_a_computer_of_mine_signed_it_for_this_one() {
    let host = start_host();
    let _ = peer_id(&host.state);
    let app = build_routers_with(host.state.clone(), None).lan;
    // Where every offer below says to connect: a connect shows as a connection here.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let offer = ViewerOffer {
        purpose: PURPOSE.to_string(),
        to: crate::server::lan_gate::origin::own_install_id(&host.state).unwrap(),
        hostname: "study-pc".into(),
        channel: "c".into(),
        port: listener.local_addr().unwrap().port(),
        fingerprint: "00".repeat(32),
        watch: true,
        drive: false,
        counter: 1,
    };

    let (mine, mine_id) = poster(&host, 0xB1, Some(Relation::Own));
    let (theirs, _) = poster(&host, 0xB2, Some(Relation::Other));
    let (removed, removed_id) = poster(&host, 0xB3, Some(Relation::Own));
    lan_computers::identity(&host.state).unwrap().lan_pairing_end(&removed_id, agentmux_common::time::now_secs(), "me").unwrap();
    classify::directory_says_for_test(&removed_id, Dir::NotLive);

    assert_eq!(post(&app, &host, None, &offer).await, StatusCode::FORBIDDEN, "no envelope");
    assert_eq!(post(&app, &host, Some(&theirs), &offer).await, StatusCode::FORBIDDEN, "another person's computer");
    assert_eq!(post(&app, &host, Some(&removed), &offer).await, StatusCode::FORBIDDEN, "a computer of mine whose pairing was removed");
    let for_another = ViewerOffer { to: mine_id.clone(), ..offer.clone() };
    assert_eq!(post(&app, &host, Some(&mine), &for_another).await, StatusCode::BAD_REQUEST, "made for another install");
    let other_purpose = ViewerOffer { purpose: "viewer-offer:2".into(), ..offer.clone() };
    assert_eq!(post(&app, &host, Some(&mine), &other_purpose).await, StatusCode::BAD_REQUEST, "another purpose");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(listener.accept().err().map(|e| e.kind()), Some(std::io::ErrorKind::WouldBlock), "none of them starts a connect");

    // The same offer from my own computer is taken, which also shows the listener would have seen a connect; and once only.
    assert_eq!(post(&app, &host, Some(&mine), &offer).await, StatusCode::ACCEPTED);
    let mut connected = false;
    for _ in 0..200 {
        if listener.accept().is_ok() {
            connected = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(connected, "the accepted offer is connected to");
    assert_eq!(post(&app, &host, Some(&mine), &offer).await, StatusCode::CONFLICT, "the same counter again");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_has_quit_reads_as_not_there_while_it_is_still_announced() {
    let host = start_host();
    let mine = peer_id(&host.state);
    tick(&host, &mine, true);
    let _other = Other::on(&host, &mine, StatusCode::ACCEPTED).await;
    let announced = |polled_ago: u64| {
        let mut entries = host.state.lan_discovery.get_all_instances();
        let now = agentmux_common::time::now_secs_u64();
        entries.iter_mut().for_each(|e| e.last_polled_ok = now - polled_ago);
        host.state.lan_discovery.seed_peers_for_test(entries);
    };
    announced(30);
    assert_eq!(why_not(&host, &mine).await, None, "it answered a moment ago");
    announced(600);
    assert_eq!(why_not(&host, &mine).await.as_deref(), Some("away"));

    // The people list says the same, once it was not seen for the away time either.
    let wan = lan_computers::identity(&host.state).unwrap();
    let mut pairing = wan.lan_pairings_list().unwrap().into_iter().find(|p| p.install_id == mine).unwrap();
    pairing.last_seen_at = 1;
    wan.lan_pairing_put(&pairing).unwrap();
    let listed = || crate::server::lan_pairing::lists::people_now(&host.state)[0]["installs"][0]["state"].clone();
    assert_eq!(listed(), "away");
    announced(30);
    assert_eq!(listed(), "online");
}

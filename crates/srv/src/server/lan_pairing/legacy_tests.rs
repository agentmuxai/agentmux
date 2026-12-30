// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The first-start panel's actions (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` section 10): Mine, Someone else's and Unpair for a machine pinned
//! before pairing existed.

use std::sync::Arc;

use axum::http::StatusCode;

use super::person::{act, Action};
use crate::backend::lan::gate::PeerState;
use crate::backend::storage::viewer_devices::DeviceKind;
use crate::backend::storage::wan_identity::pairings::{Made, Pairing, Relation};
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::server::lan_gate::classify::classify;
use crate::server::tests::test_state;
use crate::server::AppState;

fn machine() -> (AppState, tempfile::TempDir, Arc<WanIdentityStore>) {
    let state = test_state();
    let dir = tempfile::tempdir().unwrap();
    let wan = Arc::new(WanIdentityStore::open(&dir.path().join("wan.db")).unwrap());
    wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).unwrap();
    state.mstore.set_wan_identity(wan.clone());
    (state, dir, wan)
}

fn install(n: u8) -> String {
    let key = ed25519_dalek::SigningKey::from_bytes(&[n; 32]).verifying_key().to_bytes();
    agentmux_common::jekt_sign::wan_instance_id(&key)
}

fn do_it(action: &str, install_id: &str) -> Action {
    Action { action: action.into(), install_id: install_id.into(), ..Default::default() }
}

async fn body_of(resp: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    body.get("data").cloned().unwrap_or(body)
}

/// A machine with one peer pinned (agent `clare`) before the gate first ran.
async fn with_a_legacy_peer(n: u8) -> (AppState, tempfile::TempDir, Arc<WanIdentityStore>, String) {
    let (state, dir, wan) = machine();
    let id = install(n);
    wan.agent_instance_pin_get_or_set("clare", "stable", &id, "stockroom", super::now()).unwrap();
    // The gate's first run takes the snapshot of what is pinned.
    assert_eq!(classify(&state, &id).await.state, PeerState::Legacy);
    (state, dir, wan, id)
}

#[tokio::test]
async fn the_list_names_a_peer_pinned_before_pairing_with_its_host_agents_and_the_day_its_grace_ends() {
    let _turn = super::tests::TURN.lock().await;
    let (state, _d, _wan, id) = with_a_legacy_peer(41).await;
    let listed = body_of(act(&state, do_it("list", "")).await).await;
    let row = &listed["legacy"][0];
    assert_eq!((row["install_id"].as_str(), row["host"].as_str(), row["state"].as_str()), (Some(id.as_str()), Some("stockroom"), Some("legacy")), "{listed}");
    assert_eq!(row["agents"][0], "clare");
    assert!(row["ends_at"].as_i64().unwrap() > super::now(), "the grace is still running");
}

#[tokio::test]
async fn mine_makes_it_a_paired_own_machine_confirmed_by_hand_and_leaves_the_list() {
    let _turn = super::tests::TURN.lock().await;
    let (state, _d, wan, id) = with_a_legacy_peer(42).await;
    assert_eq!(act(&state, do_it("legacy_mine", &id)).await.status(), StatusCode::OK);
    let p = wan.lan_pairing_get(&id).unwrap().unwrap();
    assert_eq!((p.relation, p.made), (Relation::Own, Made::Hand));
    assert_eq!(classify(&state, &id).await.state, PeerState::PairedOwn);
    let listed = body_of(act(&state, do_it("list", "")).await).await;
    assert!(listed["legacy"].as_array().unwrap().is_empty(), "{listed}");
    assert_eq!(listed["pairings"][0]["made"], "hand");
}

#[tokio::test]
async fn someone_elses_makes_it_a_paired_person_machine_and_adds_the_person() {
    let _turn = super::tests::TURN.lock().await;
    let (state, _d, wan, id) = with_a_legacy_peer(43).await;
    assert_eq!(act(&state, do_it("legacy_other", &id)).await.status(), StatusCode::OK);
    let p = wan.lan_pairing_get(&id).unwrap().unwrap();
    assert_eq!((p.relation, p.made), (Relation::Other, Made::Hand));
    assert_ne!(p.person_id, super::me(&state).await.unwrap().person_id, "it is not the person of this machine");
    assert_eq!(classify(&state, &id).await.state, PeerState::PairedPerson);
}

#[tokio::test]
async fn forgetting_a_pinned_computer_ends_its_list() {
    let _turn = super::tests::TURN.lock().await;
    let (state, _d, wan, id) = with_a_legacy_peer(49).await;
    wan.lan_grant_set(&id, true, false, 1).unwrap();
    // The device it watches with: ending the pairing record drops the list by itself, only ending the list revokes this.
    wan.lan_grant_device_add("forgotten-device", &id).unwrap();
    state.mstore.viewer_device_insert_kind("forgotten-device", "forgotten-device", "laptop", "", 1, DeviceKind::Computer).unwrap();
    assert_eq!(act(&state, do_it("legacy_unpair", &id)).await.status(), StatusCode::OK);
    assert!(!wan.lan_grant_get(&id).unwrap().watch);
    assert!(state.mstore.viewer_device_list().unwrap().is_empty());
}

#[tokio::test]
async fn unpair_makes_it_unpaired_keeps_its_pins_and_cannot_then_be_confirmed() {
    let _turn = super::tests::TURN.lock().await;
    let (state, _d, wan, id) = with_a_legacy_peer(44).await;
    assert_eq!(act(&state, do_it("legacy_unpair", &id)).await.status(), StatusCode::OK);
    assert_eq!(classify(&state, &id).await.state, PeerState::Unpaired);
    assert!(wan.agent_instance_pins_list().unwrap().iter().any(|p| p.instance_id == id), "nothing is deleted");
    assert_eq!(act(&state, do_it("legacy_mine", &id)).await.status(), StatusCode::CONFLICT);
    let listed = body_of(act(&state, do_it("list", "")).await).await;
    assert!(listed["legacy"].as_array().unwrap().is_empty(), "{listed}");
}

#[tokio::test]
async fn a_machine_that_was_never_pinned_cannot_be_confirmed_or_forgotten() {
    let _turn = super::tests::TURN.lock().await;
    let (state, _d, wan) = machine();
    let stranger = install(45);
    assert_eq!(act(&state, do_it("legacy_mine", &stranger)).await.status(), StatusCode::CONFLICT);
    assert_eq!(act(&state, do_it("legacy_other", &stranger)).await.status(), StatusCode::CONFLICT);
    assert_eq!(act(&state, do_it("legacy_unpair", &stranger)).await.status(), StatusCode::NOT_FOUND);
    assert!(wan.lan_pairing_get(&stranger).unwrap().is_none());
}

#[tokio::test]
async fn the_list_carries_who_tried_to_reach_this_machine_and_how_often() {
    let _turn = super::tests::TURN.lock().await;
    let (state, _d, _wan) = machine();
    let who = install(46);
    crate::server::lan_gate::refusals::note(&who, "not paired");
    crate::server::lan_gate::refusals::note(&who, "not paired");
    let listed = body_of(act(&state, do_it("list", "")).await).await;
    let row = listed["refusals"].as_array().unwrap().iter().find(|r| r["install_id"] == who.as_str()).cloned().unwrap_or_default();
    assert_eq!(row["count"], 2, "{listed}");
}

/// An unpair stands, so a confirm by hand is refused after it. Were the revoked entry gone, the confirm would go back to the id the computer was
/// kept under only when that id may still be kept.
#[tokio::test]
async fn a_confirm_by_hand_goes_back_only_to_an_id_that_may_be_kept() {
    let _turn = super::tests::TURN.lock().await;
    for (n, mine_since) in [(47, false), (48, true)] {
        let (state, _d, wan, id) = with_a_legacy_peer(n).await;
        let theirs = Pairing {
            install_id: id.clone(),
            public_key: String::new(),
            host_hint: "stockroom".into(),
            person_id: "loc:pat".into(),
            person_name: "Pat".into(),
            nickname: String::new(),
            relation: Relation::Other,
            made: Made::Code,
            paired_at: 1,
            last_seen_at: 1,
            seal: String::new(),
        };
        wan.lan_pairing_put(&theirs).unwrap();
        wan.lan_pairing_end(&id, super::now(), "me").unwrap();
        assert_eq!(act(&state, do_it("legacy_other", &id)).await.status(), StatusCode::CONFLICT);
        if mine_since {
            wan.lan_person_set("loc:pat", "Me").unwrap();
            wan.lan_person_set("loc:22222222222222222222222222222222", "Me").unwrap();
        }
        wan.conn_for_test().execute("DELETE FROM lan_pairing_revoked", []).unwrap();
        assert_eq!(act(&state, do_it("legacy_other", &id)).await.status(), StatusCode::OK);
        let kept = wan.lan_pairing_get(&id).unwrap().unwrap().person_id;
        assert_eq!(kept == "loc:pat", !mine_since, "{kept}");
    }
}

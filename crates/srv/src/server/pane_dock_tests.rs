// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// An agent's dock and float of a pane it opened (docs/specs/SPEC_AGENT_PANE_PLACEMENT_FLOATING_2026_11_22.md §2.2).

use super::*;
use crate::backend::obj::{FlexDirection, LayoutNode, LayoutNodeData};
use crate::backend::rpc_types::Placed;
use crate::server::pane_openers;
use crate::server::tests::{dispatch_apply, test_state};
use agentmux_common::api_types::PanePlaceRequest;
use agentmux_common::ipc::{Command, Event};
use agentmux_common::place_args::PlaceArgs;
use std::sync::{Arc, Mutex};

fn request(op: &str, target: &str, own: Option<&str>) -> PanePlaceRequest {
    PanePlaceRequest {
        op: op.to_string(),
        target_id: target.to_string(),
        place: PlaceArgs::default(),
        split: None,
        block_id: own.map(str::to_string),
    }
}

fn an_agent() -> String {
    format!("uid-{}", uuid::Uuid::new_v4())
}

async fn said(resp: Response) -> (StatusCode, serde_json::Value) {
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

/// A workspace with a window and one tab holding two panes (the agent's own and another), as `(tab, workspace, own, other)`.
async fn a_tab_with_two_panes(state: &AppState, view: &str) -> (String, String, String, String) {
    let ws = dispatch_apply(state, Command::CreateWorkspace { name: "w".into() }).await;
    let ws_id = ws
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    dispatch_apply(state, Command::CreateWindow { window_id: format!("win-{ws_id}"), workspace_id: ws_id.clone() }).await;
    let tab = dispatch_apply(state, Command::CreateTab { workspace_id: ws_id.clone(), name: "t".into() }).await;
    let tab_id = tab
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let mut blocks = Vec::new();
    for v in ["term", view] {
        let b = dispatch_apply(state, Command::CreateBlock { tab_id: tab_id.clone(), meta: json!({ "view": v }) }).await;
        let id = b
            .iter()
            .find_map(|e| match e {
                Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
                _ => None,
            })
            .unwrap();
        // Only the agent's own pane is a leaf of the tab's tree; the other is docked in the tab and shown by the redock.
        if blocks.is_empty() {
            crate::server::service::setup_torn_off_block_layout(state, &tab_id, &id).await.ok();
        }
        blocks.push(id);
    }
    (tab_id, ws_id, blocks[0].clone(), blocks[1].clone())
}

/// Whether each layout action that put `block` into `tab` took the layout's focus.
fn took_focus(state: &AppState, tab: &str, block: &str) -> Vec<bool> {
    let tab = state.mstore.must_get::<crate::backend::obj::Tab>(tab).unwrap();
    let layout = state.mstore.must_get::<crate::backend::obj::LayoutState>(&tab.layoutstate).unwrap();
    let queued = layout.pendingbackendactions.unwrap_or_default();
    queued.iter().filter(|a| a.blockid == block && a.actiontype != "delete").map(|a| a.focused).collect()
}

/// Every `openfloatingpane` the broker publishes; the window answers with `answer`.
fn watch(state: &AppState, answer: Placed) -> Arc<Mutex<Vec<serde_json::Value>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let rec = seen.clone();
    state.broker.add_observer(Arc::new(move |ev: &crate::backend::mps::MuxEvent| {
        if ev.event != "openfloatingpane" {
            return;
        }
        let data = ev.data.clone().unwrap_or_default();
        if let Some(id) = data["place"]["request_id"].as_str() {
            assert!(floater_place::answered(id, Ok(answer.clone())), "the call was waiting");
        }
        rec.lock().unwrap().push(data);
    }));
    seen
}

fn rect() -> Placed {
    Placed { x: 500.0, y: 100.0, width: 1040.0, height: 760.0, spot: Some("right".into()), clamped: false, display_scale: 1.0 }
}

#[test]
fn a_side_of_the_callers_pane_is_a_redock_direction() {
    assert_eq!(
        ["up", "right", "down", "left"].map(split_code),
        [Some(0), Some(1), Some(2), Some(3)],
        "the codes layout_helpers::queue_target_layout_split reads"
    );
    assert_eq!(split_code("middle"), None);
}

#[tokio::test]
async fn dock_is_refused_on_a_pane_the_caller_did_not_open_or_that_is_not_floating() {
    let state = test_state();
    let (owner, other) = (an_agent(), an_agent());
    pane_openers::record("pd-float", &owner, true);
    pane_openers::record("pd-docked", &owner, false);

    let (status, body) = said(dock(&state, &other, &request("dock", "pd-float", Some("own"))).await).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], json!(super::super::pane_place::NOT_YOURS));
    let (status, body) = said(dock(&state, &owner, &request("dock", "pd-docked", Some("own"))).await).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["error"].as_str().unwrap().contains("already docked"), "{body}");
    for b in ["pd-float", "pd-docked"] {
        pane_openers::forget(b);
    }
}

#[tokio::test]
async fn dock_takes_a_side_or_nothing_and_needs_the_callers_own_pane() {
    let state = test_state();
    let agent = an_agent();
    pane_openers::record("pd-arg", &agent, true);

    let mut sized = request("dock", "pd-arg", Some("own"));
    sized.place.width = Some(json!(700));
    let (status, body) = said(dock(&state, &agent, &sized).await).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("dock takes no size or place"), "{body}");

    let mut bad = request("dock", "pd-arg", Some("own"));
    bad.split = Some("middle".into());
    let (status, body) = said(dock(&state, &agent, &bad).await).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("not one of right, left, down, up"), "{body}");

    let (status, body) = said(dock(&state, &agent, &request("dock", "pd-arg", None)).await).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().starts_with("MISSING_ARG"), "{body}");
    pane_openers::forget("pd-arg");
}

#[tokio::test]
async fn float_is_refused_on_a_pane_the_caller_did_not_open_or_that_already_floats_and_checks_its_values() {
    let state = test_state();
    let (owner, other) = (an_agent(), an_agent());
    pane_openers::record("pf-docked", &owner, false);
    pane_openers::record("pf-float", &owner, true);

    let (status, body) = said(float(&state, &other, &request("float", "pf-docked", None)).await).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], json!(super::super::pane_place::NOT_YOURS));
    let (status, body) = said(float(&state, &owner, &request("float", "pf-float", None)).await).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["error"].as_str().unwrap().starts_with("NOT_DOCKED"), "{body}");
    let mut bad = request("float", "pf-docked", None);
    bad.place.spot = Some("middle".into());
    let (status, body) = said(float(&state, &owner, &bad).await).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("is not one of"), "{body}");
    let (status, _) = said(float(&state, &owner, &request("float", "pf-docked", None)).await).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a pane that is in no tab is gone");
    for b in ["pf-docked", "pf-float"] {
        pane_openers::forget(b);
    }
}

#[tokio::test]
async fn a_docked_pane_floats_into_a_window_of_its_own_and_docks_back_beside_the_callers_pane() {
    let state = test_state();
    let (tab, ws, own, pane) = a_tab_with_two_panes(&state, "sysinfo").await;
    let agent = an_agent();
    pane_openers::record(&pane, &agent, false);
    let seen = watch(&state, rect());
    let mut asked = request("float", &pane, Some(&own));
    asked.place.width = Some(json!(900));
    asked.place.spot = Some("left".into());

    let (status, body) = said(float(&state, &agent, &asked).await).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["placed"]["width"], json!(1040.0), "the window's own answer comes back");
    assert!(pane_openers::is_floating(&pane), "the pane is a floater now");
    let events = seen.lock().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["block_id"], json!(pane));
    assert_eq!((events[0]["place"]["width"].clone(), events[0]["place"]["spot"].clone()), (json!(900), json!("left")));
    assert_eq!(events[0]["place"]["activate"], json!(false), "never takes the foreground");
    drop(events);
    let (new_tab, new_ws) = home_of(&state, &pane).await.expect("the block is in a tab");
    assert_ne!(new_tab, tab, "the pane left the caller's tab for one of its own");
    assert_ne!(new_ws, ws);

    let (status, body) = said(dock(&state, &agent, &request("dock", &pane, Some(&own))).await).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["docked"], json!(true));
    assert!(!pane_openers::is_floating(&pane), "docked again");
    assert!(pane_openers::opened_by(&pane, &agent), "the record keeps who opened it");
    assert_eq!(home_of(&state, &pane).await.unwrap().0, tab, "back in the caller's tab");
    let took = took_focus(&state, &tab, &pane);
    assert!(!took.is_empty() && !took.contains(&true), "an agent's dock leaves the person's focus alone: {took:?}");

    // Beside the caller's pane, on a side it names.
    let (status, body) = said(float(&state, &agent, &asked).await).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut beside = request("dock", &pane, Some(&own));
    beside.split = Some("right".into());
    let (status, body) = said(dock(&state, &agent, &beside).await).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let took = took_focus(&state, &tab, &pane);
    assert!(!took.contains(&true), "nor beside a pane: {took:?}");
    pane_openers::forget(&pane);
}

#[tokio::test]
async fn a_pane_with_no_window_to_open_it_from_stays_where_it_is() {
    let state = test_state();
    let (tab, ws, own, pane) = a_tab_with_two_panes(&state, "sysinfo").await;
    dispatch_apply(&state, Command::CloseWindowInternal { window_id: format!("win-{ws}") }).await;
    let agent = an_agent();
    pane_openers::record(&pane, &agent, false);

    let (status, body) = said(float(&state, &agent, &request("float", &pane, Some(&own))).await).await;

    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("NO_WINDOW"), "{body}");
    assert_eq!(home_of(&state, &pane).await.unwrap().0, tab, "nothing moved");
    assert!(!pane_openers::is_floating(&pane));
    pane_openers::forget(&pane);
}

#[tokio::test]
async fn a_floating_browser_with_no_size_is_the_browsers_default() {
    let state = test_state();
    let (_, _, own, pane) = a_tab_with_two_panes(&state, "browser").await;
    let agent = an_agent();
    pane_openers::record(&pane, &agent, false);
    let seen = watch(&state, rect());

    let (status, body) = said(float(&state, &agent, &request("float", &pane, Some(&own))).await).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    let place = seen.lock().unwrap()[0]["place"].clone();
    assert_eq!((place["width"].clone(), place["height"].clone(), place["spot"].clone()), (json!(1040.0), json!(760.0), json!("right")));
    assert_eq!(place["max_share"], json!(0.9));
    pane_openers::forget(&pane);
}

#[tokio::test]
async fn an_agent_with_four_floaters_open_cannot_float_a_fifth() {
    let state = test_state();
    let (_, _, own, docked) = a_tab_with_two_panes(&state, "sysinfo").await;
    let agent = an_agent();
    pane_openers::record(&docked, &agent, false);
    let mut open = Vec::new();
    for _ in 0..floater_place::MAX_FLOATERS {
        let (_, _, _, floater) = a_tab_with_two_panes(&state, "sysinfo").await;
        pane_openers::record(&floater, &agent, true);
        open.push(floater);
    }

    let (status, body) = said(float(&state, &agent, &request("float", &docked, Some(&own))).await).await;

    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert!(body["error"].as_str().unwrap().starts_with("FLOATER_LIMIT"), "{body}");
    assert!(!pane_openers::is_floating(&docked), "nothing moved");
    for b in open.iter().chain([&docked]) {
        pane_openers::forget(b);
    }
}

#[tokio::test]
async fn a_stop_docks_the_floaters_its_agent_opened_and_no_one_elses() {
    let state = test_state();
    let (tab, _, own, pane) = a_tab_with_two_panes(&state, "sysinfo").await;
    let (_, _, _, others_pane) = a_tab_with_two_panes(&state, "sysinfo").await;
    let (agent, other) = (an_agent(), an_agent());
    pane_openers::record(&pane, &agent, false);
    pane_openers::record(&others_pane, &other, false);
    watch(&state, rect());
    for (who, p) in [(&agent, &pane), (&other, &others_pane)] {
        let (status, body) = said(float(&state, who, &request("float", p, Some(&own))).await).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    assert_eq!(dock_all(&state, &agent, &own).await, 1);

    assert!(!pane_openers::is_floating(&pane), "the stopped agent's floater is docked");
    assert_eq!(home_of(&state, &pane).await.unwrap().0, tab, "into the tab its agent is in");
    let took = took_focus(&state, &tab, &pane);
    assert!(!took.is_empty() && !took.contains(&true), "a Stop's docking leaves the person's focus alone: {took:?}");
    assert!(pane_openers::is_floating(&others_pane), "another agent's floater stays where it is");
    assert_eq!(dock_all(&state, &agent, &own).await, 0, "nothing left to dock");
    assert_eq!(dock_all(&state, &agent, "no-such-pane").await, 0, "no home tab, nothing moves");
    for b in [&pane, &others_pane] {
        pane_openers::forget(b);
    }
}

#[tokio::test]
async fn a_handoff_floats_a_docked_browser_only_when_asked_and_says_when_it_could_not() {
    let state = test_state();
    let (tab, _, _, pane) = a_tab_with_two_panes(&state, "browser").await;
    let (_, _, _, others) = a_tab_with_two_panes(&state, "browser").await;
    let (agent, other) = (an_agent(), an_agent());
    pane_openers::record(&pane, &agent, false);
    pane_openers::record(&others, &other, false);
    let seen = watch(&state, rect());

    assert_eq!(float_for_handoff(&state, None, Some(&agent), &pane, false).await, None, "not asked: nothing moves");
    assert_eq!(float_for_handoff(&state, Some(false), Some(&agent), &pane, false).await, None);
    assert!(seen.lock().unwrap().is_empty() && !pane_openers::is_floating(&pane));

    let refused = float_for_handoff(&state, Some(true), Some(&agent), &others, false).await.unwrap();
    assert_eq!(refused["floated"], json!(false));
    assert!(refused["why"].as_str().unwrap().starts_with("NOT_YOURS"), "{refused}");
    let anonymous = float_for_handoff(&state, Some(true), None, &pane, false).await.unwrap();
    assert_eq!(anonymous["floated"], json!(false));

    assert_eq!(float_for_handoff(&state, Some(true), Some(&agent), &pane, false).await, Some(json!({ "floated": true })));
    assert!(pane_openers::is_floating(&pane));
    assert_ne!(home_of(&state, &pane).await.unwrap().0, tab, "it has a window of its own");
    let place = seen.lock().unwrap()[0]["place"].clone();
    assert_eq!((place["width"].clone(), place["height"].clone(), place["spot"].clone()), (json!(1040.0), json!(760.0), json!("right")));
    assert_eq!(place["activate"], json!(false), "it never takes the foreground");

    assert_eq!(float_for_handoff(&state, Some(true), Some(&agent), &pane, false).await, Some(json!({ "floated": true })), "already floating is as asked");
    assert_eq!(seen.lock().unwrap().len(), 1, "and nothing is asked of the window again");
    for b in [&pane, &others] {
        pane_openers::forget(b);
    }
}

#[tokio::test]
async fn a_handoff_at_the_cap_leaves_the_browser_docked_and_says_why() {
    let state = test_state();
    let (_, _, _, docked) = a_tab_with_two_panes(&state, "browser").await;
    let agent = an_agent();
    pane_openers::record(&docked, &agent, false);
    let mut open = Vec::new();
    for _ in 0..floater_place::MAX_FLOATERS {
        let (_, _, _, floater) = a_tab_with_two_panes(&state, "sysinfo").await;
        pane_openers::record(&floater, &agent, true);
        open.push(floater);
    }

    let answer = float_for_handoff(&state, Some(true), Some(&agent), &docked, false).await.unwrap();

    assert_eq!(answer["floated"], json!(false));
    assert!(answer["why"].as_str().unwrap().starts_with("FLOATER_LIMIT"), "{answer}");
    assert!(!pane_openers::is_floating(&docked), "the banner shows in the pane where it is");
    for b in open.iter().chain([&docked]) {
        pane_openers::forget(b);
    }
}

#[tokio::test]
async fn a_handoff_leaves_a_popup_or_a_pane_already_waiting_on_the_person_where_it_is() {
    let state = test_state();
    let (_, _, _, pane) = a_tab_with_two_panes(&state, "browser").await;
    let agent = an_agent();
    pane_openers::record(&pane, &agent, false);
    let seen = watch(&state, rect());

    let popup = float_for_handoff(&state, Some(true), Some(&agent), &pane, true).await.unwrap();
    assert_eq!(popup["floated"], json!(false));
    assert!(popup["why"].as_str().unwrap().contains("popup"), "{popup}");

    let _held = super::browser_attention::raise(&state, &pane, &agent, super::browser_attention::Kind::Handoff, json!({ "reason": "sign in" })).unwrap();
    let waiting = float_for_handoff(&state, Some(true), Some(&agent), &pane, false).await.unwrap();
    assert_eq!(waiting["floated"], json!(false));
    assert!(waiting["why"].as_str().unwrap().contains("already waiting"), "{waiting}");

    assert!(!pane_openers::is_floating(&pane) && seen.lock().unwrap().is_empty(), "nothing moved, no window was asked for");
    pane_openers::forget(&pane);
}

#[tokio::test]
async fn a_float_is_announced_through_the_callers_window_and_a_dock_answers_where_the_pane_landed() {
    let state = test_state();
    // The caller's pane in one window, a pane it opened docked in another.
    let (_, ws, own, _) = a_tab_with_two_panes(&state, "term").await;
    let (other_tab, _, neighbour, pane) = a_tab_with_two_panes(&state, "sysinfo").await;
    // Here the pane it opened is a leaf beside the other one, so that tearing it off keeps where it was.
    let leaf = |block: &str| LayoutNode {
        id: uuid::Uuid::new_v4().to_string(),
        size: 1.0,
        data: Some(LayoutNodeData { block_id: block.to_string(), ..Default::default() }),
        ..Default::default()
    };
    let tree = LayoutNode {
        id: uuid::Uuid::new_v4().to_string(),
        flex_direction: FlexDirection::Row,
        size: 1.0,
        children: vec![leaf(&neighbour), leaf(&pane)],
        ..Default::default()
    };
    crate::server::service::reducer_helpers::seed_layout_via_reducer(&state, &other_tab, tree, String::new(), String::new()).await.unwrap();
    let agent = an_agent();
    pane_openers::record(&pane, &agent, false);
    let told = Arc::new(Mutex::new(Vec::<Vec<String>>::new()));
    let rec = told.clone();
    state.broker.add_observer(Arc::new(move |ev: &crate::backend::mps::MuxEvent| {
        if ev.event != "openfloatingpane" {
            return;
        }
        if let Some(id) = ev.data.as_ref().and_then(|d| d["place"]["request_id"].as_str()) {
            floater_place::answered(id, Ok(rect()));
        }
        rec.lock().unwrap().push(ev.scopes.clone());
    }));

    let (status, body) = said(float(&state, &agent, &request("float", &pane, Some(&own))).await).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(told.lock().unwrap().as_slice(), [vec![format!("win-{ws}")]], "the caller's window opens it");

    // Docked with no side named, it goes back where it was torn from, which is not the caller's tab.
    let (status, body) = said(dock(&state, &agent, &request("dock", &pane, Some(&own))).await).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(home_of(&state, &pane).await.unwrap().0, other_tab);
    assert_eq!(body["tab_id"], json!(other_tab), "{body}");
    pane_openers::forget(&pane);
}

/// Whether `tab`'s layout has a place for `block`: without one, no screen shows it.
async fn has_a_place(state: &AppState, tab: &str, block: &str) -> bool {
    let s = state.srv_state.lock().await;
    s.tabs[tab].rootnode.as_ref().is_some_and(|root| crate::backend::layout::find_leaf_containing_block(root, block).is_some())
}

/// A floating pane of `agent`'s, floated out of the tab of `own`: its tab and workspace.
async fn floated(state: &AppState, agent: &str, own: &str, pane: &str) -> (String, String) {
    let (status, body) = said(float(state, agent, &request("float", pane, Some(own))).await).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    home_of(state, pane).await.unwrap()
}

/// The floating window closes itself as soon as its tab is empty, which can be before the move has taken the pane out of
/// that tab's layout: the pane still lands in the agent's tab, with a place there.
#[tokio::test]
async fn a_dock_keeps_the_pane_on_screen_when_the_floating_window_closes_mid_move() {
    let state = test_state();
    let (tab, _, own, pane) = a_tab_with_two_panes(&state, "sysinfo").await;
    let agent = an_agent();
    pane_openers::record(&pane, &agent, false);
    watch(&state, rect());
    let (floater_tab, _) = floated(&state, &agent, &own, &pane).await;

    let ask = request("dock", &pane, Some(&own));
    let docked = crate::server::service::SOURCE_WINDOW_CLOSES.scope((), dock(&state, &agent, &ask)).await;

    let (status, body) = said(docked).await;
    assert!(!state.srv_state.lock().await.tabs.contains_key(&floater_tab), "the window did close mid-move");
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(home_of(&state, &pane).await.unwrap().0, tab);
    assert!(has_a_place(&state, &tab, &pane).await, "on screen");
    pane_openers::forget(&pane);
}

#[tokio::test]
async fn a_stops_docking_keeps_the_pane_on_screen_when_the_floating_window_closes_mid_move() {
    let state = test_state();
    let (tab, _, own, pane) = a_tab_with_two_panes(&state, "sysinfo").await;
    let agent = an_agent();
    pane_openers::record(&pane, &agent, false);
    watch(&state, rect());
    let (floater_tab, _) = floated(&state, &agent, &own, &pane).await;

    let docked = crate::server::service::SOURCE_WINDOW_CLOSES.scope((), dock_all(&state, &agent, &own)).await;

    assert!(!state.srv_state.lock().await.tabs.contains_key(&floater_tab), "the window did close mid-move");
    assert_eq!(docked, 1);
    assert_eq!(home_of(&state, &pane).await.unwrap().0, tab);
    assert!(has_a_place(&state, &tab, &pane).await, "on screen");
    pane_openers::forget(&pane);
}

/// The undo of a failed placement has no tab to go back to either: the pane keeps a place where it was moved.
#[tokio::test]
async fn a_failed_placement_after_the_floating_window_closed_still_leaves_the_pane_on_screen() {
    let state = test_state();
    let (tab, ws, own, pane) = a_tab_with_two_panes(&state, "sysinfo").await;
    let agent = an_agent();
    pane_openers::record(&pane, &agent, false);
    watch(&state, rect());
    let (floater_tab, floater_ws) = floated(&state, &agent, &own, &pane).await;

    // As a tab of a pane the target does not have: the placement fails.
    let args = vec![json!(pane), json!(floater_tab), json!(floater_ws), json!(tab), json!(ws), json!("no-such-pane"), json!(null), json!(true)];
    let call = service_call("RedockFloatingPane", args);
    let ret = crate::server::service::SOURCE_WINDOW_CLOSES.scope((), crate::server::service::handle_redock_floating_pane(&state, &call)).await;

    assert!(ret.error.is_some_and(|e| e.starts_with("redock layout action failed")));
    assert_eq!(home_of(&state, &pane).await.unwrap().0, tab);
    assert!(has_a_place(&state, &tab, &pane).await, "on screen");
    pane_openers::forget(&pane);
}

/// What the window `win-{ws}` records of its Editor panes holding unsaved text.
fn says_unsaved(state: &AppState, ws: &str, panes: &[&str]) {
    let mut row = state.mstore.get::<crate::backend::obj::Window>(&format!("win-{ws}")).unwrap().expect("the window's row");
    row.meta.insert("window:unsavedpanes".to_string(), json!(panes));
    state.mstore.update(&mut row).unwrap();
}

#[tokio::test]
async fn an_agent_does_not_move_an_editor_that_holds_unsaved_text() {
    let state = test_state();
    let (tab, ws, own, pane) = a_tab_with_two_panes(&state, "editor").await;
    let agent = an_agent();
    pane_openers::record(&pane, &agent, false);
    let float_it = || request("float", &pane, Some(&own));
    let refused_with = |body: &serde_json::Value, code: &str| assert!(body["error"].as_str().unwrap().starts_with(code), "{body}");

    // The window has not said what it holds, then says this pane holds unsaved text: it stays where it is.
    let (status, body) = said(float(&state, &agent, &float_it()).await).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    refused_with(&body, "UNSAVED_UNKNOWN:");
    says_unsaved(&state, &ws, &[pane.as_str()]);
    let (status, body) = said(float(&state, &agent, &float_it()).await).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    refused_with(&body, "UNSAVED:");
    assert_eq!(home_of(&state, &pane).await.unwrap().0, tab, "nothing moved");

    // Another pane's unsaved text is not this one's: it floats.
    says_unsaved(&state, &ws, &[own.as_str()]);
    watch(&state, rect());
    let (status, body) = said(float(&state, &agent, &float_it()).await).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Floating, in a window of its own: neither a dock nor the agent's stop brings it back while it holds text.
    let (floated_tab, floated_ws) = home_of(&state, &pane).await.unwrap();
    dispatch_apply(&state, Command::CreateWindow { window_id: format!("win-{floated_ws}"), workspace_id: floated_ws.clone() }).await;
    says_unsaved(&state, &floated_ws, &[pane.as_str()]);
    let (status, body) = said(dock(&state, &agent, &request("dock", &pane, Some(&own))).await).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    refused_with(&body, "UNSAVED:");
    assert_eq!(dock_all(&state, &agent, &own).await, 0);
    assert_eq!(home_of(&state, &pane).await.unwrap().0, floated_tab, "still floating");

    // Saved: it docks.
    says_unsaved(&state, &floated_ws, &[]);
    let (status, body) = said(dock(&state, &agent, &request("dock", &pane, Some(&own))).await).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    pane_openers::forget(&pane);
}

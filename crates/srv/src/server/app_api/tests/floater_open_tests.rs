// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// An agent's floating open (docs/specs/SPEC_AGENT_PANE_PLACEMENT_FLOATING_2026_11_22.md §2.1, §2.4): what the
// event carries, the answer the open waits for, the record of who opened the pane, and the cap.

use super::*;
use crate::backend::rpc_types::{CommandPaneOpenData, Placed};
use crate::server::tests::{dispatch_apply, test_state};
use agentmux_common::ipc::{Command, Event};
use serde_json::json;
use std::sync::{Arc, Mutex};

/// A workspace with one tab and a window on it; the tab's id.
async fn tab_in_a_window(state: &AppState) -> String {
    let ws = dispatch_apply(state, Command::CreateWorkspace { name: "w".into() }).await;
    let ws_id = ws
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    dispatch_apply(state, Command::CreateWindow { window_id: format!("win-{ws_id}"), workspace_id: ws_id.clone() }).await;
    let tab = dispatch_apply(state, Command::CreateTab { workspace_id: ws_id, name: "t".into() }).await;
    tab.iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap()
}

fn an_agent() -> String {
    format!("uid-{}", uuid::Uuid::new_v4())
}

fn floating(tab: &str, opener: Option<&str>) -> CommandPaneOpenData {
    CommandPaneOpenData {
        view: "sysinfo".into(),
        tab_id: Some(tab.into()),
        floating: Some(true),
        opener: opener.map(str::to_string),
        ..Default::default()
    }
}

/// Every `openfloatingpane` the broker publishes, as its JSON; `answer` makes the window reply with the rect.
fn watch_floaters(state: &AppState, answer: Option<Placed>) -> Arc<Mutex<Vec<serde_json::Value>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let rec = seen.clone();
    state.broker.add_observer(Arc::new(move |ev: &crate::backend::mps::MuxEvent| {
        if ev.event != "openfloatingpane" {
            return;
        }
        let data = ev.data.clone().unwrap_or_default();
        if let (Some(placed), Some(id)) = (&answer, data["place"]["request_id"].as_str()) {
            assert!(crate::server::app_api::floater_place::answered(id, Ok(placed.clone())), "the open was waiting");
        }
        rec.lock().unwrap().push(data);
    }));
    seen
}

fn rect() -> Placed {
    Placed { x: 100.0, y: 50.0, width: 700.0, height: 500.0, spot: Some("right".into()), clamped: false, display_scale: 1.5 }
}

#[tokio::test]
async fn a_floating_open_the_window_refuses_says_so_and_leaves_nothing() {
    let state = test_state();
    let tab = tab_in_a_window(&state).await;
    state.broker.add_observer(Arc::new(|ev: &crate::backend::mps::MuxEvent| {
        let data = ev.data.clone().unwrap_or_default();
        if let Some(id) = data["place"]["request_id"].as_str().filter(|_| ev.event == "openfloatingpane") {
            crate::server::app_api::floater_place::answered(id, Err("a pane is closing".to_string()));
        }
    }));
    let agent = an_agent();
    let (blocks, workspaces) = {
        let s = state.srv_state.lock().await;
        (s.blocks.len(), s.workspaces.len())
    };

    let err = open_pane(&state, floating(&tab, Some(&agent))).await.expect_err("the window refused");

    assert!(err.contains("a pane is closing"), "{err}");
    let s = state.srv_state.lock().await;
    assert_eq!((s.blocks.len(), s.workspaces.len()), (blocks, workspaces));
    assert!(crate::server::pane_openers::floaters_of(&agent).is_empty());
}

#[tokio::test]
async fn an_agents_floating_open_carries_what_it_asked_for_and_answers_where_it_went() {
    let state = test_state();
    let tab = tab_in_a_window(&state).await;
    let seen = watch_floaters(&state, Some(rect()));
    let agent = an_agent();
    let cmd = CommandPaneOpenData { width: Some(json!(700)), spot: Some("right".into()), ..floating(&tab, Some(&agent)) };

    let res = open_pane(&state, cmd).await.expect("a floating open");

    assert_eq!(res.placed, Some(rect()), "the answer is where the window put it");
    assert!(!res.queued);
    let events = seen.lock().unwrap();
    assert_eq!(events.len(), 1);
    let place = &events[0]["place"];
    assert_eq!((place["width"].clone(), place["spot"].clone(), place["activate"].clone()), (json!(700), json!("right"), json!(false)));
    assert_eq!(place["cascade"], json!(0), "the first floater has nothing to step from");
    assert!(crate::server::pane_openers::opened_by(&res.block_id, &agent), "the pane is the agent's to place");
    assert_eq!(crate::server::pane_openers::floaters_of(&agent), vec![res.block_id.clone()]);
}

#[tokio::test]
async fn the_persons_own_floating_open_is_as_it_was() {
    let state = test_state();
    let tab = tab_in_a_window(&state).await;
    let seen = watch_floaters(&state, None);

    let res = open_pane(&state, floating(&tab, None)).await.expect("a floating open");

    assert_eq!(res.placed, None, "nothing waits for an answer");
    assert!(!res.queued);
    assert!(seen.lock().unwrap()[0].get("place").is_none(), "no placement rides on the person's open");
    assert_eq!(crate::server::pane_openers::opener_of(&res.block_id), None, "nobody is recorded as having opened it");
}

#[tokio::test]
async fn floating_opens_still_being_made_count_toward_the_cap() {
    let state = test_state();
    let tab = tab_in_a_window(&state).await;
    let seen = watch_floaters(&state, Some(rect()));
    let agent = an_agent();
    let mut held = Vec::new();
    for n in 0..3 {
        let (ahead, slot) = crate::server::app_api::floater_place::reserve(&state, &agent).await.expect("under the cap");
        assert_eq!(ahead, n);
        held.push(slot);
    }

    open_pane(&state, floating(&tab, Some(&agent))).await.expect("the fourth");
    assert_eq!(seen.lock().unwrap()[0]["place"]["cascade"], json!(3), "stepped past the ones still being made");
    let refused = open_pane(&state, floating(&tab, Some(&agent))).await.unwrap_err();
    assert!(refused.starts_with("FLOATER_LIMIT"), "{refused}");

    drop(held);
    open_pane(&state, floating(&tab, Some(&agent))).await.expect("their places are free again");
}

#[tokio::test]
async fn the_fifth_floating_pane_is_refused_with_the_four_that_are_open() {
    let state = test_state();
    let tab = tab_in_a_window(&state).await;
    let seen = watch_floaters(&state, Some(rect()));
    let agent = an_agent();
    let mut open = Vec::new();
    for n in 0..4 {
        let res = open_pane(&state, floating(&tab, Some(&agent))).await.expect("under the cap");
        open.push(res.block_id);
        assert_eq!(seen.lock().unwrap()[n]["place"]["cascade"], json!(n), "each steps the next one over");
    }
    let blocks_before = state.srv_state.lock().await.blocks.len();

    let refused = open_pane(&state, floating(&tab, Some(&agent))).await.unwrap_err();

    assert!(refused.starts_with("FLOATER_LIMIT") && refused.contains("dock or close one first"), "{refused}");
    for b in &open {
        assert!(refused.contains(b.as_str()), "the refusal names {b}");
    }
    assert_eq!(state.srv_state.lock().await.blocks.len(), blocks_before, "nothing was made for the refused open");

    // Another agent has its own four, and a docked pane does not count.
    let other = an_agent();
    assert!(open_pane(&state, floating(&tab, Some(&other))).await.is_ok());
}

#[tokio::test]
async fn a_background_session_opens_beside_four_floating_panes() {
    let state = test_state();
    let tab = tab_in_a_window(&state).await;
    watch_floaters(&state, Some(rect()));
    let agent = an_agent();
    for _ in 0..4 {
        open_pane(&state, floating(&tab, Some(&agent))).await.expect("under the cap");
    }

    let session = open_pane(&state, CommandPaneOpenData { background: true, ..floating(&tab, Some(&agent)) }).await.expect("no screen shows it");

    assert!(crate::server::pane_openers::is_background(&session.block_id));
    crate::server::pane_openers::forget(&session.block_id);
}

#[tokio::test]
async fn background_sessions_opened_at_once_stay_under_the_cap() {
    use crate::server::app_api::floater_place::{reserve_background, MAX_BACKGROUND_PER_AGENT};
    let state = test_state();
    let tab = tab_in_a_window(&state).await;
    watch_floaters(&state, Some(rect()));
    let agent = an_agent();
    let open = || open_pane(&state, CommandPaneOpenData { background: true, ..floating(&tab, Some(&agent)) });

    let results = tokio::join!(open(), open(), open());

    let results = [results.0, results.1, results.2];
    let made: Vec<_> = results.iter().filter_map(|r| r.as_ref().ok()).map(|r| r.block_id.clone()).collect();
    assert_eq!(made.len(), MAX_BACKGROUND_PER_AGENT, "{results:?}");
    assert!(results.iter().filter_map(|r| r.as_ref().err()).all(|e| e.starts_with("BACKGROUND_LIMIT")), "{results:?}");

    // One closed: its place is free, a place taken counts, and one given up is free again.
    crate::server::pane_openers::forget(&made[0]);
    let slot = reserve_background(&state, &agent).await.expect("one held");
    assert!(reserve_background(&state, &agent).await.is_err(), "one held and one being made");
    drop(slot);
    assert!(reserve_background(&state, &agent).await.is_ok());
    crate::server::pane_openers::forget(&made[1]);
}

#[tokio::test]
async fn a_window_that_does_not_answer_leaves_the_open_queued() {
    let state = test_state();
    let tab = tab_in_a_window(&state).await;
    let seen = watch_floaters(&state, None);
    let agent = an_agent();

    let res = open_pane(&state, floating(&tab, Some(&agent))).await.expect("a floating open");

    assert!(res.queued, "no answer in time: the pane is made and the window takes its place when it opens");
    assert_eq!(res.placed, None);
    let id = seen.lock().unwrap()[0]["place"]["request_id"].as_str().unwrap().to_string();
    assert!(!crate::server::app_api::floater_place::answered(&id, Err("late".into())), "the wait was dropped");
}

#[tokio::test]
async fn a_floating_open_moves_the_new_block_into_a_workspace_and_tab_of_its_own() {
    let state = test_state();
    let tab = tab_in_a_window(&state).await;
    let source_ws = state.srv_state.lock().await.tabs[&tab].workspace_id.clone();
    watch_floaters(&state, None);

    let res = open_pane(&state, floating(&tab, None)).await.expect("a floating open");

    assert_eq!((res.view.as_str(), res.created), ("sysinfo", true));
    assert_ne!(res.tab_id, tab, "the pane is not in the tab it was opened from");
    let srv = state.srv_state.lock().await;
    assert_eq!(srv.blocks[&res.block_id].tab_id, res.tab_id);
    assert_ne!(srv.tabs[&res.tab_id].workspace_id, source_ws, "the floater has a workspace of its own");
    let root = srv.tabs[&res.tab_id].rootnode.as_ref().expect("the floater's tab has a layout");
    assert!(crate::backend::layout::find_leaf_containing_block(root, &res.block_id).is_some(), "and the block is its pane");
    drop(srv);
    let source = state.mstore.must_get::<crate::backend::obj::Tab>(&tab).unwrap();
    assert!(!source.blockids.contains(&res.block_id), "the source tab no longer holds it");
    let floater = state.mstore.must_get::<crate::backend::obj::Tab>(&res.tab_id).unwrap();
    assert!(floater.blockids.contains(&res.block_id));
}

#[tokio::test]
async fn a_floating_open_on_a_tab_the_reducer_does_not_know_is_refused_and_makes_nothing() {
    let state = test_state();
    let blocks_before = state.srv_state.lock().await.blocks.len();

    let refused = open_pane(&state, floating("no-such-tab", None)).await.unwrap_err();

    assert!(refused.contains("no-such-tab"), "{refused}");
    assert_eq!(state.srv_state.lock().await.blocks.len(), blocks_before);
}

#[tokio::test]
async fn a_floating_open_in_a_workspace_with_no_window_makes_the_pane_and_waits_for_nobody() {
    let state = test_state();
    let ws = dispatch_apply(&state, Command::CreateWorkspace { name: "no window".into() }).await;
    let ws_id = ws
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let made = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() }).await;
    let tab = made
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let seen = watch_floaters(&state, None);
    let agent = an_agent();

    let res = open_pane(&state, floating(&tab, Some(&agent))).await.expect("the pane is still made");

    assert!(seen.lock().unwrap().is_empty(), "no window was told");
    assert_eq!((res.placed, res.queued), (None, false), "and nothing waited for an answer");
    assert_eq!(state.srv_state.lock().await.blocks[&res.block_id].tab_id, res.tab_id);
}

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
async fn floating_opens_at_once_cannot_pass_the_cap_or_take_the_same_step() {
    let state = test_state();
    let tab = tab_in_a_window(&state).await;
    let seen = watch_floaters(&state, Some(rect()));
    let agent = an_agent();
    for _ in 0..2 {
        open_pane(&state, floating(&tab, Some(&agent))).await.expect("under the cap");
    }

    // All three reach the reducer's lock before any of them may go on.
    let held = state.srv_state.lock().await;
    let open = || open_pane(&state, floating(&tab, Some(&agent)));
    let opens = async { tokio::join!(open(), open(), open()) };
    let release = async {
        tokio::task::yield_now().await;
        drop(held);
    };
    let ((a, b, c), ()) = tokio::join!(opens, release);

    let answers = [a, b, c];
    assert_eq!(answers.iter().filter(|r| r.is_ok()).count(), 2, "{answers:?}");
    assert!(answers.iter().filter_map(|r| r.as_ref().err()).all(|e| e.starts_with("FLOATER_LIMIT")), "{answers:?}");
    let mut steps: Vec<u64> = seen.lock().unwrap().iter().filter_map(|e| e["place"]["cascade"].as_u64()).collect();
    steps.sort_unstable();
    assert_eq!(steps, [0, 1, 2, 3]);
}

#[tokio::test]
async fn a_window_that_refuses_the_floater_fails_the_open_and_leaves_nothing() {
    let state = test_state();
    let tab = tab_in_a_window(&state).await;
    state.broker.add_observer(Arc::new(|ev: &crate::backend::mps::MuxEvent| {
        if let Some(id) = ev.data.as_ref().filter(|_| ev.event == "openfloatingpane").and_then(|d| d["place"]["request_id"].as_str()) {
            crate::server::app_api::floater_place::answered(id, Err("a pane is closing".into()));
        }
    }));
    let agent = an_agent();
    let (blocks, workspaces) = {
        let s = state.srv_state.lock().await;
        (s.blocks.len(), s.workspaces.len())
    };

    let refused = open_pane(&state, floating(&tab, Some(&agent))).await.unwrap_err();

    assert!(refused.contains("the window could not open it: a pane is closing"), "{refused}");
    let s = state.srv_state.lock().await;
    assert_eq!((s.blocks.len(), s.workspaces.len()), (blocks, workspaces), "neither the pane nor its workspace stays");
    drop(s);
    assert!(crate::server::pane_openers::floaters_of(&agent).is_empty(), "and it does not count toward the four");
}

#[tokio::test]
async fn background_sessions_have_their_own_caps_even_when_opened_at_once() {
    let state = test_state();
    let tab = tab_in_a_window(&state).await;
    watch_floaters(&state, Some(rect()));
    let agent = an_agent();
    for _ in 0..4 {
        open_pane(&state, floating(&tab, Some(&agent))).await.expect("under the cap");
    }

    // Four on screen leave the background sessions their own two.
    let held = state.srv_state.lock().await;
    let open = || {
        let cmd = CommandPaneOpenData { view: "browser".into(), url: Some("https://example.com/".into()), background: true, ..floating(&tab, Some(&agent)) };
        open_pane(&state, cmd)
    };
    let opens = async { tokio::join!(open(), open(), open()) };
    let release = async {
        tokio::task::yield_now().await;
        drop(held);
    };
    let ((a, b, c), ()) = tokio::join!(opens, release);

    let answers = [a, b, c];
    assert_eq!(answers.iter().filter(|r| r.is_ok()).count(), 2, "{answers:?}");
    assert!(answers.iter().filter_map(|r| r.as_ref().err()).all(|e| e.starts_with("BACKGROUND_LIMIT")), "{answers:?}");
    assert_eq!(crate::server::pane_openers::background_of(&agent).len(), 2);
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

/// `n` floating browser panes `agent` opened, each in a window that answers when asked to move it.
#[cfg(any(windows, target_os = "macos"))]
async fn floating_browsers(state: &AppState, agent: &str, n: usize) -> Vec<String> {
    let tab = tab_in_a_window(state).await;
    watch_floaters(state, Some(rect()));
    let mut panes = Vec::new();
    for _ in 0..n {
        let cmd = CommandPaneOpenData { view: "browser".into(), url: Some("https://example.com/".into()), ..floating(&tab, Some(agent)) };
        let res = open_pane(state, cmd).await.expect("a floating open");
        let ws = state.srv_state.lock().await.tabs[&res.tab_id].workspace_id.clone();
        dispatch_apply(state, Command::CreateWindow { window_id: format!("win-{ws}"), workspace_id: ws }).await;
        panes.push(res.block_id);
    }
    state.broker.add_observer(Arc::new(|ev: &crate::backend::mps::MuxEvent| {
        if let Some(id) = ev.data.as_ref().filter(|_| ev.event == "placefloatingpane").and_then(|d| d["request_id"].as_str()) {
            crate::server::app_api::floater_place::answered(id, Ok(rect()));
        }
    }));
    panes
}

#[cfg(any(windows, target_os = "macos"))]
#[tokio::test]
async fn a_pane_waiting_on_the_person_is_not_hidden() {
    let state = test_state();
    let agent = an_agent();
    let pane = floating_browsers(&state, &agent, 1).await.remove(0);
    let asked = crate::server::browser_attention::raise(&state, &pane, &agent, crate::server::browser_attention::Kind::Handoff, json!({ "reason": "sign in" }));
    let asked = asked.expect("the person is asked");

    let refused = crate::server::browser_sessions::hide(&state, &agent, "agent-pane", &pane).await;

    assert_eq!(refused.err(), crate::server::ui_handlers::not_waiting_on_user(&pane).err());
    assert!(!crate::server::pane_openers::is_background(&pane), "it stays on the screen");
    drop(asked);
    crate::server::browser_attention::cancel_for(&pane);
    crate::server::pane_openers::forget(&pane);
}

#[cfg(any(windows, target_os = "macos"))]
#[tokio::test]
async fn hides_made_at_once_cannot_pass_the_cap_of_two_background_sessions() {
    let state = test_state();
    let agent = an_agent();
    let panes = floating_browsers(&state, &agent, 3).await;

    let held = state.srv_state.lock().await;
    let hide = |n: usize| crate::server::browser_sessions::hide(&state, &agent, "agent-pane", &panes[n]);
    let hides = async { tokio::join!(hide(0), hide(1), hide(2)) };
    let release = async {
        tokio::task::yield_now().await;
        drop(held);
    };
    let ((a, b, c), ()) = tokio::join!(hides, release);

    let answers = [a, b, c];
    assert_eq!(answers.iter().filter(|r| r.is_ok()).count(), 2, "{answers:?}");
    assert_eq!(crate::server::pane_openers::background_of(&agent).len(), 2);
    for pane in &panes {
        crate::server::pane_openers::forget(pane);
    }
}

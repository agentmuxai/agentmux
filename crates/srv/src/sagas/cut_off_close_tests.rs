// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A pane close that the end of srv cut off, and what the next start makes of it: the window took the pane out of the
// layout first, srv stops what is in it (seconds), and only then deletes the blocks.

use std::sync::Arc;
use std::time::Duration;

use agentmux_common::ipc::Command;
use agentmux_common::{FlexDirection, LayoutNode, LayoutNodeData};
use serde_json::{json, Value};

use super::close_pane;
use super::park_agents_tests::{dispatch_apply, in_tab, seed_agent_block, seed_block, seed_workspace, set_always_available};
use crate::backend::blockcontroller;
use crate::backend::layout::find_leaf_containing_block;
use crate::backend::obj::{Block, LayoutState, Tab};
use crate::server::tests::test_state;
use crate::server::AppState;

/// A pane's process that takes long to stop.
struct SlowStop(String);

impl blockcontroller::Controller for SlowStop {
    fn start(&self, _: crate::backend::obj::MetaMapType, _: Option<Value>, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn stop(&self, _: bool, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn shutdown(&self, _: std::time::Instant) -> blockcontroller::ShutdownFuture {
        Box::pin(async {
            tokio::time::sleep(Duration::from_secs(60)).await;
            blockcontroller::StopOutcome::Exited
        })
    }
    fn get_runtime_status(&self) -> blockcontroller::BlockControllerRuntimeStatus {
        blockcontroller::BlockControllerRuntimeStatus { blockid: self.0.clone(), ..Default::default() }
    }
    fn send_input(&self, _: blockcontroller::BlockInputUnion, _: Option<u64>) -> Result<(), String> {
        Ok(())
    }
    fn controller_type(&self) -> &str {
        "slow-stop-test"
    }
    fn block_id(&self) -> &str {
        &self.0
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

fn leaf(block_id: &str, size: f32) -> LayoutNode {
    let data = LayoutNodeData { block_id: block_id.into(), ..Default::default() };
    LayoutNode { id: format!("leaf-{block_id}"), size, data: Some(data), ..Default::default() }
}

/// A leaf in a row: a child's direction is always the other one than its parent's.
fn in_row(block_id: &str, size: f32) -> LayoutNode {
    LayoutNode { flex_direction: FlexDirection::Column, ..leaf(block_id, size) }
}

async fn show(state: &AppState, tab_id: &str, tree: LayoutNode) {
    let cmd = Command::LayoutSetTree { tab_id: tab_id.into(), new_tree: Some(tree), correlation_id: String::new(), slices: None };
    dispatch_apply(state, cmd).await;
}

/// `close` (blocks, options), with srv ending while `slow` (one of them) is being stopped.
async fn close_cut_off(state: &AppState, blocks: &[&String], slow: &str, opts: close_pane::CloseOpts) {
    blockcontroller::register_controller(slow, Arc::new(SlowStop(slow.to_string())));
    let ids = blocks.iter().map(|b| b.to_string()).collect();
    let st = state.clone();
    let close = tokio::spawn(async move { close_pane::run_with(&st, ids, opts).await });
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while blockcontroller::get_controller(slow).is_some() {
        assert!(std::time::Instant::now() < until, "the close never got to stopping the block");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    close.abort();
    let _ = close.await;
    blockcontroller::unmark_closing(slow);
    assert!(stored(state, slow), "cut off before the delete");
}

/// The next start of srv on the same store and saga log, up to where it takes requests.
async fn next_start(before: &AppState, always_available: bool) -> AppState {
    let mut state = test_state();
    state.mstore = Arc::clone(&before.mstore);
    state.saga_log = Arc::clone(&before.saga_log);
    state.saga_id_alloc = Arc::clone(&before.saga_id_alloc);
    set_always_available(&state, always_available);
    crate::persist::bootstrap_state_from_mstore(&state.srv_state, &state.mstore).await;
    super::recovery::compensate_unresolved(&state).await.unwrap();
    state
}

fn stored(state: &AppState, block_id: &str) -> bool {
    state.mstore.get::<Block>(block_id).unwrap().is_some()
}

fn stored_tab(state: &AppState, tab_id: &str) -> (Vec<String>, LayoutState) {
    let tab = state.mstore.must_get::<Tab>(tab_id).unwrap();
    let layout = state.mstore.must_get::<LayoutState>(&tab.layoutstate).unwrap();
    (tab.blockids, layout)
}

fn on_screen(state: &AppState, tab_id: &str, block_id: &str) -> bool {
    stored_tab(state, tab_id).1.rootnode.is_some_and(|root| find_leaf_containing_block(&root, block_id).is_some())
}

/// The state each `close_pane` of the log ended in, oldest first.
fn closes(state: &AppState) -> Vec<String> {
    let mut rows = state.saga_log.snapshot_recent(20).unwrap();
    rows.sort_by_key(|s| s.saga_id);
    rows.into_iter().filter(|s| s.name == "close_pane").map(|s| s.state).collect()
}

#[tokio::test]
async fn a_close_cut_off_before_the_delete_is_finished_at_the_next_start() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let mut ids = Vec::new();
    for _ in 0..5 {
        ids.push(seed_block(&state, &tabs[0], json!({ "view": "term" })).await);
    }
    let [left, top, bottom, closing, lost] = <[String; 5]>::try_from(ids).unwrap();
    // What the window left behind: the closing pane is out of the tree. `lost` is out of it for a reason nobody knows.
    let column = LayoutNode {
        id: "column".into(),
        flex_direction: FlexDirection::Column,
        size: 7.0,
        children: vec![leaf(&top, 3.0), leaf(&bottom, 9.0)],
        ..Default::default()
    };
    let tree = LayoutNode { id: "root".into(), size: 10.0, children: vec![in_row(&left, 5.0), column], ..Default::default() };
    show(&state, &tabs[0], tree.clone()).await;
    close_cut_off(&state, &[&closing], &closing, Default::default()).await;

    let next = next_start(&state, true).await;

    assert!(!stored(&next, &closing), "the closed pane's block is gone");
    assert!(!on_screen(&next, &tabs[0], &closing), "and so is its pane");
    assert_eq!(in_tab(&next, &closing).await, None);
    assert_eq!(stored_tab(&next, &tabs[0]).0, vec![left.clone(), top.clone(), bottom.clone(), lost.clone()]);
    for id in [&left, &top, &bottom] {
        assert!(on_screen(&next, &tabs[0], id));
    }
    assert!(on_screen(&next, &tabs[0], &lost), "a block that no close named gets a pane again");
    assert!(next.saga_log.unresolved_sagas().unwrap().is_empty());
}

/// Nothing else in the tab moves: the tree is the one the person left, whichever pane was closed.
#[tokio::test]
async fn finishing_a_close_leaves_the_rest_of_the_tab_as_it_was() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let mut ids = Vec::new();
    for _ in 0..4 {
        ids.push(seed_block(&state, &tabs[0], json!({ "view": "term" })).await);
    }
    let [left, top, bottom, closing] = <[String; 4]>::try_from(ids).unwrap();
    let column = LayoutNode {
        id: "column".into(),
        flex_direction: FlexDirection::Column,
        size: 7.0,
        children: vec![leaf(&top, 3.0), leaf(&bottom, 9.0)],
        ..Default::default()
    };
    for tree in [
        LayoutNode { id: "root".into(), size: 10.0, children: vec![in_row(&left, 5.0), column.clone()], ..Default::default() },
        LayoutNode { id: "root".into(), size: 10.0, children: vec![in_row(&left, 5.0), in_row(&top, 3.0), in_row(&bottom, 9.0)], ..Default::default() },
    ] {
        show(&state, &tabs[0], tree).await;
        let before = stored_tab(&state, &tabs[0]).1;
        close_cut_off(&state, &[&closing], &closing, Default::default()).await;
        let next = next_start(&state, true).await;
        let after = stored_tab(&next, &tabs[0]).1;
        assert_eq!(serde_json::to_value(&after.rootnode).unwrap(), serde_json::to_value(&before.rootnode).unwrap());
        assert_eq!((after.focusednodeid, after.magnifiednodeid), (before.focusednodeid, before.magnifiednodeid));
        // The next round closes the same pane again.
        let mut again = Block { oid: closing.clone(), parentoref: format!("tab:{}", tabs[0]), ..Default::default() };
        state.mstore.insert(&mut again).unwrap();
        let mut tab = state.mstore.must_get::<Tab>(&tabs[0]).unwrap();
        tab.blockids.push(closing.clone());
        state.mstore.update(&mut tab).unwrap();
    }
}

/// The start waits 5 s for all the closes together, not for each, and those that take longer are finished beside it.
#[tokio::test(start_paused = true)]
async fn two_closes_that_are_slow_again_hold_the_start_no_longer_than_one() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let shown = seed_block(&state, &tabs[0], json!({ "view": "term" })).await;
    let first = seed_block(&state, &tabs[0], json!({ "view": "term" })).await;
    let second = seed_block(&state, &tabs[0], json!({ "view": "term" })).await;
    show(&state, &tabs[0], leaf(&shown, 10.0)).await;
    for slow in [&first, &second] {
        close_cut_off(&state, &[slow], slow, Default::default()).await;
        blockcontroller::register_controller(slow, Arc::new(SlowStop(slow.to_string())));
    }

    let started = tokio::time::Instant::now();
    let next = next_start(&state, true).await;
    let waited = started.elapsed();

    assert!(waited >= Duration::from_secs(5) && waited < Duration::from_secs(6), "the start waited {waited:?}");
    assert_eq!(closes(&next)[..2], ["running", "running"], "neither is done yet");
    // Each takes SlowStop's minute from its own start.
    tokio::time::timeout(Duration::from_secs(120), async {
        while !next.saga_log.unresolved_sagas().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("both closes end beside the start");
    assert!(!stored(&next, &first) && !stored(&next, &second), "and close their blocks");
    assert_eq!(stored_tab(&next, &tabs[0]).0, vec![shown.clone()]);
    assert!(on_screen(&next, &tabs[0], &shown));
}

#[tokio::test]
async fn an_agent_the_cut_off_close_had_parked_is_kept_and_the_rest_is_closed() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let agent = seed_agent_block(&state, &tabs[0], "cut-off-parked").await;
    let term = seed_block(&state, &tabs[0], json!({ "view": "term" })).await;
    let other = seed_block(&state, &tabs[0], json!({ "view": "term" })).await;
    show(&state, &tabs[0], leaf(&other, 10.0)).await;
    close_cut_off(&state, &[&agent, &term], &term, Default::default()).await;
    assert_eq!(in_tab(&state, &agent).await.as_deref(), Some(""), "parked before the cut");

    let next = next_start(&state, true).await;

    assert_eq!(in_tab(&next, &agent).await.as_deref(), Some(""), "still parked");
    assert!(stored(&next, &agent) && !on_screen(&next, &tabs[0], &agent));
    assert!(!stored(&next, &term));
    assert!(next.saga_log.unresolved_sagas().unwrap().is_empty());
}

/// The window takes a pane of terminals away with all its tabs. The start gives each of them a pane, and all of these go.
#[tokio::test]
async fn every_tab_of_a_pane_the_window_had_taken_away_stays_closed() {
    for tabs_in_pane in [2, 3] {
        let state = test_state();
        let (_ws, tabs) = seed_workspace(&state, 1).await;
        let shown = seed_block(&state, &tabs[0], json!({ "view": "term" })).await;
        let mut closing = Vec::new();
        for _ in 0..tabs_in_pane {
            closing.push(seed_block(&state, &tabs[0], json!({ "view": "term" })).await);
        }
        show(&state, &tabs[0], leaf(&shown, 10.0)).await;
        let before = stored_tab(&state, &tabs[0]).1;
        close_cut_off(&state, &closing.iter().collect::<Vec<_>>(), &closing[0], Default::default()).await;

        let next = next_start(&state, true).await;

        for id in &closing {
            assert!(!stored(&next, id), "{tabs_in_pane} tabs: closed");
            assert!(!on_screen(&next, &tabs[0], id), "{tabs_in_pane} tabs: no pane is left of it");
        }
        let (blocks, after) = stored_tab(&next, &tabs[0]);
        assert_eq!(blocks, vec![shown.clone()]);
        assert_eq!(serde_json::to_value(&after.rootnode).unwrap(), serde_json::to_value(&before.rootnode).unwrap());
        assert!(next.saga_log.unresolved_sagas().unwrap().is_empty());
    }
}

/// Finishing the close fails part way, at the second of two tabs: the window's tab still lists that one, and it stays in
/// a pane, to close again. The first, closed or detached by then, leaves no empty pane.
#[tokio::test]
async fn a_tab_that_closed_leaves_no_pane_when_another_could_not_be() {
    for (case, detach, row_refuses) in [("close", false, false), ("detach", true, false), ("close, its row is refused", false, true)] {
        let state = test_state();
        let (_ws, tabs) = seed_workspace(&state, 1).await;
        let shown = seed_block(&state, &tabs[0], json!({ "view": "term" })).await;
        let (first, refuses) = if detach {
            (seed_agent_block(&state, &tabs[0], "part-way-1").await, seed_agent_block(&state, &tabs[0], "part-way-2").await)
        } else {
            (seed_block(&state, &tabs[0], json!({ "view": "term" })).await, seed_block(&state, &tabs[0], json!({ "view": "term" })).await)
        };
        show(&state, &tabs[0], leaf(&shown, 10.0)).await;
        let input = json!({ "tab_id": tabs[0], "block_ids": [first, refuses], "park_agents": detach });
        state.saga_log.start_saga(900, "close_pane", &input).unwrap();
        let refused = if row_refuses {
            format!("DELETE ON db_block WHEN OLD.oid = '{refuses}'")
        } else {
            format!("UPDATE ON db_tab WHEN OLD.oid = '{}' AND instr(CAST(NEW.data AS TEXT), '{refuses}') = 0", tabs[0])
        };
        let trigger = format!("CREATE TRIGGER refuse BEFORE {refused} BEGIN SELECT RAISE(ABORT, 'refused by the test'); END;");
        state.mstore.vault_run_sql_for_tests(&trigger);

        let next = next_start(&state, true).await;

        assert_eq!(stored(&next, &first), detach, "{case}: the first is closed, or detached");
        assert!(!on_screen(&next, &tabs[0], &first), "{case}: no pane is left of it");
        assert!(stored(&next, &refuses), "{case}: the second was refused");
        assert!(stored_tab(&next, &tabs[0]).0.contains(&refuses), "{case}: its tab lists it as before");
        assert!(on_screen(&next, &tabs[0], &shown));
        assert!(on_screen(&next, &tabs[0], &refuses), "{case}: a pane for it, to close again");
        assert!(next.saga_log.unresolved_sagas().unwrap().is_empty(), "{case}");
    }
}

/// How far the cut-off close had got with one tab of the pane.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Got {
    TerminalOpen,
    TerminalDeleted,
    AgentOpen,
    AgentParked,
}

/// The blocks every pane of `tree` names.
fn named(tree: &LayoutNode) -> Vec<String> {
    let own = tree.data.iter().flat_map(crate::backend::layout::leaf_members);
    own.chain(tree.children.iter().flat_map(named)).collect()
}

/// Every pane of one or two tabs, with each tab as far as the close can have got with it; still in the layout, or taken
/// away by the window; closed whole, or beside a tab that stays. Each is a tab of one window, all cut off by one end of srv.
async fn every_cut_ends_closed(detach: bool, always_available: bool) {
    let kinds: &[Got] = if detach { &[Got::AgentOpen, Got::AgentParked] } else { &[Got::TerminalOpen, Got::TerminalDeleted, Got::AgentOpen, Got::AgentParked] };
    let mut panes: Vec<Vec<Got>> = kinds.iter().map(|k| vec![*k]).collect();
    panes.extend(kinds.iter().flat_map(|a| kinds.iter().map(move |b| vec![*a, *b])));
    let cases: Vec<(Vec<Got>, bool, bool)> =
        panes.iter().flat_map(|p| [(true, false), (true, true), (false, false), (false, true)].map(|(placed, stays)| (p.clone(), placed, stays))).collect();

    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, cases.len()).await;
    let mut seeded = Vec::new();
    for (i, (pane, placed, stays)) in cases.iter().enumerate() {
        let tab = &tabs[i];
        let mut kept = vec![seed_block(&state, tab, json!({ "view": "term" })).await];
        let mut closing = Vec::new();
        for (n, got) in pane.iter().enumerate() {
            closing.push(match got {
                Got::TerminalOpen | Got::TerminalDeleted => seed_block(&state, tab, json!({ "view": "term" })).await,
                Got::AgentOpen | Got::AgentParked => seed_agent_block(&state, tab, &format!("every-cut-{i}-{n}")).await,
            });
        }
        let mut in_pane = if *placed { closing.clone() } else { Vec::new() };
        if *stays {
            kept.push(seed_block(&state, tab, json!({ "view": "term" })).await);
            in_pane.push(kept[1].clone());
        }
        let mut children = vec![in_row(&kept[0], 5.0)];
        if let Some(first) = in_pane.first() {
            let mut node = in_row(first, 5.0);
            if let Some(data) = node.data.as_mut().filter(|_| in_pane.len() > 1) {
                data.block_stack = in_pane.clone();
                data.active_block_id = first.clone();
            }
            children.push(node);
        }
        let tree = if children.len() == 1 { leaf(&kept[0], 10.0) } else { LayoutNode { id: "root".into(), size: 10.0, children, ..Default::default() } };
        show(&state, tab, tree).await;
        let input = json!({ "tab_id": tab, "block_ids": closing, "park_agents": detach });
        state.saga_log.start_saga(10_000 + i as u64, "close_pane", &input).unwrap();
        for (got, id) in pane.iter().zip(&closing) {
            let (tab_id, block_id) = (tab.clone(), id.clone());
            match got {
                Got::TerminalDeleted => dispatch_apply(&state, Command::DeleteBlock { tab_id, block_id }).await,
                Got::AgentParked => dispatch_apply(&state, Command::ParkBlock { tab_id, block_id }).await,
                Got::TerminalOpen | Got::AgentOpen => continue,
            };
        }
        seeded.push((closing, kept));
    }

    let next = next_start(&state, always_available).await;

    // Should the start's 5 s run out on a busy machine, the rest is finished beside it.
    let until = std::time::Instant::now() + Duration::from_secs(60);
    while !next.saga_log.unresolved_sagas().unwrap().is_empty() {
        assert!(std::time::Instant::now() < until, "not every close was finished");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let mut wrong = Vec::new();
    for (i, ((pane, placed, stays), (closing, kept))) in cases.iter().zip(&seeded).enumerate() {
        let (blocks, layout) = stored_tab(&next, &tabs[i]);
        let mut shown = layout.rootnode.iter().flat_map(named).collect::<Vec<_>>();
        shown.sort();
        let mut expected = kept.clone();
        expected.sort();
        let mut ends_right = shown == expected && blocks == *kept;
        for (got, id) in pane.iter().zip(closing) {
            let parked = *got == Got::AgentParked || (*got == Got::AgentOpen && (detach || always_available));
            ends_right &= stored(&next, id) == parked && in_tab(&next, id).await.as_deref() == parked.then_some("");
        }
        if !ends_right {
            wrong.push(format!("{pane:?}, in the layout: {placed}, beside a tab that stays: {stays}: {} panes' blocks for {}", shown.len(), kept.len()));
        }
    }
    assert!(wrong.is_empty(), "{} of {} cases:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

#[tokio::test]
async fn every_cut_of_a_close_ends_closed_with_agents_kept() {
    every_cut_ends_closed(false, true).await;
}

#[tokio::test]
async fn every_cut_of_a_close_ends_closed_with_agents_not_kept() {
    every_cut_ends_closed(false, false).await;
}

#[tokio::test]
async fn every_cut_of_a_detach_ends_detached() {
    every_cut_ends_closed(true, false).await;
}

/// The window leaves an agent's pane in the layout until srv has closed it, so srv's end can leave it there with its agent
/// parked already. The start keeps a parked agent's place, for a window that opens again: this pane goes all the same.
#[tokio::test]
async fn the_pane_of_an_agent_the_cut_off_close_had_parked_goes_from_the_layout() {
    for case in ["beside a terminal", "beside an agent that was not parked yet", "alone in its pane"] {
        let state = test_state();
        let (_ws, tabs) = seed_workspace(&state, 1).await;
        let shown = seed_block(&state, &tabs[0], json!({ "view": "term" })).await;
        let agent = seed_agent_block(&state, &tabs[0], "cut-off-in-place").await;
        let (mut term, mut second) = (None, None);
        match case {
            "beside a terminal" => term = Some(seed_block(&state, &tabs[0], json!({ "view": "term" })).await),
            "alone in its pane" => {}
            _ => second = Some(seed_agent_block(&state, &tabs[0], "cut-off-second").await),
        }
        let members: Vec<String> = [&agent].into_iter().chain(&term).chain(&second).cloned().collect();
        let mut pane = in_row(&agent, 5.0);
        if let Some(data) = pane.data.as_mut().filter(|_| members.len() > 1) {
            data.block_stack = members.clone();
            data.active_block_id = agent.clone();
        }
        let tree = LayoutNode { id: "root".into(), size: 10.0, children: vec![in_row(&shown, 5.0), pane], ..Default::default() };
        show(&state, &tabs[0], tree).await;
        if let Some(term) = &term {
            close_cut_off(&state, &[&agent, term], term, Default::default()).await;
        } else {
            let input = json!({ "tab_id": tabs[0], "block_ids": members, "park_agents": false });
            state.saga_log.start_saga(900, "close_pane", &input).unwrap();
            dispatch_apply(&state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: agent.clone() }).await;
        }
        assert_eq!(in_tab(&state, &agent).await.as_deref(), Some(""), "{case}: parked before the cut");
        assert!(on_screen(&state, &tabs[0], &agent), "{case}: its pane is still in the layout");

        let next = next_start(&state, true).await;

        for id in [&agent].into_iter().chain(&second) {
            assert!(!on_screen(&next, &tabs[0], id), "{case}: the closed pane is gone");
            assert!(stored(&next, id), "{case}: the agent is kept");
            assert_eq!(in_tab(&next, id).await.as_deref(), Some(""), "{case}: parked");
        }
        assert!(term.iter().all(|t| !stored(&next, t) && !on_screen(&next, &tabs[0], t)), "{case}: the terminal is closed");
        assert_eq!(stored_tab(&next, &tabs[0]).0, vec![shown.clone()], "{case}");
        assert!(on_screen(&next, &tabs[0], &shown), "{case}");
        assert!(next.saga_log.unresolved_sagas().unwrap().is_empty(), "{case}");
    }
}

/// Cut off before the park: what the close meant for the agent still holds. A close with `agents:always_available` on,
/// and a detach whatever the setting says, park it. Only a close with the setting off deletes it, as it always has.
#[tokio::test]
async fn an_agent_the_cut_off_close_had_not_parked_yet_is_parked_when_the_close_would_have() {
    for (case, park_agents, always_available, kept) in
        [("close, setting on", false, true, true), ("detach, setting off", true, false, true), ("close, setting off", false, false, false)]
    {
        let state = test_state();
        let (_ws, tabs) = seed_workspace(&state, 1).await;
        let agent = seed_agent_block(&state, &tabs[0], "cut-off-early").await;
        let other = seed_block(&state, &tabs[0], json!({ "view": "term" })).await;
        show(&state, &tabs[0], leaf(&other, 10.0)).await;
        let input = json!({ "tab_id": tabs[0], "block_ids": [agent], "park_agents": park_agents });
        state.saga_log.start_saga(900, "close_pane", &input).unwrap();

        let next = next_start(&state, always_available).await;

        assert_eq!(stored(&next, &agent), kept, "{case}");
        assert_eq!(in_tab(&next, &agent).await.as_deref(), kept.then_some(""), "{case}");
        assert!(!on_screen(&next, &tabs[0], &agent), "{case}");
        assert!(next.saga_log.unresolved_sagas().unwrap().is_empty(), "{case}");
    }
}

/// Not cut off: a close that failed said so and left its pane, and a row of an earlier version doesn't say whether it was
/// a detach. Their blocks stay, in a pane.
#[tokio::test]
async fn a_close_that_failed_or_does_not_say_what_it_was_deletes_nothing() {
    for (case, failed) in [("failed", true), ("an earlier version's", false)] {
        let state = test_state();
        let (_ws, tabs) = seed_workspace(&state, 1).await;
        let shown = seed_block(&state, &tabs[0], json!({ "view": "term" })).await;
        let block = seed_block(&state, &tabs[0], json!({ "view": "term" })).await;
        show(&state, &tabs[0], leaf(&shown, 10.0)).await;
        let mut input = json!({ "tab_id": tabs[0], "block_ids": [block] });
        if failed {
            input["park_agents"] = json!(false);
        }
        state.saga_log.start_saga(900, "close_pane", &input).unwrap();
        if failed {
            state.saga_log.terminate(900, super::log::SagaOutcome::Failed { reason: "disk full".into() }).unwrap();
        }

        let next = next_start(&state, true).await;

        assert!(stored(&next, &block) && on_screen(&next, &tabs[0], &block), "{case}");
        assert!(next.saga_log.unresolved_sagas().unwrap().is_empty(), "{case}");
    }
}

/// Cut off between the delete and the log's last row: there is nothing left to do, and the log says the close is done.
#[tokio::test]
async fn a_close_cut_off_after_the_delete_is_recorded_as_done() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let shown = seed_block(&state, &tabs[0], json!({ "view": "term" })).await;
    show(&state, &tabs[0], leaf(&shown, 10.0)).await;
    let input = json!({ "tab_id": tabs[0], "block_ids": ["already-gone"], "park_agents": false });
    state.saga_log.start_saga(900, "close_pane", &input).unwrap();

    let next = next_start(&state, true).await;

    assert_eq!(closes(&next), vec!["completed"]);
    assert!(on_screen(&next, &tabs[0], &shown));
}

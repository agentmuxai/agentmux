// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Pinning a pane to its window (`docs/specs/SPEC_PIN_TRANSFORM_FACILITY_2026_12_02.md` §9). A pin is a flag on a
//! block in the workspace's `pins`: the block stays in its tab and in that tab's layout, so a pin or an unpin moves
//! nothing. The pin follows its block from tab to tab inside the window, and goes when the block is no longer a pane
//! of one of the window's tabs (closed, parked, moved or torn off to another window, or its tab closed or moved), or
//! when its pane is left the only pane of its tab: `settle`, run after every command, is the one place that says so.

use agentmux_common::ipc::Event;
use agentmux_common::pin::{next_order, refuse_pin, REFUSE_ALONE, REFUSE_MAXIMIZED};
use agentmux_common::PinRecord;

use crate::backend::layout::find_leaf_containing_block;

use crate::state::State;

use super::invalid_command;

/// Whether the pane that holds `block_id` is the only pane of its tab, by the tab's layout. False while the layout does
/// not hold the block (a pane on its way into the tab).
fn is_alone(state: &State, block_id: &str) -> bool {
    let root = state.blocks.get(block_id).and_then(|b| state.tabs.get(&b.tab_id)).and_then(|t| t.rootnode.as_ref());
    root.is_some_and(|r| r.children.is_empty() && find_leaf_containing_block(r, block_id).is_some())
}

/// Whether the pane that holds `block_id` is maximized in its tab.
fn is_maximized(state: &State, block_id: &str) -> bool {
    let Some(tab) = state.blocks.get(block_id).and_then(|b| state.tabs.get(&b.tab_id)) else { return false };
    let leaf = tab.rootnode.as_ref().and_then(|r| find_leaf_containing_block(r, block_id));
    leaf.is_some_and(|l| !tab.magnified_node_id.is_empty() && tab.magnified_node_id == l.id)
}

/// Drop every pin that no longer holds, and say so (one `PinsChanged` per workspace that lost one). A pin holds while
/// its block is a pane of one of the workspace's tabs and that pane is not the only pane of its tab (drawn over the
/// other tabs, a lone pane would cover each of them whole). Run after every command, so whichever one took the pane
/// away or emptied the tab around it (a close, a park, a move, a tear-off, a closed or moved tab, a new layout), the
/// rule is in one place.
pub(super) fn settle(state: &mut State) -> Vec<Event> {
    let holds = |state: &State, tab_ids: &[String], block_id: &str| {
        state.blocks.get(block_id).is_some_and(|b| tab_ids.contains(&b.tab_id)) && !is_alone(state, block_id)
    };
    let stale: Vec<String> = state
        .workspaces
        .iter()
        .filter(|(_, w)| w.pins.iter().any(|p| !holds(state, &w.tab_ids, &p.block_id)))
        .map(|(id, _)| id.clone())
        .collect();
    let mut events = Vec::new();
    for workspace_id in stale {
        let tab_ids = state.workspaces[&workspace_id].tab_ids.clone();
        let mut pins = state.workspaces[&workspace_id].pins.clone();
        pins.retain(|p| holds(state, &tab_ids, &p.block_id));
        state.workspaces.get_mut(&workspace_id).expect("listed above").pins = pins.clone();
        let version = state.bump_version();
        events.push(Event::PinsChanged { workspace_id, pins, version });
    }
    events
}

/// Run a pin command (`PinBlock` or `UnpinBlock`); any other command is refused.
pub(super) fn handle(state: &mut State, cmd: agentmux_common::ipc::Command) -> Vec<Event> {
    use agentmux_common::ipc::Command;
    match cmd {
        Command::PinBlock { workspace_id, block_id } => handle_pin_block(state, workspace_id, block_id),
        Command::UnpinBlock { workspace_id, block_id } => handle_unpin_block(state, workspace_id, block_id),
        other => invalid_command(state, format!("not a pin command: {other:?}")),
    }
}

/// Add `block_id`'s pin. Refused when the block is not a pane of one of the workspace's tabs, is pinned already, the
/// window has its one pin, or the pane is the only pane of its tab or maximized.
fn handle_pin_block(state: &mut State, workspace_id: String, block_id: String) -> Vec<Event> {
    let Some(workspace) = state.workspaces.get(&workspace_id) else {
        return invalid_command(state, format!("PinBlock: workspace not found: {workspace_id}"));
    };
    match state.blocks.get(&block_id) {
        None => return invalid_command(state, format!("PinBlock: block not found: {block_id}")),
        Some(b) if !workspace.tab_ids.contains(&b.tab_id) => {
            return invalid_command(state, format!("PinBlock: block {block_id} is not a pane of a tab of workspace {workspace_id}"));
        }
        Some(_) => {}
    }
    let by_place = if is_alone(state, &block_id) { Some(REFUSE_ALONE) } else { is_maximized(state, &block_id).then_some(REFUSE_MAXIMIZED) };
    if let Some(reason) = refuse_pin(&workspace.pins, &block_id).or(by_place) {
        return invalid_command(state, format!("PinBlock: {reason}"));
    }
    let order = next_order(&workspace.pins);
    let workspace = state.workspaces.get_mut(&workspace_id).expect("checked above");
    workspace.pins.push(PinRecord { block_id, order });
    let pins = workspace.pins.clone();
    let version = state.bump_version();
    vec![Event::PinsChanged { workspace_id, pins, version }]
}

/// Drop `block_id`'s pin. Refused when the pane is not pinned.
fn handle_unpin_block(state: &mut State, workspace_id: String, block_id: String) -> Vec<Event> {
    let Some(workspace) = state.workspaces.get_mut(&workspace_id) else {
        return invalid_command(state, format!("UnpinBlock: workspace not found: {workspace_id}"));
    };
    if !workspace.pins.iter().any(|p| p.block_id == block_id) {
        return invalid_command(state, format!("UnpinBlock: that pane is not pinned: {block_id}"));
    }
    workspace.pins.retain(|p| p.block_id != block_id);
    let pins = workspace.pins.clone();
    let version = state.bump_version();
    vec![Event::PinsChanged { workspace_id, pins, version }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reducer::test_support::*;
    use crate::reducer::update;
    use agentmux_common::ipc::Command;

    /// A workspace "w" with tabs "t1" and "t2"; "t1" holds blocks "a", "b", "c"; "t2" holds "d". A second workspace
    /// "x" with tab "x1".
    fn seeded() -> State {
        let mut state = State::default();
        update(&mut state, Command::CreateWorkspace { name: "w".into() }, &ctx_with_id("w"));
        update(&mut state, Command::CreateWorkspace { name: "x".into() }, &ctx_with_id("x"));
        for (ws, t) in [("w", "t1"), ("w", "t2"), ("x", "x1")] {
            update(&mut state, Command::CreateTab { workspace_id: ws.into(), name: t.into() }, &ctx_with_id(t));
        }
        for (tab, blocks) in [("t1", ["a", "b", "c"].as_slice()), ("t2", ["d"].as_slice())] {
            for b in blocks {
                update(&mut state, Command::CreateBlock { tab_id: tab.into(), meta: serde_json::Value::Null }, &ctx_with_id(b));
            }
        }
        state
    }

    fn pin(state: &mut State, id: &str) -> Vec<Event> {
        update(state, Command::PinBlock { workspace_id: "w".into(), block_id: id.into() }, &ctx(1))
    }

    fn unpin(state: &mut State, id: &str) -> Vec<Event> {
        update(state, Command::UnpinBlock { workspace_id: "w".into(), block_id: id.into() }, &ctx(1))
    }

    fn pinned(state: &State) -> Vec<&str> {
        state.workspaces["w"].pins.iter().map(|p| p.block_id.as_str()).collect()
    }

    #[test]
    fn pinning_and_unpinning_move_nothing() {
        let mut state = seeded();
        let before = (state.tabs.clone(), state.blocks.clone());
        let events = pin(&mut state, "a");
        let [Event::PinsChanged { workspace_id, pins, .. }] = events.as_slice() else { panic!("{events:?}") };
        assert_eq!((workspace_id.as_str(), pins.len()), ("w", 1));
        assert_eq!(pinned(&state), vec!["a"]);
        assert_eq!((state.tabs.clone(), state.blocks.clone()), before, "the block is where it was, in its tab's order");

        let events = unpin(&mut state, "a");
        assert!(matches!(events.as_slice(), [Event::PinsChanged { pins, .. }] if pins.is_empty()), "{events:?}");
        assert_eq!((state.tabs.clone(), state.blocks.clone()), before);
    }

    #[test]
    fn a_window_has_one_pin_and_a_pane_is_pinned_once() {
        let mut state = seeded();
        pin(&mut state, "a");
        assert!(matches!(pin(&mut state, "a").as_slice(), [Event::Error { .. }]), "pinned already");
        let second = pin(&mut state, "d");
        let [Event::Error { message, .. }] = second.as_slice() else { panic!("{second:?}") };
        assert!(message.contains(agentmux_common::pin::REFUSE_FULL), "{message}");
        assert_eq!(pinned(&state), vec!["a"], "a refusal changes nothing");
        unpin(&mut state, "a");
        assert!(matches!(pin(&mut state, "d").as_slice(), [Event::PinsChanged { .. }]), "the freed room can be used");
    }

    #[test]
    fn only_a_pane_of_the_workspaces_tabs_is_pinned() {
        let mut state = seeded();
        assert!(matches!(pin(&mut state, "gone").as_slice(), [Event::Error { .. }]));
        update(&mut state, Command::CreateBlock { tab_id: "x1".into(), meta: serde_json::Value::Null }, &ctx_with_id("e"));
        assert!(matches!(pin(&mut state, "e").as_slice(), [Event::Error { .. }]), "a pane of another window");
        update(&mut state, Command::ParkBlock { tab_id: "t1".into(), block_id: "b".into() }, &ctx(1));
        assert!(matches!(pin(&mut state, "b").as_slice(), [Event::Error { .. }]), "a parked block is in no tab");
        let other = update(&mut state, Command::PinBlock { workspace_id: "nope".into(), block_id: "a".into() }, &ctx(1));
        assert!(matches!(other.as_slice(), [Event::Error { .. }]));
        assert!(pinned(&state).is_empty());
    }

    #[test]
    fn unpinning_needs_a_pin() {
        let mut state = seeded();
        assert!(matches!(unpin(&mut state, "a").as_slice(), [Event::Error { .. }]), "never pinned");
        pin(&mut state, "a");
        assert!(matches!(unpin(&mut state, "b").as_slice(), [Event::Error { .. }]));
        assert_eq!(pinned(&state), vec!["a"]);
    }

    #[test]
    fn closing_or_parking_a_pinned_pane_takes_its_pin_with_it() {
        for park in [false, true] {
            let mut state = seeded();
            pin(&mut state, "a");
            let cmd = if park {
                Command::ParkBlock { tab_id: "t1".into(), block_id: "a".into() }
            } else {
                Command::DeleteBlock { tab_id: "t1".into(), block_id: "a".into() }
            };
            let events = update(&mut state, cmd, &ctx(1));
            let Some(Event::PinsChanged { pins, .. }) = events.last() else { panic!("{events:?}") };
            assert!(pins.is_empty(), "park={park}");
            assert!(matches!(pin(&mut state, "c").as_slice(), [Event::PinsChanged { .. }]), "the freed room can be used");
        }
    }

    #[test]
    fn closing_another_pane_leaves_the_pin() {
        let mut state = seeded();
        pin(&mut state, "a");
        let events = update(&mut state, Command::DeleteBlock { tab_id: "t1".into(), block_id: "b".into() }, &ctx(1));
        assert!(!events.iter().any(|e| matches!(e, Event::PinsChanged { .. })), "{events:?}");
        assert_eq!(pinned(&state), vec!["a"]);
    }

    #[test]
    fn a_command_that_changes_no_pin_says_nothing_of_pins() {
        let mut state = seeded();
        pin(&mut state, "a");
        let events = update(&mut state, Command::Ping { nonce: 1 }, &ctx(1));
        assert!(matches!(events.as_slice(), [Event::Pong { .. }]), "{events:?}");
    }

    #[test]
    fn a_pin_follows_its_pane_to_another_tab_of_the_window_and_not_to_another_window() {
        let mut state = seeded();
        pin(&mut state, "a");
        let moved = update(&mut state, Command::MoveBlock { block_id: "a".into(), src_tab_id: "t1".into(), dst_tab_id: "t2".into(), dst_index: 0 }, &ctx(1));
        assert!(matches!(moved.as_slice(), [Event::BlockMoved { .. }]), "{moved:?}");
        assert_eq!((state.blocks["a"].tab_id.as_str(), pinned(&state)), ("t2", vec!["a"]), "still pinned, in its new tab");

        let left = update(&mut state, Command::MoveBlock { block_id: "a".into(), src_tab_id: "t2".into(), dst_tab_id: "x1".into(), dst_index: 0 }, &ctx(1));
        assert!(matches!(left.as_slice(), [Event::BlockMoved { .. }, Event::PinsChanged { pins, .. }] if pins.is_empty()), "{left:?}");
        assert_eq!(state.blocks["a"].tab_id, "x1");
        assert!(pinned(&state).is_empty());
    }

    #[test]
    fn closing_the_tab_of_a_pinned_pane_takes_its_pin() {
        let mut state = seeded();
        pin(&mut state, "d");
        let events = update(&mut state, Command::DeleteTab { workspace_id: "w".into(), tab_id: "t2".into(), force: false }, &ctx(1));
        assert!(events.iter().any(|e| matches!(e, Event::PinsChanged { pins, .. } if pins.is_empty())), "{events:?}");
        assert!(pinned(&state).is_empty());
    }

    #[test]
    fn a_tab_moved_to_another_window_leaves_its_pin_behind() {
        let mut state = seeded();
        pin(&mut state, "d");
        let cmd = Command::MoveTab { tab_id: "t2".into(), src_workspace_id: "w".into(), dst_workspace_id: "x".into(), dst_index: 0, allow_empty_source: false };
        let events = update(&mut state, cmd, &ctx(1));
        assert!(matches!(events.first(), Some(Event::TabMoved { .. })), "{events:?}");
        assert!(events.iter().any(|e| matches!(e, Event::PinsChanged { workspace_id, pins, .. } if workspace_id == "w" && pins.is_empty())), "{events:?}");
        assert!(pinned(&state).is_empty());
    }

    fn leaf(id: &str) -> agentmux_common::LayoutNode {
        let data = agentmux_common::LayoutNodeData { block_id: id.into(), ..Default::default() };
        agentmux_common::LayoutNode { id: format!("n-{id}"), data: Some(data), ..Default::default() }
    }

    fn row(children: Vec<agentmux_common::LayoutNode>) -> agentmux_common::LayoutNode {
        agentmux_common::LayoutNode { id: "root".into(), children, ..Default::default() }
    }

    #[test]
    fn the_only_pane_of_a_tab_and_a_maximized_pane_are_not_pinned() {
        let mut state = seeded();
        state.tabs.get_mut("t2").unwrap().rootnode = Some(leaf("d"));
        let alone = pin(&mut state, "d");
        assert!(matches!(alone.as_slice(), [Event::Error { message, .. }] if message.contains(REFUSE_ALONE)), "{alone:?}");

        let t1 = state.tabs.get_mut("t1").unwrap();
        t1.rootnode = Some(row(vec![leaf("a"), leaf("b")]));
        t1.magnified_node_id = "n-a".into();
        let maximized = pin(&mut state, "a");
        assert!(matches!(maximized.as_slice(), [Event::Error { message, .. }] if message.contains(REFUSE_MAXIMIZED)), "{maximized:?}");
        assert!(matches!(pin(&mut state, "b").as_slice(), [Event::PinsChanged { .. }]), "its neighbour can be");
    }

    #[test]
    fn a_pinned_pane_left_alone_in_its_tab_is_unpinned() {
        let mut state = seeded();
        state.tabs.get_mut("t1").unwrap().rootnode = Some(row(vec![leaf("a"), leaf("b")]));
        pin(&mut state, "a");
        // Its neighbour leaves the layout: the next command, whatever it is, finds the pane alone.
        state.tabs.get_mut("t1").unwrap().rootnode = Some(leaf("a"));
        let events = update(&mut state, Command::Ping { nonce: 1 }, &ctx(1));
        assert!(matches!(events.last(), Some(Event::PinsChanged { pins, .. }) if pins.is_empty()), "{events:?}");
        assert!(pinned(&state).is_empty());
    }

    #[test]
    fn a_pinned_pane_on_its_way_into_a_tab_of_one_pane_stays_pinned() {
        let mut state = seeded();
        state.tabs.get_mut("t1").unwrap().rootnode = Some(row(vec![leaf("a"), leaf("b")]));
        state.tabs.get_mut("t2").unwrap().rootnode = Some(leaf("d"));
        pin(&mut state, "a");
        // The block is in t2 before t2's layout holds it: t2's one leaf is another pane.
        update(&mut state, Command::MoveBlock { block_id: "a".into(), src_tab_id: "t1".into(), dst_tab_id: "t2".into(), dst_index: 0 }, &ctx(1));
        assert_eq!(pinned(&state), vec!["a"]);
    }

    #[test]
    fn deleting_the_workspace_takes_its_pins() {
        let mut state = seeded();
        pin(&mut state, "a");
        let events = update(&mut state, Command::DeleteWorkspace { workspace_id: "w".into(), force: true }, &ctx(1));
        let Some(Event::WorkspaceDeleted { block_ids, .. }) = events.first() else { panic!("{events:?}") };
        assert!(block_ids.contains(&"a".to_string()));
        assert!(!state.workspaces.contains_key("w") && !state.blocks.contains_key("a"));
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Pinning a pane to its window (`docs/specs/SPEC_PIN_PANE_TO_WINDOW_2026_11_23.md` §4, §5.4). A pinned pane's
//! block lives in the workspace's pin shelf tab, a tab that is in `state.tabs` and never in the workspace's
//! `tab_ids`, so it is never in the tab strip and nothing that walks `tab_ids` can close or reorder it. The
//! workspace's `pins` list says where the band sits. The window has one pin band, on one edge: the first pin names
//! the edge and the thickness, and a pane pinned after it joins the band (the edge and size it names are ignored).

use agentmux_common::ipc::Event;
use agentmux_common::pin::{axis_over_limit, band_size, clamp_size, next_order, refuse_pin};
use agentmux_common::{PinEdge, PinRecord};

use crate::state::{State, TabRecord};

use super::invalid_command;

/// The name the shelf tab is stored under. It is never shown.
const SHELF_NAME: &str = "Pinned panes";

/// Whether `tab_id` is a workspace's pin shelf.
pub(super) fn is_shelf(state: &State, tab_id: &str) -> bool {
    state.workspaces.values().any(|w| w.pin_shelf_tab_id.as_deref() == Some(tab_id))
}

/// A block left the shelf `tab_id` for good (closed, or parked): its pin goes, and the event says so. Nothing when
/// `tab_id` is no shelf or the block had no pin.
pub(super) fn forget_pin(state: &mut State, tab_id: &str, block_id: &str) -> Option<Event> {
    let (workspace_id, workspace) = state
        .workspaces
        .iter_mut()
        .find(|(_, w)| w.pin_shelf_tab_id.as_deref() == Some(tab_id) && w.pins.iter().any(|p| p.block_id == block_id))?;
    workspace.pins.retain(|p| p.block_id != block_id);
    let (workspace_id, pins) = (workspace_id.clone(), workspace.pins.clone());
    let version = state.bump_version();
    Some(Event::PinsChanged { workspace_id, pins, version })
}

/// Run a pin command (`PinBlock`, `UnpinBlock` or `SetPin`); any other command is refused.
pub(super) fn handle(state: &mut State, ctx: &super::Ctx, cmd: agentmux_common::ipc::Command) -> Vec<Event> {
    use agentmux_common::ipc::Command;
    match cmd {
        Command::PinBlock { workspace_id, block_id, src_tab_id, edge, size } => {
            handle_pin_block(state, ctx.new_id.clone(), workspace_id, block_id, src_tab_id, edge, size)
        }
        Command::UnpinBlock { workspace_id, block_id, dst_tab_id, dst_index } => {
            handle_unpin_block(state, workspace_id, block_id, dst_tab_id, dst_index)
        }
        Command::SetPin { workspace_id, block_id, edge, size } => handle_set_pin(state, workspace_id, block_id, edge, size),
        other => invalid_command(state, format!("not a pin command: {other:?}")),
    }
}

/// Move `block_id` from `src_tab_id` into the shelf and add its pin. `new_shelf_id` names the shelf when the
/// workspace has none yet (the dispatch's `Ctx::new_id`). Refused when the pane is not a pane of one of the
/// workspace's tabs, is pinned already, or the pins would pass their limits.
pub(super) fn handle_pin_block(
    state: &mut State,
    new_shelf_id: String,
    workspace_id: String,
    block_id: String,
    src_tab_id: String,
    edge: PinEdge,
    size: f64,
) -> Vec<Event> {
    let Some(workspace) = state.workspaces.get(&workspace_id) else {
        return invalid_command(state, format!("PinBlock: workspace not found: {workspace_id}"));
    };
    if !workspace.tab_ids.contains(&src_tab_id) {
        return invalid_command(state, format!("PinBlock: tab {src_tab_id} is not a tab of workspace {workspace_id}"));
    }
    match state.blocks.get(&block_id) {
        None => return invalid_command(state, format!("PinBlock: block not found: {block_id}")),
        Some(b) if b.tab_id != src_tab_id => {
            return invalid_command(state, format!("PinBlock: that pane moved: block {block_id} is in tab {}, not {src_tab_id}", b.tab_id));
        }
        Some(_) => {}
    }
    // A band that exists decides the edge and the thickness.
    let (edge, size) = match workspace.pins.first() {
        Some(first) => (first.edge, band_size(&workspace.pins, first.edge)),
        None => (edge, clamp_size(size)),
    };
    let pin = PinRecord { block_id: block_id.clone(), edge, size, order: next_order(&workspace.pins, edge) };
    if let Some(reason) = refuse_pin(&workspace.pins, &pin) {
        return invalid_command(state, format!("PinBlock: {reason}"));
    }
    let existing_shelf = workspace.pin_shelf_tab_id.clone();
    let shelf_created = existing_shelf.is_none();
    let shelf_tab_id = existing_shelf.unwrap_or(new_shelf_id);
    if shelf_created && state.tabs.contains_key(&shelf_tab_id) {
        return invalid_command(state, format!("PinBlock: id already in use: {shelf_tab_id}"));
    }
    if shelf_created {
        state.tabs.insert(
            shelf_tab_id.clone(),
            TabRecord { tab_id: shelf_tab_id.clone(), workspace_id: workspace_id.clone(), name: SHELF_NAME.into(), ..Default::default() },
        );
    }
    if let Some(src) = state.tabs.get_mut(&src_tab_id) {
        src.block_ids.retain(|b| b != &block_id);
    }
    let shelf = state.tabs.get_mut(&shelf_tab_id).expect("the shelf is in state.tabs");
    shelf.block_ids.push(block_id.clone());
    if let Some(b) = state.blocks.get_mut(&block_id) {
        b.tab_id = shelf_tab_id.clone();
    }
    let workspace = state.workspaces.get_mut(&workspace_id).expect("checked above");
    workspace.pin_shelf_tab_id = Some(shelf_tab_id.clone());
    workspace.pins.push(pin);
    let pins = workspace.pins.clone();
    let version = state.bump_version();
    vec![Event::BlockPinned {
        workspace_id,
        block_id,
        src_tab_id,
        shelf_tab_id,
        shelf_created,
        shelf_name: if shelf_created { SHELF_NAME.into() } else { String::new() },
        pins,
        version,
    }]
}

/// Move `block_id` from the shelf into `dst_tab_id` (at `dst_index`, clamped) and drop its pin. Refused when the
/// pane is not pinned or the tab is not one of the workspace's tabs in the strip.
pub(super) fn handle_unpin_block(state: &mut State, workspace_id: String, block_id: String, dst_tab_id: String, dst_index: u32) -> Vec<Event> {
    let Some(workspace) = state.workspaces.get(&workspace_id) else {
        return invalid_command(state, format!("UnpinBlock: workspace not found: {workspace_id}"));
    };
    let Some(shelf_tab_id) = workspace.pin_shelf_tab_id.clone().filter(|_| workspace.pins.iter().any(|p| p.block_id == block_id)) else {
        return invalid_command(state, format!("UnpinBlock: that pane is not pinned: {block_id}"));
    };
    if !workspace.tab_ids.contains(&dst_tab_id) {
        return invalid_command(state, format!("UnpinBlock: tab {dst_tab_id} is not a tab of workspace {workspace_id}"));
    }
    if let Some(shelf) = state.tabs.get_mut(&shelf_tab_id) {
        shelf.block_ids.retain(|b| b != &block_id);
    }
    let dst = state.tabs.get_mut(&dst_tab_id).expect("a tab of the workspace is in state.tabs");
    let at = (dst_index as usize).min(dst.block_ids.len());
    dst.block_ids.insert(at, block_id.clone());
    if let Some(b) = state.blocks.get_mut(&block_id) {
        b.tab_id = dst_tab_id.clone();
    }
    let workspace = state.workspaces.get_mut(&workspace_id).expect("checked above");
    workspace.pins.retain(|p| p.block_id != block_id);
    let pins = workspace.pins.clone();
    let version = state.bump_version();
    vec![Event::BlockUnpinned { workspace_id, block_id, shelf_tab_id, dst_tab_id, dst_index: at as u32, pins, version }]
}

/// Move the pin band to `edge` and/or change its thickness (`block_id` names a pane in it). A change to nothing is a
/// no-op.
pub(super) fn handle_set_pin(state: &mut State, workspace_id: String, block_id: String, edge: PinEdge, size: f64) -> Vec<Event> {
    let Some(workspace) = state.workspaces.get(&workspace_id) else {
        return invalid_command(state, format!("SetPin: workspace not found: {workspace_id}"));
    };
    if !workspace.pins.iter().any(|p| p.block_id == block_id) {
        return invalid_command(state, format!("SetPin: that pane is not pinned: {block_id}"));
    }
    let size = clamp_size(size);
    let mut pins = workspace.pins.clone();
    pins.iter_mut().for_each(|p| (p.edge, p.size) = (edge, size));
    if pins == workspace.pins {
        return Vec::new();
    }
    if let Some(reason) = axis_over_limit(&pins) {
        return invalid_command(state, format!("SetPin: {reason}"));
    }
    state.workspaces.get_mut(&workspace_id).expect("checked above").pins = pins.clone();
    let version = state.bump_version();
    vec![Event::PinsChanged { workspace_id, pins, version }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reducer::test_support::*;
    use crate::reducer::update;
    use agentmux_common::ipc::Command;

    /// A workspace "w" with tabs "t1" and "t2"; "t1" holds blocks "a", "b", "c"; "t2" holds "d".
    fn seeded() -> State {
        let mut state = State::default();
        update(&mut state, Command::CreateWorkspace { name: "w".into() }, &ctx_with_id("w"));
        for t in ["t1", "t2"] {
            update(&mut state, Command::CreateTab { workspace_id: "w".into(), name: t.into() }, &ctx_with_id(t));
        }
        for (tab, blocks) in [("t1", ["a", "b", "c"].as_slice()), ("t2", ["d"].as_slice())] {
            for b in blocks {
                update(&mut state, Command::CreateBlock { tab_id: tab.into(), meta: serde_json::Value::Null }, &ctx_with_id(b));
            }
        }
        state
    }

    fn pin(state: &mut State, id: &str, tab: &str, edge: PinEdge, size: f64, shelf: &str) -> Vec<Event> {
        let cmd = Command::PinBlock { workspace_id: "w".into(), block_id: id.into(), src_tab_id: tab.into(), edge, size };
        update(state, cmd, &ctx_with_id(shelf))
    }

    fn unpin(state: &mut State, id: &str, tab: &str) -> Vec<Event> {
        update(state, Command::UnpinBlock { workspace_id: "w".into(), block_id: id.into(), dst_tab_id: tab.into(), dst_index: u32::MAX }, &ctx(1))
    }

    #[test]
    fn pinning_moves_the_block_to_the_shelf_and_keeps_both_tabs() {
        let mut state = seeded();
        let events = pin(&mut state, "a", "t1", PinEdge::Left, 0.3, "shelf");
        let [Event::BlockPinned { shelf_tab_id, shelf_created, pins, .. }] = events.as_slice() else { panic!("{events:?}") };
        assert_eq!((shelf_tab_id.as_str(), *shelf_created), ("shelf", true));
        assert_eq!(pins.len(), 1);
        assert_eq!(state.blocks["a"].tab_id, "shelf");
        assert_eq!(state.tabs["shelf"].block_ids, vec!["a".to_string()]);
        assert_eq!(state.tabs["t1"].block_ids, vec!["b".to_string(), "c".to_string()]);
        assert_eq!(state.workspaces["w"].tab_ids, vec!["t1".to_string(), "t2".to_string()], "the shelf is never in the strip");
        assert_eq!(state.workspaces["w"].pin_shelf_tab_id.as_deref(), Some("shelf"));
    }

    #[test]
    fn pinning_a_tabs_only_pane_leaves_the_tab_standing() {
        let mut state = seeded();
        pin(&mut state, "d", "t2", PinEdge::Right, 0.3, "shelf");
        assert!(state.tabs["t2"].block_ids.is_empty());
        assert_eq!(state.workspaces["w"].tab_ids.len(), 2);
    }

    #[test]
    fn the_second_pin_reuses_the_shelf() {
        let mut state = seeded();
        pin(&mut state, "a", "t1", PinEdge::Left, 0.2, "shelf");
        let events = pin(&mut state, "d", "t2", PinEdge::Top, 0.2, "never-used");
        let [Event::BlockPinned { shelf_tab_id, shelf_created, .. }] = events.as_slice() else { panic!("{events:?}") };
        assert_eq!((shelf_tab_id.as_str(), *shelf_created), ("shelf", false));
        assert!(!state.tabs.contains_key("never-used"));
        assert_eq!(state.tabs["shelf"].block_ids, vec!["a".to_string(), "d".to_string()]);
    }

    #[test]
    fn a_pane_is_pinned_once_and_a_band_holds_three() {
        let mut state = seeded();
        pin(&mut state, "a", "t1", PinEdge::Left, 0.3, "shelf");
        assert!(matches!(pin(&mut state, "a", "t1", PinEdge::Top, 0.2, "x").as_slice(), [Event::Error { .. }]), "its block is in the shelf now");
        assert!(matches!(pin(&mut state, "b", "t1", PinEdge::Top, 0.2, "x").as_slice(), [Event::BlockPinned { .. }]));
        assert!(matches!(pin(&mut state, "c", "t1", PinEdge::Top, 0.2, "x").as_slice(), [Event::BlockPinned { .. }]));
        assert!(matches!(pin(&mut state, "d", "t2", PinEdge::Top, 0.2, "x").as_slice(), [Event::Error { .. }]), "a fourth pin");
        assert_eq!(state.blocks["d"].tab_id, "t2", "a refusal changes nothing");
    }

    #[test]
    fn a_pane_pinned_later_joins_the_band_whatever_edge_it_names() {
        let mut state = seeded();
        pin(&mut state, "a", "t1", PinEdge::Left, 0.3, "shelf");
        let events = pin(&mut state, "b", "t1", PinEdge::Bottom, 0.1, "x");
        let [Event::BlockPinned { pins, .. }] = events.as_slice() else { panic!("{events:?}") };
        assert_eq!(pins.iter().map(|p| (p.edge, p.size)).collect::<Vec<_>>(), vec![(PinEdge::Left, 0.3), (PinEdge::Left, 0.3)]);
        assert_eq!(pins[1].order, 1);
    }

    #[test]
    fn a_stale_source_tab_is_refused() {
        let mut state = seeded();
        assert!(matches!(pin(&mut state, "a", "t2", PinEdge::Left, 0.3, "shelf").as_slice(), [Event::Error { .. }]));
        assert!(!state.tabs.contains_key("shelf"), "no shelf is made for a refused pin");
    }

    #[test]
    fn the_shelf_is_not_a_source_tab() {
        let mut state = seeded();
        pin(&mut state, "a", "t1", PinEdge::Left, 0.3, "shelf");
        assert!(matches!(pin(&mut state, "a", "shelf", PinEdge::Top, 0.2, "x").as_slice(), [Event::Error { .. }]));
    }

    #[test]
    fn the_example_pin_move_unpin_in_another_tab() {
        let mut state = seeded();
        pin(&mut state, "a", "t1", PinEdge::Left, 0.3, "shelf");
        let events = unpin(&mut state, "a", "t2");
        let [Event::BlockUnpinned { dst_tab_id, dst_index, pins, .. }] = events.as_slice() else { panic!("{events:?}") };
        assert_eq!((dst_tab_id.as_str(), *dst_index), ("t2", 1));
        assert!(pins.is_empty());
        assert_eq!(state.blocks["a"].tab_id, "t2");
        assert_eq!(state.tabs["t2"].block_ids, vec!["d".to_string(), "a".to_string()]);
        assert!(state.tabs["shelf"].block_ids.is_empty());
        assert!(state.tabs["t1"].block_ids.iter().all(|b| b != "a"), "its earlier tab is forgotten");
        assert!(state.workspaces["w"].pins.is_empty());
    }

    #[test]
    fn unpinning_needs_a_pin_and_a_tab_of_the_strip() {
        let mut state = seeded();
        assert!(matches!(unpin(&mut state, "a", "t2").as_slice(), [Event::Error { .. }]), "never pinned");
        pin(&mut state, "a", "t1", PinEdge::Left, 0.3, "shelf");
        assert!(matches!(unpin(&mut state, "a", "shelf").as_slice(), [Event::Error { .. }]), "the shelf is not a destination");
        assert!(matches!(unpin(&mut state, "a", "gone").as_slice(), [Event::Error { .. }]));
        assert_eq!(state.blocks["a"].tab_id, "shelf", "a refusal changes nothing");
    }

    #[test]
    fn set_pin_moves_and_resizes_the_whole_band() {
        let mut state = seeded();
        pin(&mut state, "a", "t1", PinEdge::Left, 0.2, "shelf");
        pin(&mut state, "b", "t1", PinEdge::Left, 0.2, "x");
        let set = |state: &mut State, block: &str, edge, size| {
            update(state, Command::SetPin { workspace_id: "w".into(), block_id: block.into(), edge, size }, &ctx(1))
        };
        assert!(matches!(set(&mut state, "a", PinEdge::Left, 0.2).as_slice(), []), "no change");
        assert!(matches!(set(&mut state, "gone", PinEdge::Top, 0.4).as_slice(), [Event::Error { .. }]), "not pinned");
        assert!(matches!(set(&mut state, "a", PinEdge::Top, 0.4).as_slice(), [Event::PinsChanged { .. }]));
        let pins = &state.workspaces["w"].pins;
        assert!(pins.iter().all(|p| (p.edge, p.size) == (PinEdge::Top, 0.4)), "both panes follow the band");
        assert_eq!(pins.iter().map(|p| p.order).collect::<Vec<_>>(), vec![0, 1]);
        set(&mut state, "b", PinEdge::Top, 0.9);
        assert!(state.workspaces["w"].pins.iter().all(|p| p.size == 0.5), "the band is never thicker than half");
    }

    #[test]
    fn closing_or_parking_a_pinned_pane_takes_its_pin_with_it() {
        for park in [false, true] {
            let mut state = seeded();
            pin(&mut state, "a", "t1", PinEdge::Left, 0.3, "shelf");
            pin(&mut state, "b", "t1", PinEdge::Left, 0.3, "x");
            let cmd = if park {
                Command::ParkBlock { tab_id: "shelf".into(), block_id: "a".into() }
            } else {
                Command::DeleteBlock { tab_id: "shelf".into(), block_id: "a".into() }
            };
            let events = update(&mut state, cmd, &ctx(1));
            let Some(Event::PinsChanged { pins, .. }) = events.last() else { panic!("{events:?}") };
            assert_eq!(pins.iter().map(|p| p.block_id.as_str()).collect::<Vec<_>>(), vec!["b"], "park={park}");
            assert_eq!(state.workspaces["w"].pins.len(), 1);
            // The freed room can be used.
            assert!(matches!(pin(&mut state, "c", "t1", PinEdge::Left, 0.3, "x").as_slice(), [Event::BlockPinned { .. }]));
        }
    }

    #[test]
    fn a_pinned_pane_does_not_move_by_the_tab_commands() {
        let mut state = seeded();
        pin(&mut state, "a", "t1", PinEdge::Left, 0.3, "shelf");
        let out = update(&mut state, Command::MoveBlock { block_id: "a".into(), src_tab_id: "shelf".into(), dst_tab_id: "t2".into(), dst_index: 0 }, &ctx(1));
        assert!(matches!(out.as_slice(), [Event::Error { .. }]));
        let into = update(&mut state, Command::MoveBlock { block_id: "d".into(), src_tab_id: "t2".into(), dst_tab_id: "shelf".into(), dst_index: 0 }, &ctx(1));
        assert!(matches!(into.as_slice(), [Event::Error { .. }]), "nor into the shelf");
        assert_eq!(state.blocks["a"].tab_id, "shelf");
    }

    #[test]
    fn deleting_the_workspace_takes_the_shelf_and_its_blocks() {
        let mut state = seeded();
        pin(&mut state, "a", "t1", PinEdge::Left, 0.3, "shelf");
        let events = update(&mut state, Command::DeleteWorkspace { workspace_id: "w".into(), force: true }, &ctx(1));
        let Some(Event::WorkspaceDeleted { block_ids, .. }) = events.first() else { panic!("{events:?}") };
        assert!(block_ids.contains(&"a".to_string()), "the pinned pane is closed with the workspace");
        assert!(!state.tabs.contains_key("shelf") && !state.blocks.contains_key("a"));
    }
}

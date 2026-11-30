// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use agentmux_common::ipc::Event;

use crate::state::State;


use crate::state::BlockRecord;

use super::invalid_command;

/// Phase E.3 — create a block with the caller-minted `block_id`
/// (`Ctx::new_id`) inside a tab. Refuses (non-fatal `Event::Error`) a
/// missing tab or an id already in use. On success: appends to the tab's
/// `block_ids`, inserts into `state.blocks`, emits `Event::BlockCreated`.
pub(super) fn create_block_with_id(
    state: &mut State,
    tab_id: String,
    block_id: String,
    meta: serde_json::Value,
) -> Vec<Event> {
    if state.blocks.contains_key(&block_id) {
        return invalid_command(state, format!("CreateBlock: id already in use: {}", block_id));
    }
    if !state.tabs.contains_key(&tab_id) {
        return invalid_command(state, format!("CreateBlock: tab not found: {}", tab_id));
    }
    state.blocks.insert(
        block_id.clone(),
        BlockRecord {
            block_id: block_id.clone(),
            tab_id: tab_id.clone(),
        },
    );
    let tab = state.tabs.get_mut(&tab_id).expect("checked");
    tab.block_ids.push(block_id.clone());
    let v = state.bump_version();
    vec![Event::BlockCreated {
        tab_id,
        block_id,
        meta,
        version: v,
    }]
}

/// Phase E.3 — delete a block from a tab. Idempotent: deleting a
/// missing tab or missing block is a silent no-op.
pub(super) fn handle_delete_block(state: &mut State, tab_id: String, block_id: String) -> Vec<Event> {
    let pinned = (tab_id.clone(), block_id.clone());
    let mut events = delete_block(state, tab_id, block_id);
    // A pinned pane that is closed is no longer pinned.
    if !events.is_empty() {
        events.extend(super::pin::forget_pin(state, &pinned.0, &pinned.1));
    }
    events
}

fn delete_block(state: &mut State, tab_id: String, block_id: String) -> Vec<Event> {
    // A parked block is in no tab, so it is deleted with an empty `tab_id` (an agent's delete).
    // Any other block with no tab, or a tab-less delete of a block that has one, is not this.
    if tab_id.is_empty() {
        if !state.blocks.get(&block_id).is_some_and(|b| b.tab_id.is_empty()) {
            return Vec::new();
        }
        state.blocks.remove(&block_id);
        let v = state.bump_version();
        return vec![Event::BlockDeleted { tab_id, block_id, version: v }];
    }
    let Some(tab) = state.tabs.get_mut(&tab_id) else {
        return Vec::new();
    };
    let Some(pos) = tab.block_ids.iter().position(|b| b == &block_id) else {
        return Vec::new();
    };
    tab.block_ids.remove(pos);
    state.blocks.remove(&block_id);
    let v = state.bump_version();
    vec![Event::BlockDeleted {
        tab_id,
        block_id,
        version: v,
    }]
}

/// Phase E.5.5 — move a block from `src_tab_id` to `dst_tab_id` at
/// `dst_index` (clamped). Updates `block.tab_id`. Cross-tab moves
/// AND intra-tab repositioning both go through this command (the
/// caller specifies the destination index regardless).
///
/// Errors when source / dest tab missing, block missing, or
/// `block.tab_id != src_tab_id`.
pub(super) fn handle_move_block(
    state: &mut State,
    block_id: String,
    src_tab_id: String,
    dst_tab_id: String,
    dst_index: u32,
) -> Vec<Event> {
    let validation_error: Option<String> = {
        if !state.tabs.contains_key(&src_tab_id) {
            Some(format!("MoveBlock: src tab not found: {}", src_tab_id))
        } else if !state.tabs.contains_key(&dst_tab_id) {
            Some(format!("MoveBlock: dst tab not found: {}", dst_tab_id))
        } else {
            match state.blocks.get(&block_id) {
                None => Some(format!("MoveBlock: block not found: {}", block_id)),
                Some(block) if block.tab_id != src_tab_id => Some(format!(
                    "MoveBlock: block {} belongs to tab {}, not {}",
                    block_id, block.tab_id, src_tab_id
                )),
                _ => None,
            }
        }
    };
    if let Some(message) = validation_error {
        return invalid_command(state, message);
    }
    if super::pin::is_shelf(state, &src_tab_id) || super::pin::is_shelf(state, &dst_tab_id) {
        return invalid_command(state, "MoveBlock: a pinned pane moves with PinBlock and UnpinBlock");
    }

    // Special-case intra-tab move: remove and re-insert in the same
    // tab. The clamp is computed AFTER the removal so dst_index
    // refers to the post-removal list (matches the spec's "position
    // in dst.tab_ids AFTER insertion" semantics for cross-tab moves).
    let final_dst_index: u32 = if src_tab_id == dst_tab_id {
        let tab = state.tabs.get_mut(&src_tab_id).expect("checked");
        tab.block_ids.retain(|id| id != &block_id);
        let clamped = (dst_index as usize).min(tab.block_ids.len());
        tab.block_ids.insert(clamped, block_id.clone());
        clamped as u32
    } else {
        // Remove from src.
        state
            .tabs
            .get_mut(&src_tab_id)
            .expect("checked")
            .block_ids
            .retain(|id| id != &block_id);
        // Insert into dst.
        let dst = state.tabs.get_mut(&dst_tab_id).expect("checked");
        let clamped = (dst_index as usize).min(dst.block_ids.len());
        dst.block_ids.insert(clamped, block_id.clone());
        // Update parent.
        state.blocks.get_mut(&block_id).expect("checked").tab_id = dst_tab_id.clone();
        clamped as u32
    };

    let v = state.bump_version();
    vec![Event::BlockMoved {
        block_id,
        src_tab_id,
        dst_tab_id,
        dst_index: final_dst_index,
        version: v,
    }]
}

/// Take a block out of `tab_id` and keep it: it leaves the tab's `block_ids`, stays in
/// `state.blocks` with an empty `tab_id` (parked), and nothing is deleted. Idempotent: a
/// missing tab, or a block that is not in that tab, is a silent no-op.
pub(super) fn handle_park_block(state: &mut State, tab_id: String, block_id: String) -> Vec<Event> {
    let mut events = park_block(state, tab_id.clone(), block_id.clone());
    // A pinned pane that is parked is no longer pinned.
    if !events.is_empty() {
        events.extend(super::pin::forget_pin(state, &tab_id, &block_id));
    }
    events
}

fn park_block(state: &mut State, tab_id: String, block_id: String) -> Vec<Event> {
    let Some(tab) = state.tabs.get_mut(&tab_id) else {
        return Vec::new();
    };
    let Some(pos) = tab.block_ids.iter().position(|b| b == &block_id) else {
        return Vec::new();
    };
    tab.block_ids.remove(pos);
    if let Some(block) = state.blocks.get_mut(&block_id) {
        block.tab_id = String::new();
    }
    let v = state.bump_version();
    vec![Event::BlockParked { tab_id, block_id, version: v }]
}

/// Put a parked block into `dst_tab_id` at `dst_index` (clamped). Errors when the tab or the
/// block is missing, or the block is in a tab already (move it with `MoveBlock`).
pub(super) fn handle_attach_block(state: &mut State, block_id: String, dst_tab_id: String, dst_index: u32) -> Vec<Event> {
    let error = if !state.tabs.contains_key(&dst_tab_id) {
        Some(format!("AttachBlock: dst tab not found: {}", dst_tab_id))
    } else {
        match state.blocks.get(&block_id) {
            None => Some(format!("AttachBlock: block not found: {}", block_id)),
            Some(block) if !block.tab_id.is_empty() => {
                Some(format!("AttachBlock: block {} is in tab {}, not parked", block_id, block.tab_id))
            }
            _ => None,
        }
    };
    if let Some(message) = error {
        return invalid_command(state, message);
    }
    let dst = state.tabs.get_mut(&dst_tab_id).expect("checked");
    let at = (dst_index as usize).min(dst.block_ids.len());
    dst.block_ids.insert(at, block_id.clone());
    state.blocks.get_mut(&block_id).expect("checked").tab_id = dst_tab_id.clone();
    let v = state.bump_version();
    vec![Event::BlockAttached { block_id, dst_tab_id, dst_index: at as u32, version: v }]
}

/// Phase E.5.3 — pass-through for block meta updates. Same shape.
pub(super) fn handle_update_block_meta(
    state: &mut State,
    block_id: String,
    meta_patch: serde_json::Value,
) -> Vec<Event> {
    if !state.blocks.contains_key(&block_id) {
        return invalid_command(state, format!("UpdateBlockMeta: block not found: {}", block_id));
    }
    let v = state.bump_version();
    vec![Event::BlockMetaUpdated {
        block_id,
        meta_patch,
        version: v,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reducer::test_support::*;
    use crate::reducer::update;
    use agentmux_common::ipc::Command;

    #[test]
    fn create_block_validates_tab_exists() {
        let mut state = State::default();
        let events = update(
            &mut state,
            Command::CreateBlock { tab_id: "no-such-tab".into(), meta: serde_json::Value::Null },
            &ctx(1),
        );
        assert!(matches!(&events[0], Event::Error { .. }));
        assert!(state.blocks.is_empty());
    }

    #[test]
    fn create_block_appends_to_tab_block_ids() {
        let mut state = State::default();
        let ws_id = create_workspace(&mut state, "w");
        let tab_id = create_tab(&mut state, &ws_id, "t");
        let events = update(
            &mut state,
            Command::CreateBlock { tab_id: tab_id.clone(), meta: serde_json::Value::Null },
            &ctx(2),
        );
        assert!(matches!(&events[0], Event::BlockCreated { .. }));
        let block_id = match &events[0] {
            Event::BlockCreated { block_id, .. } => block_id.clone(),
            _ => panic!(),
        };
        assert_eq!(state.tabs[&tab_id].block_ids, vec![block_id.clone()]);
        assert_eq!(state.blocks[&block_id].tab_id, tab_id);
    }

    #[test]
    fn delete_block_removes_from_state_and_tab() {
        let mut state = State::default();
        let ws_id = create_workspace(&mut state, "w");
        let tab_id = create_tab(&mut state, &ws_id, "t");
        let _ = update(
            &mut state,
            Command::CreateBlock { tab_id: tab_id.clone(), meta: serde_json::Value::Null },
            &ctx(2),
        );
        let block_id = state.tabs[&tab_id].block_ids[0].clone();
        let events = update(
            &mut state,
            Command::DeleteBlock {
                tab_id: tab_id.clone(),
                block_id: block_id.clone(),
            },
            &ctx(3),
        );
        assert!(matches!(&events[0], Event::BlockDeleted { .. }));
        assert!(!state.blocks.contains_key(&block_id));
        assert!(state.tabs[&tab_id].block_ids.is_empty());
    }

    #[test]
    fn delete_block_unknown_silent_no_op() {
        let mut state = State::default();
        let ws_id = create_workspace(&mut state, "w");
        let tab_id = create_tab(&mut state, &ws_id, "t");
        let events = update(
            &mut state,
            Command::DeleteBlock {
                tab_id,
                block_id: "ghost".into(),
            },
            &ctx(2),
        );
        assert!(events.is_empty());
    }

    // ---- Phase E.5.5 — MoveBlock tests ----

    #[test]
    fn move_block_cross_tab_updates_lists_and_parent() {
        let mut state = State::default();
        let ws = create_workspace(&mut state, "w");
        let src_tab = create_tab(&mut state, &ws, "src");
        let dst_tab = create_tab(&mut state, &ws, "dst");
        let block = create_block(&mut state, &src_tab);
        let dst_existing = create_block(&mut state, &dst_tab);
        let events = update(
            &mut state,
            Command::MoveBlock {
                block_id: block.clone(),
                src_tab_id: src_tab.clone(),
                dst_tab_id: dst_tab.clone(),
                dst_index: 0,
            },
            &ctx(2),
        );
        assert!(matches!(&events[0], Event::BlockMoved { .. }));
        assert_eq!(state.tabs[&src_tab].block_ids, Vec::<String>::new());
        assert_eq!(state.tabs[&dst_tab].block_ids, vec![block.clone(), dst_existing]);
        assert_eq!(state.blocks[&block].tab_id, dst_tab);
    }

    #[test]
    fn park_keeps_the_block_in_state_but_in_no_tab() {
        let mut state = State::default();
        let ws = create_workspace(&mut state, "w");
        let tab = create_tab(&mut state, &ws, "t");
        let (keep, parked) = (create_block(&mut state, &tab), create_block(&mut state, &tab));
        let events = update(&mut state, Command::ParkBlock { tab_id: tab.clone(), block_id: parked.clone() }, &ctx(2));
        assert!(matches!(&events[0], Event::BlockParked { .. }));
        assert_eq!(state.tabs[&tab].block_ids, vec![keep]);
        assert_eq!(state.blocks[&parked].tab_id, "");
        // Again, and for a block or tab that is not there: nothing happens.
        assert!(update(&mut state, Command::ParkBlock { tab_id: tab.clone(), block_id: parked.clone() }, &ctx(3)).is_empty());
        assert!(update(&mut state, Command::ParkBlock { tab_id: "ghost".into(), block_id: parked }, &ctx(4)).is_empty());
    }

    #[test]
    fn a_parked_block_is_deleted_with_no_tab_and_no_other_block_is() {
        let mut state = State::default();
        let ws = create_workspace(&mut state, "w");
        let tab = create_tab(&mut state, &ws, "t");
        let (shown, parked) = (create_block(&mut state, &tab), create_block(&mut state, &tab));
        update(&mut state, Command::ParkBlock { tab_id: tab.clone(), block_id: parked.clone() }, &ctx(2));

        // A block that has a tab is not deleted by a tab-less delete.
        assert!(update(&mut state, Command::DeleteBlock { tab_id: String::new(), block_id: shown.clone() }, &ctx(3)).is_empty());
        assert!(state.blocks.contains_key(&shown));

        let events = update(&mut state, Command::DeleteBlock { tab_id: String::new(), block_id: parked.clone() }, &ctx(4));
        assert!(matches!(&events[..], [Event::BlockDeleted { tab_id, block_id, .. }] if tab_id.is_empty() && *block_id == parked));
        assert!(!state.blocks.contains_key(&parked));
        assert_eq!(state.tabs[&tab].block_ids, vec![shown], "the tab is untouched");
        assert!(update(&mut state, Command::DeleteBlock { tab_id: String::new(), block_id: parked }, &ctx(5)).is_empty(), "again: nothing");
    }

    #[test]
    fn attach_puts_a_parked_block_into_any_tab_at_a_clamped_index() {
        let mut state = State::default();
        let ws = create_workspace(&mut state, "w");
        let (src, dst) = (create_tab(&mut state, &ws, "src"), create_tab(&mut state, &ws, "dst"));
        let block = create_block(&mut state, &src);
        let first = create_block(&mut state, &dst);
        update(&mut state, Command::ParkBlock { tab_id: src.clone(), block_id: block.clone() }, &ctx(2));
        let events = update(&mut state, Command::AttachBlock { block_id: block.clone(), dst_tab_id: dst.clone(), dst_index: 99 }, &ctx(3));
        match &events[0] {
            Event::BlockAttached { dst_index, .. } => assert_eq!(*dst_index, 1),
            other => panic!("expected BlockAttached, got {:?}", other),
        }
        assert_eq!(state.tabs[&dst].block_ids, vec![first, block.clone()]);
        assert_eq!(state.blocks[&block].tab_id, dst);
        assert!(state.tabs[&src].block_ids.is_empty());
    }

    #[test]
    fn attach_refuses_a_block_that_is_in_a_tab_and_unknown_ids() {
        let mut state = State::default();
        let ws = create_workspace(&mut state, "w");
        let (a, b) = (create_tab(&mut state, &ws, "a"), create_tab(&mut state, &ws, "b"));
        let block = create_block(&mut state, &a);
        let attach = |block_id: &str, tab: &str| Command::AttachBlock { block_id: block_id.into(), dst_tab_id: tab.into(), dst_index: 0 };
        let events = update(&mut state, attach(&block, &b), &ctx(2));
        assert!(matches!(&events[0], Event::Error { message, .. } if message.contains("not parked")), "{events:?}");
        assert!(matches!(&update(&mut state, attach("ghost", &b), &ctx(3))[0], Event::Error { .. }));
        assert!(matches!(&update(&mut state, attach(&block, "ghost"), &ctx(4))[0], Event::Error { .. }));
        assert_eq!(state.tabs[&a].block_ids, vec![block]);
        assert!(state.tabs[&b].block_ids.is_empty());
    }

    #[test]
    fn move_block_intra_tab_repositions() {
        let mut state = State::default();
        let ws = create_workspace(&mut state, "w");
        let tab = create_tab(&mut state, &ws, "t");
        let b1 = create_block(&mut state, &tab);
        let b2 = create_block(&mut state, &tab);
        let b3 = create_block(&mut state, &tab);
        // Move b1 to position 2 (end after removal).
        let events = update(
            &mut state,
            Command::MoveBlock {
                block_id: b1.clone(),
                src_tab_id: tab.clone(),
                dst_tab_id: tab.clone(),
                dst_index: 2,
            },
            &ctx(2),
        );
        match &events[0] {
            Event::BlockMoved { dst_index, .. } => assert_eq!(*dst_index, 2),
            other => panic!("expected BlockMoved, got {:?}", other),
        }
        assert_eq!(state.tabs[&tab].block_ids, vec![b2, b3, b1]);
    }

    #[test]
    fn move_block_rejects_unknown_src_or_dst_or_block() {
        let mut state = State::default();
        let ws = create_workspace(&mut state, "w");
        let tab = create_tab(&mut state, &ws, "t");
        let other_tab = create_tab(&mut state, &ws, "other");
        let block = create_block(&mut state, &tab);

        let events = update(
            &mut state,
            Command::MoveBlock {
                block_id: block.clone(),
                src_tab_id: "ghost-src".into(),
                dst_tab_id: other_tab.clone(),
                dst_index: 0,
            },
            &ctx(2),
        );
        assert!(matches!(&events[0], Event::Error { .. }));

        let events = update(
            &mut state,
            Command::MoveBlock {
                block_id: block.clone(),
                src_tab_id: tab.clone(),
                dst_tab_id: "ghost-dst".into(),
                dst_index: 0,
            },
            &ctx(3),
        );
        assert!(matches!(&events[0], Event::Error { .. }));

        let events = update(
            &mut state,
            Command::MoveBlock {
                block_id: "ghost-block".into(),
                src_tab_id: tab,
                dst_tab_id: other_tab,
                dst_index: 0,
            },
            &ctx(4),
        );
        assert!(matches!(&events[0], Event::Error { .. }));
    }

    #[test]
    fn move_block_rejects_when_block_belongs_to_different_tab() {
        let mut state = State::default();
        let ws = create_workspace(&mut state, "w");
        let real_src = create_tab(&mut state, &ws, "real");
        let other = create_tab(&mut state, &ws, "other");
        let dst = create_tab(&mut state, &ws, "dst");
        let block = create_block(&mut state, &real_src);
        let events = update(
            &mut state,
            Command::MoveBlock {
                block_id: block,
                src_tab_id: other,
                dst_tab_id: dst,
                dst_index: 0,
            },
            &ctx(2),
        );
        match &events[0] {
            Event::Error { message, .. } => {
                assert!(message.contains("belongs to tab"), "got: {}", message);
            }
            other => panic!("expected Error, got {:?}", other),
        }
    }

    #[test]
    fn create_block_takes_its_id_from_ctx() {
        let mut state = State::default();
        let ws = create_workspace(&mut state, "w");
        let tab = create_tab(&mut state, &ws, "t");
        let events = update(
            &mut state,
            Command::CreateBlock { tab_id: tab.clone(), meta: serde_json::Value::Null },
            &ctx_with_id("block-fixed"),
        );
        assert!(matches!(&events[0], Event::BlockCreated { block_id, .. } if block_id == "block-fixed"));
        assert_eq!(state.tabs[&tab].block_ids, vec!["block-fixed".to_string()]);
    }

    #[test]
    fn create_block_refuses_an_id_in_use() {
        let mut state = State::default();
        let ws = create_workspace(&mut state, "w");
        let tab = create_tab(&mut state, &ws, "t");
        let cmd = || Command::CreateBlock { tab_id: tab.clone(), meta: serde_json::Value::Null };
        update(&mut state, cmd(), &ctx_with_id("dup"));
        let events = update(&mut state, cmd(), &ctx_with_id("dup"));
        assert!(matches!(&events[..], [Event::Error { message, .. }] if message.contains("already in use")));
        assert_eq!(state.tabs[&tab].block_ids, vec!["dup".to_string()]);
    }

    #[test]
    fn update_block_meta_passes_patch_through_without_touching_state() {
        let mut state = State::default();
        let ws = create_workspace(&mut state, "w");
        let tab = create_tab(&mut state, &ws, "t");
        let block = create_block(&mut state, &tab);
        let before = state.blocks[&block].clone();
        let patch = serde_json::json!({ "view": "term" });
        let events = update(
            &mut state,
            Command::UpdateBlockMeta { block_id: block.clone(), meta_patch: patch.clone() },
            &ctx(1),
        );
        assert!(matches!(
            &events[..],
            [Event::BlockMetaUpdated { block_id, meta_patch, .. }] if *block_id == block && *meta_patch == patch
        ));
        assert_eq!(state.blocks[&block], before);
    }

    #[test]
    fn update_meta_of_unknown_block_errors() {
        let mut state = State::default();
        let events = update(
            &mut state,
            Command::UpdateBlockMeta { block_id: "ghost".into(), meta_patch: serde_json::json!({}) },
            &ctx(1),
        );
        assert!(matches!(
            &events[..],
            [Event::Error { code: agentmux_common::ipc::ErrorCode::InvalidCommand, message, .. }]
                if message.contains("UpdateBlockMeta")
        ));
    }
}

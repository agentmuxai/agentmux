// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where a tab sits in its workspace's persisted list: `TabReordered`, and the destination of `TabMoved`.
//!
//! The reducer's index counts every tab of the workspace. A workspace row can still carry tabs in the
//! legacy `pinnedtabids`: pinning is gone, but a fresh store's first tab is created there
//! (`wcore::ensure_initial_data`). Boot lists those first in the reducer's `tab_ids`
//! (`persist::bootstrap`) and the UI draws them first. An index applied to `tabids` alone is then one
//! place late for each of them, so a dragged tab landed one place after the gap it was dropped on. The
//! pinned tabs are folded into `tabids` before a tab is placed by index, as `TabsReorderedBulk` folds
//! them.

use crate::backend::obj::Workspace;
use crate::backend::storage::store::Store;

/// Fold the legacy `pinnedtabids` into the front of `tabids`, the order boot gives the reducer.
/// True when there were any.
pub(super) fn fold_pinned_into_tabids(ws: &mut Workspace) -> bool {
    if ws.pinnedtabids.is_empty() {
        return false;
    }
    let mut merged = std::mem::take(&mut ws.pinnedtabids);
    for id in std::mem::take(&mut ws.tabids) {
        if !merged.contains(&id) {
            merged.push(id);
        }
    }
    ws.tabids = merged;
    true
}

/// `TabReordered`: the tab goes to `new_index` among the workspace's tabs, clamped to the last place.
/// A tab the workspace does not list is left alone, so a second delivery changes nothing.
pub(super) fn apply_tab_reordered(
    mstore: &Store,
    workspace_id: &str,
    tab_id: &str,
    new_index: u32,
) -> Result<(), Box<dyn std::error::Error>> {
    let Some(mut ws) = mstore.get::<Workspace>(workspace_id)? else {
        return Ok(());
    };
    let mut changed = fold_pinned_into_tabids(&mut ws);
    if let Some(current_pos) = ws.tabids.iter().position(|t| t == tab_id) {
        let target = (new_index as usize).min(ws.tabids.len().saturating_sub(1));
        if current_pos != target {
            let id = ws.tabids.remove(current_pos);
            ws.tabids.insert(target, id);
            changed = true;
        }
    }
    if changed {
        mstore.update(&mut ws)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::wcore;
    use crate::persist_subscriber::apply_event_to_mstore;
    use agentmux_common::ipc::Event;

    /// A workspace as a fresh store has it: the first tab in the legacy pinned list, `more` tabs in
    /// `tabids`. Returns its id and the tab ids in the order they are shown.
    fn fresh_workspace(s: &Store, more: usize) -> (String, Vec<String>) {
        let ws = wcore::create_workspace(s, "W").unwrap();
        let mut ids = vec![wcore::create_tab_with_opts(s, &ws.oid, "first", true).unwrap().oid];
        for i in 0..more {
            ids.push(wcore::create_tab_with_opts(s, &ws.oid, &format!("t{i}"), false).unwrap().oid);
        }
        let row = s.get::<Workspace>(&ws.oid).unwrap().unwrap();
        assert_eq!(row.pinnedtabids, ids[..1].to_vec(), "the first tab is a legacy pinned one");
        (ws.oid, ids)
    }

    /// The workspace's tabs in the order boot gives the reducer and the UI draws: pinned first.
    fn shown(s: &Store, ws_id: &str) -> Vec<String> {
        let ws = s.get::<Workspace>(ws_id).unwrap().unwrap();
        ws.pinnedtabids.iter().chain(ws.tabids.iter()).cloned().collect()
    }

    fn reorder(s: &Store, ws_id: &str, tab_id: &str, new_index: u32) {
        let event = Event::TabReordered { workspace_id: ws_id.into(), tab_id: tab_id.into(), new_index, version: 9 };
        apply_event_to_mstore(&event, s).unwrap();
    }

    /// The order `ids` has after the tab at `from` is taken out and put back at `to`.
    fn moved(ids: &[String], from: usize, to: usize) -> Vec<String> {
        let mut out = ids.to_vec();
        let id = out.remove(from);
        out.insert(to, id);
        out
    }

    /// The reported case: a tab dragged forward past two tabs landed one place after the gap.
    #[test]
    fn a_tab_moved_forward_lands_at_the_index_when_the_first_tab_is_a_legacy_pinned_one() {
        let s = Store::open_in_memory().unwrap();
        let (ws, ids) = fresh_workspace(&s, 4);
        reorder(&s, &ws, &ids[1], 3);
        assert_eq!(shown(&s, &ws), moved(&ids, 1, 3));
    }

    #[test]
    fn a_tab_moved_backward_lands_at_the_index_when_the_first_tab_is_a_legacy_pinned_one() {
        let s = Store::open_in_memory().unwrap();
        let (ws, ids) = fresh_workspace(&s, 4);
        reorder(&s, &ws, &ids[4], 1);
        assert_eq!(shown(&s, &ws), moved(&ids, 4, 1));
    }

    #[test]
    fn the_legacy_pinned_tab_itself_moves_like_any_other() {
        let s = Store::open_in_memory().unwrap();
        let (ws, ids) = fresh_workspace(&s, 3);
        reorder(&s, &ws, &ids[0], 2);
        assert_eq!(shown(&s, &ws), moved(&ids, 0, 2));
    }

    /// One reorder leaves every tab in `tabids`, each once, so the next index needs no folding.
    #[test]
    fn a_reorder_folds_the_legacy_pinned_tabs_into_tabids() {
        let s = Store::open_in_memory().unwrap();
        let (ws, ids) = fresh_workspace(&s, 3);
        reorder(&s, &ws, &ids[3], 0);
        let row = s.get::<Workspace>(&ws).unwrap().unwrap();
        assert!(row.pinnedtabids.is_empty(), "pinnedtabids must be drained, was {:?}", row.pinnedtabids);
        assert_eq!(row.tabids, moved(&ids, 3, 0));
        reorder(&s, &ws, &ids[0], 3);
        assert_eq!(shown(&s, &ws), moved(&moved(&ids, 3, 0), 1, 3));
    }

    #[test]
    fn a_reorder_with_no_legacy_pinned_tab_is_as_before() {
        let s = Store::open_in_memory().unwrap();
        let ws = wcore::create_workspace(&s, "W").unwrap();
        let ids: Vec<String> =
            (0..3).map(|i| wcore::create_tab_with_opts(&s, &ws.oid, &format!("t{i}"), false).unwrap().oid).collect();
        reorder(&s, &ws.oid, &ids[2], 0);
        assert_eq!(shown(&s, &ws.oid), moved(&ids, 2, 0));
        // Past the end: the last place.
        reorder(&s, &ws.oid, &ids[2], 99);
        assert_eq!(shown(&s, &ws.oid), ids);
        // A tab the workspace does not list: nothing changes.
        reorder(&s, &ws.oid, "ghost", 1);
        assert_eq!(shown(&s, &ws.oid), ids);
    }

    /// A tab from another window dropped on the strip: its index counts the legacy pinned tab too.
    #[test]
    fn a_tab_moved_in_from_another_workspace_lands_at_the_index_when_the_first_tab_is_a_legacy_pinned_one() {
        let s = Store::open_in_memory().unwrap();
        let (dst, ids) = fresh_workspace(&s, 2);
        let src = wcore::create_workspace(&s, "Src").unwrap();
        let guest = wcore::create_tab_with_opts(&s, &src.oid, "guest", false).unwrap().oid;
        let stays = wcore::create_tab_with_opts(&s, &src.oid, "stays", false).unwrap().oid;
        let event = Event::TabMoved {
            tab_id: guest.clone(),
            src_workspace_id: src.oid.clone(),
            dst_workspace_id: dst.clone(),
            dst_index: 1,
            new_src_active_tab_id: Some(stays.clone()),
            new_dst_active_tab_id: Some(guest.clone()),
            version: 9,
        };
        apply_event_to_mstore(&event, &s).unwrap();
        assert_eq!(shown(&s, &dst), vec![ids[0].clone(), guest, ids[1].clone(), ids[2].clone()]);
        assert_eq!(shown(&s, &src.oid), vec![stays]);
    }
}

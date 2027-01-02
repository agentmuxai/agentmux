// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A floating pane is never a closed "Window". The host does not count its window as one, so a quit leaves its contents
//! with no window. At the next cold start they go back into a tab, or go when there is nothing of the person's in them.

use std::collections::HashSet;

use agentmux_common::{LayoutNode, LayoutNodeData};
use serde_json::{json, Value};

use super::redock_origin::{self, OriginRecord};
use crate::backend::obj::{meta_get_bool, meta_get_string, Block, LayoutState, Tab, Workspace};
use crate::backend::service::WebCallType;
use crate::backend::storage::store::Store;
use crate::server::AppState;

/// Views with nothing of the person's in them: an old floating pane of one of these goes.
const NOTHING_OF_THEIRS: [&str; 7] = ["", "kanban", "sysinfo", "tower", "help", "shortcuts", "swarm"];

/// A new floating pane made for an agent: mark its workspace as one, and keep on the pane which tab it left.
pub(crate) async fn note_floater(state: &AppState, block_id: &str, tab_id: &str, workspace_id: &str, floating_ws_id: &str) {
    super::pin::mark_floating_window(state, floating_ws_id).await;
    let rec = OriginRecord { tab_id: tab_id.to_string(), workspace_id: workspace_id.to_string(), ..Default::default() };
    redock_origin::store(state, &[block_id.to_string()], &rec).await;
}

/// A floating pane's contents: the workspace is marked, or, for one floated before agents' panes were marked, it is one
/// pane an agent opened or one kept on top, and no window's place was saved for it. Docked panes carry those keys too.
fn is_floaters(ws: &Workspace, blocks: &[Block], placed: bool) -> bool {
    let floated = |b: &Block| ["pane:openedbyagent", "pane:floating_ontop"].iter().any(|k| b.meta.get(*k).is_some_and(|v| !v.is_null()));
    meta_get_bool(&ws.meta, super::pin::FLOATING_WORKSPACE_META, false) || (!placed && matches!(blocks, [one] if floated(one)))
}

/// An agent's page is its own only while the record says it holds the pane: a Take over drops that.
fn disposable(block: &Block) -> bool {
    let view = meta_get_string(&block.meta, "view", "");
    NOTHING_OF_THEIRS.contains(&view.as_str()) || (view == "browser" && crate::server::pane_openers::opener_of(&block.oid).is_some())
}

/// The tab a left-over pane goes to: the one it left, if a window has it or will, else the tab shown in `main`.
fn home(store: &Store, block: &Block, main: &str, shown: &HashSet<String>) -> Option<(String, String)> {
    let origin = block.meta.get(redock_origin::META_KEY).and_then(|v| serde_json::from_value::<OriginRecord>(v.clone()).ok());
    if let Some(rec) = origin.filter(|rec| shown.contains(&rec.workspace_id)) {
        let has_tab = store.get::<Workspace>(&rec.workspace_id).ok().flatten().is_some_and(|ws| ws.tabids.contains(&rec.tab_id));
        if has_tab && store.get::<Tab>(&rec.tab_id).ok().flatten().is_some() {
            return Some((rec.tab_id, rec.workspace_id));
        }
    }
    let ws = store.get::<Workspace>(main).ok().flatten()?;
    let tab = Some(ws.activetabid).filter(|t| !t.is_empty()).or_else(|| ws.tabids.first().cloned())?;
    Some((tab, main.to_string()))
}

fn first_leaf(node: LayoutNode) -> Option<LayoutNodeData> {
    node.data.or_else(|| node.children.into_iter().find_map(first_leaf))
}

/// The panes of floating tab `tab_id` in the order its layout shows them, and the one on show.
fn stack_of(store: &Store, tab_id: &str, blocks: &[Block]) -> (Vec<String>, String) {
    let all: Vec<String> = blocks.iter().map(|b| b.oid.clone()).collect();
    let layout = store.get::<Tab>(tab_id).ok().flatten().and_then(|t| store.get::<LayoutState>(&t.layoutstate).ok().flatten());
    let leaf = layout.and_then(|l| l.rootnode).and_then(first_leaf).unwrap_or_default();
    let mut ids: Vec<String> = leaf.block_stack.iter().filter(|id| all.contains(id)).cloned().collect();
    ids.extend(all.iter().filter(|id| !leaf.block_stack.contains(id)).cloned());
    let on_show = if ids.contains(&leaf.block_id) { leaf.block_id } else { ids[0].clone() };
    (ids, on_show)
}

/// Dock the panes of `tab_id` in floating workspace `ws_id` as one pane of `target`, without taking the focus.
async fn dock(state: &AppState, ws_id: &str, tab_id: &str, blocks: &[Block], target: (String, String)) {
    let (ids, on_show) = stack_of(&state.mstore, tab_id, blocks);
    let (target_tab, target_ws) = target;
    // `RedockFloatingPane`: no drop target, not as a tab, all of the stack, not by the origin record, quietly.
    let args = vec![
        json!(ids[0]), json!(tab_id), json!(ws_id), json!(target_tab), json!(target_ws),
        Value::Null, Value::Null, json!(false), json!(ids), json!(on_show), json!(false), json!(true),
    ];
    let call = WebCallType { service: "window".to_string(), method: "RedockFloatingPane".to_string(), uicontext: None, args };
    let ret = super::tear_off::handle_redock_floating_pane(state, &call).await;
    if !ret.success {
        tracing::warn!(workspace_id = %ws_id, error = ?ret.error, "floating panes: couldn't dock a left-over one; it stays");
    }
}

/// Cold start, after the restore, with `main` the first window's workspace: every floating pane's contents no window
/// shows goes back into a tab. One already listed as a closed window is old, and goes if nothing in it is the person's.
/// One that can't be docked, or whose agents are parked, is left as it is. So is a background session, which no screen
/// shows: those the last run left close by themselves (`browser_session_close`).
pub(crate) async fn settle(state: &AppState, main: &str) {
    let store = &state.mstore;
    let mut shown = super::session_closed::open_workspaces(store);
    shown.extend(super::session_windows::waiting_workspaces(store));
    shown.insert(main.to_string());
    let elsewhere = super::session_closed::named_by_other_user_workspaces(store);
    let (mut docked, mut removed) = (0, 0);
    for ws in store.get_all::<Workspace>().unwrap_or_default() {
        let [tab_id] = ws.tabids.as_slice() else { continue };
        if shown.contains(&ws.oid) || elsewhere.contains(&ws.oid) || !ws.pinnedtabids.is_empty() {
            continue;
        }
        let blocks: Vec<Block> = super::window_close::store_block_ids(store, &ws.oid)
            .iter()
            .filter_map(|id| store.get::<Block>(id).ok().flatten())
            .collect();
        let listed = super::session_closed::listed_as(store, &ws.oid);
        let (parked, placed) = listed.unwrap_or_default();
        let background = blocks.iter().any(|b| crate::server::pane_openers::is_background(&b.oid));
        if background || parked > 0 || !is_floaters(&ws, &blocks, placed) {
            continue;
        }
        let goes = blocks.is_empty() || (listed.is_some() && blocks.iter().all(disposable));
        if !goes {
            let Some(target) = home(store, &blocks[0], main, &shown) else { continue };
            dock(state, &ws.oid, tab_id, &blocks, target).await;
            if !super::window_close::store_block_ids(store, &ws.oid).is_empty() {
                continue;
            }
        }
        *(if goes { &mut removed } else { &mut docked }) += 1;
        super::session_closed::forget(store, &ws.oid);
        super::window_close::close_workspace(state, ws.oid).await;
    }
    if docked + removed > 0 {
        tracing::info!(docked, removed, "floating panes: settled the ones left without a window");
    }
}

#[cfg(test)]
#[path = "floating_leftovers_tests.rs"]
mod tests;

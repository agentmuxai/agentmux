// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a tmux mirror needs of the app (`tmux_control::MirrorHost`): tabs and terminal blocks in
//! one workspace, made and changed through the reducer like every other change to them, and a
//! block's terminal output appended to its `term` file as a shell's would be.

use agentmux_common::ipc::{Command, Event};
use agentmux_common::layout_types::{LayoutNode, LayoutNodeData};

use super::service::reducer_helpers::seed_layout_via_reducer;
use super::service::{dispatch_to_reducer, publish_events};
use super::AppState;
use crate::backend::obj::Block;
use crate::backend::tmux_control::{mirror_meta, HostError, HostFuture, Meta, MirrorHost};

/// The terminal output file of a block, the one the terminal view reads.
const TERM_FILE: &str = "term";

/// Mirrors into the tabs of one workspace.
pub(crate) struct TmuxHost {
    state: AppState,
    workspace_id: String,
}

impl TmuxHost {
    pub(crate) fn new(state: AppState, workspace_id: String) -> Self {
        Self { state, workspace_id }
    }
}

fn failed(what: &str, why: impl std::fmt::Display) -> HostError {
    HostError(format!("{what}: {why}"))
}

/// Runs `command` through the reducer, writes its events to the store and publishes them. The
/// reducer's refusal is the error.
async fn apply(state: &AppState, command: Command, what: &str) -> Result<Vec<Event>, HostError> {
    let events = dispatch_to_reducer(state, command).await;
    if let Some(message) = events.iter().find_map(|e| match e {
        Event::Error { message, .. } => Some(message.clone()),
        _ => None,
    }) {
        return Err(failed(what, message));
    }
    for event in &events {
        if let Err(error) = crate::persist_subscriber::apply_event_to_mstore(event, &state.mstore) {
            tracing::warn!("{what}: mstore apply failed: {error}");
        }
    }
    publish_events(state, &events);
    Ok(events)
}

fn patch(meta: Meta) -> serde_json::Value {
    serde_json::Value::Object(meta)
}

/// `mirror`, tmux's tree for the tab, with the panes the tab also holds kept beside it: a terminal or an Editor the
/// person split into it isn't tmux's to remove.
async fn with_own_panes(state: &AppState, tab_id: &str, mirror: LayoutNode) -> LayoutNode {
    let current = state.srv_state.lock().await.tabs.get(tab_id).and_then(|t| t.rootnode.clone());
    let Some(current) = current else {
        return mirror;
    };
    let own = |block_id: &str| {
        matches!(state.mstore.get::<Block>(block_id), Ok(Some(block)) if !block.meta.contains_key(mirror_meta::PANE))
    };
    keep_own_panes(mirror, &current, &own, uuid::Uuid::new_v4().to_string())
}

/// The leaves of `node`, in order.
fn leaves(node: &LayoutNode) -> Vec<&LayoutNode> {
    if node.children.is_empty() {
        return vec![node];
    }
    node.children.iter().flat_map(leaves).collect()
}

/// Tabs the person stacked onto a pane that also holds one of tmux's.
struct Stacked {
    /// The tmux blocks of that pane.
    on: Vec<String>,
    own: Vec<String>,
    /// The tab shown, when it is one of theirs.
    active: Option<String>,
}

fn stacked_tabs(current: &LayoutNode, own: &dyn Fn(&str) -> bool) -> Vec<Stacked> {
    leaves(current)
        .into_iter()
        .filter_map(|leaf| {
            let data = leaf.data.as_ref()?;
            let (mine, on): (Vec<String>, Vec<String>) = data.block_stack.iter().cloned().partition(|id| own(id));
            let active = mine.contains(&data.active_block_id).then(|| data.active_block_id.clone());
            (!mine.is_empty() && !on.is_empty()).then(|| Stacked { on, own: mine, active })
        })
        .collect()
}

/// Puts each entry of `tabs` back on its tmux pane's leaf in `node`, and takes the entry out.
fn restack(node: &mut LayoutNode, tabs: &mut Vec<Stacked>) {
    for child in &mut node.children {
        restack(child, tabs);
    }
    let Some(data) = node.data.as_mut() else { return };
    let Some(at) = tabs.iter().position(|stacked| stacked.on.contains(&data.block_id)) else { return };
    let stacked = tabs.remove(at);
    data.block_stack = std::iter::once(data.block_id.clone()).chain(stacked.own).collect();
    data.active_block_id = stacked.active.unwrap_or_else(|| data.block_id.clone());
    data.block_id = data.active_block_id.clone();
}

/// A pane of its own for tabs whose tmux pane is gone.
fn leaf_of(stacked: Stacked) -> Option<LayoutNode> {
    let shown = stacked.active.or_else(|| stacked.own.first().cloned())?;
    let block_stack = if stacked.own.len() > 1 { stacked.own } else { Vec::new() };
    let active_block_id = if block_stack.is_empty() { String::new() } else { shown.clone() };
    Some(LayoutNode {
        id: uuid::Uuid::new_v4().to_string(),
        size: crate::backend::layout::DEFAULT_NODE_SIZE,
        data: Some(LayoutNodeData { block_id: shown, block_stack, active_block_id, ..Default::default() }),
        ..Default::default()
    })
}

/// `mirror` alone, or a node holding it and the parts of `current` whose blocks are all `own`, each on the side of
/// the tmux panes it was on and at its size. From a part that holds both, the own leaves come after the mirror.
fn keep_own_panes(mut mirror: LayoutNode, current: &LayoutNode, own: &dyn Fn(&str) -> bool, root_id: String) -> LayoutNode {
    let mut stacked = stacked_tabs(current, own);
    restack(&mut mirror, &mut stacked);
    let is_own = |leaf: &LayoutNode| {
        leaf.data.as_ref().is_some_and(|data| own(&data.block_id) && data.block_stack.iter().all(|id| own(id)))
    };
    let parts = if current.children.is_empty() { std::slice::from_ref(current) } else { &current.children[..] };
    let (mut before, mut after) = (Vec::new(), Vec::new());
    let mut mirror_size = 0.0;
    for part in parts {
        if leaves(part).into_iter().all(&is_own) {
            let side = if mirror_size == 0.0 { &mut before } else { &mut after };
            side.push(part.clone());
        } else {
            mirror_size += part.size;
            after.extend(leaves(part).into_iter().filter(|leaf| is_own(leaf)).cloned());
        }
    }
    after.extend(stacked.into_iter().filter_map(leaf_of));
    if before.is_empty() && after.is_empty() {
        return mirror;
    }
    // Not in the tab yet: half of it.
    if mirror_size == 0.0 {
        mirror_size = before.iter().map(|node: &LayoutNode| node.size).sum();
    }
    let size = mirror.size;
    let mut children = before;
    children.push(LayoutNode { size: mirror_size, ..mirror });
    children.extend(after);
    LayoutNode { id: root_id, flex_direction: current.flex_direction, size, children, ..Default::default() }
}

impl MirrorHost for TmuxHost {
    fn create_tab(&self, name: String, meta: Meta) -> HostFuture<String> {
        let (state, workspace_id) = (self.state.clone(), self.workspace_id.clone());
        Box::pin(async move {
            let what = "tmux: create tab";
            let events = apply(&state, Command::CreateTab { workspace_id, name }, what).await?;
            let tab_id = events
                .iter()
                .find_map(|e| match e {
                    Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
                    _ => None,
                })
                .ok_or_else(|| failed(what, "no tab was made"))?;
            if !meta.is_empty() {
                let command = Command::UpdateTabMeta { tab_id: tab_id.clone(), meta_patch: patch(meta) };
                apply(&state, command, "tmux: tab meta").await?;
            }
            Ok(tab_id)
        })
    }

    fn create_block(&self, tab_id: String, meta: Meta) -> HostFuture<String> {
        let state = self.state.clone();
        Box::pin(async move {
            super::service::create_block_in_tab(&state, &tab_id, patch(meta), "tmux")
                .await
                .map_err(HostError)
        })
    }

    fn set_layout(&self, tab_id: String, tree: LayoutNode) -> HostFuture<()> {
        let state = self.state.clone();
        Box::pin(async move {
            let tree = with_own_panes(&state, &tab_id, tree).await;
            seed_layout_via_reducer(&state, &tab_id, tree, String::new(), String::new())
                .await
                .map_err(|why| failed("tmux: layout", why))
        })
    }

    fn rename_tab(&self, tab_id: String, name: String) -> HostFuture<()> {
        let state = self.state.clone();
        Box::pin(async move {
            apply(&state, Command::RenameTab { tab_id, name }, "tmux: rename tab").await.map(|_| ())
        })
    }

    fn update_tab_meta(&self, tab_id: String, meta: Meta) -> HostFuture<()> {
        let state = self.state.clone();
        Box::pin(async move {
            let command = Command::UpdateTabMeta { tab_id, meta_patch: patch(meta) };
            apply(&state, command, "tmux: tab meta").await.map(|_| ())
        })
    }

    fn update_block_meta(&self, block_id: String, meta: Meta) -> HostFuture<()> {
        let state = self.state.clone();
        Box::pin(async move {
            let command = Command::UpdateBlockMeta { block_id, meta_patch: patch(meta) };
            apply(&state, command, "tmux: block meta").await.map(|_| ())
        })
    }

    fn append_output(&self, block_id: String, data: Vec<u8>) -> HostFuture<()> {
        let state = self.state.clone();
        Box::pin(async move {
            crate::backend::blockcontroller::shell::handle_append_block_file(
                &state.broker,
                &block_id,
                TERM_FILE,
                &data,
                Some(&state.filestore),
                None,
            );
            Ok(())
        })
    }

    fn delete_block(&self, tab_id: String, block_id: String) -> HostFuture<()> {
        let state = self.state.clone();
        Box::pin(async move {
            crate::sagas::delete_block::run(&state, tab_id, block_id)
                .await
                .map(|_| ())
                .map_err(|why| failed("tmux: close pane", why))
        })
    }

    fn delete_tab(&self, tab_id: String) -> HostFuture<()> {
        let (state, workspace_id) = (self.state.clone(), self.workspace_id.clone());
        Box::pin(async move {
            // A workspace keeps its last tab, and the mirrored ones may be all it has: a blank tab
            // takes their place, as it would if the person closed them.
            let only_tab = {
                let s = state.srv_state.lock().await;
                s.workspaces.get(&workspace_id).is_some_and(|w| w.tab_ids.len() == 1 && w.tab_ids[0] == tab_id)
            };
            if only_tab {
                let command = Command::CreateTab { workspace_id: workspace_id.clone(), name: String::new() };
                apply(&state, command, "tmux: blank tab").await?;
            }
            crate::sagas::delete_tab::run(&state, workspace_id, tab_id)
                .await
                .map(|_| ())
                .map_err(|why| failed("tmux: close tab", why))
        })
    }

    fn new_node_id(&self) -> String {
        uuid::Uuid::new_v4().to_string()
    }
}

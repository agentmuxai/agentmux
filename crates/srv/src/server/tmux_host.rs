// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a tmux mirror needs of the app (`tmux_control::MirrorHost`): tabs and terminal blocks in
//! one workspace, made and changed through the reducer like every other change to them, and a
//! block's terminal output appended to its `term` file as a shell's would be.

use agentmux_common::ipc::{Command, Event};
use agentmux_common::layout_types::LayoutNode;

use super::service::reducer_helpers::seed_layout_via_reducer;
use super::service::{dispatch_to_reducer, publish_events};
use super::AppState;
use crate::backend::tmux_control::{HostError, HostFuture, Meta, MirrorHost};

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

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One pane runs an agent at a time, whatever kind of controller it has.
//!
//! A pane that was closed because its agent is open in another pane carries the failure `open_in_other_pane`, which names
//! that pane. While it is true, showing the pane starts nothing (`resync_steps::leaves_stopped`). It is over once the other
//! pane is gone or shows another agent, and the pane is an ordinary one again.

use std::sync::Arc;

use super::core;
use crate::backend::eventbus::EventBus;
use crate::backend::mps::Broker;
use crate::backend::obj::{self, Block, MetaMapType};
use crate::backend::storage::store::Store;

/// The agent `block` belongs to: the one it names, else the one launched in it (a pane launched from a template names the
/// template). `None` for a pane with no agent.
pub fn agent_of(store: &Store, block_id: &str, meta: &MetaMapType) -> Option<String> {
    if obj::is_empty_agent_pane(meta) || obj::is_history_reader(meta) {
        return None;
    }
    let named = obj::block_meta_agent_id(meta).map(str::trim).filter(|id| !id.is_empty());
    if let Some(id) = named.filter(|id| store.instance_get(id).ok().flatten().is_some()) {
        return Some(id.to_string());
    }
    let launched = Some(obj::meta_get_string(meta, "agentInstanceId", "")).filter(|id| !id.is_empty());
    let launched = launched.or_else(|| store.instance_get_by_block_id(block_id).ok().flatten().map(|i| i.id));
    let template = |id: &&str| store.agent_def_get(id).ok().flatten().is_some_and(|d| d.is_seeded == 1);
    launched.or_else(|| named.filter(|id| !template(id)).map(str::to_string))
}

/// The pane that `meta` says has this pane's agent.
pub fn named_holder(meta: &MetaMapType) -> Option<String> {
    if !core::closed_for_another_pane(meta) {
        return None;
    }
    meta.get(core::META_LAST_FAILURE)?.get("holderBlockId")?.as_str().filter(|id| !id.is_empty()).map(str::to_string)
}

/// Whether `block` still says its agent is open in another pane although that pane is gone or shows another agent.
pub fn mark_is_over(store: &Store, block: &Block) -> bool {
    let Some(holder) = named_holder(&block.meta) else { return false };
    match store.get::<Block>(&holder) {
        Ok(Some(other)) => match agent_of(store, &block.oid, &block.meta) {
            Some(agent) => agent_of(store, &holder, &other.meta) != Some(agent),
            None => false,
        },
        Ok(None) => true,
        Err(_) => false,
    }
}

/// `block`, with its mark dropped when it is over.
pub fn settled(block: Block, store: &Arc<Store>, event_bus: &Arc<EventBus>, broker: &Broker) -> Block {
    if !mark_is_over(store, &block) {
        return block;
    }
    tracing::info!(block_id = %block.oid, "the pane that had this pane's agent is gone: this pane is an ordinary one again");
    crate::backend::open_here_mark::settle_after_move(&block.oid, store, &Some(event_bus.clone()), broker);
    store.get::<Block>(&block.oid).ok().flatten().unwrap_or(block)
}

/// The panes `deleted` are gone: a pane that says one of them has its agent is an ordinary one again, and its window hears it.
pub fn forget_holders(deleted: &[String], store: &Arc<Store>, event_bus: &Arc<EventBus>, broker: &Broker) {
    for block in store.get_all::<Block>().unwrap_or_default() {
        if named_holder(&block.meta).is_some_and(|holder| deleted.contains(&holder)) {
            tracing::info!(block_id = %block.oid, "the pane that had this pane's agent was closed: this pane is an ordinary one again");
            crate::backend::open_here_mark::settle_after_move(&block.oid, store, &Some(event_bus.clone()), broker);
        }
    }
}

/// [`forget_holders`] whenever a pane, a tab or a workspace is deleted.
pub fn spawn_holder_watch(mut events: tokio::sync::broadcast::Receiver<agentmux_common::ipc::Event>, store: Arc<Store>, event_bus: Arc<EventBus>, broker: Arc<Broker>) {
    use agentmux_common::ipc::Event;
    use tokio::sync::broadcast::error::RecvError;
    tokio::spawn(async move {
        loop {
            let deleted = match events.recv().await {
                Ok(Event::BlockDeleted { block_id, .. }) => vec![block_id],
                Ok(Event::TabDeleted { block_ids, .. } | Event::WorkspaceDeleted { block_ids, .. }) => block_ids,
                Ok(_) | Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            };
            let (store, event_bus, broker) = (store.clone(), event_bus.clone(), broker.clone());
            let _ = tokio::task::spawn_blocking(move || forget_holders(&deleted, &store, &event_bus, &broker)).await;
        }
    });
}

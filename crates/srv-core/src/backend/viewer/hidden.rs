// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether a pane's agent is hidden from paired devices. One answer for everything a paired device is given: the
//! viewer's routes and the fleet feed.

use crate::backend::obj::{meta_get_string, Block};
use crate::backend::storage::store::Store;

/// Whether the agent in `block_id` has `hide_from_devices` set. A pane names its agent in `agentId` (or the older
/// `agent:id`); one started from a template keeps the template's id there and names its agent in
/// `agentInstanceId`, or is bound to it in the store. The agent is hidden when any of them is. A store that can't
/// answer hides it: a device never sees, or sends to, an agent because a read failed.
pub fn agent_hidden(mstore: &Store, block_id: &str) -> bool {
    let block = match mstore.get::<Block>(block_id) {
        Ok(Some(block)) => block,
        Ok(None) => return false,
        Err(_) => return true,
    };
    let mut ids: Vec<String> = ["agentId", "agent:id", "agentInstanceId"].iter().map(|key| meta_get_string(&block.meta, key, "")).collect();
    match mstore.instance_get_by_block_id(&block.oid) {
        Ok(bound) => ids.extend(bound.map(|i| i.id)),
        Err(_) => return true,
    }
    ids.iter().filter(|id| !id.is_empty()).any(|id| mstore.agent_hide_from_devices_get(id).unwrap_or(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_from_a_template_is_hidden_with_its_agent() {
        let store = Store::open_in_memory().unwrap();
        let agent = |id: &str| {
            let mut def = crate::backend::storage::agents::test_agent_def(id, id, "claude", "host", 0, "");
            def.slug.clear();
            store.agent_def_insert(&mut def).unwrap();
        };
        agent("template-1");
        agent("agent-1");
        let pane = |meta: &[(&str, &str)]| {
            let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
            for (key, value) in meta {
                block.meta.insert((*key).to_string(), serde_json::json!(value));
            }
            store.insert(&mut block).unwrap();
            block.oid
        };
        let from_template = pane(&[("view", "agent"), ("agentId", "template-1"), ("agentInstanceId", "agent-1")]);
        let older = pane(&[("view", "agent"), ("agent:id", "agent-1")]);
        let other = pane(&[("view", "agent"), ("agentId", "template-1")]);
        assert!(!agent_hidden(&store, &from_template));

        assert!(store.agent_hide_from_devices_set("agent-1", true).unwrap());
        assert!(agent_hidden(&store, &from_template));
        assert!(agent_hidden(&store, &older));
        assert!(!agent_hidden(&store, &other), "another agent's pane");
    }
}

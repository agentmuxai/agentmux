// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an agent only points at, given to a copy of it: its Bundles list, its catalog skills and its
//! connectors. A private skill or connector becomes a row of the copy's own, so changing one agent's
//! never changes the other's.

use super::error::StoreError;
use super::store::Store;
use crate::backend::rpc::actor::Actor;

fn fresh_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl Store {
    /// Give `to` the Bundles list and the skills of `from`, and the catalog skills it opted out of.
    /// A link to something deleted is skipped. `catalog` holds the skills.
    pub fn agent_copy_bundles_and_skills(&self, catalog: &Store, from: &str, to: &str, now: i64) -> Result<(), StoreError> {
        self.agent_bundles_set(to, &self.agent_bundle_ids(from)?)?;
        for item in self.skill_list(catalog, from)?.into_iter().filter(|i| i.bound_to_agent) {
            let mut skill = item.skill;
            if !skill.is_global {
                skill.id = fresh_id();
                (skill.created_at, skill.updated_at) = (now, now);
                catalog.skill_insert_raw(&skill)?;
            }
            self.skill_bind(catalog, to, &skill.id)?;
        }
        for (skill_id, _) in catalog.skill_optout_set_all()?.into_iter().filter(|(_, agent)| agent == from) {
            catalog.skill_optout_put(&skill_id, to, true)?;
        }
        Ok(())
    }

    /// Give `to` the connectors bound to `from`. A private one keeps the record of who added and last
    /// changed it; the bind is AgentMux's own. `catalog` holds the servers.
    pub fn agent_copy_connectors(&self, catalog: &Store, from: &str, to: &str, now: i64) -> Result<(), StoreError> {
        let by = Actor::Srv.label();
        for item in self.mcp_server_list(catalog, from)?.into_iter().filter(|i| i.bound_to_agent) {
            let mut server = item.server;
            if !server.is_global {
                server.id = fresh_id();
                (server.created_at, server.updated_at) = (now, now);
                catalog.mcp_server_insert_raw(&server)?;
                catalog.mcp_origin_record(&server.id, &item.origin.added_by, &item.origin.changed_by)?;
            }
            self.mcp_server_bind(catalog, to, &server.id, &by, now)?;
        }
        Ok(())
    }
}

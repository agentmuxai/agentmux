// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The Trigger card gave a drone to an agent under the agent's id, while a run is checked against its slug
//! (`drone::access`), so the agent still had to ask. Each grant stored under a known agent's id is moved to its slug.
//! A grant of an agent that isn't found stays as it is: it gives nothing.

use std::collections::HashSet;
use std::sync::Arc;

use rusqlite::{params, Connection};

use crate::backend::storage::store::Store;
use crate::registry::{resolve_shared_definitions_dir, DefinitionStore};

use super::{Migration, MigrationContext, MigrationError, MigrationScope};

pub struct M0058DroneGrantSlugs;

impl Migration for M0058DroneGrantSlugs {
    fn id(&self) -> &'static str {
        "0058_drone_grant_slugs"
    }

    fn scope(&self) -> MigrationScope {
        MigrationScope::Channel
    }

    fn description(&self) -> &'static str {
        "Keep the agents a drone was given to under the name its runs are checked against"
    }

    fn up(&self, ctx: &MigrationContext) -> Result<(), MigrationError> {
        // Never an error: a failed migration keeps AgentMux from starting, and a grant can be given again.
        if let Err(e) = run(ctx) {
            tracing::warn!(error = %e, "drone_grant_slugs: not run");
        }
        Ok(())
    }
}

fn run(ctx: &MigrationContext) -> Result<(), String> {
    if !ctx.channel_store_path.exists() {
        return Ok(());
    }
    let mstore = Store::open(&ctx.channel_store_path).map_err(|e| format!("open the channel store: {e}"))?;
    if let Some(dir) = resolve_shared_definitions_dir() {
        match DefinitionStore::open(dir) {
            Ok(defs) => mstore.set_def_registry(Arc::new(defs)),
            Err(e) => tracing::warn!(error = %e, "drone_grant_slugs: the agent registry didn't open"),
        }
    }
    let agents: Vec<(String, String)> =
        mstore.agent_def_list().map_err(|e| format!("list agents: {e}"))?.into_iter().map(|d| (d.id, d.slug)).collect();
    for path in [&ctx.shared_store_path, &ctx.channel_store_path] {
        if !path.exists() {
            continue;
        }
        if let Err(e) = Connection::open(path).and_then(|conn| convert(&conn, &agents)) {
            tracing::warn!(store = %path.display(), error = %e, "drone_grant_slugs: store passed over");
        }
    }
    Ok(())
}

/// Every grant under an id in `agents` (`(id, slug)`) moves to that agent's slug, lowercased as grants are kept.
pub(crate) fn convert(conn: &Connection, agents: &[(String, String)]) -> rusqlite::Result<()> {
    let slugs: HashSet<String> = agents.iter().map(|(_, slug)| slug.trim().to_ascii_lowercase()).collect();
    for (id, slug) in agents {
        let (id, slug) = (id.trim().to_ascii_lowercase(), slug.trim().to_ascii_lowercase());
        // An older agent's id can read like a name. One that is some agent's slug is left: the grant under it is that agent's.
        if slug.is_empty() || slugs.contains(&id) {
            continue;
        }
        // The slug may be granted already: then that row stays and the id's goes.
        conn.execute("UPDATE OR IGNORE db_drone_access SET agent = ?1 WHERE agent = ?2 AND kind = 'granted'", params![slug, id])?;
        conn.execute("DELETE FROM db_drone_access WHERE agent = ?1 AND kind = 'granted'", params![id])?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "m0058_drone_grant_slugs_tests.rs"]
mod tests;

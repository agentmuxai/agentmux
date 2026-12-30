// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who may fire a drone (`docs/specs/SPEC_DRONE_REAL_WORLD_JOBS_2026_11_11.md` §6.5): the agent that created it
//! (its owner) and the agents it was given to. The table is `db_drone_access` (`m0052_drone_access`).
//!
//! An agent is named by its id (its slug, lowercase), the name every other record of an agent's action uses.
//! A drone no agent created has no owner: a person made it, or it was there before the table was.

use rusqlite::params;

use crate::backend::storage::error::StoreError;
use crate::backend::storage::store::Store;

const OWNER: &str = "owner";
const GRANTED: &str = "granted";
/// A graph the person let an agent run, after the countdown: the kind is `approved:<graph hash>`, so the row is for one agent (by its
/// uid, never its name: an agent made later under a deleted agent's name has another uid and inherits nothing) and one graph.
/// Every query that reads owners and grants matches its own kinds only, so these rows are never read as either.
const APPROVED: &str = "approved:";
/// A command the person let run on this computer: the kind is `hostrun:<graph hash>:<node>:<files digest>`.
const HOST_RUN: &str = "hostrun:";
/// What a step's files were when it was last let run, for naming the one that differs.
const HOST_SEEN: &str = "hostseen:";

/// What an agent may do with a drone, as far as firing goes.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DroneAccess {
    /// The agent that created the drone, or empty.
    pub owner: String,
    /// The agents it was given to.
    pub agents: Vec<String>,
}

impl DroneAccess {
    /// Whether `agent` owns the drone or was given it.
    pub fn allows(&self, agent: &str) -> bool {
        let agent = key(agent);
        !agent.is_empty() && (self.owner == agent || self.agents.iter().any(|a| *a == agent))
    }
}

/// The form an agent's name is kept in, so `Opaz` and `opaz` are one agent.
pub fn key(agent: &str) -> String {
    agent.trim().to_ascii_lowercase()
}

pub trait DroneAccessStore {
    /// The owner and the given agents of `drone_id`.
    fn access_get(&self, drone_id: &str) -> Result<DroneAccess, StoreError>;
    /// Make `agent` the owner of a drone that has none. Does nothing when it has one.
    fn access_set_owner(&self, drone_id: &str, agent: &str, now_ms: i64) -> Result<(), StoreError>;
    /// Replace the agents the drone was given to with `agents`, recorded as set by `by`.
    fn access_set_agents(&self, drone_id: &str, agents: &[String], by: &str, now_ms: i64) -> Result<(), StoreError>;
    /// Forget everything about `drone_id` (it was deleted).
    fn access_delete_for(&self, drone_id: &str) -> Result<usize, StoreError>;
    /// Record that the person let the agent with uid `agent_uid` run this graph (its hash) of `drone_id`, by way of the countdown.
    fn approval_set(&self, drone_id: &str, agent_uid: &str, graph_hash: &str, now_ms: i64) -> Result<(), StoreError>;
    /// Whether the person let the agent with uid `agent_uid` run this graph of `drone_id`. An empty uid never has one.
    fn approval_has(&self, drone_id: &str, agent_uid: &str, graph_hash: &str) -> Result<bool, StoreError>;
    /// Record that the person let a command of `drone_id` run on this computer, asked for by the agent `agent_uid`.
    fn host_allow_set(&self, drone_id: &str, agent_uid: &str, key: &str, now_ms: i64) -> Result<(), StoreError>;
    /// Whether that command was let run, whoever asked.
    fn host_allow_has(&self, drone_id: &str, key: &str) -> Result<bool, StoreError>;
    /// Keep `record`, what `step`'s files were when it was last let run, over any earlier one.
    fn host_seen_set(&self, drone_id: &str, agent_uid: &str, step: &str, record: &str, now_ms: i64) -> Result<(), StoreError>;
    /// The `record` last kept for `step`.
    fn host_seen_get(&self, drone_id: &str, step: &str) -> Result<Option<String>, StoreError>;
}

impl DroneAccessStore for Store {
    fn access_get(&self, drone_id: &str) -> Result<DroneAccess, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare("SELECT agent, kind FROM db_drone_access WHERE drone_id = ?1 ORDER BY agent")?;
        let mut rows = stmt.query(params![drone_id])?;
        let mut access = DroneAccess::default();
        while let Some(row) = rows.next()? {
            let (agent, kind): (String, String) = (row.get(0)?, row.get(1)?);
            match kind.as_str() {
                OWNER => access.owner = agent,
                GRANTED => access.agents.push(agent),
                _ => {}
            }
        }
        Ok(access)
    }

    fn access_set_owner(&self, drone_id: &str, agent: &str, now_ms: i64) -> Result<(), StoreError> {
        let agent = key(agent);
        if agent.is_empty() {
            return Ok(());
        }
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "INSERT INTO db_drone_access (drone_id, agent, kind, set_at, set_by)
             SELECT ?1, ?2, ?3, ?4, ?2
             WHERE NOT EXISTS (SELECT 1 FROM db_drone_access WHERE drone_id = ?1 AND kind = ?3)",
            params![drone_id, agent, OWNER, now_ms],
        )?;
        Ok(())
    }

    fn access_set_agents(&self, drone_id: &str, agents: &[String], by: &str, now_ms: i64) -> Result<(), StoreError> {
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM db_drone_access WHERE drone_id = ?1 AND kind = ?2", params![drone_id, GRANTED])?;
        for agent in agents.iter().map(|a| key(a)).filter(|a| !a.is_empty()) {
            tx.execute(
                "INSERT OR IGNORE INTO db_drone_access (drone_id, agent, kind, set_at, set_by) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![drone_id, agent, GRANTED, now_ms, by],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    fn access_delete_for(&self, drone_id: &str) -> Result<usize, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.execute("DELETE FROM db_drone_access WHERE drone_id = ?1", params![drone_id])?)
    }

    fn approval_set(&self, drone_id: &str, agent_uid: &str, graph_hash: &str, now_ms: i64) -> Result<(), StoreError> {
        let agent = agent_uid.trim();
        if agent.is_empty() || graph_hash.is_empty() {
            return Ok(());
        }
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO db_drone_access (drone_id, agent, kind, set_at, set_by) VALUES (?1, ?2, ?3, ?4, 'person: countdown')",
            params![drone_id, agent, format!("{APPROVED}{graph_hash}"), now_ms],
        )?;
        Ok(())
    }

    fn approval_has(&self, drone_id: &str, agent_uid: &str, graph_hash: &str) -> Result<bool, StoreError> {
        if agent_uid.trim().is_empty() {
            return Ok(false);
        }
        let conn = self.conn().lock().unwrap();
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM db_drone_access WHERE drone_id = ?1 AND agent = ?2 AND kind = ?3",
            params![drone_id, agent_uid.trim(), format!("{APPROVED}{graph_hash}")],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    fn host_allow_set(&self, drone_id: &str, agent_uid: &str, key: &str, now_ms: i64) -> Result<(), StoreError> {
        let agent = agent_uid.trim();
        if agent.is_empty() || key.is_empty() {
            return Ok(());
        }
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO db_drone_access (drone_id, agent, kind, set_at, set_by) VALUES (?1, ?2, ?3, ?4, 'person: countdown')",
            params![drone_id, agent, format!("{HOST_RUN}{key}"), now_ms],
        )?;
        Ok(())
    }

    fn host_allow_has(&self, drone_id: &str, key: &str) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM db_drone_access WHERE drone_id = ?1 AND kind = ?2",
            params![drone_id, format!("{HOST_RUN}{key}")],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    fn host_seen_set(&self, drone_id: &str, agent_uid: &str, step: &str, record: &str, now_ms: i64) -> Result<(), StoreError> {
        let agent = agent_uid.trim();
        if agent.is_empty() || step.is_empty() {
            return Ok(());
        }
        let prefix = format!("{HOST_SEEN}{step}\n");
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM db_drone_access WHERE drone_id = ?1 AND substr(kind, 1, length(?2)) = ?2", params![drone_id, prefix])?;
        tx.execute(
            "INSERT OR REPLACE INTO db_drone_access (drone_id, agent, kind, set_at, set_by) VALUES (?1, ?2, ?3, ?4, 'person: countdown')",
            params![drone_id, agent, format!("{prefix}{record}"), now_ms],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn host_seen_get(&self, drone_id: &str, step: &str) -> Result<Option<String>, StoreError> {
        let prefix = format!("{HOST_SEEN}{step}\n");
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare("SELECT kind FROM db_drone_access WHERE drone_id = ?1 AND substr(kind, 1, length(?2)) = ?2")?;
        let mut rows = stmt.query(params![drone_id, prefix])?;
        match rows.next()? {
            Some(row) => Ok(row.get::<_, String>(0)?.strip_prefix(&prefix).map(str::to_string)),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> std::sync::Arc<Store> {
        crate::server::tests::test_state().id_store.clone()
    }

    #[tokio::test]
    async fn a_graph_the_person_let_an_agent_run_is_that_agents_and_that_graphs_alone() {
        let store = store();
        assert!(!store.approval_has("d-appr", "uid-opaz-1", "h1").unwrap());
        store.approval_set("d-appr", "uid-opaz-1", "h1", 1).unwrap();
        assert!(store.approval_has("d-appr", "uid-opaz-1", "h1").unwrap());
        assert!(!store.approval_has("d-appr", "uid-opaz-1", "h2").unwrap(), "another graph");
        assert!(!store.approval_has("d-appr", "uid-loap-1", "h1").unwrap(), "another agent");
        assert!(!store.approval_has("d-appr", "uid-opaz-2", "h1").unwrap(), "an agent made later under the same name has another uid and inherits nothing");
        assert!(!store.approval_has("d-appr", "", "h1").unwrap(), "no uid, no approval");
        store.approval_set("d-appr", "", "h1", 1).unwrap();
        assert!(!store.approval_has("d-appr", "", "h1").unwrap(), "an approval is never kept for no one");
        assert_eq!(store.access_get("d-appr").unwrap(), DroneAccess::default(), "an approval is not ownership or a grant");
        store.access_delete_for("d-appr").unwrap();
        assert!(!store.approval_has("d-appr", "uid-opaz-1", "h1").unwrap(), "deleting the drone forgets it");
    }

    #[tokio::test]
    async fn the_record_of_a_steps_files_is_the_latest_one_for_that_step() {
        let store = store();
        store.host_seen_set("d-seen", "uid-opaz-1", "g:r", "0=a", 1).unwrap();
        store.host_seen_set("d-seen", "uid-loap-1", "g:r", "0=b", 2).unwrap();
        assert_eq!(store.host_seen_get("d-seen", "g:r").unwrap().as_deref(), Some("0=b"));
        assert_eq!(store.host_seen_get("d-seen", "g:r2").unwrap(), None, "another step");
        assert_eq!(store.access_get("d-seen").unwrap(), DroneAccess::default(), "a record is not ownership or a grant");
        store.access_delete_for("d-seen").unwrap();
        assert_eq!(store.host_seen_get("d-seen", "g:r").unwrap(), None);
    }

    /// An approval row shares the table with owners and grants and is neither: setting the grants never reads one as a grant, never
    /// makes one a grant, and leaves it where it is. Leaving it is on purpose: the row is the person's say on one graph for one
    /// uid, and it does nothing while the agent neither owns the drone nor was given it (a run of a drone that is not the agent's
    /// asks whatever was approved before), so wiping it on a grant change would gain nothing.
    #[tokio::test]
    async fn setting_the_grants_neither_reads_nor_wipes_an_approval() {
        let store = store();
        store.access_set_owner("d-grant", "korp", 1).unwrap();
        store.approval_set("d-grant", "uid-opaz-1", "h1", 1).unwrap();
        assert_eq!(store.access_get("d-grant").unwrap(), DroneAccess { owner: "korp".into(), agents: vec![] }, "an approval is no grant and no owner");
        store.access_set_agents("d-grant", &["loap".to_string()], "person", 2).unwrap();
        assert_eq!(store.access_get("d-grant").unwrap(), DroneAccess { owner: "korp".into(), agents: vec!["loap".into()] });
        assert!(store.approval_has("d-grant", "uid-opaz-1", "h1").unwrap(), "a grant change leaves the approval");
        store.access_set_agents("d-grant", &[], "person", 3).unwrap();
        assert!(store.approval_has("d-grant", "uid-opaz-1", "h1").unwrap());
        // An agent whose name an approval's uid once answered to is not an owner or a grantee for having an approval.
        assert!(!store.access_get("d-grant").unwrap().allows("opaz"));
        // The kind that holds a graph hash can't be named as a grant: a grant is a name, and the owner and grant kinds are the only ones read.
        assert_eq!(store.access_get("d-grant").unwrap().agents, Vec::<String>::new());
    }

    #[tokio::test]
    async fn a_drone_nobody_made_has_no_owner_and_allows_no_agent() {
        let access = store().access_get("d-none").unwrap();
        assert_eq!(access, DroneAccess::default());
        assert!(!access.allows("opaz"));
        assert!(!access.allows(""), "an empty name is no one");
    }

    #[tokio::test]
    async fn the_first_owner_stays_and_a_name_is_one_whatever_its_case() {
        let s = store();
        s.access_set_owner("d1", "Opaz", 1).unwrap();
        s.access_set_owner("d1", "korp", 2).unwrap();
        let access = s.access_get("d1").unwrap();
        assert_eq!(access.owner, "opaz", "the owner is the first one and is kept in lower case");
        assert!(access.allows("OPAZ"));
        assert!(!access.allows("korp"));
    }

    #[tokio::test]
    async fn given_agents_are_replaced_whole_and_do_not_touch_the_owner() {
        let s = store();
        s.access_set_owner("d2", "opaz", 1).unwrap();
        s.access_set_agents("d2", &["Korp".to_string(), "korp".to_string(), " ".to_string()], "operator", 2).unwrap();
        assert_eq!(s.access_get("d2").unwrap().agents, ["korp"]);
        s.access_set_agents("d2", &["clamk".to_string()], "agent:opaz", 3).unwrap();
        let access = s.access_get("d2").unwrap();
        assert_eq!((access.owner.as_str(), access.agents), ("opaz", vec!["clamk".to_string()]));
    }

    #[tokio::test]
    async fn deleting_a_drone_forgets_who_had_it() {
        let s = store();
        s.access_set_owner("d3", "opaz", 1).unwrap();
        s.access_set_agents("d3", &["korp".to_string()], "operator", 2).unwrap();
        assert_eq!(s.access_delete_for("d3").unwrap(), 2);
        assert_eq!(s.access_get("d3").unwrap(), DroneAccess::default());
    }
}

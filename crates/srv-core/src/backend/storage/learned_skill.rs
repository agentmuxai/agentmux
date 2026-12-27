// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The record kept beside a learned skill's row (`backend::learned_skills::record`). Rows live in `db_learned_skill`,
//! in the identity store beside `db_skills`, created on first use without a schema bump (like `db_skill_reach`). A skill
//! with no row here was not learned.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};

use super::error::StoreError;
use super::skills::Skill;
use super::store::Store;
use crate::backend::learned_skills::record::{Record, Scope, State};

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_learned_skill (
        skill_id TEXT PRIMARY KEY,
        record   TEXT NOT NULL
    );";

fn read(conn: &Connection, skill_id: &str) -> Result<Option<Record>, StoreError> {
    let json: Option<String> = conn
        .query_row("SELECT record FROM db_learned_skill WHERE skill_id = ?1", params![skill_id], |r| r.get(0))
        .optional()?;
    Ok(json.map(|j| serde_json::from_str(&j)).transpose()?)
}

fn write(conn: &Connection, skill_id: &str, record: &Record) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO db_learned_skill (skill_id, record) VALUES (?1, ?2)
         ON CONFLICT(skill_id) DO UPDATE SET record = excluded.record",
        params![skill_id, serde_json::to_string(record)?],
    )?;
    Ok(())
}

impl Store {
    /// Keep `record` for `skill_id`. Call on the catalog store, like every method here.
    pub fn learned_skill_put(&self, skill_id: &str, record: &Record) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        write(&conn, skill_id, record)
    }

    /// The record of one skill, if it was learned.
    pub fn learned_skill_get(&self, skill_id: &str) -> Result<Option<Record>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        read(&conn, skill_id)
    }

    /// Every learned skill's record, by skill id. A row that can't be read is left out, not an error for the rest.
    pub fn learned_skill_map(&self) -> Result<HashMap<String, Record>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let mut stmt = conn.prepare("SELECT skill_id, record FROM db_learned_skill")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let rows = rows.collect::<Result<Vec<_>, _>>()?;
        Ok(rows.into_iter().filter_map(|(id, json)| Some((id, serde_json::from_str(&json).ok()?))).collect())
    }

    /// Every learned skill with its record, by name. A record whose skill is gone is left out.
    pub fn learned_skill_list(&self) -> Result<Vec<(Skill, Record)>, StoreError> {
        let mut out = Vec::new();
        for (id, record) in self.learned_skill_map()? {
            if let Some(skill) = self.skill_get(&id)? {
                out.push((skill, record));
            }
        }
        out.sort_by(|a, b| a.0.name.cmp(&b.0.name).then_with(|| a.0.id.cmp(&b.0.id)));
        Ok(out)
    }

    /// The ids of the archived skills: no agent is given one.
    pub fn learned_skill_archived_ids(&self) -> Result<HashSet<String>, StoreError> {
        Ok(self.learned_skill_map()?.into_iter().filter(|(_, r)| r.state == State::Archived).map(|(id, _)| id).collect())
    }

    /// Archive a learned skill, or bring it back. False when it was not learned or is already where asked.
    pub fn learned_skill_set_archived(&self, skill_id: &str, archived: bool, now_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let Some(mut record) = read(&conn, skill_id)? else { return Ok(false) };
        let changed = if archived { record.archive() } else { record.restore(now_ms) };
        if changed {
            write(&conn, skill_id, &record)?;
        }
        Ok(changed)
    }

    /// Count a use of the skill called `name` by `agent`: its own learned skill, one the whole workspace has, or
    /// another agent's that it is `given` (the ids of the skills it has, however it came by them).
    pub fn learned_skill_note_use(&self, agent: &str, name: &str, given: &HashSet<String>, now_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let ids = {
            let mut stmt = conn.prepare("SELECT l.skill_id FROM db_learned_skill l JOIN db_skills s ON s.id = l.skill_id WHERE s.name = ?1")?;
            let rows = stmt.query_map(params![name], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for id in ids {
            let Some(mut record) = read(&conn, &id)? else { continue };
            if record.scope == Scope::Agent && record.agent != agent && !given.contains(&id) {
                continue;
            }
            record.last_used_ms = record.last_used_ms.max(Some(now_ms));
            record.use_count += 1;
            write(&conn, &id, &record)?;
        }
        Ok(())
    }

    /// Drop a deleted skill's record.
    pub fn learned_skill_forget(&self, skill_id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        conn.execute("DELETE FROM db_learned_skill WHERE skill_id = ?1", params![skill_id])?;
        Ok(())
    }
}

#[cfg(test)]
mod learned_tests {
    use super::*;

    fn stores() -> (Store, Store) {
        let mstore = Store::open_in_memory().unwrap();
        let catalog = Store::open_in_memory().unwrap();
        catalog.apply_identity_schema_for_tests().unwrap();
        (mstore, catalog)
    }

    fn skill(catalog: &Store, id: &str) {
        let skill = Skill {
            id: id.to_string(),
            name: id.to_string(),
            trigger: String::new(),
            skill_type: "agent-skill".to_string(),
            description: "d".to_string(),
            content: "c".to_string(),
            is_global: true,
            created_at: 1,
            updated_at: 1,
        };
        catalog.skill_upsert_unique_global(&skill).unwrap();
    }

    fn learned(agent: &str, scope: Scope) -> Record {
        Record { agent: agent.to_string(), scope, ..Record::default() }
    }

    #[test]
    fn an_archived_skill_is_given_to_no_agent_until_it_is_restored() {
        let (m, c) = stores();
        skill(&c, "fix-ci");
        c.skill_set_reach("fix-ci", true, false, 5).unwrap();
        c.learned_skill_put("fix-ci", &learned("a1", Scope::Workspace)).unwrap();
        m.conn().lock().unwrap().execute("INSERT INTO db_agents (id, name, provider, created_at) VALUES ('a1', 'a1', 'claude', 1)", []).unwrap();
        let given = || m.effective_skills(&c, &c, "a1").len();
        assert_eq!(given(), 1);
        assert!(c.learned_skill_set_archived("fix-ci", true, 7).unwrap());
        assert_eq!(given(), 0);
        assert!(!c.learned_skill_set_archived("fix-ci", true, 7).unwrap(), "already archived");
        assert!(c.learned_skill_set_archived("fix-ci", false, 8).unwrap());
        assert_eq!(given(), 1);
        assert!(!c.learned_skill_set_archived("not-learned", true, 7).unwrap());
    }

    #[test]
    fn a_use_is_counted_for_the_agent_whose_skill_it_is() {
        let (_, c) = stores();
        skill(&c, "fix-ci");
        c.learned_skill_put("fix-ci", &learned("a1", Scope::Agent)).unwrap();
        c.learned_skill_note_use("a2", "fix-ci", &HashSet::new(), 10).unwrap();
        c.learned_skill_note_use("a1", "fix-ci", &HashSet::new(), 20).unwrap();
        c.learned_skill_note_use("a1", "fix-ci", &HashSet::new(), 15).unwrap();
        c.learned_skill_note_use("a1", "no-such-skill", &HashSet::new(), 30).unwrap();
        let record = c.learned_skill_get("fix-ci").unwrap().unwrap();
        assert_eq!((record.use_count, record.last_used_ms), (2, Some(20)));
    }

    #[test]
    fn a_use_by_an_agent_given_another_agents_skill_counts() {
        let (_, c) = stores();
        skill(&c, "fix-ci");
        c.learned_skill_put("fix-ci", &learned("a1", Scope::Agent)).unwrap();
        c.learned_skill_note_use("a2", "fix-ci", &HashSet::from(["fix-ci".to_string()]), 10).unwrap();
        let record = c.learned_skill_get("fix-ci").unwrap().unwrap();
        assert_eq!((record.use_count, record.last_used_ms), (1, Some(10)));
    }

    #[test]
    fn the_list_has_the_learned_skills_by_name_archived_ones_too() {
        let (_, c) = stores();
        skill(&c, "write-docs");
        skill(&c, "fix-ci");
        skill(&c, "by-hand");
        c.learned_skill_put("write-docs", &learned("a1", Scope::Agent)).unwrap();
        c.learned_skill_put("fix-ci", &learned("a2", Scope::Workspace)).unwrap();
        c.learned_skill_put("gone", &learned("a1", Scope::Agent)).unwrap();
        c.learned_skill_set_archived("write-docs", true, 7).unwrap();
        let listed = c.learned_skill_list().unwrap();
        let names: Vec<(&str, State)> = listed.iter().map(|(s, r)| (s.name.as_str(), r.state)).collect();
        assert_eq!(names, vec![("fix-ci", State::Active), ("write-docs", State::Archived)]);
    }

    #[test]
    fn deleting_a_skill_drops_its_record() {
        let (m, c) = stores();
        skill(&c, "fix-ci");
        c.learned_skill_put("fix-ci", &learned("a1", Scope::Agent)).unwrap();
        m.skill_delete(&c, "fix-ci").unwrap();
        assert_eq!(c.learned_skill_get("fix-ci").unwrap(), None);
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A person's window now saves as `operator`, not `person:<id> (AgentMux Web)`. Repair rows written before that
//! change: trigger creators and last writers in `db_drone_definitions`, job creators and last writers in `db_jobs`, and
//! the `saved_by` of drone versions. Idempotent: a second run finds no `person:` label.

use rusqlite::params;
use serde_json::Value;

use crate::backend::storage::store::Store;

use super::{Migration, MigrationContext, MigrationError, MigrationScope, VerifyOutcome};

pub struct M0058PersonTriggerCreators;

impl Migration for M0058PersonTriggerCreators {
    fn id(&self) -> &'static str {
        "0058_person_trigger_creators"
    }

    fn scope(&self) -> MigrationScope {
        MigrationScope::Channel
    }

    fn description(&self) -> &'static str {
        "Record a person's trigger and job creators as operator, not a person label"
    }

    fn up(&self, ctx: &MigrationContext) -> Result<(), MigrationError> {
        if !ctx.shared_store_path.exists() {
            return Ok(());
        }
        // Never an error: a failed migration keeps AgentMux from starting, and this only repairs a label. Another
        // running AgentMux may hold the shared store busy.
        if let Err(e) = repair(&ctx.shared_store_path) {
            tracing::warn!(error = %e, "person_trigger_creators: not repaired");
        }
        Ok(())
    }

    fn verify(&self, ctx: &MigrationContext) -> VerifyOutcome {
        if !ctx.shared_store_path.exists() {
            return VerifyOutcome::Ok("no shared store".into());
        }
        match leftovers(&ctx.shared_store_path) {
            Ok(0) => VerifyOutcome::Ok("no trigger, job or version keeps a person: creator label".into()),
            Ok(n) => VerifyOutcome::Mismatch(format!("{n} stored creator label(s) still name a person")),
            Err(e) => VerifyOutcome::Error(e),
        }
    }
}

fn is_person_label(s: &str) -> bool {
    s.trim().starts_with("person:")
}

fn repair(shared: &std::path::Path) -> Result<(), String> {
    let store = Store::open_shared(shared).map_err(|e| format!("person_trigger_creators: open the shared store: {e}"))?;
    let conn = store.conn().lock().unwrap();
    let mut changed_triggers = 0usize;
    let rows: Vec<(String, String)> = {
        let mut stmt = conn
            .prepare("SELECT id, triggers FROM db_drone_definitions WHERE triggers IS NOT NULL AND triggers <> ''")
            .map_err(|e| format!("person_trigger_creators: read drones: {e}"))?;
        let mapped = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| format!("person_trigger_creators: read drones: {e}"))?;
        mapped.collect::<Result<Vec<_>, _>>().map_err(|e| format!("person_trigger_creators: read drones: {e}"))?
    };
    for (id, text) in rows {
        let Ok(mut value) = serde_json::from_str::<Value>(&text) else { continue };
        let Some(array) = value.as_array_mut() else { continue };
        let mut changed = false;
        for trigger in array {
            let Some(obj) = trigger.as_object_mut() else { continue };
            for key in ["created_by", "last_written_by"] {
                if obj.get(key).and_then(Value::as_str).is_some_and(is_person_label) {
                    obj.insert(key.to_string(), Value::String("operator".to_string()));
                    changed = true;
                }
            }
        }
        if changed {
            let text = serde_json::to_string(&value).map_err(|e| format!("person_trigger_creators: encode triggers: {e}"))?;
            conn.execute("UPDATE db_drone_definitions SET triggers = ?2 WHERE id = ?1", params![id, text])
                .map_err(|e| format!("person_trigger_creators: write triggers of {id}: {e}"))?;
            changed_triggers += 1;
        }
    }
    let jobs = conn
        .execute(
            "UPDATE db_jobs SET created_by = 'operator' WHERE created_by LIKE 'person:%'",
            [],
        )
        .map_err(|e| format!("person_trigger_creators: repair job creators: {e}"))?;
    let writers = conn
        .execute(
            "UPDATE db_jobs SET last_written_by = 'operator' WHERE last_written_by LIKE 'person:%'",
            [],
        )
        .map_err(|e| format!("person_trigger_creators: repair job writers: {e}"))?;
    let versions = conn
        .execute(
            "UPDATE db_drone_versions SET saved_by = 'operator' WHERE saved_by LIKE 'person:%'",
            [],
        )
        .map_err(|e| format!("person_trigger_creators: repair drone versions: {e}"))?;
    if changed_triggers + jobs + writers + versions > 0 {
        tracing::info!(
            changed_triggers,
            jobs,
            writers,
            versions,
            "person_trigger_creators: repaired person labels to operator"
        );
    }
    Ok(())
}

fn leftovers(shared: &std::path::Path) -> Result<usize, String> {
    let store = Store::open_shared(shared).map_err(|e| format!("person_trigger_creators: open: {e}"))?;
    let conn = store.conn().lock().unwrap();
    let mut n = 0usize;
    let mut stmt = conn
        .prepare("SELECT triggers FROM db_drone_definitions WHERE triggers IS NOT NULL AND triggers <> ''")
        .map_err(|e| format!("person_trigger_creators: read triggers: {e}"))?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| format!("person_trigger_creators: read triggers: {e}"))?;
    for text in rows {
        let Ok(text) = text else { continue };
        let Ok(value) = serde_json::from_str::<Value>(&text) else { continue };
        if let Some(array) = value.as_array() {
            for trigger in array {
                for key in ["created_by", "last_written_by"] {
                    if trigger.get(key).and_then(Value::as_str).is_some_and(is_person_label) {
                        n += 1;
                    }
                }
            }
        }
    }
    drop(stmt);
    let count = |sql: &str| -> Result<usize, String> {
        conn.query_row(sql, [], |r| r.get::<_, i64>(0))
            .map(|c| c as usize)
            .map_err(|e| format!("person_trigger_creators: count: {e}"))
    };
    n += count("SELECT COUNT(*) FROM db_jobs WHERE created_by LIKE 'person:%'")?;
    n += count("SELECT COUNT(*) FROM db_jobs WHERE last_written_by LIKE 'person:%'")?;
    n += count("SELECT COUNT(*) FROM db_drone_versions WHERE saved_by LIKE 'person:%'")?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::cron::CronJob;
    use crate::backend::storage::drone_store::DroneStore;
    use crate::backend::storage::drone_types::DroneDefinition;

    fn ctx(dir: &tempfile::TempDir, shared: &std::path::Path) -> MigrationContext {
        MigrationContext {
            home: dir.path().to_path_buf(),
            data_dir: dir.path().to_path_buf(),
            shared_store_path: shared.to_path_buf(),
            channel_store_path: dir.path().join("objects.db"),
        }
    }

    #[test]
    fn person_labels_become_operator_and_a_second_run_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("shared.db");
        let person = "person:p1 (AgentMux Web)";
        {
            let store = Store::open_shared(&shared).unwrap();
            store
                .drone_upsert(&DroneDefinition {
                    id: "d1".into(),
                    name: "made on the web".into(),
                    triggers: Some(vec![crate::backend::storage::drone_types::DroneTrigger {
                        id: "t1".into(),
                        name: "morning".into(),
                        created_by: person.into(),
                        last_written_by: person.into(),
                        ..Default::default()
                    }]),
                    ..Default::default()
                })
                .unwrap();
            store
                .cron_create(&CronJob {
                    id: "t1".into(),
                    name: "morning".into(),
                    created_by: person.into(),
                    last_written_by: person.into(),
                    ..Default::default()
                })
                .unwrap();
            store
                .conn()
                .lock()
                .unwrap()
                .execute(
                    "INSERT INTO db_drone_versions (drone_id, version, graph, hash, saved_at, saved_by) VALUES ('d1', 1, '{}', 'h', 0, ?1)",
                    [person],
                )
                .unwrap();
        }
        let m = M0058PersonTriggerCreators;
        m.up(&ctx(&dir, &shared)).unwrap();
        assert_eq!(m.verify(&ctx(&dir, &shared)), VerifyOutcome::Ok("no trigger, job or version keeps a person: creator label".into()));
        {
            let store = Store::open_shared(&shared).unwrap();
            let d = store.drone_get("d1").unwrap().unwrap();
            assert_eq!((d.triggers()[0].created_by.as_str(), d.triggers()[0].last_written_by.as_str()), ("operator", "operator"));
            let j = store.cron_get("t1").unwrap().unwrap();
            assert_eq!((j.created_by.as_str(), j.last_written_by.as_str()), ("operator", "operator"));
            let saved: String = store
                .conn()
                .lock()
                .unwrap()
                .query_row("SELECT saved_by FROM db_drone_versions WHERE drone_id = 'd1'", [], |r| r.get(0))
                .unwrap();
            assert_eq!(saved, "operator");
        }
        m.up(&ctx(&dir, &shared)).unwrap();
        assert_eq!(leftovers(&shared).unwrap(), 0);
    }

    #[test]
    fn a_shared_store_that_cannot_be_read_does_not_fail_the_migration() {
        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("shared.db");
        std::fs::write(&shared, "not a database\n".repeat(64)).unwrap();
        M0058PersonTriggerCreators.up(&ctx(&dir, &shared)).unwrap();
    }

    #[test]
    fn a_locked_shared_store_does_not_fail_the_migration() {
        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("shared.db");
        let store = Store::open_shared(&shared).unwrap();
        store
            .conn()
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO db_drone_versions (drone_id, version, graph, hash, saved_at, saved_by) VALUES ('d1', 1, '{}', 'h', 0, 'person:p1')",
                [],
            )
            .unwrap();
        // Another AgentMux in the middle of a write, for longer than the busy timeout.
        let other = rusqlite::Connection::open(&shared).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        M0058PersonTriggerCreators.up(&ctx(&dir, &shared)).unwrap();
        other.execute_batch("ROLLBACK").unwrap();
        assert_eq!(leftovers(&shared).unwrap(), 1, "the repair could not write");
    }
}

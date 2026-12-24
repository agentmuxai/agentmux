// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::cron::CronJob;
use crate::backend::storage::drone_store::DroneStore;
use crate::backend::storage::drone_types::{DroneDefinition, DroneTrigger};
use crate::backend::storage::store::Store;

fn job(id: &str, name: &str) -> CronJob {
    CronJob {
        id: id.into(),
        name: name.into(),
        owner: "uid-owner".into(),
        created_by: "agent-owner".into(),
        created_by_uid: "uid-owner".into(),
        enabled: true,
        trigger_kind: "cron".into(),
        expression: "0 9 * * *".into(),
        tz: "UTC".into(),
        action_kind: "message".into(),
        prompt: "say hi".into(),
        target: "agent-b".into(),
        ..Default::default()
    }
}

fn ctx(dir: &tempfile::TempDir, shared: &std::path::Path) -> MigrationContext {
    MigrationContext {
        home: dir.path().to_path_buf(),
        data_dir: dir.path().to_path_buf(),
        shared_store_path: shared.to_path_buf(),
        channel_store_path: dir.path().join("objects.db"),
    }
}

#[test]
fn jobs_move_into_drone_triggers_and_one_step_drones_with_nothing_lost() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("shared.db");
    {
        let store = Store::open_shared(&shared).unwrap();
        // A drone with a cron job that runs it, and a manual unconstrained job that folds into By hand.
        let drone = DroneDefinition {
            id: "d1".into(),
            name: "main".into(),
            triggers: Some(vec![]),
            ..Default::default()
        };
        store.drone_upsert(&drone).unwrap();
        let mut j1 = job("j1", "morning");
        j1.action_kind = "drone".into();
        j1.action = json!({ "kind": "drone", "drone_id": "d1" });
        store.cron_create(&j1).unwrap();
        let mut j2 = job("j2", "on demand");
        j2.trigger_kind = "manual".into();
        j2.action_kind = "drone".into();
        j2.action = json!({ "kind": "drone", "drone_id": "d1" });
        store.cron_create(&j2).unwrap();
        // Prompt, task and spawn jobs become one-step drones.
        store.cron_create(&job("j3", "say hi")).unwrap();
        let mut j4 = job("j4", "file it");
        j4.action_kind = "task".into();
        j4.action = json!({ "kind": "task", "title": "T", "payload": "B", "target": "agent-c" });
        store.cron_create(&j4).unwrap();
        let mut j5 = job("j5", "spawn it");
        j5.action_kind = "spawn".into();
        j5.action = json!({ "kind": "spawn", "leader": "agent-b", "brief": "do it" });
        store.cron_create(&j5).unwrap();
        // A job whose drone is missing stays readable, disabled.
        let mut j6 = job("j6", "orphan");
        j6.action_kind = "drone".into();
        j6.action = json!({ "kind": "drone", "drone_id": "gone" });
        store.cron_create(&j6).unwrap();
    }
    let ctx = ctx(&dir, &shared);
    M0056DroneTriggers.up(&ctx).unwrap();
    assert!(matches!(M0056DroneTriggers.verify(&ctx), VerifyOutcome::Ok(_)));

    {
        let store = Store::open_shared(&shared).unwrap();
        let main = store.drone_get("d1").unwrap().unwrap();
        assert_eq!(main.triggers().len(), 1);
        assert_eq!(main.triggers()[0].id, "j1");
        assert_eq!(main.triggers()[0].name, "morning");
        let row = store.cron_get("j1").unwrap().unwrap();
        assert_eq!(row.action_kind, "drone");
        assert_eq!(row.action["drone_id"], "d1");
        // The manual job folded into By hand: its row is gone, its alias points at the drone.
        assert!(store.cron_get("j2").unwrap().is_none());
        let conn = store.conn().lock().unwrap();
        let (trigger_id, drone_id): (String, String) = conn
            .query_row("SELECT trigger_id, drone_id FROM db_drone_trigger_aliases WHERE old_job_id = 'j2'", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!((trigger_id.as_str(), drone_id.as_str()), ("", "d1"));
        drop(conn);

        for (id, kind) in [("j3", "message"), ("j4", "task"), ("j5", "spawn")] {
            let row = store.cron_get(id).unwrap().unwrap();
            assert_eq!(row.action_kind, "drone", "{id}");
            let drone_id = row.action["drone_id"].as_str().unwrap().to_string();
            let made = store.drone_get(&drone_id).unwrap().unwrap();
            assert_eq!(made.triggers().len(), 1);
            assert_eq!(made.triggers()[0].id, id);
            assert_eq!(made.graph.nodes[0].data["kind"], kind, "{id}");
            let (agent, access_kind): (String, String) = store
                .conn()
                .lock()
                .unwrap()
                .query_row("SELECT agent, kind FROM db_drone_access WHERE drone_id = ?1", [&drone_id], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap();
            assert_eq!((agent.as_str(), access_kind.as_str()), ("agent-owner", "owner"), "the old job's agent owns its one-step drone");
            let version: (i64, String) = store
                .conn()
                .lock()
                .unwrap()
                .query_row("SELECT version, saved_by FROM db_drone_versions WHERE drone_id = ?1", [&drone_id], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap();
            assert_eq!((version.0, version.1.as_str()), (1, "migration"), "the one-step drone has its first saved version");
            // The old job id is the trigger id.
            assert_eq!(row.id, id);
        }
        let orphan = store.cron_get("j6").unwrap().unwrap();
        assert!(!orphan.enabled);
        assert_eq!(orphan.paused_reason, "drone missing");
    }

    // Idempotent: a second run changes nothing and still verifies.
    let before = leftovers(&shared).unwrap();
    M0056DroneTriggers.up(&ctx).unwrap();
    assert_eq!(leftovers(&shared).unwrap(), before);
    assert_eq!(before, 0);
}

#[test]
fn an_already_converted_job_is_not_converted_twice() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("shared.db");
    {
        let store = Store::open_shared(&shared).unwrap();
        let drone = DroneDefinition {
            id: "d1".into(),
            name: "main".into(),
            triggers: Some(vec![DroneTrigger { id: "j1".into(), name: "morning".into(), ..Default::default() }]),
            ..Default::default()
        };
        store.drone_upsert(&drone).unwrap();
        let mut row = job("j1", "morning");
        row.action_kind = "drone".into();
        row.action = json!({ "kind": "drone", "drone_id": "d1" });
        store.cron_create(&row).unwrap();
    }
    let ctx = ctx(&dir, &shared);
    M0056DroneTriggers.up(&ctx).unwrap();
    let store = Store::open_shared(&shared).unwrap();
    let main = store.drone_get("d1").unwrap().unwrap();
    assert_eq!(main.triggers().len(), 1, "no duplicate trigger");
    assert_eq!(store.drone_list().unwrap().len(), 1, "no extra one-step drone");
}

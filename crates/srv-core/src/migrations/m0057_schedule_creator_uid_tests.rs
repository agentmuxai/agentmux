// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::super::m0056_drone_triggers::M0056DroneTriggers;
use super::*;

const NOW: i64 = 1_800_000_000_000;

/// A prompt job as it was stored before the creator's id was: a name, no id.
fn job(id: &str, created_by: &str) -> CronJob {
    CronJob {
        id: id.into(),
        name: format!("{id} name"),
        created_by: created_by.into(),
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

/// The store after 0056 has made each job a one-step drone.
fn migrated(jobs: &[CronJob]) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("shared.db");
    {
        let store = Store::open_shared(&shared).unwrap();
        for j in jobs {
            store.cron_create(j).unwrap();
        }
    }
    let ctx = MigrationContext {
        home: dir.path().to_path_buf(),
        data_dir: dir.path().to_path_buf(),
        shared_store_path: shared.clone(),
        channel_store_path: dir.path().join("objects.db"),
    };
    M0056DroneTriggers.up(&ctx).unwrap();
    let store = Store::open_shared(&shared).unwrap();
    (dir, store)
}

fn owner_of(store: &Store, drone_id: &str) -> Option<String> {
    store
        .conn()
        .lock()
        .unwrap()
        .query_row("SELECT agent FROM db_drone_access WHERE drone_id = ?1 AND kind = 'owner'", params![drone_id], |r| r.get(0))
        .ok()
}

fn state_of(store: &Store, id: &str) -> (CronJob, crate::backend::storage::drone_types::DroneTrigger) {
    let job = store.cron_get(id).unwrap().unwrap();
    let drone = store.drone_get(drone_of(&job)).unwrap().unwrap();
    let trigger = drone.triggers().iter().find(|t| t.id == id).unwrap().clone();
    (job, trigger)
}

#[test]
fn a_schedule_whose_creator_is_one_agent_gets_its_id_and_its_drone() {
    let (_dir, store) = migrated(&[job("j1", "AgentX")]);
    // What 0056 leaves: no id and no owner, so every run is refused.
    let (before, _) = state_of(&store, "j1");
    assert_eq!((before.created_by_uid.as_str(), owner_of(&store, drone_of(&before))), ("", None));

    backfill(&store, &[("agentx".to_string(), "uid-x".to_string())], true, NOW);

    let (job, trigger) = state_of(&store, "j1");
    assert_eq!((job.created_by_uid.as_str(), job.owner_uid(), job.enabled), ("uid-x", "uid-x", true));
    assert_eq!((trigger.created_by_uid.as_str(), trigger.owner.as_str(), trigger.enabled), ("uid-x", "uid-x", true));
    assert_eq!(owner_of(&store, drone_of(&job)).as_deref(), Some("agentx"));
}

#[test]
fn a_schedule_whose_creator_cannot_be_told_is_paused_with_the_reason() {
    let (_dir, store) = migrated(&[job("j-ghost", "ghost"), job("j-twins", "twin"), job("j-mine", "operator")]);
    let agents = [("twin".to_string(), "uid-1".to_string()), ("twin".to_string(), "uid-2".to_string())];

    backfill(&store, &agents, true, NOW);

    for id in ["j-ghost", "j-twins"] {
        let (job, trigger) = state_of(&store, id);
        assert_eq!((job.created_by_uid.as_str(), job.enabled, job.paused_reason.as_str()), ("", false, UNKNOWN_CREATOR), "{id}");
        assert_eq!((trigger.enabled, trigger.paused_reason.as_str()), (false, UNKNOWN_CREATOR), "{id}");
        assert_eq!(owner_of(&store, drone_of(&job)), None, "{id}");
    }
    let (mine, _) = state_of(&store, "j-mine");
    assert_eq!((mine.enabled, mine.paused_reason.as_str()), (true, ""), "the person's own schedule");
}

#[test]
fn nothing_is_paused_when_not_every_agent_could_be_seen() {
    let (_dir, store) = migrated(&[job("j1", "ghost")]);
    backfill(&store, &[], false, NOW);
    assert!(state_of(&store, "j1").0.enabled);
}

#[test]
fn one_row_that_cannot_be_read_does_not_stop_the_others() {
    let (_dir, store) = migrated(&[job("j-bad", "agentx"), CronJob { created_at: 1, ..job("j-after", "agentx") }]);
    // A count that is not a number: this row can't be read.
    store.conn().lock().unwrap().execute("UPDATE db_jobs SET fire_count = 'many' WHERE id = 'j-bad'", []).unwrap();
    assert!(store.cron_get("j-bad").is_err());

    backfill(&store, &[("agentx".to_string(), "uid-x".to_string())], true, NOW);

    let (job, trigger) = state_of(&store, "j-after");
    assert_eq!((job.created_by_uid.as_str(), trigger.created_by_uid.as_str()), ("uid-x", "uid-x"));
}

#[test]
fn an_agent_record_that_cannot_be_read_means_not_every_agent_is_seen() {
    let dir = tempfile::tempdir().unwrap();
    let defs = DefinitionStore::open(dir.path().to_path_buf()).unwrap();
    assert!(every_agent_readable(&defs));
    std::fs::write(dir.path().join("uid-newer.json"), "{ not a record").unwrap();
    assert!(!every_agent_readable(&defs));
}

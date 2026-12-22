// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Schedules an agent made before the creator's id was recorded. A drone job with a creator's name and no id is refused at
//! every run ("its creator is unknown") while it still shows as on. Where the name is exactly one agent's, its id is filled
//! in, with the owner of the one-step drone 0056 made for the job, and the usual checks on an agent's drone job apply. Any
//! other is paused with the reason: no run goes ahead for a creator that can't be told.

use std::sync::Arc;

use rusqlite::params;

use crate::backend::jobs::BY_OPERATOR;
use crate::backend::storage::cron::CronJob;
use crate::backend::storage::drone_store::DroneStore;
use crate::backend::storage::store::Store;
use crate::registry::{resolve_shared_definitions_dir, DefinitionStore};

use super::{Migration, MigrationContext, MigrationError, MigrationScope};

pub const UNKNOWN_CREATOR: &str = "paused: AgentMux can't tell which agent made this schedule. Create it again to have it run";

pub struct M0057ScheduleCreatorUid;

impl Migration for M0057ScheduleCreatorUid {
    fn id(&self) -> &'static str {
        "0057_schedule_creator_uid"
    }

    fn scope(&self) -> MigrationScope {
        MigrationScope::Channel
    }

    fn description(&self) -> &'static str {
        "Fill in the creator of schedules an agent made before its id was recorded, and pause those whose creator can't be told"
    }

    fn up(&self, ctx: &MigrationContext) -> Result<(), MigrationError> {
        // Never an error: a failed migration keeps AgentMux from starting, and no schedule's creator is worth that.
        if let Err(e) = run(ctx) {
            tracing::warn!(error = %e, "schedule_creator_uid: not run");
        }
        Ok(())
    }
}

fn run(ctx: &MigrationContext) -> Result<(), String> {
    if !ctx.shared_store_path.exists() || !ctx.channel_store_path.exists() {
        return Ok(());
    }
    let store = Store::open_shared(&ctx.shared_store_path).map_err(|e| format!("open the shared store: {e}"))?;
    let mstore = Arc::new(Store::open(&ctx.channel_store_path).map_err(|e| format!("open the channel store: {e}"))?);
    // Agents of every channel. Without them an unmatched name may only be one not seen, so nothing is paused then.
    let mut every_agent_seen = false;
    if let Some(dir) = resolve_shared_definitions_dir() {
        match DefinitionStore::open(dir) {
            Ok(defs) => {
                every_agent_seen = every_agent_readable(&defs);
                if !every_agent_seen {
                    tracing::warn!("schedule_creator_uid: not every agent record can be read; pausing nothing");
                }
                mstore.set_def_registry(Arc::new(defs));
            }
            Err(e) => tracing::warn!(error = %e, "schedule_creator_uid: the agent registry didn't open; pausing nothing"),
        }
    }
    let agents: Vec<(String, String)> =
        mstore.agent_def_list().map_err(|e| format!("list agents: {e}"))?.into_iter().map(|d| (d.slug, d.id)).collect();
    backfill(&store, &agents, every_agent_seen, agentmux_common::time::now_ms());
    Ok(())
}

/// Whether every agent of every channel can be read. Without that, a name nothing matches may only be one not seen.
fn every_agent_readable(defs: &DefinitionStore) -> bool {
    defs.list_active().is_ok() && defs.list_unreadable().is_ok_and(|bad| bad.is_empty())
}

/// The id of the one agent whose slug is `name`, if there is exactly one.
fn only_agent<'a>(agents: &'a [(String, String)], name: &str) -> Option<&'a str> {
    let mut matches = agents.iter().filter(|(slug, _)| !name.is_empty() && slug.eq_ignore_ascii_case(name)).map(|(_, uid)| uid.as_str());
    let first = matches.next()?;
    matches.all(|other| other == first).then_some(first)
}

/// Every drone job an agent made that has no creator id: `agents` is `(slug, uid)`. Jobs are read one at a time, and
/// one that can't be read or written is logged and passed over.
pub(crate) fn backfill(store: &Store, agents: &[(String, String)], pause_unknown: bool, now_ms: i64) {
    let ids = match job_ids(store) {
        Ok(ids) => ids,
        Err(e) => return tracing::warn!(error = %e, "schedule_creator_uid: the jobs can't be read; nothing changed"),
    };
    for id in ids {
        if let Err(e) = one_job(store, &id, agents, pause_unknown, now_ms) {
            tracing::warn!(job = %id, error = %e, "schedule_creator_uid: job passed over");
        }
    }
}

fn job_ids(store: &Store) -> rusqlite::Result<Vec<String>> {
    let conn = store.conn().lock().unwrap();
    let mut stmt = conn.prepare("SELECT id FROM db_jobs ORDER BY created_at ASC")?;
    let ids = stmt.query_map([], |r| r.get::<_, String>(0))?.filter_map(Result::ok).collect();
    Ok(ids)
}

fn one_job(store: &Store, id: &str, agents: &[(String, String)], pause_unknown: bool, now_ms: i64) -> Result<(), String> {
    let Some(job) = store.cron_get(id).map_err(|e| e.to_string())? else {
        return Ok(());
    };
    if job.action_kind != "drone" || !job.created_by_uid.trim().is_empty() || job.created_by == BY_OPERATOR {
        return Ok(());
    }
    match only_agent(agents, job.created_by.trim()) {
        Some(uid) => restore(store, &job, uid, now_ms),
        None if pause_unknown && job.enabled => pause(store, &job),
        None => Ok(()),
    }
}

fn drone_of(job: &CronJob) -> &str {
    job.action.get("drone_id").and_then(serde_json::Value::as_str).unwrap_or("")
}

fn restore(store: &Store, job: &CronJob, uid: &str, now_ms: i64) -> Result<(), String> {
    let failed = |e: rusqlite::Error| e.to_string();
    store
        .conn()
        .lock()
        .unwrap()
        .execute("UPDATE db_jobs SET created_by_uid = ?1, owner = CASE WHEN owner = '' THEN ?1 ELSE owner END WHERE id = ?2", params![uid, job.id])
        .map_err(failed)?;
    change_trigger(store, job, |t| {
        t.created_by_uid = uid.to_string();
        if t.owner.trim().is_empty() {
            t.owner = uid.to_string();
        }
    })?;
    // Only the one-step drone 0056 made for this job becomes the agent's: an older job may run a drone that is someone's.
    store
        .conn()
        .lock()
        .unwrap()
        .execute(
            "INSERT OR IGNORE INTO db_drone_access (drone_id, agent, kind, set_at, set_by)
             SELECT ?1, ?2, 'owner', ?3, 'migration'
              WHERE EXISTS (SELECT 1 FROM db_drone_versions WHERE drone_id = ?1 AND version = 1 AND saved_by = 'migration')
                AND NOT EXISTS (SELECT 1 FROM db_drone_access WHERE drone_id = ?1 AND kind = 'owner')",
            params![drone_of(job), job.created_by.trim().to_ascii_lowercase(), now_ms],
        )
        .map_err(failed)?;
    Ok(())
}

fn pause(store: &Store, job: &CronJob) -> Result<(), String> {
    store
        .conn()
        .lock()
        .unwrap()
        .execute("UPDATE db_jobs SET enabled = 0, paused_reason = ?1 WHERE id = ?2", params![UNKNOWN_CREATOR, job.id])
        .map_err(|e| e.to_string())?;
    change_trigger(store, job, |t| {
        t.enabled = false;
        t.paused_reason = UNKNOWN_CREATOR.to_string();
    })
}

/// The drone's copy of the job's trigger follows the row, so a later save doesn't put the old one back.
fn change_trigger(store: &Store, job: &CronJob, change: impl FnOnce(&mut crate::backend::storage::drone_types::DroneTrigger)) -> Result<(), String> {
    let Some(mut drone) = store.drone_get(drone_of(job)).map_err(|e| format!("drone: {e}"))? else {
        return Ok(());
    };
    let Some(trigger) = drone.triggers.as_mut().and_then(|list| list.iter_mut().find(|t| t.id == job.id)) else {
        return Ok(());
    };
    change(trigger);
    store.drone_upsert(&drone).map_err(|e| format!("drone: {e}"))?;
    Ok(())
}

#[cfg(test)]
#[path = "m0057_schedule_creator_uid_tests.rs"]
mod tests;

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Runs: the Drone pane's history (docs/specs/SPEC_DRONES_OWN_TRIGGERS_RUNS_2026_12_20.md §3.5 and §9 item 2/3).
//!
//! One read model over the run ledger (`db_job_runs`, every run and skipped/missed/pending row) and the Drone run rows
//! (`db_drone_runs`, the step trace): a triggered execution is one row (ledger id, `drone_run_id` links its steps); a
//! ledger row with no Drone execution is a skipped/missed/failed row of its trigger. The top strip's next runs come
//! from each drone's enabled triggers and their scheduler rows. `jobs.list`/`jobs.runs` stay for older callers.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use agentmux_common::time::now_ms;

use crate::backend::jobs::{self, RunLedger};
use crate::backend::jobs::verdict;
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::COMMAND_RUNS_LIST;
use crate::backend::storage::cron::CronJob;
use crate::backend::storage::drone_store::DroneStore;
use crate::backend::storage::job_runs::{infra, reason, state, JobFlag, JobRun};
use crate::drone::types::{DroneDefinition, DroneTrigger};
use crate::server::app_api::jobs::DroppedEvents;
use crate::server::AppState;

const LIMIT_DEFAULT: i64 = 50;
const LIMIT_MAX: i64 = 200;
/// How many ledger rows one request reads when a Rust-side filter (source/result) is on.
const FILTER_READ: i64 = 1000;

#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RunsListRequest {
    /// Only runs of this drone (its own runs and its triggers' runs, including old job-id aliases).
    #[serde(default)]
    #[ts(optional)]
    pub drone_id: Option<String>,
    /// `all` (default), `triggers`, `manual` or `cloud`.
    #[serde(default)]
    #[ts(optional)]
    pub source: Option<String>,
    /// `all` (default), `failing`, `running`, or a result word (done, failed, cancelled, stopped, replaced, waiting,
    /// needs_attention, skipped, missed, pending, lost, passed_on).
    #[serde(default)]
    #[ts(optional)]
    pub result: Option<String>,
    #[serde(default)]
    #[ts(optional, type = "number")]
    pub limit: Option<i64>,
    /// Page: runs that started before this (ms epoch).
    #[serde(default)]
    #[ts(optional, type = "number")]
    pub before: Option<i64>,
}

/// One enabled trigger's next run (or "when an event arrives"), for the strip at the top of Runs and the When to run
/// tiles.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct NextRunEntry {
    pub drone_id: String,
    pub drone_name: String,
    pub trigger_id: String,
    pub trigger_name: String,
    /// `cron`, `every`, `once`, `manual` or `event`.
    pub trigger_kind: String,
    /// `number|null`: ms epoch, or null for an event trigger / unknown schedule.
    #[ts(type = "number | null")]
    pub next_run_ms: Option<i64>,
    /// True for an event trigger (fires when its event arrives, has no next clock time).
    pub event_only: bool,
    /// A run of this drone (or trigger) is going now.
    pub running: bool,
    /// The trigger is paused (kept for a UI that lists paused triggers too).
    pub paused: bool,
    pub paused_reason: String,
}

/// One run in the unified history: the ledger row (`JobRun` fields flattened) plus its Drone join and display labels.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RunRow {
    #[serde(flatten)]
    #[ts(flatten)]
    pub run: JobRun,
    /// `running`, `done`, `failed`, `cancelled`, `stopped`, `replaced`, `waiting`, `needs_attention`, `skipped`, `missed`, `pending`, `lost` or `passed_on`.
    #[ts(type = r#""running" | "done" | "failed" | "cancelled" | "stopped" | "replaced" | "waiting" | "needs_attention" | "skipped" | "missed" | "pending" | "lost" | "passed_on""#)]
    pub result: String,
    /// The run is a failure worth showing (verdict::run_failed).
    pub failing: bool,
    /// `trigger`, `manual`, `agent`, `catch_up`, `retry` or `cloud`.
    #[ts(type = r#""trigger" | "manual" | "agent" | "catch_up" | "retry" | "cloud""#)]
    pub source: String,
    /// The trigger's name; `""` for a run started by hand or an agent, or when the trigger is gone.
    pub trigger_name: String,
    /// The drone's id; `""` for a cloud run or when the drone is gone.
    pub drone_id: String,
    pub drone_name: String,
    /// The drone is no longer on this computer (deleted or absent); the run's recorded result stays.
    pub drone_gone: bool,
    /// The Drone run row holding the step trace (`db_drone_runs.id`), or null for a run with no steps.
    #[ts(type = "string | null")]
    pub drone_run_id: Option<String>,
    pub has_steps: bool,
    /// A cloud job's "Run now" link / what to ask its owner; null otherwise.
    #[ts(type = "string | null")]
    pub cloud_run_now_link: Option<String>,
    #[ts(type = "string | null")]
    pub cloud_run_now_ask_owner: Option<String>,
}

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RunsListResult {
    pub next_runs: Vec<NextRunEntry>,
    pub runs: Vec<RunRow>,
    /// Pause all, while the operator has it on.
    pub paused_all: Option<JobFlag>,
    #[ts(type = "number")]
    pub now_ms: i64,
    /// Cloud events dropped since start-up, by reason.
    pub dropped: Vec<DroppedEvents>,
    /// More runs match after this page (use the last `run.started_at_ms` as `before`).
    pub has_more: bool,
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_RUNS_LIST, move |req: RunsListRequest, _ctx| {
        let s = s.clone();
        async move { list(&s, req).await }
    });
}

fn ledger(state: &AppState) -> Result<Arc<RunLedger>, String> {
    state.cron_scheduler.runs().cloned().ok_or_else(|| "the run ledger isn't ready".to_string())
}

/// What a `pending` run that has ended came to; `None` for any other run. The ledger keeps its state, so an end time is
/// what says it waits no more.
pub(crate) fn ended_pending(run: &JobRun) -> Option<&'static str> {
    if run.state != state::PENDING || run.ended_at_ms.is_none() {
        return None;
    }
    Some(match run.reason.as_str() {
        reason::EXPIRED => "missed",
        reason::PASSED_ON => "passed_on",
        _ => "skipped",
    })
}

/// Stopped by a person, or replaced by the job's next run, and no failure: a result of its own.
fn cut_short(run: &JobRun) -> Option<&'static str> {
    if run.ended_at_ms.is_none() || verdict::run_failed(run) || !matches!(run.outcome.as_str(), "" | "unknown") {
        return None;
    }
    if run.reason == reason::STOPPED {
        return Some("stopped");
    }
    (run.reason == reason::OVERLAP && run.infra == infra::INTERRUPTED).then_some("replaced")
}

fn result_of(run: &JobRun, drone_run: Option<&crate::drone::types::DroneRun>) -> String {
    if let Some(result) = cut_short(run).or_else(|| ended_pending(run)) {
        return result.to_string();
    }
    if matches!(run.state.as_str(), "skipped" | "missed" | "pending" | "lost") {
        return run.state.clone();
    }
    let drone_run = drone_run.filter(|_| run.links[crate::backend::jobs::held::SENT_FROM_HOLD] != serde_json::json!(true));
    if let Some(d) = drone_run {
        if matches!(run.state.as_str(), "scheduled" | "running") && matches!(d.status.as_str(), "done" | "failed" | "interrupted" | "cancelled") {
            return "running".to_string();
        }
        return match d.status.as_str() {
            "running" => "running".to_string(),
            "done" => "done".to_string(),
            "failed" | "interrupted" => "failed".to_string(),
            "cancelled" => "cancelled".to_string(),
            "waiting" => "waiting".to_string(),
            "needs_attention" => "needs_attention".to_string(),
            other => other.to_string(),
        };
    }
    match run.state.as_str() {
        "scheduled" | "running" | "pending" => "running".to_string(),
        "finished" => {
            if run.outcome == "failed" || (!run.infra.is_empty() && run.infra != "ok") {
                "failed".to_string()
            } else {
                "done".to_string()
            }
        }
        other => other.to_string(),
    }
}

pub(crate) fn source_of(run: &JobRun) -> &'static str {
    if run.job_source == jobs::SOURCE_CLOUD {
        return "cloud";
    }
    if run.job_source == jobs::SOURCE_DRONE {
        return if run.triggered_by.is_empty() || run.triggered_by == jobs::BY_OPERATOR || run.triggered_by == jobs::BY_SCHEDULER {
            "manual"
        } else {
            "agent"
        };
    }
    match run.trigger.as_str() {
        "manual" => "manual",
        "catch_up" => "catch_up",
        "retry" => "retry",
        _ => "trigger",
    }
}

fn source_matches(filter: &str, source: &str) -> bool {
    match filter {
        "" | "all" => true,
        "triggers" => matches!(source, "trigger" | "catch_up" | "retry"),
        "manual" => matches!(source, "manual" | "agent"),
        "cloud" => source == "cloud",
        other => other == source,
    }
}

fn result_matches(filter: &str, row: &RunRow) -> bool {
    match filter {
        "" | "all" => true,
        "failing" => row.failing,
        "running" => matches!(row.result.as_str(), "running" | "pending" | "waiting"),
        other => row.result == other,
    }
}

/// The drone's trigger ids, its id, and every old job-id alias that points at it.
fn ids_of_drone(drone_id: &str, drones: &[DroneDefinition], aliases: &HashMap<String, String>) -> Vec<String> {
    let mut ids = vec![drone_id.to_string()];
    if let Some(d) = drones.iter().find(|d| d.id == drone_id) {
        for t in d.triggers() {
            ids.push(t.id.clone());
        }
    }
    for (old, d) in aliases {
        if d == drone_id && !ids.iter().any(|x| x == old) {
            ids.push(old.clone());
        }
    }
    ids
}

fn load_aliases(state: &AppState) -> HashMap<String, String> {
    let mut aliases: HashMap<String, String> = HashMap::new();
    let conn = state.id_store.conn().lock().unwrap();
    if let Ok(mut stmt) = conn.prepare("SELECT old_job_id, drone_id FROM db_drone_trigger_aliases WHERE drone_id <> ''") {
        if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
            for (old, drone_id) in rows.flatten() {
                aliases.insert(old, drone_id);
            }
        }
    };
    aliases
}

fn cloud_run_now_map() -> HashMap<String, (Option<String>, Option<String>)> {
    let mut cloud_run_now: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
    if let Some(service) = crate::backend::job_templates::service() {
        for t in service.approved_clouds() {
            let link = t.manifest.run_now.as_ref().and_then(|r| r.link.clone());
            let ask = t.manifest.run_now.as_ref().and_then(|r| r.ask_owner.clone());
            cloud_run_now.insert(t.id.clone(), (link, ask));
        }
    }
    cloud_run_now
}

fn drone_of_job(
    job_id: &str,
    trigger_owner: &HashMap<String, (String, String, DroneTrigger)>,
    drones: &[DroneDefinition],
    aliases: &HashMap<String, String>,
) -> Option<(String, String)> {
    if let Some((did, dname, _)) = trigger_owner.get(job_id) {
        return Some((did.clone(), dname.clone()));
    }
    if let Some(d) = drones.iter().find(|d| d.id == job_id) {
        return Some((d.id.clone(), d.name.clone()));
    }
    aliases.get(job_id).cloned().map(|did| {
        let name = drones.iter().find(|d| d.id == did).map(|d| d.name.clone()).unwrap_or_default();
        (did, name)
    })
}

fn row_for(
    run: JobRun,
    source: String,
    drone_run: Option<&crate::drone::types::DroneRun>,
    trigger_owner: &HashMap<String, (String, String, DroneTrigger)>,
    drones: &[DroneDefinition],
    aliases: &HashMap<String, String>,
    cloud_run_now: &HashMap<String, (Option<String>, Option<String>)>,
) -> RunRow {
    let drone_run_id = run
        .links
        .get("drone_run_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| (run.job_source == jobs::SOURCE_DRONE).then(|| run.id.clone()));
    let result = result_of(&run, drone_run);
    let failing = verdict::run_failed(&run);
    let cloud = source == "cloud";
    let (drone_id, drone_name, drone_gone, trigger_name, cloud_link, cloud_ask) = if cloud {
        (
            String::new(),
            run.job_name.clone(),
            false,
            String::new(),
            cloud_run_now.get(&run.job_id).and_then(|c| c.0.clone()),
            cloud_run_now.get(&run.job_id).and_then(|c| c.1.clone()),
        )
    } else {
        let trigger_name = match trigger_owner.get(&run.job_id) {
            Some((_, _, t)) => t.name.clone(),
            None if matches!(source.as_str(), "trigger" | "catch_up" | "retry") => run.job_name.clone(),
            None => String::new(),
        };
        match drone_of_job(&run.job_id, trigger_owner, drones, aliases) {
            Some((id, name)) => (id, name, false, trigger_name, None, None),
            None => {
                let id = if run.job_source == jobs::SOURCE_DRONE { run.job_id.clone() } else { String::new() };
                let name = if run.job_source == jobs::SOURCE_DRONE { run.job_name.clone() } else { String::new() };
                (id, name, true, trigger_name, None, None)
            }
        }
    };
    let has_steps = drone_run.is_some();
    RunRow {
        run,
        result,
        failing,
        source,
        trigger_name,
        drone_id,
        drone_name,
        drone_gone,
        has_steps,
        drone_run_id,
        cloud_run_now_link: cloud_link,
        cloud_run_now_ask_owner: cloud_ask,
    }
}

fn next_runs_of(
    drones: &[DroneDefinition],
    engine_by_id: &HashMap<String, CronJob>,
    running_ids: &HashSet<String>,
    now: i64,
) -> Vec<NextRunEntry> {
    let mut next_runs: Vec<NextRunEntry> = Vec::new();
    for d in drones {
        for t in d.triggers() {
            if !t.enabled || t.kind == "manual" {
                continue;
            }
            let row = engine_by_id.get(&t.id);
            let next_run_ms = row.and_then(|r| crate::backend::jobs::next_slot_after(r, now));
            next_runs.push(NextRunEntry {
                drone_id: d.id.clone(),
                drone_name: d.name.clone(),
                trigger_id: t.id.clone(),
                trigger_name: t.name.clone(),
                trigger_kind: t.kind.clone(),
                next_run_ms,
                event_only: t.kind == "event",
                running: running_ids.contains(&t.id) || running_ids.contains(&d.id),
                paused: false,
                paused_reason: String::new(),
            });
        }
    }
    next_runs.sort_by(|a, b| {
        let key = |e: &NextRunEntry| e.next_run_ms.unwrap_or(i64::MAX);
        key(a)
            .cmp(&key(b))
            .then_with(|| a.drone_name.to_lowercase().cmp(&b.drone_name.to_lowercase()))
            .then_with(|| a.trigger_name.to_lowercase().cmp(&b.trigger_name.to_lowercase()))
    });
    next_runs
}

pub(super) async fn list(state: &AppState, req: RunsListRequest) -> Result<RunsListResult, String> {
    let ledger = ledger(state)?;
    let limit = req.limit.unwrap_or(LIMIT_DEFAULT).clamp(1, LIMIT_MAX);
    let filter_source = req.source.clone().unwrap_or_else(|| "all".to_string());
    let filter_result = req.result.clone().unwrap_or_else(|| "all".to_string());
    let filtered = filter_source != "all" || filter_result != "all";
    let fetch = if filtered { FILTER_READ } else { limit + 1 };
    let st = state.clone();
    tokio::task::spawn_blocking(move || {
        let now = now_ms();
        let jobs_store = crate::server::cron::jobs_store(&st);
        let engine_rows = match &jobs_store {
            Some(s) => s.cron_list().unwrap_or_default(),
            None => Vec::new(),
        };
        let engine_by_id: HashMap<String, CronJob> = engine_rows.iter().map(|j| (j.id.clone(), j.clone())).collect();
        let drones = st.id_store.drone_list().unwrap_or_default();
        let mut trigger_owner: HashMap<String, (String, String, DroneTrigger)> = HashMap::new();
        for d in &drones {
            for t in d.triggers() {
                trigger_owner.insert(t.id.clone(), (d.id.clone(), d.name.clone(), t.clone()));
            }
        }
        let aliases = load_aliases(&st);
        let id_filter: Option<Vec<String>> = req.drone_id.as_ref().map(|did| ids_of_drone(did, &drones, &aliases));
        let raw = ledger
            .store()
            .job_runs_recent(fetch, req.before, id_filter.as_deref())
            .map_err(|e| e.to_string())?;
        let raw_hit_cap = raw.len() >= fetch as usize;
        // Cloud run-now info by job id.
        let cloud_run_now = cloud_run_now_map();
        let occupying: HashSet<String> = ledger
            .store()
            .job_runs_occupying()
            .map(|rows| rows.into_iter().map(|r| r.job_id).collect())
            .unwrap_or_default();
        let mut rows: Vec<RunRow> = Vec::new();
        for run in raw.into_iter() {
            let source = source_of(&run).to_string();
            if !source_matches(&filter_source, &source) {
                continue;
            }
            let drone_run_id = run
                .links
                .get("drone_run_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| (run.job_source == jobs::SOURCE_DRONE).then(|| run.id.clone()));
            let drone_run = drone_run_id.as_deref().and_then(|id| st.mstore.drone_run_get(id).ok().flatten());
            let row = row_for(run, source, drone_run.as_ref(), &trigger_owner, &drones, &aliases, &cloud_run_now);
            if !result_matches(&filter_result, &row) {
                continue;
            }
            rows.push(row);
        }
        let has_more = rows.len() > limit as usize || (filtered && raw_hit_cap);
        rows.truncate(limit as usize);
        let mut running_ids: HashSet<String> = occupying.clone();
        for row in &rows {
            if matches!(row.result.as_str(), "running" | "pending" | "waiting") {
                if !row.run.job_id.is_empty() {
                    running_ids.insert(row.run.job_id.clone());
                }
                if !row.drone_id.is_empty() {
                    running_ids.insert(row.drone_id.clone());
                }
            }
        }
        let next_runs = next_runs_of(&drones, &engine_by_id, &running_ids, now);
        let paused_all = ledger.paused_all();
        let dropped = crate::backend::jobs::cloud_events::drops()
            .into_iter()
            .map(|(reason, count)| DroppedEvents { reason: reason.to_string(), count })
            .collect();
        Ok(RunsListResult { next_runs, runs: rows, paused_all, now_ms: now, dropped, has_more })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(job_id: &str, source: &str, trigger: &str, state: &str) -> JobRun {
        JobRun::new("r1", job_id, source, "Nightly", trigger, state, 0)
    }

    #[test]
    fn a_run_sent_from_the_hold_shows_its_turn_and_not_the_step_that_held_it() {
        let mut landed = run("j1", "cron", "schedule", "finished");
        landed.infra = "ok".into();
        landed.links = serde_json::json!({ "sent_from_hold": true });
        let held_step = crate::drone::types::DroneRun {
            id: "dr1".into(),
            drone_id: "d1".into(),
            status: "failed".into(),
            started_at: 0,
            ended_at: 1,
            block_states: Default::default(),
            output: String::new(),
            error: "held".into(),
        };
        assert_eq!(result_of(&landed, Some(&held_step)), "done");
    }

    #[test]
    fn source_words_follow_the_ledger() {
        assert_eq!(source_of(&run("d1", "drone", "manual", "running")), "manual");
        let mut by_agent = run("d1", "drone", "manual", "running");
        by_agent.triggered_by = "agent-b".into();
        assert_eq!(source_of(&by_agent), "agent");
        assert_eq!(source_of(&run("t1", "cron", "schedule", "finished")), "trigger");
        assert_eq!(source_of(&run("t1", "cron", "catch_up", "finished")), "catch_up");
        assert_eq!(source_of(&run("c1", "cloud", "schedule", "finished")), "cloud");
    }

    #[test]
    fn a_skipped_or_missed_row_keeps_its_result() {
        assert_eq!(result_of(&run("t1", "cron", "schedule", "skipped"), None), "skipped");
        assert_eq!(result_of(&run("t1", "cron", "schedule", "missed"), None), "missed");
        // Stopped by a person, or replaced by the next run: its own result, unless it failed or reported one.
        let mut cut = run("t1", "cron", "schedule", "missed");
        (cut.reason, cut.ended_at_ms, cut.links) = ("stopped".into(), Some(2), serde_json::json!({ "by_person": true }));
        assert_eq!(result_of(&cut, None), "stopped");
        cut.links = serde_json::json!({});
        assert_eq!(result_of(&cut, None), "missed");
        let mut cut = run("t1", "cron", "schedule", "finished");
        (cut.reason, cut.infra, cut.ended_at_ms) = ("overlap".into(), "interrupted".into(), Some(2));
        assert_eq!(result_of(&cut, None), "replaced");
        cut.outcome = "failed".into();
        assert_eq!(result_of(&cut, None), "failed");
        let mut ok = run("t1", "cron", "schedule", "finished");
        ok.outcome = "ok".into();
        ok.infra = "ok".into();
        assert_eq!(result_of(&ok, None), "done");
        let mut failed = ok.clone();
        failed.outcome = "failed".into();
        assert_eq!(result_of(&failed, None), "failed");
    }

    #[test]
    fn a_pending_run_that_has_ended_is_not_shown_as_waiting() {
        let mut ended = run("t1", "cron", "schedule", "pending");
        assert_eq!(result_of(&ended, None), "pending");
        ended.ended_at_ms = Some(1);
        for (why, result) in [(reason::PAUSED, "skipped"), (reason::SUPERSEDED, "skipped"), (reason::EXPIRED, "missed")] {
            ended.reason = why.into();
            assert_eq!(result_of(&ended, None), result, "{why}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn runs_list_joins_a_triggered_run_to_its_drone_steps_and_lists_next_runs() {
        let mut state = crate::server::tests::test_state();
        crate::server::cron::use_test_store_for_jobs(&mut state);
        let ledger = RunLedger::new(state.identity_store.clone(), Some(state.mstore.clone()), state.broker.clone());
        ledger.install_jobs(state.mstore.clone());
        state.cron_scheduler.install_runs(ledger);
        let trigger = DroneTrigger {
            id: "trg-1".into(),
            name: "Morning".into(),
            kind: "cron".into(),
            cron: "0 9 * * *".into(),
            tz: "UTC".into(),
            ..Default::default()
        };
        let drone = DroneDefinition { name: "Digest".into(), triggers: Some(vec![trigger]), ..Default::default() };
        let saved = crate::server::drone_handlers::upsert_drone_as(&state, drone, "operator").unwrap();

        let mut ledger_run = JobRun::new("r1", "trg-1", jobs::SOURCE_CRON, "Morning", "schedule", "finished", 1000);
        ledger_run.outcome = "ok".into();
        ledger_run.infra = "ok".into();
        ledger_run.links = serde_json::json!({ "drone_run_id": "dr1" });
        state.mstore.job_run_insert(&ledger_run).unwrap();
        let drone_run = crate::drone::types::DroneRun {
            id: "dr1".into(),
            drone_id: saved.id.clone(),
            status: "done".into(),
            started_at: 1000,
            ended_at: 2000,
            block_states: std::collections::HashMap::new(),
            output: "ok".into(),
            error: String::new(),
        };
        state.mstore.drone_run_insert(&drone_run).unwrap();

        let got = list(&state, RunsListRequest {
            drone_id: None,
            source: None,
            result: None,
            limit: None,
            before: None,
        })
        .await
        .unwrap();
        assert_eq!(got.next_runs.len(), 1, "one enabled timed trigger");
        assert_eq!(got.next_runs[0].trigger_id, "trg-1");
        assert_eq!(got.next_runs[0].drone_name, "Digest");
        assert!(got.next_runs[0].next_run_ms.is_some(), "a cron trigger has a next run");
        assert_eq!(got.runs.len(), 1);
        let row = &got.runs[0];
        assert_eq!((row.result.as_str(), row.source.as_str(), row.has_steps), ("done", "trigger", true));
        assert_eq!((row.drone_id.as_str(), row.drone_name.as_str(), row.trigger_name.as_str()), (saved.id.as_str(), "Digest", "Morning"));
        assert_eq!(row.drone_run_id.as_deref(), Some("dr1"));

        // Skipped/missed ledger rows without a Drone run keep their result and say why.
        let mut skipped = JobRun::new("r2", "trg-1", jobs::SOURCE_CRON, "Morning", "schedule", "skipped", 3000);
        skipped.reason = "paused".into();
        state.mstore.job_run_insert(&skipped).unwrap();
        let got = list(&state, RunsListRequest { drone_id: None, source: None, result: Some("skipped".into()), limit: None, before: None }).await.unwrap();
        assert_eq!(got.runs.len(), 1);
        assert_eq!((got.runs[0].run.id.as_str(), got.runs[0].has_steps), ("r2", false));
        let got = list(&state, RunsListRequest { drone_id: Some(saved.id.clone()), source: Some("triggers".into()), result: None, limit: None, before: None }).await.unwrap();
        assert_eq!(got.runs.len(), 2, "both rows of that drone's trigger");
    }
}

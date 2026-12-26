// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `drones.list`: what a sandboxed widget granted `drones:read` reads about the user's drones and what is scheduled
//! (docs/specs/SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §6.3, §6.4).
//!
//! It is the Jobs section's own list with each field named here, so one added to that list later does not reach a widget by
//! itself. Left out on purpose: what a job tells its agent (the brief), what a run answered (its summary), any words about why
//! it stopped (one of a few fixed ones stands for them), ids of panes and accounts, templates and links. Nothing here starts,
//! pauses or changes a job.

use serde_json::{json, Value};

use super::jobs::{self, JobView};
use crate::backend::storage::job_runs::{reason, state as run_state, JobRun};
use crate::server::AppState;

pub(in crate::server) const DRONES: &str = "drones:read";

pub(in crate::server) async fn list_for_widget(state: &AppState) -> Result<Value, String> {
    let list = jobs::list(state).await?;
    Ok(json!({
        "drones": list.jobs.iter().map(row).collect::<Vec<_>>(),
        "allPaused": list.paused_all.is_some(),
        "allPausedSince": list.paused_all.as_ref().map(|p| p.set_at_ms),
    }))
}

/// A name nobody has is `null`, not an empty string.
fn known(name: &str) -> Option<&str> {
    (!name.is_empty()).then_some(name)
}

/// Why a run didn't start or was stopped, in one of a few fixed words. The ledger's own reason can be text from elsewhere, so
/// one that isn't listed here is `null`, never passed on.
fn why(recorded: &str) -> Option<&'static str> {
    Some(match recorded {
        reason::APP_NOT_RUNNING => "closed",
        reason::PAUSED | reason::PAUSED_ALL => "paused",
        reason::JOB_CAP | reason::ACCOUNT_CAP | reason::MESSAGE_CAP | reason::RUN_CAP | reason::RATE => "cap",
        reason::OVERLAP | reason::GROUP_BUSY | reason::GLOBAL_LIMIT => "busy",
        reason::TARGET_MISSING | reason::TARGET_STOPPED => "agent",
        reason::NOT_STARTED => "not_started",
        reason::NO_REPORT => "no_report",
        reason::TIMEOUT => "timeout",
        _ => return None,
    })
}

/// When a run started. One that was due and didn't start gives the time it was due, not when that was noticed: a scheduled fire
/// is spread by up to two minutes, so the two differ.
fn started_or_due(run: &JobRun) -> i64 {
    match run.state.as_str() {
        run_state::MISSED | run_state::PENDING => run.scheduled_for_ms.unwrap_or(run.started_at_ms),
        _ => run.started_at_ms,
    }
}

/// Its name is one somebody gave it, never made from what it tells its agent: a schedule can't be saved without a name, and
/// a trigger that has none is called after its drone (`drone_triggers::normalize`).
fn row(j: &JobView) -> Value {
    let last = j.recent.first().map(|r| {
        json!({ "state": r.run.state, "failed": r.failed, "reason": why(&r.run.reason), "startedAt": started_or_due(&r.run), "endedAt": r.run.ended_at_ms })
    });
    json!({
        "id": j.id,
        "name": j.name,
        "source": j.source,
        "action": j.action.kind,
        "owner": known(&j.owner),
        "agent": known(&j.target),
        "trigger": { "kind": j.trigger_kind, "cron": known(&j.expression), "timezone": known(&j.tz), "everySecs": j.every_secs, "onceAt": j.once_at_ms },
        "state": j.state,
        "nextRunAt": j.next_run_ms,
        "lastRun": last,
        "failing": j.failing,
        "missed": j.missed_count,
        "cost": j.cost_known.then(|| json!({ "todayUsd": j.cost_today_known.then_some(j.cost_today_usd), "weekUsd": j.cost_week_usd })),
        "caps": { "runUsd": j.run_cap_usd, "dayUsd": j.day_cap_usd, "over": j.over_cap.is_some(), "enforced": !j.cost_not_reported },
    })
}

#[cfg(test)]
#[path = "jobs_widget_tests.rs"]
mod tests;

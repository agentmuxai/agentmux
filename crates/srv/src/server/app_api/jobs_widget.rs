// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `jobs.list`: what a sandboxed widget granted `jobs:read` reads about the user's jobs and drones
//! (docs/specs/SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §6.3, §6.4).
//!
//! It is the Jobs section's own list with each field named here, so one added to that list later does not reach a widget by
//! itself. Left out on purpose: what a job tells its agent (the brief), what a run answered (its summary), why it stopped,
//! ids of panes and accounts, templates and links. Nothing here starts, pauses or changes a job.

use serde_json::{json, Value};

use super::jobs::{self, JobView};
use crate::server::AppState;

pub(in crate::server) const JOBS: &str = "jobs:read";

pub(in crate::server) async fn list_for_widget(state: &AppState) -> Result<Value, String> {
    let list = jobs::list(state).await?;
    Ok(json!({ "jobs": list.jobs.iter().map(row).collect::<Vec<_>>(), "allPaused": list.paused_all.is_some() }))
}

/// A name nobody has is `null`, not an empty string.
fn known(name: &str) -> Option<&str> {
    (!name.is_empty()).then_some(name)
}

fn row(j: &JobView) -> Value {
    let last = j.recent.first().map(|r| json!({ "state": r.run.state, "failed": r.failed, "startedAt": r.run.started_at_ms, "endedAt": r.run.ended_at_ms }));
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
        "cost": j.cost_known.then(|| json!({ "todayUsd": j.cost_today_usd, "weekUsd": j.cost_week_usd })),
        "caps": { "runUsd": j.run_cap_usd, "dayUsd": j.day_cap_usd, "over": j.over_cap.is_some(), "enforced": !j.cost_not_reported },
    })
}

#[cfg(test)]
#[path = "jobs_widget_tests.rs"]
mod tests;

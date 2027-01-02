// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The numbers of the metrics view (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md §7a,
//! build step M1): a snapshot per agent per local day of what its memory holds and what its Dreams did, kept 90 days, and the
//! answer of `agent:memory:dreams_metrics` that hands the window of snapshots to the view.
//!
//! Nothing here calls a model or starts an agent: the counts read the memory folders and the record of Dreams
//! (`memory::dream_metrics`, `storage::dream_snapshots`). The loop takes the snapshots again when the last was taken six hours
//! ago, so the passes of a day fill in as it goes and the last snapshot of a day is near its end; opening the view takes them
//! again only when they are that old, and Refresh always does. A machine that is off keeps the days it was off as gaps.

use serde_json::{json, Value};
use std::path::Path;
use std::time::UNIX_EPOCH;

use super::dream_triggers::local_time;
use super::AppState;
use crate::backend::memory::dream_metrics::{count_all, Note, DEFAULT_STALE_DAYS};
use crate::backend::memory::dream_score::{self, Lost, Tally};
use crate::backend::memory::native_files::list_all_memory_targets;
use crate::backend::storage::dream_snapshots::{OfferStats, PassStats, Snapshot, KEEP_DAYS};

const MS_PER_DAY: i64 = 86_400_000;
/// How old the last snapshot may be before the loop, or opening the view, takes them again.
const RETAKE_MS: i64 = 6 * 3_600_000;
/// Windows the view offers, in days.
pub(crate) const WINDOWS: [u32; 3] = [7, 30, 90];

/// The `.md` notes of a memory folder, each with when it last changed. A folder that is not there holds none.
pub(crate) fn read_notes(dir: &Path) -> Vec<Note> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut notes = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(meta) = entry.metadata() else { continue };
        if !name.ends_with(".md") || !meta.is_file() {
            continue;
        }
        let Ok(bytes) = std::fs::read(entry.path()) else { continue };
        let changed_ms = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
        notes.push(Note { name, text: String::from_utf8_lossy(&bytes).into_owned(), changed_ms });
    }
    notes
}

/// When the person's local day of `now_ms` began. The day after it begins a day later, give or take the hour a clock change moves.
pub(crate) fn local_day_start_ms(now_ms: i64) -> i64 {
    let zone = crate::backend::person_zone::zone();
    zone.wall_clock(now_ms)
        .and_then(|t| t.date().and_hms_opt(0, 0, 0))
        .and_then(|midnight| zone.instant_of(midnight))
        .unwrap_or(now_ms - now_ms.rem_euclid(MS_PER_DAY))
}

/// The snapshot of one agent's day from its counts and what its passes came to so far.
fn snapshot_of(agent_id: &str, day: i64, c: &crate::backend::memory::dream_metrics::Counts, p: &PassStats, now_ms: i64) -> Snapshot {
    Snapshot {
        agent_id: agent_id.to_string(),
        day,
        notes: i64::from(c.notes),
        bytes: c.bytes as i64,
        est_tokens: c.est_tokens as i64,
        dup_within: i64::from(c.dup_within),
        dup_across: i64::from(c.dup_across),
        stale: i64::from(c.stale),
        refused_ops: p.refused_ops,
        passes_applied: p.applied,
        passes_partly: p.partly,
        passes_refused: p.refused,
        passes_held: p.held,
        passes_failed: p.failed,
        input_tokens: p.input_tokens,
        output_tokens: p.output_tokens,
        taken_at_ms: now_ms,
        ..Snapshot::default()
    }
}

/// `snapshot` with the day's score, held-twice characters and offers.
fn with_score(snapshot: Snapshot, t: &Tally, held_twice: u64, o: &OfferStats) -> Snapshot {
    Snapshot {
        score_chars: t.chars as i64,
        lost_replaced: t.lost.replaced as i64,
        lost_repeated: t.lost.repeated as i64,
        lost_too_long: t.lost.too_long as i64,
        lost_unlisted: t.lost.unlisted as i64,
        held_twice: held_twice as i64,
        offers_made: o.made,
        offers_accepted: o.accepted,
        offers_merged: o.merged,
        offers_declined: o.declined,
        offers_expired: o.expired,
        ..snapshot
    }
}

/// The characters a snapshot recorded.
fn tally_of(s: &Snapshot) -> Tally {
    let n = |v: i64| v.max(0) as u64;
    let lost = Lost { replaced: n(s.lost_replaced), repeated: n(s.lost_repeated), too_long: n(s.lost_too_long), unlisted: n(s.lost_unlisted) };
    Tally { chars: n(s.score_chars), lost }
}

/// The snapshots as the view reads them, each with its score, and one fleet line per day: the score of all the text of
/// that day's memories together. A day with no characters has a `null` score.
fn scored(snapshots: &[Snapshot]) -> Result<(Vec<Value>, Vec<Value>), String> {
    let mut rows = Vec::with_capacity(snapshots.len());
    let mut days: std::collections::BTreeMap<i64, (Tally, i64)> = std::collections::BTreeMap::new();
    for s in snapshots {
        let t = tally_of(s);
        let mut row = serde_json::to_value(s).map_err(|e| format!("dream metrics: {e}"))?;
        row["score"] = json!(dream_score::points(&t));
        rows.push(row);
        let day = days.entry(s.day).or_default();
        day.0.add(&t);
        day.1 += s.held_twice;
    }
    let fleet = days
        .into_iter()
        .map(|(day, (t, held_twice))| json!({ "day": day, "chars": t.chars, "lost": t.lost, "held_twice": held_twice, "score": dream_score::points(&t) }))
        .collect();
    Ok((rows, fleet))
}

/// Take today's snapshot of every agent whose memory folder is known, and drop the ones older than 90 days. Returns how many
/// were taken.
pub(crate) fn take_snapshots(state: &AppState, now_ms: i64) -> Result<usize, String> {
    let day = local_time(now_ms).day;
    let targets = list_all_memory_targets(&state.mstore);
    let memories: Vec<Vec<Note>> = targets.iter().map(|(_, dir)| read_notes(dir)).collect();
    let counts = count_all(&memories, now_ms, DEFAULT_STALE_DAYS);
    let passes = state.id_store.dream_pass_stats(local_day_start_ms(now_ms), now_ms + 1).map_err(|e| format!("dream metrics: {e}"))?;
    let offers = state.id_store.offer_stats(local_day_start_ms(now_ms), now_ms + 1).map_err(|e| format!("dream metrics: {e}"))?;
    let held = dream_score::held_twice(&memories);
    let none = PassStats::default();
    for (i, ((agent_id, _), c)) in targets.iter().zip(&counts).enumerate() {
        let p = passes.iter().find(|(id, _)| id == agent_id).map_or(&none, |(_, p)| p);
        let o = offers.iter().find(|(id, _)| id == agent_id).map(|(_, o)| *o).unwrap_or_default();
        let t = dream_score::tally(&dream_score::score_notes(&memories[i]));
        let snapshot = with_score(snapshot_of(agent_id, day, c, p, now_ms), &t, held[i], &o);
        state.id_store.snapshot_put(&snapshot).map_err(|e| format!("dream metrics: {e}"))?;
    }
    state.id_store.snapshots_prune_before(day - KEEP_DAYS + 1).map_err(|e| format!("dream metrics: {e}"))?;
    Ok(targets.len())
}

/// Whether the snapshots are old enough to take again.
pub(crate) fn due(state: &AppState, now_ms: i64) -> bool {
    match state.id_store.snapshot_last_taken_ms() {
        Ok(Some(last)) => now_ms.saturating_sub(last) >= RETAKE_MS,
        Ok(None) => true,
        Err(_) => false,
    }
}

/// The loop's part: take the snapshots when they are due. The folders are read off the async threads.
pub(crate) async fn maybe_take(state: &AppState) {
    let now = agentmux_common::time::now_ms();
    if !due(state, now) {
        return;
    }
    let s = state.clone();
    match tokio::task::spawn_blocking(move || take_snapshots(&s, now)).await {
        Ok(Ok(n)) => tracing::debug!(agents = n, "dream metrics: snapshots taken"),
        Ok(Err(e)) => tracing::warn!("{e}"),
        Err(e) => tracing::warn!("dream metrics: {e}"),
    }
}

/// The answer of `agent:memory:dreams_metrics`: the snapshots of the last `days` days (7, 30 or 90; anything else is 30), with
/// the names of the agents they are of. `refresh` takes them again first; so does opening the view after they got old.
pub(crate) fn metrics(state: &AppState, days: Option<u32>, refresh: bool, now_ms: i64) -> Result<Value, String> {
    let days = days.filter(|d| WINDOWS.contains(d)).unwrap_or(30);
    if refresh || due(state, now_ms) {
        take_snapshots(state, now_ms)?;
    }
    let today = local_time(now_ms).day;
    let snapshots = state.id_store.snapshots_since(today - i64::from(days) + 1).map_err(|e| format!("dream metrics: {e}"))?;
    let mut ids: Vec<&str> = snapshots.iter().map(|s| s.agent_id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    let defs = state.mstore.agent_def_list().map_err(|e| format!("dream metrics: {e}"))?;
    let agents: Vec<Value> = ids
        .iter()
        .map(|id| json!({ "id": id, "name": defs.iter().find(|d| d.id == *id).map_or(*id, |d| d.name.as_str()) }))
        .collect();
    let (snapshots, fleet) = scored(&snapshots)?;
    Ok(json!({
        "pollination_on": super::dream_run::settings(state).pollination,
        "fleet": fleet,
        "today": today,
        "days": days,
        "taken_at_ms": state.id_store.snapshot_last_taken_ms().map_err(|e| format!("dream metrics: {e}"))?,
        "agents": agents,
        "snapshots": snapshots,
    }))
}

#[cfg(test)]
#[path = "tests/dream_metrics_tests.rs"]
mod tests;

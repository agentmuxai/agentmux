// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! When the compact-form reduce pass runs, and what it tells the log
//! (`SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` sections 9 and 15, PR 6).
//!
//! The pass is on unless `history:compactmigrate` is set to false. Every zone it rewrites and every copy it
//! deletes passed the spec's checks first, and a zone that fails one is left as it was.
//! `history:compactmigratedryrun` makes it read, plan and check every zone and write nothing, and
//! report counts, which is how a real store is judged before it changes one.
//!
//! The retention that Claude's own sweep gets (`providers::transcript_retention_days`) is lowered only after
//! a pass has settled every zone: [`record_pass`] says so, [`history_proved`] reads it. It is held in the
//! process, so a start begins unproven and the first pass (a minute after start) settles it again.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use super::copies;
use super::migrate::{migrate_all, Options, Outcome, Report};
use crate::backend::storage::filestore::FileStore;
use crate::backend::storage::store::Store;

/// The pass exchanges a large file only once no conversation has been written for this long (`Options::quiet_ms`).
const QUIET_BEFORE_LARGE_SWAP_MS: i64 = 30_000;

/// The pass never exchanges a whole file over this while the server runs (`Options::max_running_swap`).
const MAX_RUNNING_SWAP_BYTES: i64 = 64 << 20;

/// How often it is said that large files wait for a quiet store: on a busy machine that can be days.
const SAY_WAITING_EVERY_MS: i64 = 24 * 60 * 60 * 1000;

/// Large files the passes left for a quiet store: since when some have waited, and when that was last said.
#[derive(Debug, Default)]
struct Waiting {
    since_ms: i64,
    said_ms: i64,
}

impl Waiting {
    /// Takes one pass's count of files left waiting. `Some(since)` when it is time to say that they are.
    fn note(&mut self, deferred: usize, now_ms: i64) -> Option<i64> {
        if deferred == 0 {
            self.since_ms = 0;
            return None;
        }
        if self.since_ms == 0 {
            self.since_ms = now_ms;
        }
        if self.said_ms != 0 && now_ms - self.said_ms < SAY_WAITING_EVERY_MS {
            return None;
        }
        self.said_ms = now_ms;
        Some(self.since_ms)
    }
}

static WAITING: std::sync::Mutex<Waiting> = std::sync::Mutex::new(Waiting { since_ms: 0, said_ms: 0 });

/// One line a day, not one a pass, while large files wait (`Options::quiet_ms`).
fn say_waiting(deferred: usize) {
    let mut waiting = WAITING.lock().unwrap_or_else(|e| e.into_inner());
    let Some(since_ms) = waiting.note(deferred, agentmux_common::time::now_ms()) else { return };
    let since = chrono::DateTime::from_timestamp_millis(since_ms).map(|at| at.to_rfc3339()).unwrap_or_default();
    tracing::info!(files = deferred, since = %since, "history compact: large files are waiting for a quiet store to be compacted");
}

/// Turns the pass on.
pub const KEY_MIGRATE: &str = "history:compactmigrate";
/// Makes the pass read and check only.
pub const KEY_DRY_RUN: &str = "history:compactmigratedryrun";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    pub enabled: bool,
    pub dry_run: bool,
}

impl Policy {
    /// What the settings ask for. A missing key is on; a mistyped one is off (the pass removes files, so a
    /// doubtful value does not run it). A dry run runs on its own, even with the pass turned off: it
    /// writes nothing.
    pub fn from_extra(extra: &HashMap<String, serde_json::Value>) -> Self {
        let dry_run = extra.get(KEY_DRY_RUN).and_then(|v| v.as_bool()).unwrap_or(false);
        let migrate = extra.get(KEY_MIGRATE).map_or(true, |v| v.as_bool().unwrap_or(false));
        Self { enabled: migrate || dry_run, dry_run }
    }
}

/// Whether a pass has settled every zone (see [`record_pass`]) since this process started.
static PROVED: AtomicBool = AtomicBool::new(false);

/// True once a real (not dry-run) pass left no zone unsettled and its copies pass failed nothing.
pub fn history_proved() -> bool {
    PROVED.load(Ordering::Relaxed)
}

/// Records what a pass found. A pass that failed, stopped, found a zone busy or stale, or left a fragment
/// it could not prove, takes the mark away; a dry run never sets it. An empty store (a new install)
/// settles at its first pass.
pub fn record_pass(summary: &Summary, copies: Option<&copies::Summary>) {
    record_pass_in(&PROVED, summary, copies, super::damage::damaged_count());
}

/// [`record_pass`] against a mark and a damaged-zone count of the caller's own, so a test of the rule does not depend on
/// the process-wide mark or on what other tests have marked damaged.
fn record_pass_in(mark: &AtomicBool, summary: &Summary, copies: Option<&copies::Summary>, damaged_zones: usize) {
    // `None` is "no shared store to compare with" (the copy is then the only record), never a pass that could not run:
    // a pass that could not list the blocks or was stopped reports that in its summary (see `copies::pass`).
    mark.store(proves(summary, copies, damaged_zones), Ordering::Relaxed);
}

/// Whether a pass proves the history. A zone marked damaged is one the store could not be read or written for:
/// nothing about it is proven, whatever the pass found.
fn proves(summary: &Summary, copies: Option<&copies::Summary>, damaged_zones: usize) -> bool {
    summary.settled() && copies.map_or(true, copies::Summary::settled) && damaged_zones == 0
}

/// Counts of one pass over the store. No names, no content.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub dry_run: bool,
    pub zones: usize,
    pub swapped: usize,
    pub already_compact: usize,
    pub dry_ran: usize,
    pub empty: usize,
    pub stale: usize,
    pub busy: usize,
    /// Large files left for a pass that finds the store quiet (`Options::quiet_ms`).
    pub deferred: usize,
    pub failed: usize,
    pub stopped: usize,
    pub bytes_before: i64,
    pub bytes_after: i64,
    pub dropped_fragments: usize,
    pub interrupted_lines: usize,
    pub unproven_fragments: usize,
    /// The same fragments by why their message could not be proven.
    pub unproven_causes: std::collections::BTreeMap<&'static str, usize>,
    /// The event and delta kinds the reduce does not reassemble, by name, each with the messages that named it. Protocol names only.
    pub unknown_kinds: std::collections::BTreeMap<String, usize>,
    /// The zones that still hold fragments that could not be proven (at most 10): what keeps a zone from being compact.
    pub unsettled_zones: Vec<String>,
    /// The zones this pass swapped (at most 10). A zone swapped in every pass has an end the next pass does not count as compact.
    pub swapped_zones: Vec<String>,
    /// The bytes one swap moved this pass (the old file and the compact file it built): old + new
    /// for every swapped zone. With `swap_hold_max_ms` this is the pass's hold in bytes-per-hold
    /// (#49143): the hold is linear in these.
    pub swap_bytes: i64,
    /// The longest a single swap held (or waited for) the store's writer this pass, in ms.
    pub swap_hold_max_ms: u64,
    /// Recorded as compact without a rewrite, which would have given back little.
    pub kept: usize,
    /// Worth rewriting but too large to exchange while the server runs. Not counted against `settled`: each was read
    /// and checked, and is in the store whole.
    pub too_large: usize,
    /// The swaps that went over `hold_budget_ms`; `over_budget_zones` names the first of them.
    pub swap_holds_over_budget: usize,
    pub over_budget_zones: Vec<String>,
    /// The budget the count above is against (the pass's `Options::hold_budget_ms`).
    pub hold_budget_ms: u64,
}

impl Summary {
    /// Every zone of a real pass is compact, or was swapped, or has nothing in it: none failed, went stale,
    /// was busy or was stopped, and no fragment is left that could not be proven.
    pub fn settled(&self) -> bool {
        !self.dry_run && self.failed == 0 && self.stale == 0 && self.busy == 0 && self.deferred == 0 && self.stopped == 0 && self.unproven_fragments == 0 && self.unsettled_zones.is_empty()
    }
}

/// The counts of a pass, from its reports.
pub fn summarize(reports: &[Report], dry_run: bool, hold_budget_ms: u64) -> Summary {
    let mut s = Summary { dry_run, zones: reports.len(), hold_budget_ms, ..Summary::default() };
    for r in reports {
        match r.outcome {
            Outcome::Swapped { .. } => {
                s.swapped += 1;
                s.swap_bytes += r.bytes_before + r.bytes_after;
                s.swap_hold_max_ms = s.swap_hold_max_ms.max(r.swap_hold_ms);
                if hold_budget_ms > 0 && r.swap_hold_ms > hold_budget_ms {
                    s.swap_holds_over_budget += 1;
                    if s.over_budget_zones.len() < 10 {
                        s.over_budget_zones.push(r.zone.clone());
                    }
                }
            }
            Outcome::AlreadyCompact => s.already_compact += 1,
            Outcome::DryRun => s.dry_ran += 1,
            Outcome::Empty => s.empty += 1,
            Outcome::Stale => s.stale += 1,
            // A plan the whole-file build replaced; `run_zone` does not return either of these, but
            // they are stale work all the same if they ever reach here.
            Outcome::PlanMismatch | Outcome::OverCap => s.stale += 1,
            Outcome::Busy => s.busy += 1,
            Outcome::Deferred => s.deferred += 1,
            Outcome::Kept => s.kept += 1,
            Outcome::TooLarge => s.too_large += 1,
            Outcome::Failed(_) => s.failed += 1,
            Outcome::Stopped => s.stopped += 1,
        }
        s.bytes_before += r.bytes_before;
        s.bytes_after += r.bytes_after;
        s.dropped_fragments += r.stats.dropped_fragments;
        s.interrupted_lines += r.stats.interrupted_lines;
        s.unproven_fragments += r.stats.unproven_fragments;
        for (why, n) in &r.stats.unproven_by_cause {
            *s.unproven_causes.entry(why).or_default() += n;
        }
        for (kind, n) in &r.stats.unknown_kinds {
            if s.unknown_kinds.len() < 32 || s.unknown_kinds.contains_key(kind) {
                *s.unknown_kinds.entry(kind.clone()).or_default() += n;
            }
        }
        if r.stats.unproven_fragments > 0 && s.unsettled_zones.len() < 10 {
            s.unsettled_zones.push(r.zone.clone());
        }
        if matches!(r.outcome, Outcome::Swapped { .. }) && s.swapped_zones.len() < 10 {
            s.swapped_zones.push(r.zone.clone());
        }
    }
    s
}

/// One pass over the shared transcript store's agent zones, when the settings ask for it. `None`
/// when the pass is off or the store is not open. Blocking: run it on a blocking thread.
pub fn pass_global(policy: &Policy, stop: &AtomicBool) -> Option<Summary> {
    if !policy.enabled {
        return None;
    }
    let global = crate::backend::agent_session::global_transcript_store()?;
    let opts = Options {
        dry_run: policy.dry_run,
        quiet_ms: QUIET_BEFORE_LARGE_SWAP_MS,
        max_running_swap: MAX_RUNNING_SWAP_BYTES,
        ..Options::default()
    };
    let reports = migrate_all(global, "agent:", &opts, stop);
    for r in &reports {
        if let Outcome::Failed(why) = &r.outcome {
            tracing::warn!(zone = %r.zone, why = %why, "history migration: a zone was left as it was");
        }
    }
    let summary = summarize(&reports, policy.dry_run, opts.hold_budget_ms);
    say_waiting(summary.deferred);
    if summary.swap_holds_over_budget > 0 {
        // The pass is supposed to hold the writer for a bounded time per swap; this is the line a
        // lab would otherwise be needed to find (#49143).
        tracing::warn!(
            zones = ?summary.over_budget_zones,
            max_ms = summary.swap_hold_max_ms,
            budget_ms = summary.hold_budget_ms,
            "history compact: a swap held the transcript store over its budget"
        );
    }
    Some(summary)
}

/// One pass over this channel's per-channel copies of defined agents' conversations (check L5): each
/// is deleted once every kept line of it is in the shared store, and what the store lacked is put there
/// first. Runs after [`pass_global`], in the same pass. `None` when the pass is off or there is no shared
/// store. Blocking: run it on a blocking thread.
pub fn pass_copies(policy: &Policy, stop: &AtomicBool, own: &FileStore, mstore: &Store) -> Option<copies::Summary> {
    if !policy.enabled {
        return None;
    }
    let opts = copies::Options { dry_run: policy.dry_run, ..copies::Options::default() };
    let reports = copies::pass(own, mstore, &opts, stop)?;
    Some(copies::summarize(&reports, policy.dry_run))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn extra(pairs: &[(&str, serde_json::Value)]) -> HashMap<String, serde_json::Value> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    #[test]
    fn the_pass_is_on_unless_a_setting_turns_it_off() {
        assert_eq!(Policy::from_extra(&extra(&[])), Policy { enabled: true, dry_run: false });
        assert_eq!(Policy::from_extra(&extra(&[(KEY_MIGRATE, json!(true))])), Policy { enabled: true, dry_run: false });
        assert_eq!(Policy::from_extra(&extra(&[(KEY_MIGRATE, json!(false))])), Policy { enabled: false, dry_run: false });
        assert!(!Policy::from_extra(&extra(&[(KEY_MIGRATE, json!("yes"))])).enabled, "a mistyped value is off");
    }

    #[test]
    fn a_dry_run_still_runs_when_the_pass_is_off() {
        let p = Policy::from_extra(&extra(&[(KEY_MIGRATE, json!(false)), (KEY_DRY_RUN, json!(true))]));
        assert_eq!(p, Policy { enabled: true, dry_run: true });
    }

    #[test]
    fn files_that_wait_are_said_once_a_day_with_since_when() {
        let day = SAY_WAITING_EVERY_MS;
        let mut waiting = Waiting::default();
        assert_eq!(waiting.note(0, 1_000), None);
        assert_eq!(waiting.note(2, 2_000), Some(2_000));
        assert_eq!(waiting.note(3, 2_000 + day - 1), None, "not one a pass");
        assert_eq!(waiting.note(1, 2_000 + day), Some(2_000), "a day later, with when the wait began");
        assert_eq!(waiting.note(0, 2_000 + day + 1), None);
        assert_eq!(waiting.note(1, 2_000 + day + 2), None, "still not again within the day");
        assert_eq!(waiting.note(1, 2_000 + 2 * day), Some(2_000 + day + 2), "a new wait counts from its own start");
    }

    #[test]
    fn a_pass_proves_the_history_only_when_every_zone_settled() {
        let clean = Summary { zones: 3, already_compact: 2, swapped: 1, ..Summary::default() };
        assert!(clean.settled());
        assert!(Summary::default().settled(), "an empty store (a new install) is settled");
        assert!(!Summary { dry_run: true, ..clean.clone() }.settled(), "a dry run proves nothing");
        for broken in [
            Summary { failed: 1, ..clean.clone() },
            Summary { stale: 1, ..clean.clone() },
            Summary { busy: 1, ..clean.clone() },
            Summary { deferred: 1, ..clean.clone() },
            Summary { stopped: 1, ..clean.clone() },
            Summary { unproven_fragments: 4, ..clean.clone() },
            Summary { unsettled_zones: vec!["agent:x:current".into()], ..clean.clone() },
        ] {
            assert!(!broken.settled(), "{broken:?}");
        }
    }

    #[test]
    fn the_mark_follows_the_latest_pass() {
        let clean = Summary { zones: 1, already_compact: 1, ..Summary::default() };
        let mark = AtomicBool::new(false);
        record_pass_in(&mark, &Summary { failed: 1, ..clean.clone() }, None, 0);
        assert!(!mark.load(Ordering::Relaxed));
        record_pass_in(&mark, &clean, None, 0);
        assert!(mark.load(Ordering::Relaxed));
        let copies_failed = copies::Summary { failed: 1, ..copies::Summary::default() };
        record_pass_in(&mark, &clean, Some(&copies_failed), 0);
        assert!(!mark.load(Ordering::Relaxed), "a copy that failed its check takes the mark away");
        let copies_waiting = copies::Summary { blocks: 2, waiting: 1, ..copies::Summary::default() };
        record_pass_in(&mark, &clean, Some(&copies_waiting), 0);
        assert!(!mark.load(Ordering::Relaxed), "a copy left for later (damaged, stopped, in use) takes the mark away");
        record_pass_in(&mark, &clean, Some(&copies::Summary { blocks: 2, deleted: 2, ..copies::Summary::default() }), 0);
        assert!(mark.load(Ordering::Relaxed), "settled copies leave it set");
    }

    #[test]
    fn a_damaged_zone_leaves_the_history_unproven() {
        let clean = Summary { zones: 1, already_compact: 1, ..Summary::default() };
        assert!(proves(&clean, None, 0));
        assert!(!proves(&clean, None, 1), "a zone marked damaged proves nothing, whatever the pass found");
        assert!(!proves(&clean, Some(&copies::Summary { waiting: 1, ..copies::Summary::default() }), 0));
        let mark = AtomicBool::new(true);
        record_pass_in(&mark, &Summary { dry_run: true, ..clean }, None, 0);
        assert!(!mark.load(Ordering::Relaxed), "a dry run never sets it, and takes a mark away");
    }

    #[test]
    fn a_dry_run_needs_no_other_setting_and_writes_nothing() {
        let p = Policy::from_extra(&extra(&[(KEY_DRY_RUN, json!(true))]));
        assert_eq!(p, Policy { enabled: true, dry_run: true });
        let both = Policy::from_extra(&extra(&[(KEY_MIGRATE, json!(true)), (KEY_DRY_RUN, json!(true))]));
        assert!(both.dry_run, "the dry run wins when both are set");
    }

    #[test]
    fn an_off_pass_does_not_touch_the_store() {
        assert_eq!(pass_global(&Policy { enabled: false, dry_run: false }, &AtomicBool::new(false)), None);
        let (fs, store) = (FileStore::open_in_memory().unwrap(), Store::open_in_memory().unwrap());
        let off = Policy { enabled: false, dry_run: false };
        assert_eq!(pass_copies(&off, &AtomicBool::new(false), &fs, &store), None);
    }

    /// A swap's report, as the pass sees it.
    fn swapped(zone: &str, hold_ms: u64) -> Report {
        Report {
            zone: zone.to_string(),
            outcome: Outcome::Swapped { new_gen: "g".to_string() },
            bytes_before: 1_000,
            bytes_after: 400,
            lines_before: 10,
            lines_after: 8,
            windows: 1,
            stats: Default::default(),
            created_next: true,
            swap_hold_ms: hold_ms,
        }
    }

    #[test]
    fn a_swap_over_the_hold_budget_is_counted_and_named() {
        let s = summarize(&[swapped("agent:a:current", 10), swapped("agent:b:current", 400)], false, 250);
        assert_eq!(s.swapped, 2);
        assert_eq!(s.swap_hold_max_ms, 400);
        assert_eq!(s.swap_bytes, 2 * 1_400);
        assert_eq!(s.hold_budget_ms, 250);
        assert_eq!(s.swap_holds_over_budget, 1);
        assert_eq!(s.over_budget_zones, ["agent:b:current"]);
    }

    #[test]
    fn a_swap_at_the_hold_budget_is_not_over_it() {
        let s = summarize(&[swapped("agent:a:current", 250)], false, 250);
        assert_eq!(s.swap_holds_over_budget, 0, "the budget is inclusive");
        assert!(s.over_budget_zones.is_empty());
    }
}

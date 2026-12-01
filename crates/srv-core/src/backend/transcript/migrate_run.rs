// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! When the compact-form reduce pass runs, and what it tells the log
//! (`SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` sections 9 and 15, PR 6).
//!
//! The pass is off until the settings say so. `history:compactmigrate` turns it on;
//! `history:compactmigratedryrun` makes it read, plan and check every zone and write nothing, and
//! report counts, which is how the first run on a real store is judged before it changes one.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;

use super::copies;
use super::migrate::{migrate_all, Options, Outcome, Report};
use crate::backend::storage::filestore::FileStore;
use crate::backend::storage::store::Store;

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
    /// What the settings ask for. A missing or mistyped key is off. A dry run runs on its own, without
    /// the first setting: it writes nothing.
    pub fn from_extra(extra: &HashMap<String, serde_json::Value>) -> Self {
        let on = |k: &str| extra.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
        let dry_run = on(KEY_DRY_RUN);
        Self { enabled: on(KEY_MIGRATE) || dry_run, dry_run }
    }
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
}

/// The counts of a pass, from its reports.
pub fn summarize(reports: &[Report], dry_run: bool) -> Summary {
    let mut s = Summary { dry_run, zones: reports.len(), ..Summary::default() };
    for r in reports {
        match r.outcome {
            Outcome::Swapped { .. } => s.swapped += 1,
            Outcome::AlreadyCompact => s.already_compact += 1,
            Outcome::DryRun => s.dry_ran += 1,
            Outcome::Empty => s.empty += 1,
            Outcome::Stale => s.stale += 1,
            Outcome::Busy => s.busy += 1,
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
    let opts = Options { dry_run: policy.dry_run, ..Options::default() };
    let reports = migrate_all(global, "agent:", &opts, stop);
    for r in &reports {
        if let Outcome::Failed(why) = &r.outcome {
            tracing::warn!(zone = %r.zone, why = %why, "history migration: a zone was left as it was");
        }
    }
    Some(summarize(&reports, policy.dry_run))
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
    fn the_pass_is_off_unless_a_setting_turns_it_on() {
        assert_eq!(Policy::from_extra(&extra(&[])), Policy { enabled: false, dry_run: false });
        assert!(!Policy::from_extra(&extra(&[(KEY_MIGRATE, json!("yes"))])).enabled, "a mistyped value is off");
        assert_eq!(Policy::from_extra(&extra(&[(KEY_MIGRATE, json!(true))])), Policy { enabled: true, dry_run: false });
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
}

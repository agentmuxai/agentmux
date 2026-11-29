// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Provider session files that no segment log names (`SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` 5.3).
//!
//! The sweep in [`super`] ends the sessions an agent's segment log names. A file from before the log, or whose
//! segments were lost, is named by none. Such a file is ended like any other only when the store says whose it is:
//! exactly one agent's zones hold lines that carry the session's id. Then the proof, the import and the removal are the
//! ones of an ended session, after the same checks (a file written to in the last hour is never touched, the agent's
//! lease is held and looked at again, and the agent's newest session in the store waits for the idle limit).
//!
//! A file the store has no line of, or that several agents' zones hold (a fork copies lines), is left exactly as it is
//! and counted: nothing is imported to a guessed agent and nothing is removed without a proof against its owner.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::*;
use crate::backend::history::record::AgentRecords;

/// A session file under a provider home AgentMux owns, named by no segment log.
struct Orphan {
    project_dir: PathBuf,
    sid: String,
}

/// Whose a session is, from the store.
enum Owner {
    /// The one agent whose zones hold its lines; `newest` when it is that agent's newest session in the store.
    One { definition_id: String, newest: bool },
    Several,
}

/// The provider homes AgentMux made: a folder with a `projects` folder, found under the shared `providers` and
/// `identities` folders.
fn config_dirs(roots: &Roots) -> Vec<PathBuf> {
    fn collect(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
        if dir.join("projects").is_dir() {
            out.push(dir.to_path_buf());
        } else if depth > 0 {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                if entry.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink()) {
                    collect(&entry.path(), depth - 1, out);
                }
            }
        }
    }
    let Some(shared) = &roots.shared else { return Vec::new() };
    let mut out = Vec::new();
    collect(&shared.join("providers"), 2, &mut out);
    collect(&shared.join("identities"), 3, &mut out);
    out.retain(|dir| roots.owns(dir));
    out
}

/// The session files (`projects/<folder>/<id>.jsonl`) whose id is not in `known`.
fn find(roots: &Roots, known: &HashSet<String>) -> Vec<Orphan> {
    let mut out = Vec::new();
    for config in config_dirs(roots) {
        for slug in std::fs::read_dir(config.join("projects")).into_iter().flatten().flatten() {
            if !slug.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink()) {
                continue;
            }
            let project_dir = slug.path();
            for file in std::fs::read_dir(&project_dir).into_iter().flatten().flatten() {
                let path = file.path();
                let Some(sid) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".jsonl")) else { continue };
                if !known.contains(sid) && file.file_type().is_ok_and(|t| t.is_file()) && SessionFiles::at(&project_dir, sid).is_some() {
                    out.push(Orphan { project_dir: project_dir.clone(), sid: sid.to_string() });
                }
            }
        }
    }
    out
}

/// Every agent whose zones hold lines of one of `want`.
fn owners(fs: &FileStore, records: &AgentRecords, want: &HashSet<&str>) -> HashMap<String, Owner> {
    let mut defs: Vec<String> = fs
        .zone_ids_with_prefix("agent:")
        .unwrap_or_default()
        .into_iter()
        .filter_map(|z| z.strip_prefix("agent:").and_then(|r| r.split(':').next()).map(str::to_string))
        .collect();
    defs.sort();
    defs.dedup();
    let mut out: HashMap<String, Owner> = HashMap::new();
    for def in defs {
        // Newest last activity first; a session only the segment log knows has no lines in the store.
        let (sessions, _) = records.sessions_in(fs, &def);
        let held: Vec<_> = sessions.iter().filter(|s| !s.ranges.is_empty()).collect();
        for (i, s) in held.iter().enumerate().filter(|(_, s)| want.contains(s.session_id.as_str())) {
            let owner = if out.contains_key(&s.session_id) { Owner::Several } else { Owner::One { definition_id: def.clone(), newest: i == 0 } };
            out.insert(s.session_id.clone(), owner);
        }
    }
    out
}

/// End the session files no segment log names, whose owner the store knows. Does nothing while the switch is off.
pub(super) fn sweep_orphans(fs: &FileStore, roots: &Roots, policy: &Policy, now_ms: i64, admit: &Admission, records: &AgentRecords) -> Report {
    let mut report = Report::default();
    if !policy.enabled {
        return report;
    }
    let known: HashSet<String> = agent_uids(fs).iter().flat_map(|uid| segs::segments(fs, uid)).filter_map(|s| s.start.provider_session_id).collect();
    let orphans = find(roots, &known);
    if orphans.is_empty() {
        return report;
    }
    report.orphans = orphans.len();
    let want: HashSet<&str> = orphans.iter().map(|o| o.sid.as_str()).collect();
    let owners = owners(fs, records, &want);
    // The extracted text an orphan names is never removed: the references are read from the sessions the segment
    // logs name, so a kept file could still need it.
    let mut text_caches = Vec::new();
    for o in orphans {
        let (definition_id, newest) = match owners.get(&o.sid) {
            Some(Owner::One { definition_id, newest }) => (definition_id.clone(), *newest),
            Some(Owner::Several) => {
                report.ambiguous += 1;
                continue;
            }
            None => {
                report.unattributed += 1;
                continue;
            }
        };
        let Some(written) = SessionFiles::at(&o.project_dir, &o.sid).as_ref().and_then(newest_modified_ms) else { continue };
        let idle = now_ms - written;
        if idle < GRACE_MS || (newest && idle < i64::from(policy.idle_days) * DAY_MS) {
            continue;
        }
        let ended = Ended { agent_uid: definition_id.clone(), definition_id: definition_id.clone(), sid: o.sid.clone(), project_dir: o.project_dir.clone(), reason: Reason::Orphan };
        report.ended += 1;
        if admit.hold(&definition_id).is_none() {
            report.skipped += 1;
            continue;
        }
        // Under the lease: the file must not have been written since it was read.
        let unchanged = || SessionFiles::at(&o.project_dir, &o.sid).as_ref().and_then(newest_modified_ms) == Some(written);
        end_one(fs, &definition_id, &ended, roots, admit, &unchanged, &mut report, &mut text_caches);
    }
    report
}

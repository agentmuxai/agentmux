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

/// A folder that is a folder itself, not a link to one (a symlink, or on Windows a junction or any other reparse
/// point): nothing is looked at or removed through a link, since it may lead out of the folders AgentMux owns.
pub(super) fn real_dir(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return false };
    #[cfg(windows)]
    let reparse = std::os::windows::fs::MetadataExt::file_attributes(&meta) & 0x400 != 0;
    #[cfg(not(windows))]
    let reparse = false;
    meta.is_dir() && !meta.file_type().is_symlink() && !reparse
}

/// The provider homes AgentMux made: a folder with a `projects` folder, found under the shared `providers` and
/// `identities` folders. Every folder on the way, and `projects` itself, must be a real folder.
fn config_dirs(roots: &Roots) -> Vec<PathBuf> {
    fn collect(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
        if !real_dir(dir) {
            return;
        }
        if dir.join("projects").exists() {
            if real_dir(&dir.join("projects")) {
                out.push(dir.to_path_buf());
            }
        } else if depth > 0 {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                collect(&entry.path(), depth - 1, out);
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
            let project_dir = slug.path();
            if !real_dir(&project_dir) {
                continue;
            }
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

/// Every agent whose zones hold lines of one of `want`, and whether any zone could not be read: a zone left out might
/// hold one too, so then no owner is proven.
fn owners(fs: &FileStore, records: &AgentRecords, want: &HashSet<&str>) -> (HashMap<String, Owner>, bool) {
    let mut defs: Vec<String> = fs
        .zone_ids_with_prefix("agent:")
        .unwrap_or_default()
        .into_iter()
        .filter_map(|z| z.strip_prefix("agent:").and_then(|r| r.split(':').next()).map(str::to_string))
        .collect();
    defs.sort();
    defs.dedup();
    let mut out: HashMap<String, Owner> = HashMap::new();
    let mut unreadable = false;
    for def in defs {
        // Newest last activity first; a session only the segment log knows has no lines in the store.
        let (sessions, problems) = records.sessions_in(fs, &def);
        unreadable |= !problems.is_empty();
        let held: Vec<_> = sessions.iter().filter(|s| !s.ranges.is_empty()).collect();
        for (i, s) in held.iter().enumerate().filter(|(_, s)| want.contains(s.session_id.as_str())) {
            let owner = if out.contains_key(&s.session_id) { Owner::Several } else { Owner::One { definition_id: def.clone(), newest: i == 0 } };
            out.insert(s.session_id.clone(), owner);
        }
    }
    (out, unreadable)
}

/// The agent uids whose segment logs name each definition. A running agent holds its lease under its uid, which is
/// not its definition's id for an agent launched from a template (`Start.agent_uid`).
fn uids_by_definition(fs: &FileStore) -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for uid in agent_uids(fs) {
        for def in segs::segments(fs, &uid).iter().filter_map(definition_of) {
            let uids = out.entry(def).or_default();
            if !uids.contains(&uid) {
                uids.push(uid.clone());
            }
        }
    }
    out
}

/// Whether every agent's segment log can be read. A log that is damaged, or holds bytes but yields no segment, would
/// hide the agent's sessions and its uid: nothing is then proven about whose a file is.
fn segment_logs_readable(fs: &FileStore) -> bool {
    agent_uids(fs).iter().all(|uid| {
        let Some(zone) = segs::zone_for(uid) else { return false };
        if crate::backend::transcript::damage::is_damaged(&zone) {
            return false;
        }
        match fs.stat(&zone, segs::SEGMENTS_FILE) {
            Ok(Some(file)) if file.size > 0 => !segs::segments(fs, uid).is_empty(),
            Ok(_) => true,
            Err(_) => false,
        }
    })
}

/// One orphan session as the report-only pass saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub sid: String,
    /// The project folder's name (a working folder with its separators turned to dashes).
    pub project: String,
    pub files: usize,
    pub bytes: u64,
    /// Whole days since anything in the session was written.
    pub idle_days: i64,
    /// Why it is or is not removable: one of the `WHY_*` words.
    pub why: &'static str,
    pub records: usize,
    pub matched: usize,
    pub unmatched: usize,
}

/// Every record is in the store: removable as it is.
pub const WHY_MATCHED: &str = "matched";
/// The store holds some of it: an end would import what it lacks into the agent's own zone, then remove the files.
pub const WHY_NEEDS_IMPORT: &str = "needs-import";
/// No line in the store carries the session's id: nothing proves whose it is, so removing it loses it.
pub const WHY_NOT_IN_STORE: &str = "not-in-store";
/// Several agents' zones hold lines of it (a fork copies lines).
pub const WHY_SEVERAL: &str = "several-agents";
/// A definition two agents ran from: no single owner.
pub const WHY_TEMPLATE: &str = "agent-from-a-template";
/// Written to in the last hour.
pub const WHY_RECENT: &str = "written-in-the-last-hour";
/// The agent's newest session, idle for less than the limit.
pub const WHY_NEWEST: &str = "newest-session-idle-limit";
/// A zone of the store could not be read in full: no owner is proven.
pub const WHY_UNREADABLE: &str = "agent-record-unreadable";
/// The proof could not be made (an unsafe file, secret matching closed, a read failed).
pub const WHY_PROOF_FAILED: &str = "proof-failed";

/// The report-only twin of [`sweep_orphans`]: the same finding, the same owner test and the same proof, for every
/// session file no segment log names, and nothing is written, imported, removed or locked (no lease is taken, so an
/// agent that runs is not told apart: the real sweep skips it). `Err` names why the files could not be listed.
pub(super) fn report_orphans(fs: &FileStore, roots: &Roots, idle_days: u32, now_ms: i64, records: &AgentRecords) -> Result<Vec<Line>, &'static str> {
    if !segment_logs_readable(fs) {
        return Err("a segment log could not be read");
    }
    let known: HashSet<String> = agent_uids(fs).iter().flat_map(|uid| segs::segments(fs, uid)).filter_map(|s| s.start.provider_session_id).collect();
    let orphans = find(roots, &known);
    let want: HashSet<&str> = orphans.iter().map(|o| o.sid.as_str()).collect();
    let (owners, unreadable) = owners(fs, records, &want);
    let uids = uids_by_definition(fs);
    let mut out = Vec::new();
    for o in orphans {
        let Some(files) = SessionFiles::at(&o.project_dir, &o.sid) else { continue };
        let written = newest_modified_ms(&files).unwrap_or(now_ms);
        let idle = now_ms - written;
        // A session whose folder holds a link or a special file, or cannot be walked, is kept in the report as a
        // proof that could not be made, sized by its session file alone: the files that stay are not hidden.
        let (count, bytes, measured) = match measure(&files) {
            Ok((count, bytes)) => (count, bytes, true),
            Err(_) => (1, std::fs::metadata(&files.jsonl).map(|m| m.len()).unwrap_or(0), false),
        };
        let mut line = Line {
            sid: o.sid.clone(),
            project: o.project_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            files: count,
            bytes,
            idle_days: idle.max(0) / DAY_MS,
            why: WHY_PROOF_FAILED,
            records: 0,
            matched: 0,
            unmatched: 0,
        };
        if !measured {
            out.push(line);
            continue;
        }
        let (definition_id, newest) = match owners.get(&o.sid) {
            _ if unreadable => {
                line.why = WHY_UNREADABLE;
                out.push(line);
                continue;
            }
            Some(Owner::One { definition_id, newest }) => (definition_id.clone(), *newest),
            Some(Owner::Several) => {
                line.why = WHY_SEVERAL;
                out.push(line);
                continue;
            }
            None => {
                line.why = WHY_NOT_IN_STORE;
                out.push(line);
                continue;
            }
        };
        if !matches!(uids.get(&definition_id).map(Vec::len), None | Some(1)) {
            line.why = WHY_TEMPLATE;
        } else if idle < GRACE_MS {
            line.why = WHY_RECENT;
        } else if newest && idle < i64::from(idle_days) * DAY_MS {
            line.why = WHY_NEWEST;
        } else {
            let zone_names = conversation_zones(fs, &definition_id);
            let read: Vec<FsZone> = zone_names.iter().map(|z| FsZone { fs, zone: z }).collect();
            let read: Vec<&dyn Zone> = read.iter().map(|z| z as &dyn Zone).collect();
            if let Ok(p) = prove_session(&files, &read) {
                line.records = p.records;
                line.matched = p.matched;
                line.unmatched = p.unmatched + p.whole_files;
                line.why = if line.unmatched == 0 { WHY_MATCHED } else { WHY_NEEDS_IMPORT };
            }
        }
        out.push(line);
    }
    Ok(out)
}

/// End the session files no segment log names, whose owner the store knows. Does nothing while the switch is off.
pub(super) fn sweep_orphans(fs: &FileStore, roots: &Roots, policy: &Policy, now_ms: i64, admit: &Admission, records: &AgentRecords) -> Report {
    let mut report = Report::default();
    if !policy.enabled {
        return report;
    }
    if !segment_logs_readable(fs) {
        tracing::warn!("provider session sweep: a segment log could not be read; orphan files left");
        return report;
    }
    let known: HashSet<String> = agent_uids(fs).iter().flat_map(|uid| segs::segments(fs, uid)).filter_map(|s| s.start.provider_session_id).collect();
    let orphans = find(roots, &known);
    if orphans.is_empty() {
        return report;
    }
    report.orphans = orphans.len();
    let want: HashSet<&str> = orphans.iter().map(|o| o.sid.as_str()).collect();
    let (owners, unreadable) = owners(fs, records, &want);
    if unreadable {
        // A zone left out of the read might hold a session too: nothing is proven to be one agent's.
        tracing::warn!(orphans = report.orphans, "provider session sweep: an agent's record could not be read in full; orphan files left");
        report.ambiguous = report.orphans;
        return report;
    }
    let uids = uids_by_definition(fs);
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
        // The lease and the provider zone are the agent's own, by uid. A definition no segment log names has never run
        // since the log began, so no agent runs from it now and the uid is the definition's id; one that two agents
        // ran from (a template) has no single owner.
        let uid = match uids.get(&definition_id).map(Vec::as_slice) {
            None => definition_id.clone(),
            Some([uid]) => uid.clone(),
            Some(_) => {
                report.ambiguous += 1;
                continue;
            }
        };
        let Some(files) = SessionFiles::at(&o.project_dir, &o.sid) else { continue };
        let Some(written) = newest_modified_ms(&files) else { continue };
        let idle = now_ms - written;
        if idle < GRACE_MS || (newest && idle < i64::from(policy.idle_days) * DAY_MS) {
            continue;
        }
        let ended = Ended { agent_uid: uid.clone(), definition_id, sid: o.sid.clone(), harness: Harness::Claude, files, reason: Reason::Orphan };
        report.ended += 1;
        if admit.hold(&uid).is_none() {
            report.skipped += 1;
            continue;
        }
        // Under the lease: the file must not have been written since it was read.
        let unchanged = || SessionFiles::at(&o.project_dir, &o.sid).as_ref().and_then(newest_modified_ms) == Some(written);
        end_one(fs, &uid, &ended, roots, admit, &unchanged, &mut report, &mut text_caches);
    }
    report
}

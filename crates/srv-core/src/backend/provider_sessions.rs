// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The end of a provider session, found from the segment index (`SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` 5.4).
//!
//! Only Claude's session files are swept ([`Harness::ALL`]): each is matched record by record against the store. The
//! session files of every other harness stay where they are, whatever the store holds. Codex's rollouts are among them:
//! the code that would import one whole is here, but nothing sweeps it yet.
//!
//! AgentMux records every provider session it starts, per agent (`continuity_segments`: the session id, the config
//! folder, the working folder). A session has **ended** when
//! - the agent has moved on to another session (a fresh start, or an id that could not be resumed): it is no longer
//!   the newest session the agent's segments name; or
//! - it is the agent's newest session, no process holds it, and nothing has written to it for the idle limit
//!   (`agent:rawsessionidledays`, 7 days, at most 30); or
//! - the agent was deleted (provably: its definition is retired and no longer active), which ends its newest session
//!   at once.
//!
//! A stop, a restart and a quit do not end a session: the agent resumes it. Only sessions AgentMux started are ever
//! looked at (the ids in its own segment log), only inside folders AgentMux owns (never a person's own CLI home), and
//! only by exact session id: `<project folder>/<id>.jsonl` and `<id>/`. For each ended session
//! [`provider_end::end_session_as`](super::transcript::provider_end::end_session_as) proves, imports and removes.
//!
//! A sweep removes files, so it runs unless `history:sessionfilesweep` is set to false. Each session's files go
//! only after the proof says the history holds what they hold; one that fails the proof is left where it is.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::backend::attachments::store::{text_cache_ids, Store};
use crate::backend::cleanup_hold::Removal;
use crate::backend::continuity_segments::{self as segs, Segment};
use crate::backend::history::record::AgentRecords;
use crate::registry::LeaseStore;
use crate::backend::storage::filestore::{repair, FileStore};
use crate::backend::transcript::damage;
use crate::backend::transcript::provider_end::{end_session_as, measure, newest_modified_ms, prove_session, FsZone, Hold, Proof, SessionFiles, Zone};

/// The sweep's switch: on unless set to false.
pub const KEY_SWEEP: &str = "history:sessionfilesweep";
/// How long the newest session may go unwritten before it ends. A person's setting; the word stays internal.
pub const KEY_IDLE_DAYS: &str = "agent:rawsessionidledays";
pub const DEFAULT_IDLE_DAYS: u32 = 7;
pub const MAX_IDLE_DAYS: u32 = 30;
/// A session file written to this recently is never touched.
const GRACE_MS: i64 = 60 * 60 * 1000;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    pub enabled: bool,
    pub idle_days: u32,
}

impl Policy {
    /// What the settings ask for. A missing sweep key is on and a mistyped one is off (the sweep removes files, so a
    /// doubtful value does not run it); the idle limit is at least one day and at most [`MAX_IDLE_DAYS`].
    pub fn from_extra(extra: &HashMap<String, serde_json::Value>) -> Self {
        let idle = extra.get(KEY_IDLE_DAYS).and_then(|v| v.as_f64()).filter(|n| n.is_finite()).map_or(DEFAULT_IDLE_DAYS, |n| (n.floor().max(1.0) as u32).min(MAX_IDLE_DAYS));
        Self { enabled: extra.get(KEY_SWEEP).map_or(true, |v| v.as_bool().unwrap_or(false)), idle_days: idle }
    }
}

/// The folders AgentMux owns provider homes in.
pub struct Roots {
    pub shared: Option<PathBuf>,
    pub agentmux_home: Option<PathBuf>,
    /// The attachment store, whose extracted-text cache goes with the session that was told of it.
    pub attachments: Option<PathBuf>,
    /// The shared definition folder, which says an agent was deleted (its record moved to `retired/`).
    pub definitions: Option<PathBuf>,
}

impl Roots {
    pub fn from_env() -> Self {
        let shared = agentmux_common::state_dir_env().map(PathBuf::from).or_else(|| crate::srv_info::agentmux_root().map(|r| r.join("shared")));
        Self { shared, agentmux_home: crate::srv_info::agentmux_root(), attachments: Some(crate::backend::base::get_mux_data_dir().join("attachments")), definitions: crate::registry::resolve_shared_definitions_dir() }
    }

    /// Whether the agent's definition is provably deleted: gone from the active definitions and present among the
    /// retired ones. A folder that cannot be read, or an agent that was never recorded there, is not deleted.
    pub fn agent_deleted(&self, definition_id: &str) -> bool {
        let Some(dir) = self.definitions.as_ref().filter(|d| d.is_dir()) else { return false };
        crate::registry::DefinitionStore::open(dir.clone()).is_ok_and(|defs| !defs.exists(definition_id) && defs.exists_anywhere(definition_id))
    }

    /// Whether `config_dir` is a provider home AgentMux made: under the shared `providers` or `identities`, or a
    /// channel's or dev build's `identities`. A person's own `~/.claude` is none of these.
    pub fn owns(&self, config_dir: &Path) -> bool {
        let under = |root: &Option<PathBuf>, parts: &[&str]| {
            root.as_ref().is_some_and(|r| config_dir.starts_with(parts.iter().fold(r.clone(), |p, s| p.join(s))))
        };
        if under(&self.shared, &["providers"]) || under(&self.shared, &["identities"]) {
            return true;
        }
        let Some(home) = &self.agentmux_home else { return false };
        ["channels", "dev"].iter().any(|top| config_dir.starts_with(home.join(top)) && config_dir.components().any(|c| c.as_os_str() == "identities"))
    }
}

/// What keeps an agent from starting while its session files are removed: the agent's single-live-instance lease,
/// taken for the removal only. An agent that is running holds it, so its sessions are not touched; one that starts
/// meanwhile makes the removal stop at its next file (`cleanup_hold`).
pub struct Admission {
    store: Arc<LeaseStore>,
    boot: Arc<str>,
    /// How often a held lease is renewed (the lease lapses after 15 seconds).
    renew_every: std::time::Duration,
}

/// A lease held for the removal. A thread renews it until the hold is dropped, so a long removal cannot outlast it;
/// [`Hold::still_held`] renews it too and fails once it belongs to someone else. Let go on drop.
pub(super) struct Held {
    store: Arc<LeaseStore>,
    lease: crate::registry::Lease,
    stop: Arc<std::sync::atomic::AtomicBool>,
    lost: Arc<std::sync::atomic::AtomicBool>,
    renewer: Option<std::thread::JoinHandle<()>>,
    /// A start of the agent waits until this is dropped, which is after the lease was let go.
    removal: Removal,
}

impl Held {
    fn new(store: Arc<LeaseStore>, lease: crate::registry::Lease, every: std::time::Duration, removal: Removal) -> Self {
        use std::sync::atomic::{AtomicBool, Ordering};
        let (stop, lost) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let renewer = {
            let (store, lease, stop, lost) = (Arc::clone(&store), lease.clone(), Arc::clone(&stop), Arc::clone(&lost));
            std::thread::spawn(move || {
                let step = std::time::Duration::from_millis(20).min(every);
                let mut waited = std::time::Duration::ZERO;
                while !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(step);
                    waited += step;
                    if waited >= every {
                        waited = std::time::Duration::ZERO;
                        if store.renew(&lease).is_err() {
                            lost.store(true, Ordering::Relaxed);
                        }
                    }
                }
            })
        };
        Self { store, lease, stop, lost, renewer: Some(renewer), removal }
    }
}

impl Hold for Held {
    fn still_held(&self) -> Result<(), String> {
        if self.removal.is_asked_to_stop() {
            return Err(RUNNING.to_string());
        }
        if self.lost.load(std::sync::atomic::Ordering::Relaxed) || self.store.renew(&self.lease).is_err() {
            self.lost.store(true, std::sync::atomic::Ordering::Relaxed);
            return Err("the agent's lease was lost during the removal".to_string());
        }
        Ok(())
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(t) = self.renewer.take() {
            let _ = t.join();
        }
        let _ = self.store.release(&self.lease);
    }
}

impl Admission {
    /// `None` when there is no lease store (no shared registry): nothing can then be proved safe, so nothing is swept.
    pub fn new(registry: Option<Arc<crate::registry::Registry>>) -> Option<Self> {
        Some(Self {
            store: crate::backend::agent_admission::lease_store_for(registry)?,
            boot: Arc::from(format!("provider-sweep-{}", uuid::Uuid::new_v4())),
            renew_every: std::time::Duration::from_secs(2),
        })
    }

    #[cfg(test)]
    pub(super) fn with_store(store: Arc<LeaseStore>, renew_every: std::time::Duration) -> Self {
        Self { store, boot: Arc::from("provider-sweep-test"), renew_every }
    }

    pub(super) fn hold(&self, uid: &str) -> Option<Held> {
        let removal = Removal::begin(uid)?;
        let info = crate::backend::agent_admission::claimant_info();
        let lease = self.store.claim_as(uid, &self.boot, "provider-sweep", None, &info).ok()?;
        Some(Held::new(Arc::clone(&self.store), lease, self.renew_every, removal))
    }
}

/// Why a session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// The agent is in another session now.
    Replaced,
    /// The newest session went unwritten for the idle limit.
    Idle,
    /// The agent was deleted.
    Deleted,
    /// No segment log names the session; the store says whose it is ([`orphans`]).
    Orphan,
}

/// The harnesses whose session files the sweep proves and removes, and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Harness {
    /// `<project folder>/<id>.jsonl` and `<id>/`; its records are matched against the store.
    Claude,
    /// Not swept yet (see [`Harness::ALL`]). One rollout file under the agent's `CODEX_HOME/sessions/<year>/<month>/<day>/`; it is imported whole and read back. A
    /// thread ends once a newer one began and it is idle for the limit, or when the agent is deleted; never the newest.
    #[allow(dead_code)]
    Codex,
}

impl Harness {
    /// The harnesses whose sessions the sweep ends. Codex is left out: nothing proves yet that a thread is over (a resumed
    /// older one records nothing new).
    const ALL: [Harness; 1] = [Harness::Claude];

    /// The provider id its segments carry.
    fn provider(self) -> &'static str {
        match self {
            Harness::Claude => "claude",
            Harness::Codex => "codex",
        }
    }

    /// Whether a segment is part of the chain this harness resumes from. Claude's includes a record from before the provider
    /// was kept; no other does.
    fn in_chain(self, s: &Segment) -> bool {
        match self {
            Harness::Claude => segs::in_resume_chain(s),
            Harness::Codex => s.start.provider == self.provider(),
        }
    }

    fn proof(self) -> Proof {
        match self {
            Harness::Claude => Proof::Records,
            Harness::Codex => Proof::Whole,
        }
    }

    /// Where the session's file is, and the files it is made of. `None` when it is not there.
    fn files(self, config: &str, cwd: &str, sid: &str) -> Option<SessionFiles> {
        match self {
            Harness::Claude => {
                let file = crate::backend::session_backfill::session_file_path(config, cwd, sid)?;
                SessionFiles::at(file.parent()?, sid)
            }
            Harness::Codex => {
                let home = crate::backend::base::expand_home_dir_safe(config);
                SessionFiles::lone_file(sid, crate::backend::blockcontroller::subprocess::codex_context::session_file(&home, sid)?)
            }
        }
    }
}

/// An ended session whose files are there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ended {
    pub agent_uid: String,
    pub definition_id: String,
    pub sid: String,
    pub harness: Harness,
    /// The session's files, as found when it was seen to have ended.
    pub files: SessionFiles,
    pub reason: Reason,
}

fn definition_of(s: &Segment) -> Option<String> {
    if let Some(d) = s.start.definition_id.as_ref().filter(|d| crate::backend::agent_session::is_valid_definition_id(d)) {
        return Some(d.clone());
    }
    let zone = s.start.zone.as_deref()?;
    let id = zone.strip_prefix("agent:")?.split(':').next()?;
    crate::backend::agent_session::is_valid_definition_id(id).then(|| id.to_string())
}

/// The agent's ended sessions whose file is there, from its segments (oldest first within a harness). The newest session is
/// ended when it has been idle for the limit; whether the agent is running now is for the lease to say.
pub fn ended_sessions(uid: &str, segments: &[Segment], roots: &Roots, policy: &Policy, now_ms: i64) -> Vec<Ended> {
    Harness::ALL.into_iter().flat_map(|h| ended_of(h, uid, segments, roots, policy, now_ms)).collect()
}

/// [`ended_sessions`] for the sessions of one harness. What replaces a session is a later one of the same harness: a session
/// of another harness (recorded as provenance) is one this harness was never resumed into.
fn ended_of(harness: Harness, uid: &str, segments: &[Segment], roots: &Roots, policy: &Policy, now_ms: i64) -> Vec<Ended> {
    let Some(newest) = segments.iter().rev().filter(|s| harness.in_chain(s)).find_map(|s| s.start.provider_session_id.clone()) else { return Vec::new() };
    // A segment with no end event is not proof that the agent runs: a crash, a kill or a power loss never
    // writes one. Whether the agent runs is the lease's to say, which the sweep holds before it removes
    // anything and looks at again under the removal. An unclosed segment counts from the time it started.
    let last_seen = segments.iter().rfind(|s| harness.in_chain(s)).map_or(0, |s| s.ended_at_ms.unwrap_or(s.start.started_at_ms));
    let mut seen = HashSet::new();
    let mut deleted: HashMap<String, bool> = HashMap::new();
    let mut out = Vec::new();
    for s in segments.iter().filter(|s| s.start.provider == harness.provider()) {
        let (Some(sid), Some(config)) = (s.start.provider_session_id.as_deref(), s.start.config_dir.as_deref()) else { continue };
        let (Some(def), Some(files)) = (definition_of(s), harness.files(config, &s.start.cwd, sid)) else { continue };
        let config_dir = crate::backend::base::expand_home_dir_safe(config);
        if !roots.owns(&config_dir) || !seen.insert((config_dir, s.start.cwd.clone(), sid.to_string())) {
            continue;
        }
        let Some(written) = newest_modified_ms(&files) else { continue };
        if now_ms - written < GRACE_MS {
            continue;
        }
        let reason = if sid != newest {
            // A Codex thread that is not the newest one seen may still be resumed (a thread is recorded once, when it is first
            // seen, so resuming an older one adds no segment): it ends only after it has also gone unwritten for the idle limit.
            if harness == Harness::Codex && now_ms - written < i64::from(policy.idle_days) * DAY_MS {
                continue;
            }
            Reason::Replaced
        } else if *deleted.entry(def.clone()).or_insert_with(|| roots.agent_deleted(&def)) {
            Reason::Deleted
        } else if harness == Harness::Codex {
            // The controller resumes this thread on the agent's next turn and has no way on if its rollout is gone, so it
            // stays while the agent does. Claude's controller starts a fresh session with the conversation's context.
            continue;
        } else if now_ms - written.max(last_seen) >= i64::from(policy.idle_days) * DAY_MS {
            Reason::Idle
        } else {
            continue;
        };
        out.push(Ended { agent_uid: uid.to_string(), definition_id: def, sid: sid.to_string(), harness, files, reason });
    }
    out
}

/// Why a removal was left for later: not a failure.
const RUNNING: &str = "the agent is running or starting";
const DAMAGED: &str = "the agent's saved history is damaged";

/// What a sweep did, in counts.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub agents: usize,
    pub ended: usize,
    pub removed_files: usize,
    pub imported_records: usize,
    pub imported_files: usize,
    /// Extracted-text files of attachments that the ended sessions told their agents of.
    pub removed_text_caches: usize,
    /// Left for later: the agent is running or starting, or its saved history is damaged.
    pub skipped: usize,
    pub failed: usize,
    /// Session files no segment log names.
    pub orphans: usize,
    /// Of those, the ones the store holds no line of: left as they are.
    pub unattributed: usize,
    /// Of those, the ones several agents' zones hold: left as they are.
    pub ambiguous: usize,
}

impl Report {
    fn absorb(&mut self, other: Report) {
        self.ended += other.ended;
        self.removed_files += other.removed_files;
        self.imported_records += other.imported_records;
        self.imported_files += other.imported_files;
        self.skipped += other.skipped;
        self.failed += other.failed;
        self.orphans += other.orphans;
        self.unattributed += other.unattributed;
        self.ambiguous += other.ambiguous;
    }
}

/// The zones that may hold an agent's conversation, oldest first: its archives, then its current one.
fn conversation_zones(fs: &FileStore, def: &str) -> Vec<String> {
    let prefix = format!("agent:{def}:archive:");
    let mut archives: Vec<(u64, String)> = fs
        .zone_ids_with_prefix(&prefix)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|z| z.strip_prefix(&prefix).and_then(|t| t.parse::<u64>().ok()).map(|t| (t, z.clone())))
        .collect();
    archives.sort();
    archives.into_iter().map(|(_, z)| z).chain([format!("agent:{def}:current")]).collect()
}

/// Whether a session of `provider` is imported as its whole file, not as the line records History reads.
pub(crate) fn imports_whole(provider: &str) -> bool {
    [Harness::Claude, Harness::Codex].into_iter().any(|h| h.provider() == provider && h.proof() == Proof::Whole)
}

/// Where what the store lacks is imported: a zone of the agent's own, not its transcript zone, so a new conversation
/// (which clears that) never erases it.
pub(crate) fn provider_zone(uid: &str) -> Option<String> {
    crate::backend::agent_session::is_valid_definition_id(uid).then(|| format!("agent-uid:{uid}:provider"))
}

/// End the sessions of one agent. Every failure is counted and logged and removes nothing.
fn sweep_agent(fs: &FileStore, uid: &str, roots: &Roots, policy: &Policy, now_ms: i64, admit: &Admission, report: &mut Report, text_caches: &mut Vec<String>) {
    if provider_zone(uid).is_none() {
        return;
    }
    let ended = ended_sessions(uid, &segs::segments(fs, uid), roots, policy, now_ms);
    report.ended += ended.len();
    // An agent that is running holds its lease: look before the proof, which is the long part.
    if !ended.is_empty() && admit.hold(uid).is_none() {
        report.skipped += ended.len();
        tracing::debug!(agent = %uid, sessions = ended.len(), "provider session sweep: the agent is running or starting");
        return;
    }
    for e in ended {
        let still_ended = || ended_sessions(uid, &segs::segments(fs, uid), roots, policy, now_ms).iter().any(|x| x.sid == e.sid);
        end_one(fs, uid, &e, roots, admit, &still_ended, report, text_caches);
    }
}

/// Prove, import and remove one ended session. `still_ended` is asked again under the agent's lease, just before
/// any file is touched.
fn end_one(fs: &FileStore, uid: &str, e: &Ended, roots: &Roots, admit: &Admission, still_ended: &dyn Fn() -> bool, report: &mut Report, text_caches: &mut Vec<String>) {
    let (Some(write_zone), files) = (provider_zone(uid), &e.files) else { return };
    // A whole-file proof matches nothing against the store, so it reads none of its zones.
    let zone_names = if e.harness.proof() == Proof::Records { conversation_zones(fs, &e.definition_id) } else { Vec::new() };
    // The session's file may be the only other place that holds what the damaged pages held.
    let damaged = || zone_names.iter().any(|z| damage::is_damaged(z));
    if damaged() {
        report.skipped += 1;
        tracing::info!(agent = %uid, session = %e.sid, "provider session sweep: kept, the agent's saved history is damaged");
        return;
    }
    let read: Vec<FsZone> = zone_names.iter().map(|z| FsZone { fs, zone: z }).collect();
    let read: Vec<&dyn Zone> = read.iter().map(|z| z as &dyn Zone).collect();
    // After the proof and the import, and before any file is touched: hold the agent's lease, so it cannot
    // resume this session now, and look again under it that the session is still ended.
    let mut admit_removal = || -> Result<Box<dyn Hold>, String> {
        let held = admit.hold(uid).ok_or_else(|| RUNNING.to_string())?;
        if !still_ended() {
            return Err("the session is in use again".to_string());
        }
        if damaged() {
            return Err(DAMAGED.to_string());
        }
        Ok(Box::new(held))
    };
    // The session's own file says which text versions its agent was told of; read before it is removed.
    let told = roots.attachments.as_ref().map(|_| text_caches_told(files)).unwrap_or_default();
    match end_session_as(files, e.harness.proof(), &read, &FsZone { fs, zone: &write_zone }, &mut admit_removal, &mut |_, _| {}) {
        Ok(o) => {
            text_caches.extend(told);
            report.removed_files += o.removed_files;
            report.imported_records += o.imported_records;
            report.imported_files += o.imported_files;
            tracing::info!(agent = %uid, session = %e.sid, reason = ?e.reason, files = o.files, records = o.records, matched = o.matched, imported_records = o.imported_records, imported_files = o.imported_files, "provider session ended");
        }
        Err(err) if err == RUNNING => {
            report.skipped += 1;
            tracing::debug!(agent = %uid, session = %e.sid, "provider session sweep: the agent started meanwhile");
        }
        Err(err) if err == DAMAGED => {
            report.skipped += 1;
            tracing::info!(agent = %uid, session = %e.sid, "provider session sweep: kept, damage to the agent's saved history was found meanwhile");
        }
        Err(err) => {
            report.failed += 1;
            tracing::warn!(agent = %uid, session = %e.sid, error = %err, "provider session not removed");
        }
    }
}

/// The attachments whose extracted text the session's file names (the message that gave the agent its files says
/// where each text version is). Empty when the file cannot be read: nothing is then deleted.
fn text_caches_told(files: &SessionFiles) -> Vec<String> {
    use std::io::BufRead;
    let Ok(file) = std::fs::File::open(&files.jsonl) else { return Vec::new() };
    let mut ids: Vec<String> = Vec::new();
    let mut line = Vec::new();
    let mut reader = std::io::BufReader::new(file);
    while reader.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
        for id in text_cache_ids(&String::from_utf8_lossy(&line)) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        line.clear();
    }
    ids
}

/// The agent uids that have a segment log.
fn agent_uids(fs: &FileStore) -> Vec<String> {
    let mut uids: Vec<String> = fs
        .zone_ids_with_prefix("agent-uid:")
        .unwrap_or_default()
        .into_iter()
        .filter_map(|z| z.strip_prefix("agent-uid:").and_then(|r| r.strip_suffix(":segments")).map(str::to_string))
        .collect();
    uids.sort();
    uids
}

/// End every ended session, when the policy is on. A pass that is not enabled reads nothing and removes nothing.
pub fn sweep(fs: &FileStore, roots: &Roots, policy: &Policy, now_ms: i64, admit: &Admission) -> Report {
    let mut report = Report::default();
    if !policy.enabled {
        return report;
    }
    let mut text_caches = Vec::new();
    for uid in agent_uids(fs) {
        report.agents += 1;
        sweep_agent(fs, &uid, roots, policy, now_ms, admit, &mut report, &mut text_caches);
    }
    report.removed_text_caches = remove_unreferenced_text_caches(fs, roots, text_caches);
    report
}

/// Delete the text caches of `ended` that no session file left on disk names. An attachment's id is its content hash,
/// so one cache is shared by every session that was given the same document, of this agent and of any other: it goes
/// only when the last session that names it has gone. Every agent's remaining session files are read for that (after
/// the sweep, so the files just removed are not among them), and only when there is something to delete.
fn remove_unreferenced_text_caches(fs: &FileStore, roots: &Roots, mut ended: Vec<String>) -> usize {
    let Some(root) = &roots.attachments else { return 0 };
    ended.sort();
    ended.dedup();
    let mut seen = HashSet::new();
    // A session of another provider may hold a path to the same shared cache (attachment delivery is not Claude-only),
    // and only a Claude session file can be read for it here. While one exists, nothing is deleted: a path that was
    // deleted is not extracted again.
    let mut unchecked = false;
    for uid in agent_uids(fs) {
        let segments = segs::segments(fs, &uid);
        // Only the session an agent would resume next can still name a cache: an older session of another provider is
        // never resumed, so it does not keep every cache in the store.
        let newest = segments.iter().rposition(|s| s.start.provider_session_id.is_some());
        for (i, s) in segments.iter().enumerate() {
            if ended.is_empty() {
                return 0;
            }
            if s.start.provider != "claude" {
                unchecked |= Some(i) == newest;
                continue;
            }
            let (Some(sid), Some(config)) = (s.start.provider_session_id.as_deref(), s.start.config_dir.as_deref()) else { continue };
            let Some(file) = crate::backend::session_backfill::session_file_path(config, &s.start.cwd, sid) else { continue };
            let Some(files) = file.parent().and_then(|dir| SessionFiles::at(dir, sid)) else { continue };
            if files.jsonl.is_file() && seen.insert(files.jsonl.clone()) {
                let named = text_caches_told(&files);
                ended.retain(|id| !named.contains(id));
            }
        }
    }
    if unchecked {
        tracing::debug!(kept = ended.len(), "text caches kept: a session of another provider cannot be checked for them");
        return 0;
    }
    Store::new(root.clone()).remove_text_caches(&ended)
}

/// [`sweep`] over the global transcript store, where the segment logs, the conversation zones and the agent's provider
/// zone live (the per-channel store holds none of them). `None` when there is no global store: nothing is swept then.
pub fn sweep_global(roots: &Roots, policy: &Policy, now_ms: i64, registry: Option<Arc<crate::registry::Registry>>) -> Option<Report> {
    let global = crate::backend::agent_session::global_transcript_store()?;
    // A session's file may be the only other place that holds what a damaged page held, so nothing goes before the first check.
    let sound = global.integrity().map(|i| i.problem.is_none());
    if crate::registry::resolve_shared_transcripts_dir().is_some_and(|d| repair::unfinished(&d.join("filestore.db"), sound)) {
        tracing::info!("provider session sweep: left for later, the history store is damaged, not repaired yet or not checked yet");
        return None;
    }
    let admit = Admission::new(registry)?;
    let mut report = sweep(global, roots, policy, now_ms, &admit);
    report.absorb(orphans::sweep_orphans(global, roots, policy, now_ms, &admit, global_records()));
    Some(report)
}

/// The agents' records in the global store, read incrementally, so an hourly pass reads only what was appended.
fn global_records() -> &'static AgentRecords {
    static RECORDS: std::sync::OnceLock<AgentRecords> = std::sync::OnceLock::new();
    RECORDS.get_or_init(AgentRecords::global)
}

/// The switch of the report-only pass: off unless set, and it never removes anything.
pub const KEY_REPORT: &str = "history:sessionfilereport";

/// Whether the report-only pass is asked for.
pub fn report_enabled(extra: &HashMap<String, serde_json::Value>) -> bool {
    extra.get(KEY_REPORT).and_then(|v| v.as_bool()).unwrap_or(false)
}

/// What the report-only pass found, by why: how many session files and how many bytes.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ReportTotals {
    pub sessions: usize,
    pub bytes: u64,
    pub by_why: std::collections::BTreeMap<&'static str, (usize, u64)>,
}

impl ReportTotals {
    fn of(lines: &[orphans::Line]) -> Self {
        let mut t = Self::default();
        for l in lines {
            t.sessions += 1;
            t.bytes += l.bytes;
            let e = t.by_why.entry(l.why).or_default();
            e.0 += 1;
            e.1 += l.bytes;
        }
        t
    }

    /// Removable with nothing lost: every record is in the store, or an end would import what the store lacks first.
    pub fn removable_bytes(&self) -> u64 {
        [orphans::WHY_MATCHED, orphans::WHY_NEEDS_IMPORT].iter().filter_map(|k| self.by_why.get(k)).map(|v| v.1).sum()
    }
}

/// The report as a table, one session per line: session, project folder, files, bytes, idle days, why, records,
/// matched, unmatched. Names and counts only: no conversation text.
fn report_table(lines: &[orphans::Line]) -> String {
    let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
    let mut out = String::from("session\tproject\tfiles\tbytes\tidle_days\twhy\trecords\tmatched\tunmatched\n");
    for l in lines {
        out.push_str(&format!("{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n", clean(&l.sid), clean(&l.project), l.files, l.bytes, l.idle_days, l.why, l.records, l.matched, l.unmatched));
    }
    out
}

/// The report-only pass over the global store: for every provider session file no segment log names, the sweep's own
/// owner test and proof, and the result written beside the store (`provider-session-report.tsv`, replaced each time)
/// with its totals returned. It removes, imports and locks nothing, and runs only when asked for.
pub fn report_global(roots: &Roots, idle_days: u32, now_ms: i64) -> Option<Result<ReportTotals, &'static str>> {
    let global = crate::backend::agent_session::global_transcript_store()?;
    Some(report_to(global, roots, idle_days, now_ms, global_records(), global.path().and_then(|p| p.parent().map(Path::to_path_buf)).as_deref()))
}

fn report_to(fs: &FileStore, roots: &Roots, idle_days: u32, now_ms: i64, records: &AgentRecords, dir: Option<&Path>) -> Result<ReportTotals, &'static str> {
    let mut lines = orphans::report_orphans(fs, roots, idle_days, now_ms, records)?;
    lines.sort_by(|a, b| (b.bytes, &a.sid).cmp(&(a.bytes, &b.sid)));
    if let Some(dir) = dir {
        let (tmp, dest) = (dir.join("provider-session-report.tsv.tmp"), dir.join("provider-session-report.tsv"));
        if std::fs::write(&tmp, report_table(&lines)).and_then(|()| std::fs::rename(&tmp, &dest)).is_err() {
            tracing::warn!("provider session report: the table could not be written beside the store");
        }
    }
    Ok(ReportTotals::of(&lines))
}

#[path = "provider_orphans.rs"]
mod orphans;

#[cfg(test)]
#[path = "provider_sessions_tests.rs"]
mod tests;

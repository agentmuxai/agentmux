// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Clears the version folders an upgrade leaves behind, and the portables it unpacked.
//!
//! Every upgrade starts the new version on a copy of the old version's data
//! (`channels/<channel>/versions/<v>/`), and the updater unpacks a new portable beside the running
//! one. Nothing removes the old ones, so a machine that upgrades daily gains 0.5-1 GB of each a day.
//!
//! A folder of this srv's own channel goes only when ALL hold:
//!
//! - it is older than the version this srv runs (a newer one is another build's, or a rollback
//!   already taken: not ours to judge);
//! - it is not one of the newest `keep_previous` older versions (the way back, one by default), and not the version
//!   the running one copied its data from (after a rollback that is not the newest);
//! - no running process names it: not in its command line, its working folder, its program path or
//!   its environment (every agent's shell carries `AGENTMUX_DATA_DIR`), and the pid its `srv.lock`
//!   records is not a live AgentMux process;
//! - its databases, if it has any, are shown to be in the running version: copied forward to it, and not written since
//!   ([`carried_chain`]);
//! - its data holds no copy that was undone (`data/db.undone`, `db.undone.2`, ...): that is work no other version has, so
//!   such a folder is never removed, and neither is one whose data folder cannot be read;
//! - nothing in it was written for `idle` (a day by default);
//! - the machine's processes could be read at all. A scan that fails keeps everything: a guard that
//!   cannot see must not approve.
//!
//! Before a version folder goes, its `data/attachments` (the images and files old conversations
//! show) are copied into the running version's attachments store, so no old image vanishes; a
//! copy that cannot finish keeps the folder. So is a folder that holds something an update could not copy into the
//! running version yet (`data/carry-missed.json`).
//!
//! A removal renames the folder first, which Windows refuses while any file in it is open, and only
//! then deletes it, so a crash leaves a `*.removing-<pid>` folder the next pass finishes. Portable
//! folders (`agentmux-<v>-x64-portable`) are the user's: they are listed, and removed only when
//! `oldversions:portables` is on, and only those the updater unpacked for this channel (they record
//! it). Nothing here follows a symlink, and a name that is not a plain `x.y.z` is left alone.
//!
//! [`run`] with `dry_run` only reads. `old_versions_service` calls it daily and the
//! `/agentmux/old-versions` route lets an agent look at the plan, or carry out what it shows.

use crate::backend::agent_folders;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Serialize;

/// Settings keys (the free-form part of the settings file).
pub const KEY_CLEAN: &str = "oldversions:clean";
pub const KEY_KEEP_PREVIOUS: &str = "oldversions:keep_previous";
pub const KEY_IDLE_HOURS: &str = "oldversions:idle_hours";
pub const KEY_PORTABLES: &str = "oldversions:portables";

/// What goes, and whether the daily pass removes it or only reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct Policy {
    /// The daily pass removes what it finds. Off: it only logs the plan.
    pub clean: bool,
    /// How many of the newest older versions are kept as the way back; never fewer than one.
    pub keep_previous: usize,
    /// A folder written to within this long is in use.
    pub idle: Duration,
    /// Unpacked portable folders are removed too.
    pub portables: bool,
}

impl Default for Policy {
    fn default() -> Self {
        // Packaged installs remove by default: the operator asked for the 24 GB of old version
        // folders to go. Every guard below still decides what is safe, and `oldversions:clean:
        // false` turns removal off.
        Self { clean: true, keep_previous: 1, idle: Duration::from_secs(24 * 3600), portables: false }
    }
}

impl Policy {
    /// The policy the settings ask for; a missing or mistyped key keeps its default.
    pub fn from_extra(extra: &HashMap<String, serde_json::Value>) -> Self {
        Self::from_extra_for(extra, false)
    }

    /// [`from_extra`](Self::from_extra). Removal is on by default for every packaged install;
    /// `hosted` is kept for callers and no longer changes that default. An explicit
    /// `oldversions:clean` still wins.
    pub fn from_extra_for(extra: &HashMap<String, serde_json::Value>, _hosted: bool) -> Self {
        let d = Self::default();
        let num = |key: &str| extra.get(key).and_then(|v| v.as_f64()).filter(|n| n.is_finite() && *n >= 0.0);
        Self {
            clean: extra.get(KEY_CLEAN).and_then(|v| v.as_bool()).unwrap_or(d.clean),
            keep_previous: num(KEY_KEEP_PREVIOUS).map_or(d.keep_previous, |n| (n as usize).max(1)),
            idle: num(KEY_IDLE_HOURS).and_then(|h| Duration::try_from_secs_f64(h * 3600.0).ok()).unwrap_or(d.idle),
            portables: extra.get(KEY_PORTABLES).and_then(|v| v.as_bool()).unwrap_or(d.portables),
        }
    }
}

/// Where the folders are, and which version this srv is.
#[derive(Debug, Clone)]
pub struct Layout {
    /// `channels/<channel>/versions`.
    pub versions_root: PathBuf,
    /// The folder name of the version this srv runs.
    pub running: String,
    /// This srv's data channel, which an unpacked portable records.
    pub channel: String,
    /// Folders holding unpacked portables: beside the running install, and the channel's `updates/<v>/`.
    pub portable_parents: Vec<PathBuf>,
}

/// The layout of this srv, or `None` when it has no per-version folders (a `task dev` build, a
/// test home).
pub fn layout_from_env() -> Option<Layout> {
    let paths = agentmux_common::DataPaths::from_env()?;
    let version_dir = paths.data_dir.parent()?;
    let versions_root = version_dir.parent()?;
    if versions_root.file_name()? != "versions" || versions_root.parent()? != paths.instance_dir {
        return None;
    }
    let mut portable_parents = Vec::new();
    match crate::backend::update::install::detect() {
        crate::backend::update::install::InstallKind::WindowsPortable { root } | crate::backend::update::install::InstallKind::LinuxPortable { root } => {
            portable_parents.extend(root.parent().map(Path::to_path_buf));
        }
        _ => {}
    }
    if let Ok(entries) = std::fs::read_dir(paths.instance_dir.join("updates")) {
        portable_parents.extend(entries.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()));
    }
    Some(Layout {
        versions_root: versions_root.to_path_buf(),
        running: version_dir.file_name()?.to_string_lossy().into_owned(),
        channel: paths.channel,
        portable_parents,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// `versions/<v>/`: an old version's data, logs and caches.
    VersionData,
    /// An unpacked portable of an old version.
    Portable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Keep {
    /// The version this srv runs.
    Running,
    /// Newer than the running version.
    NotOlder,
    /// A way back: one of the newest older versions, or the one the running version copied its data from.
    Rollback,
    /// A running process names it.
    InUse,
    /// The processes could not be read, so nothing can be shown to be unused.
    ScanFailed,
    /// Written to within the idle time.
    RecentlyActive,
    /// It has databases, or something an update could not copy, that are not shown to be in the running version.
    NotCarried,
    /// Its data holds a copy that was undone, or its data folder cannot be read to tell.
    HoldsUndoneWork,
    /// An agent's working folder is in it, or whether one is cannot be read.
    HoldsAgentFolder,
    /// A folder that is not an AgentMux version or not one the updater unpacked for this channel,
    /// or a symlink.
    NotOurs,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Candidate {
    pub dir: PathBuf,
    pub version: String,
    pub kind: Kind,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Plan {
    pub removable: Vec<Candidate>,
    /// `(folder, why)`.
    pub kept: Vec<(PathBuf, Keep)>,
}

impl Plan {
    pub fn reclaimable_bytes(&self) -> u64 {
        self.removable.iter().map(|c| c.bytes).sum()
    }
}

/// One running process, as the guard needs it.
#[derive(Debug, Clone, Default)]
pub struct ProcView {
    pub pid: u32,
    /// Its program name.
    pub name: String,
    /// Its program path, working folder, arguments and environment entries.
    pub strings: Vec<String>,
}

/// What is running right now.
#[derive(Debug, Clone, Default)]
pub struct InUse {
    /// `None` when the processes could not be read.
    pub procs: Option<Vec<ProcView>>,
    /// The folders the agents work in; `None` when they could not be read.
    pub agent_folders: Option<Vec<PathBuf>>,
}

fn normal(s: &str) -> String {
    let s = s.replace('\\', "/").to_ascii_lowercase();
    // `canonicalize` on Windows gives a `\\?\C:\...` path.
    s.strip_prefix("//?/").map_or_else(|| s.clone(), str::to_string)
}

impl InUse {
    /// Everything about the processes this machine runs, with the agents' folders as the caller read them.
    pub fn scan(agent_folders: Option<Vec<PathBuf>>) -> Self {
        let mut sys = sysinfo::System::new();
        sys.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::All,
            true,
            sysinfo::ProcessRefreshKind::nothing()
                .with_cwd(sysinfo::UpdateKind::Always)
                .with_exe(sysinfo::UpdateKind::Always)
                .with_cmd(sysinfo::UpdateKind::Always)
                .with_environ(sysinfo::UpdateKind::Always),
        );
        let procs: Vec<ProcView> = sys
            .processes()
            .iter()
            .map(|(pid, p)| {
                let mut strings: Vec<String> = Vec::new();
                strings.extend(p.exe().map(|e| e.to_string_lossy().into_owned()));
                strings.extend(p.cwd().map(|c| c.to_string_lossy().into_owned()));
                strings.extend(p.cmd().iter().map(|a| a.to_string_lossy().into_owned()));
                strings.extend(p.environ().iter().map(|e| e.to_string_lossy().into_owned()));
                ProcView { pid: pid.as_u32(), name: p.name().to_string_lossy().into_owned(), strings }
            })
            .collect();
        // Even a nearly idle machine runs dozens: an empty list means the scan did not work.
        Self { procs: (!procs.is_empty()).then_some(procs), agent_folders }
    }

    /// Whether any process names `dir` or something inside it. A name that continues the last
    /// component (`0.60.10` for `0.60.1`) is not a mention.
    pub fn mentions(&self, dir: &Path) -> bool {
        let needle = normal(&dir.to_string_lossy());
        let needle = needle.trim_end_matches('/');
        if needle.is_empty() {
            return false;
        }
        self.procs.iter().flatten().flat_map(|p| p.strings.iter()).any(|s| {
            let hay = normal(s);
            hay.match_indices(needle).any(|(i, _)| {
                hay[i + needle.len()..].chars().next().is_none_or(|c| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+')))
            })
        })
    }

    /// Whether `pid` is a live AgentMux process.
    fn agentmux_alive(&self, pid: u32) -> bool {
        self.procs.iter().flatten().any(|p| p.pid == pid && p.name.to_ascii_lowercase().contains("agentmux"))
    }
}

/// `x.y.z`, three numbers and nothing else: a local build's `0.60.2+g...` is not a release.
fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let mut it = s.split('.');
    let mut next = || it.next().filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())).and_then(|p| p.parse::<u64>().ok());
    let v = (next()?, next()?, next()?);
    it.next().is_none().then_some(v)
}

/// The version in an unpacked portable's folder name.
fn portable_version(name: &str) -> Option<&str> {
    if cfg!(windows) {
        name.strip_prefix("agentmux-")?.strip_suffix("-x64-portable")
    } else {
        name.strip_prefix("AgentMux-")
    }
}

/// `name` without the `.removing-<pid>` a removal renames a folder to.
fn leftover_stem(name: &str) -> Option<&str> {
    let (stem, pid) = name.rsplit_once(".removing-")?;
    (!pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit())).then_some(stem)
}

/// Whether `stem` is the name of a folder of `kind` that this module removes.
fn stem_is_ours(kind: Kind, stem: &str) -> bool {
    match kind {
        Kind::Portable => portable_version(stem).and_then(parse_version).is_some(),
        Kind::VersionData => parse_version(stem).is_some(),
    }
}

/// Total size of the files under `dir`, never following a symlink.
pub(crate) fn dir_size(dir: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for entry in rd.flatten() {
            let Ok(meta) = std::fs::symlink_metadata(entry.path()) else { continue };
            if meta.is_dir() {
                stack.push(entry.path());
            } else {
                total += meta.len();
            }
        }
    }
    total
}

/// The newest write to any file or folder under `dir`, symlinks not followed. A running version
/// writes its databases and logs; one that stopped has been still since. A folder's own time moves
/// only when an entry is added or removed, so the files themselves are looked at.
fn last_activity(dir: &Path) -> Option<SystemTime> {
    let mut newest: Option<SystemTime> = None;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        if let Ok(t) = std::fs::symlink_metadata(&d).and_then(|m| m.modified()) {
            newest = Some(newest.map_or(t, |n| n.max(t)));
        }
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(meta) = e.metadata() else { continue };
            if meta.is_dir() && !meta.file_type().is_symlink() {
                stack.push(e.path());
            } else if let Ok(t) = meta.modified() {
                newest = Some(newest.map_or(t, |n| n.max(t)));
            }
        }
    }
    newest
}

/// The pid `srv.lock` records, if the folder has one.
fn recorded_srv_pid(dir: &Path) -> Option<u32> {
    std::fs::read_to_string(dir.join("data").join(crate::backend::base::SRV_DATA_LOCK_FILE)).ok()?.trim().parse().ok()
}

/// The reason `dir` must stay although it is old enough and beyond the way back, if there is one.
fn in_use_reason(dir: &Path, policy: &Policy, now: SystemTime, in_use: &InUse) -> Option<Keep> {
    if in_use.procs.is_none() {
        return Some(Keep::ScanFailed);
    }
    if agent_folders::holds_agent_folder(dir, in_use.agent_folders.as_deref()) {
        return Some(Keep::HoldsAgentFolder);
    }
    if in_use.mentions(dir) || recorded_srv_pid(dir).is_some_and(|p| in_use.agentmux_alive(p)) {
        return Some(Keep::InUse);
    }
    let idle = last_activity(dir).and_then(|t| now.duration_since(t).ok()).unwrap_or(Duration::ZERO); // unreadable or in the future: just used
    (idle < policy.idle).then_some(Keep::RecentlyActive)
}

struct Entry {
    dir: PathBuf,
    version: String,
    key: (u64, u64, u64),
}

/// Folders of `kind` named by version in `parent`, plus what is kept without being judged.
fn scan_dir(parent: &Path, kind: Kind, layout: &Layout, kept: &mut Vec<(PathBuf, Keep)>, leftovers: &mut Vec<(PathBuf, Kind)>) -> Vec<Entry> {
    let Ok(rd) = std::fs::read_dir(parent) else { return Vec::new() };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        if meta.file_type().is_symlink() {
            kept.push((path, Keep::NotOurs));
            continue;
        }
        if !meta.is_dir() {
            continue;
        }
        if name.contains(".removing-") {
            // Only what a removal of ours renamed: `<a version folder's name>.removing-<pid>`. A
            // portable's parent is the user's, and holds other things.
            if leftover_stem(&name).is_some_and(|stem| stem_is_ours(kind, stem)) {
                leftovers.push((path, kind));
            }
            continue;
        }
        let version = match kind {
            Kind::Portable => portable_version(&name).map(str::to_owned),
            _ => Some(name.clone()),
        };
        let Some(key) = version.as_deref().and_then(parse_version) else {
            // Not ours to judge, unless it looks like a portable of some other kind: stay quiet
            // about unrelated folders in a parent the user owns.
            if kind != Kind::Portable || name.to_ascii_lowercase().starts_with("agentmux") {
                kept.push((path, Keep::NotOurs));
            }
            continue;
        };
        let version = version.unwrap_or_default();
        if kind == Kind::Portable
            && !(crate::backend::update::download::is_staged_portable(&path, &version)
                && agentmux_common::runtime_mode::recorded_channel_in(&path).as_deref() == Some(layout.channel.as_str()))
        {
            kept.push((path, Keep::NotOurs));
            continue;
        }
        out.push(Entry { dir: path, version, key });
    }
    out
}

type Version = (u64, u64, u64);

/// The newest write to the databases in `db_dir`: its `.db` files, and `-wal` files that hold anything (a read-only open can
/// leave an empty one). `Ok(None)` when it has none; an error when that cannot be told.
pub(crate) fn databases_written(db_dir: &Path) -> std::io::Result<Option<SystemTime>> {
    let entries = match std::fs::read_dir(db_dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut newest = None;
    for entry in entries {
        let path = entry?.path();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let wal = name.ends_with(".db-wal");
        if !wal && !name.ends_with(".db") {
            continue;
        }
        // Asked of the file, not the folder listing, which Windows can leave behind for a file still open.
        let meta = std::fs::metadata(&path)?;
        if wal && meta.len() == 0 {
            continue;
        }
        newest = newest.max(Some(meta.modified()?));
    }
    Ok(newest)
}

/// Whether the databases in `source` still hold only what the copy in `copy` took: none was written after the copy was
/// recorded. No when either time cannot be read.
fn unwritten_since_copied(source: &Path, copy: &Path) -> bool {
    let record = copy.join(crate::migrations::carry_forward::CARRIED_FROM_FILE);
    let Ok(copied) = std::fs::metadata(record).and_then(|m| m.modified()) else { return false };
    databases_written(source).is_ok_and(|written| written.is_none_or(|at| at <= copied))
}

/// The versions whose data the running one holds: the `carried-from` records followed back from it, without those written
/// to after they were copied. `None` when the running version has no record of where its data came from. The chain ends
/// where the data began, or at a folder that is gone or has no record; what is older than that and not in the chain is not
/// shown to be in the running version.
pub fn carried_chain(layout: &Layout) -> Option<HashSet<Version>> {
    use crate::migrations::carry_forward::carried_from;
    let db_of = |name: &str| layout.versions_root.join(name).join("data").join("db");
    let mut at = parse_version(&layout.running)?;
    let mut newer = layout.running.clone();
    let mut older = carried_from(&db_of(&newer))?;
    let mut chain = HashSet::new();
    // Each link goes to a strictly older version, so the walk ends.
    while let Some(key) = parse_version(&older).filter(|v| *v < at) {
        if unwritten_since_copied(&db_of(&older), &db_of(&newer)) {
            chain.insert(key);
        }
        at = key;
        let Some(next) = carried_from(&db_of(&older)) else { break };
        newer = std::mem::replace(&mut older, next);
    }
    Some(chain)
}

/// Whether no data would be lost with the version folder `dir`: it has no databases, they are in the running version, or
/// they are a copy it never ran on (`unused`) of ones that are.
fn data_is_carried(dir: &Path, key: Version, unused: bool, chain: &HashSet<Version>) -> bool {
    let db = dir.join("data").join("db");
    let copied_from_carried = || {
        let Some(from) = crate::migrations::carry_forward::carried_from(&db) else { return false };
        let source = dir.with_file_name(&from).join("data").join("db");
        parse_version(&from).is_some_and(|key| chain.contains(&key)) && unwritten_since_copied(&source, &db)
    };
    matches!(databases_written(&db), Ok(None)) || chain.contains(&key) || (unused && copied_from_carried())
}

/// The running version, and what its data says about where it came from.
#[derive(Debug, Clone)]
struct Origin {
    running: (u64, u64, u64),
    /// The version its data was copied from: after a rollback, not the newest older one.
    came_from: Option<Version>,
    /// Everything its data is shown to have come through ([`carried_chain`]).
    chain: HashSet<Version>,
}

impl Origin {
    fn of(layout: &Layout, running: (u64, u64, u64)) -> Self {
        let db = layout.versions_root.join(&layout.running).join("data").join("db");
        let came_from = crate::migrations::carry_forward::carried_from(&db).and_then(|from| parse_version(&from));
        Self { running, came_from, chain: carried_chain(layout).unwrap_or_default() }
    }
}

/// Whether the version folder `dir` holds work from an undone update, or cannot be read to show that it does not.
fn may_hold_undone_work(dir: &Path) -> bool {
    crate::migrations::carry_forward::holds_undone_work(&dir.join("data")).unwrap_or(true)
}

fn judge(plan: &mut Plan, kind: Kind, mut entries: Vec<Entry>, origin: &Origin, policy: &Policy, now: SystemTime, in_use: &InUse) {
    entries.sort_by(|a, b| b.key.cmp(&a.key));
    let mut older = 0;
    for e in entries {
        let keep = if e.key == origin.running {
            Some(Keep::Running)
        } else if e.key > origin.running {
            Some(Keep::NotOlder)
        } else {
            // A copy left by an update that failed is not a way back: it is kept while one is still being looked
            // for, and does not count as it.
            let unused = kind == Kind::VersionData
                && crate::migrations::carry_forward::never_ran(&e.dir.join("data").join("db"), e.key);
            let wanted = older < policy.keep_previous || origin.came_from == Some(e.key);
            if !unused {
                older += 1;
            }
            if wanted {
                Some(Keep::Rollback)
            } else if kind == Kind::VersionData && may_hold_undone_work(&e.dir) {
                Some(Keep::HoldsUndoneWork)
            } else if kind == Kind::VersionData && !data_is_carried(&e.dir, e.key, unused, &origin.chain) {
                Some(Keep::NotCarried)
            } else {
                in_use_reason(&e.dir, policy, now, in_use)
            }
        };
        match keep {
            Some(k) => plan.kept.push((e.dir, k)),
            None => plan.removable.push(Candidate { bytes: dir_size(&e.dir), dir: e.dir, version: e.version, kind }),
        }
    }
}

/// Decides what could go. Reads only.
pub fn plan(layout: &Layout, policy: &Policy, now: SystemTime, in_use: &InUse) -> Plan {
    let mut plan = Plan::default();
    let Some(running) = parse_version(&layout.running) else {
        // A running version that is not a plain release (a local build): no basis to judge by.
        return plan;
    };
    let origin = Origin::of(layout, running);
    let mut leftovers = Vec::new();
    let entries = scan_dir(&layout.versions_root, Kind::VersionData, layout, &mut plan.kept, &mut leftovers);
    judge(&mut plan, Kind::VersionData, entries, &origin, policy, now, in_use);
    let mut portables = Vec::new();
    for parent in &layout.portable_parents {
        portables.extend(scan_dir(parent, Kind::Portable, layout, &mut plan.kept, &mut leftovers));
    }
    judge(&mut plan, Kind::Portable, portables, &origin, policy, now, in_use);
    for (dir, kind) in leftovers {
        let undone = (kind == Kind::VersionData && may_hold_undone_work(&dir)).then_some(Keep::HoldsUndoneWork);
        match undone.or_else(|| in_use_reason(&dir, policy, now, in_use)) {
            Some(k) => plan.kept.push((dir, k)),
            None => plan.removable.push(Candidate { bytes: dir_size(&dir), version: String::new(), dir, kind }),
        }
    }
    keep_what_has_not_arrived(&mut plan, layout);
    plan
}

/// A version folder that holds something the running version could not copy yet is not cleared away, and while the
/// record of that cannot be read, none is.
fn keep_what_has_not_arrived(plan: &mut Plan, layout: &Layout) {
    let missed = crate::migrations::carry_missed::missed_from(&layout.versions_root.join(&layout.running).join("data"));
    let holds = |c: &Candidate| {
        c.kind == Kind::VersionData && missed.as_ref().is_none_or(|names| c.dir.file_name().is_some_and(|n| names.iter().any(|m| n == m.as_str())))
    };
    let (kept, removable): (Vec<_>, Vec<_>) = std::mem::take(&mut plan.removable).into_iter().partition(holds);
    plan.removable = removable;
    plan.kept.extend(kept.into_iter().map(|c| (c.dir, Keep::NotCarried)));
}

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub removed: Vec<(PathBuf, u64)>,
    /// Candidates left alone at removal time, and why.
    pub skipped: Vec<(PathBuf, String)>,
}

/// Removes what [`plan`] found, asking again for each folder at the last moment: a process may
/// have started in it since.
pub fn remove(plan: &Plan, layout: &Layout, policy: &Policy, now: SystemTime, in_use: &dyn Fn() -> InUse) -> Report {
    let mut report = Report::default();
    let current_data = layout.versions_root.join(&layout.running).join("data");
    for c in &plan.removable {
        // A portable's leftover counts as a portable: the user's, so only when turned on.
        if c.kind == Kind::Portable && !policy.portables {
            report.skipped.push((c.dir.clone(), "portable cleanup is off (oldversions:portables)".into()));
            continue;
        }
        if std::fs::symlink_metadata(&c.dir).map_or(true, |m| m.file_type().is_symlink() || !m.is_dir()) {
            report.skipped.push((c.dir.clone(), "no longer a plain folder".into()));
            continue;
        }
        if let Some(why) = in_use_reason(&c.dir, policy, now, &in_use()) {
            report.skipped.push((c.dir.clone(), format!("{why:?}: in use now")));
            continue;
        }
        // Images and files an old conversation shows live in that version's attachments store;
        // carry them into the running version before the folder goes, so no old image vanishes.
        if c.kind == Kind::VersionData {
            if let Err(e) = carry_attachments(&c.dir, &current_data, &Carry::ALL) {
                report.skipped.push((c.dir.clone(), format!("could not carry its attachments forward: {e}")));
                continue;
            }
        }
        let target = if c.dir.file_name().is_some_and(|n| n.to_string_lossy().contains(".removing-")) {
            c.dir.clone()
        } else {
            let name = c.dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let renamed = c.dir.with_file_name(format!("{name}.removing-{}", std::process::id()));
            // Windows refuses this while any file inside is open: one more look at "in use".
            if let Err(e) = std::fs::rename(&c.dir, &renamed) {
                report.skipped.push((c.dir.clone(), format!("could not be renamed, so something has it open: {e}")));
                continue;
            }
            renamed
        };
        match std::fs::remove_dir_all(&target) {
            Ok(()) => report.removed.push((c.dir.clone(), c.bytes)),
            Err(e) => report.skipped.push((target, format!("removal started, finishing on the next pass: {e}"))),
        }
    }
    report
}

/// Copy an old version's `data/attachments` into the running version's, keeping what is already
/// there. A file, directory or link that cannot be read stops the copy: the caller then keeps the
/// old folder rather than lose something an old conversation shows. Returns the bytes copied.
fn carry_attachments(from_version: &Path, current_data: &Path, how: &Carry) -> Result<u64, String> {
    fn copy(src: &Path, dst: &Path, how: &Carry, top: bool) -> Result<u64, String> {
        std::fs::create_dir_all(dst).map_err(|e| format!("create {}: {e}", dst.display()))?;
        let mut bytes = 0;
        let mut entries = std::fs::read_dir(src)
            .and_then(Iterator::collect::<std::io::Result<Vec<_>>>)
            .map_err(|e| format!("read {}: {e}", src.display()))?;
        // The marks of files not opened yet go first, so that no original is in the running store without its mark,
        // also when the copy stops part way.
        if top {
            entries.sort_by_key(|e| e.file_name() != "unread");
        }
        for entry in entries {
            let file_type = entry.file_type().map_err(|e| format!("type of {}: {e}", entry.path().display()))?;
            if file_type.is_symlink() {
                // Its target may be outside the version folder; keep the whole folder rather than
                // drop an attachment an old conversation shows.
                return Err(format!("{} is a symlink, so it is not carried", entry.path().display()));
            }
            let to = dst.join(entry.file_name());
            if file_type.is_dir() {
                if top && how.only.is_some_and(|only| !only.iter().any(|d| entry.file_name() == *d)) {
                    continue;
                }
                bytes += copy(&entry.path(), &to, how, false)?;
                continue;
            }
            // A file already in the running version's store is the newer one (derived metadata and
            // session files are mutable): leave it untouched.
            if to.exists() || (how.by_id && has_original_of(dst, &entry.file_name().to_string_lossy())) {
                continue;
            }
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            // Copy under a temporary name and publish on success: a copy cut short never leaves a
            // partial file that the next pass would take for the finished one.
            let tmp = dst.join(format!(".{}.copying-{}", entry.file_name().to_string_lossy(), std::process::id()));
            if let Err(e) = std::fs::copy(entry.path(), &tmp) {
                let _ = std::fs::remove_file(&tmp);
                return Err(format!("copy to {}: {e}", to.display()));
            }
            // It keeps its date: an upgrade is not a use of it, and what may be cleaned up goes by when a file was used.
            let _ = entry.metadata().and_then(|m| m.modified()).and_then(|t| std::fs::File::options().write(true).open(&tmp)?.set_modified(t));
            match publish(&tmp, &to) {
                Ok(true) => bytes += size,
                // The running store wrote the same file after the check above: its newer copy
                // keeps the name and this one is dropped (#8930).
                Ok(false) => {}
                Err(e) => return Err(format!("publish to {}: {e}", to.display())),
            }
        }
        Ok(bytes)
    }
    let src = from_version.join("data").join("attachments");
    if !src.is_dir() {
        return Ok(0);
    }
    copy(&src, &current_data.join("attachments"), how, true)
}

/// What a carry takes of an older version's attachment folder.
struct Carry {
    /// Only these top-level folders (`None`: everything).
    only: Option<&'static [&'static str]>,
    /// A file whose id (the name up to its first dot) already has a file in the destination folder, under any extension,
    /// is the same attachment: the store reads whichever one it finds first.
    by_id: bool,
}

impl Carry {
    /// An old folder's removal carries everything it has.
    const ALL: Carry = Carry { only: None, by_id: false };
    /// Adoption takes what a conversation opens: the originals, what is derived from them, and the marks of files stored
    /// but not opened yet (`unread/`). Not `incoming/` (copies still being written, or cut short), nor `named/` and
    /// `sessions/`, which the running store keeps by its own rules.
    const HISTORY: Carry = Carry { only: Some(&["unread", "blobs", "derived"]), by_id: true };
}

/// Whether `dir` holds a file for the same id as `name` (`<id>.<ext>`, or `<id>.<fp>.<kind>` in `derived/`), if `name` is one.
fn has_original_of(dir: &Path, name: &str) -> bool {
    if dir.parent().and_then(Path::file_name).is_none_or(|p| p.to_string_lossy() != "blobs") {
        return false;
    }
    let Some((id, _)) = name.split_once('.') else { return false };
    let prefix = format!("{id}.");
    std::fs::read_dir(dir).is_ok_and(|entries| entries.flatten().any(|e| e.file_name().to_string_lossy().starts_with(&prefix)))
}

/// The versions whose attachments the running version has adopted: one name a line.
const ADOPTED_FILE: &str = "attachments-adopted";

/// What an adoption pass did.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Adopted {
    /// The older version folders adopted by this pass (each is adopted once).
    pub folders: usize,
    /// Bytes put in the running version's store.
    pub bytes: u64,
    /// `(version, why)` for each folder whose copy stopped: what it copied before stays, the folder is untouched.
    pub failed: Vec<(String, String)>,
}

/// Brings every older version's attachments into the running version's store, keeping what is already there.
///
/// An upgrade carries the databases forward and not the attachment folder, so each version starts with the files
/// attached while it ran, and the history of an agent names files an older version holds. Nothing is removed: the
/// older folders stay exactly as they were (their own removal carries what is left, as it always did), and a pass
/// that finds everything already there copies nothing. The newest older version goes first, so where a file differs
/// by version (derived metadata) the newer one is kept.
pub fn adopt_attachments(layout: &Layout) -> Adopted {
    adopt_attachments_in(layout, &Carry::HISTORY)
}

fn adopt_attachments_in(layout: &Layout, how: &Carry) -> Adopted {
    let mut out = Adopted::default();
    let Some(running) = parse_version(&layout.running) else { return out };
    let current_data = layout.versions_root.join(&layout.running).join("data");
    let Ok(entries) = std::fs::read_dir(&layout.versions_root) else { return out };
    let mut older: Vec<((u64, u64, u64), PathBuf, String)> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let key = parse_version(&name)?;
            (key < running).then(|| (key, e.path(), name))
        })
        .collect();
    older.sort_by(|a, b| b.0.cmp(&a.0));
    // A version is adopted once: what the running store deletes afterwards (its retention sweep, a cleared marker) must not
    // come back from a folder that is never emptied.
    let marker = current_data.join(ADOPTED_FILE);
    let done: std::collections::HashSet<String> = std::fs::read_to_string(&marker).unwrap_or_default().lines().map(|l| l.trim().to_string()).collect();
    for (_, dir, name) in older {
        if done.contains(&name) || !dir.join("data").join("attachments").is_dir() {
            continue;
        }
        match carry_attachments(&dir, &current_data, how) {
            Ok(bytes) => {
                out.folders += 1;
                out.bytes += bytes;
                use std::io::Write;
                let recorded = std::fs::OpenOptions::new().create(true).append(true).open(&marker).and_then(|mut f| writeln!(f, "{name}"));
                if let Err(e) = recorded {
                    out.failed.push((name, format!("recording it: {e}")));
                }
            }
            Err(why) => out.failed.push((name, why)),
        }
    }
    out
}

/// Give a finished copy its real name only if nothing has that name, and drop the temporary copy.
/// Returns whether this copy took the name, or the error that kept the old folder.
///
/// The running attachment store writes under the same folder while cleanup runs (a session's
/// inline bytes, regenerated metadata), so a file can appear between the caller's `exists` check
/// and here. A hard link fails atomically on an existing name, where the rename this replaces
/// would have put the old version's copy over the newer one (#8930, #8937).
///
/// A filesystem without hard links (FAT, some network shares) is an error, not a reason to write
/// the real name in place: a crash mid-copy would leave a partial file that the next pass takes
/// for the finished one, and then removes the old folder holding the complete original. The
/// caller keeps that folder instead.
fn publish(tmp: &Path, to: &Path) -> std::io::Result<bool> {
    match std::fs::hard_link(tmp, to) {
        Ok(()) => {
            let _ = std::fs::remove_file(tmp);
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists || to.exists() => {
            let _ = std::fs::remove_file(tmp);
            Ok(false)
        }
        Err(e) => {
            let _ = std::fs::remove_file(tmp);
            Err(e)
        }
    }
}

/// The outcome of one [`run`].
#[derive(Debug, Serialize)]
pub struct Run {
    pub plan: Plan,
    /// `None` for a dry run.
    pub report: Option<Report>,
    /// The processes could be read. When they could not, nothing is removable.
    pub scan_ok: bool,
}

/// Plans, and unless `dry_run`, removes. `only` limits a removal to folders an earlier dry run
/// listed: what became removable since is left alone, so a removal is what the caller was shown.
pub fn run(
    layout: &Layout,
    policy: &Policy,
    dry_run: bool,
    only: Option<&[String]>,
    now: SystemTime,
    agent_folders: &dyn Fn() -> Option<Vec<PathBuf>>,
) -> Run {
    let scan = || InUse::scan(agent_folders());
    let in_use = scan();
    let scan_ok = in_use.procs.is_some();
    let mut plan = plan(layout, policy, now, &in_use);
    if let Some(only) = only {
        plan.removable.retain(|c| only.iter().any(|d| Path::new(d) == c.dir));
    }
    let report = (!dry_run).then(|| remove(&plan, layout, policy, now, &scan));
    Run { plan, report, scan_ok }
}

#[cfg(test)]
#[path = "old_versions_tests.rs"]
mod tests;

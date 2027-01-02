// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A new version starts with the data of the version before it
//! (`docs/specs/SPEC_UPGRADE_FOR_USERS_AND_AGENTS_2026_10_15.md` §6).
//!
//! Installed and portable builds keep their databases per version
//! (`channels/<ch>/versions/<v>/data/db/`), so without this an upgrade
//! starts with an empty `objects.db`: no windows, no layouts, and no pane's
//! `agent:sessionid` to resume. On the first start of a version, before its
//! pre-migration snapshot and migrations, each database is copied from the
//! newest older version in the same channel; migrations then bring it up to
//! date as they would after an in-place upgrade.
//!
//! Each copy is `VACUUM INTO` a temporary file, renamed into place: a
//! consistent snapshot even if the older version is still running (two
//! portable folders side by side), and never a half-written file. Any failure
//! leaves the new version to start fresh, as it did before. Dev builds keep
//! their data per branch, and local `task package` builds get a channel of
//! their own, so neither has an older version to copy from.
//!
//! This is the only thing that seeds a version's databases. A channel whose
//! install predates per-version data still has its old `channels/<ch>/data/db/`;
//! it is copied only while no version has data yet. The launcher used to copy
//! that folder into every new version before srv started, so srv found an
//! `objects.db` in place and carried nothing forward: each upgrade started from
//! that old data, without the layout the previous version's quit had saved
//! (`docs/incident/RCA_UPGRADE_LOSES_LAYOUT_2026_10_22.md`). Each copy
//! records where it came from ([`CARRIED_FROM_FILE`]), and the first start
//! after an upgrade checks it ([`continuity_problem`]).
//!
//! An update can fail after the copy (a migration that stops it), and the
//! person goes back to the version they had and works on. The copy left behind
//! is never used again: it is marked until the data is prepared
//! ([`UNFINISHED_FILE`]) and then until the version has started on it
//! ([`carry_started`]), a later version takes the data of the version that
//! last started, and the same version tried again, also after a first run undone
//! soon ([`PROVISIONAL_FILE`]), sets its old copy aside and copies afresh. A copy
//! that had run is kept whole ([`UNDONE_DIR`]).

use std::path::{Path, PathBuf};

use crate::backend::storage::db_copy::copy_database;
use super::carry_missed;
use super::carry_record;
use super::carry_started;

/// The databases copied, `objects.db` last: its presence is what marks a
/// version as started, so a copy cut short is tried again on the next start.
const DATABASES: [&str; 3] = ["filestore.db", "sagas.db", "objects.db"];

/// In a version's `data/db/`: the version folder its databases were copied
/// from, or [`PRE_VERSIONING`].
pub(crate) const CARRIED_FROM_FILE: &str = "carried-from";

/// What [`CARRIED_FROM_FILE`] says for a copy of the channel's pre-versioning
/// `data/db/`.
pub(crate) const PRE_VERSIONING: &str = "pre-versioning data";

/// In a version's `data/db/`: there from the start of a copy-forward until the
/// data is prepared (its migrations all applied, [`mark_prepared`]).
pub(crate) const UNFINISHED_FILE: &str = "carry-unfinished";

/// A migration every start of 0.60.42 or newer records, by which a copy that
/// an older release left behind (without [`UNFINISHED_FILE`]) is told apart.
const RECORDED_BY_EVERY_START: ((u64, u64, u64), &str) = ((0, 60, 42), "0054_rotate_host_agent_keys");

/// In a version's `data/`: where the one kept copy of an unfinished update goes.
const SET_ASIDE_DIR: &str = "db.unfinished";

/// In a version's `data/`: a later unfinished copy, while it is being deleted.
const REMOVED_DIR: &str = "db.removed";

/// In a version's `data/`: where a copy that had run goes when the person went back to the older version. It holds work
/// of its own, so nothing here removes it; a later one goes beside it (`db.undone.2`, ...).
const UNDONE_DIR: &str = "db.undone";

/// Whether the data folder `data_dir` holds a copy that had run and was undone ([`UNDONE_DIR`], or one of its numbered
/// neighbours): work that was never carried anywhere. An error when that cannot be told.
pub(crate) fn holds_undone_work(data_dir: &Path) -> std::io::Result<bool> {
    let entries = match std::fs::read_dir(data_dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let name = entry?.file_name();
        let Some(rest) = name.to_str().and_then(|name| name.strip_prefix(UNDONE_DIR)) else { continue };
        if rest.is_empty() || rest.strip_prefix('.').is_some_and(|n| n.parse::<u32>().is_ok()) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `major.minor.patch` of a version or version directory name.
pub(crate) fn version_core(v: &str) -> Option<(u64, u64, u64)> {
    let core = v.trim().trim_start_matches('v').split(['+', '-']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// The version that last started in the channel that `versions_dir` is in, as its start recorded it.
fn last_started(versions_dir: &Path) -> Option<(u64, u64, u64)> {
    crate::backend::upgrade_notice::last_started_version(versions_dir.parent()?).and_then(|v| version_core(&v))
}

/// Whether the databases in `db_dir`, of `version`, are a copy that version never ran on: an update that failed after
/// the copy. A release that marks its copies says so. For one an older release left (a copy, so it has
/// [`CARRIED_FROM_FILE`], of 0.60.42 or newer): its `objects.db` lacks a migration every start records, or it has
/// none of what a start writes beside `db/`. In doubt, it ran.
pub(crate) fn never_ran(db_dir: &Path, version: (u64, u64, u64)) -> bool {
    if db_dir.join(UNFINISHED_FILE).exists() || carry_started::never_started(db_dir) {
        return true;
    }
    let (marked_since, migration) = RECORDED_BY_EVERY_START;
    if version < marked_since || !db_dir.join(CARRIED_FROM_FILE).is_file() {
        return false;
    }
    let Ok(applied) = super::runner::read_applied_ids(&db_dir.join("objects.db")) else {
        return false;
    };
    !applied.contains(migration)
        || db_dir.parent().is_some_and(|data| !data.join("srv-events.log").exists() && !data.join("shell").exists())
}

/// The `(version, data/db/)` of each version in `versions_dir` older than `current` with an `objects.db`, newest first.
fn older_db_dirs(versions_dir: &Path, current: (u64, u64, u64)) -> Vec<((u64, u64, u64), PathBuf)> {
    let mut older: Vec<((u64, u64, u64), PathBuf)> = std::fs::read_dir(versions_dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let v = version_core(e.file_name().to_str()?)?;
            let db = e.path().join("data").join("db");
            (v < current && db.join("objects.db").is_file()).then_some((v, db))
        })
        .collect();
    older.sort_by(|a, b| b.0.cmp(&a.0));
    older
}

/// Which of `older` holds the person's newest work: that of the version that last started (after a rollback, or an
/// update that failed, that is not the highest one), else the newest one that ran.
fn used_db_dir(versions_dir: &Path, older: &[((u64, u64, u64), PathBuf)]) -> Option<PathBuf> {
    let last = last_started(versions_dir);
    older
        .iter()
        .find(|(v, _)| Some(*v) == last)
        .or_else(|| older.iter().find(|(v, db)| !never_ran(db, *v)))
        .map(|(_, db)| db.clone())
}

/// The channel's pre-versioning `data/db/` (`channels/<ch>/data/db/`, beside
/// `versions_dir`), while no version in `versions_dir` has run on an `objects.db`:
/// an install from before data was kept per version, on its first versioned
/// start. Never once a version has data: that folder stopped changing when
/// its install moved to per-version data, so it is older than all of it.
fn pre_versioning_db_dir(versions_dir: &Path) -> Option<PathBuf> {
    let a_version_has_data = std::fs::read_dir(versions_dir)
        .map(|d| {
            d.filter_map(|e| e.ok()).any(|e| {
                let db = e.path().join("data").join("db");
                let ran = |v| !never_ran(&db, v);
                db.join("objects.db").is_file() && e.file_name().to_str().and_then(version_core).is_none_or(ran)
            })
        })
        .unwrap_or(false);
    if a_version_has_data {
        return None;
    }
    let db = versions_dir.parent()?.join("data").join("db");
    db.join("objects.db").is_file().then_some(db)
}

/// What [`CARRIED_FROM_FILE`] says for a copy from `source` (a `data/db/`).
pub(super) fn carried_from_name(source: &Path) -> String {
    let owner = source.parent().and_then(Path::parent);
    match owner {
        Some(dir) if dir.parent().and_then(Path::file_name).is_some_and(|n| n == "versions") => {
            dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        }
        _ => PRE_VERSIONING.to_string(),
    }
}

/// In a version's `data/db/` while its copy is not yet confirmed: a Headless's from the copy on, a desktop's from its first
/// start. An update can be undone for some minutes after the new version starts, so until it has served for
/// [`CONFIRM_AFTER`] the older version keeps everything, and if that one has been started again, the next start copies afresh.
pub(super) const PROVISIONAL_FILE: &str = "carry-provisional";

/// How long a new version serves before its copy is confirmed: longer than an update is watched.
pub const CONFIRM_AFTER: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// The data in `data_dir` was just copied for a Headless server, or just opened by a desktop: not confirmed yet ([`confirm_copy`]).
pub(crate) fn make_provisional(data_dir: &Path) {
    let mark = data_dir.join("db").join(PROVISIONAL_FILE);
    if let Err(e) = std::fs::write(&mark, b"") {
        tracing::warn!(error = %e, "carry-forward: couldn't write {}", mark.display());
    }
}

/// The version of `data_dir` has served long enough: its data is its own from here, what was copied for it to hold
/// in one place leaves the older version, and the copy an unfinished update left is removed.
pub fn confirm_copy(data_dir: &Path) {
    // Done at its start already, unless that failed.
    carry_started::mark_started(data_dir);
    if std::fs::remove_file(data_dir.join("db").join(PROVISIONAL_FILE)).is_ok() {
        retire_carried_dirs(data_dir);
    }
    remove_unfinished_copy(data_dir);
    crate::backend::move_in::older_copies::forget_settled(data_dir);
}

/// Whether the data in `data_dir` is this version's own: its copy is finished, the version has started on it and it is confirmed.
pub(crate) fn copy_is_confirmed(data_dir: &Path) -> bool {
    let db = data_dir.join("db");
    !db.join(UNFINISHED_FILE).exists() && !db.join(PROVISIONAL_FILE).exists() && !carry_started::never_started(&db)
}

/// Removes [`SET_ASIDE_DIR`] of `data_dir`, the copy an update that was cut short left: it never ran, and this version
/// has since served on a whole one. [`UNDONE_DIR`] holds a person's work and is never touched. Only a real folder of
/// that name is removed: a link is left alone, with what it points at. Best-effort.
fn remove_unfinished_copy(data_dir: &Path) {
    let db = data_dir.join("db");
    if db.join(UNFINISHED_FILE).exists() || !db.join("objects.db").is_file() {
        return;
    }
    for aside in [data_dir.join(SET_ASIDE_DIR), data_dir.join(REMOVED_DIR)] {
        if !std::fs::symlink_metadata(&aside).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let bytes = crate::backend::old_versions::dir_size(&aside);
        match std::fs::remove_dir_all(&aside) {
            Ok(()) => tracing::info!(bytes, "carry-forward: removed the copy an unfinished update left"),
            Err(e) => tracing::warn!(bytes, error = %e, "carry-forward: couldn't remove {}", aside.display()),
        }
    }
}

/// Whether an older version has started in this channel since `copied` was written: the person went back to it. Its
/// start tells, not the age of its files, which something that reads every version's data could change.
fn started_again_since(versions_dir: &Path, current: (u64, u64, u64), copied: &Path) -> bool {
    let Some((version, at_ms)) = versions_dir.parent().and_then(crate::backend::upgrade_notice::last_start) else {
        return false;
    };
    let copied_ms = std::fs::metadata(copied)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64);
    version_core(&version).is_some_and(|v| v < current) && copied_ms.is_some_and(|copied| at_ms > copied)
}

/// Where the databases in `db_dir` were copied from, if a copy-forward seeded them.
pub(crate) fn carried_from(db_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(db_dir.join(CARRIED_FROM_FILE)).ok()?;
    Some(text.trim().to_string()).filter(|s| !s.is_empty())
}

/// The check on the first start after an upgrade from version `from`: when
/// `from`'s data is in this channel (`versions/<from>/data/db/objects.db`
/// beside this version's), this version's databases (`db_dir`) must have been
/// copied from it, or the windows, tabs and panes `from` saved at its quit
/// are not here. `None` when they were, or when `from` has no data to compare.
pub(crate) fn continuity_problem(db_dir: &Path, from: &str) -> Option<String> {
    let versions_dir = db_dir.parent()?.parent()?.parent()?;
    if versions_dir.file_name()? != "versions" {
        return None;
    }
    let from_db = versions_dir.join(from).join("data").join("db");
    if !from_db.join("objects.db").is_file() {
        return None;
    }
    // Either way the layout `from` quit with isn't here. Which cause it is
    // can't be told from here: this version may have run before (a rollback,
    // then this upgrade again), or something else put its databases in place.
    match carried_from(db_dir) {
        Some(source) if source == from => None,
        Some(source) => Some(format!(
            "this version's data was copied from {source}, not from {from}, the version this upgrade was from \
             (it has run before, or was copied from another version)"
        )),
        None => Some(format!(
            "this version's data wasn't copied from {from}, the version this upgrade was from: \
             its databases were already in {} (it has run before, or something other than srv's \
             copy-forward put them there)",
            db_dir.display()
        )),
    }
}

/// On the first start of `version` (no `objects.db` in `db_dir` yet, or only one
/// left by an update that did not finish, which is set aside), copy
/// the databases of the newest older version in the same channel (or the
/// channel's pre-versioning ones, [`source_for`]), and record where they came
/// from ([`CARRIED_FROM_FILE`]). Returns
/// the version directory copied from, or `None` when there was nothing to do
/// or the copy failed (logged; the version then starts fresh).
pub fn from_previous_version(db_dir: &Path, version: &str) -> Option<PathBuf> {
    match try_from_previous_version(db_dir, version) {
        Ok(from) => from,
        Err(e) => {
            tracing::warn!("carry-forward: {e}; starting fresh");
            None
        }
    }
}

/// What a failed copy-forward is, in plain words: the cause a person can act on.
fn plain_cause(error: &str) -> &'static str {
    let e = error.to_ascii_lowercase();
    let full = ["no space left", "disk is full", "disk full", "not enough space", "os error 28", "os error 112", "quota"];
    let unreadable = ["not a database", "malformed", "corrupt", "unable to open", "permission denied", "locked", "busy"];
    if full.iter().any(|m| e.contains(m)) {
        "there is not enough free space on the disk"
    } else if unreadable.iter().any(|m| e.contains(m)) {
        "a database of the previous version could not be read"
    } else {
        "the previous version's data could not be copied"
    }
}

/// The message a start that cannot carry the previous version's data forward stops with: the cause in plain words, that the
/// previous version's data was not touched, and that this version did not start empty. `error` is what
/// [`try_from_previous_version`] returned; it goes last, for the log.
pub fn stop_message(error: &str) -> String {
    format!(
        "this version could not start with the previous version's data: {}. The previous version's data is untouched and this version \
         did not start with empty data instead. Fix that and start again ({error})",
        plain_cause(error)
    )
}

/// [`from_previous_version`], telling "nothing to copy" (`Ok(None)`) apart
/// from "there was data to copy and copying it failed" (`Err`), which
/// `migrate --prepare` must not treat as a fresh start: that would relaunch
/// the new version without the user's data (`migrations/prepare.rs`). Copies
/// that failed are removed again, so a retry starts clean.
pub fn try_from_previous_version(db_dir: &Path, version: &str) -> Result<Option<PathBuf>, String> {
    let Some(source) = source_for(db_dir, version) else {
        if let Some(data) = db_dir.parent() {
            carry_missed::retry_missed(data);
        }
        return Ok(None);
    };
    let from = source.parent().and_then(Path::parent).map(Path::to_path_buf).unwrap_or_else(|| source.clone());
    let from_name = carried_from_name(&source);
    // Here with a provisional copy, or one never started on, only when the older version has been started since.
    if db_dir.join(UNFINISHED_FILE).exists() || db_dir.join(PROVISIONAL_FILE).exists() || carry_started::never_started(db_dir) {
        set_aside(db_dir)?;
    }
    std::fs::create_dir_all(db_dir).map_err(|e| format!("can't create {}: {e}", db_dir.display()))?;
    let unfinished = db_dir.join(UNFINISHED_FILE);
    std::fs::write(&unfinished, &from_name).map_err(|e| format!("can't write {}: {e}", unfinished.display()))?;
    // A large filestore.db takes a while to copy: the same line migrations
    // print moves the launcher's ESTART deadline from 30 s to 30 minutes.
    eprintln!("{}", agentmux_common::srv_stderr::migrating_line("copying-previous-version", &from_name));
    crate::boot_timing::step("copy_previous_version", &format!("Copying from {from_name}"), || {
        let mut copied = Vec::new();
        for name in DATABASES {
            let src = source.join(name);
            let dst = db_dir.join(name);
            // Already here: copied by a start that was cut short before objects.db.
            if !src.is_file() || dst.exists() {
                continue;
            }
            if let Err(e) = copy_database(&src, &dst) {
                for dst in copied {
                    let _ = std::fs::remove_file(dst);
                }
                let _ = std::fs::remove_file(db_dir.join(UNFINISHED_FILE));
                return Err(format!("copying {name} from {}: {e}", from.display()));
            }
            copied.push(dst);
        }
        Ok(())
    })?;
    let mut failed = carry_data_root_files(&source, db_dir);
    failed.extend(carry_data_root_dirs(&source, db_dir));
    carry_missed::record_missed(&source, db_dir, failed)?;
    // Best-effort: without it the first start after this upgrade reports that
    // the data didn't come from the previous version (`continuity_problem`),
    // which is wrong but harmless; failing the copy over it would not be.
    if let Err(e) = std::fs::write(db_dir.join(CARRIED_FROM_FILE), &from_name) {
        tracing::warn!(error = %e, "carry-forward: couldn't record where the data came from");
    }
    CARRIED_FORWARD.store(true, std::sync::atomic::Ordering::Relaxed);
    tracing::info!(from = %from.display(), "carry-forward: started from the previous version's data");
    Ok(Some(from))
}

/// Files in a version's data root (beside `db/`) that the next version continues with, not databases:
/// - `lan-seen-agents.json`: the agents other machines on the LAN were last seen with, which tells "that machine is down" from "no
///   such name" (`backend/lan/seen_agents.rs`); without it the first answers after an upgrade are wrong until every machine is seen again.
/// - `sessions.bin`: the browser sign-ins of a Headless server (`server/local_session_file.rs`); without it every browser is signed out
///   by each upgrade. Owner-only as it was (the reader refuses a file others can open).
/// - `tower-peers.json`: the computers paired with this one (`backend/tower/peers.rs`); their rows are in `objects.db`, so without the file
///   they would show as paired and be refused.
/// - `widget-approvals.json`, `widget-publishers.json`: the widgets the person approved and the publisher names pinned to their keys
///   (`backend/widget/packages.rs`); without them each widget asks again and the next signer of a name is pinned afresh.
/// - `pack-kept.json`, `pack-unsettled.json`: whose data a removed pack left saved, and what still follows an install
///   (`backend/pack/store`); without them another maker's widget at the same id would be given that data, and a deletion that was
///   cut short would be forgotten. A pack waiting for the person's answer (`packs-waiting/`) stays behind: it is only a question,
///   and can be put again.
/// - `job-template-approvals.json`, `job-template-publishers.json`, `job-template-catalogs.json`, `job-reporters.json`: the same for job
///   templates, their catalogs and the reporters the person pinned (`backend/job_templates`, `backend/jobs/reporters.rs`).
/// - `dev-servers.json`: the dev servers kept up for container agents, which the module's own text says an upgrade keeps
///   (`backend/dev_keepalive.rs`).
/// - `turn_gate_marks.json`: which agents still wait on their person (`backend/turn_gate.rs`); without it an upgrade forgets them.
///   It is read when the server's services start, after this copy.
/// - `last-download-dir.txt`: where the person last saved a download (`cef/src/client/download_place.rs`).
/// The viewer's certificate and key go along too, as a pair ([`carry_viewer_certificate`]).
const DATA_ROOT_FILES: [&str; 14] = [
    "lan-seen-agents.json",
    "sessions.bin",
    "tower-peers.json",
    "widget-approvals.json",
    "widget-publishers.json",
    "pack-kept.json",
    "pack-unsettled.json",
    "job-template-approvals.json",
    "job-template-publishers.json",
    "job-template-catalogs.json",
    "job-reporters.json",
    "dev-servers.json",
    "turn_gate_marks.json",
    "last-download-dir.txt",
];

/// The folder of the viewer's certificate under a data root, and its two files (`backend/viewer/cert.rs`).
const VIEWER_DIR: &str = "viewer";
const VIEWER_FILES: [&str; 2] = ["key.der", "cert.der"];

/// Folders of a data root that hold what was made while a version ran and is not made again: Move in's plan, its undo and
/// its waiting requests (`move-in`, which can hold found secrets), the archives of retired agents (`retired-agents`), the
/// Antigravity folder of an agent that uses its own API key, its conversations with it (`agy-keys`), and the masked sign-in
/// pictures the Vault's history points to (`audit/signin-shots`). They are copied, so the older version keeps its own;
/// [`DATA_ROOT_DIRS`] are moved instead. `scripts/data-dir.json` says what becomes of every name kept under a data root.
pub(super) const DATA_ROOT_COPIED_DIRS: [&str; 4] = ["move-in", "retired-agents", "agy-keys", "audit/signin-shots"];

/// The folders of [`DATA_ROOT_COPIED_DIRS`] whose files are written once and never changed (a retirement's archive is made with
/// `create_new`, a sign-in picture is named by its own hash). Their files are hard-linked, not copied, where the disk can: an
/// archive holds an agent's whole history, and a copy of each on every update would cost the start that time and the disk that room.
pub(super) const WRITE_ONCE_DIRS: [&str; 2] = ["retired-agents", "audit/signin-shots"];

/// The files of [`DATA_ROOT_FILES`] that count as not arrived when they cannot be copied ([`CARRY_MISSED_FILE`]): what a removed
/// pack left saved and what still follows an install are written nowhere else.
const RECORDED_WHEN_MISSED: [&str; 2] = ["pack-kept.json", "pack-unsettled.json"];

/// Copies [`DATA_ROOT_FILES`] from the data root of `source` (a previous version's `data/db/`) into the one of `db_dir`. Best-effort,
/// one at a time: a file that is missing is nothing to carry, one that is already here stays, and one that cannot be copied is logged and
/// left (the version starts without it). Returns what did not arrive and is to be recorded: the folders, and the files of
/// [`RECORDED_WHEN_MISSED`].
fn carry_data_root_files(source: &Path, db_dir: &Path) -> Vec<String> {
    let (Some(from), Some(to)) = (source.parent(), db_dir.parent()) else { return Vec::new() };
    let mut missed = Vec::new();
    for name in DATA_ROOT_FILES {
        let (src, dst) = (from.join(name), to.join(name));
        if !src.is_file() || dst.exists() {
            continue;
        }
        if let Err(e) = copy_private(&src, &dst) {
            tracing::warn!(file = name, error = %e, "carry-forward: couldn't carry the file forward; this version starts without it");
            if RECORDED_WHEN_MISSED.contains(&name) {
                missed.push(name.to_string());
            }
        }
    }
    carry_viewer_certificate(from, to);
    missed.extend(carry_data_root_copies(from, to));
    missed
}

/// Copies [`DATA_ROOT_COPIED_DIRS`] from one data root into another, entry by entry ([`carry_missed::take_folder`]). Returns
/// what did not arrive.
fn carry_data_root_copies(from: &Path, to: &Path) -> Vec<String> {
    let mut missed = Vec::new();
    for name in DATA_ROOT_COPIED_DIRS {
        carry_missed::take_folder(from, to, name, false, &mut missed);
    }
    missed
}

/// The viewer's certificate and its key, together or not at all, and only when this version has neither yet: a device paired with the
/// viewer pinned the certificate's fingerprint, so a new certificate refuses every paired device while its row still shows as paired.
/// A pair whose one half is missing here, or that this version already has any half of, is left as it is (this version makes its own).
/// Owner-only, key first: a copy cut short leaves nothing the viewer would read as a certificate.
fn carry_viewer_certificate(from: &Path, to: &Path) {
    let (src_dir, dst_dir) = (from.join(VIEWER_DIR), to.join(VIEWER_DIR));
    let both_here = VIEWER_FILES.iter().all(|name| src_dir.join(name).is_file());
    let any_there = VIEWER_FILES.iter().any(|name| dst_dir.join(name).exists());
    if !both_here || any_there {
        return;
    }
    let mut copied: Vec<PathBuf> = Vec::new();
    let result = std::fs::create_dir_all(&dst_dir).map_err(|e| e.to_string()).and_then(|()| {
        for name in VIEWER_FILES {
            let dst = dst_dir.join(name);
            copy_private(&src_dir.join(name), &dst)?;
            copied.push(dst);
        }
        Ok(())
    });
    if let Err(e) = result {
        for dst in copied {
            let _ = std::fs::remove_file(dst);
        }
        tracing::warn!(error = %e, "carry-forward: couldn't carry the viewer certificate forward; this version makes its own (paired devices pair again)");
    }
}

/// Folders in a version's data root whose files the next version continues with: what a stopped move of an agent to another
/// computer keeps, its journal and its archive. A move that stopped waits for `resume` or `bring_back`, which an upgrade must not
/// turn into "no record of the move" while the archive stays behind in a folder nobody reads.
pub(super) const DATA_ROOT_DIRS: [&str; 2] = ["move-journals", "move-archives"];

/// Copies the files of [`DATA_ROOT_DIRS`] from the data root of `source` into the one of `db_dir`, owner-only. The older
/// version's files stay where they are until the copy is confirmed ([`retire_carried_dirs`]), so an update that
/// fails or is undone at any moment loses nothing. A file the new version already has stays, unless the older version has
/// changed it since it was copied; returns what did not arrive.
fn carry_data_root_dirs(source: &Path, db_dir: &Path) -> Vec<String> {
    let mut missed = Vec::new();
    let (Some(from), Some(to)) = (source.parent(), db_dir.parent()) else { return missed };
    for name in DATA_ROOT_DIRS {
        carry_missed::take_folder(from, to, name, true, &mut missed);
    }
    carry_record::write(from, to, db_dir);
    missed
}

/// In a version's `data/`: what an update could not copy into it, and where each still is. While it stands the version
/// that holds it is not cleared away, every start tries the copy again, and the next update takes the record along.
pub(super) const CARRY_MISSED_FILE: &str = "carry-missed.json";

/// Once the copy of `data_dir` is confirmed: takes the files of [`DATA_ROOT_DIRS`] out of the version they were copied
/// from, so an archive that holds an agent's memory and conversation is kept in one place and removed with the move. A file
/// goes when this version holds it with the same bytes, or when it was carried ([`carry_record`]) and is still as it was
/// then, whether or not this version still has its copy.
pub(super) fn retire_carried_dirs(data_dir: &Path) {
    let Some(from) = carried_from(&data_dir.join("db")).filter(|from| from != PRE_VERSIONING) else { return };
    let Some(versions) = data_dir.parent().and_then(Path::parent) else { return };
    carry_record::retire(&versions.join(from).join("data"), data_dir);
}

/// A folder only this user can open, made if it is not there.
pub(super) fn make_dir_private(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    #[cfg(windows)]
    agentmux_common::owner_only::restrict_to_user(dir)?;
    Ok(())
}

/// `src` as `dst` through a temporary file in the same folder, so a reader never sees half of it; owner-only, as every file here is
/// (mode 0600 from the start, the user's own access list on Windows).
pub(super) fn copy_private(src: &Path, dst: &Path) -> Result<(), String> {
    let tmp = dst.with_extension("carrying");
    let mut from = std::fs::File::open(src).map_err(|e| e.to_string())?;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let done = opts
        .open(&tmp)
        .and_then(|mut f| {
            std::io::copy(&mut from, &mut f)?;
            f.sync_all()
        })
        .map_err(|e| e.to_string());
    #[cfg(windows)]
    let done = done.and_then(|()| agentmux_common::owner_only::restrict_to_user(&tmp));
    let done = done.and_then(|()| std::fs::rename(&tmp, dst).map_err(|e| e.to_string()));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// The `data/db` to copy from on the first start of `version`: that of the older
/// version the person used ([`used_db_dir`]), else the channel's pre-versioning
/// one while no version has run ([`pre_versioning_db_dir`]), else the newest
/// older one rather than starting empty. `None` once `db_dir` has an
/// `objects.db` of its own, outside a `versions/<v>/data/db` layout, or with
/// nothing to copy. An `objects.db` left by an update that did not finish
/// (marked, and `version` never recorded as started) is not this version's own,
/// nor is one it never started on once the older version has been started again or has worked on.
pub(crate) fn source_for(db_dir: &Path, version: &str) -> Option<PathBuf> {
    let current = version_core(version)?;
    // db_dir is channels/<ch>/versions/<v>/data/db.
    let version_dir = db_dir.parent()?.parent()?;
    let versions_dir = version_dir.parent()?;
    if versions_dir.file_name()? != "versions" {
        return None;
    }
    let used = |older: &[_]| used_db_dir(versions_dir, older).or_else(|| pre_versioning_db_dir(versions_dir));
    let ran_on = || used(&older_db_dirs(versions_dir, current)).is_some_and(|db| carry_started::written_since(&db, db_dir));
    let unfinished = || db_dir.join(UNFINISHED_FILE).exists() && last_started(versions_dir) != Some(current);
    let gone_back = || {
        let since = |copied: &str| started_again_since(versions_dir, current, &db_dir.join(copied));
        (db_dir.join(PROVISIONAL_FILE).exists() && since(CARRIED_FROM_FILE))
            || (carry_started::never_started(db_dir) && (since(carry_started::NOT_STARTED_FILE) || ran_on()))
    };
    if db_dir.join("objects.db").exists() && !unfinished() && !gone_back() {
        return None;
    }
    let older = older_db_dirs(versions_dir, current);
    used(&older).or_else(|| {
        let (_, newest) = older.first()?;
        tracing::warn!(from = %newest.display(), "carry-forward: no older version is known to have run; taking the newest");
        Some(newest.clone())
    })
}

/// The data in `data_dir` is prepared (every migration applied): its copy-forward is finished, and waits for the version's
/// first start ([`carry_started`]). A Headless server's provisional copy is watched by its own mark.
pub(crate) fn mark_prepared(data_dir: &Path) {
    let db = data_dir.join("db");
    let mark = db.join(UNFINISHED_FILE);
    let done = if db.join(PROVISIONAL_FILE).exists() { std::fs::remove_file(&mark) } else { carry_started::mark_waiting(&db) };
    match done {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            tracing::warn!(error = %e, "carry-forward: couldn't remove {}", mark.display())
        }
        _ => {}
    }
}

/// Moves a copy that is to be made again (`db_dir` and what was carried beside it) out of the way, within the same data
/// folder. A copy that had run goes to [`UNDONE_DIR`], every time. One that never ran goes to [`SET_ASIDE_DIR`], where
/// one is kept per version: a later one was made from data that is still there, so it is removed instead, and retries
/// don't fill the disk.
fn set_aside(db_dir: &Path) -> Result<(), String> {
    let data = db_dir.parent().ok_or_else(|| format!("{} has no parent folder", db_dir.display()))?;
    // Provisional and prepared. A copy whose preparation failed has both marks, and never ran.
    let had_run = db_dir.join(PROVISIONAL_FILE).exists() && !db_dir.join(UNFINISHED_FILE).exists();
    let aside = if had_run { free_name(data, UNDONE_DIR) } else { data.join(SET_ASIDE_DIR) };
    if !had_run && aside.exists() {
        // Away first: deleted in place, one held file could leave its objects.db there without the mark.
        let removed = data.join(REMOVED_DIR);
        let _ = std::fs::remove_dir_all(&removed);
        std::fs::rename(db_dir, &removed).map_err(|e| format!("can't remove {}: {e}", db_dir.display()))?;
        if let Err(e) = std::fs::remove_dir_all(&removed) {
            tracing::warn!(error = %e, "carry-forward: couldn't remove {}", removed.display());
        }
        for name in DATA_ROOT_FILES.into_iter().chain([CARRY_MISSED_FILE]) {
            let _ = std::fs::remove_file(data.join(name));
        }
        for name in VIEWER_FILES {
            let _ = std::fs::remove_file(data.join(VIEWER_DIR).join(name));
        }
        for name in DATA_ROOT_DIRS.into_iter().chain(DATA_ROOT_COPIED_DIRS) {
            let _ = std::fs::remove_dir_all(data.join(name));
        }
        return Ok(());
    }
    std::fs::rename(db_dir, &aside).map_err(|e| format!("can't set {} aside: {e}", db_dir.display()))?;
    // Everything carried beside it goes along, so that all of it is copied again from what the older version holds now.
    for name in DATA_ROOT_FILES.into_iter().chain([VIEWER_DIR]).chain(DATA_ROOT_DIRS).chain(DATA_ROOT_COPIED_DIRS).chain([CARRY_MISSED_FILE]) {
        let (from, to) = (data.join(name), aside.join(name));
        if !from.exists() {
            continue;
        }
        if let Some(parent) = to.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(e) = std::fs::rename(&from, &to) {
            tracing::warn!(name, error = %e, "carry-forward: couldn't set it aside");
        }
    }
    tracing::warn!(to = %aside.display(), "carry-forward: set aside the earlier copy");
    Ok(())
}

/// The copies set aside in the data folder `data_dir` ([`SET_ASIDE_DIR`], [`UNDONE_DIR`] and its numbered neighbours):
/// each holds what was carried beside its databases.
pub(crate) fn set_aside_copies(data_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(data_dir) else { return Vec::new() };
    let numbered = |rest: &str| rest.is_empty() || rest.strip_prefix('.').is_some_and(|n| n.parse::<u32>().is_ok());
    let is_one = |name: &str| name == SET_ASIDE_DIR || name.strip_prefix(UNDONE_DIR).is_some_and(numbered);
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && e.file_name().to_str().is_some_and(is_one))
        .map(|e| e.path())
        .collect()
}

/// `data/<name>`, or `data/<name>.2`, `.3`, ... when taken.
fn free_name(data: &Path, name: &str) -> PathBuf {
    let mut path = data.join(name);
    let mut n = 1;
    while path.exists() {
        n += 1;
        path = data.join(format!("{name}.{n}"));
    }
    path
}

static CARRIED_FORWARD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether this process copied a previous version's data forward. The
/// previous version's folder then still holds that data untouched, so the
/// pre-migration snapshot and the backup of `objects.db` would only copy the
/// same data again (`bootstrap/stores.rs`, `migrations/backup.rs`).
pub(crate) fn carried_forward_this_run() -> bool {
    CARRIED_FORWARD.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::migrations::carry_missed::same_bytes;
    use rusqlite::Connection;

    fn db_dir(root: &Path, v: &str) -> PathBuf {
        root.join("channels/stable/versions").join(v).join("data/db")
    }

    /// An `objects.db` in WAL mode holding `marker`, left open so its last
    /// write is still only in the WAL.
    fn seed(root: &Path, v: &str, marker: &str) -> Connection {
        seed_dir(&db_dir(root, v), marker)
    }

    /// [`seed`] at any `data/db/`.
    fn seed_dir(dir: &Path, marker: &str) -> Connection {
        std::fs::create_dir_all(dir).unwrap();
        let conn = Connection::open(dir.join("objects.db")).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        conn.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
        conn.execute_batch("CREATE TABLE t (v TEXT)").unwrap();
        conn.execute("INSERT INTO t VALUES (?1)", [marker]).unwrap();
        conn
    }

    fn marker(dir: &Path) -> String {
        Connection::open(dir.join("objects.db")).unwrap().query_row("SELECT v FROM t", [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn a_new_version_starts_from_the_newest_older_one_even_while_it_runs() {
        let root = tempfile::tempdir().unwrap();
        let _old = seed(root.path(), "0.59.9", "old");
        let _prev = seed(root.path(), "0.59.26", "previous");
        let _newer = seed(root.path(), "0.60.0", "newer");
        let new = db_dir(root.path(), "0.59.27");
        let from = from_previous_version(&new, "0.59.27").unwrap();
        assert!(from.ends_with("versions/0.59.26"));
        assert_eq!(marker(&new), "previous");
        assert!(!new.join("objects.db.copying").exists());
    }

    #[test]
    fn the_lan_memory_and_the_browser_sign_ins_come_along_and_a_file_already_there_stays() {
        let root = tempfile::tempdir().unwrap();
        let _prev = seed(root.path(), "0.59.26", "previous");
        let old_data = db_dir(root.path(), "0.59.26").parent().unwrap().to_path_buf();
        std::fs::write(old_data.join("lan-seen-agents.json"), b"{\"seen\":1}").unwrap();
        std::fs::write(old_data.join("sessions.bin"), b"AMXSESS1-bytes").unwrap();
        let new = db_dir(root.path(), "0.59.27");
        let new_data = new.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&new_data).unwrap();
        std::fs::write(new_data.join("lan-seen-agents.json"), b"mine").unwrap();

        assert!(from_previous_version(&new, "0.59.27").is_some());

        assert_eq!(std::fs::read(new_data.join("sessions.bin")).unwrap(), b"AMXSESS1-bytes");
        assert_eq!(std::fs::read(new_data.join("lan-seen-agents.json")).unwrap(), b"mine", "a file the new version already has is not replaced");
        assert!(!new_data.join("sessions.carrying").exists(), "no half-written leftover");
        assert!(old_data.join("sessions.bin").is_file(), "the previous version's file is untouched");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(new_data.join("sessions.bin")).unwrap().permissions().mode() & 0o077, 0, "owner-only");
        }
    }

    /// What a version's data root holds of the pairings and approvals, each file with bytes of its own.
    fn seed_approvals(data: &Path, tag: &str) {
        for name in DATA_ROOT_FILES.iter().filter(|n| **n != "lan-seen-agents.json" && **n != "sessions.bin") {
            std::fs::write(data.join(name), format!("{name}:{tag}")).unwrap();
        }
        std::fs::create_dir_all(data.join(VIEWER_DIR)).unwrap();
        for name in VIEWER_FILES {
            std::fs::write(data.join(VIEWER_DIR).join(name), format!("{name}:{tag}")).unwrap();
        }
    }

    #[test]
    fn pairings_approvals_pins_and_the_viewer_certificate_come_along() {
        let root = tempfile::tempdir().unwrap();
        let _prev = seed(root.path(), "0.59.26", "previous");
        let old_data = db_dir(root.path(), "0.59.26").parent().unwrap().to_path_buf();
        seed_approvals(&old_data, "old");
        let new = db_dir(root.path(), "0.59.27");
        let new_data = new.parent().unwrap().to_path_buf();

        assert!(from_previous_version(&new, "0.59.27").is_some());

        for name in DATA_ROOT_FILES.iter().filter(|n| **n != "lan-seen-agents.json" && **n != "sessions.bin") {
            assert_eq!(std::fs::read_to_string(new_data.join(name)).unwrap(), format!("{name}:old"), "{name}");
            assert!(old_data.join(name).is_file(), "{name} stays in the previous version");
        }
        for name in VIEWER_FILES {
            let carried = std::fs::read_to_string(new_data.join(VIEWER_DIR).join(name)).unwrap();
            assert_eq!(carried, format!("{name}:old"), "the viewer's {name}");
            assert!(old_data.join(VIEWER_DIR).join(name).is_file());
        }
        assert!(std::fs::read_dir(&new_data).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".carrying")));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for name in VIEWER_FILES {
                let mode = std::fs::metadata(new_data.join(VIEWER_DIR).join(name)).unwrap().permissions().mode();
                assert_eq!(mode & 0o077, 0, "the viewer's {name} is owner-only");
            }
        }
    }

    #[test]
    fn the_viewer_certificate_and_key_are_carried_together_or_not_at_all() {
        let root = tempfile::tempdir().unwrap();
        let _prev = seed(root.path(), "0.59.26", "previous");
        let old_data = db_dir(root.path(), "0.59.26").parent().unwrap().to_path_buf();
        seed_approvals(&old_data, "old");
        let new = db_dir(root.path(), "0.59.27");
        let new_data = new.parent().unwrap().to_path_buf();
        // This version already has a certificate of its own: neither file of the old pair replaces or joins it.
        std::fs::create_dir_all(new_data.join(VIEWER_DIR)).unwrap();
        std::fs::write(new_data.join(VIEWER_DIR).join("cert.der"), b"mine").unwrap();
        assert!(from_previous_version(&new, "0.59.27").is_some());
        assert_eq!(std::fs::read(new_data.join(VIEWER_DIR).join("cert.der")).unwrap(), b"mine");
        assert!(!new_data.join(VIEWER_DIR).join("key.der").exists(), "no key of the old pair beside a certificate of this version's own");

        // The old version has only one half: nothing is carried.
        let root = tempfile::tempdir().unwrap();
        let _prev = seed(root.path(), "0.59.26", "previous");
        let old_data = db_dir(root.path(), "0.59.26").parent().unwrap().to_path_buf();
        std::fs::create_dir_all(old_data.join(VIEWER_DIR)).unwrap();
        std::fs::write(old_data.join(VIEWER_DIR).join("cert.der"), b"cert only").unwrap();
        let new = db_dir(root.path(), "0.59.27");
        assert!(from_previous_version(&new, "0.59.27").is_some());
        assert!(!new.parent().unwrap().join(VIEWER_DIR).join("cert.der").exists());
    }

    #[test]
    fn an_approval_file_this_version_already_has_is_not_replaced() {
        let root = tempfile::tempdir().unwrap();
        let _prev = seed(root.path(), "0.59.26", "previous");
        let old_data = db_dir(root.path(), "0.59.26").parent().unwrap().to_path_buf();
        seed_approvals(&old_data, "old");
        let new = db_dir(root.path(), "0.59.27");
        let new_data = new.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&new_data).unwrap();
        std::fs::write(new_data.join("widget-approvals.json"), b"mine").unwrap();
        assert!(from_previous_version(&new, "0.59.27").is_some());
        assert_eq!(std::fs::read(new_data.join("widget-approvals.json")).unwrap(), b"mine");
        assert_eq!(std::fs::read_to_string(new_data.join("tower-peers.json")).unwrap(), "tower-peers.json:old", "the others still come");
    }

    #[test]
    fn a_stopped_moves_journal_and_archive_come_along_and_leave_the_older_versions_folder() {
        let root = tempfile::tempdir().unwrap();
        let _prev = seed(root.path(), "0.59.26", "previous");
        let old_data = db_dir(root.path(), "0.59.26").parent().unwrap().to_path_buf();
        for (dir, file, body) in [("move-journals", "agent-1.json", "{}"), ("move-archives", "worker-5.abf", "archive"), ("move-archives", "worker-6.abf", "newer")] {
            std::fs::create_dir_all(old_data.join(dir)).unwrap();
            std::fs::write(old_data.join(dir).join(file), body).unwrap();
        }
        let new = db_dir(root.path(), "0.59.27");
        let new_data = new.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(new_data.join("move-archives")).unwrap();
        std::fs::write(new_data.join("move-archives").join("worker-6.abf"), b"mine").unwrap();

        assert!(from_previous_version(&new, "0.59.27").is_some());

        let still_there = |dir: &str, file: &str| old_data.join(dir).join(file).exists();
        let nothing_lost = || still_there("move-journals", "agent-1.json") && still_there("move-archives", "worker-5.abf");
        assert!(nothing_lost(), "an update undone now loses nothing");
        mark_prepared(&new_data);
        assert!(nothing_lost(), "nor one that is prepared and does not come up");
        confirm_copy(&new_data);
        assert_eq!(std::fs::read(new_data.join("move-journals").join("agent-1.json")).unwrap(), b"{}");
        assert_eq!(std::fs::read(new_data.join("move-archives").join("worker-5.abf")).unwrap(), b"archive");
        assert_eq!(std::fs::read(new_data.join("move-archives").join("worker-6.abf")).unwrap(), b"mine", "a file the new version already has is not replaced");
        assert!(!old_data.join("move-journals").join("agent-1.json").exists() && !old_data.join("move-archives").join("worker-5.abf").exists(), "the archive is in one place");
        assert!(old_data.join("move-archives").join("worker-6.abf").exists(), "a file that was not carried stays where it was");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(new_data.join("move-archives")).unwrap().permissions().mode() & 0o077, 0, "owner-only folder");
            assert_eq!(std::fs::metadata(new_data.join("move-archives").join("worker-5.abf")).unwrap().permissions().mode() & 0o077, 0, "owner-only file");
        }
    }

    /// Each folder an upgrade copies, and whether the two versions then share its files. Written out here, so that a
    /// folder that drops out of the lists above fails these tests.
    const EXPECTED_COPIES: [(&str, bool); 4] = [("move-in", false), ("retired-agents", true), ("agy-keys", false), ("audit/signin-shots", true)];

    #[test]
    fn what_a_version_keeps_in_its_data_folders_goes_to_the_next_one() {
        let root = tempfile::tempdir().unwrap();
        let _prev = seed(root.path(), "0.59.26", "previous");
        let old = db_dir(root.path(), "0.59.26").parent().unwrap().to_path_buf();
        for (dir, _) in EXPECTED_COPIES {
            std::fs::create_dir_all(old.join(dir).join("nested")).unwrap();
            std::fs::write(old.join(dir).join("nested").join("kept.json"), dir).unwrap();
        }
        let new = db_dir(root.path(), "0.59.27");

        assert!(from_previous_version(&new, "0.59.27").is_some());

        for (dir, _) in EXPECTED_COPIES {
            let kept = new.parent().unwrap().join(dir).join("nested").join("kept.json");
            assert_eq!(std::fs::read_to_string(&kept).unwrap(), dir, "{dir}");
        }
    }

    #[test]
    fn only_the_write_once_folders_share_their_files_with_the_previous_version() {
        let root = tempfile::tempdir().unwrap();
        let _prev = seed(root.path(), "0.59.26", "previous");
        let old = db_dir(root.path(), "0.59.26").parent().unwrap().to_path_buf();
        for (dir, _) in EXPECTED_COPIES {
            std::fs::create_dir_all(old.join(dir)).unwrap();
            std::fs::write(old.join(dir).join("kept"), "as it was").unwrap();
        }
        let new = db_dir(root.path(), "0.59.27");
        assert!(from_previous_version(&new, "0.59.27").is_some());

        for (dir, shared) in EXPECTED_COPIES {
            // Written in place, which no code does to the write-once folders: it shows which files are one and the same.
            std::fs::write(new.parent().unwrap().join(dir).join("kept"), "written over").unwrap();
            let expected = if shared { "written over" } else { "as it was" };
            assert_eq!(std::fs::read_to_string(old.join(dir).join("kept")).unwrap(), expected, "{dir}");
        }
    }

    /// The older version's database is written to, after the copy was made.
    fn written_later(db: &Path) {
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        std::fs::OpenOptions::new().write(true).open(db.join("objects.db")).unwrap().set_modified(later).unwrap();
    }

    /// `v` starts in the channel, after the copy was made.
    fn started_again(root: &Path, v: &str) {
        record_start_at(root, v, agentmux_common::time::now_ms() + 60_000);
    }

    fn set_marker(dir: &Path, marker: &str) {
        Connection::open(dir.join("objects.db")).unwrap().execute("UPDATE t SET v = ?1", [marker]).unwrap();
    }

    #[test]
    fn until_a_headless_copy_is_confirmed_going_back_copies_it_again_and_keeps_the_one_that_ran() {
        let root = tempfile::tempdir().unwrap();
        drop(seed(root.path(), "0.59.26", "previous"));
        record_start(root.path(), "0.59.26");
        let old_db = db_dir(root.path(), "0.59.26");
        let old_data = old_db.parent().unwrap().to_path_buf();
        seed_approvals(&old_data, "first");
        let journal = old_data.join("move-journals").join("agent-1.json");
        std::fs::create_dir_all(journal.parent().unwrap()).unwrap();
        std::fs::write(&journal, "{}").unwrap();
        let new = db_dir(root.path(), "0.59.27");
        let new_data = new.parent().unwrap().to_path_buf();

        assert!(from_previous_version(&new, "0.59.27").is_some());
        make_provisional(&new_data);
        mark_prepared(&new_data);

        // An ordinary update: something writing the older version's data does not bring the copy about again, before the
        // new version has recorded its start or after.
        written_later(&old_db);
        assert!(source_for(&new, "0.59.27").is_none(), "the older version has not been started");
        record_start(root.path(), "0.59.27");
        assert!(source_for(&new, "0.59.27").is_none(), "a restart of the new version keeps its work");
        assert!(journal.exists(), "undone now, the older version finds its stopped move");

        // Work in the new version.
        set_marker(&new, "new work");
        std::fs::create_dir_all(new_data.join("move-archives")).unwrap();
        std::fs::write(new_data.join("move-archives").join("made-here.abf"), "only here").unwrap();
        std::fs::write(new_data.join("tower-peers.json"), "paired here").unwrap();

        // The update is undone, and the person works in the older version before trying again.
        set_marker(&old_db, "worked in again");
        seed_approvals(&old_data, "second");
        started_again(root.path(), "0.59.26");
        assert_eq!(source_for(&new, "0.59.27"), Some(old_db.clone()), "the next try copies again");
        assert!(from_previous_version(&new, "0.59.27").is_some());
        assert_eq!(marker(&new), "worked in again");
        for name in ["turn_gate_marks.json", "tower-peers.json", "widget-approvals.json"] {
            assert_eq!(std::fs::read_to_string(new_data.join(name)).unwrap(), format!("{name}:second"), "{name}");
        }
        for name in VIEWER_FILES {
            let carried = std::fs::read_to_string(new_data.join(VIEWER_DIR).join(name)).unwrap();
            assert_eq!(carried, format!("{name}:second"), "the viewer's {name}");
        }
        let undone = new_data.join(UNDONE_DIR);
        assert_eq!(marker(&undone), "new work");
        assert_eq!(std::fs::read_to_string(undone.join("tower-peers.json")).unwrap(), "paired here");
        assert_eq!(std::fs::read_to_string(undone.join("move-archives").join("made-here.abf")).unwrap(), "only here");
        make_provisional(&new_data);
        mark_prepared(&new_data);

        // Once more: the first copy that ran stays, the second goes beside it.
        set_marker(&new, "new work again");
        started_again(root.path(), "0.59.26");
        assert!(from_previous_version(&new, "0.59.27").is_some());
        assert_eq!(marker(&undone), "new work");
        assert_eq!(marker(&new_data.join("db.undone.2")), "new work again");
        make_provisional(&new_data);
        mark_prepared(&new_data);
        assert!(new_data.join("move-journals").join("agent-1.json").exists() && journal.exists());

        // Served long enough: from here the data is this version's own.
        confirm_copy(&new_data);
        assert!(!journal.exists(), "the stopped move is kept in one place");
        started_again(root.path(), "0.59.26");
        assert!(source_for(&new, "0.59.27").is_none(), "a later return to the older version replaces nothing");
    }

    /// A version whose first copy was cut short and whose second try was prepared: the first is set aside beside it.
    fn updated_at_the_second_try(root: &Path) -> PathBuf {
        drop(seed(root, "0.59.26", "previous"));
        record_start(root, "0.59.26");
        let new = db_dir(root, "0.59.27");
        assert!(from_previous_version(&new, "0.59.27").is_some());
        // Not marked prepared: the start was stopped here, and the next one copies again.
        assert!(from_previous_version(&new, "0.59.27").is_some());
        let data = new.parent().unwrap().to_path_buf();
        assert!(data.join(SET_ASIDE_DIR).join("objects.db").is_file());
        data
    }

    #[test]
    fn the_copy_an_unfinished_update_left_is_removed_once_the_version_is_confirmed_and_not_before() {
        let root = tempfile::tempdir().unwrap();
        let data = updated_at_the_second_try(root.path());
        std::fs::create_dir_all(data.join(UNDONE_DIR)).unwrap();
        std::fs::write(data.join(UNDONE_DIR).join("work"), "a person's").unwrap();

        // The copy that is here is not prepared yet: the one set aside stays.
        confirm_copy(&data);
        assert!(data.join(SET_ASIDE_DIR).exists());
        mark_prepared(&data);
        assert!(data.join(SET_ASIDE_DIR).exists(), "preparing is not serving");

        confirm_copy(&data);
        assert!(!data.join(SET_ASIDE_DIR).exists());
        assert_eq!(std::fs::read_to_string(data.join(UNDONE_DIR).join("work")).unwrap(), "a person's");
        assert_eq!(marker(&data.join("db")), "previous");
    }

    #[test]
    fn a_copy_that_cannot_be_removed_is_left_and_the_confirmation_goes_on() {
        let root = tempfile::tempdir().unwrap();
        let data = updated_at_the_second_try(root.path());
        make_provisional(&data);
        mark_prepared(&data);
        let aside = data.join(SET_ASIDE_DIR);
        #[cfg(windows)]
        let held = {
            use std::os::windows::fs::OpenOptionsExt;
            std::fs::OpenOptions::new().read(true).share_mode(0).open(aside.join("objects.db")).unwrap()
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&aside, std::fs::Permissions::from_mode(0o500)).unwrap();
            // Run as root the permissions stop nothing, so there is no failed removal to look at: skipped, and said.
            if std::fs::write(aside.join("probe"), b"").is_ok() {
                eprintln!("skipped: folder permissions do not apply here (running as root)");
                return;
            }
        }

        confirm_copy(&data);

        assert!(aside.join("objects.db").exists());
        assert!(!data.join("db").join(PROVISIONAL_FILE).exists(), "confirmed all the same");
        #[cfg(windows)]
        drop(held);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&aside, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_by_the_name_of_the_set_aside_copy_is_left_with_what_it_points_at() {
        let root = tempfile::tempdir().unwrap();
        let data = updated_at_the_second_try(root.path());
        mark_prepared(&data);
        let elsewhere = root.path().join("elsewhere");
        std::fs::rename(data.join(SET_ASIDE_DIR), &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, data.join(SET_ASIDE_DIR)).unwrap();

        confirm_copy(&data);

        assert!(data.join(SET_ASIDE_DIR).join("objects.db").is_file());
    }

    #[test]
    fn a_copy_that_is_undone_takes_its_copied_folders_aside_and_copies_them_again() {
        let root = tempfile::tempdir().unwrap();
        drop(seed(root.path(), "0.59.26", "previous"));
        record_start(root.path(), "0.59.26");
        let old_db = db_dir(root.path(), "0.59.26");
        let old_data = old_db.parent().unwrap().to_path_buf();
        for (dir, _) in EXPECTED_COPIES {
            std::fs::create_dir_all(old_data.join(dir)).unwrap();
            std::fs::write(old_data.join(dir).join("from-older"), "older").unwrap();
        }
        let new = db_dir(root.path(), "0.59.27");
        let new_data = new.parent().unwrap().to_path_buf();
        assert!(from_previous_version(&new, "0.59.27").is_some());
        make_provisional(&new_data);
        mark_prepared(&new_data);
        record_start(root.path(), "0.59.27");
        for (dir, _) in EXPECTED_COPIES {
            std::fs::write(new_data.join(dir).join("made-here"), "newer").unwrap();
        }

        started_again(root.path(), "0.59.26");
        assert!(from_previous_version(&new, "0.59.27").is_some());

        for (dir, _) in EXPECTED_COPIES {
            assert!(new_data.join(dir).join("from-older").is_file(), "{dir} is copied again");
            assert!(!new_data.join(dir).join("made-here").exists(), "{dir}");
            assert!(new_data.join(UNDONE_DIR).join(dir).join("made-here").is_file(), "{dir} is kept with the copy that ran");
        }
    }

    #[test]
    fn files_are_compared_whole() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        let mut bytes = vec![7u8; 200_000];
        std::fs::write(&a, &bytes).unwrap();
        std::fs::write(&b, &bytes).unwrap();
        assert!(same_bytes(&a, &b));
        *bytes.last_mut().unwrap() = 8;
        std::fs::write(&b, &bytes).unwrap();
        assert!(!same_bytes(&a, &b), "the same size, different in the last piece");
        std::fs::write(&b, b"short").unwrap();
        assert!(!same_bytes(&a, &b));
        assert!(!same_bytes(&a, &dir.path().join("missing")));
    }

    #[test]
    fn a_folder_that_could_not_be_copied_keeps_its_version_until_a_later_start_copies_it() {
        use crate::backend::old_versions::{plan, InUse, Keep, Layout, Policy};
        let root = tempfile::tempdir().unwrap();
        drop(seed(root.path(), "0.59.26", "previous"));
        let data = |v: &str| db_dir(root.path(), v).parent().unwrap().to_path_buf();
        std::fs::create_dir_all(data("0.59.26").join("move-in")).unwrap();
        std::fs::write(data("0.59.26").join("move-in").join("undo.json"), "the only copy").unwrap();
        // A folder where that file is copied through: the copy fails.
        std::fs::create_dir_all(data("0.59.27").join("move-in").join("undo.carrying")).unwrap();
        // Two more updates on top of the one that failed.
        for v in ["0.59.27", "0.59.28", "0.59.29"] {
            assert!(from_previous_version(&db_dir(root.path(), v), v).is_some(), "{v}");
            mark_prepared(&data(v));
            confirm_copy(&data(v));
            assert!(!data(v).join("move-in").join("undo.json").exists(), "{v}");
        }
        let layout = Layout { versions_root: root.path().join("channels/stable/versions"), running: "0.59.29".into(), channel: "stable".into(), portable_parents: Vec::new() };
        let policy = Policy { idle: std::time::Duration::ZERO, ..Policy::default() };
        let looked = || plan(&layout, &policy, std::time::SystemTime::now(), &InUse { procs: Some(Vec::new()), agent_folders: Some(Vec::new()) });
        let found = looked();
        assert!(found.kept.iter().any(|(dir, why)| dir.ends_with("0.59.26") && *why == Keep::NotCarried), "{:?}", found.kept);
        assert!(found.removable.iter().any(|c| c.dir.ends_with("0.59.27")), "a version that holds no only copy goes");

        // The next start of the running version copies it, and the older one may go.
        assert!(from_previous_version(&db_dir(root.path(), "0.59.29"), "0.59.29").is_none());
        assert_eq!(std::fs::read_to_string(data("0.59.29").join("move-in").join("undo.json")).unwrap(), "the only copy");
        assert!(!data("0.59.29").join(CARRY_MISSED_FILE).exists());
        assert!(looked().removable.iter().any(|c| c.dir.ends_with("0.59.26")));
    }

    #[test]
    fn an_upgrade_from_a_version_without_those_files_is_not_an_error() {
        let root = tempfile::tempdir().unwrap();
        let _prev = seed(root.path(), "0.59.26", "previous");
        let new = db_dir(root.path(), "0.59.27");
        assert!(from_previous_version(&new, "0.59.27").is_some());
        assert!(!new.parent().unwrap().join("sessions.bin").exists());
    }

    #[test]
    fn a_version_that_has_started_before_is_left_alone() {
        let root = tempfile::tempdir().unwrap();
        let _prev = seed(root.path(), "0.59.26", "previous");
        let _mine = seed(root.path(), "0.59.27", "mine");
        assert!(from_previous_version(&db_dir(root.path(), "0.59.27"), "0.59.27").is_none());
        assert_eq!(marker(&db_dir(root.path(), "0.59.27")), "mine");
    }

    #[test]
    fn nothing_older_or_not_a_versioned_layout_means_a_fresh_start() {
        let root = tempfile::tempdir().unwrap();
        let _newer = seed(root.path(), "0.60.0", "newer");
        let first = db_dir(root.path(), "0.59.27");
        assert!(from_previous_version(&first, "0.59.27").is_none());
        assert!(!first.join("objects.db").exists());
        // A dev build's data dir isn't under versions/.
        let dev = root.path().join("dev/main/data/db");
        assert!(from_previous_version(&dev, "0.59.27").is_none());
        assert!(from_previous_version(&first, "not-a-version").is_none());
    }

    #[test]
    fn a_failed_copy_stops_the_start_and_leaves_the_previous_versions_data_as_it_was() {
        let root = tempfile::tempdir().unwrap();
        let prev = seed(root.path(), "0.59.26", "previous");
        let old = db_dir(root.path(), "0.59.26");
        Connection::open(old.join("filestore.db")).unwrap().execute_batch("CREATE TABLE f (v)").unwrap();
        std::fs::write(old.join("sagas.db"), b"not a database").unwrap();
        drop(prev);
        let bytes = |dir: &Path| {
            let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
            files.sort();
            files.into_iter().map(|f| (f.file_name().unwrap().to_owned(), std::fs::read(&f).unwrap())).collect::<Vec<_>>()
        };
        let before = bytes(&old);
        let new = db_dir(root.path(), "0.59.27");

        let err = try_from_previous_version(&new, "0.59.27").expect_err("a copy that failed is an error, not a fresh start");
        assert_eq!(bytes(&old), before, "the previous version's files are byte-identical");
        let left: Vec<_> = std::fs::read_dir(&new).map(|d| d.map(|e| e.unwrap().file_name()).collect()).unwrap_or_default();
        assert!(left.is_empty(), "nothing half-written is left in the new version's folder: {left:?}");
        assert!(!new.join("objects.db").exists());

        let say = stop_message(&err);
        assert!(say.contains("a database of the previous version could not be read"), "{say}");
        assert!(say.contains("untouched") && say.contains("did not start with empty data"), "{say}");
    }

    #[test]
    fn the_stop_names_the_cause_in_plain_words() {
        for full in ["copy x: database or disk is full", "rename into y: No space left on device (os error 28)", "There is not enough space on the disk. (os error 112)"] {
            assert!(stop_message(full).contains("not enough free space on the disk"), "{full}");
        }
        assert!(stop_message("open x: file is not a database").contains("could not be read"));
        assert!(stop_message("something else").contains("the previous version's data could not be copied"));
        assert!(stop_message("copy x: database or disk is full").contains("(copy x: database or disk is full)"), "the detail is kept for the log");
    }

    /// The record a start leaves in the channel folder.
    fn record_start(root: &Path, v: &str) {
        record_start_at(root, v, 0);
    }

    fn record_start_at(root: &Path, v: &str, at: i64) {
        let record = format!("{{\"version\":\"{v}\",\"at\":{at}}}");
        std::fs::write(root.join("channels/stable").join(crate::backend::upgrade_notice::RECORD_FILE), record).unwrap();
    }

    fn work(conn: &Connection, marker: &str) {
        conn.execute("UPDATE t SET v = ?1", [marker]).unwrap();
    }

    #[test]
    fn a_later_version_skips_the_copy_an_unfinished_update_left() {
        for recorded in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let used = seed(root.path(), "0.60.41", "before");
            if recorded {
                record_start(root.path(), "0.60.41");
            }
            // 0.60.91 copies, and its preparation fails: the mark stays.
            assert!(from_previous_version(&db_dir(root.path(), "0.60.91"), "0.60.91").is_some());
            work(&used, "work after going back");

            let next = db_dir(root.path(), "0.60.92");
            let from = from_previous_version(&next, "0.60.92").unwrap();

            assert!(from.ends_with("versions/0.60.41"), "recorded={recorded}: {from:?}");
            assert_eq!(marker(&next), "work after going back");
        }
    }

    #[test]
    fn the_same_version_tried_again_sets_its_unfinished_copy_aside_and_copies_afresh() {
        let root = tempfile::tempdir().unwrap();
        let used = seed(root.path(), "0.60.41", "before");
        record_start(root.path(), "0.60.41");
        let old_data = db_dir(root.path(), "0.60.41").parent().unwrap().to_path_buf();
        std::fs::write(old_data.join("sessions.bin"), b"first").unwrap();
        let new = db_dir(root.path(), "0.60.92");
        let new_data = new.parent().unwrap().to_path_buf();
        assert!(from_previous_version(&new, "0.60.92").is_some());
        work(&used, "work after going back");
        std::fs::write(old_data.join("sessions.bin"), b"second").unwrap();

        assert!(from_previous_version(&new, "0.60.92").is_some());

        assert_eq!(marker(&new), "work after going back");
        assert_eq!(std::fs::read(new_data.join("sessions.bin")).unwrap(), b"second");
        let aside = new_data.join(SET_ASIDE_DIR);
        assert_eq!(marker(&aside), "before", "the first copy is kept");
        assert_eq!(std::fs::read(aside.join("sessions.bin")).unwrap(), b"first");

        // A third try: the second copy goes, the first stays the only one set aside.
        work(&used, "more work");
        assert!(from_previous_version(&new, "0.60.92").is_some());
        assert_eq!(marker(&new), "more work");
        assert_eq!(marker(&aside), "before");
        let kept = std::fs::read_dir(&new_data)
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with("db."))
            .count();
        assert_eq!(kept, 1);
    }

    #[test]
    fn after_a_failed_first_versioned_update_the_pre_versioning_data_is_still_the_source() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("channels/stable/data/db");
        let used = seed_dir(&old, "old install");
        assert!(from_previous_version(&db_dir(root.path(), "0.60.91"), "0.60.91").is_some());
        work(&used, "work after going back");
        for v in ["0.60.91", "0.60.92"] {
            assert_eq!(source_for(&db_dir(root.path(), v), v), Some(old.clone()), "{v}");
        }
    }

    #[test]
    fn a_copy_left_by_a_release_that_marked_nothing_is_skipped() {
        let root = tempfile::tempdir().unwrap();
        let _used = seed(root.path(), "0.60.41", "used");
        let left = seed(root.path(), "0.60.91", "left by the failed update");
        let dir = db_dir(root.path(), "0.60.91");
        std::fs::write(dir.join(CARRIED_FROM_FILE), "0.60.41").unwrap();
        left.execute_batch("CREATE TABLE db_migrations (id TEXT)").unwrap();
        assert!(never_ran(&dir, (0, 60, 91)));
        let next = db_dir(root.path(), "0.60.92");
        assert!(from_previous_version(&next, "0.60.92").unwrap().ends_with("versions/0.60.41"));

        // With the migration recorded and what a start writes beside db/, it ran.
        left.execute("INSERT INTO db_migrations VALUES (?1)", [RECORDED_BY_EVERY_START.1]).unwrap();
        assert!(never_ran(&dir, (0, 60, 91)), "recorded, but nothing a start writes");
        std::fs::write(dir.parent().unwrap().join("srv-events.log"), b"").unwrap();
        assert!(!never_ran(&dir, (0, 60, 91)));
    }

    #[test]
    fn the_version_that_last_started_is_the_source_over_a_higher_one() {
        let root = tempfile::tempdir().unwrap();
        let _back = seed(root.path(), "0.60.90", "where the person works");
        let _abandoned = seed(root.path(), "0.60.91", "rolled back from");
        record_start(root.path(), "0.60.90");
        let next = db_dir(root.path(), "0.60.92");
        assert!(from_previous_version(&next, "0.60.92").unwrap().ends_with("versions/0.60.90"));
        assert_eq!(marker(&next), "where the person works");
    }

    #[test]
    fn a_first_start_with_no_older_version_still_starts_fresh_on_purpose() {
        let root = tempfile::tempdir().unwrap();
        let first = db_dir(root.path(), "0.59.27");
        assert_eq!(try_from_previous_version(&first, "0.59.27"), Ok(None));
        let _prev = seed(root.path(), "0.59.30", "newer");
        assert_eq!(try_from_previous_version(&db_dir(root.path(), "0.59.20"), "0.59.20"), Ok(None), "only an OLDER version is copied from");
    }

    #[test]
    fn a_failed_copy_removes_only_what_it_copied() {
        let root = tempfile::tempdir().unwrap();
        let _prev = seed(root.path(), "0.59.26", "previous");
        let old = db_dir(root.path(), "0.59.26");
        Connection::open(old.join("filestore.db")).unwrap().execute_batch("CREATE TABLE f (v)").unwrap();
        // A file that isn't SQLite fails its copy, after filestore.db was copied.
        std::fs::write(old.join("sagas.db"), b"not a database").unwrap();
        let new = db_dir(root.path(), "0.59.27");
        assert!(from_previous_version(&new, "0.59.27").is_none());
        for name in DATABASES {
            assert!(!new.join(name).exists(), "{name} left behind");
        }

        // One already in the new version's folder is never removed or replaced.
        std::fs::write(new.join("filestore.db"), b"already here").unwrap();
        assert!(from_previous_version(&new, "0.59.27").is_none());
        assert_eq!(std::fs::read(new.join("filestore.db")).unwrap(), b"already here");
        assert!(!new.join("objects.db").exists());
    }

    /// The channel's `data/db/` from before data was kept per version.
    fn pre_versioning(root: &Path) -> PathBuf {
        root.join("channels/stable/data/db")
    }

    #[test]
    fn pre_versioning_data_never_shadows_the_previous_version() {
        let root = tempfile::tempdir().unwrap();
        let _legacy = seed_dir(&pre_versioning(root.path()), "legacy");
        let _prev = seed(root.path(), "0.59.38", "previous");
        let new = db_dir(root.path(), "0.59.39");
        assert!(from_previous_version(&new, "0.59.39").unwrap().ends_with("versions/0.59.38"));
        assert_eq!(marker(&new), "previous");
        assert_eq!(carried_from(&new).as_deref(), Some("0.59.38"));
    }

    #[test]
    fn pre_versioning_data_seeds_only_a_channel_without_versioned_data() {
        let root = tempfile::tempdir().unwrap();
        let _legacy = seed_dir(&pre_versioning(root.path()), "legacy");
        let first = db_dir(root.path(), "0.59.39");
        assert!(from_previous_version(&first, "0.59.39").is_some());
        assert_eq!(marker(&first), "legacy");
        assert_eq!(carried_from(&first).as_deref(), Some(PRE_VERSIONING));
        // Prepared and started, so 0.59.39 ran; a copy it never started on would not count.
        mark_prepared(first.parent().unwrap());
        carry_started::mark_started(first.parent().unwrap());

        // An older build started after a newer one has data: not that old folder.
        let older = db_dir(root.path(), "0.59.30");
        assert!(from_previous_version(&older, "0.59.30").is_none());
        assert!(!older.join("objects.db").exists());
    }

    /// The layout a quit saved (`session:last_topology` in the client's meta,
    /// `server/service/session_restore.rs`) is in the new version's data, so
    /// its first window restores every window, tab and pane.
    #[test]
    fn the_layout_a_quit_saved_crosses_the_upgrade() {
        use crate::backend::obj::Client;
        use crate::backend::storage::store::Store;
        use crate::backend::session_snapshot::{load_last_session_snapshot, save_last_session_snapshot};

        let root = tempfile::tempdir().unwrap();
        let _legacy = seed_dir(&pre_versioning(root.path()), "legacy");
        let old = db_dir(root.path(), "0.59.38");
        std::fs::create_dir_all(&old).unwrap();
        let store = Store::open(&old.join("objects.db")).unwrap();
        store.insert(&mut Client { oid: "client-1".to_string(), ..Default::default() }).unwrap();
        let record = serde_json::json!({
            "saved_for": "quit",
            "windows": [{"name": "Main", "tabs": [{"name": "Tab 1", "blocks": [
                {"meta": {"view": "agent", "agent:sessionid": "session-1"}},
                {"meta": {"view": "agent", "agent:sessionid": "session-2"}},
                {"meta": {"view": "swarm"}}
            ]}]}]
        });
        assert!(save_last_session_snapshot(&store, record.clone()));

        // The old version still holds its store open: the record may be only in its WAL.
        let new = db_dir(root.path(), "0.59.39");
        assert!(from_previous_version(&new, "0.59.39").is_some());
        let carried = Store::open(&new.join("objects.db")).unwrap();
        assert_eq!(load_last_session_snapshot(&carried), Some(record));
        assert_eq!(continuity_problem(&new, "0.59.38"), None);
    }

    #[test]
    fn an_upgrade_whose_data_isnt_the_previous_versions_is_reported() {
        let root = tempfile::tempdir().unwrap();
        let _prev = seed(root.path(), "0.59.38", "previous");

        // Databases put in place before srv's copy-forward: what the launcher did.
        let _put = seed(root.path(), "0.59.39", "legacy");
        let new = db_dir(root.path(), "0.59.39");
        assert!(from_previous_version(&new, "0.59.39").is_none());
        let problem = continuity_problem(&new, "0.59.38").expect("reported");
        assert!(problem.contains("wasn't copied from 0.59.38"), "{problem}");

        // Copied from another version than the one this upgrade was from.
        std::fs::write(new.join(CARRIED_FROM_FILE), "0.59.36").unwrap();
        let problem = continuity_problem(&new, "0.59.38").expect("reported");
        assert!(problem.contains("copied from 0.59.36, not from 0.59.38"), "{problem}");

        std::fs::write(new.join(CARRIED_FROM_FILE), "0.59.38\n").unwrap();
        assert_eq!(continuity_problem(&new, "0.59.38"), None);

        // Nothing to compare with: the version upgraded from has no data here.
        assert_eq!(continuity_problem(&new, "0.59.37"), None);
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert_eq!(version_core("0.59.100"), Some((0, 59, 100)));
        assert!(version_core("0.59.100") > version_core("0.59.27"));
        assert_eq!(version_core("v1.2.3+g1a2b"), Some((1, 2, 3)));
        assert_eq!(version_core("1.2"), None);
        assert_eq!(version_core("1.2.3.4"), None);
    }
}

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

use std::path::{Path, PathBuf};

use crate::backend::storage::db_copy::copy_database;

/// The databases copied, `objects.db` last: its presence is what marks a
/// version as started, so a copy cut short is tried again on the next start.
const DATABASES: [&str; 3] = ["filestore.db", "sagas.db", "objects.db"];

/// In a version's `data/db/`: the version folder its databases were copied
/// from, or [`PRE_VERSIONING`].
pub(crate) const CARRIED_FROM_FILE: &str = "carried-from";

/// What [`CARRIED_FROM_FILE`] says for a copy of the channel's pre-versioning
/// `data/db/`.
pub(crate) const PRE_VERSIONING: &str = "pre-versioning data";

/// `major.minor.patch` of a version or version directory name.
pub(crate) fn version_core(v: &str) -> Option<(u64, u64, u64)> {
    let core = v.trim().trim_start_matches('v').split(['+', '-']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// The `data/db/` of the newest version in `versions_dir` older than
/// `current` that has an `objects.db`.
fn previous_db_dir(versions_dir: &Path, current: (u64, u64, u64)) -> Option<PathBuf> {
    std::fs::read_dir(versions_dir)
        .ok()?
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let v = version_core(e.file_name().to_str()?)?;
            let db = e.path().join("data").join("db");
            (v < current && db.join("objects.db").is_file()).then_some((v, db))
        })
        .max_by_key(|(v, _)| *v)
        .map(|(_, db)| db)
}

/// The channel's pre-versioning `data/db/` (`channels/<ch>/data/db/`, beside
/// `versions_dir`), while no version in `versions_dir` has an `objects.db`:
/// an install from before data was kept per version, on its first versioned
/// start. Never once a version has data: that folder stopped changing when
/// its install moved to per-version data, so it is older than all of it.
fn pre_versioning_db_dir(versions_dir: &Path) -> Option<PathBuf> {
    let a_version_has_data = std::fs::read_dir(versions_dir)
        .map(|d| d.filter_map(|e| e.ok()).any(|e| e.path().join("data").join("db").join("objects.db").is_file()))
        .unwrap_or(false);
    if a_version_has_data {
        return None;
    }
    let db = versions_dir.parent()?.join("data").join("db");
    db.join("objects.db").is_file().then_some(db)
}

/// What [`CARRIED_FROM_FILE`] says for a copy from `source` (a `data/db/`).
fn carried_from_name(source: &Path) -> String {
    let owner = source.parent().and_then(Path::parent);
    match owner {
        Some(dir) if dir.parent().and_then(Path::file_name).is_some_and(|n| n == "versions") => {
            dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        }
        _ => PRE_VERSIONING.to_string(),
    }
}

/// Where the databases in `db_dir` were copied from, if a copy-forward seeded them.
fn carried_from(db_dir: &Path) -> Option<String> {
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

/// On the first start of `version` (no `objects.db` in `db_dir` yet), copy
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
        return Ok(None);
    };
    let from = source.parent().and_then(Path::parent).map(Path::to_path_buf).unwrap_or_else(|| source.clone());
    let from_name = carried_from_name(&source);
    std::fs::create_dir_all(db_dir).map_err(|e| format!("can't create {}: {e}", db_dir.display()))?;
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
                return Err(format!("copying {name} from {}: {e}", from.display()));
            }
            copied.push(dst);
        }
        Ok(())
    })?;
    carry_data_root_files(&source, db_dir);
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
/// - `job-template-approvals.json`, `job-template-publishers.json`, `job-template-catalogs.json`, `job-reporters.json`: the same for job
///   templates, their catalogs and the reporters the person pinned (`backend/job_templates`, `backend/jobs/reporters.rs`).
/// - `dev-servers.json`: the dev servers kept up for container agents, which the module's own text says an upgrade keeps
///   (`backend/dev_keepalive.rs`).
/// - `turn_gate_marks.json`: which agents still wait on their person (`backend/turn_gate.rs`); without it an upgrade forgets them.
///   It is read when the server's services start, after this copy.
/// The viewer's certificate and key go along too, as a pair ([`carry_viewer_certificate`]).
const DATA_ROOT_FILES: [&str; 11] = [
    "lan-seen-agents.json",
    "sessions.bin",
    "tower-peers.json",
    "widget-approvals.json",
    "widget-publishers.json",
    "job-template-approvals.json",
    "job-template-publishers.json",
    "job-template-catalogs.json",
    "job-reporters.json",
    "dev-servers.json",
    "turn_gate_marks.json",
];

/// The folder of the viewer's certificate under a data root, and its two files (`backend/viewer/cert.rs`).
const VIEWER_DIR: &str = "viewer";
const VIEWER_FILES: [&str; 2] = ["key.der", "cert.der"];

/// Copies [`DATA_ROOT_FILES`] from the data root of `source` (a previous version's `data/db/`) into the one of `db_dir`. Best-effort,
/// one at a time: a file that is missing is nothing to carry, one that is already here stays, and one that cannot be copied is logged and
/// left (the version starts without it, as it did before).
fn carry_data_root_files(source: &Path, db_dir: &Path) {
    let (Some(from), Some(to)) = (source.parent(), db_dir.parent()) else { return };
    for name in DATA_ROOT_FILES {
        let (src, dst) = (from.join(name), to.join(name));
        if !src.is_file() || dst.exists() {
            continue;
        }
        if let Err(e) = copy_private(&src, &dst) {
            tracing::warn!(file = name, error = %e, "carry-forward: couldn't carry the file forward; this version starts without it");
        }
    }
    carry_viewer_certificate(from, to);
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

/// `src` as `dst` through a temporary file in the same folder, so a reader never sees half of it; owner-only, as every file here is
/// (mode 0600 from the start, the user's own access list on Windows).
fn copy_private(src: &Path, dst: &Path) -> Result<(), String> {
    use std::io::Write;
    let tmp = dst.with_extension("carrying");
    let bytes = std::fs::read(src).map_err(|e| e.to_string())?;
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
            f.write_all(&bytes)?;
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

/// The `data/db` of the newest older version in the same channel to copy
/// from on the first start of `version`, else the channel's pre-versioning
/// one while no version has data ([`pre_versioning_db_dir`]); `None` once
/// `db_dir` has an `objects.db`, outside a `versions/<v>/data/db` layout, or
/// with nothing to copy.
pub(crate) fn source_for(db_dir: &Path, version: &str) -> Option<PathBuf> {
    if db_dir.join("objects.db").exists() {
        return None;
    }
    let current = version_core(version)?;
    // db_dir is channels/<ch>/versions/<v>/data/db.
    let version_dir = db_dir.parent()?.parent()?;
    let versions_dir = version_dir.parent()?;
    if versions_dir.file_name()? != "versions" {
        return None;
    }
    previous_db_dir(versions_dir, current).or_else(|| pre_versioning_db_dir(versions_dir))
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

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The old version folders of a Headless install that upgrades itself (`docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md`
//! §6.5, build U6). The install script keeps every version it ever laid down; an install that upgrades by itself keeps the one that
//! runs and the one before it (`agentmux update --rollback` goes back to it) and removes the rest, once the last upgrade has held
//! for a day.
//!
//! Nothing here removes a folder that may be needed: no upgrade report, one that did not finish ok, or one younger than a day
//! removes nothing, and neither does an upgrade under way (a plan that is pending); the folder `current` leads to, the one the last
//! upgrade came from and came to, the recorded previous one, any folder newer than `current` (a release staged and not applied yet)
//! and any folder a program is running from (another instance on the same install, an agent's tool) stay; only a real folder named
//! like a version is ever a candidate (never a link, never `upgrade`, never a half-unpacked `.new`). Each removal is logged.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use agentmux_common::headless_upgrade::{read_pending_plan, read_report, Outcome, PREVIOUS_FILE, UPGRADE_DIR};

use crate::backend::update::install::InstallKind;

/// How long the last upgrade must have held before older folders go.
pub(crate) const HELD_FOR_SECS: u64 = 24 * 60 * 60;
/// How often the server looks, from its own start.
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// The first look comes this long after the start, so it never competes with it.
const FIRST_LOOK: Duration = Duration::from_secs(10 * 60);

/// A folder name the package layout gives a version: `x.y.z` and an optional `-pre` or `+build`, nothing else.
fn is_version_folder(name: &str) -> bool {
    let core = name.split(['-', '+']).next().unwrap_or("");
    let numbers: Vec<&str> = core.split('.').collect();
    numbers.len() == 3 && numbers.iter().all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
}

/// The three numbers of a version folder's name, for comparing.
fn numbers(name: &str) -> Option<(u64, u64, u64)> {
    let mut parts = name.split(['-', '+']).next()?.split('.').map(|n| n.parse::<u64>().ok());
    Some((parts.next()??, parts.next()??, parts.next()??))
}

/// The name of the folder the `current` link of `base` leads to.
pub(super) fn current_name(base: &Path) -> Option<String> {
    std::fs::read_link(base.join("current")).ok()?.file_name()?.to_str().map(str::to_string)
}

/// `path` with links resolved as far as it exists (a program that is gone since has no file to resolve), spelled alike on every
/// system: forward slashes, no `\\?\` prefix, and lower case on Windows.
pub(super) fn resolved(path: &Path) -> String {
    let mut rest = Vec::new();
    let mut head = path.to_path_buf();
    let base = loop {
        match head.canonicalize() {
            Ok(real) => break real,
            Err(_) => match (head.parent().map(Path::to_path_buf), head.file_name().map(|n| n.to_os_string())) {
                (Some(parent), Some(name)) => {
                    rest.push(name);
                    head = parent;
                }
                _ => break path.to_path_buf(),
            },
        }
    };
    let joined = rest.iter().rev().fold(base, |p, part| p.join(part));
    let text = joined.to_string_lossy().replace('\\', "/");
    let text = text.strip_prefix("//?/").map(str::to_string).unwrap_or(text);
    if cfg!(windows) { text.to_ascii_lowercase() } else { text }
}

/// Is a program of `running` inside `folder`? Whole folder names only: `0.60.48` is not `0.60.480`.
pub(super) fn in_use(folder: &Path, running: &[PathBuf]) -> bool {
    let folder = format!("{}/", resolved(folder).trim_end_matches('/'));
    running.iter().any(|p| resolved(p).starts_with(&folder))
}

/// The folders of `base` that may be removed at `now`: see the module's rules. `current` is the folder name the link leads to.
pub(crate) fn removable(base: &Path, current: &str, now: u64, running: &[PathBuf]) -> Vec<String> {
    let Some(report) = read_report(base) else { return Vec::new() };
    if report.outcome != Outcome::Ok || report.finished_unix.saturating_add(HELD_FOR_SECS) > now || read_pending_plan(base).is_some() {
        return Vec::new();
    }
    let mut keep: HashSet<String> = [report.from.clone(), report.to.clone(), current.to_string()].into_iter().collect();
    if let Ok(previous) = std::fs::read_to_string(base.join(UPGRADE_DIR).join(PREVIOUS_FILE)) {
        keep.insert(previous.trim().to_string());
    }
    let Ok(entries) = std::fs::read_dir(base) else { return Vec::new() };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_string) else { continue };
        if !is_version_folder(&name) || keep.contains(&name) {
            continue;
        }
        // A folder newer than `current` is a release staged and not applied yet, whatever the old report says.
        if numbers(&name).zip(numbers(current)).is_some_and(|(folder, current)| folder > current) {
            continue;
        }
        let real_folder = std::fs::symlink_metadata(entry.path()).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink());
        if real_folder && !in_use(&entry.path(), running) {
            out.push(name);
        }
    }
    out.sort();
    out
}

/// The processes running now with the file each runs from: process id and program.
pub(super) fn running_processes() -> Vec<(u32, PathBuf)> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, UpdateKind};
    let mut sys = sysinfo::System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet));
    sys.processes().iter().filter_map(|(pid, p)| p.exe().map(|exe| (pid.as_u32(), exe.to_path_buf()))).collect()
}

/// The programs running now, by the file each runs from.
pub(super) fn running_programs() -> Vec<PathBuf> {
    running_processes().into_iter().map(|(_, exe)| exe).collect()
}

/// One look at `base`: remove what [`removable`] says may go, logging each. Returns the names removed.
pub(crate) fn prune_once(base: &Path, now: u64) -> Vec<String> {
    let Some(current) = current_name(base) else { return Vec::new() };
    let gone = removable(base, &current, now, &running_programs());
    let mut removed = Vec::new();
    for name in gone {
        match std::fs::remove_dir_all(base.join(&name)) {
            Ok(()) => {
                tracing::info!(folder = %name, base = %base.display(), "removed an old Headless version folder (the last upgrade held for a day)");
                removed.push(name);
            }
            Err(e) => tracing::warn!(folder = %name, base = %base.display(), "could not remove an old Headless version folder: {e}"),
        }
    }
    removed
}

/// Start the periodic look for a Headless install the person runs (the Windows service's folder is an administrator's and is not
/// pruned here).
pub fn spawn_at_start() {
    let InstallKind::HeadlessUser { base, .. } = crate::backend::update::check::install_kind() else { return };
    tokio::spawn(async move {
        tokio::time::sleep(FIRST_LOOK).await;
        loop {
            let base = base.clone();
            let _ = tokio::task::spawn_blocking(move || prune_once(&base, agentmux_common::time::now_secs_u64())).await;
            tokio::time::sleep(EVERY).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentmux_common::headless_upgrade::{write_previous, write_report, Report};

    const NOW: u64 = 2_000_000_000;

    fn install(names: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for name in names {
            std::fs::create_dir_all(dir.path().join(name).join("bin")).unwrap();
        }
        std::fs::create_dir_all(dir.path().join(UPGRADE_DIR)).unwrap();
        dir
    }

    fn upgraded(dir: &Path, from: &str, to: &str, outcome: Outcome, finished: u64) {
        write_report(dir, &Report { outcome, from: from.into(), to: to.into(), reason: None, finished_unix: finished }).unwrap();
        write_previous(dir, from).unwrap();
    }

    #[test]
    fn version_folders_are_named_like_versions_and_nothing_else() {
        for ok in ["0.60.57", "0.60.58-rc.1", "1.2.3+build5"] {
            assert!(is_version_folder(ok), "{ok}");
        }
        for no in ["current", "upgrade", "0.60.57.new", "0.60", "0.60.x", "..", ".stage", "0.60.57/../x", "", "a.b.c"] {
            assert!(!is_version_folder(no), "{no}");
        }
    }

    #[test]
    fn a_day_after_an_upgrade_held_every_older_folder_goes_and_the_running_and_previous_stay() {
        let dir = install(&["0.60.48", "0.60.54", "0.60.56", "0.60.57"]);
        upgraded(dir.path(), "0.60.56", "0.60.57", Outcome::Ok, NOW - HELD_FOR_SECS);
        assert_eq!(removable(dir.path(), "0.60.57", NOW, &[]), ["0.60.48", "0.60.54"]);
    }

    #[test]
    fn nothing_goes_before_the_upgrade_has_held_for_a_day_or_when_it_did_not_finish_ok_or_when_there_is_no_report() {
        let dir = install(&["0.60.48", "0.60.56", "0.60.57"]);
        assert!(removable(dir.path(), "0.60.57", NOW, &[]).is_empty(), "no report: an install that never upgraded keeps what it has");
        upgraded(dir.path(), "0.60.56", "0.60.57", Outcome::Ok, NOW - HELD_FOR_SECS + 1);
        assert!(removable(dir.path(), "0.60.57", NOW, &[]).is_empty(), "held for less than a day");
        for outcome in [Outcome::RolledBack, Outcome::Failed] {
            upgraded(dir.path(), "0.60.56", "0.60.57", outcome, NOW - 10 * HELD_FOR_SECS);
            assert!(removable(dir.path(), "0.60.56", NOW, &[]).is_empty(), "{outcome:?}");
        }
    }

    #[test]
    fn a_folder_a_program_runs_from_stays_even_when_it_is_old() {
        let dir = install(&["0.60.48", "0.60.54", "0.60.56", "0.60.57"]);
        upgraded(dir.path(), "0.60.56", "0.60.57", Outcome::Ok, NOW - HELD_FOR_SECS);
        let running = [dir.path().join("0.60.48").join("bin").join("agentmux-srv")];
        assert_eq!(removable(dir.path(), "0.60.57", NOW, &running), ["0.60.54"], "another instance runs from 0.60.48");
        // A folder whose name only starts the same is not the same folder.
        let near = [dir.path().join("0.60.480").join("bin").join("agentmux-srv")];
        assert_eq!(removable(dir.path(), "0.60.57", NOW, &near), ["0.60.48", "0.60.54"]);
    }

    #[test]
    fn a_release_staged_and_not_applied_yet_and_an_upgrade_under_way_are_left_alone() {
        let dir = install(&["0.60.48", "0.60.56", "0.60.57", "0.60.58"]);
        upgraded(dir.path(), "0.60.56", "0.60.57", Outcome::Ok, NOW - HELD_FOR_SECS);
        assert_eq!(removable(dir.path(), "0.60.57", NOW, &[]), ["0.60.48"], "0.60.58 is newer than current: staged, not applied");
        let plan = agentmux_common::headless_upgrade::Plan {
            from: "0.60.57".into(),
            to: "0.60.58".into(),
            base: dir.path().to_path_buf(),
            starter: agentmux_common::headless_upgrade::Starter::Direct,
            channel: "headless".into(),
            home: None,
            web_port: 7380,
            secret_store: None,
            public_origin: None,
            server_pid: 1,
            at_unix: NOW,
            rollback: false,
        };
        agentmux_common::headless_upgrade::write_plan(&plan).unwrap();
        assert!(removable(dir.path(), "0.60.57", NOW, &[]).is_empty(), "a plan is pending: the helper may be switching");
    }

    #[test]
    fn only_real_version_folders_are_candidates() {
        let dir = install(&["0.60.48", "0.60.56", "0.60.57", "0.60.58.new"]);
        std::fs::write(dir.path().join("0.60.40"), b"a file named like a version").unwrap();
        upgraded(dir.path(), "0.60.56", "0.60.57", Outcome::Ok, NOW - HELD_FOR_SECS);
        assert_eq!(removable(dir.path(), "0.60.57", NOW, &[]), ["0.60.48"], "not the upgrade folder, the half-unpacked .new or a plain file");
    }

    #[test]
    fn prune_once_needs_the_current_link_and_removes_what_is_listed() {
        let dir = install(&["0.60.48", "0.60.56", "0.60.57"]);
        upgraded(dir.path(), "0.60.56", "0.60.57", Outcome::Ok, 1);
        assert!(prune_once(dir.path(), NOW).is_empty(), "no current link: it cannot say what runs, so nothing goes");
        assert!(dir.path().join("0.60.48").is_dir());
    }
}

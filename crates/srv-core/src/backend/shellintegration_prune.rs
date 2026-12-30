// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Removes the per-instance shell-integration folders (`~/.agentmux/shell/<hash>`)
//! of instances that no longer exist.
//!
//! `integration_base_for` keys a folder by a hash of the instance's data dir, so
//! every dev build, test home and old version leaves one behind (372 on one
//! machine after two months). A hash can't be reversed, so each folder records
//! the data dir it belongs to in `.instance`; a folder is stale when that dir is
//! gone. Age is never the test.
//!
//! A folder from before the marker existed is matched against the instances
//! still on disk and stamped, so it is cleaned up later once its dir goes away.
//! One that matches nothing is left alone: its dir may live anywhere.

use std::io::Write;
use std::path::{Path, PathBuf};

use super::shellintegration::instance_key;

const INSTANCE_MARKER: &str = ".instance";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct PruneReport {
    pub removed: usize,
    pub stamped: usize,
    /// Folders with no marker that match no known instance: left in place.
    pub unattributed: usize,
}

/// Whether this instance may tidy what is under the person's real home. The integration folders and zsh histories
/// there are the person's own AgentMux's, so an instance isolated with `AGENTMUX_HOME_OVERRIDE` (a test or capture
/// run) leaves them alone.
pub fn may_tidy_the_persons_home(home_override: Option<&std::ffi::OsStr>) -> bool {
    home_override.is_none_or(std::ffi::OsStr::is_empty)
}

/// Records which instance `base` belongs to. Called at deploy.
pub fn stamp_instance(base: &Path, data_dir: &Path) {
    let canonical = data_dir.canonicalize().unwrap_or_else(|_| data_dir.to_path_buf());
    if let Err(e) = std::fs::write(base.join(INSTANCE_MARKER), canonical.to_string_lossy().as_bytes()) {
        tracing::debug!("shell integration: could not stamp {}: {}", base.display(), e);
    }
}

fn is_instance_folder_name(name: &str) -> bool {
    name.len() == 16 && name.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// True only when the path is definitely absent. An unreadable path (a drive
/// that is offline, a permissions error) is not proof the instance is gone.
fn definitely_gone(path: &Path) -> bool {
    matches!(std::fs::metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// Puts the zsh history `folder` holds in front of what `history`, the person's own file, holds: before the
/// integration script moved it, macOS kept it in the folder's `zsh`. The old file is removed once it is in, so it is
/// never added twice. `Ok` when there is none.
fn keep_zsh_history(folder: &Path, history: &Path) -> std::io::Result<()> {
    let old = folder.join("zsh").join(".zsh_history");
    let mut lines = match std::fs::read(&old) {
        Ok(lines) => lines,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if !lines.is_empty() {
        // A last line with no newline would run into the person's first one.
        if !lines.ends_with(b"\n") {
            lines.push(b'\n');
        }
        put_in_front(history, lines)?;
    }
    std::fs::remove_file(old)
}

/// Moves the zsh history of every integration folder, and of `shell_root` itself (where the first layout kept it),
/// into `history`, whether or not the folder's instance is still there: only a version from before the script moved
/// HISTFILE writes to these, and until the lines are in the person's file the up-arrow of a newer one can't reach them.
/// Newest first, as each goes in front of what is already there, so the file ends up oldest to newest.
fn move_zsh_histories(shell_root: &Path, history: &Path) {
    let instances = std::fs::read_dir(shell_root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| is_instance_folder_name(&e.file_name().to_string_lossy()))
        .map(|e| e.path());
    let mut found: Vec<_> = std::iter::once(shell_root.to_path_buf())
        .chain(instances)
        .filter_map(|folder| {
            let written = std::fs::metadata(folder.join("zsh").join(".zsh_history")).and_then(|m| m.modified()).ok()?;
            Some((written, folder))
        })
        .collect();
    found.sort_by(|a, b| b.cmp(a));
    for (_, folder) in found {
        if let Err(e) = keep_zsh_history(&folder, history) {
            tracing::warn!("shell integration: the zsh history in {} could not be moved: {}", folder.display(), e);
        }
    }
}

/// Rewrites `history` as `older` followed by what it holds, through a new file renamed over it. In front, because zsh
/// takes the end of the file as the newest and keeps only that when it trims the file to `SAVEHIST` lines.
fn put_in_front(history: &Path, mut older: Vec<u8>) -> std::io::Result<()> {
    // A linked history (a dotfile set-up) stays a link: the file it points at is the one rewritten.
    let target = match std::fs::canonicalize(history) {
        Ok(target) => target,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !history.is_symlink() => history.to_path_buf(),
        Err(e) => return Err(e),
    };
    let (kept, permissions) = match std::fs::read(&target) {
        Ok(own) => {
            older.extend_from_slice(&own);
            (own.len() as u64, Some(std::fs::metadata(&target)?.permissions()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (0, None),
        Err(e) => return Err(e),
    };
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".agentmux-{}", std::process::id()));
    let beside = target.with_file_name(name);
    let written = write_beside(&beside, &older, permissions).and_then(|()| {
        // A shell added a line while this was written: leave it, and try again at the next start.
        if std::fs::metadata(&target).map_or(0, |m| m.len()) != kept {
            return Err(std::io::Error::other("the history changed while it was being rewritten"));
        }
        std::fs::rename(&beside, &target)
    });
    if written.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    written
}

/// A new file at `path`, the person's to read and write and nobody else's unless `permissions` says otherwise.
fn write_beside(path: &Path, bytes: &[u8], permissions: Option<std::fs::Permissions>) -> std::io::Result<()> {
    // One left by a start that stopped here. Never written through: it may be a link by now.
    let _ = std::fs::remove_file(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    if let Some(permissions) = permissions {
        file.set_permissions(permissions)?;
    }
    file.write_all(bytes)?;
    file.sync_all()
}

/// Sweeps `shell_root`, keeping `current_base` and every folder whose instance
/// still exists. `live_data_dirs` are the instance data dirs found on disk. The zsh history of every folder goes to
/// `history` first; a stale folder whose history can't be moved there is left.
pub fn prune_stale_integration_dirs(
    shell_root: &Path,
    current_base: &Path,
    live_data_dirs: &[PathBuf],
    history: &Path,
) -> PruneReport {
    move_zsh_histories(shell_root, history);
    let mut report = PruneReport::default();
    let Ok(entries) = std::fs::read_dir(shell_root) else { return report };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_instance_folder_name(&name) || !path.is_dir() || path == current_base {
            continue;
        }
        match std::fs::read_to_string(path.join(INSTANCE_MARKER)) {
            Ok(recorded) => {
                // Verbatim: a data dir's name may end in whitespace, and `stamp_instance` writes no newline.
                if !recorded.is_empty() && definitely_gone(Path::new(&recorded)) {
                    if let Err(e) = keep_zsh_history(&path, history) {
                        tracing::warn!("shell integration: kept {}, its zsh history could not be moved: {}", path.display(), e);
                        continue;
                    }
                    match std::fs::remove_dir_all(&path) {
                        Ok(()) => report.removed += 1,
                        Err(e) => tracing::debug!("shell integration: could not remove {}: {}", path.display(), e),
                    }
                }
            }
            Err(_) => match live_data_dirs.iter().find(|d| instance_key(d) == name) {
                Some(dir) => {
                    stamp_instance(&path, dir);
                    report.stamped += 1;
                }
                None => report.unattributed += 1,
            },
        }
    }
    report
}

/// The data dir of every instance `~/.agentmux` knows of: installed versions
/// and dev builds.
pub fn live_instance_data_dirs(agentmux_home: &Path) -> Vec<PathBuf> {
    crate::registry::enumerate_objects_dbs(agentmux_home)
        .into_iter()
        .filter_map(|db| db.parent()?.parent().map(Path::to_path_buf))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(root: &Path, name: &str) -> PathBuf {
        let p = root.join(name);
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("muxlog.mjs"), "x").unwrap();
        p
    }

    #[test]
    fn an_isolated_instance_leaves_the_persons_folders_and_histories_alone() {
        assert!(may_tidy_the_persons_home(None));
        assert!(may_tidy_the_persons_home(Some("".as_ref())));
        assert!(!may_tidy_the_persons_home(Some(
            "/tmp/a-test-home".as_ref()
        )));
    }

    #[test]
    fn a_folder_whose_instance_dir_is_gone_is_removed_and_a_live_one_stays() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("shell");
        let live_dir = tmp.path().join("live-data");
        std::fs::create_dir_all(&live_dir).unwrap();
        let live = folder(&root, "aaaaaaaaaaaaaaaa");
        let dead = folder(&root, "bbbbbbbbbbbbbbbb");
        let current = folder(&root, "cccccccccccccccc");
        stamp_instance(&live, &live_dir);
        stamp_instance(&dead, &tmp.path().join("deleted-data"));
        let report = prune_stale_integration_dirs(&root, &current, &[], &tmp.path().join("history"));
        assert_eq!(report, PruneReport { removed: 1, stamped: 0, unattributed: 0 });
        assert!(live.exists() && current.exists() && !dead.exists());
    }

    #[test]
    fn an_unmarked_folder_is_stamped_when_its_instance_exists_and_left_when_unknown() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("shell");
        let data = tmp.path().join("inst").join("data");
        std::fs::create_dir_all(&data).unwrap();
        let matched = folder(&root, &instance_key(&data));
        let unknown = folder(&root, "dddddddddddddddd");
        let current = root.join("eeeeeeeeeeeeeeee");
        let report = prune_stale_integration_dirs(&root, &current, &[data.clone()], &tmp.path().join("history"));
        assert_eq!(report, PruneReport { removed: 0, stamped: 1, unattributed: 1 });
        assert!(unknown.exists());
        assert!(std::fs::read_to_string(matched.join(INSTANCE_MARKER)).unwrap().contains("data"));
        // Once the instance is gone, the stamped folder is stale.
        std::fs::remove_dir_all(&data).unwrap();
        let report = prune_stale_integration_dirs(&root, &current, &[], &tmp.path().join("history"));
        assert_eq!(report.removed, 1);
        assert!(!matched.exists() && unknown.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_data_dir_whose_name_ends_in_whitespace_is_still_found_alive() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("shell");
        let data = tmp.path().join("data ");
        std::fs::create_dir_all(&data).unwrap();
        let live = folder(&root, "aaaaaaaaaaaaaaaa");
        stamp_instance(&live, &data);
        let report = prune_stale_integration_dirs(&root, &root.join("cccccccccccccccc"), &[], &tmp.path().join("history"));
        assert_eq!(report, PruneReport::default());
        assert!(live.exists());
    }

    /// A stale folder holding `old` as its zsh history, and the person's file holding `own` (none when `None`).
    fn stale_with_history(tmp: &Path, old: &str, own: Option<&str>) -> (PathBuf, PathBuf, PathBuf) {
        let root = tmp.join("shell");
        let dead = folder(&root, "bbbbbbbbbbbbbbbb");
        std::fs::create_dir_all(dead.join("zsh")).unwrap();
        std::fs::write(dead.join("zsh").join(".zsh_history"), old).unwrap();
        stamp_instance(&dead, &tmp.join("deleted-data"));
        let history = tmp.join(".zsh_history");
        if let Some(own) = own {
            std::fs::write(&history, own).unwrap();
        }
        (root, dead, history)
    }

    #[test]
    fn a_removed_folders_zsh_history_goes_to_the_persons_file() {
        for (own, expected) in [
            (Some("own\n"), "old one\nold two\nown\n"),
            (Some("own"), "old one\nold two\nown"),
            (None, "old one\nold two\n"),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let (root, dead, history) = stale_with_history(tmp.path(), "old one\nold two", own);
            let report = prune_stale_integration_dirs(&root, &root.join("cccccccccccccccc"), &[], &history);
            assert_eq!(report.removed, 1);
            assert!(!dead.exists());
            assert_eq!(std::fs::read_to_string(&history).unwrap(), expected);
        }
    }

    #[test]
    fn a_trim_after_the_move_drops_old_lines_before_the_persons_own() {
        let tmp = tempfile::tempdir().unwrap();
        let old: String = (0..1000).map(|n| format!("old-{n}\n")).collect();
        let own: String = (0..1000).map(|n| format!("own-{n}\n")).collect();
        let (root, _, history) = stale_with_history(tmp.path(), &old, Some(&own));
        prune_stale_integration_dirs(&root, &root.join("cccccccccccccccc"), &[], &history);
        let after = std::fs::read_to_string(&history).unwrap();
        assert_eq!(after.lines().count(), 2000);
        // What zsh keeps at the default `SAVEHIST` of macOS: the last 1000 lines.
        assert!(after.lines().rev().take(1000).all(|line| line.starts_with("own-")));
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_history_stays_a_link_and_the_file_it_points_at_is_rewritten() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, _, history) = stale_with_history(tmp.path(), "old\n", None);
        let real = tmp.path().join("dotfiles-history");
        std::fs::write(&real, "own\n").unwrap();
        std::os::unix::fs::symlink(&real, &history).unwrap();
        prune_stale_integration_dirs(&root, &root.join("cccccccccccccccc"), &[], &history);
        assert!(history.is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "old\nown\n");
    }

    #[test]
    fn a_folder_whose_history_cannot_be_moved_is_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, dead, _) = stale_with_history(tmp.path(), "old\n", None);
        // A folder where the file should be: it cannot be opened for adding.
        let history = tmp.path().join("in-the-way");
        std::fs::create_dir_all(&history).unwrap();
        let report = prune_stale_integration_dirs(&root, &root.join("cccccccccccccccc"), &[], &history);
        assert_eq!(report.removed, 0);
        assert!(dead.join("zsh").join(".zsh_history").exists());
    }

    /// A folder at `at` holding `lines` as its zsh history, last written `seconds` after the epoch.
    fn history_in(at: &Path, lines: &str, seconds: u64) {
        std::fs::create_dir_all(at.join("zsh")).unwrap();
        let file = at.join("zsh").join(".zsh_history");
        std::fs::write(&file, lines).unwrap();
        let written = std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(written).unwrap();
    }

    #[test]
    fn history_moves_at_the_first_start_while_the_older_instance_is_still_there() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("shell");
        let older_data = tmp.path().join("older-data");
        std::fs::create_dir_all(&older_data).unwrap();
        let older = folder(&root, "aaaaaaaaaaaaaaaa");
        stamp_instance(&older, &older_data);
        let current = folder(&root, "cccccccccccccccc");
        let history = tmp.path().join(".zsh_history");
        std::fs::write(&history, "own\n").unwrap();
        // The first layout, then this folder under an earlier version, then the older version that still has its own.
        history_in(&root, "first layout\n", 1_000);
        history_in(&current, "same folder\n", 2_000);
        history_in(&older, "older version\n", 3_000);

        prune_stale_integration_dirs(&root, &current, &[older_data], &history);

        assert_eq!(std::fs::read_to_string(&history).unwrap(), "first layout\nsame folder\nolder version\nown\n");
        assert!(older.exists() && !older.join("zsh").join(".zsh_history").exists());
        assert!(!current.join("zsh").join(".zsh_history").exists() && !root.join("zsh").join(".zsh_history").exists());
    }

    #[test]
    fn other_entries_under_the_shell_root_are_never_touched() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("shell");
        let bash = folder(&root, "bash");
        let lib = folder(&root, "lib");
        std::fs::write(root.join(".version"), "v").unwrap();
        let current = root.join("ffffffffffffffff");
        let report = prune_stale_integration_dirs(&root, &current, &[], &tmp.path().join("history"));
        assert_eq!(report, PruneReport::default());
        assert!(bash.exists() && lib.exists() && root.join(".version").exists());
    }
}

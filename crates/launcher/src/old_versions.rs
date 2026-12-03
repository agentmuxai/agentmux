// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The old versions' files in a `setup.exe` install's `runtime\` folder.
//!
//! Each version's setup puts `agentmux-<ver>.exe`, `agentmux-<ver>.dll` and
//! `agentmux-srv-<ver>-windows.<arch>.exe` beside the others (a running old
//! version's files are never overwritten), and nothing took the old ones away:
//! about 95 MB a version. Once this version has run for a while, the launcher
//! removes all but the one previous version, which stays as the way back.
//!
//! Only those three names, only older than the running version (compared as
//! numbers, so 0.60.9 is older than 0.60.10), and only in an install with Inno
//! Setup's uninstaller: a portable folder is a single version by design, and
//! the CEF runtime files and the portable marker are never named here. A file
//! still in use (an older srv that agents are still on) cannot be deleted
//! while it runs; it is skipped and the next start tries again.

use std::path::{Path, PathBuf};

/// Versions older than the running one that stay.
pub const KEEP_PREVIOUS: usize = 1;

/// How long the launcher must have been up before it prunes: a version that
/// came up and stayed up is the one to keep.
pub const HEALTHY_AFTER: std::time::Duration = std::time::Duration::from_secs(10 * 60);

type Version = (u64, u64, u64);

/// `major.minor.patch` and nothing else (no prerelease or build suffix).
fn parse_version(v: &str) -> Option<Version> {
    let mut parts = v.split('.').map(|p| (!p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())).then(|| p.parse::<u64>().ok()).flatten());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// The version in one of the three versioned file names, `None` for any other name.
fn version_in_name(name: &str) -> Option<Version> {
    if let Some(rest) = name.strip_prefix("agentmux-srv-") {
        // agentmux-srv-<ver>-windows.<arch>.exe
        let (ver, tail) = rest.split_once("-windows.")?;
        return (tail.ends_with(".exe")).then(|| parse_version(ver)).flatten();
    }
    let rest = name.strip_prefix("agentmux-")?;
    let ver = rest.strip_suffix(".exe").or_else(|| rest.strip_suffix(".dll"))?;
    parse_version(ver)
}

/// The files to remove from `runtime_dir`: those of every version older than `running`
/// except the newest `keep` of them.
pub fn stale_files(runtime_dir: &Path, running: &str, keep: usize) -> Vec<PathBuf> {
    let Some(running) = parse_version(running) else { return Vec::new() };
    let Ok(entries) = std::fs::read_dir(runtime_dir) else { return Vec::new() };
    let mut found: Vec<(Version, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| {
            let version = version_in_name(&e.file_name().to_string_lossy())?;
            (version < running).then(|| (version, e.path()))
        })
        .collect();
    let mut versions: Vec<Version> = found.iter().map(|(v, _)| *v).collect();
    versions.sort_unstable_by(|a, b| b.cmp(a));
    versions.dedup();
    let kept: Vec<Version> = versions.into_iter().take(keep).collect();
    found.retain(|(v, _)| !kept.contains(v));
    found.into_iter().map(|(_, p)| p).collect()
}

/// What a prune did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    pub removed: usize,
    pub bytes: u64,
    /// Files that could not be removed, mostly because something still runs from them.
    pub skipped: usize,
}

/// Remove [`stale_files`] of `runtime_dir`.
pub fn prune(runtime_dir: &Path, running: &str, keep: usize) -> Pruned {
    let mut done = Pruned::default();
    for path in stale_files(runtime_dir, running, keep) {
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        match std::fs::remove_file(&path) {
            Ok(()) => {
                done.removed += 1;
                done.bytes += size;
            }
            Err(_) => done.skipped += 1,
        }
    }
    done
}

/// A folder's size, recursively; 0 when it cannot be read.
fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .filter_map(|e| e.ok())
        .map(|e| e.metadata().map(|m| if m.is_dir() { dir_size(&e.path()) } else { m.len() }).unwrap_or(0))
        .sum()
}

/// Whether `old` holds a file under `rel` that `current` does not have (same path and name), so the
/// old folder may still be the only copy of something a newer conversation or agent refers to.
fn holds_something_newer_lacks(old: &Path, current: &Path, rel: &str) -> bool {
    fn walk(root: &Path, dir: &Path, current: &Path) -> bool {
        let Ok(entries) = std::fs::read_dir(dir) else { return false };
        for entry in entries.filter_map(|e| e.ok()) {
            let path = entry.path();
            if path.is_dir() {
                if walk(root, &path, current) {
                    return true;
                }
                continue;
            }
            let Ok(rel) = path.strip_prefix(root) else { continue };
            if !current.join(rel).exists() {
                return true;
            }
        }
        false
    }
    let old = old.join("data").join(rel);
    old.is_dir() && walk(&old, &old, &current.join(rel))
}

/// The per-version folders that may be removed once a healthy start: every version older than
/// `running` except the newest `keep` (the way back), and never one still running.
pub fn version_dirs_to_remove(versions_root: &Path, running: &str, keep: usize) -> Vec<PathBuf> {
    let Some(running) = parse_version(running) else { return Vec::new() };
    let Ok(entries) = std::fs::read_dir(versions_root) else { return Vec::new() };
    let mut found: Vec<(Version, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| {
            let version = parse_version(&e.file_name().to_string_lossy())?;
            (version < running).then(|| (version, e.path()))
        })
        .collect();
    found.sort_unstable_by(|(a, _), (b, _)| b.cmp(a));
    found.into_iter().skip(keep).map(|(_, p)| p).collect()
}

/// What pruning the version folders did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct VersionsPruned {
    pub removed: usize,
    pub bytes: u64,
    pub skipped: usize,
}

/// Remove `version_dir`'s `data/updates/<running>`: the installer that upgraded to the running
/// version, and the folder it was installed from. Returns the bytes it held.
fn remove_installer(version_dir: &Path, running: &str) -> u64 {
    let updates = version_dir.join("data").join("updates");
    let installer_dir = updates.join(running);
    let bytes = dir_size(&installer_dir);
    if std::fs::remove_dir_all(&installer_dir).is_ok() {
        let _ = std::fs::remove_dir(&updates);
        return bytes;
    }
    0
}

/// Remove the old per-version folders, keeping the newest `keep` as the way back, plus the
/// installer each kept folder downloaded for `running`. A folder is skipped when it holds a file
/// the running version's data does not (an attachment or staging only it has) or cannot be taken
/// whole (something still runs from it).
pub fn prune_versions(versions_root: &Path, running: &str, keep: usize, current_data: &Path) -> VersionsPruned {
    let mut done = VersionsPruned::default();
    let candidates = version_dirs_to_remove(versions_root, running, keep);
    // The kept previous versions still hold the installer that upgraded to this one.
    if let Ok(entries) = std::fs::read_dir(versions_root) {
        for entry in entries.filter_map(|e| e.ok()) {
            let Some(version) = parse_version(&entry.file_name().to_string_lossy()) else { continue };
            let Some(running_v) = parse_version(running) else { continue };
            if version < running_v && !candidates.contains(&entry.path()) {
                done.bytes += remove_installer(&entry.path(), running);
            }
        }
    }
    for dir in candidates {
        if ["attachments", "agents", "move-staging"].iter().any(|rel| holds_something_newer_lacks(&dir, current_data, rel)) {
            done.skipped += 1;
            continue;
        }
        // Rename first: a folder something still runs from cannot be renamed on Windows, and
        // nothing is half-deleted when that happens.
        let Some(name) = dir.file_name() else { continue };
        let landing = dir.with_file_name(format!(".{}-pruning", name.to_string_lossy()));
        if std::fs::rename(&dir, &landing).is_err() {
            done.skipped += 1;
            continue;
        }
        let bytes = dir_size(&landing);
        if std::fs::remove_dir_all(&landing).is_ok() {
            done.removed += 1;
            done.bytes += bytes;
        } else {
            let _ = std::fs::rename(&landing, &dir);
            done.skipped += 1;
        }
    }
    done
}

/// Prune the install's `runtime\` and the old per-version data folders once this launcher has
/// been up for [`HEALTHY_AFTER`], on its own thread. The runtime files are only an install made
/// by `setup.exe`; the version folders are pruned wherever they are.
pub fn prune_when_healthy(exe_dir: PathBuf, runtime_dir: PathBuf, running: &'static str, data_dir: Option<PathBuf>) {
    let _ = std::thread::Builder::new().name("old-versions".into()).spawn(move || {
        std::thread::sleep(HEALTHY_AFTER);
        if crate::upgrade_restart::has_uninstaller(&exe_dir) {
            let done = prune(&runtime_dir, running, KEEP_PREVIOUS);
            if done.removed > 0 || done.skipped > 0 {
                crate::logging::log(&format!(
                    "old versions: removed {} files ({} MB), {} still in use",
                    done.removed,
                    done.bytes / 1_000_000,
                    done.skipped
                ));
            }
        }
        if let Some(data_dir) = data_dir {
            let Some(versions_root) = data_dir.parent().and_then(|v| v.parent()) else { return };
            let done = prune_versions(versions_root, running, KEEP_PREVIOUS, &data_dir);
            if done.removed > 0 || done.skipped > 0 {
                crate::logging::log(&format!(
                    "version folders: removed {} ({} MB), {} kept (in use or still referenced)",
                    done.removed,
                    done.bytes / 1_000_000,
                    done.skipped
                ));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime_with(names: &[&str]) -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("amux-oldver-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for n in names {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        dir
    }

    fn names(paths: Vec<PathBuf>) -> Vec<String> {
        let mut v: Vec<String> = paths.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    #[test]
    fn the_three_names_carry_a_version_and_others_do_not() {
        assert_eq!(version_in_name("agentmux-0.60.28.exe"), Some((0, 60, 28)));
        assert_eq!(version_in_name("agentmux-0.60.28.dll"), Some((0, 60, 28)));
        assert_eq!(version_in_name("agentmux-srv-0.60.28-windows.x64.exe"), Some((0, 60, 28)));
        assert_eq!(version_in_name("agentmux-srv-0.60.28-windows.arm64.exe"), Some((0, 60, 28)));
        for other in [
            "agentmux.exe",
            "agentmux-portable.marker",
            "agentmux-0.60.28.pdb",
            "agentmux-0.60.28-rc1.exe",
            "agentmux-0.60.exe",
            "agentmux-srv-0.60.28-linux.x64",
            "libcef.dll",
            "chrome_elf.dll",
            "agentmux-srv.exe",
        ] {
            assert_eq!(version_in_name(other), None, "{other}");
        }
    }

    #[test]
    fn versions_compare_as_numbers() {
        let dir = runtime_with(&[
            "agentmux-0.60.9.exe",
            "agentmux-0.60.10.exe",
            "agentmux-0.60.11.exe",
            "agentmux-0.60.12.exe",
        ]);
        // Running 0.60.12: 0.60.11 stays, the rest go (as strings, "0.60.9" would sort last and be kept).
        assert_eq!(names(stale_files(&dir, "0.60.12", 1)), ["agentmux-0.60.10.exe", "agentmux-0.60.9.exe"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_running_and_newer_versions_and_other_files_stay() {
        let dir = runtime_with(&[
            "agentmux-0.60.26.exe",
            "agentmux-0.60.26.dll",
            "agentmux-srv-0.60.26-windows.x64.exe",
            "agentmux-0.60.27.exe",
            "agentmux-0.60.27.dll",
            "agentmux-srv-0.60.27-windows.x64.exe",
            "agentmux-0.60.28.exe",
            "agentmux-0.60.28.dll",
            "agentmux-srv-0.60.28-windows.x64.exe",
            "agentmux-0.60.29.exe",
            "agentmux-portable.marker",
            "libcef.dll",
            "chrome_elf.dll",
        ]);
        assert_eq!(
            names(stale_files(&dir, "0.60.28", 1)),
            ["agentmux-0.60.26.dll", "agentmux-0.60.26.exe", "agentmux-srv-0.60.26-windows.x64.exe"]
        );
        // Nothing older than the running version: nothing to do.
        assert!(stale_files(&dir, "0.60.26", 1).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_version_name_that_is_not_a_version_removes_nothing() {
        let dir = runtime_with(&["agentmux-0.60.1.exe"]);
        assert!(stale_files(&dir, "dev", 1).is_empty());
        assert!(stale_files(&dir, "0.60.28-rc1", 1).is_empty());
        assert!(stale_files(&dir.join("missing"), "0.60.28", 1).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_removes_the_stale_files_and_counts_them() {
        let dir = runtime_with(&["agentmux-0.60.20.exe", "agentmux-0.60.20.dll", "agentmux-0.60.27.exe", "agentmux-0.60.28.exe", "libcef.dll"]);
        let done = prune(&dir, "0.60.28", 1);
        assert_eq!(done, Pruned { removed: 2, bytes: 2, skipped: 0 });
        let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["agentmux-0.60.27.exe", "agentmux-0.60.28.exe", "libcef.dll"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An older srv that agents are still on keeps running after the upgrade: its file is skipped, not removed.
    #[cfg(windows)]
    #[test]
    fn a_file_still_running_is_skipped() {
        let dir = runtime_with(&["agentmux-0.60.28.exe", "agentmux-0.60.20.dll"]);
        let running_copy = dir.join("agentmux-srv-0.60.20-windows.x64.exe");
        std::fs::copy(Path::new(&std::env::var("SystemRoot").unwrap()).join("System32").join("PING.EXE"), &running_copy).unwrap();
        let mut child = std::process::Command::new(&running_copy)
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let done = prune(&dir, "0.60.28", 0);
        let _ = child.kill();
        let _ = child.wait();
        assert!(running_copy.exists(), "a file in use must stay");
        assert!(!dir.join("agentmux-0.60.20.dll").exists());
        assert_eq!((done.removed, done.skipped), (1, 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keeping_none_removes_every_older_version() {
        let dir = runtime_with(&["agentmux-0.60.27.exe", "agentmux-0.60.28.exe"]);
        assert_eq!(names(stale_files(&dir, "0.60.28", 0)), ["agentmux-0.60.27.exe"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn versions_root(names: &[&str]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("amux-versions-{}-{}", std::process::id(), names.join("-")));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in names {
            std::fs::create_dir_all(dir.join(name)).unwrap();
        }
        dir
    }

    #[test]
    fn version_folders_older_than_the_previous_are_removed_and_the_previous_stays() {
        let root = versions_root(&["0.60.48", "0.60.49", "0.60.50", "0.60.51", "0.60.52", "corp-read"]);
        let done = prune_versions(&root, "0.60.52", 1, &root.join("0.60.52").join("data"));
        assert_eq!(done.removed, 3, "{done:?}");
        for gone in ["0.60.48", "0.60.49", "0.60.50"] {
            assert!(!root.join(gone).exists(), "{gone} should be gone");
        }
        for kept in ["0.60.51", "0.60.52", "corp-read"] {
            assert!(root.join(kept).is_dir(), "{kept} should stay");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_installer_for_the_running_version_is_removed_from_the_previous_folder() {
        let root = versions_root(&["0.60.51", "0.60.52"]);
        let updates = root.join("0.60.51").join("data").join("updates").join("0.60.52");
        std::fs::create_dir_all(&updates).unwrap();
        std::fs::write(updates.join("AgentMux-0.60.52-x64-setup.exe"), b"installer").unwrap();
        let done = prune_versions(&root, "0.60.52", 1, &root.join("0.60.52").join("data"));
        assert!(root.join("0.60.51").is_dir(), "the way back stays");
        assert!(!root.join("0.60.51").join("data").join("updates").join("0.60.52").exists(), "the installer is gone");
        assert_eq!(done.bytes, 9, "its bytes are counted");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_folder_holding_an_attachment_the_running_version_lacks_is_kept() {
        let root = versions_root(&["0.60.49", "0.60.51", "0.60.52"]);
        let attachment = root.join("0.60.49").join("data").join("attachments").join("a.png");
        std::fs::create_dir_all(attachment.parent().unwrap()).unwrap();
        std::fs::write(&attachment, b"image").unwrap();
        let current = root.join("0.60.52").join("data");
        let done = prune_versions(&root, "0.60.52", 1, &current);
        assert!(root.join("0.60.49").is_dir(), "the old conversation's attachment keeps the folder");
        assert_eq!(done.removed, 0);
        assert_eq!(done.skipped, 1);
        // Once the running version has the same file, the old folder is removable.
        std::fs::create_dir_all(current.join("attachments")).unwrap();
        std::fs::write(current.join("attachments").join("a.png"), b"image").unwrap();
        let done = prune_versions(&root, "0.60.52", 1, &current);
        assert_eq!(done.removed, 1);
        assert!(!root.join("0.60.49").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_running_version_and_non_version_names_are_not_touched() {
        let root = versions_root(&["0.60.52", "corp-read"]);
        let done = prune_versions(&root, "0.60.52", 1, &root.join("0.60.52").join("data"));
        assert_eq!(done.removed, 0);
        assert!(root.join("0.60.52").is_dir());
        assert!(root.join("corp-read").is_dir());
        let _ = std::fs::remove_dir_all(&root);
    }
}

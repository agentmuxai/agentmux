// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The old versions' files in a `setup.exe` install's `runtime\` folder.
//!
//! A setup install keeps one **folder per version**, `runtime\<version>\` (the host, the
//! server, the CEF files, `tools\` and `frontend\` of that version), so a running version's
//! files are never replaced (`docs/specs/SPEC_RUNTIME_FOLDER_PER_VERSION_2026_12_19.md`). Once
//! this version has run for a while, the launcher removes every older version's folder except
//! the newest one, which stays as the way back.
//!
//! An install made before that layout has the same files flat in `runtime\`:
//! `agentmux-<ver>.exe`, `agentmux-<ver>.dll` and `agentmux-srv-<ver>-windows.<arch>.exe`, and
//! the unversioned CEF files, `tools\` and `frontend\` beside them. Those are pruned by the
//! same rule: the newest `keep` older versions are kept **across both layouts**, and once no
//! flat versioned file is left and this version has its folder, the flat shared files go too
//! (they were the migration's way back).
//!
//! Only version names, only older than the running version (compared as numbers, so 0.60.9 is
//! older than 0.60.10), and only in an install with Inno Setup's uninstaller: a portable folder
//! is a single version by design. A folder with a program of a running version in it (a program
//! file that refuses a write open) is left whole and tried again at the next start; a free one is
//! renamed aside and removed.

use std::path::{Path, PathBuf};

/// Versions older than the running one that stay.
pub const KEEP_PREVIOUS: usize = 1;

/// How long the launcher must have been up before it prunes: a version that
/// came up and stayed up is the one to keep.
pub const HEALTHY_AFTER: std::time::Duration = std::time::Duration::from_secs(10 * 60);

pub(crate) type Version = (u64, u64, u64);

/// `major.minor.patch` and nothing else (no prerelease or build suffix).
pub(crate) fn parse_version(v: &str) -> Option<Version> {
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

/// A version folder's name: `major.minor.patch` and nothing else.
fn version_of_folder(name: &str) -> Option<Version> {
    parse_version(name)
}

/// The older versions that `runtime_dir` holds: flat files and version folders.
struct Older {
    files: Vec<(Version, PathBuf)>,
    folders: Vec<(Version, PathBuf)>,
}

fn older_than(runtime_dir: &Path, running: &str) -> Option<Older> {
    let running = parse_version(running)?;
    let entries = std::fs::read_dir(runtime_dir).ok()?;
    let mut older = Older { files: Vec::new(), folders: Vec::new() };
    for entry in entries.filter_map(|e| e.ok()) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_file() {
            if let Some(version) = version_in_name(&name).filter(|v| *v < running) {
                older.files.push((version, entry.path()));
            }
        } else if kind.is_dir() {
            if let Some(version) = version_of_folder(&name).filter(|v| *v < running) {
                older.folders.push((version, entry.path()));
            }
        }
    }
    Some(older)
}

/// The newest `keep` older versions, across flat files and version folders: these stay.
fn kept_versions(older: &Older, keep: usize) -> Vec<Version> {
    let mut versions: Vec<Version> = older.files.iter().chain(older.folders.iter()).map(|(v, _)| *v).collect();
    versions.sort_unstable_by(|a, b| b.cmp(a));
    versions.dedup();
    versions.into_iter().take(keep).collect()
}

/// The flat files to remove from `runtime_dir`: those of every version older than `running`
/// except the newest `keep` of them (counted across flat files and version folders).
pub fn stale_files(runtime_dir: &Path, running: &str, keep: usize) -> Vec<PathBuf> {
    let Some(older) = older_than(runtime_dir, running) else { return Vec::new() };
    let kept = kept_versions(&older, keep);
    older.files.into_iter().filter(|(v, _)| !kept.contains(v)).map(|(_, p)| p).collect()
}

/// The version folders to remove from `runtime_dir`: those of every version older than `running`
/// except the newest `keep` of them (counted across flat files and version folders).
pub fn stale_folders(runtime_dir: &Path, running: &str, keep: usize) -> Vec<PathBuf> {
    let Some(older) = older_than(runtime_dir, running) else { return Vec::new() };
    let kept = kept_versions(&older, keep);
    older.folders.into_iter().filter(|(v, _)| !kept.contains(v)).map(|(_, p)| p).collect()
}

/// An install that moved to version folders still holds the flat layout's shared files (the CEF
/// files, `tools\`, `frontend\`, the marker) until the flat layout's last versioned file is gone;
/// these are what remains then: the entries of `runtime_dir` that this version's folder also has
/// (the flat copies of what the version carries), and nothing else: an entry the version folder
/// does not carry is not this layout's to remove.
/// Nothing is named while this version has no folder of its own, or while a flat versioned file
/// is left (a flat version may still be the way back or still running).
pub fn legacy_shared(runtime_dir: &Path, running: &str) -> Vec<PathBuf> {
    if parse_version(running).is_none() || !runtime_dir.join(running).is_dir() {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(runtime_dir) else { return Vec::new() };
    let entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
    // A flat versioned file whose version has its own folder is the transition link setup leaves for an old launcher's update check
    // (a second name for the host in the folder): it is no flat version, so it does not hold the flat shared files back.
    let flat_versioned = entries.iter().any(|e| {
        e.file_type().is_ok_and(|t| t.is_file())
            && version_in_name(&e.file_name().to_string_lossy())
                .is_some_and(|(a, b, c)| !runtime_dir.join(format!("{a}.{b}.{c}")).is_dir())
    });
    if flat_versioned {
        return Vec::new();
    }
    let own = runtime_dir.join(running);
    entries
        .into_iter()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
            !(is_dir && version_of_folder(&name).is_some()) && !name.ends_with(PRUNING_SUFFIX) && own.join(&name).exists()
        })
        .map(|e| e.path())
        .collect()
}

/// The suffix a folder gets while it is being removed (`<version>.pruning`).
const PRUNING_SUFFIX: &str = ".pruning";

/// What a prune did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    pub removed: usize,
    pub bytes: u64,
    /// Files that could not be removed, mostly because something still runs from them.
    pub skipped: usize,
}

/// The size of everything under `path`, for the count of what a prune freed.
fn tree_size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return 0 };
    if !meta.is_dir() {
        return meta.len();
    }
    std::fs::read_dir(path).map(|rd| rd.filter_map(|e| e.ok()).map(|e| tree_size(&e.path())).sum()).unwrap_or(0)
}

/// Whether a program runs from `folder`: a running executable or loaded library cannot be opened for
/// writing, so a program file of the folder that refuses a write open is in use. (Renaming the folder
/// is no test: Windows lets a folder with a running program in it be renamed.)
fn in_use(folder: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(folder) else { return false };
    for entry in entries.filter_map(|e| e.ok()) {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            if in_use(&path) {
                return true;
            }
        } else if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe") || x.eq_ignore_ascii_case("dll"))
            && std::fs::OpenOptions::new().write(true).open(&path).is_err()
        {
            return true;
        }
    }
    false
}

/// Remove a version folder, or leave it whole: a folder with a running version's program in it is
/// never touched (a delete would take what it can and leave the rest); one that is not in use is
/// renamed aside and removed. A folder whose removal stops halfway stays as `<name>.pruning` and is
/// finished at the next prune.
fn remove_folder(folder: &Path) -> Option<u64> {
    if in_use(folder) {
        return None;
    }
    let name = folder.file_name()?.to_string_lossy().into_owned();
    let aside = folder.with_file_name(format!("{name}{PRUNING_SUFFIX}"));
    let _ = std::fs::remove_dir_all(&aside);
    std::fs::rename(folder, &aside).ok()?;
    let size = tree_size(&aside);
    let _ = std::fs::remove_dir_all(&aside);
    Some(size)
}

/// Remove [`stale_files`], [`stale_folders`] and [`legacy_shared`] of `runtime_dir`, in that
/// order (the shared files go last, after the flat versions that used them).
pub fn prune(runtime_dir: &Path, running: &str, keep: usize) -> Pruned {
    let mut done = Pruned::default();
    // What an earlier prune left half removed.
    if let Ok(entries) = std::fs::read_dir(runtime_dir) {
        for e in entries.filter_map(|e| e.ok()) {
            if e.file_name().to_string_lossy().ends_with(PRUNING_SUFFIX) && e.file_type().is_ok_and(|t| t.is_dir()) {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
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
    for folder in stale_folders(runtime_dir, running, keep) {
        match remove_folder(&folder) {
            Some(size) => {
                done.removed += 1;
                done.bytes += size;
            }
            None => done.skipped += 1,
        }
    }
    for path in legacy_shared(runtime_dir, running) {
        let size = tree_size(&path);
        let removed = if path.is_dir() { std::fs::remove_dir_all(&path).is_ok() } else { std::fs::remove_file(&path).is_ok() };
        if removed {
            done.removed += 1;
            done.bytes += size;
        } else {
            done.skipped += 1;
        }
    }
    done
}

/// The root launchers that setup moved aside (`agentmux.exe.old-<version>`: a running executable cannot be overwritten, only
/// renamed) and that no longer run: a running one cannot be deleted, so it is skipped and the next start tries again.
/// Returns how many were removed.
pub fn remove_old_launchers(exe_dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(exe_dir) else { return 0 };
    entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with("agentmux.exe.old-") && e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| std::fs::remove_file(e.path()).is_ok())
        .count()
}

/// What removing the installers did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct InstallersRemoved {
    pub removed: usize,
    pub bytes: u64,
}

/// Remove the installer file that upgraded to `running` from `version_dir`'s
/// `data/updates/<running>/`, never the whole folder: before the download layout was fixed, an
/// upgrade unpacked the new app *inside* that folder, so the running install can live there.
/// Returns the bytes removed.
fn remove_installer(version_dir: &Path, running: &str, exe_dir: &Path) -> u64 {
    let updates = version_dir.join("data").join("updates");
    let installer_dir = updates.join(running);
    if !installer_dir.is_dir() || exe_dir.starts_with(&installer_dir) {
        return 0;
    }
    let wanted = format!("agentmux-{running}-x64-setup.exe");
    let mut bytes = 0;
    if let Ok(entries) = std::fs::read_dir(&installer_dir) {
        for entry in entries.filter_map(|e| e.ok()) {
            if !entry.file_name().to_string_lossy().eq_ignore_ascii_case(&wanted) {
                continue;
            }
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            if std::fs::remove_file(entry.path()).is_ok() {
                bytes += size;
            }
        }
    }
    let _ = std::fs::remove_dir(&installer_dir);
    let _ = std::fs::remove_dir(&updates);
    bytes
}

/// Remove the installer that upgraded to `running`, wherever an older version's data folder holds
/// it. The folders themselves are left to the guarded `oldversions` cleanup (srv-core), which has
/// the process scan, idle window and the user's `oldversions:clean` opt-in; this only takes the
/// installer, now that the new version is up.
pub fn prune_installers(versions_root: &Path, running: &str, exe_dir: &Path) -> InstallersRemoved {
    let mut done = InstallersRemoved::default();
    // Only the canonical `<channel>/versions` layout; a dev build's data folder is not one.
    if versions_root.file_name().and_then(|n| n.to_str()) != Some("versions") {
        return done;
    }
    let Some(running_v) = parse_version(running) else { return done };
    let Ok(entries) = std::fs::read_dir(versions_root) else { return done };
    for entry in entries.filter_map(|e| e.ok()) {
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let Some(version) = parse_version(&entry.file_name().to_string_lossy()) else { continue };
        if version < running_v {
            let bytes = remove_installer(&entry.path(), running, exe_dir);
            if bytes > 0 {
                done.removed += 1;
                done.bytes += bytes;
            }
        }
    }
    done
}

/// Prune the install's `runtime\` (`runtime_root`: the folder that holds the version folders, not
/// this version's own) and remove the installer of the upgrade, once this launcher has been up for
/// [`HEALTHY_AFTER`], on its own thread. The runtime files are only an install made by `setup.exe`;
/// the installer is removed wherever the version layout is the real one.
pub fn prune_when_healthy(exe_dir: PathBuf, runtime_root: PathBuf, running: &'static str, data_dir: Option<PathBuf>) {
    let _ = std::thread::Builder::new().name("old-versions".into()).spawn(move || {
        std::thread::sleep(HEALTHY_AFTER);
        if crate::upgrade_restart::has_uninstaller(&exe_dir) {
            let launchers = remove_old_launchers(&exe_dir);
            if launchers > 0 {
                crate::logging::log(&format!("old versions: removed {launchers} launcher(s) that setup moved aside"));
            }
            let done = prune(&runtime_root, running, KEEP_PREVIOUS);
            if done.removed > 0 || done.skipped > 0 {
                crate::logging::log(&format!(
                    "old versions: removed {} files and folders ({} MB), {} still in use",
                    done.removed,
                    done.bytes / 1_000_000,
                    done.skipped
                ));
            }
        }
        if let Some(data_dir) = data_dir {
            let Some(versions_root) = data_dir.parent().and_then(|v| v.parent()) else { return };
            let done = prune_installers(versions_root, running, &exe_dir);
            if done.removed > 0 {
                crate::logging::log(&format!(
                    "upgrade installer: removed {} ({} MB)",
                    done.removed,
                    done.bytes / 1_000_000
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

    /// A runtime folder with flat files and version folders; each folder gets one program file.
    fn install_with(files: &[&str], folders: &[&str]) -> PathBuf {
        let dir = runtime_with(files);
        for f in folders {
            std::fs::create_dir_all(dir.join(f).join("frontend")).unwrap();
            std::fs::write(dir.join(f).join(format!("agentmux-{f}.exe")), b"x").unwrap();
            // What a version folder carries besides its programs: the CEF files, the marker, tools.
            for shared in ["libcef.dll", "chrome_elf.dll", "resources.pak", "agentmux-portable.marker"] {
                std::fs::write(dir.join(f).join(shared), b"x").unwrap();
            }
            std::fs::create_dir_all(dir.join(f).join("tools")).unwrap();
        }
        dir
    }

    #[test]
    fn version_folders_are_pruned_by_the_same_rule_as_files() {
        let dir = install_with(&[], &["0.60.9", "0.60.10", "0.60.27", "0.60.28", "0.61.0"]);
        let stale: Vec<String> = stale_folders(&dir, "0.60.28", 1).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        let mut stale = stale;
        stale.sort();
        // 0.60.27 stays (the way back), the running and newer folders stay, numbers not strings.
        assert_eq!(stale, ["0.60.10", "0.60.9"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_way_back_is_counted_across_flat_files_and_folders() {
        // A migrated install: the previous version is still flat, the one before it a folder.
        let dir = install_with(&["agentmux-0.60.27.exe", "agentmux-srv-0.60.27-windows.x64.exe"], &["0.60.26", "0.60.28"]);
        assert!(stale_files(&dir, "0.60.28", 1).is_empty(), "the flat 0.60.27 is the way back");
        assert_eq!(stale_folders(&dir, "0.60.28", 1).len(), 1, "the folder of 0.60.26 goes");
        // Once the previous version is a folder, the flat files are the stale ones.
        let both = install_with(&["agentmux-0.60.26.exe"], &["0.60.27", "0.60.28"]);
        assert_eq!(names(stale_files(&both, "0.60.28", 1)), ["agentmux-0.60.26.exe"]);
        assert!(stale_folders(&both, "0.60.28", 1).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&both);
    }

    #[test]
    fn prune_removes_stale_folders_and_counts_them() {
        let dir = install_with(&[], &["0.60.20", "0.60.27", "0.60.28"]);
        let done = prune(&dir, "0.60.28", 1);
        assert_eq!((done.removed, done.skipped), (1, 0));
        assert!(done.bytes >= 2);
        assert!(!dir.join("0.60.20").exists() && !dir.join("0.60.20.pruning").exists());
        assert!(dir.join("0.60.27").join("libcef.dll").is_file() && dir.join("0.60.28").join("libcef.dll").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_flat_shared_files_stay_until_no_flat_versioned_file_is_left() {
        let shared = ["libcef.dll", "chrome_elf.dll", "agentmux-portable.marker", "resources.pak"];
        // This version has its folder but a flat versioned file is left: nothing flat is named.
        let dir = install_with(&["agentmux-0.60.27.exe", "libcef.dll", "resources.pak"], &["0.60.28"]);
        assert!(legacy_shared(&dir, "0.60.28").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
        // No flat versioned file left: every flat shared entry is named, the version folders are not.
        let dir = install_with(&shared, &["0.60.27", "0.60.28"]);
        std::fs::create_dir_all(dir.join("frontend")).unwrap();
        std::fs::create_dir_all(dir.join("tools")).unwrap();
        // An entry the version folder does not carry is not named, whatever it is.
        std::fs::write(dir.join("notes.txt"), b"mine").unwrap();
        assert_eq!(names(legacy_shared(&dir, "0.60.28")), ["agentmux-portable.marker", "chrome_elf.dll", "frontend", "libcef.dll", "resources.pak", "tools"]);
        // The link setup leaves at the flat path for an old launcher's check (its version has a folder) holds nothing back.
        std::fs::write(dir.join("agentmux-0.60.28.exe"), b"x").unwrap();
        assert!(legacy_shared(&dir, "0.60.28").iter().any(|p| p.ends_with("libcef.dll")), "the transition link is not a flat version");
        std::fs::remove_file(dir.join("agentmux-0.60.28.exe")).unwrap();
        // This version has no folder yet (a flat install, or the setup is not done): nothing is named.
        let flat = runtime_with(&["libcef.dll"]);
        assert!(legacy_shared(&flat, "0.60.28").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&flat);
    }

    #[test]
    fn prune_finishes_the_migration_by_removing_the_flat_shared_files() {
        let dir = install_with(&["libcef.dll", "agentmux-0.60.26.exe", "agentmux-portable.marker"], &["0.60.27", "0.60.28"]);
        let done = prune(&dir, "0.60.28", 1);
        assert_eq!(done.skipped, 0);
        let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["0.60.27", "0.60.28"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A folder that a running version uses cannot be renamed aside: it stays whole.
    #[cfg(windows)]
    #[test]
    fn a_folder_with_a_running_program_is_left_whole() {
        let dir = install_with(&[], &["0.60.20", "0.60.28"]);
        let running_copy = dir.join("0.60.20").join("agentmux-0.60.20.exe");
        std::fs::copy(Path::new(&std::env::var("SystemRoot").unwrap()).join("System32").join("PING.EXE"), &running_copy).unwrap();
        let mut child = std::process::Command::new(&running_copy).args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let done = prune(&dir, "0.60.28", 0);
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!((done.removed, done.skipped), (0, 1));
        assert!(dir.join("0.60.20").join("libcef.dll").is_file(), "a folder in use is not half removed");
        assert!(running_copy.is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn launchers_set_aside_are_removed_and_nothing_else_is() {
        let dir = runtime_with(&["agentmux.exe", "agentmux.exe.old-0.60.87", "agentmux.exe.old-0.60.85-1", "agentmux.ico", "unins000.exe"]);
        std::fs::create_dir_all(dir.join("agentmux.exe.old-folder")).unwrap();
        assert_eq!(remove_old_launchers(&dir), 2);
        let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["agentmux.exe", "agentmux.exe.old-folder", "agentmux.ico", "unins000.exe"]);
        assert_eq!(remove_old_launchers(&dir.join("missing")), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn versions_root(names: &[&str]) -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let base = std::env::temp_dir().join(format!(
            "amux-versions-{}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed),
            names.join("-")
        ));
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("versions");
        std::fs::create_dir_all(&dir).unwrap();
        for name in names {
            std::fs::create_dir_all(dir.join(name)).unwrap();
        }
        dir
    }

    #[test]
    fn the_installer_for_the_running_version_is_removed_from_an_older_folder() {
        let root = versions_root(&["0.60.51", "0.60.52"]);
        let updates = root.join("0.60.51").join("data").join("updates").join("0.60.52");
        std::fs::create_dir_all(&updates).unwrap();
        std::fs::write(updates.join("AgentMux-0.60.52-x64-setup.exe"), b"installer").unwrap();
        let done = prune_installers(&root, "0.60.52", &std::env::temp_dir().join("amux-running"));
        assert!(root.join("0.60.51").is_dir(), "the way back stays");
        assert!(!root.join("0.60.51").join("data").join("updates").join("0.60.52").exists(), "the installer is gone");
        assert_eq!(done, InstallersRemoved { removed: 1, bytes: 9 });
        let _ = std::fs::remove_dir_all(root.parent().unwrap());
    }

    #[test]
    fn the_running_version_and_non_version_names_are_not_touched() {
        let root = versions_root(&["0.60.52", "corp-read"]);
        let installer = root.join("0.60.52").join("data").join("updates").join("0.60.52");
        std::fs::create_dir_all(&installer).unwrap();
        std::fs::write(installer.join("AgentMux-0.60.52-x64-setup.exe"), b"x").unwrap();
        let done = prune_installers(&root, "0.60.52", &std::env::temp_dir().join("amux-running"));
        assert_eq!(done.removed, 0, "the running version's own folder is not an older one");
        assert!(installer.exists());
        assert!(root.join("corp-read").is_dir());
        let _ = std::fs::remove_dir_all(root.parent().unwrap());
    }

    #[test]
    fn an_installer_folder_that_holds_the_running_install_is_kept() {
        let root = versions_root(&["0.60.51", "0.60.52"]);
        let installer_dir = root.join("0.60.51").join("data").join("updates").join("0.60.52");
        std::fs::create_dir_all(installer_dir.join("runtime")).unwrap();
        std::fs::write(installer_dir.join("AgentMux-0.60.52-x64-setup.exe"), b"installer").unwrap();
        std::fs::write(installer_dir.join("runtime").join("agentmux.exe"), b"running").unwrap();
        // An older portable/AppImage upgrade unpacked the app inside this folder; the running
        // exe dir is under it, so nothing there may be removed.
        let exe_dir = installer_dir.join("runtime");
        let done = prune_installers(&root, "0.60.52", &exe_dir);
        assert_eq!(done, InstallersRemoved::default());
        assert!(installer_dir.join("AgentMux-0.60.52-x64-setup.exe").exists());
        assert!(exe_dir.join("agentmux.exe").exists());
        let _ = std::fs::remove_dir_all(root.parent().unwrap());
    }

    #[test]
    fn a_layout_that_is_not_a_versions_folder_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("amux-not-versions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let installer = dir.join("0.60.51").join("data").join("updates").join("0.60.52");
        std::fs::create_dir_all(&installer).unwrap();
        std::fs::write(installer.join("AgentMux-0.60.52-x64-setup.exe"), b"installer").unwrap();
        assert_eq!(prune_installers(&dir, "0.60.52", &std::env::temp_dir().join("amux-running")), InstallersRemoved::default());
        assert!(installer.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

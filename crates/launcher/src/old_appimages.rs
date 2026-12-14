// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The older AppImages of a Linux AppImage install, and the launchers made for them.
//!
//! An in-app upgrade puts the next `AgentMux_<v>_amd64.AppImage` beside the running one and never takes the
//! old one away; AppImageLauncher then makes a menu entry and icons for every AppImage in the folder. A
//! machine that upgraded for months held dozens of 150 MB files, a launcher for each, and a stale shortcut
//! that still started an old version.
//!
//! Once this version has run for [`HEALTHY_AFTER`] (it came up and stayed up, so the way back is no longer
//! needed), the launcher removes every older AppImage of this install: the file, the channel record beside
//! it, and the AppImageLauncher / AgentMux menu entries (and their icons) that started it. What stays is the
//! running file and its own entry, so the menu lists AgentMux once.
//!
//! Only files named like the release's AppImage, only older than the running version (compared as numbers),
//! only in the running AppImage's own folder, and only of the same data channel: an AppImage recorded for
//! another channel is another instance's, and stays. A file something still runs from (an older version
//! that agents are still on) is skipped, and the next start tries again. An entry is removed only when its
//! `Exec=` names a removed file, or an AgentMux AppImage of that folder that is already gone.

use crate::old_versions::{parse_version, Version, HEALTHY_AFTER};
use std::path::{Path, PathBuf};

/// What a prune did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    /// AppImages removed.
    pub files: usize,
    pub bytes: u64,
    /// Menu entries removed.
    pub launchers: usize,
    /// Icon files removed.
    pub icons: usize,
    /// AppImages kept because something still runs from them.
    pub in_use: usize,
}

/// The version in an AppImage's file name: `AgentMux_<v>_amd64.AppImage`, srv's copy
/// `AgentMux_<v>_amd64-<n>.AppImage` beside one recorded for another channel, and either with the hash
/// suffix AppImageLauncher gives a file it integrates (`AgentMux_<v>_amd64_9f8e7d.AppImage`). `None` for any
/// other name.
pub(crate) fn appimage_version(name: &str) -> Option<Version> {
    let rest = name.strip_prefix("AgentMux_")?.strip_suffix(".AppImage")?;
    let (version, tail) = rest.split_once("_amd64")?;
    let tail = match tail.strip_prefix('-') {
        Some(copy) => match copy.bytes().take_while(u8::is_ascii_digit).count() {
            0 => return None,
            digits => &copy[digits..],
        },
        None => tail,
    };
    let integrated = |hash: &str| (1..=64).contains(&hash.len()) && hash.bytes().all(|b| b.is_ascii_hexdigit());
    (tail.is_empty() || tail.strip_prefix('_').is_some_and(integrated)).then(|| parse_version(version)).flatten()
}

/// The data channel recorded for an AppImage: beside it (`<file>.agentmux-channel`), else, for a file that
/// was moved or renamed (AppImageLauncher's integration does both) before its own record was repaired, the
/// one the account-wide `record` keeps for that same file.
fn recorded_channel(appimage: &Path, record: Option<&Path>) -> Option<String> {
    let beside = agentmux_common::runtime_mode::appimage_channel_file(appimage);
    let beside = std::fs::read_to_string(beside).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    beside.or_else(|| agentmux_common::appimage_record::lookup(record?, appimage).map(|f| f.channel))
}

/// The AppImages beside `running` that this prune may remove: older than `running_version`, of the same
/// channel, never `running` itself.
pub(crate) fn stale_appimages(running: &Path, running_version: &str, record: Option<&Path>) -> Vec<PathBuf> {
    let (Some(dir), Some(running_version)) = (running.parent(), parse_version(running_version)) else { return Vec::new() };
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let channel = recorded_channel(running, record);
    let mut found: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| e.path() != running)
        .filter(|e| appimage_version(&e.file_name().to_string_lossy()).is_some_and(|v| v < running_version))
        .map(|e| e.path())
        .filter(|p| recorded_channel(p, record) == channel)
        .collect();
    found.sort();
    found
}

/// Whether a process runs from `appimage`: its own executable (the runtime that holds the mount), or
/// `APPIMAGE=` in its environment (what an agent's shell inherits from the version it was started in).
/// `proc` is `/proc`; a process that can't be read is not counted.
pub(crate) fn in_use(proc: &Path, appimage: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(proc) else { return false };
    let wanted = appimage.as_os_str().as_encoded_bytes();
    entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()))
        .any(|e| {
            let dir = e.path();
            std::fs::read_link(dir.join("exe")).is_ok_and(|exe| exe == appimage)
                || std::fs::read(dir.join("environ")).is_ok_and(|env| {
                    env.split(|b| *b == 0).any(|var| var.strip_prefix(b"APPIMAGE=").is_some_and(|v| v == wanted))
                })
        })
}

/// The program a desktop entry starts: the first word of its `Exec=`, with the entry's quoting undone.
fn exec_target(entry: &str) -> Option<PathBuf> {
    let line = entry.lines().find_map(|l| l.strip_prefix("Exec="))?.trim_start();
    let mut out = String::new();
    let mut chars = line.chars().peekable();
    let quoted = chars.next_if_eq(&'"').is_some();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.extend(chars.next()),
            '"' if quoted => break,
            ' ' if !quoted => break,
            c => out.push(c),
        }
    }
    (out.starts_with('/')).then(|| PathBuf::from(out))
}

/// The icon name a desktop entry asks for, when it is one AppImageLauncher made (`appimagekit_<hash>_<name>`).
fn appimagekit_icon(entry: &str) -> Option<String> {
    let icon = entry.lines().find_map(|l| l.strip_prefix("Icon="))?.trim();
    icon.starts_with("appimagekit_").then(|| icon.to_string())
}

/// Whether the entry at `target` is one to remove: it starts a removed file, or an AgentMux AppImage of
/// `dir` that is gone already (what an earlier manual clean-up left behind).
fn is_stale_launcher(target: &Path, gone: &[PathBuf], dir: &Path) -> bool {
    gone.iter().any(|g| g == target)
        || (target.parent() == Some(dir)
            && target.file_name().is_some_and(|n| appimage_version(&n.to_string_lossy()).is_some())
            && !target.exists())
}

/// Remove the menu entries in `apps_dir` that start a removed AppImage, and the AppImageLauncher icons
/// they name in `icons_root`'s `hicolor/*/apps/`. Returns (entries, icon files).
pub(crate) fn remove_launchers(apps_dir: &Path, icons_root: &Path, gone: &[PathBuf], dir: &Path) -> (usize, usize) {
    let Ok(entries) = std::fs::read_dir(apps_dir) else { return (0, 0) };
    let (mut launchers, mut icons) = (0, 0);
    for entry in entries.filter_map(|e| e.ok()) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let ours = (name.starts_with("appimagekit_") || name.starts_with("agentmux-")) && name.ends_with(".desktop");
        let Some(text) = ours.then(|| std::fs::read_to_string(entry.path()).ok()).flatten() else { continue };
        if !exec_target(&text).is_some_and(|t| is_stale_launcher(&t, gone, dir)) {
            continue;
        }
        if std::fs::remove_file(entry.path()).is_ok() {
            launchers += 1;
            icons += appimagekit_icon(&text).map_or(0, |icon| remove_icons(icons_root, &icon));
        }
    }
    (launchers, icons)
}

/// Remove the files of icon `name` from every size folder of the `hicolor` theme in `icons_root`.
fn remove_icons(icons_root: &Path, name: &str) -> usize {
    let Ok(sizes) = std::fs::read_dir(icons_root.join("hicolor")) else { return 0 };
    let mut removed = 0;
    for size in sizes.filter_map(|e| e.ok()) {
        for ext in ["png", "svg", "xpm"] {
            if std::fs::remove_file(size.path().join("apps").join(format!("{name}.{ext}"))).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

/// Remove the older AppImages beside `running` ([`stale_appimages`]) that no process runs from, with their
/// channel records, and the menu entries and icons that started them. A `running` that is not a file
/// removes nothing.
pub fn prune(running: &Path, running_version: &str, proc: &Path, dirs: (&Path, &Path), record: Option<&Path>) -> Pruned {
    let (apps_dir, icons_root) = dirs;
    let mut done = Pruned::default();
    let Some(dir) = running.parent().filter(|_| running.is_file()) else { return done };
    let mut gone = Vec::new();
    for old in stale_appimages(running, running_version, record) {
        if in_use(proc, &old) {
            done.in_use += 1;
            continue;
        }
        let size = std::fs::metadata(&old).map(|m| m.len()).unwrap_or(0);
        if std::fs::remove_file(&old).is_ok() {
            let _ = std::fs::remove_file(agentmux_common::runtime_mode::appimage_channel_file(&old));
            done.files += 1;
            done.bytes += size;
            gone.push(old);
        }
    }
    // Also when no file went this time: entries left by an earlier clean-up.
    let (launchers, icons) = remove_launchers(apps_dir, icons_root, &gone, dir);
    done.launchers = launchers;
    done.icons = icons;
    done
}

/// `$XDG_DATA_HOME`, or `~/.local/share`.
fn data_home() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").filter(|v| !v.is_empty()).map(|h| PathBuf::from(h).join(".local/share")))
}

/// Prune after `delay`, on its own thread (named `old-appimages`), and log what it did.
fn spawn_prune(
    delay: std::time::Duration,
    running: PathBuf,
    running_version: &'static str,
    dirs: (PathBuf, PathBuf),
) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new().name("old-appimages".into()).spawn(move || {
        std::thread::sleep(delay);
        let (apps_dir, icons_root) = dirs;
        let record = agentmux_common::appimage_record::record_path();
        let done = prune(&running, running_version, Path::new("/proc"), (&apps_dir, &icons_root), record.as_deref());
        if done != Pruned::default() {
            crate::logging::log(&format!(
                "old AppImages: removed {} files ({} MB), {} menu entries, {} icons; {} still in use",
                done.files,
                done.bytes / 1_000_000,
                done.launchers,
                done.icons,
                done.in_use
            ));
        }
    })
}

/// Prune the AppImages of this install, once this launcher has been up for [`HEALTHY_AFTER`], on its own
/// thread. Does nothing unless this launcher runs from an AppImage.
pub fn prune_when_healthy(running_version: &'static str) {
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(running) = agentmux_common::runtime_mode::running_appimage(&exe) else { return };
    let Some(data) = data_home() else { return };
    let _ = spawn_prune(HEALTHY_AFTER, running, running_version, (data.join("applications"), data.join("icons")));
}

// The tests build Linux paths and menu entries, and the clean-up only runs on Linux.
#[cfg(all(test, target_os = "linux"))]
mod tests;

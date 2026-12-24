// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A new version starts with the browser profile of the version before it
//! (`docs/specs/SPEC_UPGRADE_FOR_USERS_AND_AGENTS_2026_10_15.md` §6.3).
//!
//! CEF's cache folder is per version (`channels/<ch>/versions/<v>/cef-cache`),
//! like the databases srv carries forward (`srv/src/migrations/carry_forward.rs`),
//! and it holds what browser panes are signed in with: the Personal profile's
//! cookies, local storage and IndexedDB, and each named profile
//! (`profile-<id>`, `identity.rs`), plus the app UI's own
//! `localStorage`. Without this, every upgrade signed every browser pane out
//! of every site.
//!
//! On a version's first start (no `Local State` in its cache yet), before
//! CEF opens the folder, those are copied from the older version in the same
//! channel that ran last (after a rollback that is not the highest one), else
//! from the newest older one. Each profile's per-site zoom levels come too:
//! Chromium stores them in `Preferences` under `partition.per_host_zoom_levels`,
//! and only that part of the file is carried, not the other preferences.
//! `Local State` comes too: it holds the key the cookies are encrypted with
//! (`os_crypt`), without which the copies can't be read.
//! Copied, not moved, so the older version still works for a rollback, and
//! only forward: Chromium refuses a profile a newer Chromium wrote. The caches
//! that rebuild themselves (HTTP, code, GPU, shader) aren't copied. Nothing is
//! copied from a version that is still running (its cookie and LevelDB files
//! change under the copy); an item that fails to copy is removed and logged,
//! and starts fresh, as before.

use std::path::{Path, PathBuf};

/// What a profile keeps that is worth carrying: sign-ins and site data. The cookies are under `Network` on Windows, and in the
/// profile folder itself (`Cookies`, with its journal) on macOS and Linux.
const PROFILE_ITEMS: [&str; 6] = ["Network", "Cookies", "Cookies-journal", "Local Storage", "IndexedDB", "Login Data"];
/// Folders that rebuild themselves, left out wherever they are.
const SKIPPED: [&str; 8] = ["Cache", "Code Cache", "GPUCache", "DawnCache", "DawnGraphiteCache", "DawnWebGPUCache", "GrShaderCache", "ShaderCache"];
/// The file that marks a cache folder as used, and holds the cookie key.
const LOCAL_STATE: &str = "Local State";

/// Whether the CEF that owns `cache` is running: Chromium holds `lockfile`
/// open, unshared, on Windows. Elsewhere it keeps a `SingletonLock` link that a
/// quit by an in-app upgrade can leave behind, so what the link says is checked.
fn in_use(cache: &Path) -> bool {
    #[cfg(windows)]
    {
        let lock = cache.join("lockfile");
        lock.exists() && std::fs::OpenOptions::new().read(true).write(true).open(&lock).is_err()
    }
    #[cfg(not(windows))]
    {
        lock_is_live(&cache.join("SingletonLock"))
    }
}

/// Whether the `SingletonLock` at `lock` belongs to a running Chromium: the link's target is `<host>-<pid>`, and it is live only
/// when the host is this one and the process is there. A lock that cannot be read that way counts as live.
#[cfg(unix)]
fn lock_is_live(lock: &Path) -> bool {
    if lock.symlink_metadata().is_err() {
        return false;
    }
    let Ok(target) = std::fs::read_link(lock) else { return true };
    let Some((host, pid)) = target.to_str().and_then(|t| t.rsplit_once('-')) else { return true };
    let Ok(pid) = pid.parse::<libc::pid_t>() else { return true };
    if this_host().is_some_and(|here| here != host) {
        return false;
    }
    // Signal 0 sends nothing: it only says whether the process is there (another user's answers "not permitted").
    pid > 0 && (unsafe { libc::kill(pid, 0) } == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
}

/// This computer's host name, as Chromium writes it into the lock.
#[cfg(unix)]
fn this_host() -> Option<String> {
    let mut buf = [0u8; 256];
    if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
        return None;
    }
    let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
    String::from_utf8(buf[..end].to_vec()).ok()
}

/// `major.minor.patch` of a version directory's name.
fn version_core(name: &str) -> Option<(u64, u64, u64)> {
    let core = name.trim().trim_start_matches('v').split(['+', '-']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    let v = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(v)
}

/// The version that ran in the channel folder `channel` before `current`, as srv's start record has it. srv may or may
/// not have recorded this start yet: a record that already names `current` says what it was upgraded from.
fn last_ran_before(channel: &Path, current: (u64, u64, u64)) -> Option<(u64, u64, u64)> {
    let bytes = std::fs::read(channel.join(agentmux_common::data_paths::LAST_VERSION_FILE)).ok()?;
    let record: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let named = |key: &str| record.get(key).and_then(|v| v.as_str()).and_then(version_core);
    named("version").filter(|v| *v != current).or_else(|| named("upgraded_from"))
}

/// The `cef-cache` to carry into the one `cache_dir` belongs to (`versions/<v>/cef-cache`): that of the older version
/// that ran last, else of the newest older one that has been used.
fn previous_cache(cache_dir: &Path) -> Option<PathBuf> {
    let version_dir = cache_dir.parent()?;
    let current = version_core(version_dir.file_name()?.to_str()?)?;
    let versions_dir = version_dir.parent()?;
    let last = versions_dir.parent().and_then(|channel| last_ran_before(channel, current));
    std::fs::read_dir(versions_dir)
        .ok()?
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let v = version_core(e.file_name().to_str()?)?;
            let cache = e.path().join("cef-cache");
            (v < current && cache.join(LOCAL_STATE).is_file()).then_some((v, cache))
        })
        .max_by_key(|(v, _)| (Some(*v) == last, *v))
        .map(|(_, cache)| cache)
}

/// Copy `src` to `dst`, a folder with everything under it but [`SKIPPED`].
fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<u64> {
    if src.is_file() {
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        return std::fs::copy(src, dst);
    }
    std::fs::create_dir_all(dst)?;
    let mut bytes = 0;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if SKIPPED.iter().any(|s| name == *s) || entry.file_name().to_string_lossy().ends_with("LOCK") {
            continue;
        }
        bytes += copy_tree(&entry.path(), &dst.join(&name))?;
    }
    Ok(bytes)
}

/// Carry only a profile's per-site zoom levels from its old `Preferences` into the new profile's, leaving
/// every other preference behind. Returns the bytes written, or 0 when there was nothing to carry.
fn copy_zoom_levels(from_profile: &Path, to_profile: &Path) -> std::io::Result<u64> {
    let src = from_profile.join("Preferences");
    let old: serde_json::Value = match std::fs::read(&src) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(e) => {
                tracing::warn!(error = %e, path = %src.display(), "profile carry: ignored an unreadable Preferences file");
                return Ok(0);
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let Some(zoom) = old.get("partition").and_then(|p| p.get("per_host_zoom_levels")) else {
        return Ok(0);
    };
    if !zoom.as_object().is_some_and(|m| !m.is_empty()) {
        return Ok(0);
    }
    let dst = to_profile.join("Preferences");
    let mut target = if dst.exists() {
        let bytes = std::fs::read(&dst)?;
        match serde_json::from_slice::<serde_json::Value>(&bytes) {
            Ok(value) if value.is_object() => value,
            _ => {
                tracing::warn!(path = %dst.display(), "profile carry: left the new Preferences alone; it is not readable");
                return Ok(0);
            }
        }
    } else {
        serde_json::json!({})
    };
    let root = target.as_object_mut().expect("checked an object");
    let partition = root.entry("partition").or_insert_with(|| serde_json::json!({}));
    if !partition.is_object() {
        *partition = serde_json::json!({});
    }
    partition
        .as_object_mut()
        .expect("checked an object")
        .insert("per_host_zoom_levels".to_string(), zoom.clone());
    let text = serde_json::to_vec(&target).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    std::fs::create_dir_all(to_profile)?;
    std::fs::write(&dst, &text)?;
    Ok(text.len() as u64)
}

/// The profiles under a cache folder: `Default` and each `profile-<id>`.
fn profiles(cache: &Path) -> Vec<String> {
    let mut out = vec!["Default".to_string()];
    if let Ok(entries) = std::fs::read_dir(cache) {
        out.extend(
            entries
                .filter_map(|e| e.ok())
                .filter(|e| e.path().is_dir())
                .filter_map(|e| e.file_name().to_str().map(str::to_string))
                .filter(|n| n.starts_with("profile-")),
        );
    }
    out
}

/// The host's CEF cache folder, about to be opened: log it, and on a
/// version's first start carry the previous version's profiles into it.
pub fn prepare(cache_dir: &Path) {
    tracing::info!("CEF cache dir: {}", cache_dir.display());
    from_previous_version(cache_dir);
}

/// On the first start of the version `cache_dir` belongs to, copy the
/// browser profiles of the older version [`previous_cache`] picks. Returns the
/// cache copied from, or `None` when there was nothing to do.
pub fn from_previous_version(cache_dir: &Path) -> Option<PathBuf> {
    if cache_dir.join(LOCAL_STATE).exists() {
        return None;
    }
    let from = previous_cache(cache_dir)?;
    if in_use(&from) {
        tracing::warn!(from = %from.display(), "profile carry: the previous version is still running; browser panes start signed out");
        return None;
    }
    if let Err(e) = std::fs::create_dir_all(cache_dir) {
        tracing::warn!(error = %e, "profile carry: can't create {}", cache_dir.display());
        return None;
    }
    let mut copied = 0u64;
    for profile in profiles(&from) {
        for item in PROFILE_ITEMS {
            let src = from.join(&profile).join(item);
            if !src.exists() {
                continue;
            }
            let dst = cache_dir.join(&profile).join(item);
            match copy_tree(&src, &dst) {
                Ok(n) => copied += n,
                Err(e) => {
                    // Half a database is worse than none: it starts fresh.
                    let _ = if dst.is_dir() { std::fs::remove_dir_all(&dst) } else { std::fs::remove_file(&dst) };
                    tracing::warn!(error = %e, "profile carry: left out {}", src.display());
                }
            }
        }
        match copy_zoom_levels(&from.join(&profile), &cache_dir.join(&profile)) {
            Ok(n) => copied += n,
            Err(e) => tracing::warn!(error = %e, profile = %profile, "profile carry: left out the site zoom levels"),
        }
    }
    // Last, and whole or not at all (a copy, then a rename): its presence
    // marks this cache as used, so a copy cut short is tried again on the
    // next start.
    let partial = cache_dir.join("Local State.carrying");
    let placed = std::fs::copy(from.join(LOCAL_STATE), &partial)
        .and_then(|_| std::fs::rename(&partial, cache_dir.join(LOCAL_STATE)));
    if let Err(e) = placed {
        let _ = std::fs::remove_file(&partial);
        tracing::warn!(error = %e, "profile carry: couldn't copy Local State; the copied sign-ins won't open");
        return None;
    }
    tracing::info!(from = %from.display(), bytes = copied, "profile carry: browser profiles carried from the previous version");
    Some(from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// A version's used cache: Local State, a Personal profile with cookies,
    /// local storage and an HTTP cache, and a named profile.
    fn used_cache(versions: &Path, version: &str, marker: &str) -> PathBuf {
        let cache = versions.join(version).join("cef-cache");
        file(&cache.join(LOCAL_STATE), &format!("key {marker}"));
        file(&cache.join("Default").join("Network").join("Cookies"), &format!("cookies {marker}"));
        // Where macOS and Linux keep them.
        file(&cache.join("Default").join("Cookies"), &format!("unix cookies {marker}"));
        file(&cache.join("Default").join("Cookies-journal"), "");
        file(&cache.join("profile-work").join("Cookies"), &format!("unix work {marker}"));
        file(&cache.join("Default").join("Local Storage").join("leveldb").join("000003.log"), marker);
        file(&cache.join("Default").join("Local Storage").join("leveldb").join("LOCK"), "");
        file(&cache.join("Default").join("Cache").join("Cache_Data").join("data_0"), "big");
        file(&cache.join("profile-work").join("Network").join("Cookies"), &format!("work {marker}"));
        file(&cache.join("profile-work").join("Code Cache").join("js").join("x"), "big");
        cache
    }

    #[test]
    fn a_new_version_starts_signed_in_where_the_last_one_was() {
        let root = tempfile::tempdir().unwrap();
        let versions = root.path().join("versions");
        used_cache(&versions, "0.59.30", "30");
        used_cache(&versions, "0.59.31", "31");
        let new = versions.join("0.59.32").join("cef-cache");

        let from = from_previous_version(&new).unwrap();
        assert!(from.ends_with("0.59.31/cef-cache") || from.ends_with(r"0.59.31\cef-cache"), "{}", from.display());
        let read = |p: &[&str]| std::fs::read_to_string(p.iter().fold(new.clone(), |acc, s| acc.join(s))).unwrap();
        assert_eq!(read(&[LOCAL_STATE]), "key 31", "the cookie key comes with the cookies");
        assert_eq!(read(&["Default", "Network", "Cookies"]), "cookies 31");
        assert_eq!(read(&["Default", "Local Storage", "leveldb", "000003.log"]), "31");
        assert_eq!(read(&["profile-work", "Network", "Cookies"]), "work 31");
        assert_eq!(read(&["Default", "Cookies"]), "unix cookies 31");
        assert!(new.join("Default").join("Cookies-journal").exists());
        assert_eq!(read(&["profile-work", "Cookies"]), "unix work 31");
        // Caches that rebuild themselves and lock files stay behind.
        assert!(!new.join("Default").join("Cache").exists());
        assert!(!new.join("profile-work").join("Code Cache").exists());
        assert!(!new.join("Default").join("Local Storage").join("leveldb").join("LOCK").exists());
        // The older version keeps its own.
        assert!(versions.join("0.59.31").join("cef-cache").join("Default").join("Network").join("Cookies").exists());
        // Once used, never again.
        assert_eq!(from_previous_version(&new), None);
    }

    #[test]
    fn after_a_rollback_the_profiles_come_from_the_version_that_ran_last() {
        // The record as srv leaves it before this start is recorded, and after.
        for record in [r#"{"version":"0.59.30","at":1}"#, r#"{"version":"0.59.32","at":2,"upgraded_from":"0.59.30"}"#] {
            let root = tempfile::tempdir().unwrap();
            let versions = root.path().join("versions");
            used_cache(&versions, "0.59.30", "30");
            used_cache(&versions, "0.59.31", "31");
            file(&root.path().join(agentmux_common::data_paths::LAST_VERSION_FILE), record);
            let new = versions.join("0.59.32").join("cef-cache");
            assert!(from_previous_version(&new).is_some(), "{record}");
            assert_eq!(std::fs::read_to_string(new.join(LOCAL_STATE)).unwrap(), "key 30", "{record}");
        }
    }

    #[test]
    fn when_the_version_that_ran_last_has_no_browser_profile_the_newest_older_one_is_used() {
        let root = tempfile::tempdir().unwrap();
        let versions = root.path().join("versions");
        used_cache(&versions, "0.59.31", "31");
        // 0.59.30 ran last, and never opened a browser pane.
        file(&root.path().join(agentmux_common::data_paths::LAST_VERSION_FILE), r#"{"version":"0.59.30","at":1}"#);
        let new = versions.join("0.59.32").join("cef-cache");
        let from = from_previous_version(&new).unwrap();
        assert!(from.parent().unwrap().ends_with("0.59.31"), "{}", from.display());
    }

    #[test]
    fn a_used_profiles_site_zoom_is_carried_without_other_preferences() {
        let root = tempfile::tempdir().unwrap();
        let versions = root.path().join("versions");
        let old = used_cache(&versions, "0.59.31", "31");
        let old_zoom = serde_json::json!({
            "0": { "example.com": 1.25, "https://docs.example.com": 0.8 }
        });
        let old_prefs = serde_json::json!({
            "homepage": "https://old.example/",
            "partition": {
                "per_host_zoom_levels": old_zoom.clone(),
                "other": {"keep": true}
            }
        });
        file(&old.join("Default").join("Preferences"), &old_prefs.to_string());
        let work_zoom = serde_json::json!({
            "0": { "work.example": 1.5 }
        });
        file(
            &old.join("profile-work").join("Preferences"),
            &serde_json::json!({"partition": {"per_host_zoom_levels": work_zoom.clone()}}).to_string(),
        );
        let new = versions.join("0.59.32").join("cef-cache");
        assert!(from_previous_version(&new).is_some());

        let read_json = |path: &Path| -> serde_json::Value {
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
        };
        let prefs = read_json(&new.join("Default").join("Preferences"));
        assert_eq!(prefs["partition"]["per_host_zoom_levels"], old_zoom);
        assert!(prefs.get("homepage").is_none(), "only the site zoom is carried, not other preferences");
        assert_eq!(prefs["partition"].as_object().unwrap().len(), 1);
        assert_eq!(
            read_json(&new.join("profile-work").join("Preferences"))["partition"]["per_host_zoom_levels"],
            work_zoom
        );
    }

    #[test]
    fn nothing_is_copied_without_an_older_used_version() {
        let root = tempfile::tempdir().unwrap();
        let versions = root.path().join("versions");
        // Only a newer one (a downgrade): Chromium refuses its profile.
        used_cache(&versions, "0.59.33", "33");
        // An older one never started: no Local State.
        std::fs::create_dir_all(versions.join("0.59.20").join("cef-cache").join("Default")).unwrap();
        let new = versions.join("0.59.32").join("cef-cache");
        assert_eq!(from_previous_version(&new), None);
        assert!(!new.join(LOCAL_STATE).exists());
        // A dev build's cache isn't under a version folder at all.
        assert_eq!(from_previous_version(&root.path().join("dev").join("cef-cache")), None);
    }

    #[test]
    fn nothing_is_copied_from_a_version_still_running() {
        let root = tempfile::tempdir().unwrap();
        let versions = root.path().join("versions");
        let old = used_cache(&versions, "0.59.31", "31");
        let new = versions.join("0.59.32").join("cef-cache");
        #[cfg(windows)]
        let _held = {
            use std::os::windows::fs::OpenOptionsExt;
            // As Chromium holds it: open, shared with no one.
            std::fs::OpenOptions::new().read(true).write(true).create(true).share_mode(0).open(old.join("lockfile")).unwrap()
        };
        #[cfg(unix)]
        std::os::unix::fs::symlink(format!("{}-{}", this_host().unwrap(), std::process::id()), old.join("SingletonLock")).unwrap();
        assert_eq!(from_previous_version(&new), None);
        assert!(!new.join(LOCAL_STATE).exists() && !new.join("Default").exists());
    }

    /// A version quit by an in-app upgrade can leave its lock behind, naming a process that is gone, or another computer.
    #[cfg(unix)]
    #[test]
    fn a_lock_left_by_a_process_that_is_gone_does_not_stop_the_copy() {
        for target in [format!("{}-999999999", this_host().unwrap()), format!("elsewhere.invalid-{}", std::process::id())] {
            let root = tempfile::tempdir().unwrap();
            let versions = root.path().join("versions");
            let old = used_cache(&versions, "0.59.31", "31");
            std::os::unix::fs::symlink(&target, old.join("SingletonLock")).unwrap();
            let new = versions.join("0.59.32").join("cef-cache");
            assert!(from_previous_version(&new).is_some(), "{target}");
            assert!(new.join("Default").join("Cookies").exists(), "{target}");
            assert!(!new.join("SingletonLock").symlink_metadata().is_ok(), "the lock stays behind");
        }
    }
}

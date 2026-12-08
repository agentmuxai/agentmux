// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The PATH as it is now, not as it was when AgentMux started.
//!
//! A program started from the Dock, Finder, the Start menu or a service keeps the PATH it was given then. A tool the person
//! installs afterwards (Node from nodejs.org, Homebrew, nvm, a new shell profile) is in their login shell's PATH or in the
//! registry's, and is invisible to the running srv until it restarts. [`refresh_path`] reads them again; what it finds is
//! kept ([`refreshed_path`]) and is the PATH every program srv starts afterwards gets, and the one tools are looked up on
//! ([`effective_path`]). The process's own environment is never changed: other threads read it.
//!
//! It only adds. Every entry the process had stays, in its place; what is found is appended after them.

use std::sync::{Mutex, RwLock};
use std::time::{Duration, Instant};

/// The folders reads found, in the order found. Added to the process's PATH when asked for, so a PATH the process changes
/// later is still the base.
static ADDED: RwLock<Vec<String>> = RwLock::new(Vec::new());
static LAST_READ: Mutex<Option<Instant>> = Mutex::new(None);

/// Two reads closer than this are one: a panel asking for every tool in turn reads the shell once.
const MIN_GAP: Duration = Duration::from_secs(2);

const SEP: char = if cfg!(windows) { ';' } else { ':' };

/// What a read found that the PATH did not have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refreshed {
    /// The whole PATH from now on.
    pub path: String,
    /// The entries it added, in order.
    pub added: Vec<String>,
}

/// The process's PATH with the folders reads found added after it; `None` until a read has added one that the PATH still
/// lacks, and the process's own is what counts.
pub fn refreshed_path() -> Option<String> {
    let added = ADDED.read().unwrap_or_else(|e| e.into_inner()).clone();
    with_new_entries(&std::env::var("PATH").unwrap_or_default(), &added).map(|r| r.path)
}

/// The PATH to look tools up on and to start programs with: the last one a read found, else this process's.
pub fn effective_path() -> String {
    refreshed_path().unwrap_or_else(|| std::env::var("PATH").unwrap_or_default())
}

/// Read the login shell's PATH (Windows: the registry's) and the usual tool folders again, and keep what is new. Blocks for
/// as long as the shell takes (at most 2 s), so call it from a blocking thread. `None` when it read less than two seconds
/// ago (the answer of that read is already in [`effective_path`]) or found nothing new.
pub fn refresh_path() -> Option<Refreshed> {
    let mut last = LAST_READ.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|at| at.elapsed() < MIN_GAP) {
        return None;
    }
    let found = read_dirs();
    *last = Some(Instant::now());
    let result = with_new_entries(&effective_path(), &found);
    if let Some(r) = &result {
        ADDED.write().unwrap_or_else(|e| e.into_inner()).extend(r.added.iter().cloned());
    }
    result
}

/// `base` with the entries of `found` that it lacks appended; `None` when there are none.
pub fn with_new_entries(base: &str, found: &[String]) -> Option<Refreshed> {
    let key = |e: &str| {
        let e = e.trim().trim_matches('"').trim_end_matches(['/', '\\']);
        if cfg!(windows) { e.to_ascii_lowercase() } else { e.to_string() }
    };
    let mut seen: std::collections::HashSet<String> = base.split(SEP).filter(|e| !e.trim().is_empty()).map(key).collect();
    let added: Vec<String> = found.iter().map(|e| e.trim().trim_matches('"')).filter(|e| !e.is_empty() && seen.insert(key(e))).map(str::to_string).collect();
    if added.is_empty() {
        return None;
    }
    let mut path = base.trim_end_matches(SEP).to_string();
    for e in &added {
        if !path.is_empty() {
            path.push(SEP);
        }
        path.push_str(e);
    }
    Some(Refreshed { path, added })
}

#[cfg(unix)]
fn read_dirs() -> Vec<String> {
    crate::toolchain_path::login_and_known_dirs()
}

#[cfg(windows)]
fn read_dirs() -> Vec<String> {
    let vars = |name: &str| std::env::var(name).ok();
    let mut dirs: Vec<String> = Vec::new();
    // The machine's list, then the person's own: the order Windows itself builds a new program's PATH in.
    for (root, subkey) in [(registry::Root::Machine, r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment"), (registry::Root::User, "Environment")] {
        if let Some(value) = registry::read_path(root, subkey) {
            dirs.extend(value.split(';').map(|e| expand_vars(e, &vars)).filter(|e| !e.is_empty()));
        }
    }
    for known in [r"%ProgramFiles%\nodejs", r"%ProgramW6432%\nodejs", r"%LOCALAPPDATA%\Programs\nodejs", r"%APPDATA%\npm"] {
        let dir = expand_vars(known, &vars);
        if !dir.contains('%') && std::path::Path::new(&dir).is_dir() {
            dirs.push(dir);
        }
    }
    dirs
}

#[cfg(not(any(unix, windows)))]
fn read_dirs() -> Vec<String> {
    Vec::new()
}

/// `%NAME%` in `text` replaced by `vars(NAME)` (any case), as a registry value of the expandable kind says. A name nothing
/// answers for is left as it is.
pub fn expand_vars(text: &str, vars: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('%') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('%') {
            Some(close) if close > 0 => match vars(&after[..close]) {
                Some(value) => {
                    out.push_str(&value);
                    rest = &after[close + 1..];
                }
                None => {
                    out.push('%');
                    rest = after;
                }
            },
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(windows)]
mod registry {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE};

    #[derive(Clone, Copy)]
    pub(super) enum Root {
        Machine,
        User,
    }

    /// The `Path` value under `subkey`, as text (not expanded); `None` when it is not there or cannot be read.
    pub(super) fn read_path(root: Root, subkey: &str) -> Option<String> {
        let root: HKEY = match root {
            Root::Machine => HKEY_LOCAL_MACHINE,
            Root::User => HKEY_CURRENT_USER,
        };
        let subkey: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
        let name: Vec<u16> = "Path\0".encode_utf16().collect();
        // SAFETY: NUL-terminated names that outlive the calls, a buffer as long as the call asked for, and the key closed on
        // every path.
        unsafe {
            let mut key: HKEY = std::ptr::null_mut();
            if RegOpenKeyExW(root, subkey.as_ptr(), 0, KEY_QUERY_VALUE, &mut key) as u32 != ERROR_SUCCESS {
                return None;
            }
            let value = (|| {
                let (mut kind, mut bytes) = (0u32, 0u32);
                if RegQueryValueExW(key, name.as_ptr(), std::ptr::null(), &mut kind, std::ptr::null_mut(), &mut bytes) as u32 != ERROR_SUCCESS || bytes == 0 {
                    return None;
                }
                let mut buf: Vec<u16> = vec![0u16; (bytes as usize).div_ceil(2)];
                if RegQueryValueExW(key, name.as_ptr(), std::ptr::null(), &mut kind, buf.as_mut_ptr().cast(), &mut bytes) as u32 != ERROR_SUCCESS {
                    return None;
                }
                let len = (bytes as usize / 2).min(buf.len());
                Some(String::from_utf16_lossy(&buf[..len]).trim_end_matches('\0').to_string())
            })();
            RegCloseKey(key);
            value
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(list: &[&str]) -> Vec<String> {
        list.iter().map(|d| d.to_string()).collect()
    }

    #[test]
    fn what_a_read_finds_is_appended_after_what_the_process_had_and_nothing_is_dropped() {
        let (base, found) = if cfg!(windows) { (r"C:\Windows;C:\bin", dirs(&[r"C:\bin", r"C:\Program Files\nodejs"])) } else { ("/usr/bin:/bin", dirs(&["/bin", "/usr/local/bin"])) };
        let got = with_new_entries(base, &found).expect("one new entry");
        let (want_path, want_added) = if cfg!(windows) { (r"C:\Windows;C:\bin;C:\Program Files\nodejs", r"C:\Program Files\nodejs") } else { ("/usr/bin:/bin:/usr/local/bin", "/usr/local/bin") };
        assert_eq!(got.path, want_path);
        assert_eq!(got.added, vec![want_added.to_string()]);
    }

    #[test]
    fn nothing_new_is_none_and_a_folder_already_there_is_not_added_again_whatever_its_slash_or_quotes() {
        let sep = SEP;
        let base = format!("/opt/tools{sep}/usr/bin");
        assert_eq!(with_new_entries(&base, &dirs(&["/usr/bin", "/opt/tools/", "", "  "])), None);
        assert_eq!(with_new_entries("", &dirs(&[])), None);
        // The same new folder twice in one read is added once.
        let got = with_new_entries(&base, &dirs(&["/n", "/n", "\"/n\""])).unwrap();
        assert_eq!(got.added, vec!["/n".to_string()]);
    }

    #[test]
    fn a_path_with_spaces_and_an_empty_base_keep_every_entry_whole() {
        let got = with_new_entries("", &dirs(&["/Users/a b/.volta/bin", "/opt/my tools/bin"])).unwrap();
        assert_eq!(got.path, format!("/Users/a b/.volta/bin{SEP}/opt/my tools/bin"));
        // A trailing separator in the base does not leave an empty entry.
        let got = with_new_entries(&format!("/usr/bin{SEP}"), &dirs(&["/n"])).unwrap();
        assert_eq!(got.path, format!("/usr/bin{SEP}/n"));
    }

    #[test]
    fn percent_names_are_expanded_in_any_case_and_an_unknown_one_is_left_alone() {
        let vars = |name: &str| (name.eq_ignore_ascii_case("ProgramFiles")).then(|| r"C:\Program Files".to_string());
        assert_eq!(expand_vars(r"%programfiles%\nodejs", &vars), r"C:\Program Files\nodejs");
        assert_eq!(expand_vars(r"%NOPE%\x", &vars), r"%NOPE%\x");
        assert_eq!(expand_vars("100%", &vars), "100%");
        assert_eq!(expand_vars("%%x", &vars), "%%x");
        assert_eq!(expand_vars(r"%ProgramFiles%;%ProgramFiles%", &vars), r"C:\Program Files;C:\Program Files");
    }

    #[test]
    fn the_kept_folders_are_added_to_the_live_path_and_not_a_snapshot_of_it() {
        let live = std::env::var("PATH").unwrap_or_default();
        ADDED.write().unwrap().push("/agentmux-kept-folder".to_string());
        let got = refreshed_path().expect("a folder the PATH lacks");
        ADDED.write().unwrap().clear();
        assert!(got.starts_with(live.trim_end_matches(SEP)), "the process's own entries come first: {got}");
        assert!(got.ends_with("/agentmux-kept-folder"), "{got}");
        assert_eq!(refreshed_path(), None, "nothing kept, nothing changed");
    }

    #[test]
    fn a_tool_that_appears_in_a_folder_after_the_start_is_found_once_the_folder_is_known() {
        // The whole path of a "Check again": the process's PATH lacks the folder, a read finds it, the lookup now succeeds.
        let dir = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) { "agentmux-fresh-path-probe.exe" } else { "agentmux-fresh-path-probe" };
        std::fs::write(dir.path().join(name), b"x").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.path().join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let before = std::env::var("PATH").unwrap_or_default();
        let after = with_new_entries(&before, &[dir.path().to_string_lossy().into_owned()]).unwrap();
        let find = |path: &str| std::env::split_paths(path).any(|d| d.join(name).is_file());
        assert!(!find(&before));
        assert!(find(&after.path));
    }
}

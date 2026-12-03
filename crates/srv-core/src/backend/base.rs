#![allow(dead_code)]
// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! AgentMux base utilities: directory management, lock files, environment, platform detection.
//! Port of Go's pkg/base/.


use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

// ---- Environment variable names ----

pub const MUX_CONFIG_HOME_ENV: &str = "AGENTMUX_CONFIG_HOME";
pub const MUX_DATA_HOME_ENV: &str = "AGENTMUX_DATA_HOME";
pub const MUX_APP_PATH_ENV: &str = "AGENTMUX_APP_PATH";
pub const MUX_DEV_ENV: &str = "AGENTMUX_DEV";
pub const MUX_DEV_VITE_ENV: &str = "AGENTMUX_DEV_VITE";
pub const MUX_JWT_TOKEN_ENV: &str = "AGENTMUX_JWT";
pub const MUX_SWAP_TOKEN_ENV: &str = "AGENTMUX_SWAPTOKEN";

// ---- File/directory constants ----

pub const MUX_LOCK_FILE: &str = "wave.lock";
pub const DOMAIN_SOCKET_BASE_NAME: &str = "wave.sock";
pub const REMOTE_DOMAIN_SOCKET_BASE_NAME: &str = "wave-remote.sock";
pub const MUX_DB_DIR: &str = "db";
pub const CONFIG_DIR: &str = "config";
pub const REMOTE_MUX_HOME_DIR_NAME: &str = ".agentmux";
pub const REMOTE_FULL_DOMAIN_SOCKET_PATH: &str = "~/.agentmux/wave-remote.sock";

// ---- Version info (set at startup) ----

static MUX_VERSION: OnceLock<String> = OnceLock::new();
static BUILD_TIME: OnceLock<String> = OnceLock::new();

/// Set the application version (called once at startup).
pub fn set_version(version: &str) {
    let _ = MUX_VERSION.set(version.to_string());
}

/// Set the build time (called once at startup).
pub fn set_build_time(time: &str) {
    let _ = BUILD_TIME.set(time.to_string());
}

/// Get the application version.
pub fn get_version() -> &'static str {
    MUX_VERSION.get().map_or("0.0.0", |v| v.as_str())
}

/// Get the build time.
pub fn get_build_time() -> &'static str {
    BUILD_TIME.get().map_or("0", |v| v.as_str())
}

// ---- Directory paths ----

/// Get the user's home directory.
pub fn get_home_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

/// Get the AgentMux root directory (`~/.agentmux`).
///
/// Delegates to `agentmux_common::data_paths::agentmux_root`, which is the
/// single resolver for this path. This function used to compute it itself,
/// reading `AGENTMUX_DATA_HOME` where the common crate read
/// `AGENTMUX_HOME_OVERRIDE` — two resolvers, two env vars, and two different
/// answers if either was set. Both are now honoured by the one resolver, so
/// an existing install finds its data exactly where it did before.
/// A10 of docs/analysis/TRACKING_ARCHITECTURE_REFACTOR_A1_A15_2026_06_18.md.
///
/// The old local copy fell back to `PathBuf::from("/")` when `home_dir()`
/// returned `None`, which meant a host with no resolvable home silently
/// wrote to `/.agentmux`. That fallback is deliberately NOT preserved: the
/// resolver returns `Err`, and rather than inventing a path this keeps the
/// pre-existing shape of the API by falling back to the same `~/.agentmux`
/// expression only when a home DOES exist. If it does not, writing to the
/// filesystem root is never the right answer.
pub fn get_mux_data_dir() -> PathBuf {
    match agentmux_common::data_paths::agentmux_root() {
        Ok(p) => p,
        Err(e) => {
            tracing::error!(
                "cannot resolve the AgentMux root ({e}); falling back to a relative .agentmux rather than /"
            );
            PathBuf::from(".agentmux")
        }
    }
}

/// Migrate data from `~/.waveterm` to `~/.agentmux` if needed.
/// Called once at startup. No-op if `~/.agentmux` already exists.
pub fn migrate_legacy_data_dir() {
    let new_dir = get_mux_data_dir();
    if new_dir.exists() {
        return; // already migrated or freshly created
    }
    let old_dir = get_home_dir().join(".waveterm");
    if !old_dir.exists() {
        return; // nothing to migrate
    }
    tracing::info!(
        "Migrating data directory from {} to {}",
        old_dir.display(),
        new_dir.display()
    );
    if let Err(e) = copy_dir_all(&old_dir, &new_dir) {
        tracing::warn!("Data migration failed (continuing with empty dir): {}", e);
    } else {
        tracing::info!("Migration complete");
    }
}

/// Recursively copy a directory tree.
fn copy_dir_all(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst)
        .map_err(|e| format!("cannot create {}: {}", dst.display(), e))?;
    for entry in fs::read_dir(src)
        .map_err(|e| format!("cannot read {}: {}", src.display(), e))?
    {
        let entry = entry.map_err(|e| format!("read_dir entry error: {}", e))?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if src_path.is_dir() {
            copy_dir_all(&src_path, &dst_path)?;
        } else {
            fs::copy(&src_path, &dst_path)
                .map_err(|e| format!("copy {} → {}: {}", src_path.display(), dst_path.display(), e))?;
        }
    }
    Ok(())
}

/// Get the AgentMux config directory.
/// Uses `AGENTMUX_CONFIG_HOME` env var, or defaults to `~/.agentmux/config`.
pub fn get_mux_config_dir() -> PathBuf {
    if let Some(dir) = env::var_os(MUX_CONFIG_HOME_ENV) {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    get_mux_data_dir().join(CONFIG_DIR)
}

/// Get the AgentMux DB directory (`~/.agentmux/db`).
pub fn get_mux_db_dir() -> PathBuf {
    get_mux_data_dir().join(MUX_DB_DIR)
}

/// Get the AgentMux app path from env.
pub fn get_mux_app_path() -> Option<PathBuf> {
    env::var(MUX_APP_PATH_ENV).ok().map(PathBuf::from)
}

/// Get the AgentMux app bin path.
pub fn get_mux_app_bin_path() -> Option<PathBuf> {
    get_mux_app_path().map(|p| p.join("bin"))
}

/// Get the domain socket path.
pub fn get_domain_socket_name() -> PathBuf {
    get_mux_data_dir().join(DOMAIN_SOCKET_BASE_NAME)
}

/// Get the AgentMux lock file path.
pub fn get_mux_lock_file() -> PathBuf {
    get_mux_data_dir().join(MUX_LOCK_FILE)
}

// ---- Directory creation ----

/// Ensure a directory exists with the given permissions.
pub fn ensure_dir(dir: &Path) -> Result<(), String> {
    if dir.exists() {
        return Ok(());
    }
    fs::create_dir_all(dir).map_err(|e| format!("cannot create directory {}: {}", dir.display(), e))
}

/// Ensure the AgentMux data directory exists.
pub fn ensure_mux_data_dir() -> Result<(), String> {
    ensure_dir(&get_mux_data_dir())
}

/// Ensure the AgentMux DB directory exists.
pub fn ensure_mux_db_dir() -> Result<(), String> {
    ensure_dir(&get_mux_db_dir())
}

/// Ensure the AgentMux config directory exists.
pub fn ensure_mux_config_dir() -> Result<(), String> {
    ensure_dir(&get_mux_config_dir())
}

/// Ensure the AgentMux presets directory exists.
pub fn ensure_mux_presets_dir() -> Result<(), String> {
    ensure_dir(&get_mux_config_dir().join("presets"))
}

// ---- Lock file ----

/// Why [`MuxLock::acquire_at`] could not take the lock.
#[derive(Debug, PartialEq, Eq)]
pub enum MuxLockError {
    /// Another process holds it.
    Held,
    /// The file could not be opened or locked for another reason (permissions, a full disk).
    Failed(String),
}

/// File-based lock for single-instance enforcement. Exclusive for the life of the process:
/// a non-blocking `flock` on Unix and a `LockFileEx` on Windows (both released when the handle
/// closes, including when the holder crashes).
pub struct MuxLock {
    #[allow(dead_code)]
    file: fs::File,
}

impl MuxLock {
    /// Acquire an exclusive lock on the AgentMux lock file.
    /// Returns error if another instance is already running.
    pub fn acquire() -> Result<Self, MuxLockError> {
        Self::acquire_at(&get_mux_lock_file())
    }

    /// Acquire an exclusive lock on `lock_path` (created if missing).
    #[cfg(unix)]
    pub fn acquire_at(lock_path: &Path) -> Result<Self, MuxLockError> {
        use std::os::unix::io::AsRawFd;

        ensure_dir(lock_path.parent().unwrap_or(Path::new("/"))).map_err(MuxLockError::Failed)?;

        let file = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(lock_path)
            .map_err(|e| MuxLockError::Failed(format!("cannot open lock file {}: {}", lock_path.display(), e)))?;

        let fd = file.as_raw_fd();
        let result = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
        if result != 0 {
            let err = std::io::Error::last_os_error();
            return match err.kind() {
                std::io::ErrorKind::WouldBlock => Err(MuxLockError::Held),
                _ => Err(MuxLockError::Failed(format!("cannot lock {}: {err}", lock_path.display()))),
            };
        }

        Ok(MuxLock { file })
    }

    /// Windows: an exclusive `LockFileEx` on a byte range far past the PID `srv.lock` holds, taken by the
    /// handle for the process's life. This used to only check that the file could be opened, so two srvs
    /// could share one data folder and both write its databases (task #49109); it is the same rule as the
    /// Unix `flock`.
    ///
    /// The range starts past any PID a reader could care about because a Windows byte-range lock is
    /// mandatory: locking the bytes that hold the PID would make `srv.lock` unreadable to every other
    /// process that looks for a live srv there (`old_versions`, `slug_migration`), which used to read it
    /// while a server ran.
    #[cfg(not(unix))]
    pub fn acquire_at(lock_path: &Path) -> Result<Self, MuxLockError> {
        ensure_dir(lock_path.parent().unwrap_or(Path::new("/"))).map_err(MuxLockError::Failed)?;

        let file = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(lock_path)
            .map_err(|e| MuxLockError::Failed(format!("cannot open lock file {}: {}", lock_path.display(), e)))?;

        match crate::registry::try_lock_exclusive_range(&file, LOCK_RANGE_OFFSET, 1) {
            Ok(true) => Ok(MuxLock { file }),
            Ok(false) => Err(MuxLockError::Held),
            Err(e) => Err(MuxLockError::Failed(format!("cannot lock {}: {e}", lock_path.display()))),
        }
    }
}

/// The byte a Windows lock takes, far past the PID `srv.lock` records at its start (see
/// [`MuxLock::acquire_at`]). Unix takes the whole file with `flock`, which does not block reads.
#[cfg(not(unix))]
const LOCK_RANGE_OFFSET: u64 = u32::MAX as u64;

/// File srv locks in the directory holding its databases.
pub const SRV_DATA_LOCK_FILE: &str = "srv.lock";

/// Data-dir locks this process holds, kept for its lifetime.
static DATA_DIR_LOCKS: std::sync::Mutex<Vec<(PathBuf, MuxLock)>> = std::sync::Mutex::new(Vec::new());

/// Why srv could not take its data-dir lock.
#[derive(Debug, PartialEq, Eq)]
pub enum DataDirLockError {
    /// Another AgentMux server holds this folder's lock: one srv per set of databases.
    Held { dir: PathBuf, lock: PathBuf },
    /// The lock file could not be opened or locked (permissions, a full disk).
    Failed { dir: PathBuf, why: String },
}

impl std::fmt::Display for DataDirLockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Held { dir, lock } => write!(f, "another agentmux-srv is already using {} (lock {})", dir.display(), lock.display()),
            Self::Failed { dir, why } => write!(f, "cannot take the data-dir lock of {}: {why}", dir.display()),
        }
    }
}

/// Take srv's exclusive lock on `data_dir` (`<data_dir>/srv.lock`): one srv per
/// set of databases, however each was started — launcher, host or `--headless`
/// (SPEC_SRV_HEADLESS_MODE §3.2; Codex P1 on #3893). Idempotent within a
/// process, so headless setup can take it early and bootstrap again later.
/// Advisory `flock` on Unix, `LockFileEx` on Windows (see `MuxLock`).
pub fn acquire_data_dir_lock(data_dir: &Path) -> Result<(), DataDirLockError> {
    let mut held = DATA_DIR_LOCKS.lock().unwrap_or_else(|e| e.into_inner());
    if held.iter().any(|(p, _)| p == data_dir) {
        return Ok(());
    }
    let lock_path = data_dir.join(SRV_DATA_LOCK_FILE);
    let mut lock = MuxLock::acquire_at(&lock_path).map_err(|e| match e {
        MuxLockError::Held => DataDirLockError::Held { dir: data_dir.to_path_buf(), lock: lock_path.clone() },
        MuxLockError::Failed(why) => DataDirLockError::Failed { dir: data_dir.to_path_buf(), why },
    })?;
    // Record who holds it, so a launcher that finds the lock held by an srv
    // its own launcher left behind can stop that srv instead of failing to
    // start (crates/launcher/src/stale_srv.rs). Best effort: the lock itself
    // is the lock, not the contents.
    {
        use std::io::{Seek, Write};
        let _ = lock.file.set_len(0);
        let _ = lock.file.seek(std::io::SeekFrom::Start(0));
        let _ = write!(lock.file, "{}", std::process::id());
    }
    held.push((data_dir.to_path_buf(), lock));
    Ok(())
}

// ---- Environment helpers ----

/// Check if AgentMux is in dev mode.
pub fn is_dev_mode() -> bool {
    env::var(MUX_DEV_ENV)
        .map(|v| !v.is_empty())
        .unwrap_or(false)
}

/// A `~/.agentmux[/…]` path re-rooted under `AGENTMUX_HOME_OVERRIDE`, when
/// that is set; `None` for any other path or when it is not set.
///
/// An isolated srv (a test or dev instance started with the override) keeps
/// its data under that root, but its `$HOME` is still the real one, so a
/// stored `~/.agentmux/agents/<slug>` workspace expanded against `$HOME` and
/// was created under the real `~/.agentmux/agents/`. Every `~` expander that
/// can see such a path goes through this first.
pub fn expand_under_home_override(path: &str) -> Option<PathBuf> {
    let root = PathBuf::from(env::var_os("AGENTMUX_HOME_OVERRIDE").filter(|v| !v.is_empty())?);
    let rest = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\"))?;
    let below = if rest == ".agentmux" {
        ""
    } else {
        rest.strip_prefix(".agentmux/").or_else(|| rest.strip_prefix(".agentmux\\"))?
    };
    Some(root.join(below.trim_start_matches(['/', '\\'])))
}

/// Expand `~` at the start of a path to the home directory.
/// Rejects `~user/` and paths containing `..` components (path traversal).
pub fn expand_home_dir(path: &str) -> Result<PathBuf, String> {
    // Reject paths with .. components regardless of ~ prefix
    if path.split(['/', '\\']).any(|c| c == "..") {
        return Err(format!("cannot expand path: '..' traversal in {}", path));
    }
    if let Some(under_override) = expand_under_home_override(path) {
        return Ok(under_override);
    }

    if let Some(rest) = path.strip_prefix('~') {
        let home = get_home_dir();
        if rest.is_empty() || rest.starts_with('/') || rest.starts_with('\\') {
            Ok(home.join(rest.trim_start_matches(['/', '\\'])))
        } else {
            Err(format!("cannot expand ~: invalid ~user in {}", path))
        }
    } else {
        Ok(PathBuf::from(path))
    }
}

/// Safe version of expand_home_dir that returns the original on error.
pub fn expand_home_dir_safe(path: &str) -> PathBuf {
    expand_home_dir(path).unwrap_or_else(|_| PathBuf::from(path))
}

/// Convert an MSYS / Git-Bash POSIX drive path to a native Windows path.
///
/// Agents on Windows typically run inside a bash shell (MSYS2 / Git Bash),
/// so they naturally emit paths like `/c/Users/user/project` or the WSL
/// form `/mnt/c/Users/user/project`. Passing one of those straight to
/// `std::process::Command::current_dir` makes `CreateProcess` fail with
/// `os error 267` (ERROR_DIRECTORY, "The directory name is invalid").
///
/// Recognised forms (case-insensitive drive letter):
/// - `/c`            → `C:\`
/// - `/c/Users/x`    → `C:\Users\x`
/// - `/mnt/c/Users/x`→ `C:\Users\x`
///
/// Anything that isn't a POSIX drive path is returned unchanged. This is a
/// no-op on non-Windows targets (the input is already a valid POSIX path).
pub fn msys_to_windows_path(path: &str) -> String {
    #[cfg(windows)]
    {
        // Strip an optional WSL `/mnt` prefix so both `/c/...` and
        // `/mnt/c/...` reduce to the same `/<drive>/<rest>` shape.
        let stripped = path.strip_prefix("/mnt").unwrap_or(path);
        let bytes = stripped.as_bytes();
        let is_drive_path = bytes.len() >= 2
            && bytes[0] == b'/'
            && (bytes[1] as char).is_ascii_alphabetic()
            && (bytes.len() == 2 || bytes[2] == b'/');
        if is_drive_path {
            let drive = (bytes[1] as char).to_ascii_uppercase();
            let rest = stripped[2..].replace('/', "\\"); // "" or "\Users\x"
            return format!("{drive}:{}", if rest.is_empty() { "\\" } else { &rest });
        }
    }
    let _ = path; // silence unused on non-windows
    path.to_string()
}

/// Normalize a user/agent-supplied working directory for use with
/// `Command::current_dir`: first convert MSYS/Git-Bash POSIX drive paths to
/// native Windows form (see [`msys_to_windows_path`]), then expand a leading
/// `~`. Returns `None` for an empty/whitespace input.
pub fn normalize_working_dir(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let win = msys_to_windows_path(raw);
    Some(expand_home_dir_safe(&win).to_string_lossy().into_owned())
}

/// After a lexical join, verify that no symlinked ancestor of the
/// candidate path escapes `base_canonical`. The lexical helper alone
/// can't catch this: if `<base>/.claude` is a symlink to `/tmp/outside`
/// and the caller writes `<base>/.claude/commands/startup.md`, the
/// final write follows the symlink and lands outside the working dir.
///
/// Walks from `final_path` upward and canonicalizes the deepest
/// existing ancestor — that resolution dereferences any symlink in
/// the chain. If the resolved path stays under `base_canonical`, no
/// symlink in the existing portion escapes. Non-existent components
/// are safe by definition (nothing to resolve, nothing to follow).
///
/// Returns Ok(()) if safe, Err with a human-readable message otherwise.
///
/// Caller invariant: the directory rooted at `base_canonical` must
/// exist (so the upward walk is guaranteed to find it before reaching
/// the filesystem root). `writeagentconfig` satisfies this — the
/// working dir is created via `allocate_agent_workdir` or `mkdir_p`
/// immediately before this is called.
pub fn verify_no_symlink_escape(
    final_path: &Path,
    base_canonical: &Path,
) -> Result<(), String> {
    let mut p = final_path;
    loop {
        match p.canonicalize() {
            Ok(canonical) => {
                if !canonical.starts_with(base_canonical) {
                    return Err(format!(
                        "symlinked ancestor escapes working dir: {} → {}",
                        p.display(),
                        canonical.display()
                    ));
                }
                return Ok(());
            }
            Err(_) => match p.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => p = parent,
                _ => {
                    // Walked past every existing ancestor without finding
                    // one inside `base_canonical`. This violates the
                    // caller invariant (base should exist) — fail closed.
                    return Err(format!(
                        "no existing ancestor found under base: {}",
                        final_path.display()
                    ));
                }
            },
        }
    }
}

/// True if `s` starts with `<ASCII letter>:` — a Windows drive-letter
/// prefix. Both rooted (`C:\foo`) and drive-relative (`C:foo`) forms
/// match. Used by `safe_join_within_base` to reject paths that would
/// rebase off the working directory under Windows path semantics.
fn has_drive_letter_prefix(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(
        (chars.next(), chars.next()),
        (Some(c), Some(':')) if c.is_ascii_alphabetic()
    )
}

/// Lexically join `relative` onto `base` while guaranteeing the result
/// stays inside `base`. No filesystem access — does not require either
/// path to exist, which matters on Windows where `Path::canonicalize`
/// adds the `\\?\` UNC prefix and breaks naive `starts_with` checks
/// against not-yet-created files.
///
/// The relative path:
/// - must be non-empty
/// - must NOT be absolute (rooted, drive-prefixed, or starting with `/`/`\`)
/// - must NOT contain a `..` component
/// - may contain `.` components (silently dropped)
/// - is treated as forward- or back-slash separated; both are accepted
///
/// Returns `base.join(<cleaned>)` on success.
pub fn safe_join_within_base(base: &Path, relative: &str) -> Result<PathBuf, String> {
    if relative.is_empty() {
        return Err("safe_join_within_base: empty relative path".into());
    }
    let rel_path = Path::new(relative);
    if rel_path.is_absolute() {
        return Err(format!("safe_join_within_base: absolute path not allowed: {relative}"));
    }
    // On Windows `Path::is_absolute` covers drive-letter and UNC roots,
    // but a leading `/` or `\` (without drive) is technically "rooted but
    // not absolute". Reject those too — they'd resolve onto the current
    // drive's root, escaping `base`.
    if matches!(relative.chars().next(), Some('/') | Some('\\')) {
        return Err(format!("safe_join_within_base: rooted path not allowed: {relative}"));
    }
    // Windows drive-letter prefix (e.g. `C:foo`, `D:\bar`). `is_absolute()`
    // requires both prefix AND root, so a drive-relative path like
    // `C:payload.txt` slips through unless we reject it explicitly.
    // `Path::join` would otherwise replace the base with the drive's CWD
    // on Windows, escaping the working directory.
    if has_drive_letter_prefix(relative) {
        return Err(format!(
            "safe_join_within_base: drive-letter prefix not allowed: {relative}"
        ));
    }
    let mut cleaned = PathBuf::new();
    for segment in relative.split(['/', '\\']) {
        match segment {
            "" | "." => continue,
            ".." => {
                return Err(format!(
                    "safe_join_within_base: '..' traversal not allowed: {relative}"
                ));
            }
            // A drive-letter prefix on any segment (not just the first
            // one) is rejected — `PathBuf::push("C:foo")` on Windows
            // discards the accumulated path and rebases on the C drive's
            // CWD, so a nested input like `safe/C:payload.txt` would
            // escape `base` despite the upfront whole-string guard.
            other if has_drive_letter_prefix(other) => {
                return Err(format!(
                    "safe_join_within_base: drive-letter prefix in segment {other:?}: {relative}"
                ));
            }
            other => cleaned.push(other),
        }
    }
    if cleaned.as_os_str().is_empty() {
        return Err(format!(
            "safe_join_within_base: relative path resolves to empty: {relative}"
        ));
    }
    Ok(base.join(cleaned))
}

/// Replace the home directory prefix with `~`.
pub fn replace_home_dir(path: &str) -> String {
    let home = get_home_dir();
    let home_str = home.to_string_lossy();
    if path.starts_with(home_str.as_ref()) {
        format!("~{}", &path[home_str.len()..])
    } else {
        path.to_string()
    }
}

// ---- Platform detection ----

/// Get the client architecture string ("os/arch").
pub fn client_arch() -> String {
    format!("{}/{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Get a system summary string.
pub fn get_system_summary() -> String {
    format!(
        "{} {} ({})",
        std::env::consts::OS,
        std::env::consts::ARCH,
        whoami::distro()
    )
}

/// Determine the system language.
pub fn determine_lang() -> String {
    env::var("LANG")
        .or_else(|_| env::var("LC_ALL"))
        .or_else(|_| env::var("LANGUAGE"))
        .unwrap_or_else(|_| "en_US".to_string())
}

// ---- Tests ----

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_env_var_constants() {
        assert_eq!(MUX_CONFIG_HOME_ENV, "AGENTMUX_CONFIG_HOME");
        assert_eq!(MUX_DATA_HOME_ENV, "AGENTMUX_DATA_HOME");
        assert_eq!(MUX_DEV_ENV, "AGENTMUX_DEV");
    }

    #[test]
    fn test_file_constants() {
        assert_eq!(MUX_LOCK_FILE, "wave.lock");
        assert_eq!(DOMAIN_SOCKET_BASE_NAME, "wave.sock");
        assert_eq!(MUX_DB_DIR, "db");
        assert_eq!(CONFIG_DIR, "config");
    }

    #[test]
    fn test_version_management() {
        // Version defaults to "0.0.0" before being set
        // Can't test set_version since OnceLock can only be set once per process
        assert!(!get_version().is_empty());
    }

    #[test]
    fn test_mux_data_dir_default() {
        // `agentmux_root()` returns AGENTMUX_HOME_OVERRIDE verbatim, and other
        // test modules (m0020/m0021 backfills, agent_resolve, registry paths)
        // set it to a tempdir whose path contains neither ".agentmux" nor
        // "AGENTMUX". Without this lock the assertion below depends on whether
        // one of them happens to be mid-test — latent since those tests were
        // written, and reliably hit once another env-setting module was added.
        // Same crate-wide guard they take; a local mutex would not help.
        let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        // When env var is not set, should be ~/.agentmux
        let dir = get_mux_data_dir();
        assert!(dir.to_string_lossy().contains(".agentmux") || dir.to_string_lossy().contains("AGENTMUX"));
    }

    /// An isolated srv's `~/.agentmux/...` paths (agent workspaces) follow
    /// `AGENTMUX_HOME_OVERRIDE`, not the real `$HOME`; anything else under `~`
    /// still expands to the real home.
    #[test]
    fn tilde_agentmux_paths_follow_the_home_override() {
        let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let fake = tempfile::tempdir().unwrap();
        let prior = env::var_os("AGENTMUX_HOME_OVERRIDE");
        let real_home = get_home_dir();

        env::set_var("AGENTMUX_HOME_OVERRIDE", fake.path());
        let workspace = expand_home_dir_safe("~/.agentmux/agents/aria");
        let via_core = PathBuf::from(crate::backend::blockcontroller::core::expand_home_dir("~/.agentmux/agents/aria"));
        let root = expand_home_dir_safe("~/.agentmux");
        let elsewhere = expand_home_dir_safe("~/projects/x");
        let lookalike = expand_home_dir_safe("~/.agentmux-other/x");

        env::remove_var("AGENTMUX_HOME_OVERRIDE");
        let real = expand_home_dir_safe("~/.agentmux/agents/aria");
        if let Some(p) = prior {
            env::set_var("AGENTMUX_HOME_OVERRIDE", p);
        }

        assert_eq!(workspace, fake.path().join("agents").join("aria"));
        assert_eq!(via_core, workspace);
        assert_eq!(root, fake.path());
        assert!(!workspace.starts_with(real_home.join(".agentmux")), "must not land under the real home");
        assert_eq!(elsewhere, real_home.join("projects/x"));
        assert_eq!(lookalike, real_home.join(".agentmux-other/x"));
        assert_eq!(real, real_home.join(".agentmux/agents/aria"), "unchanged without the override");
    }

    #[test]
    fn test_mux_db_dir() {
        let db_dir = get_mux_db_dir();
        assert!(db_dir.to_string_lossy().ends_with("db"));
    }

    #[test]
    fn test_mux_config_dir() {
        let config_dir = get_mux_config_dir();
        assert!(config_dir.to_string_lossy().contains("config") || config_dir.to_string_lossy().contains("AGENTMUX"));
    }

    #[test]
    fn test_domain_socket_name() {
        let sock = get_domain_socket_name();
        assert!(sock.to_string_lossy().ends_with("wave.sock"));
    }

    #[test]
    fn test_lock_file_path() {
        let lock = get_mux_lock_file();
        assert!(lock.to_string_lossy().ends_with("wave.lock"));
    }

    /// The data-dir lock, on every platform: held by this process (re-entrant), refusing another handle,
    /// and — on Windows, where a byte-range lock is mandatory — leaving the recorded PID readable to
    /// another process, which `old_versions::recorded_srv_pid` and `slug_migration` rely on (task #49109).
    #[test]
    fn the_data_dir_lock_refuses_a_second_holder_and_keeps_the_pid_readable() {
        let dir = tempfile::tempdir().unwrap();
        acquire_data_dir_lock(dir.path()).expect("the first holder takes it");
        let lock = dir.path().join(SRV_DATA_LOCK_FILE);
        let pid = std::fs::read_to_string(&lock).expect("the PID is readable while the lock is held");
        assert_eq!(pid.trim().parse::<u32>().ok(), Some(std::process::id()));
        assert_eq!(MuxLock::acquire_at(&lock).err(), Some(MuxLockError::Held), "another handle is refused");
    }

    #[test]
    fn test_expand_home_dir_tilde() {
        let path = expand_home_dir("~/docs").unwrap();
        assert!(path.to_string_lossy().contains("docs"));
        assert!(!path.to_string_lossy().starts_with('~'));
    }

    #[test]
    fn test_expand_home_dir_tilde_only() {
        let path = expand_home_dir("~").unwrap();
        assert!(!path.to_string_lossy().starts_with('~'));
    }

    #[test]
    fn test_expand_home_dir_no_tilde() {
        let path = expand_home_dir("/etc/hosts").unwrap();
        assert_eq!(path, PathBuf::from("/etc/hosts"));
    }

    #[test]
    fn test_expand_home_dir_traversal() {
        // ~user should fail (path traversal)
        let result = expand_home_dir("~otheruser/docs");
        assert!(result.is_err());
    }

    #[test]
    fn test_expand_home_dir_dotdot_traversal() {
        // .. components should fail
        assert!(expand_home_dir("~/../../etc/passwd").is_err());
        assert!(expand_home_dir("../../../root").is_err());
        assert!(expand_home_dir("/tmp/../etc/shadow").is_err());
        // But normal dots are fine
        assert!(expand_home_dir("~/.config").is_ok());
        assert!(expand_home_dir("/tmp/.hidden").is_ok());
    }

    #[test]
    fn test_safe_join_within_base_simple() {
        let base = PathBuf::from("/home/user/agent");
        let p = safe_join_within_base(&base, "CLAUDE.md").unwrap();
        assert_eq!(p, PathBuf::from("/home/user/agent/CLAUDE.md"));
    }

    #[test]
    fn test_safe_join_within_base_nested() {
        let base = PathBuf::from("/home/user/agent");
        let p = safe_join_within_base(&base, ".claude/commands/startup.md").unwrap();
        assert_eq!(p, PathBuf::from("/home/user/agent/.claude/commands/startup.md"));
    }

    #[test]
    fn test_safe_join_within_base_backslash_separator() {
        // Frontends running on Windows may send `\\` separators; accept them.
        let base = PathBuf::from("C:\\agent");
        let p = safe_join_within_base(&base, ".claude\\commands\\startup.md").unwrap();
        // The cleaned components are joined as native segments — final path
        // should contain all three trailing pieces in order.
        let s = p.to_string_lossy();
        assert!(s.contains(".claude"));
        assert!(s.contains("commands"));
        assert!(s.contains("startup.md"));
    }

    #[test]
    fn test_safe_join_within_base_dot_segments_skipped() {
        let base = PathBuf::from("/base");
        let p = safe_join_within_base(&base, "./a/./b").unwrap();
        assert_eq!(p, PathBuf::from("/base/a/b"));
    }

    #[test]
    fn test_safe_join_within_base_rejects_dotdot() {
        let base = PathBuf::from("/base");
        assert!(safe_join_within_base(&base, "..").is_err());
        assert!(safe_join_within_base(&base, "../etc").is_err());
        assert!(safe_join_within_base(&base, "a/../b").is_err());
        assert!(safe_join_within_base(&base, "a/b/..").is_err());
    }

    #[test]
    fn test_safe_join_within_base_rejects_absolute() {
        let base = PathBuf::from("/base");
        assert!(safe_join_within_base(&base, "/etc/passwd").is_err());
        assert!(safe_join_within_base(&base, "\\Windows\\System32").is_err());
        // Bare leading slash on a relative-looking path is also rooted.
        assert!(safe_join_within_base(&base, "/foo").is_err());
        #[cfg(windows)]
        assert!(safe_join_within_base(&base, "C:\\Windows").is_err());
    }

    #[test]
    fn test_safe_join_within_base_rejects_drive_letter_prefix() {
        // Drive-relative (no root) — Path::is_absolute() returns false on
        // Windows, but Path::join would still replace base with the
        // drive's CWD. Must be rejected on every platform so the helper
        // behaves consistently regardless of where the validation runs.
        let base = PathBuf::from("/base");
        assert!(safe_join_within_base(&base, "C:foo").is_err());
        assert!(safe_join_within_base(&base, "D:payload.txt").is_err());
        assert!(safe_join_within_base(&base, "z:relative\\file").is_err());
        // Rooted drive paths also rejected (already covered by is_absolute
        // on Windows; on Unix the drive-letter check catches them).
        assert!(safe_join_within_base(&base, "C:\\Windows\\System32").is_err());
    }

    #[test]
    fn test_safe_join_within_base_rejects_drive_letter_in_inner_segment() {
        // The whole-string drive-letter guard misses nested cases like
        // `safe/C:payload.txt` because the prefix isn't at position 0.
        // `PathBuf::push` on Windows would still rebase on a drive when
        // it sees `C:payload.txt`, so the per-segment guard inside the
        // loop must also reject these.
        let base = PathBuf::from("/base");
        assert!(safe_join_within_base(&base, "safe/C:payload.txt").is_err());
        assert!(safe_join_within_base(&base, "a/b/D:malicious").is_err());
        assert!(safe_join_within_base(&base, "subdir\\E:nested").is_err());
        // First segment is also covered by the inner check (defense in
        // depth — both upfront + per-segment guards reject it).
        assert!(safe_join_within_base(&base, "C:foo/bar").is_err());
    }

    #[test]
    fn test_verify_no_symlink_escape_existing_inside_base() {
        // If the existing ancestor is the base itself, canonicalize
        // succeeds and starts_with passes. Use the OS temp dir as a
        // base that's guaranteed to exist on every CI/dev box.
        let base = std::env::temp_dir();
        let canonical_base = base.canonicalize().unwrap();
        let target = base.join("nonexistent-subdir").join("file.md");
        assert!(verify_no_symlink_escape(&target, &canonical_base).is_ok());
    }

    #[test]
    #[cfg(unix)]
    fn test_verify_no_symlink_escape_rejects_symlinked_ancestor() {
        // Build a temp base, create a symlink under it pointing OUTSIDE
        // the base, and verify the helper rejects writes through it.
        // Unix-only because std::os::unix::fs::symlink is the simplest
        // way to set this up; the cross-platform behavior is identical.
        use std::os::unix::fs::symlink;
        let tmp = std::env::temp_dir();
        let base = tmp.join("agentmux-symlink-test-base");
        let outside = tmp.join("agentmux-symlink-test-outside");
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::remove_dir_all(&outside);
        std::fs::create_dir_all(&base).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let canonical_base = base.canonicalize().unwrap();
        symlink(&outside, base.join(".claude")).unwrap();
        let target = base.join(".claude").join("commands").join("startup.md");
        assert!(verify_no_symlink_escape(&target, &canonical_base).is_err());
        // Cleanup
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn test_has_drive_letter_prefix() {
        assert!(has_drive_letter_prefix("C:foo"));
        assert!(has_drive_letter_prefix("c:bar"));
        assert!(has_drive_letter_prefix("Z:\\baz"));
        assert!(!has_drive_letter_prefix(":foo"));
        assert!(!has_drive_letter_prefix("foo"));
        assert!(!has_drive_letter_prefix("12:not-a-drive"));
        assert!(!has_drive_letter_prefix(""));
        // Multibyte first char: the check requires ASCII letter, so
        // non-ASCII letters do NOT match (they wouldn't be valid drive
        // letters on Windows anyway).
        assert!(!has_drive_letter_prefix("Ω:foo"));
    }

    #[test]
    #[cfg(windows)]
    fn test_msys_to_windows_path() {
        assert_eq!(msys_to_windows_path("/c/Users/user/p"), "C:\\Users\\user\\p");
        assert_eq!(msys_to_windows_path("/mnt/c/Users/user/p"), "C:\\Users\\user\\p");
        assert_eq!(msys_to_windows_path("/d/work"), "D:\\work");
        assert_eq!(msys_to_windows_path("/c"), "C:\\");
        // Already-native paths pass through untouched.
        assert_eq!(msys_to_windows_path("C:\\Users\\user"), "C:\\Users\\user");
        // Not a drive path: leading `/usr` is not `/<letter>/`.
        assert_eq!(msys_to_windows_path("/usr/bin"), "/usr/bin");
        // `/ab/...` — second segment is multi-char, not a drive.
        assert_eq!(msys_to_windows_path("/ab/c"), "/ab/c");
    }

    #[test]
    fn test_normalize_working_dir_empty() {
        assert_eq!(normalize_working_dir(""), None);
        assert_eq!(normalize_working_dir("   "), None);
    }

    #[test]
    fn test_safe_join_within_base_rejects_empty() {
        let base = PathBuf::from("/base");
        assert!(safe_join_within_base(&base, "").is_err());
        // After stripping `.` segments, an effectively-empty path also fails.
        assert!(safe_join_within_base(&base, "./.").is_err());
    }

    #[test]
    fn test_expand_home_dir_safe() {
        let path = expand_home_dir_safe("~/test");
        assert!(!path.to_string_lossy().starts_with('~'));

        // On error, returns original
        let path = expand_home_dir_safe("~otheruser/test");
        assert_eq!(path, PathBuf::from("~otheruser/test"));
    }

    #[test]
    fn test_replace_home_dir() {
        let home = get_home_dir();
        let path = format!("{}/documents/file.txt", home.display());
        let replaced = replace_home_dir(&path);
        assert!(replaced.starts_with('~'));
        assert!(replaced.contains("documents/file.txt"));
    }

    #[test]
    fn test_replace_home_dir_no_match() {
        let result = replace_home_dir("/etc/hosts");
        assert_eq!(result, "/etc/hosts");
    }

    #[test]
    fn test_client_arch() {
        let arch = client_arch();
        assert!(arch.contains('/'));
    }

    #[test]
    fn test_system_summary() {
        let summary = get_system_summary();
        assert!(!summary.is_empty());
    }

    #[test]
    fn test_determine_lang() {
        let lang = determine_lang();
        assert!(!lang.is_empty());
    }

    #[test]
    fn test_is_dev_mode() {
        // Default should be false in test environment (unless set)
        let _ = is_dev_mode(); // Just verify it doesn't panic
    }

    #[test]
    fn test_ensure_dir_existing() {
        // /tmp should already exist
        assert!(ensure_dir(Path::new("/tmp")).is_ok());
    }
}

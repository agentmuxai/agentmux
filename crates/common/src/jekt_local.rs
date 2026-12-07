// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The address of the running instance's per-user `agentmux jekt` endpoint
//! (the tmux support spec §7.2, §11).
//!
//! The tool finds it from the data home alone — the instance's runtime folder,
//! which the CLI resolves from `--channel`/`--home` — and never from
//! `AGENTMUX_*`. On Windows it is a named pipe named from a stable hash of that
//! folder; elsewhere a Unix socket inside the folder, which the server creates
//! with mode 0600 in the 0700 runtime folder. The server (`agentmux-srv`) binds
//! it and the CLI connects to it; both compute it here so they cannot disagree.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::hash16::fnv1a_64;

/// The most a message body may be, the same limit `Message` send applies. The endpoint's request
/// frame may be larger (a JSON envelope); this is the body.
pub const MAX_MESSAGE_BYTES: usize = 10_000;

/// Where the local endpoint is. Only the variant for this platform exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    /// A named pipe, `\\.\pipe\agentmux-jekt-<hash>`.
    #[cfg(target_os = "windows")]
    Pipe(String),
    /// A socket inside the instance's runtime folder.
    #[cfg(unix)]
    Socket(PathBuf),
}

impl Endpoint {
    /// The pipe name (Windows).
    #[cfg(target_os = "windows")]
    pub fn pipe_name(&self) -> &str {
        match self {
            Endpoint::Pipe(name) => name,
        }
    }

    /// The socket path (Unix).
    #[cfg(unix)]
    pub fn socket_path(&self) -> &Path {
        match self {
            Endpoint::Socket(path) => path,
        }
    }
}

impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        #[cfg(target_os = "windows")]
        return match self {
            Endpoint::Pipe(name) => f.write_str(name),
        };
        #[cfg(unix)]
        return match self {
            Endpoint::Socket(path) => f.write_str(&path.display().to_string()),
        };
    }
}

/// The endpoint of the instance whose runtime folder this is.
pub fn endpoint(runtime_dir: &Path) -> Endpoint {
    #[cfg(target_os = "windows")]
    {
        let key = runtime_key(runtime_dir);
        Endpoint::Pipe(format!("\\\\.\\pipe\\agentmux-jekt-{:016x}", fnv1a_64(key.as_bytes())))
    }
    #[cfg(unix)]
    {
        Endpoint::Socket(canonical(runtime_dir).join("jekt.sock"))
    }
}

/// The runtime folder with links resolved, so the CLI and the server agree on
/// the name even when the data home is reached through a link. A folder that
/// does not exist yet is used as given: no server is running there.
fn canonical(runtime_dir: &Path) -> PathBuf {
    runtime_dir.canonicalize().unwrap_or_else(|_| runtime_dir.to_path_buf())
}

/// What the Windows name is hashed from: the canonical folder, lower-cased
/// (Windows paths are case-insensitive, and a launcher and a CLI can spell the
/// same folder differently).
#[cfg(target_os = "windows")]
fn runtime_key(runtime_dir: &Path) -> String {
    canonical(runtime_dir).to_string_lossy().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_endpoint_is_per_runtime_folder_and_stable() {
        let dir = PathBuf::from("/tmp/agentmux-channel/versions/0.60.59/runtime");
        assert_eq!(endpoint(&dir), endpoint(&dir), "stable across calls");
        let other = PathBuf::from("/tmp/agentmux-channel/versions/0.60.60/runtime");
        assert_ne!(endpoint(&dir), endpoint(&other), "another version is another server");
        #[cfg(unix)]
        assert!(endpoint(&dir).socket_path().ends_with("jekt.sock"));
        #[cfg(target_os = "windows")]
        assert!(endpoint(&dir).pipe_name().starts_with("\\\\.\\pipe\\agentmux-jekt-"));
    }
}

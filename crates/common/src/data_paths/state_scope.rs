// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whose user state a channel owns: where it lives and what the keychain calls it.
//!
//! A channel is a complete AgentMux with nothing live-shared with another channel
//! (`docs/specs/SPEC_CHANNELS_FULLY_ISOLATED_2026_12_17.md`). The one exception to a folder per channel is the
//! channel that already owns the legacy shared folder: `stable`, and the headless service, which is `stable`'s other
//! half. Their data stays where every install has always had it, under the same keychain names, so nothing of theirs is
//! moved, renamed or rewritten. Every other channel keeps its user state under its own instance folder and its
//! keychain items under channel-qualified names.
//!
//! This module only decides paths and names. Callers ask it; none builds a path to the shared folder for user state.

use std::path::{Path, PathBuf};

/// The channel of a release install.
pub const STABLE_CHANNEL: &str = "stable";

/// The channel of the headless service, which shares `stable`'s folder.
pub const HEADLESS_CHANNEL: &str = "headless";

/// The folder, under a channel's instance folder, that holds a non-`stable` channel's user state. Inside it the layout
/// is the one `shared/` has, so `agents/definitions`, `identities` and the rest keep their relative names.
pub const CHANNEL_STATE_DIR: &str = "state";

/// What the machine shares between channels, all under `shared/`. They hold programs, locks and the records that let
/// one instance find another, and no account, credential, history, memory or agent definition.
pub const HOST_COORDINATION: &[&str] = &[
    "instances",
    "lan",
    "locks",
    "cli",
    "tools",
    "ran-npm",
    "container-agent-folders",
    "folder-overlap-choices",
    "layouts",
    "workspaces",
    "task-media",
    "cache",
    "appimage-channels.json",
    "appimage-channels.json.lock",
    "agents/reactive",
    "messages",
    "toolchain.json",
    "toolchain.lock",
];

/// The root of this channel's user state as the launcher exported it (`AGENTMUX_STATE_DIR`), else the shared folder's
/// (`AGENTMUX_SHARED_DIR`) for a launcher that exports none. `None` when neither is set.
pub fn state_dir_env() -> Option<std::ffi::OsString> {
    std::env::var_os("AGENTMUX_STATE_DIR")
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var_os("AGENTMUX_SHARED_DIR"))
}

/// Whether this process's user state is its channel's own folder rather than the shared one: the launcher exported a
/// state folder (`AGENTMUX_STATE_DIR`) that is not the shared folder (`AGENTMUX_SHARED_DIR`).
pub fn channel_state_is_own() -> bool {
    let state = std::env::var_os("AGENTMUX_STATE_DIR").filter(|s| !s.is_empty());
    let shared = std::env::var_os("AGENTMUX_SHARED_DIR").filter(|s| !s.is_empty());
    match (state, shared) {
        (Some(state), Some(shared)) => state != shared,
        _ => false,
    }
}

/// Whether `channel` owns the legacy shared folder. An empty name (a bare run that knows no channel) does, so a run
/// that cannot say what it is never lands somewhere new.
pub fn owns_legacy_state(channel: &str) -> bool {
    channel.is_empty() || channel == STABLE_CHANNEL || channel == HEADLESS_CHANNEL
}

/// The root of `channel`'s user state: the shared folder for a channel that owns it, else `<instance>/state`.
pub fn user_state_root(shared_dir: &Path, instance_dir: &Path, channel: &str) -> PathBuf {
    if owns_legacy_state(channel) {
        shared_dir.to_path_buf()
    } else {
        instance_dir.join(CHANNEL_STATE_DIR)
    }
}

/// The keychain account name for `base` in `channel`: unchanged for a channel that owns the legacy state, else
/// `<base>:channel:<channel>`. The channel name is already one safe path segment.
pub fn keychain_name(base: &str, channel: &str) -> String {
    if owns_legacy_state(channel) {
        base.to_string()
    } else {
        format!("{base}:channel:{channel}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHARED: &str = "/home/p/.agentmux/shared";
    const INSTANCE: &str = "/home/p/.agentmux/channels/local-main-1";

    #[test]
    fn stable_and_headless_keep_the_shared_folder_and_the_old_names() {
        for channel in [STABLE_CHANNEL, HEADLESS_CHANNEL, ""] {
            assert_eq!(user_state_root(Path::new(SHARED), Path::new(INSTANCE), channel), PathBuf::from(SHARED));
            assert_eq!(keychain_name("vault-key", channel), "vault-key");
        }
    }

    #[test]
    fn every_other_channel_has_its_own_folder_and_names() {
        for channel in ["local-main-1", "dev-feature-abc", "nightly", "staging"] {
            let root = user_state_root(Path::new(SHARED), Path::new(INSTANCE), channel);
            assert_eq!(root, Path::new(INSTANCE).join("state"));
            assert!(!root.starts_with(SHARED));
            assert_eq!(keychain_name("vault-key", channel), format!("vault-key:channel:{channel}"));
        }
    }

    #[test]
    fn two_channels_never_share_a_keychain_name() {
        assert_ne!(keychain_name("connector-token-v1:a", "one"), keychain_name("connector-token-v1:a", "two"));
        assert_ne!(keychain_name("vault-key", "one"), keychain_name("vault-key", STABLE_CHANNEL));
    }

    #[test]
    fn a_channel_name_that_looks_like_stable_is_not_stable() {
        assert!(!owns_legacy_state("stable-2"));
        assert!(!owns_legacy_state("Stable"));
        assert!(!owns_legacy_state("headless-test"));
    }

    #[test]
    fn host_coordination_holds_no_user_state_and_is_a_fixed_list() {
        // The folders of 1.1 in the spec are user state. None of them may be listed as machine-wide.
        for user_state in [
            "agents", "identities", "providers", "profiles", "secrets", "backups", "audit", "skills", "memories",
            "projects", "history", "store.db", "identity-store.db",
        ] {
            assert!(!HOST_COORDINATION.contains(&user_state), "{user_state} is user state, not machine-wide");
        }
        let mut sorted = HOST_COORDINATION.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), HOST_COORDINATION.len(), "no folder is listed twice");
    }
}

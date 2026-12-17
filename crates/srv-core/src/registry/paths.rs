// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Resolve the shared registry directory (`<shared_home>/agents/registry/`).

use std::path::PathBuf;

/// Resolve the GLOBAL `<home>/shared/agents/registry/` directory.
///
/// P0.3 re-roots the named-**instance** registry from the old
/// channel-scoped `channels/<ch>/agents/registry/` (which walked
/// `AGENTMUX_DATA_DIR` up three levels and so landed inside the current
/// channel) to the channel-independent `~/.agentmux/shared/`. An agent
/// named in one channel is then visible in every channel, exactly like the
/// definition store ([`resolve_shared_definitions_dir`]) — the two are now
/// siblings under `shared/agents/`.
///
/// The base directory that instance `working_directory` values are stored
/// *relative to* is tracked separately (the Store's `registry_agents_base`,
/// fed from `AGENTMUX_AGENTS_DIR`) — it must stay the current channel's
/// agents dir even though the registry files are now global.
///
/// Returns `None` only if the global shared root can't be resolved — caller
/// treats this as "registry disabled," no write attempts.
pub fn resolve_shared_registry_dir() -> Option<PathBuf> {
    resolve_state_root().map(|h| h.join("agents").join("registry"))
}

/// Resolve the GLOBAL `<home>/shared/agents/definitions/` directory.
///
/// Sibling of [`resolve_shared_registry_dir`]: since P0.3 both the definition
/// store and the instance registry are **channel-independent**, resolved via
/// the same [`resolve_state_root`] so an agent created/named in one
/// channel is visible in every channel (cross-channel agent persistence,
/// P0.2/P0.3). Resolves via the launcher-exported `AGENTMUX_SHARED_DIR`, with
/// a test override and a `~/.agentmux/shared` fallback.
pub fn resolve_shared_definitions_dir() -> Option<PathBuf> {
    resolve_state_root().map(|h| h.join("agents").join("definitions"))
}

/// Resolve `~/.agentmux/shared/store.db` — the global store for
/// accounts, bundles, drone definitions, and MuxBus credentials.
///
/// Uses the same root as the agent registry/definitions so
/// `AGENTMUX_HOME_OVERRIDE` and `AGENTMUX_SHARED_DIR` work consistently.
/// Returns `None` only when the shared root itself can't be resolved.
///
/// When `agentmux_common::isolated_auth_enabled()` is set, resolves to
/// `<instance_dir>/identity-store.db` instead — a channel-scoped store for
/// destructive account testing (delete-account flows) that can never touch
/// the real global store other channels/instances depend on. Falls back
/// to the global path if `AGENTMUX_INSTANCE_DIR` isn't set (e.g. a bare
/// `cargo run` outside the launcher) rather than failing outright — this
/// function's existing `None`-on-unresolvable contract is preserved, just
/// with an extra source to try first. See
/// `docs/specs/SPEC_ISOLATED_AUTH_DEV_TESTING_2026_07_27.md`.
///
/// IMPORTANT: `MigrationContext.home` (`migrations/runner.rs`) must NEVER
/// be derived from this function's return value (e.g. via
/// `.parent().parent()`) — it needs the unconditional global root
/// regardless of isolation, and must call `resolve_state_root()`
/// directly instead. See that module's comments.
pub fn resolve_shared_store_path() -> Option<std::path::PathBuf> {
    if agentmux_common::isolated_auth_enabled() && !agentmux_common::channel_state_is_own() {
        if let Some(instance_dir) = std::env::var_os("AGENTMUX_INSTANCE_DIR") {
            if !instance_dir.is_empty() {
                return Some(std::path::PathBuf::from(instance_dir).join("identity-store.db"));
            }
        }
    }
    resolve_state_root().map(|h| h.join("store.db"))
}

/// Resolve the GLOBAL `<home>/shared/agents/reactive/` directory — the
/// cross-channel presence registry for live reactive-injection targets
/// (agent_id -> local_url/block_id/pid/auth_key, one entry per channel),
/// used by MuxBus Tier 2b same-host cross-channel delivery
/// (issue #1916 / PR #2350) and by agent admission's other-instance probe.
///
/// Sibling of [`resolve_shared_registry_dir`] in *location* (both live
/// under `shared/agents/`), but a different *concern*: that registry
/// mirrors durable agent definitions/session-resume state, while this one
/// tracks live, ephemeral reachability for message forwarding — entries
/// here are written at reactive-register time and removed at unregister;
/// any a crashed channel leaves behind are dropped by the startup sweep.
///
/// Returns `None` only if the global shared root can't be resolved —
/// caller treats this as "cross-channel delivery disabled," falling back
/// to same-channel-only Tier 2 (no behavior regression).
pub fn resolve_shared_reactive_dir() -> Option<PathBuf> {
    resolve_host_root().map(|h| h.join("agents").join("reactive"))
}

/// Resolve the GLOBAL `<home>/shared/lan/instances/` directory: one file per
/// LAN-enabled AgentMux instance on this host, so whichever instance holds
/// the UDP probe port can list the others as `siblings`
/// (SPEC_LAN_FLEET_FEED_2026_10_03.md §3). Beside `agents/`, not inside the
/// reactive registry: these are instances, not agents.
pub fn resolve_shared_lan_instances_dir() -> Option<PathBuf> {
    resolve_host_root().map(|h| h.join("lan").join("instances"))
}

/// Resolve the GLOBAL `<home>/shared/instances/` directory: one record per running srv on this
/// machine, agents or not, so one instance can name and reach another
/// (`backend::instance_registry`). Not the LAN sibling directory above, which lists only
/// LAN-enabled instances and holds the LAN key instead of the auth key.
pub fn resolve_shared_instances_dir() -> Option<PathBuf> {
    resolve_host_root().map(|h| h.join("instances"))
}

/// Resolve the GLOBAL `<home>/shared/agents/transcripts/` directory.
///
/// Sibling of [`resolve_shared_registry_dir`] / [`resolve_shared_definitions_dir`]:
/// the agent's *conversation transcript* is the last per-channel agent surface
/// (definitions, instances, workspaces, and auth all became global in
/// #1387–#1396). Backing the `agent:<defId>:current` FileStore zone with a store
/// rooted here makes a conversation load when you open the agent from *any*
/// build/channel — the open path reads the same zone regardless of which channel
/// wrote it. See `docs/analysis/ANALYSIS_CROSS_CHANNEL_CONVERSATION_HISTORY_2026_06_14.md`.
///
/// Returns `None` only if the global shared root can't be resolved — caller
/// treats this as "global transcripts disabled" and falls back to the
/// per-channel store.
pub fn resolve_shared_transcripts_dir() -> Option<PathBuf> {
    resolve_state_root().map(|h| h.join("agents").join("transcripts"))
}

/// Resolve `~/.agentmux/shared/identity-store.db` — the permanently-global
/// store for agent→account links, bundles, drone definitions,
/// muxbus credentials, per-agent M2M credentials, native memory, and cron
/// jobs. See `docs/specs/SPEC_IDENTITY_STORE_SPLIT_2026_08_17.md`.
///
/// Unlike [`resolve_shared_store_path`], this is **never** redirected by
/// [`agentmux_common::isolated_auth_enabled`] — none of the tables this
/// store holds have a legitimate per-channel-isolation use case (that
/// audit is §2.3 of the design doc above). Uses the same
/// `AGENTMUX_HOME_OVERRIDE`/`AGENTMUX_SHARED_DIR` resolution as every
/// other `resolve_shared_*` function in this file, via
/// [`resolve_state_root`], so tests/overrides behave consistently.
/// Returns `None` only when the shared root itself can't be resolved.
pub fn resolve_identity_store_path() -> Option<std::path::PathBuf> {
    resolve_state_root().map(|h| h.join("identity-store.db"))
}

/// Where this channel keeps its own work store (the Kanban queue, Presence
/// claims, coordination posts, the Jobs ledger and scheduled jobs), or `None`
/// when it shares the host's: any build but a `task dev` one, or a dev build with
/// `AGENTMUX_ISOLATED_WORK=0`. See [`crate::registry::work_store`].
///
/// The channel's instance dir, which outlives a version bump; `fallback_dir`
/// (the version's db dir) only when a bare run has no instance dir, so an
/// isolated channel never falls back to the shared files.
pub fn resolve_isolated_work_store_path(fallback_dir: &std::path::Path) -> Option<std::path::PathBuf> {
    // A channel with state of its own works from the host's queue, unless it is bound to a gateway other than
    // production: its boards, tasks and cloud-read consent then stay in a work store of its own.
    let own_gateway = agentmux_common::channel_state_is_own() && !crate::muxbus::gateway::configured_is_production();
    if !crate::registry::work_store::isolated_work_enabled() && !own_gateway {
        return None;
    }
    let dir = std::env::var_os("AGENTMUX_INSTANCE_DIR")
        .filter(|d| !d.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| fallback_dir.to_path_buf());
    Some(dir.join("work-store.db"))
}

/// The GLOBAL `<home>/shared/container-agent-folders/` directory: one small file per folder a container
/// agent has run in (`backend::mcp_folder_rule`). Every version and channel of an install reads the same
/// marks, and an upgrade, the removal of an old version and the deletion of an agent leave them. A mark is
/// plain text, written once and never changed, the same whichever srv writes it: so it is read and written
/// by a srv that has given the shared stores up to a srv of another version too.
pub fn resolve_shared_container_agent_folders_dir() -> Option<PathBuf> {
    host_root_ignoring_deferral().map(|h| h.join("container-agent-folders"))
}

/// The GLOBAL `<home>/shared/folder-overlap-choices/` directory: one small file per pair of agents whose folders
/// overlap (`backend::folder_overlap`), written when the person goes ahead. Like the marks of
/// [`resolve_shared_container_agent_folders_dir`] it outlives an upgrade and is bound into no container.
pub fn resolve_shared_folder_overlap_choices_dir() -> Option<PathBuf> {
    host_root_ignoring_deferral().map(|h| h.join("folder-overlap-choices"))
}

/// The root of this channel's user state: accounts, agent definitions and registry, transcripts, provider logins,
/// the identity stores. Deliberately UNAFFECTED by `isolated_auth_enabled()`: callers that need the true
/// `~/.agentmux` home (e.g. `migrations/runner.rs`'s `MigrationContext.home`) call [`resolve_agentmux_home`]
/// instead of deriving it from this or from `resolve_shared_store_path()`, which does vary with isolation.
pub fn resolve_state_root() -> Option<PathBuf> {
    // A srv that gave the folder up to an earlier srv of another version runs as if there were none.
    if crate::registry::shared_guard::deferred() {
        return None;
    }
    state_root_ignoring_deferral()
}

/// The same root while this srv has given the folder up: only for a plain file it reads and never
/// writes (the jekt audit file), where an earlier srv's lines are still the account's record.
pub fn state_root_ignoring_deferral() -> Option<PathBuf> {
    // A test's home override puts everything under one root; otherwise the launcher's state folder, else the host's.
    if std::env::var_os("AGENTMUX_HOME_OVERRIDE").is_some_and(|s| !s.is_empty()) {
        return host_root_ignoring_deferral();
    }
    if let Some(s) = std::env::var_os("AGENTMUX_STATE_DIR").filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(s));
    }
    host_root_ignoring_deferral()
}

/// The folder the machine shares between channels: the records that let one instance find another, the locks,
/// the provider CLI installs and tools. It holds no user state (`agentmux_common::data_paths::HOST_COORDINATION`).
pub fn resolve_host_root() -> Option<PathBuf> {
    if crate::registry::shared_guard::deferred() {
        return None;
    }
    host_root_ignoring_deferral()
}

/// The host folder while this srv has given the shared folder up.
pub fn host_root_ignoring_deferral() -> Option<PathBuf> {
    // `var_os` throughout: a path that isn't valid UTF-8 must not read as unset.
    if let Some(s) = std::env::var_os("AGENTMUX_HOME_OVERRIDE") {
        if !s.is_empty() {
            // The override is the ~/.agentmux root, with the shared dir at root/shared.
            return Some(PathBuf::from(s).join("shared"));
        }
    }
    if let Some(s) = std::env::var_os("AGENTMUX_SHARED_DIR") {
        if !s.is_empty() {
            return Some(PathBuf::from(s));
        }
    }
    // Fallible on purpose: callers across migrations/runner, bootstrap, reactive, muxspect and native-memory
    // rely on None to disable cleanly ("No shared root (CI, a bare cargo run) — nothing to re-key").
    crate::srv_info::agentmux_root().map(|root| root.join("shared"))
}

/// The `~/.agentmux` root itself: the host folder's parent.
pub fn resolve_agentmux_home() -> Option<PathBuf> {
    resolve_host_root().and_then(|shared| shared.parent().map(PathBuf::from))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Process-global env access — shared with migrations::runner and
    // migrations::m0011_shared_store_backfill's tests, which mutate the SAME
    // AGENTMUX_ISOLATED_AUTH/AGENTMUX_INSTANCE_DIR vars. A module-local lock
    // only serializes tests within this file; Cargo runs a crate's tests in
    // one multi-threaded process, so a local-only lock still let this
    // module's tests race against those two (reagent/codex on PR #2318).
    use crate::test_support::ISOLATED_AUTH_ENV_LOCK as ENV_LOCK;

    fn clear() {
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
        std::env::remove_var("AGENTMUX_DATA_DIR");
        std::env::remove_var("AGENTMUX_SHARED_DIR");
        std::env::remove_var("AGENTMUX_ISOLATED_AUTH");
        std::env::remove_var("AGENTMUX_ISOLATED_WORK");
        std::env::remove_var("AGENTMUX_INSTANCE_DIR");
        std::env::remove_var("AGENTMUX_CHANNEL");
        std::env::remove_var("AGENTMUX_STATE_DIR");
        std::env::remove_var("AGENTMUX_SETTINGS_DIR");
        std::env::remove_var("AGENTMUX_MUXBUS_REST_URL");
    }

    #[test]
    fn a_build_with_its_own_work_store_keeps_it_in_the_instance_dir() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        std::env::set_var("AGENTMUX_ISOLATED_WORK", "1");
        std::env::set_var("AGENTMUX_INSTANCE_DIR", "/tmp/test-home/dev/some-branch");
        let fallback = PathBuf::from("/tmp/test-home/dev/some-branch/v/db");
        assert_eq!(
            resolve_isolated_work_store_path(&fallback),
            Some(PathBuf::from("/tmp/test-home/dev/some-branch/work-store.db"))
        );
        // A bare run with no instance dir still never falls back to the host's files.
        std::env::remove_var("AGENTMUX_INSTANCE_DIR");
        assert_eq!(resolve_isolated_work_store_path(&fallback), Some(fallback.join("work-store.db")));
        clear();
    }

    #[test]
    fn opting_out_shares_the_hosts_work_store() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        std::env::set_var("AGENTMUX_ISOLATED_WORK", "0");
        std::env::set_var("AGENTMUX_INSTANCE_DIR", "/tmp/test-home/dev/some-branch");
        assert_eq!(resolve_isolated_work_store_path(&PathBuf::from("/x")), None);
        clear();
    }

    /// The marks of folders a container agent ran in are in the shared folder, wherever this version's data is.
    #[test]
    fn the_container_agent_folder_marks_are_in_the_shared_folder_not_in_a_versions_data() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        let saved = std::env::var_os("AGENTMUX_DATA_HOME");
        std::env::set_var("AGENTMUX_SHARED_DIR", "/tmp/test-home/shared");
        std::env::set_var("AGENTMUX_DATA_HOME", "/tmp/test-home/channels/stable/versions/1.0.0/data");
        let one = resolve_shared_container_agent_folders_dir().unwrap();
        std::env::set_var("AGENTMUX_DATA_HOME", "/tmp/test-home/channels/beta/versions/2.0.0/data");
        let other = resolve_shared_container_agent_folders_dir().unwrap();
        match saved {
            Some(v) => std::env::set_var("AGENTMUX_DATA_HOME", v),
            None => std::env::remove_var("AGENTMUX_DATA_HOME"),
        }
        clear();
        assert_eq!(one, PathBuf::from("/tmp/test-home/shared/container-agent-folders"));
        assert_eq!(one, other, "one folder for every version and channel");
    }

    #[test]
    fn override_wins() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        // The override is the ~/.agentmux root; the global registry lives at
        // root/shared/agents/registry (P0.3 re-root).
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", "/tmp/test-home");
        let r = resolve_shared_registry_dir().unwrap();
        assert_eq!(
            r,
            PathBuf::from("/tmp/test-home/shared/agents/registry")
        );
        clear();
    }

    #[test]
    fn registry_uses_shared_dir_and_ignores_data_dir() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        // The instance registry is GLOBAL now: it resolves from the shared
        // root, NOT by walking up the per-version AGENTMUX_DATA_DIR (which
        // would land in the current channel). Set both and confirm the
        // channel-scoped data dir is ignored.
        std::env::set_var("AGENTMUX_SHARED_DIR", "/home/user/.agentmux/shared");
        std::env::set_var(
            "AGENTMUX_DATA_DIR",
            "/home/user/.agentmux/channels/stable/versions/0.44.2/data",
        );
        let r = resolve_shared_registry_dir().unwrap();
        assert_eq!(
            r,
            PathBuf::from("/home/user/.agentmux/shared/agents/registry")
        );
        // Sibling of the definition store — both under shared/agents/.
        let d = resolve_shared_definitions_dir().unwrap();
        assert_eq!(r.parent(), d.parent());
        clear();
    }

    #[test]
    fn falls_back_to_home() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        // No env set — uses dirs::home_dir()/.agentmux/shared. Non-None.
        assert!(resolve_shared_registry_dir().is_some());
    }

    #[test]
    fn reactive_dir_uses_shared_dir() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        std::env::set_var("AGENTMUX_SHARED_DIR", "/home/user/.agentmux/shared");
        let r = resolve_shared_reactive_dir().unwrap();
        assert_eq!(
            r,
            PathBuf::from("/home/user/.agentmux/shared/agents/reactive")
        );
        clear();
    }

    #[test]
    fn reactive_dir_override_wins() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", "/tmp/test-home");
        let r = resolve_shared_reactive_dir().unwrap();
        assert_eq!(
            r,
            PathBuf::from("/tmp/test-home/shared/agents/reactive")
        );
        clear();
    }

    #[test]
    fn reactive_dir_is_sibling_of_registry_dir() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        std::env::set_var("AGENTMUX_SHARED_DIR", "/home/user/.agentmux/shared");
        let reactive = resolve_shared_reactive_dir().unwrap();
        let registry = resolve_shared_registry_dir().unwrap();
        assert_eq!(reactive.parent(), registry.parent());
        clear();
    }

    #[test]
    fn definitions_dir_uses_shared_dir() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        std::env::set_var("AGENTMUX_SHARED_DIR", "/home/user/.agentmux/shared");
        let r = resolve_shared_definitions_dir().unwrap();
        assert_eq!(
            r,
            PathBuf::from("/home/user/.agentmux/shared/agents/definitions")
        );
        clear();
    }

    #[test]
    fn definitions_dir_override_wins() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", "/tmp/test-home");
        let r = resolve_shared_definitions_dir().unwrap();
        // Override is the ~/.agentmux root; shared lives at root/shared.
        assert_eq!(
            r,
            PathBuf::from("/tmp/test-home/shared/agents/definitions")
        );
        clear();
    }

    #[test]
    fn shared_store_path_default_is_global_on_stable_channel() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", "/tmp/test-home");
        // Isolation flag unset on the real release channel, with an instance
        // dir present: shared, as on every channel since
        // SPEC_SHARED_AUTH_ACROSS_CHANNELS_2026_10_03.md.
        std::env::set_var("AGENTMUX_CHANNEL", "stable");
        std::env::set_var("AGENTMUX_INSTANCE_DIR", "/tmp/test-home/dev/some-branch");
        let r = resolve_shared_store_path().unwrap();
        assert_eq!(r, PathBuf::from("/tmp/test-home/shared/store.db"));
        clear();
    }

    #[test]
    fn shared_store_path_default_is_global_when_channel_unset() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", "/tmp/test-home");
        // No AGENTMUX_CHANNEL at all (e.g. bare `cargo test`) — stay
        // global rather than guess. Isolation flag also unset.
        std::env::set_var("AGENTMUX_INSTANCE_DIR", "/tmp/test-home/dev/some-branch");
        let r = resolve_shared_store_path().unwrap();
        assert_eq!(r, PathBuf::from("/tmp/test-home/shared/store.db"));
        clear();
    }

    #[test]
    fn shared_store_path_is_global_by_default_on_every_channel() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", "/tmp/test-home");
        // SPEC_SHARED_AUTH_ACROSS_CHANNELS_2026_10_03.md: no AGENTMUX_ISOLATED_AUTH
        // set at all — a dev branch and a local-package build share the global
        // store, like `stable`. Only an explicit `=1` isolates.
        for channel in ["dev-some-branch", "local-main-b28b7a-051fbf53"] {
            std::env::set_var("AGENTMUX_CHANNEL", channel);
            std::env::set_var("AGENTMUX_INSTANCE_DIR", "/tmp/test-home/dev/some-branch");
            let r = resolve_shared_store_path().unwrap();
            assert_eq!(
                r,
                PathBuf::from("/tmp/test-home/shared/store.db"),
                "{channel}: channels share the global store by default"
            );
        }
        clear();
    }

    #[test]
    fn shared_store_path_explicit_opt_out_stays_global_on_non_stable_channel() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", "/tmp/test-home");
        std::env::set_var("AGENTMUX_CHANNEL", "dev-some-branch");
        std::env::set_var("AGENTMUX_ISOLATED_AUTH", "0");
        std::env::set_var("AGENTMUX_INSTANCE_DIR", "/tmp/test-home/dev/some-branch");
        let r = resolve_shared_store_path().unwrap();
        assert_eq!(
            r,
            PathBuf::from("/tmp/test-home/shared/store.db"),
            "AGENTMUX_ISOLATED_AUTH=0 keeps the global store on a non-stable channel"
        );
        clear();
    }

    #[test]
    fn shared_store_path_isolated_uses_instance_dir() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", "/tmp/test-home");
        std::env::set_var("AGENTMUX_ISOLATED_AUTH", "1");
        std::env::set_var("AGENTMUX_INSTANCE_DIR", "/tmp/test-home/dev/some-branch");
        let r = resolve_shared_store_path().unwrap();
        assert_eq!(
            r,
            PathBuf::from("/tmp/test-home/dev/some-branch/identity-store.db"),
            "isolated shared store must live under the channel's own instance dir"
        );
        clear();
    }

    // SPEC_IDENTITY_STORE_SPLIT_2026_08_17.md — the regression class P3
    // asks for: prove `resolve_identity_store_path` never varies by
    // channel/isolation, the way `resolve_shared_store_path` deliberately
    // does. This is the exact test the design doc's audit (§2.3) found
    // missing for every non-account table in the old shared store.
    #[test]
    fn identity_store_path_is_global_on_stable_channel() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", "/tmp/test-home");
        std::env::set_var("AGENTMUX_CHANNEL", "stable");
        let r = resolve_identity_store_path().unwrap();
        assert_eq!(r, PathBuf::from("/tmp/test-home/shared/identity-store.db"));
        clear();
    }

    #[test]
    fn identity_store_path_stays_global_on_non_stable_channel() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", "/tmp/test-home");
        // The identity store is global whatever the channel or the isolation
        // flag: a non-stable (local/dev/portable — i.e. every version bump)
        // channel must NOT redirect this path anywhere per-channel.
        std::env::set_var("AGENTMUX_CHANNEL", "local-somebranch-abcd1234-ef56789a");
        std::env::set_var("AGENTMUX_INSTANCE_DIR", "/tmp/test-home/channels/local-somebranch-abcd1234-ef56789a");
        let r = resolve_identity_store_path().unwrap();
        assert_eq!(
            r,
            PathBuf::from("/tmp/test-home/shared/identity-store.db"),
            "identity store must stay global on a non-stable channel — this is the exact \
             regression class that broke conversation continuity across a version bump \
             (docs/specs/REPORT_HISTORY_CONTINUITY_ACROSS_VERSION_UPGRADE_2026_08_17.md)"
        );
        clear();
    }

    #[test]
    fn identity_store_path_stays_global_even_with_isolated_auth_explicitly_on() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", "/tmp/test-home");
        std::env::set_var("AGENTMUX_CHANNEL", "local-somebranch-abcd1234-ef56789a");
        std::env::set_var("AGENTMUX_INSTANCE_DIR", "/tmp/test-home/channels/local-somebranch-abcd1234-ef56789a");
        // Explicit isolation (the flag account testing relies on for
        // db_accounts / identities_dir()) must have NO effect here — this
        // store never had a legitimate isolation use case (design doc §2.3).
        std::env::set_var("AGENTMUX_ISOLATED_AUTH", "1");
        let r = resolve_identity_store_path().unwrap();
        assert_eq!(r, PathBuf::from("/tmp/test-home/shared/identity-store.db"));
        clear();
    }

    #[test]
    fn identity_store_path_diverges_from_shared_store_path_under_isolation() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", "/tmp/test-home");
        std::env::set_var("AGENTMUX_CHANNEL", "local-somebranch-abcd1234-ef56789a");
        std::env::set_var("AGENTMUX_INSTANCE_DIR", "/tmp/test-home/channels/local-somebranch-abcd1234-ef56789a");
        std::env::set_var("AGENTMUX_ISOLATED_AUTH", "1");
        // Deliberately proves the two resolvers now disagree under
        // isolation — resolve_shared_store_path (accounts, still
        // isolatable for account testing) redirects per-channel;
        // resolve_identity_store_path (links/bundles/drones/muxbus) does
        // not. If a future change accidentally re-couples them, this test
        // fails immediately instead of silently reintroducing the bug.
        let identity = resolve_identity_store_path().unwrap();
        let shared = resolve_shared_store_path().unwrap();
        assert_ne!(
            identity, shared,
            "identity store and shared store must resolve to DIFFERENT paths under isolation \
             — same failure mode as identities_dir() vs identity_history_dir(), see \
             docs/specs/SPEC_IDENTITY_STORE_SPLIT_2026_08_17.md §3.1"
        );
        clear();
    }

    #[test]
    fn identity_store_path_default_is_global_when_channel_unset() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", "/tmp/test-home");
        // No AGENTMUX_CHANNEL at all — same as resolve_shared_store_path's
        // own conservative-stays-global default, but here it's not even a
        // "default": there's no isolation branch to fall into at all.
        let r = resolve_identity_store_path().unwrap();
        assert_eq!(r, PathBuf::from("/tmp/test-home/shared/identity-store.db"));
        clear();
    }

    #[test]
    fn identity_store_path_is_sibling_of_shared_store_path() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", "/tmp/test-home");
        std::env::set_var("AGENTMUX_CHANNEL", "stable");
        // Both identity-store.db and store.db live directly under shared/ —
        // NOT under shared/agents/ (that's resolve_shared_registry_dir's
        // level, one directory deeper).
        let identity = resolve_identity_store_path().unwrap();
        let shared = resolve_shared_store_path().unwrap();
        assert_eq!(identity.parent(), shared.parent());
        clear();
    }

    #[test]
    fn shared_store_path_isolated_without_instance_dir_falls_back() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", "/tmp/test-home");
        std::env::set_var("AGENTMUX_ISOLATED_AUTH", "1");
        // AGENTMUX_INSTANCE_DIR deliberately left unset — e.g. a bare
        // `cargo run` outside the launcher. Must degrade to the global
        // path rather than returning None unnecessarily.
        let r = resolve_shared_store_path().unwrap();
        assert_eq!(r, PathBuf::from("/tmp/test-home/shared/store.db"));
        clear();
    }

    /// A channel with its own state: the launcher's shared folder and a state folder beside the instance.
    fn own_state(settings_text: Option<&str>) -> tempfile::TempDir {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path();
        std::env::set_var("AGENTMUX_SHARED_DIR", root.join("shared"));
        std::env::set_var("AGENTMUX_STATE_DIR", root.join("channels/staging/state"));
        std::env::set_var("AGENTMUX_INSTANCE_DIR", root.join("channels/staging"));
        std::env::set_var("AGENTMUX_CHANNEL", "staging");
        // The test binary runs from a source tree, which reads as a `task dev` build and keeps its own work store.
        std::env::set_var("AGENTMUX_ISOLATED_WORK", "0");
        std::env::set_var("AGENTMUX_SETTINGS_DIR", root.join("settings"));
        std::fs::create_dir_all(root.join("settings")).unwrap();
        if let Some(text) = settings_text {
            std::fs::write(root.join("settings/settings.json"), text).unwrap();
        }
        tmp
    }

    #[test]
    fn a_channel_with_its_own_state_keeps_user_state_out_of_the_shared_folder() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        let tmp = own_state(None);
        let (shared, state) = (tmp.path().join("shared"), tmp.path().join("channels/staging/state"));
        assert_eq!(resolve_state_root(), Some(state.clone()));
        assert_eq!(resolve_host_root(), Some(shared.clone()));
        assert_eq!(resolve_shared_store_path(), Some(state.join("store.db")));
        assert_eq!(resolve_identity_store_path(), Some(state.join("identity-store.db")));
        assert_eq!(resolve_shared_registry_dir(), Some(state.join("agents/registry")));
        assert_eq!(resolve_shared_definitions_dir(), Some(state.join("agents/definitions")));
        assert_eq!(resolve_shared_transcripts_dir(), Some(state.join("agents/transcripts")));
        // What the machine shares is still the shared folder.
        assert_eq!(resolve_shared_instances_dir(), Some(shared.join("instances")));
        assert_eq!(resolve_shared_reactive_dir(), Some(shared.join("agents/reactive")));
        assert_eq!(resolve_agentmux_home(), Some(tmp.path().to_path_buf()));
        clear();
    }

    #[test]
    fn a_channel_on_production_works_from_the_hosts_queue() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        let tmp = own_state(Some(r#"{ "cloud:gateway": "production" }"#));
        assert_eq!(resolve_isolated_work_store_path(tmp.path()), None, "production: the host's queue");
        std::fs::write(tmp.path().join("settings/settings.json"), "{}").unwrap();
        assert_eq!(resolve_isolated_work_store_path(tmp.path()), None, "no setting means production");
        clear();
    }

    #[test]
    fn a_channel_bound_to_another_gateway_keeps_its_own_work_store() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        let tmp = own_state(Some(r#"{ "cloud:gateway": "staging" }"#));
        assert_eq!(resolve_isolated_work_store_path(tmp.path()), Some(tmp.path().join("channels/staging/work-store.db")));
        std::fs::write(tmp.path().join("settings/settings.json"), r#"{ "cloud:gateway": "https://gateway.example.org" }"#).unwrap();
        assert_eq!(resolve_isolated_work_store_path(tmp.path()), Some(tmp.path().join("channels/staging/work-store.db")));
        clear();
        let tmp = own_state(None);
        std::env::set_var("AGENTMUX_MUXBUS_REST_URL", "http://127.0.0.1:1");
        assert!(resolve_isolated_work_store_path(tmp.path()).is_some(), "a local relay is not production");
        clear();
    }

    #[test]
    fn stable_with_the_shared_folder_as_its_state_is_not_an_own_state_channel() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        let tmp = tempfile::TempDir::new().unwrap();
        std::env::set_var("AGENTMUX_SHARED_DIR", tmp.path().join("shared"));
        std::env::set_var("AGENTMUX_STATE_DIR", tmp.path().join("shared"));
        assert!(!agentmux_common::channel_state_is_own());
        assert_eq!(resolve_state_root(), resolve_host_root());
        assert_eq!(resolve_shared_store_path(), Some(tmp.path().join("shared/store.db")));
        clear();
    }
}

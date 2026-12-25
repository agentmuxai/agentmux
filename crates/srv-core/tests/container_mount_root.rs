// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a container mounts from the AgentMux folder stays at the same path when AgentMux is upgraded: a mount source that
//! moves with the version reads as a changed container, which is then removed and made again, with whatever was installed
//! in it.
//!
//! Its own test binary: it sets the process's environment and captures the root, as srv's `main` does.

// This binary must hold this checkout's code (`agentmux_common::checkout`).
agentmux_common::checkout_guard!();

#[test]
fn the_git_hooks_a_container_mounts_are_not_under_a_versions_data_folder() {
    let root = tempfile::tempdir().unwrap();
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
    std::env::set_var("AGENTMUX_DATA_HOME", root.path());
    agentmux_srv_core::srv_info::capture_home_dir();
    // What srv does once it has started: this version's data folder answers for the root from here on.
    std::env::set_var("AGENTMUX_DATA_HOME", root.path().join("channels").join("stable").join("versions").join("1.0.0").join("data"));

    let hooks = agentmux_srv_core::identity::github_hooks::hooks_dir().expect("hooks are written");
    assert_eq!(hooks.parent(), Some(root.path()), "got {}", hooks.display());
}

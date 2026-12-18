// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Shared test fixture for the CLI install/prune/uninstall test modules.

use std::path::Path;

use agentmux_common::DataPaths;

/// Portable `DataPaths` rooted at a temporary directory.
pub(crate) fn paths_in(root: &Path) -> DataPaths {
    let version_dir = root.join("channels").join("c").join("versions").join("1.0.0");
    DataPaths {
        home_dir: root.to_path_buf(),
        instance_dir: root.join("channels").join("c"),
        channel: "c".to_string(),
        data_dir: version_dir.join("data"),
        config_dir: root.join("channels").join("c").join("config"),
        logs_dir: version_dir.join("logs"),
        cef_cache_dir: version_dir.join("cef-cache"),
        agents_dir: root.join("channels").join("c").join("agents"),
        instance_runtime_dir: version_dir.join("runtime"),
        shared_dir: root.join("shared"),
        state_dir: root.join("shared"),
        mode: agentmux_common::RuntimeMode::Portable,
    }
}

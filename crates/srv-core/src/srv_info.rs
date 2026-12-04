// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What srv tells a UI about the machine it runs on: sent as the `srvinfo`
//! event on every WebSocket connect (`server/websocket.rs`). A UI shows these
//! names and builds paths from the home directory, and the paths have to be
//! srv's, which is only the same machine as the UI's when the UI is the
//! desktop app.

use std::sync::OnceLock;

/// The account-wide AgentMux root (`~/.agentmux`, or its override) as it was
/// when srv started. Read before startup sets `AGENTMUX_DATA_HOME` to the data
/// directory (`bootstrap/stores.rs`), after which the same resolver answers
/// with the data directory instead.
static HOME_DIR: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();

/// Record the AgentMux root. Call first thing in `main`, before anything
/// changes the environment.
pub fn capture_home_dir() {
    let _ = HOME_DIR.set(
        // Kept as a PathBuf: a root that isn't valid UTF-8 must still name
        // the same directory. Only the `srvinfo` payload stringifies it.
        agentmux_common::data_paths::agentmux_root().ok(),
    );
}

/// The account-wide AgentMux root captured at startup (`capture_home_dir`).
pub fn agentmux_home() -> Option<std::path::PathBuf> {
    HOME_DIR.get().cloned().flatten()
}

/// The account-wide AgentMux root, for code that means `~/.agentmux` itself
/// (`archives/`, `channels/`, `shared/`). Inside srv, after startup,
/// `agentmux_common::data_paths::agentmux_root()` answers with this version's
/// data directory instead (see [`HOME_DIR`]); this answers with the root
/// captured before that. Only when no capture ran (tests, tools that don't
/// run srv's `main`) does it ask the resolver; a capture that ran and found
/// no root stays `None`, since asking now would get the data directory.
pub fn agentmux_root() -> Option<std::path::PathBuf> {
    match HOME_DIR.get() {
        Some(captured) => captured.clone(),
        None => agentmux_common::data_paths::agentmux_root().ok(),
    }
}

/// The `srvinfo` event: srv's version, and the machine it runs on.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct SrvInfo {
    pub version: String,
    /// srv's OS, as `process.platform` names it (`darwin`, `win32`, `linux`).
    pub platform: String,
    pub user_name: String,
    pub host_name: String,
    /// The account-wide AgentMux root on srv's machine (`~/.agentmux`, or its override).
    pub home_dir: Option<String>,
    /// Which of `desktop`, `headless` or `web` this srv is (`agentmux_common::server_kind`), decided once at start.
    pub server_kind: String,
    /// What this kind offers: one `capability id -> value name` per row of the capability table
    /// (docs/specs/SPEC_SERVER_KINDS_DESKTOP_HEADLESS_WEB_2026_12_04.md). The page asks it by id and never by kind.
    pub caps: std::collections::BTreeMap<String, String>,
}

/// The `data` of the `srvinfo` event.
pub fn srv_info(version: &str, host_name: &str) -> SrvInfo {
    SrvInfo {
        version: version.to_string(),
        platform: agentmux_common::platform_name::platform_name().to_string(),
        user_name: whoami::username(),
        host_name: host_name.to_string(),
        home_dir: agentmux_home().map(|p| p.to_string_lossy().into_owned()),
        server_kind: agentmux_common::server_kind::server_kind().name().to_string(),
        caps: agentmux_common::server_kind::caps().rows().into_iter().map(|(id, value)| (id.to_string(), value.to_string())).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srv_info_names_the_machine_and_the_version() {
        let info = serde_json::to_value(srv_info("1.2.3", "box")).unwrap();
        assert_eq!(info["version"], "1.2.3");
        assert_eq!(info["hostName"], "box");
        assert_eq!(
            info["platform"],
            agentmux_common::platform_name::platform_name()
        );
        assert_eq!(info["userName"], whoami::username());
        assert!(info.get("homeDir").is_some());
    }

    #[test]
    fn srv_info_says_the_kind_and_every_capability_of_it() {
        let info = serde_json::to_value(srv_info("1.2.3", "box")).unwrap();
        // The kind is unset in a test, which is Desktop.
        assert_eq!(info["serverKind"], "desktop");
        let caps = info["caps"].as_object().unwrap();
        let rows = agentmux_common::server_kind::caps_for(agentmux_common::server_kind::ServerKind::Desktop).rows();
        assert_eq!(caps.len(), rows.len());
        for (id, value) in rows {
            assert_eq!(caps[id], value, "{id}");
        }
    }
}

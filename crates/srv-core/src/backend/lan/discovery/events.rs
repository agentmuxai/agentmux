// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The LAN discovery events' payloads (`mps_events`: `laninstances`, `:error`, `:health`).

use serde::Serialize;

use super::LanInstance;

/// `laninstances`: the LAN peers this instance sees now.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct LanInstanceList(pub Vec<LanInstance>);

/// `laninstances:error`: why LAN discovery couldn't start, or a rebuild failed.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct LanDiscoveryError {
    pub error: String,
}

/// `laninstances:health`: whether this instance is discoverable on every LAN interface.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct LanDiscoverability {
    #[ts(type = r#""healthy" | "degraded" | "undiscoverable" | "off""#)]
    pub state: String,
    /// IPv4 addresses the service was expected on but never announced on.
    pub missing: Vec<String>,
    /// Daemon rebuilds the watchdog has already tried.
    pub rebuilds: u32,
    /// Why it cannot announce, when this program knows. `macos-local-network`: macOS has not allowed this program on the local
    /// network (System Settings > Privacy & Security > Local Network); it refuses every send, silently, until the person turns the
    /// switch on. Absent when the cause is not known or there is no problem.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = r#""macos-local-network""#)]
    pub blocked_by: Option<String>,
}

/// The value of [`LanDiscoverability::blocked_by`] for macOS's Local Network switch.
pub const BLOCKED_BY_MACOS_LOCAL_NETWORK: &str = "macos-local-network";

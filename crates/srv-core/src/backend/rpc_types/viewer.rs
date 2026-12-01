// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Wire types for pairing a device with the viewer listener (`viewer.*`,
//! agentmux-mobile's SPEC_AGENT_STATUS_AND_LIVE_PANE_FEED_2026_10_07 §13.2).

use serde::{Deserialize, Serialize};

/// `viewer.pair-start`: the `agentmux://pair` URL the QR carries, and when its
/// code stops working (unix ms).
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ViewerPairStartResult {
    pub url: String,
    #[ts(type = "number")]
    pub expires_ms: i64,
}

/// One paired device in `viewer.devices`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ViewerDeviceInfo {
    pub device_id: String,
    pub device_name: String,
    #[ts(type = "number")]
    pub created_ms: i64,
    /// 0 until the device's first request after pairing.
    #[ts(type = "number")]
    pub last_seen_ms: i64,
    /// The owner let it send to agents as the user.
    pub can_send: bool,
    /// It paired with a key, so it can sign what it sends. A device without
    /// one must pair again before it can be allowed to send.
    pub has_key: bool,
    /// `phone` or `computer` (another computer's remote panes).
    pub device_kind: String,
    /// The host's person stopped its viewing (`viewer.stop-watching`): it opens no feed until allowed again.
    pub viewing_stopped: bool,
}

/// One paired device watching one agent, in `viewer.watching`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ViewerWatchInfo {
    pub device_id: String,
    pub device_name: String,
    /// `phone` or `computer`.
    pub device_kind: String,
    /// The agent's name.
    pub agent: String,
    /// The agent's pane here, so the pane can say it is being viewed; absent when the agent is no longer registered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub block_id: Option<String>,
    /// When its feed of the agent opened (unix ms).
    #[ts(type = "number")]
    pub since_ms: i64,
    /// When it last sent the agent a message (unix ms); absent when it hasn't since srv started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub last_sent_ms: Option<i64>,
}

/// `viewer.watching`: who watches which agent now, and the time srv answered (unix ms).
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ViewerWatchingResult {
    pub watching: Vec<ViewerWatchInfo>,
    #[ts(type = "number")]
    pub now_ms: i64,
}

/// `viewer.stop-watching`: end a paired device's open feeds now and open none until it is allowed again (`resume`),
/// without revoking it. Held until srv restarts.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandViewerStopWatchingData {
    pub device_id: String,
    /// Allow a stopped device to watch again instead.
    #[serde(default)]
    #[ts(optional)]
    pub resume: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ViewerStopWatchingResult {
    /// How many of its open feeds were closed.
    #[ts(type = "number")]
    pub feeds_closed: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ViewerDevicesResult {
    pub devices: Vec<ViewerDeviceInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandViewerRevokeData {
    pub device_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ViewerRevokeResult {
    /// False when no such device was paired.
    pub revoked: bool,
    /// How many of its open feeds were closed.
    #[ts(type = "number")]
    pub feeds_closed: usize,
}

/// `viewer.can-send`: let a paired device send to agents as the user, or
/// stop it (agentmux-mobile's SPEC_SEND_FROM_THE_PHONE_2026_10_13 §4).
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandViewerCanSendData {
    pub device_id: String,
    pub can_send: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ViewerCanSendResult {
    pub can_send: bool,
}

/// `viewer.agent-hidden`: read an agent's "hide from paired devices" flag, or
/// set it when `hidden` is given. `agent_id` is the definition id.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandViewerAgentHiddenData {
    pub agent_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub hidden: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ViewerAgentHiddenResult {
    pub hidden: bool,
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Wire types for `pins.list`, `pins.forget` and `pins.adopt`: the keys and
//! installs this machine has pinned to the names of agents that speak to it
//! from elsewhere, for the operator's screen. Only the operator's own window
//! may call any of them.

use serde::{Deserialize, Serialize};

/// Data for `COMMAND_PINS_LIST`: nothing to ask.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandPinsListData {}

/// Data for `COMMAND_PINS_FORGET` and `COMMAND_PINS_ADOPT`: which pin.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandPinsChangeData {
    /// `lan` (the key pinned to a name on the local network) or `wan` (the
    /// install pinned to a name through the cloud).
    pub kind: String,
    pub agent_id: String,
    /// Required for `wan`: the channel the pin is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub channel: Option<String>,
    /// Required for `pins.adopt`: what the screen showed as the refused key
    /// (its fingerprint) or install (its label). The adoption is refused if
    /// what srv has refused for the name is no longer that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expect: Option<String>,
}

/// Data for `COMMAND_PINS_ASK_ANSWER`: the person's answer to one ask, by its id. It carries nothing else: what changes is what the
/// card showed, as srv kept it.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandPinsAskAnswerData {
    pub id: String,
    pub allow: bool,
}

/// How an answer came out: `changed` (allowed, and the pin moved or was forgotten), `declined`, or `gone` (the ask had ended, or
/// was replaced, so nothing changed).
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PinsAskAnswerResult {
    pub outcome: String,
}

/// `pins.asks`: the asks waiting for the person, for a window that starts after they were made.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PinsAsksResult {
    pub asks: Vec<crate::backend::pin_asks::PinAsk>,
}

/// Every pin, as the screen lists them.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PinnedSendersResult {
    pub lan: Vec<LanPinInfo>,
    pub wan: Vec<WanPinInfo>,
}

/// A name on the local network and the key pinned to it.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct LanPinInfo {
    pub agent_id: String,
    /// A short fingerprint of the pinned key (not the key).
    pub key_fp: String,
    /// When the key was first seen, epoch seconds.
    #[ts(type = "number")]
    pub pinned_at: i64,
    /// How many UID keys are pinned beside the name.
    pub uid_pins: u32,
    /// The last other key shown for the name since srv started, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub refused: Option<RefusedKeyInfo>,
    /// The host of the install that vouched for the pinned key, when the pin is bound to one. Only that
    /// install, or one it handed over to, moves the pin on its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub bound_to: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RefusedKeyInfo {
    pub key_fp: String,
    #[ts(type = "number")]
    pub last_seen_at: i64,
    pub count: u32,
    /// Why the key was not accepted, in a sentence, when srv has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub why: Option<String>,
    /// Which known reason it was not vouched for, as one word (`no_certificate`, `certificate_invalid`, `certificate_stale`,
    /// `install_not_trusted`, `install_of_another_person`, `install_revoked`, `bound_to_other_install`, `pin_not_bound`,
    /// `key_retired`, `other`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cause: Option<String>,
    /// What the install the pin is bound to says about the name, once it was asked: `holds_refused_key`, `holds_pinned_key`,
    /// `holds_other_key`, `not_here`, `no_answer` or `no_peer`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub host_says: Option<String>,
}

/// An agent name on a channel and the install pinned to speak for it.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WanPinInfo {
    pub agent_id: String,
    pub channel: String,
    /// The pinned install, as `host~id8`.
    pub instance: String,
    #[ts(type = "number")]
    pub pinned_at: i64,
    /// The last other install whose message for the name was refused, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub refused: Option<RefusedInstanceInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RefusedInstanceInfo {
    /// The install, as `host~id8`.
    pub instance: String,
    #[ts(type = "number")]
    pub last_seen_at: i64,
    pub count: u32,
    /// Always `another_install_speaks`: the pin is the first install the account listed for the name, and this one is another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cause: Option<String>,
}

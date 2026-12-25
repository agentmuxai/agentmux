// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Wire types for AgentMux Away's host side (`away.*`): pairing a browser of the same AgentMux Cloud account with this
//! computer, and ending it.

use serde::{Deserialize, Serialize};

/// `away.offer`: the one-time code the person types in the Console, and when it stops working (unix ms).
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AwayOfferResult {
    pub code: String,
    #[ts(type = "number")]
    pub expires_at: i64,
}

/// One browser paired with this computer in `away.pairings`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AwayPairingInfo {
    pub pairing_id: String,
    #[ts(type = "number")]
    pub created_ms: i64,
    pub revoked: bool,
    /// The check code this computer works out for the pairing (24 digits in six groups): the person compares it with the one the
    /// browser shows. Absent while the cloud has no browser key for the pairing.
    pub check_code: Option<String>,
    /// The person has compared the codes and confirmed: the browser can be let in.
    pub confirmed: bool,
    /// Disconnected on this computer, which already refuses it, while the cloud still lists it as paired: Disconnect again.
    pub ended_here: bool,
    /// The device id to allow again, when the person stopped this browser's viewing.
    pub stopped_device: Option<String>,
    /// No check code can come for this pairing any more: disconnect it and pair again.
    pub pair_again: bool,
    /// This computer ended the pairing because another key turned up for it. Kept until the person dismisses it.
    pub stopped_for_safety: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AwayPairingsResult {
    pub pairings: Vec<AwayPairingInfo>,
    /// Why the cloud's list could not be read. `pairings` then holds only the ones stopped for safety, which this computer keeps itself.
    #[serde(default)]
    pub list_error: Option<String>,
}

/// `away.revoke`: end one pairing for good. `mismatch` says the person ended it because the check codes did not match, `dismiss`
/// that the row they pressed said it was stopped for safety: only that takes such a pairing off the list.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandAwayRevokeData {
    pub pairing_id: String,
    #[serde(default)]
    #[ts(optional)]
    pub mismatch: Option<bool>,
    #[serde(default)]
    #[ts(optional)]
    pub dismiss: Option<bool>,
}

/// `away.confirm`: the person compared the check codes and says they match. `code` is the code the panel showed; it is worked
/// out again from what the cloud says now, so a key that changed in between is refused.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandAwayConfirmData {
    pub pairing_id: String,
    pub code: String,
}

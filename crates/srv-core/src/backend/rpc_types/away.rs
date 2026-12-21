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
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AwayPairingsResult {
    pub pairings: Vec<AwayPairingInfo>,
}

/// `away.revoke`: end one pairing for good.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandAwayRevokeData {
    pub pairing_id: String,
}

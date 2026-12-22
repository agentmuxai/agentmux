// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Wire type for `jekt.install_card`: this install's Jekt identity card and its fingerprint, for the person to copy from
//! Settings > Devices and pin in a standalone `jekt` (`jekt peer add`). Public values only, the same an agent reads with
//! `Identity` action `install_card`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct JektInstallCardResult {
    /// The card, as the JSON text to paste into `jekt peer add`.
    pub card: String,
    /// The name the card is for: this machine.
    pub name: String,
    /// This install's id.
    pub instance: String,
    /// The install's public key, base64.
    pub key: String,
    /// The fingerprint to compare with what the other side shows.
    pub fingerprint: String,
}

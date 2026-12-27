// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Wire types for what each of my other computers may do here (`lan.computers.*`,
//! docs/specs/SPEC_ONE_LAN_PAIRING_WITH_A_FEATURE_LIST_2026_12_26.md).

use serde::{Deserialize, Serialize};

/// One of my other computers and its list.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct LanComputerInfo {
    pub install_id: String,
    pub name: String,
    /// `paired` (by code, as my own) or `account` (signed in to my account, never paired).
    pub relation: String,
    /// The start of the install's key fingerprint, to tell two of the same name apart.
    pub fingerprint: String,
    /// When the account first listed it, unix ms; absent for one not known through the account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub first_seen_ms: Option<i64>,
    /// Another computer in this list has the same name.
    pub same_name: bool,
    pub on_network: bool,
    pub watch: bool,
    pub drive: bool,
    /// Why a ticked computer cannot watch yet: `away`, `too_old`, `unreached` or `not_listening`. Absent when nothing
    /// is known to stand in the way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub why_not: Option<String>,
}

/// `lan.computers.list`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct LanComputersResult {
    pub computers: Vec<LanComputerInfo>,
    /// Every computer is blocked (`viewer:blockcomputers`), whatever its list says.
    pub blocked: bool,
}

/// `lan.computers.set`: replace one computer's list. Drive is kept only with Watch.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandLanComputersSetData {
    pub install_id: String,
    pub watch: bool,
    pub drive: bool,
}

/// What is stored for the computer after a change.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct LanComputersSetResult {
    pub watch: bool,
    pub drive: bool,
}

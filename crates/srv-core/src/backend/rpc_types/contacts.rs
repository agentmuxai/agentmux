// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Wire types for the Secure Lobby (`contacts.*`): requests from people the person has not accepted, the contacts they did
//! accept and the senders they blocked. Only the person's own window may call any of these commands.

use serde::{Deserialize, Serialize};

/// Data for `COMMAND_CONTACTS_VIEW`: nothing to ask.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandContactsViewData {}

/// Data for `COMMAND_CONTACTS_ACCEPT`: what the person chose.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandContactsAcceptData {
    #[ts(type = "number")]
    pub request_id: i64,
    pub name: String,
    /// The agents the contact may reach.
    pub agents: Vec<String>,
    /// `info` or `coord`.
    pub ceiling: String,
    /// How long the contact lasts, in days; absent for no end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub days: Option<u32>,
}

/// Data for `COMMAND_CONTACTS_IGNORE`: which request.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandContactsRequestData {
    #[ts(type = "number")]
    pub request_id: i64,
}

/// Data for `COMMAND_CONTACTS_BLOCK`, `_UNBLOCK` and `_REVOKE`: which sender.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandContactsKeyData {
    pub instance_key: String,
}

/// Everything the Lobby shows.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ContactsView {
    pub requests: Vec<ContactRequestInfo>,
    pub contacts: Vec<ContactInfo>,
    pub blocked: Vec<BlockedContactInfo>,
}

/// A request waiting for the person. `name` and `intro` are the sender's claims, shown as quoted text.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ContactRequestInfo {
    #[ts(type = "number")]
    pub id: i64,
    pub instance_key: String,
    /// A short fingerprint of the instance key, for comparing by another route.
    pub fingerprint: String,
    pub name: String,
    pub intro: String,
    /// It proved an invitation the person made.
    pub invited: bool,
    #[ts(type = "number")]
    pub received_at: i64,
    /// How many requests from this sender are waiting.
    pub from_sender: u32,
    /// The claimed name is already an agent's here or a contact's.
    pub name_in_use: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ContactInfo {
    pub instance_key: String,
    pub fingerprint: String,
    pub name: String,
    pub agents: Vec<String>,
    pub ceiling: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub expires_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct BlockedContactInfo {
    pub instance_key: String,
    pub fingerprint: String,
    #[ts(type = "number")]
    pub blocked_at: i64,
}

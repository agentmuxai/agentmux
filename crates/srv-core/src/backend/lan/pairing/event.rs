// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `lan:pairing`: a pairing was made, or ended (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` sections 8 and 9, item 5). The Swarm and Chat read
//! it, so Chat stops delivering and shows "unreachable" the moment a pairing ends, and nothing polls.

use serde::Serialize;

/// The wire name the frontend listens for.
pub const EVENT_LAN_PAIRING: &str = "lan:pairing";

/// What happened to a pairing: `paired`, `unpaired` (this person ended it), `revoked` (the other machine ended it), `away` or `back` (the paired
/// machine was not seen for sixty seconds, or is seen again). `reason` is a sentence the person can read.
#[derive(Clone, Debug, Serialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct LanPairingEvent {
    pub install_id: String,
    pub person_id: String,
    pub state: String,
    pub reason: String,
}

impl LanPairingEvent {
    pub fn new(install_id: &str, person_id: &str, state: &str, reason: &str) -> Self {
        Self { install_id: install_id.to_string(), person_id: person_id.to_string(), state: state.to_string(), reason: reason.to_string() }
    }
}

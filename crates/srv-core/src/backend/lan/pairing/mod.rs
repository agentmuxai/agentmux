// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Pairing two machines (`docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md` section 4): the code both sides work out, the
//! signed messages they exchange, and the sessions with their limits. No I/O here; `server::lan_pairing` carries the messages and
//! keeps the records.

pub mod code;
pub mod event;
pub mod person;
pub mod record;
pub mod session;
pub mod wire;

#[cfg(test)]
mod handshake_tests;

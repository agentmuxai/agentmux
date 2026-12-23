// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How long the person has to keep an agent or a pane that something else asked to stop or close. srv
//! counts it (`sagas/pending_shutdown.rs`); the MCP tool descriptions and answers name it.

/// In seconds. The start card, the Vault veto and the upgrade and quit countdowns have their own.
pub const STOP_OVERRIDE_SECS: u64 = 10;

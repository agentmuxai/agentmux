// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Agent transcript writing.

pub mod append;
pub mod attribution;
pub mod compact;
pub mod coalesce;
pub mod consol;
pub mod copies;
pub mod counting;
pub mod damage;
pub mod framer;
pub mod images;
pub mod kinds;
pub mod live;
pub mod migrate;
pub mod migrate_run;
pub mod origin_ledger;
pub mod origin_resign;
pub mod origin_sig;
pub mod provider;
pub mod provider_end;
pub mod repaired;
pub mod source;
pub mod tail;
pub mod turns;
mod withheld_by_store;
pub mod withhold;
pub mod withhold_shape;
pub mod withhold_sources;
#[cfg(test)]
mod withhold_sources_tests;
#[cfg(test)]
mod history_guarantee_tests;
#[cfg(test)]
mod stream_cost_tests;
#[cfg(test)]
mod harness_roundtrip_tests;
#[cfg(test)]
mod harness_tool_roundtrip_tests;

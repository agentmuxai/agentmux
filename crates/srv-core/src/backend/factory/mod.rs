// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Factories: the plan a template and an agent's inline plan share, the built-in templates, and the graph a
//! board's factory record carries (docs/specs/SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md).

pub mod builtin;
pub mod hold;
pub mod plan;

use serde_json::Value;

use crate::backend::storage::store::Store;

/// The graph a board's factory record carries, or none when the board is an ordinary one (the caller then
/// keeps the built-in software flow). Reads the stored document, so it reflects what `change` last wrote.
pub fn graph_for_board(store: &Store, board_id: &str) -> Option<Value> {
    let rec = store.factory_record_get(board_id).ok().flatten()?;
    let graph = rec.record.get("graph")?.clone();
    if graph.get("gates").is_some() { Some(graph) } else { None }
}

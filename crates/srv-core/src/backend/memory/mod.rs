// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Agent memory, grouped by concept (architecture cleanup stage 2, task #1350).
//! Every memory module of the backend lives here; the tower's memory ledger stays with the tower.

pub mod adopt;
pub mod delivery;
pub mod delivery_state;
pub mod dir_claims;
pub mod dream_apply;
pub mod dream_budget;
pub mod dream_check;
pub mod dream_groups;
pub mod dream_guard;
pub mod dream_harness;
pub mod dream_index;
pub mod dream_index_repair;
pub mod dream_invariants;
pub mod dream_metrics;
pub mod dream_model;
pub mod dream_muse;
pub mod dream_prompt;
pub mod dream_proposal;
pub mod dream_record;
pub mod dream_runner;
pub mod dream_runners;
pub mod dream_score;
pub mod dream_schedule;
pub mod dream_select;
#[cfg(kani)]
mod dream_select_proofs;
pub mod dream_trust;
pub mod fit;
pub mod fleet;
pub mod global_dream;
pub mod global_record;
pub mod history_answer;
pub mod history_chunks;
pub mod history_import;
pub mod history_links;
pub mod history_pass;
pub mod history_prompt;
pub mod history_runner;
pub mod history_view;
pub mod index;
pub mod lessons_scope;
pub mod native_drift;
pub mod native_files;
pub mod native_retention;
pub mod pollination_give;
pub mod pollination_global;
pub mod pollination_hold;
pub mod pollination_match;
pub mod pollination_pointer;
pub mod pollination_receive;
pub mod reconcile;
pub mod record;
pub mod release;

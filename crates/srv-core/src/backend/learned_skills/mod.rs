// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Skills AgentMux learns from finished work (`docs/specs/SPEC_SKILLS_FROM_COMPLETED_TASKS_2026_12_10.md`).
//!
//! Nothing writes a learned skill yet, so no agent sees a change. What a learned skill may hold ([`rules`]), how far
//! patches may carry it from what was first written ([`drift`]), the index line each agent pays for and its budget
//! ([`index`]), which finished task is worth a review ([`gate`]), when an unused skill goes stale ([`age`]), what is
//! kept about one outside its text ([`record`], stored by `storage::learned_skill`) and when one is used ([`usage`]).

pub mod age;
pub mod drift;
pub mod gate;
pub mod index;
pub mod record;
pub mod rules;
pub mod usage;

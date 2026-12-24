// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Skills AgentMux learns from finished work (`docs/specs/SPEC_SKILLS_FROM_COMPLETED_TASKS_2026_12_10.md`).
//!
//! This is step 1 of its build: the pure pieces, with no store, no model call and no change an agent can see. What a
//! learned skill may hold ([`rules`]), how far patches may carry it from what was first written ([`drift`]), the index
//! line each agent pays for and its budget ([`index`]), which finished task is worth a review ([`gate`]), when an unused
//! skill goes stale ([`age`]) and what is kept about one outside its text ([`record`]).

pub mod age;
pub mod drift;
pub mod gate;
pub mod index;
pub mod record;
pub mod rules;

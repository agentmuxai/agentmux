// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! `people:changed`: who is one of your people, or what is shared with them, changed
//! (docs/specs/SPEC_PEOPLE_2026_12_07.md §4.1). The People pane and a pane's share control read the table again
//! on it, so nothing polls.

use serde::Serialize;

/// The wire name the frontend listens for.
pub const EVENT_PEOPLE_CHANGED: &str = "people:changed";

/// What changed. `person_id` is absent when no one person is meant (a merge, or a reload).
#[derive(Clone, Debug, Serialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PeopleChangedEvent {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub person_id: Option<String>,
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The built-in templates (docs/specs/SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md §4.2): software,
//! software tried after merge (docs/specs/SPEC_FACTORY_TEMPLATE_TRY_AFTER_MERGE_2026_12_29.md), research and
//! reports, docs and content, support and triage, personal knowledge, blank, and legacy porting as a preview entry
//! with staffing off. Each is a JSON plan document compiled into the binary, so the first-run offer works with
//! nothing on disk.

use super::plan::Plan;

const SOURCES: [(&str, &str); 8] = [
    ("software", include_str!("templates/software.json")),
    ("software-tried", include_str!("templates/software-tried.json")),
    ("research", include_str!("templates/research.json")),
    ("docs", include_str!("templates/docs.json")),
    ("support", include_str!("templates/support.json")),
    ("personal", include_str!("templates/personal.json")),
    ("legacy-porting", include_str!("templates/legacy-porting.json")),
    ("blank", include_str!("templates/blank.json")),
];

/// Read one template document. An error here is a bug in the document, and a test catches it.
pub fn parse(text: &str) -> Result<Plan, String> {
    serde_json::from_str::<Plan>(text).map_err(|e| format!("the template is not a plan: {e}"))
}

/// Every built-in template, in the order the offer lists them (the preview entry last but one, blank last).
pub fn all() -> Vec<Plan> {
    SOURCES.iter().filter_map(|(_, text)| parse(text).ok()).collect()
}

/// One built-in template by its id.
pub fn get(id: &str) -> Option<Plan> {
    SOURCES.iter().find(|(i, _)| *i == id).and_then(|(_, text)| parse(text).ok())
}

/// The ids, for a test that every document parses.
pub fn ids() -> Vec<&'static str> {
    SOURCES.iter().map(|(id, _)| *id).collect()
}

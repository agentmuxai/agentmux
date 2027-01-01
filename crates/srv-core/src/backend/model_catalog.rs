// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The model list a harness reports, as the dropdown shows it.
//!
//! Claude's list is not fetched here: Anthropic's terms allow a Claude subscription sign-in only in Claude Code, so
//! AgentMux never reads that token to call Anthropic's API itself. The Claude dropdown is the catalog bundled with
//! the app (`frontend/app/view/agent/providers/catalog.ts`), and `providers.models` answers an empty list for it.
//! Codex's list is read from its CLI's own cache (`codex_models.rs`); an ACP harness reports its own
//! (`harness_options.rs`).

/// One entry in the model dropdown. `id` is the concrete `--model` value the
/// CLI accepts (e.g. `claude-sonnet-5`); `display_name` is the label to show
/// (e.g. "Claude Sonnet 5"), taken verbatim from the API.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CatalogModel {
    pub id: String,
    pub display_name: String,
    /// The reasoning efforts this model takes, in the CLI's order (Codex:
    /// `low` … `ultra`, different per model). Empty when the source doesn't
    /// say (Claude's catalog), and the frontend keeps its own levels.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub efforts: Vec<String>,
    /// The effort the CLI uses when none is passed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub default_effort: Option<String>,
}

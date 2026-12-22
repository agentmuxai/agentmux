// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! RPC: `providers.models` — authoritative model catalog for a provider,
//! fetched from the Anthropic Models API with the account-global OAuth token.
//!
//! Best-effort by design: any missing token (e.g. macOS Keychain), expiry, or
//! network failure returns an empty `models` list, and the frontend keeps its
//! bundled static catalog. Claude's comes from the Anthropic Models API;
//! Codex's from the list its CLI caches per account (`backend/codex_models.rs`);
//! an ACP harness's from what it reported itself (`backend/harness_options.rs`); other providers return empty. See `backend/model_catalog.rs` and
//! `docs/specs/SPEC_MODEL_CATALOG_REFRESH_2026_07_02.md`.

use std::sync::Arc;

use crate::backend::model_catalog::CatalogModel;
use crate::backend::providers::get_provider;
use crate::backend::rpc::engine::WshRpcEngine;

use super::AppState;

#[derive(serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ProvidersModelsParams {
    pub provider_id: String,
}

#[derive(serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ProvidersModelsResult {
    /// `CatalogModel` serializes to `{ id, display_name }`, plus Codex's
    /// `efforts` and `default_effort` for each model.
    pub models: Vec<CatalogModel>,
}

#[derive(serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HarnessSwitchParams {
    pub block_id: String,
    /// `model` or `effort`.
    pub kind: String,
    /// One of the values the harness itself lists for it.
    pub value: String,
}

fn empty_result() -> Result<ProvidersModelsResult, String> {
    Ok(ProvidersModelsResult { models: vec![] })
}

pub fn register_providers_handlers(engine: &Arc<WshRpcEngine>, _state: &AppState) {
    // providers.models → the model list a provider reports: Codex's from its CLI's per-account cache, an ACP
    // harness's from what it reported last; Claude and the rest keep the frontend's bundled catalog (empty here).
    engine.register_typed(
        "providers.models",
        move |params: ProvidersModelsParams, _ctx| async move {

                // Providers other than Claude and Codex fall back to the
                // frontend's static catalog.
                let provider = match get_provider(&params.provider_id) {
                    Some(p) => p,
                    None => return Err(format!("unknown provider: {}", params.provider_id)),
                };
                // Codex: the models every Codex account here lists, as their
                // CLI last fetched them (one list serves every Codex pane).
                if provider.id == "codex" {
                    let paths = match agentmux_common::DataPaths::from_env() {
                        Some(p) => p,
                        None => return empty_result(),
                    };
                    let auth_dir_name = provider.auth_dir_name;
                    let models = tokio::task::spawn_blocking(move || {
                        crate::backend::codex_models::models_every_account_lists(crate::backend::codex_models::codex_dirs(
                            &paths.identities_dir(),
                            auth_dir_name,
                        ))
                    })
                    .await
                    .unwrap_or_default();
                    return Ok(ProvidersModelsResult { models });
                }
                // An ACP harness: the models it reported the last time it ran (never a list of ours).
                if provider.controller_type_str() == "acp" {
                    return Ok(ProvidersModelsResult { models: crate::backend::harness_options::models_for(provider.id) });
                }
                // Claude: the bundled catalog (the frontend's own list). AgentMux does not read a Claude subscription
                // sign-in to ask Anthropic for a list: its terms allow that sign-in only in Claude Code. Any other
                // provider falls back to the frontend's static catalog too.
                empty_result()
        },
    );

    // agent.harness.switch → move an ACP harness's open session to a model or effort it lists (`session/set_config_option`, or `session/set_model` for a model its older `models` block lists).
    // Answers when the harness has; refuses with the harness's own reason.
    engine.register_typed("agent.harness.switch", move |params: HarnessSwitchParams, _ctx| async move {
        use crate::backend::blockcontroller::acp::AcpController;
        let ctrl = crate::backend::blockcontroller::get_controller(&params.block_id).ok_or("no controller for the pane")?;
        let acp = ctrl.as_any().downcast_ref::<AcpController>().ok_or("this agent's harness has no model to switch")?;
        acp.switch_harness_option(&params.kind, &params.value).await
    });
}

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

use crate::backend::model_catalog::{fetch_model_catalog, resolve_access_token, CatalogModel};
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
    // providers.models → authoritative model list for a provider: Claude's
    // from GET /v1/models with the account-global OAuth token, Codex's from
    // its CLI's per-account cache.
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
                if provider.id != "claude" {
                    return empty_result();
                }

                // Account-GLOBAL shared creds dir (version/channel-independent).
                // If data paths can't be resolved (CI / unusual env), stay
                // best-effort per the module contract: empty list → FE keeps its
                // static catalog, rather than erroring the RPC.
                let paths = match agentmux_common::DataPaths::from_env() {
                    Some(p) => p,
                    None => return empty_result(),
                };
                let dir = paths.provider_auth_dir(provider.auth_dir_name);
                // `allow_keychain_fallback: false` — this RPC is fired
                // automatically, unprompted, on every app launch
                // (`frontend/app-init.ts`'s init wave). Persisting or reading
                // back a stored fallback token (model_catalog.rs's steps 2/3)
                // can trigger an interactive macOS Keychain password prompt;
                // a background model-label refresh must never surface one.
                // The `CLAUDE_CODE_OAUTH_TOKEN` env var itself is still
                // honored either way (a plain process-env read, no keychain
                // involved) — only the keychain-touching persist/read-back
                // is skipped, so macOS falls back to its static bundled
                // catalog only when that env var isn't set for this process.
                let token = match resolve_access_token(&dir, false).await {
                    Some(t) => t,
                    // No token from the `.credentials.json` file or the
                    // CLAUDE_CODE_OAUTH_TOKEN env var — the two sources this
                    // background call is allowed to use (see the comment
                    // above; the keychain-backed fallback is deliberately
                    // excluded) → empty → frontend keeps its static
                    // fallback.
                    None => return empty_result(),
                };

                let models = fetch_model_catalog(&token).await.unwrap_or_default();
                Ok(ProvidersModelsResult { models })
        },
    );

    // agent.harness.switch → move an ACP harness's open session to a model or effort it lists (`session/set_config_option`).
    // Answers when the harness has; refuses with the harness's own reason.
    engine.register_typed("agent.harness.switch", move |params: HarnessSwitchParams, _ctx| async move {
        use crate::backend::blockcontroller::acp::AcpController;
        let ctrl = crate::backend::blockcontroller::get_controller(&params.block_id).ok_or("no controller for the pane")?;
        let acp = ctrl.as_any().downcast_ref::<AcpController>().ok_or("this agent's harness has no model to switch")?;
        acp.switch_harness_option(&params.kind, &params.value).await
    });
}

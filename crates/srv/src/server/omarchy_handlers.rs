// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `omarchy.detect`: whether Omarchy is on this computer and which of its agents the picker can list.
//!
//! Read-only and credential-free: the lookups are PATH searches and the display-safe files
//! `backend::omarchy` reads. On any computer that is not Linux with `/usr/share/omarchy`, it answers
//! `present: false` without searching PATH. The loopback model probe still runs, so Ollama and LM Studio
//! on this computer are listed on every operating system.

use std::sync::Arc;

use crate::backend::omarchy::{self, OmarchyDetectResult, Roots, OMARCHY_AGENTS};
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::NoArgsReq;
use crate::server::AppState;

pub const COMMAND_OMARCHY_DETECT: &str = "omarchy.detect";

pub fn register_omarchy_handlers(engine: &Arc<WshRpcEngine>, _state: &AppState) {
    engine.register_typed(COMMAND_OMARCHY_DETECT, move |_req: Option<NoArgsReq>, _ctx| async move {
        Ok::<_, String>(omarchy_detect(&Roots::here()).await)
    });
}

/// The answer for `roots`. PATH is searched only on Omarchy. The model probe runs everywhere.
pub(crate) async fn omarchy_detect(roots: &Roots) -> OmarchyDetectResult {
    let local_models = crate::backend::local_models::discover_with_context().await;
    if !roots.is_omarchy() {
        return OmarchyDetectResult { local_models, ..OmarchyDetectResult::default() };
    }
    let mut installed = std::collections::HashSet::new();
    let mut runs_from_path = std::collections::HashSet::new();
    for (omarchy_id, provider_id) in OMARCHY_AGENTS {
        // Omarchy's command, named as Omarchy names it.
        if crate::server::cli_handlers::resolve_provider_cli_on_path(provider_id, omarchy_id).await.is_some() {
            installed.insert(omarchy_id.to_string());
        }
        // The command AgentMux runs for the harness, which "Use my own installed harness" needs on PATH.
        let Some(provider) = crate::backend::providers::get_provider(provider_id) else { continue };
        if crate::server::cli_handlers::resolve_provider_cli_on_path(provider.id, provider.cli_command).await.is_some() {
            runs_from_path.insert(provider.id.to_string());
        }
    }
    let mut found = omarchy::detect(roots, |id| installed.contains(id), |provider| runs_from_path.contains(provider));
    found.version = omarchy::version_in(std::path::Path::new(omarchy::PACMAN_LOCAL));
    found.local_models = local_models;
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn off_omarchy_it_answers_not_present_without_searching_path() {
        let dir = tempfile::tempdir().unwrap();
        for roots in [
            Roots { linux: true, omarchy: dir.path().join("no-such-omarchy"), home: dir.path().to_path_buf() },
            Roots { linux: false, omarchy: dir.path().to_path_buf(), home: dir.path().to_path_buf() },
        ] {
            let found = omarchy_detect(&roots).await;
            assert!(!found.present);
            assert!(found.agents.is_empty());
            assert!(found.default_agent.is_none());
            assert!(found.version.is_none());
        }
    }

    #[tokio::test]
    async fn on_omarchy_it_is_present_and_lists_only_what_is_on_path() {
        let dir = tempfile::tempdir().unwrap();
        let roots = Roots { linux: true, omarchy: dir.path().to_path_buf(), home: dir.path().to_path_buf() };
        let found = omarchy_detect(&roots).await;
        assert!(found.present);
        for agent in &found.agents {
            assert!(OMARCHY_AGENTS.iter().any(|(id, _)| *id == agent.id), "{} is one AgentMux can run", agent.id);
            assert!(!agent.signed_in, "an empty home has no usage record");
        }
    }
}

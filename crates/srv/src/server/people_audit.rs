// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The Audit as a person you share it with sees it (docs/specs/SPEC_PEOPLE_2026_12_07.md §3.2, PR 4).
//!
//! [`person_audit_page`] is the serving core: it takes an **already attributed** `person_id` (the transport that
//! proves who is asking is not here; PR 3's share UI and the LAN transport decide that), asks
//! `Store::people_may` through `backend::people_audit`, and reads the Audit the way the window's own list does. Its
//! answer is what [`crate::backend::people_audit`] allows and nothing else.
//!
//! The one command here is the owner's: `people.audit_preview` shows what a person would see, from the window
//! alone (`operator_only`), and writes no access row. A person's own read does (`record_access`).

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::backend::people_audit::{self, Refused, SharedAuditAgent, SharedAuditPage, SharedAuditReq, ACCESS_ACTION};
use crate::backend::rpc::engine::WshRpcEngine;
use crate::server::app_api::audit_query::query_here;
use crate::server::AppState;
use agentmux_common::time::now_ms_u64;

pub const COMMAND_PEOPLE_AUDIT_PREVIEW: &str = "people.audit_preview";

/// Data for `people.audit_preview`: whose view to show, and what to ask in it (as a person would).
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandPeopleAuditPreviewData {
    pub person_id: String,
    #[serde(default)]
    #[ts(optional)]
    pub agent_uid: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub kinds: Option<Vec<String>>,
    #[serde(default)]
    #[ts(optional, type = "number")]
    pub until_ms: Option<u64>,
    #[serde(default)]
    #[ts(optional)]
    pub limit: Option<u32>,
}

/// A page of what is shared with `person_id`. With `record_access`, each agent whose rows were given gets a
/// no-content row in its own Audit saying who looked; the owner's preview passes `false`.
pub(crate) fn person_audit_page(state: &AppState, person_id: &str, req: &SharedAuditReq, record_access: bool) -> Result<SharedAuditPage, Refused> {
    let slugs = state.mstore.shared_def_registry().and_then(|reg| reg.slug_index().ok());
    let slug_of_uid = |uid: &str| slugs.as_ref().and_then(|s| s.get(uid)).map(|e| e.slug.clone());
    let run = |asked: &crate::backend::rpc_types::AuditQueryReq| query_here(state, asked, false);
    let note = |person: &str, agent: &SharedAuditAgent| {
        state.reactive_handler.log_fleet_action_audit(
            Some(&format!("person:{person}")),
            &agent.agent_id,
            "",
            ACCESS_ACTION,
            true,
            None,
            &uuid::Uuid::new_v4().to_string(),
            None,
        );
    };
    people_audit::shared_audit_page(&state.work_store, person_id, req, now_ms_u64(), &slug_of_uid, &run, record_access.then_some(&note))
}

/// Register `people.audit_preview`.
pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_PEOPLE_AUDIT_PREVIEW, move |cmd: CommandPeopleAuditPreviewData, ctx| {
        let state = s.clone();
        async move {
            ctx.operator_only("only the person can see what they share")?;
            let req = SharedAuditReq { agent_uid: cmd.agent_uid, kinds: cmd.kinds, until_ms: cmd.until_ms, limit: cmd.limit };
            // Reads files and the registry: off the async workers.
            tokio::task::spawn_blocking(move || person_audit_page(&state, &cmd.person_id, &req, false).map_err(|e| e.to_string()))
                .await
                .map_err(|e| format!("people.audit_preview: {e}"))?
        }
    });
}

#[cfg(test)]
#[path = "people_audit_tests.rs"]
mod tests;

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Settings asks for the remembered sign-ins, and Forget clears one. Both
//! calls go through the host-only credential service, so an agent cannot
//! list or clear them. The password is never in the answer.

use std::sync::Arc;

use crate::state::AppState;

use super::call_credential_service;

/// `credential_remembered`: with `forget`, clear that box first, then return the list.
pub async fn from_ipc(
    state: &Arc<AppState>,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    if args.get("forget").and_then(|v| v.as_bool()).unwrap_or(false) {
        call_credential_service(
            state,
            "Forget",
            serde_json::json!({
                "identity_id": args.get("profile").and_then(|v| v.as_str()).unwrap_or(""),
                "origin": args.get("origin").and_then(|v| v.as_str()).unwrap_or(""),
                "realm": args.get("realm").and_then(|v| v.as_str()).unwrap_or(""),
                "is_proxy": args.get("proxy").and_then(|v| v.as_bool()).unwrap_or(false),
            }),
        )
        .await?;
    }
    call_credential_service(state, "Remembered", serde_json::json!({})).await
}

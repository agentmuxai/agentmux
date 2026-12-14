// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /api/v1/vault/lease`: retired. An agent signs in with a login by itself, on its reason and within its pace, and
//! every use is a line in the login's History (docs/specs/SPEC_VAULT_AGENTS_USE_SECRETS_WITHOUT_APPROVAL_RECORDED_2026_12_14.md
//! §3). The route stays so that an agent still following the older instructions is told what to do instead; it makes no
//! lease and shows no card.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

/// `POST /api/v1/vault/lease`.
pub(crate) async fn handle_vault_lease() -> Response {
    (
        StatusCode::OK,
        Json(json!({
            "status": "not_needed",
            "next": "no lease is needed: sign in with Browser signin (the entry and a reason). The browser types the login on the site it was saved for and the use is recorded in the login's History; a login the person tagged person-only still asks them. If the login is not shared with your browser profile yet, ask for it with Vault share. You never see the password",
        })),
    )
        .into_response()
}

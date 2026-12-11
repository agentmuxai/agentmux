// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /agentmux/service/notice`: a script the person runs notifies an agent on this computer as a service (Jekt v2 part 4),
//! from a signer this install is configured with (`backend::jekt_service_send`).
//!
//! The route is the person's: it takes the instance key and no agent's token, and a request from inside an agent's own process
//! tree must carry no key at all (`agent_acting_guard`). An agent never holds a service key and has no tool for this. The
//! notice is signed by the configured signer, then opened here as a receiver would open it, against this install's own registry
//! (`backend::jekt_services`): a name the registry does not hold, a key it does not list, a kind or a recipient it does not allow
//! is refused with the registry's code and nothing is delivered. A notice that opens is delivered to the agent here as
//! `TRUST=service-verified` with the entry's tier, and goes no further: it is not forwarded to another machine.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;

use super::*;
use crate::backend::jekt_service_send::{self, Notice};
use crate::backend::jekt_services::{FileRegistry, Registry};
use crate::backend::jekt_v2::{self, Delivery, Expect, Inbound};
use crate::backend::reactive::types::InjectionRequest;
use crate::server::caller::Caller;

/// How old the notice may be when it is opened here: it is opened as it is made.
const WINDOW_SECS: i64 = 600;

#[derive(Debug, Deserialize)]
pub(crate) struct NoticeRequest {
    /// The configured signer, by the service's name.
    pub signer: String,
    /// The agent here that receives it.
    pub to: String,
    /// `info`, `status` or `result`.
    pub kind: String,
    pub text: String,
    /// The notice declares itself sensitive: the agent stops for its person.
    #[serde(default)]
    pub sensitive: bool,
    /// Seconds from now after which it is not delivered.
    #[serde(default)]
    pub expires_in: Option<u64>,
}

/// Why a notice was not delivered: the status, and the body the caller is told.
#[derive(Debug)]
pub(crate) struct Refused {
    pub status: StatusCode,
    pub body: Value,
}

fn refused(status: StatusCode, error: impl Into<String>) -> Refused {
    Refused { status, body: json!({ "success": false, "error": error.into() }) }
}

/// The notice, made by the configured signer and opened as this install's registry would open it: the words and what the
/// registry admitted it as, or the refusal.
pub(crate) fn prepare(root: &Path, registry: &dyn Registry, instance: &str, req: &NoticeRequest, msgid: &str, now: i64) -> Result<(String, Delivery), Refused> {
    let signer = jekt_service_send::load(root, &req.signer).map_err(|e| refused(StatusCode::BAD_REQUEST, e))?;
    let notice = Notice { to: &req.to, kind: &req.kind, text: &req.text, sensitive: req.sensitive, expires_in: req.expires_in };
    let text = jekt_service_send::make(&signer, &notice, msgid, instance, now).map_err(|e| refused(StatusCode::BAD_REQUEST, e))?;
    let expect = Expect { msgid, source: &signer.name, target: &req.to, key: None, now, window_secs: WINDOW_SECS, quote_tie: None, seal_secret: None };
    match jekt_v2::open_with(&text, &expect, registry) {
        Inbound::V2 { text, delivery } => Ok((text, delivery)),
        Inbound::Refused(why) => Err(Refused {
            status: StatusCode::FORBIDDEN,
            body: json!({
                "success": false,
                "refused": true,
                "refused_reason": format!("jekt_v2_{}", why.code()),
                "error": format!("refused: this install's service registry does not accept that notice ({})", why.code()),
            }),
        }),
        Inbound::Plain | Inbound::Unsigned(_) => Err(refused(StatusCode::INTERNAL_SERVER_ERROR, "the notice did not open as an envelope")),
    }
}

/// The request that delivers an opened notice to the agent here. No id: it is never held or replayed, because a held copy
/// would come back without what the registry admitted it as.
fn request_for(to: &str, signer: &str, text: String, delivery: Delivery) -> InjectionRequest {
    InjectionRequest {
        target_agent: to.to_string(),
        message: text,
        source_agent: Some(signer.to_string()),
        priority: Some(delivery.priority.to_string()),
        reply: Some("none".to_string()),
        delivery_tier: Some("host".to_string()),
        // The notice's own expiry is the request's deadline (seconds in the envelope, milliseconds here).
        expires_at_ms: delivery.expires.map(|secs| secs.saturating_mul(1000)),
        v2: Some(delivery),
        ..Default::default()
    }
}

pub(crate) async fn handle_service_notice(State(state): State<AppState>, caller: Option<Extension<Caller>>, Json(req): Json<NoticeRequest>) -> Response {
    if caller.is_some_and(|c| c.0.uid().is_some()) {
        return (StatusCode::FORBIDDEN, Json(json!({ "success": false, "error": "a service notice is sent by a script the person runs, not by an agent" }))).into_response();
    }
    let Some(root) = jekt_service_send::root() else {
        return refused_response(refused(StatusCode::INTERNAL_SERVER_ERROR, "this install's root folder is not known"));
    };
    let Some(instance) = crate::backend::storage::wan_identity::global()
        .and_then(|wan| wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).ok())
        .map(|me| me.instance_id)
    else {
        return refused_response(refused(StatusCode::INTERNAL_SERVER_ERROR, "this install has no identity yet"));
    };
    let msgid = format!("svc-{}", uuid::Uuid::new_v4().simple());
    let now = agentmux_common::time::now_secs();
    let (text, delivery) = match prepare(&root, &FileRegistry, &instance, &req, &msgid, now) {
        Ok(opened) => opened,
        Err(why) => return refused_response(why),
    };
    let tier = delivery.service.as_ref().map(|s| s.tier);
    let resp = state.reactive_handler.inject_message(request_for(&req.to, &req.signer, text, delivery));
    if !resp.success {
        let error = resp.error.unwrap_or_else(|| "not delivered".to_string());
        return (StatusCode::CONFLICT, Json(json!({ "success": false, "error": format!("the notice was not delivered to {}: {error}", req.to) }))).into_response();
    }
    Json(json!({ "success": true, "id": msgid, "to": req.to, "service": req.signer, "tier": tier.map(|t| format!("{t:?}").to_lowercase()) })).into_response()
}

fn refused_response(why: Refused) -> Response {
    (why.status, Json(why.body)).into_response()
}

#[cfg(test)]
#[path = "service_notice_tests.rs"]
mod tests;

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The middleware on the LAN routes (`LAN_FORWARD_ROUTES`, `SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` sections 5.1 and 5.2).
//!
//! For a request that came in with the `lan_key` (another machine, never this one's own tools) it reads the install
//! envelope, hands the origin on, and gates the routes that need nothing from the body: remote operations and files by
//! the state of the install they came from, and names and status the same way. A jekt itself is gated by
//! [`super::jekt`], once its signature is known.

use axum::body::Body;
use axum::extract::State;
use axum::http::{Method, Request, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

use super::classify::{classify, compat_open, Classified};
use crate::backend::lan::gate::{verdict, PeerState, Surface, Verdict, NOT_PAIRED};
use crate::backend::reactive::types::LanOrigin;
use crate::server::{AppState, ReactiveAuthVia};

/// The origin of a request, for the handler behind this layer.
#[derive(Clone, Debug)]
pub(crate) struct OriginExt(pub LanOrigin);

/// The largest body this layer reads to check an envelope against. A jekt and a remote operation are text.
const MAX_BODY: usize = 8 * 1024 * 1024;

/// What a route is to the gate: the surface it is (none for a jekt, which is gated once its signature is known), and
/// whether its body is read here to check the envelope's hash.
struct Route {
    surface: Option<Surface>,
    buffered: bool,
}

// `/agentmux/fleet` and `/agentmux/fleet/events` are not gated: they are read by a phone as well, which holds the LAN key and
// has no install key, and they carry names and instance metadata the mDNS record already shows.
fn route_of(method: &Method, path: &str) -> Option<Route> {
    match (method.as_str(), path) {
        ("POST", "/agentmux/reactive/inject") => Some(Route { surface: None, buffered: true }),
        ("POST", "/agentmux/remote/op") => Some(Route { surface: Some(Surface::RemoteOp), buffered: true }),
        // Streamed, never buffered: only the hash the sender signed is checked, and the jekt in it is gated like any other.
        ("POST", "/agentmux/reactive/inject-files") => Some(Route { surface: Some(Surface::Files), buffered: false }),
        ("GET", "/agentmux/reactive/agent" | "/agentmux/reactive/agent-names" | "/agentmux/agent/holding") => {
            Some(Route { surface: Some(Surface::Names), buffered: false })
        }
        _ => None,
    }
}

fn forbidden(install_id: &str, reason: &str) -> Response {
    super::refusals::note(install_id, reason);
    (StatusCode::FORBIDDEN, Json(json!({ "success": false, "error": reason, "reason": "not_paired" }))).into_response()
}

pub(crate) async fn gate(State(state): State<AppState>, req: Request<Body>, next: Next) -> Response {
    if req.extensions().get::<ReactiveAuthVia>().copied() != Some(ReactiveAuthVia::LanKey) {
        return next.run(req).await;
    }
    let Some(route) = route_of(req.method(), req.uri().path()) else { return next.run(req).await };
    let method = req.method().as_str().to_string();
    let path_and_query = req.uri().path_and_query().map_or_else(|| req.uri().path().to_string(), |p| p.as_str().to_string());
    let (mut parts, body) = req.into_parts();
    let (origin, body) = if route.buffered {
        let Ok(bytes) = axum::body::to_bytes(body, MAX_BODY).await else {
            return (StatusCode::PAYLOAD_TOO_LARGE, Json(json!({ "success": false, "error": "the request body is too large" }))).into_response();
        };
        (super::origin::from_headers(&state, &method, &path_and_query, &parts.headers, Some(&bytes)), Body::from(bytes))
    } else {
        (super::origin::from_headers(&state, &method, &path_and_query, &parts.headers, None), body)
    };
    if let Some(surface) = route.surface {
        let (id, classified) = match &origin {
            LanOrigin::Install(id) => (id.clone(), classify(&state, id).await),
            LanOrigin::NoEnvelope if compat_open(&state) => (String::new(), Classified { state: PeerState::Legacy, why: String::new(), pairing: None }),
            LanOrigin::Refused(why) => (String::new(), Classified { state: PeerState::Unpaired, why: (*why).to_string(), pairing: None }),
            LanOrigin::NoEnvelope => (String::new(), Classified { state: PeerState::Unpaired, why: String::new(), pairing: None }),
        };
        if let Verdict::Refuse(reason) = verdict(classified.state, surface) {
            let reason = if classified.state == PeerState::Unpaired && !classified.why.is_empty() { format!("{NOT_PAIRED}: {}", classified.why) } else { reason.to_string() };
            return forbidden(&id, &reason);
        }
        // Another person's machine is listed, and answered only with what is shared with it. Nothing filters the answer of
        // these routes yet, so until sharing does, it is answered with nothing.
        if classified.state == PeerState::PairedPerson && surface == Surface::Names {
            return forbidden(&id, "nothing is shared with this machine yet");
        }
    }
    parts.extensions.insert(OriginExt(origin));
    next.run(Request::from_parts(parts, body)).await
}

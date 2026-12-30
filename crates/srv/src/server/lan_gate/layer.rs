// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The middleware on the LAN routes (`LAN_FORWARD_ROUTES`, `SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` sections 5.1 and 5.2).
//!
//! For a request that came in with the `lan_key` (another machine, never this one's own tools) it reads the install
//! envelope, hands the origin on, and gates the routes that need nothing from the body: remote operations and files by
//! the state of the install they came from, and names and status the same way. A jekt itself is gated by
//! [`super::jekt`], once its signature is known.

use std::net::IpAddr;

use agentmux_common::update_manifest::version_core;
use axum::body::Body;
use axum::extract::{ConnectInfo, State};
use axum::http::{Method, Request, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

use super::classify::{classify_from, known_old_host, note_excused, old_host, Classified};
use crate::backend::lan::discovery::LanInstance;
use crate::backend::lan::gate::{verdict, PeerState, Surface, Verdict, NOT_PAIRED};
use crate::backend::reactive::types::LanOrigin;
use crate::server::{AppState, ReactiveAuthVia};

/// The origin of a request, for the handler behind this layer.
#[derive(Clone, Debug)]
pub(crate) struct OriginExt(pub LanOrigin);

/// The key of the install a request's envelope proved, for an install the signed-in account lists live (one of my own machines that
/// this one has no stored pairing with). Set only then, by the gate.
#[derive(Clone, Debug)]
pub(crate) struct AccountInstallKey(pub [u8; 32]);

/// Which view of the fleet feed a caller gets: the whole one for my own fleet, the minimal one (names, where each runs and each one's
/// state) for a paired device and, in the grace, for a caller that would otherwise be refused (`super::fleet`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct FleetView {
    pub minimal: bool,
}

/// The hash of the first part of a streamed body that the sender's envelope signed (an envelope that held, on a route whose body is not read here).
/// The handler that reads that part checks it with [`check_head`].
#[derive(Clone, Debug)]
pub(crate) struct BodyBind(pub String);

/// The answer for a streamed body whose first part is not the one the envelope signed: `None` when it is, or when no envelope bound it.
pub(crate) fn check_head(bound: Option<&BodyBind>, head: &[u8]) -> Option<Response> {
    use sha2::{Digest, Sha256};
    let bound = bound?;
    (hex::encode(Sha256::digest(head)) != bound.0).then(|| forbidden("", crate::backend::lan::envelope::Refusal::BodyMismatch.reason()))
}

#[cfg(test)]
mod head_tests {
    use super::*;

    /// A streamed jekt's first part (its length and the request, words included) is what the envelope signed, or the handler refuses
    /// it before it takes the origin: so `LanOrigin::Install` on that route covers the words as it does on the buffered one.
    #[test]
    fn a_streamed_jekts_first_part_must_be_the_one_the_envelope_signed() {
        use sha2::{Digest, Sha256};
        let head = b"\0\0\0\x0f{\"message\":\"a\"}";
        let bound = BodyBind(hex::encode(Sha256::digest(head)));
        assert!(check_head(Some(&bound), head).is_none(), "the part the envelope signed");
        assert!(check_head(Some(&bound), b"\0\0\0\x0f{\"message\":\"b\"}").is_some(), "other words in the part");
        assert!(check_head(None, head).is_none(), "no envelope bound it: it has no install origin either");
    }
}

/// The largest body this layer reads to check an envelope against. A jekt and a remote operation are text.
const MAX_BODY: usize = 8 * 1024 * 1024;

/// What a route is to the gate: the surface it is (none for a jekt, which is gated once its signature is known), and
/// whether its body is read here to check the envelope's hash.
struct Route {
    surface: Option<Surface>,
    buffered: bool,
    fleet: bool,
}

// `/agentmux/fleet` and `/agentmux/fleet/events`: a caller that is not my own fleet gets the minimal view (`FleetView`).
fn route_of(method: &Method, path: &str) -> Option<Route> {
    match (method.as_str(), path) {
        ("POST", "/agentmux/reactive/inject") => Some(Route { surface: None, buffered: true, fleet: false }),
        // A sealed Chat message: the gate checks the surface here, and the handler opens it and decides who speaks.
        ("POST", "/agentmux/chat/lan") => Some(Route { surface: Some(Surface::Chat), buffered: true, fleet: false }),
        ("POST", "/agentmux/lan/viewer-offer" | "/agentmux/lan/viewer-offer/ask") => {
            Some(Route { surface: Some(Surface::Watch), buffered: true, fleet: false })
        }
        ("POST", "/agentmux/remote/op") => Some(Route { surface: Some(Surface::RemoteOp), buffered: true, fleet: false }),
        // Streamed, never buffered: only the hash the sender signed is checked, and the jekt in it is gated like any other.
        ("POST", "/agentmux/reactive/inject-files") => Some(Route { surface: Some(Surface::Files), buffered: false, fleet: false }),
        ("GET", "/agentmux/reactive/agent" | "/agentmux/reactive/agent-names" | "/agentmux/agent/holding") => {
            Some(Route { surface: Some(Surface::Names), buffered: false, fleet: false })
        }
        ("GET", "/agentmux/fleet" | "/agentmux/fleet/events") => Some(Route { surface: None, buffered: false, fleet: true }),
        _ => None,
    }
}

/// The first release whose requests to a peer carry the install envelope.
const FIRST_WITH_ENVELOPE: (u64, u64, u64) = (0, 60, 63);

/// What a request with no envelope is told, by what is announced from the address it came from (`peers`, `ip`). The sentence a person
/// on the sending machine reads. An AgentMux that signs its requests can't while it can't open its install key (a locked keyring),
/// and announces no install id then: only the version it announces says whether it is old.
fn no_envelope_why(peers: &[LanInstance], ip: Option<IpAddr>) -> String {
    let v = env!("CARGO_PKG_VERSION");
    let ip = ip.map(|i| i.to_canonical().to_string());
    let here: Vec<&LanInstance> = peers.iter().filter(|p| ip.as_deref() == Some(p.address.as_str())).collect();
    let all_sign = |signs: bool| !here.is_empty() && here.iter().all(|p| version_core(&p.version).map(|it| it >= FIRST_WITH_ENVELOPE) == Some(signs));
    if all_sign(true) {
        let fix = if here.iter().all(|p| p.os == "linux") { "unlock its keyring" } else { "see that AgentMux can open its keys there" };
        return format!("it sent no install envelope, though its AgentMux is new enough to: it could not open its own install key. On that computer, {fix}");
    }
    if all_sign(false) {
        return format!("its AgentMux sends no install envelope (it is older than 0.60.63): update it to AgentMux {v} or newer, or pair it");
    }
    format!("it sent no install envelope: update it to AgentMux {v} or newer if it is older, or pair it; if it is not older, see that it can open its own keys")
}

/// The answer to a refused remote operation. A sender older than the gate reads a body only on a 2xx and shows any other status as
/// "that machine answered 403", so the refusal is a 200 carrying a refused result (`status`, `refused_reason`, `result.message`) in the
/// shape every remote operation answers in, and the sentence says why. The keys of [`forbidden`] stay for anything that reads those.
fn refused_op(install_id: &str, reason: &str) -> Response {
    super::refusals::note(install_id, reason);
    Json(json!({
        "status": "refused", "refused_reason": "not_paired", "result": { "message": reason }, "audit_id": "",
        "success": false, "error": reason, "reason": "not_paired"
    }))
    .into_response()
}

pub(crate) fn forbidden(install_id: &str, reason: &str) -> Response {
    super::refusals::note(install_id, reason);
    (StatusCode::FORBIDDEN, Json(json!({ "success": false, "error": reason, "reason": "not_paired" }))).into_response()
}

/// What a request is to the gate when no install is proven: a host from before envelopes within its grace, a refused envelope, or nothing.
fn unproven(origin: &LanOrigin, state: &AppState, ip: Option<IpAddr>) -> Classified {
    match origin {
        LanOrigin::OldHost => Classified { state: PeerState::Legacy, why: String::new(), pairing: None },
        LanOrigin::Refused(why) => Classified { state: PeerState::Unpaired, why: (*why).to_string(), pairing: None },
        LanOrigin::NoEnvelope => Classified { state: PeerState::Unpaired, why: no_envelope_why(&state.lan_discovery.get_all_instances(), ip), pairing: None },
        _ => Classified { state: PeerState::Unpaired, why: String::new(), pairing: None },
    }
}

pub(crate) async fn gate(State(state): State<AppState>, req: Request<Body>, next: Next) -> Response {
    if req.extensions().get::<ReactiveAuthVia>().copied() != Some(ReactiveAuthVia::LanKey) {
        return next.run(req).await;
    }
    let Some(route) = route_of(req.method(), req.uri().path()) else { return next.run(req).await };
    let method = req.method().as_str().to_string();
    let path_and_query = req.uri().path_and_query().map_or_else(|| req.uri().path().to_string(), |p| p.as_str().to_string());
    let (mut parts, body) = req.into_parts();
    let peer_ip = parts.extensions.get::<ConnectInfo<std::net::SocketAddr>>().map(|c| c.0.ip());
    let (origin, body) = if route.buffered {
        let Ok(bytes) = axum::body::to_bytes(body, MAX_BODY).await else {
            return (StatusCode::PAYLOAD_TOO_LARGE, Json(json!({ "success": false, "error": "the request body is too large" }))).into_response();
        };
        (super::origin::from_headers(&state, &method, &path_and_query, &parts.headers, Some(&bytes)), Body::from(bytes))
    } else {
        (super::origin::from_headers(&state, &method, &path_and_query, &parts.headers, None), body)
    };
    // No envelope is covered only for a host from before envelopes, told apart by what its own address announces.
    let origin = match origin {
        LanOrigin::NoEnvelope if old_host(&state, peer_ip) => LanOrigin::OldHost,
        // An own host that has not upgraded sends none and announces an install id: kept working for the grace, on the routes that were open
        // before the gate (remote operations, files, names and the fleet feed), and only if this machine trusted that install before its own
        // upgrade (section 10). Everything else with no envelope is unproven.
        LanOrigin::NoEnvelope if route.surface.is_some() || route.fleet => match known_old_host(&state, peer_ip).await {
            Some((install, version)) => {
                let _ = note_excused(&install, &version, agentmux_common::time::now_secs());
                LanOrigin::OldHost
            }
            None => LanOrigin::NoEnvelope,
        },
        other => other,
    };
    // The one question about the install the envelope proves; every later check of this request reads the answer kept.
    let proven = match &origin {
        LanOrigin::Install(id) => Some(classify_from(&state, id, peer_ip).await),
        _ => None,
    };
    let id = if let LanOrigin::Install(id) = &origin { id.clone() } else { String::new() };
    let classified = proven.clone().unwrap_or_else(|| unproven(&origin, &state, peer_ip));
    if let Some(surface) = route.surface {
        if let Verdict::Refuse(reason) = verdict(classified.state, surface) {
            let reason = if classified.state == PeerState::Unpaired && !classified.why.is_empty() { format!("{NOT_PAIRED}: {}", classified.why) } else { reason.to_string() };
            return if surface == Surface::RemoteOp { refused_op(&id, &reason) } else { forbidden(&id, &reason) };
        }
        // Another person's machine is listed, and answered only with what is shared with it. Nothing filters the answer of
        // these routes yet, so until sharing does, it is answered with nothing.
        if classified.state == PeerState::PairedPerson && surface == Surface::Names {
            return forbidden(&id, "nothing is shared with this machine yet");
        }
    }
    // An envelope is good once. Only a request of an install that is not unpaired is kept track of: the gate refuses the others.
    if let (Some(c), Some(nonce)) = (&proven, parts.headers.get(crate::backend::lan::envelope::NONCE_HEADER).and_then(|v| v.to_str().ok())) {
        if c.state != PeerState::Unpaired {
            if let Err(why) = super::replay::first_use(&id, nonce, agentmux_common::time::now_secs()) {
                return forbidden(&id, why);
            }
        }
    }
    if route.fleet {
        match super::fleet::view_for(&state, &origin, &classified, peer_ip, &parts.headers) {
            Ok(view) => {
                parts.extensions.insert(view);
                parts.extensions.insert(super::fleet::Recheck::of(&origin, peer_ip, &parts.headers));
            }
            Err(refused) => return refused,
        }
    }
    // A body that is not read here is bound by the hash the envelope signed; the handler that reads its first part checks it.
    if !route.buffered && proven.is_some() {
        if let Some(hash) = parts.headers.get(crate::backend::lan::envelope::BODY_HEADER).and_then(|v| v.to_str().ok()) {
            parts.extensions.insert(BodyBind(hash.to_string()));
        }
    }
    if let (Some(c), LanOrigin::Install(id)) = (&proven, &origin) {
        if c.state == PeerState::Account {
            if let Some(key) = super::origin::account_install_key(&state, &parts.headers, id, agentmux_common::time::now_secs()) {
                parts.extensions.insert(AccountInstallKey(key));
            }
        }
    }
    parts.extensions.insert(OriginExt(origin));
    next.run(Request::from_parts(parts, body)).await
}

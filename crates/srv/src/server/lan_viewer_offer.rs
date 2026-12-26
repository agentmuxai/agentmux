// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The offer that tells one of my computers it may watch this one, and connects it
//! (`docs/specs/SPEC_ONE_LAN_PAIRING_WITH_A_FEATURE_LIST_2026_12_26.md` section 5).
//!
//! - **Out.** When this computer's person ticks or unticks Watch or Drive, and when a ticked computer appears on the
//!   network or this listener moves, a `POST /agentmux/lan/viewer-offer` goes to it: this listener's port and
//!   certificate fingerprint, what is ticked, and a number that only rises. The install envelope signs it, with this
//!   install's id and the receiver's.
//! - **In.** The LAN gate takes it only from a computer of mine. A newer offer with Watch connects to the offered
//!   certificate (`backend::remote_panes::by_list`); one with nothing ticked forgets the pairing.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::LazyLock;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::backend::lan::gate::Surface;
use crate::backend::reactive::types::LanOrigin;
use crate::backend::remote_panes::by_list::{self, Offered};
use crate::backend::remote_panes::host::Host;
use crate::backend::tower::peers::{Peer, Peers};
use crate::server::lan_gate::layer::OriginExt;
use crate::server::{lan_computers, AppState};

pub(crate) const PATH: &str = "/agentmux/lan/viewer-offer";
/// What the signed body says it is, so no other signed request reads as an offer.
const PURPOSE: &str = "viewer-offer:1";
const SEND_TIMEOUT: Duration = Duration::from_secs(10);
/// How often ticked computers are looked for.
const EVERY: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ViewerOffer {
    pub purpose: String,
    /// The install the offer is for.
    pub to: String,
    pub hostname: String,
    pub channel: String,
    /// This computer's viewer listener; 0 and empty when nothing is ticked.
    pub port: u16,
    pub fingerprint: String,
    pub watch: bool,
    pub drive: bool,
    pub counter: i64,
}

/// Send `install_id` what it may do here now: an offer to connect when Watch is ticked, a withdrawal when not.
pub(crate) async fn send(state: &AppState, install_id: &str) -> Result<(), String> {
    let wan = lan_computers::identity(state).ok_or("this computer has no identity store")?;
    let grant = lan_computers::allowed(state, install_id).await;
    let found = state.lan_discovery.get_all_instances().into_iter().find(|i| i.install_id == install_id).ok_or("that computer is not on the network now")?;
    let (port, fingerprint) = match grant.watch {
        true => (state.viewer.advertised_port().ok_or("this computer's viewer is not listening")?, state.viewer.tls()?.fingerprint.clone()),
        false => (0, String::new()),
    };
    let offer = ViewerOffer {
        purpose: PURPOSE.to_string(),
        to: install_id.to_string(),
        hostname: state.hostname.clone(),
        channel: crate::backend::reactive::registry::local_channel_id(),
        port,
        fingerprint,
        watch: grant.watch,
        drive: grant.drive,
        counter: wan.lan_offer_next(install_id, agentmux_common::time::now_ms()).map_err(|e| e.to_string())?,
    };
    let base = crate::backend::lan::discovery::peer_base_url(&found.address, found.port);
    crate::server::lan_gate::may_send(state, &base, Surface::Watch).await?;
    let request = state
        .local_http_client
        .post(format!("{base}{PATH}"))
        .header(agentmux_common::AUTH_KEY_HEADER, &found.auth_key)
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .timeout(SEND_TIMEOUT)
        .body(serde_json::to_vec(&offer).map_err(|e| e.to_string())?);
    let response = crate::backend::lan::envelope_send::attach(request, &base).send().await.map_err(|e| format!("couldn't reach that computer: {e}"))?;
    match response.status() {
        s if s.is_success() => Ok(()),
        // An AgentMux from before offers has no such route.
        s if s == reqwest::StatusCode::NOT_FOUND => Err("that computer's AgentMux is too old for this: update it".to_string()),
        s => Err(format!("that computer answered {s}")),
    }
}

fn refuse(status: StatusCode, reason: &str) -> Response {
    (status, Json(json!({ "success": false, "reason": reason }))).into_response()
}

/// `POST /agentmux/lan/viewer-offer`.
pub(crate) async fn handle_viewer_offer(
    State(state): State<AppState>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    origin: Option<Extension<OriginExt>>,
    body: Bytes,
) -> Response {
    let LanOrigin::Install(host) = origin.map(|o| o.0 .0).unwrap_or(LanOrigin::NoEnvelope) else {
        return refuse(StatusCode::FORBIDDEN, "not_signed");
    };
    let Ok(offer) = serde_json::from_slice::<ViewerOffer>(&body) else {
        return refuse(StatusCode::BAD_REQUEST, "not_an_offer");
    };
    if offer.purpose != PURPOSE || crate::server::lan_gate::origin::own_install_id(&state).as_deref() != Some(offer.to.as_str()) {
        return refuse(StatusCode::BAD_REQUEST, "not_an_offer");
    }
    lan_computers::refresh(&state, &host).await;
    if !lan_computers::is_mine_now(&state, &host) {
        return refuse(StatusCode::FORBIDDEN, "not_mine");
    }
    let taken = lan_computers::identity(&state).and_then(|wan| wan.lan_offer_take(&host, offer.counter).ok());
    if taken != Some(true) {
        return refuse(StatusCode::CONFLICT, "old_offer");
    }
    let Some(Extension(ConnectInfo(from))) = peer else {
        return refuse(StatusCode::BAD_REQUEST, "no_address");
    };
    // Connecting asks the other computer back, which must not wait on this request.
    tokio::spawn(async move { take(&state, Peers::global(), &host, from.ip().to_canonical(), offer).await });
    (StatusCode::ACCEPTED, Json(json!({ "success": true }))).into_response()
}

/// One offer at a time: two connecting at once would each end the other's pairing on the host.
static TAKING: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(Default::default);

async fn forget(peers: &'static Peers, id: String) {
    match tokio::task::spawn_blocking(move || peers.forget(&id)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => tracing::warn!(error = %e, "viewer offer: could not forget an earlier pairing"),
        Err(e) => tracing::warn!(error = %e, "viewer offer: forgetting an earlier pairing did not finish"),
    }
}

/// Carry out an accepted offer from the computer `host` at `address`.
pub(crate) async fn take(state: &AppState, peers: &'static Peers, host: &str, address: IpAddr, offer: ViewerOffer) {
    let _one = TAKING.lock().await;
    let kept: Vec<Peer> = peers.computers().into_iter().filter(|p| p.install_id == host).collect();
    if !offer.watch {
        for old in kept {
            forget(peers, old.id).await;
        }
        return;
    }
    let address = address.to_string();
    let fingerprint = offer.fingerprint.to_ascii_lowercase();
    for old in &kept {
        if old.host == address && old.port == offer.port && old.fingerprint == fingerprint {
            let answers = match Host::connect(peers, &old.id).await {
                Ok(there) => there.hello().await.is_ok(),
                Err(_) => false,
            };
            if answers {
                return; // the pairing it has still works
            }
        }
    }
    let Some(seed) = lan_computers::identity(state).and_then(|wan| wan.instance_ensure(&state.hostname).ok()).map(|i| i.private_key) else {
        return;
    };
    let offered = Offered { install_id: host.to_string(), address, port: offer.port, fingerprint: fingerprint.clone(), hostname: offer.hostname, channel: offer.channel };
    match by_list::connect(peers, &offered, &seed, &state.hostname).await {
        Ok(new) => {
            if kept.iter().any(|old| old.fingerprint != fingerprint) {
                crate::backend::viewer::audit::certificate_changed(&new.hostname);
            }
            for old in kept {
                forget(peers, old.id).await;
            }
            tracing::info!(host = %new.hostname, "viewer offer: connected, with no code");
        }
        Err(e) => tracing::warn!(error = %e, "viewer offer: could not connect"),
    }
}

/// Look for ticked computers from srv's start on, and offer to each that appears, and again when this listener moves.
pub(crate) fn start(state: &AppState) {
    let state = state.clone();
    tokio::spawn(async move {
        let mut offered: HashMap<String, (u16, String)> = HashMap::new();
        loop {
            tokio::time::sleep(EVERY).await;
            look(&state, &mut offered).await;
        }
    });
}

async fn look(state: &AppState, offered: &mut HashMap<String, (u16, String)>) {
    let Some(wan) = lan_computers::identity(state) else { return };
    let (Some(port), Ok(tls)) = (state.viewer.advertised_port(), state.viewer.tls()) else {
        offered.clear();
        return;
    };
    let here = (port, tls.fingerprint.clone());
    let on_network: Vec<String> = state.lan_discovery.get_all_instances().into_iter().map(|i| i.install_id).collect();
    // One that left is offered to again when it is back.
    offered.retain(|id, _| on_network.contains(id));
    for grant in wan.lan_grants_list().unwrap_or_default() {
        let id = grant.install_id;
        if !grant.watch || !on_network.contains(&id) || offered.get(&id) == Some(&here) {
            continue;
        }
        match send(state, &id).await {
            Ok(()) => {
                offered.insert(id, here.clone());
            }
            Err(e) => tracing::debug!(error = %e, "viewer offer: not sent"),
        }
    }
}

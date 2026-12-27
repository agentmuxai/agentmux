// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The offer that tells one of my computers it may watch this one, and connects it
//! (`docs/specs/SPEC_ONE_LAN_PAIRING_WITH_A_FEATURE_LIST_2026_12_26.md` section 5).
//!
//! - **Out.** When this computer's person ticks or unticks Watch or Drive, and when a ticked computer appears on the
//!   network or this listener moves, and again until it has connected, a `POST /agentmux/lan/viewer-offer` goes to it: this listener's port and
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
use crate::backend::remote_panes::host::{stopped_letting, Host};
use crate::backend::remote_panes::pane::Panes;
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::backend::tower::peers::{Peer, Peers};
use crate::server::lan_gate::layer::OriginExt;
use crate::server::lan_computers::{self, Standing};
use crate::server::AppState;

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

/// Why a computer was not told what it may do here.
#[derive(Debug)]
pub(crate) enum NotSent {
    /// Nothing to say for now: every computer is blocked, nothing definite is known of this one, it is away, or this
    /// computer's viewer is not listening. Looked at again each time.
    Waiting(&'static str),
    /// It runs an AgentMux from before offers.
    TooOld,
    Failed(String),
}

impl std::fmt::Display for NotSent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotSent::Waiting(why) => f.write_str(why),
            NotSent::TooOld => f.write_str("that computer's AgentMux is too old for this: update it"),
            NotSent::Failed(why) => f.write_str(why),
        }
    }
}

/// Tell `install_id` what it may do here: an offer to connect when Watch is ticked, a withdrawal when the stored list
/// says nothing is. Answers whether it was an offer. What stood in the way is kept for its row.
///
/// A computer that is ticked but blocked, or not known to be mine now, is told nothing: a withdrawal would make it
/// forget the pairing over something that may pass, and the gate sends nothing to one that is definitely not mine.
pub(crate) async fn send(state: &AppState, install_id: &str) -> Result<bool, NotSent> {
    let sent = deliver(state, install_id).await;
    let trouble = match &sent {
        Err(NotSent::TooOld) => Some("too_old"),
        Err(NotSent::Failed(_)) => Some("unreached"),
        _ => None,
    };
    let changed = {
        let mut kept = state.viewer.offer_trouble.lock();
        let before = kept.get(install_id).copied();
        match trouble {
            Some(trouble) => kept.insert(install_id.to_string(), trouble),
            None => kept.remove(install_id),
        };
        before != trouble
    };
    if changed {
        state.broker.publish_event::<crate::backend::mps_events::ViewerDevicesChanged>(&(), vec![], 0);
    }
    sent
}

async fn deliver(state: &AppState, install_id: &str) -> Result<bool, NotSent> {
    let failed = |e: String| NotSent::Failed(e);
    let wan = lan_computers::identity(state).ok_or(NotSent::Waiting("this computer has no identity store"))?;
    let grant = wan.lan_grant_get(install_id).map_err(|e| failed(e.to_string()))?;
    if grant.watch {
        lan_computers::refresh(state, install_id).await;
        match lan_computers::standing(state, install_id) {
            Standing::Mine if lan_computers::blocked(state) => return Err(NotSent::Waiting("every computer is blocked")),
            Standing::Mine => {}
            Standing::NotMine => return Err(NotSent::Waiting("that computer is not one of yours now")),
            Standing::Unknown => return Err(NotSent::Waiting("nothing definite is known of that computer yet")),
        }
    }
    let found = state
        .lan_discovery
        .get_all_instances()
        .into_iter()
        .find(|i| i.install_id == install_id)
        .ok_or(NotSent::Waiting("that computer is not on the network now"))?;
    let (port, fingerprint) = match grant.watch {
        true => (
            state.viewer.advertised_port().ok_or(NotSent::Waiting("this computer's viewer is not listening"))?,
            state.viewer.tls().map_err(failed)?.fingerprint.clone(),
        ),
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
        counter: wan.lan_offer_next(install_id, agentmux_common::time::now_ms()).map_err(|e| failed(e.to_string()))?,
    };
    let base = crate::backend::lan::discovery::peer_base_url(&found.address, found.port);
    crate::server::lan_gate::may_send(state, &base, Surface::Watch).await.map_err(failed)?;
    let request = state
        .local_http_client
        .post(format!("{base}{PATH}"))
        .header(agentmux_common::AUTH_KEY_HEADER, &found.auth_key)
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .timeout(SEND_TIMEOUT)
        .body(serde_json::to_vec(&offer).map_err(|e| failed(e.to_string()))?);
    let response = crate::backend::lan::envelope_send::attach(request, &base)
        .send()
        .await
        .map_err(|e| failed(format!("couldn't reach that computer: {e}")))?;
    match response.status() {
        s if s.is_success() => Ok(grant.watch),
        // An AgentMux from before offers has no such route.
        s if s == reqwest::StatusCode::NOT_FOUND => Err(NotSent::TooOld),
        s => Err(failed(format!("that computer answered {s}"))),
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

/// One connect at a time: two at once would each end the other's pairing on the host. Not held between two tries, so
/// one computer that cannot be reached does not delay another's offer.
static TAKING: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(Default::default);

/// The counter of the newest offer or withdrawal taken from each computer: an older one is not carried out, nor tried
/// again.
static NEWEST: LazyLock<std::sync::Mutex<HashMap<String, i64>>> = LazyLock::new(Default::default);

/// How long after a connect that failed the next is tried: doubling from the first wait to the longest.
const AGAIN_FIRST: Duration = if cfg!(test) { Duration::from_millis(200) } else { Duration::from_secs(8) };
const AGAIN_MAX: Duration = Duration::from_secs(300);

fn newest() -> std::sync::MutexGuard<'static, HashMap<String, i64>> {
    NEWEST.lock().unwrap_or_else(|e| e.into_inner())
}

async fn forget(peers: &'static Peers, id: String) {
    match tokio::task::spawn_blocking(move || peers.forget(&id)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => tracing::warn!(error = %e, "viewer offer: could not forget an earlier pairing"),
        Err(e) => tracing::warn!(error = %e, "viewer offer: forgetting an earlier pairing did not finish"),
    }
}

/// The pairing with `install_id` ended, from either side: what this computer kept to watch it goes, and its open views
/// end. Kept, it would go on answering a click in Fleet with a view that reconnects for ever.
pub(crate) fn unpaired(panes: &Panes, install_id: &str) {
    if install_id.is_empty() {
        return;
    }
    for peer in panes.peers().computers().into_iter().filter(|p| p.install_id == install_id) {
        match panes.peers().forget(&peer.id) {
            Ok(()) => panes.end_computer(&peer.id),
            Err(e) => tracing::warn!(error = %e, "lan unpair: could not forget what was kept to watch that computer"),
        }
    }
}

/// Carry out an accepted offer from the computer `host` at `address`. A connect that fails is tried again until it
/// works, the host says this computer is not ticked, or a newer offer or a withdrawal from it is taken.
pub(crate) async fn take(state: &AppState, peers: &'static Peers, host: &str, address: IpAddr, offer: ViewerOffer) {
    {
        let mut seen = newest();
        let latest = seen.entry(host.to_string()).or_insert(offer.counter);
        if offer.counter < *latest {
            return;
        }
        *latest = offer.counter;
    }
    let mut wait = AGAIN_FIRST;
    let mut again = false;
    loop {
        if again {
            lan_computers::refresh(state, host).await;
        }
        // The first try follows the check the offer passed; a later one only while the host is still known as mine.
        if !again || lan_computers::is_mine_now(state, host) {
            let _one = TAKING.lock().await;
            if newest().get(host) != Some(&offer.counter) {
                return;
            }
            if apply(state, peers, host, address, &offer).await {
                return;
            }
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(AGAIN_MAX);
        again = true;
        if newest().get(host) != Some(&offer.counter) {
            return;
        }
    }
}

/// One try at [`take`], with [`TAKING`] held. `true` when there is nothing left to try.
async fn apply(state: &AppState, peers: &'static Peers, host: &str, address: IpAddr, offer: &ViewerOffer) -> bool {
    let kept: Vec<Peer> = peers.computers().into_iter().filter(|p| p.install_id == host).collect();
    if !offer.watch {
        for old in kept {
            stopped_letting(&old.id, &old.hostname);
            forget(peers, old.id).await;
        }
        return true;
    }
    // Where the network has it now, then where its offer came from: it may have moved since.
    let from = address.to_string();
    let mut addresses = lan_computers::addresses_of(state, host);
    if !addresses.contains(&from) {
        addresses.push(from);
    }
    let fingerprint = offer.fingerprint.to_ascii_lowercase();
    for old in &kept {
        if addresses.contains(&old.host) && old.port == offer.port && old.fingerprint == fingerprint {
            let answers = match Host::connect(peers, &old.id).await {
                Ok(there) => there.hello().await.is_ok(),
                Err(_) => false,
            };
            if answers {
                return true; // the pairing it has still works
            }
        }
    }
    let Some(seed) = lan_computers::identity(state).and_then(|wan| wan.instance_ensure(&state.hostname).ok()).map(|i| i.private_key) else {
        return false;
    };
    for address in addresses {
        let offered = Offered { install_id: host.to_string(), address, port: offer.port, fingerprint: fingerprint.clone(), hostname: offer.hostname.clone(), channel: offer.channel.clone() };
        match by_list::connect(peers, &offered, &seed, &state.hostname).await {
            Ok(new) => {
                if kept.iter().any(|old| old.fingerprint != fingerprint) {
                    crate::backend::viewer::audit::certificate_changed(&new.hostname);
                }
                // The entry it was connected under stays (the same id); any other one for that install goes.
                for old in kept.iter().filter(|old| old.id != new.id) {
                    forget(peers, old.id.clone()).await;
                }
                // Used once, so the host knows this computer connected: until then it offers again.
                if let Ok(there) = Host::connect(peers, &new.id).await {
                    let _ = there.hello().await;
                }
                tracing::info!(host = %new.hostname, "viewer offer: connected, with no code");
                return true;
            }
            Err(e) => {
                tracing::warn!(error = %e, "viewer offer: could not connect");
                if e.not_ticked {
                    return true;
                }
            }
        }
    }
    false
}

/// How long after a send that failed the next one is tried: doubling from the first wait to the longest.
const RETRY_FIRST_SECS: i64 = 30;
const RETRY_MAX_SECS: i64 = 300;
/// The longest wait for a computer whose AgentMux is too old for offers.
const TOO_OLD_MAX_SECS: i64 = 3600;

/// An offer a computer took, and whether it has connected since.
struct Told {
    /// (port, certificate, when its list was set). A tick after an untick is a newer list, so it is offered again even
    /// to the same listener.
    offer: (u16, String, i64),
    /// When it was first sent, in ms: a request with a token of its own after this shows it connected.
    since_ms: i64,
    connected: bool,
    /// Until it has: not before when it is offered again, and the wait that led there (seconds).
    again: (i64, i64),
}

/// Whether `install_id` has used a pairing here since `since_ms`.
fn used_since(state: &AppState, wan: &WanIdentityStore, install_id: &str, since_ms: i64) -> bool {
    wan.lan_grant_devices(install_id)
        .unwrap_or_default()
        .iter()
        .any(|id| matches!(state.mstore.viewer_device_get(id), Ok(Some(device)) if device.last_seen_ms >= since_ms))
}

/// What the watcher remembers between two looks.
#[derive(Default)]
pub(crate) struct Memory {
    /// The offer each computer last took.
    told: HashMap<String, Told>,
    /// When a send that failed may next be tried: install id to (not before, the wait that led there, the AgentMux
    /// version it announced then).
    retry: HashMap<String, (i64, i64, String)>,
}

/// Look for ticked computers from srv's start on: offer to each that appears, and again when this listener moves.
pub(crate) fn start(state: &AppState) {
    let state = state.clone();
    tokio::spawn(async move {
        let mut memory = Memory::default();
        loop {
            tokio::time::sleep(EVERY).await;
            lan_computers::keep(&state).await;
            look(&state, &mut memory, agentmux_common::time::now_secs()).await;
        }
    });
}

/// One look at the network, at `now` (seconds).
pub(crate) async fn look(state: &AppState, memory: &mut Memory, now: i64) {
    let Some(wan) = lan_computers::identity(state) else { return };
    let (Some(port), Ok(tls)) = (state.viewer.advertised_port(), state.viewer.tls()) else {
        memory.told.clear();
        return;
    };
    let fingerprint = tls.fingerprint.clone();
    let on_network: HashMap<String, String> = state.lan_discovery.get_all_instances().into_iter().map(|i| (i.install_id, i.version)).collect();
    // One that left is told again when it is back. One that now announces another version is tried at once: it may be
    // new enough now.
    memory.told.retain(|id, _| on_network.contains_key(id));
    memory.retry.retain(|id, (_, _, then)| on_network.get(id).is_some_and(|now| now.as_str() == then.as_str()));
    for grant in wan.lan_grants_list().unwrap_or_default() {
        let id = grant.install_id;
        if !grant.watch {
            memory.told.remove(&id);
            memory.retry.remove(&id);
            continue;
        }
        let Some(version) = on_network.get(&id) else { continue };
        let offer = (port, fingerprint.clone(), grant.updated_at);
        // Taken is not connected: the other computer may restart before it manages to. Until its pairing has been used
        // here it is offered again, less and less often.
        if let Some(told) = memory.told.get_mut(&id).filter(|told| told.offer == offer) {
            told.connected = told.connected || used_since(state, &wan, &id, told.since_ms);
            if told.connected || now < told.again.0 {
                continue;
            }
        }
        if memory.retry.get(&id).is_some_and(|(not_before, ..)| now < *not_before) {
            continue;
        }
        let sent_ms = agentmux_common::time::now_ms();
        let longest = match send(state, &id).await {
            Ok(offered) => {
                memory.retry.remove(&id);
                if !offered {
                    // Unticked while this ran: nothing is offered, so nothing is remembered.
                    memory.told.remove(&id);
                    continue;
                }
                let earlier = memory.told.get(&id).filter(|told| told.offer == offer);
                let since_ms = earlier.map_or(sent_ms, |told| told.since_ms);
                let wait = earlier.map_or(RETRY_FIRST_SECS, |told| (told.again.1 * 2).min(RETRY_MAX_SECS));
                memory.told.insert(id, Told { offer, since_ms, connected: false, again: (now + wait, wait) });
                continue;
            }
            Err(NotSent::Waiting(_)) => continue,
            Err(NotSent::TooOld) => TOO_OLD_MAX_SECS,
            Err(e @ NotSent::Failed(_)) => {
                tracing::debug!(error = %e, "viewer offer: not sent");
                RETRY_MAX_SECS
            }
        };
        let wait = memory.retry.get(&id).map_or(RETRY_FIRST_SECS, |(_, wait, _)| (wait * 2).min(longest));
        memory.retry.insert(id, (now + wait, wait, version.clone()));
    }
}

#[cfg(test)]
#[path = "lan_viewer_offer_tests.rs"]
mod tests;

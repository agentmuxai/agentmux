// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The offer that tells one of my computers it may watch this one, and connects it
//! (`docs/specs/SPEC_ONE_LAN_PAIRING_WITH_A_FEATURE_LIST_2026_12_26.md` section 5).
//!
//! - **Out.** When this computer's person ticks or unticks Watch or Drive, and when a ticked computer appears on the
//!   network or restarts there or this listener moves, and again until it has connected, a
//!   `POST /agentmux/lan/viewer-offer` goes to it: this listener's port and certificate fingerprint, what is ticked, and
//!   a number that only rises. The install envelope signs it, with this install's id and the receiver's.
//! - **In.** The LAN gate takes it only from a computer of mine. A newer offer with Watch connects to the offered
//!   certificate (`backend::remote_panes::by_list`); one with nothing ticked forgets the pairing.
//! - **Asked again.** A computer that keeps no pairing to watch one of mine (it forgot it, or never managed to
//!   connect) asks for the offer when its person opens an agent there: `POST /agentmux/lan/viewer-offer/ask`, signed
//!   the same way. The answer is what this computer's list says of the asker, and the offer follows.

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

use crate::backend::lan::discovery::{peer_base_url, LanInstance};
use crate::backend::lan::gate::Surface;
use crate::backend::reactive::types::LanOrigin;
use crate::backend::remote_panes::by_list::{self, Offered};
use crate::backend::remote_panes::host::{stopped_letting, Host};
use crate::backend::remote_panes::pane::Panes;
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::backend::tower::peers::{Peer, Peers};
use crate::server::lan_gate::layer::OriginExt;
use crate::server::lan_computers::{self, Standing};
use crate::server::lan_retry::{reach_of_error, reach_of_status, to_computer, Reach};
use crate::server::AppState;

pub(crate) const PATH: &str = "/agentmux/lan/viewer-offer";
/// What the signed body says it is, so no other signed request reads as an offer.
const PURPOSE: &str = "viewer-offer:1";
const SEND_TIMEOUT: Duration = Duration::from_secs(10);
pub(crate) const ASK_PATH: &str = "/agentmux/lan/viewer-offer/ask";
const ASK_PURPOSE: &str = "viewer-offer-ask:1";
/// The shortest time between two offers made because the same computer asked.
const ASK_EVERY: Duration = if cfg!(test) { Duration::from_secs(1) } else { Duration::from_secs(10) };
/// How long an ask waits for the pairing its offer should lead to.
const ASK_WAIT: Duration = if cfg!(test) { Duration::from_secs(10) } else { Duration::from_secs(15) };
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

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct ViewerAsk {
    pub purpose: String,
    /// The install that is asked.
    pub to: String,
}

/// What a computer that asks is told: what this one's list says of it, and no more.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Asked {
    pub watch: bool,
    /// It is ticked, and every computer is blocked here now.
    #[serde(default)]
    pub blocked: bool,
}

/// How asking a computer of mine for its offer came out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// This computer keeps a pairing to watch it: that pairing's id.
    Connected(String),
    /// It does not tick this computer.
    NotTicked,
    /// Its AgentMux is from before asking, so from before lists too: a link is still how it is watched.
    TooOld,
    /// It ticks this computer and blocks every computer now.
    Blocked,
    /// No connection came of it: the port its offer named, 0 when none is known.
    Unreached(u16),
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
    let found = state.lan_discovery.entry_of_install(install_id).ok_or(NotSent::Waiting("that computer is not on the network now"))?;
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
    let body = serde_json::to_vec(&offer).map_err(|e| failed(e.to_string()))?;
    match to_computer(state, &found, |found| post_once(state, found, PATH, &body)).await {
        Ok(_) => Ok(grant.watch),
        Err(Untaken::Gate(why)) => Err(failed(why)),
        Err(Untaken::NoAnswer(e)) => Err(failed(format!("couldn't reach that computer: {e}"))),
        // An AgentMux from before offers has no such route.
        Err(Untaken::Answered(s)) if s == reqwest::StatusCode::NOT_FOUND => Err(NotSent::TooOld),
        Err(Untaken::Answered(s)) => Err(failed(format!("that computer answered {s}"))),
    }
}

/// Why a post to a computer was not taken.
enum Untaken {
    /// The LAN gate let nothing be sent.
    Gate(String),
    NoAnswer(reqwest::Error),
    Answered(reqwest::StatusCode),
}

/// One post of `body` to `path` at the entry `entry`, checked by the gate and signed for the computer announced there.
async fn post_once(state: &AppState, entry: LanInstance, path: &str, body: &[u8]) -> Result<reqwest::Response, (Untaken, Reach)> {
    let base = peer_base_url(&entry.address, entry.port);
    crate::server::lan_gate::may_send(state, &base, Surface::Watch).await.map_err(|why| (Untaken::Gate(why), Reach::Known))?;
    let request = state
        .local_http_client
        .post(format!("{base}{path}"))
        .header(agentmux_common::AUTH_KEY_HEADER, &entry.auth_key)
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .timeout(SEND_TIMEOUT)
        .body(body.to_vec());
    let response = crate::backend::lan::envelope_send::attach(request, &base).send().await.map_err(|e| {
        let reach = reach_of_error(&e);
        (Untaken::NoAnswer(e), reach)
    })?;
    match response.status() {
        s if s.is_success() => Ok(response),
        s => Err((Untaken::Answered(s), reach_of_status(s))),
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

/// Whether the computer `install_id` may be offered to again now because it asked: not more often than [`ASK_EVERY`].
fn may_offer_again(state: &AppState, install_id: &str) -> bool {
    let mut asked = state.viewer.asked_again.lock();
    let now = std::time::Instant::now();
    if asked.get(install_id).is_some_and(|then| now.duration_since(*then) < ASK_EVERY) {
        return false;
    }
    asked.insert(install_id.to_string(), now);
    true
}

/// `POST /agentmux/lan/viewer-offer/ask`. It grants nothing: what is offered is what the list here already says.
pub(crate) async fn handle_viewer_ask(State(state): State<AppState>, origin: Option<Extension<OriginExt>>, body: Bytes) -> Response {
    let LanOrigin::Install(asker) = origin.map(|o| o.0 .0).unwrap_or(LanOrigin::NoEnvelope) else {
        return refuse(StatusCode::FORBIDDEN, "not_signed");
    };
    let Ok(ask) = serde_json::from_slice::<ViewerAsk>(&body) else {
        return refuse(StatusCode::BAD_REQUEST, "not_an_ask");
    };
    if ask.purpose != ASK_PURPOSE || crate::server::lan_gate::origin::own_install_id(&state).as_deref() != Some(ask.to.as_str()) {
        return refuse(StatusCode::BAD_REQUEST, "not_an_ask");
    }
    lan_computers::refresh(&state, &asker).await;
    if !lan_computers::is_mine_now(&state, &asker) {
        return refuse(StatusCode::FORBIDDEN, "not_mine");
    }
    let Some(grant) = lan_computers::identity(&state).and_then(|wan| wan.lan_grant_get(&asker).ok()) else {
        return refuse(StatusCode::SERVICE_UNAVAILABLE, "no_list");
    };
    let blocked = grant.watch && lan_computers::blocked(&state);
    if grant.watch && !blocked && may_offer_again(&state, &asker) {
        tokio::spawn(async move {
            if let Err(e) = send(&state, &asker).await {
                tracing::debug!(error = %e, "viewer offer: asked for, not sent");
            }
        });
    }
    Json(Asked { watch: grant.watch, blocked }).into_response()
}

/// The pairing this computer keeps to watch the install `host`.
fn kept_for(peers: &Peers, host: &str) -> Option<String> {
    peers.computers().into_iter().find(|p| p.install_id == host).map(|p| p.id)
}

/// Ask the computer of mine `host` for its offer again, and wait a while for the pairing it should lead to. The offer
/// comes as any other does ([`handle_viewer_offer`]), and is taken as any other is.
pub(crate) async fn ask(state: &AppState, peers: &'static Peers, host: &str) -> Result<Outcome, String> {
    if let Some(id) = kept_for(peers, host) {
        return Ok(Outcome::Connected(id));
    }
    lan_computers::refresh(state, host).await;
    if !lan_computers::is_mine_now(state, host) {
        return Ok(Outcome::NotTicked);
    }
    // The port of an earlier try that failed, should no new one be made while this waits.
    let earlier = state.viewer.connect_trouble.lock().remove(host);
    let unreached = |port: Option<u16>| Outcome::Unreached(port.or(earlier).unwrap_or(0));
    let Some(found) = state.lan_discovery.entry_of_install(host) else {
        return Ok(unreached(None));
    };
    let body = serde_json::to_vec(&ViewerAsk { purpose: ASK_PURPOSE.to_string(), to: host.to_string() }).map_err(|e| e.to_string())?;
    let response = match to_computer(state, &found, |found| post_once(state, found, ASK_PATH, &body)).await {
        Ok(response) => response,
        Err(Untaken::Gate(why)) => return Err(why),
        Err(Untaken::NoAnswer(_)) => return Ok(unreached(None)),
        // An AgentMux from before asking has no such route.
        Err(Untaken::Answered(s)) if s == reqwest::StatusCode::NOT_FOUND => return Ok(Outcome::TooOld),
        Err(Untaken::Answered(s)) => return Err(format!("that computer answered {s}")),
    };
    let asked: Asked = response.json().await.map_err(|e| format!("that computer answered oddly: {e}"))?;
    if !asked.watch {
        return Ok(Outcome::NotTicked);
    }
    if asked.blocked {
        return Ok(Outcome::Blocked);
    }
    let until = tokio::time::Instant::now() + ASK_WAIT;
    while tokio::time::Instant::now() < until {
        if let Some(id) = kept_for(peers, host) {
            return Ok(Outcome::Connected(id));
        }
        let failed = state.viewer.connect_trouble.lock().get(host).copied();
        if failed.is_some() {
            return Ok(unreached(failed));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(unreached(None))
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
        state.viewer.connect_trouble.lock().remove(host);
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
                state.viewer.connect_trouble.lock().remove(host);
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
                state.viewer.connect_trouble.lock().remove(host);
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
    state.viewer.connect_trouble.lock().insert(host.to_string(), offer.port);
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

/// One start of a computer's AgentMux, as it is announced: port, LAN key and version. A restart or an update makes another.
type Start = (u16, String, String);

/// The starts of each computer on the network now.
fn starts_on_network(state: &AppState) -> HashMap<String, Vec<Start>> {
    let mut found: HashMap<String, Vec<Start>> = HashMap::new();
    for i in state.lan_discovery.get_all_instances() {
        found.entry(i.install_id).or_default().push((i.port, i.auth_key, i.version));
    }
    found
}

/// What the watcher remembers between two looks.
#[derive(Default)]
pub(crate) struct Memory {
    /// The offer each computer last took.
    told: HashMap<String, Told>,
    /// When a send that failed may next be tried: install id to (not before, the wait that led there).
    retry: HashMap<String, (i64, i64)>,
    /// The starts each computer had announced when it was last sent to.
    sent_to: HashMap<String, Vec<Start>>,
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
    let on_network = starts_on_network(state);
    // One that left is told again when it is back.
    memory.told.retain(|id, _| on_network.contains_key(id));
    memory.retry.retain(|id, _| on_network.contains_key(id));
    memory.sent_to.retain(|id, _| on_network.contains_key(id));
    for grant in wan.lan_grants_list().unwrap_or_default() {
        let id = grant.install_id;
        if !grant.watch {
            memory.told.remove(&id);
            memory.retry.remove(&id);
            continue;
        }
        let Some(starts) = on_network.get(&id) else { continue };
        // A start that was not there at the last send: it restarted or was updated. It may listen on another port, hold
        // another key or be new enough now, so what was waited for the earlier start is over.
        let restarted = memory.sent_to.get(&id).is_some_and(|then| starts.iter().any(|s| !then.contains(s)));
        if restarted {
            memory.retry.remove(&id);
        }
        let offer = (port, fingerprint.clone(), grant.updated_at);
        // Taken is not connected: the other computer may restart before it manages to. Until its pairing has been used
        // here it is offered again, less and less often.
        if let Some(told) = memory.told.get_mut(&id).filter(|told| told.offer == offer) {
            told.connected = told.connected || used_since(state, &wan, &id, told.since_ms);
            if told.connected || (now < told.again.0 && !restarted) {
                continue;
            }
        }
        if memory.retry.get(&id).is_some_and(|(not_before, ..)| now < *not_before) {
            continue;
        }
        let sent_ms = agentmux_common::time::now_ms();
        let sent = send(state, &id).await;
        if !matches!(sent, Err(NotSent::Waiting(_))) {
            memory.sent_to.insert(id.clone(), starts.clone());
        }
        let longest = match sent {
            Ok(offered) => {
                memory.retry.remove(&id);
                if !offered {
                    // Unticked while this ran: nothing is offered, so nothing is remembered.
                    memory.told.remove(&id);
                    continue;
                }
                let earlier = memory.told.get(&id).filter(|told| told.offer == offer);
                let since_ms = earlier.map_or(sent_ms, |told| told.since_ms);
                let wait = earlier.filter(|_| !restarted).map_or(RETRY_FIRST_SECS, |told| (told.again.1 * 2).min(RETRY_MAX_SECS));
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
        let wait = memory.retry.get(&id).map_or(RETRY_FIRST_SECS, |(_, wait)| (wait * 2).min(longest));
        memory.retry.insert(id, (now + wait, wait));
    }
}

#[cfg(test)]
#[path = "lan_viewer_offer_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "lan_viewer_offer_restart_tests.rs"]
mod restart_tests;

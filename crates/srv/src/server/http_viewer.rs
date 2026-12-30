// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The viewer routes a paired device calls, served only on the viewer
//! listener (TLS, `backend::lan::listeners`), never on the loopback or LAN
//! routers (agentmux-mobile's SPEC_AGENT_STATUS_AND_LIVE_PANE_FEED_2026_10_07
//! §13.2, §13.3):
//!
//! - `POST /agentmux/viewer/pair`: a pairing code for a viewer token.
//! - `POST /agentmux/viewer/computer/challenge` and `…/computer/pair`
//!   (`server::http_viewer_computer_pair`): one of my computers that is
//!   ticked for Watch, signed with its install key, for a viewer token.
//!   These three are the only routes without a token.
//! - `GET /agentmux/viewer/hello`, `GET /agentmux/viewer/agents`,
//!   `GET /agentmux/viewer/agents/:name/feed`, `…/history`
//!   (`server::http_viewer_history`), `…/attachments/:id`
//!   (`server::http_viewer_attachments`), `GET /agentmux/viewer/panes`,
//!   `GET /agentmux/viewer/terminals/:block_id/feed`
//!   (`server::http_viewer_terminal`), `GET /agentmux/viewer/procs`, and
//!   `GET /agentmux/viewer/sysinfo` and `…/sysinfo/feed`
//!   (`server::http_viewer_sysinfo`):
//!   `Authorization: Bearer amxv_…` only. Neither the `lan_key` nor the instance `auth_key` opens
//!   them, and the token opens nothing else: no other router knows it.
//!
//! - `POST /agentmux/viewer/agents/:name/input` (`server::http_viewer_input`):
//!   a message to an agent, as the user, from a device the owner allowed to
//!   send, signed by the device's key.
//!
//! Read-only otherwise. An agent hidden from paired devices is left out of
//! the list and its feed and input are 404; agents of other channels on this
//! machine are 404 too for now (they are not in this channel's registry).

use std::convert::Infallible;
use std::net::SocketAddr;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path, Query};
use futures_util::Stream;
use serde::Deserialize;

use super::*;
use crate::backend::blockcontroller::PendingFacts;
use crate::backend::rpc_types::CommandBlockfileReadRangeData;
use crate::backend::storage::viewer_devices::DeviceKind;
use crate::backend::viewer::feed::{self, AppendStep, Cursor, HubEvent};
use crate::backend::viewer::audit::{self, Proof, ViewerActor};
use crate::backend::viewer::{pairing, signing, FeedLease, FeedRefused};

/// Heartbeat comment on a quiet feed.
pub(crate) const FEED_HEARTBEAT: Duration = Duration::from_secs(15);
/// How often a feed looks at its agent's state. One controller lookup and one
/// block read, so a second is cheap and keeps the device's chip current.
pub(crate) const STATUS_POLL: Duration = Duration::from_secs(1);
/// How often a feed checks that its agent hasn't moved to another block, and
/// reads lines of the agent's shared transcript that no event of this block
/// brought (another block, or another srv instance, running the same agent).
/// The desktop pane polls the shared transcript as often
/// (`useAgentStream.ts`, `SHARED_ZONE_POLL_MS`).
pub(crate) const FOLLOW_POLL: Duration = Duration::from_secs(5);
/// The snapshot: the last 50 turns or 256 KB, whichever is smaller.
const SNAPSHOT_TAIL_TURNS: u32 = 50;
const SNAPSHOT_TAIL_BYTES: u64 = 256 * 1024;
/// The most lines one bounded read returns (`blockfile:read_range`'s cap).
const READ_LIMIT: u64 = 10_000;
pub(crate) const RETRY_PREAMBLE: &[u8] = b"retry: 3000\n\n";
pub(crate) const HEARTBEAT: &[u8] = b": hb\n\n";

/// The paired device a request authenticated as.
#[derive(Debug, Clone)]
pub(crate) struct ViewerCaller {
    pub device_id: String,
}

/// The viewer router: pairing, plus the token-gated read-only routes.
pub fn build_viewer_router(state: AppState) -> Router {
    let authed = Router::new()
        .route("/agentmux/viewer/hello", get(handle_viewer_hello))
        .route("/agentmux/viewer/agents", get(handle_viewer_agents))
        .route("/agentmux/viewer/agents/:name/feed", get(handle_viewer_feed))
        .route("/agentmux/viewer/agents/:name/history", get(super::http_viewer_history::handle_viewer_history))
        .route(
            "/agentmux/viewer/agents/:name/attachments/:id",
            get(super::http_viewer_attachments::handle_viewer_attachment),
        )
        .route(
            "/agentmux/viewer/agents/:name/input",
            post(super::http_viewer_input::handle_viewer_input)
                .layer(axum::extract::DefaultBodyLimit::max(super::http_viewer_input::MAX_INPUT_BODY)),
        )
        .route("/agentmux/viewer/procs", get(handle_viewer_procs))
        .route("/agentmux/viewer/panes", get(handle_viewer_panes))
        .route("/agentmux/viewer/sysinfo", get(super::http_viewer_sysinfo::handle_viewer_sysinfo))
        .route("/agentmux/viewer/sysinfo/feed", get(super::http_viewer_sysinfo::handle_viewer_sysinfo_feed))
        .route(
            "/agentmux/viewer/terminals/:block_id/feed",
            get(super::http_viewer_terminal::handle_viewer_terminal_feed),
        )
        .route_layer(middleware::from_fn_with_state(state.clone(), viewer_auth_middleware));
    let by_list = Router::new()
        .route(crate::backend::remote_panes::by_list::CHALLENGE_PATH, post(super::http_viewer_computer_pair::handle_challenge))
        .route(crate::backend::remote_panes::by_list::PAIR_PATH, post(super::http_viewer_computer_pair::handle_pair))
        .layer(axum::extract::DefaultBodyLimit::max(super::http_viewer_computer_pair::MAX_BODY));
    Router::new()
        .route("/agentmux/viewer/pair", post(handle_viewer_pair))
        .merge(by_list)
        .merge(authed)
        .with_state(state)
}

/// Admit a request carrying a paired device's viewer token: its SHA-256 is
/// compared, in constant time, with every paired device's. Stamps the
/// device's `last_seen_ms` at most once a minute.
async fn viewer_auth_middleware(State(state): State<AppState>, mut req: Request<Body>, next: Next) -> Response {
    let token = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|t| t.starts_with(pairing::TOKEN_PREFIX));
    let Some(token) = token else {
        return unauthorized();
    };
    let hash = pairing::token_hash(token);
    let devices = match state.mstore.viewer_device_token_hashes() {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!(error = %e, "viewer: could not read paired devices");
            return unauthorized();
        }
    };
    let mut device_id = None;
    for (id, stored) in devices {
        if secret_eq(stored.as_bytes(), hash.as_bytes()) {
            device_id = Some(id);
        }
    }
    let Some(device_id) = device_id else {
        return unauthorized();
    };
    super::http_viewer_computers::refresh(&state, &device_id).await;
    if let Some(refused) = super::http_viewer_computers::admit(&state, &device_id, req.uri().path()) {
        return refused;
    }
    // Stopped by the host's person (`viewer.stop-watching`): nothing but `hello` until allowed again, so a device
    // can't read history, an attachment or the list, or send, with what it had before the stop.
    if state.viewer.viewing_stopped(&device_id) && req.uri().path() != "/agentmux/viewer/hello" {
        return feed_refused(FeedRefused::Stopped);
    }
    let now = agentmux_common::time::now_ms();
    if state.viewer.last_seen_due(&device_id, now) {
        if let Err(e) = state.mstore.viewer_device_touch(&device_id, now) {
            tracing::debug!(error = %e, "viewer: could not stamp last_seen");
        }
    }
    req.extensions_mut().insert(ViewerCaller { device_id });
    next.run(req).await
}

#[derive(Deserialize)]
pub(crate) struct PairBody {
    code: String,
    device_name: String,
    #[serde(default)]
    device_key: Option<String>,
    /// `phone` (the default) or `computer`.
    #[serde(default)]
    device_kind: Option<String>,
}

fn bad_request(msg: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response()
}

/// `POST /agentmux/viewer/pair`: `{code, device_name, device_key?}` for
/// `{token, device_id, hostname, channel, version, install_id?}`; 401 for an
/// unknown or expired code, 429 after too many wrong ones.
async fn handle_viewer_pair(
    State(state): State<AppState>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    body: Result<Json<PairBody>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Ok(Json(body)) = body else {
        return bad_request("expected {code, device_name, device_key?}");
    };
    let device_name = body.device_name.trim().to_string();
    let name_len = device_name.chars().count();
    if !(1..=64).contains(&name_len) || device_name.chars().any(char::is_control) {
        return bad_request("device_name must be 1 to 64 characters");
    }
    // The key the device signs send requests with (`viewer::signing`).
    let device_key = match body.device_key.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
        None => String::new(),
        Some(key) => match signing::DeviceKey::parse(key) {
            Ok(_) => key.to_string(),
            Err(msg) => return bad_request(msg),
        },
    };
    let kind = match body.device_kind.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
        None => DeviceKind::Phone,
        Some(k) => match DeviceKind::parse(k) {
            Some(kind) => kind,
            None => return bad_request("device_kind must be phone or computer"),
        },
    };
    // Before the code is spent: a computer that isn't let in keeps the code for when its person allows it.
    if !super::http_viewer_computers::kind_admitted(&state, kind) {
        return super::http_viewer_computers::refused();
    }
    let from = peer.map(|Extension(ConnectInfo(addr))| addr.ip());
    // A wrong code is recorded only while a code is shown: then someone answered the person's pairing wrongly. The
    // shown code is cancelled after a few wrong ones, so a peer looping on this route can't fill the Audit.
    let showing = state.viewer.pairing.showing();
    let redeemed = state.viewer.pairing.redeem(&body.code, from);
    if showing && redeemed == pairing::Redeem::Refused {
        audit::wrong_pairing_code(&device_name, kind);
    }
    match redeemed {
        pairing::Redeem::Accepted => {}
        pairing::Redeem::Refused => return unauthorized(),
        pairing::Redeem::RateLimited => {
            return (StatusCode::TOO_MANY_REQUESTS, Json(json!({ "error": "too many wrong codes; wait a minute" })))
                .into_response()
        }
    }
    let token = pairing::new_token();
    let device_id = uuid::Uuid::new_v4().to_string();
    let now = agentmux_common::time::now_ms();
    if let Err(e) =
        state.mstore.viewer_device_insert_kind(&device_id, &pairing::token_hash(&token), &device_name, &device_key, now, kind)
    {
        tracing::warn!(error = %e, "viewer: could not record a paired device");
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "could not record the device" })))
            .into_response();
    }
    tracing::info!(%device_id, %device_name, kind = kind.as_str(), "viewer: device paired");
    let actor = ViewerActor { device_id: device_id.clone(), name: device_name.clone(), kind, user: None };
    audit::record(&actor, "pair", "", Proof::Code, None, None);
    // The desktop shows a toast and closes the QR (frontend `viewer:paired`).
    let paired = crate::backend::mps_events::ViewerPairedEvent { device_id: device_id.to_string(), device_name: device_name.to_string() };
    state.event_bus.broadcast_event(&crate::backend::eventbus::EventBus::typed_ws_event::<crate::backend::mps_events::ViewerPaired>(&paired, String::new()));
    let mut out = json!({
        "token": token,
        "device_id": device_id,
        "hostname": state.hostname,
        "channel": crate::backend::reactive::registry::local_channel_id(),
        "version": state.version,
    });
    if let Some(id) = crate::backend::fleet_source::install_id() {
        out["install_id"] = json!(id);
    }
    Json(out).into_response()
}

/// Whether a device may send to agents: `allowed` (the owner's grant and a
/// key on file), `off` (no grant), or `pair_again` (a grant, but the device
/// paired without a key, so it can't sign). agentmux-mobile's
/// SPEC_SEND_FROM_THE_PHONE_2026_10_13 §4.
pub(crate) fn send_state(device: &crate::backend::storage::viewer_devices::ViewerDevice) -> &'static str {
    match (device.can_send, device.device_key.is_empty()) {
        (false, _) => "off",
        (true, true) => "pair_again",
        (true, false) => "allowed",
    }
}

/// [`send_state`] of the paired device `device_id` as things stand: `off` too when its computer's list says so, or it
/// can't be read.
fn send_now(state: &AppState, device_id: &str) -> &'static str {
    match state.mstore.viewer_device_get(device_id) {
        Ok(Some(device)) if super::http_viewer_computers::list_lets_it_drive(state, device_id) => send_state(&device),
        _ => "off",
    }
}

/// `GET /agentmux/viewer/hello`: who this is, which device is asking, and
/// whether it may send.
async fn handle_viewer_hello(State(state): State<AppState>, Extension(caller): Extension<ViewerCaller>) -> Response {
    let send = send_now(&state, &caller.device_id);
    let mut out = json!({
        "hostname": state.hostname,
        "channel": crate::backend::reactive::registry::local_channel_id(),
        "version": state.version,
        "device_id": caller.device_id,
        "send": send,
        "remote_panes": super::http_viewer_computers::REMOTE_PANES_VERSION,
    });
    if let Some(id) = crate::backend::fleet_source::install_id() {
        out["install_id"] = json!(id);
    }
    Json(out).into_response()
}

/// Whether the agent in `block_id` is hidden from paired devices: its
/// definition (the block's `agentId`) has `hide_from_devices` set. A store
/// that can't answer hides it: a device never sees, or sends to, an agent
/// because a read failed.
pub(crate) fn agent_hidden(state: &AppState, block_id: &str) -> bool {
    let block = match state.mstore.get::<crate::backend::obj::Block>(block_id) {
        Ok(Some(block)) => block,
        Ok(None) => return false,
        Err(_) => return true,
    };
    let def_id = crate::backend::obj::meta_get_string(&block.meta, "agentId", "");
    !def_id.is_empty() && state.mstore.agent_hide_from_devices_get(&def_id).unwrap_or(true)
}

/// Who the agent registered as `name` is, for the top of a device's pane
/// (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §2): `{name, color?, seat?}`, its name as registered, the colour its own pane is drawn in (`ui:color`), and its seat
/// as the LAN shares it with peers (`agent_seat::summarize`). Nothing else of its definition.
pub(crate) fn identity_of(state: &AppState, name: &str) -> serde_json::Value {
    let registration = state.reactive_handler.get_agent(name);
    let mut agent = json!({ "name": registration.as_ref().map_or(name, |a| a.agent_id.as_str()) });
    // Its definition, as `agent_hidden` finds it: the block's `agentId`, else the registration's.
    let of_block = |block_id: &str| {
        let block = state.mstore.get::<crate::backend::obj::Block>(block_id).ok().flatten()?;
        Some(crate::backend::obj::meta_get_string(&block.meta, "agentId", ""))
    };
    let uid = registration.and_then(|a| of_block(&a.block_id).filter(|id| !id.is_empty()).or(a.uid));
    let Some(uid) = uid.filter(|u| !u.is_empty()) else {
        return agent;
    };
    let color = state.mstore.agent_content_get(&uid, "ui:color").ok().flatten().map(|c| c.content.trim().to_string());
    if let Some(color) = color.filter(|c| crate::backend::agent_color::is_valid_agent_color(c)) {
        agent["color"] = json!(color);
    }
    if let Some(seat) = crate::backend::agent_seat::effective_seat_by_id(&state.mstore, &uid) {
        let name_of = |id: &str| state.mstore.agent_def_get(id).ok().flatten().map(|d| d.name);
        agent["seat"] = json!(crate::backend::agent_seat::summarize(&seat, name_of));
    }
    agent
}

/// The agent's provider id (`claude`, `codex`, …), '' when unknown.
pub(crate) fn provider_of(state: &AppState, block_id: &str) -> String {
    let Ok(Some(block)) = state.mstore.get::<crate::backend::obj::Block>(block_id) else {
        return String::new();
    };
    let raw = crate::backend::obj::meta_get_string(&block.meta, "agentProvider", "");
    match crate::backend::providers::resolve_provider_alias(&raw) {
        "" => raw,
        id => id.to_string(),
    }
}

/// `GET /agentmux/viewer/agents`: this channel's agents, hidden ones left
/// out, sorted case-insensitively.
async fn handle_viewer_agents(State(state): State<AppState>) -> Response {
    let mut agents: Vec<(String, String)> = state
        .reactive_handler
        .list_agents()
        .into_iter()
        .filter(|a| !agent_hidden(&state, &a.block_id))
        .map(|a| (a.agent_id, a.block_id))
        .collect();
    agents.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()).then(a.0.cmp(&b.0)));
    agents.dedup_by(|later, earlier| later.0.eq_ignore_ascii_case(&earlier.0));
    let list: Vec<serde_json::Value> = agents
        .into_iter()
        .map(|(name, block_id)| {
            let mut agent = json!({ "name": name });
            if let Some(kind) = crate::backend::operator_config_seed::agent_kind_of_block(&state.mstore, &block_id) {
                agent["kind"] = json!(kind);
            }
            // The state the LAN feed reports, from the same tracker, so both
            // give the same `since_ms`. An agent with no known state has neither.
            if let Some(status) = crate::backend::agent_state::agent_status_of_block(&state.mstore, &block_id) {
                agent["state"] = json!(status.state);
                agent["since_ms"] = json!(status.since_ms);
            }
            agent
        })
        .collect();
    // Read after the states, so no `since_ms` is later than it.
    Json(json!({ "now_ms": agentmux_common::time::now_ms_u64(), "agents": list })).into_response()
}

/// Settings key: let paired devices see this computer's processes in their
/// Tower (`GET /agentmux/viewer/procs`). Off unless set.
pub(crate) const SETTING_TOWER_SHARE: &str = "tower:sharewithpaired";

#[derive(Deserialize)]
pub(crate) struct ProcsQuery {
    #[serde(default)]
    filter: String,
}

/// `GET /agentmux/viewer/procs?filter=`: this computer's Tower snapshot for a
/// paired device (SPEC_TOWER_TASK_MANAGER_PANE_2026_10_08.md §8.3): its
/// tasks and the busiest and largest of its processes, names only, never a
/// command line. 403 unless the user turned sharing on; an agent hidden from
/// paired devices, and its processes, are left out.
async fn handle_viewer_procs(State(state): State<AppState>, Query(q): Query<ProcsQuery>) -> Response {
    let sharing = state
        .config_watcher
        .get_settings()
        .extra
        .get(SETTING_TOWER_SHARE)
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !sharing {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "this computer doesn't share its processes" })))
            .into_response();
    }
    let st = state.clone();
    let snap = tokio::task::spawn_blocking(move || {
        let mut snap = crate::backend::tower::sampler::Tower::global().sample(
            true,
            &st.hostname,
            || crate::server::app_api::tower_pane::inputs(&st.process_tracker),
            |id| crate::backend::tower::sampler::block_label(&st.mstore, id),
            // What each renderer serves names this computer's windows and
            // pages; a paired viewer sees only that it is a renderer.
            |_| None,
        )?;
        crate::backend::tower::sampler::share(&mut snap, crate::backend::tower::sampler::SHARED_TOP, &q.filter, &|id| {
            agent_hidden(&st, id)
        });
        Ok::<_, std::io::Error>(snap)
    })
    .await;
    match snap {
        Ok(Ok(snap)) => Json(snap).into_response(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

/// `GET /agentmux/viewer/panes`: every pane on this computer, window by window
/// and tab by tab, with each agent's shell drawer (`backend::viewer::panes`):
/// names, types, the agent name a feed opens by, and whether a terminal runs.
/// No content, command line or working directory; agents hidden from paired
/// devices, and their shells, are left out.
async fn handle_viewer_panes(State(state): State<AppState>) -> Response {
    let st = state.clone();
    let panes = tokio::task::spawn_blocking(move || {
        use crate::backend::obj::{Block, Tab, Window, Workspace};
        // A table that can't be read fails the request: an empty or partial
        // list would read as "nothing open".
        let windows = st.mstore.get_all::<Window>().map_err(|e| e.to_string())?;
        let workspaces = st.mstore.get_all::<Workspace>().map_err(|e| e.to_string())?;
        let tabs = st.mstore.get_all::<Tab>().map_err(|e| e.to_string())?;
        let blocks = st.mstore.get_all::<Block>().map_err(|e| e.to_string())?;
        let label = |b: &Block| {
            crate::backend::tower::sampler::block_label(&st.mstore, &b.oid)
                .map(|l| (l.label, l.agent))
                .unwrap_or_default()
        };
        let agent_name = |id: &str| st.reactive_handler.get_agent_by_block(id).map(|a| a.agent_id.clone());
        let running = |id: &str| {
            crate::backend::blockcontroller::get_block_controller_status(id)
                .map(|s| s.shellprocstatus == crate::backend::blockcontroller::STATUS_RUNNING)
        };
        let hidden = |id: &str| agent_hidden(&st, id);
        let facts = crate::backend::viewer::panes::PaneFacts {
            label: &label,
            agent_name: &agent_name,
            running: &running,
            hidden: &hidden,
        };
        Ok::<_, String>(crate::backend::viewer::panes::list(&windows, &workspaces, &tabs, &blocks, &facts))
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    match panes {
        Ok(panes) => Json(json!({
            "now_ms": agentmux_common::time::now_ms_u64(),
            "terminals_shared": super::http_viewer_terminal::terminals_shared(&state),
            "panes": panes,
        }))
        .into_response(),
        Err(error) => {
            tracing::warn!(%error, "viewer: could not list panes");
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "could not list panes" }))).into_response()
        }
    }
}

/// `GET /agentmux/viewer/agents/:name/feed`: the agent's transcript as
/// Server-Sent Events (see [`feed_stream`]). 404 for an agent that isn't
/// this channel's or is hidden; 503 past the feed caps.
async fn handle_viewer_feed(
    State(state): State<AppState>,
    Extension(caller): Extension<ViewerCaller>,
    Path(name): Path<String>,
    uri: axum::http::Uri,
    headers: axum::http::HeaderMap,
) -> Response {
    let Some(agent) = state.reactive_handler.get_agent(&name) else {
        return not_found();
    };
    if agent_hidden(&state, &agent.block_id) {
        return not_found();
    }
    if let Some(refused) = super::http_viewer_computers::refuse_unsigned_open(&state, &caller.device_id, uri.path(), &headers) {
        return refused;
    }
    let lease = match state.viewer.open_feed(&caller.device_id, Some(&agent.agent_id)) {
        Ok(lease) => audited_feed(&state, &caller.device_id, &agent.agent_id, lease),
        Err(refused) => return feed_refused(refused),
    };
    if let Ok(Some(install_id)) = super::http_viewer_computers::listed_computer(&state, &caller.device_id) {
        crate::server::lan_computers::in_use(&state, &install_id);
    }
    let last_event_id = headers.get("last-event-id").and_then(|v| v.to_str().ok()).map(str::to_string);
    let provider = provider_of(&state, &agent.block_id);
    tracing::info!(
        device = %caller.device_id,
        agent = %name,
        block = %agent.block_id,
        resume = last_event_id.is_some(),
        "viewer feed: opened"
    );
    let stream = feed_stream(
        FeedSource::of(&state, &agent.block_id),
        provider,
        last_event_id,
        lease,
        FeedTiming::default(),
        AgentProbe::of(&state, &name).for_device(&state, &caller.device_id),
    );
    (
        [(header::CONTENT_TYPE, "text/event-stream"), (header::CACHE_CONTROL, "no-cache")],
        Body::from_stream(stream),
    )
        .into_response()
}

/// The answer to a feed open that got no lease: 503 past the caps, 403 `stopped_by_host` when the host's person
/// stopped this device's viewing.
pub(crate) fn feed_refused(refused: FeedRefused) -> Response {
    let (status, body) = match refused {
        FeedRefused::PerDevice => (StatusCode::SERVICE_UNAVAILABLE, json!({ "error": "too many open feeds for this device" })),
        FeedRefused::Total => (StatusCode::SERVICE_UNAVAILABLE, json!({ "error": "too many open feeds" })),
        FeedRefused::Stopped => (
            StatusCode::FORBIDDEN,
            json!({ "error": "this computer's person stopped your viewing", "reason": "stopped_by_host" }),
        ),
    };
    (status, Json(body)).into_response()
}

/// `lease`, with the feed's Audit rows: opened now, closed when the lease drops. `what` names what it shows (the
/// agent, or a terminal). A computer's feed open is signed (`http_viewer_computers::refuse_unsigned_open`); a
/// phone's carries its token.
pub(crate) fn audited_feed(state: &AppState, device_id: &str, what: &str, lease: FeedLease) -> FeedLease {
    match state.mstore.viewer_device_get(device_id) {
        Ok(Some(device)) => {
            let proof = if device.kind == DeviceKind::Computer { Proof::Signed } else { Proof::Token };
            audit::feed_opened(ViewerActor::of(&device, None), what, proof, lease)
        }
        _ => lease,
    }
}

pub(super) fn not_found() -> Response {
    (StatusCode::NOT_FOUND, Json(json!({ "error": "no such agent" }))).into_response()
}

/// A feed's clocks.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FeedTiming {
    pub heartbeat: Duration,
    pub status_poll: Duration,
    pub follow_poll: Duration,
}

impl Default for FeedTiming {
    fn default() -> Self {
        Self { heartbeat: FEED_HEARTBEAT, status_poll: STATUS_POLL, follow_poll: FOLLOW_POLL }
    }
}

/// The state of the agent in a block, if it has one.
type StatusProbe = Box<dyn Fn(&str) -> Option<crate::backend::agent_state::AgentStatus> + Send + Sync>;

/// What a feed asks about its agent while it runs: the block it runs in now,
/// whether it has been hidden from paired devices, its state, and the
/// provider of a block it moves to, who it is for each snapshot, and what
/// waits in it (its controller's `pending_for_devices`).
pub(crate) struct AgentProbe {
    pub block: Box<dyn Fn() -> Option<String> + Send + Sync>,
    pub hidden: Box<dyn Fn(&str) -> bool + Send + Sync>,
    pub status: StatusProbe,
    pub provider: Box<dyn Fn(&str) -> String + Send + Sync>,
    pub identity: Box<dyn Fn() -> serde_json::Value + Send + Sync>,
    pub pending: Box<dyn Fn(&str) -> PendingFacts + Send + Sync>,
    /// Whether the computer watching may send now ([`send_now`]); `None` for a feed that isn't a computer's.
    pub send: Box<dyn Fn() -> Option<&'static str> + Send + Sync>,
    /// How long the agent may run nowhere before the feed ends (`gone`), so that a restart or a move doesn't end it; `None` for a feed
    /// that stays open whatever happens, as a phone's does.
    pub gone_after: Option<Duration>,
}

impl AgentProbe {
    /// The agent registered as `name`: its block from the registry (it moves
    /// on a respawn), hidden per its definition, its state from the tracker
    /// the LAN feed uses (`agent_state::agent_status_of_block`), the
    /// provider per the block's meta, and who it is per [`identity_of`].
    pub(crate) fn of(state: &AppState, name: &str) -> Self {
        let (registry, name) = (state.reactive_handler, name.to_string());
        let hidden_state = state.clone();
        let provider_state = state.clone();
        let (identity_state, identity_name) = (state.clone(), name.clone());
        let mstore = state.mstore.clone();
        Self {
            block: Box::new(move || registry.get_agent(&name).map(|a| a.block_id.clone())),
            hidden: Box::new(move |block_id| agent_hidden(&hidden_state, block_id)),
            status: Box::new(move |block_id| crate::backend::agent_state::agent_status_of_block(&mstore, block_id)),
            provider: Box::new(move |block_id| provider_of(&provider_state, block_id)),
            identity: Box::new(move || identity_of(&identity_state, &identity_name)),
            pending: Box::new(|block_id| {
                crate::backend::blockcontroller::get_controller(block_id).map(|c| c.pending_for_devices()).unwrap_or_default()
            }),
            send: Box::new(|| None),
            gone_after: None,
        }
    }

    /// The same probe for `device_id`'s feed: the agent also counts as hidden once the device is no longer let in
    /// (a computer, after its host's person stopped allowing computers), so the feed ends at its next event or
    /// heartbeat, as it does when the agent is hidden.
    pub(crate) fn for_device(mut self, state: &AppState, device_id: &str) -> Self {
        if matches!(state.mstore.viewer_device_get(device_id), Ok(Some(d)) if d.kind == DeviceKind::Computer) {
            let (state, device_id) = (state.clone(), device_id.to_string());
            self.send = Box::new(move || Some(send_now(&state, &device_id)));
            self.gone_after = Some(crate::backend::remote_panes::pane::GONE_GRACE);
        }
        let (state, device_id, hidden) = (state.clone(), device_id.to_string(), self.hidden);
        self.hidden = Box::new(move |block_id| {
            hidden(block_id) || !super::http_viewer_computers::device_admitted(&state, &device_id)
        });
        self
    }
}

/// Where a feed reads its agent's transcript from.
pub(crate) struct FeedSource {
    broker: Arc<Broker>,
    filestore: Arc<FileStore>,
    global_store: Option<Arc<FileStore>>,
    mstore: Arc<Store>,
    hub: Arc<crate::backend::viewer::feed::FeedHub>,
    block_id: String,
}

/// A snapshot as read: where the feed stands after it, and its lines from
/// `from_line`.
struct Snapshot {
    cursor: Cursor,
    from_line: u64,
    lines: Vec<String>,
}

impl FeedSource {
    pub(crate) fn of(state: &AppState, block_id: &str) -> Self {
        Self {
            broker: state.broker.clone(),
            filestore: state.filestore.clone(),
            global_store: state.global_transcript_store.clone(),
            mstore: state.mstore.clone(),
            hub: state.viewer.hub.clone(),
            block_id: block_id.to_string(),
        }
    }

    /// Up to `limit` lines from `offset` (the newest of them as a snapshot, with `tail`), as a device may be shown
    /// them; `None` when the transcript is another generation than `expect_gen` now, or can't be read.
    pub(super) async fn read(
        &self,
        offset: u64,
        limit: u64,
        expect_gen: &str,
        tail: bool,
    ) -> Option<crate::backend::rpc_types::BlockfileReadRangeResult> {
        let cmd = CommandBlockfileReadRangeData {
            block_id: self.block_id.clone(),
            filename: crate::backend::agent_session::OUTPUT_FILE.to_string(),
            offset,
            limit,
            expect_gen: Some(expect_gen.to_string()),
            tail_turns: tail.then_some(SNAPSHOT_TAIL_TURNS),
            tail_bytes: tail.then_some(SNAPSHOT_TAIL_BYTES),
            archive_zone: None,
        };
        let mut result = super::app_api::blockfile::read_range(
            self.broker.clone(),
            self.filestore.clone(),
            self.global_store.clone(),
            self.mstore.clone(),
            cmd,
        )
        .await
        .ok()?;
        // What srv holds secret is not shown to a device, in a line written before it was withheld too.
        crate::backend::transcript::withhold::in_place(&mut result.lines);
        crate::backend::viewer::filter::for_viewer(&mut result.lines);
        (result.gen_mismatch != Some(true)).then_some(result)
    }

    /// `lines` the hub handed this feed, as a device may be shown them: the
    /// `amx` was checked when they were published (`transcript::append`) and is
    /// only added to here; nothing srv holds secret (`transcript::withhold`),
    /// and none of what `viewer::filter` keeps from a device (a memory
    /// re-delivery, a host path, inline bytes, a token).
    fn prepare_published(&self, lines: &mut [String]) {
        let owner = crate::backend::transcript::origin_sig::owner_for_block(&self.mstore, &self.block_id);
        crate::backend::transcript::attribution::attribute_published(&self.mstore, &self.filestore, &owner, lines);
        crate::backend::transcript::withhold::in_place(lines);
        crate::backend::viewer::filter::for_viewer(lines);
    }

    pub(super) async fn position(&self) -> Option<(String, String, u64)> {
        super::app_api::blockfile::transcript_position(&self.filestore, &self.global_store, &self.mstore, &self.block_id)
            .await
    }

    /// The tail, through the bounded range read. Retried when the transcript
    /// is replaced between the count and the read; `None` if it keeps moving
    /// or can't be read.
    async fn snapshot(&self) -> Option<Snapshot> {
        for _ in 0..3 {
            let Some((stream, gen, total)) = self.position().await else {
                // No transcript yet: an empty snapshot; its first append
                // starts the stream at line 0.
                let cursor = Cursor { stream: format!("b:{}", self.block_id), gen: String::new(), next_line: 0 };
                return Some(Snapshot { cursor, from_line: 0, lines: Vec::new() });
            };
            let offset = total.saturating_sub(READ_LIMIT);
            let Some(result) = self.read(offset, READ_LIMIT, &gen, true).await else { continue };
            let from_line = result.offset.unwrap_or(offset);
            let next_line = from_line + result.lines.len() as u64;
            let cursor = Cursor { stream: result.stream.unwrap_or(stream), gen, next_line };
            return Some(Snapshot { cursor, from_line, lines: result.lines });
        }
        None
    }

    /// The lines from `line` on, for a reconnect that sent `gen:line`: `None`
    /// when the transcript has another generation now, or more has been
    /// written since than a stream may fall behind by (a snapshot then).
    async fn resume(&self, gen: &str, line: u64) -> Option<(Cursor, Vec<String>)> {
        let (stream, current, total) = self.position().await?;
        if current != gen || line > total || total - line > READ_LIMIT {
            return None;
        }
        let result = self.read(line, READ_LIMIT, gen, false).await?;
        let bytes: usize = result.lines.iter().map(|l| feed::wire_size(l.as_bytes())).sum();
        if bytes > feed::MAX_BEHIND_BYTES {
            return None;
        }
        let cursor = Cursor { stream: result.stream.unwrap_or(stream), gen: gen.to_string(), next_line: line + result.lines.len() as u64 };
        Some((cursor, result.lines))
    }

    /// Lines of the agent's shared transcript past `cursor` that no event of
    /// this block brought: another block, or another srv instance, running
    /// the same agent wrote them, or this block's append didn't say where it
    /// landed in the shared stream. Moves the cursor past what it returns.
    /// Lines an event brings later are then skipped by line number
    /// ([`feed::apply_append`]), so nothing is sent twice.
    ///
    /// A cursor on the block's own transcript is left to its events, unless
    /// the transcript is now read from another stream: the agent's shared
    /// transcript started after the snapshot (another srv instance may have
    /// begun it, and its appends reach no event here).
    async fn catch_up(&self, cursor: &mut Cursor) -> CatchUp {
        let shared = cursor.stream.starts_with("g:");
        let Some((stream, gen, total)) = self.position().await else {
            return CatchUp::Nothing;
        };
        if stream != cursor.stream {
            return CatchUp::Resync("stream");
        }
        if !shared {
            return CatchUp::Nothing;
        }
        if gen != cursor.gen {
            return CatchUp::Resync("gen");
        }
        if total <= cursor.next_line {
            return CatchUp::Nothing;
        }
        if total - cursor.next_line > READ_LIMIT {
            return CatchUp::Resync("behind");
        }
        // Replaced since the count: the next poll, or the event that
        // announces it, resyncs.
        let Some(result) = self.read(cursor.next_line, READ_LIMIT, &gen, false).await else {
            return CatchUp::Nothing;
        };
        let bytes: usize = result.lines.iter().map(|l| feed::wire_size(l.as_bytes())).sum();
        if bytes > feed::MAX_BEHIND_BYTES {
            return CatchUp::Resync("behind");
        }
        if result.lines.is_empty() {
            return CatchUp::Nothing;
        }
        let line = cursor.next_line;
        cursor.next_line += result.lines.len() as u64;
        CatchUp::Lines { line, lines: result.lines }
    }
}

/// What [`FeedSource::catch_up`] found.
enum CatchUp {
    Nothing,
    /// Lines that follow on from the cursor, starting at `line`.
    Lines { line: u64, lines: Vec<String> },
    /// The cursor can't continue (another stream or generation, or too far
    /// behind): reset and send a fresh snapshot.
    Resync(&'static str),
}

/// The snapshot event; `agent` is who the agent is ([`identity_of`]), so the first event a device gets says it.
fn snapshot_event(snapshot: Snapshot, provider: &str, agent: serde_json::Value) -> Bytes {
    let id = snapshot.cursor.event_id();
    feed::sse_event(
        "snapshot",
        Some(&id),
        &json!({
            "provider": provider,
            "agent": agent,
            "gen": snapshot.cursor.gen,
            "from_line": snapshot.from_line,
            "next_line": snapshot.cursor.next_line,
            "lines": feed::device_frames(snapshot.lines),
        }),
    )
}

fn append_event(cursor: &Cursor, line: u64, lines: Vec<String>) -> Bytes {
    feed::sse_event(
        "append",
        Some(&cursor.event_id()),
        &json!({ "gen": cursor.gen, "line": line, "lines": feed::device_frames(lines) }),
    )
}

fn reset_event(reason: &str) -> Bytes {
    feed::sse_event("reset", None, &json!({ "reason": reason }))
}

/// `status` `{state, since_ms, now_ms}`; `state` and `since_ms` are null when
/// a state the device was shown has gone (it drops its chip).
/// What a feed last told its device about the agent.
#[derive(Default)]
struct Shown {
    status: Option<crate::backend::agent_state::AgentStatus>,
    /// `None` until the first look.
    pending: Option<PendingFacts>,
    send: Option<&'static str>,
}

/// Whether to send what waits in the agent now: when it changed since it was last sent, and after a snapshot (which
/// starts the device over) when anything waits. Nothing while nothing has waited yet.
fn pending_step(shown: &mut Option<PendingFacts>, now: PendingFacts, after_snapshot: bool) -> Option<PendingFacts> {
    let waits = now != PendingFacts::default();
    let send = match shown.as_ref() {
        Some(last) => *last != now || (after_snapshot && waits),
        None => waits,
    };
    *shown = Some(now.clone());
    send.then_some(now)
}

/// What waits in the agent, for a feed resumed from its `Last-Event-ID` (no snapshot): sent once even when nothing
/// does, since the device may still show a request answered or a message sent while it was away; then
/// [`pending_step`] sends it only when it changes.
fn pending_on_resume(shown: &mut Option<PendingFacts>, now: PendingFacts) -> Bytes {
    *shown = Some(now.clone());
    feed::sse_event("pending", None, &now)
}

/// The events that tell the device what changed about the agent in `block_id`: its state (`status`,
/// [`feed::status_step`]) and what waits in it (`pending`, [`pending_step`]): the request waiting for the user's
/// answer by id and kind, and how many messages wait to be sent, never their text (§2).
fn facts_events(shown: &mut Shown, probe: &AgentProbe, block_id: &str, after_snapshot: bool) -> Vec<Bytes> {
    let mut out = Vec::new();
    if let Some(status) = feed::status_step(&mut shown.status, (probe.status)(block_id), after_snapshot) {
        out.push(status_event(status));
    }
    if let Some(pending) = pending_step(&mut shown.pending, (probe.pending)(block_id), after_snapshot) {
        out.push(feed::sse_event("pending", None, &pending));
    }
    let send = (probe.send)();
    if send.is_some() && send != shown.send {
        shown.send = send;
        out.push(feed::sse_event("send", None, &json!({ "send": send })));
    }
    out
}

fn status_event(status: Option<crate::backend::agent_state::AgentStatus>) -> Bytes {
    feed::sse_event(
        "status",
        None,
        &json!({
            "state": status.map(|s| s.state),
            "since_ms": status.map(|s| s.since_ms),
            "now_ms": agentmux_common::time::now_ms_u64(),
        }),
    )
}

/// What one turn of a feed decided: the events to send, in order; whether the feed ends after them; and
/// a reason to start over from a fresh snapshot.
#[derive(Default)]
struct Turn {
    out: Vec<Bytes>,
    end: bool,
    resync: Option<String>,
}

impl Turn {
    fn events(out: Vec<Bytes>) -> Self {
        Self { out, ..Self::default() }
    }

    /// `reset` with `reason`, and the feed ends.
    fn end_with(reason: &str) -> Self {
        Self { out: vec![reset_event(reason)], end: true, resync: None }
    }

    fn resync(reason: String) -> Self {
        Self { resync: Some(reason), ..Self::default() }
    }
}

/// What a feed starts with, after `retry`, and where it stands: for a reconnect whose `Last-Event-ID` still
/// holds, the lines it missed and what waits; otherwise a snapshot and the agent's facts; `reset` when
/// neither can be read.
async fn open_feed(
    source: &FeedSource,
    provider: &str,
    last_event_id: Option<&str>,
    shown: &mut Shown,
    probe: &AgentProbe,
) -> (Option<Cursor>, Vec<Bytes>) {
    let mut out = Vec::new();
    let resumed = match last_event_id.and_then(feed::parse_event_id) {
        Some((gen, line)) => source.resume(&gen, line).await,
        None => None,
    };
    let cursor = match resumed {
        Some((cursor, lines)) => {
            if !lines.is_empty() {
                let line = cursor.next_line - lines.len() as u64;
                out.push(append_event(&cursor, line, lines));
            }
            out.push(pending_on_resume(&mut shown.pending, (probe.pending)(&source.block_id)));
            Some(cursor)
        }
        None => match source.snapshot().await {
            Some(snapshot) => {
                let cursor = snapshot.cursor.clone();
                out.push(snapshot_event(snapshot, provider, (probe.identity)()));
                out.extend(facts_events(shown, probe, &source.block_id, true));
                Some(cursor)
            }
            None => None,
        },
    };
    if cursor.is_none() {
        out.push(reset_event("unavailable"));
    }
    (cursor, out)
}

/// The turn for one step of a transcript append the hub published; `placed` is whether it had a position in
/// the feed's stream.
fn append_turn(step: AppendStep, placed: bool, current: &Cursor, source: &FeedSource, probe: &AgentProbe) -> Turn {
    match step {
        AppendStep::Send { line, mut lines } => {
            // Checked before anything new leaves: the agent may have been hidden, or the device
            // shut out, since the last tick.
            if (probe.hidden)(&source.block_id) {
                return Turn::end_with("hidden");
            }
            source.prepare_published(&mut lines);
            Turn::events(vec![append_event(current, line, lines)])
        }
        AppendStep::Skip => {
            if !placed {
                // Not placed in the feed's stream; the follow
                // poll brings these lines if they reached it.
                tracing::debug!(block = %source.block_id, stream = %current.stream, "viewer feed: an append without a position in the feed's stream");
            }
            Turn::default()
        }
        AppendStep::Resync(reason) => Turn::resync(reason.to_string()),
    }
}

/// The turn for the follow poll: move to the block the agent runs in now, and read the lines of its shared
/// transcript that no event brought.
async fn follow_turn(
    source: &mut FeedSource,
    probe: &AgentProbe,
    current: &mut Cursor,
    sub: &mut feed::FeedSubscription,
    provider: &mut String,
    gone_since: &mut Option<tokio::time::Instant>,
) -> Turn {
    let running = (probe.block)();
    if running.is_some() {
        *gone_since = None;
    } else if probe.gone_after.is_some_and(|grace| gone_since.get_or_insert_with(tokio::time::Instant::now).elapsed() >= grace) {
        return Turn::end_with("gone");
    }
    let moved = running.filter(|b| *b != source.block_id);
    // Checked before anything is subscribed to or read: the
    // block followed to, or the shared transcript read below,
    // may belong to an agent hidden from paired devices.
    if (probe.hidden)(moved.as_deref().unwrap_or(&source.block_id)) {
        return Turn::end_with("hidden");
    }
    let mut turn = Turn::default();
    if let Some(block) = moved {
        tracing::info!(from = %source.block_id, to = %block, "viewer feed: the agent moved to another block; following it");
        // Subscribed before the catch-up read below, as at
        // the start, so nothing published in between is missed.
        *sub = source.hub.subscribe(&block);
        // Its snapshots are labelled with its own provider.
        *provider = (probe.provider)(&block);
        source.block_id = block;
        if current.stream.starts_with("b:") {
            // The old block's own transcript: the new one is
            // another stream.
            turn.resync = Some("moved".to_string());
        }
    }
    if turn.resync.is_none() {
        match source.catch_up(current).await {
            CatchUp::Nothing => {}
            CatchUp::Lines { line, lines } => turn.out.push(append_event(current, line, lines)),
            CatchUp::Resync(reason) => turn.resync = Some(reason.to_string()),
        }
    }
    turn
}

/// The turn for the heartbeat of a quiet stream.
fn heartbeat_turn(source: &FeedSource, probe: &AgentProbe) -> Turn {
    if (probe.hidden)(&source.block_id) {
        return Turn::end_with("hidden");
    }
    Turn::events(vec![Bytes::from_static(HEARTBEAT)])
}

/// The turn that starts a feed over: `reset` with `reason`, then a fresh snapshot, which `cursor` moves to.
async fn resync_turn(
    source: &FeedSource,
    probe: &AgentProbe,
    provider: &str,
    shown: &mut Shown,
    reason: &str,
    cursor: &mut Option<Cursor>,
) -> Turn {
    // A fresh snapshot is new content too: checked as an append is.
    if (probe.hidden)(&source.block_id) {
        return Turn::end_with("hidden");
    }
    tracing::info!(block = %source.block_id, %reason, "viewer feed: reset; sending a fresh snapshot");
    let mut out = vec![reset_event(reason)];
    match source.snapshot().await {
        Some(snapshot) => {
            *cursor = Some(snapshot.cursor.clone());
            out.push(snapshot_event(snapshot, provider, (probe.identity)()));
            out.extend(facts_events(shown, probe, &source.block_id, true));
            Turn::events(out)
        }
        None => {
            out.push(reset_event("unavailable"));
            Turn { out, end: true, resync: None }
        }
    }
}

/// One feed: `retry`, then a `snapshot` (or, for a reconnect whose
/// `Last-Event-ID` still holds, the lines it missed as one `append`), then an
/// `append` per published transcript append, `reset` + `snapshot` when the
/// transcript is rewritten or the feed loses its place, and a heartbeat on a
/// quiet stream. A `status` follows each `snapshot` and every change of the
/// agent's state, and a `pending` every change of what waits in it ([`facts_events`]). Ends with `reset` when the device falls more than 1 MB
/// behind, or the agent is hidden or, for a computer, its host's person stops allowing computers
/// (`hidden` both: [`AgentProbe::for_device`]), or, for a computer, when the agent has run nowhere for
/// [`AgentProbe::gone_after`] (`gone`), and silently when the device is revoked
/// (its lease's token) or goes away. The lease is held until the stream is
/// dropped.
///
/// The feed follows the agent, not the block it opened on: every
/// [`FOLLOW_POLL`] it asks the registry where the agent runs now and moves
/// its subscription there, and reads lines of the agent's shared transcript
/// that no event brought ([`FeedSource::catch_up`]).
pub(crate) fn feed_stream(
    source: FeedSource,
    provider: String,
    last_event_id: Option<String>,
    lease: FeedLease,
    timing: FeedTiming,
    probe: AgentProbe,
) -> impl Stream<Item = Result<Bytes, Infallible>> + Send + 'static {
    async_stream::stream! {
        let lease = lease;
        let mut source = source;
        let mut provider = provider;
        // The state and what waits, as last sent to the device.
        let mut shown = Shown::default();
        // Since when the agent has run nowhere, while it does.
        let mut gone_since = None;
        // Subscribed before anything is read, so nothing published between
        // the read and the first event is missed.
        let mut sub = source.hub.subscribe(&source.block_id);
        yield Ok(Bytes::from_static(RETRY_PREAMBLE));

        let (mut cursor, opening) = open_feed(&source, &provider, last_event_id.as_deref(), &mut shown, &probe).await;
        for event in opening {
            yield Ok(event);
        }

        let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + timing.heartbeat, timing.heartbeat);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut status_tick = tokio::time::interval_at(tokio::time::Instant::now() + timing.status_poll, timing.status_poll);
        status_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut follow_tick = tokio::time::interval_at(tokio::time::Instant::now() + timing.follow_poll, timing.follow_poll);
        follow_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        while let Some(current) = cursor.as_mut() {
            let turn = tokio::select! {
                biased;
                _ = lease.token.cancelled() => break,
                event = sub.recv() => match event {
                    None => break,
                    Some(HubEvent::Behind) => Turn::end_with("behind"),
                    Some(HubEvent::Rewritten { fileop }) => Turn::resync(fileop),
                    Some(HubEvent::Append { pos, records, .. }) => {
                        let step = feed::apply_append(current, &pos, &records);
                        let placed = pos.iter().any(|p| p.stream == current.stream);
                        append_turn(step, placed, current, &source, &probe)
                    }
                },
                _ = status_tick.tick() => Turn::events(facts_events(&mut shown, &probe, &source.block_id, false)),
                _ = follow_tick.tick() => follow_turn(&mut source, &probe, current, &mut sub, &mut provider, &mut gone_since).await,
                _ = tick.tick() => heartbeat_turn(&source, &probe),
            };
            for event in turn.out {
                yield Ok(event);
            }
            if turn.end {
                break;
            }
            if let Some(reason) = turn.resync {
                let turn = resync_turn(&source, &probe, &provider, &mut shown, &reason, &mut cursor).await;
                for event in turn.out {
                    yield Ok(event);
                }
                if turn.end {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "tests/viewer/viewer_tests.rs"]
pub(crate) mod tests;
